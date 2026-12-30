# jazmin-c: JAZMIN from C

A small C interface on the [Rust core](../jazmin/README.md), for languages that can call a C library. The header is
[include/jazmin.h](include/jazmin.h); why it is as it is: [docs/design/c-header.md](../../docs/design/c-header.md), and
for writing [docs/design/c-header-writing.md](../../docs/design/c-header-writing.md).

**Version 0.1 reads files:** rows, filters, export shapes, stored files, locks, masked columns, links and publisher
signatures, in files with no key, with a key or a password, and shared with access keys.

**It writes new files**, with no key, a key or a password, or shared with access keys: one table or several, every
column type, indexes, a sort order, metadata, links between tables, grants (partitions, column groups, file groups,
expiry, online grants, edit limits), masked columns, stored files and their locks, document settings and saved shapes.
**It appends to files** without writing them again: rows inserted, upserted by key columns and deleted, stored files
added and taken out, metadata added to, and keys granted access. **It updates files,** writing them again with
changes: rows deleted, set, inserted and upserted in each table; tables added, removed and renamed; a new sort order,
indexes and new fields; and in a shared file grants given and taken away, locks and masks changed. **It makes and
applies change files:** what the holder of a key wants changed, sent to the file's owner. **It reads and writes CSV
text:** a table's rows as CSV, and rows for a table from CSV, a piece at a time. **It gives a file new keys:** another
key or password, and for a shared file a new owner key with a new access key for every grant.

It is being given out as a per-system archive — this header, the shared and static libraries, a CMake package
(`find_package(jazmin)`) and pkg-config — built by [`.github/workflows/c-package.yml`](../../.github/workflows/c-package.yml)
for Linux (x86-64, arm64), macOS (arm64, x86-64) and Windows (x86-64). The first release is the owner's; until it is
tagged, build it from this repository (below). Until 1.0 a function may still change between versions.

## Build it

```bash
cd rust
cargo build --release --locked --package jazmin-c
```

`rust/target/release` then has the library: `libjazmin_c.so` and `libjazmin_c.a` (Linux), `libjazmin_c.dylib` and
`libjazmin_c.a` (macOS), `jazmin_c.dll`, its import library `jazmin_c.dll.lib`, and `jazmin_c.lib` (Windows). Then, for
the examples ([read.c](examples/read.c), [write.c](examples/write.c), [share.c](examples/share.c),
[append.c](examples/append.c), [update.c](examples/update.c), [changes.c](examples/changes.c),
[rotate.c](examples/rotate.c)), in `rust/jazmin-c` on Linux:

```bash
gcc -Iinclude examples/read.c -o read -L../target/release -ljazmin_c -Wl,-rpath,"$PWD/../target/release"
gcc -Iinclude examples/write.c -o write -L../target/release -ljazmin_c -Wl,-rpath,"$PWD/../target/release"
./read ../../spec/fixtures/js-plain.jzm rows.arrows      # the rows as an Arrow stream in a file
./write rows.arrows copy.jzm                             # and a new JAZMIN file made from them
gcc -Iinclude examples/share.c -o share -L../target/release -ljazmin_c -Wl,-rpath,"$PWD/../target/release"
./share rows.arrows shared.jzm country ZA                # shared: a new access key reads the rows of ZA
gcc -Iinclude examples/append.c -o append -L../target/release -ljazmin_c -Wl,-rpath,"$PWD/../target/release"
./append rows.arrows copy.jzm id                         # the rows again, each in place of the row with its id
gcc -Iinclude examples/update.c -o update -L../target/release -ljazmin_c -Wl,-rpath,"$PWD/../target/release"
./update copy.jzm '{"tables": {"": {"delete": {"id": {"gte": 250}}}}}'   # written again without those rows
gcc -Iinclude examples/changes.c -o changes -L../target/release -ljazmin_c -Wl,-rpath,"$PWD/../target/release"
./update copy.jzm '{"package": {"edit": {"key": ["id"], "columns": ["score"]}}}'   # the document lets the score change
./changes make copy.jzm '{"update": [{"id": 1, "score": 4.5}]}' mine.jzc           # a change file
./changes apply copy.jzm mine.jzc                                                  # applied by the file's owner
gcc -Iinclude examples/rotate.c -o rotate -L../target/release -ljazmin_c -Wl,-rpath,"$PWD/../target/release"
JAZMIN_KEY=jzk1-... ./rotate shared.jzm                  # the owner key that share printed: new keys for everyone
```

## Use it

