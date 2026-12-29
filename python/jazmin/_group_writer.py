"""The group writer (spec 11.2): many callers' changes merged into few appends (group commit).

Each `append()` flushes to disk twice, whatever its size, so one append for many calls costs about what one call
does. `open_writer()` hands back an `AppendWriter`: `insert`, `upsert` and `delete` each return a
`concurrent.futures.Future` that resolves to the result of the append that wrote the call (the same result for the
other calls in that batch). A background thread drains a queue and writes batches under the file lock (one lock per
batch, released between), through the core's split-mode batched engine — the same the transaction layer uses, so a
merged batch is byte-for-byte a single `append()` of those calls. This is an API layer over `begin_append`, not a new
kind of file, and it matches the JavaScript `openWriter` and the .NET `OpenWriter`.
"""

import math
import threading
import time
from collections import deque
from concurrent.futures import Future

from ._core import JazminValidationError, begin_append

# The row-changing calls: given through the writer's methods, never as an option.
_ROWS = ("insert", "upsert", "delete")
# Options that change the file as a whole: every batch would write them again, so the writer refuses them — use
# append() or begin_append() for those. (The reference libraries call this set PER_FILE.)
_WHOLE_FILE = (*_ROWS, "metadata", "grants", "add_files", "remove_files", "columns")


def _failed(error):
    """A Future already carrying `error`: an insert/upsert/delete that is refused before it is queued."""
    future = Future()
    future.set_exception(error)
    return future


class _Item:
    """One queued call: its kind, the argument as given, its row count (for maxRows), and the caller's Future."""

    __slots__ = ("kind", "arg", "rows", "future")

    def __init__(self, kind, arg, rows):
        self.kind = kind
        self.arg = arg
        self.rows = rows
        self.future = Future()


class AppendWriter:
    """Many callers' changes merged into few appends, safe for concurrent callers. Each call returns a Future that
    resolves to the result of the append that wrote it (shared by the other calls in that batch), or fails with its
    own error: a failed batch is retried in halves so a bad row or filter fails only its own call. One background
    thread writes: a batch starts as soon as a call arrives when `max_delay` is 0, or once `max_rows` rows are
    waiting, else after `max_delay` seconds; a batch takes queued calls up to `max_rows` rows (always at least one).
    Calls made while a batch is being written make the next batch. `flush()` writes what is waiting and waits for it;
    `close()` flushes and then refuses further calls. It is a context manager: leaving the block closes it.
    """

    def __init__(self, path, max_delay, max_rows, options):
        self._path = path
        self._options = options
        self._max_delay = max_delay
        self._max_rows = max_rows
        self._cond = threading.Condition()
        self._queue = deque()
        self._queued_rows = 0
        self._flush = False  # a flush asked: write what is waiting now, without waiting out max_delay
        self._closed = False
        self._worker = None
        self._last = Future()  # the most recently queued call's Future; flush() waits on it
        self._last.set_result(None)

    def insert(self, rows):
        """Queues an insert of `rows` (a list of dicts by the columns' names, or tuples). Returns a Future."""
        return self._call("insert", rows)

    def upsert(self, rows):
        """Queues an upsert of `rows` by the `key_columns` given to `open_writer`. Returns a Future."""
        return self._call("upsert", rows)

    def delete(self, filter):
        """Queues a delete of the rows a filter (a dict) matches (spec 9). Returns a Future."""
        return self._call("delete", filter)

    def flush(self):
        """Writes what is waiting now, without waiting out max_delay, and blocks until it is written (or has
        failed). Each call's own error still goes to its caller's Future, not here."""
        with self._cond:
            last = self._last
            if self._queue:
                self._flush = True
                self._cond.notify_all()
        try:
            last.result()
        except BaseException:
            pass  # each call's error is on its own Future

    def close(self):
        """Writes what is waiting, then refuses further calls. Blocks until the background thread has finished."""
        with self._cond:
            self._closed = True
            self._cond.notify_all()
            worker = self._worker
        if worker is not None:
            worker.join()

    def __enter__(self):
        return self

    def __exit__(self, _exc_type, _exc, _traceback):
        self.close()
        return False

    def _call(self, kind, arg):
        try:
            arg, rows = self._prepare(kind, arg)
        except BaseException as error:
            return _failed(error)
        item = _Item(kind, arg, rows)
        with self._cond:
            if self._closed:
                return _failed(JazminValidationError("This writer is closed"))
            self._queue.append(item)
            self._queued_rows += rows
            self._last = item.future
            if self._worker is None:
                self._worker = threading.Thread(target=self._run, name="jazmin-group-writer", daemon=True)
                self._worker.start()
            self._cond.notify_all()
        return item.future

    def _prepare(self, kind, arg):
        """Checks the argument's shape, as begin_append's calls do, and returns it with its row count. The values
        themselves are checked against the file's columns when the batch is written."""
        if kind == "delete":
            if not isinstance(arg, dict):
                raise TypeError("delete is a filter: a dict, for example {'id': 1}")
            return arg, 0
        if isinstance(arg, (dict, str, bytes)):
            raise TypeError(f"{kind} is a list of rows: dicts by the columns' names, or tuples")
        if kind == "upsert" and not self._options.get("key_columns"):
            raise JazminValidationError("upsert needs key_columns, for example open_writer(path, key_columns=['id'])")
        rows = list(arg)
        return rows, len(rows)

    def _run(self):
        """The background thread: waits for calls (and, with max_delay, a moment for more), then drains everything
        waiting in batches of up to max_rows rows, over and over, until the writer is closed and the queue is empty.
        The wait for more calls is once per drain, as in the reference writers — not before each batch — so a flush
        of a backlog writes every batch without pausing between them."""
        while True:
            with self._cond:
                while not self._queue and not self._closed:
                    self._cond.wait()
                if not self._queue:
                    return  # closed and drained
                # Wait a little for more calls, unless told to write now (max_delay 0, a flush, closing, or enough rows).
                if self._max_delay > 0 and not self._flush and not self._closed and self._queued_rows < self._max_rows:
                    deadline = time.monotonic() + self._max_delay
                    while not self._flush and not self._closed and self._queued_rows < self._max_rows:
                        remaining = deadline - time.monotonic()
                        if remaining <= 0:
                            break
                        self._cond.wait(remaining)
                self._flush = False
            # Drain everything now waiting, in batches, without pausing between them. The file lock is taken per
            # batch by the core and released between, so other writers get their turn.
            while True:
                with self._cond:
                    if not self._queue:
                        break
                    batch = []
                    rows = 0
                    while self._queue and (not batch or rows + self._queue[0].rows <= self._max_rows):
                        item = self._queue.popleft()
                        rows += item.rows
                        batch.append(item)
                    self._queued_rows -= rows
                self._write(batch)

    def _write(self, items):
        """Writes one batch as a single append in split mode. A clash writes the calls before it and leaves the rest
        for a new append. A JazminValidationError on a batch of more than one call retries it in halves, in order, so
        a bad row or filter fails only its own call; any other error fails the whole batch."""
        try:
            tx = begin_append(self._path, **self._options)
            for item in items:
                getattr(tx, item.kind)(item.arg)
            result, taken = tx._commit_split()
        except JazminValidationError as error:
            if len(items) > 1:
                half = (len(items) + 1) // 2
                self._write(items[:half])
                self._write(items[half:])
            else:
                items[0].future.set_exception(error)
            return
        except BaseException as error:
            for item in items:
                item.future.set_exception(error)
            return
        for item in items[:taken]:
            item.future.set_result(result)
        if taken < len(items):
            self._write(items[taken:])  # a clash: the rest in a new append


