"""Change files from Python (spec 7.9): made as the JavaScript and .NET libraries make them, and theirs applied;
changes held when a row changed since the sender's copy, and refused when the document does not allow them.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import os
import shutil
import tempfile
import unittest
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
KEYS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))
KEY = KEYS["key"]

# EDIT_CHANGES and EDIT_AFTER of js/test/fixture-helpers.js.
EDIT_CHANGES = {
    "update": [{"claim": "C-1", "status": "paid", "amount": Decimal("99.95"), "due": datetime(2026, 11, 1, tzinfo=timezone.utc)}],
    "add": [{"claim": "C-9", "region": "B", "status": "new", "note": "from the document"}],
    "delete": [{"claim": "C-2"}],
}
EDIT_AFTER = [
    {"claim": "C-1", "region": "A", "status": "paid", "amount": Decimal("99.95"),
     "due": datetime(2026, 11, 1, tzinfo=timezone.utc), "note": None},
    {"claim": "C-3", "region": "B", "status": "closed", "amount": Decimal("7.25"), "due": None, "note": None},
    {"claim": "C-9", "region": "B", "status": "new", "amount": None, "due": None, "note": "from the document"},
]
EVERYTHING = {"key": ["id"], "columns": ["name", "score"], "add": True, "delete": True}


def applied(updated, added, deleted, file_changed=False, conflicts=(), refused=()):
    return {"sender": None, "file_changed": file_changed, "updated": updated, "added": added, "deleted": deleted,
            "conflicts": list(conflicts), "refused": list(refused)}


def by_claim(path):
    with jazmin.open(path, key=KEY) as reader:
        reader.verify()
        return sorted(reader, key=lambda row: row["claim"])


def ids_and_names(path):
    with jazmin.open(path) as reader:
        return sorted((row["id"], row["name"]) for row in reader)


class Folder(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-changes-"))
        self.addCleanup(shutil.rmtree, self.folder, True)

    def copy(self, name):
        path = self.folder / name
        shutil.copyfile(FIXTURES / name, path)
        return path

    def people(self, edit=None, sorted_by=None, name="people.jzm"):
        path = self.folder / name
        columns = [
            {"name": "id", "type": "int", "nullable": False},
            {"name": "name", "type": "string", "nullable": False},
            {"name": "score", "type": "float"},
        ]
        rows = [(i, f"p{i}", i / 10) for i in (10, 20, 30, 40)]
        jazmin.write(path, columns, rows, package={"edit": edit or EVERYTHING}, sorted_by=sorted_by, chunk_rows=2)
        return path

    def make(self, path, changes):
        with jazmin.open(path) as source:
            return jazmin.write_changes(source, changes)


class Fixture(Folder):
    def test_the_change_file_is_the_one_the_other_libraries_make(self):
        with jazmin.open(FIXTURES / "rust-edit-key.jzm", key=KEY) as source:
            made = jazmin.write_changes(source, EDIT_CHANGES, key=KEY)
        self.assertIsInstance(made, bytes)
        with jazmin.open(made, key=KEY) as ours, jazmin.open(FIXTURES / "js-edit-changes.jzm", key=KEY) as theirs:
            self.assertEqual(ours.columns, theirs.columns)
            self.assertEqual(list(ours), list(theirs))
            mine = {k: v for k, v in ours.metadata["jazmin.changes"].items() if k not in ("file", "based")}
            other = {k: v for k, v in theirs.metadata["jazmin.changes"].items() if k not in ("file", "based")}
            self.assertEqual(mine, other)
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(made)
        for document, change, changed in (
            ("rust-edit-key.jzm", made, False),
            ("rust-edit-key.jzm", (FIXTURES / "js-edit-changes.jzm").read_bytes(), True),
            ("js-edit-key.jzm", (FIXTURES / "dotnet-edit-changes.jzm").read_bytes(), True),
            ("dotnet-edit-key.jzm", bytearray((FIXTURES / "dotnet-edit-changes.jzm").read_bytes()), False),
            ("rust-edit-key.jzm", (FIXTURES / "rust-edit-changes.jzm").read_bytes(), False),
        ):
            path = self.copy(document)
            self.assertEqual(jazmin.apply_changes(path, change, key=KEY), applied(1, 1, 1, changed), document)
            self.assertEqual(by_claim(path), EDIT_AFTER, document)
            os.remove(path)


class Conflicts(Folder):
    def test_rows_changed_since_the_senders_copy_are_held(self):
        path = self.people()
        change = self.make(path, {
            "update": [{"id": 10, "name": "ten"}, {"id": 20, "score": 9.0}],
            "add": [{"id": 50, "name": "fifty"}],
            "delete": [{"id": 30}, {"id": 40}],
        })
        meanwhile = self.make(path, {
            "update": [{"id": 10, "name": "TEN", "score": 5.0}, {"id": 30, "score": None}],
            "add": [{"id": 50, "name": "owner's"}],
            "delete": [{"id": 40}],
        })
        self.assertEqual(jazmin.apply_changes(path, meanwhile), applied(2, 1, 1))
        before = path.read_bytes()
        held = [
            {"op": "add", "key": {"id": 50}, "kind": "exists"},
            {"op": "update", "key": {"id": 10}, "kind": "changed",
             "columns": [{"name": "name", "before": "p10", "wanted": "ten", "now": "TEN"}]},
            {"op": "delete", "key": {"id": 30}, "kind": "changed",
             "columns": [{"name": "score", "before": 3.0, "wanted": None, "now": None}]},
            {"op": "delete", "key": {"id": 40}, "kind": "missing"},
        ]
        self.assertEqual(jazmin.apply_changes(path, change, dry_run=True), applied(1, 0, 0, conflicts=held))
        self.assertEqual(path.read_bytes(), before, "a dry run writes nothing")
        self.assertEqual(jazmin.apply_changes(path, change), applied(1, 0, 0, conflicts=held))
        self.assertEqual(ids_and_names(path), [(10, "TEN"), (20, "p20"), (30, "p30"), (50, "owner's")])
        done = jazmin.apply_changes(path, change, overwrite=True)
        self.assertEqual((done["updated"], done["added"], done["deleted"], len(done["conflicts"])), (3, 0, 1, 1))
        self.assertEqual(ids_and_names(path), [(10, "ten"), (20, "p20"), (50, "fifty")])

    def test_a_conflict_in_columns_of_lists_and_objects_gives_them_as_python_does(self):
        path = self.folder / "tags.jzm"
        columns = [{"name": "id", "type": "int", "nullable": False},
                   {"name": "tags", "type": "list", "item": {"type": "string"}},
                   {"name": "place", "type": "object", "fields": [{"name": "city", "type": "string"}]}]
        jazmin.write(path, columns, [(1, ["a"], {"city": "Durban"})],
                     package={"edit": {"key": ["id"], "columns": ["tags", "place"]}})
        change = self.make(path, {"update": [{"id": 1, "tags": ["b", "c"], "place": {"city": "Paarl"}}]})
        jazmin.apply_changes(path, self.make(path, {"update": [{"id": 1, "tags": ["z"], "place": None}]}))
        done = jazmin.apply_changes(path, change)
        self.assertEqual(done["conflicts"][0]["columns"], [
            {"name": "tags", "before": ["a"], "wanted": ["b", "c"], "now": ["z"]},
            {"name": "place", "before": {"city": "Durban"}, "wanted": {"city": "Paarl"}, "now": None},
        ])


class Refused(Folder):
    def test_what_the_document_does_not_allow_is_refused_when_applied(self):
        sender = self.people(name="sender.jzm")
        change = self.make(sender, {
            "update": [{"id": 10, "score": 1.0}, {"id": 20, "name": "twenty"}],
            "add": [{"id": 50, "score": 5.0}],
            "delete": [{"id": 30}],
        })
        target = self.people(dict(EVERYTHING, columns=["name"], delete=False), name="target.jzm")
        done = jazmin.apply_changes(target, change)
        self.assertEqual(done["refused"], [
            {"op": "add", "key": {"id": 50}, "reason": "column 'score' can't be changed by this sender"},
            {"op": "update", "key": {"id": 10}, "reason": "column 'score' can't be changed by this sender"},
            {"op": "delete", "key": {"id": 30}, "reason": "the document doesn't allow deleting rows"},
        ])
        self.assertEqual((done["updated"], done["file_changed"]), (1, True))
        self.assertEqual(ids_and_names(target)[1], (20, "twenty"))

    def test_changes_that_cannot_be_sent_are_refused(self):
        path = self.people()
        with jazmin.open(path) as reader:
            def refused(changes, error=jazmin.JazminValidationError):
                with self.assertRaises(error) as caught:
                    jazmin.write_changes(reader, changes)
                return str(caught.exception)
            self.assertEqual(refused({}), "No changes to save")
            self.assertEqual(refused({"update": [{"id": 10}]}), "Changes: the update of id 10 changes nothing")
            self.assertEqual(refused({"update": [{"id": 10, "age": 3}]}), "Column 'age' can't be changed through this document")
            self.assertEqual(refused({"add": [{"id": 10, "name": "x"}]}), "A row with id 10 is already there: change it instead")
            self.assertEqual(refused({"update": [{"id": 11, "name": "x"}]}), "No row with id 11 is visible with this key")
            self.assertEqual(refused({"rename": []}), "Changes are 'update', 'add' and 'delete', not 'rename'")
            self.assertIn("score", refused({"update": [{"id": 10, "score": "high"}]}))
            refused([], TypeError)
            refused({"update": {"id": 10}}, TypeError)
            refused({"update": [(10, "x")]}, TypeError)
            made = jazmin.write_changes(reader, {"update": None, "add": [], "delete": [{"id": 10}]})
        self.assertEqual(jazmin.apply_changes(path, made), applied(0, 0, 1))
        with jazmin.open(FIXTURES / "rust-edit-key.jzm", key=KEY) as keyed:
            with self.assertRaisesRegex(jazmin.JazminValidationError, "Give the key or password"):
                jazmin.write_changes(keyed, {"delete": [{"claim": "C-1"}]})
        with jazmin.open(FIXTURES / "js-plain.jzm") as plain:
            with self.assertRaisesRegex(jazmin.JazminValidationError, "has no package.edit"):
                jazmin.write_changes(plain, {"delete": [{"id": 1}]})

    def test_a_change_file_for_another_document_is_refused(self):
        path = self.people()
        before = path.read_bytes()
        with self.assertRaisesRegex(jazmin.JazminValidationError, r"^This is not a change file \(version 1\)$"):
            jazmin.apply_changes(path, (FIXTURES / "js-plain.jzm").read_bytes())
        with self.assertRaisesRegex(jazmin.JazminValidationError, "made for another file"):
            jazmin.apply_changes(path, (FIXTURES / "js-edit-changes.jzm").read_bytes())
        with self.assertRaises(TypeError):
            jazmin.apply_changes(path, "not bytes")
        self.assertEqual(path.read_bytes(), before)

    def test_a_sorted_table_takes_changes_at_their_place(self):
        path = self.people(sorted_by=["id"])
        with jazmin.open(path) as reader:
            settings = reader.package
        self.assertEqual(jazmin.apply_changes(path, self.make(path, {"add": [{"id": 25, "name": "between"}]})), applied(0, 1, 0))
        with jazmin.open(path) as reader:
            self.assertEqual([row["id"] for row in reader], [10, 20, 25, 30, 40])
            self.assertEqual(reader.package, settings)
        self.assertEqual(jazmin.apply_changes(path, self.make(path, {"add": [{"id": 50, "name": "last"}]})), applied(0, 1, 0))
        with jazmin.open(path) as reader:
            self.assertEqual([row["id"] for row in reader], [10, 20, 25, 30, 40, 50])



class Shared(Folder):
    def test_an_access_key_holder_sends_changes_within_its_limit(self):
        limits = FIXTURES / "edit-limits" / "js-edit-limits.jzm"
        with jazmin.open(limits, key=KEYS["bob"], access_state=False) as bob:
            made = jazmin.write_changes(bob, {"update": [{"ack": "A-1", "ackAction": "acknowledged"}]})
        for key in (None, KEY, KEYS["bob"]):
            with self.assertRaises(jazmin.JazminError):
                jazmin.open(made, key=key)
        with jazmin.open(limits, key=KEYS["sally"], access_state=False) as sally:
            with self.assertRaisesRegex(jazmin.JazminValidationError, "^Column 'ackAction' can't be changed with this key$"):
                jazmin.write_changes(sally, {"update": [{"ack": "A-1", "ackAction": "x"}]})
            with self.assertRaisesRegex(jazmin.JazminValidationError, "^This key can't add rows$"):
                jazmin.write_changes(sally, {"add": [{"ack": "A-9", "ward": "W1"}]})
            self.assertIsInstance(jazmin.write_changes(sally, {"update": [{"ack": "A-1", "ackNote": "x"}]}), bytes)
        with jazmin.open(limits, key=KEY) as owner:
            with self.assertRaisesRegex(jazmin.JazminValidationError, "owner changes it directly"):
                jazmin.write_changes(owner, {"update": [{"ack": "A-1", "ackNote": "x"}]})

    def test_the_owner_applies_a_change_file_sent_with_an_access_key(self):
        path = self.folder / "acks.jzm"
        shutil.copyfile(FIXTURES / "edit-limits" / "js-edit-limits.jzm", path)
        with jazmin.open(path, key=KEYS["sally"], access_state=False) as sally:
            made = jazmin.write_changes(sally, {"update": [{"ack": "A-3", "ackNote": "isolation started"}]})
        with self.assertRaisesRegex(jazmin.JazminValidationError, "applied with its owner key"):
            jazmin.apply_changes(path, made, key=KEYS["bob"])
        with self.assertRaisesRegex(jazmin.JazminValidationError, "^Key 0000000000000000 has no grant in this file"):
            jazmin.apply_changes(path, made, key=KEY, key_id="0000000000000000")
        with self.assertRaisesRegex(TypeError, "received_at"):
            jazmin.apply_changes(path, made, key=KEY, received_at=datetime(2026, 1, 1))
        done = jazmin.apply_changes(path, made, key=KEY, received_at=datetime(2026, 1, 1, tzinfo=timezone.utc))
        self.assertEqual((done["updated"], done["refused"], done["file_changed"]), (1, [], False))
        self.assertEqual(len(done["sender"]), 16)
        with jazmin.open(path, key=KEY) as owner:
            self.assertEqual({row["ack"]: row["ackNote"] for row in owner}["A-3"], "isolation started")
        # Sally's change file outside her limit, made by hand by the JavaScript fixtures: refused as edit-limits.json says.
        limits = json.loads((FIXTURES / "edit-limits" / "edit-limits.json").read_text(encoding="utf-8"))
        shutil.copyfile(FIXTURES / "edit-limits" / "js-edit-limits.jzm", path)
        done = jazmin.apply_changes(path, (FIXTURES / "edit-limits" / "js-edit-limits-changes.jzm").read_bytes(), key=KEY)
        self.assertEqual([r["reason"] for r in done["refused"]], [r["reason"] for r in limits["applied"]["refused"]])
        self.assertEqual(done["updated"], limits["applied"]["updated"])


class Limits(Folder):
    """Limits per key written through this package (spec 7.9.1): edit-limits.json's file, as the other libraries write it."""

    def write(self, grants=None, edit=True):
        limits = json.loads((FIXTURES / "edit-limits" / "edit-limits.json").read_text(encoding="utf-8"))
        path = self.folder / "acks.jzm"
        given = [{"key": KEYS[g["key"]], "rows": g["rows"], "label": g["label"], "edit": g.get("edit")} for g in limits["grants"]]
        package = {"entry": "index.html", **({"edit": limits["package"]["edit"]} if edit else {})}
        access = {"partition_by": limits["partitionBy"], "grants": grants(given) if grants else given}
        files = [{"path": f["path"], "content": f["content"]} for f in limits["files"]]
        jazmin.write(path, limits["columns"], limits["rows"], key=KEY, access=access, package=package, files=files)
        return path, limits

    def test_limits_are_written_and_narrow_what_keys_send(self):
        path, limits = self.write()
        with jazmin.open(path, key=KEY) as owner:
            self.assertEqual(owner.writer_features, limits["writerFeatures"])
            self.assertEqual(owner.package["edit"], limits["package"]["edit"])
        with jazmin.open(path, key=KEYS["sally"], access_state=False) as sally:
            with self.assertRaisesRegex(jazmin.JazminValidationError, "^Column 'ackAction' can't be changed with this key$"):
                jazmin.write_changes(sally, {"update": [{"ack": "A-1", "ackAction": "x"}]})
            with self.assertRaisesRegex(jazmin.JazminValidationError, "^This key can't delete rows$"):
                jazmin.write_changes(sally, {"delete": [{"ack": "A-2"}]})
        with jazmin.open(path, key=KEYS["bob"], access_state=False) as bob:
            self.assertIsInstance(jazmin.write_changes(bob, {"delete": [{"ack": "A-2"}]}), bytes)
        # The JavaScript library's change file for sally (the same keys) applies as the fixture says.
        done = jazmin.apply_changes(path, (FIXTURES / "edit-limits" / "js-edit-limits-changes.jzm").read_bytes(), key=KEY)
        self.assertEqual([r["reason"] for r in done["refused"]], [r["reason"] for r in limits["applied"]["refused"]])
        self.assertEqual((done["updated"], done["added"], done["deleted"]), tuple(limits["applied"][n] for n in ("updated", "added", "deleted")))

    def test_a_limit_is_kept_when_the_settings_are_narrowed_and_widened_again(self):
        path, limits = self.write()
        for edit in (limits["kept"]["edit"], limits["package"]["edit"]):
            jazmin.update(path, key=KEY, package={"entry": "index.html", "edit": edit})
            with jazmin.open(path, key=KEY) as owner:
                self.assertEqual((owner.writer_features, owner.package["edit"]), (["edit-limits"], edit))
        with jazmin.open(path, key=KEYS["sally"], access_state=False) as sally:
            with self.assertRaisesRegex(jazmin.JazminValidationError, "^This key can't delete rows$"):
                jazmin.write_changes(sally, {"delete": [{"ack": "A-2"}]})

    def test_limits_that_can_never_narrow_are_not_written(self):
        wide = {"add": True, "delete": True}
        path, _ = self.write(lambda grants: [{**g, "edit": wide} for g in grants])
        with jazmin.open(path, key=KEY) as owner:
            self.assertEqual(owner.writer_features, [])
        path, _ = self.write(edit=False)
        with jazmin.open(path, key=KEY) as owner:
            self.assertEqual(owner.writer_features, ["edit-limits"])

    def test_a_limit_is_checked(self):
        sally = lambda limit: lambda grants: [{**g, "edit": limit} if g["label"] == "Infection control" else g for g in grants]  # noqa: E731
        for limit, error, message in [
            ({"columns": ["result"]}, jazmin.JazminValidationError, "^grant 1: edit can only narrow the document's: 'result' isn't an editable column$"),
            ({"columns": ["ackNote", "ackNote"]}, jazmin.JazminValidationError, "^grant 1: edit.columns names a column twice$"),
            ({"rows": []}, jazmin.JazminValidationError, r"^grant 1: edit: unknown setting 'rows' \(columns, add, delete\)$"),
            ({"add": "no"}, TypeError, "^grant 1: edit.add is True or False$"),
            ("ackNote", TypeError, "^grant 1: edit is a dict"),
        ]:
            with self.subTest(limit=limit):
                with self.assertRaisesRegex(error, message):
                    self.write(sally(limit))


