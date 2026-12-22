# JAZMIN for Java

Status: **approved by the owner, 2026-12-22 (the six decisions at the end). All three steps are built (reading, writing, and the jar with the C library
inside, which CI builds): [java/](../../java/README.md). Released as 0.1.0 on Maven Central
(`za.co.smithsoft:jazmin`).** Step 3 of [c-header.md](c-header.md) (issue
#337, TASKS L-1): "Java, as the plan says, with a short design of its own". No change to the file format, to the Rust
core or to the C interface.

## What it is

A Java library, `jazmin`, that reads and writes JAZMIN files by calling the C interface
([rust/jazmin-c](../../rust/jazmin-c/README.md)). It has no Java code that knows the file format: the Rust core does
the work, as it does for Python. So Java reads and writes exactly what Python and C do, and passes the same
conformance suite.

The JavaScript, .NET and Python libraries do not change.

## How it looks to a Java programmer

```java
try (JazminReader reader = Jazmin.open(Path.of("people.jzm"), OpenOptions.key(key))) {
    long count = reader.count(Filter.json("{\"country\": \"ZA\"}"));
    FileDescription file = reader.describe();               // tables, columns, metadata, links
    String json = reader.export("{\"$rows\": {\"id\": \"id\", \"name\": \"name\"}}");

    try (InputStream rows = reader.query(new Query().filter("{\"country\": \"ZA\"}").limit(10))) {
        // An Arrow IPC stream: Apache Arrow's ArrowStreamReader reads it.
    }
}

try (JazminWriter writer = Jazmin.create(Path.of("new.jzm"), new CreateOptions().columns(columns).key(key))) {
    writer.rows(arrowStream);                               // an InputStream or a byte[] of Arrow IPC data
    Written done = writer.finish();
}
```

- **Every class that holds something of the C library is `AutoCloseable`**: a reader, a stream of rows, a writer. It
  is freed when its `try` block ends. One that is never closed is freed when Java collects it, and a writer that was
  not finished is then given up, as in C.
- **Errors are exceptions**, one class for each status of the C interface, all under `JazminException`:
  `JazminFormatException`, `JazminKeyException`, `JazminUnlockRequiredException`, `JazminAccessExpiredException`,
  `JazminFileLockedException`, `JazminValidationException`, `JazminUnsupportedException`. A file that can't be read or
  written is Java's own `IOException`. These are the names the .NET library uses.
- **Threads** are as in C: one reader may be used by several threads at once; a stream of rows, a writer and a set of
  secrets by one thread at a time.
- **Names** are Java's: `camelCase` methods, classes for options. What an option is called is what the JavaScript
  library calls it, as in C.

## How it works

1. **Java's own way to call C, with no C code of ours in between.** Java 22 and later have the Foreign Function and
   Memory API (`java.lang.foreign`). The library looks each C function up by name once, and calls it. Memory for a
   call (the text, the place for a result) lives in an arena that is closed when the call ends.
2. **The C library travels inside the jar.** One file for each system: Linux (x64, arm64), macOS (arm64, x64) and
   Windows (x64). On first use the library copies the right one to a temporary folder and loads it. A system property,
   `jazmin.library`, names a library to load instead, for systems that forbid that or that are not in the list.
3. **It checks the C library's version when it loads it** (`jazmin_abi_version`), and refuses one it was not built
   for, with a message that says both versions.
4. **Rows are an Arrow IPC stream**, as in C: an `InputStream` to read, and an `InputStream` or bytes to write. The
   library gives the bytes and does not read them itself.
5. **Options are Java objects; the JSON is made inside.** A caller never writes JSON for options. Two things stay
   JSON text, because they are JAZMIN's own languages and are the same in every library: a filter and an export shape.
   What the file says of itself comes back as Java records (`FileDescription`, `Column`, `StoredFile`, `Lock` and so
   on), read from the C library's JSON by a small JSON reader inside the library.
6. **Secrets never go into JSON**, as in C. A key, a password or a token is given to an option as a `String`; the
   library puts each into a `jazmin_secrets` under a name of its own making, and frees the set when the call ends.

## What a user needs

- **Java 22 or later.** Java 25 is the current long-term version.
- **To start the program with `--enable-native-access=ALL-UNNAMED`** (or the module's name). Without it Java prints a
  warning today, and a later Java version will refuse the call. This is Java's rule for every library that calls
  native code this way.
- **For rows: an Arrow library**, which the user adds. Apache Arrow for Java reads and writes IPC streams with its
  plain Java part (`arrow-vector` and one of its memory modules).

## What the library depends on

Nothing but Java itself. Apache Arrow is used by the tests and the examples only. This keeps the rule of
[CONTRIBUTING.md](../CONTRIBUTING.md): no runtime dependencies.

## Steps

Each is one pull request, as for C.

1. **Reading.** `java/` in the repository, built with Maven. Every reading function of the C interface; a runner for
   the conformance suite's reading levels (714 cases), which reads rows with Apache Arrow; CI on Linux, Windows and
   macOS with Java 22 and 25; an example; a section in the user guide. Measured against the Python package and the C
   interface on the same file.
2. **Writing.** New files, appends, updates and change files, keys and secrets. The suite's `write` and `sequences`
   levels through Java, and the files it writes read by the JavaScript and .NET libraries in CI.
3. **Packaging.** The jar with the C library for the five systems inside, built by CI. Publishing is a release, and is
   the owner's: see decision 6.

## Not in the first version

- **Rows as Java objects without an Arrow library** (a row as a `Map`, or as a record of the caller's). See decision
  3.
- **Android.** It has no `java.lang.foreign`. It would need JNI, a second way to call the same C library.
- **Java 21 and earlier.** See decision 1.
- **Files that are not on disk or in memory**, and progress reports, as in C.

## How it is tested

| Check | Where |
|---|---|
| The conformance suite's reading levels through Java, rows read with Apache Arrow | Linux, Windows, macOS; Java 22 and 25 |
| The `write` and `sequences` levels through Java (step 2), the files then read by JavaScript and .NET | Linux (written and read), Windows and macOS (written) |
| Each class closed twice, used after it was closed, and never closed: an exception or nothing, never a crash | All three |
| One reader used by several threads | All three |
| Every exception class, from a file that causes it | All three |
| No message repeats a key, a password or a token | All three |
| A C library of another version is refused by name | Linux |
| Time and memory against the Python package and the C interface, several runs | Linux, figures in the pull request |

## Decisions for the owner

**Decided by the owner, 2026-12-21:** all six as recommended below, with two points added.

- **Decision 1:** the library is built for Java 22 or later, and the documentation names **Java 25**, the
  long-term version, as the one to use ("Java 25, works from 22"). CI tests both, as the plan above says.
- **Decision 3:** rows come as an Arrow IPC stream only in the first version. Plain rows as Java objects are the
  next step after it, as the optional artifact (`jazmin-arrow`, which depends on Apache Arrow), not as an Arrow
  reader of our own.
- **Decision 5:** the group is `za.co.smithsoft`. Maven Central asks for proof that the publisher holds the domain;
  that step is the owner's, at the time of decision 6.

What was recommended, and what was not chosen:

1. **Java 22 or later, through `java.lang.foreign`.** Recommended. It needs no C code of ours and no dependency, and
   it is how Java now means native code to be called. Not chosen:
   - **JNI:** works on Java 8 and later and on Android, but needs a second native library written in C or Rust, built
     and tested for each system, with `unsafe` code of its own.
   - **JNA:** works on old Java with no C code, but is a runtime dependency and is several times slower for each call.

   What it costs: teams on Java 17 or 21 can't use it. If that turns out to matter, JNI can be added later behind the
   same Java classes.
2. **The C library inside the jar, copied out and loaded on first use.** Recommended: one dependency line and it
   works, which is what Java users expect (SQLite's and RocksDB's Java libraries do the same). Not chosen: a jar for
   each system (the user must pick the right one), and leaving the user to install the C library.
3. **Rows as an Arrow IPC stream only, in the first version.** Recommended: it is what the C interface gives, it adds
   no dependency, and Arrow is what Java's data tools read. What it costs: a user who wants ten rows as objects must
   add Apache Arrow, or use `export` and read JSON. Two ways to add plain rows later, neither proposed now:
   - a second, optional artifact (`jazmin-arrow`) that depends on Apache Arrow and gives rows as Java objects;
   - a small Arrow reader of our own inside the library, which is new code to keep correct.
4. **Options as Java objects, filters and export shapes as JSON text.** Recommended: options are checked by the
   compiler, and filters and shapes are the same text a user already has from the other libraries and the
   documentation. A builder for filters can be added later without breaking anything.
5. **The name: Maven group `za.co.smithsoft`, artifact `jazmin`, package `za.co.smithsoft.jazmin`.** Recommended: a
   Maven group is a domain name turned around, and Maven Central asks for proof that the publisher holds the domain.
   The owner may prefer another, such as a group under the GitHub organisation's name (`io.github.smithsoft-studios`),
   which is proved through GitHub and not through the domain.
6. **Not published until the owner says so.** Steps 1 and 2 build and test it in the repository, as the C interface
   is today. Publishing to Maven Central needs an account, the proof of decision 5 and a signing key, which are the
   owner's and are never in this repository. Step 3 stops at a jar that CI builds. How a release is made:
   [CONTRIBUTING](../CONTRIBUTING.md), "Releasing the Java library".
