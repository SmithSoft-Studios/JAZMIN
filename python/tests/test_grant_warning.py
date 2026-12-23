"""A grant that does not say its rows, or its columns, opens them all (spec 7.6). It still does, with a FutureWarning:
the next major version refuses such a grant (TASKS H-74), as the Java library does today.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import inspect
import os
import tempfile
import time
import unittest
import warnings
from datetime import datetime, timedelta, timezone

import jazmin

COLUMNS = [{"name": "id", "type": "int"}, {"name": "ward", "type": "string"}, {"name": "note", "type": "string"}]
ROWS = [{"id": 1, "ward": "A", "note": "note 1"}, {"id": 2, "ward": "B", "note": "note 2"}]
WARNING = ("A grant did not say its rows, or its columns, and so opens all of them. Say '*' for rows and for columns when "
           "that is meant, or list them. The next major version of JAZMIN refuses a grant that leaves either out.")


class GrantWarning(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.path = os.path.join(self.folder.name, "wards.jzm")
        self.owner = jazmin.generate_key()
        self.bob = jazmin.generate_access_key(self.owner)
        self.sally = jazmin.generate_access_key(self.owner)
        self.carol = jazmin.generate_access_key(self.owner)

    def shared(self, grants):
        access = {"partition_by": "ward", "column_groups": {"notes": ["note"]}, "grants": grants}
        jazmin.write(self.path, COLUMNS, ROWS, key=self.owner, access=access)

    def seen(self, key):
        with jazmin.open(self.path, key=key, access_state=False) as reader:
            return len(list(reader)), len(reader.columns)

    def warnings_of(self, act):
        """The warnings of what is done, every one of them (not one for each line of code, as Python shows them)."""
        with warnings.catch_warnings(record=True) as caught:
            warnings.simplefilter("always")
            act()
        for warning in caught:
            self.assertIs(warning.category, FutureWarning)
        return [str(warning.message) for warning in caught]

    def test_a_grant_that_says_its_rows_and_its_columns_warns_of_nothing(self):
        said = [
            {"key": self.bob, "rows": ["A"], "columns": ["*"]},
            {"key": self.sally, "rows": "*", "columns": "*"},
            {"key": self.carol, "rows": [], "columns": ["*", "notes"]},
        ]
        self.assertEqual(self.warnings_of(lambda: self.shared(said)), [])
        self.assertEqual((self.seen(self.bob), self.seen(self.sally)), ((1, 2), (2, 3)))

    def test_a_grant_with_only_its_key_still_opens_everything_and_warns(self):
        self.assertEqual(self.warnings_of(lambda: self.shared([{"key": self.bob}])), [WARNING])
        self.assertEqual(self.seen(self.bob), (2, 3))
        # One warning for a list of grants, however many of them leave something out.
        self.assertEqual(self.warnings_of(lambda: self.shared([{"key": self.bob}, {"key": self.sally, "rows": ["A"]}])), [WARNING])
        # Whichever grant of the list it is: the first, with the last saying both, and the other way round.
        both = {"key": self.sally, "rows": "*", "columns": "*"}
        self.assertEqual(self.warnings_of(lambda: self.shared([{"key": self.bob, "rows": ["A"]}, both])), [WARNING])
        self.assertEqual(self.warnings_of(lambda: self.shared([both, {"key": self.bob, "columns": ["*"]}])), [WARNING])

    def test_rows_without_columns_warns_and_so_does_columns_without_rows(self):
        self.assertEqual(self.warnings_of(lambda: self.shared([{"key": self.bob, "rows": ["A"]}])), [WARNING])
        self.assertEqual(self.seen(self.bob), (1, 3))
        self.assertEqual(self.warnings_of(lambda: self.shared([{"key": self.bob, "columns": ["*"]}])), [WARNING])
        self.assertEqual(self.seen(self.bob), (2, 2))
        # None is nothing said, as a member left out is.
        self.assertEqual(self.warnings_of(lambda: self.shared([{"key": self.bob, "rows": None, "columns": "*"}])), [WARNING])
        self.assertEqual(self.warnings_of(lambda: self.shared([{"key": self.bob, "rows": "*", "columns": None}])), [WARNING])

    def test_the_writer_update_and_append_warn_for_a_grant_they_are_given(self):
        def a_writer():
            access = {"partition_by": "ward", "grants": [{"key": self.bob, "columns": "*"}]}
            with jazmin.Writer(self.path, COLUMNS, key=self.owner, access=access) as writer:
                writer.write_rows(ROWS)

        self.assertEqual(self.warnings_of(a_writer), [WARNING])
        self.shared([{"key": self.bob, "rows": "*", "columns": "*"}])
        self.assertEqual(self.warnings_of(lambda: jazmin.update(self.path, key=self.owner, grants=[{"key": self.sally}])), [WARNING])
        self.assertEqual(self.seen(self.sally), (2, 3))
        self.assertEqual(self.warnings_of(lambda: jazmin.append(self.path, key=self.owner, grants=[{"key": self.carol, "rows": ["A"]}])), [WARNING])
        self.assertEqual(self.seen(self.carol), (1, 3))
        said = [{"key": self.sally, "rows": ["B"], "columns": "*"}]
        self.assertEqual(self.warnings_of(lambda: jazmin.update(self.path, key=self.owner, grants=said)), [])
        self.assertEqual(self.warnings_of(lambda: jazmin.append(self.path, key=self.owner, grants=said)), [])

    def test_the_grants_a_file_has_are_carried_without_a_warning(self):
        self.shared([{"key": self.bob, "rows": "*", "columns": "*"}, {"key": self.sally, "rows": ["A"], "columns": ["*"]}])

        def carried():
            jazmin.update(self.path, key=self.owner, set={"note": "seen"}, where={"id": 1})
            jazmin.append(self.path, key=self.owner, insert=[{"id": 3, "ward": "A", "note": "note 3"}])
            jazmin.compact(self.path, key=self.owner)
            jazmin.revoke_access(self.path, self.owner, self.sally)
            jazmin.rotate_owner_key(self.path, self.owner)

        self.assertEqual(self.warnings_of(carried), [])

    def test_grant_access_warns_for_a_key_with_no_grant_that_is_given_no_rows_or_no_columns(self):
        self.shared([{"key": self.bob, "rows": ["A"], "columns": ["*"]}])
        # A key that has a grant keeps what it is not given: nothing is opened that was not said.
        kept = [
            lambda: jazmin.grant_access(self.path, self.owner, self.bob),
            lambda: jazmin.grant_access(self.path, self.owner, self.bob, rows=["A", "B"]),
            lambda: jazmin.grant_access(self.path, self.owner, self.bob, label="Bob"),
        ]
        for call in kept:
            self.assertEqual(self.warnings_of(call), [])
        self.assertEqual(self.seen(self.bob), (2, 2))
        # A key with no grant gets every row and column it is not given.
        self.assertEqual(self.warnings_of(lambda: jazmin.grant_access(self.path, self.owner, self.sally)), [WARNING])
        self.assertEqual(self.seen(self.sally), (2, 3))
        jazmin.revoke_access(self.path, self.owner, self.sally)
        self.assertEqual(self.warnings_of(lambda: jazmin.grant_access(self.path, self.owner, self.sally, rows=["A"])), [WARNING])
        jazmin.revoke_access(self.path, self.owner, self.sally)
        self.assertEqual(self.warnings_of(lambda: jazmin.grant_access(self.path, self.owner, self.sally, columns="*")), [WARNING])
        jazmin.revoke_access(self.path, self.owner, self.sally)
        self.assertEqual(self.warnings_of(lambda: jazmin.grant_access(self.path, self.owner, self.sally, rows="*", columns="*")), [])
        self.assertEqual(self.warnings_of(lambda: jazmin.grant_access(self.path, self.owner, self.carol, rows=["B"], columns=["*"])), [])
        self.assertEqual(self.seen(self.carol), (1, 2))
        # What is wrong with the call is still said as it was: the wrong key is refused, with no warning before it.
        other = jazmin.generate_key()
        with self.assertRaises(jazmin.JazminKeyError):
            self.warnings_of(lambda: jazmin.grant_access(self.path, other, jazmin.generate_access_key(other)))

    def test_grant_access_warns_for_a_key_whose_grant_has_run_out(self):
        soon = datetime.now(timezone.utc) + timedelta(milliseconds=600)
        self.shared([{"key": self.bob, "rows": ["A"], "columns": ["*"], "expires": soon}])
        self.assertEqual(self.warnings_of(lambda: jazmin.grant_access(self.path, self.owner, self.bob, label="Bob")), [])
        time.sleep(0.8)
        self.assertEqual(self.warnings_of(lambda: jazmin.grant_access(self.path, self.owner, self.bob)), [WARNING])
        self.assertEqual(self.seen(self.bob), (2, 3))

    def test_the_warning_is_the_callers_and_python_says_it_once_for_a_line(self):
        access = {"grants": [{"key": self.bob}]}
        with warnings.catch_warnings(record=True) as caught:
            warnings.simplefilter("default")
            for _ in range(3):
                jazmin.write(self.path, COLUMNS, ROWS, key=self.owner, access=access); line = inspect.currentframe().f_lineno  # noqa: E702
        self.assertEqual([str(warning.message) for warning in caught], [WARNING])
        self.assertEqual((os.path.basename(caught[0].filename), caught[0].lineno), ("test_grant_warning.py", line))
        # grant_access too: at the line that called it.
        with warnings.catch_warnings(record=True) as caught:
            warnings.simplefilter("default")
            jazmin.grant_access(self.path, self.owner, self.sally); line = inspect.currentframe().f_lineno  # noqa: E702
        self.assertEqual([(str(warning.message), warning.lineno) for warning in caught], [(WARNING, line)])

    def test_as_an_error_such_a_grant_is_refused_and_nothing_is_written(self):
        with warnings.catch_warnings():
            warnings.simplefilter("error", FutureWarning)
            with self.assertRaises(FutureWarning):
                self.shared([{"key": self.bob, "rows": ["A"]}])
            self.assertFalse(os.path.exists(self.path))
            self.shared([{"key": self.bob, "rows": ["A"], "columns": "*"}])
            before = os.path.getmtime(self.path), os.path.getsize(self.path)
            with self.assertRaises(FutureWarning):
                jazmin.grant_access(self.path, self.owner, self.sally)
            with self.assertRaises(FutureWarning):
                jazmin.update(self.path, key=self.owner, grants=[{"key": self.sally}])
            self.assertEqual((os.path.getmtime(self.path), os.path.getsize(self.path)), before)
            # What is wrong with a call is said as it was, not hidden by the warning: here, a key that is not the owner's.
            other = jazmin.generate_key()
            with self.assertRaises(jazmin.JazminKeyError):
                jazmin.grant_access(self.path, other, jazmin.generate_access_key(other))
            with self.assertRaises(jazmin.JazminKeyError):
                jazmin.grant_access(self.path, self.bob, self.sally)
        with jazmin.open(self.path, key=self.owner) as reader:
            self.assertEqual([grant["key_id"] for grant in reader.access["grants"]], [jazmin.access_key_id(self.bob)])


if __name__ == "__main__":
    unittest.main()
