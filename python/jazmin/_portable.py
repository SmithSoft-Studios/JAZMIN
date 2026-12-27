"""A portable copy of a .jzm for a page opened from disk (js/src/portable.js). A page opened from a file cannot read
a file beside it, but it can load a script: `portable_script` writes the file as a script that registers it, as
base64, in `globalThis.JazminScripts`, which the browser reader's `JazminBrowser.openScript()` opens. The file inside
is the file as it is (still encrypted); the page holds all of it in memory, so this is for small files. The
JavaScript library's `portableScript` and the .NET library's `JazminFile.PortableScript` write the same text."""

from __future__ import annotations

import base64 as _base64
import os
from typing import Optional, Union

from ._core import JazminValidationError

_MAGIC = b"JZM1"
_PREAMBLE_SIZE = 64
_SHORT = {'"': '\\"', "\\": "\\\\", "\b": "\\b", "\f": "\\f", "\n": "\\n", "\r": "\\r", "\t": "\\t"}


def _js_string(text: str) -> str:
    """Text quoted as JavaScript's `JSON.stringify` quotes it, so Python writes the same script as the JavaScript and
    .NET libraries: the short escapes for `" \\ \\b \\f \\n \\r \\t`, `\\uXXXX` for other control characters and for a
    lone surrogate (Python keeps a lone surrogate as a single code point, never a pair), every other character raw."""
    out = ['"']
    for ch in text:
        short = _SHORT.get(ch)
        if short is not None:
            out.append(short)
        else:
            code = ord(ch)
            if code < 0x20 or 0xD800 <= code <= 0xDFFF:
                out.append("\\u%04x" % code)
            else:
                out.append(ch)
    out.append('"')
    return "".join(out)
# The longest text V8 (Chrome, Edge, Node) holds: a larger file cannot be made into a script, nor loaded as one there.
# The same number the JavaScript and .NET libraries use (`buffer.constants.MAX_STRING_LENGTH` is 536_870_888).
MAX_SCRIPT_TEXT = 536_870_888 - 1024


def _jazmin_file(file: Union[str, "os.PathLike[str]", bytes, bytearray, memoryview], name: Optional[str]):
    """The bytes of a JAZMIN file (a path or bytes), checked, and the name it goes by."""
    if isinstance(file, (bytes, bytearray, memoryview)):
        data = bytes(file)
        file_name = name if name is not None else "file.jzm"
    else:
        with open(file, "rb") as handle:
            data = handle.read()
        file_name = name if name is not None else os.path.basename(os.fspath(file))
    if len(data) < _PREAMBLE_SIZE or data[:4] != _MAGIC:
        raise JazminValidationError("portable_script: not a JAZMIN file")
    return data, file_name


def portable_script(file: Union[str, "os.PathLike[str]", bytes, bytearray, memoryview], *,
                    name: Optional[str] = None) -> str:
    """The .jzm as a script, for a page opened from disk: it registers the file (as base64) under the script's own
    address in `globalThis.JazminScripts`, so a page can load several, and `JazminBrowser.openScript()` opens it.
    `file` is a path or the bytes of a .jzm; anything under 64 bytes or without the `JZM1` magic is refused. `name`
    names the file in the reader (default: the path's file name, or `file.jzm`). The text is byte-for-byte the
    JavaScript and .NET libraries'."""
    data, file_name = _jazmin_file(file, name)
    if (len(data) + 2) // 3 * 4 > MAX_SCRIPT_TEXT:  # the base64 length, == ceil(len/3)*4, as JavaScript computes it
        megabytes = int(len(data) / 1_048_576 + 0.5)  # Math.round: half up, as the JavaScript message rounds
        raise JazminValidationError(
            f"portable_script: {file_name} is {megabytes} MB, too large to load as a script in Chrome or Edge "
            f"(at most about 380 MB, and best under about 20 MB): open it from a picked file instead")
    quoted = _js_string(file_name)  # as JavaScript's JSON.stringify quotes it
    encoded = _base64.b64encode(data).decode("ascii")
    return (
        "/* A JAZMIN file as a script, for pages opened from disk: JazminBrowser.openScript() opens it. */\n"
        f"(function (scripts, script) {{ scripts[script ? script.src : {quoted}] = {{ name: {quoted}, "
        f'data: "{encoded}" }}; }})'
        "(globalThis.JazminScripts = globalThis.JazminScripts || {}, "
        "typeof document === \"undefined\" ? null : document.currentScript);\n"
    )
