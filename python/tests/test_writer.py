"""Writing from Python: Python values into a file, read back by the reader; what is refused; a file that is given up.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import random
import json
import math
import os
import shutil
import tempfile
import unittest
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
PLAIN = FIXTURES / "js-plain.jzm"
UTC = timezone.utc

COLUMNS = [
    {"name": "id", "type": "int", "nullable": False},
    {"name": "name", "type": "string"},
    {"name": "score", "type": "float"},
    {"name": "balance", "type": "decimal"},
    {"name": "joined", "type": "datetime"},
    {"name": "active", "type": "bool"},
    {"name": "blob", "type": "binary"},
    {"name": "extra", "type": "json"},
]


def row(i, **changed):
    values = {
        "id": i,
        "name": f"Person {i} Zoë 👋",
        "score": i / 8 - 2.5,
        "balance": Decimal(f"{i}.{i % 100:02d}"),
        "joined": datetime(2015, 1, 1, tzinfo=UTC) + timedelta(hours=i, milliseconds=i % 1000),
        "active": i % 2 == 0,
        "blob": bytes([i % 256, 7]),
        "extra": {"i": i, "tags": ["x", i % 2 == 0, None, 1.5], "deep": {"a": [{"b": "c"}]}},
    }
    values.update(changed)
    return values


class Folder(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-write-"))
        self.addCleanup(shutil.rmtree, self.folder, True)
        self.path = self.folder / "written.jzm"

    def read(self, path=None):
        with jazmin.open(path or self.path) as reader:
            reader.verify()
            return list(reader)


class RoundTrip(Folder):
    def test_rows_as_dicts_come_back_as_they_were_written(self):
        rows = [row(i) for i in range(300)]
        rows[7] = {"id": 7, **{c["name"]: None for c in COLUMNS[1:]}}
        with jazmin.Writer(self.path, COLUMNS, chunk_rows=64) as writer:
            for r in rows:
                writer.write_row(r)
            self.assertEqual(writer.row_count, 300)
        self.assertEqual(self.read(), rows)
        with jazmin.open(self.path) as reader:
            self.assertEqual([c["name"] for c in reader.columns], [c["name"] for c in COLUMNS])
            self.assertEqual([c["nullable"] for c in reader.columns], [False] + [True] * 7)
            self.assertEqual(reader.count({"id": {"gte": 100, "lt": 110}}), 10)
            self.assertEqual([r["id"] for r in reader.find({"balance": Decimal("250.50")})], [250])

    def test_rows_as_sequences_in_the_order_of_the_columns(self):
        rows = [row(i) for i in range(5)]
        with jazmin.Writer(self.path, COLUMNS) as writer:
            writer.write_row(list(rows[0].values()))
            writer.write_row(tuple(rows[1].values()))
            self.assertEqual(writer.write_rows(tuple(r.values()) for r in rows[2:]), 3)
        self.assertEqual(self.read(), rows)

    def test_write_takes_any_iterable_and_gives_the_number_of_rows(self):
        written = jazmin.write(self.path, COLUMNS, (row(i) for i in range(1000)), chunk_rows=100)
        self.assertEqual(written, 1000)
        self.assertEqual(self.read(), [row(i) for i in range(1000)])

    def test_a_name_left_out_of_a_dict_is_null_and_one_the_table_has_not_is_refused(self):
        with jazmin.Writer(self.path, COLUMNS) as writer:
            writer.write_row({"id": 1})
            with self.assertRaisesRegex(jazmin.JazminValidationError, "'nmae'"):
                writer.write_row({"id": 2, "nmae": "x"})
            with self.assertRaisesRegex(jazmin.JazminValidationError, "'id'.*null"):
                writer.write_row({"name": "no id"})
            with self.assertRaisesRegex(jazmin.JazminValidationError, "3 values.*8 columns"):
                writer.write_row([1, "a", 2.0])
            with self.assertRaises(TypeError):
                writer.write_row("a row")
            with self.assertRaises(TypeError):
                writer.write_row(5)
            # A row that was refused is not in the file.
            self.assertEqual(writer.row_count, 1)
        self.assertEqual(self.read(), [{"id": 1, **{c["name"]: None for c in COLUMNS[1:]}}])

    def test_a_file_read_and_written_again_is_the_same_table(self):
        with jazmin.open(PLAIN) as source:
            columns, rows, metadata = source.columns, list(source), source.metadata
        self.assertEqual(jazmin.write(self.path, columns, rows, metadata=metadata, chunk_rows=64), 500)
        with jazmin.open(self.path) as copy:
            self.assertEqual(copy.columns, columns)
            self.assertEqual(copy.metadata, metadata)
            self.assertEqual(list(copy), rows)
            self.assertEqual(copy.verify()["checked_by"], "checksum")
            with jazmin.open(PLAIN) as source:
                for filter in [{"country": "ZA", "score": {"gt": 40}}, {"name": None}, {"balance": {"gt": "400"}}, {"active": False}]:
                    self.assertEqual(list(copy.find(filter)), list(source.find(filter)), filter)


class Values(Folder):
    def one(self, type, value, **column):
        """A value written to a column of that type, as it is read back."""
        path = self.folder / f"one-{len(os.listdir(self.folder))}.jzm"
        jazmin.write(path, [{"name": "v", "type": type, **column}], [{"v": value}])
        return self.read(path)[0]["v"]

    def refused(self, type, value, message):
        before = sorted(os.listdir(self.folder))
        with self.assertRaisesRegex(jazmin.JazminValidationError, message):
            self.one(type, value)
        self.assertEqual(sorted(os.listdir(self.folder)), before, "a file that was not written is not left behind")

    def test_numbers(self):
        for value in [0, -1, 2**63 - 1, -(2**63)]:
            self.assertEqual(self.one("int", value), value)
        self.refused("int", 2**63, "Column 'v'.*64 bits")
        self.refused("int", 1.0, "Column 'v' is int: a value of type float")
        self.refused("int", True, "Column 'v' is int: a value of type bool")
        self.refused("int", "1", "Column 'v' is int: a value of type str")
        for value in [0.1, -0.0, 5e-324, 1e300, math.inf, -math.inf]:
            self.assertEqual(repr(self.one("float", value)), repr(value))
        self.assertTrue(math.isnan(self.one("float", math.nan)))
        back = self.one("float", 3)
        self.assertEqual((type(back), back), (float, 3.0))
        self.refused("float", True, "Column 'v' is float: a value of type bool")
        self.refused("float", Decimal("1.5"), "Column 'v' is float: a value of type decimal.Decimal|Column 'v' is float: a value of type Decimal")

    def test_booleans_text_and_bytes(self):
        self.assertIs(self.one("bool", True), True)
        self.assertIs(self.one("bool", False), False)
        self.refused("bool", 1, "Column 'v' is bool: a value of type int")
        for value in ["", "a", "Zoë 👋 \x00 ퟿", "x" * 100_000]:
            self.assertEqual(self.one("string", value), value)
        self.refused("string", b"bytes", "Column 'v' is string: a value of type bytes")
        self.refused("string", 5, "Column 'v' is string: a value of type int")
        self.assertEqual(self.one("binary", b"\x00\xff"), b"\x00\xff")
        self.assertEqual(self.one("binary", bytearray(b"abc")), b"abc")
        self.assertEqual(self.one("binary", b""), b"")
        self.refused("binary", "text", "Column 'v' is binary: a value of type str")

    def test_decimals_keep_their_digits(self):
        for text in ["0", "12.50", "-0.001", "9" * 200 + "." + "1" * 30, "18446744073709551616"]:
            self.assertEqual(str(self.one("decimal", Decimal(text))), text)
            self.assertEqual(str(self.one("decimal", text)), text)
        self.assertEqual(self.one("decimal", Decimal("1E+3")), Decimal("1000"))
        self.assertEqual(str(self.one("decimal", Decimal("1.5E-3"))), "0.0015")
        self.assertEqual(str(self.one("decimal", 42)), "42")
        self.assertEqual(str(self.one("decimal", -(10**40))), "-" + "1" + "0" * 40)
        self.refused("decimal", 1.5, "Column 'v' is decimal: a value of type float")
        self.refused("decimal", True, "Column 'v' is decimal: a value of type bool")
        self.refused("decimal", Decimal("NaN"), "Column 'v'.*not a decimal")
        self.refused("decimal", Decimal("Infinity"), "Column 'v'.*not a decimal")
        self.refused("decimal", "1e5", "Column 'v'.*not a decimal")

    def test_a_datetime_is_its_moment_to_the_millisecond(self):
        moment = datetime(2024, 2, 29, 23, 59, 59, 123000, tzinfo=UTC)
        self.assertEqual(self.one("datetime", moment), moment)
        # Another time zone: the same moment, read back in UTC.
        plus2 = timezone(timedelta(hours=2))
        back = self.one("datetime", datetime(2024, 3, 1, 1, 59, 59, 123000, tzinfo=plus2))
        self.assertEqual((back, back.utcoffset()), (moment, timedelta(0)))
        # Microseconds are cut to the millisecond before them, before 1970 too.
        self.assertEqual(self.one("datetime", moment.replace(microsecond=123999)), moment)
        early = datetime(1969, 12, 31, 23, 59, 59, 999999, tzinfo=UTC)
        self.assertEqual(self.one("datetime", early), early.replace(microsecond=999000))
        for edge in [datetime(1, 1, 1, tzinfo=UTC), datetime(9999, 12, 31, 23, 59, 59, 999000, tzinfo=UTC), datetime(1970, 1, 1, tzinfo=UTC)]:
            self.assertEqual(self.one("datetime", edge), edge)
        self.refused("datetime", datetime(2024, 1, 1), "Column 'v'.*time zone")
        self.refused("datetime", date(2024, 1, 1), "Column 'v' is datetime: a value of type date")
        self.refused("datetime", "2024-01-01T00:00:00Z", "Column 'v' is datetime: a value of type str")
        self.refused("datetime", 0, "Column 'v' is datetime: a value of type int")

    def test_json_is_what_json_loads_gives(self):
        for value in [{}, [], "text", 0, -1.5, True, False, 2**80, {"a": [1, {"b": None}], "ü": "👋"}, [[[]]], 1e300]:
            back = self.one("json", value)
            self.assertEqual((type(back), back), (type(value), value))
        self.assertEqual(self.one("json", (1, 2)), [1, 2])
        self.assertIsNone(self.one("json", None))
        self.refused("json", math.nan, "Column 'v'.*NaN")
        self.refused("json", {"a": math.inf}, "Column 'v'.*NaN")
        self.refused("json", {1: "a"}, "Column 'v'.*names")
        self.refused("json", {"a": Decimal("1")}, "Column 'v'.*Decimal")
        self.refused("json", {"a": b"x"}, "Column 'v'.*bytes")
        deep = []
        for _ in range(200):
            deep = [deep]
        self.refused("json", deep, "Column 'v'.*deep")

    def test_null(self):
        for type in ["int", "float", "bool", "string", "decimal", "datetime", "binary", "json"]:
            self.assertIsNone(self.one(type, None))
            with self.assertRaisesRegex(jazmin.JazminValidationError, "Column 'v'.*null"):
                self.one(type, None, nullable=False)


class Columns(Folder):
    def test_what_describes_a_column_and_the_file_is_kept(self):
        columns = [
            {"name": "amount", "type": "decimal", "nullable": False, "description": "What was paid", "attributes": {"unit": "ZAR", "digits": 2}},
            {"name": "note", "type": "string"},
        ]
        jazmin.write(self.path, columns, [[Decimal("10.00"), None]], metadata={"title": "Payments", "n": [1, 2]})
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.columns, [columns[0], {"name": "note", "type": "string", "nullable": True}])
            self.assertEqual(reader.metadata, {"title": "Payments", "n": [1, 2]})
            self.assertFalse(reader.encrypted)

    def test_columns_that_cannot_be_written_are_refused_before_a_file_is_made(self):
        def refused(error, message, columns, **options):
            with self.assertRaisesRegex(error, message):
                jazmin.Writer(self.path, columns, **options)
            self.assertFalse(self.path.exists())

        ok = [{"name": "id", "type": "int"}]
        refused(jazmin.JazminValidationError, "At least one column", [])
        refused(jazmin.JazminValidationError, "Duplicate column 'a'", [{"name": "a", "type": "int"}, {"name": "a", "type": "bool"}])
        refused(jazmin.JazminValidationError, "'integer'", [{"name": "a", "type": "integer"}])
        refused(jazmin.JazminValidationError, "'nulable'", [{"name": "a", "type": "int", "nulable": False}])
        refused(jazmin.JazminValidationError, "name", [{"type": "int"}])
        refused(jazmin.JazminValidationError, "type", [{"name": "a"}])
        refused(TypeError, "dict", ["id"])
        refused(TypeError, "nullable", [{"name": "a", "type": "int", "nullable": "no"}])
        refused(jazmin.JazminValidationError, "attributes", [{"name": "a", "type": "int", "attributes": [1]}])
        refused(jazmin.JazminValidationError, "codec", ok, codec="zstd")
        refused(jazmin.JazminValidationError, "chunk_rows", ok, chunk_rows=0)
        refused(jazmin.JazminValidationError, "level", ok, level=11)
        refused(jazmin.JazminValidationError, "[Mm]etadata", ok, metadata=[1])

    def test_a_folder_that_is_not_there_is_the_systems_error(self):
        with self.assertRaises(FileNotFoundError):
            jazmin.Writer(self.folder / "none" / "x.jzm", [{"name": "id", "type": "int"}])

    def test_options(self):
        rows = [row(i) for i in range(2000)]
        sizes = {}
        for name, options in {"default": {}, "none": {"codec": "none"}, "fast": {"level": 1}, "small chunks": {"chunk_rows": 10}, "few bytes": {"chunk_bytes": 1}}.items():
            path = self.folder / f"{name}.jzm"
            jazmin.write(path, COLUMNS, rows, **options)
            self.assertEqual(self.read(path), rows, name)
            sizes[name] = path.stat().st_size
        self.assertLess(sizes["default"], sizes["none"])


class Ending(Folder):
    def test_a_block_that_fails_leaves_no_file(self):
        with self.assertRaisesRegex(RuntimeError, "stop"):
            with jazmin.Writer(self.path, COLUMNS, chunk_rows=2) as writer:
                writer.write_rows(row(i) for i in range(10))
                raise RuntimeError("stop")
        self.assertFalse(self.path.exists())
        self.assertTrue(writer.closed)

    def test_write_with_rows_that_fail_leaves_no_file(self):
        def rows():
            yield row(1)
            raise RuntimeError("the source failed")

        with self.assertRaisesRegex(RuntimeError, "the source failed"):
            jazmin.write(self.path, COLUMNS, rows())
        self.assertFalse(self.path.exists())
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.write(self.path, COLUMNS, [row(1), {"id": "two"}])
        self.assertFalse(self.path.exists())

    def test_finish_and_abort(self):
        writer = jazmin.Writer(self.path, COLUMNS)
        writer.write_row(row(1))
        self.assertFalse(writer.closed)
        writer.finish()
        self.assertTrue(writer.closed)
        self.assertEqual(writer.row_count, 1)
        writer.finish()  # again: nothing
        writer.abort()  # a finished file is not taken away
        self.assertEqual(self.read(), [row(1)])
        with self.assertRaisesRegex(ValueError, "closed"):
            writer.write_row(row(2))
        with self.assertRaisesRegex(ValueError, "closed"):
            writer.write_rows([row(2)])

        other = self.folder / "aborted.jzm"
        writer = jazmin.Writer(other, COLUMNS)
        writer.write_row(row(1))
        writer.abort()
        self.assertFalse(other.exists())
        writer.abort()
        with self.assertRaisesRegex(ValueError, "closed"):
            writer.finish()

    def test_a_file_that_was_there_is_replaced(self):
        self.path.write_bytes(b"something else, and longer than the file that replaces it" * 1000)
        jazmin.write(self.path, [{"name": "id", "type": "int"}], [[1]])
        self.assertEqual(self.read(), [{"id": 1}])

    def test_a_path_can_be_text_and_columns_are_given_back(self):
        with jazmin.Writer(str(self.path), COLUMNS) as writer:
            self.assertEqual([c["name"] for c in writer.columns], [c["name"] for c in COLUMNS])
            self.assertIn("written.jzm", repr(writer))
        with self.assertRaises(TypeError):
            jazmin.Writer(b"bytes", COLUMNS)


NESTED = FIXTURES / "js-nested.jzm"
NESTED_COLUMNS = [
    {"name": "id", "type": "int", "nullable": False},
    {"name": "tags", "type": "list", "item": {"name": "item", "type": "string", "nullable": False}},
    {"name": "grid", "type": "list", "item": {"type": "list", "item": {"type": "float"}}},
    {
        "name": "head",
        "type": "object",
        "fields": [
            {"name": "name", "type": "string", "nullable": False},
            {"name": "pay", "type": "decimal"},
            {"name": "since", "type": "datetime"},
            {"name": "raw", "type": "binary"},
            {"name": "more", "type": "json"},
            {
                "name": "at",
                "type": "object",
                "fields": [{"name": "city", "type": "string"}, {"name": "codes", "type": "list", "item": {"type": "int"}}],
            },
        ],
    },
]


def nested_row(i):
    head = None
    if i % 11:
        head = {
            "name": f"Person {i} Zoë 👋",
            "pay": None if i % 5 == 0 else Decimal(f"{i * 3}.{i % 100:02d}"),
            "since": None if i % 4 == 0 else datetime(2015, 1, 1, tzinfo=UTC) + timedelta(days=i),
            "raw": None if i % 9 == 0 else bytes([i % 256]) * (i % 4),
            "more": None if i % 8 == 0 else {"n": i, "l": [1, None]},
            "at": None if i % 3 == 0 else {"city": ["Durban", "Paarl", None][i % 3], "codes": None if i % 10 == 1 else [None if k == 1 else k - 2 for k in range(i % 4)]},
        }
    grid = None if i % 7 == 0 else [None if (i + r) % 4 == 0 else [None if c == 2 else c / 4 for c in range(r + 1)] for r in range(i % 3)]
    return {"id": i, "tags": None if i % 13 == 0 else [f"t{k}" for k in range(i % 5)], "grid": grid, "head": head}


class Nested(Folder):
    def test_lists_and_objects_come_back_as_they_were_written(self):
        rows = [nested_row(i) for i in range(200)]
        self.assertEqual(jazmin.write(self.path, NESTED_COLUMNS, rows, chunk_rows=32), 200)
        self.assertEqual(self.read(), rows)
        with jazmin.open(self.path) as reader:
            # An item with no name is called "item"; what is left out of a column is as the reader gives it.
            self.assertEqual(reader.columns[1], {"name": "tags", "type": "list", "nullable": True, "item": {"name": "item", "type": "string", "nullable": False}})
            self.assertEqual(reader.columns[2]["item"]["item"], {"name": "item", "type": "float", "nullable": True})
            self.assertEqual([f["name"] for f in reader.columns[3]["fields"]], ["name", "pay", "since", "raw", "more", "at"])
            self.assertEqual(reader.count({"id": {"gte": 190}}), 10)

    def test_a_list_may_be_a_tuple_and_a_field_left_out_is_null(self):
        with jazmin.Writer(self.path, NESTED_COLUMNS) as writer:
            writer.write_row({"id": 1, "tags": ("a", "b"), "grid": ((1.0, 2), [], None), "head": {"name": "Ann"}})
            writer.write_row((2, [], None, {"name": "Bob", "at": {"codes": (1, None)}}))
        empty = {"pay": None, "since": None, "raw": None, "more": None, "at": None}
        self.assertEqual(
            self.read(),
            [
                {"id": 1, "tags": ["a", "b"], "grid": [[1.0, 2.0], [], None], "head": {"name": "Ann", **empty}},
                {"id": 2, "tags": [], "grid": None, "head": {"name": "Bob", **empty, "at": {"city": None, "codes": [1, None]}}},
            ],
        )

    def test_a_nested_file_read_and_written_again_is_the_same_table(self):
        with jazmin.open(NESTED) as source:
            columns, rows = source.columns, list(source)
        self.assertEqual(jazmin.write(self.path, columns, rows, chunk_rows=16), len(rows))
        import json

        filters = json.loads((FIXTURES / "nested-filters.json").read_text(encoding="utf-8"))
        with jazmin.open(self.path) as copy:
            self.assertEqual(copy.columns, columns)
            self.assertEqual(list(copy), rows)
            self.assertEqual(copy.verify()["checked_by"], "checksum")
            for item in filters:
                self.assertEqual([r["id"] for r in copy.find(item["filter"])], item["ids"], item["filter"])

    def test_a_value_that_is_not_as_its_column_says_names_where(self):
        good = {"id": 1, "tags": ["a"], "grid": [[1.5]], "head": {"name": "Ann", "at": {"city": "Paarl", "codes": [1]}}}
        with jazmin.Writer(self.path, NESTED_COLUMNS) as writer:

            def refused(error, message, **changed):
                with self.assertRaisesRegex(error, message):
                    writer.write_row({**good, **changed})

            refused(jazmin.JazminValidationError, r"Column 'tags' is list: a value of type str", tags="a")
            refused(jazmin.JazminValidationError, r"Column 'tags' is list: a value of type dict", tags={"a": 1})
            refused(jazmin.JazminValidationError, r"Column 'tags\[\]' is string: a value of type int", tags=["a", 1])
            refused(jazmin.JazminValidationError, r"Column 'tags\[\]': null", tags=["a", None])
            refused(jazmin.JazminValidationError, r"Column 'grid\[\]\[\]' is float: a value of type str", grid=[[1.0], [2.0, "x"]])
            refused(jazmin.JazminValidationError, r"Column 'grid\[\]\[\]' is float: a value of type bool", grid=[[True]])
            refused(jazmin.JazminValidationError, r"Column 'head' is object: a value of type list", head=["Ann"])
            refused(jazmin.JazminValidationError, r"Column 'head' has no field 'nmae'", head={"name": "Ann", "nmae": "x"})
            refused(jazmin.JazminValidationError, r"Column 'head' has no field 1", head={"name": "Ann", 1: "x"})
            refused(jazmin.JazminValidationError, r"Column 'head.name': null", head={"pay": 1})
            refused(jazmin.JazminValidationError, r"Column 'head.since': a datetime must have a time zone", head={"name": "Ann", "since": datetime(2015, 1, 1)})
            refused(jazmin.JazminValidationError, r"Column 'head.pay'.*not a decimal", head={"name": "Ann", "pay": "1e5"})
            refused(jazmin.JazminValidationError, r"Column 'head.more': .*set", head={"name": "Ann", "more": {1, 2}})
            refused(jazmin.JazminValidationError, r"Column 'head.at.codes\[\]' is int: a value of type str", head={"name": "Ann", "at": {"codes": [1, "2"]}})
            refused(jazmin.JazminValidationError, r"Column 'head.at.codes\[\]': .*64 bits", head={"name": "Ann", "at": {"codes": [2**70]}})
            # A row that was refused is not in the file, nor is any part of it.
            self.assertEqual(writer.row_count, 0)
            writer.write_row(good)
        self.assertEqual([r["id"] for r in self.read()], [1])

    def test_columns_of_lists_and_objects_that_are_not_whole_are_refused(self):
        def refused(error, message, column):
            with self.assertRaisesRegex(error, message):
                jazmin.Writer(self.path, [column])
            self.assertFalse(self.path.exists())

        item = {"type": "int"}
        refused(jazmin.JazminValidationError, "Column 'a': a list needs its item", {"name": "a", "type": "list"})
        refused(jazmin.JazminValidationError, "Column 'a': an object needs at least one field", {"name": "a", "type": "object"})
        refused(jazmin.JazminValidationError, "Column 'a': an object needs at least one field", {"name": "a", "type": "object", "fields": []})
        refused(jazmin.JazminValidationError, "only a list has an item", {"name": "a", "type": "int", "item": item})
        refused(jazmin.JazminValidationError, "only an object has fields", {"name": "a", "type": "string", "fields": [{"name": "x", "type": "int"}]})
        refused(jazmin.JazminValidationError, "'a.x'", {"name": "a", "type": "object", "fields": [{"name": "x", "type": "int"}, {"name": "x", "type": "int"}]})
        refused(jazmin.JazminValidationError, "name", {"name": "a", "type": "object", "fields": [{"type": "int"}]})
        refused(jazmin.JazminValidationError, "'integer'", {"name": "a", "type": "list", "item": {"type": "integer"}})
        refused(jazmin.JazminValidationError, "'a\\[\\].x': a list needs its item", {"name": "a", "type": "list", "item": {"type": "object", "fields": [{"name": "x", "type": "list"}]}})
        refused(TypeError, "item", {"name": "a", "type": "list", "item": "int"})
        refused(TypeError, "fields", {"name": "a", "type": "object", "fields": {"name": "x", "type": "int"}})
        refused(TypeError, "dict", {"name": "a", "type": "object", "fields": ["x"]})
        deep = item
        for _ in range(64):
            deep = {"type": "list", "item": deep}
        jazmin.Writer(self.path, [{"name": "a", **deep}]).abort()
        refused(jazmin.JazminValidationError, "64 levels", {"name": "a", "type": "list", "item": deep})


class Indexes(Folder):
    def test_a_file_read_and_written_again_has_its_indexes(self):
        with jazmin.open(PLAIN) as source:
            columns, rows, indexes = source.columns, list(source), source.indexes
        self.assertEqual(len(indexes), 6)
        jazmin.write(self.path, columns, rows, chunk_rows=64, indexes=indexes)
        plain = self.folder / "plain.jzm"
        jazmin.write(plain, columns, rows, chunk_rows=64)
        self.assertGreater(self.path.stat().st_size, plain.stat().st_size + 5000)
        with jazmin.open(self.path) as copy, jazmin.open(plain) as scanned, jazmin.open(PLAIN) as source:
            self.assertEqual(copy.indexes, indexes)
            self.assertEqual(scanned.indexes, [])
            self.assertEqual(copy.verify()["checked_by"], "checksum")
            self.assertEqual(list(copy), rows)
            for filter in [
                {"id": 250},
                {"id": {"in": [3, 499, 500]}},
                {"name": {"contains": "son"}},
                {"name": {"icontains": "NDLOVU"}},
                {"name": None},
                {"country": "ZA"},
                {"country": {"in": ["NA", "BW"]}, "active": True},
                {"joined": {"gte": "2020-01-01T00:00:00Z"}},
                {"active": None},
            ]:
                expected = list(scanned.find(filter))
                self.assertEqual(list(copy.find(filter)), expected, filter)
                self.assertEqual(list(source.find(filter)), expected, filter)

    def test_indexes_are_dicts_or_pairs_and_one_given_twice_is_one(self):
        rows = [row(i) for i in range(300)]
        with jazmin.Writer(self.path, COLUMNS, indexes=[{"column": "name", "kind": "trigram"}, ("score", "sorted"), ["name", "trigram"], iter(("balance", "sorted"))]) as writer:
            writer.write_rows(rows)
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.indexes, [{"column": "name", "kind": "trigram"}, {"column": "score", "kind": "sorted"}, {"column": "balance", "kind": "sorted"}])
            self.assertEqual([r["id"] for r in reader.find({"name": {"contains": "son 29"}})], [29, *range(290, 300)])
            self.assertEqual([r["id"] for r in reader.find({"balance": "7.07"})], [7])
            self.assertEqual([r["id"] for r in reader.find({"score": {"lt": -2.25}})], [0, 1])
        self.assertEqual(self.read(), rows)

    def test_rows_come_in_the_order_that_was_declared(self):
        columns = [{"name": "group", "type": "string"}, {"name": "amount", "type": "decimal"}, {"name": "id", "type": "int"}]
        rows = [(None, None, 0), (None, "5", 1), ("", "-1", 2), ("alpha", None, 3), ("alpha", "1.0", 4), ("alpha", "1.00", 5), ("alpha", "10", 6), ("beta", "2", 7)]
        with jazmin.Writer(self.path, columns, sorted_by=("group", "amount"), indexes=[("group", "sorted"), ("amount", "sorted")], chunk_rows=3) as writer:
            for n, values in enumerate(rows):
                writer.write_row(values)
                if n == 6:
                    for early in [("alph", "99", 99), ("alpha", "9.99", 99), (None, None, 99), {"group": "alpha", "id": 99}]:
                        with self.assertRaises(jazmin.JazminValidationError) as refused:
                            writer.write_row(early)
                        self.assertEqual(str(refused.exception), "Row 7 is out of order for sorted_by [group, amount]")
                    self.assertEqual(writer.row_count, 7)
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.sorted_by, ["group", "amount"])
            # A sorted index on the first column of the order is not written: its values are found without one.
            self.assertEqual(reader.indexes, [{"column": "amount", "kind": "sorted"}])
            self.assertEqual([r["id"] for r in reader], list(range(8)))
            self.assertEqual([r["id"] for r in reader.find({"group": "alpha"})], [3, 4, 5, 6])
            self.assertEqual([r["id"] for r in reader.find({"amount": "1"})], [4, 5])
        # A file's order as its reader gives it; write() takes it too, and leaves no file when a row is out of order.
        jazmin.write(self.path, columns, rows, sorted_by=["id"])
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.sorted_by, ["id"])
            again = reader.sorted_by
        jazmin.write(self.path, columns, rows, sorted_by=again)
        other = self.folder / "other.jzm"
        with self.assertRaisesRegex(jazmin.JazminValidationError, r"Row 2 is out of order for sorted_by \[amount\]"):
            jazmin.write(other, columns, rows, sorted_by=["amount"])
        self.assertFalse(other.exists())

    def test_indexes_and_orders_that_cannot_be_are_refused_before_a_file_is_made(self):
        def refused(error, message, **options):
            with self.assertRaises(error) as raised:
                jazmin.Writer(self.path, COLUMNS, **options)
            self.assertIn(message, str(raised.exception))
            self.assertFalse(self.path.exists())

        refused(jazmin.JazminValidationError, "Column 'id': a trigram index is not supported on int", indexes=[("id", "trigram")])
        refused(jazmin.JazminValidationError, "Column 'blob': a sorted index is not supported on binary", indexes=[("blob", "sorted")])
        refused(jazmin.JazminValidationError, "Column 'extra': a sorted index is not supported on json", indexes=[{"column": "extra", "kind": "sorted"}])
        refused(jazmin.JazminValidationError, "Column 'id': unknown index kind 'hash'", indexes=[("id", "hash")])
        refused(jazmin.JazminValidationError, "'nowhere'", indexes=[("nowhere", "sorted")])
        refused(jazmin.JazminValidationError, "sorted_by: unknown column 'nowhere'", sorted_by=["nowhere"])
        refused(jazmin.JazminValidationError, "sorted_by: column 'id' is there twice", sorted_by=["id", "id"])
        refused(jazmin.JazminValidationError, "sorted_by: a json column cannot be sorted ('extra')", sorted_by=["extra"])
        refused(jazmin.JazminValidationError, "An index has its column and its kind: 'colour' is not known", indexes=[{"column": "id", "kind": "sorted", "colour": "red"}])
        refused(jazmin.JazminValidationError, "An index has its column and its kind", indexes=[{"column": "id"}])
        refused(jazmin.JazminValidationError, "An index has its column and its kind", indexes=[("id",)])
        refused(jazmin.JazminValidationError, "An index has its column and its kind", indexes=[("id", "sorted", "more")])
        for wrong in ["id", [5], [("id", 5)], [{"column": 1, "kind": "sorted"}], 5, [None]]:
            refused(TypeError, "An index is", indexes=wrong)
        for wrong in ["id", [5], 5, [None], [("id",)]]:
            refused(TypeError, "sorted_by is a list of column names", sorted_by=wrong)
        # None is as left out.
        with jazmin.Writer(self.path, COLUMNS, indexes=None, sorted_by=None):
            pass
        with jazmin.open(self.path) as reader:
            self.assertEqual((reader.indexes, reader.sorted_by), ([], []))



class TextOrders(Folder):
    """Other text orders (spec 6.7): a key of sorted_by may be {column, nocase, natural}."""

    NAMES = ["apple", "Banana", "café", "Cafe2", "Émile", "file1", "file10", "File2", "zebra", "Zoë"]
    COLUMNS = [{"name": "region", "type": "string"}, {"name": "name", "type": "string"}, {"name": "n", "type": "int"}]

    def rows(self, names):
        return [("A", name, n) for n, name in enumerate(names)]

    def test_a_table_sorted_ignoring_case_and_accents_is_written_in_that_order(self):
        jazmin.write(self.path, self.COLUMNS, self.rows(self.NAMES), sorted_by=[{"column": "name", "nocase": True}], chunk_rows=3)
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.sorted_by, [])
            self.assertEqual(reader.sort, [{"column": "name", "nocase": True}])
            self.assertEqual([row["name"] for row in reader], self.NAMES)
        with self.assertRaisesRegex(jazmin.JazminValidationError, r"Row 1 is out of order for sorted_by \[name \(nocase\)\]"):
            jazmin.write(self.folder / "other.jzm", self.COLUMNS, self.rows(["b", "A"]), sorted_by=[{"column": "name", "nocase": True}])

    def test_a_plain_leading_key_stays_sorted_by_and_the_order_reads_as_it_is_written(self):
        order = [{"column": "region"}, {"column": "name", "nocase": True, "natural": True}]
        jazmin.write(self.path, self.COLUMNS, self.rows(["file1", "File2", "file10"]), sorted_by=order)
        with jazmin.open(self.path) as reader:
            self.assertEqual((reader.sorted_by, reader.sort), (["region"], order))
            # The order read is one a writer takes again.
            jazmin.write(self.folder / "again.jzm", self.COLUMNS, self.rows(["a2", "A10"]), sorted_by=reader.sort)
        # Keys that are all plain are sorted_by.
        jazmin.write(self.folder / "plain.jzm", self.COLUMNS, self.rows(["a", "b"]), sorted_by=["region", {"column": "name"}])
        with jazmin.open(self.folder / "plain.jzm") as reader:
            self.assertEqual((reader.sorted_by, reader.sort), (["region", "name"], []))

    def test_keys_that_cannot_be_are_refused(self):
        def refused(error, message, sorted_by):
            with self.assertRaises(error) as raised:
                jazmin.Writer(self.path, self.COLUMNS, sorted_by=sorted_by)
            self.assertIn(message, str(raised.exception))

        refused(jazmin.JazminValidationError, "sort: nocase and natural are for string columns ('n' is int)", [{"column": "n", "natural": True}])
        refused(jazmin.JazminValidationError, "sorted_by: unknown option 'fold' (column, nocase, natural)", [{"column": "name", "fold": True}])
        refused(TypeError, "sorted_by: nocase must be True or False", [{"column": "name", "nocase": 1}])
        refused(TypeError, "sorted_by is a list of column names or of {column, nocase, natural}", [{"nocase": True}])

    def test_the_core_files_tables_read_their_orders(self):
        with jazmin.open(FIXTURES / "text-orders" / "rust-text-orders.jzm", table="files") as reader:
            self.assertEqual(reader.sort, [{"column": "region"}, {"column": "name", "nocase": True, "natural": True}])
            self.assertEqual([row["name"] for row in reader], ["file1", "File2", "file10", "item 3", "Item 20", "ítem 100"])


class Tables(Folder):
    A = {"name": "a", "columns": [{"name": "id", "type": "int", "nullable": False}, {"name": "at", "type": "string"}], "indexes": [("id", "sorted")], "sorted_by": ["at"]}
    B = {"name": "b", "columns": [{"name": "word", "type": "string"}]}
    C = {**A, "name": "c"}

    def test_a_file_of_several_tables_read_and_written_again(self):
        tables, rows = [], {}
        with jazmin.open(FIXTURES / "js-tables.jzm") as source:
            self.assertEqual(source.tables, ["people", "countries"])
            names = source.tables
        for name in names:
            with jazmin.open(FIXTURES / "js-tables.jzm", table=name) as table:
                tables.append({"name": name, "columns": table.columns, "indexes": table.indexes, "sorted_by": table.sorted_by})
                rows[name] = list(table)
        self.assertEqual(jazmin.write(self.path, rows=rows, tables=tables, chunk_rows=64), 505)
        with jazmin.open(self.path) as copy:
            self.assertEqual(copy.tables, ["people", "countries"])
            self.assertEqual(copy.verify()["checked_by"], "checksum")
            # The first table is the one that is read when none is named.
            self.assertEqual(list(copy), rows["people"])
        for given in tables:
            with jazmin.open(self.path, table=given["name"]) as copy, jazmin.open(FIXTURES / "js-tables.jzm", table=given["name"]) as source:
                self.assertEqual(copy.columns, given["columns"])
                self.assertEqual(list(copy), rows[given["name"]])
                self.assertEqual(copy.sorted_by, given["sorted_by"])
                for filter in [{"country": "ZA"}, {"country": {"gt": "NA"}}] + ([{"id": 250}, {"name": {"contains": "son"}}] if given["name"] == "people" else [{"people": {"gte": 100}}]):
                    self.assertEqual(list(copy.find(filter)), list(source.find(filter)), filter)
        with jazmin.open(self.path, table="people") as people, jazmin.open(self.path, table="countries") as countries:
            self.assertEqual(people.indexes, tables[0]["indexes"])
            # The countries are sorted by country: the sorted index asked for on it is not written.
            self.assertEqual((tables[1]["indexes"], countries.indexes), ([{"column": "country", "kind": "sorted"}], []))

    def test_tables_are_started_once_and_one_never_started_is_empty(self):
        with jazmin.Writer(self.path, tables=[self.A, self.B, self.C]) as writer:
            self.assertEqual((writer.table, [c["name"] for c in writer.columns]), ("a", ["id", "at"]))
            writer.write_row({"id": 1, "at": "m"})
            writer.write_row((2, "z"))
            for wrong, message in [("nope", "start_table: no table 'nope' was declared"), ("a", "Table 'a' has already been written")]:
                with self.assertRaises(jazmin.JazminValidationError) as refused:
                    writer.start_table(wrong)
                self.assertEqual(str(refused.exception), message)
            self.assertEqual((writer.table, writer.row_count), ("a", 2))
            # Out of the order they were declared in. Rows are now this table's: its names, its order from the start.
            writer.start_table("c")
            self.assertEqual((writer.table, writer.row_count, [c["name"] for c in writer.columns]), ("c", 0, ["id", "at"]))
            writer.write_row({"id": 7, "at": "a"})
            with self.assertRaisesRegex(jazmin.JazminValidationError, "The table has no column 'word'"):
                writer.write_row({"word": "x"})
            with self.assertRaisesRegex(jazmin.JazminValidationError, "Table 'a' has already been written"):
                writer.start_table("a")
            self.assertEqual(writer.row_count, 1)
            with self.assertRaises(TypeError):
                writer.start_table(5)
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.tables, ["a", "b", "c"])
            reader.verify()
        counts = {}
        for name in ["a", "b", "c"]:
            with jazmin.open(self.path, table=name) as table:
                counts[name] = list(table)
        self.assertEqual(counts, {"a": [{"id": 1, "at": "m"}, {"id": 2, "at": "z"}], "b": [], "c": [{"id": 7, "at": "a"}]})
        with self.assertRaisesRegex(ValueError, "The writer is closed"):
            writer.start_table("b")
        # A file of one table has no table to start, and its table has no name.
        with jazmin.Writer(self.path, COLUMNS) as one:
            self.assertEqual(one.table, "")
            with self.assertRaisesRegex(jazmin.JazminValidationError, "no table 'a' was declared"):
                one.start_table("a")

    def test_write_takes_the_rows_of_each_table_by_its_name(self):
        tables = [self.A, self.B, self.C]
        # In the order the tables were declared, whatever the order of the dict; a table left out is empty; rows may be any iterable.
        written = jazmin.write(self.path, rows={"c": iter([(1, "x")]), "a": [(5, "a"), (6, "b")]}, tables=tables)
        self.assertEqual(written, 3)
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.tables, ["a", "b", "c"])
            self.assertEqual([r["id"] for r in reader], [5, 6])
        with jazmin.open(self.path, table="b") as b, jazmin.open(self.path, table="c") as c:
            self.assertEqual((list(b), list(c)), ([], [{"id": 1, "at": "x"}]))
        other = self.folder / "other.jzm"
        for rows, error, message in [
            ({"a": [], "nobody": []}, jazmin.JazminValidationError, "rows: no table 'nobody' in tables"),
            ({"a": [], 5: []}, jazmin.JazminValidationError, "rows: no table 5 in tables"),
            ({"a": [(2, "b"), (1, "a")]}, jazmin.JazminValidationError, "Row 1 is out of order for sorted_by [at]"),
            ({"c": [("one", "a")]}, jazmin.JazminValidationError, "Column 'id' is int"),
            ([(1, "a")], TypeError, "With tables, rows is a dict of rows by table name"),
            (None, TypeError, "With tables, rows is a dict of rows by table name"),
        ]:
            with self.assertRaises(error) as refused:
                jazmin.write(other, rows=rows, tables=tables)
            self.assertIn(message, str(refused.exception))
            self.assertFalse(other.exists(), rows)
        with self.assertRaisesRegex(TypeError, "write takes the rows"):
            jazmin.write(other, COLUMNS)
        self.assertFalse(other.exists())

    def test_tables_that_cannot_be_are_refused_before_a_file_is_made(self):
        def refused(error, message, *given, **options):
            with self.assertRaises(error) as raised:
                jazmin.Writer(self.path, *given, **options)
            self.assertIn(message, str(raised.exception))
            self.assertFalse(self.path.exists())

        both = "A writer takes the columns of its one table, or tables"
        refused(TypeError, both)
        refused(TypeError, both, COLUMNS, tables=[self.A])
        refused(TypeError, both, None, tables=None)
        for wrong in ["a", 5, [5], ["a"], [None], [[self.A]]]:
            refused(TypeError, "A table is a dict", tables=wrong)
        refused(jazmin.JazminValidationError, "At least one table is required", tables=[])
        refused(jazmin.JazminValidationError, "Each table needs a name", tables=[{"columns": self.A["columns"]}])
        refused(jazmin.JazminValidationError, "Each table needs a name", tables=[self.A, {**self.B, "name": ""}])
        refused(jazmin.JazminValidationError, "Table 'a' is declared twice", tables=[self.A, self.B, self.A])
        refused(jazmin.JazminValidationError, "Table 'x' needs its columns", tables=[{"name": "x"}])
        refused(jazmin.JazminValidationError, "A table has its name, columns, indexes, sorted_by, partition_by and column_groups: 'colour' is not known", tables=[{**self.A, "colour": "red"}])
        refused(jazmin.JazminValidationError, "With tables, give indexes and sorted_by in each table", tables=[self.A], indexes=[("id", "sorted")])
        refused(jazmin.JazminValidationError, "With tables, give indexes and sorted_by in each table", tables=[self.A], sorted_by=["id"])
        refused(jazmin.JazminValidationError, "Table 'b': Column 'word': a sorted index is not supported", tables=[self.A, {"name": "b", "columns": [{"name": "word", "type": "json"}], "indexes": [("word", "sorted")]}])
        refused(jazmin.JazminValidationError, "Table 'c': sorted_by: unknown column 'nowhere'", tables=[self.A, self.B, {**self.C, "sorted_by": ["nowhere"]}])
        refused(TypeError, "A table's name is text", tables=[{**self.A, "name": 5}])
        refused(TypeError, "sorted_by is a list of column names", tables=[{**self.A, "sorted_by": "at"}])
        refused(TypeError, "A column is a dict", tables=[{**self.A, "columns": ["id"]}])
        # None for what a table may leave out is as left out.
        with jazmin.Writer(self.path, tables=[{**self.B, "indexes": None, "sorted_by": None}]) as writer:
            writer.write_row(("x",))
        with jazmin.open(self.path) as reader:
            self.assertEqual((reader.tables, list(reader)), (["b"], [{"word": "x"}]))


class Encrypted(Folder):
    """Files with a key or a password (spec 7.2 to 7.5). The test key and password are those of
    spec/fixtures/keys.json: made up, and published on purpose."""

    KEYS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))

    def refused(self, error, **opening):
        with self.assertRaises(error):
            jazmin.open(self.path, access_state=False, **opening)

    def test_a_file_with_a_key_opens_with_that_key_only(self):
        with jazmin.open(PLAIN) as source:
            columns, rows, indexes, metadata = source.columns, list(source), source.indexes, source.metadata
        key = jazmin.generate_key()
        self.assertRegex(key, r"^jzk1-[A-Za-z0-9_-]{48}$")
        self.assertNotEqual(key, jazmin.generate_key())
        written = jazmin.write(self.path, columns, rows, chunk_rows=64, indexes=indexes, metadata=metadata, key=key, codec="none")
        self.assertEqual(written, len(rows))
        plain = self.folder / "plain.jzm"
        jazmin.write(plain, columns, rows, chunk_rows=64, indexes=indexes, metadata=metadata, codec="none")
        with jazmin.open(self.path, key=key, access_state=False) as copy:
            self.assertTrue(copy.encrypted)
            self.assertEqual(copy.verify()["checked_by"], "encryption")
            self.assertEqual(copy.columns, columns)
            self.assertEqual(copy.indexes, indexes)
            self.assertEqual(copy.metadata, metadata)
            self.assertEqual(list(copy), rows)
            with jazmin.open(plain) as scanned:
                self.assertFalse(scanned.encrypted)
                for filter in [{"id": 250}, {"name": {"contains": "son"}}, {"name": None}, {"country": "ZA"}, {"active": None}]:
                    self.assertEqual(list(copy.find(filter)), list(scanned.find(filter)), filter)
        self.refused(jazmin.JazminKeyError)
        self.refused(jazmin.JazminKeyError, key=jazmin.generate_key())
        self.refused(jazmin.JazminKeyError, password=key)
        # What the plain file shows is not in the file with the key.
        secret, shown = self.path.read_bytes(), plain.read_bytes()
        self.assertEqual(secret[4], 1)
        for text in [b"country", b"Person 1", b"interop dataset"]:
            self.assertIn(text, shown)
            self.assertNotIn(text, secret)

    def test_a_file_with_a_password_opens_with_that_password_only(self):
        rows = [row(i) for i in range(200)]
        for given, rounds in [({"kdf_iterations": 1000}, 1000), ({"kdf_iterations": 2500}, 2500), ({}, 600_000)]:
            with jazmin.Writer(self.path, COLUMNS, password="correct horse 🐎", indexes=[("id", "sorted")], **given) as writer:
                writer.write_rows(rows)
            head = self.path.read_bytes()[:64]
            self.assertEqual(head[4], 3, "encrypted, with a password")
            self.assertEqual(int.from_bytes(head[56:60], "little"), rounds)
            with jazmin.open(self.path, password="correct horse 🐎") as copy:
                self.assertEqual(copy.verify()["checked_by"], "encryption")
                self.assertEqual(list(copy), rows)
                self.assertEqual([found["id"] for found in copy.find({"id": {"gte": 198}})], [198, 199])
        self.refused(jazmin.JazminKeyError)
        self.refused(jazmin.JazminKeyError, password="correct horse")
        self.refused(jazmin.JazminKeyError, key=self.KEYS["key"])

    def test_several_tables_and_nested_columns_with_a_key(self):
        tables = [
            {"name": "people", "columns": [{"name": "id", "type": "int"}, {"name": "tags", "type": "list", "item": {"name": "item", "type": "string"}}], "indexes": [("id", "sorted")]},
            {"name": "codes", "columns": [{"name": "code", "type": "string"}], "sorted_by": ["code"], "indexes": [("code", "trigram")]},
        ]
        people = [{"id": i, "tags": ["a", None, f"t{i % 3}"] if i % 4 else None} for i in range(500)]
        codes = [{"code": f"c{i:03d}"} for i in range(50)]
        key = self.KEYS["key"]
        jazmin.write(self.path, rows={"people": people, "codes": codes}, tables=tables, chunk_rows=100, key=key)
        with jazmin.open(self.path, key=key, access_state=False) as reader:
            self.assertEqual(reader.verify()["checked_by"], "encryption")
            self.assertEqual(reader.tables, ["people", "codes"])
            self.assertEqual(list(reader), people)
            self.assertEqual(list(reader.table("codes")), codes)
            self.assertEqual(list(reader.table("codes").find({"code": {"contains": "c04"}})), [{"code": f"c04{i}"} for i in range(10)])

    def test_a_key_or_a_password_that_cannot_be_used_is_refused_before_a_file_is_made(self):
        key = self.KEYS["key"]
        mistyped = key[:10] + ("B" if key[10] == "A" else "A") + key[11:]
        for error, message, given in [
            (jazmin.JazminValidationError, "Give a key or a password, not both", {"key": key, "password": "secret"}),
            (jazmin.JazminValidationError, "The password is empty", {"password": ""}),
            (jazmin.JazminValidationError, "kdf_iterations must be from 1000 to 10000000", {"password": "secret", "kdf_iterations": 999}),
            (jazmin.JazminValidationError, "kdf_iterations must be from 1000 to 10000000", {"password": "secret", "kdf_iterations": 10_000_001}),
            (jazmin.JazminKeyError, "checksum", {"key": mistyped}),
            (jazmin.JazminKeyError, "jzk1-", {"key": ""}),
            (jazmin.JazminKeyError, "", {"key": self.KEYS["bob"]}),
        ]:
            for write in [
                lambda: jazmin.Writer(self.path, COLUMNS, **given),
                lambda: jazmin.write(self.path, COLUMNS, [row(1)], **given),
            ]:
                with self.assertRaises(error) as raised:
                    write()
                self.assertIn(message, str(raised.exception), given)
                self.assertFalse(self.path.exists(), given)
        for given in [{"key": 5}, {"password": b"secret"}, {"password": "secret", "kdf_iterations": "many"}, {"password": "secret", "kdf_iterations": -1}]:
            with self.assertRaises((TypeError, OverflowError), msg=given):
                jazmin.Writer(self.path, COLUMNS, **given)
            self.assertFalse(self.path.exists(), given)
        # A file that was there is not touched by a writer that is refused.
        jazmin.write(self.path, COLUMNS, [row(1)])
        before = self.path.read_bytes()
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.Writer(self.path, COLUMNS, password="")
        self.assertEqual(self.path.read_bytes(), before)
        # A writer that is not refused writes the file anew: nothing of a longer file that was there is left.
        jazmin.write(self.path, COLUMNS, [row(i) for i in range(2000)])
        jazmin.write(self.path, COLUMNS, [row(1)])
        self.assertLess(abs(len(self.path.read_bytes()) - len(before)), 16)  # the time written may take a byte more
        self.assertEqual(self.read_with(), [row(1)])
        # The rounds are not looked at without a password; None is no key and no password.
        jazmin.write(self.path, COLUMNS, [row(1)], kdf_iterations=1, key=None, password=None)
        self.assertEqual(self.path.read_bytes()[4], 0)
        jazmin.write(self.path, COLUMNS, [row(1)], kdf_iterations=1, key=key)
        self.assertEqual(self.read_with(key=key), [row(1)])

    def read_with(self, **opening):
        with jazmin.open(self.path, access_state=False, **opening) as reader:
            reader.verify()
            return list(reader)

    def test_a_block_that_fails_leaves_no_file_with_a_key(self):
        with self.assertRaises(ZeroDivisionError):
            with jazmin.Writer(self.path, COLUMNS, key=self.KEYS["key"]) as writer:
                writer.write_row(row(1))
                1 / 0
        self.assertFalse(self.path.exists())

    def test_the_fixtures_the_core_wrote_with_the_test_key_and_password(self):
        with jazmin.open(PLAIN) as source:
            rows = list(source)
        with jazmin.open(FIXTURES / "rust-key.jzm", key=self.KEYS["key"], access_state=False) as reader:
            self.assertEqual(list(reader), rows)
        with jazmin.open(FIXTURES / "rust-password.jzm", password=self.KEYS["password"]) as reader:
            self.assertEqual(list(reader), rows)


class Shared(Folder):
    """Files shared with access keys (spec 7.6): the owner key reads everything, and each access key the rows and
    columns of its grant. The keys are those of spec/fixtures/keys.json: made up, and published on purpose."""

    KEYS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))
    JS = FIXTURES / "js-access.jzm"

    def access(self):
        return {
            "partition_by": "country",
            "column_groups": {"pii": ["balance", "blob"]},
            "grants": [
                {"key": self.KEYS["bob"], "rows": ["ZA"], "columns": ["*"], "label": "Bob"},
                {"key": self.KEYS["sally"], "rows": ["BW", "NA"], "columns": "*", "label": "Sally"},
            ],
        }

    def seen(self, path, key):
        with jazmin.open(path, key=key, access_state=False) as reader:
            if key.startswith("jzk1-"):  # only the owner checks the whole file
                reader.verify()
            return reader.columns, list(reader)

    def dataset(self):
        with jazmin.open(self.JS, key=self.KEYS["key"], access_state=False) as source:
            return source.columns, list(source), source.metadata

    def test_rows_that_come_mixed_are_regrouped_as_the_other_libraries_regroup_them(self):
        columns, rows, metadata = self.dataset()
        jazmin.write(self.path, columns, rows, chunk_rows=64, metadata=metadata, key=self.KEYS["key"], access=self.access(), regroup=True)
        theirs = FIXTURES / "js-regrouped-access.jzm"
        for name in ["key", "bob", "sally"]:
            self.assertEqual(self.seen(self.path, self.KEYS[name]), self.seen(theirs, self.KEYS[name]), name)
        _, stored = self.seen(self.path, self.KEYS["key"])
        self.assertNotEqual(stored, rows, "stored grouped, not as they came")
        self.assertEqual(sorted(stored, key=lambda row: row["id"]), sorted(rows, key=lambda row: row["id"]))
        # Only where it changes something, and keeps the order.
        with self.assertRaisesRegex(jazmin.JazminValidationError, "regroup applies to access-controlled files with partition_by"):
            jazmin.write(self.folder / "plain.jzm", columns, rows, regroup=True)
        with self.assertRaisesRegex(jazmin.JazminValidationError, r"regroup would break the sort order \[id\]"):
            jazmin.write(self.folder / "sorted.jzm", columns, rows, sorted_by=["id"], key=self.KEYS["key"], access=self.access(), regroup=True)
        self.assertFalse((self.folder / "sorted.jzm").exists())

    def test_each_key_reads_what_it_was_granted(self):
        columns, rows, metadata = self.dataset()
        written = jazmin.write(self.path, columns, rows, chunk_rows=64, metadata=metadata, key=self.KEYS["key"], access=self.access(), indexes=[("id", "sorted"), ("name", "trigram")])
        self.assertEqual(written, len(rows))
        self.assertEqual(self.path.read_bytes()[4], 5, "encrypted and access-controlled")
        # The owner reads every row and column, and uses the indexes.
        with jazmin.open(self.path, key=self.KEYS["key"], access_state=False) as owner:
            self.assertEqual(owner.verify()["checked_by"], "signature")
            self.assertEqual(owner.columns, columns)
            self.assertEqual(list(owner), rows)
            self.assertEqual(owner.metadata, metadata)
            self.assertEqual(owner.indexes, [{"column": "id", "kind": "sorted"}, {"column": "name", "kind": "trigram"}])
            self.assertEqual([found["id"] for found in owner.find({"id": 250})], [250])
        # Each key reads what the same key reads of the file the JavaScript library wrote with these grants.
        for name, countries, pii in [("bob", {"ZA"}, False), ("sally", {"BW", "NA"}, True)]:
            got_columns, got_rows = self.seen(self.path, self.KEYS[name])
            want_columns, want_rows = self.seen(self.JS, self.KEYS[name])
            self.assertEqual(got_columns, want_columns, name)
            self.assertEqual(got_rows, want_rows, name)
            self.assertEqual({found["country"] for found in got_rows}, countries, name)
            self.assertEqual("balance" in got_rows[0], pii, name)
            self.assertGreater(len(got_rows), 10)
        # A key that was granted nothing, another owner's key, a password and no key open nothing.
        other_owner = jazmin.generate_key()
        for given in [{"key": self.KEYS["carol"]}, {"key": other_owner}, {"key": jazmin.generate_access_key(other_owner)}, {"password": "x"}, {}]:
            with self.assertRaises(jazmin.JazminKeyError, msg=list(given)):
                jazmin.open(self.path, access_state=False, **given)

    def test_a_new_access_key_is_of_its_owner(self):
        owner = jazmin.generate_key()
        one, two = jazmin.generate_access_key(owner), jazmin.generate_access_key(owner)
        self.assertRegex(one, r"^jza1-[A-Za-z0-9_-]{59}$")
        self.assertNotEqual(one, two)
        for wrong in [one, "", "secret"]:
            with self.assertRaises(jazmin.JazminKeyError):
                jazmin.generate_access_key(wrong)
        rows = [{"id": i, "team": "red" if i < 30 else "blue", "pay": i * 10} for i in range(60)]
        columns = [{"name": "id", "type": "int"}, {"name": "team", "type": "string"}, {"name": "pay", "type": "int"}]
        access = {"partition_by": "team", "column_groups": {"money": ["pay"]}, "grants": [{"key": one, "rows": ["red"], "columns": ["*"]}, {"key": two}]}
        with jazmin.Writer(self.path, columns, key=owner, access=access) as writer:
            writer.write_rows(rows)
        self.assertEqual(self.seen(self.path, owner)[1], rows)
        self.assertEqual(self.seen(self.path, one)[1], [{"id": r["id"], "team": "red"} for r in rows[:30]])
        # Rows and columns left out of a grant are all of them.
        self.assertEqual(self.seen(self.path, two)[1], rows)

    def test_several_tables_and_an_int_partition(self):
        owner = self.KEYS["key"]
        tables = [
            {"name": "people", "columns": [{"name": "id", "type": "int"}, {"name": "branch", "type": "int"}, {"name": "pay", "type": "decimal"}], "partition_by": "branch", "column_groups": {"money": ["pay"]}},
            {"name": "branches", "columns": [{"name": "branch", "type": "int"}, {"name": "town", "type": "string"}], "partition_by": "branch"},
        ]
        people = [{"id": i, "branch": i // 20, "pay": Decimal(f"{i}.50")} for i in range(60)]
        branches = [{"branch": b, "town": f"town {b}"} for b in range(3)]
        # A grant's rows may be given as the values of the partition column: 1 is the partition "1".
        access = {"grants": [{"key": self.KEYS["bob"], "rows": [1], "columns": ["*", "money"]}, {"key": self.KEYS["sally"], "rows": ["0", "2"], "columns": ["*"]}]}
        jazmin.write(self.path, rows={"people": people, "branches": branches}, tables=tables, key=owner, access=access)
        with jazmin.open(self.path, key=owner, access_state=False) as reader:
            reader.verify()
            self.assertEqual(list(reader), people)
            self.assertEqual(list(reader.table("branches")), branches)
        with jazmin.open(self.path, key=self.KEYS["bob"], access_state=False) as bob:
            self.assertEqual(list(bob), people[20:40])
            self.assertEqual(list(bob.table("branches")), branches[1:2])
        with jazmin.open(self.path, key=self.KEYS["sally"], access_state=False) as sally:
            self.assertEqual(list(sally), [{"id": r["id"], "branch": r["branch"]} for r in people[:20] + people[40:]])
            self.assertEqual(list(sally.table("branches")), [branches[0], branches[2]])

    def test_access_that_cannot_be_is_refused_before_a_file_is_made(self):
        owner, bob = self.KEYS["key"], self.KEYS["bob"]
        columns = [{"name": "id", "type": "int"}, {"name": "team", "type": "string"}, {"name": "pay", "type": "float"}]
        grant = {"key": bob}
        for error, access, more in [
            (jazmin.JazminValidationError, {"partition_by": "nowhere"}, {}),
            (jazmin.JazminValidationError, {"partition_by": "pay"}, {}),
            (jazmin.JazminValidationError, {"column_groups": {"*": ["pay"]}}, {}),
            (jazmin.JazminValidationError, {"column_groups": {"bad name": ["pay"]}}, {}),
            (jazmin.JazminValidationError, {"column_groups": {"money": []}}, {}),
            (jazmin.JazminValidationError, {"column_groups": {"money": ["nowhere"]}}, {}),
            (jazmin.JazminValidationError, {"column_groups": {"a": ["pay"], "b": ["pay"]}}, {}),
            (jazmin.JazminValidationError, {"partition_by": "team", "column_groups": {"a": ["team"]}}, {}),
            (jazmin.JazminValidationError, {"column_groups": {"a": ["id"]}}, {"sorted_by": ["id"]}),
            (jazmin.JazminValidationError, {"grants": [{"key": bob, "columns": ["nowhere"]}]}, {}),
            (jazmin.JazminValidationError, {"grants": [grant, grant]}, {}),
            (jazmin.JazminValidationError, {"grants": [{"key": owner}]}, {}),
            (jazmin.JazminValidationError, {"grants": [{"key": bob, "surprise": 1}]}, {}),
            (jazmin.JazminValidationError, {"grants": [{"rows": "*"}]}, {}),
            (jazmin.JazminValidationError, {"surprise": 1}, {}),
            (jazmin.JazminKeyError, {"grants": [{"key": bob[:-1]}]}, {}),
            (TypeError, {"grants": "jza1-x"}, {}),
            (TypeError, {"grants": [bob]}, {}),
            (TypeError, {"grants": [{"key": bob, "rows": "ZA"}]}, {}),
            (TypeError, {"grants": [{"key": bob, "columns": 5}]}, {}),
            (TypeError, {"column_groups": ["pay"]}, {}),
            (TypeError, {"column_groups": {"money": "pay"}}, {}),
            (TypeError, {"partition_by": 5}, {}),
            (TypeError, "country", {}),
        ]:
            with self.assertRaises(error, msg=access):
                jazmin.Writer(self.path, columns, key=owner, access=access, **more)
            self.assertFalse(self.path.exists(), access)
        # Access needs the owner key: not a password, and not nothing. A key of another owner cannot grant bob's.
        for error, given in [
            (jazmin.JazminValidationError, {"password": "secret", "kdf_iterations": 1000}),
            (jazmin.JazminValidationError, {}),
            (jazmin.JazminValidationError, {"key": jazmin.generate_key()}),
            (jazmin.JazminValidationError, {"key": bob}),
        ]:
            with self.assertRaises(error, msg=list(given)):
                jazmin.Writer(self.path, columns, access={"grants": [grant]}, **given)
            self.assertFalse(self.path.exists(), list(given))
        # With tables, how each is divided is said in the table; and without access no table is divided.
        tables = [{"name": "t", "columns": columns, "partition_by": "team"}]
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.Writer(self.path, tables=tables, key=owner, access={"partition_by": "team"})
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.Writer(self.path, tables=tables, key=owner)
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.Writer(self.path, tables=[{"name": "t", "columns": columns, "column_groups": {"*": ["pay"]}}], key=owner, access={})
        self.assertFalse(self.path.exists())
        # Access with nothing in it is a shared file that only the owner opens.
        jazmin.write(self.path, columns, [{"id": 1, "team": "red", "pay": 1.5}], key=owner, access={})
        self.assertEqual(self.path.read_bytes()[4], 5)
        self.assertEqual(self.seen(self.path, owner)[1], [{"id": 1, "team": "red", "pay": 1.5}])
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(self.path, key=bob, access_state=False)


class Limited(Folder):
    """Grants that expire and online grants (spec 7.7), with the made-up keys of spec/fixtures/keys.json."""

    KEYS = Shared.KEYS
    COLUMNS = [{"name": "id", "type": "int"}, {"name": "team", "type": "string"}]
    ROWS = [{"id": i, "team": "red" if i < 5 else "blue"} for i in range(10)]

    def written(self, grants):
        jazmin.write(self.path, self.COLUMNS, self.ROWS, key=self.KEYS["key"], access={"partition_by": "team", "grants": grants})

    def rows(self, key, **given):
        with jazmin.open(self.path, key=key, access_state=False, **given) as reader:
            return list(reader)

    def test_a_key_that_expires_opens_the_file_until_its_time(self):
        bob, sally, erin = self.KEYS["bob"], self.KEYS["sally"], self.KEYS["erin"]
        # A time with another offset is the same moment; microseconds are left off.
        expires = datetime(2099, 1, 1, 2, 0, 0, 999, tzinfo=timezone(timedelta(hours=2)))
        moment = datetime(2099, 1, 1, tzinfo=timezone.utc)
        self.written([
            {"key": bob, "rows": ["red"], "expires": expires},
            {"key": sally, "expires": None},
            {"key": erin, "expires": datetime(2020, 1, 1, tzinfo=timezone.utc)},
        ])
        self.assertEqual(self.rows(bob), self.ROWS[:5])
        self.assertEqual(self.rows(bob, now=moment), self.ROWS[:5])
        for late in [moment + timedelta(milliseconds=1), datetime(2150, 6, 1, tzinfo=timezone.utc)]:
            with self.assertRaises(jazmin.JazminAccessExpiredError):
                self.rows(bob, now=late)
        with self.assertRaises(jazmin.JazminAccessExpiredError, msg="the clock set back"):
            self.rows(bob, now=datetime(2000, 1, 1, tzinfo=timezone.utc))
        # A key with no expiry and the owner are not limited; a grant that had expired is not in the file.
        self.assertEqual(self.rows(sally, now=datetime(2150, 6, 1, tzinfo=timezone.utc)), self.ROWS)
        self.assertEqual(self.rows(self.KEYS["key"], now=datetime(2150, 6, 1, tzinfo=timezone.utc)), self.ROWS)
        with self.assertRaises(jazmin.JazminKeyError):
            self.rows(erin)
        self.path.unlink()
        for wrong in [datetime(2099, 1, 1), 4070908800000, "2099-01-01T00:00:00Z", date(2099, 1, 1)]:
            with self.assertRaises(TypeError, msg=wrong):
                self.written([{"key": bob, "expires": wrong}])
            self.assertFalse(self.path.exists(), wrong)

    def test_an_online_key_opens_the_file_with_its_unlock_token_only(self):
        bob, carol, sally = self.KEYS["bob"], self.KEYS["carol"], self.KEYS["sally"]
        token, other = jazmin.generate_unlock_token(), jazmin.generate_unlock_token()
        self.assertRegex(token, r"^jzu1-[A-Za-z0-9_-]{48}$")
        self.assertNotEqual(token, other)
        late = datetime(2099, 1, 1, tzinfo=timezone.utc)
        self.written([
            {"key": carol, "rows": ["blue"], "unlock_token": token, "expires": late},
            {"key": bob, "unlock_token": None},
            {"key": sally, "unlock_token": other},
        ])
        with self.assertRaises(jazmin.JazminUnlockRequiredError):
            self.rows(carol)
        self.assertEqual(self.rows(carol, unlock_token=token), self.ROWS[5:])
        self.assertEqual(self.rows(sally, unlock_token=other), self.ROWS)
        with self.assertRaises(jazmin.JazminKeyError, msg="another grant's token"):
            self.rows(carol, unlock_token=other)
        with self.assertRaises(jazmin.JazminAccessExpiredError):
            self.rows(carol, unlock_token=token, now=late + timedelta(seconds=1))
        self.assertEqual(self.rows(bob), self.ROWS)
        self.assertEqual(self.rows(bob, unlock_token=token), self.ROWS)
        with jazmin.open(self.path, key=self.KEYS["key"]) as owner:
            self.assertEqual(owner.verify()["checked_by"], "signature")
        self.assertNotIn(token.encode(), self.path.read_bytes())
        self.path.unlink()
        for error, wrong in [(jazmin.JazminKeyError, ""), (jazmin.JazminKeyError, carol), (jazmin.JazminKeyError, token[:-1]), (TypeError, 5), (TypeError, b"jzu1-")]:
            with self.assertRaises(error, msg=wrong):
                self.written([{"key": carol, "unlock_token": wrong}])
            self.assertFalse(self.path.exists(), wrong)

    def test_the_four_grants_of_the_fixture_read_as_the_file_javascript_wrote(self):
        tokens = json.loads((FIXTURES.parent / "conformance" / "unlock-tokens.json").read_text(encoding="utf-8"))
        theirs, mine = tokens["js-access.jzm"]["carol"], jazmin.generate_unlock_token()
        expiry = datetime(2099, 1, 1, tzinfo=timezone.utc)
        with jazmin.open(Shared.JS, key=self.KEYS["key"]) as source:
            columns, rows, metadata = source.columns, list(source), source.metadata
        access = {
            "partition_by": "country",
            "column_groups": {"pii": ["balance", "blob"]},
            "grants": [
                {"key": self.KEYS["bob"], "rows": ["ZA"], "columns": ["*"], "label": "Bob"},
                {"key": self.KEYS["sally"], "rows": ["BW", "NA"], "columns": "*", "label": "Sally"},
                {"key": self.KEYS["carol"], "columns": ["*"], "label": "Carol", "unlock_token": mine, "expires": expiry},
                {"key": self.KEYS["erin"], "columns": ["*"], "label": "Erin", "expires": expiry},
            ],
        }
        jazmin.write(self.path, columns, rows, chunk_rows=64, metadata=metadata, key=self.KEYS["key"], access=access)
        for name in ["bob", "sally", "carol", "erin"]:
            seen = []
            for path, token in [(self.path, mine), (Shared.JS, theirs)]:
                with jazmin.open(path, key=self.KEYS[name], access_state=False, unlock_token=token if name == "carol" else None) as reader:
                    seen.append((reader.columns, list(reader)))
            self.assertEqual(seen[0], seen[1], name)
            self.assertGreater(len(seen[0][1]), 10, name)


class Files(Folder):
    """Embedded files (spec 6.8): a file stores other files, which are read back as they were stored."""

    COLUMNS = [{"name": "id", "type": "int"}]
    BIG = random.Random(1).randbytes(600_000)  # bytes that do not compress

    def listed(self, reader):
        return [(f["path"], f["type"], f["size"], f.get("actions")) for f in reader.files]

    def test_files_are_read_back_as_they_were_stored(self):
        on_disk = self.path.with_name("big.bin")
        on_disk.write_bytes(self.BIG)
        for given, opens in [({}, {}), ({"key": jazmin.generate_key()}, None), ({"password": "files", "kdf_iterations": 1000}, None)]:
            opens = given if opens is None else opens
            opens = {name: value for name, value in opens.items() if name != "kdf_iterations"}
            with jazmin.Writer(self.path, self.COLUMNS, codec="none", package={"entry": "index.html", "title": "A page"}, **given) as writer:
                writer.add_file("index.html", "<h1>Caf\u00e9</h1>")
                writer.write_row({"id": 1})
                # A file on disk is read from there, a block at a time; the same bytes again are stored once.
                writer.add_file("data/big.bin", file=on_disk)
                writer.add_file("data/copy.bin", bytearray(self.BIG), type="application/x-custom", groups=["b", "a"], actions={"save": False, "print": True})
                writer.add_file("empty.txt", b"")
                writer.write_row({"id": 2})
            with jazmin.open(self.path, **opens) as reader:
                self.assertEqual(self.listed(reader), [
                    ("data/big.bin", "application/octet-stream", 600_000, {}),
                    ("data/copy.bin", "application/x-custom", 600_000, {"save": False, "print": True}),
                    ("empty.txt", "text/plain", 0, {}),
                    ("index.html", "text/html", 14, {}),
                ], list(given))
                self.assertEqual(reader.read_file("index.html"), "<h1>Caf\u00e9</h1>".encode())
                self.assertEqual(reader.read_file("data/big.bin"), self.BIG)
                self.assertEqual(reader.read_file("data/copy.bin"), self.BIG)
                self.assertEqual(reader.read_file("empty.txt"), b"")
                self.assertEqual(reader.read_file_range("data/big.bin", 262_100, 262_200), self.BIG[262_100:262_200])
                self.assertEqual(reader.package, {"entry": "index.html", "title": "A page"})
                self.assertEqual(list(reader), [{"id": 1}, {"id": 2}])
                self.assertEqual(reader.verify()["unused_bytes"], 0)
            self.assertLess(self.path.stat().st_size, 700_000, "the same bytes are stored once")
            # Nothing of a stored file or of its path is in the clear in a file with a key or a password.
            written = self.path.read_bytes()
            self.assertEqual(b"index.html" in written, not given)
            self.assertEqual(self.BIG[:64] in written, not given)

    def test_write_takes_the_files_and_the_settings(self):
        files = [
            {"path": "index.html", "content": "<p>Hello</p>"},
            {"path": "img/dot.svg", "content": b"<svg/>", "actions": {"save": False}},
            {"path": "notes.txt", "file": str(self.path.with_name("notes.txt")), "type": "text/x-notes"},
        ]
        self.path.with_name("notes.txt").write_text("on disk", encoding="utf-8")
        written = jazmin.write(self.path, self.COLUMNS, [{"id": 1}], files=files, package={"entry": "index.html"})
        self.assertEqual(written, 1)
        with jazmin.open(self.path) as reader:
            self.assertEqual(self.listed(reader), [
                ("img/dot.svg", "image/svg+xml", 6, {"save": False}),
                ("index.html", "text/html", 12, {}),
                ("notes.txt", "text/x-notes", 7, {}),
            ])
            self.assertEqual(reader.read_file("notes.txt"), b"on disk")
            self.assertEqual(reader.package, {"entry": "index.html"})
        # A file with no files and no settings says nothing of them.
        jazmin.write(self.path, self.COLUMNS, [{"id": 1}], files=[], package=None)
        with jazmin.open(self.path) as reader:
            self.assertEqual((reader.files, reader.package), ([], None))

    def test_the_files_of_the_fixture_read_as_the_file_javascript_wrote(self):
        keys = Shared.KEYS
        with jazmin.open(FIXTURES / "js-files-key.jzm", key=keys["key"]) as theirs:
            files = [
                {"path": f["path"], "content": theirs.read_file(f["path"]), "type": f["type"], "groups": f["groups"]}
                for f in theirs.files
            ]
            jazmin.write(self.path, theirs.columns, list(theirs), key=keys["key"], files=files, package=theirs.package, metadata=theirs.metadata)
            with jazmin.open(self.path, key=keys["key"]) as mine:
                self.assertEqual(mine.files, theirs.files)
                self.assertEqual(len(mine.files), 5)
                for f in mine.files:
                    self.assertEqual(mine.read_file(f["path"]), theirs.read_file(f["path"]), f["path"])
                self.assertEqual(mine.package, theirs.package)
                self.assertEqual(list(mine), list(theirs))

    def test_a_document_that_changes_its_rows_reads_as_the_others_wrote_it(self):
        # What it may change (spec 7.9), and how its viewers show the revealed values of masked columns (7.6.8).
        keys = Shared.KEYS
        for name in ("js-edit-key.jzm", "rust-edit-key.jzm"):
            with jazmin.open(FIXTURES / name, key=keys["key"]) as theirs:
                files = [{"path": f["path"], "content": theirs.read_file(f["path"])} for f in theirs.files]
                jazmin.write(self.path, theirs.columns, list(theirs), key=keys["key"], files=files, package=theirs.package)
                with jazmin.open(self.path, key=keys["key"]) as mine:
                    self.assertEqual(mine.package, theirs.package, name)
                    self.assertEqual(list(mine), list(theirs), name)
                    package = mine.package
        self.assertEqual(package["edit"], {"key": ["claim"], "columns": ["region", "status", "amount", "due", "note"], "add": True, "delete": True})
        self.assertEqual(package["masks"], {"note": {"reveal": "column", "seconds": 30, "whenHidden": True, "idleSeconds": 120, "export": False}})

    def test_edit_and_mask_settings_that_do_not_fit_are_refused(self):
        columns = [{"name": "claim", "type": "string", "nullable": False}, {"name": "note", "type": "string"}]
        V, T = jazmin.JazminValidationError, TypeError
        for error, package, message in [
            (V, {"edit": {"key": ["claim"]}}, "package.edit allows nothing"),
            (V, {"edit": {"key": [], "columns": ["note"]}}, "package.edit.key: give the column"),
            (V, {"edit": {"key": ["claim"], "columns": ["age"]}}, "package.edit.columns: no column 'age'"),
            (V, {"edit": {"key": ["claim"], "columns": ["note"], "sort": 1}}, "package.edit: unknown setting 'sort'"),
            (T, {"edit": {"key": "claim", "columns": ["note"]}}, "package.edit.key is a list"),
            (T, {"edit": {"key": ["claim"], "add": 1}}, "package.edit.add is True or False"),
            (V, {"masks": {"note": {"reveal": "never"}}}, "package.masks.note.reveal: 'value' or 'column'"),
            (V, {"masks": {"note": {"seconds": 86401}}}, "package.masks.note.seconds: a whole number of seconds from 0 to 86400"),
            (T, {"masks": {"note": {"idleSeconds": True}}}, "package.masks.note.idleSeconds is a whole number"),
            (V, {"masks": {"note": {"blink": True}}}, "package.masks.note: unknown setting 'blink'"),
        ]:
            with self.subTest(package=package):
                with self.assertRaises(error) as raised:
                    jazmin.write(self.path, columns, [], package=package)
                self.assertIn(message, str(raised.exception))
        jazmin.write(self.path, columns, [], package={"edit": {"key": ["claim"], "columns": ["note"], "add": True, "delete": False}, "masks": {"note": {"seconds": 0}}})
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.package, {"edit": {"key": ["claim"], "columns": ["note"], "add": True, "delete": False}, "masks": {"note": {"seconds": 0}}})

    def test_what_cannot_be_stored_is_refused(self):
        writer = jazmin.Writer(self.path, self.COLUMNS)
        writer.add_file("a.txt", b"one")
        missing = self.path.with_name("missing.bin")
        for error, args, given in [
            (jazmin.JazminValidationError, ("a.txt", b"two"), {}),
            (jazmin.JazminValidationError, ("", b"two"), {}),
            (jazmin.JazminValidationError, ("../b.txt", b"two"), {}),
            (jazmin.JazminValidationError, ("a\\b.txt", b"two"), {}),
            (jazmin.JazminValidationError, ("b.txt", b"two"), {"actions": {"delete": True}}),
            (jazmin.JazminValidationError, ("b.txt", b"two"), {"groups": [""]}),
            (jazmin.JazminValidationError, ("b.txt", b"two"), {"type": ""}),
            (jazmin.JazminValidationError, ("b.txt",), {}),
            (jazmin.JazminValidationError, ("b.txt", b"two"), {"file": str(missing)}),
            (TypeError, ("b.txt", 5), {}),
            (TypeError, ("b.txt", [1, 2]), {}),
            (TypeError, (5, b"two"), {}),
            (TypeError, ("b.txt", b"two"), {"actions": {"save": "no"}}),
            (TypeError, ("b.txt", b"two"), {"actions": ["save"]}),
            (TypeError, ("b.txt", b"two"), {"groups": "team"}),
            (TypeError, ("b.txt", b"two"), {"type": 5}),
            (OSError, ("b.txt",), {"file": str(missing)}),
        ]:
            with self.assertRaises(error, msg=(args, given)):
                writer.add_file(*args, **given)
        # A refusal leaves the writer as it was.
        writer.add_file("b.txt", b"two", groups=["team", "*"])
        writer.finish()
        with jazmin.open(self.path) as reader:
            self.assertEqual([f["path"] for f in reader.files], ["a.txt", "b.txt"])
        with self.assertRaises(ValueError):
            writer.add_file("c.txt", b"three")
        self.path.unlink()
        # Settings that are not known, an entry that is not stored (the file is then given up), and a shared file.
        for error, given in [
            (jazmin.JazminValidationError, {"files": [{"path": "index.html", "content": ""}], "package": {"entry": "index.html", "colour": "red"}}),
            (TypeError, {"package": "index.html"}),
            (TypeError, {"package": {"title": 5}}),
            (TypeError, {"files": {"path": "a.txt"}}),
            (TypeError, {"files": ["a.txt"]}),
            (jazmin.JazminValidationError, {"files": [{"path": "a.txt", "content": b"", "colour": "red"}]}),
            (jazmin.JazminValidationError, {"files": [{"content": b""}]}),
            (jazmin.JazminValidationError, {"package": {"entry": "index.html"}}),
        ]:
            with self.assertRaises(error, msg=given):
                jazmin.write(self.path, self.COLUMNS, [{"id": 1}], **given)
            self.assertFalse(self.path.exists(), given)


class Documents(Folder):
    """The settings of a document (spec 6.8), given as the readers give them back (`Reader.package`)."""

    TABLES = [{"name": "people", "columns": [{"name": "id", "type": "int"}]}, {"name": "countries", "columns": [{"name": "id", "type": "int"}]}]
    FILES = [{"path": path, "content": path} for path in ["index.html", "pages/people.html", "lib/app.js", "style.css", "data.csv"]]
    PACKAGE = {
        "entry": "index.html",
        "title": "Report",
        "allowedOrigins": ["https://api.example.com", "https://cdn.example.com:8443"],
        "allowWasm": True,
        "pdf": {"format": "Letter", "landscape": True, "margin": {"top": "12mm", "right": "1cm", "bottom": "0.5in", "left": "0"}, "scale": 0.9, "printBackground": False, "preferCSSPageSize": True},
        "online": "optional",
        "pages": [
            {"path": "index.html", "title": "Summary"},
            {"path": "pages/people.html", "title": "People", "online": "required", "table": "people", "pdf": {"format": "A5", "scale": 2}, "actions": {"print": False, "image": True}},
        ],
        "files": ["lib/", "style.css"],
    }

    def written(self, package):
        jazmin.write(self.path, None, {"people": [{"id": 1}]}, tables=self.TABLES, files=self.FILES, package=package)
        with jazmin.open(self.path) as reader:
            return reader.package

    def test_every_setting_is_read_back_as_it_was_given(self):
        self.assertEqual(self.written(self.PACKAGE), self.PACKAGE)
        # What a reader gives can be given to a writer: tuples for lists, and None for what is not there.
        given = {**self.PACKAGE, "allowedOrigins": tuple(self.PACKAGE["allowedOrigins"]), "files": None, "allowWasm": None}
        expected = {name: value for name, value in self.PACKAGE.items() if name not in ("files", "allowWasm")}
        self.assertEqual(self.written(given), expected)
        # With pages the first is the entry when none is given.
        self.assertEqual(self.written({"pages": [{"path": "style.css", "title": "Styles"}]}), {"entry": "style.css", "pages": [{"path": "style.css", "title": "Styles"}]})
        self.assertEqual(self.written({"allowWasm": False, "pdf": {"scale": 1}}), {"allowWasm": False, "pdf": {"scale": 1}})
        self.assertEqual(self.written({}), {})

    def test_page_settings_for_the_pdfs_of_a_file(self):
        with jazmin.Writer(self.path, [{"name": "id", "type": "int"}]) as writer:
            writer.add_file("index.html", "<h1>Page</h1>", actions={"print": False, "pdf": {"format": "A5", "margin": {"top": "12mm", "bottom": "0.5in"}}})
            writer.add_file("no.html", "", actions={"pdf": False})
            with self.assertRaises(jazmin.JazminValidationError):
                writer.add_file("bad.html", "", actions={"pdf": {"format": "A7"}})
            with self.assertRaises(jazmin.JazminValidationError):
                writer.add_file("bad.html", "", actions={"pdf": {"colour": True}})
            with self.assertRaises(TypeError):
                writer.add_file("bad.html", "", actions={"pdf": "A4"})
            with self.assertRaises(TypeError):
                writer.add_file("bad.html", "", actions={"save": {"format": "A4"}})
        with jazmin.open(self.path) as reader:
            self.assertEqual({f["path"]: f["actions"] for f in reader.files}, {
                "index.html": {"print": False, "pdf": {"format": "A5", "margin": {"top": "12mm", "bottom": "0.5in"}}},
                "no.html": {"pdf": False},
            })

    def test_the_document_of_the_fixture_is_written_again(self):
        key = Shared.KEYS["key"]
        with jazmin.open(FIXTURES / "js-document-key.jzm", key=key) as theirs:
            files = [{"path": f["path"], "content": theirs.read_file(f["path"]), "type": f["type"], "actions": f["actions"]} for f in theirs.files]
            jazmin.write(self.path, theirs.columns, list(theirs), key=key, files=files, package=theirs.package)
            with jazmin.open(self.path, key=key) as mine:
                self.assertEqual(mine.files, theirs.files)
                self.assertEqual(mine.package, theirs.package)
                self.assertEqual(mine.package["pdf"], {"format": "Letter", "landscape": True, "scale": 0.9})
                self.assertEqual([f["actions"] for f in mine.files if f["path"] == "index.html"], [{"print": False, "pdf": {"format": "A5", "margin": {"top": "12mm"}}}])

    def test_settings_that_cannot_be_are_refused(self):
        def changed(**members):
            return {**self.PACKAGE, **members}

        def page(**members):
            return changed(pages=[self.PACKAGE["pages"][0], {**self.PACKAGE["pages"][1], **members}])

        def pdf(**members):
            return changed(pdf={**self.PACKAGE["pdf"], **members})

        for error, package in [
            (jazmin.JazminValidationError, changed(allowedOrigins=["https://api.example.com/"])),
            (jazmin.JazminValidationError, changed(allowedOrigins=["http://api.example.com"])),
            (jazmin.JazminValidationError, changed(allowedOrigins=[])),
            (jazmin.JazminValidationError, changed(online="always")),
            (jazmin.JazminValidationError, changed(colour="red")),
            (jazmin.JazminValidationError, changed(edit={"tables": ["people"]})),
            (jazmin.JazminValidationError, pdf(format="B5")),
            (jazmin.JazminValidationError, pdf(scale=3)),
            (jazmin.JazminValidationError, pdf(margin={"top": "12"})),
            (jazmin.JazminValidationError, pdf(margin={"middle": "12mm"})),
            (jazmin.JazminValidationError, pdf(colour=True)),
            (jazmin.JazminValidationError, page(path="nothing.html")),
            (jazmin.JazminValidationError, page(path="index.html")),
            (jazmin.JazminValidationError, page(title="")),
            (jazmin.JazminValidationError, page(table="cities")),
            (jazmin.JazminValidationError, page(online="sometimes")),
            (jazmin.JazminValidationError, page(actions={"save": False})),
            (jazmin.JazminValidationError, page(order=1)),
            (jazmin.JazminValidationError, changed(pages=[{"title": "No path"}])),
            (jazmin.JazminValidationError, changed(pages=[{"path": "index.html"}])),
            (jazmin.JazminValidationError, changed(entry="data.csv")),
            (jazmin.JazminValidationError, changed(files=["nothing.js"])),
            (jazmin.JazminValidationError, changed(files=["img/"])),
            (jazmin.JazminValidationError, changed(files=["style.css", "style.css"])),
            (TypeError, changed(allowedOrigins="https://api.example.com")),
            (TypeError, changed(allowedOrigins=[5])),
            (TypeError, changed(allowWasm="yes")),
            (TypeError, changed(allowWasm=1)),
            (TypeError, changed(online=True)),
            (TypeError, changed(pdf="A4")),
            (TypeError, pdf(format=4)),
            (TypeError, pdf(landscape="yes")),
            (TypeError, pdf(scale="1")),
            (TypeError, pdf(scale=True)),
            (TypeError, pdf(margin="12mm")),
            (TypeError, pdf(margin={"top": 12})),
            (TypeError, changed(pages={"path": "index.html", "title": "x"})),
            (TypeError, changed(pages=["index.html"])),
            (TypeError, page(title=5)),
            (TypeError, page(table=5)),
            (TypeError, page(actions=["print"])),
            (TypeError, page(actions={"print": "no"})),
            (TypeError, changed(files="lib/")),
            (TypeError, changed(files=[5])),
        ]:
            with self.assertRaises(error, msg=package):
                self.written(package)
            self.assertFalse(self.path.exists(), package)


class SavedShapes(Folder):
    """Saved export shapes (spec 6.8): given as `Reader.shapes` gives them back, and run by name."""

    TABLES = [
        {"name": "people", "columns": [{"name": "id", "type": "int"}, {"name": "country", "type": "string"}]},
        {"name": "countries", "columns": [{"name": "country", "type": "string"}, {"name": "people", "type": "int"}]},
    ]
    ROWS = {"people": [(1, "ZA"), (2, "ZA"), (3, "BW")], "countries": [("ZA", 2), ("BW", 1)]}
    BY_COUNTRY = {"$groupBy": "country", "$sort": ["country"], "$rows": {"country": "country", "people": {"$count": True}}}

    def written(self, shapes, **given):
        jazmin.write(self.path, None, self.ROWS, tables=self.TABLES, shapes=shapes, **given)
        return jazmin.open(self.path, **given)

    def test_shapes_are_read_back_and_run(self):
        shapes = [
            {"name": "People by country", "shape": self.BY_COUNTRY, "description": "How many people live in each country", "default": True},
            {"name": "Countries", "shape": {"$rows": {"code": "country", "people": "people"}}, "table": "countries", "groups": ["finance", "audit"]},
            {"name": "Ids", "shape": {"$rows": "id", "$limit": 2}, "description": None, "default": False, "table": None, "groups": None},
        ]
        expected = [
            {"name": "Countries", "description": None, "default": False, "table": "countries", "shape": shapes[1]["shape"]},
            {"name": "Ids", "description": None, "default": False, "table": None, "shape": shapes[2]["shape"]},
            {"name": "People by country", "description": "How many people live in each country", "default": True, "table": None, "shape": self.BY_COUNTRY},
        ]
        for given in [{}, {"key": jazmin.generate_key()}]:
            with self.written(shapes, **given) as reader:
                self.assertEqual(reader.shapes, expected)
                self.assertEqual(json.loads(reader.to_json("People by country")), [{"country": "BW", "people": 1}, {"country": "ZA", "people": 2}])
                self.assertEqual(json.loads(reader.to_json("Ids")), [1, 2])
                self.assertEqual(json.loads(reader.to_json("Countries")), [{"code": "ZA", "people": 2}, {"code": "BW", "people": 1}])
                self.assertEqual(reader.files, [])
                # What a reader gives can be given to a writer.
                again = reader.shapes
            with self.written(tuple(again), **given) as reader:
                self.assertEqual(reader.shapes, expected)
        # A writer takes them too; none given, none kept.
        with jazmin.Writer(self.path, [{"name": "id", "type": "int"}], shapes=[{"name": "Ids", "shape": {"$rows": "id"}}]) as writer:
            writer.write_row((7,))
        with jazmin.open(self.path) as reader:
            self.assertEqual([s["name"] for s in reader.shapes], ["Ids"])
            self.assertEqual(reader.to_json("Ids"), "[7]")
        with self.written(None) as reader:
            self.assertEqual(reader.shapes, [])
        with self.written([]) as reader:
            self.assertEqual(reader.shapes, [])

    def test_the_shapes_of_the_fixture_are_written_again(self):
        key = Shared.KEYS["key"]
        with jazmin.open(FIXTURES / "js-shapes-key.jzm", key=key) as theirs:
            tables = [{"name": name, "columns": theirs.table(name).columns} for name in ("people", "countries")]
            rows = {name: list(theirs.table(name)) for name in ("people", "countries")}
            jazmin.write(self.path, None, rows, tables=tables, key=key, shapes=theirs.shapes)
            with jazmin.open(self.path, key=key) as mine:
                self.assertEqual(mine.shapes, theirs.shapes)
                self.assertEqual(len(mine.shapes), 5)
                for shape in mine.shapes:
                    self.assertEqual(mine.to_json(shape["name"]), theirs.to_json(shape["name"]), shape["name"])

    def test_shapes_that_cannot_be_kept_are_refused(self):
        rows = {"$rows": "id"}
        for error, shapes in [
            (jazmin.JazminValidationError, [{"name": "", "shape": rows}]),
            (jazmin.JazminValidationError, [{"shape": rows}]),
            (jazmin.JazminValidationError, [{"name": "a"}]),
            (jazmin.JazminValidationError, [{"name": "a", "shape": rows}, {"name": "a", "shape": rows}]),
            (jazmin.JazminValidationError, [{"name": "a", "shape": {"$rows": "salary"}}]),
            (jazmin.JazminValidationError, [{"name": "a", "shape": rows, "table": "cities"}]),
            (jazmin.JazminValidationError, [{"name": "a", "shape": rows, "colour": "red"}]),
            (jazmin.JazminValidationError, [{"name": "a", "shape": rows, "groups": [""]}]),
            (jazmin.JazminValidationError, [{"name": "a", "shape": rows, "default": True}, {"name": "b", "shape": rows, "default": True}]),
            (jazmin.JazminValidationError, [{"name": "a", "shape": {"$rows": {1: "id"}}}]),
            (TypeError, {"name": "a", "shape": rows}),
            (TypeError, "a"),
            (TypeError, ["a"]),
            (TypeError, [{"name": 5, "shape": rows}]),
            (TypeError, [{"name": "a", "shape": "id"}]),
            (TypeError, [{"name": "a", "shape": [rows]}]),
            (TypeError, [{"name": "a", "shape": rows, "description": 5}]),
            (TypeError, [{"name": "a", "shape": rows, "default": "yes"}]),
            (TypeError, [{"name": "a", "shape": rows, "table": 5}]),
            (TypeError, [{"name": "a", "shape": rows, "groups": "finance"}]),
            (TypeError, [{"name": "a", "shape": rows, "groups": [5]}]),
        ]:
            with self.assertRaises(error, msg=shapes):
                self.written(shapes)
            self.assertFalse(self.path.exists(), shapes)
        # In a shared file too: the owner lists the shape, which is for every key.
        owner = Shared.KEYS["key"]
        jazmin.write(self.path, None, self.ROWS, tables=self.TABLES, shapes=[{"name": "a", "shape": rows}], key=owner, access={})
        with jazmin.open(self.path, key=owner) as reader:
            self.assertEqual([s["name"] for s in reader.shapes], ["a"])
            self.assertEqual(reader.to_json("a"), "[1,2,3]")


class SharedFiles(Folder):
    """Embedded files and saved shapes in a file shared with access keys (spec 6.8): a key sees the group "*", the
    groups named as the partitions it was granted, and those its grant's `files` names ("*" for every group)."""

    KEYS = Shared.KEYS
    COLUMNS = [{"name": "id", "type": "int"}, {"name": "country", "type": "string"}, {"name": "pay", "type": "int"}]
    ROWS = [(1, "ZA", 10), (2, "ZA", 20), (3, "BW", 30)]

    def write(self, grants, files=(), shapes=None, package=None):
        access = {"partition_by": "country", "column_groups": {"secret": ["pay"]}, "grants": grants}
        with jazmin.Writer(self.path, self.COLUMNS, key=self.KEYS["key"], access=access, shapes=shapes, package=package) as writer:
            for path, content, groups in files:
                writer.add_file(path, content, groups=groups)
            writer.write_rows(self.ROWS)

    def seen(self, key):
        with jazmin.open(self.path, key=self.KEYS[key], access_state=False) as reader:
            return [f["path"] for f in reader.files], [s["name"] for s in reader.shapes], {f["path"]: reader.read_file(f["path"]) for f in reader.files}

    def test_each_key_sees_the_files_and_shapes_of_its_groups(self):
        files = [
            ("index.html", "<h1>Pay</h1>", None),
            ("za.txt", b"ZA", ["ZA"]),
            ("logo.svg", b"<svg/>", ["template"]),
            ("board.txt", b"board", ["board"]),
        ]
        shapes = [
            {"name": "Ids", "shape": {"$rows": "id"}},
            {"name": "Pay", "shape": {"$rows": {"id": "id", "pay": "pay"}}, "groups": ["finance"]},
        ]
        grants = [
            {"key": self.KEYS["bob"], "rows": ["ZA"], "columns": ["*"], "files": ["template", "template"]},
            {"key": self.KEYS["sally"], "rows": ["BW"], "files": ("finance",)},
            {"key": self.KEYS["erin"], "rows": [], "columns": ["*"], "files": None},
        ]
        self.write(grants, files, shapes, {"entry": "index.html", "title": "Pay"})
        everyone = (["index.html"], ["Ids"])
        for key, (paths, names) in {
            "key": (["board.txt", "index.html", "logo.svg", "za.txt"], ["Ids", "Pay"]),
            "bob": (["index.html", "logo.svg", "za.txt"], ["Ids"]),
            "sally": (["index.html"], ["Ids", "Pay"]),
            "erin": everyone,
        }.items():
            listed, shown, contents = self.seen(key)
            self.assertEqual((sorted(listed), shown), (paths, names), key)
            for path, content, _ in files:
                if path in paths:
                    self.assertEqual(contents[path], content.encode() if isinstance(content, str) else content, (key, path))
        with jazmin.open(self.path, key=self.KEYS["bob"]) as reader:
            self.assertEqual(reader.package["entry"], "index.html")
            with self.assertRaises(jazmin.JazminValidationError):
                reader.read_file("board.txt")
        # "*": every file group.
        self.write([{"key": self.KEYS["bob"], "rows": [], "files": "*"}], files)
        self.assertEqual(sorted(self.seen("bob")[0]), ["board.txt", "index.html", "logo.svg", "za.txt"])

    def test_a_shape_a_key_sees_and_cannot_run_is_refused(self):
        pay = [{"name": "Pay", "shape": {"$rows": {"id": "id", "pay": "pay"}}, "groups": ["finance"]}]
        for grant in [
            {"key": self.KEYS["bob"], "columns": ["*"], "files": ["finance"], "label": "Bob"},
            {"key": self.KEYS["bob"], "columns": ["*"], "files": "*", "label": "Bob"},
        ]:
            with self.assertRaises(jazmin.JazminValidationError, msg=grant) as raised:
                self.write([grant], shapes=pay)
            self.assertIn("Saved shape 'Pay' doesn't fit access key", str(raised.exception))
            self.assertIn("(Bob)", str(raised.exception))
            self.assertFalse(self.path.exists())
        # A key that does not see the shape, or sees its columns, is no reason to refuse it.
        self.write([{"key": self.KEYS["bob"], "columns": ["*"]}, {"key": self.KEYS["sally"], "files": ["finance"]}], shapes=pay)
        self.assertEqual(self.seen("sally")[1], ["Pay"])

    def test_files_that_are_not_names_are_refused(self):
        for files in ["template", 5, b"template", [5], {"template": True}]:
            with self.assertRaises(TypeError, msg=files):
                self.write([{"key": self.KEYS["bob"], "files": files}])
            self.assertFalse(self.path.exists(), files)


