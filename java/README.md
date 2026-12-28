# JAZMIN for Java

Reads and writes JAZMIN files from Java by calling the C interface on the Rust core ([rust/jazmin-c](../rust/jazmin-c/README.md)).
No Java code knows the file format, so Java reads and writes exactly what Python and C do, and passes the same
conformance suite. The design is in [docs/design/java.md](../docs/design/java.md).

It is on Maven Central as `za.co.smithsoft:jazmin` (since 0.1.0). Until 1.0 a method may still change between
versions.

```xml
<dependency>
  <groupId>za.co.smithsoft</groupId>
  <artifactId>jazmin</artifactId>
  <version>0.2.0</version>
</dependency>
```

Gradle: `implementation("za.co.smithsoft:jazmin:0.2.0")`. You can also build everything from the repository.

## What you need

- Java 22 or later (it uses `java.lang.foreign`). It is tested on Java 22 and Java 25.
- No other library. Apache Arrow is used by the tests only.

Start Java with `--enable-native-access=ALL-UNNAMED` (Java warns without it; as a module the library is
`za.co.smithsoft.jazmin`).

### With the jar

With the jar from Maven Central (`jazmin-0.2.0.jar`) on the class path:

```bash
java --enable-native-access=ALL-UNNAMED -cp jazmin-0.2.0.jar examples/Quickstart.java ../spec/fixtures
```

The jar (13.6 MB) has the C library for five systems inside, and nothing has to be installed or named:

| System | Built for |
|---|---|
| Linux, x86-64 and arm64 | glibc 2.28 or later (Debian 10, Ubuntu 18.10, RHEL 8 and later) |
| macOS, arm64 and x86-64 | |
| Windows, x86-64 | |

On first use the library copies the C library for the system to a new folder of the temporary folder
(`java.io.tmpdir`), loads it and removes the copy. That takes about 40 ms, once for a program: asking for the
version first took 120 to 136 ms from the jar and 79 to 89 ms with a named library (Linux, 10 programs each).

- The new folder (`jazmin-native-…`) has a name that cannot be known before, and on Linux and macOS only the user
  can read or write it, so no other user can put a library of their own where it is loaded from. On Windows the
  temporary folder is the user's own.
- On Linux and macOS the copy is removed as soon as it is loaded. Windows does not let go of a loaded library's
  file: the copy (7 MB) stays while the program runs, and a later program removes copies older than ten minutes.
  Only a folder of that name, and in it only the library's file, is ever removed.
- On another system (Alpine Linux, which has another C library; Windows on arm64), or where the temporary folder
  may not hold programs, the message says so. Name another folder with `-Djava.io.tmpdir=...`, or build the C
  library and name it with `-Djazmin.library=...`, which is always used when it is given.

### From the repository

Build the C library: `cd rust && cargo build --release --package jazmin-c` (`target/release/libjazmin_c.so`,
`jazmin_c.dll` or `libjazmin_c.dylib`), and name it with the system property `jazmin.library`:

```bash
cd java
mvn -q compile
java --enable-native-access=ALL-UNNAMED -Djazmin.library=../rust/target/release/libjazmin_c.so \
     -cp target/classes examples/Quickstart.java
```

## Reading

```java
import za.co.smithsoft.jazmin.*;

try (JazminReader reader = Jazmin.open(Path.of("people.jzm"), OpenOptions.key("jzk1-..."))) {
    Table table = reader.describe().tables().get(0);          // columns, row count, indexes
    long count = reader.count(Filter.json("{\"country\": \"ZA\"}"));
    String json = reader.export("{\"$rows\": {\"id\": \"id\", \"name\": \"name\"}}");   // rows as JSON text
    try (RowStream rows = reader.query(new Query().filter("{\"country\": \"ZA\"}").select("id", "name").limit(10))) {
        // an Arrow IPC stream, a piece at a time: for Apache Arrow's ArrowStreamReader
    }
}
```

