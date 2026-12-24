"""Updates from Python (spec 11.1): a file's rows and metadata changed and written again in its place, as the
JavaScript library changes them.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import itertools
import json
import os
import queue
import shutil
import signal
import tempfile
import threading
import unittest
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
KEYS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))
UTC = timezone.utc


def python_row(columns, given):
    """A row of update-changes.json (canonical values, as in dataset.json) as Python values for its columns."""
    out = {}
    for column in columns:
        value = given.get(column["name"])
        if value is not None and column["type"] == "int":
            value = int(value)
        elif value is not None and column["type"] == "datetime":
            value = datetime.fromisoformat(value.replace("Z", "+00:00"))
        out[column["name"]] = value
    return out


def tables_of(path, **options):
    """Each table of a file: its columns, sort order and rows."""
    with jazmin.open(path, **options) as first:
        names = first.tables or [""]
    out = {}
    for name in names:
        with jazmin.open(path, table=name or None, **options) as reader:
            reader.verify()
            out[name] = (reader.columns, reader.sorted_by, list(reader))
    return out


class Folder(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-update-"))
        self.addCleanup(shutil.rmtree, self.folder, True)

    def copy(self, name):
        path = self.folder / name
        shutil.copyfile(FIXTURES / name, path)
        return path

    def people(self, rows, sorted_by=None):
        path = self.folder / "people.jzm"
        columns = [
            {"name": "id", "type": "int", "nullable": False},
            {"name": "name", "type": "string"},
            {"name": "score", "type": "float"},
            {"name": "balance", "type": "decimal"},
            {"name": "joined", "type": "datetime"},
        ]
        jazmin.write(path, columns, rows, sorted_by=sorted_by)
        return path


class Fixture(Folder):
    def test_the_update_fixture_is_the_update_the_core_and_javascript_make(self):
        given = json.loads((FIXTURES / "update-changes.json").read_text(encoding="utf-8"))
        path = self.copy(given["source"])
        columns = {name: table[0] for name, table in tables_of(path).items()}
        tables = {}
        for name, changes in given["tables"].items():
            rows = lambda key: [python_row(columns[name], row) for row in changes.get(key, [])]
            tables[name] = {
                "insert": rows("insert"),
                "upsert": rows("upsert"),
                "key_columns": changes.get("keyColumns"),
                "delete": changes.get("delete"),
                "set": changes.get("set"),
                "where": changes.get("where"),
            }
        done = jazmin.update(path, tables=tables, metadata=given["metadata"])
        self.assertEqual(
            done,
            {
                "row_count": 404,
                "inserted": 2,
                "updated": 11,
                "deleted": 98,
                "tables": {
                    "people": {"row_count": 404, "inserted": 2, "updated": 11, "deleted": 98},
                    "countries": {"row_count": 8, "inserted": 3, "updated": 2, "deleted": 0},
                },
            },
        )
        self.assertEqual(os.listdir(self.folder), [given["source"]], "nothing is left beside the file")
        self.assertEqual(tables_of(path), tables_of(FIXTURES / "rust-update-tables.jzm"))
        with jazmin.open(path) as ours, jazmin.open(FIXTURES / "rust-update-tables.jzm") as theirs:
            self.assertEqual(ours.metadata, theirs.metadata)
            self.assertEqual(ours.metadata["version"], 2)


class Changes(Folder):
    def test_rows_change_where_they_are(self):
        path = self.people([(i, f"p{i}", i / 2, Decimal(f"{i}.50"), None) for i in range(1, 7)])
        done = jazmin.update(
            path,
            insert=[{"id": 10, "name": "inserted"}],
            upsert=[(3, "three", None, None, None), {"id": 11, "name": "new"}],
            key_columns=["id"],
            delete={"id": {"in": [5]}},
            set={"score": 0, "joined": datetime(2026, 1, 2, tzinfo=UTC)},
            where={"id": {"lte": 2}},
            metadata={"note": "changed"},
        )
        self.assertEqual(done, {"row_count": 7, "inserted": 2, "updated": 3, "deleted": 1})
        with jazmin.open(path) as reader:
            self.assertEqual([(row["id"], row["name"], row["score"]) for row in reader], [
                (1, "p1", 0.0), (2, "p2", 0.0), (3, "three", None), (4, "p4", 2.0), (6, "p6", 3.0),
                (10, "inserted", None), (11, "new", None),
            ])
            self.assertEqual(next(reader.find({"id": 1}))["joined"], datetime(2026, 1, 2, tzinfo=UTC))
            self.assertEqual(next(reader.find({"id": 4}))["balance"], Decimal("4.50"))
            self.assertEqual(reader.metadata, {"note": "changed"})

    def test_a_sorted_table_takes_rows_at_their_place(self):
        path = self.people([(i, f"p{i}", None, None, None) for i in (10, 20, 30)], sorted_by=["id"])
        done = jazmin.update(path, insert=[(25, "a", None, None, None), (5, "b", None, None, None)], set={"id": 35}, where={"id": 10})
        self.assertEqual(done, {"row_count": 5, "inserted": 2, "updated": 1, "deleted": 0})
        with jazmin.open(path) as reader:
            self.assertEqual([row["id"] for row in reader], [5, 20, 25, 30, 35])
            self.assertEqual(reader.sorted_by, ["id"])

    def test_an_encrypted_file_is_written_again_with_its_password(self):
        path = self.copy("js-password.jzm")
        done = jazmin.update(path, delete={"id": {"gte": 10}}, password=KEYS["password"])
        self.assertEqual(done["row_count"], 10)
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(path)
        with jazmin.open(path, password=KEYS["password"]) as reader:
            self.assertEqual(len(reader), 10)

    def test_tables_gives_the_counts_of_the_tables_named_there(self):
        path = self.copy("js-tables.jzm")
        done = jazmin.update(path, tables={"countries": {"delete": {"country": "ZA"}}})
        self.assertEqual(done["tables"], {"countries": {"row_count": 4, "inserted": 0, "updated": 0, "deleted": 1}})
        self.assertEqual(done["row_count"], 500, "the first table, copied as it was")
        with jazmin.open(path, table="countries") as countries:
            self.assertEqual(len(countries), 4)

    def test_no_changes_writes_the_same_rows(self):
        path = self.copy("js-plain.jzm")
        before = tables_of(path)
        self.assertEqual(jazmin.update(path)["row_count"], len(before[""][2]))
        self.assertEqual(tables_of(path), before)


class TablesInAnyOrder(Folder):
    """`tables` is a dict of each table's changes by its name, and the order of a dict's names means nothing. The
    file's first table named after another was refused, as if its changes were given twice (issue #555)."""

    NAMES = ("a", "b", "c")

    def three(self):
        path = self.folder / "three.jzm"
        columns = [{"name": "id", "type": "int"}, {"name": "of", "type": "string"}]
        jazmin.write(
            path,
            tables=[{"name": name, "columns": columns} for name in self.NAMES],
            rows={name: [{"id": 1, "of": name}, {"id": 2, "of": name}] for name in self.NAMES},
        )
        return path

    def assert_refused_for_both(self, path, **changes):
        before = path.read_bytes()
        with self.assertRaises(jazmin.JazminValidationError) as raised:
            jazmin.update(path, **changes)
        self.assertEqual(
            str(raised.exception), "tables: give table 'a''s changes either in tables or with the other arguments, not both"
        )
        self.assertEqual(path.read_bytes(), before, "the file is as it was")
        self.assertEqual(os.listdir(self.folder), [path.name], "nothing is left beside it")

    def test_the_two_orders_of_two_tables(self):
        path = self.folder / "two.jzm"
        tables = [{"name": name, "columns": [{"name": "id", "type": "int"}]} for name in ("a", "b")]
        jazmin.write(path, tables=tables, rows={"a": [{"id": 1}], "b": [{"id": 1}]})
        counts = {"row_count": 2, "inserted": 1, "updated": 0, "deleted": 0}
        done = jazmin.update(path, tables={"a": {"insert": [{"id": 2}]}, "b": {"insert": [{"id": 2}]}})
        self.assertEqual(done["tables"], {"a": counts, "b": counts})
        done = jazmin.update(path, tables={"b": {"insert": [{"id": 3}]}, "a": {"insert": [{"id": 3}]}})
        counts = {"row_count": 3, "inserted": 1, "updated": 0, "deleted": 0}
        self.assertEqual(done["tables"], {"a": counts, "b": counts})
        self.assertEqual({**done, "tables": None}, {**counts, "tables": None}, "the first table's counts")
        for name, (_, _, rows) in tables_of(path).items():
            self.assertEqual(rows, [{"id": 1}, {"id": 2}, {"id": 3}], name)

    def test_every_order_of_the_names_gives_the_same_file(self):
        results = {}
        for order in itertools.permutations(self.NAMES):
            path = self.three()
            changes = {
                "a": {"insert": [{"id": 3, "of": "a"}]},
                "b": {"delete": {"id": 1}},
                "c": {"set": {"of": "changed"}, "where": {"id": 2}},
            }
            done = jazmin.update(path, tables={name: changes[name] for name in order})
            self.assertEqual(os.listdir(self.folder), [path.name], order)
            results[order] = (done, tables_of(path))
        done, tables = results[self.NAMES]
        self.assertEqual(
            done["tables"],
            {
                "a": {"row_count": 3, "inserted": 1, "updated": 0, "deleted": 0},
                "b": {"row_count": 1, "inserted": 0, "updated": 0, "deleted": 1},
                "c": {"row_count": 2, "inserted": 0, "updated": 1, "deleted": 0},
            },
        )
        self.assertEqual(tables["a"][2], [{"id": 1, "of": "a"}, {"id": 2, "of": "a"}, {"id": 3, "of": "a"}])
        self.assertEqual(tables["b"][2], [{"id": 2, "of": "b"}])
        self.assertEqual(tables["c"][2], [{"id": 1, "of": "c"}, {"id": 2, "of": "changed"}])
        self.assertEqual(len(results), 6)
        for order, result in results.items():
            self.assertEqual(result, (done, tables), order)

    def test_some_of_the_tables_with_the_first_named_last(self):
        for order in (("a", "b"), ("b", "a"), ("a", "c"), ("c", "a"), ("b", "c"), ("c", "b")):
            path = self.three()
            done = jazmin.update(path, tables={name: {"delete": {"id": 2}} for name in order})
            self.assertEqual(sorted(done["tables"]), sorted(order), order)
            for name, (_, _, rows) in tables_of(path).items():
                self.assertEqual(len(rows), 1 if name in order else 2, (order, name))

    def test_the_first_table_named_last_with_other_changes_of_tables(self):
        # Renamed in the same update: its changes are given by the name it has.
        path = self.three()
        done = jazmin.update(
            path,
            rename_tables={"a": "z"},
            tables={"c": {"delete": {"id": 1}}, "a": {"insert": [{"id": 3, "of": "a"}]}},
        )
        self.assertEqual(done["tables"]["z"], {"row_count": 3, "inserted": 1, "updated": 0, "deleted": 0})
        self.assertEqual({name: len(rows) for name, (_, _, rows) in tables_of(path).items()}, {"z": 3, "b": 2, "c": 1})
        # Another table taken away, and one added.
        path = self.three()
        jazmin.update(
            path,
            remove_tables=["b"],
            add_tables=[{"name": "d", "columns": [{"name": "n", "type": "int"}], "rows": [{"n": 1}]}],
            tables={"c": {"delete": {"id": 1}}, "a": {"delete": {"id": 2}}},
        )
        self.assertEqual({name: len(rows) for name, (_, _, rows) in tables_of(path).items()}, {"a": 1, "c": 1, "d": 1})
        # A file of the fixtures, whose first table is 'people'.
        path = self.copy("js-tables.jzm")
        done = jazmin.update(path, tables={"countries": {"delete": {"country": "ZA"}}, "people": {"delete": {"id": {"gte": 10}}}})
        self.assertEqual(done["tables"]["countries"], {"row_count": 4, "inserted": 0, "updated": 0, "deleted": 1})
        self.assertEqual(done["tables"]["people"]["row_count"], 10)

    def test_the_other_arguments_are_the_first_tables_changes(self):
        # With `tables` for other tables: taken, whatever the order of the names there.
        for order in (("b", "c"), ("c", "b")):
            path = self.three()
            done = jazmin.update(path, insert=[{"id": 3, "of": "a"}], tables={name: {"delete": {"id": 1}} for name in order})
            self.assertEqual(done["inserted"], 1, order)
            self.assertEqual({name: len(rows) for name, (_, _, rows) in tables_of(path).items()}, {"a": 3, "b": 1, "c": 1}, order)

    def test_the_first_tables_changes_given_both_ways_are_refused_wherever_it_is_named(self):
        path = self.three()
        none = {}
        one = {"delete": {"id": 1}}
        for tables in (
            {"a": one},
            {"a": none},
            {"a": one, "b": one},
            {"b": one, "a": one},
            {"b": one, "c": one, "a": none},
            {"b": none, "a": one, "c": none},
        ):
            for other in ({"insert": [{"id": 3, "of": "a"}]}, {"delete": {"id": 2}}, {"set": {"of": "x"}, "where": {}}, {"sorted_by": ["id"]}):
                self.assert_refused_for_both(path, tables=tables, **other)


