"""A portable copy of a .jzm for a page opened from disk (js/src/portable.js). Two shapes:

`portable_html` writes the whole web viewer as one HTML file with the .jzm inside, as the viewer's "Save as HTML"
makes it: opened in a browser from disk, offline, it shows the file as the viewer does and asks for its key. The
viewer's own styles and scripts go inline (read from the viewer assets bundled in the package, byte-for-byte the
canonical `js/viewer/` and built `js/browser/jazmin-browser-*.js` files), and the file is embedded as base64.

`portable_script` writes the file as a script that registers it, as base64, in `globalThis.JazminScripts`, which the
browser reader's `JazminBrowser.openScript()` opens: a page opened from disk cannot read a file beside it, but it can
load a script. The file inside is the file as it is (still encrypted); the page holds all of it in memory.

Both produce byte-for-byte the text the JavaScript library's `portableHtml`/`portableScript` and the .NET library's
`JazminFile.PortableHtml`/`PortableScript` write for the same input and name."""

from __future__ import annotations

import base64 as _base64
import importlib.resources
import os
import re
from typing import Optional, Union

from ._core import JazminValidationError

_MAGIC = b"JZM1"
_PREAMBLE_SIZE = 64
_SHORT = {'"': '\\"', "\\": "\\\\", "\b": "\\b", "\f": "\\f", "\n": "\\n", "\r": "\\r", "\t": "\\t"}

# The browser reader's add-ons the viewer loads when first needed (viewer.js, addOn): a copy opens offline, so they go
# inline after the core, as the viewer's own Save as HTML puts them. Keep in step with js/src/portable.js READER_ADD_ONS.
_READER_ADD_ONS = ("shapes", "writer", "publisher")


def _viewer_asset(relative: str) -> str:
    """One of the viewer assets bundled in the package, as text. `relative` is a path as it appears in the viewer's
    index.html, resolved against the bundled `viewer/` directory (so `../browser/x.js` reaches the bundled `browser/`
    directory), mirroring js/src/portable.js `read`."""
    base = os.fspath(importlib.resources.files("jazmin") / "viewer")
    path = os.path.normpath(os.path.join(base, relative))
    # newline="" preserves the file's own CRLF/LF verbatim, exactly as node's fs.readFileSync(..., 'utf8') does, so the
    # output matches the JavaScript library's byte-for-byte on every platform (text mode would translate CRLF to LF).
    with open(path, "r", encoding="utf-8", newline="") as handle:
        return handle.read()


def _attribute(text: str) -> str:
    """Text for an HTML attribute value, escaped as js/src/portable.js `attribute` escapes it: & " < only."""
    return text.replace("&", "&amp;").replace('"', "&quot;").replace("<", "&lt;")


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


def _jazmin_file(file: Union[str, "os.PathLike[str]", bytes, bytearray, memoryview], name: Optional[str],
                 what: str = "portable_script"):
    """The bytes of a JAZMIN file (a path or bytes), checked, and the name it goes by."""
    if isinstance(file, (bytes, bytearray, memoryview)):
        data = bytes(file)
        file_name = name if name is not None else "file.jzm"
    else:
        with open(file, "rb") as handle:
            data = handle.read()
        file_name = name if name is not None else os.path.basename(os.fspath(file))
    if len(data) < _PREAMBLE_SIZE or data[:4] != _MAGIC:
        raise JazminValidationError(f"{what}: not a JAZMIN file")
    return data, file_name


def portable_html(file: Union[str, "os.PathLike[str]", bytes, bytearray, memoryview], *,
                  name: Optional[str] = None) -> str:
    """The web viewer as one HTML file with `file` (a path, or the bytes of a .jzm) inside: its styles and scripts
    inline, and the file as base64, which the viewer opens when the page loads, as the viewer's "Save as HTML" makes
    it. Opened from disk, offline, it shows the file as the viewer does and asks for its key; the file inside is the
    encrypted file as it is. `file` is a path or the bytes of a .jzm; anything under 64 bytes or without the `JZM1`
    magic is refused. `name` names the file in the viewer (default: the path's file name, or `file.jzm`). The text is
    byte-for-byte the JavaScript library's `portableHtml` and the .NET library's `JazminFile.PortableHtml`."""
    data, file_name = _jazmin_file(file, name, "portable_html")
    html = _viewer_asset("index.html")

    # Styles and scripts inline (as the viewer's Save as HTML), so the page needs nothing beside it.
    def inline_css(match: "re.Match[str]") -> str:
        return f'<style data-jz-inline="css">{_viewer_asset(match.group(1))}</style>'

    html = re.sub(r'<link rel="stylesheet" href="([^"]+)" data-jz-inline="css">', inline_css, html, count=1)

    def inline(kind: str, src: str) -> str:
        body = re.sub(r"</script", lambda _m: "<\\/script", _viewer_asset(src), flags=re.IGNORECASE)
        return f'<script data-jz-inline="{kind}">{body}</script>'

    def inline_script(match: "re.Match[str]") -> str:
        src, kind = match.group(1), match.group(2)
        if kind != "reader" or not src.endswith("jazmin-browser-core.js"):
            return inline(kind, src)
        parts = [inline(kind, src)]
        for add_on in _READER_ADD_ONS:
            parts.append(inline(f"reader-{add_on}", re.sub(r"core\.js$", f"{add_on}.js", src)))
        return "\n".join(parts)

    html = re.sub(r'<script src="([^"]+)" data-jz-inline="(\w+)"></script>', inline_script, html)
    html = re.sub(r'<link rel="(?:manifest|icon)"[^>]*>\r?\n?', "", html)  # an installed app's: not for a copy
    embedded = (f'<script id="jz-embedded" type="application/octet-stream" data-name="{_attribute(file_name)}">'
                f'{_base64.b64encode(data).decode("ascii")}</script>')
    return re.sub(r"<body([^>]*)>", lambda m: f"{m.group(0)}\n{embedded}", html, count=1)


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
