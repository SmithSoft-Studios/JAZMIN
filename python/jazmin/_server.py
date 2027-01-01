"""Serving a file's embedded files (spec 6.8), with the same answers as the JavaScript library (js/src/server.js):
the document's security policy, a file handler with no server, and WSGI and ASGI applications over it.

Only files the reader's key can see are served (404 otherwise), and a file behind a lock the reader has not unlocked
is 403 (spec 6.8.1). Pages and other types a browser runs script in get the document's security policy and, by
default, a sandbox, so a file's page served from your site cannot act as your site. One byte range per request (206),
ETags from each file's SHA-256 (304). A whole file is streamed a 256 KiB block at a time, and its SHA-256 checked at
the end. Plain Python over the reader's public API; no new dependency."""

from __future__ import annotations

import asyncio
import hashlib
import re
from http import HTTPStatus
from typing import Any, Callable, Iterator, Optional
from urllib.parse import unquote, urlsplit

from ._core import JazminFormatError, JazminValidationError, Reader

# Raw bytes per stored block, as the JavaScript library streams them (js/src/files.js FILE_BLOCK_SIZE).
FILE_BLOCK_SIZE = 256 * 1024

# Types a browser can run script in: served with the document policy, and a sandbox when asked for.
_ACTIVE = re.compile(r"^(text/html|application/xhtml\+xml|image/svg\+xml|text/xml|application/xml)\b", re.IGNORECASE)
_RANGE = re.compile(r"^bytes=(\d*)-(\d*)$")
_BAD_PERCENT = re.compile(r"%(?![0-9A-Fa-f]{2})")
_SANDBOX = "sandbox allow-scripts allow-downloads allow-popups"


def _is_https_origin(origin: Any) -> bool:
    """A clean https origin, as the JavaScript and .NET readers keep them (``new URL(o).origin === o``): exactly
    ``https://host[:port]``, with no path, query, fragment or userinfo, a lower-case host, and no explicitly written
    default port (``:443``), which the URL origin drops. A crafted file can hold any string here, so every consumer
    (the document CSP and the render allow-list) filters through this, keeping them in step with the other libraries."""
    if not isinstance(origin, str):
        return False
    try:
        parts = urlsplit(origin)
    except ValueError:
        return False
    if not (parts.scheme == "https" and parts.netloc != "" and parts.path == "" and parts.query == ""
            and parts.fragment == "" and origin == f"https://{parts.netloc}"):
        return False
    if "@" in parts.netloc or parts.netloc != parts.netloc.lower():
        return False
    try:
        return parts.port != 443
    except ValueError:
        return False


def document_policy(settings: Optional[dict] = None, *, self_origin: Optional[str] = None) -> str:
    """The Content-Security-Policy the JAZMIN viewer gives a package's document (js/viewer/viewer.js, ``policy()``):
    the package's allowed origins are its only network access, for scripts, styles, images, fonts, audio and video,
    and requests. ``settings`` is the document's package (``reader.package``); ``self_origin`` names where the
    package's own files are served from (an origin, or ``"'self'"``). The same text as the JavaScript and .NET
    libraries for the same settings."""
    settings = settings or {}
    allowed = settings.get("allowedOrigins")
    clean = [o for o in allowed if _is_https_origin(o)] if isinstance(allowed, list) else []
    origins = " ".join(([self_origin] if self_origin else []) + clean)
    extra = f" {origins}" if origins else ""
    wasm = " 'wasm-unsafe-eval'" if settings.get("allowWasm") else ""
    return "; ".join([
        "default-src 'none'",
        f"script-src 'unsafe-inline' blob:{wasm}{extra}",
        f"style-src 'unsafe-inline' blob:{extra}",
        f"img-src blob: data:{extra}",
        f"font-src blob: data:{extra}",
        f"media-src blob: data:{extra}",
        "object-src blob:",
        "frame-src blob:",
        "worker-src blob:",
        f"connect-src blob: data:{extra}",
    ])


def _decode_component(text: str) -> str:
    """Like JavaScript ``decodeURIComponent``: every ``%`` must begin two hex digits, and the decoded bytes must be
    valid UTF-8. Raises ``ValueError`` otherwise."""
    if _BAD_PERCENT.search(text):
        raise ValueError("bad percent-encoding")
    return unquote(text, errors="strict")


