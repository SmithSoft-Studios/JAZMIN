"""JSON (spec 10.1) from Python, against the shared vectors (spec/conformance/json.json), which hold the JavaScript
library's answers: the columns and rows that JSON gives, and what is refused.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import os
import tempfile
import unittest
from pathlib import Path

import jazmin

SPEC = Path(__file__).resolve().parents[2] / "spec"
FIXTURES = SPEC / "fixtures"
VECTORS = json.loads((SPEC / "conformance" / "json.json").read_text(encoding="utf-8"))


class Json(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.out = os.path.join(self.folder.name, "out.jzm")

    def path(self, name):
        return os.path.join(self.folder.name, name)

    def options(self, entry):
        options = {}
        if "detectDates" in entry:
            options["detect_dates"] = entry["detectDates"]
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

    def test_json_gives_the_columns_and_rows_the_other_libraries_read(self):
        self.assertGreaterEqual(len(VECTORS["reads"]), 17)
        # `bytes`: the bytes of files, as hex. A file is UTF-8 text, and one with bytes that are not is refused.
        self.assertGreaterEqual(len(VECTORS["bytes"]), 150)
        self.assertGreaterEqual(sum(entry.get("error") == "JSON is not UTF-8 text" for entry in VECTORS["bytes"]), 150)
        for entry in VECTORS["reads"] + VECTORS["bytes"]:
            expected = {name: entry[name] for name in ("columns", "rows", "written", "error") if name in entry}
            if "error" in expected:
                expected = {"error": expected["error"]}
            options = self.options(entry)
            if "json" in entry:
                with self.subTest(entry["name"], source="text"):
                    self.assertEqual(self.answer(entry, lambda: jazmin.from_json(entry["json"], self.out, **options)), expected)
            data = bytes.fromhex(entry["hex"]) if "hex" in entry else entry["json"].encode("utf-8")
            with self.subTest(entry["name"], source="bytes"):
                self.assertEqual(self.answer(entry, lambda: jazmin.from_json(data, self.out, **options)), expected)
            with self.subTest(entry["name"], source="file"):
                source = Path(self.path("in.json"))
                source.write_bytes(data)
                self.assertEqual(self.answer(entry, lambda: jazmin.import_json_file(source, self.out, **options)), expected)
            if "error" in expected:
                self.assertFalse(os.path.exists(self.out), entry["name"])
            else:
                os.remove(self.out)

    def test_the_file_made_takes_the_writer_s_options(self):
        key = jazmin.generate_key()
        rows = jazmin.from_json(
            '[{"id":1,"name":"Ann"},{"id":2,"name":"Bob"},{"id":3,"name":"Cy"}]',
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
            jazmin.from_json('[{"id":"x"}]', self.out, columns=[{"name": "id", "type": "int"}])
        self.assertFalse(os.path.exists(self.out))
        # Bytes that are not UTF-8 are refused in the words every library uses.
        with self.assertRaises(jazmin.JazminValidationError) as refused:
            jazmin.from_json(b'[{"a":"x\xe9y"}]', self.out)
        self.assertEqual(str(refused.exception), "JSON is not UTF-8 text")
        self.assertFalse(os.path.exists(self.out))
        with self.assertRaises(FileNotFoundError):
            jazmin.import_json_file(self.path("none.json"), self.out)
        with self.assertRaises(TypeError):
            jazmin.from_json(12, self.out)

    def test_import_file_reads_both_forms(self):
        # An array and JSON Lines give the same table.
        array = self.path("a.json")
        Path(array).write_text('[{"id":1,"name":"Ann"},{"id":2,"name":"Bob"}]', encoding="utf-8")
        lines = self.path("l.json")
        Path(lines).write_text('{"id":1,"name":"Ann"}\n{"id":2,"name":"Bob"}\n', encoding="utf-8")
        self.assertEqual(jazmin.import_json_file(array, self.out), 2)
        with jazmin.open(self.out) as reader:
            from_array = reader.to_csv()
        os.remove(self.out)
        self.assertEqual(jazmin.import_json_file(lines, self.out), 2)
        with jazmin.open(self.out) as reader:
            self.assertEqual(reader.to_csv(), from_array)


if __name__ == "__main__":
    unittest.main()
