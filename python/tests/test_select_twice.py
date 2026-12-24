"""A select names a column once (spec 9.5). Named twice it is refused, in every way rows are asked for, as the
JavaScript and .NET libraries refuse it. Before, a row held the column once, and the Arrow stream two columns of
one name, which no reader of it takes.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import os
import tempfile
import unittest
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
TWICE = [(["id", "id"], "id"), (["id", "name", "id"], "id"), (["name", "id", "name", "id"], "name"), (["id", "name", "name", "name"], "name")]


def optional(name):
    try:
        return __import__(name)
    except ImportError:
        return None


class SelectTwice(unittest.TestCase):
    def ways(self, reader, select, masked):
        """Every way rows are asked for with a select, by name."""
        query = {"select": select, "masked": masked}
        ways = {
            "find": lambda: list(reader.find({"id": 7}, **query)),
            "find, last rows first": lambda: list(reader.find(None, reverse=True, limit=2, **query)),
            "find, no row matches": lambda: list(reader.find({"id": -1}, **query)),
            "find, no row matches, last rows first": lambda: list(reader.find({"id": -1}, reverse=True, **query)),
            "rows": lambda: list(reader.rows(limit=2, **query)),
            "to_columns": lambda: reader.to_columns(**query),
            "to_arrow_ipc": lambda: reader.to_arrow_ipc(**query),
            "to_csv": lambda: reader.to_csv(**query),
        }
        if optional("pyarrow"):
            ways["to_arrow"] = lambda: reader.to_arrow(**query)
            if optional("pandas"):
                ways["to_pandas"] = lambda: reader.to_pandas(**query)
        return ways

    def refused(self, name, run, way):
        with self.assertRaises(jazmin.JazminValidationError, msg=way) as raised:
            run()
        self.assertEqual(str(raised.exception), f"Column '{name}' is in select more than once", way)

    def test_a_select_that_names_a_column_twice_is_refused_however_rows_are_asked_for(self):
        with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
            for select, name in TWICE:
                for masked in ("raw", "merge"):
                    for way, run in self.ways(reader, select, masked).items():
                        self.refused(name, run, f"{way}, {select}, masked={masked}")
                # A table with no masked column has no view to describe: its select is not looked at.
                self.assertIsNone(reader.masked_view(select))
                # To a file: refused, and no file is made.
                with tempfile.TemporaryDirectory() as folder:
                    target = os.path.join(folder, "out.csv")
                    self.refused(name, lambda: reader.to_csv(target, select=select), f"to_csv to a file, {select}")
                    self.assertEqual(os.listdir(folder), [])
            # A name that is not a column is said first; each column once is read, in the order asked.
            with self.assertRaisesRegex(jazmin.JazminValidationError, "Unknown column 'nope'"):
                list(reader.rows(select=["id", "nope", "id"]))
            for masked in ("raw", "merge"):
                for way, run in self.ways(reader, ["name", "id"], masked).items():
                    run()
                self.assertEqual([list(row) for row in reader.rows(select=["name", "id"], limit=1, masked=masked)], [["name", "id"]])
            self.assertEqual(reader.to_csv(select=["name", "id"], limit=1).split("\r\n")[0], "name,id")

    def test_masked_columns_as_one_column_a_column_named_twice_is_refused_masked_or_not(self):
        import json

        keys = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))
        with jazmin.open(FIXTURES / "js-masks-access.jzm", key=keys["bob"], access_state=False) as reader:
            for select in (["id", "name", "id"], ["name", "id", "name"], ["score", "score"]):
                name = next(n for i, n in enumerate(select) if n in select[:i])
                for way, run in self.ways(reader, select, "merge").items():
                    self.refused(name, run, f"{way}, {select}")
                for reveal in (True, False, ["score"]):
                    self.refused(name, lambda: reader.masked_view(select, reveal), f"masked_view, {select}, reveal={reveal}")
            # A name that is not a column of the view is said first.
            with self.assertRaisesRegex(jazmin.JazminValidationError, "Unknown column 'nope'"):
                reader.masked_view(["id", "nope", "id"])
            # The view's own select, what it reads of the table, names each column once.
            for select in (None, ["score", "id"], ["id", "score", "name"]):
                read = reader.masked_view(select)["select"]
                self.assertEqual(len(read), len(set(read)), read)
                self.assertTrue(list(reader.rows(select=read, limit=1)))
            self.assertEqual(reader.rows(select=["score", "id"], limit=1, masked="merge").columns, ["score", "id"])


if __name__ == "__main__":
    unittest.main()