class Locks(Folder):
    """Locks of stored files (spec 6.8.1): a key that sees a locked file reads it once `unlock` opens its lock, with
    a password, an unlock token (`jzf1-...`) or both. Only in a file shared with access keys."""

    KEYS = Shared.KEYS
    COLUMNS = SharedFiles.COLUMNS
    ROWS = SharedFiles.ROWS
    PASSWORD = "correct horse battery staple"

    def access(self):
        return {"partition_by": "country", "grants": [{"key": self.KEYS["bob"], "rows": ["ZA"]}]}

    def test_a_locked_file_is_read_once_its_lock_is_opened(self):
        token = jazmin.generate_file_unlock_token()
        self.assertTrue(token.startswith("jzf1-"), token)
        self.assertNotEqual(token, jazmin.generate_file_unlock_token())
        locks = [
            {"id": "contracts", "password": self.PASSWORD, "iterations": 1000},
            {"id": "board", "unlock_token": token, "key_service": "https://keys.example.com/jazmin"},
            {"id": "both", "password": self.PASSWORD, "unlock_token": token, "iterations": 1000, "key_service": None},
        ]
        with jazmin.Writer(self.path, self.COLUMNS, key=self.KEYS["key"], access=self.access(), locks=locks, package={"keyService": "https://keys.example.com/file"}) as writer:
            writer.write_rows(self.ROWS)
            writer.add_file("open.txt", "open")
            writer.add_file("contract.txt", "signed", lock="contracts")
            writer.add_file("minutes.txt", b"minutes", lock="board")
            writer.add_file("both.txt", b"both", lock="both", groups=["ZA"])
            with self.assertRaises(jazmin.JazminValidationError) as raised:
                writer.add_file("other.txt", b"x", lock="nobody")
            self.assertIn("nobody", str(raised.exception))
        with jazmin.open(self.path, key=self.KEYS["bob"], access_state=False) as bob:
            self.assertIn("file-locks", bob.writer_features)
            self.assertEqual(bob.package["keyService"], "https://keys.example.com/file")
            self.assertEqual({f["path"]: f["lock"] for f in bob.files}, {"open.txt": None, "contract.txt": "contracts", "minutes.txt": "board", "both.txt": "both"})
            self.assertEqual(
                [(lock["id"], lock["kind"], lock["unlocked"], lock["key_service"]) for lock in bob.locks],
                [("board", "online", False, "https://keys.example.com/jazmin"), ("both", "both", False, "https://keys.example.com/file"), ("contracts", "password", False, None)],
            )
            self.assertEqual(bob.read_file("open.txt"), b"open")
            for path in ("contract.txt", "minutes.txt", "both.txt"):
                with self.assertRaises(jazmin.JazminFileLockedError, msg=path):
                    bob.read_file(path)
            with self.assertRaises(jazmin.JazminKeyError):
                bob.unlock("contracts", password="wrong horse")
            with self.assertRaises(jazmin.JazminKeyError):
                bob.unlock("board", unlock_token=jazmin.generate_file_unlock_token())
            with self.assertRaises(jazmin.JazminValidationError):
                bob.unlock("both", password=self.PASSWORD)
            bob.unlock("contracts", password=self.PASSWORD)
            bob.unlock("board", unlock_token=token)
            bob.unlock("both", password=self.PASSWORD, unlock_token=token)
            self.assertEqual([bob.read_file(p) for p in ("contract.txt", "minutes.txt", "both.txt")], [b"signed", b"minutes", b"both"])
        with jazmin.open(self.path, key=self.KEYS["key"], access_state=False) as owner:
            owner.verify()
            self.assertEqual([lock["unlocked"] for lock in owner.locks], [True, True, True])
            self.assertEqual(owner.read_file("both.txt"), b"both")
            self.assertEqual(list(owner), [dict(zip(("id", "country", "pay"), r)) for r in self.ROWS])

    def test_write_takes_the_locks_and_each_file_its_lock(self):
        locks = [{"id": "contracts", "password": self.PASSWORD, "iterations": 1000}]
        files = [{"path": "contract.txt", "content": "signed", "lock": "contracts"}, {"path": "open.txt", "content": "open", "lock": None}]
        jazmin.write(self.path, self.COLUMNS, self.ROWS, key=self.KEYS["key"], access=self.access(), locks=locks, files=files)
        with jazmin.open(self.path, key=self.KEYS["bob"], access_state=False) as bob:
            self.assertEqual({f["path"]: f["lock"] for f in bob.files}, {"contract.txt": "contracts", "open.txt": None})
            bob.unlock("contracts", password=self.PASSWORD)
            self.assertEqual(bob.read_file("contract.txt"), b"signed")

    def test_locks_that_cannot_be_are_refused(self):
        def write(locks, **options):
            options.setdefault("key", self.KEYS["key"])
            options.setdefault("access", self.access())
            jazmin.write(self.path, self.COLUMNS, self.ROWS, locks=locks, **options)

        token = jazmin.generate_file_unlock_token()
        for locks in ["contracts", {"id": "contracts"}, [5], [{"id": 5, "password": "x"}], [{"id": "a", "password": 5}], [{"id": "a", "password": "p", "iterations": True}], [{"id": "a", "password": "p", "iterations": "1000"}], [{"id": "a", "unlock_token": b"jzf1-"}]]:
            with self.assertRaises(TypeError, msg=locks):
                write(locks)
            self.assertFalse(self.path.exists(), locks)
        for locks, options, said in [
            ([{"password": self.PASSWORD}], {}, "needs its id"),
            ([{"id": "a", "password": self.PASSWORD, "colour": "red"}], {}, "'colour' is not known"),
            ([{"id": "a"}], {}, "a"),
            ([{"id": "a", "password": self.PASSWORD, "iterations": 999}], {}, "iterations"),
            ([{"id": "a", "password": self.PASSWORD, "iterations": -1}], {}, "iterations"),
            ([{"id": "a", "unlock_token": "jzf1-nonsense"}], {}, ""),
            ([{"id": "a", "password": self.PASSWORD, "key_service": "https://keys.example.com"}], {}, "keyService"),
            ([{"id": "a", "unlock_token": token, "key_service": "http://keys.example.com"}], {}, "keyService"),
            ([{"id": "a", "password": self.PASSWORD}, {"id": "a", "password": self.PASSWORD}], {}, "'a'"),
            ([{"id": "a", "password": self.PASSWORD}], {"access": None}, "Locks need a file shared with access keys"),
        ]:
            with self.assertRaises((jazmin.JazminValidationError, jazmin.JazminKeyError), msg=locks) as raised:
                write(locks, **options)
            self.assertIn(said, str(raised.exception), locks)
            self.assertFalse(self.path.exists(), locks)
        # A file given a lock no lock has is refused, and no file is left.
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.write(self.path, self.COLUMNS, self.ROWS, key=self.KEYS["key"], access=self.access(), files=[{"path": "a.txt", "content": "a", "lock": "nobody"}])
        self.assertFalse(self.path.exists())
        with self.assertRaises(TypeError):
            jazmin.write(self.path, self.COLUMNS, self.ROWS, key=self.KEYS["key"], access=self.access(), files=[{"path": "a.txt", "content": "a", "lock": 5}])


