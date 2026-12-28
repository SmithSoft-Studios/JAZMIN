"""Appends from Python (spec 11.2): rows added to a file after its last trailer, deleted and upserted, as the
JavaScript library appends them; the file before it unchanged but for its flags.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import os
import shutil
import tempfile
import unittest
from decimal import Decimal
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
KEYS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))


def rows_of(path, **options):
    with jazmin.open(path, **options) as reader:
        reader.verify()
        return list(reader)


class Folder(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-append-"))
        self.addCleanup(shutil.rmtree, self.folder, True)

    def copy(self, name):
        path = self.folder / name
        shutil.copyfile(FIXTURES / name, path)
        return path

    def people(self, ids, sorted_by=None):
        path = self.folder / "people.jzm"
        columns = [
            {"name": "id", "type": "int", "nullable": False},
            {"name": "name", "type": "string"},
            {"name": "balance", "type": "decimal"},
        ]
        jazmin.write(path, columns, [(i, f"p{i}", Decimal(f"{i}.50")) for i in ids], sorted_by=sorted_by, chunk_rows=2)
        return path


class Fixture(Folder):
    def test_the_appended_fixture_is_made_as_the_other_libraries_make_it(self):
        with jazmin.open(FIXTURES / "js-plain.jzm") as source:
            columns, indexes, metadata, rows = source.columns, source.indexes, source.metadata, list(source)
        path = self.folder / "appended.jzm"
        jazmin.write(path, columns, rows[:400], metadata=metadata, indexes=indexes, chunk_rows=64)
        done = jazmin.append(path, insert=rows[400:], delete={"id": {"lt": 10}}, chunk_rows=64)
        self.assertEqual(done, {
            "row_count": 490, "inserted": 100, "updated": 0, "deleted": 10, "append_count": 1, "deleted_row_count": 10,
            "expired_grants_removed": 0,
        })
        self.assertEqual(os.listdir(self.folder), ["appended.jzm"], "no lock file is left")
        for theirs in ("js-appended.jzm", "dotnet-appended.jzm", "rust-appended.jzm"):
            self.assertEqual(rows_of(path), rows_of(FIXTURES / theirs), theirs)
            with jazmin.open(path) as ours, jazmin.open(FIXTURES / theirs) as other:
                for query in ({"country": "NA"}, {"name": {"contains": "son 49"}}, {"id": {"gte": 395, "lt": 405}}):
                    self.assertEqual(list(ours.find(query)), list(other.find(query)), f"{query} in {theirs}")
        self.assertEqual(rows_of(path), rows[10:])


class Changes(Folder):
    def test_rows_are_added_deleted_and_upserted(self):
        path = self.people(range(1, 7))
        before = path.read_bytes()
        done = jazmin.append(
            path,
            insert=[{"id": 10, "name": "inserted"}],
            upsert=[(3, "three", None), {"id": 11, "name": "new"}, (3, "three again", Decimal("3"))],
            key_columns=["id"],
            delete={"id": {"in": [5]}},
            metadata={"note": "appended"},
        )
        self.assertEqual(done, {
            "row_count": 7, "inserted": 2, "updated": 1, "deleted": 1, "append_count": 1, "deleted_row_count": 2,
            "expired_grants_removed": 0,
        })
        after = path.read_bytes()
        self.assertEqual(after[:4], before[:4])
        self.assertEqual(after[4] & 8, 8, "the APPENDED flag")
        self.assertEqual(after[5:len(before) - 44], before[5:len(before) - 44], "nothing else before changes")
        with jazmin.open(path) as reader:
            self.assertEqual([(row["id"], row["name"]) for row in reader], [
                (1, "p1"), (2, "p2"), (4, "p4"), (6, "p6"), (10, "inserted"), (11, "new"), (3, "three again"),
            ])
            self.assertEqual(next(reader.find({"id": 3}))["balance"], Decimal("3"))
            self.assertEqual(reader.metadata, {"note": "appended"})
        self.assertEqual(jazmin.append(path, insert=[(12, "twelve", None)])["append_count"], 2)

    def test_the_chunks_are_cut_as_asked(self):
        rows = [(i, f"p{i}", None) for i in range(10, 70)]
        sizes = []
        for chunk_rows in (None, 5):
            path = self.people([1])
            jazmin.append(path, insert=rows, chunk_rows=chunk_rows)
            self.assertEqual(len(rows_of(path)), 61)
            sizes.append(path.stat().st_size)
            path.unlink()
        self.assertGreater(sizes[1], sizes[0], "twelve chunks take more room than one")

    def test_a_sorted_table_takes_rows_at_or_after_its_last(self):
        path = self.people((10, 20, 30), sorted_by=["id"])
        done = jazmin.append(path, insert=[(50, "b", None), (30, "a", None), (40, "c", None)])
        self.assertEqual(done["row_count"], 6)
        with jazmin.open(path) as reader:
            self.assertEqual([row["name"] for row in reader], ["p10", "p20", "p30", "a", "c", "b"])
        before = path.read_bytes()
        with self.assertRaises(jazmin.JazminValidationError) as raised:
            jazmin.append(path, insert=[(45, "too early", None)])
        self.assertIn("must sort at or after", str(raised.exception))
        self.assertEqual(path.read_bytes(), before)

    def test_an_encrypted_file_takes_rows_with_its_password(self):
        path = self.copy("js-password.jzm")
        with jazmin.open(path, password=KEYS["password"]) as reader:
            row = dict(next(reader.find({"id": 7})), id=7000)
        done = jazmin.append(path, insert=[row], delete={"id": {"lt": 5}}, password=KEYS["password"])
        self.assertEqual((done["row_count"], done["inserted"], done["deleted"]), (496, 1, 5))
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(path)
        self.assertEqual(rows_of(path, password=KEYS["password"])[-1], row)

    def test_a_table_is_chosen_by_name(self):
        path = self.copy("js-tables.jzm")
        with jazmin.open(path, table="countries") as countries:
            added = dict(next(iter(countries)), country="ZZ")
        done = jazmin.append(path, table="countries", insert=[added])
        self.assertEqual(done["inserted"], 1)
        self.assertEqual(rows_of(path, table="countries")[-1], added)
        self.assertEqual(len(rows_of(path, table="people")), 500)


class NewFields(Folder):
    """An append gives lists and objects new fields at their end (spec 5.4)."""

    OLD = {"name": "tasks", "type": "list", "item": {"type": "object", "fields": [{"name": "title", "type": "string"}]}}
    NEW = {"name": "tasks", "type": "list", "item": {"type": "object", "fields": [
        {"name": "title", "type": "string"}, {"name": "hours", "type": "int"}]}}

    def test_the_rows_before_have_null_in_them(self):
        path = self.folder / "tasks.jzm"
        jazmin.write(path, [{"name": "id", "type": "int"}, self.OLD], [(1, [{"title": "a"}])])
        row = {"id": 2, "tasks": [{"title": "b", "hours": 8}]}
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.append(path, insert=[row])
        jazmin.append(path, insert=[row], columns=[self.NEW])
        jazmin.append(path, upsert=[{"id": 1, "tasks": [{"title": "c", "hours": 2}]}], key_columns=["id"])
        jazmin.append(path, insert=[{"id": 3, "tasks": [{"title": "d"}]}])
        self.assertEqual(rows_of(path), [
            row, {"id": 1, "tasks": [{"title": "c", "hours": 2}]}, {"id": 3, "tasks": [{"title": "d", "hours": None}]}])

    def test_other_changes_are_refused(self):
        path = self.folder / "tasks.jzm"
        jazmin.write(path, [{"name": "id", "type": "int"}, self.OLD], [(1, None)])
        before = path.read_bytes()
        for columns, why in (
            ([{"name": "id", "type": "int"}], "not a list or object column"),
            ([{"name": "age", "type": "int"}], "unknown column 'age'"),
            ([{**self.NEW, "nullable": False}], "whether it may be null cannot change"),
            ([{**self.NEW, "mask": {"lock": "x"}}], "an append gives no column a mask"),
        ):
            with self.assertRaises(jazmin.JazminValidationError) as raised:
                jazmin.append(path, columns=columns)
            self.assertIn(why, str(raised.exception))
        self.assertEqual(path.read_bytes(), before)


class Refused(Folder):
    def assert_refused(self, error, message, path, **given):
        before = path.read_bytes()
        with self.assertRaises(error) as raised:
            jazmin.append(path, **given)
        self.assertIn(message, str(raised.exception))
        self.assertEqual(path.read_bytes(), before, "the file is as it was")
        self.assertEqual([n for n in os.listdir(self.folder) if not n.endswith(".lock")], [path.name], "nothing else is left")

    def test_what_is_wrong_is_named_and_nothing_is_written(self):
        path = self.people([1])
        V, T = jazmin.JazminValidationError, TypeError
        self.assert_refused(V, "insert: Column 'id' is int", path, insert=[{"id": "1"}])
        self.assert_refused(V, "insert: The table has no column 'age'", path, insert=[{"id": 2, "age": 3}])
        self.assert_refused(V, "upsert needs key_columns", path, upsert=[{"id": 1}])
        self.assert_refused(V, "unknown column 'age'", path, delete={"age": 1})
        self.assert_refused(V, "unknown column 'age'", path, upsert=[{"id": 1}], key_columns=["age"])
        self.assert_refused(V, "Give the file's key or its password, not both", path, key=KEYS["key"], password="x")
        self.assert_refused(V, "not a codec", path, codec="zstd")
        self.assert_refused(T, "delete is a filter", path, delete=[1])
        self.assert_refused(T, "insert is a list of rows", path, insert={"id": 1})
        self.assert_refused(T, "metadata is a dict", path, metadata=[1])
        self.assertEqual(os.listdir(self.folder), ["people.jzm"], "no lock is left")

    def test_another_writer_at_work_is_waited_for_by_no_one(self):
        path = self.people([1])
        lock = self.folder / "people.jzm.lock"
        lock.write_bytes(b"")
        self.assert_refused(OSError, "Another writer", path, insert=[(2, "two", None)])
        self.assertTrue(lock.exists(), "another writer's lock stays")

    def test_a_shared_file_takes_appends_from_its_owner_only(self):
        path = self.copy("js-access.jzm")
        self.assert_refused(jazmin.JazminKeyError, "Only the file owner's master key", path, key=KEYS["bob"], insert=[])


class Shared(Folder):
    """The owner appends to a file shared with access keys (spec 11.2): each key sees its grant of the new rows."""

    def test_the_owner_appends_and_each_key_sees_its_grant(self):
        path = self.copy("js-appended-access.jzm")

        def seen(name):
            with jazmin.open(path, key=KEYS[name], access_state=False) as reader:
                return [row["id"] for row in reader]

        before = {name: seen(name) for name in ("key", "bob", "sally")}
        with jazmin.open(path, key=KEYS["key"]) as reader:
            row = dict(next(iter(reader.find({"id": 105}))))
        self.assertEqual(row["country"], "ZA")
        done = jazmin.append(path, key=KEYS["key"], insert=[row], delete={"id": 420})
        self.assertEqual((done["inserted"], done["deleted"], done["append_count"]), (1, 1, 2))
        with jazmin.open(path, key=KEYS["key"]) as reader:
            self.assertEqual(reader.verify()["checked_by"], "signature")
            self.assertEqual(len(list(reader.find({"id": 105}))), 2, "the index finds both")
        for name, saw in before.items():
            expected = [i for i in saw if i != 420] + ([105] if 105 in saw else [])
            self.assertEqual(sorted(seen(name)), sorted(expected), name)

    def test_a_new_partition_opens_for_the_keys_granted_it(self):
        path = self.copy("js-access.jzm")
        done = jazmin.append(path, key=KEYS["key"], insert=[{"id": 1000, "country": "XX"}])
        self.assertEqual((done["inserted"], done["expired_grants_removed"]), (1, 0))
        for name, found in (("key", 1), ("erin", 1), ("bob", 0), ("sally", 0)):
            with jazmin.open(path, key=KEYS[name], access_state=False) as reader:
                self.assertEqual(len(list(reader.find({"id": 1000}))), found, name)
                if name == "key":
                    self.assertEqual(reader.verify()["checked_by"], "signature")

    def test_masked_columns_mask_the_new_rows(self):
        path = self.copy("js-masks-access.jzm")
        rows = [{"id": 1000, "name": "Person 1000 Okafor", "country": "ZA"}, {"id": -1, "name": "Person -1 Okafor", "country": "ZA"}]
        jazmin.append(path, key=KEYS["key"], insert=rows)
        with jazmin.open(path, key=KEYS["bob"], access_state=False) as reader:
            found = {row["id"]: (row["name_shown"], row["name_unmasked"]) for row in reader.find({"id": {"in": [1000, -1]}})}
            self.assertNotIn("name", [column["name"] for column in reader.columns])
        self.assertEqual(found, {1000: ("P••••or", None), -1: (None, "Person -1 Okafor")})

class StoredFiles(Folder):
    """Stored files added and removed (spec 6.8, 11.2), without writing again those that stay."""

    def test_files_are_added_replaced_and_removed(self):
        path = self.copy("js-files-key.jzm")
        with jazmin.open(path, key=KEYS["key"]) as reader:
            shared = reader.read_file("docs/shared.bin")
            rows = list(reader)
        on_disk = self.folder / "disk.txt"
        on_disk.write_bytes(b"from disk")
        size = path.stat().st_size
        jazmin.append(
            path,
            key=KEYS["key"],
            add_files=[
                {"path": "copy.bin", "content": shared, "groups": ["ZA"]},
                {"path": "empty.txt", "content": "text now", "actions": {"save": False}},
                {"path": "disk.txt", "file": on_disk, "type": "text/markdown"},
            ],
            remove_files=["img/logo.svg"],
        )
        self.assertLess(path.stat().st_size - size, 20_000, "bytes the file has already are not stored again")
        with jazmin.open(path, key=KEYS["key"]) as reader:
            reader.verify()
            files = {file["path"]: file for file in reader.files}
            self.assertEqual(sorted(files), ["copy.bin", "disk.txt", "docs/shared.bin", "docs/za.bin", "empty.txt", "index.html"])
            self.assertEqual((files["disk.txt"]["type"], files["empty.txt"]["actions"]), ("text/markdown", {"save": False}))
            self.assertEqual(reader.read_file("copy.bin"), shared)
            self.assertEqual(reader.read_file("empty.txt"), b"text now")
            self.assertEqual(reader.read_file("disk.txt"), b"from disk")
            self.assertEqual(list(reader), rows)

    def test_a_new_group_opens_for_the_keys_granted_it(self):
        path = self.copy("js-files-access.jzm")
        new = [{"path": "na.txt", "content": b"NA", "groups": ["NA"]}, {"path": "t.txt", "content": b"T", "groups": ["template"]}]
        jazmin.append(path, key=KEYS["key"], insert=[{"id": 1000, "country": "ZA"}], add_files=new)
        for name, sees in (("bob", (False, True)), ("sally", (True, False))):
            with jazmin.open(path, key=KEYS[name], access_state=False) as reader:
                paths = [file["path"] for file in reader.files]
                self.assertEqual(("na.txt" in paths, "t.txt" in paths), sees, name)

    def test_what_is_refused_leaves_the_file(self):
        path = self.copy("js-files-key.jzm")
        before = path.read_bytes()
        cases = [
            (jazmin.JazminValidationError, "no file 'nope'", {"remove_files": ["nope"]}),
            (jazmin.JazminValidationError, "name 'index.html'", {"remove_files": ["index.html"]}),
            (jazmin.JazminValidationError, "one of the two", {"add_files": [{"path": "a"}]}),
            (jazmin.JazminValidationError, "add_files: a file has a path", {"add_files": [{"content": b""}]}),
            (jazmin.JazminValidationError, "add_files: 'size' is not known", {"add_files": [{"path": "a", "size": 1}]}),
            (TypeError, "add_files is a list of dicts", {"add_files": {"path": "a"}}),
            (TypeError, "content is bytes", {"add_files": [{"path": "a", "content": 1}]}),
            (TypeError, "remove_files is a list", {"remove_files": "index.html"}),
            (FileNotFoundError, "", {"add_files": [{"path": "a", "file": self.folder / "gone"}]}),
        ]
        for kind, message, given in cases:
            with self.assertRaisesRegex(kind, message):
                jazmin.append(path, key=KEYS["key"], **given)
        with jazmin.open(path, key=KEYS["key"]) as reader:
            reader.verify()
            self.assertEqual(len(reader.files), 5)
        self.assertEqual(path.read_bytes()[5:], before[5:])

class Grants(Folder):
    """Keys granted access by an append (spec 11.2), which keeps the file's secrets: more, never less."""

    def ids(self, path, key, **options):
        with jazmin.open(path, key=key, access_state=False, **options) as reader:
            return [row["id"] for row in reader]

    def test_new_keys_and_wider_grants(self):
        path = self.copy("js-access.jzm")
        dina, online = (jazmin.generate_access_key(KEYS["key"]) for _ in range(2))
        token = jazmin.generate_unlock_token()
        erin = self.ids(path, KEYS["erin"])
        done = jazmin.append(
            path,
            key=KEYS["key"],
            insert=[{"id": 9000, "country": "XX"}],
            grants=[
                {"key": dina, "rows": ["XX"], "label": "Dina"},
                {"key": online, "rows": ["XX"], "unlock_token": token},
                {"key": KEYS["bob"], "rows": "*", "label": "Bob"},
            ],
        )
        self.assertEqual((done["inserted"], done["append_count"]), (1, 1))
        self.assertEqual(self.ids(path, dina), [9000])
        self.assertEqual(self.ids(path, online, unlock_token=token), [9000])
        with self.assertRaises(jazmin.JazminError):
            self.ids(path, online)
        self.assertEqual(sorted(self.ids(path, KEYS["bob"])), sorted([*erin, 9000]), "every row, those before too")
        self.assertEqual(sorted(self.ids(path, KEYS["erin"])), sorted([*erin, 9000]))
        # Granted more without a token, an online key keeps the one it has; another is refused.
        jazmin.append(path, key=KEYS["key"], grants=[{"key": online, "rows": "*"}])
        self.assertEqual(len(self.ids(path, online, unlock_token=token)), len(erin) + 1)
        with self.assertRaises(jazmin.JazminUnlockRequiredError):
            self.ids(path, online)
        another = {"key": online, "unlock_token": jazmin.generate_unlock_token()}
        with self.assertRaisesRegex(jazmin.JazminValidationError, "another unlock token.*use update"):
            jazmin.append(path, key=KEYS["key"], grants=[another])

    def test_less_is_refused(self):
        path = self.copy("js-access.jzm")
        before = path.read_bytes()
        narrower = "narrower than before.*use update"
        cases = [
            (jazmin.JazminValidationError, narrower, [{"key": KEYS["sally"], "rows": ["BW"]}]),
            (jazmin.JazminValidationError, narrower, [{"key": KEYS["sally"], "rows": ["BW", "NA"], "columns": ["*"]}]),
            (jazmin.JazminValidationError, "unknown column group", [{"key": KEYS["sally"], "columns": ["pay"]}]),
            (TypeError, "A grant is a dict", {"key": KEYS["sally"]}),
        ]
        for kind, message, grants in cases:
            with self.assertRaisesRegex(kind, message):
                jazmin.append(path, key=KEYS["key"], grants=grants)
            self.assertEqual(path.read_bytes(), before)
        plain = self.people(range(3))
        with self.assertRaisesRegex(jazmin.JazminValidationError, "only to files shared"):
            jazmin.append(plain, grants=[{"key": KEYS["sally"]}])


