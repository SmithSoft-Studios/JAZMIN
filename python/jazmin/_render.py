# The browser-free core of rendering a document (issue #569, the Python port of js/src/server.js). These helpers answer
# the page's window.jazmin from the file and settle its page settings; the Playwright orchestration that drives a real
# browser builds on them. Each mirrors the JavaScript library exactly, so both render a template the same way:
#   - encode_value: a value crossing into the page, by column type, as the JavaScript bridge sends it;
#   - template_query: jazmin.query(filter, {select, orderBy, reverse, offset, limit}), sorted as the viewer sorts;
#   - within: a filter and the filter it is limited to, both to match;
#   - normalize_pdf / check_page_settings: page settings a browser will take, or a JazminValidationError.
from __future__ import annotations

import base64
import importlib.resources
import json
import math
import re
import time
from functools import cmp_to_key
from typing import Any, Callable, Optional
from urllib.parse import quote, unquote, urlsplit

from ._core import JazminValidationError, Reader
from ._core import open as _open_file
from ._server import _is_https_origin, file_handler

# The origin a document has when rendered here: requests to it are answered from the file (.invalid never resolves).
ORIGIN = "https://jazmin.invalid"

# jazmin.rows() holds up to this many rows (as in the viewer); a larger table reads a page at a time with query().
TEMPLATE_ROWS = 20000
# A sorted query keeps offset + limit rows in memory.
SORT_KEEP = 100000
# Types that have an order, so orderBy can sort them.
ORDERED = frozenset({"bool", "int", "float", "decimal", "string", "datetime"})
# JavaScript's Number.MAX_SAFE_INTEGER: an int past this loses precision as a JSON number, so it crosses as a string.
_MAX_SAFE_INT = (1 << 53) - 1

_PDF_FORMATS = ["A0", "A1", "A2", "A3", "A4", "A5", "A6", "Letter", "Legal", "Tabloid", "Ledger"]
_CSS_LENGTH = re.compile(r"^(?:0|\d+(?:\.\d+)?(?:px|in|cm|mm))$")


def clean_origins(settings: dict) -> set:
    """A document's allowed origins, kept to clean https origins only (``_is_https_origin``), exactly as the document
    CSP (``document_policy``) and the JavaScript/.NET readers keep them. The returned set is both the rendered page's
    boot ``allowedOrigins`` and the render route interceptor's allow-list (the page's real network boundary), so a
    crafted or non-conformant file cannot widen either past what the CSP already permits."""
    return {o for o in (settings.get("allowedOrigins") or []) if _is_https_origin(o)}


def encode_value(type: str, v: Any) -> Any:
    """A value crossing into the page by column type, as JSON: datetimes as ISO text, ints past 2^53 and non-finite
    floats as text, decimals as their canonical text, binary as base64 (mirrors js/src/server.js encodeValue)."""
    if v is None:
        return None
    if type == "datetime":
        # JavaScript's Date.toISOString(): UTC, always three-digit milliseconds, a trailing Z.
        from datetime import timezone  # imported lazily: see tests/test_reader.py Imports
        dt = v.astimezone(timezone.utc)
        return dt.strftime("%Y-%m-%dT%H:%M:%S.") + f"{dt.microsecond // 1000:03d}Z"
    if type == "int":
        return v if -_MAX_SAFE_INT <= v <= _MAX_SAFE_INT else str(v)
    if type == "float":
        if math.isnan(v):
            return "NaN"
        if math.isinf(v):
            return "Infinity" if v > 0 else "-Infinity"
        return v
    if type == "decimal":
        # The reader gives a decimal as a Decimal of its canonical text; the page keeps it as that string.
        return str(v)
    if type == "binary":
        return base64.b64encode(v).decode("ascii")
    return v


def within(scope: Optional[dict], filter: Optional[dict]) -> Optional[dict]:
    """A filter, and the filter it is limited to (renderPdf's `filter`): both must match."""
    if scope:
        return {"and": [scope, filter]} if filter else scope
    return filter if filter is not None else None


