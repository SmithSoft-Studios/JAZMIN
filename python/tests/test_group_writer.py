"""The group writer (spec 11.2): many callers' changes merged into few appends, as the JavaScript `openWriter` and
the .NET `OpenWriter` write them. Each batch is a normal append — a merged batch is byte-for-byte a single `append()`
of those calls — so the group writer is an API layer, not a new kind of file.

    python -m pytest tests/test_group_writer.py -q        (in python/, with the package installed)
"""

import shutil
import tempfile
import threading
import time
import unittest
from datetime import datetime, timezone
from pathlib import Path

import jazmin

NOW = datetime(2026, 10, 1, tzinfo=timezone.utc)

COLUMNS = [
    {"name": "id", "type": "int", "nullable": False},
    {"name": "v", "type": "string"},
]
BASE_ROWS = [{"id": 1, "v": "a"}, {"id": 2, "v": "b"}, {"id": 3, "v": "c"}]


class Base(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-gw-"))
        self.addCleanup(shutil.rmtree, self.folder, True)

    def base(self, name, rows=None, columns=None, **options):
        path = self.folder / name
        rows = rows if rows is not None else [dict(row) for row in BASE_ROWS]
        jazmin.write(path, columns if columns is not None else COLUMNS, rows, **options)
        return path

    def rows_of(self, path, **options):
        with jazmin.open(path, **options) as reader:
            reader.verify()
            return [(row["id"], row["v"]) for row in reader]

    def sequential(self, path, calls, **options):
        """The same calls, one append() each: what the writer's merged result must match, row for row."""
        for kind, arg in calls:
            jazmin.append(path, now=NOW, **{**options, kind: arg})


class Merging(Base):
    def test_many_concurrent_callers_make_fewer_appends_than_calls(self):
        path = self.base("concurrent.jzm")
        writer = jazmin.open_writer(path, max_delay=0.02)
        count = 60
        start = threading.Barrier(count)
        futures = [None] * count

        def caller(i):
            start.wait()
            futures[i] = writer.insert([{"id": 100 + i, "v": f"r{i}"}])

        threads = [threading.Thread(target=caller, args=(i,)) for i in range(count)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        results = [f.result(timeout=30) for f in futures]
        writer.close()

        # Each call resolves to the append that wrote it; calls in a batch share one result object.
        appends = {id(r): r for r in results}
        self.assertLess(len(appends), count, "the writer merged calls into fewer appends than there were calls")
        self.assertGreaterEqual(len(appends), 1)
        # append_count is the file's running total; the last batch's is how many appends in all.
        self.assertEqual(max(r["append_count"] for r in results), len(appends))
        self.assertEqual(sum(r["inserted"] for r in appends.values()), count, "every row written once, across the batches")

        rows = self.rows_of(path)
        self.assertEqual(len(rows), len(BASE_ROWS) + count)
        self.assertEqual(sorted(id for id, _ in rows), [1, 2, 3] + list(range(100, 100 + count)))

    def test_no_lost_or_duplicated_calls_under_load(self):
        path = self.base("load.jzm")
        writer = jazmin.open_writer(path)  # max_delay 0: a batch starts as soon as a call arrives
        count = 200
        start = threading.Barrier(count)
        futures = [None] * count

        def caller(i):
            start.wait()
            futures[i] = writer.insert([{"id": 1000 + i, "v": f"r{i}"}])

        threads = [threading.Thread(target=caller, args=(i,)) for i in range(count)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        for f in futures:
            f.result(timeout=60)
        writer.close()
        ids = sorted(id for id, _ in self.rows_of(path))
        self.assertEqual(ids, [1, 2, 3] + list(range(1000, 1000 + count)), "no row lost, none written twice")


class ByteEquality(Base):
    def test_a_merged_batch_is_byte_for_byte_one_append(self):
        a = self.base("a.jzm")
        b = self.folder / "b.jzm"
        shutil.copyfile(a, b)  # a fresh file id each write: copy, then append to each
        jazmin.append(a, insert=[{"id": 10, "v": "x"}, {"id": 11, "v": "y"}, {"id": 12, "v": "z"}], delete={"id": 2}, now=NOW)

        # max_delay holds the calls so they all join one batch; flush writes that batch and waits for it.
        writer = jazmin.open_writer(b, max_delay=5.0, now=NOW)
        f1 = writer.insert([{"id": 10, "v": "x"}])
        f2 = writer.delete({"id": 2})
        f3 = writer.insert([{"id": 11, "v": "y"}, {"id": 12, "v": "z"}])
        writer.flush()
        result = f1.result(timeout=30)
        self.assertEqual(result["append_count"], 1, "one batch, one append")
        self.assertIs(f2.result(timeout=30), result, "the calls in the batch share its result")
        self.assertIs(f3.result(timeout=30), result)
        writer.close()
        self.assertEqual(Path(a).read_bytes(), Path(b).read_bytes(), "a merged batch is byte-for-byte one append")


class Clashes(Base):
    def test_calls_that_clash_land_in_separate_appends(self):
        calls = [
            ("insert", [{"id": 10, "v": "x"}]),
            ("delete", {"id": 10}),           # sees the row above: a new append
            ("insert", [{"id": 11, "v": "y"}]),
            ("upsert", [{"id": 11, "v": "Y"}]),  # sees the row above: another
            ("insert", [{"id": 12, "v": "z"}]),
        ]
        expected = self.base("seq.jzm")
        self.sequential(expected, calls, key_columns=["id"])

        path = self.base("split.jzm")
        writer = jazmin.open_writer(path, max_delay=5.0, key_columns=["id"], now=NOW)
        futures = [getattr(writer, kind)(arg) for kind, arg in calls]
        writer.flush()
        results = [f.result(timeout=30) for f in futures]
        writer.close()

        self.assertEqual(self.rows_of(path), self.rows_of(expected), "the file is as the calls run in turn leave it")
        self.assertEqual([r["append_count"] for r in results], [1, 2, 2, 3, 3], "the batch split at each clash")


class ValidationIsolation(Base):
    def test_a_bad_call_fails_alone_and_the_good_ones_commit(self):
        path = self.base("errors.jzm")
        writer = jazmin.open_writer(path, max_delay=5.0)
        count = 20
        bad = {7, 13}
        futures = [writer.insert([{"id": 100 + i, "v": (i if i in bad else f"r{i}")}]) for i in range(count)]
        writer.flush()
        statuses = []
        for i, f in enumerate(futures):
            try:
                f.result(timeout=30)
                statuses.append("ok")
            except jazmin.JazminValidationError:
                statuses.append("error")
        writer.close()

        self.assertEqual(statuses, ["error" if i in bad else "ok" for i in range(count)])
        ids = sorted(id for id, _ in self.rows_of(path))
        self.assertEqual(ids, [1, 2, 3] + [100 + i for i in range(count) if i not in bad], "only the bad rows left out")

    def test_a_single_bad_call_rejects_that_call(self):
        path = self.base("single.jzm")
        writer = jazmin.open_writer(path, max_delay=5.0)
        future = writer.insert([{"id": 10, "v": 42}])  # not a string
        writer.flush()
        with self.assertRaises(jazmin.JazminValidationError):
            future.result(timeout=30)
        writer.close()
        self.assertEqual(self.rows_of(path), [(1, "a"), (2, "b"), (3, "c")], "nothing written")

    def test_an_error_that_is_not_about_the_calls_fails_the_whole_batch(self):
        path = self.base("locked.jzm")
        (self.folder / "locked.jzm.lock").write_text("", encoding="utf-8")  # another writer holds the lock
        writer = jazmin.open_writer(path, max_delay=5.0)
        f1 = writer.insert([{"id": 10, "v": "x"}])
        f2 = writer.insert([{"id": 11, "v": "y"}])
        writer.flush()
        for f in (f1, f2):
            # Not a JazminValidationError, so the whole batch fails rather than being retried in halves.
            with self.assertRaises(OSError):
                f.result(timeout=30)
        (self.folder / "locked.jzm.lock").unlink()
        writer.close()


class Batching(Base):
    def test_max_rows_bounds_a_batch_and_later_calls_make_the_next(self):
        path = self.base("batches.jzm")
        writer = jazmin.open_writer(path, max_delay=5.0, max_rows=10)
        first = [writer.insert([{"id": 100 + i, "v": "x"}]) for i in range(25)]
        began = time.monotonic()
        writer.flush()  # a backlog of three batches: flush writes them all now, without the 5 s wait between each
        self.assertLess(time.monotonic() - began, 5.0, "flush drained the backlog without pausing between batches")
        appends = {f.result(timeout=30)["append_count"] for f in first}
        self.assertEqual(sorted(appends), [1, 2, 3], "25 rows at 10 a batch: three appends")

        late = writer.insert([{"id": 200, "v": "late"}])  # made after the flush: its own batch
        writer.close()
        self.assertEqual(late.result(timeout=30)["append_count"], 4)
        self.assertEqual(len(self.rows_of(path)), len(BASE_ROWS) + 26)

    def test_max_delay_waits_for_more_calls_before_writing(self):
        path = self.base("delay.jzm")
        writer = jazmin.open_writer(path, max_delay=0.5)
        a = writer.insert([{"id": 10, "v": "x"}])
        b = writer.insert([{"id": 11, "v": "y"}])
        self.assertEqual(a.result(timeout=30)["append_count"], 1, "both calls waited into one batch")
        self.assertIs(b.result(timeout=30), a.result(timeout=30))
        writer.close()


class CloseAndFlush(Base):
    def test_flush_waits_and_close_refuses_further_calls(self):
        path = self.base("close.jzm")
        writer = jazmin.open_writer(path)
        writer.insert([{"id": 10, "v": "x"}]).result(timeout=30)
        writer.flush()  # nothing waiting: returns at once
        writer.close()
        with self.assertRaisesRegex(jazmin.JazminValidationError, "closed"):
            writer.insert([{"id": 11, "v": "y"}]).result(timeout=30)
        self.assertEqual(len(self.rows_of(path)), len(BASE_ROWS) + 1)

    def test_a_with_block_closes_the_writer(self):
        path = self.base("ctx.jzm")
        with jazmin.open_writer(path) as writer:
            future = writer.insert([{"id": 10, "v": "x"}])
        self.assertEqual(future.result(timeout=30)["inserted"], 1, "the block's end flushed and closed")
        with self.assertRaisesRegex(jazmin.JazminValidationError, "closed"):
            writer.insert([{"id": 11, "v": "y"}]).result(timeout=30)
        self.assertEqual(self.rows_of(path), [(1, "a"), (2, "b"), (3, "c"), (10, "x")])


class Options(Base):
    def test_open_writer_refuses_whole_file_options_and_bad_limits(self):
        path = self.base("refuse.jzm")
        for name in ("insert", "upsert", "delete", "metadata", "grants", "add_files", "remove_files", "columns"):
            with self.assertRaises(jazmin.JazminValidationError) as raised:
                jazmin.open_writer(path, **{name: []})
            self.assertIn(name, str(raised.exception))
        for bad in (0, -1):
            with self.assertRaisesRegex(jazmin.JazminValidationError, "max_rows"):
                jazmin.open_writer(path, max_rows=bad)
        for bad in (-1, float("nan"), float("inf")):
            with self.assertRaisesRegex(jazmin.JazminValidationError, "max_delay"):
                jazmin.open_writer(path, max_delay=bad)

    def test_insert_and_upsert_arguments_are_checked_when_the_call_is_made(self):
        path = self.base("args.jzm")
        writer = jazmin.open_writer(path)
        with self.assertRaises(jazmin.JazminValidationError):
            writer.upsert([{"id": 1, "v": "x"}]).result(timeout=30)  # no key_columns given
        with self.assertRaises(TypeError):
            writer.insert({"id": 1, "v": "x"}).result(timeout=30)  # a single row, not a list
        with self.assertRaises(TypeError):
            writer.delete([{"id": 1}]).result(timeout=30)  # a list, not a filter
        writer.close()


class Encrypted(Base):
    def test_the_group_writer_on_an_encrypted_file_with_the_key(self):
        owner = jazmin.generate_key()
        path = self.base("key.jzm", key=owner)
        writer = jazmin.open_writer(path, max_delay=5.0, key=owner, key_columns=["id"])
        f1 = writer.upsert([{"id": 1, "v": "a2"}])
        f2 = writer.insert([{"id": 10, "v": "a"}])
        writer.flush()
        self.assertEqual(f1.result(timeout=30)["append_count"], 1)
        self.assertIs(f2.result(timeout=30), f1.result(timeout=30))
        writer.close()
        with jazmin.open(path, key=owner) as reader:
            self.assertEqual([(row["id"], row["v"]) for row in reader], [(2, "b"), (3, "c"), (1, "a2"), (10, "a")])


if __name__ == "__main__":
    unittest.main()
