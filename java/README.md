# JAZMIN for Java

Reads JAZMIN files from Java by calling the C interface on the Rust core ([rust/jazmin-c](../rust/jazmin-c/README.md)).
No Java code knows the file format, so Java reads exactly what Python and C read, and passes the same conformance
suite. The design is in [docs/design/java.md](../docs/design/java.md).

**Not published yet.** This is step 1 of the design: reading. Writing is step 2; the C library inside the jar, so
that nothing is built by hand, is step 3. Until then you build both from the repository.

## What you need

- Java 22 or later (it uses `java.lang.foreign`). It is tested on Java 22 and Java 25.
- The C library, built from this repository: `cd rust && cargo build --release --package jazmin-c`
  (`target/release/libjazmin_c.so`, `jazmin_c.dll` or `libjazmin_c.dylib`).
- No other library. Apache Arrow is used by the tests only.

Start Java with `--enable-native-access=ALL-UNNAMED` (Java warns without it), and name the C library with the
system property `jazmin.library`:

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
| `query(Query)` | The rows as an Arrow IPC stream (`RowStream`, an `InputStream`), read a piece at a time, so a large table does not have to fit in memory |
| `getRow([table,] row)` | One row by its number, as a small Arrow stream |
| `export(shape[, ExportOptions])`, `exportSaved(name[, …])` | Rows as JSON or XML text in an export shape, given or saved in the file |
| `files()`, `readFile(path[, start, end])` | The stored files, and the bytes of one, or of a part of one |
| `locks()`, `unlock(lock, password, unlockToken)` | The locks, and opening one |
| `maskedColumns()`, `shapes()`, `packageSettings()` | Masked columns, saved shapes and the document's settings |
| `verify()`, `checkLinks(limit)` | A check of the whole file, and of the links between tables |
| `Jazmin.verifyPublisher(path[, PublisherOptions])` | Who published a file, and that it has not changed |
| `describeJson(what)` | Any of the descriptions as the JSON text the C library gives |

Filters and shapes are JSON text, as in the user guide (sections 8 and 21). Text that is not JSON is refused with
`JazminValidationException` before the C library is asked. A key, a password or an unlock token is never put in
JSON, and no message or `toString()` repeats one.

## Closing, threads and errors

- `JazminReader` and `RowStream` are `AutoCloseable`. Close them (try-with-resources); one that is never closed is
  freed when Java collects it. Closing twice is fine. A call on a closed reader throws `IllegalStateException`.
- One reader can be used by several threads at once. A stream of rows is read by one thread at a time. A stream
  can be read after its reader is closed.
- Errors are `JazminException` (unchecked) and its kinds: `JazminFormatException`, `JazminKeyException` (with
  `JazminUnlockRequiredException`, `JazminAccessExpiredException` and `JazminFileLockedException`),
  `JazminValidationException` and `JazminUnsupportedException`. A file that cannot be read from disk is an
  `IOException`.
- A C library of another interface version is refused when it is loaded, with a message that names both versions.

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

## Tests

```bash
cd rust && cargo build --release --package jazmin-c --features test-roots
cd ../java && JAZMIN_LIBRARY=$PWD/../rust/target/release/libjazmin_c.so mvn -B test
```

The tests run the conformance suite's reading levels (`plain`, `query`, `encrypted`, `shared`, `files`, `signed`)
through the library, with each file opened by its path and from memory in turn, and Apache Arrow reading the rows.
The feature `test-roots` adds the one function the suite's test certificates need; a library built without it runs
everything except `ConformanceTest`.