def _parse_range(header: str, size: int):
    """A single byte range of a file of ``size`` bytes: ``(start, end)`` (end exclusive), ``"unsatisfiable"``, or
    ``None`` to ignore (not one range we understand: the whole file, as HTTP allows)."""
    match = _RANGE.match(str(header).strip())
    if not match or (match.group(1) == "" and match.group(2) == ""):
        return None
    if match.group(1) == "":
        suffix = int(match.group(2))
        return "unsatisfiable" if suffix == 0 else (max(0, size - suffix), size)
    start = int(match.group(1))
    last = size - 1 if match.group(2) == "" else min(int(match.group(2)), size - 1)
    if start >= size or last < start:
        return "unsatisfiable"
    return (start, last + 1)


class FileResponse:
    """What :func:`file_handler`'s ``handle`` answers: a ``status`` (int), ``headers`` (a dict with lower-case names),
    ``body()`` (the bytes, read when called) and ``chunks()`` (an iterator of blocks, so a large file is never held
    whole). For a whole file ``chunks()`` checks the SHA-256 at the end and raises ``JazminFormatError`` on a
    mismatch, as the JavaScript reader does."""

    __slots__ = ("status", "headers", "_read", "_blocks")

    def __init__(self, status: int, headers: dict, read: Optional[Callable[[], bytes]] = None,
                 blocks: Optional[Callable[[], Iterator[bytes]]] = None):
        self.status = status
        self.headers = headers
        self._read = read or (lambda: b"")
        self._blocks = blocks

    def body(self) -> bytes:
        return self._read()

    def chunks(self) -> Iterator[bytes]:
        if self._blocks is not None:
            return self._blocks()
        return iter((self._read(),))


