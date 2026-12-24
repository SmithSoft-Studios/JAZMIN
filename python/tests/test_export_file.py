"""A CSV export to a file by name that fails part way (TASKS H-100).

Over a file that is there, the export is written beside it and takes its place when it is whole: an export that fails
part way (a damaged chunk in the file that is read) leaves the file that was there as it was, and where none was it
leaves none. Before, the part that was written stayed at the path, and a CSV that ends at the end of a record reads as
a whole file. Mirrors the tests of it in js/test/export-file.test.js.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import errno
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}]
KEPT = b"kept,text\r\n"
POSIX = os.name != "nt"
ROOT = POSIX and os.geteuid() == 0  # the system lets root write where others may not


class ExportFileTests(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-export-"))
        self.addCleanup(shutil.rmtree, self.folder, ignore_errors=True)
        self.good = self.folder / "good.jzm"
        jazmin.write(self.good, COLUMNS, [{"id": id, "name": f"name {id}"} for id in range(3000)])

    def damaged(self):
        """A file of 40 chunks of 1,000 rows with bytes damaged about 60% of the way in: rows are given, then an error."""
        path = self.folder / "damaged.jzm"
        rows = [{"id": id, "name": f"name {id}", "note": f"note {(id * 7919) % 1000}"} for id in range(40_000)]
        jazmin.write(path, [*COLUMNS, {"name": "note", "type": "string"}], rows, chunk_rows=1000)
        data = bytearray(path.read_bytes())
        at = len(data) * 6 // 10
        for i in range(64):
            data[at + i] ^= 0xFF
        path.write_bytes(data)
        given = 0
        with jazmin.open(path) as reader:
            with self.assertRaises(jazmin.JazminFormatError):
                for _ in reader:
                    given += 1
        self.assertTrue(5000 < given < 40_000, f"rows are given before the damage: {given}")
        return path

    def names(self):
        return sorted(os.listdir(self.folder))

    def test_an_export_that_fails_part_way_leaves_the_file_that_was_there(self):
        target = self.folder / "kept.csv"
        target.write_bytes(KEPT)
        with jazmin.open(self.damaged()) as reader:
            with self.assertRaises(jazmin.JazminFormatError):
                reader.to_csv(target, select=["id", "name"])
        self.assertEqual(target.read_bytes(), KEPT)
        self.assertEqual(self.names(), ["damaged.jzm", "good.jzm", "kept.csv"])

    def test_an_export_that_fails_part_way_leaves_no_file_where_none_was(self):
        target = self.folder / "none.csv"
        with jazmin.open(self.damaged()) as reader:
            with self.assertRaises(jazmin.JazminFormatError):
                reader.to_csv(target, select=["id", "name"])
            self.assertFalse(target.exists(), "the part that was written is removed")
            # A file that holds nothing is written in its place, and goes too.
            target.write_bytes(b"")
            with self.assertRaises(jazmin.JazminFormatError):
                reader.to_csv(target, select=["id", "name"])
            self.assertFalse(target.exists(), "over a file that held nothing")
        self.assertEqual(self.names(), ["damaged.jzm", "good.jzm"])

    def test_an_export_that_is_whole_takes_the_place_of_the_file_that_was_there(self):
        target = self.folder / "out.csv"
        with jazmin.open(self.good) as reader:
            text = reader.to_csv().encode()
            for was in (KEPT, b"x" * (len(text) + 100_000), b""):
                target.write_bytes(was)
                if POSIX:
                    os.chmod(target, 0o600)
                self.assertEqual(reader.to_csv(target), 3000)
                self.assertEqual(target.read_bytes(), text)
                if POSIX:
                    self.assertEqual(stat.S_IMODE(os.stat(target).st_mode), 0o600)
                self.assertEqual(self.names(), ["good.jzm", "out.csv"])
            os.remove(target)
            self.assertEqual(reader.to_csv(target), 3000)
            self.assertEqual(target.read_bytes(), text)

    def test_an_export_that_is_refused_leaves_a_file_that_holds_nothing(self):
        # Refused before it has text: no file is made and none is removed, also not one that holds nothing.
        target = self.folder / "empty.csv"
        target.write_bytes(b"")
        with jazmin.open(self.good) as reader:
            with self.assertRaises(jazmin.JazminValidationError):
                reader.to_csv(target, select=["nothing"])
        self.assertEqual(target.read_bytes(), b"")
        self.assertEqual(self.names(), ["empty.csv", "good.jzm"])

    @unittest.skipUnless(POSIX, "a symbolic link as Unix has them")
    def test_through_a_symbolic_link_the_file_the_link_names_is_replaced(self):
        real = self.folder / "real.csv"
        real.write_bytes(KEPT)
        link = self.folder / "link.csv"
        os.symlink(real, link)
        with jazmin.open(self.good) as reader:
            reader.to_csv(link)
            self.assertTrue(link.is_symlink(), "the link is a link still")
            self.assertEqual(real.read_bytes(), reader.to_csv().encode())
        self.assertEqual(self.names(), ["good.jzm", "link.csv", "real.csv"])

    @unittest.skipUnless(POSIX and not ROOT, "the system lets root write where others may not")
    def test_a_file_that_may_not_be_written_to_is_not_written_over(self):
        target = self.folder / "locked.csv"
        target.write_bytes(KEPT)
        os.chmod(target, 0o444)
        with jazmin.open(self.good) as reader:
            with self.assertRaises(PermissionError):
                reader.to_csv(target)
        self.assertEqual(target.read_bytes(), KEPT)
        self.assertEqual(self.names(), ["good.jzm", "locked.csv"])

    @unittest.skipUnless(POSIX and not ROOT, "the system lets root write where others may not")
    def test_in_a_folder_that_takes_no_new_file_an_export_is_written_in_its_place(self):
        closed = self.folder / "closed"
        closed.mkdir()
        target = closed / "out.csv"
        target.write_bytes(KEPT)
        damaged = self.damaged()
        closed.chmod(0o555)
        try:
            # No file can be made beside it: it is written in its place, as before.
            with jazmin.open(self.good) as reader:
                self.assertEqual(reader.to_csv(target), 3000)
                self.assertEqual(target.read_bytes(), reader.to_csv().encode())
            # What was written cannot be removed there either: the error is the export's.
            with jazmin.open(damaged) as reader:
                with self.assertRaises(jazmin.JazminFormatError):
                    reader.to_csv(target, select=["id", "name"])
            self.assertEqual(os.listdir(closed), ["out.csv"])
        finally:
            closed.chmod(0o755)  # so that the folder can be cleared

    @unittest.skipUnless(POSIX, "a limit on the size of a file as Unix has them")
    def test_an_export_whose_file_may_grow_no_further_leaves_no_part_of_it(self):
        # In another program, with a limit on the size of a file it writes, as a full disk would stop it. With 300 rows
        # the export fails at its last bytes, with 3,000 on the way.
        code = (
            "import resource, sys, jazmin\n"
            "resource.setrlimit(resource.RLIMIT_FSIZE, (1000, 1000))\n"
            "with jazmin.open(sys.argv[1]) as reader:\n"
            "    try:\n"
            "        reader.to_csv(sys.argv[2], limit=int(sys.argv[3]))\n"
            "        print('exported')\n"
            "    except OSError as error:\n"
            "        print('OSError:', error)\n"
        )
        target = self.folder / "out.csv"
        for rows in (300, 3000):
            for was in (None, KEPT):
                with self.subTest(rows=rows, was=was):
                    if was is None:
                        target.unlink(missing_ok=True)
                    else:
                        target.write_bytes(was)
                    run = subprocess.run([sys.executable, "-c", code, str(self.good), str(target), str(rows)], capture_output=True, text=True)
                    self.assertEqual(run.stdout.strip(), f"OSError: {os.strerror(errno.EFBIG)} (os error {errno.EFBIG})", run.stderr)
                    if was is None:
                        self.assertFalse(target.exists(), "no file where none was")
                    else:
                        self.assertEqual(target.read_bytes(), was)
                    self.assertEqual(self.names(), ["good.jzm"] if was is None else ["good.jzm", "out.csv"])

    @unittest.skipUnless(POSIX, "a pipe as Unix has them")
    def test_an_export_to_a_pipe_is_written_to_it_and_a_pipe_is_not_removed(self):
        pipe = self.folder / "pipe.csv"
        os.mkfifo(pipe)

        def read_into(file):  # another program reads the pipe to its end, into a file
            return subprocess.Popen(["sh", "-c", 'cat "$0" > "$1"', str(pipe), str(file)])

        whole = self.folder / "whole.csv"
        reading = read_into(whole)
        with jazmin.open(self.good) as reader:
            self.assertEqual(reader.to_csv(pipe), 3000)
            reading.wait()
            self.assertEqual(whole.read_bytes(), reader.to_csv().encode())
        part = self.folder / "part.csv"
        with jazmin.open(self.damaged()) as reader:
            reading = read_into(part)
            with self.assertRaises(jazmin.JazminFormatError):
                reader.to_csv(pipe, select=["id", "name"])
            reading.wait()
        self.assertTrue(stat.S_ISFIFO(os.stat(pipe).st_mode), "the pipe is there still")
        self.assertGreater(part.stat().st_size, 65536, "what was written before the export failed went to the pipe")

    @unittest.skipUnless(POSIX, "a device as Unix has them")
    def test_an_export_to_a_device_is_written_to_it(self):
        with jazmin.open(self.good) as reader:
            self.assertEqual(reader.to_csv("/dev/null"), 3000)
        self.assertTrue(stat.S_ISCHR(os.stat("/dev/null").st_mode))


if __name__ == "__main__":
    unittest.main()