class Refused(Folder):
    def assert_refused(self, error, message, path, **changes):
        before = path.read_bytes()
        with self.assertRaises(error) as raised:
            jazmin.update(path, **changes)
        self.assertIn(message, str(raised.exception))
        self.assertEqual(path.read_bytes(), before, "the file is as it was")
        self.assertEqual(os.listdir(self.folder), [path.name], "nothing is left beside it")

    def test_what_is_wrong_is_named_and_nothing_is_written(self):
        path = self.people([(1, "one", None, None, None)])
        V, T = jazmin.JazminValidationError, TypeError
        self.assert_refused(V, "upsert: Column 'id' is int", path, upsert=[{"id": "1"}], key_columns=["id"])
        self.assert_refused(V, "insert: The table has no column 'age'", path, insert=[{"id": 2, "age": 3}])
        self.assert_refused(V, "insert: A row has 2 values and the table 5 columns", path, insert=[(2, "two")])
        self.assert_refused(V, "upsert needs key_columns", path, upsert=[{"id": 1}])
        self.assert_refused(V, "set: the table has no column 'age'", path, set={"age": 1}, where={})
        self.assert_refused(V, "set: Column 'score' is float", path, set={"score": "high"}, where={})
        self.assert_refused(V, "set and set_where go together", path, set={"score": 1.0})
        self.assert_refused(V, "unknown column 'age'", path, delete={"age": 1})
        self.assert_refused(V, "tables: the file has no table 'other'", path, tables={"other": {}})
        self.assert_refused(V, "'sort' is not a change", path, tables={"": {"sort": 1}})
        self.assert_refused(V, "either in tables or with the other arguments", path, delete={"id": 1}, tables={"": {}})
        self.assert_refused(V, "Give the file's key or its password, not both", path, key=KEYS["key"], password="x")
        self.assert_refused(V, "not a codec", path, codec="zstd")
        self.assert_refused(T, "delete is a filter", path, delete=[1])
        self.assert_refused(T, "insert is a list of rows", path, insert={"id": 1})
        self.assert_refused(T, "metadata is a dict", path, metadata=[1])
        self.assert_refused(T, "key_columns is a list", path, upsert=[{"id": 1}], key_columns=[1])

    def test_locks_stay(self):
        path = self.copy("js-locks-access.jzm")
        token = json.loads((FIXTURES.parent / "conformance" / "unlock-tokens.json").read_text(encoding="utf-8"))["js-locks-access.jzm"]["lock-board"]
        jazmin.update(path, key=KEYS["key"], delete={"id": {"lt": 3}})
        with jazmin.open(path, key=KEYS["bob"], access_state=False) as bob:
            with self.assertRaises(jazmin.JazminFileLockedError):
                bob.read_file("contracts/terms.txt")
            with self.assertRaises(jazmin.JazminKeyError):
                bob.unlock("contracts", password="not it")
            bob.unlock("contracts", password="open-contracts")
            bob.unlock("board", password="board-password", unlock_token=token)
            self.assertEqual(bob.read_file("contracts/terms.txt"), b"Terms for every reader")
            self.assertEqual(bob.read_file("board/minutes.txt"), b"Minutes of the board")

    def test_locks_are_changed_added_and_removed(self):
        path = self.copy("js-locks-access.jzm")
        token = json.loads((FIXTURES.parent / "conformance" / "unlock-tokens.json").read_text(encoding="utf-8"))["js-locks-access.jzm"]["lock-payroll"]
        locks = [
            {"id": "contracts", "password": "changed", "iterations": 1000},
            {"id": "payroll", "password": "pay", "online": True, "iterations": 1000},
            {"id": "extra", "password": "more", "iterations": 1000},
        ]
        extra = {"path": "extra.txt", "content": b"new", "lock": "extra"}
        jazmin.update(path, key=KEYS["key"], locks=locks, remove_locks=["board"], add_files=[extra])
        with jazmin.open(path, key=KEYS["sally"], access_state=False) as sally:
            self.assertEqual([(lock["id"], lock["kind"]) for lock in sally.locks], [("contracts", "password"), ("extra", "password"), ("payroll", "both")])
            self.assertEqual(sally.read_file("board/minutes.txt"), b"Minutes of the board")
            with self.assertRaises(jazmin.JazminKeyError):
                sally.unlock("contracts", password="open-contracts")
            sally.unlock("contracts", password="changed")
            sally.unlock("payroll", password="pay", unlock_token=token)
            sally.unlock("extra", password="more")
            self.assertEqual(sally.read_file("contracts/terms.txt"), b"Terms for every reader")
            self.assertEqual(len(sally.read_file("pay/slips.bin")), 600_000)
            self.assertEqual(sally.read_file("extra.txt"), b"new")
        refused = jazmin.JazminValidationError
        self.assert_refused(refused, "no lock 'gone' to remove", path, key=KEYS["key"], remove_locks=["gone"])
        self.assert_refused(refused, "no unlock token to go on with", path, key=KEYS["key"], locks=[{"id": "new", "online": True}])
        self.assert_refused(TypeError, "remove_locks is a list", path, key=KEYS["key"], remove_locks="extra")
        self.assert_refused(TypeError, "online is True or False", path, key=KEYS["key"], locks=[{"id": "new", "online": "yes"}])

    def test_masks_are_given_changed_and_taken_away(self):
        path = self.copy("js-masks-access.jzm")
        masks = {
            "name": {"lock": "scores", "show": {"last": 3}, "rows": {"id": {"lt": 200}}},
            "balance": {"lock": "extra", "show": {"keep_format": True, "last": 2}},
            "active": {"lock": "names"},
            "score": None,
        }
        done = jazmin.update(path, key=KEYS["key"], masks=masks, locks=[{"id": "extra", "password": "more", "iterations": 1000}],
                             delete={"name": "Person 1 Smith"}, set={"name": "Renamed Person"}, where={"id": {"in": [5, 250]}})
        self.assertEqual((done["row_count"], done["updated"], done["deleted"]), (499, 2, 1))
        with jazmin.open(path, key=KEYS["sally"], access_state=False) as sally:
            self.assertEqual([(m["column"], m["lock"]["id"]) for m in sally.masked], [("name", "scores"), ("balance", "extra"), ("joined", "dates"), ("active", "names")])
            self.assertIn("score", [column["name"] for column in sally.columns])
            seen = next(sally.find({"id": 2}))
            self.assertEqual((seen["name_shown"], seen["name_unmasked"], seen["balance_shown"]), ("••••ovu", None, "•.02"))
            sally.unlock("extra", password="more")
            self.assertEqual(str(next(sally.find({"id": 2}))["balance"]), "2.02")
        V = jazmin.JazminValidationError
        self.assert_refused(V, "column 'id' is not masked", path, key=KEYS["key"], masks={"id": None})
        self.assert_refused(V, "no lock 'gone'", path, key=KEYS["key"], masks={"name": {"lock": "gone"}})
        self.assert_refused(TypeError, "masks is a dict", path, key=KEYS["key"], masks=["name"])
        path.unlink()
        self.assert_refused(V, "masks need a file shared with access keys", self.copy("js-plain.jzm"), masks={"name": {"lock": "x"}})
        # In another table, and in one added.
        tables = self.folder / "tables.jzm"
        columns = [{"name": "id", "type": "int"}, {"name": "card", "type": "string"}]
        lock = {"id": "pay", "password": "open", "iterations": 1000}
        jazmin.write(tables, tables=[{"name": name, "columns": columns} for name in ("a", "b")], rows={name: [(1, "x1111")] for name in ("a", "b")},
                     key=KEYS["key"], access={"grants": [{"key": KEYS["bob"]}]}, locks=[lock])
        added = {"name": "c", "columns": [columns[0], {"name": "pin", "type": "string", "mask": {"lock": "pay"}}], "rows": [(1, "0000")]}
        jazmin.update(tables, key=KEYS["key"], tables={"b": {"masks": {"card": {"lock": "pay", "show": {"last": 1}}}}}, add_tables=[added])
        for name, rows in (("a", [{"id": 1, "card": "x1111"}]), ("b", [{"id": 1, "card_shown": "••••1"}]), ("c", [{"id": 1}])):
            with jazmin.open(tables, table=name, key=KEYS["bob"], access_state=False) as bob:
                self.assertEqual(list(bob), rows)

    def test_rows_added_or_changed_are_masked_by_the_rule(self):
        path = self.copy("js-masks-access.jzm")
        jazmin.update(path, key=KEYS["key"], insert=[{"id": 1000, "name": "Person 1000 Okafor", "country": "ZA"}],
                      set={"name": "Renamed Person"}, where={"id": {"in": [5, 150]}})
        with jazmin.open(path, key=KEYS["bob"], access_state=False) as bob:
            seen = {row["id"]: (row["name_shown"], row["name_unmasked"]) for row in bob if row["id"] in (5, 150, 1000)}
            self.assertNotIn("name", [column["name"] for column in bob.columns])
        with jazmin.open(path, key=KEYS["key"]) as owner:
            names = {row["id"]: row["name"] for row in owner if row["id"] in (5, 150, 1000)}
        for id, shown in ((150, "R••••on"), (1000, "P••••or")):
            if id in seen:
                self.assertEqual(seen[id], (shown, None))
        self.assertIn(1000, seen)
        self.assertEqual(names, {5: None, 150: "Renamed Person", 1000: "Person 1000 Okafor"})
        self.assert_refused(jazmin.JazminValidationError, "set 'name'", path, key=KEYS["key"], set={"name_shown": "x"}, where={})

    def test_stored_files_settings_and_shapes_stay(self):
        for name in ("js-document-key.jzm", "js-shapes-key.jzm", "js-files-access.jzm"):
            path = self.copy(name)

            def seen():
                with jazmin.open(path, key=KEYS["key"]) as reader:
                    return [(file, reader.read_file(file["path"])) for file in reader.files], reader.package, reader.shapes

            before = seen()
            self.assertEqual(jazmin.update(path, key=KEYS["key"], delete={})["row_count"], 0)
            self.assertEqual(seen(), before, name)

    def test_indexes_and_the_fields_of_lists_change(self):
        path = self.folder / "tasks.jzm"
        old = {"name": "tasks", "type": "list", "item": {"type": "object", "fields": [{"name": "title", "type": "string"}]}}
        new = {"name": "tasks", "type": "list", "item": {"type": "object", "fields": [
            {"name": "title", "type": "string"}, {"name": "hours", "type": "int"}]}}
        towns = {"name": "towns", "columns": [{"name": "town", "type": "string"}], "indexes": [("town", "sorted")]}
        people = {"name": "people", "columns": [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}, old]}
        with jazmin.Writer(path, tables=[people, towns]) as writer:
            writer.write_rows([(1, "Thandi", [{"title": "a"}]), (2, "Sipho", None)])
            writer.start_table("towns")
            writer.write_rows([("George",)])

        def indexes(table):
            with jazmin.open(path, table=table) as reader:
                reader.verify()
                return [(index["column"], index["kind"]) for index in reader.indexes]

        jazmin.update(
            path, columns=[new], indexes={"name": ["trigram", "sorted"], "id": "sorted"},
            insert=[{"id": 3, "name": "Lerato", "tasks": [{"title": "c", "hours": 4}]}],
            tables={"towns": {"indexes": {"town": None}}},
        )
        self.assertEqual(set(indexes("people")), {("id", "sorted"), ("name", "sorted"), ("name", "trigram")})
        self.assertEqual(indexes("towns"), [])
        with jazmin.open(path) as reader:
            self.assertEqual([row["tasks"] for row in reader], [[{"title": "a", "hours": None}], None, [{"title": "c", "hours": 4}]])
            self.assertEqual([row["id"] for row in reader.find({"name": {"contains": "ipho"}})], [2])
        terms = (
            (jazmin.JazminValidationError, "unknown column 'age'", {"indexes": {"age": "sorted"}}),
            (jazmin.JazminValidationError, "unknown index kind 'hash'", {"indexes": {"name": "hash"}}),
            (jazmin.JazminValidationError, "fields cannot be removed", {"columns": [old]}),
            (jazmin.JazminValidationError, "an update takes masks in masks=", {"columns": [{**new, "mask": {"lock": "x"}}]}),
            (jazmin.JazminValidationError, "Table 'towns': indexes: unknown column 'x'", {"tables": {"towns": {"indexes": {"x": []}}}}),
            (TypeError, "indexes is a dict", {"indexes": [("name", "sorted")]}),
            (TypeError, "indexes is a dict", {"indexes": {"name": 1}}),
        )
        for error, why, change in terms:
            self.assert_refused(error, why, path, **change)

    def test_compact_indexes_stay_until_told_otherwise(self):
        path = Path(self.folder) / "accounts.jzm"
        columns = [{"name": "id", "type": "int"}, {"name": "account", "type": "string"}]
        rows = [(n * 7 % 3000, f"ZA{n:010d}") for n in range(3000)]
        indexes = [("id", "sorted"), ("account", "sorted")]
        sizes = []

        def check(compact, count):
            with jazmin.open(path) as reader:
                reader.verify()
                self.assertEqual("index-deltas" in reader.reader_features, compact)
                for n in range(0, 3000, 250):
                    self.assertEqual(reader.count({"account": f"ZA{n:010d}"}), 1)
                    self.assertEqual(reader.count({"id": n}), 1)
                self.assertEqual(reader.row_count, count)
            sizes.append(path.stat().st_size)

        jazmin.write(path, columns, rows, indexes=indexes, compact_indexes=True)
        check(True, 3000)
        jazmin.update(path, insert=[(3000, "ZA-new")])
        check(True, 3001)
        jazmin.append(path, insert=[(3001, "ZA-newer")])
        check(True, 3002)
        jazmin.update(path, compact_indexes=False)
        check(False, 3002)
        self.assertGreater(sizes[3], sizes[1])
        with jazmin.Writer(path, columns, indexes=indexes, compact_indexes=True) as writer:
            writer.write_rows(rows)
        check(True, 3000)

    def test_an_update_reports_how_far_it_is_and_stops_when_told(self):
        path = Path(self.folder) / "long.jzm"
        columns = [{"name": "id", "type": "int"}, {"name": "n", "type": "int"}]
        jazmin.write(path, columns, ((1000 - n, n) for n in range(1000)), indexes=[("n", "sorted")])
        before, beside = path.read_bytes(), sorted(path.parent.iterdir())
        seen = []
        changes = {"sorted_by": ["id"], "chunk_rows": 400}

        class Stop(Exception):
            pass

        def stop(report):
            seen.append(report)
            if report["stage"] == "indexes":
                raise Stop("enough")

        with self.assertRaisesRegex(Stop, "enough"):
            jazmin.update(path, progress=stop, **changes)
        expected = [("sort", 1000, 1000), ("write", 400, 1000), ("write", 800, 1000), ("write", 1000, 1000), ("indexes", 1, 1)]
        self.assertEqual([(report["stage"], report["done"], report["total"]) for report in seen], expected)
        self.assertEqual(path.read_bytes(), before)
        self.assertEqual(sorted(path.parent.iterdir()), beside)
        with self.assertRaisesRegex(TypeError, "progress is a function"):
            jazmin.update(path, progress=3)
        seen.clear()
        jazmin.update(path, progress=seen.append, add_tables=[{"name": "b", "columns": [{"name": "n", "type": "int"}], "rows": [(1,)]}], rename_tables={"": "a"})
        self.assertEqual(seen[-1], {"stage": "write", "done": 1001, "total": None})

    @unittest.skipIf(os.name == "nt", "os.kill ends the process on Windows")
    def test_a_signal_such_as_ctrl_c_stops_an_update(self):
        path = Path(self.folder) / "long.jzm"
        jazmin.write(path, [{"name": "id", "type": "int"}], ((n * 7919 % 400_000,) for n in range(400_000)))
        before, beside = path.read_bytes(), sorted(path.parent.iterdir())
        # The first report wakes a thread, which sends the signal: most of the update is still to come. The queue's put
        # is not Python code, so nothing but the update itself can notice the signal before the update ends.
        reports = queue.SimpleQueue()

        def interrupt(*_):
            raise KeyboardInterrupt

        def send():
            reports.get()
            os.kill(os.getpid(), signal.SIGUSR1)

        old = signal.signal(signal.SIGUSR1, interrupt)
        sender = threading.Thread(target=send)
        sender.start()
        try:
            with self.assertRaises(KeyboardInterrupt):
                jazmin.update(path, sorted_by=["id"], progress=reports.put)
        finally:
            reports.put(None)
            sender.join()
            signal.signal(signal.SIGUSR1, old)
        self.assertEqual(path.read_bytes(), before)
        self.assertEqual(sorted(path.parent.iterdir()), beside)

    def test_tables_are_added_removed_and_renamed(self):
        path = self.copy("js-tables.jzm")
        columns = [{"name": "country", "type": "string"}, {"name": "day", "type": "int"}]
        pulled = []

        def visits():
            for day in range(2000, 0, -1):
                pulled.append(day)
                yield {"country": "ZA", "day": day} if day % 2 else ("NA", day)

        link = {"name": "land", "from": {"table": "visits", "columns": ["country"]},
                "to": {"table": "lands", "columns": ["country"]}}
        done = jazmin.update(
            path, rename_tables={"countries": "lands"}, links=[link], delete={"id": 1},
            add_tables=[{"name": "visits", "columns": columns, "sorted_by": ["day"], "rows": visits()},
                        {"name": "empty", "columns": columns}],
            tables={"countries": {"delete": {"country": "BW"}}})
        self.assertEqual((done["deleted"], done["tables"]["lands"]["deleted"]), (1, 1))
        self.assertEqual(len(pulled), 2000)
        with jazmin.open(path) as reader:
            reader.verify()
            self.assertEqual(reader.tables, ["people", "lands", "visits", "empty"])
            self.assertEqual(reader.links, [link])
        with jazmin.open(path, table="visits") as reader:
            self.assertEqual([row["day"] for row in reader], list(range(1, 2001)))
        # The first table removed: nothing was done to it, and the counts are of no table.
        done = jazmin.update(path, remove_tables=["people", "empty"])
        self.assertEqual(done, {"row_count": 0, "inserted": 0, "updated": 0, "deleted": 0})
        with jazmin.open(path) as reader:
            self.assertEqual(reader.tables, ["lands", "visits"])

        V, T = jazmin.JazminValidationError, TypeError

        def broken():
            yield ("ZA", 1)
            raise KeyError("mine")

        more = {"name": "more", "columns": columns}
        self.assert_refused(V, "Link 'land' uses table 'visits', which is being removed", path, remove_tables=["visits"])
        self.assert_refused(V, "remove_tables: the file has no table 'nope'", path, remove_tables=["nope"])
        self.assert_refused(V, "Table 'lands' would be in the file twice", path, rename_tables={"visits": "lands"})
        self.assert_refused(V, "add_tables: 'more': Column 'day' is int", path, add_tables=[{**more, "rows": [("ZA", "x")]}])
        self.assert_refused(KeyError, "mine", path, add_tables=[{**more, "rows": broken()}])
        self.assert_refused(V, "add_tables: A table has its name", path, add_tables=[{**more, "row": []}])
        self.assert_refused(T, "add_tables: 'more': rows are", path, add_tables=[{**more, "rows": "ab"}])
        self.assert_refused(T, "add_tables is a list", path, add_tables="more")
        self.assert_refused(T, "remove_tables is a list", path, remove_tables="lands")
        self.assert_refused(T, "rename_tables is a dict", path, rename_tables=["lands"])
        mask = {"name": "card", "type": "string", "mask": {"lock": "pay"}}
        self.assert_refused(V, "masked columns need an access-controlled file", path, add_tables=[{"name": "c", "columns": [mask]}])

    def test_the_sort_order_changes(self):
        path = self.copy("js-tables.jzm")
        with jazmin.open(path) as reader:
            names = {row["id"]: row["name"] for row in reader}
        jazmin.update(path, sorted_by=["country", "id"], tables={"countries": {"sorted_by": []}})
        with jazmin.open(path) as reader:
            reader.verify()
            self.assertEqual(reader.sorted_by, ["country", "id"])
            keys = [(row["country"] or "", row["id"]) for row in reader]
            self.assertEqual(keys, sorted(keys))
            self.assertEqual({row["id"]: row["name"] for row in reader}, names)
        order = [{"column": "name", "nocase": True, "natural": True}]
        jazmin.update(path, sorted_by=order, insert=[{"id": 9000, "name": "AARDVARK"}])
        with jazmin.open(path) as reader:
            self.assertEqual([key["column"] for key in reader.sort], ["name"])
            first = next(row for row in reader if row["name"] is not None)
            self.assertEqual(first["id"], 9000)
        # None keeps it, and [] takes it away.
        jazmin.update(path, sorted_by=None)
        with jazmin.open(path) as reader:
            self.assertEqual(len(reader.sort), 1)
        jazmin.update(path, sorted_by=[])
        with jazmin.open(path) as reader:
            self.assertEqual((reader.sort, reader.sorted_by), ([], []))
        self.assert_refused(jazmin.JazminValidationError, "sorted_by: unknown column 'age'", path, sorted_by=["age"])
        self.assert_refused(TypeError, "sorted_by is a list", path, sorted_by="id")

    def test_stored_files_settings_and_shapes_change(self):
        path = self.folder / "report.jzm"
        with jazmin.Writer(path, [{"name": "id", "type": "int"}], package={"entry": "index.html", "title": "Old"},
                           shapes=[{"name": "Ids", "shape": {"$rows": "id"}, "default": True}]) as writer:
            writer.write_rows([(1,), (2,)])
            writer.add_file("index.html", "<h1>Old</h1>")
            writer.add_file("draft.txt", "draft")
        terms = self.folder / "terms.txt"
        terms.write_bytes(b"The terms\n" * 50_000)
        done = jazmin.update(
            path, insert=[(3,)],
            add_files=[{"path": "index.html", "content": "<h1>New</h1>"}, {"path": "terms.txt", "file": terms, "actions": {"save": False}}],
            remove_files=["draft.txt"],
            package={"title": "New", "pages": [{"path": "index.html", "title": "All"}]},
            add_shapes=[{"name": "Rows", "shape": {"$rows": {"n": "id"}}}], remove_shapes=["Ids"],
        )
        self.assertEqual(done["row_count"], 3)
        with jazmin.open(path) as reader:
            reader.verify()
            self.assertEqual([file["path"] for file in reader.files], ["index.html", "terms.txt"])
            self.assertEqual(reader.read_file("index.html"), b"<h1>New</h1>")
            self.assertEqual(reader.read_file("terms.txt"), terms.read_bytes())
            self.assertEqual(reader.files[1]["actions"], {"save": False})
            self.assertEqual(reader.package, {"entry": "index.html", "title": "New", "pages": [{"path": "index.html", "title": "All"}]})
            self.assertEqual([shape["name"] for shape in reader.shapes], ["Rows"])
            self.assertEqual(json.loads(reader.to_json("Rows")), [{"n": 1}, {"n": 2}, {"n": 3}])
        terms.unlink()
        # None leaves each as it is.

        def seen():
            with jazmin.open(path) as reader:
                return reader.files, reader.package, reader.shapes

        before = seen()
        jazmin.update(path, add_files=None, remove_files=None, package=None, add_shapes=None, remove_shapes=None)
        self.assertEqual(seen(), before)
        for error, why, change in (
            (jazmin.JazminValidationError, "no file 'nope'", {"remove_files": ["nope"]}),
            (jazmin.JazminValidationError, "name 'index.html'", {"remove_files": ["index.html"]}),
            (jazmin.JazminValidationError, "'no.html' is not one of the stored files", {"package": {"entry": "no.html"}}),
            (jazmin.JazminValidationError, "no saved shape 'Ids'", {"remove_shapes": ["Ids"]}),
            (TypeError, "remove_files is a list", {"remove_files": "index.html"}),
            (TypeError, "remove_shapes is a list", {"remove_shapes": "Rows"}),
            (TypeError, "add_shapes is a list", {"add_shapes": {"name": "Rows"}}),
        ):
            self.assert_refused(error, why, path, **change)