class Masks(Folder):
    """Masked columns (spec 7.6.8): a key granted a masked column is told it is there, sees what it shows, and reads
    it once its lock is opened. A column's `mask` names the lock, and what the masked values show."""

    KEYS = Shared.KEYS
    PASSWORD = "correct horse battery staple"
    COLUMNS = [
        {"name": "id", "type": "int"},
        {"name": "country", "type": "string"},
        {"name": "name", "type": "string", "mask": {"lock": "people", "show": {"first": 1, "last": 3}, "rows": {"id": {"gte": 2}}}},
        {"name": "card", "type": "string", "mask": {"lock": "people", "show": {"keep_format": True}}},  # the last 4 kept
        {"name": "score", "type": "int", "mask": {"lock": "scores"}},
    ]
    ROWS = [(1, "ZA", "Thandi", "4111-1111-1111-4821", 10), (2, "ZA", "Pieter", "5500 0000 0000 0004", 20), (3, "BW", "Mpho", None, 30)]

    def locks(self):
        return [{"id": "people", "password": self.PASSWORD, "iterations": 1000}, {"id": "scores", "password": "scores", "iterations": 1000}]

    def access(self, grants=None):
        return {
            "partition_by": "country",
            "grants": grants or [
                {"key": self.KEYS["bob"], "rows": ["ZA"], "columns": ["*", "mask.name", "mask.card"], "label": "Bob"},
                {"key": self.KEYS["sally"], "columns": "*", "label": "Sally"},
                {"key": self.KEYS["erin"], "columns": ["*"], "label": "Erin"},
            ],
        }

    def write(self, columns=None, **options):
        options.setdefault("key", self.KEYS["key"])
        options.setdefault("access", self.access())
        options.setdefault("locks", self.locks())
        jazmin.write(self.path, columns or self.COLUMNS, self.ROWS, **options)

    def opened(self, who):
        return jazmin.open(self.path, key=self.KEYS[who], access_state=False)

    def test_a_masked_column_is_seen_masked_until_its_lock_opens(self):
        self.write()
        with self.opened("key") as owner:
            owner.verify()
            self.assertIn("masked-columns", owner.writer_features)
            self.assertEqual([m["column"] for m in owner.masked], ["name", "card", "score"])
            self.assertEqual(
                [{k: r[k] for k in ("id", "name", "name_shown", "name_unmasked", "card", "card_shown", "score")} for r in owner],
                [
                    {"id": 1, "name": None, "name_shown": None, "name_unmasked": "Thandi", "card": "4111-1111-1111-4821", "card_shown": "••••-••••-••••-4821", "score": 10},
                    {"id": 2, "name": "Pieter", "name_shown": "P••••ter", "name_unmasked": None, "card": "5500 0000 0000 0004", "card_shown": "•••• •••• •••• 0004", "score": 20},
                    {"id": 3, "name": "Mpho", "name_shown": "••••", "name_unmasked": None, "card": None, "card_shown": None, "score": 30},
                ],
            )
        with self.opened("bob") as bob:
            self.assertEqual([(m["column"], m["group"], m["lock"]["id"], m["lock"]["unlocked"], m["shown"], m["unmasked"], m["at"]) for m in bob.masked], [
                ("name", "mask.name", "people", False, "name_shown", "name_unmasked", 2),
                ("card", "mask.card", "people", False, "card_shown", None, 2),
            ])
            self.assertEqual(bob.columns and [c["name"] for c in bob.columns], ["id", "country", "name_shown", "name_unmasked", "card_shown"])
            self.assertEqual([(r["id"], r["name_shown"], r["name_unmasked"], r["card_shown"]) for r in bob], [(1, None, "Thandi", "••••-••••-••••-4821"), (2, "P••••ter", None, "•••• •••• •••• 0004")])
            bob.unlock("people", password=self.PASSWORD)
            self.assertEqual([(r["id"], r["name"], r["card"]) for r in bob], [(1, None, "4111-1111-1111-4821"), (2, "Pieter", "5500 0000 0000 0004")])
            with self.assertRaises(jazmin.JazminValidationError):
                bob.unlock("scores", password="scores")
        with self.opened("sally") as sally:
            self.assertEqual([m["column"] for m in sally.masked], ["name", "card", "score"])
            self.assertNotIn("score", [c["name"] for c in sally.columns])
            sally.unlock("scores", password="scores")
            self.assertEqual([r["score"] for r in sally], [10, 20, 30])
        with self.opened("erin") as erin:
            self.assertEqual((erin.masked, [c["name"] for c in erin.columns]), ([], ["id", "country"]))

    def test_with_tables_each_table_has_its_masks(self):
        tables = [
            {"name": "people", "columns": self.COLUMNS, "partition_by": "country"},
            {"name": "notes", "columns": [{"name": "id", "type": "int"}, {"name": "note", "type": "string", "mask": {"lock": "scores", "show": {"last": 3}}}]},
        ]
        grants = [{"key": self.KEYS["bob"], "rows": "*", "columns": ["*", "mask.note"]}]
        jazmin.write(self.path, tables=tables, rows={"people": self.ROWS, "notes": [(1, "a secret")]}, key=self.KEYS["key"], access={"grants": grants}, locks=self.locks())
        with self.opened("bob") as bob:
            notes = bob.table("notes")
            self.assertEqual([(m["column"], m["shown"]) for m in notes.masked], [("note", "note_shown")])
            self.assertEqual(list(notes), [{"id": 1, "note_shown": "••••ret"}])
            self.assertEqual(bob.table("people").masked, [])
            notes.unlock("scores", password="scores")
            self.assertEqual(list(bob.table("notes")), [{"id": 1, "note": "a secret", "note_shown": "••••ret"}])

    def test_a_mask_whose_column_group_has_other_columns_is_refused(self):
        columns = lambda **card: [{"name": "id", "type": "int"}, {"name": "card", "type": "string", **card}, {"name": "note", "type": "string"}]
        access = {"grants": [{"key": self.KEYS["bob"], "columns": ["*"]}]}
        rows = {"t": [(1, "x1111", "private")], "u": [(1, "x1111", "private")]}
        for where in ("t", "u"):
            for group in ("mask.card", "mask.card.open"):
                for show in ("none", {"last": 2}):
                    with self.subTest(where=where, group=group, show=show):
                        groups = lambda name: {"column_groups": {group: ["note"]}} if name == where else {}
                        tables = [{"name": "t", "columns": columns(mask={"lock": "scores", "show": show}), **groups("t")}, {"name": "u", "columns": columns(), **groups("u")}]
                        with self.assertRaises(jazmin.JazminValidationError) as raised:
                            jazmin.write(self.path, tables=tables, rows=rows, key=self.KEYS["key"], access=access, locks=self.locks())
                        self.assertIn(f"the column group '{group}' that it needs has other columns, in table '{where}'", str(raised.exception))
                        self.assertFalse(self.path.exists())

    def test_a_masked_column_can_show_a_column_the_owner_fills(self):
        columns = [
            {"name": "id", "type": "int"},
            {"name": "country", "type": "string"},
            {"name": "salary", "type": "int", "mask": {"lock": "scores", "show": {"column": "band"}}},
            {"name": "band", "type": "string"},
        ]
        jazmin.write(self.path, columns, [(1, "ZA", 1000, "B2")], key=self.KEYS["key"], access=self.access([{"key": self.KEYS["bob"], "columns": "*"}]), locks=self.locks())
        with self.opened("bob") as bob:
            self.assertEqual([(m["column"], m["shown"]) for m in bob.masked], [("salary", "band")])
            self.assertEqual(list(bob), [{"id": 1, "country": "ZA", "band": "B2"}])

    def test_masks_that_cannot_be_are_refused(self):
        name = lambda mask, **more: [{"name": "id", "type": "int"}, {"name": "country", "type": "string"}, {"name": "name", "type": "string", "mask": mask, **more}]
        for columns in [
            name("people"),
            name({"lock": 5}),
            name({"lock": "people", "show": 4}),
            name({"lock": "people", "show": ["last", 4]}),
            name({"lock": "people", "show": {"last": "4"}}),
            name({"lock": "people", "show": {"last": True}}),
            name({"lock": "people", "show": {"keep_format": "yes"}}),
            name({"lock": "people", "show": {"column": 5}}),
        ]:
            with self.assertRaises(TypeError, msg=columns):
                self.write(columns)
            self.assertFalse(self.path.exists(), columns)
        for columns, options, said in [
            (name({"show": "none"}), {}, "needs the lock that opens it"),
            (name({"lock": "people", "colour": "red"}), {}, "'colour' is not known"),
            (name({"lock": "people", "show": "last4"}), {}, "show is 'none'"),
            (name({"lock": "people", "show": {}}), {}, "show needs last, first, keep_format or column"),
            (name({"lock": "people", "show": {"last": 65}}), {}, "from 0 to 64"),
            (name({"lock": "people", "show": {"last": -1}}), {}, "from 0 to 64"),
            (name({"lock": "people", "show": {"keepFormat": True}}), {}, "'keepFormat' is not known"),
            (name({"lock": "people", "show": {"keep_format": False}}), {}, "keep_format"),
            (name({"lock": "people", "show": {"keep_format": True, "first": 1}}), {}, "keep_format"),
            (name({"lock": "people", "show": {"column": "id", "last": 1}}), {}, "alone"),
            (name({"lock": "people", "show": {"column": "nothing"}}), {}, "'nothing' is not a column"),
            (name({"lock": "people", "rows": {"nothing": 1}}), {}, "nothing"),
            (name({"lock": "nobody"}), {}, "nobody"),
            (name({"lock": "people"}), {"access": None, "locks": None}, "masked columns need an access-controlled file"),
            (name({"lock": "people"}, type="binary"), {}, "name"),
            ([{"name": "id", "type": "int"}, {"name": "country", "type": "string", "mask": {"lock": "people"}}], {}, "country"),
            ([{"name": "tags", "type": "list", "item": {"type": "string", "mask": {"lock": "people"}}}], {}, "mask"),
        ]:
            with self.assertRaises(jazmin.JazminValidationError, msg=columns) as raised:
                self.write(columns, **options)
            self.assertIn(said, str(raised.exception), columns)
            self.assertFalse(self.path.exists(), columns)
        # A mask of None is no mask.
        jazmin.write(self.path, name(None), [(1, "ZA", "Thandi")], key=self.KEYS["key"], access=self.access([{"key": self.KEYS["bob"], "columns": "*"}]))
        with self.opened("bob") as bob:
            self.assertEqual(bob.masked, [])

