# A positioned window of rows (`arrow_rows`): a convenience over query offset/limit

Status: **built** in the Rust core (`Table::arrow_rows`) and the C ABI (`jazmin_get_rows`). The Python, Java and .NET
bindings follow (`get_rows(table, start, count)`, see docs/TASKS.md). No change to the file format: the Arrow IPC
bytes are external IO, and the C ABI change is additive (the ABI version is unchanged).

## Why

The reader already turns a query into an Arrow IPC stream (`arrow(query)` / `jazmin_query`), and a query with an
`offset` and a `limit` already reads a window of rows by position: an unfiltered read seeks past whole chunks to
reach the offset (it does not read every row from the first), so the positioned read is already efficient. What was
missing was a *convenience* for the common case — a data grid or table viewer that shows a page of rows and scrolls
to any position — so a caller does not have to build a query object just to ask for "`count` rows from row
`start`". That is all `arrow_rows` is.

## What is added

The capability is one convenience method for a positioned windowed Arrow read, offered on every surface:

- **Core** — `Table::arrow_rows(start: u64, count: u64) -> Result<Vec<u8>>`: exactly
  `self.arrow(&Query { offset: start, limit: Some(count), ..Default::default() })`. The same rows, the same row
  order, the same column semantics, the same bytes. No new read engine — it reuses `arrow`.
- **C ABI** — `jazmin_status jazmin_get_rows(const struct jazmin_reader *reader, const char *table, uint64_t start,
  uint64_t count, struct jazmin_buffer *out, struct jazmin_error **error)`: calls the core `arrow_rows`, mirroring
  `jazmin_get_row`'s ownership, error and `jazmin_buffer` conventions (panic-guarded). It is the same as
  `jazmin_query` with `{"offset": start, "limit": count}`.
- **Bindings (to come)** — `get_rows(table, start, count)` in Python, Java and .NET, each the same convenience over
  their query offset/limit, giving the same Arrow IPC bytes.

## Semantics (fixed)

- The window is the `count` **live** rows beginning at the `start`-th live row — *logical* positions, as a query's
  `offset` and `limit` are. **Deleted rows are not counted and not given.**
- The stream is whatever `arrow(Query { offset, limit })` gives: the schema, the rows in record batches, the
  end-of-stream mark; an empty window is the schema and the end.
- A `start` at or past the live row count gives a valid **empty** stream. `count` is **clamped** to the live rows
  from `start` on; an overrun never errors. `count == 0` gives an empty stream.

## Not the stored-index `arrow_row`

`arrow_rows` is **not** a generalization of `arrow_row` / `jazmin_get_row`, and the two are not interchangeable:

| | `arrow_row(n)` / `jazmin_get_row(n)` | `arrow_rows(start, count)` / `jazmin_get_rows` |
|---|---|---|
| Indexing | **stored** row number (counts every row ever written) | **live** (logical) position (deleted rows not counted) |
| A deleted row | **fails** (`get` does not give a deleted row) | not counted and skipped, like query offset/limit |
| Past the end | fails (out of range) | valid empty stream |
| Equivalent to | — | `arrow(Query { offset: start, limit: Some(count) })` |

On a table with no deleted rows the stored and live positions coincide, so `arrow_rows(n, 1)` happens to equal
`arrow_row(n)` there; that is a coincidence of the two indexings lining up, not a guarantee, and it does **not** hold
once rows are deleted. The bindings expose `get_rows` as the positioned *live-row* read (like their query
offset/limit), and `get_row` as the stored-index single-row read.

## No format change

Arrow IPC is external IO — not a `.jzm` on-disk member — so this adds no format member, no flag and no spec text,
and no cryptography. It adds no new read behaviour either: it reuses the existing query path. The C ABI gains one
function additively, leaving the ABI version unchanged; every existing caller keeps working, and every reader of a
file reads it unchanged.