| Call | What it gives |
|---|---|
| `Jazmin.open(path or bytes[, OpenOptions])` | A `JazminReader`. The options hold the key, the password, the unlock token, the time to check expiry at, and where a key's last use is recorded |
| `describe()` | Tables, columns, sort orders, indexes, links, metadata and when the file was written |
| `count([table,] filter)` | The number of rows a filter selects |
| `query(Query)` | The rows as an Arrow IPC stream (`RowStream`, an `InputStream`), read a piece at a time, so a large table does not have to fit in memory. A `select` names a column once: one that names a column twice is a `JazminValidationException`, as a name that is not a column is |
| `new Query().maskedAsOne()`, `revealMasked(false or names)` | For `query`: each masked column as one column, as viewers show it: a row's value where it is not masked or the lock is open, else what its mask shows (the column is then text). When not asked, masked columns come as the file stores them. Since 0.2.0 |
| `getRow([table,] row)` | One row by its number, as a small Arrow stream |
| `exportCsv([Query[, CsvOptions]])` | The rows as CSV text (`RowStream`), read a piece at a time: see "CSV" below. Since 0.2.0 |
| `export(shape[, ExportOptions])`, `exportSaved(name[, …])` | Rows as JSON or XML text in an export shape, given or saved in the file |
| `files()`, `readFile(path[, start, end])` | The stored files, and the bytes of one, or of a part of one |
| `locks()`, `unlock(lock, password, unlockToken)` | The locks, and opening one |
| `maskedColumns()`, `shapes()`, `packageSettings()` | Masked columns, saved shapes and the document's settings |
| `access()` | How a shared file is shared (`FileAccess`), or null. With the owner key: every grant by its key's id, never by its key, with its rows, column groups, label, expiry and limit. With an access key: its own id, what it opens, its expiry and its limit |
| `verify()`, `checkLinks(limit)` | A check of the whole file, and of the links between tables |
| `Jazmin.verifyPublisher(path[, PublisherOptions])` | Who published a file, and that it has not changed |
| `describeJson(what)` | Any of the descriptions as the JSON text the C library gives |

Filters and shapes are JSON text, as in the user guide (sections 8 and 21). Text that is not JSON is refused with
`JazminValidationException` before the C library is asked. A key, a password or an unlock token is never put in
JSON, and no message or `toString()` repeats one.

## Writing

