"""Several calls written as one append in a transaction (spec 11.2, USER-GUIDE 17.7).

    python examples/transactions.py          (in python/, with the package installed)

Each `append()` flushes to disk twice, whatever its size, so one append for many calls costs about what one call
does. A transaction collects `insert`, `upsert` and `delete` calls in memory and writes them as one append on
`commit()` — all of them or none, taking no lock until then. The calls are written in call order, and each call's
delete and upsert see the file as the earlier calls leave it, so the file ends as running the calls one at a time
would. A call that would see a row an earlier call adds is a clash: the transaction refuses it at commit and writes
nothing. A committed batch is byte-for-byte the file one `append()` with the merged rows writes.
"""

import tempfile
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int", "nullable": False}, {"name": "status", "type": "string"}]
ROWS = [{"id": 1, "status": "new"}, {"id": 2, "status": "new"}, {"id": 3, "status": "new"}]


def main():
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "orders.jzm"
        jazmin.write(path, COLUMNS, ROWS)

        # A context manager: leaving the block without commit() (or on an exception) rolls back. begin_append takes
        # append()'s options (here key_columns, for upsert), without the rows — give those through the calls.
        with jazmin.begin_append(path, key_columns=["id"]) as tx:
            tx.upsert([{"id": 2, "status": "paid"}])   # id 2 exists: its row is replaced
            tx.insert([{"id": 10, "status": "new"}])   # a new row
            tx.delete({"id": 1})                       # an existing row removed
            result = tx.commit()                       # one append, all or nothing
        print("committed:", {k: result[k] for k in ("inserted", "updated", "deleted", "append_count")})

        with jazmin.open(path) as reader:
            print("rows:     ", [(row["id"], row["status"]) for row in reader])

        # A clash: one append cannot see a row an earlier call in the same batch added, so a delete that would match
        # it is refused and nothing is written.
        clash = jazmin.begin_append(path, key_columns=["id"])
        clash.insert([{"id": 20, "status": "new"}])
        clash.delete({"id": 20})  # sees the row the insert adds: a clash
        try:
            clash.commit()
        except jazmin.JazminValidationError as error:
            print("refused:  ", error)

        # rollback discards the calls; a finished transaction refuses further calls.
        rolled = jazmin.begin_append(path)
        rolled.insert([{"id": 30, "status": "new"}])
        rolled.rollback()
        with jazmin.open(path) as reader:
            print("unchanged:", [row["id"] for row in reader], "(the rolled-back insert left nothing)")


if __name__ == "__main__":
    main()