def _compare_values(type: str, a: Any, b: Any) -> int:
    """Ascending order of a column's values, nulls first: decimals by value, dates by time, strings by UTF-16 code
    unit (as JavaScript compares them), NaN last. Returns -1, 0 or 1."""
    an = a is None
    bn = b is None
    if an or bn:
        return 0 if an and bn else (-1 if an else 1)
    if type == "float" and (math.isnan(a) or math.isnan(b)):
        return 0 if math.isnan(a) == math.isnan(b) else (1 if math.isnan(a) else -1)
    if type == "string":
        # JavaScript's < on strings compares UTF-16 code units; big-endian UTF-16 bytes compare the same way.
        a = a.encode("utf-16-be")
        b = b.encode("utf-16-be")
    return -1 if a < b else (1 if a > b else 0)


def template_query(
    reader: Any,
    filter: Optional[dict],
    *,
    select: Optional[list] = None,
    order_by: Optional[str] = None,
    reverse: bool = False,
    offset: int = 0,
    limit: int = 100,
) -> list:
    """jazmin.query(filter, {select, orderBy ('col' or '-col'), reverse, offset, limit}): a page, sorted keeping
    offset + limit rows; reverse without orderBy reads the file last first (mirrors js/src/server.js templateQuery)."""
    types = {c["name"]: c["type"] for c in reader.columns}

    def pick(row: dict) -> dict:
        return {s: row.get(s) for s in select} if select else row

    if order_by and reverse:
        raise JazminValidationError("orderBy and reverse go separately: reverse reads the file last first")
    if not order_by:
        return [pick(row) for row in reader.find(filter, select=select, offset=offset, limit=limit, reverse=bool(reverse))]
    descending = order_by.startswith("-")
    name = order_by[1:] if descending else order_by
    type = types.get(name)
    if type is None:
        raise JazminValidationError(f"orderBy: unknown column '{name}'")
    if type not in ORDERED:
        raise JazminValidationError(f"orderBy: column '{name}' ({type}) has no order")
    if offset + limit > SORT_KEEP:
        raise JazminValidationError(f"orderBy: a sorted query reads the first {SORT_KEEP} rows; narrow it with a filter")
    sign = -1 if descending else 1

    def order(x: tuple, y: tuple) -> int:
        # x and y are (row, seq); ties keep file order, even descending (as the JavaScript comparator does).
        return (sign * _compare_values(type, x[0].get(name), y[0].get(name))) or (x[1] - y[1])

    key = cmp_to_key(order)
    keep: list = []
    seq = 0
    bound = 2 * (offset + limit) + 1024
    for row in reader.find(filter):
        keep.append((row, seq))
        seq += 1
        if len(keep) >= bound:  # bounded memory: sort and drop all but the first offset + limit
            keep.sort(key=key)
            del keep[offset + limit:]
    keep.sort(key=key)
    return [pick(r) for r, _ in keep[offset: offset + limit]]


def normalize_pdf(pdf: Any, where: str = "package.pdf") -> dict:
    """Page settings checked as a writer checks package.pdf: a clean copy with only the settings browsers take, or a
    JazminValidationError (mirrors js/src/files.js normalizePdf)."""
    if pdf is None or not isinstance(pdf, dict):
        raise JazminValidationError(f"{where} must be an object")
    out: dict = {}
    for name, value in pdf.items():
        if name == "format":
            if value not in _PDF_FORMATS:
                raise JazminValidationError(f"{where}.format: '{value}' is not one of {', '.join(_PDF_FORMATS)}")
            out["format"] = value
        elif name in ("landscape", "printBackground", "preferCSSPageSize"):
            if not isinstance(value, bool):
                raise JazminValidationError(f"{where}.{name} must be true or false")
            out[name] = value
        elif name == "scale":
            if isinstance(value, bool) or not isinstance(value, (int, float)) or not (0.1 <= value <= 2):
                raise JazminValidationError(f"{where}.scale must be a number from 0.1 to 2")
            out["scale"] = value
        elif name == "margin":
            if value is None or not isinstance(value, dict):
                raise JazminValidationError(f"{where}.margin must be an object: {{ top, right, bottom, left }}")
            out["margin"] = {}
            for side, length in value.items():
                if side not in ("top", "right", "bottom", "left"):
                    raise JazminValidationError(f"{where}.margin: unknown side '{side}'")
                if not isinstance(length, str) or not _CSS_LENGTH.match(length):
                    raise JazminValidationError(
                        f"{where}.margin.{side}: '{length}' must be a length such as 12mm, 1cm, 0.5in or 20px"
                    )
                out["margin"][side] = length
        else:
            raise JazminValidationError(
                f"{where}: unknown setting '{name}' (format, landscape, margin, scale, printBackground, preferCSSPageSize)"
            )
    return out


