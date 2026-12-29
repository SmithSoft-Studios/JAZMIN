"""Transactions from Python (spec 11.2): several calls written as one append, all of them or none, as the
JavaScript and .NET libraries write them. A committed batch is byte-for-byte the file one `append` with the
merged rows writes: transactions are an API layer, not a new kind of file.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import os
import shutil
import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
KEYS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))  # made up, and published on purpose
NOW = datetime(2026, 10, 1, tzinfo=timezone.utc)

COLUMNS = [
    {"name": "id", "type": "int", "nullable": False},
    {"name": "v", "type": "string"},
]
# Calls that don't see each other's rows: one append writes what the calls would, one after another.
CALLS = [
    ("insert", [{"id": 10, "v": "x"}, {"id": 11, "v": "y"}]),
    ("delete", {"id": 2}),
    ("upsert", [{"id": 3, "v": "C"}, {"id": 12, "v": "z"}]),
    ("insert", [{"id": 13, "v": "w"}]),
    ("delete", {"v": "a"}),
    ("upsert", [{"id": 1, "v": "A"}]),  # deleted by the call before: added again, as an insert
]


class Base(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-tx-"))
        self.addCleanup(shutil.rmtree, self.folder, True)

    def base(self, name, rows=None, columns=None, **options):
        path = self.folder / name
        rows = rows if rows is not None else [{"id": 1, "v": "a"}, {"id": 2, "v": "b"}, {"id": 3, "v": "c"}]
        jazmin.write(path, columns if columns is not None else COLUMNS, rows, **options)
        return path

    def rows_of(self, path, **options):
        with jazmin.open(path, **options) as reader:
            reader.verify()
            return [(row["id"], row["v"]) for row in reader]

    def run_calls(self, tx, calls):
        for kind, arg in calls:
            getattr(tx, kind)(arg)

    def sequential(self, path, calls, **options):
        """The same calls, one append() each: what a transaction must match."""
        counts = {"inserted": 0, "updated": 0, "deleted": 0}
        for kind, arg in calls:
            done = jazmin.append(path, now=NOW, **{**options, kind: arg})
            for name in counts:
                counts[name] += done[name]
        return counts


class Semantics(Base):
    def test_a_transaction_commits_its_calls_as_one_append(self):
        expected = self.base("seq.jzm")
        counts = self.sequential(expected, CALLS, key_columns=["id"])

        path = self.base("tx.jzm")
        tx = jazmin.begin_append(path, key_columns=["id"], now=NOW)
        self.run_calls(tx, CALLS)
        result = tx.commit()

        want = self.rows_of(expected)
        self.assertEqual(self.rows_of(path), want)
        self.assertEqual({k: result[k] for k in ("inserted", "updated", "deleted")}, counts)
        self.assertEqual(result["row_count"], len(want))
        self.assertEqual(result["append_count"], 1, "the whole batch is one append")

    def test_a_transaction_writes_the_same_bytes_as_one_append(self):
        a = self.base("a.jzm")
        b = self.folder / "b.jzm"
        shutil.copyfile(a, b)  # a file id of its own each time a file is written: copy, then append to each
        jazmin.append(a, insert=[{"id": 10, "v": "x"}, {"id": 11, "v": "y"}, {"id": 12, "v": "z"}], delete={"id": 2}, now=NOW)
        tx = jazmin.begin_append(b, now=NOW)
        tx.insert([{"id": 10, "v": "x"}])
        tx.delete({"id": 2})
        tx.insert([{"id": 11, "v": "y"}, {"id": 12, "v": "z"}])
        tx.commit()
        self.assertEqual(Path(a).read_bytes(), Path(b).read_bytes(), "a committed batch is byte-for-byte one append")

    def test_a_failing_commit_leaves_the_file_as_it_was_and_ends_the_transaction(self):
        path = self.base("fail.jzm")
        before = path.read_bytes()
        tx = jazmin.begin_append(path, key_columns=["id"])
        tx.insert([{"id": 10, "v": "x"}])
        tx.delete({"id": 1})
        tx.insert([{"id": 11, "v": 42}])  # not a string
        with self.assertRaises(jazmin.JazminValidationError):
            tx.commit()
        self.assertEqual(path.read_bytes(), before, "nothing written")
        self.assertFalse((self.folder / "fail.jzm.lock").exists(), "no lock left")
        with self.assertRaisesRegex(jazmin.JazminValidationError, "failed"):
            tx.insert([{"id": 12, "v": "z"}])
        with self.assertRaisesRegex(jazmin.JazminValidationError, "failed"):
            tx.commit()

    def test_rollback_discards_the_calls_and_a_finished_transaction_refuses_more(self):
        path = self.base("rollback.jzm")
        before = path.read_bytes()
        tx = jazmin.begin_append(path)
        tx.insert([{"id": 10, "v": "x"}])
        tx.rollback()
        self.assertEqual(path.read_bytes(), before)
        with self.assertRaisesRegex(jazmin.JazminValidationError, "rolled back"):
            tx.insert([{"id": 11, "v": "y"}])
        with self.assertRaisesRegex(jazmin.JazminValidationError, "rolled back"):
            tx.commit()

        done = jazmin.begin_append(path)
        done.insert([{"id": 10, "v": "x"}])
        done.commit()
        with self.assertRaisesRegex(jazmin.JazminValidationError, "committed"):
            done.delete({"id": 1})
        with self.assertRaisesRegex(jazmin.JazminValidationError, "committed"):
            done.rollback()

    def test_a_transaction_holds_no_lock_or_file_handle_until_commit(self):
        path = self.base("nolock.jzm")
        tx = jazmin.begin_append(path)
        tx.insert([{"id": 10, "v": "x"}])
        self.assertFalse((self.folder / "nolock.jzm.lock").exists())
        jazmin.append(path, insert=[{"id": 20, "v": "other"}])  # another writer in between
        tx.commit()
        rows = self.rows_of(path)
        self.assertEqual([id for id, _ in rows], [1, 2, 3, 20, 10])

    def test_begin_append_refuses_rows_and_upsert_without_key_columns(self):
        path = self.base("options.jzm")
        for name in ("insert", "upsert", "delete"):
            with self.assertRaisesRegex(jazmin.JazminValidationError, name):
                jazmin.begin_append(path, **{name: []})
        tx = jazmin.begin_append(path)
        with self.assertRaisesRegex(jazmin.JazminValidationError, "key_columns"):
            tx.upsert([{"id": 1, "v": "x"}])
        with self.assertRaises(TypeError):
            tx.insert({"id": 1, "v": "x"})
        with self.assertRaises(TypeError):
            tx.delete([{"id": 1}])


class Clashes(Base):
    def test_a_call_that_would_see_a_row_an_earlier_call_adds_is_refused_at_commit(self):
        for calls, message in [
            ([("insert", [{"id": 10, "v": "x"}]), ("delete", {"id": 10})],
             "call 2 (delete) matches a row that call 1 (insert) adds"),
            ([("insert", [{"id": 10, "v": "x"}]), ("upsert", [{"id": 10, "v": "y"}])],
             "call 2 (upsert) has the key of a row that call 1 (insert) adds"),
            ([("upsert", [{"id": 10, "v": "x"}]), ("upsert", [{"id": 10, "v": "y"}])],
             "call 2 (upsert) has the key of a row that call 1 (upsert) adds"),
        ]:
            path = self.base("clash.jzm")
            before = path.read_bytes()
            tx = jazmin.begin_append(path, key_columns=["id"])
            self.run_calls(tx, calls)
            with self.assertRaises(jazmin.JazminValidationError) as raised:
                tx.commit()
            self.assertIn(message, str(raised.exception))
            self.assertEqual(path.read_bytes(), before, "nothing written")

        # Not clashes: a delete before the insert, and a later insert of a key an earlier upsert wrote.
        path = self.base("fine.jzm")
        tx = jazmin.begin_append(path, key_columns=["id"])
        tx.delete({"id": 10})
        tx.insert([{"id": 10, "v": "x"}])
        tx.upsert([{"id": 11, "v": "y"}])
        tx.insert([{"id": 11, "v": "z"}])
        tx.commit()
        rows = self.rows_of(path)
        self.assertEqual(rows, [(1, "a"), (2, "b"), (3, "c"), (10, "x"), (11, "y"), (11, "z")])

    def test_sorted_files_a_call_whose_rows_sort_before_an_earlier_calls_is_refused(self):
        path = self.base("sorted.jzm", sorted_by=["id"])
        before = path.read_bytes()
        tx = jazmin.begin_append(path)
        tx.insert([{"id": 20, "v": "x"}])
        tx.insert([{"id": 10, "v": "y"}])
        with self.assertRaises(jazmin.JazminValidationError) as raised:
            tx.commit()
        self.assertIn("call 2 (insert) has rows that sort before those call 1 (insert) adds", str(raised.exception))
        self.assertEqual(path.read_bytes(), before)

        ok = jazmin.begin_append(path)
        ok.insert([{"id": 11, "v": "y"}, {"id": 10, "v": "x"}])  # within one call: sorted, as append() does
        ok.insert([{"id": 20, "v": "z"}])
        ok.commit()
        rows = self.rows_of(path)
        self.assertEqual([id for id, _ in rows], [1, 2, 3, 10, 11, 20])

    def test_masked_columns_a_delete_after_an_adding_call_is_a_clash(self):
        owner = jazmin.generate_key()
        token = jazmin.generate_file_unlock_token()
        columns = [
            {"name": "id", "type": "int"},
            {"name": "dept", "type": "string"},
            {"name": "salary", "type": "decimal", "mask": {"lock": "hr", "rows": {"id": {"gte": 2}}}},
        ]
        staff = [{"id": 1, "dept": "A", "salary": "52000.00"}, {"id": 2, "dept": "A", "salary": "61000.50"}]
        options = dict(columns=columns, key=owner, access={"partition_by": "dept", "grants": []},
                       locks=[{"id": "hr", "unlock_token": token, "key_service": "https://keys.example.com/jazmin"}])

        def show(path):
            with jazmin.open(path, key=owner, access_state=False) as reader:
                return list(reader.rows())

        # Row with id 0 is outside the mask's rows, so its salary is stored in salary_unmasked, where the delete looks.
        calls = [("insert", [{"id": 0, "dept": "A", "salary": "70000.00"}]),
                 ("delete", {"salary_unmasked": {"gte": "60000"}})]
        expected = self.base("seq.jzm", rows=staff, **options)
        for kind, arg in calls:
            jazmin.append(expected, key=owner, **{kind: arg})
        self.assertEqual(len(show(expected)), 2, "run in turn, the delete removes the inserted row")

        path = self.base("tx.jzm", rows=staff, **options)
        tx = jazmin.begin_append(path, key=owner)
        self.run_calls(tx, calls)
        with self.assertRaises(jazmin.JazminValidationError) as raised:
            tx.commit()
        self.assertIn("call 2 (delete) may match a row that call 1 (insert) adds", str(raised.exception))


class EncryptedAndShared(Base):
    def test_transactions_on_encrypted_and_access_controlled_files_with_the_key(self):
        owner = KEYS["key"]
        reader_key = jazmin.generate_access_key(owner)
        for name, options in [
            ("key", dict(key=owner)),
            ("shared", dict(key=owner, access={"partition_by": "v", "grants": [{"key": reader_key, "rows": ["a"], "columns": ["*"]}]})),
        ]:
            path = self.base(f"{name}.jzm", **options)
            tx = jazmin.begin_append(path, key=owner, key_columns=["id"])
            tx.upsert([{"id": 1, "v": "a2"}])
            tx.insert([{"id": 10, "v": "a"}])
            result = tx.commit()
            self.assertEqual(result["append_count"], 1, name)
            with jazmin.open(path, key=owner) as r:
                self.assertEqual([(row["id"], row["v"]) for row in r], [(2, "b"), (3, "c"), (1, "a2"), (10, "a")], name)


class ContextManager(Base):
    def test_a_with_block_commits_explicitly_and_rolls_back_otherwise(self):
        # Explicit commit inside the block persists.
        path = self.base("commit.jzm")
        with jazmin.begin_append(path) as tx:
            tx.insert([{"id": 10, "v": "x"}])
            result = tx.commit()
        self.assertEqual(result["append_count"], 1)
        rows = self.rows_of(path)
        self.assertEqual([id for id, _ in rows], [1, 2, 3, 10])

        # Leaving the block without committing rolls back: nothing written.
        path = self.base("nocommit.jzm")
        before = path.read_bytes()
        with jazmin.begin_append(path) as tx:
            tx.insert([{"id": 10, "v": "x"}])
        self.assertEqual(path.read_bytes(), before)

        # An exception rolls back and propagates.
        path = self.base("raise.jzm")
        before = path.read_bytes()
        with self.assertRaises(RuntimeError):
            with jazmin.begin_append(path) as tx:
                tx.insert([{"id": 10, "v": "x"}])
                raise RuntimeError("boom")
        self.assertEqual(path.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()