```c
jazmin_reader *reader;
jazmin_stream *stream;
jazmin_buffer piece;
jazmin_error *error;

if (jazmin_open_path("people.jzm", NULL, NULL, NULL, NULL, &reader, &error) != JAZMIN_OK) {
    fprintf(stderr, "%s\n", jazmin_error_message(error));
    jazmin_error_free(error);
    return 1;
}
/* ... the same check after every call ... */
jazmin_query(reader, NULL, "{\"filter\": {\"country\": \"ZA\"}, \"select\": [\"id\", \"name\"]}", &stream, &error);
while (jazmin_stream_next(stream, &piece, &error) == JAZMIN_OK && piece.len > 0) {
    /* piece.data, piece.len: the next bytes of an Arrow IPC stream */
    jazmin_buffer_free(&piece);
}
jazmin_stream_free(stream);
jazmin_reader_free(reader);
```

- **Rows are an [Arrow IPC stream](https://arrow.apache.org/docs/format/Columnar.html#ipc-streaming-format)**, a
  piece at a time. Give the pieces, one after another, to your language's Arrow library.
- **A masked column** comes as the file stores it: the columns with what it shows and what is not masked, and the
  column itself once `jazmin_unlock` has opened its lock. With `"masked": "merge"` in the query it is one
  column, as viewers show it and `jazmin_export_csv` writes it: a row's value where it is not masked or the lock
  is open, else what its mask shows. A column that may hold what a mask shows is text. `"reveal": false`, or a
  list of column names, keeps what the mask shows when the lock is open. `select` then names the one column; a
  filter names the columns as stored. `examples/read.c` takes a query: `read pay.jzm rows.arrows '{"masked":
  "merge"}'`.
- **A `select` names a column once.** One that names a column twice is `JAZMIN_VALIDATION`, `Column 'id' is in
  select more than once`, from `jazmin_query` and `jazmin_export_csv`, as a name that is not a column is.
- **Everything else is JSON text:** the query, the options, and what `jazmin_describe` says of a file. An option that
  is not known is an error, so that a mistake in a name shows. A message names an option as you gave it. A file's
  `writtenAt` is its last append or, if it was never appended to, when it was written (an update writes it again).
- **Keys, passwords and unlock tokens have parameters of their own.** Never put one in JSON. No error repeats one.
- **A stored file, block by block:** `jazmin_read_file` gives a whole stored file (checked against its SHA-256);
  `jazmin_open_file` opens one as a stream, read with `jazmin_file_next` a block at a time (an empty buffer ends it,
  as `jazmin_stream_next` does) and freed with `jazmin_file_free`, so about one block is held rather than the whole
  file. The blocks join back to exactly what `jazmin_read_file` gives, and the SHA-256 is checked after the last.
- **Free what you are given** with the matching function: `jazmin_buffer_free`, `jazmin_error_free`,
  `jazmin_stream_free`, `jazmin_file_free`, `jazmin_reader_free`. A stream may outlive its reader.
- **Threads:** one reader for several threads at once; one stream, one file stream, one writer or one set of secrets
  for one thread at a time.

## Write a file

```c
jazmin_writer *writer;
jazmin_buffer columns, done;
char options[8192];

/* The columns, from the schema at the start of your Arrow stream. They are JSON: change them if you like. */
jazmin_arrow_columns(piece, length, &columns, &error);
snprintf(options, sizeof options, "{\"columns\": %s, \"metadata\": {\"made by\": \"me\"}}", (const char *)columns.data);
jazmin_buffer_free(&columns);

jazmin_create("people.jzm", key, NULL, NULL, options, &writer, &error);      /* key: NULL for a file with no key */
/* for each piece of the Arrow stream, cut wherever you like: */
jazmin_writer_rows(writer, NULL, "insert", piece, length, &error);
jazmin_writer_finish(writer, &done, &error);                                 /* [{"table": "", "rowCount": 500, ...}] */
jazmin_buffer_free(&done);
jazmin_writer_free(writer);
```

- **Rows go in as an Arrow IPC stream**, as they come out: its schema, then record batches. Give the bytes in pieces of
  any size; a piece need not end where a message ends. An Arrow column is written to the column of the same name.
- **Nothing is at the path until `jazmin_writer_finish`.** The file is written beside it under another name, flushed
  to storage, and then put in its place in one step. A file that was there stays as it was until then. If you free the
  writer first, or a call fails, nothing is left and the old file is untouched.
- **After an error from `jazmin_writer_rows` or `jazmin_writer_finish` the writer takes nothing more.** Free it.
- **Several tables:** give `{"tables": [{"name": "people", "columns": [...]}, ...]}` and name the table in
  `jazmin_writer_rows`. Give each table's rows together: once rows go to another table, the one before takes no more.
- **Memory:** about one chunk of rows, whatever the size of the file.
- **Keys:** `jazmin_generate("key", NULL, &out, &error)` makes a new file key. The key or the password is a parameter
  of `jazmin_create`, never part of the JSON.
- **Progress and stopping:** `jazmin_writer_on_progress(writer, callback, ctx, &error)` sets a
  `jazmin_progress` — `int (*)(void *ctx, const char *stage, uint64_t done, const uint64_t *total)` — on the writer
  handle (from `jazmin_create`, `jazmin_append` or `jazmin_update`). It is called as the write goes: `stage` is
  `"sort"`, `"write"` or `"indexes"`, and `total` is `NULL` when the rows to come are not known (a new file, an append).
  Set it before the first rows. Return non-zero to stop: the writing call gives `JAZMIN_VALIDATION`, a new file is not
  left at its path, and an appended or updated file is as it was. (The one-shot `jazmin_compact` takes a path, not a
  handle, so it reports no progress.)

## Add to a file

```c
jazmin_append("people.jzm", key, NULL, NULL, "{\"keyColumns\": [\"id\"], \"delete\": {\"country\": \"ZW\"}}", &writer, &error);
jazmin_writer_rows(writer, NULL, "insert", piece, length, &error);     /* new rows */
jazmin_writer_rows(writer, NULL, "upsert", other, other_length, &error); /* rows in place of those with their id */
jazmin_writer_finish(writer, &done, &error);   /* [{"table": "", "rowCount": ..., "inserted", "updated", "deleted", ...}] */
jazmin_buffer_free(&done);
jazmin_writer_free(writer);
```

- **The file is not written again:** the new rows go after its last version, which is quick however large it is.
  Deleted and replaced rows stay in the file, unread, until it is written again whole.
- **The file is locked** (a file `<path>.lock` beside it) from `jazmin_append` until `jazmin_writer_finish`, or
  until the writer is freed. Another append of it fails meanwhile with `JAZMIN_IO`.
- **Nothing changes until `jazmin_writer_finish`.** A writer that is freed first, or fails, leaves the file as it
  was.
- **The rows are held in memory until then.** Add very many rows in several appends.
- **One table at a time**, the first unless the options name one with `table`. The Arrow columns are the table's.
- `jazmin_writer_file` adds a stored file, and `removeFiles` takes some out. In a shared file the owner appends, and
  `grants` gives keys access, or more of it (not less: that takes an update).

## Several changes as one append (a transaction)

```c
jazmin_transaction *tx = NULL;
jazmin_begin_append("orders.jzm", key, NULL, NULL, "{\"keyColumns\": [\"id\"]}", &tx, &error);
jazmin_transaction_rows(tx, NULL, "insert", piece, length, &error);  /* a whole Arrow stream; one ordered call */
jazmin_transaction_rows(tx, NULL, "upsert", other, other_length, &error);
jazmin_transaction_delete(tx, NULL, "{\"country\": \"ZW\"}", &error);
jazmin_transaction_commit(tx, &done, &error);  /* one append, all or nothing; the JSON jazmin_writer_finish gives */
jazmin_buffer_free(&done);
jazmin_transaction_free(tx);
```

- **Several calls, one append.** Each `jazmin_transaction_rows` (Arrow), `jazmin_transaction_csv`,
  `jazmin_transaction_json`, `jazmin_transaction_xml` (as `"insert"` or `"upsert"`) and `jazmin_transaction_delete`
  adds **one ordered call**; the row data is whole in that one call. `jazmin_transaction_commit` writes them all as a
  single append (one pair of flushes), in the order they were added, each call's delete and upsert seeing the file as
  the earlier calls leave it.
- **No lock until commit.** Unlike `jazmin_append`, `jazmin_begin_append` opens no file and takes no lock: another
  writer may work on the file while the transaction collects. `jazmin_transaction_commit` takes the lock and gives it
  back; `jazmin_transaction_rollback` discards the calls; `jazmin_transaction_free` frees the handle (discarding an
  uncommitted one).
- **Parity, not a format change.** A committed batch is byte-for-byte a single `jazmin_append` of the merged rows.
- **A clash is refused.** A call that would see a row an earlier call adds (a delete matching it, an upsert with its
  key, or — in a `sortedBy` file — rows sorting before it) makes `jazmin_transaction_commit` return `JAZMIN_VALIDATION`
  with the file left as it was. A committed, failed or rolled-back handle refuses further calls.
- `jazmin_begin_append` takes `jazmin_append`'s options (without the rows). Both also take `"now"` (milliseconds since
  1970) to write a reproducible file, as the JavaScript and .NET `now` option does.

