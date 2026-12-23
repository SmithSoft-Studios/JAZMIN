# Who a shared file is shared with: the same answer from every library

Status: **approved by the owner, 2026-12-22 (all seven points). Points 1 to 4, 6 and 7 are built, and the first
half of point 5 (the words for "all" and the warning); the refusal of point 5 waits for the next major versions.**
Nothing here changes what is written in a file, and no spec text changes. It is written down first because it is
about who reads what.

## What is there today

A file shared with access keys (spec 7.6) keeps, for its owner only, a list of its grants: the owner directory. Two
libraries already give that list to a program that opened the file with the owner key:

| Library | Call | What the owner gets for each grant | What a key holder gets |
|---|---|---|---|
| JavaScript | `reader.access.grants` | `keyId`, `rows`, `columns`, `label`, `mode` (offline or online), `expires`, `files`, `edit` | its own `keyId`, `online`, `expires`, `edit` |
| .NET | `reader.Access.Grants` | the same, as `JazminGrantInfo` | the same |
| Rust core, Python, C, Java | none | | |

The access key itself is never in the answer: a grant is named by its key's id, which is what `access_key_id` gives
for a key and what a change file names its sender by. Someone who holds the list cannot open anything with it.

So the gap is not a new feature. It is one that two libraries have and four do not: a program in Python, C or Java
cannot ask a file "who can open this, what do they see, and until when", and cannot check a grant or a revocation it
has just made.

## What is proposed

1. **The core gives the same answer.** `Reader::access()` gives `None` for a file that is not shared, and otherwise
   what JavaScript gives: `is_owner`, `partition_by`, the column groups; for the owner the grants as in the table
   above and the columns of each group; for a key holder its own key id, whether it is online, its expiry and its
   limit. Never a key, a secret or anything a key can be made from.
2. **Python, C and Java pass it on.** Python: `reader.access` (a dict, or `None`). C: `jazmin_describe(reader,
   "access", ...)`, one more name for a call that is there; the JSON is `null` for a file that is not shared. Java:
   `reader.access()`, a record, or empty.
3. **The conformance suite proves it.** The expected results of the level `shared` get an `access` member for each
   way a file is opened (owner key, access key), written from the JavaScript library, and every library is checked
   against it. A difference between JavaScript and .NET that this finds is recorded in TASKS and fixed or decided.

## What it costs

- For the owner the list is read from the owner directory, which a reader with the owner key reads already when it
  needs it. A key id is a hash of each grant's key: the core works it out once for a reader, when the list is first
  asked for, as JavaScript and .NET do. It will be measured on a file with many grants (1,000 and 10,000) and the
  figures put in the pull request.
- No new section, no new flag: files written by every release stay as they are, and every reader reads them.

## What is not proposed

- No call that gives the access keys back. `access_key_of`, which the core has for a key service, stays as it is.
- No list for a key holder of the other keys.
- No change to what an expired grant is: it is listed as JavaScript lists it, with its `expires`.

## Decisions for the owner

1. **The same shape as JavaScript and .NET, by key id, never by key.** Recommended: it is what two libraries
   give today, and a list with no keys in it can be logged and shown.
2. **The suite checks it for both kinds of key.** Recommended: without it the four new answers are only as right
   as their own tests.
3. **One pull request for the core, Python, C and Java, merged by the owner.** It reads the owner directory, so it
   is in the part of the code the owner merges.
4. **Then: changing a file's key (rotation) through C and Java, as its own pull request, merged by the owner.** The
   core does it for Python today; this passes it on. Second, because the list is what lets a test show that a
   rotation did what it says.
   **As built (2026-12-23):** `jazmin_rotate_key` and `jazmin_rotate_owner_key` in C, `Jazmin.rotateKey` and
   `Jazmin.rotateOwnerKey` in Java. Three things were chosen while building, for the owner to confirm in the pull
   request. (a) The C interface never has a secret in its JSON, and a new owner key makes several secrets at once
   (the owner key, an access key for each grant, a token for each online grant). So the caller gives an empty
   `jazmin_secrets`, the new secrets are put in it under names, and the answer has the names and the key ids.
   (b) That needs one more function, `jazmin_secrets_get`, which reads a secret of a set by its name. Until now a
   set could only be written to. (c) A set that is not empty is refused before the file is touched, so a new key
   cannot be lost under a name that was there. Functions are only added, so the interface version stays 1.
