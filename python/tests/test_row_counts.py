"""A limit and an offset are whole numbers that are not negative (spec 9.6, TASKS H-102).

A negative one used to give Python's own `OverflowError` ("can't convert negative int to unsigned"), from the way
the number was taken. It is refused as the other libraries refuse it, before any row is given and also where the
query has no row, by everything that gives rows.
"""

import tempfile
import unittest
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int", "nullable": False}, {"name": "name", "type": "string"}]
ROWS = [{"id": i, "name": f"name {i}"} for i in range(1, 6)]


class RowCounts(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.file = Path(self.folder.name) / "rows.jzm"
        jazmin.write(self.file, COLUMNS, ROWS)

    def test_a_negative_limit_or_offset_is_refused_by_everything_that_gives_rows(self):
        with jazmin.open(self.file) as reader:
            gives = {
                "rows": lambda **o: list(reader.rows(**o)),
                "find": lambda **o: list(reader.find({"id": {"gt": 1}}, **o)),
                "find, where no row matches": lambda **o: list(reader.find({"id": -1}, **o)),
                "find, last first": lambda **o: list(reader.find(None, reverse=True, **o)),
                "to_columns": lambda **o: reader.to_columns(**o),
                "to_csv": lambda **o: reader.to_csv(**o),
                "to_csv, to a file": lambda **o: reader.to_csv(Path(self.folder.name) / "out.csv", **o),
            }
            for name in ("limit", "offset"):
                for value in (-1, -5, -(2**40), -(2**63)):
                    for what, give in gives.items():
                        with self.subTest(what, **{name: value}):
                            with self.assertRaises(jazmin.JazminValidationError) as refused:
                                give(**{name: value})
                            self.assertEqual(str(refused.exception), f"{name} must be a whole number that is not negative")
            self.assertFalse((Path(self.folder.name) / "out.csv").exists(), "no file is made of what is refused")
            # Refused when the rows are asked for, and not when the first one is.
            with self.assertRaises(jazmin.JazminValidationError):
                reader.rows(limit=-1)
            with self.assertRaises(jazmin.JazminValidationError):
                reader.find(None, offset=-1)

    def test_whole_numbers_from_0_bound_the_rows(self):
        with jazmin.open(self.file) as reader:
            ids = lambda **o: [row["id"] for row in reader.rows(**o)]  # noqa: E731
            self.assertEqual(ids(), [1, 2, 3, 4, 5])
            self.assertEqual(ids(limit=0), [])
            self.assertEqual(ids(limit=2), [1, 2])
            self.assertEqual(ids(limit=None), [1, 2, 3, 4, 5])
            self.assertEqual(ids(limit=2**62), [1, 2, 3, 4, 5])
            self.assertEqual(ids(offset=0), [1, 2, 3, 4, 5])
            self.assertEqual(ids(offset=3), [4, 5])
            self.assertEqual(ids(offset=99), [])
            self.assertEqual(ids(offset=1, limit=2), [2, 3])
            self.assertEqual(ids(offset=1, limit=2, reverse=True), [4, 3])
            self.assertEqual(reader.to_csv(limit=1, offset=1), "id,name\r\n2,name 2\r\n")

    def test_what_is_not_a_whole_number_is_a_type_error_as_before(self):
        with jazmin.open(self.file) as reader:
            for value in (1.5, "2", [2]):
                for name in ("limit", "offset"):
                    with self.subTest(**{name: value}), self.assertRaises(TypeError):
                        list(reader.rows(**{name: value}))


if __name__ == "__main__":
    unittest.main()
