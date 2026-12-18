"""verify_publisher as an app calls it (spec 6.9.8): trusting only the built-in roots, of which there are none yet, so no
file is certified. The conformance suite (test_conformance.py, level `signed`) checks every result with the test roots.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import unittest
from datetime import datetime, timezone
from pathlib import Path

import jazmin
from jazmin import _core

SPEC = Path(__file__).resolve().parents[2] / "spec"
FIXTURES = SPEC / "fixtures" / "publisher"
WHO = ("name", "organization", "registration", "country", "domain", "kind")


class BuiltInTrust(unittest.TestCase):
    def test_no_file_is_certified_until_the_roots_are_built_in(self):
        for name in ("signed-plain.jzm", "signed-cosigned.jzm", "cross-certified.jzm", "withdrawn.jzm"):
            with self.subTest(file=name):
                r = jazmin.verify_publisher(FIXTURES / name)
                self.assertEqual((r["status"], r["reason"]), ("signed", None))
                # A signed result says nothing of who signed or what: none of it is verified.
                self.assertEqual([r[n] for n in WHO + ("code", "facts", "signed_at", "checked_at")], [None] * 10)
                self.assertEqual(r["cosigners"], [])

    def test_what_comes_before_the_chain_needs_no_root(self):
        for name, expected in [
            ("unsigned.jzm", ("none", None)),
            ("changed-byte.jzm", ("changed", "digest")),
            ("changed-gap.jzm", ("changed", "coverage")),
            ("changed-trailing-byte.jzm", ("not-verified", "not-a-valid-file")),
            ("invalid-block-crc.jzm", ("invalid", "block")),
            ("stripped-algorithm.jzm", ("invalid", "algorithms")),
        ]:
            with self.subTest(file=name):
                r = jazmin.verify_publisher(FIXTURES / name)
                self.assertEqual((r["status"], r["reason"]), expected)

    def test_a_path_and_the_bytes_give_the_same(self):
        path = FIXTURES / "signed-password.jzm"
        r = jazmin.verify_publisher(str(path))
        self.assertEqual(jazmin.verify_publisher(path.read_bytes()), r)
        self.assertEqual(jazmin.verify_publisher(bytearray(path.read_bytes())), r)
        # Signed, not certified: a signed result says nothing of the facts, not even that they need a key.
        self.assertEqual((r["status"], r["facts_need_key"]), ("signed", False))

    def test_what_it_is_given_is_checked(self):
        path = FIXTURES / "signed-plain.jzm"
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.verify_publisher(path, key="jzk1-mistyped")
        for answer in ("an answer", {"answer": "x"}, {"answer": "x", "nonce": 1}, {"answer": "x", "nonce": "y", "more": 1}):
            with self.subTest(status_answer=answer), self.assertRaises(TypeError):
                jazmin.verify_publisher(path, status_answer=answer)
        with self.assertRaises(TypeError):
            jazmin.verify_publisher(42)
        with self.assertRaises(FileNotFoundError):  # an OSError, as for every call that reads a file
            jazmin.verify_publisher(FIXTURES / "no-such-file.jzm")


class TestRoots(unittest.TestCase):
    """With the test PKI's root (for this repository's tests only): times are datetimes in UTC, to the millisecond."""

    def verify(self, name, **given):
        expected = json.loads((FIXTURES / "expected.json").read_text(encoding="utf-8"))
        roots = [(SPEC / "fixtures" / "publisher" / "pki" / "test-root.der").read_bytes()]
        at = datetime(2026, 10, 17, 12, tzinfo=timezone.utc)
        list_text = (FIXTURES / "status" / "revocation-list.jws").read_text(encoding="utf-8")
        return _core._verify_publisher_trusting(FIXTURES / name, roots, expected["oids"]["arc"], at, revocation_list=list_text, **given)

    def test_a_certified_result(self):
        r = self.verify("signed-milliseconds.jzm")
        self.assertEqual(r["status"], "certified")
        self.assertEqual(r["signed_at"], datetime(2026, 10, 13, 9, 30, 0, 250_000, tzinfo=timezone.utc))
        self.assertEqual(r["signed_at"].utcoffset().total_seconds(), 0)
        self.assertIsInstance(r["facts"], (dict, type(None)))
        self.assertIsInstance(r["checked_at"], datetime)

    def test_the_facts_of_an_encrypted_file_need_its_password(self):
        password = json.loads((FIXTURES / "expected.json").read_text(encoding="utf-8"))["secrets"]["password"]
        without = self.verify("signed-password.jzm")
        self.assertEqual((without["status"], without["facts"], without["facts_need_key"]), ("certified", None, True))
        self.assertIsInstance(self.verify("signed-password.jzm", password=password)["facts"], dict)
        # A password that doesn't open the file leaves the facts unread, and is no error.
        self.assertIsNone(self.verify("signed-password.jzm", password="not it")["facts"])


if __name__ == "__main__":
    unittest.main()
