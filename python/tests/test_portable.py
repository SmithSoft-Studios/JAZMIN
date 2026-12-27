"""A .jzm as a portable script (jazmin.portable_script), held to the same text as the JavaScript library
(js/src/portable.js, js/test/portable.test.js) and .NET (JazminFile.PortableScript).

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import base64
import unittest
from pathlib import Path

import jazmin
import jazmin._portable as _portable

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
KEY_FILE = FIXTURES / "js-key.jzm"

HEAD = "/* A JAZMIN file as a script, for pages opened from disk: JazminBrowser.openScript() opens it. */\n"
TAIL = (' }; })(globalThis.JazminScripts = globalThis.JazminScripts || {}, '
        'typeof document === "undefined" ? null : document.currentScript);\n')


def expected(data: bytes, quoted: str) -> str:
    b64 = base64.b64encode(data).decode("ascii")
    return (HEAD + f'(function (scripts, script) {{ scripts[script ? script.src : {quoted}] = '
            f'{{ name: {quoted}, data: "{b64}"' + TAIL)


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