class Progress(Folder):
    def test_progress_follows_an_append_and_can_stop_it(self):
        path = self.people(range(10))
        seen = []
        done = jazmin.append(path, insert=[(i, f"p{i}", None) for i in range(10, 40)], chunk_rows=5, progress=seen.append)
        self.assertEqual((done["inserted"], done["row_count"]), (30, 40))
        self.assertTrue(seen and all(report["stage"] == "write" for report in seen), seen)  # no indexes on this table
        writes = [report["done"] for report in seen]
        self.assertEqual(writes, sorted(writes))  # done does not go back
        self.assertEqual(writes[-1], 30)  # every appended row written
        self.assertTrue(all(report["total"] is None for report in seen))  # an append does not know how many are to come

        # A callback that raises stops the append; the file keeps its 40 rows and nothing of the stopped append is left.
        self.assertEqual(len(rows_of(path)), 40)

        def stop(at):
            raise KeyboardInterrupt("enough")

        with self.assertRaises(KeyboardInterrupt):
            jazmin.append(path, insert=[(i, f"p{i}", None) for i in range(40, 80)], chunk_rows=5, progress=stop)
        self.assertEqual(len(rows_of(path)), 40)

    def test_progress_must_be_callable(self):
        path = self.people(range(3))
        with self.assertRaisesRegex(TypeError, "progress is a function"):
            jazmin.append(path, insert=[(9, "nine", None)], progress="not callable")


if __name__ == "__main__":
    unittest.main()