class SharedFiles(unittest.TestCase):
    """A file shared with access keys is updated by its owner, with its grants (spec 7.6.7, 11.1)."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / "js-access.jzm"
        shutil.copyfile(FIXTURES / "js-access.jzm", self.path)
        # The record of a key's last use is kept out of the user's own folder.
        self.state = str(Path(folder.name) / "state")

    def ids(self, name, **options):
        with jazmin.open(self.path, key=KEYS[name], access_state=self.state, **options) as reader:
            return sorted(row["id"] for row in reader)

    def test_rows_and_grants_change_in_one_version(self):
        erin = self.ids("erin")
        done = jazmin.update(
            self.path,
            key=KEYS["key"],
            insert=[{"id": 501, "name": "Added", "country": "BW"}],
            delete={"id": {"lt": 10}},
            revoke=[KEYS["bob"]],
            grants=[{"key": KEYS["sally"], "rows": ["BW"], "label": "Sally"}],
        )
        self.assertEqual(done["inserted"], 1)
        with self.assertRaisesRegex(jazmin.JazminKeyError, "not been granted"):
            self.ids("bob")
        with jazmin.open(self.path, key=KEYS["sally"], access_state=self.state) as reader:
            self.assertEqual({row["country"] for row in reader}, {"BW"})
        self.assertEqual(self.ids("erin"), sorted([id for id in erin if id >= 10] + [501]))
        with self.assertRaises(jazmin.JazminUnlockRequiredError):
            self.ids("carol")

    def test_only_the_owner_updates(self):
        before = self.path.read_bytes()
        with self.assertRaisesRegex(jazmin.JazminKeyError, "Only the file owner's master key"):
            jazmin.update(self.path, key=KEYS["bob"], delete={"id": 12})
        for wrong in ({"revoke": KEYS["bob"]}, {"revoke": [1]}, {"grants": {"key": KEYS["bob"]}}, {"grants": KEYS["bob"]}):
            with self.assertRaises(TypeError, msg=str(list(wrong))):
                jazmin.update(self.path, key=KEYS["key"], **wrong)
        with self.assertRaisesRegex(jazmin.JazminValidationError, "both granted and revoked"):
            jazmin.update(self.path, key=KEYS["key"], revoke=[KEYS["bob"]], grants=[{"key": KEYS["bob"]}])
        self.assertEqual(self.path.read_bytes(), before)


class OneWriter(Folder):
    """One writer at a time (spec 11.2): an append while an update is at work would have been lost."""

    def test_another_writer_is_refused_while_an_update_is_at_work(self):
        path = self.folder / "people.jzm"
        jazmin.write(path, [{"name": "id", "type": "int"}], [{"id": n} for n in range(10)])
        seen = []

        def meanwhile(_progress):
            with self.assertRaisesRegex(OSError, "Another writer"):
                jazmin.append(path, insert=[{"id": -1}])
            seen.append(1)

        jazmin.update(path, insert=[{"id": 10}], progress=meanwhile)
        self.assertTrue(seen)
        self.assertEqual(os.listdir(self.folder), ["people.jzm"], "no lock file is left")
        lock = self.folder / "people.jzm.lock"
        lock.write_bytes(b"")
        with self.assertRaisesRegex(OSError, "Another writer"):
            jazmin.update(path, insert=[{"id": 11}])
        self.assertTrue(lock.exists(), "another writer's lock stays")
        with jazmin.open(path) as file:
            self.assertEqual(file.row_count, 11)


if __name__ == "__main__":
    unittest.main()
