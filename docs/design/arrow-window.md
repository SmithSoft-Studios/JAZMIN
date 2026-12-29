# A positioned-batch random-access Arrow read (`arrow_rows`)

Status: **built** in the Rust core (`Table::arrow_rows`) and the C ABI (`jazmin_get_rows`). The Python, Java and .NET
bindings follow (`get_rows(table, start, count)`, see docs/TASKS.md). No change to the file format: the Arrow IPC
bytes are external IO, and the C ABI change is additive (the ABI version is unchanged).

## Why

The reader already turns one row into an Arrow IPC stream (`arrow_row(row)` / `jazmin_get_row`). A virtualized data
grid or table viewer shows a page of rows at a time and scrolls to any position, so it needs a *window* of rows by
position, not one row at a time (slow) and not a `Query{offset, limit}` read (which walks the rows from the first to
reach the offset). The columnar chunks are already laid out in row order (spec 6.3), and the owner's chunk map names
the partition of each row (spec 7.6.5), so a window can be read by **seeking** to the chunks that hold it and
decoding only those — the point of this capability over an offset rescan.

## What is added

The capability is one efficient random-access windowed Arrow read, offered on every surface:

- **Core** — `Table::arrow_rows(start: u64, count: u64) -> Result<Vec<u8>>`: one Arrow IPC stream of up to `count`
  rows beginning at the table's stored row index `start`, in the same row order and with the same column semantics as
  `arrow_row`. It generalizes `arrow_row`: `arrow_rows(n, 1)` is **byte-for-byte** `arrow_row(n)`.
- **C ABI** — `jazmin_status jazmin_get_rows(const struct jazmin_reader *reader, const char *table, uint64_t start,
  uint64_t count, struct jazmin_buffer *out, struct jazmin_error **error)`: mirrors `jazmin_get_row` exactly (the
  same ownership, error and `jazmin_buffer` conventions, panic-guarded).
- **Bindings (to come)** — `get_rows(table, start, count)` in Python, Java and .NET, each giving the same Arrow IPC
  bytes, to be read with any Arrow library.

## Semantics (fixed)

- The window is `[start, start + count)` over **stored row indices** — the same indexing as `arrow_row`/`get`, which
  count every row ever written.
- The stream holds the window's rows in one record batch: the schema, then the batch (omitted when the window is
  empty), then the end-of-stream mark. (`arrow_row` writes one batch of one row; a window writes one batch of its
  rows.)
- A `start` at or past the table's stored row count gives a valid **empty** stream: the schema and the end, zero
  rows.
- `count` is **clamped** to the rows available from `start` to the end; an overrun never errors. `count == 0` gives
  an empty stream.
- Rows are read by seeking: the chunk whose row range covers `start` is found by binary search, then the chunks are
  walked forward while they overlap the window, decoding only the window's rows of each (a direct chunk seek by
  construction, not a read from the first row). Where the owner's chunk map applies (spec 7.6.5), only the chunk
  directories that hold the window are read.
- A deleted row in the window is left out, as `get` does not give it; so `arrow_rows(n, 1)` equals `arrow_row(n)` for
  every row `n` that `arrow_row` reads.
- `arrow_row` applies no masked/merged view (it reads the stored columns through `get`), so `arrow_rows` matches it
  and adds no merged variant. The streaming merged read stays `arrow_merged(query, reveal)` (spec 7.6.8).

## No format change

Arrow IPC is external IO — not a `.jzm` on-disk member — so this adds no format member, no flag and no spec text,
and no cryptography. The C ABI gains one function additively, leaving the ABI version unchanged; every existing
caller keeps working, and every reader of a file reads it unchanged.
