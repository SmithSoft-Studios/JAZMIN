"""The group writer: many callers' changes merged into few appends (spec 11.2, USER-GUIDE 17.8).

    python examples/group_writer.py          (in python/, with the package installed)

Each `append()` flushes to disk twice, whatever its size, so one append for many calls costs about what one call
does. `open_writer()` hands back an `AppendWriter`: `insert`, `upsert` and `delete` each return a
`concurrent.futures.Future` that resolves to the result of the append that wrote the call. A background thread drains
a queue and writes batches under the file lock (one lock per batch), so changes from many threads become a few
appends. A merged batch is byte-for-byte a single `append()` of those calls — the group writer is an API layer, not a
new kind of file. `max_delay` is in seconds (the JavaScript and .NET writers take milliseconds).
"""

import tempfile
import threading
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int", "nullable": False}, {"name": "worker", "type": "string"}]


def main():
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "events.jzm"
        jazmin.write(path, COLUMNS, [])

        # Twenty worker threads each queue one insert. max_delay gives the writer a moment to gather them, so they
        # are merged into far fewer appends than there are callers. Each call's Future resolves to the result of the
        # append that wrote it; calls in the same batch share that result.
        writer = jazmin.open_writer(path, max_delay=0.02)
        futures = {}
        ready = threading.Barrier(20)

        def work(i):
            ready.wait()  # let the callers arrive together, so the writer has calls to merge
            futures[i] = writer.insert([{"id": i, "worker": f"w{i}"}])

        threads = [threading.Thread(target=work, args=(i,)) for i in range(20)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()

        results = [futures[i].result() for i in range(20)]
        writer.close()  # writes what is waiting, then refuses further calls

        appends = {id(result) for result in results}
        print("calls:    ", len(results))
        print("appends:  ", len(appends), "(the 20 calls were merged into this many appends)")

        # upsert and delete work too; a context manager flushes and closes at the end of the block.
        with jazmin.open_writer(path, key_columns=["id"]) as w:
            w.upsert([{"id": 0, "worker": "w0-updated"}])  # id 0 exists: its row is replaced
            done = w.delete({"id": 19})                    # an existing row removed

        print("deleted:  ", done.result()["deleted"])

        with jazmin.open(path) as reader:
            rows = sorted((row["id"], row["worker"]) for row in reader)
        print("rows:     ", len(rows), "->", rows[0], "...", rows[-1])


if __name__ == "__main__":
    main()
