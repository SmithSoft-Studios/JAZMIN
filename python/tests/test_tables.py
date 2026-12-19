"""Writing the tables of other packages: pandas, pyarrow and what else gives Arrow data."""

import datetime as dt
import decimal
import os
import tempfile
import unittest

import jazmin

try:
    import pyarrow as pa
except ImportError:
    pa = None
try:
    import pandas as pd
except ImportError:
    pd = None

FIXTURES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "spec", "fixtures")
UTC = dt.timezone.utc
D = decimal.Decimal


class TableCase(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.file = os.path.join(folder.name, "table.jzm")

    def written(self, rows, columns=None, **options):
        """What a file holds that was written from a table: its columns' names and types, and its rows."""
        count = jazmin.write(self.file, columns, rows, **options)
        with jazmin.open(self.file) as reader:
            self.assertEqual(reader.row_count, count)
            return [(column["name"], column["type"]) for column in reader.columns], list(reader)

    def refused(self, why, rows, columns=None, error=jazmin.JazminValidationError):
        with self.assertRaisesRegex(error, why):
            jazmin.write(self.file, columns, rows)
        self.assertFalse(os.path.exists(self.file), "no file is left")


class FakeTable:
    """Anything that says it gives Arrow data."""

    def __arrow_c_stream__(self, requested_schema=None):
        raise AssertionError("not asked without pyarrow")


class WithoutPyarrow(TableCase):
    @unittest.skipIf(pa is not None, "pyarrow is installed")
    def test_what_to_install(self):
        with self.assertRaisesRegex(ImportError, r"pip install jazmin\[arrow\]"):
            jazmin.write(self.file, rows=FakeTable())


@unittest.skipIf(pa is None, "pyarrow is not installed")
class ArrowTables(TableCase):
    def test_a_file_read_as_arrow_is_written_back_the_same(self):
        with jazmin.open(os.path.join(FIXTURES, "js-plain.jzm")) as reader:
            table, columns, rows = reader.to_arrow(), reader.columns, list(reader)
        types, back = self.written(table)
        self.assertEqual(types, [(column["name"], column["type"]) for column in columns])
        self.assertEqual(back, rows)

    def test_the_types_of_arrow(self):
        before = dt.datetime(1969, 12, 31, 23, 59, 59, 999000, tzinfo=UTC)
        for array, name, values in [
            (pa.array([1, None], pa.int8()), "int", [1, None]),
            (pa.array([2**63 - 1], pa.uint64()), "int", [2**63 - 1]),
            (pa.array([1.5], pa.float32()), "float", [1.5]),
            (pa.array([D("1.50"), None], pa.decimal128(5, 2)), "decimal", [D("1.50"), None]),
            (pa.array([D("-0.05")], pa.decimal256(60, 2)), "decimal", [D("-0.05")]),
            (pa.array(["a", "Zoë"], pa.large_string()), "string", ["a", "Zoë"]),
            (pa.array(["x", None, "x"]).dictionary_encode(), "string", ["x", None, "x"]),
            (pa.array([b"ab"], pa.binary(2)), "binary", [b"ab"]),
            (pa.array([b"ab"], pa.large_binary()), "binary", [b"ab"]),
            # Less than a millisecond is cut off, towards the past, as from a datetime.
            (pa.array([-1], pa.timestamp("us", "Africa/Johannesburg")), "datetime", [before]),
            (pa.array([-1], pa.timestamp("ns", "UTC")), "datetime", [before]),
            (pa.array([1], pa.timestamp("s", "UTC")), "datetime", [dt.datetime(1970, 1, 1, 0, 0, 1, tzinfo=UTC)]),
            (pa.array([[1, 2], None], pa.list_(pa.int8(), 2)), "list", [[1, 2], None]),
            (pa.array([["a"], []], pa.large_list(pa.large_string())), "list", [["a"], []]),
            (pa.array([{"a": 1, "b": ["x"]}, None]), "object", [{"a": 1, "b": ["x"]}, None]),
        ]:
            with self.subTest(type=str(array.type)):
                types, rows = self.written(pa.table({"v": array}))
                self.assertEqual(types, [("v", name)])
                self.assertEqual([row["v"] for row in rows], values)

    def test_every_source_of_batches(self):
        table = pa.table({"id": list(range(10_000)), "name": [f"n{i}" for i in range(10_000)]})
        rows = table.to_pylist()
        self.assertEqual(self.written(table)[1], rows)
        self.assertEqual(self.written(table.to_reader(max_chunksize=999))[1], rows)
        self.assertEqual(self.written(table.slice(4095, 3))[1], rows[4095:4098])
        self.assertEqual(self.written(table.to_batches()[0])[1], rows)

    def test_into_columns_that_are_given(self):
        columns = [
            {"name": "price", "type": "decimal"},
            {"name": "extra", "type": "json"},
            {"name": "new", "type": "string"},
            {"name": "n", "type": "float"},
        ]
        table = pa.table({"n": [1, 2], "extra": ['{"a": [1]}', None], "price": ["1.50", "2"]})
        self.assertEqual(
            self.written(table, columns)[1],
            [
                {"price": D("1.50"), "extra": {"a": [1]}, "new": None, "n": 1.0},
                {"price": D("2"), "extra": None, "new": None, "n": 2.0},
            ],
        )

    def test_what_is_refused(self):
        one = [{"name": "v", "type": "int"}]
        self.refused("18446744073709551615 does not fit in 64 bits", pa.table({"v": pa.array([2**64 - 1], pa.uint64())}))
        self.refused("time zone", pa.table({"v": pa.array([1], pa.timestamp("us"))}))
        self.refused("Arrow date", pa.table({"v": [dt.date(2026, 1, 1)]}))
        self.refused("Arrow map", pa.table({"v": pa.array([[("a", 1)]], pa.map_(pa.string(), pa.int8()))}))
        self.refused("'v' has no values to take its type from", pa.table({"v": [None]}))
        self.refused("The table has no column 'w'", pa.table({"v": [1], "w": [1]}), one)
        self.refused("'v' is int: an Arrow string", pa.table({"v": ["1"]}), one)
        self.refused("1.5 is not a whole number", pa.table({"v": [1.5]}), one)
        self.refused("null in a column", pa.table({"v": [None]}), [{"name": "v", "type": "int", "nullable": False}])
        self.refused("Duplicate column 'v'", pa.Table.from_arrays([pa.array([1]), pa.array([2])], names=["v", "v"]))
        self.refused("not a table", pa.array([1, 2]), error=TypeError)
        with self.assertRaisesRegex(TypeError, "rows=table"):
            jazmin.write(self.file, pa.table({"v": [1]}))

    def test_a_writer_an_append_and_an_update(self):
        key = jazmin.generate_key()
        columns = [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}]
        with jazmin.Writer(self.file, columns, key=key, indexes=[("id", "sorted")]) as writer:
            writer.write_row((1, "a"))
            self.assertEqual(writer.write_rows(pa.table({"id": [2, 3], "name": ["b", "c"]})), 2)
            self.assertEqual(writer.row_count, 3)
        done = jazmin.append(self.file, key=key, insert=pa.table({"name": ["d"], "id": [4]}))
        self.assertEqual((done["inserted"], done["row_count"]), (1, 4))
        done = jazmin.update(self.file, key=key, upsert=pa.table({"id": [4, 5], "name": ["D", "e"]}), key_columns=["id"])
        self.assertEqual((done["inserted"], done["updated"]), (1, 1))
        with self.assertRaisesRegex(jazmin.JazminValidationError, "insert: The table has no column 'x'"):
            jazmin.update(self.file, key=key, insert=pa.table({"x": [1]}))
        with jazmin.open(self.file, key=key) as reader:
            self.assertEqual([tuple(row.values()) for row in reader], [(1, "a"), (2, "b"), (3, "c"), (4, "D"), (5, "e")])

    def test_several_tables(self):
        tables = [
            {"name": "people", "columns": [{"name": "id", "type": "int"}]},
            {"name": "towns", "columns": [{"name": "town", "type": "string"}]},
        ]
        rows = {"towns": pa.table({"town": ["George"]}), "people": [{"id": 1}]}
        self.assertEqual(jazmin.write(self.file, rows=rows, tables=tables), 2)
        with jazmin.open(self.file) as reader:
            self.assertEqual(list(reader.table("towns")), [{"town": "George"}])