5. **A grant that does not say its rows or columns (TASKS H-74).** In Java such a grant is refused. For JavaScript,
   .NET and Python, recommended: in the next minor releases add the words for "all rows" and "all columns" in each
   language's style, say in the guide that they are the way to open everything, and warn once when a grant says
   neither; refuse it in the next major version. The spec's rule (7.6: a grant that names none opens all) stays, so
   no file changes.

## Two more gaps of the C interface, for the same decision

Both are things Python has and C and Java do not. Both add to the C header, whose functions the owner approved one
by one ([c-header.md](c-header.md), [c-header-writing.md](c-header-writing.md)), so they are asked here and not just
added. Neither changes a file.

6. **A masked column as one column, in Arrow output (TASKS H-73, points 3 and 5).** Viewers, exports and Python's
   `find` give a masked column as one column (spec 7.6.8, "As one column"); the C interface and Python's
   `to_arrow` give the columns as the file stores them, and C and Java do not claim the suite's level `merged`.
   Recommended: one more member of the query's JSON in C, `"masked": "merge"` with `"reveal"` (true, false or
   names), and the same two arguments for Python's `to_arrow`, `to_pandas` and `to_columns`. The default stays
   "as stored", so every caller of today gets what it gets today. A merged column is text unless its lock is open
   and it is revealed, as the rule says. C and Java then pass `merged`. **Built 2026-12-23**, with
   `to_arrow_ipc` in Python too and `Query.maskedAsOne()` in Java. In `jazmin_export_csv` the two members stay
   in its options, where they were: its query refuses them, so that neither place is passed over without a word.
7. **CSV through C and Java.** Python reads and writes CSV with the core (`to_csv`, `read_csv`, `csv_columns`); C
   and Java have rows as Arrow only. Recommended: three functions, each a thin call of what the core has:
   `jazmin_csv_columns` (the columns a CSV text would make), `jazmin_writer_csv` (rows for a table from CSV text,
   a piece at a time, as `jazmin_writer_rows` takes Arrow), and `jazmin_export_csv` (the rows a query selects as
   CSV, read a piece at a time as an Arrow stream is). The interface version stays 1: functions are added and none
   changes. Java gets `reader.exportCsv`, `writer.csv` and `Jazmin.csvColumns`. The shared CSV vectors
   (`spec/conformance/csv.json`) are run through C and Java.

   **Built (2026-12-23), as proposed.** What was settled while building it:
   - The stream that `jazmin_export_csv` gives is a `jazmin_stream`: `jazmin_stream_next` and
     `jazmin_stream_free` serve it as they serve Arrow. A piece is whole records, about 64 KiB of them.
   - CSV has no mark for its end, as an Arrow stream has. So the caller says it: `jazmin_writer_csv` with `data`
     NULL and `len` 0. Until then the last record may still be growing. A file is not finished, and rows for
     another table or Arrow rows are not taken, while a text is open.
   - The header names the table's columns, in any order, as an Arrow stream's schema does; a column it leaves out
     is null. So text from `jazmin_export_csv` with a `select` goes back in as it is.
   - Text with no header is refused, text of no bytes too, as in every other library.
   - A masked column is one column by default, as in Python's `to_csv`; `"masked": "raw"` gives the columns as
     stored. (Point 6 does the same for Arrow, where the default stays "as stored".)
   - In the core: CSV text can be given a piece at a time (`CsvRows::pieces`), and a table's CSV asked for a piece
     at a time (`Table::csv_cursor`, `Table::next_csv`). `write_csv` is now a loop over the second, and writes
     the text it wrote before.
   - In Java a call of `writer.csv` is one whole text, from bytes or a stream: Java says the end. `CsvOptions`
     holds the delimiter, type inference, the line end and how masked columns are given.