def open_writer(path, *, max_delay=0.0, max_rows=10_000, **options):
    """Opens a group writer on the file at `path`: `insert(rows)`, `upsert(rows)` and `delete(filter)` each return a
    `concurrent.futures.Future` of the result of the append that wrote them, and `flush()` / `close()` wait for what
    is waiting. Many callers' changes are merged into few appends by a background thread, under the file lock (one
    lock per batch), through the core's split-mode batched engine; a merged batch is byte-for-byte a single
    `append()` of those calls (no new kind of file).

    `max_delay` is how long (in **seconds**, the Python idiom — the JavaScript and .NET writers take milliseconds) to
    wait for more calls before writing; 0 (the default) writes as soon as a call arrives. `max_rows` is the most rows
    an append holds (default 10,000). The other options are `append`'s that apply to every batch — `key_columns`,
    `table`, `key`, `password`, `codec`, `level`, `chunk_rows`, `chunk_bytes` and `now`. Options that change the file
    as a whole (`metadata`, `grants`, `add_files`, `remove_files`, `columns`) are refused, as every batch would write
    them again: use `append()` or `begin_append()` for those.
    """
    for name in _WHOLE_FILE:
        if options.get(name) is not None:
            if name in _ROWS:
                raise JazminValidationError(f"open_writer: give rows to change with {name}(), not as the '{name}' option")
            raise JazminValidationError(
                f"open_writer: '{name}' changes the file as a whole, and every batch would write it again; "
                "use append() or begin_append() for it"
            )
    if not isinstance(max_rows, int) or isinstance(max_rows, bool) or max_rows < 1:
        raise JazminValidationError("open_writer: max_rows must be a whole number, 1 or more")
    if isinstance(max_delay, bool) or not isinstance(max_delay, (int, float)) or not math.isfinite(max_delay) or max_delay < 0:
        raise JazminValidationError("open_writer: max_delay must be 0 or more seconds")
    # Surface any other bad option now, not at the first batch: begin_append opens nothing and takes no lock.
    begin_append(path, **options)
    return AppendWriter(path, float(max_delay), max_rows, options)