## Change a file

```c
jazmin_update("people.jzm", key, NULL, NULL,
    "{\"tables\": {\"\": {\"delete\": {\"country\": \"ZW\"},"
    "  \"set\": {\"active\": false}, \"where\": {\"score\": {\"lt\": 0}}}},"
    " \"metadata\": {\"checked\": true}}", &writer, &error);
jazmin_writer_rows(writer, "", "insert", piece, length, &error);   /* rows to add, if there are any */
jazmin_writer_finish(writer, &done, &error);   /* [{"table": "", "rowCount": ..., "inserted", "updated", "deleted"}] */
jazmin_buffer_free(&done);
jazmin_writer_free(writer);
```

An update writes the whole file again, so it does what an append cannot: it sets values in rows, changes the order
and the indexes, adds, removes and renames tables, takes a key's access away, and changes locks and masks. It also
leaves out the rows that appends deleted.

- **Each table's changes are under its name** in `tables`, `""` for a table with no name: `delete` (a filter),
  `set` with `where` (the rows that are set; `{}` for every row), `keyColumns` for rows given as `"upsert"`,
  `sortedBy`, `indexes` (`{"name": ["sorted", "trigram"]}`, an empty list for none), `columns` (lists and objects
  given new fields), and `masks` (`{"card": {"lock": "pay", "show": {"last": 4}}, "iban": null}`: null takes a mask
  away, as `"unmask": ["iban"]` does).
