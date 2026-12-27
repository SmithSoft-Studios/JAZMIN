# The browser-free core of rendering a document (issue #569, the Python port of js/src/server.js). These helpers answer
# the page's window.jazmin from the file and settle its page settings; the Playwright orchestration that drives a real
# browser builds on them. Each mirrors the JavaScript library exactly, so both render a template the same way:
#   - encode_value: a value crossing into the page, by column type, as the JavaScript bridge sends it;
#   - template_query: jazmin.query(filter, {select, orderBy, reverse, offset, limit}), sorted as the viewer sorts;
#   - within: a filter and the filter it is limited to, both to match;
#   - normalize_pdf / check_page_settings: page settings a browser will take, or a JazminValidationError.
from __future__ import annotations

import base64
import json
import math
import re
from datetime import timezone
from decimal import Decimal
from functools import cmp_to_key
from typing import Any, Callable, Optional

from ._core import JazminValidationError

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


def encode_value(type: str, v: Any) -> Any:
    """A value crossing into the page by column type, as JSON: datetimes as ISO text, ints past 2^53 and non-finite
    floats as text, decimals as their canonical text, binary as base64 (mirrors js/src/server.js encodeValue)."""
    if v is None:
        return None
    if type == "datetime":
        # JavaScript's Date.toISOString(): UTC, always three-digit milliseconds, a trailing Z.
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
