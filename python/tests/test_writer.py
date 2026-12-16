"""Writing from Python: Python values into a file, read back by the reader; what is refused; a file that is given up.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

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


if __name__ == "__main__":
    unittest.main()