- **A value in `set`** is as a filter has it: a decimal as text (`"12.50"`), an int as a number or as text, a
  datetime as ISO 8601 text with `Z` or an offset, binary as Base64, a list as a list and an object by its fields.
- **Rows** are given with `jazmin_writer_rows` for any table of the file, by the name it has before the update, and
  to insert for the tables that `addTables` adds, in any order.
- **For the file:** `addTables`, `removeTables`, `renameTables` (`{"people": "staff"}`), `links`, `metadata`,
  `removeFiles`, `package`, `addShapes`, `removeShapes`, `codec`, `level`, `chunkRows`, `chunkBytes`,
  `compactIndexes`. `jazmin_writer_file` adds a stored file.
- **In a shared file,** which its owner updates: `grants` (a grant of a key the file has takes that grant's place),
  `revoke` (access keys, each by the name it has among the secrets: they open nothing of the new version),
  `locks` (one with the id of a lock the file has gives it a new password or token; `"online": true` keeps the
  token it has) and `removeLocks`.
- **The file is locked** from `jazmin_update` until `jazmin_writer_finish`, or until the writer is freed, as for an
  append. The new version is written beside the file and put in its place at the end: until then, and if the update
  fails or is given up, the file is as it was.
- **The rows that are given are held in memory until then.**

## Change files

Someone who holds a key to a file, and may not write it, sends back what they want changed as a **change file**: a
small file that the file's owner applies. The file's document says what may change: its settings (`package`) have
`"edit": {"key": ["id"], "columns": ["status", "note"], "add": true, "delete": true}`, with `"table"` in a file of
several tables.

```c
/* The sender, with the file open: */
jazmin_write_changes(reader,
    "{\"update\": [{\"id\": 7, \"status\": \"closed\"}], \"add\": [{\"id\": 9, \"status\": \"new\"}], \"delete\": [{\"id\": 3}]}",
    NULL, NULL, &change, &error);          /* change.data, change.len: the change file, to send */

/* The owner, with the file's path: */
jazmin_apply_changes("claims.jzm", change.data, change.len, owner_key, NULL, NULL, &done, &error);
/* {"sender": "cabf20c5598fe672", "fileChanged": false, "updated": 1, "added": 1, "deleted": 1,
    "conflicts": [], "refused": []} */
```

- **Rows are given by column name.** A row to update has its key and the columns that change; a row to add its key
  and the columns it sets; a row to delete its key alone. Values are as filters have them: a `decimal` as text, an
  `int` as a number or as text, a `datetime` as ISO 8601 text, `binary` as Base64.
- **`jazmin_write_changes` checks what the sender can:** what the document and the key's own limit allow, that the
  rows are there, and the values' types. A message names a row by the key that was given for it.
- **The key to seal with:** a file with a key or a password is given it again (`key` or `password`). A file shared
  with access keys takes NULL for both: the reader was opened with the sender's access key, and the change file is
  sealed so that only the owner opens it.
- **A conflict is a change that was held, not applied:** the row changed since the sender's copy (`"kind":
  "changed"`, with `"columns": [{"name", "before", "wanted", "now"}]`), an added row's key is there already
  (`"exists"`), or the row is gone (`"missing"`). `"refused"` are changes that the document or the sender's grant
  does not allow, each with a `"reason"`. The other changes are written. Values in the result are as an export to
  JSON gives them, so a `decimal` is a number there.
- **Options for applying:** `"overwrite": true` applies the held changes too; `"dryRun": true` says what would be
  done and writes nothing; `"keyId"` names the sender when it is known; `"receivedAt"` (milliseconds since 1970)
  is when the change file arrived, for a sender whose grant ends.
- **A shared file takes change files with its owner key only.** `"sender"` is the access key id of the grant the
  change file came from, and a change outside that grant's rows, columns or limit is refused.
- **The file is locked** while a change file is applied, as for an append. A dry run takes no lock.

## Share a file

A file shared with access keys is written with its owner key, and `access` in the options. Each access key reads the
rows and columns of its grant, and nothing else.

```c
jazmin_secrets *secrets;
jazmin_buffer doctor;

jazmin_generate("accessKey", owner_key, &doctor, &error);            /* made with the file's owner key */
jazmin_secrets_new(&secrets, &error);
jazmin_secrets_set(secrets, "doctor", (const char *)doctor.data, &error);
jazmin_secrets_set(secrets, "contract password", password, &error);

jazmin_create("ward.jzm", owner_key, NULL, secrets,
    "{\"columns\": [...],"
    " \"access\": {\"partitionBy\": \"ward\", \"columnGroups\": {\"pay\": [\"salary\"]},"
    "            \"grants\": [{\"key\": \"doctor\", \"rows\": [\"W1\", \"W2\"], \"columns\": [\"*\"]}]},"
    " \"locks\": [{\"id\": \"contract\", \"password\": \"contract password\"}]}",
    &writer, &error);
jazmin_secrets_free(secrets);                                         /* the writer copied what it needs */

jazmin_writer_file(writer, "{\"path\": \"contract.pdf\", \"lock\": \"contract\"}", NULL, 0, "contract.pdf", &error);
```

- **No key, password or token goes in the JSON**, which is what programs log. Put each in a `jazmin_secrets` under a
  name of your choice, and give the name: in a grant's `key` and `unlockToken`, and a lock's `password` and
  `unlockToken`. A name that is not among the secrets is refused, and the message does not repeat it.
- **Grants:** `rows` (partitions), `columns` (column groups; `*` is the columns in no group) and `files` (file
  groups) are `"*"` or a list. `expires` is in milliseconds since 1970. `unlockToken` makes the grant an online one.
  `edit` (`{"columns", "add", "delete"}`) narrows what the key may send back.
- **Masked columns:** a column's `"mask": {"lock": "pay", "show": {"last": 4}}` shows it masked to the keys granted
  its group `mask.<column>`, until they open the lock. `rows` (a filter) masks only some rows.
- **Stored files:** `jazmin_writer_file` takes the bytes, or the path of a file on disk, which is read a block at a
  time. One that is refused is not stored, and the writer goes on.
- **Rows that come with their partitions mixed:** give `"regroup": true`, or each change of partition starts a chunk.
- `package` (the document's settings) and `shapes` (saved export shapes) are as `jazmin_describe` gives them.
- `jazmin_describe(reader, "access", ...)` says how a file is shared with access keys, or `null` for a file that is
  not. With the owner key it lists every grant by its key's id (16 hexadecimal digits), never by its key, with its
  rows, column groups, label, kind, expiry, file groups and limit: a program can check a grant or a revocation it
  has made. With an access key it says what that key is. What is the same for every table is given once, and each
  table's partition column and column groups under `tables`. The header has every member.

## New keys for a file

For when a key may be known to someone who should not have it. Both write the file again; only the new keys open the
result, and if anything fails the file is as it was.

```c
/* A file with a key or a password: another key, or a password (one of the two; the other is NULL). */
jazmin_rotate_key("pay.jzm", old_key, NULL, new_key, NULL, NULL, &answer, &error);          /* {"bytes": 4096} */
jazmin_rotate_key("pay.jzm", NULL, "old one", NULL, "new one", "{\"kdfIterations\": 600000}", &answer, &error);

/* A shared file: a new owner key (NULL: one is made), and a new access key for every grant. */
jazmin_secrets *made;
jazmin_secrets_new(&made, &error);                                    /* empty: the new keys are put in it */
jazmin_rotate_owner_key("ward.jzm", owner_key, NULL, made, &answer, &error);
/* {"ownerKey":"ownerKey","accessKeys":[{"previous":"47267c6d20042e72","keyId":"2ef46cd6f76d996e",
 *   "key":"accessKey.0","label":"Doctor","mode":"offline"}]} */
jazmin_secrets_get(made, "ownerKey", &secret, &error);                /* "jzk1-...": keep it */
jazmin_secrets_get(made, "accessKey.0", &secret, &error);             /* "jza1-...": for whoever had the key "previous" names */
jazmin_secrets_free(made);
```

- **No key is in the answer.** As everywhere in this interface, the JSON has names and the secrets are apart: the
  new owner key, each grant's new access key and each online grant's new unlock token are put in `made`, and the
  answer says under which name. `jazmin_secrets_get` reads one. The answer itself can be logged.
- **`made` is the only record of the new keys.** Read them before you free it. It must be empty when you give it:
  a set that holds anything is refused before the file is touched.
- **Whose key is whose:** `previous` is the id of the key a grant had, as `jazmin_describe(reader, "access", ...)`
  lists it for the owner. Each grant keeps its rows, column groups, file groups, label, expiry and limit. A grant
  whose time has passed is left out, as an update leaves it out.
- **The old keys open nothing of the new version:** not the old owner key, an old access key or an old unlock
  token. Anyone who has a copy of the old version can still read that copy with the old key.
- **Each refuses the other's kind of file**, and says which to use. A file with no key has none to change.

A whole program: [examples/rotate.c](examples/rotate.c).

## CSV

For a program with no Arrow library, or with CSV files to bring in: a table's rows as CSV text, and rows for a table
from CSV text. Both go a piece at a time, so the text is never held whole.

```c
/* Out: read as an Arrow stream is. Each piece is whole records, and the pieces one after another are the text. */
jazmin_export_csv(reader, NULL, "{\"filter\": {\"country\": \"ZA\"}, \"select\": [\"id\", \"name\"]}", NULL, &stream, &error);
while (jazmin_stream_next(stream, &piece, &error) == JAZMIN_OK && piece.len > 0) {
    fwrite(piece.data, 1, piece.len, out);
    jazmin_buffer_free(&piece);
}
jazmin_stream_free(stream);

/* In: the columns the text makes, a new file with them, and then the text, cut wherever you like. */
jazmin_csv_columns(NULL, 0, "rows.csv", NULL, &columns, &error);        /* or the text itself: data and len */
snprintf(options, sizeof options, "{\"columns\": %s}", (const char *)columns.data);
jazmin_buffer_free(&columns);
jazmin_create("rows.jzm", NULL, NULL, NULL, options, &writer, &error);
while ((length = fread(block, 1, sizeof block, in)) > 0) {
    jazmin_writer_csv(writer, NULL, "insert", block, length, NULL, &error);
}
jazmin_writer_csv(writer, NULL, "insert", NULL, 0, NULL, &error);       /* the text has ended */
jazmin_writer_finish(writer, &done, &error);
```

- **The text** is RFC 4180 in UTF-8, as every JAZMIN library reads and writes it (spec 10.2). The first record is the
  header. An empty field is null and `""` is the empty text. A datetime is ISO 8601 in UTC, binary is Base64, and a
  `json`, list or object value is its JSON text.
- **Out:** the query is `jazmin_query`'s, without `masked` and `reveal`, which are options here. The options are
  `{"delimiter": ";", "newline": "\n"}`: one character, and `"\r\n"` (when not given), `"\n"` or `"\r"`. A masked
  column is one column, as viewers show it: with its values once its lock is open, else with what its mask shows.
  `"reveal": false` (or a list of columns) keeps what the mask shows, and `"masked": "raw"` gives the columns as
  the file stores them.
- **In, the columns:** `jazmin_csv_columns` reads the whole text, from memory or from a file a block at a time, and
  gives the columns as JSON. A column is an int, a float or a bool when every value in it is one, and else a
  string; `{"inferTypes": false}` makes each a string, which keeps a value such as `0042`. Change them before
  `jazmin_create` if you like: a decimal, a datetime, an index.
- **In, the rows:** the header names the table's columns, in any order. A column it leaves out is null, and a name
  the table does not have, or one that is there twice, is refused. Each value is read as its column's type, so text
  from `jazmin_export_csv` goes back in with its decimals, dates and bytes. List and object columns are not read
  from CSV.
- **CSV has no mark for its end, so you say it:** a call with `data` NULL and `len` 0. While a text is open the
  file is not finished and no other rows are taken. Text with no header (text of no bytes, too) is refused.
- **In, from JSON** (spec 10.1): `jazmin_json_columns` works the columns out from JSON — an array of objects, JSON
  Lines, or a single object — and `jazmin_writer_json` takes the rows, like `jazmin_writer_xml`: whole as `data` and
  `len`, or **streamed from a file path** a block at a time (`from_path`, `data` NULL and `len` 0), so a file of any
  size is read with bounded memory. A member is a column by its name, read as the column's type; a member that is no
  column is left out, a column an object leaves out is null. `{"detectDates": true}` to `jazmin_json_columns` reads an
  ISO 8601 string as a datetime; a document whose bytes are not UTF-8 is refused.
- **In, from XML** (spec 10.3): `jazmin_xml_columns` works the columns out from the canonical tabular shape
  (`<jazmin><row><name>Ann</name>…</row></jazmin>`), and `jazmin_writer_xml` takes the rows — whole as `data` and
  `len`, or **streamed from a file path** a block at a time (`from_path`, `data` NULL and `len` 0), so a file of any
  size is read with bounded memory. Each element names a column; `{"inferTypes": false}` keeps every column text; an
  element that is no column is left out, a column no row has is null; a DOCTYPE, non-well-formed XML and non-UTF-8
  bytes are refused. List and object columns are not read from XML.
- `"upsert"` in place of `"insert"` upserts by the key columns, in an append and an update, as for Arrow rows.
  After an error from the text the writer takes nothing more: free it.

A whole program: [examples/csv.c](examples/csv.c) turns a CSV file into a JAZMIN file, and back.

## How it is tested

CI builds the library on Linux, Windows and macOS, and on each:

- [tests/conformance.py](tests/conformance.py) runs every reading level of the
  [conformance suite](../../spec/conformance/README.md) through the built library (733 cases), and its `write` level
  (29 cases, files written with no key, with a key or a password, and with stored files): pyarrow reads the rows, and
  makes those to write, which are given in pieces cut at every byte in some cases. On Linux the JavaScript and .NET
  libraries then read the files it wrote (CI job "Core writes, JavaScript and .NET read").
- [tests/every_function.c](tests/every_function.c) calls every function, compiled as C11 and as C++17 with warnings as
  errors. On Linux it also runs under valgrind, a writer that is given up half-way included.
- `cargo test --package jazmin-c` gives each function what it must refuse (NULL, text that is not UTF-8, options that
  are wrong), and uses one reader from several threads while a lock is opened. For writing: streams cut at every
  place, a file given up or failed at each step (the file that was there is the same byte for byte, and nothing is
  beside it), and options that hold what looks like a secret (no message repeats a value). Shared files are read
  back with each key: what its grant gives and no more, masks and locks before and after they are opened, an online
  grant with and without its token, a grant that had expired.
- The suite's `sequences` level (100 cases) runs through the library whole: each shared file is written with its
  grants and limits, then changed step by step (appends, updates, change files made with a key and applied by the
  owner, each also as a dry run first), and every check is made, what a key may send back included. Stored files are
  carried through the changes and added, replaced and removed by appends and updates, with their file groups and
  locks; a file with a key or a password gains its first file this way too. The runner itself makes a lock file
  beside a file, as another writer would, and checks that an append, an update or an applied change is then refused
  with nothing changed and the lock untouched (spec 11.2). An append that gives an object column a new field is checked
  there too.
- Appends in `cargo test`: the two streams (insert and upsert) cut every 5 bytes and given in turn; the file's lock
  held and given back; an append given up, or failed at each step, leaves the file the same byte for byte.
- Updates in `cargo test`: every option, with what the file reads afterwards; values set in every column type, and in
  lists and objects with a new field; a shared file whose owner revokes a key, grants another, changes a lock's
  password and a column's mask, and takes both away; the lock held against updates and appends; an update given up
  or failed leaves the file the same byte for byte; 42 options that are wrong, each refused with its own message.
- CSV: `conformance.py` runs the shared CSV vectors ([csv.json](../../spec/conformance/csv.json)): its 161 texts
  and its 109 files of bytes (94 of them not UTF-8, which are refused) are each read whole and again 1, 2, 3 or 7
  bytes at a time, and its 8 exports are written. In `cargo test`: a file's
  CSV given back cut every 1, 2, 3, 7, 4096 and 70,000 bytes, which makes the same file; texts one after another,
  and between Arrow streams; a masked column in each way; text that is wrong, has no header or was not ended (the
  writer then takes nothing more, and no file is left); CSV rows inserted and upserted in an append and an update.
  CI builds and runs [examples/csv.c](examples/csv.c) on each system. On Linux and macOS it goes from a file to CSV,
  back to a file and to CSV again, which must be the same text, and text that is not CSV must leave no file.
- New keys: `conformance.py` gives copies of the suite's test files new keys through the built library: each of the
  26 with a key or a password is written under another key, under a password and under the first again, and each of
  the 25 shared ones under a new owner key. The rows each key read before, its new key reads after (73 grants are
  followed from old key to new by `previous`); the owner's list has each grant as it was under its new key's id;
  and the old keys open nothing. In `cargo test`: a grant's limit, expiry, online token and columns after a new
  owner key; a set of secrets that is not empty, and every argument that is wrong, refused with the file the same
  byte for byte and no secret in a message. CI builds and runs [examples/rotate.c](examples/rotate.c) on Linux and
  macOS, on the file that `share` wrote: the new access key reads its 80 rows, and the old keys nothing.
- Change files in `cargo test`: one made and applied to a file with a password, with lists and objects; changes
  held because the owner changed the row meanwhile, with the values seen, wanted and there now in every column type;
  applied again, overwritten, and as a dry run; a shared file's sender named, a key that is not the owner's refused,
  and a change file that arrives after its sender's grant ended; what is wrong with the changes or the options, each
  refused with the file the same byte for byte.

The `unsafe` code is in this crate only, in [src/lib.rs](src/lib.rs): it checks the pointers it is given and calls the
core, which forbids `unsafe`.

cbindgen 0.29.4 makes the header from `src/lib.rs`, and CI checks that it is up to date:

```bash
cargo install cbindgen --version 0.29.4 --locked
cbindgen --config cbindgen.toml --output include/jazmin.h      # in rust/jazmin-c
```

## Speed and memory

200,000 rows of nine columns ([rust/bench/make-file.mjs](../bench/make-file.mjs)), opened and read whole as an Arrow
stream of 22.2 MB, on Linux in Docker, 10 runs each, after the process's start:

| | Time | Most memory |
|---|---|---|
| C, a piece at a time ([rust/bench/c-stream.c](../bench/c-stream.c)) | 121 to 130 ms | 7.5 to 7.7 MB |
| Python, `to_arrow_ipc()`, the whole stream at once | 116 to 183 ms | 49.1 to 50.8 MB |

Writing: 1,000,000 rows of three columns (an int, a string, a float) from an Arrow stream of 28.0 MB in a file, read 64
KiB at a time, to a file of 2.8 MB; the same place, 5 runs each. The memory is what the write added to the process.

| | Time | Memory added |
|---|---|---|
| C, `jazmin_writer_rows` a piece at a time | 321 to 333 ms | 3.2 to 3.3 MB |
| Python, `jazmin.write` of a pyarrow reader of the same stream | 375 to 414 ms | 10.7 to 11.4 MB |

Both write the same file, byte for byte in size.

Appending 100,000 such rows (an Arrow stream of 2.8 MB) to that file of 1,000,000: C 89 to 107 ms, Python 128 to 160
ms, 5 runs each. The rows are held until the end: 51.6 MB through C, 58.7 to 59.0 MB through Python.

Updating that file of 1,000,000 rows (100,000 rows deleted by a filter, a value set in 900, and the same 100,000 rows
added): C 403 to 413 ms and 21.2 to 21.4 MB, Python (`jazmin.update`) 451 to 506 ms and 28.2 to 28.7 MB, 5 runs
each. Both write a file of the same size.

A change file for that file of 1,000,000 rows (10,000 rows' values updated, 1,000 rows deleted, 1,000 added, given as
0.7 MB of JSON): made in 94 to 101 ms through C and 98 to 106 ms through Python, and applied in 237 to 244 ms and 249
to 264 ms, 5 runs each. The two steps added 17.4 to 17.6 MB through C. Through Python they added 14.4 to 14.6 MB,
which leaves out the changes themselves: Python had them as objects before the measurement began.

CSV: 500,000 rows of six columns as 29.0 MB of CSV text (one record in seven has a quoted field with quotes and a
line end inside), made into a file of 4.3 MB and written as CSV again; the same place, three processes of 5 runs each
([rust/bench/c-csv.c](../bench/c-csv.c)). "From CSV" works out the columns and then reads the rows, so the text is
read twice.

| | From CSV | To CSV | Memory |
|---|---|---|---|
| C, 64 KiB at a time | 469 to 520 ms | 206 to 220 ms | the process grew by 4.8 MB from CSV, and by 6.7 to 6.8 MB in all with to CSV after it |
| Python, `import_csv_file` and `to_csv` to a file | 484 to 578 ms | 233 to 335 ms | 3.6 to 3.8 MB added from CSV, 4.5 MB to CSV, each in a process of its own |

Both give the same CSV text, and files of the same size.

New keys: a file of 1,000,000 rows of four columns (an int, two strings, a float), 7.1 MB with a key, and 6.5 MB
shared with 50 access keys, ten of them online; the same place, three processes of 5 runs each, each run from the
keys of the run before ([rust/bench/c-rotate.c](../bench/c-rotate.c)).

| | Another key | A new owner key, and 50 new access keys | Memory |
|---|---|---|---|
| C | 505 to 536 ms | 516 to 550 ms | the process grew by 6.1 MB for another key, and by 7.4 to 7.5 MB for a new owner key |
| Python, `rotate_key` and `rotate_owner_key` | 552 to 623 ms | 524 to 673 ms | 5.0 to 5.2 MB added, and 6.8 to 7.1 MB |

The core writes the whole file again for both, so the time is that of an update of all its rows (TASKS H-79).