Rows are given as Arrow IPC data, which an Arrow library makes (Apache Arrow's `ArrowStreamWriter`, for one), or
which a reader gives (`reader.query()`). Nothing is done to a file until `finish()`: a writer that is closed
without it is given up, and a file that was there is as it was.

```java
List<ColumnSpec> columns = List.of(ColumnSpec.of("id", "int").nullable(false).index("sorted"), ColumnSpec.of("name", "string"));
try (JazminWriter writer = Jazmin.create(Path.of("people.jzm"), new CreateOptions().columns(columns).key(key))) {
    writer.rows(arrowStream);                 // an InputStream or bytes; all at once or a piece at a time
    Written done = writer.finish();
}
try (JazminWriter writer = Jazmin.append(path, new AppendOptions().key(key).keyColumns("id"))) {
    writer.rows(more).upsert(changed).finish();
}
UpdateOptions changes = new UpdateOptions().key(key)
        .table("", new TableChange().delete(Filter.json("{\"status\": \"spam\"}")).index("name", "sorted", "trigram"));
try (JazminWriter writer = Jazmin.update(path, changes)) {
    writer.finish();
}
```

| Call | What it does |
|---|---|
| `Jazmin.create(path, CreateOptions)` | A new file: one table (`columns`) or several (`tables`), with a key or a password, metadata, links, sort orders and indexes |
| `CreateOptions.partitionBy`, `columnGroup`, `grant(Grant)`, `shared()` | A file shared with access keys: which rows, columns and stored files each key opens, until when, online or not, and what it may send back |
| `CreateOptions.lock(LockSpec)`, `ColumnSpec.mask(Mask)`, `packageSettings`, `shape(ShapeSpec)` | Locks, masked columns, the document's settings and saved export shapes |
| `Jazmin.append(path, AppendOptions)` | Rows added after the file's last version, without writing it again: inserts, upserts by key columns, deletes, new grants, new fields in list and object columns |
| `Jazmin.update(path, UpdateOptions)` | The file written again with changes: per table (`TableChange`: delete, set where, upsert, order, indexes, masks), tables added, removed and renamed, files, settings, shapes, grants given and revoked, locks |
| `JazminWriter.rows`, `upsert`, `file(FileSpec, bytes or path)`, `finish()` | Rows for a table, stored files, and the work itself; `finish()` gives `Written`: the rows each table has, and those inserted, updated and deleted |
| `JazminWriter.onProgress(ProgressListener)` | How far a long write has got, as `Progress(stage, done, total)` after each step; throw from the listener to stop the write and leave the file as it was |
| `reader.writeChanges(Changes)`, `Jazmin.applyChanges(path, changeFile, ApplyOptions)` | A change file made by the holder of a key, and applied by the file's owner: `Applied` has the rows changed, the changes held and those refused |
| `Jazmin.newKey()`, `newAccessKey(ownerKey)`, `newUnlockToken()`, `newFileUnlockToken()` | New secrets |
| `Jazmin.rotateKey(path, RotateOptions)`, `Jazmin.rotateOwnerKey(path, ownerKey[, newOwnerKey])` | A file under another key or password, and a shared file under a new owner key: see "New keys for a file" below. Since 0.2.0 |
| `Jazmin.arrowColumns(arrowBytes)` | The columns of a table made for Arrow data, from the start of its stream |
| `Jazmin.csvColumns(bytes or path[, CsvOptions])`, `JazminWriter.csv`, `upsertCsv` | The columns of a table made for CSV text, and rows from CSV text: see "CSV" below. Since 0.2.0 |
| `Jazmin.jsonColumns(bytes or path[, JsonOptions])`, `JazminWriter.json`, `upsertJson` | The columns of a table made for JSON, and rows from JSON (bytes, a stream, or a file streamed a block at a time): see "JSON" below |
| `Jazmin.xmlColumns(bytes or path[, XmlOptions])`, `JazminWriter.xml`, `upsertXml` | The columns of a table made for the canonical tabular XML, and rows from it (a file streamed a block at a time): see "XML" below |

A `Grant` must say what its key opens: `rows(...)` or `allRows()`, and `columns(...)` or `allColumns()`. One that
does not is refused with `JazminValidationException` before anything is written, so that no key is given the whole
file because a call was left out. Stored files are opened only with `files(...)` or `allFiles()`.

Every option is a method of a Java class; no caller writes JSON for options. Keys, passwords and tokens are given to
the options as text, and the library hands each to the C library apart from the options' JSON: none is ever in it,
in a message or in a `toString()`. A writer is for one thread at a time. While an append or an update is open the
file's lock (`people.jzm.lock`) is held, and another writer of the same file is refused.

A runnable tour is [examples/Write.java](examples/Write.java). It needs no Arrow library: its rows come from a file
that is read. To make Arrow data from values of your own, see
[ArrowData.java](src/test/java/za/co/smithsoft/jazmin/ArrowData.java) in the tests, which uses Apache Arrow.

## CSV

Since 0.2.0. Rows out as CSV text and in from it, as every JAZMIN library reads and
writes it (user guide, section 11), a piece at a time, so that a file of any size is never held. No Arrow library is
needed.

```java
try (RowStream csv = reader.exportCsv(new Query().filter("{\"country\": \"ZA\"}").select("id", "name"));
        OutputStream out = Files.newOutputStream(Path.of("za.csv"))) {
    csv.transferTo(out);
}
List<ColumnSpec> columns = Jazmin.csvColumns(Path.of("rows.csv"));          // worked out from every record
try (JazminWriter writer = Jazmin.create(Path.of("rows.jzm"), new CreateOptions().columns(columns));
        InputStream text = Files.newInputStream(Path.of("rows.csv"))) {
    writer.csv(text).finish();
}
```

| Call | What it does |
|---|---|
| `reader.exportCsv()`, `exportCsv(Query)`, `exportCsv(Query, CsvOptions)` | The rows a query selects as CSV text: the header, then a record for each row. A null is an empty field and the empty text is `""` |
| `Jazmin.csvColumns(bytes)`, `csvColumns(path)`, each also with `CsvOptions` | The columns CSV text makes: an int, a float or a bool when every value is one, else a string. A file on disk is read a block at a time |
| `writer.csv(bytes or InputStream)`, `csv(table, bytes or InputStream, CsvOptions)` | Rows for a table from one whole CSV text. Its header names the table's columns, in any order; a column it leaves out is null, and each value is read as its column's type |
| `writer.upsertCsv(table, bytes or InputStream, CsvOptions)` | The same, upserted by the key columns, in an append and an update |
| `CsvOptions.delimiter(char)`, `inferTypes(boolean)`, `newline(String)` | Another delimiter (in and out); every column a string, which keeps a value such as `0042` (for `csvColumns`); the line end written (`"\r\n"` when not given, `"\n"` or `"\r"`) |
| `CsvOptions.revealMasked(false or names)`, `maskedAsStored()` | A masked column is one column in the text, as viewers show it: with its values once its lock is open, else with what its mask shows. These keep what the mask shows, or give the columns as the file stores them |

Text that is refused (no header, a record with more fields than the header, a header name the table does not have or
one that is there twice, a value that is not of its column's type) is a `JazminValidationException`; the writer then
takes nothing more, and a new file is not left behind. List and object columns are not read from CSV.

## JSON

Rows in from JSON — an array of objects, JSON Lines (one object a line), or a single object (user guide, section 10.1)
— as every JAZMIN library reads it. Given whole as bytes or a stream, or streamed from a file path a block at a time
(like CSV and XML), so a file of any size is read with bounded memory. No Arrow library is needed.

```java
List<ColumnSpec> columns = Jazmin.jsonColumns(Path.of("rows.json"));        // worked out from the objects
try (JazminWriter writer = Jazmin.create(Path.of("rows.jzm"), new CreateOptions().columns(columns))) {
    writer.json(Path.of("rows.json")).finish();                             // the file streamed a block at a time
}
```

| Call | What it does |
|---|---|
| `Jazmin.jsonColumns(bytes)`, `jsonColumns(path)`, each also with `JsonOptions` | The columns JSON makes: an int, a float, a bool or a string per value, a nested array or object as `json`, nullable when an object leaves the member out or gives it null. A file on disk is read a block at a time |
| `writer.json(bytes, InputStream or Path)`, `json(table, …)` | Rows for a table from JSON — bytes and a stream are given whole, a `Path` is streamed a block at a time. A member is a column by its name; a member that is no column is left out, and a column an object leaves out is null |
| `writer.upsertJson(table, bytes, InputStream or Path)` | The same, upserted by the key columns, in an append and an update |
| `JsonOptions.detectDates(boolean)` | Read a string that is an ISO 8601 datetime as a datetime column (for `jsonColumns`) |

A value that is not of its column's type is a `JazminValidationException` with its row and column, and JSON whose bytes
are not UTF-8 is refused; the writer then takes nothing more, and a new file is not left behind.

## XML

Rows in from the canonical tabular XML shape — a root element whose children are rows, each row's child elements the
fields of a row (`<jazmin><row><id>1</id><name>Ann</name></row></jazmin>`, user guide section 10.3) — as every JAZMIN
library reads it. A file on disk is read a block at a time, as CSV is, so a file of any size is read with bounded
memory. No XML library is needed.

```java
List<ColumnSpec> columns = Jazmin.xmlColumns(Path.of("rows.xml"));          // worked out from the rows, file streamed
try (JazminWriter writer = Jazmin.create(Path.of("rows.jzm"), new CreateOptions().columns(columns))) {
    writer.xml(Path.of("rows.xml")).finish();                               // the file streamed a block at a time
}
```

| Call | What it does |
|---|---|
| `Jazmin.xmlColumns(bytes)`, `xmlColumns(path)`, each also with `XmlOptions` | The columns XML makes: an int, a float, a bool or a string by a column's values, nullable when a row leaves the element out or gives it empty. A file on disk is read a block at a time |
| `writer.xml(bytes or InputStream)`, `xml(path)`, `xml(table, …)` | Rows for a table from XML. An element is a column by its name; an element that is no column is left out, and a column a row leaves out is null. A file (`path`) is streamed a block at a time; bytes and a stream are held |
| `writer.upsertXml(table, bytes, InputStream or path)` | The same, upserted by the key columns, in an append and an update |
| `XmlOptions.inferTypes(boolean)` | false keeps every column a string, so a value like `0042` is kept as its text (for `xmlColumns`) |

A value that is not of its column's type is a `JazminValidationException`, and XML that is not well formed, has a
DOCTYPE, or whose bytes are not UTF-8 is refused; the writer then takes nothing more, and a new file is not left behind.

## New keys for a file

Since 0.2.0. For when a key may be known to someone who should not have it.

```java
long bytes = Jazmin.rotateKey(path, new RotateOptions().key(oldKey).newKey(Jazmin.newKey()));
Jazmin.rotateKey(path, new RotateOptions().password("old one").newPassword("new one"));

OwnerKeyRotation rotated = Jazmin.rotateOwnerKey(path, oldOwnerKey);     // a shared file
store(rotated.ownerKey());
for (RotatedAccessKey key : rotated.accessKeys()) {
    send(key.label(), key.key(), key.unlockToken());                     // key.previous(): the id of the key it replaces
}
```

| Call | What it does |
|---|---|
| `Jazmin.rotateKey(path, RotateOptions)` | Writes the file again under `newKey` or `newPassword` (one of the two; `kdfIterations` for a password). `key` or `password` is what opens it now. Only the new one opens the result; it gives the new file's size |
| `Jazmin.rotateOwnerKey(path, ownerKey)`, `rotateOwnerKey(path, ownerKey, newOwnerKey)` | A file shared with access keys under a new owner key, made here or your own. Every grant gets a new access key, and an online grant a new unlock token; each grant keeps its rows, columns, file groups, label, expiry and limit. A grant whose time has passed is left out |
| `OwnerKeyRotation.ownerKey()`, `accessKeys()` | The new owner key, and for each grant a `RotatedAccessKey`: `previous()` (the id of the key it had, as `reader.access()` lists it), `keyId()`, `key()`, `label()`, `online()`, `expires()`, `unlockToken()` |

- The answer of `rotateOwnerKey` is the only record of the new keys: keep the owner key, and hand each person
  theirs. Its `toString()` has the key ids and labels and no key or token, so it can be logged.
- The old key, and a shared file's old access keys and unlock tokens, open nothing of the new version. Anyone who
  has a copy of the old version can still read that copy with the old key.
- Each of the two refuses the other's kind of file, and says which to use. A file with no key has none to change.
- If anything fails, the file is as it was. While it is written the file's lock is held, as for an update.

## Closing, threads and errors

- `JazminReader`, `RowStream` and `JazminWriter` are `AutoCloseable`. Close them (try-with-resources); one that is
  never closed is freed when Java collects it, and a writer is then given up. Closing twice is fine. A call on a
  closed reader or writer throws `IllegalStateException`.
- One reader can be used by several threads at once. A stream of rows is read by one thread at a time. A stream
  can be read after its reader is closed.
- Errors are `JazminException` (unchecked) and its kinds: `JazminFormatException`, `JazminKeyException` (with
  `JazminUnlockRequiredException`, `JazminAccessExpiredException` and `JazminFileLockedException`),
  `JazminValidationException` and `JazminUnsupportedException`. A file that cannot be read from disk is an
  `IOException`.
- A C library of another interface version is refused when it is loaded, with a message that names both versions.

## How the jar is built

The workflow [java-package.yml](../.github/workflows/java-package.yml) builds the C library on each of the five
systems (on Linux in an image with glibc 2.28, and it checks that no later one is asked for), puts the five files in
`java/natives/` and runs `mvn package`, which puts them in the jar at `za/co/smithsoft/jazmin/native/<system>/`.
It checks that the library inside is the one that is given out, without the function for the test certificates, and
prints the SHA-256 of each. Then both examples run from the jar alone on each system, with Java 25, and with Java 22
on Linux and Windows. `mvn package` also builds the sources jar and the Javadoc jar that Maven Central asks for, and fails on a broken
link or broken markup in a comment. To do the same by hand for one system, put its library in `java/natives/<system>/` (the
folder is not in git) and run `mvn package -DskipTests`.

## Speed and memory

200,000 rows of nine columns ([rust/bench/make-file.mjs](../rust/bench/make-file.mjs)), opened and read whole as an
Arrow stream of 22.2 MB, on Linux in Docker, 10 runs each in one process:

| | Time | Most memory of the process |
|---|---|---|
| C, a piece at a time ([rust/bench/c-stream.c](../rust/bench/c-stream.c)) | 195 to 252 ms | 8.4 to 9.0 MB more than at its start |
| Java 25, `RowStream` read 64 KiB at a time ([bench/Stream.java](bench/Stream.java)) | 214 to 255 ms | 142 to 161 MB, of which 117 to 134 MB before the first read (the Java machine) |
| Python, `to_arrow_ipc()`, the whole stream at once | 168 to 326 ms | 64.6 to 69.9 MB |

A piece of the stream is copied once, from the C library's memory into the caller's array. An earlier form copied it
twice, through a Java array per piece: the same time, but the process grew to 331 to 349 MB over the ten reads.

Writing: 1,000,000 rows of three columns (an int, a string, a float) from an Arrow stream of 28.0 MB in a file, read
64 KiB at a time, to a file of 2.8 MB; the same place, 5 runs each (Java: three processes of 5 runs).

| | Time | Most memory of the process |
|---|---|---|
| C, `jazmin_writer_rows` a piece at a time | 443 to 466 ms | 16.3 to 16.6 MB (12.3 to 12.6 MB before the write) |
| Java 25, `writer.rows(InputStream)` ([bench/WriteStream.java](bench/WriteStream.java)) | 385 to 524 ms | 148 to 166 MB, of which 119 to 130 MB before the first write (the Java machine) |
| Python, `jazmin.write` of a pyarrow reader of the same stream | 492 to 543 ms | 64.5 to 64.9 MB (53.2 to 53.9 MB before the write) |

CSV: 500,000 rows of six columns as 29.0 MB of CSV text, made into a file of 4.3 MB (`Jazmin.csvColumns(path)`, then
`writer.csv(InputStream)`) and written as CSV again (`reader.exportCsv()` to a file); the same place, three
processes of 5 runs each ([bench/Csv.java](bench/Csv.java), [rust/bench/c-csv.c](../rust/bench/c-csv.c)).

| | From CSV | To CSV | Most memory of the process |
|---|---|---|---|
| C, 64 KiB at a time | 469 to 520 ms | 206 to 220 ms | 6.7 to 6.8 MB more than at its start |
| Java 25 | 497 to 524 ms | 219 to 243 ms | 160.7 to 163.4 MB, of which 122.3 to 124.9 MB before the first run (the Java machine) |
| Python, `import_csv_file` and `to_csv` to a file | 484 to 578 ms | 233 to 335 ms | 13.6 to 13.8 MB from CSV and 14.6 to 14.7 MB to CSV (10.0 to 10.2 MB before the first run) |

All three give the same CSV text, and files of the same size.

New keys: a file of 1,000,000 rows of four columns, 7.1 MB with a key, and 6.5 MB shared with 50 access keys; the
same place, three processes of 5 runs each. `Jazmin.rotateKey` takes 544 to 596 ms (C: 505 to 536 ms, Python: 552
to 623 ms) and `Jazmin.rotateOwnerKey` 554 to 659 ms (C: 516 to 550 ms, Python: 524 to 673 ms). The memory was
measured through C only, where the process grew by 6.1 MB and by 7.4 to 7.5 MB
([rust/jazmin-c](../rust/jazmin-c/README.md#speed-and-memory)).

## Tests

```bash
cd rust && cargo build --release --package jazmin-c --features test-roots
cd ../java && JAZMIN_LIBRARY=$PWD/../rust/target/release/libjazmin_c.so mvn -B test
```

The tests run the conformance suite's reading levels (`plain`, `query`, `encrypted`, `shared`, `files`, `signed`)
through the library, with each file opened by its path and from memory in turn, and Apache Arrow reading the rows.
They also run its writing levels (`write`, `sequences`): each case is written with the option classes and Arrow
data from Apache Arrow, changed step by step, and read back. With `JAZMIN_WRITTEN` set to a folder the files are
kept in its folder `java/`, where CI has the JavaScript and .NET libraries read them. `CsvTest` runs the shared
CSV vectors ([csv.json](../spec/conformance/csv.json)), each text and each file of bytes (those that are not UTF-8
are refused) whole and again a few bytes at a time.
`RotateTest` gives files new keys: what each old and new key then opens, each grant as it was under its new key's
id, and that what is refused leaves the file the same byte for byte.
The feature `test-roots` adds the one function the suite's test certificates need; a library built without it runs
everything except `ConformanceTest`.