class OneWriter(Folder):
    """Applying takes the file's lock before it reads the file (spec 11.2); a dry run needs none."""

    def test_another_writer_at_work_refuses_it(self):
        path = self.folder / "people.jzm"
        columns = [{"name": "id", "type": "int", "nullable": False}, {"name": "name", "type": "string"}, {"name": "score", "type": "float"}]
        jazmin.write(path, columns, [(10, "p10", 1.0), (20, "p20", 2.0)], package={"edit": EVERYTHING})
        with jazmin.open(path) as sender:
            change = jazmin.write_changes(sender, {"update": [{"id": 10, "name": "ten"}]})
        lock = self.folder / "people.jzm.lock"
        lock.write_bytes(b"")
        for given in (change, b"not a change file"):
            with self.assertRaisesRegex(OSError, "Another writer"):
                jazmin.apply_changes(path, given)
        self.assertEqual(jazmin.apply_changes(path, change, dry_run=True)["updated"], 1)
        self.assertTrue(lock.exists(), "another writer's lock stays")
        lock.unlink()
        self.assertEqual(jazmin.apply_changes(path, change)["updated"], 1)
        self.assertEqual(os.listdir(self.folder), ["people.jzm"], "no lock file is left")


if __name__ == "__main__":
    unittest.main()
