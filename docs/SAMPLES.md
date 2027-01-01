# Samples and demos: where each feature is shown

Every feature of the JAZMIN format has a working example. This page says where. Numbers in the code columns are the
numbered sections of the two quickstarts, each printing what it shows:

- **JS:** [`js/examples/quickstart.mjs`](../js/examples/quickstart.mjs) (`node examples/quickstart.mjs` in `js/`)
- **.NET:** [`dotnet/samples/Jazmin.Samples/Program.cs`](../dotnet/samples/Jazmin.Samples/Program.cs)
  (`dotnet run --project dotnet/samples/Jazmin.Samples -c Release`)
- **Demo:** a page of the demo gallery, [`js/examples/from-disk`](../js/examples/from-disk) (`node examples/from-disk/make.mjs`
  in `js/`, then open `examples/from-disk/site/index.html`). Each page says at the top what it shows.

Python and Java have their own quickstarts ([`python/examples/quickstart.py`](../python/examples/quickstart.py),
[`java/examples/Quickstart.java`](../java/examples/Quickstart.java)) and prove every feature they cover against the
shared conformance suite. **Go** reads and writes JAZMIN files: its quickstarts are
[`go/examples/reading`](../go/examples/reading/main.go) and [`go/examples/writing`](../go/examples/writing/main.go)
(`JAZMIN_LIBRARY=… go run ./examples/reading <file.jzm>`, and `… go run ./examples/writing` in `go/`). Its coverage of
the rows below — reading (open, describe, count, filters, exports, Arrow streams, stored files, masked columns, locks,
publisher signatures) and writing (create, append, update, CSV/JSON/XML import, change files, compaction, key
rotation) — is proved by the Go conformance runner passing every reading and writing level, rather than numbered here
while the binding is in progress. A released build embeds the C library for each system and loads it with nothing to
install; from a checkout of the repository, name a C library built from `rust/jazmin-c` with `JAZMIN_LIBRARY`. See
[USER-GUIDE §30](USER-GUIDE.md#30-go-reading) and [§31](USER-GUIDE.md#31-go-writing).

**C++** reads and writes JAZMIN files through a header-only wrapper of the C library,
[`cpp/include/jazmin.hpp`](../cpp/include/jazmin.hpp); its quickstart is
[`cpp/examples/quickstart.cpp`](../cpp/examples/quickstart.cpp) (it writes a file and reads it back with no Arrow
library), and [`cpp/examples/write.cpp`](../cpp/examples/write.cpp) and [`read.cpp`](../cpp/examples/read.cpp) show the
optional Apache Arrow C++ header [`cpp/include/jazmin_arrow.hpp`](../cpp/include/jazmin_arrow.hpp) (an `arrow::Table` in
and out, and a streaming `arrow::RecordBatchReader`). Its coverage of the rows below — reading and writing as for Go above — is proved by the C++ conformance
runner passing every reading and writing level (plain, query, encrypted, shared, merged, files, signed, `write`,
`sequences`, the CSV vectors, key rotation and compaction), rather than numbered here while the binding is in progress.
The header ships in the C library's release archive for each system; from a checkout, build the C library from
`rust/jazmin-c` and add `cpp/include` and `rust/jazmin-c/include` to the include path. See
[USER-GUIDE §32](USER-GUIDE.md#32-c-reading-and-writing).

A feature added later gets a row here, a quickstart section in both languages, and a demo when people see it in a
viewer.

## Reading and writing

| Feature (USER-GUIDE) | JS | .NET | Demo |
|---|---|---|---|
| JSON-like one-liners (4.1, 6.1) | 1 | 1 | |
| A schema, indexes, metadata, encryption (4.2, 3.3, 3.4) | 2 | 2 | `pick-file.html` (1,000,000 rows, indexed, password) |
| Filters, and what a query reads (8.1, 9.6) | 3 | 3 | `pick-file.html` (Try buttons, `explain()`) |
| LINQ the reader runs (8.3) | | 2, 12, 16 | |
| Queries with arrow functions (8.4) | 20 | | `tables.html` |
| Exports to JSON, CSV and XML (CSV with another delimiter and line end in .NET's 5); paging (11, 9.7) | 4, 6 | 5 | the viewer's Export menu |
| Rows as a JSON stream (11.2) | | 14 | |
| Rows as an Arrow IPC stream; a windowed `GetRows` cursor (11.3) | | 49 | |
| Newtonsoft-style settings (6.3) | | 11 | |
| Streaming writer for large data (4.4, 6.5) | 5 | 4 | |
| Async sources and reads (22) | 10 | 9 | |
| Memory or speed first; smaller indexes (20.4) | 12 | 12 | |
| Nested columns (4.2, 6.2) | 15 | 17 | `nested.html` |
| Column arrays for charts (9.11) | 42 | | `small-file.html` |
| Newest rows first, `reverse: true` (9.7) | 30 | 31 | `pick-file.html` (Newest 20) |
| What a read will cost, `estimate()` (9.6) | 35 | 36 | `pick-file.html` (What will this read?) |
| Progress and Stop on long reads (22.1) | 33 | 34 | the viewer's busy display (`pick-file.html`) |
| Readers kept open: `changed()`, `refresh()`, a reader cache (20.10) | 48 | 48 | |
| Text orders: ignoring case, numbers by value (16.1) | 31 | 32 | `sort-order.html` |
| A row's JSON Schema in one call: `jsonSchema()` / `JsonSchema()`, `jazmin schema` (4.3) | 49 | 52 | |
| C# classes / TypeScript interfaces from a file: `jazmin schema --as cs\|ts` (4.3) | 50 | | |
| Which versions read a file (3.2) | 26 | 27 | |

## Changing files

| Feature (USER-GUIDE) | JS | .NET | Demo |
|---|---|---|---|
| Append, then compact (17) | 7 | 6 | |
| Versions: list, open as-of, notes (17.8) | 51 | 53 | |
| Batch writes and transactions: one append for many calls (17.7) | 46 | 46 | |
| Does the file need compacting? `storage()` (17.5) | 21 | 22 | |
| Has the file changed? `verify()` (17.6) | 45 | 45 | |
| Regrouping partitions (17.4) | 41 | 42 | |
| Changing indexes and the sort order (16.1) | 22 | 23 | |
| Progress for a rewrite (16.1) | 34 | 35 | |
| A new key without rewriting the rows (10) | 13 | 13 | |

## Several tables and export shapes

| Feature (USER-GUIDE) | JS | .NET | Demo |
|---|---|---|---|
| Several tables in one file (23) | 11 | 10 | `tables.html` |
| Typed multi-table one-shot write (23.1) | 11 | 51 | |
| Adding, renaming and removing tables (23.5) | 23 | 24 | |
| Links between tables (23.6) | 24 | 25 | `tables.html` |
| A key changed in every table (23.7) | 25 | 26 | |
| Export shapes: nested JSON and XML (21.1) | 9 | 8 | `shapes.html` |
| Shapes across tables (21.6) | | 15 | `tables.html` |
| Shapes saved in the file (21.7) | 19 | 21 | `shapes.html`, `shared.html` |
| Describe a shape's output as JSON Schema (21.4) | | | `shapes.html` (the shape panel's JSON Schema) |

## Access, keys and locks

| Feature (USER-GUIDE) | JS | .NET | Demo |
|---|---|---|---|
| One file, many keys: rows, column groups, file groups (15) | 8 | 7 | `shared.html` |
| Keys that expire; online keys with 2FA (18, 18.5) | 8 | 7 | `two-factor.html` (with the sample key service) |
| The owner's list of grants (15.1) | 28 | 29 | |
| A grant says its rows and its columns, with the words for all of them (15.5) | 8, and every grant after it | 7, and every grant after it | |
| Records sent back from the field (15.6) | 27 | 28 | `send-back.html`; [`js/examples/filing-service`](../js/examples/filing-service) |
| Different keys, different changes: limits per key (19.5) | 44 | 44 | |
| Rows of many partitions in turn, grouped as they are written: `regroup` (15.5) | 47 | 47 | |
| Writing a file in the browser (24.3) | | | `send-back.html` |
| Masked columns (15.7) | 32 | 33 | `masked.html` |
| Masking and unmasking later (15.7) | 40 | 41 | |
| Locked stored files (19.6) | 29 | 30 | `shared.html` (HR's locked file) |
| Locks with a key service, and the viewer's Sign in (19.6) | 39 | 40 | `two-factor.html` (step 4) |

## Stored files and documents

| Feature (USER-GUIDE) | JS | .NET | Demo |
|---|---|---|---|
| Stored files, served by path (19, 19.4) | 14 | | |
| What viewers may do with a file; `list: false`; actions by file group (19.3) | 16, 36 | 18, 37 | `documents.html` |
| A print-ready document and its PDFs (19.3) | 16 | 18 | `documents.html` (report) |
| Stored page PDF layout above attachment defaults in server rendering (19.4) | 16 | 18 (layout written); rendered by `Jazmin.Playwright` | |
| An editable document and change files (19.5) | 17 | 19 | `documents.html` (tasks) |
| A document that needs the internet (24.1) | 37 | 38 | `documents.html` (dashboard, the client file's Summary) |
| Document pages as tabs, the document's own files (19.7) | 38 | 39 | `documents.html` (client file) |
| A page only some keys see (19.7) | 38 | 39 | `shared.html` (HR's Pay review tab) |
| A small file that opens itself from disk (24.4) | 18 | 20 | `small-file.html` |
| A portable copy as one HTML page, the core file handler, and page-settings check (19.4, 24) | 14, 16 | 50 | `portableHtml` (Save as HTML) |

## Publisher signatures

| Feature (USER-GUIDE) | JS | .NET | Demo |
|---|---|---|---|
| Who published a file, and that it hasn't changed (26) | 43 | 43 | `signatures.html` (a test build of the viewer, marked TEST); the signed test files in [`spec/fixtures/publisher`](../spec/fixtures/publisher), each with its expected result; `jazmin verify <file>` from the command line (25, 26.1) |

## Elsewhere

- **TypeScript:** [`js/examples/typescript`](../js/examples/typescript).
- **Java (reading):** [`java/examples/Quickstart.java`](../java/examples/Quickstart.java): a file described,
  counted, exported as JSON (and that shape's output described as a JSON Schema, `reader.shapeSchema`) and read as an
  Arrow stream, with a windowed live-row read by position (`reader.getRows(start, count)`, shown to equal the same
  windowed `query(offset, limit)`, USER-GUIDE 29); the whole file checked and a plain file checked quickly (`reader.verify(true)`, USER-GUIDE 17.6); an
  encrypted file with stored files, a stored file read whole (`readFile`) and a multi-block one streamed block by
  block (`reader.openFile("docs/za.bin")`, a `java.io.InputStream`, about one block in memory at a time, the blocks
  joining back to `readFile`, USER-GUIDE 19); a file opened from an `InputStream` with a wipeable `char[]` key
  (`Jazmin.open(stream, OpenOptions.key(char[]))`, the array zeroed once it is opened, USER-GUIDE 29); who published a
  file; masked columns as stored and each as one column (USER-GUIDE 29). CI runs it on Linux, Windows and macOS.
- **Java (writing):** [`java/examples/Write.java`](../java/examples/Write.java): a shared file written from the rows
  of another, appended to, committed to as a transaction (several calls as one append: `Jazmin.beginAppend` →
  `JazminTransaction.insert`/`delete`/`commit`, USER-GUIDE 29), merged through the group writer (many callers' calls as
  few appends: `Jazmin.openWriter` → `JazminAppendWriter.insert`/`upsert`, each a `CompletableFuture<Written>`, USER-GUIDE 29),
  updated (its step 3 reports the rewrite's progress through `JazminWriter.onProgress`, which
  also stops the write when its listener throws, USER-GUIDE 16), changed by a change file that a key sends and the owner applies, and asked who it is shared with; its last
  step but one writes the owner's rows as CSV text and makes a new file from that text, and its last gives the file a new
  owner key and Bob a new access key (USER-GUIDE 29); its last step stores a file with per-group actions and a page in a
  shared file and reads the groups, per-group actions and page back (`FileSpec.groupActions`/`page`, `GroupPage`, spec 6.8).
  CI runs it on Linux, Windows and macOS.
- **Java (key service):** [`java/examples/KeyService.java`](../java/examples/KeyService.java): the owner's side of a
  shared file — what a file says of itself with no key (`inspect`), an access key's id (`accessKeyId`), the unlock
  tokens of online keys (`listUnlockTokens` / `issueUnlockToken`) and locks (`listFileUnlockTokens` /
  `issueFileUnlockToken`), the access key behind an id (`accessKeyOf`), and a compaction (`compact`); over the shared
  interop fixtures (USER-GUIDE 18, 29). CI runs it on Linux, Windows and macOS.
- **C (new keys):** [`rust/jazmin-c/examples/rotate.c`](../rust/jazmin-c/examples/rotate.c): a shared file under a new
  owner key, with the new keys read from the set of secrets by name (USER-GUIDE 28). CI runs it on Linux and macOS, on
  the file that `share.c` wrote, and builds it on Windows.
- **Python (writing):** the last step of the same quickstart writes a file of rows and reads it back
  (`jazmin.Writer`, `jazmin.write`).
- **Python (an online key with no token):** step 27 of the same quickstart: `file_id` and `key_id` of
  `JazminUnlockRequiredError`.
- **Python (a key service):** step 25 of the same quickstart: `jazmin.inspect`, `access_key_id`,
  `issue_unlock_token` and `list_unlock_tokens`.
- **Python (new keys):** step 24 of the same quickstart: `jazmin.rotate_key` and `jazmin.rotate_owner_key`.
- **Python (a masked column as one column):** step 26 of the same quickstart: `rows(masked="merge")`,
  `find(masked="merge")` and `to_csv`.
- **Python (granting and revoking):** step 23 of the same quickstart: a key given more rows with
  `jazmin.grant_access`, keeping the rest of its grant, and its access taken away with `jazmin.revoke_access`.
  Every grant of the quickstart says its `"rows"` and its `"columns"`, `"*"` for all of them (USER-GUIDE 15.5).
- **Python (compacting, progress):** step 22 of the same quickstart: a file written with `progress=`, grown by
  appends, and compacted (`jazmin.compact`); and a shared, partitioned file grown by syncs compacted with
  `regroup=True`, which stores each partition's rows together and reports `expired_grants_removed` (17.4).
- **Python (a quick whole-file check):** step 6 of the same quickstart: `reader.verify(quick=True)`, a plain file's
  sections by their CRC-32 and envelope without decompressing them, giving the same result as `reader.verify()` on a
  good file (17.6).
- **Python (streaming an embedded file):** step 11 of the same quickstart: `reader.open_file("docs/za.bin")`, a
  multi-block stored file read block by block (about one block in memory at a time), the blocks joining back to
  `reader.read_file(path)` (19). Mirrors JavaScript's `openFile` and .NET's `OpenFile`.
- **Python (CSV):** step 21 of the same quickstart: a file to CSV text and to a CSV file (`reader.to_csv`), back
  with the file's own columns (`jazmin.import_csv_file`), and CSV text with the columns worked out from the data
  (`jazmin.from_csv`).
- **Python (portable copies for a page opened from disk):** step 28 of the same quickstart: the file as a script
  (`jazmin.portable_script`) and the whole viewer as one offline HTML page (`jazmin.portable_html`), each byte-for-byte
  the JavaScript library's `portableScript` / `portableHtml` (24.4).
- **Python (serving embedded files):** [`python/examples/serve_files.py`](../python/examples/serve_files.py):
  `jazmin.serve_files` (WSGI; `serve_files_asgi` for ASGI) serving a file's pages and attachments over HTTP — a page
  with the document's security policy, a whole file streamed with its SHA-256 ETag, a 304 on `If-None-Match`, a byte
  range (206), and a file the key cannot see falling through to the fallback (404).
- **Python (transactions):** [`python/examples/transactions.py`](../python/examples/transactions.py): several calls
  (upsert, insert, delete) written as one append in a transaction (`jazmin.begin_append` / `commit`, 17.7), a clash
  refused with the file left unchanged, and `rollback` discarding a call.
- **Python (the group writer):** [`python/examples/group_writer.py`](../python/examples/group_writer.py): twenty
  worker threads' inserts merged into a few appends by a group writer (`jazmin.open_writer`, 17.8); each call's
  `concurrent.futures.Future` resolves to the result of the append that wrote it, and upsert and delete through a
  `with` block that flushes and closes.
- **Python (a file's per-group actions and page):** [`python/examples/file_enrichment.py`](../python/examples/file_enrichment.py):
  a shared file whose `report.html` has `group_actions` (different actions for two file groups) and is a `page` of the
  document (spec 6.8, 19.3). The owner reads `groups`, `group_actions` and `page` back; an access key that sees the
  file through both groups reads what either allows and the page, but not the groups or the owner's per-group actions.
- **Python (reading):** [`python/examples/quickstart.py`](../python/examples/quickstart.py): opening, rows, filters,
  a key and a password, several tables, nested values, a file shared with access keys (an online key with its unlock token; rows given mixed, regrouped), embedded files and files behind locks, masked columns, an export shape run to JSON and to XML and described as a JSON Schema (`reader.shape_schema`), pandas, Arrow; and writing a file (step 16: lists and objects, several tables with a link between them, indexes and a sort order, an order of text that ignores case and reads numbers, a file with a key, a file shared with an access key, a stored file behind a lock and a masked column, both kept by an update, and the lock's password changed, a file that stores a page and an image, and a pandas DataFrame written as it is); updating a file in its place (step 17: indexes changed and made compact, progress reported, rows inserted, upserted and set, the metadata merged); and appending to it (step 18: a row added and one deleted, a row appended by its owner to the shared file, a stored file added and one removed, a new key granted, a shared file updated with one key granted and one revoked, a table's indexes and its sort order changed by an update, tables added and renamed by one, and so a document's stored files, settings and saved shapes); and changing a document's rows through a change file (step 19: made, then applied; and sent with an access key to a shared document, applied by its owner; and a key whose grant limits it to one column); and who published a file (step 20: its publisher signature checked).
- **Rust (the core, reading):** [`rust/jazmin/examples/read_all.rs`](../rust/jazmin/examples/read_all.rs) (reading each
  embedded file whole, a byte range with `JAZMIN_FILE_RANGE=start-end`, or block by block with `JAZMIN_FILE_STREAM=1`,
  which uses `Reader::open_file`); an export
  shape run to JSON or XML, or (`JAZMIN_SCHEMA=1`) described as a JSON Schema:
[`rust/jazmin/examples/shape_json.rs`](../rust/jazmin/examples/shape_json.rs). Writing a
  file of rows (with `indexed`, indexes and a sort order; with a key or a password in the environment, encrypted;
  with `shared`, shared with two access keys, one of them an online key that expires; with `files`, a document with a saved export shape: a
  page and an image stored in it, its pages and page settings for its PDFs),
  read back and checked:
  [`rust/jazmin/examples/write_rows.rs`](../rust/jazmin/examples/write_rows.rs). Updating that file in its place (rows
  deleted, set, upserted and inserted): [`rust/jazmin/examples/update_rows.rs`](../rust/jazmin/examples/update_rows.rs). Appending to
  it (rows inserted, upserted by id and deleted, after the file's last trailer):
  [`rust/jazmin/examples/append_rows.rs`](../rust/jazmin/examples/append_rows.rs) (a file shared with access keys too, appended to by its owner). The file written again in full afterwards (`compact`: the rows that appends deleted left out, each index one piece again), with its size before and after, how many grants were dropped for expiry, and `JAZMIN_REGROUP=1` to store each partition's rows together (17.4): [`rust/jazmin/examples/compact_file.rs`](../rust/jazmin/examples/compact_file.rs). A document whose rows change, with a change file made and applied (1,000 rows updated, 100 added, 100 deleted): [`rust/jazmin/examples/change_rows.rs`](../rust/jazmin/examples/change_rows.rs). Several calls (insert, upsert, delete) written as one append in a transaction (`begin_append` / `commit`, 17.7): [`rust/jazmin/examples/transaction.rs`](../rust/jazmin/examples/transaction.rs).
- **C (reading, on the Rust core):** [`rust/jazmin-c/examples/read.c`](../rust/jazmin-c/examples/read.c): what is in a
  file, as JSON, and its rows as an Arrow stream in a file; with a query as its third argument, such as
  `'{"masked": "merge"}'` for each masked column as one column. How to build it:
  [`rust/jazmin-c/README.md`](../rust/jazmin-c/README.md).
- **C (a window of rows by position):** [`rust/jazmin-c/examples/window.c`](../rust/jazmin-c/examples/window.c): a page
  of live rows beginning at a given position, as one Arrow stream, with `jazmin_get_rows` (a convenience for a query
  with an offset and a limit): what a virtualized data grid reads as it scrolls. A start past the end gives an empty
  stream and an over-long count is clamped, never an error.
- **C (writing a new file):** [`rust/jazmin-c/examples/write.c`](../rust/jazmin-c/examples/write.c): a JAZMIN file from
  the rows of an Arrow stream in a file, read a piece at a time; the columns are taken from the stream's schema.
- **C (a file shared with an access key):** [`rust/jazmin-c/examples/share.c`](../rust/jazmin-c/examples/share.c):
  an owner key and an access key are made, the access key is granted the rows of one partition, and a note is stored
  in the file. The keys are given as named secrets, never in the options.
- **C (appending):** [`rust/jazmin-c/examples/append.c`](../rust/jazmin-c/examples/append.c): the rows of an Arrow
  stream added to a file without writing it again; with a key column they are upserted.
- **C (updating, progress):** [`rust/jazmin-c/examples/update.c`](../rust/jazmin-c/examples/update.c): a file written
  again with the changes its options give (rows deleted or set, tables renamed, and so on), or as it is, with each step
  of the rewrite printed to stderr through `jazmin_writer_on_progress` (stage, how far, the total when known; returning
  non-zero would stop it and leave the file as it was) (USER-GUIDE 16).
- **C (change files):** [`rust/jazmin-c/examples/changes.c`](../rust/jazmin-c/examples/changes.c): a change file made
  with a key, of rows to update, add and delete, and applied by the file's owner.
- **C (CSV):** [`rust/jazmin-c/examples/csv.c`](../rust/jazmin-c/examples/csv.c): a JAZMIN file from a CSV file, and
  a file's rows as CSV, both a piece at a time. CI runs it on Linux, Windows and macOS.
- **The browser reader in .NET (Blazor):** [`dotnet/samples/Jazmin.Blazor`](../dotnet/samples/Jazmin.Blazor).
- **A key service with 2FA:** [`dotnet/samples/Jazmin.KeyService`](../dotnet/samples/Jazmin.KeyService).
- **The command-line tool:** USER-GUIDE section 25.
- **Benchmarks:** `js/bench` and `dotnet/bench` (USER-GUIDE section 9).