def check_page_settings(settings: Any) -> dict:
    """Page settings checked as a writer checks package.pdf, for settings from untrusted places (a page's savePdf)
    before they reach a browser: a clean copy, or a JazminValidationError."""
    return normalize_pdf(settings, "Page settings")


def _row_encoder(reader: Any) -> Callable[[dict], dict]:
    """A function that encodes a row of `reader`'s table for the page (encode_value by column type)."""
    types = {c["name"]: c["type"] for c in reader.columns}
    return lambda row: {name: encode_value(types.get(name), value) for name, value in row.items()}


def document_tables(reader: Any, filter: Optional[dict], table_filters: Optional[dict], opened: list) -> dict:
    """The tables a document reads, by name: ``{name, reader, scope, row_count, refused}``. `filter` limits the
    document's own table and every other table it fits; `table_filters` gives a table its own ({'rates': None} reads
    it whole). With a filter, a table it doesn't fit and table_filters doesn't name is refused, so a document limited
    to one client's rows can't read anyone else's in another table. Mirrors js/src/server.js documentTables.

    Sub-readers opened here are appended to `opened`; the caller keeps them referenced for the render and must never
    close one (in this binding closing any reader of a file closes the whole file) — closing the owned main reader at
    the end releases them all."""
    names = reader.tables or [reader.name]
    if table_filters is not None and not isinstance(table_filters, dict):
        raise JazminValidationError("tableFilters: { tableName: filter or null }")
    for name in table_filters or {}:
        if name not in names:
            raise JazminValidationError(f"tableFilters: the file has no table '{name}'")
    tables: dict = {}
    for name in names:
        # The main table is the reader itself; another table opens a sub-reader (always a new object in this binding).
        r = reader if name == reader.name else reader.table(name)
        if r is not reader:
            opened.append(r)
        own = table_filters is not None and name in table_filters
        scope = (table_filters[name] or None) if own else filter
        refused = None
        row_count: Optional[int] = None
        if not scope:
            row_count = r.row_count
        else:
            try:
                row_count = r.count(scope)
            except JazminValidationError as error:
                if own or r is reader:
                    raise
                refused = (f"This document is limited to {json.dumps(filter)}, which doesn't fit table '{name}' "
                           f"({error}): give it a filter of its own (renderPdf tableFilters; null reads it whole)")
                scope = None
        tables[name] = {"name": name, "reader": r, "scope": scope, "row_count": row_count, "refused": refused}
    return tables


def build_boot(reader: Any, tables: dict, main: dict, allowed: list) -> dict:
    """The window.jazmin boot the page is given (mode 'print'), answered from the file. Mirrors the boot that
    js/src/server.js renderDocument builds; access is given camelCase (isOwner/online/expires) as the page reads it,
    from the reader's snake_case access."""
    scope = main["scope"]
    row_count = main["row_count"]
    encode = _row_encoder(main["reader"])
    access = reader.access
    rows = [encode(row) for row in main["reader"].find(scope)] if row_count is not None and row_count <= TEMPLATE_ROWS else None
    return {
        "origin": ORIGIN,
        "mode": "print",
        "filter": scope,
        "metadata": reader.metadata if reader.metadata is not None else None,
        "table": reader.name,
        "tables": [{"name": t["name"], "columns": t["reader"].columns,
                    "rowCount": None if t["refused"] else t["row_count"]} for t in tables.values()],
        "columns": reader.columns,
        "access": ({"isOwner": False, "online": access.get("online", False), "expires": access.get("expires")}
                   if access else None),
        "rowCount": row_count,
        "rows": rows,
        "paths": [f["path"] for f in reader.files],
        "allowedOrigins": list(allowed),
    }


