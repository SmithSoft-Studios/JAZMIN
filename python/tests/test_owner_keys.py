"""The owner's side of online keys and locks: `jazmin.inspect`, `access_key_id`, `list_unlock_tokens`,
`issue_unlock_token`, `access_key_of`, `list_file_unlock_tokens` and `issue_file_unlock_token`.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import os
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int"}, {"name": "ward", "type": "string"}]
ROWS = [{"id": 1, "ward": "A"}, {"id": 2, "ward": "B"}, {"id": 3, "ward": "C"}]


class OwnerKeys(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.path = os.path.join(self.folder.name, "wards.jzm")
        self.owner = jazmin.generate_key()

    def refused(self, call, error=jazmin.JazminValidationError):
        with self.assertRaises(error) as raised:
            call()
        return str(raised.exception)

    def test_the_unlock_tokens_of_online_keys(self):
        owner = self.owner
        bob, sally, erin = (jazmin.generate_access_key(owner) for _ in range(3))
        bobs, erins = jazmin.generate_unlock_token(), jazmin.generate_unlock_token()
        until = (datetime.now(timezone.utc) + timedelta(days=1)).replace(microsecond=0)
        grants = [
            {"key": bob, "rows": ["A"], "label": "Bob", "expires": until, "unlock_token": bobs},
            {"key": sally, "label": "Sally"},
            {"key": erin, "unlock_token": erins},
        ]
        jazmin.write(self.path, COLUMNS, ROWS, key=owner, access={"partition_by": "ward", "grants": grants})
        before = Path(self.path).read_bytes()

        bob_id, erin_id = jazmin.access_key_id(bob), jazmin.access_key_id(erin)
        self.assertRegex(bob_id, r"^[0-9a-f]{16}$")
        self.assertEqual(
            jazmin.list_unlock_tokens(self.path, owner),
            [{"key_id": bob_id, "label": "Bob", "expires": until, "token": bobs}, {"key_id": erin_id, "label": None, "expires": None, "token": erins}],
        )
        self.assertEqual(jazmin.issue_unlock_token(self.path, owner, bob), bobs)
        self.assertEqual(jazmin.issue_unlock_token(self.path, owner, bob_id), bobs)
        self.assertEqual(jazmin.issue_unlock_token(self.path, owner, bob_id, now=until), bobs)
        self.assertEqual(jazmin.issue_unlock_token(self.path, owner, erin, now=until + timedelta(days=4000)), erins)
        late = self.refused(lambda: jazmin.issue_unlock_token(self.path, owner, bob, now=until + timedelta(seconds=1)), jazmin.JazminAccessExpiredError)
        self.assertTrue(late.startswith(f"Access for key {bob_id} expired at 20"), late)
        # The token is what opens the file for the key.
        with jazmin.open(self.path, key=bob, unlock_token=jazmin.issue_unlock_token(self.path, owner, bob), access_state=False) as reader:
            self.assertEqual([row["id"] for row in reader], [1])

        sally_id = jazmin.access_key_id(sally)
        self.assertEqual(self.refused(lambda: jazmin.issue_unlock_token(self.path, owner, sally)), f"Key {sally_id} is an offline grant - it needs no unlock token")
        stranger = jazmin.generate_access_key(owner)
        none = f"Key {jazmin.access_key_id(stranger)} has no grant in this file"
        self.assertEqual(self.refused(lambda: jazmin.issue_unlock_token(self.path, owner, stranger)), none)
        self.assertEqual(self.refused(lambda: jazmin.access_key_of(self.path, owner, stranger)), none)
        self.assertEqual(self.refused(lambda: jazmin.issue_unlock_token(self.path, owner, owner)), "Give an access key (jza1-...) or its id")
        self.assertEqual(self.refused(lambda: jazmin.access_key_id(owner)), "Give an access key (jza1-...) or its id")
        self.refused(lambda: jazmin.access_key_id("bob"), jazmin.JazminKeyError)
        with self.assertRaises(TypeError):
            jazmin.issue_unlock_token(self.path, owner, bob, now=datetime(2030, 1, 1))
        with self.assertRaises(TypeError):
            jazmin.issue_unlock_token(self.path, owner, bob, until)

        self.assertEqual(jazmin.access_key_of(self.path, owner, bob_id), bob)
        self.assertEqual(jazmin.access_key_of(self.path, owner, sally), sally)

        # Only the owner key.
        tokens = "Unlock tokens exist only for access-controlled files, and need the owner key"
        self.assertEqual(self.refused(lambda: jazmin.list_unlock_tokens(self.path, sally)), tokens)
        self.assertEqual(self.refused(lambda: jazmin.issue_unlock_token(self.path, sally, bob)), tokens)
        self.assertEqual(self.refused(lambda: jazmin.access_key_of(self.path, sally, bob)), "Access keys are listed only in access-controlled files, and only for the owner key")
        self.refused(lambda: jazmin.list_unlock_tokens(self.path, jazmin.generate_key()), jazmin.JazminKeyError)
        mine = os.path.join(self.folder.name, "mine.jzm")
        jazmin.write(mine, COLUMNS, ROWS, key=owner)
        self.assertEqual(self.refused(lambda: jazmin.list_unlock_tokens(mine, owner)), tokens)
        self.assertEqual(Path(self.path).read_bytes(), before)
        self.assertEqual(sorted(os.listdir(self.folder.name)), ["mine.jzm", "wards.jzm"])

    def test_the_error_for_an_online_key_says_what_to_ask_the_key_service_for(self):
        owner = self.owner
        carol, sally = jazmin.generate_access_key(owner), jazmin.generate_access_key(owner)
        grants = [{"key": carol, "unlock_token": jazmin.generate_unlock_token()}, {"key": sally}]
        jazmin.write(self.path, COLUMNS, ROWS, key=owner, access={"grants": grants})
        for file in (self.path, Path(self.path), Path(self.path).read_bytes(), bytearray(Path(self.path).read_bytes())):
            with self.subTest(file=type(file).__name__), self.assertRaises(jazmin.JazminUnlockRequiredError) as raised:
                jazmin.open(file, key=carol, access_state=False)
            error = raised.exception
            self.assertEqual(error.file_id, jazmin.inspect(self.path)["file_id"])
            self.assertEqual(error.key_id, jazmin.access_key_id(carol))
            self.assertEqual(str(error), "This key needs an unlock token from the file owner's key service")
        # What a key service does with the two: the token that opens the file for that key.
        self.assertEqual(jazmin.inspect(self.path)["file_id"], error.file_id)
        token = jazmin.issue_unlock_token(self.path, owner, error.key_id)
        with jazmin.open(self.path, key=carol, unlock_token=token, access_state=False) as reader:
            self.assertEqual(len(reader), 3)
        # Another error has neither.
        with self.assertRaises(jazmin.JazminKeyError) as raised:
            jazmin.open(self.path, key=jazmin.generate_key())
        self.assertFalse(hasattr(raised.exception, "file_id") or hasattr(raised.exception, "key_id"))

    def test_the_unlock_tokens_of_online_locks(self):
        owner = self.owner
        bob = jazmin.generate_access_key(owner)
        vault, both = jazmin.generate_file_unlock_token(), jazmin.generate_file_unlock_token()
        locks = [
            {"id": "vault", "unlock_token": vault},
            {"id": "cards", "password": "open the cards", "iterations": 1000},
            {"id": "both", "password": "open both", "iterations": 1000, "unlock_token": both, "key_service": "https://keys.example/locks"},
        ]
        files = [{"path": "report.txt", "content": b"the report", "lock": "vault"}]
        jazmin.write(self.path, COLUMNS, ROWS, key=owner, access={"grants": [{"key": bob}]}, locks=locks, files=files)

        self.assertEqual(
            jazmin.list_file_unlock_tokens(self.path, owner),
            [
                {"lock_id": "both", "kind": "both", "key_service": "https://keys.example/locks", "token": both},
                {"lock_id": "vault", "kind": "online", "key_service": None, "token": vault},
            ],
        )
        self.assertEqual(jazmin.issue_file_unlock_token(self.path, owner, "both"), both)
        token = jazmin.issue_file_unlock_token(self.path, owner, "vault")
        self.assertEqual(token, vault)
        with jazmin.open(self.path, key=bob) as reader:
            reader.unlock("vault", unlock_token=token)
            self.assertEqual(reader.read_file("report.txt"), b"the report")
        self.assertEqual(self.refused(lambda: jazmin.issue_file_unlock_token(self.path, owner, "cards")), "Lock 'cards' is a password lock: it has no unlock token")
        self.assertEqual(self.refused(lambda: jazmin.issue_file_unlock_token(self.path, owner, "none")), "No lock 'none' in this file")
        need = "File unlock tokens exist only for access-controlled files, and need the owner key"
        self.assertEqual(self.refused(lambda: jazmin.list_file_unlock_tokens(self.path, bob)), need)
        self.assertEqual(self.refused(lambda: jazmin.issue_file_unlock_token(self.path, bob, "vault")), need)
        self.refused(lambda: jazmin.issue_file_unlock_token(self.path, jazmin.generate_key(), "vault"), jazmin.JazminKeyError)

    def test_a_file_is_inspected_with_no_key(self):
        owner = self.owner
        jazmin.write(self.path, COLUMNS, ROWS, key=owner, access={"partition_by": "ward"})
        said = jazmin.inspect(self.path)
        self.assertEqual(said["file_id"], Path(self.path).read_bytes()[8:24].hex())
        shared = {"file_id": said["file_id"], "version": "1.0", "encrypted": True, "password_protected": False, "access_controlled": True, "appended": False}
        self.assertEqual(said, shared)
        jazmin.append(self.path, key=owner, insert=[{"id": 4, "ward": "A"}])
        self.assertEqual(jazmin.inspect(Path(self.path)), {**shared, "appended": True})
        other = os.path.join(self.folder.name, "other.jzm")
        jazmin.write(other, COLUMNS, ROWS, password="correct horse", kdf_iterations=1000)
        flags = {name: value for name, value in jazmin.inspect(other).items() if name not in ("file_id", "version")}
        self.assertEqual(flags, {"encrypted": True, "password_protected": True, "access_controlled": False, "appended": False})
        jazmin.write(other, COLUMNS, ROWS)
        self.assertFalse(jazmin.inspect(other)["encrypted"])
        Path(other).write_bytes(b"x" * 200)
        self.assertEqual(self.refused(lambda: jazmin.inspect(other), jazmin.JazminFormatError), "Not a JAZMIN file (bad magic)")
        with self.assertRaises(OSError):
            jazmin.inspect(os.path.join(self.folder.name, "none.jzm"))


if __name__ == "__main__":
    unittest.main()
