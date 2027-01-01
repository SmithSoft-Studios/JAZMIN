"""The page/server helpers (jazmin._server), held to the same answers as the JavaScript library (js/src/server.js,
js/test/server.test.js) and .NET (AspNetCoreTests.cs): the document policy, the file handler, and the WSGI and ASGI
applications over it.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import asyncio
import json
import os
import tempfile
import unittest
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
SECRETS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))  # made up, and published on purpose

NO_ORIGINS = ("default-src 'none'; script-src 'unsafe-inline' blob:; style-src 'unsafe-inline' blob:; img-src blob: data:; "
              "font-src blob: data:; media-src blob: data:; object-src blob:; frame-src blob:; worker-src blob:; "
              "connect-src blob: data:")
WITH_ORIGIN = ("default-src 'none'; script-src 'unsafe-inline' blob: 'wasm-unsafe-eval' https://api.example.com; "
               "style-src 'unsafe-inline' blob: https://api.example.com; img-src blob: data: https://api.example.com; "
               "font-src blob: data: https://api.example.com; media-src blob: data: https://api.example.com; "
               "object-src blob:; frame-src blob:; worker-src blob:; connect-src blob: data: https://api.example.com")


def big_bytes():
    return bytes((i * 31 + 7) & 255 for i in range(600_000))


def wsgi_call(app, path, method="GET", headers=None):
    """Drives a WSGI app and gives (status:int, headers:dict lower-case, body:bytes)."""
    environ = {"REQUEST_METHOD": method, "PATH_INFO": path, "wsgi.input": None}
    for name, value in (headers or {}).items():
        environ["HTTP_" + name.upper().replace("-", "_")] = value
    captured = {}

    def start_response(status, response_headers):
        captured["status"] = int(status.split(" ", 1)[0])
        captured["headers"] = {name.lower(): value for name, value in response_headers}

    body = app(environ, start_response)
    try:
        data = b"".join(body)
    finally:
        if hasattr(body, "close"):
            body.close()
    return captured["status"], captured["headers"], data


def asgi_call(app, path, method="GET", headers=None):
    """Drives an ASGI app and gives (status:int, headers:dict lower-case, body:bytes)."""
    async def run():
        scope = {"type": "http", "method": method, "path": path,
                 "headers": [(name.lower().encode("latin-1"), value.encode("latin-1")) for name, value in (headers or {}).items()]}
        sent = []

        async def receive():
            return {"type": "http.request", "body": b"", "more_body": False}

        async def send(message):
            sent.append(message)

        await app(scope, receive, send)
        start = next(m for m in sent if m["type"] == "http.response.start")
        body = b"".join(m.get("body", b"") for m in sent if m["type"] == "http.response.body")
        headers_out = {name.decode("latin-1").lower(): value.decode("latin-1") for name, value in start["headers"]}
        return start["status"], headers_out, body

    return asyncio.run(run())


class Policy(unittest.TestCase):
    def test_document_policy_is_the_viewers(self):
        self.assertEqual(jazmin.document_policy(), NO_ORIGINS)
        self.assertEqual(jazmin.document_policy(None), NO_ORIGINS)
        self.assertEqual(
            jazmin.document_policy({"allowedOrigins": ["https://api.example.com"], "allowWasm": True}),
            WITH_ORIGIN,
        )

    def test_only_clean_https_origins_reach_the_policy(self):
        # Defence in depth: a stray entry (http, a bare word, '*', or a ';' that would inject a directive) is dropped.
        # Also the not-quite-normalised forms the JavaScript/.NET readers reject (new URL(o).origin === o): an
        # explicit default port (:443, which the URL origin drops), a mixed-case host, and userinfo.
        policy = jazmin.document_policy(
            {"allowedOrigins": ["https://api.example.com", "http://plain.example", "*", "evil",
                                "https://a.example; script-src https://attacker.example *",
                                "https://b.example:443", "https://B.Example.com", "https://user@host.example",
                                "https://b.example"]},
            self_origin="'self'",
        )
        script = [d for d in policy.split("; ") if d.startswith("script-src")]
        self.assertEqual(script, ["script-src 'unsafe-inline' blob: 'self' https://api.example.com https://b.example"])
        self.assertNotIn("http://plain.example", policy)
        self.assertNotIn("attacker", policy)
        self.assertNotIn(" *", policy)
        self.assertNotIn(":443", policy)
        self.assertNotIn("B.Example", policy)
        self.assertNotIn("user@", policy)


class Handler(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="jazmin-server-")
        self.path = os.path.join(self.dir, "files.jzm")
        self.key = jazmin.generate_key()
        self.big = big_bytes()
        jazmin.write(
            self.path, [{"name": "n", "type": "int"}], [{"n": 1}], key=self.key,
            files=[
                {"path": "index.html", "content": b"<!doctype html><p>Page</p>"},
                {"path": "media/big file.bin", "content": self.big},
                {"path": "img/logo.svg", "content": b'<svg xmlns="http://www.w3.org/2000/svg"/>'},
            ],
            package={"entry": "index.html", "allowedOrigins": ["https://fonts.example.com"]},
        )
        self.reader = jazmin.open(self.path, key=self.key)
        self.handle = jazmin.file_handler(self.reader)

    def tearDown(self):
        self.reader.close()
        import shutil
        shutil.rmtree(self.dir, ignore_errors=True)

    def test_whole_file_with_type_etag_and_headers(self):
        whole = self.handle("/media/big%20file.bin")
        self.assertEqual(whole.status, 200)
        self.assertEqual(whole.body(), self.big)
        self.assertEqual(b"".join(whole.chunks()), self.big)
        sha = next(f for f in self.reader.files if f["path"] == "media/big file.bin")["sha256"]
        self.assertEqual(whole.headers["content-type"], "application/octet-stream")
        self.assertEqual(whole.headers["content-length"], "600000")
        self.assertEqual(whole.headers["etag"], f'"{sha}"')
        self.assertEqual(whole.headers["accept-ranges"], "bytes")
        self.assertEqual(whole.headers["cache-control"], "private, no-cache")
        self.assertEqual(whole.headers["x-content-type-options"], "nosniff")
        self.assertNotIn("content-security-policy", whole.headers)

    def test_byte_ranges_from_their_blocks(self):
        for header, start, end in [("bytes=0-99", 0, 100), ("bytes=262100-262299", 262100, 262300),
                                   ("bytes=599900-", 599900, 600000), ("bytes=-50", 599950, 600000),
                                   ("bytes=10-9999999", 10, 600000)]:
            part = self.handle("media/big file.bin", range=header)
            self.assertEqual(part.status, 206, header)
            self.assertEqual(part.headers["content-range"], f"bytes {start}-{end - 1}/600000", header)
            self.assertEqual(part.headers["content-length"], str(end - start), header)
            self.assertEqual(part.body(), self.big[start:end], header)
            self.assertEqual(b"".join(part.chunks()), self.big[start:end], header)

    def test_unsatisfiable_and_unknown_ranges(self):
        self.assertEqual(self.handle("media/big file.bin", range="bytes=600000-").status, 416)
        self.assertEqual(self.handle("media/big file.bin", range="bytes=600000-").headers["content-range"], "bytes */600000")
        self.assertEqual(self.handle("media/big file.bin", range="bytes=-0").status, 416)
        self.assertEqual(self.handle("media/big file.bin", range="bytes=0-1,5-6").status, 200)  # several ranges: the whole file

    def test_conditional_head_and_errors(self):
        sha = next(f for f in self.reader.files if f["path"] == "media/big file.bin")["sha256"]
        self.assertEqual(self.handle("media/big file.bin", if_none_match=f'"{sha}"').status, 304)
        self.assertEqual(self.handle("media/big file.bin", if_none_match=f'"x", "{sha}"').status, 304)
        self.assertEqual(self.handle("media/big file.bin", if_none_match="*").status, 304)
        head = self.handle("media/big file.bin", method="HEAD")
        self.assertEqual((head.status, head.headers["content-length"], head.body()), (200, "600000", b""))
        self.assertEqual(self.handle("nope.txt").status, 404)
        self.assertEqual(self.handle("index.html", method="POST").status, 405)
        self.assertEqual(self.handle("index.html", method="POST").headers["allow"], "GET, HEAD")
        self.assertEqual(self.handle("%E0%A4%A").status, 400)

    def test_pages_and_svg_get_the_policy_sandboxed(self):
        for page in ("index.html", "img/logo.svg"):
            policy = self.handle(page).headers["content-security-policy"]
            self.assertIn("default-src 'none'", policy)
            self.assertIn("font-src blob: data: 'self' https://fonts.example.com", policy)
            self.assertIn("sandbox allow-scripts", policy)
        no_sandbox = jazmin.file_handler(self.reader, sandbox=False)("index.html").headers["content-security-policy"]
        self.assertNotIn("sandbox", no_sandbox)

    def test_an_access_key_is_served_only_what_it_can_see(self):
        with jazmin.open(FIXTURES / "js-files-access.jzm", key=SECRETS["bob"]) as reader:
            handle = jazmin.file_handler(reader)
            self.assertEqual(handle("docs/za.bin").status, 200)
            self.assertEqual(handle("docs/shared.bin").status, 404)  # Sally's, not Bob's


def write_locked(path):
    """An access-controlled file with an open file and a password-locked file; returns the access key."""
    owner = jazmin.generate_key()
    key = jazmin.generate_access_key(owner)
    jazmin.write(
        path, [{"name": "id", "type": "int"}, {"name": "group", "type": "string"}], [{"id": 1, "group": "A"}],
        key=owner, access={"partition_by": "group", "grants": [{"key": key, "rows": ["A"], "columns": ["*"]}]},
        files=[
            {"path": "open.txt", "content": b"open", "groups": ["A"]},
            {"path": "secret.html", "content": b"<!doctype html><p>secret</p>", "groups": ["A"], "lock": "pw"},
        ],
        locks=[{"id": "pw", "password": "open sesame", "iterations": 1000}],
        package={"entry": "open.txt"},
    )
    return key


class LockedFile(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="jazmin-locked-")
        self.path = os.path.join(self.dir, "locked.jzm")
        self.key = write_locked(self.path)
        self.reader = jazmin.open(self.path, key=self.key, access_state=False)

    def tearDown(self):
        self.reader.close()
        import shutil
        shutil.rmtree(self.dir, ignore_errors=True)

    def test_a_locked_file_is_403_before_any_header(self):
        handle = jazmin.file_handler(self.reader)
        get = handle("secret.html")
        self.assertEqual(get.status, 403)
        self.assertNotIn("etag", get.headers)
        self.assertNotIn("content-security-policy", get.headers)
        self.assertEqual(get.body(), b"File is locked")
        self.assertEqual(handle("secret.html", method="HEAD").status, 403)
        self.assertEqual(handle("open.txt").status, 200)
        # Once the reader unlocks the lock, the same handler serves the file (the lock state is read live).
        self.reader.unlock("pw", password="open sesame")
        self.assertEqual(handle("secret.html").status, 200)


class Wsgi(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="jazmin-wsgi-")
        self.path = os.path.join(self.dir, "files.jzm")
        self.key = jazmin.generate_key()
        self.big = big_bytes()
        jazmin.write(self.path, [{"name": "n", "type": "int"}], [{"n": 1}], key=self.key,
                     files=[{"path": "index.html", "content": b"<p>page</p>"},
                            {"path": "media/big file.bin", "content": self.big}],
                     package={"entry": "index.html"})
        self.reader = jazmin.open(self.path, key=self.key)

    def tearDown(self):
        self.reader.close()
        import shutil
        shutil.rmtree(self.dir, ignore_errors=True)

    def fallback(self):
        def app(environ, start_response):
            start_response("418 I'm a Teapot", [("content-type", "text/plain")])
            return [b"next"]
        return app

    def test_wsgi_serves_under_a_prefix_streams_ranges_and_passes_on(self):
        app = jazmin.serve_files(self.reader, prefix="/files/", fallback=self.fallback())
        status, _headers, body = wsgi_call(app, "/files/media/big%20file.bin")
        self.assertEqual((status, body), (200, self.big))
        status, headers, body = wsgi_call(app, "/files/media/big file.bin", headers={"range": "bytes=300000-300009"})
        self.assertEqual((status, body), (206, self.big[300000:300010]))
        self.assertEqual(headers["content-range"], "bytes 300000-300009/600000")
        status, _headers, body = wsgi_call(app, "/files/missing.txt")
        self.assertEqual((status, body), (418, b"next"))  # a 404 falls through to the fallback
        self.assertEqual(wsgi_call(app, "/elsewhere")[0], 418)  # outside the prefix
        head_status, _h, head_body = wsgi_call(app, "/files/media/big file.bin", method="HEAD")
        self.assertEqual((head_status, head_body), (200, b""))

    def test_wsgi_404_without_fallback(self):
        app = jazmin.serve_files(self.reader, prefix="/files/")
        self.assertEqual(wsgi_call(app, "/files/missing.txt")[0], 404)
        self.assertEqual(wsgi_call(app, "/elsewhere")[0], 404)


class Asgi(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="jazmin-asgi-")
        self.path = os.path.join(self.dir, "files.jzm")
        self.key = jazmin.generate_key()
        self.big = big_bytes()
        jazmin.write(self.path, [{"name": "n", "type": "int"}], [{"n": 1}], key=self.key,
                     files=[{"path": "index.html", "content": b"<p>page</p>"},
                            {"path": "media/big file.bin", "content": self.big}],
                     package={"entry": "index.html"})
        self.reader = jazmin.open(self.path, key=self.key)

    def tearDown(self):
        self.reader.close()
        import shutil
        shutil.rmtree(self.dir, ignore_errors=True)

    def fallback(self):
        async def app(scope, receive, send):
            await send({"type": "http.response.start", "status": 418, "headers": [(b"content-type", b"text/plain")]})
            await send({"type": "http.response.body", "body": b"next"})
        return app

    def test_asgi_serves_under_a_prefix_streams_ranges_and_passes_on(self):
        app = jazmin.serve_files_asgi(self.reader, prefix="/files/", fallback=self.fallback())
        status, _headers, body = asgi_call(app, "/files/media/big file.bin")
        self.assertEqual((status, body), (200, self.big))
        status, headers, body = asgi_call(app, "/files/media/big file.bin", headers={"range": "bytes=300000-300009"})
        self.assertEqual((status, body), (206, self.big[300000:300010]))
        self.assertEqual(headers["content-range"], "bytes 300000-300009/600000")
        self.assertEqual(asgi_call(app, "/files/missing.txt"), (418, {"content-type": "text/plain"}, b"next"))
        self.assertEqual(asgi_call(app, "/elsewhere")[0], 418)
        head_status, _h, head_body = asgi_call(app, "/files/media/big file.bin", method="HEAD")
        self.assertEqual((head_status, head_body), (200, b""))

    def test_asgi_404_without_fallback(self):
        app = jazmin.serve_files_asgi(self.reader, prefix="/files/")
        self.assertEqual(asgi_call(app, "/files/missing.txt")[0], 404)


if __name__ == "__main__":
    unittest.main()
