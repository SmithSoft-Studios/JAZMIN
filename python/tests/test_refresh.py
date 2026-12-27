"""Reader lifecycle from Python (spec 11.2, J-11): changed() tells a reader its file has a new version, and refresh()
opens it, leaving the old reader reading its own version. Only a reader opened from a path answers.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"


def dataset():
    with jazmin.open(FIXTURES / "js-plain.jzm") as source:
        return source.columns, list(source)


class Refresh(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-refresh-"))
        self.addCleanup(shutil.rmtree, self.folder, True)
        self.columns, self.rows = dataset()

    def write(self, name, rows, **options):
        path = self.folder / name
        jazmin.write(path, self.columns, rows, **options)
        return path

    def test_an_unchanged_file_is_not_changed_and_refresh_returns_the_same_reader(self):
        path = self.write("f.jzm", self.rows[:3])
        reader = jazmin.open(path)
        self.assertFalse(reader.changed())
        self.assertFalse(reader.changed())  # asked again, still no
        self.assertIs(reader.refresh(), reader)  # the same object, as JavaScript and .NET return
        self.assertEqual(reader.row_count, 3)

    def test_after_an_append_changed_is_true_and_refresh_opens_the_new_version(self):
        path = self.write("f.jzm", self.rows[:3])
        reader = jazmin.open(path)
        jazmin.append(path, insert=self.rows[3:6])
        self.assertTrue(reader.changed())
        fresh = reader.refresh()
        self.assertIsNot(fresh, reader)
        self.assertEqual(fresh.row_count, 6)
        self.assertEqual(reader.row_count, 3)  # the old reader keeps its version
        self.assertFalse(fresh.changed())

    def test_a_file_replaced_by_a_new_version_is_changed_and_refresh_reads_it(self):
        path = self.write("f.jzm", self.rows[:3])
        reader = jazmin.open(path)
        # A rewrite (update, compact or a key rotation) puts a new version, with a new file id, in the file's place.
        jazmin.update(path)
        self.assertTrue(reader.changed())
        self.assertEqual(reader.refresh().row_count, 3)

    def test_an_unfinished_append_is_not_a_change(self):
        path = self.write("f.jzm", self.rows[:3])
        reader = jazmin.open(path)
        with open(path, "ab") as handle:  # bytes after the last trailer, with no valid trailer of their own
            handle.write(b"\0" * 80)
        self.assertFalse(reader.changed())
        self.assertEqual(reader.refresh().row_count, 3)

    def test_a_reader_opened_from_bytes_refuses_changed_and_refresh(self):
        path = self.write("f.jzm", self.rows[:3])
        reader = jazmin.open(path.read_bytes())
        with self.assertRaises(jazmin.JazminValidationError):
            reader.changed()
        with self.assertRaises(jazmin.JazminValidationError):
            reader.refresh()

    def test_a_password_file_refreshes_after_an_append(self):
        path = self.write("f.jzm", self.rows[:3], password="a strong secret", kdf_iterations=1000)
        reader = jazmin.open(path, password="a strong secret")
        jazmin.append(path, insert=self.rows[3:6], password="a strong secret")
        self.assertTrue(reader.changed())
        self.assertEqual(reader.refresh().row_count, 6)

    # Removing an open file and still reading the version a reader holds is Unix behaviour; Windows is covered by the
    # JavaScript and .NET suites.
    @unittest.skipIf(sys.platform == "win32", "deleting an open file is Unix behaviour")
    def test_a_file_that_is_gone_counts_as_changed_and_refresh_fails(self):
        path = self.write("f.jzm", self.rows[:3])
        reader = jazmin.open(path)
        os.remove(path)
        self.assertTrue(reader.changed())
        with self.assertRaises(Exception):
            reader.refresh()


if __name__ == "__main__":
    unittest.main()
