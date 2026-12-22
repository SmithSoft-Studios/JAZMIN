"""`jazmin.grant_access` and `jazmin.revoke_access`: the owner of a shared file gives a key access, or more of it,
keeping what the key has and is not given anew, and takes a key's access away.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import os
import tempfile
import unittest
from pathlib import Path
from datetime import datetime, timedelta, timezone

import jazmin

COLUMNS = [{"name": "id", "type": "int"}, {"name": "ward", "type": "string"}, {"name": "note", "type": "string"}]
ROWS = [{"id": 1, "ward": "A", "note": "note 1"}, {"id": 2, "ward": "B", "note": "note 2"}, {"id": 3, "ward": "C", "note": "note 3"}]


class GrantAccess(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.path = os.path.join(self.folder.name, "wards.jzm")
        self.owner = jazmin.generate_key()
        self.bob = jazmin.generate_access_key(self.owner)
        self.sally = jazmin.generate_access_key(self.owner)

    def shared(self, grants, **options):
        access = {"partition_by": "ward", "column_groups": {"notes": ["note"]}, "grants": grants}
        jazmin.write(self.path, COLUMNS, ROWS, key=self.owner, access=access, **options)

    def seen(self, key, **options):
        with jazmin.open(self.path, key=key, access_state=False, **options) as reader:
            return [row["id"] for row in reader], [column["name"] for column in reader.columns]

    def test_the_owner_reads_who_the_file_is_shared_with(self):
        token = jazmin.generate_unlock_token()
        until = datetime(2099, 1, 1, tzinfo=timezone.utc)
        self.shared([
            {"key": self.bob, "rows": ["A"], "columns": ["*"], "label": "Bob", "expires": until, "unlock_token": token},
            {"key": self.sally},
        ])
        with jazmin.open(self.path, key=self.owner) as reader:
            access = reader.access
        self.assertEqual(access["is_owner"], True)
        self.assertEqual(access["partition_by"], "ward")
        self.assertEqual(access["column_groups"], ["*", "notes"])
        self.assertEqual(sorted(access["visible_partitions"]), ["A", "B", "C"])
        self.assertEqual(access["group_columns"], {"*": ["id", "ward"], "notes": ["note"]})
        bob, sally = access["grants"]
        self.assertEqual(bob, {"key_id": jazmin.access_key_id(self.bob), "rows": ["A"], "columns": ["*"], "label": "Bob", "mode": "online",
                               "expires": until, "files": None, "edit": None, "edit_lost": False, "edit_unreadable": False})
        self.assertEqual(sally, {"key_id": jazmin.access_key_id(self.sally), "rows": "*", "columns": "*", "label": None, "mode": "offline",
                                 "expires": None, "files": None, "edit": None, "edit_lost": False, "edit_unreadable": False})
        # No key, and no token, is in it.
        for secret in (self.owner, self.bob, self.sally, token):
            self.assertNotIn(secret, repr(access))

        # What a key is told of itself.
        with jazmin.open(self.path, key=self.bob, unlock_token=token, access_state=False) as reader:
            mine = reader.access
        self.assertEqual(mine, {"is_owner": False, "partition_by": "ward", "column_groups": ["*", "notes"], "visible_partitions": ["A"],
                                "visible_column_groups": ["*"], "key_id": jazmin.access_key_id(self.bob), "online": True, "expires": until,
                                "edit": None, "edit_lost": False})

        # A revocation and a new grant show in the list.
        jazmin.revoke_access(self.path, self.owner, self.bob)
        with jazmin.open(self.path, key=self.owner) as reader:
            self.assertEqual([grant["key_id"] for grant in reader.access["grants"]], [jazmin.access_key_id(self.sally)])

        # A file that is not shared has nothing to say.
        plain = os.path.join(self.folder.name, "plain.jzm")
        jazmin.write(plain, COLUMNS, ROWS, key=self.owner)
        with jazmin.open(plain, key=self.owner) as reader:
            self.assertIsNone(reader.access)

    def test_a_key_granted_again_keeps_what_it_is_not_given(self):
        token = jazmin.generate_unlock_token()
        until = datetime.now(timezone.utc) + timedelta(days=1)
        self.shared([{"key": self.bob, "rows": ["A"], "columns": ["*"], "label": "Bob", "expires": until, "unlock_token": token}])
        self.assertEqual(self.seen(self.bob, unlock_token=token), ([1], ["id", "ward"]))

        # More rows, and nothing else given: still these columns, still online with its token, still until then.
        done = jazmin.grant_access(self.path, self.owner, self.bob, rows=["A", "B"])
        self.assertEqual(done, {"row_count": 3, "inserted": 0, "updated": 0, "deleted": 0})
        self.assertEqual(self.seen(self.bob, unlock_token=token), ([1, 2], ["id", "ward"]))
        with self.assertRaises(jazmin.JazminUnlockRequiredError):
            self.seen(self.bob)
        with self.assertRaises(jazmin.JazminAccessExpiredError):
            self.seen(self.bob, unlock_token=token, now=until + timedelta(seconds=1))

        # Other columns and a label: the rows are kept, not widened to every row.
        jazmin.grant_access(self.path, self.owner, self.bob, columns="*", label="Bob (audit)")
        self.assertEqual(self.seen(self.bob, unlock_token=token), ([1, 2], ["id", "ward", "note"]))
        # Nothing given at all: as it was.
        jazmin.grant_access(self.path, self.owner, self.bob)
        self.assertEqual(self.seen(self.bob, unlock_token=token), ([1, 2], ["id", "ward", "note"]))

        # A key not yet granted: everything, or what it is given.
        jazmin.grant_access(self.path, self.owner, self.sally)
        self.assertEqual(self.seen(self.sally), ([1, 2, 3], ["id", "ward", "note"]))
        jazmin.grant_access(self.path, self.owner, self.sally, rows=["C"], columns=["*"])
        self.assertEqual(self.seen(self.sally), ([3], ["id", "ward"]))
        self.assertEqual(self.seen(self.bob, unlock_token=token), ([1, 2], ["id", "ward", "note"]))
        self.assertEqual(self.seen(self.owner), ([1, 2, 3], ["id", "ward", "note"]))

    def test_a_key_keeps_its_limit_unless_one_is_given(self):
        package = {"edit": {"key": ["id"], "columns": ["note"]}}
        self.shared([{"key": self.bob, "rows": "*", "edit": {"columns": [], "add": False, "delete": False}}], package=package)

        def may_set_note():
            with jazmin.open(self.path, key=self.bob, access_state=False) as reader:
                try:
                    jazmin.write_changes(reader, {"update": [{"id": 1, "note": "seen"}]})
                    return True
                except jazmin.JazminValidationError:
                    return False

        self.assertFalse(may_set_note())
        jazmin.grant_access(self.path, self.owner, self.bob, rows=["A", "B"])  # more or fewer rows: the limit is kept
        self.assertFalse(may_set_note())
        jazmin.grant_access(self.path, self.owner, self.bob, edit={"columns": ["note"]})
        self.assertTrue(may_set_note())
        self.assertEqual(self.seen(self.bob)[0], [1, 2])
        jazmin.grant_access(self.path, self.owner, self.bob, edit={"columns": []})
        self.assertFalse(may_set_note())
        jazmin.grant_access(self.path, self.owner, self.bob, edit={})  # an empty limit: none
        self.assertTrue(may_set_note())

    def test_access_is_taken_away(self):
        self.shared([{"key": self.bob, "rows": ["A"]}, {"key": self.sally, "rows": ["B"]}])
        before = Path(self.path).read_bytes()
        done = jazmin.revoke_access(self.path, self.owner, self.bob)
        self.assertEqual(done, {"row_count": 3, "inserted": 0, "updated": 0, "deleted": 0})
        with self.assertRaises(jazmin.JazminKeyError):
            self.seen(self.bob)
        self.assertEqual(self.seen(self.sally)[0], [2])
        # The new version has secrets of its own: no byte of the old key slots is what opens it.
        self.assertNotEqual(Path(self.path).read_bytes()[8:56], before[8:56])
        # A key with no grant: revoking it changes no one's access.
        jazmin.revoke_access(self.path, self.owner, self.bob)
        self.assertEqual(self.seen(self.sally)[0], [2])

    def test_what_is_refused_leaves_the_file_as_it_was(self):
        self.shared([{"key": self.bob, "rows": ["A"]}])
        before = Path(self.path).read_bytes()
        other = jazmin.generate_key()
        for call, error in [
            (lambda: jazmin.grant_access(self.path, self.bob, self.sally), jazmin.JazminKeyError),          # not the owner key
            (lambda: jazmin.grant_access(self.path, other, self.sally), jazmin.JazminKeyError),             # another owner key
            (lambda: jazmin.revoke_access(self.path, self.bob, self.bob), jazmin.JazminKeyError),
            (lambda: jazmin.grant_access(self.path, self.owner, self.owner), jazmin.JazminValidationError),  # not an access key
            (lambda: jazmin.revoke_access(self.path, self.owner, self.owner), jazmin.JazminValidationError),
            (lambda: jazmin.grant_access(self.path, self.owner, self.sally, columns=["nothing"]), jazmin.JazminValidationError),
            (lambda: jazmin.grant_access(self.path, self.owner, self.sally, rows="A"), TypeError),
            (lambda: jazmin.grant_access(self.path, self.owner, self.sally, columns=7), TypeError),
            (lambda: jazmin.grant_access(self.path, self.owner, self.sally, label=7), TypeError),
            (lambda: jazmin.grant_access(self.path, self.owner, self.sally, edit={"rows": 1}), jazmin.JazminValidationError),
        ]:
            with self.assertRaises(error):
                call()
            self.assertEqual(Path(self.path).read_bytes(), before)
        self.assertEqual(os.listdir(self.folder.name), ["wards.jzm"])
        # A file that is not shared has no grants.
        plain = os.path.join(self.folder.name, "plain.jzm")
        jazmin.write(plain, COLUMNS, ROWS)
        with self.assertRaises(jazmin.JazminError):
            jazmin.grant_access(plain, self.owner, self.sally)
        with self.assertRaises(jazmin.JazminError):
            jazmin.revoke_access(plain, self.owner, self.sally)


if __name__ == "__main__":
    unittest.main()