class Links(Folder):
    """Links between tables (spec 6.6): spec/fixtures/links/links.json written, read back and checked, and each
    library's file of it checked the same."""

    FIXTURE = json.loads((FIXTURES / "links" / "links.json").read_text(encoding="utf-8"))

    def write_fixture(self, **options):
        tables = [{"name": t["name"], "columns": t["columns"], **({"sorted_by": t["sortedBy"]} if "sortedBy" in t else {})} for t in self.FIXTURE["tables"]]
        rows = {t["name"]: [[Decimal(v) if c["type"] == "decimal" and v is not None else v for v, c in zip(row, t["columns"])] for row in t["rows"]] for t in self.FIXTURE["tables"]}
        jazmin.write(self.path, tables=tables, rows=rows, **options)
        return self.path

    def assert_as_the_fixture_says(self, path):
        with jazmin.open(path) as reader:
            self.assertEqual(reader.links, self.FIXTURE["links"])
            self.assertEqual(reader.metadata["title"], self.FIXTURE["metadata"]["title"])
            checks = [
                {"name": c["name"], "rows": c["rows"], "empty": c["empty"], "missing": c["missing"], "examples": c["examples"],
                 "duplicateTargets": c["duplicate_targets"], "duplicateExamples": c["duplicate_examples"], "method": c["method"]}
                for c in reader.check_links()
            ]
            self.assertEqual(checks, self.FIXTURE["checks"])
            self.assertEqual(reader.check_links(limit=1)[0]["examples"], [["C3"]])
            self.assertEqual(reader.check_links(1)[0]["from"], {"table": "transactions", "columns": ["clientId"]})

    def test_links_are_written_read_and_checked_as_the_fixture_says(self):
        self.assert_as_the_fixture_says(self.write_fixture(links=self.FIXTURE["links"], metadata=self.FIXTURE["metadata"]))
        for name in ("js-links.jzm", "dotnet-links.jzm", "rust-links.jzm"):
            self.assert_as_the_fixture_says(FIXTURES / "links" / name)

    def test_links_are_checked_when_written(self):
        client = self.FIXTURE["links"][0]
        for links, message in [
            ([{**client, "to": {"table": "nope", "columns": ["clientId"]}}], "Link 'client': to table 'nope' isn't in the file"),
            ([client, client], "Link 'client' is declared twice"),
            ([{**client, "from": {"table": "transactions", "columns": ["amount"]}}], "Link 'client': transactions.amount is decimal but clients.clientId is string"),
            ([{"name": "x"}], "Link 'x': from needs { table, columns }"),
            (5, "links must be an array of { name, from: { table, columns }, to: { table, columns } }"),
        ]:
            with self.assertRaises(jazmin.JazminValidationError) as refused:
                self.write_fixture(links=links)
            self.assertEqual(str(refused.exception), message)
        self.assertFalse(self.path.exists(), "no file is left")
        with jazmin.open(self.write_fixture(links=[], metadata={"jazmin.links": [client], "title": "T"})) as reader:
            self.assertEqual((reader.links, reader.metadata), ([], {"title": "T"}))

if __name__ == "__main__":
    unittest.main()
