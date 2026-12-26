"""XML (spec 10.3) from Python, against the shared vectors (spec/conformance/xml.json), which hold the JavaScript
library's answers: the columns and rows that XML gives, and what is refused.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import os
import tempfile
import unittest
from pathlib import Path

import jazmin

SPEC = Path(__file__).resolve().parents[2] / "spec"
VECTORS = json.loads((SPEC / "conformance" / "xml.json").read_text(encoding="utf-8"))


class Xml(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.out = os.path.join(self.folder.name, "out.jzm")

    def path(self, name):
        return os.path.join(self.folder.name, name)

    def options(self, entry):
        options = {}
        if "inferTypes" in entry:
            options["infer_types"] = entry["inferTypes"]
        if entry["name"].startswith("columns given"):
            # The entry's `columns` are both the ones given (with their nullability) and the answer's.
            options["columns"] = entry["columns"]
        return options

    def answer(self, entry, read):
        """What `read` (which makes self.out) gives for an entry, in the entry's own form."""
        try:
            rows = read()
        except jazmin.JazminValidationError as error:
            return {"error": str(error)}
        with jazmin.open(self.out) as reader:
            columns = [{"name": c["name"], "type": c["type"], "nullable": c["nullable"]} for c in reader.columns]
            self.assertEqual(rows, reader.row_count)
            return {"columns": columns, "rows": rows, "written": reader.to_csv()}

    def check(self, entry, read):
        """Compares `read`'s answer to the entry: an exact error, any refusal, or the columns/rows/CSV."""
        if entry.get("refused") is True:
            # Every library refuses it, each in the words of its own parser, so only that it is refused is checked.
            with self.assertRaises(jazmin.JazminValidationError):
                read()
            self.assertFalse(os.path.exists(self.out), entry["name"])
            return
        if "error" in entry:
            self.assertEqual(self.answer(entry, read), {"error": entry["error"]})
            self.assertFalse(os.path.exists(self.out), entry["name"])
            return
        expected = {name: entry[name] for name in ("columns", "rows", "written")}
        self.assertEqual(self.answer(entry, read), expected)
        os.remove(self.out)

    def test_xml_gives_the_columns_and_rows_the_other_libraries_read(self):
        self.assertGreaterEqual(len(VECTORS["reads"]), 487)
        # `bytes`: the bytes of files, as hex. A file is UTF-8 text, and one with bytes that are not is refused.
        self.assertGreaterEqual(len(VECTORS["bytes"]), 98)
        self.assertGreaterEqual(sum(e.get("error") == "XML is not UTF-8 text" for e in VECTORS["bytes"]), 83)
        for entry in VECTORS["reads"]:
            options = self.options(entry)
            with self.subTest(entry["name"], source="text"):
                self.check(entry, lambda: jazmin.from_xml(entry["xml"], self.out, **options))
            data = entry["xml"].encode("utf-8")
            with self.subTest(entry["name"], source="bytes"):
                self.check(entry, lambda: jazmin.from_xml(data, self.out, **options))
            with self.subTest(entry["name"], source="file"):
                source = Path(self.path("in.xml"))
                source.write_bytes(data)
                self.check(entry, lambda: jazmin.import_xml_file(source, self.out, **options))
        for entry in VECTORS["bytes"]:
            data = bytes.fromhex(entry["hex"])
            options = self.options(entry)
            with self.subTest(entry["name"], source="bytes"):
                self.check(entry, lambda: jazmin.from_xml(data, self.out, **options))
            with self.subTest(entry["name"], source="file"):
                source = Path(self.path("in.xml"))
                source.write_bytes(data)
                self.check(entry, lambda: jazmin.import_xml_file(source, self.out, **options))

    def test_the_file_made_takes_the_writer_s_options(self):
        key = jazmin.generate_key()
        rows = jazmin.from_xml(
            "<jazmin><row><id>1</id><name>Ann</name></row>"
            "<row><id>2</id><name>Bob</name></row><row><id>3</id><name>Cy</name></row></jazmin>",
            self.out,
            key=key,
            indexes=[("name", "sorted")],
            sorted_by=["id"],
        )
        self.assertEqual(rows, 3)
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(self.out)
        with jazmin.open(self.out, key=key) as reader:
            self.assertEqual([i["column"] for i in reader.indexes], ["name"])
            self.assertEqual(reader.sorted_by, ["id"])
            self.assertEqual(list(reader.find({"id": 2})), [{"id": 2, "name": "Bob"}])

    def test_what_is_refused_leaves_no_file(self):
        # A column given, a value that is not of its type: refused by row and column, no file left.
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.from_xml("<jazmin><row><id>x</id></row></jazmin>", self.out, columns=[{"name": "id", "type": "int"}])
        self.assertFalse(os.path.exists(self.out))
        # Bytes that are not UTF-8 are refused in the words every library uses.
        with self.assertRaises(jazmin.JazminValidationError) as refused:
            jazmin.from_xml(b"<jazmin><row><a>x\xe9y</a></row></jazmin>", self.out)
        self.assertEqual(str(refused.exception), "XML is not UTF-8 text")
        self.assertFalse(os.path.exists(self.out))
        # A document type declaration is refused.
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.from_xml("<!DOCTYPE jazmin><jazmin><row><id>1</id></row></jazmin>", self.out)
        self.assertFalse(os.path.exists(self.out))
        with self.assertRaises(FileNotFoundError):
            jazmin.import_xml_file(self.path("none.xml"), self.out)
        with self.assertRaises(TypeError):
            jazmin.from_xml(12, self.out)


if __name__ == "__main__":
    unittest.main()
