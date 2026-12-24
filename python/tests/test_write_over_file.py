"""A new file written to a path where a file is (TASKS H-101).

The new one is written beside the file that is there and takes its place when it is whole (spec 11): a write that is
refused at a row, or whose rows end in an error, leaves the file that was there as it was. Before, the file was emptied
when the first bytes were written, and removed when the write failed: one bad row lost the last good file. Mirrors
js/test/write-over-file.test.js.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import gc
import os
import shutil
import stat
import tempfile
import unittest
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}]
WAS = [{"id": 1, "name": "Ann"}, {"id": 2, "name": "Bob"}]
POSIX = os.name != "nt"
ROOT = POSIX and os.geteuid() == 0  # the system lets root write where others may not


class SourceFailed(Exception):
    pass


def rows_that_end_in_an_error():
    yield {"id": 7, "name": "Gus"}
    raise SourceFailed("the source of the rows failed")


def many_rows_then_a_bad_one():
    """Many rows, so that chunks are written to the file before the bad one is met."""
    for id in range(20000):
        yield {"id": id, "name": f"name {id}"}
    yield {"id": "twenty thousand", "name": "bad"}


def read(path):
    with jazmin.open(path) as reader:
        return list(reader)


class WriteOverFileTests(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-write-over-"))
        self.addCleanup(shutil.rmtree, self.folder, True)
        self.path = self.folder / "people.jzm"
        jazmin.write(self.path, COLUMNS, WAS)
        self.was = self.path.read_bytes()

    def names(self, folder=None):
        return sorted(os.listdir(folder or self.folder))

    def as_it_was(self, *others):
        self.assertEqual(self.path.read_bytes(), self.was, "the file that was there, byte for byte")
        self.assertEqual(self.names(), sorted([*others, "people.jzm"]), "and nothing is left beside it")
        self.assertEqual(read(self.path), WAS)

    def test_a_write_that_fails_leaves_the_file_that_was_there(self):
        def given_up():
            writer = jazmin.Writer(self.path, COLUMNS)
            writer.write_row({"id": 9, "name": "Ivy"})
            writer.abort()
            raise SourceFailed("given up")

        def a_block_that_fails():
            with jazmin.Writer(self.path, COLUMNS) as writer:
                writer.write_row({"id": 9, "name": "Ivy"})
                raise SourceFailed("the block failed")

        def a_writer_that_is_let_go():
            writer = jazmin.Writer(self.path, COLUMNS, chunk_rows=1000)
            writer.write_rows({"id": id, "name": "x"} for id in range(5000))
            del writer
            gc.collect()
            raise SourceFailed("never finished")

        tables = [{"name": "a", "columns": COLUMNS}, {"name": "b", "columns": COLUMNS}]
        for what, failing, error in [
            ("text in an int column", lambda: jazmin.write(self.path, COLUMNS, [{"id": 3, "name": "Cy"}, {"id": "four", "name": "Di"}]), jazmin.JazminValidationError),
            ("a bad row after many chunks", lambda: jazmin.write(self.path, COLUMNS, many_rows_then_a_bad_one(), chunk_rows=1000), jazmin.JazminValidationError),
            ("rows that end in an error", lambda: jazmin.write(self.path, COLUMNS, rows_that_end_in_an_error()), SourceFailed),
            (
                "a bad row in the second table",
                lambda: jazmin.write(self.path, rows={"a": [{"id": 1, "name": "x"}], "b": [{"id": "two", "name": "y"}]}, tables=tables),
                jazmin.JazminValidationError,
            ),
            ("CSV with a value that is not of its column", lambda: jazmin.from_csv("id,name\r\n5,Eve\r\nsix,Fay\r\n", self.path, columns=COLUMNS), jazmin.JazminValidationError),
            ("a writer that is given up", given_up, SourceFailed),
            ("a block that fails", a_block_that_fails, SourceFailed),
            ("a writer that is let go and never finished", a_writer_that_is_let_go, SourceFailed),
            ("a writer that is refused", lambda: jazmin.Writer(self.path, COLUMNS, password=""), jazmin.JazminValidationError),
        ]:
            with self.subTest(what):
                with self.assertRaises(error):
                    failing()
                self.as_it_was()

    def test_an_import_of_a_file_that_is_refused_at_a_row_leaves_the_file_that_was_there(self):
        source = self.folder / "in.csv"
        source.write_bytes(b"id,name\r\n5,Eve\r\nsix,Fay\r\n")
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.import_csv_file(source, self.path, columns=COLUMNS)
        self.as_it_was("in.csv")

    def test_a_write_that_is_whole_takes_the_place_of_the_file_that_was_there(self):
        jazmin.write(self.path, COLUMNS, [{"id": 3, "name": "Cy"}])
        self.assertEqual(read(self.path), [{"id": 3, "name": "Cy"}])
        self.assertLess(self.path.stat().st_size, len(self.was), "nothing of the longer file that was there is left")
        jazmin.from_csv("id,name\r\n5,Eve\r\n", self.path, columns=COLUMNS)
        self.assertEqual(read(self.path), [{"id": 5, "name": "Eve"}])
        writer = jazmin.Writer(self.path, COLUMNS)
        writer.write_row({"id": 6, "name": "Fay"})
        self.assertEqual(read(self.path), [{"id": 5, "name": "Eve"}], "until the writer is finished, the file that was there is read")
        writer.finish()
        self.assertEqual(read(self.path), [{"id": 6, "name": "Fay"}])
        with jazmin.Writer(self.path, COLUMNS) as writer:
            writer.write_row({"id": 7, "name": "Gus"})
        self.assertEqual(read(self.path), [{"id": 7, "name": "Gus"}])
        jazmin.append(self.path, insert=[{"id": 8, "name": "Hal"}])
        self.assertEqual(read(self.path), [{"id": 7, "name": "Gus"}, {"id": 8, "name": "Hal"}], "and it is appended to as any file is")
        self.assertEqual(self.names(), ["people.jzm"])

    def test_a_file_can_be_written_again_from_its_own_rows(self):
        with jazmin.open(self.path) as reader:
            jazmin.write(self.path, COLUMNS, ({"id": row["id"] * 10, "name": row["name"].upper()} for row in reader))
            self.assertEqual(read(self.path), [{"id": 10, "name": "ANN"}, {"id": 20, "name": "BOB"}])
            self.assertEqual(list(reader), WAS, "a reader that had it open reads the file it opened")
        self.assertEqual(self.names(), ["people.jzm"])

    def test_where_no_file_was_a_write_that_fails_leaves_none(self):
        new = self.folder / "new.jzm"
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.write(new, COLUMNS, [{"id": "one", "name": "x"}])
        with self.assertRaises(SourceFailed):
            jazmin.write(new, COLUMNS, rows_that_end_in_an_error())
        self.assertEqual(self.names(), ["people.jzm"])
        # A file that holds nothing is written in its place: one the writer is refused for stays, one it fails in goes.
        new.write_bytes(b"")
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.Writer(new, COLUMNS, password="")
        self.assertEqual(new.read_bytes(), b"")
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.write(new, COLUMNS, [{"id": "one", "name": "x"}])
        self.assertEqual(self.names(), ["people.jzm"])
        new.write_bytes(b"")
        jazmin.write(new, COLUMNS, WAS)
        self.assertEqual(read(new), WAS)
        self.assertEqual(self.names(), ["new.jzm", "people.jzm"])

    def test_a_folder_at_the_path_is_the_systems_error_and_the_folder_stays(self):
        at = self.folder / "folder.jzm"
        at.mkdir()
        (at / "kept.txt").write_text("kept")
        with self.assertRaises(OSError):
            jazmin.write(at, COLUMNS, WAS)
        self.assertEqual(self.names(at), ["kept.txt"])
        self.assertEqual(self.names(), ["folder.jzm", "people.jzm"])

    @unittest.skipUnless(POSIX, "a pipe with a name is Unix's")
    def test_what_is_at_the_path_and_is_no_file_is_not_removed(self):
        # Before, a write that failed removed what was at its path, whatever it was: a pipe, or (as root) a device.
        pipe = self.folder / "pipe.jzm"
        os.mkfifo(pipe)
        reading = os.open(pipe, os.O_RDONLY | os.O_NONBLOCK)  # so that opening it to write does not wait
        self.addCleanup(os.close, reading)
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.write(pipe, COLUMNS, [{"id": "one", "name": "x"}])
        self.assertTrue(stat.S_ISFIFO(pipe.stat().st_mode), "the pipe is there still")
        self.assertEqual(self.names(), ["people.jzm", "pipe.jzm"])

    @unittest.skipUnless(POSIX, "permissions of this kind are Unix's")
    def test_the_new_file_has_the_permissions_of_the_file_that_was_there(self):
        self.path.chmod(0o600)
        seen = []

        def looking():
            for id in range(5000):
                yield {"id": id, "name": f"name {id}"}
            seen.extend(stat.S_IMODE((self.folder / name).stat().st_mode) for name in self.names() if name != "people.jzm")

        jazmin.write(self.path, COLUMNS, looking(), chunk_rows=1000)
        self.assertEqual(seen, [0o600], "one file beside it while it is written, for its owner alone")
        self.assertEqual(stat.S_IMODE(self.path.stat().st_mode), 0o600)
        self.assertEqual(len(read(self.path)), 5000)
        # A file that others may read is written so again.
        self.path.chmod(0o644)
        jazmin.write(self.path, COLUMNS, WAS)
        self.assertEqual(stat.S_IMODE(self.path.stat().st_mode), 0o644)

    def test_through_a_symbolic_link_the_file_the_link_names_is_replaced(self):
        inner = self.folder / "inner"
        inner.mkdir()
        link = inner / "link.jzm"
        try:
            link.symlink_to(self.path)
        except OSError:
            self.skipTest("this account may not make a symbolic link")
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.write(link, COLUMNS, [{"id": "one", "name": "x"}])
        self.assertEqual(self.path.read_bytes(), self.was)
        jazmin.write(link, COLUMNS, [{"id": 3, "name": "Cy"}])
        self.assertTrue(link.is_symlink(), "the link is a link still")
        self.assertEqual(read(self.path), [{"id": 3, "name": "Cy"}], "and the file it names is the new one")
        self.assertEqual(self.names(inner), ["link.jzm"])
        self.assertEqual(self.names(), ["inner", "people.jzm"])

    @unittest.skipIf(ROOT, "the system lets root write where others may not")
    def test_a_file_that_may_not_be_written_to_is_not_written_over(self):
        self.path.chmod(0o444)
        try:
            with self.assertRaises(OSError):
                jazmin.write(self.path, COLUMNS, [{"id": 3, "name": "Cy"}])
            self.as_it_was()
        finally:
            self.path.chmod(0o644)  # so that the folder can be cleared

    @unittest.skipIf(ROOT or not POSIX, "a folder that takes no new file: Unix, and not root")
    def test_in_a_folder_that_takes_no_new_file_the_file_is_written_in_its_place(self):
        self.folder.chmod(0o555)
        try:
            jazmin.write(self.path, COLUMNS, [{"id": 3, "name": "Cy"}])
            self.assertEqual(read(self.path), [{"id": 3, "name": "Cy"}])
            self.assertEqual(self.names(), ["people.jzm"])
        finally:
            self.folder.chmod(0o755)  # so that the folder can be cleared


if __name__ == "__main__":
    unittest.main()
