"""`jazmin.rotate_key` (a file under another key or a password) and `jazmin.rotate_owner_key` (a shared file under a
new owner key, with a new access key for every grant).

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import os
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int"}, {"name": "ward", "type": "string"}, {"name": "note", "type": "string"}]
ROWS = [{"id": 1, "ward": "A", "note": "note 1"}, {"id": 2, "ward": "B", "note": "note 2"}, {"id": 3, "ward": "C", "note": "note 3"}]


class Rotate(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.path = os.path.join(self.folder.name, "wards.jzm")

    def ids(self, **options):
        with jazmin.open(self.path, access_state=False, **options) as reader:
            return [row["id"] for row in reader]

    def test_a_files_key_is_changed_for_another_or_a_password(self):
        first, second = jazmin.generate_key(), jazmin.generate_key()
        jazmin.write(self.path, COLUMNS, ROWS, key=first)
        jazmin.append(self.path, key=first, insert=[{"id": 4, "ward": "D", "note": None}], delete={"id": 1})
        before = Path(self.path).read_bytes()

        done = jazmin.rotate_key(self.path, key=first, new_key=second)
        self.assertEqual(done, {"bytes": os.path.getsize(self.path)})
        self.assertEqual(self.ids(key=second), [2, 3, 4])
        with self.assertRaises(jazmin.JazminKeyError):
            self.ids(key=first)
        self.assertNotEqual(Path(self.path).read_bytes()[8:56], before[8:56])

        jazmin.rotate_key(self.path, key=second, new_password="correct horse", kdf_iterations=1000)
        self.assertEqual(self.ids(password="correct horse"), [2, 3, 4])
        with self.assertRaises(jazmin.JazminKeyError):
            self.ids(key=second)
        with self.assertRaises(jazmin.JazminKeyError):
            self.ids(password="wrong")
        jazmin.rotate_key(self.path, password="correct horse", new_password="battery staple", kdf_iterations=1000)
        self.assertEqual(self.ids(password="battery staple"), [2, 3, 4])
        jazmin.rotate_key(self.path, password="battery staple", new_key=first)
        self.assertEqual(self.ids(key=first), [2, 3, 4])
        self.assertEqual(os.listdir(self.folder.name), ["wards.jzm"])

    def test_what_a_new_key_refuses_leaves_the_file_as_it_was(self):
        first, second = jazmin.generate_key(), jazmin.generate_key()
        jazmin.write(self.path, COLUMNS, ROWS, key=first)
        before = Path(self.path).read_bytes()
        access = jazmin.generate_access_key(second)
        for options, error in [
            ({"key": second, "new_key": second}, jazmin.JazminKeyError),
            ({"new_key": second}, jazmin.JazminKeyError),
            ({"key": first}, jazmin.JazminValidationError),
            ({"key": first, "new_key": second, "new_password": "words"}, jazmin.JazminValidationError),
            ({"key": first, "new_key": access}, jazmin.JazminValidationError),
            ({"key": first, "new_password": "words", "kdf_iterations": 10}, jazmin.JazminValidationError),
        ]:
            with self.subTest(options=list(options)), self.assertRaises(error):
                jazmin.rotate_key(self.path, **options)
            self.assertEqual(Path(self.path).read_bytes(), before)
        plain = os.path.join(self.folder.name, "plain.jzm")
        jazmin.write(plain, COLUMNS, ROWS)
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.rotate_key(plain, new_key=second)
        owner = jazmin.generate_key()
        jazmin.write(self.path, COLUMNS, ROWS, key=owner, access={"partition_by": "ward"})
        with self.assertRaises(jazmin.JazminValidationError) as refused:
            jazmin.rotate_key(self.path, key=owner, new_key=second)
        self.assertIn("rotate_owner_key", str(refused.exception))
        with self.assertRaises(jazmin.JazminKeyError):  # a file with no key is not opened with one
            jazmin.rotate_owner_key(plain, owner)
        mine = os.path.join(self.folder.name, "mine.jzm")
        jazmin.write(mine, COLUMNS, ROWS, key=owner)
        with self.assertRaises(jazmin.JazminValidationError) as refused:
            jazmin.rotate_owner_key(mine, owner)
        self.assertEqual(str(refused.exception), "The file is not shared with access keys: rotate_key changes its key")

    def test_a_shared_file_gets_a_new_owner_key_and_new_access_keys(self):
        owner = jazmin.generate_key()
        bob, sally = jazmin.generate_access_key(owner), jazmin.generate_access_key(owner)
        token = jazmin.generate_unlock_token()
        until = (datetime.now(timezone.utc) + timedelta(days=1)).replace(microsecond=0)
        grants = [
            {"key": bob, "rows": ["A"], "columns": ["*"], "label": "Bob", "expires": until, "unlock_token": token,
             "edit": {"columns": [], "add": False, "delete": False}},
            {"key": sally, "rows": ["B", "C"]},
        ]
        access = {"partition_by": "ward", "column_groups": {"notes": ["note"]}, "grants": grants}
        jazmin.write(self.path, COLUMNS, ROWS, key=owner, access=access, package={"edit": {"key": ["id"], "columns": ["note"]}})

        done = jazmin.rotate_owner_key(self.path, owner)
        new_owner = done["owner_key"]
        self.assertTrue(new_owner.startswith("jzk1-") and new_owner != owner)
        new_bob, new_sally = done["access_keys"]
        self.assertEqual({name: new_bob[name] for name in ("label", "online", "expires")}, {"label": "Bob", "online": True, "expires": until})
        self.assertEqual({name: new_sally[name] for name in ("label", "online", "expires", "unlock_token")},
                         {"label": None, "online": False, "expires": None, "unlock_token": None})
        self.assertEqual(sorted(new_bob), ["expires", "key", "label", "online", "previous", "unlock_token"])
        self.assertEqual(len(new_bob["previous"]), 16)
        self.assertNotEqual(new_bob["previous"], new_sally["previous"])
        self.assertTrue(new_bob["key"].startswith("jza1-") and new_bob["key"] not in (bob, sally))
        self.assertTrue(new_bob["unlock_token"].startswith("jzu1-") and new_bob["unlock_token"] != token)

        # The old keys and the old token open nothing of it.
        for options in ({"key": owner}, {"key": bob, "unlock_token": token}, {"key": sally}, {"key": new_bob["key"], "unlock_token": token}):
            with self.assertRaises(jazmin.JazminError):
                self.ids(**options)
        with self.assertRaises(jazmin.JazminUnlockRequiredError):
            self.ids(key=new_bob["key"])
        # The new ones open what the old ones did, until the time they had.
        self.assertEqual(self.ids(key=new_owner), [1, 2, 3])
        self.assertEqual(self.ids(key=new_bob["key"], unlock_token=new_bob["unlock_token"]), [1])
        self.assertEqual(self.ids(key=new_sally["key"]), [2, 3])
        with self.assertRaises(jazmin.JazminAccessExpiredError):
            self.ids(key=new_bob["key"], unlock_token=new_bob["unlock_token"], now=until + timedelta(seconds=1))
        with jazmin.open(self.path, key=new_bob["key"], unlock_token=new_bob["unlock_token"], access_state=False) as his:
            self.assertEqual([column["name"] for column in his.columns], ["id", "ward"])
            # What a key may send back stays as it was: Bob's limit lets him set nothing, Sally has none.
            with self.assertRaises(jazmin.JazminValidationError):
                jazmin.write_changes(his, {"update": [{"id": 1, "note": "seen"}]})
        with jazmin.open(self.path, key=new_sally["key"], access_state=False) as hers:
            self.assertTrue(jazmin.write_changes(hers, {"update": [{"id": 2, "note": "seen"}]}))

        # A key of one's own choosing; and what is refused.
        chosen = jazmin.generate_key()
        again = jazmin.rotate_owner_key(self.path, new_owner, new_key=chosen)
        self.assertEqual(again["owner_key"], chosen)
        self.assertEqual(self.ids(key=chosen), [1, 2, 3])
        self.assertEqual([key["previous"] for key in again["access_keys"]] == [key["previous"] for key in done["access_keys"]], False)
        before = Path(self.path).read_bytes()
        for call, error in [
            (lambda: jazmin.rotate_owner_key(self.path, new_owner), jazmin.JazminKeyError),
            (lambda: jazmin.rotate_owner_key(self.path, again["access_keys"][1]["key"]), jazmin.JazminKeyError),
            (lambda: jazmin.rotate_owner_key(self.path, chosen, new_key=again["access_keys"][1]["key"]), jazmin.JazminValidationError),
        ]:
            with self.assertRaises(error):
                call()
            self.assertEqual(Path(self.path).read_bytes(), before)
        self.assertEqual(os.listdir(self.folder.name), ["wards.jzm"])


if __name__ == "__main__":
    unittest.main()
