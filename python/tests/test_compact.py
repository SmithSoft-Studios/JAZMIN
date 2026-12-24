"""`jazmin.compact` (a file written again in full, with what it saved) and `progress` while a file is written.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import os
import tempfile
import unittest

import jazmin

COLUMNS = [{"name": "id", "type": "int", "nullable": False}, {"name": "name", "type": "string"}]


def rows(count, start=0):
    return [{"id": i, "name": f"person {i}"} for i in range(start, start + count)]


class Compact(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.path = os.path.join(self.folder.name, "people.jzm")

    def appended(self, **options):
        """A file of 2,000 rows with five appends behind it, each adding a row and deleting a hundred."""
        jazmin.write(self.path, COLUMNS, rows(2000), **options)
        opening = {name: options[name] for name in ("key", "password") if name in options}
        for step in range(5):
            jazmin.append(self.path, insert=rows(1, 2000 + step), delete={"id": {"lt": (step + 1) * 100}}, **opening)
        return opening

    def test_a_file_is_written_again_and_what_it_saved_is_said(self):
        self.appended()
        with jazmin.open(self.path) as reader:
            before = list(reader)
        size = os.path.getsize(self.path)
        done = jazmin.compact(self.path)
        self.assertEqual(done, {"row_count": 1505, "bytes_before": size, "bytes_after": os.path.getsize(self.path)})
        self.assertLess(done["bytes_after"], done["bytes_before"])
        with jazmin.open(self.path) as reader:
            self.assertEqual(list(reader), before)
            self.assertEqual(reader.row_count, 1505)
        self.assertEqual(os.listdir(self.folder.name), ["people.jzm"])
        # Again there is nothing to gain; and it takes what an update takes of how the file is written.
        again = jazmin.compact(self.path)
        self.assertEqual((again["row_count"], again["bytes_before"]), (1505, done["bytes_after"]))
        self.assertEqual(again["bytes_after"], again["bytes_before"])
        bigger = jazmin.compact(self.path, codec="none", indexes={"id": ["sorted"]})
        self.assertGreater(bigger["bytes_after"], bigger["bytes_before"])
        with jazmin.open(self.path) as reader:
            self.assertEqual([i["column"] for i in reader.indexes], ["id"])
            self.assertEqual(list(reader), before)

    def test_a_file_with_a_key_or_a_password_needs_it_and_is_left_when_refused(self):
        for options in ({"key": jazmin.generate_key()}, {"password": "correct horse", "kdf_iterations": 1000}):
            with self.subTest(options=list(options)):
                opening = self.appended(**options)
                size = os.path.getsize(self.path)
                for wrong in ({}, {"key": jazmin.generate_key()}):
                    with self.assertRaises(jazmin.JazminKeyError):
                        jazmin.compact(self.path, **wrong)
                    self.assertEqual(os.path.getsize(self.path), size)
                done = jazmin.compact(self.path, **opening)
                self.assertEqual((done["row_count"], done["bytes_before"]), (1505, size))
                self.assertLess(done["bytes_after"], size)
                with jazmin.open(self.path, **opening) as reader:
                    self.assertEqual(reader.row_count, 1505)
                with self.assertRaises(jazmin.JazminKeyError):
                    jazmin.open(self.path)

    def test_progress_is_said_and_stops_it(self):
        self.appended()
        size = os.path.getsize(self.path)
        seen = []
        jazmin.compact(self.path, chunk_rows=500, progress=seen.append)
        self.assertEqual(seen, [{"stage": "write", "done": done, "total": 1505} for done in (500, 1000, 1500, 1505)])

        self.appended()

        def stop(at):
            raise KeyboardInterrupt("enough")

        with self.assertRaises(KeyboardInterrupt):
            jazmin.compact(self.path, progress=stop)
        self.assertEqual(os.path.getsize(self.path), size)
        self.assertEqual(os.listdir(self.folder.name), ["people.jzm"])

    def test_an_update_does_not_give_sizes(self):
        self.appended()
        self.assertEqual(jazmin.update(self.path), {"row_count": 1505, "inserted": 0, "updated": 0, "deleted": 0})


class WriteProgress(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.path = os.path.join(self.folder.name, "people.jzm")

    def test_write_says_each_chunk_and_each_index(self):
        seen = []
        written = jazmin.write(self.path, COLUMNS, rows(250), chunk_rows=100, indexes=[("id", "sorted"), ("name", "trigram")], progress=seen.append)
        self.assertEqual(written, 250)
        self.assertEqual(seen, [
            {"stage": "write", "done": 100, "total": None}, {"stage": "write", "done": 200, "total": None}, {"stage": "write", "done": 250, "total": None},
            {"stage": "indexes", "done": 1, "total": 2}, {"stage": "indexes", "done": 2, "total": 2},
        ])
        with jazmin.open(self.path) as reader:
            self.assertEqual(reader.row_count, 250)

    def test_a_writer_says_it_as_rows_come(self):
        seen = []
        with jazmin.Writer(self.path, COLUMNS, chunk_rows=100, progress=seen.append) as writer:
            for n, row in enumerate(rows(250)):
                writer.write_row(row)
                self.assertEqual(len(seen), (n + 1) // 100)
            self.assertEqual(writer.write_rows(rows(50, 250)), 50)
            self.assertEqual([at["done"] for at in seen], [100, 200, 300])
        self.assertEqual([(at["stage"], at["done"]) for at in seen], [("write", 100), ("write", 200), ("write", 300)])

    def test_several_tables_count_on(self):
        seen = []
        tables = [{"name": "a", "columns": COLUMNS}, {"name": "b", "columns": COLUMNS}]
        jazmin.write(self.path, None, {"a": rows(150), "b": rows(120)}, tables=tables, chunk_rows=100, progress=seen.append)
        self.assertEqual([at["done"] for at in seen if at["stage"] == "write"], [100, 150, 250, 270])

    def test_what_progress_raises_stops_the_writing_and_no_file_is_left(self):
        class Enough(Exception):
            pass

        def stop(at):
            if at["done"] >= 200:
                raise Enough("at 200")

        with self.assertRaises(Enough):
            jazmin.write(self.path, COLUMNS, rows(1000), chunk_rows=100, progress=stop)
        self.assertEqual(os.listdir(self.folder.name), [])
        with self.assertRaises(Enough):
            with jazmin.Writer(self.path, COLUMNS, chunk_rows=100, progress=stop) as writer:
                writer.write_rows(rows(1000))
        self.assertEqual(os.listdir(self.folder.name), [])
        # Raised while the last rows are written, as the file is finished.
        with self.assertRaises(Enough):
            jazmin.write(self.path, COLUMNS, rows(250), chunk_rows=300, progress=stop)
        self.assertEqual(os.listdir(self.folder.name), [])
        with self.assertRaises(Enough):
            with jazmin.Writer(self.path, COLUMNS, chunk_rows=300, progress=stop) as writer:
                writer.write_rows(rows(250))
                writer.finish()
        self.assertEqual(os.listdir(self.folder.name), [])
        # Raised while a table's last rows are written, as the next table starts.
        tables = [{"name": "a", "columns": COLUMNS}, {"name": "b", "columns": COLUMNS}]
        with self.assertRaises(Enough):
            with jazmin.Writer(self.path, tables=tables, chunk_rows=300, progress=stop) as writer:
                writer.write_rows(rows(250))
                writer.start_table("b")
        self.assertEqual(os.listdir(self.folder.name), [])
        # From CSV too: the keyword is the writer's.
        csv = "id,name\n" + "".join(f"{i},n{i}\n" for i in range(1000))
        with self.assertRaises(Enough):
            jazmin.from_csv(csv, self.path, chunk_rows=100, progress=stop)
        self.assertEqual(os.listdir(self.folder.name), [])
        seen = []
        self.assertEqual(jazmin.from_csv(csv, self.path, chunk_rows=400, progress=seen.append), 1000)
        self.assertEqual([at["done"] for at in seen], [400, 800, 1000])

    def test_a_whole_table_given_at_once_says_it_too(self):
        try:
            import pyarrow
        except ImportError:
            self.skipTest("pyarrow is not installed")
        table = pyarrow.table({"id": list(range(1000)), "name": [f"n{i}" for i in range(1000)]})
        seen = []
        self.assertEqual(jazmin.write(self.path, None, table, chunk_rows=400, progress=seen.append), 1000)
        self.assertEqual([at["done"] for at in seen], [400, 800, 1000])

        def stop(at):
            raise OverflowError("enough")

        # A write that is stopped leaves the file that was there as it was (TASKS H-101), and none where none was.
        with open(self.path, "rb") as file:
            was = file.read()
        with self.assertRaises(OverflowError):
            jazmin.write(self.path, None, table, chunk_rows=400, progress=stop)
        with open(self.path, "rb") as file:
            self.assertEqual(file.read(), was)
        os.remove(self.path)
        with self.assertRaises(OverflowError):
            jazmin.write(self.path, None, table, chunk_rows=400, progress=stop)
        self.assertFalse(os.path.exists(self.path))

    def test_progress_must_be_a_function_and_is_asked_before_a_file_is_made(self):
        for call in (lambda: jazmin.write(self.path, COLUMNS, rows(5), progress="yes"), lambda: jazmin.Writer(self.path, COLUMNS, progress=5)):
            with self.assertRaises(TypeError) as refused:
                call()
            self.assertEqual(str(refused.exception), "progress is a function that takes a dict: stage, done and total")
            self.assertEqual(os.listdir(self.folder.name), [])
        self.assertEqual(jazmin.write(self.path, COLUMNS, rows(5), progress=None), 5)


if __name__ == "__main__":
    unittest.main()
