"""The reader cache from Python (J-11): jazmin.ReaderCache keeps one reader per file open across requests, follows
each file to its new versions, bounds how many it keeps, keys entries by the opening key, and never serves an expired
key. It mirrors the JavaScript and .NET caches.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import shutil
import tempfile
import unittest
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"


def dataset():
    with jazmin.open(FIXTURES / "js-plain.jzm") as source:
        return source.columns, list(source)


class ReaderCache(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-reader-cache-"))
        self.addCleanup(shutil.rmtree, self.folder, True)
        self.columns, self.rows = dataset()

    def write(self, name, rows, **options):
        path = self.folder / name
        jazmin.write(path, self.columns, rows, **options)
        return path

    def test_a_cache_keeps_a_reader_open_across_opens(self):
        path = self.write("f.jzm", self.rows[:3])
        cache = jazmin.ReaderCache(10)
        self.assertEqual(cache.max, 10)
        self.assertEqual(len(cache), 0)
        with cache.open(path) as reader:
            self.assertEqual(reader.row_count, 3)
        self.assertEqual(len(cache), 1)  # the reader stays open for the next request
        with cache.open(path) as reader:  # served from the cache
            self.assertEqual(reader.row_count, 3)
        self.assertEqual(len(cache), 1)

    def test_a_default_cache_keeps_a_hundred(self):
        self.assertEqual(jazmin.ReaderCache().max, 100)

    def test_the_lease_reader_is_also_on_the_lease_object(self):
        path = self.write("f.jzm", self.rows[:3])
        cache = jazmin.ReaderCache()
        lease = cache.open(path)
        try:
            self.assertEqual(lease.reader.row_count, 3)
        finally:
            lease.release()

    def test_a_new_version_is_seen_on_the_next_open(self):
        path = self.write("f.jzm", self.rows[:3])
        cache = jazmin.ReaderCache()
        with cache.open(path) as reader:
            self.assertEqual(reader.row_count, 3)
        jazmin.append(path, insert=self.rows[3:6])
        with cache.open(path) as reader:  # the cache refreshes the reader to the new version
            self.assertEqual(reader.row_count, 6)

    def test_two_files_are_two_entries(self):
        a = self.write("a.jzm", self.rows[:3])
        b = self.write("b.jzm", self.rows[:5])
        cache = jazmin.ReaderCache()
        with cache.open(a) as reader:
            self.assertEqual(reader.row_count, 3)
        with cache.open(b) as reader:
            self.assertEqual(reader.row_count, 5)
        self.assertEqual(len(cache), 2)

    def test_a_password_file_is_kept_open_and_reopened_from_the_cache(self):
        path = self.write("f.jzm", self.rows[:3], password="a strong secret", kdf_iterations=1000)
        cache = jazmin.ReaderCache()
        for _ in range(2):  # the second open skips the key derivation, reading the cached reader
            with cache.open(path, password="a strong secret") as reader:
                self.assertEqual(reader.row_count, 3)
        self.assertEqual(len(cache), 1)

    def test_the_least_recently_used_reader_is_dropped(self):
        paths = [self.write(f"{n}.jzm", self.rows[:3]) for n in range(3)]
        cache = jazmin.ReaderCache(2)
        for path in paths:
            with cache.open(path):
                pass
        self.assertEqual(len(cache), 2)  # three opened, two kept

    def test_clear_leaves_the_cache_usable(self):
        path = self.write("f.jzm", self.rows[:3])
        cache = jazmin.ReaderCache()
        with cache.open(path):
            pass
        self.assertEqual(len(cache), 1)
        cache.clear()
        self.assertEqual(len(cache), 0)
        with cache.open(path) as reader:
            self.assertEqual(reader.row_count, 3)

    def test_close_refuses_later_opens(self):
        path = self.write("f.jzm", self.rows[:3])
        cache = jazmin.ReaderCache()
        cache.close()
        with self.assertRaises(Exception):
            cache.open(path)

    def test_a_wrong_password_is_refused_as_open_refuses_it(self):
        path = self.write("f.jzm", self.rows[:3], password="the secret", kdf_iterations=1000)
        cache = jazmin.ReaderCache()
        with self.assertRaises(Exception):
            cache.open(path, password="not the secret")

    def test_a_max_below_one_is_refused(self):
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.ReaderCache(0)


if __name__ == "__main__":
    unittest.main()