def _range_blocks(reader: Reader, path: str, start: int, end: int) -> Iterator[bytes]:
    at = start
    while at < end:
        nxt = min(end, (at // FILE_BLOCK_SIZE + 1) * FILE_BLOCK_SIZE)
        yield reader.read_file_range(path, at, nxt)
        at = nxt


def _whole_blocks(reader: Reader, path: str, size: int, sha256: str) -> Iterator[bytes]:
    digest = hashlib.sha256()
    at = 0
    while at < size:
        nxt = min(size, at + FILE_BLOCK_SIZE)
        block = reader.read_file_range(path, at, nxt)
        digest.update(block)
        yield block
        at = nxt
    if digest.hexdigest() != sha256:
        raise JazminFormatError(f"Stored file '{path}' failed its checksum")


def _text(status: int, message: str) -> FileResponse:
    return FileResponse(status, {"content-type": "text/plain; charset=utf-8"}, read=lambda: message.encode("utf-8"))


def file_handler(reader: Reader, *, origin: str = "'self'", sandbox: bool = True):
    """Answers requests for ``reader``'s embedded files by path, with no server:
    ``handle(path, *, method="GET", range=None, if_none_match=None)`` returns a :class:`FileResponse`. For request
    interception, your own server, or tests. Only files the reader's key can see are served; a file behind a lock the
    reader has not unlocked is 403. ``origin`` names where the files are served from, for the document policy on pages
    and SVG; ``sandbox`` adds a sandbox to that policy (the default)."""
    if not isinstance(reader, Reader):
        raise JazminValidationError("file_handler needs a Reader")
    files = {entry["path"]: entry for entry in reader.files}
    policy = document_policy(reader.package or {}, self_origin=origin) + (f"; {_SANDBOX}" if sandbox else "")

    def handle(request_path: str, *, method: str = "GET", range: Optional[str] = None,
               if_none_match: Optional[str] = None) -> FileResponse:
        try:
            path = _decode_component(re.split(r"[?#]", str(request_path), maxsplit=1)[0]).lstrip("/")
        except (ValueError, UnicodeDecodeError):
            return _text(400, "Bad path")
        file = files.get(path)
        if file is None:
            return _text(404, "Not found")  # absent, or not visible with this key: the same answer
        if method not in ("GET", "HEAD"):
            return FileResponse(405, {"allow": "GET, HEAD"})
        # A file behind a lock the reader has not unlocked (spec 6.8.1): 403 before any header, fail closed. The lock
        # state is read live, so an unlock() on this reader is seen at once; the caller can unlock first to serve it.
        # reader.files gives a file's lock as its id (a string); reader.locks has each lock's live `unlocked`.
        lock_id = file.get("lock")
        if lock_id is not None and not any(each["id"] == lock_id and each["unlocked"] for each in reader.locks):
            return _text(403, "File is locked")
        size = file["size"]
        etag = f'"{file["sha256"]}"'
        headers = {
            "content-type": file["type"] or "application/octet-stream",
            "accept-ranges": "bytes",
            "etag": etag,
            "cache-control": "private, no-cache",
            "x-content-type-options": "nosniff",
        }
        if _ACTIVE.match(headers["content-type"]):
            headers["content-security-policy"] = policy
        if if_none_match is not None and any(tag.strip() in (etag, "*") for tag in str(if_none_match).split(",")):
            return FileResponse(304, headers)
        wanted = _parse_range(range, size) if range is not None else None
        if wanted == "unsatisfiable":
            return FileResponse(416, {**headers, "content-range": f"bytes */{size}"})
        start, end = wanted if wanted else (0, size)
        headers["content-length"] = str(end - start)
        if wanted:
            headers["content-range"] = f"bytes {start}-{end - 1}/{size}"
        if method == "HEAD":
            return FileResponse(206 if wanted else 200, headers)
        if wanted:
            return FileResponse(206, headers, read=lambda: reader.read_file_range(path, start, end),
                                blocks=lambda: _range_blocks(reader, path, start, end))
        return FileResponse(200, headers, read=lambda: reader.read_file(path),
                            blocks=lambda: _whole_blocks(reader, path, size, file["sha256"]))

    return handle


_NO_BODY = frozenset((204, 304, 416))


def _reason(status: int) -> str:
    try:
        return HTTPStatus(status).phrase
    except ValueError:
        return ""


def serve_files(reader: Reader, *, prefix: str = "/", origin: Optional[str] = None,
                fallback: Optional[Callable] = None):
    """A WSGI application (PEP 3333) serving ``reader``'s embedded files under ``prefix``, for Flask, Django,
    ``wsgiref`` and the rest. Requests outside ``prefix``, and 404s, go to ``fallback`` (another WSGI application)
    when given. The body is streamed a block at a time, so a large file is never held whole."""
    handle = file_handler(reader, origin=origin) if origin is not None else file_handler(reader)
    base = prefix if prefix.endswith("/") else prefix + "/"

    def application(environ: dict, start_response: Callable):
        path = environ.get("PATH_INFO", "")
        inside = path.startswith(base)
        answer = handle(path[len(base):], method=environ.get("REQUEST_METHOD", "GET"),
                        range=environ.get("HTTP_RANGE"), if_none_match=environ.get("HTTP_IF_NONE_MATCH")) if inside else None
        if (answer is None or answer.status == 404) and fallback is not None:
            return fallback(environ, start_response)
        if answer is None:
            answer = _text(404, "Not found")
        start_response(f"{answer.status} {_reason(answer.status)}", list(answer.headers.items()))
        if environ.get("REQUEST_METHOD") == "HEAD" or answer.status in _NO_BODY:
            return iter(())
        return answer.chunks()

    return application


def serve_files_asgi(reader: Reader, *, prefix: str = "/", origin: Optional[str] = None,
                     fallback: Optional[Callable] = None):
    """An ASGI 3 application serving ``reader``'s embedded files under ``prefix``, for Starlette, FastAPI, Django ASGI
    and the rest. Each read runs off the event loop (the core releases the interpreter lock while it reads), so it
    does not block other requests. Requests outside ``prefix``, and 404s, go to ``fallback`` (another ASGI
    application) when given; the body is streamed a block at a time."""
    handle = file_handler(reader, origin=origin) if origin is not None else file_handler(reader)
    base = prefix if prefix.endswith("/") else prefix + "/"

    async def application(scope: dict, receive: Callable, send: Callable):
        if scope["type"] != "http":
            if fallback is not None:
                return await fallback(scope, receive, send)
            raise JazminValidationError(f"serve_files_asgi serves http, not {scope['type']}")
        path = scope.get("path", "")
        method = scope.get("method", "GET")
        header_of = {name.decode("latin-1").lower(): value.decode("latin-1") for name, value in scope.get("headers", [])}
        inside = path.startswith(base)
        answer = handle(path[len(base):], method=method, range=header_of.get("range"),
                        if_none_match=header_of.get("if-none-match")) if inside else None
        if (answer is None or answer.status == 404) and fallback is not None:
            return await fallback(scope, receive, send)
        if answer is None:
            answer = _text(404, "Not found")
        await send({
            "type": "http.response.start",
            "status": answer.status,
            "headers": [(name.encode("latin-1"), value.encode("latin-1")) for name, value in answer.headers.items()],
        })
        if method == "HEAD" or answer.status in _NO_BODY:
            await send({"type": "http.response.body", "body": b""})
            return
        # Stream a block at a time, each read run off the event loop (the core releases the interpreter lock while it
        # reads), so a large file is never held whole and other requests are not blocked.
        done = object()
        blocks = answer.chunks()
        while True:
            block = await asyncio.to_thread(next, blocks, done)
            if block is done:
                break
            await send({"type": "http.response.body", "body": block, "more_body": True})
        await send({"type": "http.response.body", "body": b"", "more_body": False})

    return application
