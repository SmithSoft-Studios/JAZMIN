# The browser-free core of rendering a document (issue #569, the Python port of js/src/server.js). These helpers answer
# the page's window.jazmin from the file and settle its page settings; the Playwright orchestration that drives a real
# browser builds on them. Each mirrors the JavaScript library exactly, so both render a template the same way:
#   - encode_value: a value crossing into the page, by column type, as the JavaScript bridge sends it;
#   - template_query: jazmin.query(filter, {select, orderBy, reverse, offset, limit}), sorted as the viewer sorts;
#   - within: a filter and the filter it is limited to, both to match;
#   - normalize_pdf / check_page_settings: page settings a browser will take, or a JazminValidationError.
from __future__ import annotations

import base64
import math
import re
from datetime import timezone
from decimal import Decimal
from functools import cmp_to_key
from typing import Any, Optional

from ._core import JazminValidationError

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