@unittest.skipIf(pa is None or pd is None, "pandas and pyarrow are not both installed")
class Frames(TableCase):
    def test_a_file_read_as_a_frame_is_written_back_the_same(self):
        with jazmin.open(os.path.join(FIXTURES, "js-plain.jzm")) as reader:
            frame, columns, rows = reader.to_pandas(), reader.columns, list(reader)
        # The columns are needed for `extra`, whose values are of several types.
        self.assertEqual(self.written(frame, columns)[1], rows)

    def test_missing_values_are_null_and_decimals_keep_their_digits(self):
        frame = pd.DataFrame(
            {
                "score": [1.5, float("nan")],
                "price": [D("1.5"), D("2.250")],
                "kind": pd.Categorical(["u", None]),
                "at": pd.to_datetime(["2026-01-01", None], utc=True),
                "some": pd.array([1, None], dtype="Int64"),
                "prices": [[D("1.5"), D("2.25")], None],
            }
        )
        types, rows = self.written(frame)
        self.assertEqual([type for _, type in types], ["float", "decimal", "string", "datetime", "int", "list"])
        self.assertEqual([str(row["price"]) for row in rows], ["1.5", "2.250"])
        self.assertEqual([str(value) for value in rows[0]["prices"]], ["1.5", "2.25"])
        self.assertEqual(
            rows[1], {"score": None, "price": D("2.250"), "kind": None, "at": None, "some": None, "prices": None}
        )

    def test_whole_numbers_that_pandas_made_floats(self):
        frame = pd.DataFrame({"n": [1, None]})
        self.assertEqual(self.written(frame, [{"name": "n", "type": "int"}])[1], [{"n": 1}, {"n": None}])

    def test_a_json_column_takes_any_values(self):
        values = [{"a": 1}, [1, "x"], "text", None, 2.5]
        frame = pd.DataFrame({"v": values})
        self.refused("'v' has values that have no one type", frame)
        self.assertEqual([row["v"] for row in self.written(frame, [{"name": "v", "type": "json"}])[1]], values)

    def test_python_values_past_the_first_batch(self):
        prices = [D(i) / 8 for i in range(10_000)]
        self.assertEqual([row["p"] for row in self.written(pd.DataFrame({"p": prices}))[1]], prices)

    def test_the_index(self):
        frame = pd.DataFrame({"v": [1, 2, 3]})
        self.assertEqual(self.written(frame[frame.v > 1])[1], [{"v": 2}, {"v": 3}])
        named = frame.set_index(pd.Index(["p", "q", "r"], name="k"))
        self.assertEqual(self.written(named)[1][0], {"k": "p", "v": 1})

    def test_what_is_refused(self):
        self.refused("has 0", pd.DataFrame([[1, 2]]))
        self.refused("Duplicate column 'a'", pd.DataFrame([[1, 2]], columns=["a", "a"]))
        self.refused("time zone", pd.DataFrame({"t": pd.to_datetime(["2026-01-01"])}))
        self.refused("a value of type int", pd.DataFrame({"s": ["a", 1]}), [{"name": "s", "type": "string"}])
        # Before pandas 2.2 a Series does not give Arrow data, and is an iterable like another.
        self.refused("not a table|takes the columns", pd.Series([1]), error=TypeError)


if __name__ == "__main__":
    unittest.main()
