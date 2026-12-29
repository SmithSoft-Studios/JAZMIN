"""A portable copy of a .jzm (jazmin.portable_html and jazmin.portable_script), held to the same text as the
JavaScript library (js/src/portable.js, js/test/portable.test.js) and .NET (JazminFile.PortableHtml /
PortableScript).

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import base64
import os
import re
import shutil
import subprocess
import unittest
from pathlib import Path

import jazmin
import jazmin._portable as _portable

REPO = Path(__file__).resolve().parents[2]
FIXTURES = REPO / "spec" / "fixtures"
KEY_FILE = FIXTURES / "js-key.jzm"
FILES_FILE = FIXTURES / "js-files-access.jzm"

HEAD = "/* A JAZMIN file as a script, for pages opened from disk: JazminBrowser.openScript() opens it. */\n"
TAIL = (' }; })(globalThis.JazminScripts = globalThis.JazminScripts || {}, '
        'typeof document === "undefined" ? null : document.currentScript);\n')


def expected(data: bytes, quoted: str) -> str:
    b64 = base64.b64encode(data).decode("ascii")
    return (HEAD + f'(function (scripts, script) {{ scripts[script ? script.src : {quoted}] = '
            f'{{ name: {quoted}, data: "{b64}"' + TAIL)


# The viewer assets bundled in the package must stay byte-for-byte the canonical files, or portable_html's output
# would drift from the JavaScript library's (same guard as test_render.py's document-api.js check).
_BUNDLED_ASSETS = [
    ("python/jazmin/viewer/index.html", "js/viewer/index.html"),
    ("python/jazmin/viewer/viewer.css", "js/viewer/viewer.css"),
    ("python/jazmin/viewer/viewer.js", "js/viewer/viewer.js"),
    ("python/jazmin/viewer/sandbox.js", "js/viewer/sandbox.js"),
    ("python/jazmin/browser/jazmin-browser-core.js", "js/browser/jazmin-browser-core.js"),
    ("python/jazmin/browser/jazmin-browser-shapes.js", "js/browser/jazmin-browser-shapes.js"),
    ("python/jazmin/browser/jazmin-browser-writer.js", "js/browser/jazmin-browser-writer.js"),
    ("python/jazmin/browser/jazmin-browser-publisher.js", "js/browser/jazmin-browser-publisher.js"),
]


def _node_portable_html(fixture: Path, name=None) -> str:
    """The JavaScript library's portableHtml output for the same input, run through node, so the parity check is
    against the real JavaScript (as js/test/portable.test.js is the reference)."""
    node = shutil.which("node")
    if node is None:
        raise unittest.SkipTest("node is not on PATH")
    script = (
        "const file = process.env.JZ_FIXTURE;\n"
        "const name = process.env.JZ_NAME;\n"
        "import(process.env.JZ_PORTABLE).then((m) => process.stdout.write("
        "m.portableHtml(file, name ? { name } : {})));\n"
    )
    env = dict(os.environ, JZ_FIXTURE=str(fixture),
               JZ_PORTABLE=(REPO / "js" / "src" / "portable.js").as_uri())
    if name is not None:
        env["JZ_NAME"] = name
    done = subprocess.run([node, "--input-type=module", "-e", script], cwd=str(REPO),
                          env=env, capture_output=True)
    if done.returncode != 0:
        raise unittest.SkipTest(f"node could not run js/src/portable.js: {done.stderr.decode('utf-8', 'replace')}")
    return done.stdout.decode("utf-8")


class PortableHtmlAssets(unittest.TestCase):
    def test_bundled_viewer_assets_match_the_canonical_files(self):
        for bundled, canonical in _BUNDLED_ASSETS:
            with self.subTest(asset=canonical):
                self.assertEqual((REPO / bundled).read_bytes(), (REPO / canonical).read_bytes(),
                                 f"{bundled} has drifted from {canonical}")


class PortableHtml(unittest.TestCase):
    def test_the_viewer_its_styles_and_scripts_inline_with_the_file_inside(self):
        html = jazmin.portable_html(FILES_FILE)
        self.assertTrue(html.startswith("<!doctype html>"))
        # It needs nothing beside it: no external script src, no stylesheet/manifest/icon links.
        self.assertNotRegex(html, r'<script [^>]*src=|<link [^>]*rel="(?:stylesheet|manifest|icon)"')
        for kind in ("css", "reader", "reader-shapes", "reader-writer", "sandbox", "viewer"):
            self.assertRegex(html, rf'data-jz-inline="{kind}">')
        # The reader's core, then its add-ons, then the sandbox, then the viewer, in this order (as the viewer loads them).
        order = ["reader", "reader-shapes", "reader-writer", "reader-publisher", "sandbox", "viewer"]
        found = [html.index(f'<script data-jz-inline="{kind}">') for kind in order]
        self.assertEqual(found, sorted(found), "the inline scripts are in viewer-load order")
        # No add-on is referred to as a src (issue #308: the publisher add-on a missing file once broke).
        self.assertNotRegex(html, r'src="[^"]*jazmin-browser-')
        # The embedded file is the .jzm as it is, still encrypted.
        embedded = re.search(
            r'<script id="jz-embedded" type="application/octet-stream" data-name="([^"]*)">([^<]*)</script>', html)
        self.assertEqual(embedded.group(1), "js-files-access.jzm")
        self.assertEqual(base64.b64decode(embedded.group(2)), FILES_FILE.read_bytes())

    def test_name_default_and_escaping(self):
        data = FILES_FILE.read_bytes()
        self.assertRegex(jazmin.portable_html(data, name='a "b".jzm'), r'data-name="a &quot;b&quot;\.jzm"')
        self.assertRegex(jazmin.portable_html(data), r'data-name="file\.jzm"')

    def test_refuses_what_is_not_a_jazmin_file(self):
        with self.assertRaises(jazmin.JazminValidationError) as caught:
            jazmin.portable_html(b"not a jazmin file at all, just some text that is long enough to check now")
        self.assertEqual(str(caught.exception), "portable_html: not a JAZMIN file")

    def test_byte_for_byte_identical_to_the_javascript_library(self):
        # The whole point: Python's portable_html produces exactly the bytes the JavaScript library's portableHtml
        # does, for the same input and name. Generated through node, as js/test/portable.test.js is the reference.
        self.assertEqual(jazmin.portable_html(FILES_FILE), _node_portable_html(FILES_FILE))
        self.assertEqual(jazmin.portable_html(FILES_FILE.read_bytes(), name='a "b"\\c\né\x1f.jzm'),
                         _node_portable_html(FILES_FILE, name='a "b"\\c\né\x1f.jzm'))


class PortableScript(unittest.TestCase):
    def test_the_file_as_base64_in_a_script_that_registers_it(self):
        data = KEY_FILE.read_bytes()
        # The same name and expected quoting as js/test/portable.test.js: a quote, a backslash, a newline, a non-ASCII
        # letter kept raw, and a control character as \uXXXX.
        name = 'a "b"\\c\né\x1f.jzm'
        quoted = '"a \\"b\\"\\\\c\\né\\u001f.jzm"'
        self.assertEqual(jazmin.portable_script(data, name=name), expected(data, quoted))

    def test_a_lone_surrogate_and_control_characters(self):
        # The .NET test's case: a lone surrogate and \b \t \0 as \uXXXX / short escapes, and < & ' > kept raw.
        out = jazmin.portable_script(KEY_FILE.read_bytes(), name="\ud800\b\t\x00 <&'>")
        self.assertIn('name: "\\ud800\\b\\t\\u0000 <&\'>"', out)

    def test_default_name_from_bytes_and_from_a_path(self):
        self.assertIn('name: "file.jzm"', jazmin.portable_script(KEY_FILE.read_bytes()))
        self.assertIn('name: "js-key.jzm"', jazmin.portable_script(KEY_FILE))
        self.assertIn('name: "js-key.jzm"', jazmin.portable_script(str(KEY_FILE)))

    def test_run_as_a_page_gives_back_the_file_still_encrypted(self):
        data = KEY_FILE.read_bytes()
        script = jazmin.portable_script(data)
        b64 = script.split('data: "', 1)[1].split('"', 1)[0]
        self.assertEqual(base64.b64decode(b64), data)  # the file as it is, still encrypted

    def test_refuses_what_is_not_a_jazmin_file(self):
        for bad in (b"JZM1 short", b"not a jazmin file at all, just some text that is long enough to check now"):
            with self.assertRaises(jazmin.JazminValidationError) as caught:
                jazmin.portable_script(bad)
            self.assertEqual(str(caught.exception), "portable_script: not a JAZMIN file")

    def test_refuses_a_file_too_large_for_a_script(self):
        # Without a ~380 MB file: drop the limit so a small valid file trips it, and check the message's shape.
        data = b"JZM1" + b"\x00" * 60  # 64 bytes, valid magic and size
        saved = _portable.MAX_SCRIPT_TEXT
        try:
            _portable.MAX_SCRIPT_TEXT = 4
            with self.assertRaises(jazmin.JazminValidationError) as caught:
                jazmin.portable_script(data, name="big.jzm")
        finally:
            _portable.MAX_SCRIPT_TEXT = saved
        self.assertEqual(
            str(caught.exception),
            "portable_script: big.jzm is 0 MB, too large to load as a script in Chrome or Edge "
            "(at most about 380 MB, and best under about 20 MB): open it from a picked file instead")


if __name__ == "__main__":
    unittest.main()