def handle_call(text: str, reader: Any, tables: dict, main: dict, on_download: Optional[Callable[[dict], Any]]) -> str:
    """Answer one window.__jazminCall request (query, count, file, download) as JSON text {"result"} or {"error"},
    mirroring the handler in js/src/server.js renderDocument."""
    message = json.loads(text)
    kind = message.get("type")
    payload = message.get("payload") or {}

    def table_for(name: Any) -> dict:
        t = main if name is None else tables.get(str(name))
        if not t:
            raise JazminValidationError(f"The file has no table '{name}'")
        if t["refused"]:
            raise JazminValidationError(t["refused"])
        return t

    try:
        if kind == "query":
            options = payload.get("options") or {}
            t = table_for(options.get("table"))
            encode = _row_encoder(t["reader"])
            rows = template_query(
                t["reader"], within(t["scope"], payload.get("filter")),
                select=options.get("select"), order_by=options.get("orderBy"),
                reverse=options.get("reverse", False), offset=options.get("offset", 0),
                limit=options.get("limit", 100),
            )
            result: Any = [encode(row) for row in rows]
        elif kind == "count":
            t = table_for(payload.get("table"))
            result = t["reader"].count(within(t["scope"], payload.get("filter")) or None)
        elif kind == "file":
            info = next((f for f in reader.files if f["path"] == payload["path"]), None)
            result = {"type": (info["type"] if info else "") or "",
                      "bytes": base64.b64encode(reader.read_file(payload["path"])).decode("ascii")}
        elif kind == "download":
            if on_download:
                on_download({"filename": payload["filename"], "type": payload["type"],
                             "bytes": base64.b64decode(payload["bytes"])})
            result = True
        else:
            raise JazminValidationError(f"Unknown request '{kind}'")
        return json.dumps({"result": result})
    except Exception as error:  # noqa: BLE001 — any failure crosses back as {error}, as the JavaScript handler does
        return json.dumps({"error": str(error)})


# ---- rendering a document to PDF or an image, in a browser the caller supplies ------------------------------------

def _install_script(boot: dict) -> str:
    """The init script every new document gets: the shared window.jazmin source (installApi, read as text from the
    bundled document-api.js), a page-side __jazminReady so the render can wait for jazmin.ready(), and the call to
    install the API with this boot. __jazminCall is bound separately as a function the page can await."""
    source = (importlib.resources.files("jazmin") / "document-api.js").read_text(encoding="utf-8")
    source = source.replace("export function installApi", "function installApi", 1)
    return (f"{source}\n"
            "window.__jazminReady = (text) => { window.__jazminReadyInfo = text; };\n"
            f"installApi({json.dumps(boot)});\n")


def _answer(url: str, allowed: set, handle: Callable) -> Any:
    """What to do with a request the page makes: serve the package's files from the file, let its allowed origins (and
    data:/blob:) through, refuse everything else. Mirrors the router in js/src/server.js."""
    parts = urlsplit(url)
    if f"{parts.scheme}://{parts.netloc}" == ORIGIN:
        a = handle(parts.path, method="GET")
        headers = {k: v for k, v in a.headers.items() if k != "content-length"}  # the browser sets its own
        return {"status": a.status, "headers": headers, "body": a.body() if a.status == 200 else b""}
    if f"{parts.scheme}://{parts.netloc}" in allowed or parts.scheme in ("data", "blob"):
        return "continue"
    return "abort"


def _pdf_kwargs(pdf: dict) -> dict:
    """The page settings as Playwright's page.pdf takes them (its names are snake_case)."""
    names = {"printBackground": "print_background", "preferCSSPageSize": "prefer_css_page_size"}
    return {names.get(name, name): value for name, value in pdf.items()}


