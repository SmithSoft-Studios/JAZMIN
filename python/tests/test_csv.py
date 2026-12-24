"""CSV (spec 10.2) from Python, against the shared vectors (spec/conformance/csv.json), which hold the JavaScript
library's answers: the columns and rows that CSV text gives, what is refused, and the CSV text that files give.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import os
import tempfile
import unittest
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path

import jazmin

SPEC = Path(__file__).resolve().parents[2] / "spec"
FIXTURES = SPEC / "fixtures"
VECTORS = json.loads((SPEC / "conformance" / "csv.json").read_text(encoding="utf-8"))


class Csv(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.out = os.path.join(self.folder.name, "out.jzm")

    def path(self, name):
        return os.path.join(self.folder.name, name)

    def options(self, entry):
        options = {}
        if "delimiter" in entry:
            options["delimiter"] = entry["delimiter"]
        if "inferTypes" in entry:
            options["infer_types"] = entry["inferTypes"]
        if entry["name"].startswith("columns given"):
            given = entry["columns"]
            if "written" in entry:  # the answer's columns are the ones given, each nullable
                given = [{"name": c["name"], "type": c["type"]} for c in given]
            options["columns"] = given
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

    def test_csv_text_gives_the_columns_and_rows_the_other_libraries_read(self):
        self.assertGreaterEqual(len(VECTORS["reads"]), 161)
        # `bytes`: the bytes of files, as hex. A file is UTF-8 text, and one with bytes that are not is refused.
        self.assertGreaterEqual(len(VECTORS["bytes"]), 109)
        self.assertGreaterEqual(sum(entry.get("error") == "CSV is not UTF-8 text" for entry in VECTORS["bytes"]), 94)
        for entry in VECTORS["reads"] + VECTORS["bytes"]:
            expected = {name: entry[name] for name in ("columns", "rows", "written", "error") if name in entry}
            if "error" in expected:
                expected = {"error": expected["error"]}
            options = self.options(entry)
            if "csv" in entry:
                with self.subTest(entry["name"], source="text"):
                    self.assertEqual(self.answer(entry, lambda: jazmin.from_csv(entry["csv"], self.out, **options)), expected)
            data = bytes.fromhex(entry["hex"]) if "hex" in entry else entry["csv"].encode("utf-8")
            with self.subTest(entry["name"], source="bytes"):
                self.assertEqual(self.answer(entry, lambda: jazmin.from_csv(data, self.out, **options)), expected)
            with self.subTest(entry["name"], source="file"):
                source = Path(self.path("in.csv"))
                source.write_bytes(data)
                self.assertEqual(self.answer(entry, lambda: jazmin.import_csv_file(source, self.out, **options)), expected)
            if "error" in expected:
                self.assertFalse(os.path.exists(self.out), entry["name"])
            else:
                os.remove(self.out)

    def test_files_give_the_csv_text_the_other_libraries_write(self):
        self.assertGreaterEqual(len(VECTORS["writes"]), 29)
        self.assertGreaterEqual(sum("error" in entry for entry in VECTORS["writes"]), 15)
        for entry in VECTORS["writes"]:
            options = {name: entry[name] for name in ("select", "filter", "limit", "offset", "reverse", "delimiter", "newline") if name in entry}
            with self.subTest(entry=entry["fixture"], options=options), jazmin.open(FIXTURES / entry["fixture"]) as reader:
                table = reader.table(entry["table"]) if "table" in entry else reader
                if "error" in entry:
                    # A delimiter or a line end with no meaning, and a negative limit or offset (spec 10.2, 9.6):
                    # refused in the words the other libraries use, as text and to a file, and no file is made.
                    target = Path(self.path("refused.csv"))
                    for to in ((), (target,)):
                        with self.assertRaises(jazmin.JazminValidationError) as refused:
                            table.to_csv(*to, **options)
                        self.assertEqual(str(refused.exception), entry["error"])
                    self.assertFalse(target.exists())
                    continue
                self.assertEqual(table.to_csv(**options), entry["csv"])
                # To a file: the same text as UTF-8, and the number of rows.
                target = Path(self.path("out.csv"))
                rows = table.to_csv(target, **options)
                self.assertEqual(target.read_bytes(), entry["csv"].encode("utf-8"))
                chosen = {name: options[name] for name in ("select", "limit", "offset", "reverse") if name in options}
                self.assertEqual(rows, len(list(table.find(options.get("filter"), **chosen))))

    def test_a_file_goes_to_csv_and_back_with_every_value(self):
        columns = [
            {"name": "id", "type": "int", "nullable": False},
            {"name": "name", "type": "string"},
            {"name": "score", "type": "float"},
            {"name": "balance", "type": "decimal"},
            {"name": "joined", "type": "datetime"},
            {"name": "active", "type": "bool"},
            {"name": "blob", "type": "binary"},
            {"name": "extra", "type": "json"},
        ]
        rows = [
            {"id": 2**63 - 1, "name": ' a "quoted", name\r\n', "score": 0.1, "balance": Decimal("12.50"),
             "joined": datetime(2026, 3, 14, 22, 0, 0, 5000, tzinfo=timezone.utc), "active": True, "blob": b"\x00\xff\xfe", "extra": {"a": [1, None, "x"]}},
            {"id": -(2**63), "name": "", "score": float("inf"), "balance": Decimal("-0.001"), "joined": datetime(1969, 12, 31, tzinfo=timezone.utc),
             "active": False, "blob": b"", "extra": "text"},
            {"id": 0, "name": None, "score": None, "balance": None, "joined": None, "active": None, "blob": None, "extra": None},
        ]
        first = self.path("first.jzm")
        jazmin.write(first, columns, rows)
        with jazmin.open(first) as reader:
            csv = reader.to_csv()
            self.assertEqual(reader.to_csv(self.path("first.csv")), 3)
        self.assertEqual(jazmin.import_csv_file(self.path("first.csv"), self.out, columns=columns, metadata={"from": "csv"}, chunk_rows=2), 3)
        with jazmin.open(self.out) as reader:
            self.assertEqual(reader.columns, jazmin.open(first).columns)
            self.assertEqual(list(reader.rows()), rows)
            self.assertEqual(reader.metadata["from"], "csv")
            self.assertEqual(reader.to_csv(), csv)
        # A float that is no number, which the other libraries write so too.
        jazmin.from_csv("score\nNaN\n-Infinity\n", self.out, columns=[{"name": "score", "type": "float"}])
        with jazmin.open(self.out) as reader:
            self.assertEqual(reader.to_csv(newline="\n"), "score\nNaN\n-Infinity\n")

    def test_the_file_made_takes_the_writer_s_options(self):
        key = jazmin.generate_key()
        rows = jazmin.from_csv("id,name\n1,Ann\n2,Bob\n3,Cy\n", self.out, key=key, indexes=[("name", "sorted")], sorted_by=["id"])
        self.assertEqual(rows, 3)
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(self.out)
        with jazmin.open(self.out, key=key) as reader:
            self.assertEqual([i["column"] for i in reader.indexes], ["name"])
            self.assertEqual(reader.sorted_by, ["id"])
            self.assertEqual(list(reader.find({"id": 2})), [{"id": 2, "name": "Bob"}])
        # Rows out of the order promised are refused by line: the file that was there stays as it was (TASKS H-101),
        # and where none was, none is left.
        with open(self.out, "rb") as file:
            was = file.read()
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.from_csv("id\n2\n1\n", self.out, sorted_by=["id"])
        with open(self.out, "rb") as file:
            self.assertEqual(file.read(), was)
        os.remove(self.out)
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.from_csv("id\n2\n1\n", self.out, sorted_by=["id"])
        self.assertFalse(os.path.exists(self.out))

    def test_what_does_not_fit_is_refused_and_no_file_is_left(self):
        typed = [{"name": "id", "type": "int"}, {"name": "when", "type": "datetime"}]
        for csv, options, message in [
            ("id\n1\nx\n", {"columns": typed}, "CSV line 3, column 'id': not a whole number that an int holds"),
            ("when,id\n14 March,1\n", {"columns": typed}, "CSV line 2, column 'when': not a date and time, such as 2026-03-14T22:00:00.000Z"),
            ("id,other\n1,2\n", {"columns": typed}, "CSV column 'other' is not one of the columns given"),
            # A header that names a column twice: one of the two values would be lost without a word.
            ("id,when,id\n1,,2\n", {"columns": typed}, "CSV column 'id' is in the header more than once"),
            ("id,id,other\n", {"columns": typed}, "CSV column 'id' is in the header more than once"),
            ("id,id\n1,2\n", {}, "Duplicate column 'id'"),
            ("a\n1,2\n", {}, "CSV line 2 has more fields than the header"),
            ("a\n1\n", {"delimiter": '"'}, "The CSV delimiter can't be a quote or a line end"),
            ("a\n1\n", {"delimiter": ";;"}, "The CSV delimiter is one character"),
            ("a\n1\n", {"delimiter": ""}, "The CSV delimiter is one character"),
        ]:
            with self.subTest(csv=csv, options=options):
                with self.assertRaises(jazmin.JazminValidationError) as refused:
                    jazmin.from_csv(csv, self.out, **options)
                self.assertEqual(str(refused.exception), message)
                self.assertFalse(os.path.exists(self.out))
        with self.assertRaises(jazmin.JazminValidationError) as refused:
            jazmin.from_csv(b"a\n\xff\n", self.out)
        self.assertEqual(str(refused.exception), "CSV is not UTF-8 text")
        # The columns are worked out from every field, and one that is not UTF-8 is refused then.
        for csv in (b"a\n\xff\n", b"a,b\nx,\xc3\x28\n", b"\xff\n1\n"):
            with self.subTest(csv=csv), self.assertRaises(jazmin.JazminValidationError) as refused:
                jazmin.from_csv(csv, self.out)
            self.assertEqual(str(refused.exception), "CSV is not UTF-8 text")
            self.assertFalse(os.path.exists(self.out))
        with self.assertRaises(FileNotFoundError):
            jazmin.import_csv_file(self.path("none.csv"), self.out)
        with self.assertRaises(TypeError):
            jazmin.from_csv(12, self.out)
        with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
            for options in [{"delimiter": ""}, {"delimiter": ";;"}, {"select": ["nothing"]}, {"filter": {"nothing": 1}}]:
                with self.subTest(options=options), self.assertRaises(jazmin.JazminValidationError):
                    reader.to_csv(**options)
                # What is refused makes no file, and leaves the one that was at the path.
                with self.subTest(options=options, to="a file"), self.assertRaises(jazmin.JazminValidationError):
                    reader.to_csv(self.path("bad.csv"), **options)
                self.assertFalse(os.path.exists(self.path("bad.csv")))
                Path(self.path("kept.csv")).write_text("kept")
                with self.subTest(options=options, to="a file that is there"), self.assertRaises(jazmin.JazminValidationError):
                    reader.to_csv(self.path("kept.csv"), **options)
                self.assertEqual(Path(self.path("kept.csv")).read_text(), "kept")
            # No rows are still CSV: the header.
            self.assertEqual(reader.to_csv(self.path("none.csv"), filter={"id": -5}, select=["id", "name"]), 0)
            self.assertEqual(Path(self.path("none.csv")).read_bytes(), b"id,name\r\n")

    def test_a_writer_counts_the_rows_csv_gave_it(self):
        with jazmin.Writer(self.out, [{"name": "id", "type": "int"}]) as writer:
            writer.write_row({"id": 0})
            self.assertEqual(writer._write_csv(b"id\n1\n2\n", ",", False), 2)
            self.assertEqual(writer.row_count, 3)
            # What is refused part of the way keeps the rows before it, as write_rows does.
            with self.assertRaises(jazmin.JazminValidationError):
                writer._write_csv(b"id\n3\nx\n", ",", True)
            self.assertEqual(writer.row_count, 4)
        with jazmin.open(self.out) as reader:
            self.assertEqual([row["id"] for row in reader], [0, 1, 2, 3])

    def test_many_rows_go_through_in_blocks(self):
        source = self.path("many.csv")
        with open(source, "w", encoding="utf-8", newline="") as out:
            out.write("id,name,score\r\n")
            for i in range(50_000):
                out.write(f'{i},"Person {i}, Zoë",{i}.5\r\n')
        self.assertEqual(jazmin.import_csv_file(source, self.out), 50_000)
        with jazmin.open(self.out) as reader:
            self.assertEqual([(c["name"], c["type"], c["nullable"]) for c in reader.columns], [("id", "int", False), ("name", "string", False), ("score", "float", False)])
            self.assertEqual(reader.get(49_999), {"id": 49_999, "name": "Person 49999, Zoë", "score": 49_999.5})
            self.assertEqual(reader.to_csv(self.path("back.csv")), 50_000)
        self.assertEqual(Path(self.path("back.csv")).read_bytes(), Path(source).read_bytes())


if __name__ == "__main__":
    unittest.main()