def _render_document(options: dict, what: str, capture: Callable) -> bytes:
    """Open a file's document in the caller's Playwright browser, hand the loaded page to `capture(tab, pdf)` (which
    makes the PDF or image), and return its bytes. The page gets the viewer's window.jazmin API (mode 'print'),
    answered from the file here and limited to `filter`; only the package's files and its allowed origins are
    reachable, and it runs in a context of its own, closed afterwards. Mirrors js/src/server.js renderDocument."""
    browser = options.get("browser")
    if browser is None or not hasattr(browser, "new_page"):
        raise JazminValidationError(f"{what} needs a Playwright browser")
    # Imported here, after the browser check: a caller with a browser has playwright; a caller with none never needs it.
    from playwright.sync_api import Error as PlaywrightError
    from playwright.sync_api import TimeoutError as PlaywrightTimeoutError
    pdf_defaults = options.get("pdf_defaults")
    defaults = {} if pdf_defaults is None else normalize_pdf(pdf_defaults, "pdf_defaults")
    file = options.get("file")
    own = not isinstance(file, Reader)
    reader = (_open_file(file, key=options.get("key"), password=options.get("password"),
                         unlock_token=options.get("unlock_token"), table=options.get("table"))
              if own else file)
    opened: list = []  # sub-readers kept alive for the render; never closed on their own (that closes the file)
    context = None
    tab = None
    try:
        settings = reader.package or {}
        page_path = options.get("entry") or settings.get("entry")
        if not page_path:
            raise JazminValidationError("The file has no document: give entry, or write it with package.entry")
        # No sandbox: the page has an origin of its own, so its own files load as its own.
        handle = file_handler(reader, origin=ORIGIN, sandbox=False)
        if handle(page_path, method="HEAD").status != 200:
            raise JazminValidationError(f"No page '{page_path}' is visible with this key")
        allowed = clean_origins(settings)
        tables = document_tables(reader, options.get("filter"), options.get("table_filters"), opened)
        main = tables[reader.name]
        boot = build_boot(reader, tables, main, allowed)

        # A context of its own (nothing shared) when the browser can make one (a Playwright Browser).
        make_context = getattr(browser, "new_context", None)
        context = make_context() if make_context else None
        tab = (context or browser).new_page()
        viewport = options.get("viewport")
        if viewport:
            tab.set_viewport_size(viewport)
        on_download = options.get("on_download")
        tab.expose_function("__jazminCall", lambda text: handle_call(text, reader, tables, main, on_download))
        tab.add_init_script(script=_install_script(boot))
        tab.route("**/*", lambda route: _route(route, allowed, handle, PlaywrightError))

        timeout = options.get("timeout", 30000)
        wait_for = options.get("wait_for", "ready")
        url = f"{ORIGIN}/" + "/".join(quote(seg) for seg in page_path.split("/"))
        deadline = time.monotonic() + timeout / 1000
        try:
            tab.goto(url, wait_until="load", timeout=timeout)
        except PlaywrightTimeoutError:
            raise JazminValidationError(f"The document did not load within {timeout} ms")
        if wait_for == "ready":
            left = max(1.0, (deadline - time.monotonic()) * 1000)
            try:
                tab.wait_for_function("() => window.__jazminReadyInfo !== undefined", timeout=left)
            except PlaywrightTimeoutError:
                raise JazminValidationError(
                    f"The document did not call jazmin.ready() within {timeout} ms "
                    "(for documents that don't, use waitFor='load')")
            info = json.loads(tab.evaluate("() => window.__jazminReadyInfo"))
        else:
            info = {}
        on_ready = options.get("on_ready")
        if on_ready:
            on_ready(info)

        # The final visible page after navigation, not just the requested entry.
        shown = unquote(urlsplit(tab.url).path[1:])
        shown_file = next((f for f in reader.files if f["path"] == shown), None)
        file_actions = (shown_file.get("actions") or {}) if shown_file else {}
        shown_page = None
        if shown_file:
            shown_page = next((p for p in (settings.get("pages") or []) if p.get("path") == shown), None) or shown_file.get("page")
        stored_pdf = (normalize_pdf(shown_page["pdf"], f"The stored page '{shown}'.pdf")
                      if what == "render_pdf" and shown_page and shown_page.get("pdf") is not None else {})
        from_page = tab.evaluate("() => (window[Symbol.for('jazmin.pagePdf')] ?? null)")
        pdf: dict = {}
        pdf.update(defaults)
        pdf.update(settings.get("pdf") or {})
        if isinstance(file_actions.get("pdf"), dict):
            pdf.update(file_actions["pdf"])
        pdf.update(stored_pdf)
        if from_page is not None:
            pdf.update(normalize_pdf(from_page, "The page's jazmin.setActions pdf"))
        return bytes(capture(tab, pdf))
    finally:
        if context is not None:
            context.close()
        elif tab is not None:
            tab.close()
        if own:
            reader.close()  # closes the file and every sub-reader in `opened` with it
        opened.clear()


def _route(route: Any, allowed: set, handle: Callable, playwright_error: type) -> None:
    a = _answer(route.request.url, allowed, handle)
    try:
        if a == "continue":
            route.continue_()
        elif a == "abort":
            route.abort("blockedbyclient")
        else:
            route.fulfill(status=a["status"], headers=a["headers"], body=a["body"])
    except playwright_error:
        pass  # the page navigated or closed before the route was handled; nothing to answer


def render_pdf(
    file: Any,
    *,
    browser: Any,
    key: Optional[str] = None,
    password: Optional[str] = None,
    unlock_token: Optional[str] = None,
    table: Optional[str] = None,
    entry: Optional[str] = None,
    filter: Optional[dict] = None,
    table_filters: Optional[dict] = None,
    pdf_defaults: Optional[dict] = None,
    pdf: Optional[dict] = None,
    wait_for: str = "ready",
    timeout: int = 30000,
    on_ready: Optional[Callable[[dict], Any]] = None,
    on_download: Optional[Callable[[dict], Any]] = None,
) -> bytes:
    """Render a file's document (its package entry page, or `entry`) to PDF in a Playwright browser (Chromium) you
    supply, as `renderPdf` does in JavaScript, and return the PDF bytes. The page gets the viewer's window.jazmin API
    (jazmin.mode 'print'), answered from the file here; only the package's files and its allowed origins are
    reachable, and it runs in a context of its own, closed afterwards. Resolves when the document calls
    jazmin.ready() (or, with wait_for='load', when it has loaded).

    `file` is a path, bytes or an open Reader; `key`/`password`/`unlock_token`/`table` open it when it is not a
    Reader. `filter` limits the document to those rows (jazmin.filter), in each other table it fits; `table_filters`
    ({table: filter or None}) gives another table its own. `pdf_defaults` are page settings for documents that set
    none; `pdf` is the browser's own PDF options, applied last. Page settings, each over the ones before: A4 with
    backgrounds; pdf_defaults; the package's; the page's file's; the stored page's; the page's own
    (jazmin.setActions pdf); `pdf`."""
    options = dict(file=file, browser=browser, key=key, password=password, unlock_token=unlock_token, table=table,
                   entry=entry, filter=filter, table_filters=table_filters, pdf_defaults=pdf_defaults,
                   wait_for=wait_for, timeout=timeout, on_ready=on_ready, on_download=on_download)

    def capture(tab: Any, settled: dict) -> bytes:
        return tab.pdf(**_pdf_kwargs({"format": "A4", "printBackground": True, **settled, **(pdf or {})}))

    return _render_document(options, "render_pdf", capture)


def render_image(
    file: Any,
    *,
    browser: Any,
    key: Optional[str] = None,
    password: Optional[str] = None,
    unlock_token: Optional[str] = None,
    table: Optional[str] = None,
    entry: Optional[str] = None,
    filter: Optional[dict] = None,
    table_filters: Optional[dict] = None,
    viewport: Optional[dict] = None,
    image: Optional[dict] = None,
    wait_for: str = "ready",
    timeout: int = 30000,
    on_ready: Optional[Callable[[dict], Any]] = None,
    on_download: Optional[Callable[[dict], Any]] = None,
) -> bytes:
    """Render a file's document to an image (PNG by default), as render_pdf renders it to PDF: the whole page, at
    `viewport` ({'width', 'height'}; default 1200 x 800 CSS pixels). `image` is the browser's screenshot options
    (type 'png' or 'jpeg', quality, full_page (default True), scale). Other arguments are render_pdf's."""
    options = dict(file=file, browser=browser, key=key, password=password, unlock_token=unlock_token, table=table,
                   entry=entry, filter=filter, table_filters=table_filters,
                   viewport=viewport or {"width": 1200, "height": 800}, wait_for=wait_for, timeout=timeout,
                   on_ready=on_ready, on_download=on_download)

    def capture(tab: Any, settled: dict) -> bytes:
        shot = {"type": "png", "fullPage": True, **(image or {})}
        return tab.screenshot(**{("full_page" if name == "fullPage" else name): value for name, value in shot.items()})

    return _render_document(options, "render_image", capture)
