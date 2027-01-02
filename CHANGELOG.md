# Changelog

Both libraries share a version number. File format versions are listed separately and
are specified in [docs/rfc](docs/rfc/draft-jazmin-format-03.md). The Python package and the Java library have their own version
numbers: their releases are under "Python package" and "Java library" headings.

## Unreleased

### Added
- **Fuzzing for the core reader.** A cargo-fuzz harness (`rust/jazmin/fuzz`) with two libFuzzer targets: `decode`
  (opening arbitrary bytes and running every read never panics, hangs or aborts — a malformed file is a clean error,
  never a crash) and `roundtrip` (a file the library writes reads back exactly as written). It is a standalone package
  kept out of the `rust/` workspace, so an ordinary build never needs a nightly toolchain or libFuzzer. A portable,
  stable-Rust floor under it (`rust/jazmin/tests/fuzz_smoke.rs`) runs in the normal test suite on every platform: it
  reads every fixture, runs a bounded, time-boxed campaign of random fixture mutations, and checks the write→read
  roundtrip over random rows. No crash was found (200 000 mutated inputs, every published and damaged fixture).
- **First-class file versions (`#305` item 3).** An append-only file already
  holds its history (every append leaves the earlier versions' bytes in place), so the core now surfaces it. The
  reader lists the versions newest first — `Reader::versions()` → each version's number (0 is the full write, *k*
  after *k* appends), when it was written, its optional note and each table's live row count — and opens the file
  **as of** an earlier version with `OpenOptions::as_of`, seeing only what that version held. The writer records the
  version chain: a new optional `Header` field `previous` (the previous version's trailer offset) lets the reader
  walk the versions in O(versions), and an optional `note` labels a version (on `create`, `append` or `compact`); a
  compaction collapses the history to one version. The format change is **additive and needs no version bump** (two
  optional, ignorable catalog fields, spec §11.3 / §12): old readers ignore them and still read new files, and new
  readers enumerate every file written so far (1.0 … 1.7.x) by the backward trailer scan — the released
  `*-appended.jzm` fixtures prove it. **No crypto change.** The JavaScript library (`reader.versions()`, the `asOf`
  open option, and a `note` on `write`/`append`/`compact`) and the .NET library (`reader.Versions()`,
  `JazminReadOptions.AsOf`, `Note`) now match the core, with the first cross-language fixtures — `js-versioned.jzm`
  and `dotnet-versioned.jzm`, each read by all three implementations against `spec/fixtures/versioned-expected.json`.
  The C binding (`jazmin_versions`, the `"asOf"` open option, and a `"note"` write option — its JSON built in the
  core so the binding and the command-line tool agree) and the Python binding (`reader.versions()`,
  `jazmin.open(..., as_of=k)`, and a `note=` on `write`/`append`/`compact`) now match them too. The Java library
  (`reader.versions()` → `List<Version>`, the `OpenOptions.asOf(k)` open option, and a `note` on the create, append
  and compact options) now matches them as well, reading the same cross-language fixtures; this also taught the C
  binding's `jazmin_compact` the `"note"` option (the core already wrote a compaction's note, as JavaScript and .NET
  already set it), so a compaction's note now works through the C interface too. The command-line tool now has a
  `jazmin versions` command and an `--as-of N` option on its read commands (`inspect`, `schema`, `query`, `get`,
  `count`, `versions`), printing the same JSON the libraries give. The Go module now has versions too
  (`reader.Versions()` → `[]FileVersion`, the `WithAsOf(k)` open option, and the `"asOf"` open option its `WithOpenOptions`
  already carried), reading the same cross-language fixtures. The Swift package has versions too
  (`reader.versions()` → `[JazminVersion]`, `reader.versionsJSON()`, and the `OpenOptions.asOf` open option). The C++
  header-only wrapper has versions too (`reader.versions_json()` and `open_options::as_of(k)`). **Every language now
  has file versions,** proven by a new `versions` conformance level (`spec/conformance/cases/versions`) that all ten
  runners pass. Design: `docs/design/versions.md`.
- **A native command-line tool over the Rust core (`#670`).** A new crate `rust/jazmin-cli` builds
  `jazmin`, a single binary that drives JAZMIN operations from a shell or an agent with no runtime to install. It runs
  the same core as the C, Python, Java, Go, Swift and C++ bindings, so what it writes they read. The read surface is
  `inspect`, `schema`, `query` (rows as JSON lines, JSON or CSV, **or an export shape run to JSON or XML** with
  `--shape NAME` / `--shape-file FILE`), `get` (**one row by its position**), `count`, `verify`, `check` and `keygen`;
  the write surface is
  now `create` (import JSON / JSON Lines / CSV / XML with `--from`, or a full write spec with `--spec`: columns, rows,
  several tables, metadata, indexes, stored files, and for a shared file its access, grants, column groups, masks and
  locks), `append`, `compact` and `convert` (between a data file and a `.jzm`, by the extensions). The management
  surface is `update` (delete rows by a filter, set or clear masks, grant or revoke access keys, add or change locks,
  and set the document's edit settings) and the change-file flow `write-changes` (a reader's key proposes changes) /
  `apply-changes` (the owner applies them, with `--dry-run`); stored files are `put-file` / `get-file` (streamed) /
  `list-files`; the owner's key service is `issue-unlock-token` / `list-unlock-tokens` and `issue-file-unlock-token` /
  `list-file-unlock-tokens` for online keys and locks; and key rotation is `rotate-key` (a new key or password you
  supply) and `rotate-owner-key` (a new owner key and a fresh access key for each grant). `keygen` also mints the
  unlock tokens an online grant or lock needs (`--unlock-token`, `--file-unlock-token`). All print JSON on stdout
  (`keygen` and the issue/rotate-owner commands print the new secret, their whole purpose). Secrets (key, password,
  unlock token, access key, the new keys) are taken from a file, an environment variable or stdin, **never** from an
  argument, and a shared file's grant keys, lock passwords and revoked keys never hold their value in a spec either —
  each names an environment variable (`{"env":"NAME"}`) or a file (`{"file":"PATH"}`). The exit code is the kind of
  failure (the C statuses, and `64` for a usage error); `create` is atomic (a refused write leaves no file). The tool
  is a writer in the conformance suite's `write` **and `sequences`** levels — it writes every case (the sequences ones
  step by step: append, update, the change-file flow, and the writer lock a `hold`/`release` makes beside the file) and
  the JavaScript and .NET libraries read every file back (the CI job "Core writes, JavaScript and .NET read"). This
  completes the tool's surface over the core: the only read-side command the design lists that the tool does not carry
  is `schema --as cs|ts` code generation, which **stays the JavaScript CLI** (the owner's decision, J-8) because the
  core has no code generator; `explain` and `advise` are likewise left out until the core offers a query plan and index
  advice. See `docs/USER-GUIDE.md` §25.2 and the design in `docs/design/cli.md`. **No format change** (the key rotation
  and unlock-token commands drive the core's existing, already-reviewed crypto; no crypto behaviour changes).
- **C and C++: the C library given out as a per-system archive (`#572`, step 1, work in progress).** The JAZMIN C
  library (`rust/jazmin-c`) is now packaged for release on its own — the first time the C interface is given out
  (`docs/design/c-header.md`, decision 5). A workflow (`.github/workflows/c-package.yml`) builds the library, shared and
  static — the one given out, without the function for the test certificates — for Linux (x86-64, arm64, glibc 2.28),
  macOS (arm64, x86-64) and Windows (x86-64), and packs a per-system archive with the header, the libraries, a CMake
  package (`find_package(jazmin)` → `jazmin::c`) and pkg-config; the system libraries a static link needs are taken from
  `rustc --print native-static-libs`, never guessed. It then builds and runs a program from each archive alone, with
  CMake (shared and static) and, on Linux and macOS, pkg-config — nothing installed but a C toolchain and CMake. The
  SHA-256 of each archive is printed, and a release (a `c-v*` tag, after the owner's approval) attaches them. This is
  the groundwork for the C++ header `jazmin.hpp` (`docs/design/cpp.md`), which will travel in the same archive. **New
  release machinery over the existing C interface — no format or crypto change.**
- **C++: a reading binding (`jazmin.hpp`), `#572` step 2, work in progress.** A header-only C++17 layer over the C
  interface (`docs/design/cpp.md`): RAII `reader` / `stream` / `buffer` / `secret`, a `kind` enum and an exception
  hierarchy, with an `error_info&` noexcept overload of every call and a `JAZMIN_NO_EXCEPTIONS` build; option builders
  (`open_options`, `query`, `csv_options`, `export_options`) that write the C interface's JSON internally, and `open`
  for a path or bytes. No third-party dependency; secrets never pass through JSON. It reads exactly what the other
  libraries read: the conformance suite's seven reading levels (`plain`, `query`, `encrypted`, `shared`, `merged`,
  `files`, `signed`) run **through the header** (`cpp/tests/conformance`), decoding Arrow with nanoarrow and parsing
  cases with nlohmann/json — both test-only, neither needed by a user of the header. The header compiles warnings-as-
  errors on GCC, Clang, Apple-Clang and MSVC, as C++17 and C++20, with and without exceptions; the tests also run under
  AddressSanitizer and UndefinedBehaviorSanitizer. Reading through the header is indistinguishable from the C interface
  it wraps (200,000 rows drained as an Arrow stream, one `ubuntu-latest` runner, median of 7: ~211 ms and +9.4 MB
  against the C interface's ~212 ms and +9.6 MB). Writing (`jazmin.hpp` step 3) and the Arrow convenience header
  (`jazmin_arrow.hpp`, step 4) are still to come. **New binding over the existing C interface — no format or crypto
  change.**
- **C++: a writing binding (`jazmin.hpp`), `#572` step 3, work in progress.** The header now writes too: RAII
  `writer` and `secrets`, `create` / `append` / `update` taking `write_options` (`key` / `password` / `with_secrets`
  and the write's options as JSON text), `rows` (an Arrow IPC stream), `csv` / `json` / `xml` (a whole document, or
  streamed from a file), `file` (a stored file) and `finish`; the free `generate`, `compact`, `rotate_key`,
  `rotate_owner_key`, `csv_columns` and `apply_changes`, and `reader.write_changes`. It writes exactly what the other
  libraries write: the conformance suite's `write` and `sequences` levels, the CSV vectors (`spec/conformance/csv.json`),
  and key rotation and compaction all run **through the header**, alongside the reading levels, clean under
  AddressSanitizer and UndefinedBehaviorSanitizer. A worked example ([`cpp/examples/quickstart.cpp`](cpp/examples/quickstart.cpp))
  writes a file and reads it back with no Arrow library, and is built and run in CI; a CI interop check has the C++
  binding write a file and the JavaScript and .NET libraries read it back and check its rows; [USER-GUIDE §32](docs/USER-GUIDE.md)
  is the guide. Fixed along the way: the wrapper dropped the C error *message* (not the kind) from a writer or free
  call, because the call and the error-pointer argument were read in an unspecified order — the message now comes
  through for every refusal. The Arrow convenience header (`jazmin_arrow.hpp`, step 4) follows below. **New binding
  over the existing C interface — no format or crypto change.**
- **C++: the optional Arrow C++ header (`jazmin_arrow.hpp`), `#572` step 4.** For a program that already uses Apache
  Arrow C++: `jazmin::arrow::to_ipc` (an `arrow::Table` to the Arrow IPC bytes a writer takes), `rows` (that, given
  straight to a writer), `columns` (a table's schema as the JSON a new table's `columns` option wants),
  `read_table` (a query decoded into an `arrow::Table`) and `record_batch_reader` (an `arrow::RecordBatchReader` that
  decodes batches as they arrive, so a result too large to hold whole is read a batch at a time). Rows cross as an Arrow
  IPC *stream*, so the reader is `arrow::ipc::RecordBatchStreamReader`. Errors follow `jazmin.hpp` (a throwing form and
  an `error_info&` form, the latter only under `JAZMIN_NO_EXCEPTIONS`). `jazmin.hpp` on its own still needs no Arrow;
  `jazmin_arrow_columns` is wrapped in `jazmin.hpp` as `jazmin::arrow_columns` (it reads a schema from IPC bytes and
  needs no Arrow C++). The C library's release archive now carries `jazmin.hpp` and `jazmin_arrow.hpp` beside `jazmin.h`,
  and `find_package(jazmin)` gives `jazmin::jazmin` (the C++ header) and, when Arrow C++ is found, `jazmin::arrow`. CI
  builds the worked examples [`cpp/examples/write.cpp`](cpp/examples/write.cpp) and
  [`read.cpp`](cpp/examples/read.cpp) against the system Apache Arrow C++ warnings-as-errors and round-trips a table
  (whole and a batch at a time), and a C++ program built from the archive alone links `jazmin::jazmin`.
  [USER-GUIDE §32](docs/USER-GUIDE.md) is the guide. **New optional header over the existing C interface — no format or
  crypto change.**
- **Swift: the beginnings of a binding (`#571`, step 1, foundation, work in progress).** A SwiftPM package (`swift/`) on
  the C interface, following the approved design ([docs/design/swift.md](docs/design/swift.md)): a `CJazmin` module over
  `jazmin.h`, a `Jazmin` module with `JazminError` (whose `Kind` is a struct of static members, not an enum, so a status
  from a newer core round-trips rather than trapping) and `JazminReader`'s open/close/`deinit` lifetime. A new workflow
  (`.github/workflows/swift.yml`) builds the C library on a macOS runner and runs `swift test` against it; the
  platform-neutral part also builds and tests on Linux in the official Swift container (`swift/README.md`). Reading a
  file's rows, then writing, follow in later slices; the published package (a binary XCFramework, in its own repository)
  is a release-time matter. **New binding over the existing C interface — no format or crypto change.**
- **Swift: reading (`#571`, step 2, work in progress).** The binding now reads: `JazminReader` opens a file from a path
  or bytes with `OpenOptions` (key, password, unlock token, `now`, access state), and gives `query` (rows as an Arrow
  IPC stream through a `JazminStream`, read a piece at a time or whole), `count`, `describe` (the file's JSON, for
  `.file`/`.files`/`.locks`/`.masked`/`.access`/`.package`/`.shapes`), `exportCSV` (CSV text), `export` (a shape to
  JSON or XML text), `row`/`rows` (a stored row, or a window of live rows, as Arrow IPC) and `shapeSchema`. A typed
  `Query` mirrors the query every library takes (`filter`, `select`, `offset`, `limit`, `reverse`, masked-merge,
  reveal). Errors throw a typed `JazminError`. Read against the published interop fixtures (plain, key and password
  files), with [USER-GUIDE §33](docs/USER-GUIDE.md) as the guide. **No format or crypto change.**
- **Swift: the shared conformance suite, reading (`#571`, step 2b, work in progress).** The binding now reads exactly
  what the other libraries read, proved the same way. The conformance suite's `plain`, `query` and `encrypted` levels
  pass **in full** through the package (`swift/Tests/JazminTests/ConformanceTests.swift`), and the `shared` level's
  data-reading cases pass too; its access-control views (`access`, `locks`, `masked`), export shapes and the one lock a
  case opens are recorded as deferred and wait for the next slice. A `verify` call (`jazmin_verify`) was added so the
  `read-all` and `verify` cases run. A query's rows come back as Arrow IPC bytes, which the suite compares as values, so
  the tests decode them with a small Arrow IPC reader that lives only in the test target (`ArrowIPC.swift`) and is
  scoped to the physical types JAZMIN writes (Int64, Float64, Bool, Utf8, Binary, Timestamp, List, Struct). **Decision
  7:** Apache Arrow's own Swift library cannot stand in — the Arrow v27.0.0 implementation-status matrix leaves Swift's
  Timestamp, List and Struct cells blank, and JAZMIN uses all three — so the package keeps depending on no Arrow library
  and gives rows as raw Arrow IPC `Data`. **No format or crypto change.**
- **Swift: locks, masked columns, and the `shared` and `merged` conformance levels (`#571`, step 2c, work in
  progress).** `JazminReader.unlock(_:password:unlockToken:)` opens a lock (a password, an unlock token, or both) for
  as long as the reader is open, so the stored files and masked columns behind it can be read. With it, and the
  access/locks/masked `describe` views and a masked-column merge (`Query.maskedMerge`/`reveal`, read back with the new
  `Jazmin.arrowColumns(_:)` for the merged column's name and type), the binding now passes the suite's **`shared`**
  level in full (610 checks — the access-control views, partition and column-group visibility, locks opened and masked
  columns read) and the **`merged`** level in full (73 checks). Stored-file reads (the `files` level) and publisher
  verification (the `signed` level) follow. **No format or crypto change.**
- **Swift: stored files and the `files` conformance level (`#571`, step 2d, work in progress).**
  `JazminReader.readFile(_:start:end:)` reads a stored file (spec 6.8), whole or a byte range, and
  `openFile(_:)` returns a `JazminFileStream` that streams it block by block (holding about one block, not the whole
  file). With those, running a saved or inline export shape to JSON and to XML (`export`), and the files/actions/
  package/shapes `describe` views, the binding now passes the suite's **`files`** level in full (820 checks — the file
  list each key sees, a file whole and in part, the package settings and a file's actions, the saved shapes, and a
  shape run to JSON and to XML with its links to other tables). Only the `signed` level (publisher signatures) is left
  to read. **No format or crypto change.**
- **Swift: publisher signatures and the `signed` conformance level (`#571`, step 2e, work in progress).** The binding
  now passes the suite's **`signed`** level in full (83 checks: a file's publisher, its facts, cosigners, status and
  revocation answers, across certified, untrusted, expired, revoked and tampered cases). Verification runs on the C
  library's test-roots entry (`jazmin_test_verify_publisher`) — not in the public header, present only in a
  `--features test-roots` build — through a small test-only C shim (`CJazminTestRoots`); the conformance job now
  builds the C library with that feature. With this, the Swift package reads **every level the suite has** — `plain`,
  `query`, `encrypted`, `shared`, `merged`, `files` and `signed` — all in full. Writing is next. **No format or
  crypto change.**
- **Swift: writing a new file and the `write` conformance level (`#571`, step 2f, work in progress).**
  `JazminWriter.create(path:options:)` begins a new file; `rows(_:table:how:)` adds a table's rows as the bytes of an
  Arrow IPC stream (the package depends on no Arrow library, so the caller's Arrow library makes them — the write side
  of decision 7), `file(_:bytes:)` stores a file in the document, and `finish()` writes it (nothing is at the path
  until then). Options are Swift structs — `CreateOptions`, `JazminColumn` (with `list`/`object` children),
  `TableSpec`, `SortKey`, `FileSpec` — serialised to the JSON the C interface takes, and `JazminValue` carries a
  file's metadata. With these the binding passes the suite's **`write`** level in full (118 checks: every type,
  nested list and object columns, column and sort order, metadata and indexes, many tables, stored files, encryption
  with a key or a password, and the cases a writer must refuse). Appends and updates (`sequences`), CSV-vector
  writing, and the files read back by the JavaScript and .NET libraries in CI follow. **No format or crypto change.**
- **Swift: appends, updates and shared files (`#571`, step 2g, work in progress).**
  `JazminWriter.append(path:options:)` adds rows after a file's last version and `update(path:options:)` writes it
  again with changes (delete a filter's rows, set or remove masks, grant and revoke access keys, change locks and the
  document's settings). `CreateOptions` now also writes a **shared file** (`access` with partitions, column groups and
  grants; `locks`; `package`). Keys, passwords and unlock tokens in grants and locks are passed to the C interface as
  named secrets, never in the options JSON (the binding manages a `jazmin_secrets` set for you). New option types:
  `AppendOptions`, `UpdateOptions`, `TableChange`, `AccessOptions`, `Grant`, `GrantEdit`, `Access`, `LockSpec`,
  `Mask`. **Change files and one-writer concurrency** complete the surface: `JazminReader.writeChanges(_:)` makes a
  change file with the reader's key (spec 7.9) and `JazminWriter.applyChanges(path:change:…)` applies it for the owner
  (with a `dryRun`), reporting what was updated, added, deleted, held back as conflicts, or refused; a column may be
  masked from the start (`JazminColumn.mask`). **CSV** both ways finishes the surface: `Jazmin.csvColumns(_:…)` works
  out a CSV document's columns and `JazminWriter.csv(_:…)` adds its rows (fed whole or in pieces), alongside the
  reader's existing `exportCSV`. With these the binding passes the suite's **`sequences`** level in full (663 checks)
  and the **CSV vectors** (279 reads, 29 writes), and every level, with **0 deferred** across the whole suite — the
  Swift **implementation is now feature-complete**, and a CI job has the JavaScript and .NET libraries read back every
  file it writes (the write and sequences levels) — the same cross-read the Rust core, the C interface and Java run;
  only packaging (an XCFramework in its own repository) remains. **No format or crypto change.**
- **Go: a reading binding (`go.smithsoft.co.za/jazmin`), step 1, work in progress.** A pure-Go module that reads
  `.jzm` files by calling the Rust core's C interface through [purego](https://github.com/ebitengine/purego) (no cgo),
  so Go reads exactly what JS, .NET, Python, C and Java read. This first step is the reading surface: `Open` /
  `OpenBytes` with `WithKey` / `WithPassword` / `WithUnlockToken` / `WithOpenOptions`, `Describe` and `DescribeJSON`
  (the file, files, locks, masked, access, package and shapes views), `Count` / `CountTable` / `CountWhere`, `Query`
  (rows as an Apache Arrow IPC stream) and `GetRow`, `Export` (a shape to JSON or XML), `ReadFile` (a stored file,
  whole or a byte range), `Unlock`, `Verify`, and the `Query` builder (`Table` / `FilterJSON` / `Select` / `Offset` /
  `Limit` / `Reverse` / `MaskedAsOne` / `Reveal`). Typed, sentinel-backed errors (`ErrKey`, `ErrFileLocked`, …). The
  library's only dependency is purego; a conformance runner in a separate sub-module (so Apache Arrow for Go stays out
  of the library) passes **every reading level of the shared suite** — plain, query, encrypted, shared, files, signed
  and merged. CI builds and tests it on Linux, macOS and Windows. **New binding over the existing C interface — no
  format or crypto change.** Packaging (an embedded library per system) comes in a later step. See
  `docs/design/go.md`.
- **Go: the writing binding (`go.smithsoft.co.za/jazmin`), step 2, work in progress.** Adds the writing surface, by the
  same route (the C interface via purego, no cgo), so Go writes exactly what JS, .NET, Python, C and Java write:
  `Create` / `Append` / `Update` returning a `Writer`, with `Rows` (an Apache Arrow IPC stream), `RowsCSV` / `RowsJSON`
  / `RowsXML` and their `…File` variants (a whole CSV/JSON/XML document, or a file on disk streamed below its size, with
  no Arrow library), `File` (a stored file), and `Finish` reporting a row per table; `WriteOptions` with a `Secrets`
  map so keys, passwords and tokens stay out of the options JSON. Change files with `Reader.WriteChanges` and
  `ApplyChanges`; `Compact`; `RotateKey` and `RotateOwnerKey`; and `GenerateKey` / `GenerateAccessKey` /
  `GenerateUnlockToken` / `GenerateFileUnlockToken`. The library stays purego-only; the conformance runner passes
  **both writing levels of the shared suite** — `write` and `sequences` — alongside the reading levels. **New binding
  over the existing C interface — no format or crypto change.** See `docs/USER-GUIDE.md` §31.
- **Go: packaging, step 3, work in progress.** The module now embeds the C library for each system it supports — Linux
  x86-64 and arm64, macOS arm64 and x86-64, Windows x86-64 — with `//go:embed`, and on first use copies the right one
  out to a folder of the user's own and loads it from there, so a user needs no C toolchain and sets nothing (the same
  way the Java jar does). `JAZMIN_LIBRARY` stays as the override, for a system not in that list or one that forbids
  copying a library out. The library binaries are built per system and are not committed to the repository: a new
  workflow (`.github/workflows/go-package.yml`) builds the given-out library (without the test-certificate function)
  from `rust/jazmin-c` for the five systems and then runs both examples on each of them with Go alone — no
  `JAZMIN_LIBRARY`, no Rust — proving the module works as a user would get it. Publishing (pushing the version tag, with
  the natives built into the tagged tree, and serving the `go-import` meta tag) is a release and is the owner's. **New
  binding over the existing C interface — no format or crypto change.** See `docs/design/go.md` (step 3) and
  `go/README.md`.
- **Core, Python, C and Java: a table's rows as a JSON Schema in one call (`Table::json_schema()` (Rust core),
  `reader.json_schema()` (Python), `jazmin_json_schema(reader, table, out, error)` (C), `JazminReader.jsonSchema(table)`
  (Java)).** Ports Part 1 of J-8 from the JS/.NET reference to the four remaining surfaces: a JSON Schema (draft
  2020-12) describing one row of a table — a property per visible column, nested list and object columns walked (spec
  5.4), non-nullable columns in `required`, and null added to the type of a nullable column (and of a `float`, which is
  null when not finite). Derived from `reader.columns`; no row is read and no shape is checked (infallible for the
  schema itself). Every surface emits the **same schema byte-for-byte**, proved against the shared golden
  `spec/conformance/json-schema.json`. **Additive parity port of derived metadata — no format or crypto change; nothing
  is written to the `.jzm`.** Code generation (`--as cs|ts`) stays JavaScript-CLI-only (Part 2).
- **JS: C# classes and TypeScript interfaces from a file (`jazmin schema file.jzm --as cs|ts`, and the library's
  `toCSharp` / `toTypeScript`).** Generates, from the table's columns (nested columns walked, spec 5.4), either C#
  classes for the .NET library's `Query<T>` / `DeserializeObject<T>` or TypeScript interfaces describing what `find()`
  returns. C#: the type mapping inverts `TypeMap.Infer` (`int`→`long`, `decimal`→`decimal`, `datetime`→`DateTime`,
  `binary`→`byte[]`, `bool`→`bool`, `float`→`double`, `string`→`string`, `json`→`JsonNode?`), a nullable column is
  `T?`, each nested `object` becomes its own POCO and a `list` an `IReadOnlyList<...>`; a `[JazminProperty("<col>")]` is
  emitted only where the PascalCase property name would not bind case-insensitively (e.g. `first_name`→`FirstName`).
  TypeScript: the types are what the reader actually returns (`int`→`number | bigint`, `decimal`→`string`,
  `datetime`→`Date`, `binary`→`Uint8Array`, `bool`→`boolean`, `float`→`number`, `json`→`unknown`), a nullable column
  adds `| null`, `object`→a nested `interface`, `list`→`T[]`, and a column name that is not an identifier is quoted.
  The top type is named after the table (an unnamed table's is `Row`; `--name` overrides it); `--namespace` sets the C#
  namespace (default `Jazmin.Generated`). The generated C# compiles and reads its fixture through `Query<T>` (proved by
  the .NET `CodegenTests` against committed goldens), and the TypeScript type-checks (`spec/conformance/codegen`). Part
  2 of J-8 — the types are derived from `reader.columns`, **no format or crypto change**; JavaScript CLI only (there is
  no .NET CLI). See `docs/design/schema-and-codegen.md`.
- **JS and .NET: a table's rows as a JSON Schema in one call (`reader.jsonSchema()` / `JazminReader.JsonSchema()`, and
  `jazmin schema file.jzm [--table name]`).** Returns a JSON Schema (draft 2020-12) describing one row of the reader's
  table: a property per visible column, nested list and object columns walked (spec 5.4), non-nullable columns in
  `required`, and null added to the type of a nullable column (and of a `float`, which is null when not finite). The
  type mapping is the one `shapeSchema` / `ToJsonSchema` already use (bool→boolean, int→integer, float/decimal→number,
  string→string, datetime→`{string, "date-time"}`, binary→`{string, base64}`, json→any). For a multi-table file it
  describes the open table; `openTable(name).jsonSchema()` (or the CLI `--table`) covers the others. The two libraries
  give the **same schema byte-for-byte** for every interop fixture, proved against a shared golden
  (`spec/conformance/json-schema.json`). This also corrects the .NET schema builder, which until now emitted an empty
  `{}` for a nested column referenced by a shape instead of recursing into its items/fields (a parity fix;
  `ToJsonSchema` now matches JavaScript for such shapes). Part 1 of J-8 — derived metadata only, **no format or crypto
  change**; code generation (`--as cs|ts`) is Part 2 (`docs/design/schema-and-codegen.md`).
- **.NET: a typed multi-table one-shot write (`JazminConvert.SerializeObjects` / `JazminSerializer.Serialize(stream |
  path, tablesByName)`).** Writes several named tables to one file in a single call, the typed mirror of the existing
  `SerializeObject` single-table write and of the other libraries' multi-table one-shot (Python `write(file,
  rows={...})`, JavaScript `write(target, {table: rows})`). Each dictionary value is one table's rows, mapped exactly
  as `SerializeObject` maps a single table: a typed `IEnumerable<TRow>` or a single object (via the same `TypeMap`,
  honouring `[JazminProperty]`/`[JazminIndex]`/converters/naming), or untyped dictionary rows
  (`IEnumerable<IDictionary<string, object?>>`, `JazminRow`, or a single dictionary as one row). The dictionary's
  insertion order is the table order in the file; an empty typed collection still declares its table and columns (from
  its element type). Keys, password, codec, metadata and the other file-wide settings apply to the whole file; a
  file-wide `Indexes` entry applies to whichever tables have the named column. A thin wrapper over the low-level
  multi-table `JazminWriter` (`JazminWriteOptions.Tables` + `StartTable`) — before this, writing several typed tables
  meant hand-building row dictionaries. Ergonomics only — **no format or crypto change** (several named tables are the
  existing format feature, spec 6.2 / `docs/design/several-tables.md`; keys and grants stay file-wide).
- **Python package: a portable copy of a file (`jazmin.portable_html`), the viewer's "Save as HTML" as one offline
  page.** `portable_html(file, *, name=...)` returns the whole web viewer as one HTML file with the `.jzm` inside, as
  the viewer's "Save as HTML" and JavaScript's `portableHtml` make it: the viewer's styles and scripts go inline (the
  reader core and its shapes/writer/publisher add-ons, the sandbox and the viewer), and the file is embedded as
  base64, which the viewer opens when the page loads. Opened from disk, offline, it shows the file as the viewer does
  and asks for its key; the file inside is the encrypted file as it is. `file` is a path or bytes; `name` names it in
  the viewer. The output is **byte-for-byte** the JavaScript library's `portableHtml` for the same input and name
  (a test diffs the two through node). The viewer assets are bundled in the wheel from the canonical `js/viewer/` and
  built `js/browser/jazmin-browser-*.js` files, guarded by a byte-parity test so they cannot drift. This completes
  the #569 page/server/PDF helpers for Python (the viewer `portable_html` was the last deferred piece, decision D5,
  now un-deferred). Presentation/IO only — no format or crypto change.
- **Python package: a discoverable `render` extra (`pip install jazmin[render]`).** `render_pdf`/`render_image`
  import Playwright lazily only when a browser is used; the new optional dependency makes that requirement
  discoverable. No change to behaviour — the import is still lazy.
- **Rust core and C: a positioned window of rows (`arrow_rows` / `jazmin_get_rows`), a convenience over query
  offset/limit.** The core gains `Table::arrow_rows(start, count) -> Vec<u8>`: the `count` **live** rows beginning at
  the `start`-th live row, as one Arrow IPC stream, for a virtualized/data-grid read of a page of rows by position.
  It is exactly `arrow(Query { offset: start, limit: Some(count), .. })` — the same rows, order, column semantics and
  bytes, no new read engine — so these are logical (live-row) positions: deleted rows are not counted and not given,
  as a query's `offset` and `limit` are. A `start` at or past the live row count gives a valid empty stream (the
  schema, no rows); `count` is clamped to the live rows from `start` on, so it never fails on an overrun, and
  `count == 0` gives an empty stream. The C ABI gains `jazmin_get_rows(reader, table, start, count, out, error)`,
  mirroring `jazmin_get_row` (same ownership, error and `jazmin_buffer` conventions, panic-guarded); the header is
  regenerated. This is **not** a generalization of the stored-index `arrow_row` / `jazmin_get_row` — those take a
  stored row number and fail on a deleted row, while `arrow_rows` / `jazmin_get_rows` are live-row and skip
  deletions — the two are not interchangeable. The Python, Java and .NET bindings follow with `get_rows(table,
  start, count)` (docs/TASKS.md). IO only, no format change — the Arrow IPC bytes are external; the C ABI is additive
  (ABI version unchanged), and `docs/design/arrow-window.md` records "No format change."
- **Python package: a positioned window of rows (`Reader.get_rows`), a convenience over query offset/limit.** The
  reader gains `get_rows(*, start, count) -> bytes`: the `count` **live** rows beginning at the `start`-th live row,
  as one Arrow IPC stream, matching the other bindings (core `arrow_rows`, C `jazmin_get_rows`, .NET `GetRows`, Java
  `getRows`). It is exactly `reader.to_arrow_ipc(offset=start, limit=count)` — the same schema, rows, order, column
  semantics and bytes — so these are logical (live-row) positions: deleted rows are not counted and not given, as a
  query's `offset` and `limit` are, unlike `get`, which takes a stored row number. A `start` at or past the live row
  count gives a valid empty stream; `count` is clamped to the live rows from `start` on, so an overrun never fails,
  and `count == 0` gives an empty stream. IO only, naming/API consistency — no format change and no new read
  behaviour (it reuses the existing query path).
- **Rust core: transactions and a batched-append engine (several calls as one append).** The core gains
  `jazmin::begin_append(path, options) -> Transaction` (`insert`/`upsert`/`delete`/`commit`/`rollback`), which
  collects calls in memory and writes them as one append on `commit` — all of them or none, one pair of flushes to
  disk — taking no lock until then; a committed, failed, rolled-back or dropped transaction refuses further calls.
  Under it, `Appending::apply_calls(&options, &[AppendCall], ClashMode)` writes the calls in call order, each call's
  delete and upsert seeing the file as the earlier calls leave it, and detects clashes (a delete matching a row an
  earlier call adds, an upsert whose key an earlier call added, rows sorting before added rows in a sorted file, and
  — in a table with masked columns — any delete after a call that adds rows): `ClashMode::Throw` aborts the whole
  batch and writes nothing; `ClashMode::Split` stops before the clashing call and returns how many calls were
  `taken` (the foundation a future concurrent group writer binds). A plain `append` now goes through this engine as
  a one-call batch. `Append` also gains a `now: Option<i64>` option (the version's `modified` time and the moment
  grants are measured for expiry), matching the JavaScript and .NET `now` option, so two appends of the same rows at
  the same `now` write the same bytes. This is parity, not a format change: a committed batch is **byte-for-byte**
  the file one `append` with the merged rows writes (held against a byte-equality test), so every reader of appended
  files reads it; no new format member, no spec text, and `docs/design/transactions.md` records "No change to the
  file format." The Python, C and Java bindings and the concurrent group writer follow (docs/TASKS.md).
- **Python package: transactions (several calls as one append).** `jazmin.begin_append(file, **options)` returns a
  `Transaction` whose `insert(rows)`, `upsert(rows)` and `delete(filter)` collect calls in memory and whose `commit()`
  writes them as one append (returning the same result dict as `append()`), all of them or none; `rollback()` discards
  them. It takes no lock or file handle until commit, and a committed, failed or rolled-back transaction refuses
  further calls. It is a context manager: a transaction still open when a `with` block ends is rolled back — commit is
  explicit. A call that would see a row an earlier call adds (a delete matching it, an upsert with its key, rows
  sorting before it in a sorted file, or any delete after an adding call in a table with masked columns) is refused at
  commit with the file left byte-for-byte unchanged. `append()` and `begin_append()` also gain a `now` option (a
  `datetime` with a time zone) that sets the version's `modified` time and makes the bytes reproducible, matching the
  JavaScript and .NET `now` option. Parity, not a format change: a committed batch is byte-for-byte the file one
  `append()` with the merged rows writes (held against a byte-equality test). The concurrent group writer is still to
  come (docs/TASKS.md H-119).
- **Python package: the concurrent group writer (several callers' changes merged into few appends).**
  `jazmin.open_writer(path, *, max_delay=0.0, max_rows=10_000, **options) -> AppendWriter` whose `insert(rows)`,
  `upsert(rows)` and `delete(filter)` each return a `concurrent.futures.Future` of the result of the append that wrote
  them (shared by the other calls in that batch), matching the JavaScript `openWriter` and the .NET `OpenWriter`. A
  background thread drains a queue and writes batches under the file lock (one lock per batch, released between),
  through the core's split-mode batched engine: a batch starts as soon as a call arrives when `max_delay` is 0, or
  once `max_rows` rows are waiting, else after `max_delay` **seconds** (the Python idiom, where the JavaScript and
  .NET writers take milliseconds), and takes queued calls up to `max_rows` rows. A clash starts a new append there; a
  `JazminValidationError` on a batch of more than one call is retried in halves so a bad row or filter fails only its
  own call. `flush()` writes what is waiting and waits for it; `close()` flushes then refuses further calls; it is a
  context manager (leaving the block closes it). Options that change the file as a whole (`metadata`, `grants`,
  `add_files`, `remove_files`, `columns`) are refused — use `append()` or `begin_append()` for those. Parity, not a
  format change: a merged batch is byte-for-byte the file one `append()` with the merged calls writes (held against a
  byte-equality test). A minimal internal `Transaction._commit_split()` reaches the core's `ClashMode::Split` path;
  no format member, no spec text.
- **C interface: transactions (several calls as one append).** The C ABI gains `jazmin_begin_append` → an opaque
  `jazmin_transaction`, with `jazmin_transaction_rows` (Arrow), `jazmin_transaction_csv`, `jazmin_transaction_json`,
  `jazmin_transaction_xml` (as `insert` or `upsert`) and `jazmin_transaction_delete` to collect ordered calls,
  `jazmin_transaction_commit` to write them as one append (giving the same JSON `jazmin_writer_finish` gives for an
  append), and `jazmin_transaction_rollback` / `jazmin_transaction_free`. Each row/delete call adds one ordered call
  whose data is whole in that call; the rows are read at commit, so — unlike `jazmin_append` — no file is opened and
  no lock is taken until `commit`, which takes the lock and gives it back. A clash is refused at commit with
  `JAZMIN_VALIDATION`, leaving the file byte-for-byte as it was; a committed, failed or rolled-back handle refuses
  further calls. `jazmin_append` and `jazmin_begin_append` also gain a `"now"` option (milliseconds since 1970),
  matching the JavaScript and .NET `now`. Parity, not a format change: a committed batch is byte-for-byte a single
  `jazmin_append` of the merged rows (held against a byte-equality test through the built library). The concurrent
  group writer and the Java binding follow (docs/TASKS.md).
- **Python package: a stored file's per-group actions and page in the public API (spec 6.8).** The Python binding
  now carries the format-1.7 per-file enrichment the JavaScript and .NET libraries already write and the Rust core
  round-trips. `jazmin.write(..., files=[...])`, `Writer.add_file` and `append(..., add_files=[...])` accept a file's
  `group_actions` (a dict of each file group's actions by its name, in place of `actions` for that group, the same
  shape as `actions`) and `page` (a dict `{title, online, table, pdf, actions, order}`: the file is a page of the
  document only its groups' keys know of); both need a shared (access-controlled) file and are refused otherwise. On
  the read side `reader.files` now also carries `groups` (the file's groups, for the owner and for files that are not
  shared), `group_actions` (the owner's per-group actions, when they differ) and `page`, each left out when not set.
  Parity, not a format change: the bytes go through the per-group directory encoding the core already writes, so files
  stay byte-compatible with the other libraries (held against `rust-files-enriched.jzm` and `js-files-enriched.jzm`).
- **Rust core: a stored file's per-group actions and page in the public author/read API (spec 6.8).** The core's
  public API now carries the format-1.7 per-file enrichment that the JavaScript and .NET libraries already write and
  the core already round-trips. `StoreFile` gains `group_actions` (a `Vec<(String, GroupFileActions)>`: a file group's
  name with its actions, the same shape as `actions`/`pdf`, in place of the file's actions for that group) and `page`
  (a new `GroupPage`: the file is a page of the document only its groups' keys know of, shown after `Package::pages`
  by `order`); both need an access-controlled (shared) file and are refused otherwise. On the read side,
  `EmbeddedFile` gains `groups` (present for the owner and for files that are not shared), `group_actions` (the owner's
  per-group actions, surfaced when they differ) and `page`. This is parity, not a format change: no new format member
  and no spec text — the bytes the core writes go through the same per-group directory encoding it already round-trips,
  so files stay byte-compatible with the other libraries. The Python, C and Java bindings follow (docs/TASKS.md).
- **C library: a stored file's per-group actions and page through the existing JSON (spec 6.8).** `jazmin_writer_file`
  now reads two more keys in its `file_json`, for a shared (access-controlled) file: `groupActions`, each file group's
  actions by name (`{"ZA": {"print": false}}`, the same shape as `actions`, with `pdf` either a flag or page settings)
  in place of the file's `actions` for that group, and `page`, that the file is a page of the document
  (`{title, online, table, pdf, actions, order}`). Both are refused with `JAZMIN_VALIDATION` on a file that is not
  shared. `jazmin_describe`'s `"files"` entries now also carry `groups` (the owner and single-key files), `groupActions`
  (the owner's per-group actions, when they differ) and `page`, each left out when the reader has none, like `lock`.
  This is parity with the format-1.7 fields the JavaScript and .NET libraries already write: no new exported C function,
  no ABI change and no format change — the C library reads and writes exactly the per-group directory bytes the core
  already round-trips, so the cross-library fixtures interoperate.
- **Java: a stored file's per-group actions and page (spec 6.8, format 1.7).** The Java binding reaches parity with
  JavaScript and .NET on the per-file enrichment. `FileSpec` gains `groupActions` (a map of a file group's name to its
  own actions, the same shape as the file's `actions` with `pdf` inside, in place of the file's actions for that group)
  and `page(GroupPage)` (the file is a page of the document only its
  groups' keys know of). A new `GroupPage` class carries a page's `title`, `online`, `table`, `pdf`, `actions` and
  `order`. On the read side, `StoredFile` gains `groups()` (the groups that may see the file, for the owner and for
  files that are not shared; null for an access key, which is not told them), `groupActions()` (the owner's per-group
  actions, surfaced only when they differ) and `page()`. Parity, not a format change: the Java options serialize to
  the same JSON the other libraries write, and the fields are read from `jazmin_describe`; no new format member, no
  crypto change. Both setters need a shared (access-controlled) file and are refused otherwise. Additive API: existing
  `FileSpec` and `StoredFile` uses are unchanged, and `files()` on a file without enrichment behaves as before.
- **Java: transactions (several calls as one append).** The Java binding reaches parity with the JavaScript and .NET
  `JazminTransaction` over the new C transaction ABI. `Jazmin.beginAppend(path[, AppendOptions])` returns a
  `JazminTransaction` (`AutoCloseable`) whose `insert(table, arrow)`, `upsert(table, arrow)` and `delete(table,
  filter)` collect ordered calls — each given whole in one call, as Arrow IPC bytes or an `InputStream` — and
  `commit()` writes them as one append, returning the same `Written` an append's `finish()` gives; `rollback()`
  discards them, and `close()` rolls back if the transaction was not committed. Unlike `Jazmin.append`, no file is
  opened and no lock taken until `commit`, so another writer may work on the file until then. A call that would see a
  row an earlier call adds (a delete matching it, an upsert with its key, or rows sorting before it in a sorted file)
  is a clash: `commit` is refused with `JazminValidationException`, naming the two calls, and the file is left
  byte-for-byte as it was; a committed, failed or rolled-back transaction refuses further calls. `AppendOptions` also
  gains `now(Instant)` (the version's modified time and the moment grant expiry is measured), matching the JavaScript
  and .NET `now` option, so two appends of the same rows at the same time write the same bytes. Parity, not a format
  change: a committed batch is byte-for-byte a single `Jazmin.append` of the merged rows (held against a byte-equality
  test through the built library); no new format member, no spec text and no crypto change. Additive: `JazminWriter`,
  `Jazmin.append` and the existing classes are unchanged. The concurrent group writer is still to come (docs/TASKS.md).
- **Java: the concurrent group writer (group commit).** The Java binding reaches parity with the JavaScript and .NET
  `openWriter`. `Jazmin.openWriter(path[, AppendOptions][, Duration maxDelay, int maxRows])` returns a
  `JazminAppendWriter` (`AutoCloseable`) whose `insert(rows)`, `upsert(rows)` and `delete(filter)` each return a
  `CompletableFuture<Written>` of the result of the append that wrote that call. A background thread drains a queue:
  a batch starts as soon as the writer is idle (or `maxDelay` after its first call) and takes queued calls up to
  `maxRows` rows (default 10,000), so many callers get far more rows per second than one append a call. `flush()`
  writes what is waiting now; `close()` writes it and then refuses further calls. Calls are written in call order; a
  call that would see a row an earlier call adds (a clash) starts a new append (split); a batch that fails with a
  validation error is retried in halves so the call at fault fails alone and the others are written, while any other
  error fails the whole batch. Options that every batch would write again (`metadata`, `removeFiles`, `grant`,
  `columns`) and a `delete` given as an option are refused when the writer opens. Rows are given as column-to-value
  maps (as the JavaScript and .NET writers take row objects), not as the Arrow streams `JazminTransaction` takes. It
  is safe for use from many threads at once. Parity, not a format change: each batch is a normal append, byte-for-byte
  a single `Jazmin.append` of the same calls (held against a byte-equality test). Built over the core's split-mode
  engine, reached from Java through a new **additive** C ABI function, `jazmin_transaction_commit_splitting`
  (below) — no crypto change, no spec text, no new format member.
- **C interface: `jazmin_transaction_commit_splitting`, a split-mode commit primitive.** A new **additive** ABI
  function `jazmin_transaction_commit_splitting(txn, size_t *taken_out, jazmin_buffer *result_out, jazmin_error
  **error)` writes a transaction's calls as one append in split mode: on a clash it writes the calls before the first
  clashing call (instead of refusing the whole batch, as `jazmin_transaction_commit` does) and reports through
  `*taken_out` how many were written — the primitive the Java group writer builds on. C itself gains no group writer.
  The existing `jazmin_transaction_commit` is unchanged, the ABI version is unchanged, and the header is regenerated.
- **Java ergonomics: `open(InputStream)` and wipeable `char[]` secrets (roadmap Tier-2 item 9).** The Java binding
  adds `Jazmin.open(InputStream)` and `Jazmin.open(InputStream, OpenOptions)`, which read the stream fully into memory
  and open it as `open(byte[], options)` does (the stream is read to its end but not closed); prefer `open(Path, ...)`
  for a file on disk, which reads it as it goes rather than holding the whole file. Every place a key, password or
  unlock token is accepted now has a `char[]` overload beside the existing `String` one — on `OpenOptions`,
  `CreateOptions`/`AppendOptions`/`UpdateOptions`, `CompactOptions`, `ApplyOptions`, `RotateOptions`,
  `PublisherOptions`, `Grant` and `LockSpec` — so a secret can be held in a wipeable array instead of an immutable
  `String`. (`JazminReader.unlock` stays `String`-only: a `char[]` overload beside `unlock(String, String, String)`
  would make the existing `unlock(lock, null, null)` call ambiguous, a source-compat break, so it is left as a
  follow-up — see docs/TASKS.md.) The `char[]` is encoded to UTF-8 for the C call through a `CharBuffer` (it never
  becomes a `String`), the intermediate bytes are zeroed at once, and the caller's `char[]` is zeroed in a `finally`
  once the native call returns (success or failure): each overload consumes the array it is given, so it is not reused.
  The `String` overloads are unchanged and still work. No file-format change (additive Java API only); crypto and key
  handling are untouched — the bytes that reach the C ABI are the same. The third item 9 idea, a random-access Arrow
  cursor, is deferred: Java already has single-row random access (`getRow(table, row)`, an Arrow IPC stream of one row)
  and forward Arrow streaming (`query()`), and a true seekable/windowed Arrow cursor needs a new C ABI function (a
  separate C + Java task, noted in docs/TASKS.md).
- **Streamed single-file embeds in the C library and the Java binding, the last two surfaces (roadmap Tier-2 item 7).**
  C adds a file-stream handle beside the query stream: `jazmin_open_file(reader, path, out, error)` opens a stored file
  (failing up front on a missing path or a locked file, as `jazmin_read_file` does), `jazmin_file_next(stream, out,
  error)` gives the next block in its own `jazmin_buffer` and an empty buffer at the end (exactly as
  `jazmin_stream_next` ends), and `jazmin_file_free(stream)` frees it. Java adds `JazminReader.openFile(path)`, which
  returns a `java.io.InputStream` over that handle (idiomatic Java for a byte stream, mirroring .NET's `OpenFile`),
  pulling one block at a time and reporting an error from a block — including the end-of-stream SHA-256 mismatch — as an
  `IOException` from `read(...)`. Peak memory stays at about one block (256 KiB), not the whole file. The blocks join
  back to exactly what `jazmin_read_file` / `readFile` returns, and the SHA-256 is checked after the last block. The
  streamed single-file embed is now on every surface. No file-format change (read-only); additive C ABI (a new opaque
  handle and three functions) and a new Java method.
- **Streamed single-file embeds in the Rust core and Python (roadmap Tier-2 item 7).** A single embedded (stored) file
  can now be read block by block with memory bounded to about one block, instead of being held whole. The core adds
  `Reader::open_file(path)`, which returns a `FileBlocks` iterator yielding each block's bytes (`Vec<u8>`) in order;
  Python adds `reader.open_file(path)`, which returns an iterator of `bytes`. Both mirror JavaScript's
  `openFile(path)` (a `Readable` stream) and .NET's `OpenFile(path)` (a read-only `Stream`): the blocks join back to
  exactly what `read_file`/`readFile` returns, and the file's SHA-256 is checked once the last block has been read, so
  a damaged file ends the stream with a format error. Measured with `tracemalloc` on a 64 MiB embedded file (256 blocks
  of 256 KiB): `read_file` peaks at 64.0 MiB (the whole file) while `open_file` peaks at about 512 KiB — 0.78% of the
  file size, roughly 128x less — over five runs each. `read_file` and `read_file_range` are unchanged. No file-format
  change (read-only). C and Java follow in a later change.
- **The quick whole-file check in the C library and the Java binding, the last two surfaces (roadmap Tier-2 item 8).**
  C adds `jazmin_verify_quick(reader, out, error)` beside `jazmin_verify`, and Java a `verify(boolean quick)` overload
  beside `verify()` (matching .NET's `Verify(quick: true)`). Both call the core's `Reader::verify_quick` and give the
  same result in the same shape as the full check. The quick mode is now on every surface. No file-format change
  (read-only diagnostic).
- **A quick whole-file check in the Rust core and Python (roadmap Tier-2 item 8).** The core adds `Reader::verify_quick`
  and Python a `quick` option on `reader.verify` (`verify(quick=True)`), matching JavaScript's `verify({ quick })` and
  .NET's `Verify(quick: true)`. On a plain file it checks each section's CRC-32 and envelope without decompressing it,
  several times faster; a changed decompressed length in a compressed section's envelope is not covered by its CRC-32,
  so it is left to the query that reads the section (the one thing the full check catches that the quick one does not).
  A file with a key or a password, and a shared file, are checked the same either way (their authentication tag or
  signature covers the envelope, so there is nothing to skip). The result is identical in shape to the full check
  (`checked_by`, `sections`, `bytes`, `unused_bytes`, `publisher_bytes`). The existing `verify()` / `verify` is
  unchanged. C and Java follow in a later change. No file-format change (read-only diagnostic).
- **Java: the owner-side key service and a dedicated compaction (roadmap Tier-1 items #568 and 5; the last of #568).**
  The Java library now runs a key service for a shared file, matching JavaScript, .NET, the Rust core, Python and C:
  `Jazmin.inspect` (what a file says of itself with no key — a `FileInfo` of `fileId`, `version`, `encrypted`,
  `passwordProtected`, `accessControlled`, `appended`, read from the first 64 bytes), `Jazmin.accessKeyId` (an access
  key's id, 16 hexadecimal digits — not a secret), `Jazmin.issueUnlockToken` and `Jazmin.listUnlockTokens` (the unlock
  tokens of a file's online keys, `jzu1-...`, as `UnlockTokenInfo`), `Jazmin.accessKeyOf` (the access key a file
  grants, by the key's id), and `Jazmin.issueFileUnlockToken` and `Jazmin.listFileUnlockTokens` (the unlock tokens of
  online locks, `jzf1-...`, as `FileUnlockTokenInfo`). A dedicated `Jazmin.compact` (with `CompactOptions` and a
  `CompactResult`) writes a file again in full, with the size before and after. The method names and result shapes
  mirror the reference libraries. A key or token is never put in JSON: the list methods take each token back through a
  `jazmin_secrets` set and hand the caller the token itself. No file-format change and no new cryptographic dependency
  (the C library's owner-side functions, `jazmin_inspect`/`jazmin_access_key_id`/`jazmin_issue_unlock_token`/
  `jazmin_list_unlock_tokens`/`jazmin_access_key_of`/`jazmin_issue_file_unlock_token`/`jazmin_list_file_unlock_tokens`/
  `jazmin_compact`, are reused through Panama). As a companion change, the C `jazmin_compact` now accepts `regroup` in
  its options (wired to the core's `Update::regroup`), so the Java `CompactOptions.regroup` works end to end; the C
  library already had the other file-wide write options. No format change (regroup only reorders rows physically).
- **Progress and cancel on long writes in C and Java (roadmap Tier-1 item 4).** The C library and the Java binding were
  the last two surfaces without the progress/cancel the Rust core, JavaScript, .NET and Python already had. C adds one
  function and one callback type: `jazmin_writer_on_progress(writer, callback, ctx, error)` sets a
  `jazmin_progress` — `int (*)(void *ctx, const char *stage, uint64_t done, const uint64_t *total)` — on a
  create/append/update writer handle, called as the write goes (`stage` is "sort", "write" or "indexes"; `total` is
  NULL when the rows to come are not known, as for a new file and an append); returning non-zero stops the write, which
  gives `JAZMIN_VALIDATION` and leaves a new file absent and an appended/updated file as it was. Java adds
  `JazminWriter.onProgress(ProgressListener)` with a `Progress(String stage, long done, OptionalLong total)` record
  (the upcall is this binding's first); throwing from the listener stops the write and the exception comes back out of
  the writing call, matching Python's raising callback (and JavaScript's `AbortSignal` / .NET's `CancellationToken`).
  **Deferred (narrow):** C's one-shot `jazmin_compact` (#619) takes a path, not a writer handle, so it reports no
  progress yet (docs/TASKS.md item 4). Additive C ABI (a new typedef and a new function; no existing signature
  changed) and new Java methods only — no file-format change.
- **`shapeSchema` in the Rust core and Python (roadmap Tier-2 item).** A shape can now describe its JSON output as a
  standard JSON Schema (draft 2020-12) in the core (`Table::shape_schema`, `Reader::saved_shape_schema`) and Python
  (`reader.shape_schema(shape)`), as JavaScript's `shapeSchema(reader, shape)` and .NET's `shape.ToJsonSchema(reader)`
  already do. It reads no row: the shape (or the name of a saved shape) is checked against the columns the key sees,
  then its output is described — objects list every member as required and allow no others; a column's value has its
  JSON type, plus null when the column is nullable, when it is a float (a non-finite value is null), or when it is read
  from a set that may be empty (the root); aggregates, `$value`, `$meta` and links (`$from`) are described too. The
  output matches the JavaScript and .NET references for every tested case. C and Java follow in a later change. No
  file-format change (read-only). (A found parity gap: for a column whose own type is `list` or `object`, JavaScript
  describes it in full while .NET gives `{}`; the core and Python follow JavaScript, and the divergence is recorded as
  H-117 in docs/TASKS.md for the owner to settle.)
- **`shapeSchema` in the C library and the Java binding (roadmap Tier-2 item, the last two surfaces).** C adds two
  read-only functions on an open reader: `jazmin_shape_schema(reader, shape_json, out, error)` describes the JSON a
  shape gives over the first table, and `jazmin_saved_shape_schema(reader, name, out, error)` does the same for a shape
  saved in the file by its name; each returns the JSON Schema (draft 2020-12) as JSON text in a `jazmin_buffer`. Java
  adds `JazminReader.shapeSchema(String shape)` and `JazminReader.savedShapeSchema(String name)`, each returning the
  parsed schema as a `Map<String, Object>`. Both go through the Rust core's `Table::shape_schema` /
  `Reader::saved_shape_schema`, so their output matches the core, Python, JavaScript and .NET for every tested shape
  (and, like the core, follows JavaScript on the H-117 list/object-column case above). Additive C ABI (two new
  functions only; no existing signature changed) and new Java methods only — no file-format change (read-only).
- **Compaction ergonomics in the Rust core and Python (roadmap Tier-1 item 5, H-71 parity).** `compact` (and `update`)
  now take a `regroup` option in the Rust core (`Update::regroup`) and Python (`jazmin.compact(..., regroup=True)`,
  `jazmin.update(..., regroup=True)`): in a file shared with access keys, partitioned and with no sort order (or one
  that starts with the partition column), it stores each partition's rows together, merging the many small chunks that
  appends from different keys leave behind — exactly as `write({ regroup: true })` and JavaScript's/.NET's
  `compact({ regroup: true })` do, reusing the writer's existing hold machinery. And the Rust core's compaction result
  (`Compacted::expired_grants_removed`) and Python's `jazmin.compact` result (`expired_grants_removed`) now report how
  many grants were dropped because their time had passed (spec 7.7), 0 in a file that is not shared — matching
  JavaScript's and .NET's `expiredGrantsRemoved`/`ExpiredGrantsRemoved` on their compact result, and the core's
  existing `Appended::expired_grants_removed` for an append. No file-format change (regroup only reorders rows
  physically; the count is only reporting).
- **C: the owner-side key service (#568).** The C library can now run a key service for a shared file, which only
  JavaScript, .NET, the Rust core and Python could before: `jazmin_inspect` (what a file says of itself with no key —
  JSON `{"fileId", "version", "encrypted", "passwordProtected", "accessControlled", "appended"}` from the first 64
  bytes), `jazmin_access_key_id` (an access key's id, 16 hexadecimal digits — not a secret), `jazmin_issue_unlock_token`
  and `jazmin_list_unlock_tokens` (the unlock tokens of a file's online keys, `jzu1-...`), `jazmin_access_key_of` (the
  access key a file grants, by the key's id), and `jazmin_issue_file_unlock_token` and `jazmin_list_file_unlock_tokens`
  (the unlock tokens of online locks, `jzf1-...`). A token or key is never put in JSON: the single functions return it
  in the out buffer, and the list functions put each in a caller-owned `jazmin_secrets` set and name it in their JSON
  (`"token": "unlockToken.0"`), to be read back with `jazmin_secrets_get`. All need no reader and are safe from any
  thread. The Java methods on these, and a dedicated `jazmin_compact`, follow in later changes. No file-format change
  and no new cryptographic dependency (the core's owner-side functions are reused).
- **A reader can follow a file to its new versions, in the Rust core, Python, C and Java (J-11 parity).** `changed()` tells a
  reader opened from a path whether its file is no longer the version it opened — an append added a version, or an
  update, compaction or key rotation replaced it — and `refresh()` returns a reader of the new version, or the same
  reader when nothing changed, leaving the old reader reading its own version until it is dropped. The check is cheap
  (the file's id, size, last 44 bytes and header envelope) and does not count an unfinished append as a change; a reader
  opened from bytes has no path and refuses both. JavaScript and .NET already had this; the Rust core
  (`Reader::changed`, `Reader::refresh`), the Python reader (`reader.changed()`, `reader.refresh()`), the C library
  (`jazmin_reader_changed`, `jazmin_reader_refresh`) and the Java reader (`JazminReader.changed()`,
  `JazminReader.refresh()`) now follow; a reader cache follows in a later change. No file-format change.
- **A reader cache across all six surfaces (`JazminReaderCache`, J-11 parity).** A server that keeps one file per
  tenant can keep readers open across requests instead of opening a file each time: `JazminReaderCache::new(max)` and
  `.open(path, &options)` lease a reader, following each file to its new versions with `changed()`/`refresh()` and
  keeping at most `max` open (the least recently used dropped first). It mirrors the JavaScript and .NET caches —
  entries keyed by the path and an HMAC-SHA256 of the opening key, password and unlock token under a per-cache secret
  (no key is a map key); an expired or revoked key refused exactly as `open()` refuses it, never served; a reader whose
  lease opened a lock not shared with the next request. The C library adds `jazmin_reader_cache_new`,
  `jazmin_reader_cache_open` (a lease), `jazmin_reader_cache_lease_reader`, `jazmin_reader_cache_lease_free`,
  `jazmin_reader_cache_clear` and `jazmin_reader_cache_free`. Python adds `jazmin.ReaderCache(max=100)` whose `open`
  returns a lease used as a context manager (`with cache.open(path, key=...) as reader:`), plus `clear()`, `close()`,
  `max` and `len()`. Java adds `JazminReaderCache` (`AutoCloseable`) whose `open` returns a `JazminReaderLease`
  (`AutoCloseable`, `reader()`/`release()`), plus `clear()`. The Rust core, JavaScript and .NET already had it; now all
  six agree. No file-format change and no new cryptographic dependency (the core's existing HMAC-SHA256 is reused).
- **C: a dedicated `jazmin_compact` (#568).** The C library can now rewrite a file in full (spec 11.1) in one call,
  which before took a whole no-change update through the writer: `jazmin_compact(path, key, password, options_json,
  out, error)` leaves out the rows that appends deleted or replaced, drops the versions before the last, makes each
  index one piece again, and gives JSON `{"tables": [...], "bytesBefore", "bytesAfter"}` — the two sizes read while the
  file's lock is held, so they are of the version read and the version written, and `tables` as `jazmin_writer_finish`
  gives it. `options_json` is NULL or the file-wide options to write with (`codec`, `level`, `chunkRows`, `chunkBytes`,
  `compactIndexes`); the row and share options an update takes are refused. A shared file compacts with its owner key,
  as JavaScript and .NET already allowed. JavaScript, .NET and the Rust core already had `compact`. No file-format
  change. (`regroup` and the dedicated `compact` in Java are added above.)
- **A reader reports a password file's KDF count (issue #574, decision 3a).** `describe` now carries `kdfIterations`
  for a file encrypted with a password (spec 7.2) — the PBKDF2 rounds it was written with — and leaves it out for any
  other file. JavaScript (`reader.kdfIterations`), .NET (`JazminReader.KdfIterations`) and the Rust core already
  exposed the count; this adds it to the Python reader (`reader.kdf_iterations`), the C library's `jazmin_describe`
  JSON, and the Java reader (`FileDescription.kdfIterations()`), so all six surfaces agree. A conformance case now
  proves an update keeps the count. No file-format change (the count is already stored).
- **Conformance suite: a writer that finds another at work (issue #574, `sequences/one-writer`).** New `sequences`
  cases prove that one writer works on a file at a time, kept by a lock file beside it (`<file>.lock`, spec 11.2): with
  another writer's lock in force, an append, an update or an applied change file is refused, the file is left byte for
  byte as it was with nothing of a writer's own beside it, and the lock file is kept with the bytes it held (no library
  touches a lock it did not make); once the lock is gone the same step is done, and readers are never blocked. A step
  the writer must refuse for another reason leaves no lock behind. All six runners (JavaScript, .NET, the Rust core,
  Python, C and Java) learned the runner-driven `hold` and `release` steps and a step's `refused: another-writer`
  expectation (any error passes, with the file and lock checks). No change to any library or to the file format.
- **Conformance suite: stored files through a shared file's changes (issue #574, `sequences/files` and
  `sequences/files-with-a-key`).** New `sequences` cases prove that stored files (spec 6.8) are carried through the
  owner's updates and appends and are added, replaced and removed by them, with their file groups and locks: each key
  lists and reads the files it is granted and no others; a partition's file group opens for a `*` key only once the
  partition has rows; a locked file reads only once its lock is opened, and a lock may be given a new password; a key
  or password file gains its first file this way, which makes the keyring's file-encryption secret, and an update keeps
  a password file openable with its password (its KDF count is kept); narrowing a key's file groups by an append is
  refused and leaves the file as it was. All six runners (JavaScript, .NET, the Rust core, Python, C and Java) learned
  the new step members (`addFiles`, `removeFiles`, `locks`, a grant's `files`, and a step's `expect`); each library
  makes the files and reads them back, and the core's, C's and Java's are read by JavaScript and .NET too. No change to
  any library or to the file format.
- **Conformance suite: writing a file with a key or a password, and writing stored files (issue #574, `write/encrypted`
  and `write/files`).** New cases prove that a writer encrypts every section with a master key or a password (opened
  only by the right one, and with no Unicode normalization of a password — its own UTF-8 bytes), writes a password
  file at the KDF count it is given and refuses a count below the floor (1,000) or above the reference limit
  (10,000,000), and stores files read back whole, by range (across a block's end, to the end and past it) and with
  their actions — plain, with a key and with a password. All six runners (JavaScript, .NET, the Rust core, Python, C
  and Java) learned the new `write` members (`key`, `password`, `kdfIterations`, `files`) and a check's `open`; every
  library writes each case and reads it back, and the core, C and Java files are read by JavaScript and .NET too (CI's
  "Core writes" job). No change to any library or to the file format.
- **Conformance suite: every case file is checked against `case.schema.json` on each build, and the schema brought up
  to date (issue #574, groundwork).** `scripts/make-conformance.mjs` — and its `--check`, which `npm test` runs —
  now validates each file under `spec/conformance/cases` against `spec/conformance/case.schema.json` with a JSON
  Schema validator kept as a development dependency of `js/` (not the library), and fails if one does not match, so
  the schema never lags the cases. The schema gained the members today's cases already use but it had drifted behind:
  the `access` read and its result, a sequence file's `locks`, `access.columnGroups`, a grant's `expires`, a column's
  `mask`, an `update` step's `masks`, and the full `open` (key, password, unlock) on a sequence check. No change to
  any library or to the file format.
- **.NET: render a document to PDF or an image (`Jazmin.Playwright`, a new package) — `JazminDocument.RenderPdfAsync`
  / `RenderImageAsync` and `JazminDocument.CheckPageSettings` (parity with the JavaScript `renderPdf` / `renderImage`
  / `checkPageSettings` and the Python `render_pdf` / `render_image`, issue #569).** Given a Microsoft.Playwright
  browser (Chromium) you supply, `RenderPdfAsync(path, browser)` opens the file's document (its `package` entry page,
  or `Entry`), gives it the viewer's `window.jazmin` API (`mode` 'print') answered from the file, and returns the PDF
  bytes; `RenderImageAsync` returns an image (PNG by default). `Filter` limits the document to those rows (and each
  other table it fits); `TableFilters` gives another table its own; `PdfDefaults`/`Pdf`, `WaitFor` (`Ready`/`Load`),
  `TimeoutMs`, `OnReady` and `OnDownload` work as in JavaScript, and page settings follow the same precedence. Only
  the package's files and its allowed origins are reachable; everything else is refused, in a browser context of its
  own. The `window.jazmin` source is the one shared file (`js/src/document-api.js`), embedded straight into the
  package and checked byte-for-byte against it, so a document renders the same in .NET, JavaScript, Python and the
  viewer. Microsoft.Playwright is a dependency of the new `Jazmin.Playwright` package (you hand it the `IBrowser`), so
  the core `Jazmin` package gains nothing; launched with `Channel = "chrome"` it drives the system's own browser, so
  none is downloaded. Held by `dotnet/tests/Jazmin.Playwright.Tests` (the value bridge, the sort, the tables and
  dispatch, page settings, the byte-for-byte bundled source, and an end-to-end render in a real browser). No change to
  the file format.
- **Python: render a document to PDF or an image (`jazmin.render_pdf` / `jazmin.render_image`), and
  `jazmin.check_page_settings` (parity with the JavaScript `renderPdf` / `renderImage` / `checkPageSettings`, issue
  #569).** Given a Playwright browser (Chromium) you supply, `render_pdf(file, browser=...)` opens the file's document
  (its `package` entry page, or `entry=`), gives it the viewer's `window.jazmin` API (`mode` 'print') answered from
  the file, and returns the PDF bytes; `render_image` returns an image (PNG by default). `filter=` limits the document
  to those rows (and each other table it fits); `table_filters=` gives another table its own; `pdf_defaults=`/`pdf=`,
  `wait_for=` ('ready'/'load'), `timeout=`, `on_ready=` and `on_download=` work as in JavaScript, and page settings
  follow the same precedence. Only the package's files and its allowed origins are reachable; everything else is
  refused. The `window.jazmin` source is the one shared file (`js/src/document-api.js`), bundled and checked
  byte-for-byte against it, so a document renders the same in Python, JavaScript and the viewer. Playwright is a test
  dependency only — the caller supplies the browser, so the package gains no runtime dependency. Held by
  `python/tests/test_render.py` (the value bridge, the sort, the tables and dispatch, and an end-to-end render in a
  real browser). No change to the file format.
- **Python: progress on `append`, and the core `Appending::on_progress` behind it (parity, roadmap Tier 1 item 4).**
  `jazmin.append(..., progress=fn)` now calls `fn` with a dict as the append writes — `stage` (`'write'` as each chunk
  of rows is written, `'indexes'` as a table's indexes are built), `done`, and `total` (None: an append does not know
  how many rows are to come) — as `write`, `update` and `compact` already do. An error the callback raises stops the
  append, is raised in its place, and leaves the file exactly as it was (spec 11.2); Ctrl+C stops it too. The Rust
  core gains `Appending::on_progress`, which forwards to the writer; the C and Java bindings can use it next. Held by
  `python/tests/test_append.py` and a core test in `rust/jazmin/src/append.rs`. No change to the file format.
- **.NET: a public `DocumentPolicy` in the core `Jazmin` package (spec 6.8, issue #569).** `DocumentPolicy.For(package,
  self)` returns the Content-Security-Policy the viewer gives a document — the same text as the JavaScript
  (`documentPolicy`) and Python (`document_policy`) libraries — and `DocumentPolicy.Sandbox` is the sandbox directive.
  It was `internal` in `Jazmin.AspNetCore`, reachable only through `MapJazminFiles`; the single implementation now
  lives in the core package, so any host (Blazor, a plain `HttpListener`, a web view that intercepts requests) can
  set the same policy. `Jazmin.AspNetCore` calls the core one (no second copy to drift). Held to the viewer's strings
  by `DocumentPolicyTests` in the core test project, which does not reference `Jazmin.AspNetCore`. Read-path only; no
  change to the file format.
- **Python: a `.jzm` as a portable script — `jazmin.portable_script` (spec 6.8, issue #569).** Writes a file as a
  script a page opened from disk can load (`JazminBrowser.openScript()`), registering it as base64 in
  `globalThis.JazminScripts`; the file inside stays encrypted, so the page still needs the key. `file` is a path or
  bytes; anything under 64 bytes or without the `JZM1` magic is refused, and a file too large for a browser script
  (about 380 MB) is refused with the shared message. The text is **byte-for-byte** the JavaScript
  (`portableScript`) and .NET (`JazminFile.PortableScript`) output — proven by `python/tests/test_portable.py`
  against the same `js-key.jzm` fixture and the name-quoting cases the JavaScript and .NET suites use (quotes,
  backslashes, control characters, a lone surrogate, non-ASCII kept raw). Read-path only; no change to the file
  format.
- **Python: serve a file's embedded files — `jazmin.document_policy`, `jazmin.file_handler`, `jazmin.serve_files`
  (WSGI) and `jazmin.serve_files_asgi` (ASGI) (spec 6.8, issue #569).** The same helpers the JavaScript library has,
  ported to Python with no new dependency. `file_handler(reader)` answers a request for one of the reader's embedded
  files by path with a `FileResponse` (`status`, `headers`, `body()`, `chunks()`): only files the key can see are
  served (404 otherwise), a file behind a lock the reader has not unlocked is 403 before any header (spec 6.8.1), one
  byte range per request (206), an ETag from each file's SHA-256 (304), and pages and SVG get the document's
  Content-Security-Policy (and, by default, a sandbox). `serve_files(reader, prefix=…, fallback=…)` is a WSGI
  application (Flask, Django, `wsgiref`) and `serve_files_asgi` an ASGI one (Starlette, FastAPI), each streaming the
  body a 256 KiB block at a time so a large file is never held whole, and a whole file's SHA-256 checked at the end.
  `document_policy(reader.package)` builds the viewer's policy string, byte-for-byte the JavaScript and .NET text.
  Held to the JavaScript and .NET answers by `python/tests/test_server.py`. Read-path only; no change to the file
  format.
- **Java: import XML — `Jazmin.xmlColumns` and `JazminWriter.xml` / `upsertXml` (spec 10.3, issue #573).**
  `Jazmin.xmlColumns(bytes|Path, XmlOptions)` works a table's columns out from the canonical tabular XML shape
  (`<jazmin><row><id>1</id>…</row></jazmin>`), with `XmlOptions.inferTypes(false)` to keep every column text;
  `JazminWriter.xml(...)` gives a table's rows, and `upsertXml` upserts by the key columns in an append or update.
  `xmlColumns(Path)` and `xml(Path)` **stream the file a block at a time**, as CSV does, so a file of any size is read
  with bounded memory (the whole-bytes and `InputStream` forms hold the document). Binds the C interface's
  `jazmin_xml_columns` / `jazmin_writer_xml` (the core's streaming `xml_columns` / `XmlRows`), held to the shared
  `xml.json` vectors by `XmlTest` as bytes, read whole from a stream, and streamed from a file (the JavaScript, .NET,
  Rust-core, Python and C libraries run the same vectors).
- **C interface: import XML — `jazmin_xml_columns` and `jazmin_writer_xml` (spec 10.3, issue #573).**
  `jazmin_xml_columns` works a table's columns out from XML bytes or a file (as the JSON that `jazmin_create` takes),
  with `{"inferTypes": false}` to keep every column text; `jazmin_writer_xml` gives a table's rows from the canonical
  tabular shape (`<jazmin><row><name>Ann</name>…</row></jazmin>`), given whole as bytes **or streamed from a file path
  a block at a time** (`from_path`, `data` NULL and `len` 0), so a file of any size is read with bounded memory — the
  import's peak measured flat at ~21 MB for a 52 MB and a 419 MB file (8× larger). Each element names a column; an
  element that is no column is left out, a column no row has is null; a DOCTYPE, non-well-formed XML and non-UTF-8
  bytes are refused. Binds the core's streaming `jazmin::xml_columns` / `jazmin::XmlRows`, so the C++, Swift and Go
  libraries that bind the C interface get it too. The header (`include/jazmin.h`) is regenerated, and
  `rust/jazmin-c/tests/conformance.py` runs the shared `xml.json` vectors (487 texts and 98 files of bytes, each as
  bytes and streamed from a file) through the built library.
- **Python: import XML into a file — `jazmin.from_xml` and `jazmin.import_xml_file` (spec 10.3, issue #573).**
  `from_xml(xml, file, *, columns=None, infer_types=True, **writer_options)` makes a file from XML text or bytes;
  `import_xml_file(path, file, ...)` from a file, read a block at a time so a file of any size takes one block and the
  row being built (not the whole file in memory). The XML is the canonical tabular shape (`<jazmin><row><name>Ann
  </name>…</row>…</jazmin>`, spec 10.3): a field's element name is its column, or `<field name="…">` for a name that
  is not an element name. Columns are worked out from the rows (the same inference as the other libraries) or given,
  and every `Writer` option (`key`, `indexes`, `sorted_by`, `metadata` and the rest) applies. A DOCTYPE, a document
  that is not well-formed XML 1.0, and bytes that are not UTF-8 (`XML is not UTF-8 text`) are refused, and no file is
  left. The reading and writing are done by the core (`xml_columns`, `XmlRows`), a block at a time; nothing of the XML
  is made into Python values. Held to the shared vectors (`python/tests/test_xml.py`, 487 `reads` and 98 `bytes`).
  Measured (200,000 rows / 19.06 MB): `import_xml_file` grows the peak working set ~2.0 MB (~0.11× the file) against
  `from_xml` holding the whole bytes at ~21 MB.
- **Java: import JSON — `Jazmin.jsonColumns` and `JazminWriter.json` / `upsertJson` (spec 10.1, issue #573).**
  `Jazmin.jsonColumns(bytes|Path, JsonOptions)` works a table's columns out from JSON (an array of objects, JSON
  Lines, or a single object), with `JsonOptions.detectDates`; `JazminWriter.json(...)` gives the rows, the counterpart
  of `JazminWriter.csv`, with `upsertJson` for an append or update. As for XML, `jsonColumns(Path)` and `json(Path)`
  stream the file a block at a time (the C interface's `from_path`), so a file of any size is read with bounded memory;
  the `byte[]` and `InputStream` forms give the document whole. Binds the C interface's `jazmin_json_columns` /
  `jazmin_writer_json`, held to the shared `json.json` vectors by `JsonTest` (each entry as bytes, read whole from a
  stream, and streamed from a file; the JavaScript, .NET, Rust-core, Python and C libraries run the same vectors).
- **C interface: import JSON — `jazmin_json_columns` and `jazmin_writer_json` (spec 10.1, issue #573).**
  `jazmin_json_columns` works the columns out from JSON (as the JSON that `jazmin_create` takes); `jazmin_writer_json`
  gives a table's rows as a JSON document (an array of objects, JSON Lines, or a single object), the counterpart of
  `jazmin_writer_csv`. Like `jazmin_writer_xml`, both take a `from_path`: the JSON is given whole as bytes (`data` and
  `len`), or **streamed from a file path a block at a time** (`from_path`, `data` NULL, `len` 0), so a file of any size
  is read without being held. A member is a column by its name, read as the column's type; a member that is no column
  is left out, a column an object leaves out is null; a document whose bytes are not UTF-8 is refused. This is what
  Python's JSON import (below) uses, now from C, so the C++, Swift and Go libraries that bind the C interface get it
  too. Measured (200,000 rows / 12.39 MB array, release, median of 3): a from-path import's peak working set is ~6.6 MB
  against ~19.0 MB passing the bytes whole — the ~12.4 MB file is no longer resident, so the peak stays flat as the
  file grows. The header (`include/jazmin.h`) is regenerated, and `rust/jazmin-c/tests/conformance.py` runs the shared
  `json.json` vectors through the built library (each as bytes and streamed from a file).
- **Python: import JSON into a file — `jazmin.from_json` and `jazmin.import_json_file` (spec 10.1, issue #573).**
  `from_json(json, file, *, columns=None, detect_dates=False, **writer_options)` makes a file from JSON text or bytes;
  `import_json_file(path, file, ...)` from a file, read a block at a time so a file of any size takes one block and
  the one object being read (not the whole file in memory). The JSON is an array of objects, JSON Lines, or a single
  object; the columns are worked out from the objects (the same inference as the other libraries) or given, and every
  `Writer` option (`key`, `indexes`, `sorted_by`, `metadata` and the rest) applies. A file whose bytes are not UTF-8
  is refused (`JSON is not UTF-8 text`) and none is left. The reading and writing are done by the core
  (`json_columns`, `JsonRows`) a block at a time; nothing of the JSON is made into Python values. Held to the shared
  vectors (`python/tests/test_json.py` over `spec/conformance/json.json`). Measured (200,000 rows / 12.39 MB):
  `import_json_file` grows the peak working set ~2.2 MB (~0.18× the file) against `from_json` holding the whole bytes
  at ~14.6 MB.
- **Rust core: a table can be read from JSON (spec 10.1), the first core-backed library to do so (issue #573).**
  `json_columns` works the columns out from the objects — type inference (int, float, bool, string; nested arrays and
  objects as `json`), first-seen column order and nullability — exactly as `js/src/schema.js` does; `JsonRows` reads
  each object's values as the columns say; and `read_json_objects` takes a file as an array of objects, as JSON Lines,
  or as a single object. It is held to the shared `reads` baseline (`rust/jazmin/tests/json.rs`, the 17 vectors). This
  is internal plumbing for now: the Python, C and Java bindings that expose it, and the XML half of #573, are still to
  come, so no published package changes yet. The objects are read one at a time, a block of input at a time (as the
  XML reader is), so the peak memory does not grow with the file: `json_columns` and `JsonRows` take any `Read` (a
  file streams a block at a time; `&[u8]` reads whole bytes a block at a time). Measured on a 12.39 MB array of
  200,000 rows (release, median of 5): the read path's peak falls from 61.1 MB whole-parsed to 0.19 MB streamed (one
  64 KiB block and the one object being read), and the import is a touch faster (298 → 250 ms) with no `Vec` of every
  object to build; read straight from a file the whole peak is 0.19 MB (0.015× the file) against 73.5 MB (5.9×)
  before. The shipped bindings still pass the bytes whole for now (so the file is held once); a file-path form for
  them that reads a file without holding it is the recorded follow-up (`docs/TASKS.md` C-3).
- **Conformance: JSON that is read from a file now has `reads` vectors (spec 10.1).** `spec/conformance/json.json`
  gains a `reads` list beside `bytes`: 17 JSON texts, each read with the columns worked out or with them given, with
  the columns, rows and the rows as CSV (`written`) that every library must give. They hold only what the JavaScript
  and .NET libraries already agree on — type inference (int, float, bool, string, nested values as `json`),
  nullability, first-seen column order, both file forms (an array and JSON Lines), and columns given with coercion and
  a missing field as null. Run by `js/test/json-vectors.test.js` and the .NET `JsonVectorTests`. The open differences
  stay out until they are decided (numbers H-84, a value not of its column H-103, which files are read H-109). This is
  the shared baseline the Rust core's JSON import (issue #573) will be held to.
- **Rust core: XML import (spec 10.3).** The core reads the canonical tabular XML shape
  (`<jazmin><row><name>Ann</name>…</row>…</jazmin>`) into columns and rows, the counterpart of the CSV import and of
  the XML export the core already had. New `jazmin::xml_columns` (work out the columns, with or without type
  inference) and `jazmin::XmlRows` (the rows, as the columns worked out or with columns given, each element naming its
  column). It is a small parser for tabular XML, not a general XML parser: it enforces XML 1.0 well-formedness so a
  file that is not XML is refused, never read as other rows than it holds, and it reads values as CSV does (spec
  10.2). The answers match the JavaScript and .NET libraries, held to them by the 585 shared vectors in
  `spec/conformance/xml.json` (487 texts and 98 files of bytes): the same columns, rows and CSV, the same refusals
  word for word where the rule is the spec's, and a refusal (each parser in its own words) where the text is not
  well-formed. A file whose bytes are not UTF-8 is refused (`XML is not UTF-8 text`). No change to the file format.
  This is a step of #573 (JSON/XML import in the core → Python, C, Java). The parser reads a block at a time and gives
  one `<row>` as its `</row>` closes, over a buffer that holds no more than one 64 KiB block and the row being built,
  so the peak does not grow with the file (like the JavaScript library's importer). Measured on 200,000 rows / 18.86 MB
  (release, median of 3), the import reader's peak heap falls from 51.2 MB to 0.19 MiB (2.72× → 0.011× the file), for
  about 8% more time (0.50 → 0.54 s); the 585 `xml.json` vectors and the fuzz target stay green.
- **.NET: Arrow interop (IO only, no format change).** The main `Jazmin` package reads and writes Apache Arrow IPC
  streams itself, hand-rolling the FlatBuffers schema and record batches in managed C# to match the byte format the
  Rust core produces — so the package stays **dependency-free** (`Jazmin.csproj` keeps zero `PackageReference`s). New
  on `JazminReader`: `ToArrowIpc(filter, options, masked, revealMasked, revealOnly)` (a query's rows as an Arrow IPC
  stream, with the same filter/`Select`/`Offset`/`Limit`/`Reverse` and masked-view controls as `Find`/`ExportView`;
  equivalent to Python's `to_arrow_ipc`), `GetRow(row)` (one row by its **stored** index as a one-row stream, the
  stored-index single-row primitive; throws on an out-of-range or deleted index) and `GetRows(start, count)` (a
  **live-row window** — a thin convenience over the windowed query: the same rows as `ToArrowIpc` with `Offset = start`
  and `Limit = count`, so logical, not stored-index, and deleted rows are skipped; `start` past the last live row gives
  a valid empty stream and `count` is clamped. The same logical contract on every surface; a sibling core/C PR adds the
  matching `get_rows`). On `JazminArrow` (static): `ArrowColumns(ipc)` (column discovery from a schema, like C's
  `jazmin_arrow_columns`) and `ReadRows(ipc, columns?)` (an Arrow stream's rows as a table's rows, for a writer or an
  append/update's `Insert`); on `JazminWriter`: `WriteArrow(ipc)`. The Arrow bytes are the Apache Arrow columnar
  format (version 1, metadata version 5), the same the core, Python and C libraries read and write, with
  `jazmin:type=decimal` field metadata and the `arrow.json` extension type; validated by cross-parsing with
  Apache.Arrow and by round-trip of every column type. A new optional **`Jazmin.Arrow`** package (modelled on
  `Jazmin.Playwright`) references the `Apache.Arrow` NuGet and adds object conversions over this raw surface —
  `ToArrow`/`ToArrowBatches` → `Apache.Arrow.Table`/`RecordBatch`, `FromArrow(table/batch)` → rows, and
  `WriteArrow(table/batch)` — mirroring Python's optional `pyarrow` extra; the main package works fully without it.
- **Java: a positioned window of live rows (`JazminReader.getRows`), binding the core's `jazmin_get_rows` (IO only, no
  format change).** `getRows(String table, long start, long count)` and the first-table overload `getRows(long start,
  long count)` return the `count` **live** rows starting at the `start`-th live row as one Arrow IPC stream, bound over
  the C ABI's `jazmin_get_rows` through Panama next to the existing `getRow`. It is a thin convenience over a windowed
  query: byte-for-byte identical to draining `query(new Query().table(table).offset(start).limit(count))` into one IPC
  stream, so these are **logical (live-row)** positions and deleted rows are skipped — unlike `getRow(row)`, which stays
  the **stored-index** single-row primitive and errors on a deleted or out-of-range stored index; the two are not
  interchangeable. A `start` at or past the live-row count gives a valid empty stream, `count` is clamped to the live
  rows from `start` on (never an overrun error), and `count == 0` gives an empty stream; a negative `start` or `count`
  is refused. Additive — `getRow`, `query` and the other methods are unchanged. The same logical contract as the core,
  C, Python and .NET surfaces.
- **.NET: `JazminFile.PortableHtml`, a framework-agnostic `JazminFileHandler` in core, and page-settings validation
  moved into core — the last of #569 for .NET (presentation/IO only, no format or crypto change).**
  `JazminFile.PortableHtml(path | bytes, name)` writes a portable copy of a .jzm — the web viewer as one HTML file
  with the file inside, offline — **byte-for-byte identical** to the JavaScript library's `portableHtml`. The viewer
  assets (`js/viewer/` and the built `js/browser/jazmin-browser-*.js` reader) are embedded straight from the
  repository as `EmbeddedResource`, the way `PortableScript` and `Jazmin.Playwright`'s `document-api.js` are sourced,
  so there is no hand-copied content to drift; core `Jazmin` stays dependency-free. `JazminFileHandler` (core) answers
  requests for a reader's embedded files by path with no web framework — the .NET companion to JavaScript
  `createFileHandler` and Python `file_handler` — with byte ranges (206/416), ETags (304), HEAD, the document policy
  (and a sandbox by default) on pages and SVG, and a 403 for a file behind a lock the reader has not unlocked (spec
  6.8.1), checked live; `Jazmin.AspNetCore`'s `MapJazminFiles` now calls it, with its public behaviour unchanged. Page
  settings from an untrusted place are now validated by `JazminPageSettings.Check` in core, so the check needs no
  Microsoft.Playwright; `Jazmin.Playwright`'s `JazminDocument.CheckPageSettings` delegates to it. New tests in
  `dotnet/tests/Jazmin.Tests/PortableHtmlTests.cs` (mirroring `js/test/portable.test.js`, plus a byte-for-byte check
  against node), `FileHandlerTests.cs` (mirroring `js/test/server.test.js`) and `PageSettingsTests.cs`.

### Changed
- **`icontains` now matches by Unicode simple case folding** (spec 9.2), so every library gives the same answer for a
  query on non-ASCII text. Before, the Rust core and JavaScript folded with full Unicode lowercasing while .NET used
  `OrdinalIgnoreCase`, so the same file and the same `{ "name": { "icontains": "…" } }` could match in one library and
  not another. Simple case folding (the `CaseFolding.txt` mappings of status C and S, each code point folded to one) is
  locale- and context-free and 1:1, so it folds a string identically everywhere: a final sigma `ς` now matches `Σ`/`σ`,
  `ẞ` folds to `ß`, the Kelvin sign `K` to `k`; `İ` has no simple fold (so it is not the ASCII `i`), a fullwidth `Ａ`
  folds to the fullwidth `ａ` (not ASCII `a`), and accents are kept (`café` does not match `cafe`). It stays a case fold
  only, narrower than the `nocase` sort collation (6.7). The table is generated from `CaseFolding.txt` and carried
  byte-identical in Rust, JavaScript and .NET (`js/scripts/make-case-fold.mjs`). No stored bytes change — `icontains`
  is evaluated at query time and no index is touched (the trigram index stays ASCII-only, a superset pre-filter) — but
  a query over non-ASCII text may now select different rows; this is the intended correction. A new conformance case
  (`write/basics/icontains-case-fold`) proves every implementation folds alike.
- **A `datetime` now holds only the proleptic Gregorian years 1 to 9999** (spec 5.1), from `0001-01-01T00:00:00.000Z`
  to `9999-12-31T23:59:59.999Z` (−62135596800000 to 253402300799999 ms). This is the range of .NET's `DateTime`, so
  every library can now hold every value the format allows — previously the Rust core and the JavaScript library wrote
  and read instants up to ±271,821 years that .NET could not represent at all. A value outside the range is refused on
  **write** (a validation error) and on **read** (a format error): a clean break, not a clamp, and old out-of-range
  values are not read (no published fixture carries one, confirmed before this change). Enforced in the Rust core (so
  C, Python, Java, Go, Swift and C++ too), the JavaScript library and its browser reader, and the .NET library. A new
  conformance case (`write/basics/datetime-edges`) round-trips the upper edge (9999-12-31) and values around the epoch
  through every implementation; the lower edge (0001-01-01) is checked in each reference library's own tests, and the
  write and read refusals in each library's unit tests (docs/TASKS.md H-127 notes why the lower edge is not yet in the
  shared case). No format version bump: the encoding is unchanged, only the value range it admits (design note
  `docs/design/datetime-range.md`).
- **The file handler answers 403 for a file behind a lock the reader has not unlocked (spec 6.8.1), decided before
  any header is written** (issue #569). JavaScript's `serveFiles` / `createFileHandler` wrote 200 and the file's
  headers and then failed mid-stream when the read hit the lock; .NET's `MapJazminFiles` threw after staging the
  headers. Both now fail closed with 403 (HEAD the same) and send nothing of the file; Python's new `file_handler`
  does the same. The caller can `unlock()` the reader first to serve it; the lock state is checked live, so an unlock
  on the same reader is seen at once. New tests in `js/test/server.test.js`, `dotnet/tests/.../AspNetCoreTests.cs` and
  `python/tests/test_server.py`.

### Fixed
- **File versions, pre-release hardening (`#305` item 3).** The reader cache now makes the version a reader opened
  (the `as_of` / `asOf` / `AsOf` option) part of its cache key, so an as-of reader and a newest-version reader of the
  same file and key are never handed out for one another (Rust, JavaScript and .NET). A reader opened as of an earlier
  version is a fixed snapshot: it no longer reports itself changed after every append, nor rescans to its version on
  `refresh()`. The C interface refuses a non-number `asOf` in `options_json` by name, instead of letting `"2"` set the
  access-state folder (and open the newest version) or `false` turn the access-state record off; the Go module
  validates `WithOpenOptions` when it is combined with `WithAsOf` (a JSON null, a non-object or trailing data is
  refused, not a panic or a silent drop). Reading a damaged file is hardened too: a header `previous` near `u64::MAX`,
  and a zero-length-header trailer, are rejected cleanly rather than overflowing the bounds check or standing in for a
  version chain.
- **File versions, two review follow-ups (`#305` item 3).** Enumerating versions now *validates* each `previous` link
  before following it: because a writer that preserves unknown header fields can copy `previous` across an append, the
  reader trusts it only when it points to the version exactly one older (its `append_count` is one less), and otherwise
  reaches the previous version by the backward trailer scan — a stale pointer no longer drops a version from the list
  or attributes its note to the wrong one. And opening a file **as of** an earlier version keeps the clock-rollback
  guard on the *newest* version's write time, so an expiring access key cannot read an old version by winding the
  system clock back to before the newest append (spec §7.7 / §11.3). No change to what is written. Both fixes are in
  every surface: the two libraries (JavaScript and .NET) and the Rust core that backs the C, Python, Java, Go, Swift
  and C++ bindings.
- **Command-line tool: a too-large `--kdf-iterations` is refused, not truncated.** The KDF iteration count (from the
  `--kdf-iterations` option of `create`/`convert`, or `kdfIterations` in a write spec) was cast straight to the 32-bit
  field the format stores it in, so a value above `u32::MAX` wrapped around — a count like `4294968960` became `1664`,
  silently weakening a password-derived key to near the minimum cost instead of failing. The tool now rejects a value
  that does not fit (a clean usage error), and a spec's `kdfIterations` must be a whole number in range. Library
  behaviour is unchanged; this was only the command-line tool's option parsing.
- **Python: the server-side renderer keeps only clean https `allowedOrigins`.** When `render_pdf`/`render_image`
  renders a document, the page's network requests are gated two ways: the document's Content-Security-Policy (already
  built from clean https origins only) and the render route interceptor's allow-list. The interceptor's allow-list was
  built from the file's `allowedOrigins` verbatim, so a crafted or non-conformant file could list an `http://` or
  loopback origin that the CSP dropped but the interceptor still let a page reach by a top-level navigation. It now
  uses the same clean-https filter as the CSP (and as the JavaScript and .NET readers), so the interceptor can never be
  wider than the policy. The origin check also now matches `new URL(o).origin === o` exactly, rejecting a written-out
  default port (`:443`), a mixed-case host and userinfo — the few forms Python accepted but JavaScript/.NET dropped.
  A conformant writer never emits these, so written files are unaffected.
- **Core: a `json` value of the JSON literal `null` is refused on write.** The format spec (§5.1) says a `json`
  value must never be the JSON literal `null` — that is a null cell. The core writer accepted an explicit
  `Value::Json(Json::Null)` anyway and stored a present `json` cell holding `null`, which each implementation then read
  back differently. The writer now rejects it with a clear validation error, naming the column. This was only
  reachable by constructing the value directly through the Rust core API (and so affects the C, Python, Java, Go,
  Swift and C++ bindings that share the core); the import and conversion paths already fold a JSON `null` to a null
  cell, and the .NET and JavaScript libraries already treat it as a null cell, so no written file changes.
- **.NET: Arrow timestamps are read with integer math, and an out-of-range instant is a `JazminException`.** When the
  optional Arrow-in path read a microsecond or nanosecond timestamp, it converted it to milliseconds with a
  floating-point division, which loses precision past 2^53 and could round a large nanosecond instant up across a
  millisecond boundary — reading it one millisecond too high, and disagreeing with the Rust core (which C, Python,
  Java, Go, Swift and C++ share) and with pandas/pyarrow, whose default resolution is nanoseconds. .NET now divides
  with integer floor division, exactly as the core does, so every implementation reads the same instant (pre-1970
  instants included). Separately, a foreign Arrow timestamp whose millisecond value is past what `DateTime` can hold
  (after year 9999) raised a raw `ArgumentOutOfRangeException`; it is now refused with a `JazminException` that names
  the column, like the library's other malformed-input errors. A timestamp produced by JAZMIN itself is in
  milliseconds and was never affected.
- **.NET: damaged columnar and index data, and malformed JSON to import, are refused like the reference.** Three
  cross-language parity fixes for foreign or damaged input, none of which a file this library writes can reach, and
  none of which changes what a conforming file holds. A delta-encoded `int` or `datetime` column whose running total
  carried past 64 bits was added unchecked and wrapped (a datetime wrap could even land back in range and read a
  silently wrong instant); it is now a checked add that errors, like the Rust core. A row id in an index's postings
  is at most 2^53 − 1 (it must fit in a double in every implementation); a postings delta that carries past that, or
  would wrap a signed 64-bit add, is now refused, as the Rust core and JavaScript already do. And malformed JSON given
  to the importer (bad syntax, trailing data, or nesting too deep) — valid UTF-8 but not valid JSON — leaked a raw
  `System.Text.Json` exception from both the string and the streaming import paths; it is now wrapped in a
  `JazminValidationException`, the error type the Rust core and JavaScript give.
- **Command-line tool: a stored file too large to allocate is refused, not an abort.** A `create` or `append` spec can
  describe a stored file as a repeated unit to a `size` (`"content": {"repeat": "...", "size": N}`). The tool built the
  bytes with a plain collect, so an unreasonable `size` (for example `1e18`) aborted the process while allocating —
  bypassing the tool's exit-code contract. It now rejects a non-finite, negative or fractional `size`, and reserves the
  buffer up front, so a size too large to hold is a clean usage error (exit 64) and no file is written. The
  command-line tool is unreleased, so this is pre-release hardening; the libraries are unaffected.
- **Java: a leased reader used after its lease is released is refused, not left undefined.** A `JazminReaderCache`
  lease hands out a borrowed reader that is valid only while the lease is open. The borrowed reader's closed-check was
  never set when the lease was released, so a reference kept past the lease (which the docs say not to do) passed the
  check and reached a reader the cache may have freed or reused. Releasing the lease now shuts off the borrowed reader,
  so a later call throws "The reader is closed" rather than reaching freed memory. No file format change.
- **JavaScript: a key whose expiry is present but unreadable is refused, not treated as non-expiring.** Spec 7.6
  requires a reader to refuse a key whose `expires` it cannot read — "a key that expires must never open as one that
  does not." The Node library tested the field for truthiness, so a present-but-empty, `null` or unreadable `expires`
  opened the key as a non-expiring one. It now validates the access bundle's `expires` once, where the key is opened
  (an absent value is a non-expiring key; anything present must be a readable date), and the owner-directory paths that
  issue unlock tokens and apply change files test the grant's `expires` for presence, not truth. The reference writers
  only ever store a valid date or none, so this bit only a validly-signed file from another or an older writer; the
  browser library and the Rust core already failed closed, so this was a JavaScript-only conformance gap. No file
  format change.
- **Rust core: `rotate_owner_key` reissues a key exactly when it keeps a key slot.** Rotation checked which grants had
  expired against the clock read at the start, but the new version was written as of the clock read again at write
  time. A grant expiring in the window between the two was reissued a new access key yet left out of the file — so the
  key it handed back opened nothing. Rotation now pins one instant and writes the new version as of it, so a grant is
  reissued precisely when it keeps a slot, matching the JavaScript and .NET libraries. No file format change.

## 1.8.12 - 2026-12-26 (file format 1.0)
A security fix in both libraries: a document's allowed origins are now checked when a file is read, not only when it
is written. No change to the file format.
`npm install @smithsoft-studios/jazmin@1.8.12`, `dotnet add package Jazmin --version 1.8.12`.

- **Security (both libraries): a document's allowed origins are checked when a file is read, not only when it is
  written.** A file's `package.allowedOrigins` are the only network access a viewer or server gives the document's
  page, through its Content-Security-Policy. The writer already refuses an entry that is not a clean https origin, but
  a file written by another tool could hold one, and the reader and the server helpers used it as stored. A page
  served or rendered from such a file could then load from an origin the file chose, or have an extra policy directive
  injected. Now the reader (`reader.package.allowedOrigins`), `documentPolicy`, the server helpers, the viewer and
  the ASP.NET Core handler keep only entries that are exactly an https origin, and drop the rest. This affects only a
  server or viewer that handles files it did not write; files from the writer are unchanged. No change to the file
  format. The spec (6.8) now says readers and policies must ignore any entry that is not an https origin.
- **Compatibility:** the same file format, and every file reads as before. A server or viewer that renders a file
  written by another tool now drops any `allowedOrigins` entry that is not a clean https origin, instead of passing it
  into the page's Content-Security-Policy; files written by the libraries are unaffected, since their origins already
  pass. Python, C and Java build no policy and are unchanged.

## 1.8.11 - 2026-12-25 (file format 1.0)
A security fix in both libraries for a file that a new version takes the place of: it keeps its owner, its group and
its access list. Fixes for CSV, XML and JSON in and out, where text that was read as something else is now refused;
and a write, an export or a key rotation that fails leaves the file that was there. No change to the file format.
`npm install @smithsoft-studios/jazmin@1.8.11`, `dotnet add package Jazmin --version 1.8.11`.

- **Upgrade every program that puts a new version of a file in its place** (`update`, `compact`, the calls that change
  keys, a write or an export over a file) **as another user than the file's owner, or in a folder that other users can
  write in.** Up to 1.8.10 `update`, `compact` and the calls that change keys gave the new file the old one's
  permissions and nothing more, so the file could lose its owner, its group or its access list; a write or an export
  over a file now takes the file's place too, and keeps them. After the upgrade, look at the owner, group and access
  list of the files that were changed that way, and set them again where they changed. The entry "A file that takes
  the place of another keeps its owner, its group and its access list" under "Security" says more.
- **Compatibility:** the same file format, and every file reads as before. What behaves differently:
  - JavaScript starts a program of the system at each replace of a file: `icacls` on Windows (20 to 25 ms a call, and
    twice that for a file with an access list of its own), `getfacl` or `ls` on Linux. `append` starts none.
  - A file that cannot be given what protects it (its owner, its access list) is written into, and not replaced in one
    step. A file changed by root, or by a member of its group, stays its owner's.
  - .NET on Linux: a file that this user may not write to, and whose owner cannot be given, is no longer replaced.
  - A write or an export over a file needs room on the disk for both files. On Windows it is refused while another
    program holds the file open without letting it be renamed.
  - CSV, XML and JSON files that are not UTF-8 are refused; .NET refuses UTF-16 and UTF-32 too.
  - CSV and XML values that are not of their column's type are refused, and so are two XML elements for one column in
    a row, XML that is not well-formed (in JavaScript), and XML names with a prefix or with a letter outside ASCII.
  - A `select` that names a column twice, a CSV delimiter or line end with no meaning, a negative `limit` or `offset`,
    and an XML root or row name that is not an XML name are refused.
  - .NET code that catches `XmlException` from `FromXml` or `ArgumentException` from `ToXml` must catch
    `JazminValidationException`. .NET no longer updates a file with a column group whose name ends with a line feed
    (it still reads it).
  - XML with a carriage return in a value that the JavaScript library wrote up to 1.8.10 is read with a line feed
    there.

### Security
- **.NET on macOS: a file that takes the place of another keeps its owner and group** (TASKS H-114, point 1). The
  .NET library gave the new file the old one's permissions there and nothing more, since .NET has no call that
  tells or gives an owner. The file then had the group of its folder, and as root its owner changed. The library
  now asks macOS itself, through the open files: the new file is given the owner and group of the file that was
  read, then its permissions, and takes the place in one step. Where they are not this user's to give, the new
  version is written into the file: it is opened by its name there, and written only if it is the file the new
  version was made from; a symbolic link that another user made is not followed for it. Where the system's answer
  is not in the layout the library knows, it does as before (the permissions only). Extended access lists are not
  looked at on macOS, as in the other libraries. The .NET tests of the replace step now run on macOS in CI, on an
  Apple processor and on an Intel one: 1 of 55 failed there before (the group was lost), and 56 of 56 pass now.
  They were also run on Alpine Linux for the first time (61 pass, nothing changed for it).
- **Replacing a file: what a second reading of the fix below found, before any release had it** (JavaScript, .NET
  and the Rust core, so Python, C and Java too; spec 11, TASKS H-108 and H-114). The entry below was read again by
  fresh eyes before a release. Changed:
  - **JavaScript on Windows: a path written with forward slashes, or from the working folder, is replaced in one
    step.** The system's `icacls` does not find a path spelt so, the two lists were then never the same, and every
    call wrote its new version into the file. The tool is now given the path from its drive. 1.8.10 replaced
    these in one step.
  - **JavaScript on Windows: a read-only file is read-only after its new version took its place.** The fix below
    lost the flag; 1.8.10 kept it.
  - **JavaScript on Windows: the file beside is shared with no one.** A new file has the list its folder gives
    until it is closed to others, and it holds the whole new version. It is now opened so that no other program
    opens, moves or removes it while it is written. Where its bytes are written into the file, it is closed with
    nothing in it.
  - **JavaScript and .NET: a key rotation opens its file once.** It opened the file a second time by its name, and
    made the new version from that one; it now reads from the file its reader opened and checked.
  - **Linux, every library: the file beside is its writer's alone while its bytes are written into the file.** It
    had the file's permissions by then, and in a folder that gives new files an extended list those permissions
    let the people of that list read it. In .NET on Windows the same holds where the file's list could not be
    given whole.
  - **A symbolic link that another user made is not followed to write into a file** (Linux and macOS; in .NET on
    Linux). The call is refused, and the file the link leads to is as it was: `Cannot replace <path>: it is a
    symbolic link made by another user, and the file it leads to is not written into. Give the path of the file
    itself. It was not changed.` A link of the writer's own is followed as before, and a replace in one step is
    as it was.
  - **An owner the system has no number for is kept** (Linux; a container that maps only some users). Giving the
    file that owner is not possible there; the call was refused, and now writes the new version into the file.
  - **A refusal names the file** (JavaScript and .NET). Where a new file cannot be given what protects the file,
    and the file itself cannot be written either (it is read-only, or not the user's to write), the call is
    refused with a JAZMIN error that names the file, which is as it was. The system's own error came through
    before, and in .NET on Linux it named an entry of `/proc`.
  Not changed, and recorded as TASKS H-114: what is still open of the review.
- **A file that takes the place of another keeps its owner, its group and its access list** (JavaScript and .NET;
  Python, C and Java on Linux and macOS; spec 11, TASKS H-108). `update`, `compact`, `rotateKey` and the
  other calls that write a new version beside a file and put it in the file's place gave the new file the old
  one's permissions and nothing more. The file then
  belonged to whoever made the change, with that user's group; on Windows it had the access list of its folder in
  place of a list of its own, and on Linux it lost an extended access list. So a file's owner could lose a file
  that root or a member of its group changed, and people the file did not let in could be let in. A new file and
  an export written over a file did the same since #544 and #545, which are in no release; up to 1.8.10 they wrote
  into the file that was there. The .NET library did the same in `Update`, `Compact`, `RotateKey` and a writer
  over a file (run on Linux as root, as a member of the file's group and with an extended list, and on Windows),
  and so did the Rust core, which Python, C and Java use (run through Python on Linux as root).
  Now the file keeps all of these, in every call that puts a new version in a file's place. JavaScript first:
  - **Given to the open file, never by a name.** The permissions were given to the new file by its name, and what
    was given was read by the name of the file: a name leads to whatever is under it at that moment. Now the file
    beside is made once and stays one open file until it is in its place. Its owner, group and permissions are
    given through that open file, and they are those of the open file the new version was made from (for a write
    over a file: of the file that was there when the file beside was made). On Linux they are read from that
    open file when the new version is whole, so a change made to the file meanwhile is kept, and the file is
    still replaced in one step. The lists compared there are those of the two open files, which are handed to
    the system's tool themselves: this also holds in a process that gave up root after it started. Where the new
    version is written into the file, its bytes come from the open file beside, and go only into the file the new
    version was made from, which Linux opens again through the open file and not by its name. A name that is
    taken already is never used for the file beside. A call is refused, and the file is as it was, where the
    file beside is no longer the one under its name when it is to take the place (`... was replaced by another
    meanwhile`), and where the new version is to be written into the file and another file is at the path by
    then (`... is not the file its new version was made from`).
  - **Linux and macOS:** the new file is given the owner and group of the file that was there, then its
    permissions, and then takes the place in one step. Root can give any owner; another user can give a group they
    are in. Where the owner cannot be given, the new version's bytes are written into the file that is there,
    which stays the same file.
  - **Linux, extended access lists** (the entries of `setfacl`): a file that had one lost it, and its group
    could gain what the list withheld. Node has no call that reads or gives such a list, so at each replace the
    library asks the system's `getfacl` whether the file and the new file beside it have the same list. Where
    they have (nearly every file), the file is replaced in one step. Where they differ, the new version is
    written into the file. Without `getfacl` the system's `ls` tells whether a file has an extended list, and
    where either has one the new version is written into the file. The tools are those of `/usr/bin` and
    `/bin`, and never a program found by `PATH`.
  - **Windows:** Node has no call that keeps an access list. At each replace the library asks the system's
    `icacls`, in one run, whether the file's list is the one a new file gets in that folder. It asks when the
    file beside is made, before a byte is written to it. If the lists are the same (nearly every file), the file
    is replaced in one step, as before. A file with a list of its own has its file beside closed to all but its
    owner while it is written (a second run), and the new version is then written into the file; so has any file
    where the lists cannot be read. A file that changed while its new version was written is asked about again.
  - **While it is written** the new file is its writer's alone (mode 600), in a write, an export, an update and a
    key rotation; it had the old file's permissions, and in an update and a key rotation those of any new file.
  - **Written into the file** is not one step, so it is done only where a new file cannot be given what protects
    the old one. If it fails part way the error says so and names the whole new version, which is kept beside the
    file (`<file>.<12 hex digits>.new`).
  - **What it costs:** one program is started for each replace, since the lists are read each time. A memory of
    the files already read was tried and taken out: the time of a file's last change moves in steps (measured on
    Windows: 1.0 ms at the median, 22 ms at most), so a list changed straight after a replace would have looked
    as it was. Measured for each call, median of 9 runs of 50 calls (lowest to highest), `main` and this change
    by turns.
    - Windows, the calls 20 ms apart: `update` of a small file 6.58 → 31.31 ms (6.42 to 8.02, 30.70 to 32.70),
      a write over it 6.04 → 27.69 ms (5.68 to 6.41, 26.51 to 28.49), `compact` 6.59 → 31.36 ms (6.43 to 7.01,
      30.65 to 31.89). A file with a list of its own: `update` 6.66 → 46.99 ms (6.35 to 7.09, 46.03 to 48.79),
      a write 5.94 → 44.28 ms. One straight after another: `update` 7.96 → 28.09 ms, a write 2.94 → 31.20 ms,
      `compact` 8.00 → 29.59 ms, `update` of a 1.6 MB file 127.06 → 146.34 ms (121.62 to 131.24, 142.42 to
      151.65), and with a list of its own `update` 7.59 → 46.43 ms and a write 2.99 → 38.76 ms. Most memory 56 →
      57, 54 → 55, 56 → 57 and 224 → 224 MB.
    - Linux (Docker, as root, `getfacl` installed): `update` 9.98 → 11.46 ms (7.98 to 10.70, 10.60 to
      11.95), a write 9.56 → 10.50 ms (9.07 to 10.20, 8.10 to 11.43), `compact` 10.53 → 11.31 ms, the 1.6 MB
      `update` 132.27 → 137.82 ms (129.94 to 141.16, 135.62 to 141.02), a file of another owner, given back at
      each call, 9.83 → 11.33 ms; most memory 79 → 79 and 248 → 250 MB. With `ls` in place of `getfacl`: 9.94
      → 11.36 ms, 9.36 → 10.83 ms, 9.79 → 11.31 ms, 133.46 → 138.06 ms and 9.95 → 11.66 ms. The start of a
      program takes longer in a process that holds more memory.
    - With the repository's own comparison (`bench/compare-previous.mjs`, Windows, 500,000 rows): an `update`
      is 596.3 ms with 1.8.10 (582.9 to 610.5), 599.6 ms with `main` (585.6 to 632.7) and 631.2 ms with this
      change (616.7 to 688.4), by turns, 9 rounds, with 217, 219 and 219 MB at the most. The whole tool against
      1.8.10 (5 rounds): none of its seven workloads more than 10% slower, `update` 602.7 → 618.8 ms, `write`
      595.3 → 583.1 ms. A processor profile of one such update (`node --cpu-prof`) has 21.0 ms in the reading
      of the lists when the file beside is made, 16.2 ms of it the start of `icacls`, and 3.3 ms in the
      replace.
  - **Before you upgrade:**
    - Each replace of a file starts a program of the system: `icacls.exe` of the system folder on Windows (20 to
      25 ms a call here, and twice that for a file with a list of its own), `getfacl` or `ls` on Linux (about
      1.5 ms, and 7 ms in a process of 248 MB). `append` replaces no file and starts none. Where a process may
      not start a program, Windows has the new version written into the file, with the file beside open to whom
      its folder lets in while it is written, and Linux replaces the file as before.
    - A file that is written into (on Windows a file with an access list of its own; on Linux one whose extended
      list is not what its folder gives, and on Linux and macOS one whose owner cannot be given) is not replaced
      in one step. A reader that has it open is given an error and not rows of a mix, and a program that is
      stopped during the write leaves a file that is not whole, with the whole new version beside it. Use
      `append` where readers hold such a file open.
    - A file changed by root, or by a member of its group, stays its owner's. Code that counted on the file
      becoming the writer's must give it away itself.
    - A call is refused where another file was put under the name of its file beside while it was written, or,
      where the new version is written into the file, where another file is at the path by then. The file is as
      it was, and what is under the name of the file beside is left there.
  - **Not kept yet:** an extended access list on a Linux system with no tool that tells (the `ls` of Alpine does
    not, and an image with no tools or no `/proc` has none: install the `acl` package where files have such
    lists), and on macOS; on Windows the file's owner, where the file is replaced in one step (its access list is
    kept, and the
    system's tool does not give the owner); extended attributes, and on Windows a file's other streams (TASKS
    H-108). On Windows the access lists are read by the names of the two files, since Node has no call for the
    list of an open file.
  - **.NET** keeps them with calls of the system, and starts no program. So it gives the new file the list
    itself, and a file with a list of its own is replaced in one step too:
    - **Given to the open file, never by a name,** as in JavaScript, and on Windows too. The file beside is made
      once, as a file that must not exist yet, and is one open file until it is in its place. What it is given is
      read through the open file the new version was made from, when the new version is whole, so a change made
      to the file while it was written is kept. It is given through the open file beside: the owner, group, list
      and permissions on Linux, the list and owner on Windows, where the file beside is opened with the right to
      change them and with nothing shared, so no other program opens, moves or removes it. Written into the
      file, the bytes come from the open file beside and go only into the file the new version was made from:
      Linux opens it again through the open file, and Windows opens it by its name and looks which file it is
      before a byte is written. A call is refused, and the file is as it was, in the two cases named for
      JavaScript above, and where the system does not tell which file is at the path (`... does not tell which
      file is at the path now`). A writer over a file, `Update`, `Compact`, `RotateKey` and the serializer's
      write to a path all go this one way.
    - **Linux:** the new file is given the owner and group of the file that was there, then its extended access
      list as the system keeps it (or the list its folder gave it is taken off, where the file has none), then
      its permissions. The list is read back, and the file then takes the place in one step. Where the owner
      cannot be given (only root gives a file away; another user gives a group they are in), or one of these
      cannot be learnt or given, the new version is written into the file that is there.
    - **Windows:** the file beside is given the file's access list when it is made, before a byte is written to
      it, and again when it takes the place, where the list changed meanwhile. The list is read back each time.
      The owner is given too, where the account may give it (itself, or any owner for an account that may
      restore files); elsewhere the new file is its maker's, as before. Where the list cannot be given whole,
      the file beside is closed to all but the account that writes it, and the new version is written into the
      file. That is so for a file that was moved and still has the entries of the folder it came from, which
      only a folder gives, and for an account that may write the file and not change its list.
    - **macOS:** the permissions, as before. The owner and group are not kept there yet (TASKS H-108).
    - **While it is written** the file beside is its writer's alone on Linux and macOS (mode 600), in a writer
      over a file and in `Update`, `Compact` and `RotateKey`; it had the old file's permissions, and in
      `Update` and `RotateKey` those of any new file. On Windows it has the file's list, and no other program
      can open it while it is written.
    - **Written into the file** is as in JavaScript: not one step, done only where a new file cannot be given
      what protects the old one, and where it fails part way the error names the whole new version, kept beside
      the file (`<file>.<12 hex digits>.new`). On Windows a file that another program holds open against
      writing is not written into: the error says to close that program or to use `Append`.
    - **What it costs in .NET:** nothing that stands out of the spread between runs. Median of 9 runs of 50
      calls (lowest to highest), `main` and this change by turns, after 3 calls that are not timed.
      - Windows: `Update` of a small file 9.32 → 9.57 ms (8.90 to 12.51, 9.00 to 11.72), a writer over it 4.63
        → 4.76 ms (4.38 to 5.18, 4.44 to 5.14), `Compact` 9.05 → 9.13 ms (8.67 to 9.66, 8.14 to 10.04),
        `Update` of a 1.5 MB file 26.11 → 26.81 ms (24.73 to 28.56, 23.85 to 28.58). A file with a list of its
        own: `Update` 9.45 → 9.36 ms (8.51 to 9.98, 8.81 to 11.44), a writer 4.84 → 4.76 ms (4.26 to 4.97,
        4.25 to 5.13). Most memory 52 → 54, 42 → 43, 52 → 53, 107 → 107, 53 → 53 and 43 → 43 MB.
      - Linux (Docker, as root): `Update` 9.15 → 8.71 ms (6.79 to 10.62, 7.23 to 9.68), a writer 9.41 → 9.37
        ms (9.01 to 11.23, 8.46 to 9.48), `Compact` 9.90 → 9.74 ms (9.01 to 10.59, 9.42 to 10.00), the 1.5 MB
        `Update` 22.89 → 23.07 ms (19.98 to 25.30, 20.23 to 24.11), a file of another owner, given back at
        each call, 9.87 → 9.70 ms (9.31 to 10.08, 9.52 to 10.42), and that file with an extended list too
        10.06 → 10.04 ms (8.28 to 10.61, 9.61 to 10.22). Most memory 66 → 66, 60 → 60, 66 → 66, 119 → 119, 66 →
        66 and 72 → 72 MB.
      - With the repository's own tools (Windows): `bench/compare-previous` against 1.8.10, 500,000 rows, 5
        rounds: `update` 720.6 → 697.4 ms, `write` 619.5 → 627.4 ms, open and count 35.5 → 35.0 ms, text
        search 79.2 → 81.7 ms, a scan 84.6 → 81.3 ms, every row 99.2 → 94.5 ms; most memory 133 → 132, 114 →
        114, 30 → 31, 44 → 44, 51 → 55 and 72 → 69 MB; none more than 10% slower. A processor trace of 300
        updates of a file of 200,000 rows (`dotnet-trace`, the profiling driver's new `update` mode) has
        1.3% of an update in the making of the file beside and the step that puts it in the place, and 6.8% in
        the flush to storage.
      - One cost was found with the trace and taken out before this was measured: the file that is held open
        to the end was opened for its bytes, and Windows looks through a file that is opened so. A writer over a
        file took 8.65 ms for `main`'s 4.64 ms. It is now opened to be asked about only, and not for its bytes.
    - **Before you upgrade (.NET):** a file changed by root, or by a member of its group, stays its owner's. On
      Linux a file that this user may not write to, and whose owner cannot be given, is no longer replaced: the
      system's error says so (it was replaced, and became the writer's). A call is refused where another file
      was put under the name of its file beside while it was written (Linux), or, where the new version is
      written into the file, where another file is at the path by then: the file is as it was. A name that is
      taken already is never used for the file beside: `Update`, `Compact` and `RotateKey` give the
      system's error then, and a writer writes the file in its place. On macOS the permissions are given
      through the open file, and the name of the file beside is not looked at again (TASKS H-108).
  - **Python, C and Java** (the Rust core), **on Linux and macOS**, do as JavaScript does there. The new file is
    given the owner and group of the file that was there, then its permissions, and takes the place in one step;
    where the owner cannot be given, the new version is written into the file. On Linux the system's `getfacl`
    (or `ls`) is asked at each replace whether the two have the same extended access list, and where they
    differ the new version is written into the file; where no tool tells, the file is replaced as before. While
    it is written the file beside is its writer's alone (mode 600), in a write and an export over a file, an
    update, `compact` and a key rotation; it had the old file's permissions in Python, and those of any new file
    in C, in Java and in every update. A file made where none was has the permissions of any new file, as
    before.
    - **Given to the open file, never by a name.** The file beside is made once, as a file that must not exist
      yet, and is one open file until it is in its place. Its owner, group and permissions are given through
      that open file. They are those of the open file the new version was made from (for a write over a file:
      the file that was at the path when the file beside was made), read when the new version is whole, so a
      change made to the file meanwhile is kept and the file is still replaced in one step. On Linux the tool
      is handed the two open files. Written into the file, the bytes come from the open file beside and go only
      into the file that was read, which Linux opens again through the open file. Given up, the file beside is
      removed only where it is still under its name.
    - **What it costs:** on Linux one program of the system is started for each replace (`getfacl`, or
      `ls`), 0.5 to 0.7 ms here; macOS starts none. Through Python, in Docker as root, median of 9 runs of 50
      calls (lowest to highest), `main`, the first form of this change and this one by turns, after 3 calls
      that are not timed; `main` → this change: `update` of a small file 5.03 → 5.58 ms (4.63 to 5.21, 5.45
      to 5.98), a write over it 5.00 → 5.64 ms (4.70 to 5.19, 5.33 to 5.86), `compact` 4.94 → 5.65 ms (3.28 to
      5.16, 3.72 to 5.97), `update` of a 1.5 MB file 51.83 → 52.60 ms (51.66 to 52.68, 52.36 to 53.71), a file
      of another owner, given back at each call, 4.80 → 5.38 ms (3.22 to 5.21, 4.17 to 5.80), and that file with
      an extended list of its own, which is written into, 4.86 → 9.87 ms (4.46 to 5.17, 8.15 to 10.44). Most
      memory 18 → 19, 18 → 18, 18 → 19, 20 → 20, 19 → 18 and 19 → 18 MB. With `ls` in place of `getfacl`:
      4.64 → 5.62 ms (3.91 to 4.80, 4.61 to 5.90), 4.58 → 5.70 ms (3.85 to 8.33, 5.33 to 11.80) and, for the
      1.5 MB file, 51.51 → 53.03 ms (51.17 to 53.28, 52.64 to 55.75). To give through the open file costs
      nothing that stands out of the spread: the first form of this change, which gave by the name, had 5.58,
      5.66, 5.61, 52.84, 5.65 and 9.81 ms in the same turns. Counted with `strace` for each update: the
      `chmod` by a name is one `fchmod` of the open file, and the name of the file beside is used three
      times (made, looked at, moved into the place).
    - **Before you upgrade (Python, C, Java):** as for JavaScript on Linux. Each replace starts `getfacl` or
      `ls` of `/usr/bin` or `/bin`, and never one found by `PATH`; a file that is written into is not
      replaced in one step; and a file changed by root, or by a member of its group, stays its owner's. A call
      is refused, and the file is as it was, where another file was put under the name of its file beside
      while it was written, or, where the new version is to be written into the file, where another file is at
      the path by then or the system has no `/proc` (Linux). In C and Java a file that the user may neither
      read nor write to is no longer replaced: the system's error says so. What is at the path and is no file
      (a pipe, a device) is not opened there, and the file that takes its place is its writer's alone (it had
      the permissions of what was there).
    - **On Windows** Python, C and Java keep the access list too: see "Python, C and Java on Windows: a file
      that takes the place of another keeps its access list" under Python package 0.7.0.

### Fixes
- **A damaged file with no key: a section marked as encrypted is a format error, in JavaScript, the browser library
  and .NET** (spec 11, issue #344, TASKS H-113). All the sections of a file with no key are stored as they are. When
  damage set the "encrypted" mark of one (one bit of its envelope, which the CRC-32 does not cover), reading rows
  ended in `JazminKeyError: This file is encrypted - supply a key or password`, which sends the reader looking for a
  key that does not exist. `verify()` named the damage already, and the Rust core (Python, C, Java) was right. Now
  every read gives `JazminFormatError` (.NET `JazminFormatException`):
  `Section '0/chunk/0/*' is marked as encrypted but the file is not`, the core's words. A file whose own flags say
  it has a key still asks for the key, as before.
  - **Tests:** a new damaged fixture (`spec/fixtures/damaged/section-marked-encrypted.jzm`: `js-tables.jzm` with
    one bit changed) and its conformance case, which every library runs. In JavaScript and .NET, the lowest bit of
    every byte of three fixtures is changed in turn (47,568 files): reading never asks for a key, except where the
    file's own flags were changed. Both find the same 35 sections at the same bytes, and the browser library gives
    the same words for each. On `main` all 5 JavaScript tests and all 4 .NET tests fail.
  - **Cost:** not measured. The check is inside the branch for a section that is marked as encrypted, which a file
    with no key takes only when it is damaged.
- **.NET: the name of a column group has no line feed at its end** (TASKS H-90). The pattern that says what a
  group name is ended with `$`, which in .NET also matches before a line feed that ends the text.
  - **A column group named `"pii\n"` was taken** by the .NET library. The JavaScript library and the Rust core
    (Python, C, Java) refuse it. Now .NET refuses it too: `Invalid column group name 'pii\n'`.
  - **The group of a masked column whose name ends with a line feed** (`"account\n"`) was named
    `mask.account\n` by .NET, where the others name it from a hash of the column's name
    (`mask.b4c43717363e9ee6`). Now every library gives it the same name; a test in each holds it to the
    same names.
  - **Nothing was shown that should not be.** Run with both libraries: such a file from .NET is read the
    same by .NET and by JavaScript, masked until its lock opens and whole after. But the JavaScript
    library could not update it (`Invalid column group name 'mask.account\n'`).
  - **Compatibility:** no change to how any file is read. A file that the .NET library wrote up to 1.8.10
    with such a group (a column group, or a masked column, whose name ends with a line feed) is still read
    by every library, but the .NET library no longer updates it, as the JavaScript library never did: read
    it as the owner and write it again.
- **JavaScript: `rotateKey` on a disk that becomes full at its last write is an error, and the file is as it was**
  (issue #546, TASKS H-107). **This one lost the file.** `rotateKey` writes the file under its new key beside the
  old one and puts it in the old one's place when it is whole. It gave each run of bytes to the system once and did
  not look at the count that comes back. The system may take only a part and give no error: the error comes with
  the next write, and the last write of a rotation (the trailer, 44 bytes) has none after it. So where the room
  ended inside the trailer, the call ended with no error and a file without its end took the place of the old one:
  neither the old key nor the new one opens it (`Missing trailer - file is truncated or incomplete`). Run in Docker
  with a limit on the size of the file that falls 4, 20 and 43 bytes before its end, on 1.8.10 and on `main`: no
  error, and the file is lost, each time. Where the room ends earlier the next write gives the error, and the old
  file stays. Now every write goes on until each byte is written: the same runs end in `EFBIG` (`ENOSPC` on a
  full disk), the old file opens with the old key as before, and nothing is left beside it. The runs on disk of a
  large sorted index (`js/src/indexes.js`) were written the same way; in the runs made, a run that was cut short
  was refused when it was read back (`A temporary index run is truncated`), which is not the system's error. They
  are written until each byte is written too. Who is affected: a program that rotates a key on a disk that is nearly
  full; it needs the room to end within the last 44 bytes of the new file, so it is rare, and nothing is left to
  recover from unless a copy was kept. Measured in JavaScript on Windows, the same source with and without the
  change, median of 9 runs by turns after one that is not counted: a rotation of a file of 300,000 rows (1.69 MB,
  153 sections) 28.1 → 30.1 ms (26.4 to 38.2 and 26.0 to 50.0); a sorted index of 2,000,000 keys with runs
  on disk 1,977.6 → 1,993.6 ms (1,939.8 to 1,991.1 and 1,938.3 to 2,036.2); the most memory held 283 → 286 MB (261
  to 290 and 260 to 291): no difference that the spread shows.
- **XML out: a root or row name that is not an XML name is refused, by the JavaScript and the browser library**
  (spec 10.3, TASKS H-110). `toXML` and `exportFile(…, 'xml', …)`, and `toXML` and `exportBlob` of the browser
  library, take the name of the root element and of each row's (`root`, `row`). They wrote the two as given, with
  no check: `root: 'a b'` wrote `<a b>`, `root: '1bad'` wrote `<1bad>`, and a name with `<` or `>` in it wrote
  other elements than were asked for. The text was then not XML, or not the XML the caller meant. Now a name has
  the letters A-Z and a-z, digits, `_`, `.` and `-`, and begins with a letter or `_`: the names that are read,
  and the rule the root of an export shape has. Any other is refused as `'a b' is not a valid XML element name`
  before a row is read or a byte is written: no file is made, and a file that was there stays as it was.
  - **Before you upgrade.** A program that takes one of the two names from outside (a form, a request, a file)
    should check it, or upgrade. A name with a prefix (`a:b`) or with a letter outside A-Z (`café`) was written
    before and is refused now: the library could not read such a file back. What is no text (a number, `true`, a
    list) is refused too. `null` means the usual name, as when the option is not given: the JavaScript library
    wrote `<null>` for it, and the browser library the usual name.
  - **The other libraries.** .NET writes `jazmin` and `row` and takes no other names. Python, C and Java write
    XML by an export shape only. The root of an export shape was checked already, in every library.
  - **What it costs,** on Windows with Node 26.14, `main` and the change by turns. An export of two rows, 200,000
    calls a time, 25 times in 5 processes: 204 ms (198 to 214) → 207 ms (203 to 216), which is 1.02 → 1.04 µs a
    call. An export of 300,000 rows of seven columns (63.4 MB of text), 27 calls in 9 processes: 420 ms
    (374 to 545) → 412 ms (365 to 509), and the most memory 843 to 1,042 MB → 699 to 1,046 MB. Neither difference
    is more than the runs differ among themselves: the names are looked at once for an export, not for each row.
  - **Deliberate mistakes:** 12 made in the two writers (a name not looked at, looked at after the first piece,
    what is no text taken, other words, the usual names changed); the tests catch 12. On `main` 3 of the 5 new
    tests fail (the other two are of what held already).
  - **Still different (TASKS H-111):** the root of an export shape that is no text. What is written there is XML.
- **JSON in: a file whose bytes are not UTF-8 is refused, by the JavaScript and the .NET library** (spec 10.1, TASKS
  H-92), as a CSV or XML file is (H-89). `importJSONFile`, `FromJsonFile` and `jazmin convert` refuse it as
  `JSON is not UTF-8 text`, for an array of objects and for JSON Lines, wherever the bytes stand (in a value, in a
  name, between two objects), and leave no file. The JavaScript library read each such byte as U+FFFD, with no
  error, so `Renée` saved as Latin-1 was imported as `Ren�e`, and a column named `café` as `caf�`. The .NET
  library did the same for JSON Lines; for an array it ended in the platform's `InvalidOperationException` (`Cannot
  transcode invalid UTF-8 JSON text to UTF-16 string`) or `JsonException`, which did not say what was wrong with the
  file. JSON text is UTF-8 (RFC 8259, section 8.1), and the spec now says that a reader refuses other bytes.
  - **A file in UTF-16 or UTF-32 is refused too,** with its byte order mark as without: no encoding is found by a
    mark. A byte order mark of UTF-8 at the start is passed over, as before.
  - **Before you upgrade:** a JSON file that is not UTF-8 is now an error where it was read with `�` in place of
    some characters: save it as UTF-8 first. **.NET:** a JSON Lines file in UTF-16 or UTF-32 that begins with its
    byte order mark was read, and is refused now (`File.WriteAllText(path, File.ReadAllText(path))` makes UTF-8 of
    it); and `FromJsonFile` gives `JazminValidationException` for such bytes in an array where it gave
    `InvalidOperationException` or `JsonException`.
  - **Vectors:** `spec/conformance/json.json` is new: the bytes of 184 files, 154 of them not UTF-8, which both
    libraries run. On `main` the JavaScript library reads 104 of the files that are not UTF-8 with no error; the
    .NET library reads 66 of them, and ends in an error that is not its own for 84. With the change the two give
    the same answer for all 184. The .NET library's reader of a file's bytes is new (the platform's JSON reader
    looks at the bytes of a string only when the string is asked for): a test gives it 487 files, in blocks of 4,
    5, 6 and 7 bytes and in each way a reader is asked for bytes, so a character is cut at every place.
  - **What it costs:** nothing that stands out of the spread in JavaScript, and the .NET library is faster, since
    it reads the file in blocks of 64 KiB itself. A file of 300,000 rows of seven columns (49.6 MB as an array,
    49.3 MB as JSON Lines), median of 25 calls in 5 processes (lowest to highest), `main` and the change by turns,
    after one call in each process that is not timed, on Windows. JavaScript (Node 26.14), the objects read:
    229 → 230 ms (220 to 241, 221 to 243) for the array and 241 → 236 ms (230 to 246, 226 to 264) for JSON Lines;
    the whole import: 769 → 770 ms (751 to 838, 747 to 825) and 782 → 782 ms (769 to 835, 762 to 851); most memory
    189 → 190, 184 → 184, 250 → 252 and 261 → 260 MB. .NET 10, the objects read: 205 → 155 ms (170 to 264, 146 to
    188) and 139 → 113 ms (124 to 371, 96 to 331); the whole import: 738 → 647 ms (686 to 813, 578 to 773) and
    708 → 586 ms (566 to 764, 517 to 650); most memory 57 → 56, 52 → 54, 79 → 79 and 77 → 79 MB, and the bytes
    allocated for a call are the same (137, 254, 664 → 665 and 899 → 900 MB). In a CPU profile (`dotnet-trace`) the
    check is 3.5% of the .NET reader's time for an array. The profile of the JavaScript reader (`node --cpu-prof`)
    does not show the check apart from the reader's own loop: 0.1% of its samples are in the check's functions.
  - **Deliberate mistakes:** 23 made (8 in the JavaScript reader, 15 in the .NET one), 22 caught; one cannot
    change an answer (the first character of a file, which says whether it is an array, found by a reader that
    does not hold the bytes to UTF-8: the reader that then reads the file does).
  - **Still different, and recorded (TASKS H-109):** which files of JSON the two libraries take apart from their
    bytes (the JavaScript reader takes objects wherever they stand, the .NET library an array as JSON has it or an
    object on each line), and text that is not JSON, which ends in the platform's error in .NET.
- **A CSV delimiter or line end with no meaning, and a negative limit or offset, are refused, in every library**
  (spec 9.6 and 10.2, TASKS H-102). The JavaScript library took any text as the delimiter and as the line end of
  CSV: `toCSV` with a delimiter of two characters, of a quote or of no character wrote `idabname` and
  `id"name`, text that no CSV reader takes back as the rows it was written from, and it read CSV with the same.
  The .NET library took a quote, a line end and half of a character as its `char` (`id"name`, run). The Rust
  core's writer took a quote or a line end as the delimiter, so Python, C and Java wrote with one, and any text
  as the line end, so Python did. A `limit` of -1 gave no rows and an `offset` of -1 was read as none, with no
  error, in JavaScript and .NET (run in both). The spec had no rule for any of these. Now it has, and every library holds it, with the same words:
  - **The delimiter is one character that is not a quote or a line end**, to read and to write: `The CSV
    delimiter is one character`, `The CSV delimiter can't be a quote or a line end`. A tab, a space, U+0000 and a
    character that is not ASCII are delimiters. .NET and Java take a `char`, which holds no character above
    U+FFFF; half of such a character is refused.
  - **The line end that is written is CRLF, LF or CR:** `The line end of CSV is "\r\n", "\n" or "\r"`.
  - **`offset` and `limit` are whole numbers that are not negative** (new section 9.6): `limit` 0 gives no rows,
    and one that is not given bounds nothing. `offset must be a whole number that is not negative`, `limit must
    be a whole number that is not negative`. In JavaScript a fraction and what is no number are refused too.
  - Each is refused **when the call is made**, before anything is read or written and also where no row matches:
    no file is made, and a file that is there stays as it was. This is `toCSV`, `exportFile`, `fromCSV`,
    `importCSVFile`, `parseCsv`, `readCsvRecords`, `find`, `rows`, `findAsync`, `findBatchesAsync`,
    `columnArrays` and `estimate` in JavaScript; the browser reader's `query`, `find`, `estimate` and exports;
    .NET's `CsvFormat.Write`, `Parse` and `ReadRecords`, `JazminConvert.FromCsvFile`, `Find`, `Rows`,
    `FindAsync`, `RowsAsync`, `ExportView`, `Explain` and `Estimate`; the core's CSV writer; and every Python
    call that takes `offset` and `limit`. The C interface and the Java library refused a negative count
    already, and say all of these in the C interface's words (`options_json: delimiter is not one character`).
  - 30 new entries in the shared CSV vectors (`spec/conformance/csv.json`: 170 texts read, 29 files written) and
    7 new cases (857 in all), run by every library. The schema of a case lets a negative count be given, to say
    that it is refused.
  - Measured in JavaScript on Windows, `main` and this change by turns, median of 9 (lowest to highest): CSV text
    of 300,000 records (25.4 MB) read 244.9 → 246.2 ms (213.6 to 263.5, 230.7 to 259.7), most memory 455 →
    420 MB; the same with `§` as delimiter 220.9 → 205.5 ms (206.6 to 231.3, 200.5 to 230.8), 465 → 463 MB; the
    file imported 700.6 → 707.8 ms (684.3 to 711.0, 695.8 to 759.4), 241 → 240 MB; written as CSV 240.8 →
    242.6 ms (235.6 to 252.9, 236.1 to 251.6), 202 → 191 MB; 5,000 queries of ten rows 1,499.6 → 1,487.1 ms
    (1,456.7 to 1,571.3, 1,461.3 to 1,529.1), 165 → 164 MB. No figure moves outside its spread. Not measured in
    .NET, the core and Python: one check for each call, outside every loop.
  - **Before you upgrade:** code that gives such a delimiter or line end, or a negative `limit` or `offset`,
    gets an error where it got text or rows. In JavaScript a `limit` or `offset` that is a string (`'10'`, as a
    query string gives it), a fraction or `NaN` is refused: make it a number first (`Number(text)`).
    `null` and `undefined` are "not given" for all four options, and `limit: Infinity` is all rows. LINQ's
    `Skip` and `Take` keep their meaning for a negative count. In Python a negative count is a
    `JazminValidationError` (it was an `OverflowError`), and a count above 2^63 − 1 an `OverflowError` (it was
    taken up to 2^64 − 1). The TypeScript types now have `newline` among the options of an export, which they
    lacked.
- **JavaScript: an export on a disk that becomes full at its last write is an error, and no part of it is left**
  (issue #547, TASKS H-106). `exportFile` (and so `jazmin convert`) gave each piece of the export to the system
  once. The system may take only a part of a piece and say so by the count it gives back, with no error: on a disk
  that is nearly full the error comes with the next write, and after the last piece there is none. An export
  smaller than 64 KiB is one piece. Run with a limit of 4,096 bytes on the size of the file, a CSV of 3,000 rows
  (45,789 bytes): no error, and 4,096 bytes at the path, in 1.8.10 and after H-100 alike; over a file that was
  there, that part took the file's place. Now each piece is written until every byte of it is written, so the
  error comes (`EFBIG` in that run, `ENOSPC` on a full disk), no file is left where none was, and a file that was
  there stays byte for byte. Python's `to_csv(path)` was run on the same case and was right already (`OSError`,
  the file as it was). Measured in JavaScript on Windows, the same source with and without the change, median of 9
  runs by turns after one that is not counted: a CSV of 300,000 rows of 7 columns (18,974,502 bytes) over a file
  230.6 → 232.3 ms (213.6 to 272.5 and 225.4 to 267.3); 200 exports of 10 rows 542.2 → 527.9 ms (441.8 to 1,163.6
  and 454.9 to 802.6), so no difference that the spread shows; the most memory held 149 → 150 MB (148 to 150 and
  149 to 151). The same fault in `rotateKey` and in the runs of a large index is issue #546 (TASKS H-107), not
  solved here.
- **An export to a file that fails part way leaves the file that was there, and no part of the export** (TASKS
  H-100). JavaScript's `exportFile` (and so `jazmin convert`) and Python's `reader.to_csv(path)` wrote the export
  at its path as the rows came. An export that failed part way (a damaged chunk in the file that is read, a full
  disk) left the part it had written, and what was at the path before was gone. A CSV that ends at the end of a
  record reads as a whole file: run on a file of 40,000 rows with one damaged chunk, both left a CSV of 23,081
  rows. A program that did not look at the error had a file of part of the rows.
  - **Now, where a file with something in it is at the path, the export is written beside it**
    (`customers.csv.<12 hex digits>.tmp`, same folder) **and takes its place in one step when it is whole**, as a
    new `.jzm` file does (H-101, below). An export that fails part way leaves the file that was there byte for
    byte, and nothing beside it. Where no file was, or one that holds nothing, the export is written at the path
    as before, and what was written is removed when it fails: no file is left.
  - The export is put on storage before it takes the place of a file, so that a power failure leaves one of the
    two. The file beside has the old file's permissions from its first byte, a symbolic link at the path stays a
    link, and a file that may not be written to is refused by the system, as before. A pipe or a device at the
    path is written to as it is and is never removed (run: a named pipe in both, `/dev/null` in Python).
  - An export whose file the system lets grow no further (run with a limit on the size of a file, as a full disk
    stops a write) leaves no part and keeps the file that was there, in both.
  - **JavaScript: a write that fails where what it wrote cannot be removed gives its own error.** In a folder
    that takes no new file a `.jzm` file and an export are written in their place, as before, and what was written
    cannot be removed there. Run: `write` with text for an `int` column ended in `EACCES, Permission denied`, up
    to 1.8.10 too; now it ends in `JazminValidationError`, and an export of a damaged file in
    `JazminFormatError`. Python gave the write's own error already.
  - **Tests:** `js/test/export-file.test.js` (7 new, 12 in all) and `python/tests/test_export_file.py` (10), each
    run as an ordinary user in Docker with nothing skipped; on the old code the tests of an export that fails part
    way fail. Deliberate mistakes: JavaScript 15 made and 15 caught (one only after a test was added: a refused
    export over a file that holds nothing leaves that file), Python 13 of 13.
  - **Speed and memory**, median of 9 runs, before and after by turns, each export over a file that is there.
    JavaScript on Windows: a CSV of 300,000 rows and 7 columns (18,974,502 bytes) 175.7 → 219.0 ms (168 to 184,
    213 to 242); 200 exports of 10 rows 54.2 → 500 ms (43 to 60, 479 to 518), which is 0.27 → 2.5 ms for each;
    most memory 149 → 148 MB. Nearly all that is added is the flush to storage: without it the same runs take
    167.6 ms and 101.4 ms (0.5 ms for each). Python in Docker: the same CSV 196.3 → 203.3 ms (155 to 237, 199 to
    317); 200 exports of 10 rows 171.5 → 937.3 ms (154 to 237, 857 to 1,275), which is 0.86 → 4.7 ms for each;
    most memory 16 → 16 MB; without the flush 156.8 ms and 109.7 ms (0.55 ms for each).
  - **Before you upgrade:** an export over a file that is there waits for its flush to storage (the figures
    above). While it is written the folder holds both files, so the disk needs room for both; a program that is
    stopped part way leaves the `.tmp` file beside the file, which is whole. Another name for the same file (a
    hard link) keeps the old file. On Windows a file that another program holds open without letting it be renamed
    is refused (`Cannot replace …`) and stays as it was.
  - **Compatibility:** no change to the text of an export. The .NET library, the C library and Java have no
    export to a file by name: they give text, or write to a stream that the caller opened.
- **A new file written over one that is there: a write that fails leaves the file that was there** (TASKS H-101).
  The JavaScript library, the .NET library and the Python package opened the path of a new file to write, which
  empties it, and removed what they had written when the write failed. A write that was refused at a row (text in
  an `int` column), or whose rows ended in an error, so removed the file that was at the path: run in JavaScript
  and in Python over a file of two rows, no file was left. A program that writes its file again each night lost
  the last good file on one bad row. Since the first release of each with a writer.
  - **Now the new file is written beside the one that is there** (`people.jzm.<12 hex digits>.tmp`, in the same
    folder) **and takes its place in one step when it is whole**, as `update` and `compact` write theirs
    (spec 11, which now says so for a new file too). A write that is refused, fails, is given up or is stopped leaves the file that
    was there byte for byte, with nothing beside it. A reader that has the file open keeps the file it opened, so
    a file can be written again from its own rows. This holds for `write`, `writeAsync`, `JazminWriter`,
    `fromCSV`/`fromJSON`/`fromXML`, `importCSVFile`/`importJSONFile`/`importXMLFile` and `jazmin convert`; for
    .NET's `JazminWriter.Create`, `JazminConvert.FromCsvFile`/`FromJsonFile`/`FromXmlFile` and
    `JazminSerializer.Serialize(path, value)`; and for Python's `jazmin.write`, `jazmin.Writer`, `from_csv` and
    `import_csv_file`. The C library and the Java library wrote this way already: tests hold it.
  - **The new file has the permissions of the file it replaces from its first byte on** (the file beside is made
    with them, and is never open to more people while it is written). A symbolic link at the path stays a link,
    and the file it names is replaced. A file that may not be written to is refused by the system, as before.
  - **Written in its place, as before:** a file where none was (removed if the write fails), a file that holds
    nothing, a file in a folder that takes no new file, and what is no file (a device, a pipe).
  - **Also fixed, found on the way.** A write that failed removed what was at its path whatever it was: run in
    JavaScript, a pipe was removed, and a write to `/dev/null` tried to remove it (`EACCES`; root would have
    removed it). Now the JavaScript library and the Python package remove only a file. In JavaScript,
    `writer.abort()` after `writer.finish()` removed the finished file; now it does nothing, as in .NET and
    Python.
  - **Before you upgrade:**
    - While the new file is written the folder holds both, so the disk needs room for both. A program that is
      stopped part way (a crash, a power cut) leaves the `.tmp` file beside the file, which is whole.
    - Another name for the same file (a hard link) keeps the old file, where it used to change with it.
    - On Windows, a file that another program holds open without letting it be renamed is now refused (`Cannot
      replace …: another program has it open`) and stays as it was. Run in JavaScript with a file held open with
      `FileShare.ReadWrite`: before, it was written over under that program. JAZMIN's own readers let the file
      be replaced. .NET refused any file that was open (`FileShare.None`); now a reader that has it open is no
      obstacle.
    - .NET: a writer that failed and is disposed left a file at the path that readers refuse; over a file that
      was there, it now leaves that file. Where no file was, it is as before.
    - Python: a `Writer` that is never finished nor given up leaves the file that was there, where it left one
      that readers refuse.
  - **Speed and memory**, median of 9 runs, before and after by turns, each over a file that is there. 300,000
    rows of seven columns: JavaScript 156.6 → 150.3 ms (148.9 to 164.0 before, 145.9 to 155.7 after), .NET in
    Docker 91.5 → 92.7 ms (87.8 to 95.4, 88.3 to 97.3), Python in Docker 283.5 → 287.5 ms (279.8 to 293.4, 282.4
    to 294.5). 200 files of 10 rows, one after the other: JavaScript 672.8 → 629.9 ms (619 to 1,022, 609 to
    872), .NET 1,763 → 1,866 ms (1,502 to 1,861, 1,486 to 1,933), Python 901.7 → 952.0 ms (882 to 930, 764 to
    971). Most memory: JavaScript 218 → 216 MB, .NET 163 → 162 MB, Python 117 → 117 MB. So a large write shows
    no difference, and nearly all of a small write is its two flushes to disk. What is added to each write is a
    look at the path, an open to check that the file may be written to, and the move into place: timed call by
    call in JavaScript on Windows, about 0.4 ms for each write (877 → 944 and 969 ms for 200, two runs), and
    the Python figures show about 0.25 ms. The check opens the file to write only: opened to read and write, a
    file that was put in its place a moment ago took 4.1 ms to open on Windows (824 ms for 200).
  - **Compatibility:** no change to any file that is written. Not changed, and recorded (TASKS H-104): the C
    library and Java write beside a path where no file is too, and by their code replace a symbolic link at the
    path and a file that may not be written to, as `update` does (run in JavaScript).
- **.NET, XML out: a table that XML cannot hold is refused in the library's words** (TASKS H-87 point 5, H-90).
  - **A value or a column name with a character XML 1.0 has not** (a control character other than tab and the
    line ends, U+FFFE, U+FFFF) ended `JazminConvert.ToXml` and `XmlFormat.Write` in the platform's
    `ArgumentException`. Now it is a `JazminValidationException`, `Value contains characters that XML 1.0
    cannot represent`: the error the JavaScript library gives, and this library for an export shape. Half a
    surrogate pair in rows given to `XmlFormat.Write` is refused the same
    way (a file holds none).
  - **A column whose name ends with a line feed** (`"a\n"`) ended `ToXml` in an `ArgumentException` too
    (`Invalid name character`): the pattern that says what an XML name is ended with `$`, which in .NET also
    matches before a line feed at the end of the text. Now such a column is written as `<field
    name="a&#xA;">`, as the JavaScript library writes it, and read back with its name. For an export shape the
    same holds, and a root or a `$xmlItem` of such a name is refused (`is not a valid XML element name`).
  - **A margin of a PDF setting that is no length** was taken when it ended with a line feed (`"12mm\n"`) or
    had digits that are not ASCII (`"١٢mm"`), when a file was written and when one was read. Now it is refused
    (`must be a length such as 12mm, 1cm, 0.5in or 20px`), as the JavaScript library refuses it.
  - `ToXml` works out once for a column whether it is written as an element or as a `field`, and no longer for
    every value. 300,000 rows of seven columns, median of 9 runs in Docker, before and after by turns: 744 → 788
    ms, and with CR LF in every row 832 → 738 ms; single runs lay between 685 and 976 ms, so the runs show no
    difference either way. Most memory 368 → 364 MB.
  - **Compatibility:** no change to any file that is written, and none to XML that is written. Code that
    catches `ArgumentException` from `ToXml` for such a table must catch `JazminValidationException`.
- **XML in: a long value, or a tag that never ends, no longer takes four times the time for twice the bytes**
  (TASKS H-91; JavaScript). The reader looked at a token that was not at its end again at every block it was
  given, from the token's first byte, and copied its bytes each time. So one value of 64 MB in a file took 2
  seconds to read, and one of 128 MB took 6; a file that is one tag with a quote that is not closed took 8.5
  seconds for 128 MB before it was refused. Now such a token is looked at again when as many bytes more have
  come as it had. Median of 5 runs each, a process of its own for each run, Node 26.14:
  - a value of 64 MB: 1,955 → 707 ms, most memory 307 → 243 MB; of 128 MB: 5,972 → 857 ms, 436 → 435 MB;
  - a tag with no end, 64 MB: 2,236 → 192 ms, 305 → 224 MB; 128 MB: 8,572 → 400 ms, 435 → 434 MB;
  - a file of ordinary rows (300,000 rows, 59 MB) is read as fast as before: 312 → 313 ms, 133 MB.
  The same rows are read from every file, and the same texts refused in the same words. The rows after a long
  value may come from `readXmlRows` a little later than before: when as many bytes have been read after the
  value began as the value has. No change to any file.
- **XML in: text that is not XML 1.0 is refused** (TASKS H-87; the JavaScript library, and three kinds of XML
  declaration in .NET). The JavaScript reader took text that no XML reader takes, and read it as something the
  document does not say:
  - **What it read, up to 1.8.10:** a reference to a character XML has not, as that character (`&#0;` put
    U+0000 in the value, `&#xD800;` half a pair); an `&` that begins no reference, as text (`x & y`,
    `&amp` with no `;`); an end tag as the end of whatever element was open (`<a>1</b>`); of an attribute
    written twice, the first; control characters, `]]>` in a value, `--` in a comment, `<` in an attribute, an
    XML declaration anywhere and of any version. **An entity named as a member that every JavaScript object has
    was read as that member's text:** `&constructor;` gave `function Object() { [native code] }`. A reference
    past the last character (`&#x110000;`) ended in a `RangeError`, which is no error of the library. And a
    `<!DOCTYPE` that named no entities was passed over.
  - **Now each of these is a `JazminValidationError`** that says what is wrong: `XML is not well-formed (an &
    that does not begin a reference)`, `(a reference to a character XML 1.0 has not: &#0;)`, `(a character
    XML 1.0 has not)`, `(the end tag </b> where </a> is due)`, `(the attribute x twice)`, `(]]> in text)`,
    `(-- in a comment)`, `(an XML declaration that is not the first thing, or not of XML 1.0)`, `(no root
    element)`, `Unknown XML entity &nbsp;`. It is the same as text (`fromXML`) and as a file
    (`importXMLFile`), wherever the file's bytes are cut into blocks, and no file is left.
  - **A document with a `<!DOCTYPE` is refused,** wherever it stands: `XML with a document type declaration
    (DOCTYPE) is not read`. No DTD was ever read. But a DTD can declare entities and give an element attributes
    it does not write, so a document with one can say other text than was read. The .NET library always refused
    them.
  - **.NET: an XML declaration that is not of XML 1.0 is refused.** The platform's parser took version `1.00`,
    and an encoding of no characters or one that is no name (`encoding="8859"`). Now:
    `XML is not well-formed: its declaration is not of version 1.0, or the encoding it names is not a name`.
  - The spec (10.3) says that a reader refuses text that is not well-formed XML 1.0, lists the faults, and says
    that a document type declaration is an error. `spec/conformance/xml.json` has 134 more texts (322): 114
    that every library refuses (the JavaScript reader read 97 of them and ended 2 in a `RangeError`; .NET read
    5) and 20 that look like one of the faults and are read. Of 10,000 documents made at random with these
    faults in them, each read as text and as a file, the two libraries now answer the same for all 20,000
    (before: differently for 1,170).
  - **Compatibility:** no change to any file, and XML that these libraries write is read as before. **XML from
    elsewhere that is not well-formed is no longer imported by the JavaScript library:** most often an `&` in
    a value that is not written `&amp;` (`AT&T`), an entity of HTML (`&nbsp;`, write `&#160;`), a control
    character, or a `<!DOCTYPE` line (take it out). The .NET library refused all of these already.
  - **Speed and memory,** the JavaScript parser alone on 300,000 rows of seven columns, each figure the median
    of 9 runs, before and after by turns (Node 26.14): 59 MB of XML 532 → 308 ms; with CR LF in every row 573 →
    351 ms; with references, CDATA and two `field` names in every row (97 MB) 1,023 → 785 ms. Most memory 156
    → 140 MB, 156 → 138 MB and 159 → 139 MB. A whole import with the columns given (`importXMLFile`): 971 → 730
    ms, 1,025 → 767 ms and 1,522 → 1,351 ms; most memory 197 → 179 MB, 195 → 177 MB and 204 → 199 MB. The checks
    cost less than was saved: a reference is resolved without a function called for each, and the name of a tag
    is no longer made into a new string when it is the name the reader expects there.
- **XML in: a name with a namespace prefix, or with a character outside ASCII, is refused by both libraries**
  (TASKS H-87 point 3; the owner's decision of 2026-12-23). One XML file was read as two tables:
  - **What was read, up to 1.8.10:** for `<p:amount>` the JavaScript library gave the column `p:amount` and
    the .NET library the column `amount`. So `<p:a>` and `<q:a>` in one row were two columns in JavaScript and
    "more than one element for column 'a'" in .NET. An element with a letter outside ASCII (`<naïve>`) was
    read by .NET and refused by JavaScript (`Malformed XML`), and so was an attribute or a processing
    instruction with such a name. An attribute with a prefix that was never declared was read by JavaScript and
    refused by .NET. `<a xsi:nil="true"/>`, which says "this is a null", was read as the empty text by both.
  - **Now a name that is read has the letters A to Z and a to z, digits, `_`, `.` and `-`, and no prefix,**
    for an element, an attribute and a processing instruction. Any other name refuses the document, in the same
    words in both libraries: `XML name 'p:amount' is not read: a name has the letters A-Z and a-z, digits,
    '_', '.' and '-', and no prefix (a column of another name is <field name="...">)`. A column of another
    name is a `field` with a `name`, as before: that is what `toXML` writes for one.
  - **What is still passed over:** namespace declarations (`xmlns="..."`, `xmlns:xsi="..."`) and the
    attributes of XML's own (`xml:lang`, `xml:space`). Run with the .NET library: the XML of
    `XmlSerializer` for a list of rows, of `DataTable.WriteXml` (which writes `xml:space="preserve"` on a
    value of spaces) and of a `DataSet` with a namespace are imported as before. The JavaScript library now
    holds these attributes to what XML says of them, as .NET's parser does: `xmlns:p=""`, a declaration of the
    prefix `xmlns`, or of `xml` as another name, and `xml:space` that says neither `default` nor
    `preserve`, are refused.
  - The spec (10.3) has the rule. `spec/conformance/xml.json` has 165 more texts (487). Of the 142 of them
    that are now refused, the JavaScript library read 54 and the .NET library 73. Of 10,000 documents made at
    random with such names in them, each read as text and as a file, the two libraries answer the same for all
    20,000. 59 deliberate mistakes (JavaScript 34, .NET 25): 56 caught, and three that cannot change an answer.
  - **Compatibility: XML from elsewhere that was imported may now be refused.** Most likely: elements with a
    prefix (take the prefix off, or write `<field name="p:amount">`); element names in another script (write
    `<field name="...">`); `xsi:nil="true"` (leave the element out for a null), which `XmlSerializer` writes
    for a property marked `IsNullable`. No change to any file, and XML that these libraries write is read as
    before.
  - **Speed and memory:** no difference the runs can show. JavaScript parser alone, 300,000 rows, median of 9
    runs, before and after by turns (Node 26.14): 326 → 328 ms; with CR LF 371 → 372 ms; with references, CDATA
    and `field` names in every row 790 → 799 ms (single runs 782 to 805 before, 781 to 810 after); most memory
    128 → 128 MB. .NET `FromXmlFile`, 300,000 rows, median of 9 runs in Docker: with the columns given 1,796 →
    1,805 ms; with the types worked out 1,115 → 1,113 ms; the file with `field` names and attributes 6,343 →
    6,426 ms (single runs 6,173 to 6,558 before, 5,994 to 6,662 after); most memory 84 → 85, 86 → 86 and 84 →
    84 MB.
- **CSV in and XML in: a file whose bytes are not UTF-8 is refused** (TASKS H-89; every library; the owner's
  decision of 2026-12-23). A file saved in another encoding was imported as other text than it holds, with no
  error:
  - **What was read, up to 1.8.10:** the JavaScript and .NET libraries read each byte that is not UTF-8 as
    U+FFFD. So `Renée` saved as Latin-1 or Windows-1252, which is what a spreadsheet often writes, was imported
    as `Ren�e`, from CSV and from XML. Of the 142 files of the new vectors that are not UTF-8, each of the two
    libraries imported 134; the other 8 have a second fault, which was come to first.
  - **Now such a file is refused,** in the same words in every library (`CSV is not UTF-8 text`, `XML is not
    UTF-8 text`), and no file is left. This is `importCSVFile` and `importXMLFile`, .NET's `FromCsvFile` and
    `FromXmlFile`, and `jazmin convert`, which read the file as one string and now reads it as the two functions
    do. The whole file is held to UTF-8: in XML a byte in a comment or in a processing instruction refuses it
    too, and the encoding that an XML declaration names is not used (`encoding="ISO-8859-1"` was read as UTF-8
    before as well). A UTF-8 byte order mark at the start is passed over, as before. Text given as a string
    (`fromCSV`, `fromXML`, `FromCsv`, `FromXml`) is not bytes, and is read as before.
  - **A CSV field whose closing quote stands between the bytes of a character** (`"x<C3>"<A9>`, where `C3 A9`
    is `é`) was read as `xé` by the JavaScript library and by the Rust core, so by Python 0.6.0, C and Java
    0.1.0: they put the bytes on the two sides of the quote together. .NET read two U+FFFD. Every library now
    refuses it: the bytes are held to UTF-8 as they stand, before anything of CSV is taken out of them. The
    core of `main` reads 7 of the 77 CSV files of the vectors that are not UTF-8, and now refuses all 77.
  - **Before you upgrade:** a CSV or XML file that is not UTF-8 was imported and is now refused. Save it as
    UTF-8 first (in Excel, "CSV UTF-8 (Comma delimited)"). A file in UTF-16 or UTF-32 that starts with a byte
    order mark is still read by the .NET library, and refused by the others (TASKS H-87 point 4).
  - **The spec says it** (10.2, 10.3), and [csv.json](spec/conformance/csv.json) and
    [xml.json](spec/conformance/xml.json) have a new list, `bytes`: 92 and 80 files given as hex. 77 and 65 of
    them are not UTF-8: a byte of Latin-1 in each place a file has; a character cut short by the end of the
    file, by a delimiter, by a line end and by a quote; a longer form of a character than its shortest; half a
    surrogate pair; a number past U+10FFFF; UTF-16 with no byte order mark. 30 are UTF-8 and are read. The
    JavaScript and .NET libraries run both lists; the Rust core, Python, C and Java run the CSV list.
  - **Checked:** the JavaScript check is run against the platform's strict decoder on every file of the
    vectors cut at every place, and on 20,000 strings of bytes cut at random places: it takes the same strings,
    and refuses the others at the same block. In JavaScript every file of the vectors gives one answer however
    few bytes are read at a time (blocks of 1 to 64 bytes). In both libraries a big file has a character cut by
    the end of the block that is read (1 MiB in JavaScript; 1, 2 and 5 times 64 KiB in .NET), which is read,
    and a byte of Latin-1 on each side of that end, which is refused, with no file left (in .NET the file
    that was read is also seen to be closed). 12,000 files with bytes put in at random places, 5,898 of them
    not UTF-8, were given to JavaScript and .NET, and the 6,000 CSV files to the core through Python: 4,899
    are read the same by the two libraries, 6,188 refused in the same words and 913 in other words (a file
    with two faults, or XML that each parser refuses in its own words), and no file is read by one library
    and refused by another.
    Deliberate mistakes: JavaScript 60 of 62 caught, .NET 15 of 15, the core 12 of 14; the four that are not
    caught cannot change an answer.
  - **Speed and memory,** on 300,000 rows: CSV of 45.6 MB (ASCII) and 44.6 MB (letters outside ASCII in the
    text), XML of 78.3 and 77.3 MB. JavaScript (Node 26, median of 9 runs by turns, each a process of its
    own): `importCSVFile` with the types worked out 793 → 810 ms and 837 → 852 ms; with the columns given 626
    → 634 and 650 → 667 ms; `importXMLFile` with the columns given 808 → 809 and 842 → 865 ms; reading the
    records alone 243 → 247 and 276 → 282 ms (CSV), 351 → 358 and 407 → 411 ms (XML); most memory 220 to 227 MB
    for a CSV import and 173 to 177 MB for an XML import, before and after. .NET (in Docker, where single runs
    differ a lot; median of 15 runs for CSV, 9 for XML): `FromCsvFile` 659 → 673 and 692 → 673 ms, with the
    columns given 613 → 647 and 614 → 622 ms (single runs 568 to 754 ms before, 598 to 1,204 ms after);
    `FromXmlFile` 1,243 → 1,187 and 1,272 → 1,263 ms, with the columns given 1,194 → 1,125 and 1,362 → 1,345
    ms; most memory 81 to 92 MB before and after. Making text of the bytes alone, 25 runs by turns in one
    process: 4.8 → 4.8 ms, 6.8 → 6.8 ms and 11.4 → 11.3 ms for the two CSV files and the second XML file. The
    core, through Python's `import_csv_file` (in Docker, median of 11 runs by turns): 531 → 532 and 431 → 430
    ms, with the columns given 496 → 494 and 357 → 356 ms; most memory 18 MB before and after.
- **.NET, CSV in and XML in: a file in UTF-16 or UTF-32 is refused, as every other library refuses it** (TASKS
  H-87 point 4; the owner's decision of 2026-12-23: a file that is read is UTF-8, in every library).
  - **What was read, up to 1.8.10:** `FromCsvFile` and `FromXmlFile` looked at how a file begins, and read one
    that begins with the byte order mark of UTF-16 or UTF-32 in that encoding. The JavaScript library and the
    Rust core (Python, C, Java) refused the same file, as not UTF-8. Of 64 files tried in UTF-16 and UTF-32,
    28 were read by .NET and refused by JavaScript.
  - **Now no encoding is found by a byte order mark.** Such a file is refused in the words of the entry above
    (`CSV is not UTF-8 text`, `XML is not UTF-8 text`), with its byte order mark as without, whatever an XML
    declaration says, and no file is left. A UTF-8 byte order mark is passed over, as before. Of the 64 files
    none is now read by one library and refused by another (the core was given the 27 CSV files).
  - **Before you upgrade (.NET):** a CSV or XML file in UTF-16 that was imported is now refused. Windows
    PowerShell 5 writes UTF-16 with `>` and `Out-File`, and .NET with `Encoding.Unicode`. Make UTF-8 of the
    file first: `File.WriteAllText(path, File.ReadAllText(path))` does it (a test runs this line).
  - **The spec says it** (10.2, 10.3), and the `bytes` lists of [csv.json](spec/conformance/csv.json) and
    [xml.json](spec/conformance/xml.json) have 17 and 18 more files (109 and 98 now, 94 and 83 of them not
    UTF-8): UTF-16 and UTF-32, little-endian and big-endian, each with its byte order mark, with text outside
    ASCII and with ASCII only, the mark and nothing else, with the columns given, and for XML with a
    declaration that names UTF-16.
  - **Not changed, and recorded:** a CSV file in UTF-16 with no byte order mark and only ASCII letters is
    UTF-8 as bytes go, and is read with U+0000 in every name and value, the same by every library (TASKS
    H-96). JSON files are as before (TASKS H-92).
  - **Speed and memory,** .NET in Docker, 300,000 rows, median of 9 runs by turns: `FromCsvFile` 675 → 671 ms
    and 664 → 679 ms (a file of ASCII, and one with letters outside ASCII), with the columns given 736 → 710
    and 614 → 618 ms; `FromXmlFile` 1,008 → 1,010 and 1,108 → 1,125 ms, with the columns given 991 → 991 and
    1,207 → 1,191 ms; most memory 79 to 90 MB before and after. Single runs: 599 to 1,216 ms before, 596 to
    1,207 ms after, and one of 13,957 ms after, while Windows was making a shadow copy of the disk.
- **JavaScript: an export to a file that is refused leaves the file that was there** (TASKS H-97). `exportFile`,
  and so `jazmin convert` from a `.jzm` file to JSON, CSV or XML, opened the file to write before it looked at
  the export's options. An export that was refused (a `select` or a filter that names no column, a shape the
  table does not fit, a format that is none) left a file of 0 bytes, and a file that was at the path was emptied:
  run with a file of 11 bytes, it had 0 bytes afterwards. Since 1.0.0.
  - **Now the file is made when the export has text for it.** An export that is refused before then makes no
    file, and a file that was at its path is as it was. Python's `to_csv` to a file did this already. .NET, C and
    Java write an export to a stream the caller opens.
  - **Not changed: an export that fails part way** (a chunk that is damaged, a file changed on disk) leaves the
    part that was written, in JavaScript and in Python. Run on a file of 40,000 rows with chunk 24 of 40
    damaged: the CSV left at the path has 23,081 rows and ends at the end of a record, so it reads as a whole
    file; the JSON and the XML have no end and are refused by a reader. The error is thrown in every case.
    Recorded for the owner's word (TASKS H-100).
  - **Deliberate mistakes:** 7, each caught by a test (the last one, the whole export held in memory and
    written at the end, by a test added for it).
  - **Speed and memory: no difference measured.** 300,000 rows of seven columns to a file (Node 26.14, median
    of 9 runs by turns, before → after): CSV 313.5 → 322.1 ms (single runs 307.2 to 328.0 before, 306.1 to
    331.9 after), JSON 339.1 → 342.8 ms, XML 335.0 → 329.3 ms; most memory 125 to 134 MB before and after. The
    three files are the same byte for byte.
  - **Seen and recorded:** a write over a `.jzm` file that is refused at a row removes the file that was
    there, in JavaScript and in Python (H-101); the JavaScript CSV export takes a `delimiter` or a `newline`
    that makes text no reader takes (H-102).
- **A `select` that names a column twice is refused, by every library** (TASKS H-78; the owner's decision of
  2026-12-23, with H-70 and H-80).
  - **What was answered, up to 1.8.10 (Python 0.6.0, Java 0.1.0):** with `select` `id, name, id` each library
    gave an answer of its own. JavaScript's rows held `id` once and its exports twice: `toCSV` wrote the header
    `id,name,id`, which no library reads again, `toJSON` objects with the member `id` twice, and `toXML` rows
    with the element twice, which the XML import refuses. .NET's rows held the column twice. The Rust core's
    rows held it twice, and its Arrow stream had two columns of one name, which the core's own reader of Arrow
    data refuses; Python's `find` gave it once, as a dict does.
  - **Now it is a validation error,** in the same words in every library: `Column 'id' is in select more than
    once` (`JazminValidationError`, `JazminValidationException`, `JAZMIN_VALIDATION`), before any row is given.
    It holds for rows and `find` (also last rows first, and where no row matches), column arrays, Arrow streams,
    exports to JSON, CSV and XML, and masked columns given as one column each; and for the browser reader. A
    name that is not a column is said first, as before.
  - **Also fixed, JavaScript:** read last rows first (`reverse: true`), a `select` was looked at only when a
    chunk was read, so where no row matched, a name that is not a column gave no rows and no error. Now it is
    refused as in every other read. (.NET, the core and the browser reader refused it already.)
  - **Not a select, and as before:** a link's side and an upsert's key columns may name a column twice. Tests in
    each library hold this: a link checked with the target's keys held and with both tables read side by side
    gives the answers it gave. The core's view of masked columns reads a column that two masked columns show
    once, where it read it once for each: `MaskedView::select` and Python's `masked_view()["select"]` now name
    each column once, as JavaScript's and .NET's views do. The rows of the view are the same.
  - **Before you upgrade:** code that gives a `select` with a name twice gets an error where it got rows.
    Take the repeat out; for a column twice in an export, select it once and write it twice yourself.
  - **The spec says it** (9.5, a new section: the columns a query gives), and the suite has 7 more cases (850):
    `select-a-column-twice` in `plain` and in `query`, two in `query` where no row matches and the last row is
    asked for first (a column twice, and a name that is not a column), and three in `merged`.
  - **Deliberate mistakes:** 52 (JavaScript and the browser reader 19, .NET 13, the core 20). 51 are caught by a
    test or the suite; one cannot change an answer (the view copies every value, where it moves most).
  - **Speed and memory: no difference measured.** 300,000 rows of seven columns, median of 9 runs by turns,
    before → after. JavaScript (Node 26.14): rows of two columns 31.2 → 31.9 ms, the same last rows first 44.4
    → 43.2 ms, 20,000 lookups of a row by an index 4,137 → 4,146 ms, `toCSV` of three columns 145.2 → 145.5 ms,
    `columnArrays` 27.3 → 29.7 ms (single runs 25.8 to 30.4 before, 26.1 to 31.6 after); most memory within 4
    MB, but last rows first, 73 to 74 MB before and 64 to 67 MB after (not looked into). .NET (Docker): 59.5 →
    59.2 ms, lookups 3,063 → 3,081 ms, `ExportView` 64.2 → 67.4 ms (single runs 62.1 to 70.8 before, 63.7 to
    73.3 after), `JazminJsonStream` 208.4 → 207.2 ms; most memory 69 to 84 MB before and after. The core
    (Docker): 21.3 → 21.4 ms, seven columns 63.8 → 63.4 ms, lookups 5,160 → 5,187 ms, CSV 87.4 → 88.6 ms,
    Arrow 49.9 → 48.4 ms, and the masked view of a fixture read 3,000 times 954 → 950 ms; most memory 3 to
    15 MB, the same in each.
  - **Seen and recorded:** a JavaScript export to a file that is refused leaves an empty file, and empties one
    that was there (TASKS H-97); the core's writer refuses a table sorted by a column named twice, which
    JavaScript and .NET write (H-98); a lookup of one row by an index takes 0.15 to 0.26 ms, and the
    core's is the slowest of the three (H-99).
- **XML out: a carriage return in a value comes back** (TASKS H-88; every library). An XML reader gives a carriage
  return that stands in a document as a line feed, and CR LF as one line feed. So a value with a carriage return
  did not come back from an XML export:
  - **.NET wrote every line end of a value as the line end of the computer:** `a\r\nb` as `a\nb` on Linux, and
    `a\nb` as `a\r\nb` on Windows. Read again by the library itself, `one\r\ntwo\rthree` was `one\ntwo\nthree`.
  - **JavaScript, the browser library and the Rust core (Python, C, Java) wrote the carriage return as it was.**
    The JavaScript reader kept it, so the fault did not show there; the .NET reader and every other XML reader
    gave a line feed.
  - **Now every writer writes a carriage return as `&#xD;`,** which a reader gives as it is: in a table's XML
    (`toXML`, `ToXml`) and in an export shape's (`toXML` with a shape, `JazminShape.ToXml`, `to_xml`). A line
    feed and a tab in a value are written as they are. In the name of a `field` a tab and a line feed are written
    `&#x9;` and `&#xA;`, because a reader gives them as spaces there.
  - **The JavaScript reader reads line ends as XML does:** CR LF and a CR alone, as written in a value or in a
    CDATA section, are a line feed, and `&#xD;` is a carriage return. In the name of a `field` a tab and a line
    end as written are each a space. So one file gives one value in both libraries.
  - The spec (10.3) says how a line end is written and read. A new case in `files/shape-xml` holds every library
    to it, and the form the suite compares XML in now takes the text as an XML reader gives it, so a carriage
    return written as it stands no longer passes. `spec/conformance/xml.json` has 8 tables that are written (the
    JavaScript, browser and .NET libraries write the same XML for each, and read the same rows from it) and 5
    more texts that are read (188).
  - **Compatibility:** no change to any file. XML that these libraries write is read by every release. XML with a
    carriage return in a value that the JavaScript library wrote up to 1.8.10 is read with a line feed there from
    now on, as .NET and every other XML reader always read it. CSV and JSON always kept a carriage return.
  - **Speed and memory,** a table of 300,000 rows and seven columns (59 MB of XML), each figure the median of 9
    runs, before and after by turns. JavaScript writes it faster, as a value with nothing to escape is no longer
    copied four times: a table 670 → 447 ms (most memory 224 → 154 MB), a shape 633 → 437 ms (223 → 157 MB); with
    CR LF twice in a value of every row, 617 → 491 ms and 633 → 507 ms. JavaScript reads it as fast as before (15
    runs: 2680 → 2633 ms; with CR LF in every row 2719 → 2785 ms, each well inside the spread of the runs). .NET
    `ToXml`: 806 → 751 ms, 367 MB before and after. The Rust core through Python's `to_xml`: 343 → 339 ms, 152 →
    153 MB; its escape now copies runs of text and no longer one character at a time, because with the two new
    cases added to the old loop it took 382 ms where `main` took 362.
- **XML in: one value for a column in a row, a value of its column's type, and no row left out** (TASKS H-80;
  JavaScript and .NET, the two libraries that read XML). The spec said of an XML import only that it "infers types
  as for CSV" (10.3). Of 169 XML texts, each read as text and as a file, the two libraries gave the same answer
  for 165 of the 289 readings, and 94 in .NET and 7 in JavaScript ended in an error that was not the library's.
  Now the spec says what is read, and both libraries read it so:
  - **A row with two elements for one column is refused** (`XML row 2 has more than one element for column
    'id'`). Both libraries kept the later one and dropped the other without a word.
  - **A value is read by the rule CSV has** (H-70, below), and text that is not of its column's type is refused
    with its row and its column: `XML row 3, column 'id': not a whole number that an int holds`. An empty element
    (`<id/>`) is the empty text: in an `int` or `float` column it was 0 in JavaScript and a `FormatException` in
    .NET, and it is refused now. With the columns given, `1,5` in a `float` column was 15 in .NET and NaN in
    JavaScript, and `yes` in a `bool` column `false` in both.
  - **.NET: text between two rows ended the reading, and every row after it was left out, with no error.** So did
    a CDATA section there, and text after the last row. It is refused now (`Unexpected text in XML`), as the
    JavaScript library refused it. What follows the root element is read too: text there, or a second root, was
    passed over.
  - **JavaScript: the rows of a second root element were read as more rows of the table,** and a CDATA section
    between two rows was passed over. Both are refused now.
  - **.NET: XML that is not well-formed is a `JazminValidationException`,** as it is a `JazminValidationError` in
    JavaScript: `XML is not well-formed: ` and the parser's words, with the `XmlException` as its
    `InnerException`. An element inside a value is refused in the JavaScript library's words (`XML is nested deeper
    than root > row > field`). A byte order mark before the text given to `FromXml` is passed over, as it is in a
    file.
  - 183 vectors in a new `spec/conformance/xml.json` hold the two libraries to it; the values are those of the CSV
    vectors. Left for its own task (H-87): text that is not well-formed XML and that the JavaScript library still
    reads, 29 kinds of the 169 (an end tag of another name, `&` alone, a control character). Line ends in a
    value: H-88, above.
  - **Compatibility:** no change to any file. XML that was imported before with two elements for a column in a
    row, or with a value that is not of its column's type, is refused now; before, the row was written with another
    value in it. .NET code that catches `XmlException` from `FromXml` or `FromXmlFile` must catch
    `JazminValidationException`. With the columns worked out, a whole number that 64 bits do not hold is refused in
    .NET (it was a float, rounded, up to 1.8.10), as in JavaScript.
  - **Speed and memory**, an XML file of 300,000 rows of eight columns (one of each type, 66 MB), nine runs before
    and nine after, by turns, each in a process of its own; the median, and the least and the most. JavaScript
    `importXMLFile` with the columns given: 1440 ms (1412 to 1556) before and 1451 ms (1438 to 1488) after, 260 MB
    and 267 MB at most; with the columns worked out: 2144 ms (2054 to 2369) and 2187 ms (2043 to 2358), 260 MB and
    262 MB. .NET `FromXmlFile` with the columns given: 1794 ms (1770 to 1849) and 1781 ms (1759 to 1811), 86 MB
    and 84 MB; worked out: 1094 ms (1068 to 1507) and 1096 ms (1074 to 1543), 86 MB and 84 MB.
- **CSV: a value that is not of its column's type is refused, by one rule in every library** (TASKS H-70). The
  spec said only that a value "is read as its column's type" (10.2), and each library read it with what its
  platform had. With the columns given, the JavaScript library took an empty text (`""`) in an `int` or `float`
  column as 0, `1e3` and `0x10` in an `int` column as 1000 and 16, `abc` in a `float` column as NaN, `!!` in a
  `binary` column as no bytes, and `2026-02-30` in a `datetime` column as 2 March; the .NET library took `1,5` in
  a `float` column as 15; both took `yes` and `1` in a `bool` column as `false`, and a time with no zone and
  `14 March 2026` as dates, the first of them in the time zone of the computer in JavaScript. Other text ended in
  an error that was not the library's (`SyntaxError`; `FormatException`, `OverflowException`,
  `JsonReaderException`), with no line and no column. Of 195 texts tried in a column of each type, the three
  libraries gave the same answer for 86; 28 ended in such an error in JavaScript and 65 in .NET. **Now** each type
  is read from the forms the spec lists, and from no others: any other text is refused with its line and column
  (`CSV line 3, column 'id': not a whole number that an int holds`), and no file is left. 125 new vectors in
  `spec/conformance/csv.json` (161 in all) hold the six libraries to it: one for each type with every form it is
  read from, and one for each text that is refused.
  - **With the columns worked out too:** a whole number that 64 bits do not hold was made a float by the .NET
    library, rounded (`99999999999999999999` became `100000000000000000000`). It is refused, as the others
    refused it: `inferTypes: false` keeps such numbers as text. And a column of digits of another script (`٥`,
    `１２`) ended in a `FormatException` in .NET: it is text, as in the other libraries.
  - **The Rust core, Python, C and Java** refused nearly all of this already. Four things change: `+5` in an
    `int` column is refused (a `float` column never took it); Base64 with padding that is not its own (`AQ=`,
    `AQID====`) is refused; a time with a fraction and no seconds (`22:00.5Z`) is refused; and the JSON text
    `null` in a `json` column is a null, as spec 5.1 says, where it was stored as a value. A decimal that is none
    is now refused with its line, as the other types are.
  - **Compatibility:** no change to any file. CSV that was imported before with a value that is not of its
    column's type is refused now; before, the row was written with another value in it. A CSV export with a
    datetime before the year 0000 or after 9999, which is written with a sign and six digits, went back in through
    the JavaScript library and no longer does (no other library read it, and .NET cannot hold such a date).
  - **Speed and memory**, a CSV file of 300,000 rows of eight columns (one of each type), nine runs before and nine
    after, by turns, each in a process of its own; the median, and the least and the most. JavaScript with the columns
    given: 1067 ms (1033 to 1084) before and 1061 ms (1048 to 1087) after, 305 MB and 302 MB at most; with the columns
    worked out: 1203 ms (1167 to 1235) and 1230 ms (1198 to 1244), 337 MB and 336 MB. A date is read in 40 ns where
    the runtime's own reader took 104 ns; the check of a whole number or of a float costs about 7 ns a value, of a
    decimal 12 ns and of Base64 11 ns. .NET with the columns given: 1398 ms (1314 to 1413) and 1409 ms (1343 to 1452),
    78 MB and 75 MB; worked out: 635 ms (629 to 643) and 622 ms (618 to 672), 80 MB and 79 MB. The Rust core, the rows
    read with the columns given (three processes of nine runs, the medians): 170 to 174 ms before and 174 to 177 ms
    after; read and written as a file, 496 to 498 ms and 503 to 505 ms; 43 MB at most both times.

### Changes
- **Seven checks in CI could not fail, and now can** (TASKS H-83). Each was a line of a step that began with `!`,
  to say that a thing must be refused or must not be there. GitHub runs a step with `bash -e`, which does not stop
  for a command whose result is turned round, so the lines checked nothing. Four were of the C examples (a shared
  file read with no key, an update whose options are wrong, a change file of a column the document does not let
  change, a file made from data that is not CSV) and three of the Java package (the function for the test
  certificates is not in the C library that is given out, nothing of the tests is in the jar, no C library in the
  sources jar). None hid a fault: the four examples refuse, and the Java 0.1.0 jar on Maven Central was looked at
  and has none of the three. The lines are written so that they fail, and a new CI job refuses a line that starts
  with `!`. No change to the libraries.
- **Shared vectors for CSV** ([spec/conformance/csv.json](spec/conformance/csv.json)): 31 CSV texts with the
  columns and rows they give, or their refusal, and 7 exports of the fixtures. The JavaScript and .NET libraries,
  the Rust core and the Python package each run them. The spec (10.2) now says in full what they pin: line ends,
  the byte order mark, a quote inside an unquoted field, a header name left out, records shorter and longer than
  the header, how types are worked out, and when a field is quoted. Two differences in the .NET library showed and
  are recorded, not changed (TASKS H-69, H-70).
- **The conformance suite checks a file after a series of changes** (TASKS H-66): a new level, `sequences`, of 22
  cases. Each writes a shared file, changes it step by step as its owner (updates, appends, grants given, changed
  and revoked, the document's settings changed), and then says what each key reads and may send back. The
  JavaScript and .NET libraries, the Rust core and the Python package each run every case, and JavaScript and .NET
  also check the files the others are left with. The faults fixed below in limits per key did not show in a file
  written once: this level finds them, and was run against the libraries as they were before the fix to prove it.
  See [spec/conformance](spec/conformance/README.md), "Sequences". No change to the libraries or the format.
- **The `sequences` level applies change files** (TASKS H-66): 26 more cases. A key makes a change file, the owner
  applies it, and the case says how many rows were updated, added and deleted, how many changes were held and how
  many refused, and what the file holds afterwards. Many apply the change file only after the owner changed the
  file, the settings or the sender's grant (revoked, granted another partition, given a limit), since a change file
  is judged by the file as it is when it is applied. Five cases cover a row with no partition value (H-51, fixed
  below). All four implementations give the same answers. No change to the libraries or the format.
- **The `sequences` level changes masks** (TASKS H-66, H-82): 17 more cases (70 in all), in a file whose keys have
  limits and one of them a label and an expiry. A column is masked, a mask is taken away, and what a mask shows or
  the rows it covers are changed, each for a mask that shows nothing, one that shows the end of a value and one of
  a single ward; with appends, grants, a revoked key, narrowed settings and change files between. Each case then
  says what the owner's list holds for every key, what each key may send back, and what it reads with the lock
  closed and opened. A case can now give `locks`, a column's `mask`, `columnGroups`, a grant's `expires` and an
  update's `masks` ([spec/conformance](spec/conformance/README.md), "Sequences"). All six runners (JavaScript,
  .NET, the Rust core, Python, the C interface and Java) do every step and give the same answers, and JavaScript
  and .NET read the files the others are left with. Run against .NET as it was before the fix in 1.8.10 (H-82), 15 of
  the 17 cases fail: a limit and a change of masks were never in one test before. Of 24 deliberate mistakes in how
  a grant is made again when masks change (9 in JavaScript, 8 in .NET, 7 in the core), the new cases catch 22, and
  no other case of the suite catches any of those. An earlier case catches one, and the core's own tests the last,
  which needs a file of an earlier release. No change to the libraries or the format.

## Python package 0.7.0 - 2026-12-25 (file format 1.0)

`pip install --upgrade jazmin`. **A security fix for a file that a new version takes the place of, CSV checked by one
rule in every library, and masked columns as one column in Arrow output.** A file that takes the place of another now
keeps its owner, its group and its access list, on Linux, macOS and Windows. The package also tells a shared file's
owner who it is shared with (`reader.access`), and warns for a grant that leaves out its rows or its columns. Section
27 of the [user guide](docs/USER-GUIDE.md#27-python-guide) shows each call. The file format is 1.0, as before.

- **Upgrade every program that puts a new version of a file in its place** (`update`, `compact`, `rotate_key` and
  `rotate_owner_key`, a write or an export over a file) **as another user than the file's owner, or in a folder that
  other users can write in.** Up to 0.6.0 a file replaced so kept its permissions and nothing more: on Linux and macOS
  it lost its owner and group, on Linux an extended access list, and on Windows an access list of its own. After the
  upgrade, look at the owner, group and access list of the files that were changed that way, and set them again where
  they changed. See the entry under "Security" below, and "A file that takes the place of another keeps its owner, its
  group and its access list" under "Security" of 1.8.11.
- **Compatibility:** the same file format, and every file an earlier version wrote reads as before. What behaves
  differently:
  - On Windows each `update`, `compact`, key change or write over a file runs `icacls` twice: a small `update` took
    5.9 to 6.5 ms before and 40.0 to 40.8 ms now. While it runs, a program that opens the file and lets no other
    program write it is refused. A file with an access list of its own that cannot be written (read-only, or held by
    another program) is refused, and is as it was.
  - On Linux each replace starts `getfacl` or `ls` (0.5 to 0.7 ms). On Linux and macOS a file whose owner or extended
    list cannot be given is written into, and not replaced in one step, and a file changed by root, or by a member of
    its group, stays its owner's.
  - A write over a file needs room on the disk for both files.
  - A CSV header that names a column twice is refused when the columns are given. CSV that is not UTF-8 is refused,
    and already when its columns are worked out (it was refused later then, when its rows were read).
  - In CSV, `+5` in an `int` column, Base64 with padding that is not its own and a time with a fraction and no seconds
    are refused, and the JSON text `null` in a `json` column is a null.
  - A `select` that names a column twice and a CSV delimiter with no meaning are refused. A negative count is a
    `JazminValidationError` (it was an `OverflowError`).
  - A grant that leaves out its rows or its columns gives a `FutureWarning` (it works as before).
- **Also in this version** of the Python package, under 1.8.11 above: "A file that takes the place of another keeps
  its owner, its group and its access list"; "Replacing a file: what a second reading of the fix below found, before
  any release had it"; "A CSV delimiter or line end with no meaning, and a negative limit or offset, are refused, in
  every library"; "An export to a file that fails part way leaves the file that was there, and no part of the export";
  "A new file written over one that is there: a write that fails leaves the file that was there"; "CSV in and XML in:
  a file whose bytes are not UTF-8 is refused"; "A `select` that names a column twice is refused, by every library";
  "XML out: a carriage return in a value comes back"; "CSV: a value that is not of its column's type is refused, by
  one rule in every library".

### Security
- **Python, C and Java on Windows: a file that takes the place of another keeps its access list** (the Rust core;
  TASKS H-108, H-115). On Windows the core gave a new file the read-only flag of the old one and nothing more, so a
  file with an access list of its own took the list of its folder at each `update`, `compact`, key change or write
  over it. The standard library has no call for an access list, so the core now does what the JavaScript library
  does there: it asks the system's `icacls` whether the file's list is the one a new file gets in that folder,
  when the file beside is made and again when the new version is whole (a list given to the file meanwhile is
  kept). Nearly always it is, and the file is replaced in one step, as before. A file with a list of its own keeps
  it: its file beside is closed to all but its owner, and the new version is written into the file, through the
  open file that was held from the start and never one opened by its name later. Where that open file cannot be
  written (a read-only file, or one that another program lets no one write), the call is refused and the file is as
  it was. Where `icacls` cannot be run, the new version is written into the file too.
  - **While a new version is made** the file beside is opened with nothing shared, and the file itself is held
    open: it is not moved or removed meanwhile, and a program that opens it and lets no other program write it
    (`File.OpenRead` of .NET does) is refused until the call ends. The readers of the JAZMIN libraries share the
    file, and are not refused.
  - **Not kept yet:** the file's owner where the file is replaced in one step, as in JavaScript (the access list
    says who may read and write, and that is kept).
  - **What it costs, measured** (Windows 11, a file of 1,000 rows, the median of 7 runs of 25 calls, three rounds
    of each): `update` took 5.9 to 6.5 ms a call before and 40.0 to 40.8 ms after; a write over the file 1.8 to
    1.9 ms and 35.6 to 36.6 ms. That is the two runs of `icacls`, about 17 ms each; a file with a list of its own
    costs the same. Peak memory of the timing program: 7.3 MB before and 7.7 MB after (working set, three runs of
    each). Linux and macOS are as they were. TASKS H-115 has the way to take the cost away (the system's own
    calls, which the core does not allow itself today).
  - **Tests:** eleven in the core, run on Windows in CI. Before the change five of the first eight failed there;
    nine deliberate mistakes in the new code were each caught by at least one.

### New
- **A masked column as one column in Arrow output: C, Java and Python** (TASKS H-73 points 3 and 5, and H-75,
  point 6 of the [design note](docs/design/access-info-in-the-core.md)). Viewers, CSV and Python's `find` give a
  masked column as one column (spec 7.6.8). Rows as Arrow came only as the file stores them: for each masked
  column, the columns that hold what it shows and what is not masked, and the column itself once its lock is open.
  Now a caller can ask for the one column. **C:** `"masked": "merge"` in the query of `jazmin_query`, with
  `"reveal"` (true, false or a list of column names). **Java:** `new Query().maskedAsOne()`, with
  `revealMasked(false)` or `revealMasked("card")`. **Python:** `masked="merge"` and `reveal_masked=` for
  `to_arrow`, `to_arrow_ipc`, `to_pandas` and `to_columns`, as `find` and `rows` have them. A row gives its
  value when it is not masked there or when the column's lock is open, and else what its mask shows. A column that
  may hold what a mask shows is text; one that is revealed has its own type. `select` names the view's columns
  and a filter the columns as stored. **Nothing changes for a caller of today:** without the option the stream is
  the one it was, and the same bytes (checked against the build before, on three files). In
  `jazmin_export_csv` and Java's `exportCsv` the options say how masked columns are written, as before, and a
  query that says it is refused. C and Java now pass the conformance suite's level `merged` (24 cases), so every
  implementation passes every level. Measured through C on 500,000 rows of six columns, two of them masked, three
  processes of five runs: as stored 148 to 158 ms with the lock shut and 182 to 201 ms with it open (149 to 173 ms
  and 182 to 198 ms before this change); as one column 171 to 185 ms shut, 171 to 182 ms open, and 216 to 234 ms
  open with nothing revealed. The process grows by 6.7 to 7.7 MB in each (7.0 to 8.0 MB before). In the Rust
  core: `Table::arrow_cursor_merged` and `Table::arrow_merged`. No change to any file.
- **Who a shared file is shared with, from the Rust core, Python, C and Java** (TASKS H-75,
  [design note](docs/design/access-info-in-the-core.md)). The JavaScript and .NET libraries have given a shared
  file's owner the list of its grants for a long time (`reader.access.grants`, `reader.Access.Grants`); the others
  gave nothing, so a program there could not check a grant or a revocation it had just made. Now: the core's
  `Table::access()`, Python's `reader.access`, C's `jazmin_describe(reader, "access", ...)` and Java's
  `reader.access()`. With the owner key: each grant by its key's id (never its key), with its rows, column groups,
  label, kind, expiry, file groups and limit, and the columns of each column group. With an access key: its own id,
  whether it is an online key, its expiry and its limit. A file that is not shared gives nothing. The conformance
  suite's level `shared` has 19 new cases, which all six implementations pass. For the owner, the first ask takes
  about 1.5 ms for 1,000 grants and 16 to 20 ms for 10,000 (JavaScript: 3 to 9 ms and 20 to 53 ms). No change to
  any file.

### Fixes
- **Python: `update(tables=...)` takes the file's first table wherever it is named** (issue #555, TASKS H-112).
  `tables` is a dict of each table's changes by its name. The package took the file's first table there only when it
  was named first. Named after another table, a correct change was refused as
  `tables: give table 'a''s changes either in tables or with the other arguments, not both`, with no other argument
  given, and the file was left as it was. The check asked whether any change had been read yet, and the tables of
  `tables` are read into the same list. It now asks whether the other arguments (`insert`, `delete`, `set` and
  the rest) gave changes. So the order of the names makes no difference, and the first table's changes given both
  ways are refused wherever the table is named.
  - **Who has it:** the Python package from 0.3.0, where `update` came, to 0.6.0 (the line is in each tag; run on
    `main`, and on 0.6.0 by the issue). **Until 0.7.0, name the file's first table first in `tables`.**
  - **The other libraries:** JavaScript takes both orders (run with this change). The issue found the same for
    Java 0.1.0. .NET and C were not run.
  - **Tests:** 6 new in `python/tests/test_update.py` (two tables in both orders; three tables with an insert, a
    delete and a `set` in all 6 orders, to the same counts and rows; two of three tables in 6 orders; with a table
    renamed, taken away and added; a file of the fixtures; the refusal that is meant, for 24 pairs of `tables` and
    another argument). On `main` 4 of the 6 fail. Deliberate mistakes: 5 made, 5 caught. The whole Python suite:
    265 tests pass, 5 skipped.
  - **What it costs,** in Docker (Linux, Python 3.13), `main` and the change by turns in 5 processes each: an
    update of a file of three tables, 200 calls a process, takes 5.26 ms (5.10 to 5.57) → 5.21 ms (5.11 to 5.23),
    and the most memory is 16.9 to 17.5 MB → 17.3 to 17.5 MB. No difference that the runs show.
- **Python, C and Java: a CSV header that names a column twice is refused** (TASKS H-77; JavaScript and .NET have
  this in 1.8.10, below). When the caller gives the columns (`columns=` in Python, `jazmin_writer_csv` in C,
  `writer.csv` in Java), a header such as `id,name,id` was taken, and both fields went to the one column: in the
  Rust core the later one won when it had a value, and the other was dropped without a word. Now it is refused:
  `CSV column 'id' is in the header more than once`. **Compatibility:** a CSV file with such a header that was
  imported before is refused now; before, one value of every row was left out.
- **The Rust core, Python, C and Java: CSV bytes that are not UTF-8 are refused when the columns are worked out**
  (TASKS H-77). Only the header was looked at then, so such text gave a column of strings and was refused later,
  when its rows were read (`CSV is not UTF-8 text`); no file was ever written from it. Measured through C
  (`jazmin_csv_columns` of a file, three processes of five runs): 500,000 rows as 29.0 MB take 40 to 45 ms where
  they took 34 to 39 ms, and 42.2 MB with letters that are not ASCII in every text field 53 to 56 ms where they
  took 37 to 41 ms; the most memory of the process was 3.2 MB (3.4 MB before). The import of either file as a whole
  (Python's `import_csv_file`, six processes of five runs on the same machine, which was not quiet) took 512 to
  1447 ms.

### Changes
- **The Rust core reads compressed sections faster** (and so Python, C and Java; TASKS H-99). A section's length
  is in its envelope. A DEFLATE payload is now inflated into one buffer of that length, in one pass, where a
  vector was grown: filled, copied to one twice as long and filled again. A Brotli payload has its room set
  aside by the same rule. Every read of a file goes through this.
  - **Measured** on 300,000 rows of seven columns, in Docker, median of 9 runs by turns, before → after.
    DEFLATE: 20,000 lookups of one row 5,183 → 4,680 ms (single runs 5,145 to 5,210 before, 4,656 to 4,713
    after); an Arrow stream 47.4 → 41.4 ms (46.3 to 50.2, 40.1 to 44.7); the view of masked columns of a
    fixture, read 3,000 times, 946 → 908 ms (935 to 995, 902 to 915); two columns of every row 22.1 → 19.6 ms
    and seven columns 64.1 → 60.2 ms, where some single runs before and after are the same (20.8 to 26.1 and
    19.0 to 22.7; 60.9 to 67.2 and 58.2 to 62.2); CSV 87.9 → 87.3 ms, no difference. Brotli: 20,000 lookups
    5,544 → 3,416 ms (5,507 to 5,568, 3,393 to 3,431); seven columns 61.8 → 57.1 ms (60.8 to 63.9, 55.1 to
    60.2); two columns 15.9 → 15.0 ms and an Arrow stream 41.0 → 39.9 ms, inside the spread. Why the lookups
    of the Brotli file gain more than its scans was not found out. Most memory was 3 to 16 MB before and
    after, the same in each.
  - **What a file gives is the same, and what was refused is refused in the same words.** Tests hold it for
    DEFLATE and for Brotli: the payload; a payload longer or shorter than its envelope says; a stream that is
    damaged or cut short.
  - **Memory on the word of an envelope.** Memory is set aside before a payload is unpacked only for a length
    its stream can give (DEFLATE gives at most 1,032 bytes for each byte of its stream) and up to 16 MiB.
    For any other length the payload is read as before, with memory taken as it is unpacked. A test holds what
    is set aside for each case.
  - **Where the time of one lookup goes** (profiled; about 258 µs before): inflating the chunk's columns 128 µs
    (104 µs now), its CRC-32 11 µs, the filter's column decoded for every row 40 µs, the values of the one row
    44 µs, the loop over the rows and the rest 35 µs. The index is not what is slow: for these rows the chunk
    statistics leave one chunk, and the index is passed over. What is left is in TASKS H-99.
  - **Deliberate mistakes:** 14, each caught by a test.
- **Python: a grant that leaves out its rows or its columns now warns** (TASKS H-74, point 5 of the
  [design note](docs/design/access-info-in-the-core.md); JavaScript and .NET have this in 1.8.10, below). Such a
  grant opens every row, or every column (spec 7.6), so a line left out by mistake gives a key the whole file. **It
  still opens them, and nothing changes in any file:** the package now says so, and its next major version refuses
  it, as the Java library does. Say both, with the word for "all" when that is meant: `"rows": "*"` and
  `"columns": "*"`. The warning is a `FutureWarning` at the line that gave the grant
  (`python -W error::FutureWarning` refuses it now, before anything is written). The grants a file has are carried
  by an update, an append, a compact and a key rotation with no warning. `grant_access` warns only for a key with
  no grant that is not given its rows or its columns; for that it reads the file's list of grants first when it is
  given no rows or no columns (that look takes 0.16 to 0.32 ms on a file of 200,000 rows with 50 grants, three
  sets of 15 runs; the grant itself takes 96 to 113 ms, three processes of nine runs). The Python quickstart runs
  with the warning made an error. The C interface and the Rust core take such a grant as before.

## Java library 0.2.0 - 2026-12-25 (file format 1.0)

`za.co.smithsoft:jazmin:0.2.0` on Maven Central. **CSV in and out, new keys for a file, and a masked column as one
column, from Java and C; and a security fix for a file that a new version takes the place of.** `reader.exportCsv`,
`Jazmin.csvColumns` and `writer.csv` read and write CSV with no Arrow library; `Jazmin.rotateKey` and
`Jazmin.rotateOwnerKey` give a file new keys; `new Query().maskedAsOne()` gives a masked column as one column. A file
that takes the place of another now keeps its owner, its group and its access list. Most entries below are of the C
interface ([rust/jazmin-c](rust/jazmin-c/README.md)), which the jar has inside and which is not published on its own:
reading, writing, updating, appending, shared files and change files from C were already in the 0.1.0 jar, and are
listed here because no release named them before. Section 29 of the [user
guide](docs/USER-GUIDE.md) and [java/README.md](java/README.md) show each call. Until 1.0 a method may still change
between versions.

- **Upgrade every program that puts a new version of a file in its place** (`Jazmin.update`, a write over a file) **as
  another user than the file's owner, or in a folder that other users can write in.** Up to 0.1.0 a file replaced so
  kept its permissions and nothing more: on Linux and macOS it lost its owner and group, on Linux an extended access
  list, and on Windows an access list of its own. After the upgrade, look at the owner, group and access list of the
  files that were changed that way, and set them again where they changed. See "Python, C and Java on Windows: a file
  that takes the place of another keeps its access list" under "Security" of Python package 0.7.0, and "A file that
  takes the place of another keeps its owner, its group and its access list" under "Security" of 1.8.11.
- **Compatibility:** the same file format, and every file reads as before. What behaves differently:
  - On Windows each replace of a file runs `icacls` twice (about 17 ms each). While it runs, a program that opens the
    file and lets no other program write it is refused. A file with an access list of its own that cannot be written
    (read-only, or held by another program) is refused, and is as it was.
  - On Linux each replace starts `getfacl` or `ls`. On Linux and macOS a file whose owner or extended list cannot be
    given is written into, and not replaced in one step; a file changed by root, or by a member of its group, stays
    its owner's; and a file that the user may neither read nor write to is no longer replaced.
  - A `select` that names a column twice is refused.
- **Also in this version** of the Java library, under 1.8.11 above: "A file that takes the place of another keeps its
  owner, its group and its access list"; "Replacing a file: what a second reading of the fix below found, before any
  release had it"; "A CSV delimiter or line end with no meaning, and a negative limit or offset, are refused, in every
  library"; "CSV in and XML in: a file whose bytes are not UTF-8 is refused"; "A `select` that names a column twice is
  refused, by every library"; "XML out: a carriage return in a value comes back"; "CSV: a value that is not of its
  column's type is refused, by one rule in every library". Under Python package 0.7.0 above: "Python, C and Java on
  Windows: a file that takes the place of another keeps its access list"; "A masked column as one column in Arrow
  output: C, Java and Python"; "Python, C and Java: a CSV header that names a column twice is refused"; "The Rust
  core, Python, C and Java: CSV bytes that are not UTF-8 are refused when the columns are worked out"; "The Rust core
  reads compressed sections faster".

### New
- **New keys for a file, through C and Java** (TASKS H-75, point 4 of the
  [design note](docs/design/access-info-in-the-core.md); issue #337). What `rotateKey` and `rotateOwnerKey` do in
  JavaScript, and `rotate_key` and `rotate_owner_key` in Python, for when a key may be known to someone who should
  not have it. **C:** `jazmin_rotate_key` writes a file again under another key or a password (`{"kdfIterations"}`
  for a password), and gives `{"bytes": ...}`. `jazmin_rotate_owner_key` gives a shared file a new owner key (the
  caller's, or one it makes), every grant a new access key, and every online grant a new unlock token. No secret is
  in its answer, as nowhere in this interface: the caller gives an empty set of secrets (`jazmin_secrets_new`), the
  new keys and tokens are put in it under names, and the answer has the names, with the id of the key each grant
  had (`previous`), the new key's id, and the grant's label, kind and expiry. `jazmin_secrets_get`, also new, reads
  a secret of a set by its name. A set that is not empty is refused before the file is touched. **Java:**
  `Jazmin.rotateKey(path, new RotateOptions().key(old).newKey(new))` (or `password`, `newPassword`,
  `kdfIterations`), which gives the new size, and `Jazmin.rotateOwnerKey(path, ownerKey[, newOwnerKey])`, which
  gives an `OwnerKeyRotation`: the new owner key and a `RotatedAccessKey` for each grant (`previous()`,
  `keyId()`, `key()`, `label()`, `online()`, `expires()`, `unlockToken()`). Printed, both have ids and labels
  and no key or token. In both languages the old keys open nothing of the new version, a grant keeps its rows,
  columns, file groups, label, expiry and limit, a grant whose time has passed is left out, and what is refused
  leaves the file the same byte for byte. The C interface version stays 1: functions are added and none changes.
  Checked through the built C library on copies of the suite's test files: 26 files written under another key and a
  password, and 25 shared files under a new owner key, with 73 grants followed from old key to new. Measured on
  Linux in Docker, three processes of five runs, a file of 1,000,000 rows of four columns: another key for a file
  of 7.1 MB takes 505 to 536 ms through C, 544 to 596 ms through Java and 552 to 623 ms through Python; a new
  owner key for a shared file of 6.5 MB with 50 grants takes 516 to 550 ms through C, 554 to 659 ms through Java
  and 524 to 673 ms through Python. The C process grows by 6.1 MB for another key and by 7.4 to 7.5 MB for a new
  owner key. The Rust core is not changed, and no file is.
- **CSV through C and Java** (TASKS H-75, point 7 of the [design note](docs/design/access-info-in-the-core.md); issue
  #337). Neither needs an Arrow library for it. **C:** `jazmin_export_csv` gives the rows a query selects as CSV
  text, read a piece at a time as an Arrow stream is; `jazmin_csv_columns` gives the columns that CSV text makes,
  from memory or from a file on disk; `jazmin_writer_csv` gives a table rows from CSV text, in pieces cut anywhere,
  in a new file, an append and an update (`"upsert"` too). **Java:** `reader.exportCsv`, `Jazmin.csvColumns`,
  `writer.csv`, `writer.upsertCsv` and `CsvOptions`; and `writer.upsert(InputStream)`, which was missing (TASKS
  H-76). The text and the rules are those of the other libraries (spec 10.2): both run the shared CSV vectors, each
  text whole and again a few bytes at a time. The header names the table's columns, in any order. CSV has no mark
  for its end, so the caller says it, and a file is not finished while a text is open; text with no header is
  refused. The C interface version stays 1: functions are added and none changes. **In the Rust core,** CSV text
  can be given a piece at a time (`CsvRows::pieces`) and a table's CSV asked for a piece at a time
  (`Table::csv_cursor`, `Table::next_csv`). `write_csv` writes the text it wrote before, and Python's
  `import_csv_file` and `to_csv` take the time and the memory they took (measured before and after: 477 to 561 ms
  and 249 to 357 ms before, 484 to 578 ms and 233 to 335 ms after, within 0.2 MB). 500,000 rows as 29.0 MB of CSV
  are made into a file in 469 to 520 ms through C and 497 to 524 ms through Java, and written as CSV again in 206
  to 220 ms and 219 to 243 ms; the C process grows by 6.8 MB. New examples:
  [csv.c](rust/jazmin-c/examples/csv.c), and a CSV step in [Write.java](java/examples/Write.java). The spec (10.2)
  now also says how CSV is read when the columns are given, that text of no bytes has no header, and that text
  given in pieces reads the same. No change to any file.
- **Change files can be made and applied from C** (TASKS L-1, issue #337; design step 2, last part):
  `jazmin_write_changes` makes a change file of the rows that the holder of a key wants updated, added and deleted,
  and `jazmin_apply_changes` applies one for the file's owner, with `overwrite`, `dryRun`, `keyId` and
  `receivedAt`. It gives the sender, the rows updated, added and deleted, the changes held (with the values seen,
  wanted and there now) and those refused. The whole `sequences` level of the conformance suite (53 cases) now runs
  through the C interface. A change file of 12,000 changes to a file of 1,000,000 rows is made in 94 to 101 ms and
  applied in 237 to 244 ms. A new example, [changes.c](rust/jazmin-c/examples/changes.c). With this the C interface
  does everything the design note for writing planned.
- **New JAZMIN files can be written from C** (TASKS L-1, issue #337; design:
  [c-header-writing.md](docs/design/c-header-writing.md), step 1, first part). Eight new functions in
  [jazmin.h](rust/jazmin-c/include/jazmin.h): `jazmin_create`, `jazmin_writer_rows`, `jazmin_writer_finish`,
  `jazmin_writer_free`, `jazmin_arrow_columns`, `jazmin_generate`, and `jazmin_secrets_new`, `_set` and `_free`. Rows
  go in as an Arrow stream in pieces of any size. The file is written beside its path and put there only when it is
  whole and flushed, so a file that was there is never lost to a failed write. It writes files with no key, a key or
  a password, of one table or several, with indexes, a sort order, metadata and links. Files shared with access keys,
  1,000,000 rows of three columns are written in 321 to 333 ms with 3.3 MB of memory. Not published: you build it from
  this repository ([how](rust/jazmin-c/README.md)).
- **Files can be updated from C** (TASKS L-1, issue #337; design step 2, second part): `jazmin_update` starts an
  update, which writes the file again with changes. Its options delete rows and set values in each table, give a
  table a new order, indexes, new fields and masks, add, remove and rename tables, change the links, the metadata,
  the document's settings and the saved shapes, and in a shared file grant and revoke keys and change or remove
  locks. The writer functions give it rows (for any table, and for the tables it adds) and stored files. The file's
  lock is held from the start, and the file is as it was until `jazmin_writer_finish`. A file of 1,000,000 rows is
  updated in 403 to 413 ms. A new example, [update.c](rust/jazmin-c/examples/update.c). The core has
  `jazmin::datetime_from_text`, the filters' reading of a date and time, for bindings. A message that refuses an
  option names it as C gives it (`removeTables`, not the core's `remove_tables`), and `jazmin_describe` gives
  `writtenAt` (the last append, or when the file was written) as the other libraries do, in place of `modified`,
  which was 1970 for a file never appended to.
- **Files can be appended to from C** (TASKS L-1, issue #337; design step 2, first part): `jazmin_append` starts an
  append, and the writer functions give it rows (`"insert"` or `"upsert"` by key columns) and stored files. Its
  options delete rows by a filter, add to the metadata, take stored files out, give object columns new fields, and
  in a shared file grant keys access. The file's lock is held from the start; nothing changes in the file until
  `jazmin_writer_finish`. 100,000 rows are appended to a file of 1,000,000 in 89 to 107 ms. A new example,
  [append.c](rust/jazmin-c/examples/append.c).
- **Shared files can be written from C** (TASKS L-1, issue #337; the second part of the step above): `access` (a
  partition column, column groups, and grants with their partitions, column groups, file groups, expiry, unlock token
  and edit limit), masked columns and their `locks`, stored files (`jazmin_writer_file`, from memory or from a file on
  disk, read a block at a time), the document's `package` settings, saved `shapes` and `regroup`. No key, password or
  token goes in the options: each is given under a name in a `jazmin_secrets`, and the options hold the name. A new
  example, [share.c](rust/jazmin-c/examples/share.c).
- **JAZMIN files can be read from C** (TASKS L-1, issue #337): a C header,
  [rust/jazmin-c/include/jazmin.h](rust/jazmin-c/include/jazmin.h), on the Rust core, for languages that can call a C
  library. Rows come as an Arrow stream, a piece at a time; queries, options and descriptions are JSON text. It reads
  everything the other libraries read; writing comes later. It is not published: you build it from this repository
  ([how](rust/jazmin-c/README.md)). 200,000 rows of nine columns read in 121 to 130 ms with at most 7.7 MB of memory.

## 1.8.10 - 2026-12-23 (file format 1.0)
A security fix in the .NET library, for files shared with access keys whose keys have limits; two fixes for CSV; and a
warning for a grant that does not say its rows or its columns. No change to the file format.
`npm install @smithsoft-studios/jazmin@1.8.10`, `dotnet add package Jazmin --version 1.8.10`.

- **Upgrade every .NET program that changes masks in a shared file whose keys have limits** (`Edit` on a grant):
  .NET 1.8.0 to 1.8.9 leave a key's limit out of the file in the case described under "Security", and it does not
  come back by itself. That entry says what to check and how to give a limit again. The JavaScript library was
  not affected; it has the same version number, as always.
- **Compatibility:** the same file format, and every file reads as before. Three things behave differently: a CSV
  header that names a column twice is refused when the columns are given; .NET writes some floats and JSON text in
  CSV and XML as the other libraries do; and a grant that leaves out its rows or its columns gives a warning (it
  works as before).

### Security
- **.NET: a key lost its limit on what it sends back when an update changed masks** (.NET 1.8.0 to 1.8.9; TASKS
  H-82). A grant's limit (`JazminGrant.Edit`, spec 7.9.1) narrows what its key may send back through the document:
  fewer columns, no rows added, none deleted. `JazminFile.Update` with `Masks` wrote every grant that **lists its
  column groups** (`Columns = [...]`) again without its limit. Run with the released packages: in 1.8.9, when the
  update masked a column, changed a mask or took one away; in 1.8.0 to 1.8.8, when it masked a column, or changed
  or took away a mask that shows part of the value or masks only some rows. From then on the key could make change
  files for every column the document lets change, and add and delete rows where the document does, and
  `ApplyChanges` took them. A limit that was marked as lost (it allows nothing until the key is granted again)
  became no limit the same way. **Not affected:** what any key can read; a grant of every column (`AllColumns`, or
  `Columns` not given), which kept its limit; a file without limits or without masks; and the JavaScript library,
  the Rust core, the Python package, C and Java, which always kept the limit (run in the same four cases). **If
  you changed masks with such a release** in a file whose keys have limits: the file keeps no mark of a limit that
  went, so list the grants with the owner key (`reader.Access.Grants`), and give each key that should have a
  limit its limit again (`JazminFile.GrantAccess(file, owner, new JazminGrant(key) { Edit = ... })`, which keeps
  the rest of the grant); and look over the change files applied since the masks changed. **The cause:** the .NET
  library made the grant again by listing its members, and the list did not have the limit, which came later
  (1.8.0). Every place that writes a grant again now starts from one copy of the whole grant
  (`JazminGrant(from, key)`) and says only what differs; a test fails when a member of a grant is not in that
  copy, and another takes two grants with every member set through each change an owner makes (update, append,
  compact, masks given, changed and taken away, a new owner key) and compares them after each. The JavaScript
  library and the Rust core have a matching test each. The spec said already that a grant written again keeps its
  limit (7.9.1, 11.1); "Changing masks" (7.6.8) now says so in its own words. **Compatibility:** no change to the
  file format, and every file reads as before; a limit that an older release left out stays out until it is given
  again.

### Fixes
- **.NET: CSV has the same text as the other libraries write** (TASKS H-69). The values were the same and read back
  the same, and the text was not: a float was written `1E+21`, `1E-07`, `1E+15` and `-0` where JavaScript, the
  Rust core, Python, C and Java write `1e+21`, `1e-7`, `1000000000000000` and `0`; and the JSON text of a
  `json`, list or object value had every character past ASCII, and `<`, `>`, `&`, `'`, `+` and `"`, as a
  `\u` escape (`C\u00F4te` for `Côte`). `CsvFormat.Write` now writes both as the others do, and so does the XML
  export, which uses the same texts. New: `CsvFormat.Write(output, columns, rows, delimiter, newline)` ends each
  record with `"\n"` or `"\r"` where the default is `"\r\n"`, as `newline` does in JavaScript. The spec says how
  a float and JSON text are written (10.2), with two new vectors in `spec/conformance/csv.json` (36 texts), and
  the .NET library now runs every vector (it left out two of the eight files written). **Compatibility:** CSV
  and XML text written by .NET changes for such values; every library reads the old text and the new. Measured
  (200,000 rows, three processes of five runs, before and after in turn): a file with `json`, list and object
  columns 574 to 1252 ms and 605 MB allocated a run before, 584 to 992 ms and 591 to 592 MB after; a file of
  whole numbers, floats and text 54 to 63 ms before and 55 to 63 ms after, 96 MB allocated both times. The most
  memory of the process was 143 to 145 MB before and 149 to 157 MB after.
- **CSV: a header that names a column twice is refused** (JavaScript and .NET, TASKS H-77). When the caller gives
  the columns (`importCSVFile` with `columns` in JavaScript, `JazminConvert.FromCsvFile` with `columns` in .NET), a
  header such as `id,name,id` was taken, and both fields went to the one column. One of the two values was dropped
  without a word: the later field won. Now it is refused: `CSV column 'id' is in the header more than once`. With
  the columns worked out it was refused already (`Duplicate column 'id'`), and still is. The spec says so now
  (10.2), and three vectors in `spec/conformance/csv.json` hold every library to it (the third says that names
  are compared exactly, so `id` and `ID` are two columns). Python, C and Java get the same with their next
  releases.
  **Compatibility:** a CSV file with such a header that was imported before is refused now; before, one value of
  every row was left out.

### Changes
- **A grant that leaves out its rows or its columns now warns** (JavaScript and .NET, TASKS H-74, point 5 of the
  [design note](docs/design/access-info-in-the-core.md)). Such a grant opens every row, or every column (spec
  7.6), so a line left out by mistake gives a key the whole file. **It still opens them, and nothing changes in any
  file:** the libraries now say so, and their next major versions refuse it, as the Java library does. Say both,
  with the word for "all" when that is meant. **JavaScript:** `rows: '*'` and `columns: '*'`; a
  `DeprecationWarning` with the code `JAZMIN_GRANT_ALL`, once in a process (`node --throw-deprecation` stops a
  test run with it). **.NET:** two new words, `AllRows = true` and `AllColumns = true` on `JazminGrant` (`Rows` and
  `Columns` left out still mean all); a trace warning, once in a process;
  `AppContext.SetSwitch("Jazmin.RequireGrantRowsAndColumns", true)` refuses such a grant now. A grant that says
  `AllRows` and lists `Rows` is refused, and so for columns. The grants a file has are carried by an update, an
  append, a compact and a key rotation with no warning. `grantAccess` warns only for a key with no grant that is
  not given its rows or its columns. The guide, the READMEs and the quickstarts now say both in every grant: each
  quickstart runs with the warning made an error. The Python package warns the same way from its next release.

## Java library 0.1.0 - 2026-12-22 (file format 1.0)

`za.co.smithsoft:jazmin:0.1.0` on Maven Central. **The first release of the Java library:** it reads and writes
JAZMIN files from Java 22 and later, with no other library needed. The jar has the C library on the Rust core inside
for Linux (x86-64 and arm64, glibc 2.28 or later), macOS (arm64 and x86-64) and Windows (x86-64), so Java reads and
writes exactly what Python and C do. It passes the conformance suite's reading levels (733 cases), its `write`
level and its `sequences` level. `reader.access()` (who a shared file is shared with; under "Python package 0.7.0" above for
the other libraries) is in it. Section 29 of the [user guide](docs/USER-GUIDE.md) and
[java/README.md](java/README.md) show each call. Until 1.0 a method may still change between versions.

### New
- **A jar of the Java library with the C library inside** (TASKS L-1, issue #337; step 3 of
  [docs/design/java.md](docs/design/java.md)): for Linux (x86-64 and arm64, glibc 2.28 or later), macOS (arm64 and
  x86-64) and Windows (x86-64). With it nothing but Java is needed: on first use the library for the system is
  copied to a new folder that only the user can use, loaded, and removed (about 40 ms, once). `jazmin.library`
  still names a library to use instead. A new workflow, "Java package", builds the jar and runs both examples from
  it on each of the five systems. The sources jar, the Javadoc jar and the project details that Maven Central asks
  for are built and checked with it.
- **The Java library writes JAZMIN files** (TASKS L-1, issue #337; step 2 of
  [docs/design/java.md](docs/design/java.md)): `Jazmin.create`, `Jazmin.append` and `Jazmin.update` give a
  `JazminWriter` that takes rows as Arrow IPC data (bytes or an `InputStream`) and stored files;
  `reader.writeChanges` and `Jazmin.applyChanges` make and apply change files; `Jazmin.newKey` and the like make
  new secrets. Every option is a Java class (`CreateOptions`, `ColumnSpec`, `Grant`, `LockSpec`, `Mask`,
  `TableChange` and others); keys, passwords and tokens are never put in JSON, in a message or in a `toString()`.
  A `Grant` must say which rows and which columns its key opens (`rows(...)` or `allRows()`, `columns(...)` or
  `allColumns()`); one that does not is refused, so no key is given the whole file by a call left out.
  The conformance suite's `write` level (15 cases) and `sequences` level (53 cases) pass through it, and in CI the
  JavaScript and .NET libraries read the files it writes. 1,000,000 rows of three columns are written in 385 to 524
  ms, against 443 to 466 ms through C. A new example, [Write.java](java/examples/Write.java).
- **A Java library that reads JAZMIN files** (TASKS L-1, issue #337; step 1 of
  [docs/design/java.md](docs/design/java.md)): [java/](java/README.md), for Java 22 and later, with no other library
  needed. It calls the C interface through `java.lang.foreign`, so no Java code knows the file format. It reads
  rows as an Arrow stream a piece at a time, filters, counts, one row, export shapes as JSON or XML, stored files,
  locks, masked columns, links, the whole-file check and publisher signatures. The conformance suite's reading
  levels (714 cases) pass through it on Linux, Windows and macOS with Java 22 and Java 25, with Apache Arrow reading
  the rows. 200,000 rows read as an Arrow stream of 22.2 MB take 214 to 255 ms, against 195 to 252 ms from C. An
  example, [Quickstart.java](java/examples/Quickstart.java), and section 29 of the user guide.

## 1.8.9 - 2026-12-21 (file format 1.0)
Fixes for files shared with access keys: change files, limits on what a key may send back, and masks. No change to the
file format. `npm install @smithsoft-studios/jazmin@1.8.9`, `dotnet add package Jazmin --version 1.8.9`.

- **Compatibility:** the same file format, and every file reads as before. Two things behave differently:
  JavaScript exports give the columns of `select` in the order asked and refuse a name they do not have (first entry
  below); and `applyChanges` is refused at once while another program is writing the file.
- **Upgrade every program that writes shared files with limits** (`edit` limits on a key): 1.8.0 to 1.8.8 leave a
  key's limit out of the file in one case, described below, and it does not come back by itself.

### Fixes
- **JavaScript: an export or a merged view gives the columns of `select` in the order asked, and refuses a name it
  does not have** (TASKS H-73), as .NET, the Rust core and Python do. `toCSV`, `toJSON`, `toXML`, their streams,
  the browser library's exports and `maskedView` gave the columns in the table's order whatever order was asked.
  With masked columns merged they left out a name the view does not have, such as a misspelt one or a shown or an
  unmasked column, and now refuse it with `JazminValidationError` (`Unknown column 'x'`). **A program that named
  columns out of the table's order gets them in its own order now**; one that names them in the table's order sees
  no change. The rule is in spec 7.6.8, and the `merged` conformance level has 8 more cases (24), which all four
  libraries pass; the CSV vectors have one with the columns out of order.
- **A key's limit on what it may send back is kept when you allow less for a while** (JavaScript, .NET and Python, TASKS
  H-60). When you changed a document's settings to allow no more than a key's limit does, the limit was left out of the
  file. When you then allowed more again, the key could send back all of it. Now the limit stays until you remove it
  (spec 7.9.1). **If you ever did this**, look at the owner's list of grants and grant those keys again with their limit:
  a lost limit doesn't come back, and the file can't show that it is gone. **Upgrade every program that writes such
  files:** releases 1.8.0 to 1.8.8, and Python 0.3.0 to 0.5.0, leave the limit out when they write one. They read the new
  files and keep keys to their limits; releases before 1.8 read them and take no changes, as for any file with limits.
- **An added row whose key names its partition, when a change file is applied** (JavaScript, .NET, the Rust core
  and Python; TASKS H-68). When the partition column of a shared file is one of the columns that identify a row
  (`edit.key`), the libraries treated an added row as one that names no partition. A key granted one partition
  could then add a row whose key names another partition: the row was stored in the key's own partition, under a
  key the file might hold already, so the file could end with two rows of one key. And a key granted every
  partition had such rows refused ("an added row must name its partition"). Now the partition is taken from the
  key: the row is added when that partition is granted, and refused when it is not. No key could read or change
  rows outside its grant by this. Spec 7.9 says it now; of five new cases in the conformance suite's `sequences`
  level, three failed before the fix. No change to the format.
- **A row with no partition value, when a change file is applied** (JavaScript and .NET, TASKS H-51). In a shared
  file, a row whose partition column is null is in the partition named by the empty text (spec 7.6.2). When they
  applied a change file, the JavaScript library named it `null` and .NET by another name. So a key granted that
  partition (`rows: ['']`) had its changes to those rows refused; and in JavaScript, in a file that also has a
  partition whose name is the text `null`, a key granted only that one could move a row to the partition of null
  values, or add one there. Both now name it as the spec and their writers do. Python was right.
- **Applying a change file holds the file's lock from before it reads the file** (JavaScript, .NET and Python, TASKS
  H-65). It compared the rows first and took the lock only to write. A row another program changed in between was
  overwritten, where it should have been held as a conflict. While another writer is at work, `applyChanges` is now
  refused at once ("Another writer is changing ..."), also when it would have had nothing to write. A dry run takes no
  lock, as before.
- **Removing a mask takes away what keys had by it only** (Python; in JavaScript and .NET, for a mask that shows
  nothing). This is for files with the fault fixed in 1.8.8, where a mask gave keys another column, such as `note`:
  after the mask was taken away or replaced, keys could still read `note`. Now they can't, in any table. If you granted
  that group to a key yourself, grant it again.
- **A column masked, unmasked and masked again stays with the keys that had it** (JavaScript and .NET). A key whose
  grant names column groups lost the column the second time. Grant such keys again if you have a file where it happened.
- **Masking every column of a group in one table leaves the group in other tables alone** (JavaScript and .NET). Keys
  lost a group of the same name in the file's other tables too. Grant such keys again if you have a file where it
  happened.
- **An update that takes away or replaces a mask with `rows` can set a sort column by the masked column's values**
  (JavaScript and .NET). It failed with "rows to move were found", and the file stayed as it was.
- **Sorting a large table in the same update that changes its masks** (.NET). It failed with "expected 3 values, got 5"
  or another such message when the table has more rows than are sorted in memory, and the file stayed as it was.

## Python package 0.6.0 - 2026-12-21 (file format 1.0)

`pip install --upgrade jazmin`. **CSV in and out, the owner's calls for shared files, and a masked column as one
column.** With this version the Python package does what the JavaScript and .NET libraries do for the owner of a shared
file: it grants and revokes by key, gives a file new keys, and does a key service's part for online keys and locks. It
also fixes an update that could lose another program's appends. Section 27 of the
[user guide](docs/USER-GUIDE.md#27-python-guide) shows each call. The file format is 1.0, as before.

- **Compatibility:** every file an earlier version wrote reads as before, and calls written for 0.5.0 work unchanged.
  Two things behave differently: `jazmin.update` and `jazmin.apply_changes` are refused with `OSError` while another
  program is writing the file, where they went ahead before; and writing a new file takes a few milliseconds longer,
  because it is flushed to storage.
- **If you ran an update while another program appended to the same file** (0.3.0 to 0.5.0), the appended rows may be
  missing from the file: see the first fix below.
- **Upgrade every program that writes shared files with limits:** 0.3.0 to 0.5.0 leave a key's limit out of the file in
  one case, described below.

### New
- **CSV in and out, in the Rust core and the Python package** (spec 10.2; Python was the one library without it).
  `reader.to_csv()` gives the rows a filter, `select`, `offset`, `limit` and `reverse` choose as CSV text, or
  writes them to a file (`reader.to_csv("people.csv")`); `jazmin.from_csv(text, file)` and
  `jazmin.import_csv_file(path, file)` make a file from CSV, with the columns worked out from the data (or given,
  with `columns=`), any writer option (`key=`, `indexes=`, `sorted_by=`, `access=` and the rest) and a
  `delimiter`. The CSV is read and written a block at a time by the core, and no Python value is made of a cell:
  1,000,000 rows (70 MB of CSV) are imported in 798 to 803 ms and exported in 422 to 438 ms, with 19 MB of memory
  either way. On the same file the JavaScript library takes 1,574 to 1,626 ms and 326 to 375 MB to import, and 567
  to 604 ms and 177 to 180 MB to export. Rust: `jazmin::csv_columns`, `CsvRows`, `write_csv`.
- **Python: `jazmin.compact`, and `progress` while a file is written.** `jazmin.compact(file)` writes a file again
  in full, as `compact()` does in JavaScript: what appends left behind is gone (the rows they deleted or replaced,
  the earlier versions, a piece of each index per append), and it gives `row_count`, `bytes_before` and
  `bytes_after`. It takes the file's `key` or `password`, `progress`, and an update's keywords for how the file is
  written. `jazmin.write`, `jazmin.Writer`, `jazmin.from_csv` and `jazmin.import_csv_file` take `progress=`: a
  function told `{"stage": "write", "done": 200000, "total": None}` after each chunk of rows and
  `{"stage": "indexes", ...}` after each index. An exception it raises stops the writing, as Ctrl+C then does, and no
  file is left. A file of 1,000,000 rows with five appends behind it is compacted in 637 to 639 ms with 23 MB of
  memory (the JavaScript library: 561 to 587 ms, 150 to 151 MB); following progress costs nothing that can be
  measured. Rust: `jazmin::compact`, `Updating::compact`, `Writer::on_progress`. Not yet in Python's `compact`:
  `regroup`, and the number of expired grants left out (TASKS H-71).
- **Python: `jazmin.grant_access` and `jazmin.revoke_access`**, as `grantAccess` and `revokeAccess` in JavaScript.
  `grant_access(file, owner_key, access_key, rows=..., columns=..., label=..., edit=...)` gives a key access to a
  shared file, or changes what it has, and keeps what it is not given: the key's rows, column groups, label, the
  time it expires, that it is an online key and its unlock token, its file groups and its limit. So a key granted
  again is never widened by accident (`update(file, grants=[...])` still puts a whole grant in the place of the old
  one). A key with no grant, or one whose time has passed, gets every row and column group unless told otherwise.
  `revoke_access(file, owner_key, access_key)` takes a key's access away. Both write the file again with secrets of
  its own, as an update does: on a shared file of 1,000,000 rows, 582 to 619 ms and 562 to 598 ms, with 23 MB of
  memory. Rust: `jazmin::grant_access`, `revoke_access`, `GrantChange`, `Updating::grant_for`.
- **Python: `jazmin.rotate_key` and `jazmin.rotate_owner_key`**, as `rotateKey` and `rotateOwnerKey` in JavaScript.
  `rotate_key(file, key=..., new_key=...)` (or `password=`, `new_password=`, `kdf_iterations=`) writes a file again
  under another key or a password: only the new one opens the result, and nothing of the file's earlier versions
  is left under the old one. `rotate_owner_key(file, key, new_key=None)` gives a shared file a new owner key, and
  with it a new access key for every grant, since an access key says whose it is: each grant keeps its rows,
  columns, file groups, label, the time it expires and its limit, an online grant gets a new unlock token, and a
  grant whose time has passed is left out. It gives the new owner key and, for each grant, the id of the key it
  had and its new key and token. Copies of the old version stay readable with the old keys. Rust:
  `jazmin::rotate_key`, `rotate_owner_key`, `RotatedOwner`, `RotatedAccessKey`. The core writes the whole file
  again where JavaScript encrypts each section again, and gives the new size but no count of sections.
- **Python: the owner's side of online keys and locks**, as in JavaScript and .NET. `jazmin.inspect(file)` gives what
  a file says with no key (`file_id`, `version`, `encrypted`, `password_protected`, `access_controlled`,
  `appended`). With the owner key: `list_unlock_tokens(file, owner_key)` (the token of every online key, with the
  key's id, label and the time its grant ends), `issue_unlock_token(file, owner_key, access_key, now=None)` (one
  token, by the key or its id; refused for an offline key, a key with no grant, and a grant whose time has passed),
  `access_key_of(file, owner_key, key_id)`, and for online locks on stored files `list_file_unlock_tokens` and
  `issue_file_unlock_token(file, owner_key, lock_id)`. `access_key_id(access_key)` gives a key's id. Rust: the same
  names in `jazmin`, with `FileInfo`, `UnlockTokenInfo` and `FileUnlockTokenInfo`.
- **The Rust core and Python: a masked column as one column, as viewers show it** (TASKS H-25). JavaScript
  (`maskedView`, and `masked: 'merge'` in exports) and .NET (`ExportView`) had it. A row's value is its unmasked
  value when it has one, else its value when the column's lock is open and it is revealed, else what it shows (its
  shown column, or `••••`); a column that may hold what values show is text. Python: `reader.find(...,
  masked="merge")` and `reader.rows(masked="merge")` give such rows, `reveal_masked` (True, False or a list of
  columns) says which unlocked columns give their values, and `reader.masked_view(select, reveal)` gives the
  view's columns. **`reader.to_csv` now writes masked columns this way** (it was not yet in a release), as
  JavaScript's `toCSV` does; `masked="raw"` writes the columns as stored. Rust: `Table::masked_view`,
  `MaskedView`, `RevealMasked`, and `write_csv` takes which columns to reveal. The conformance suite has a new
  level, `merged`, with 16 cases that all four pass (the C interface, which gives rows as Arrow, does not claim it). The spec (7.6.8) now gives the rule in full.
- **Python: `JazminUnlockRequiredError` says what to ask the key service for** (TASKS H-72): `error.file_id` and
  `error.key_id`, as `fileId` and `keyId` in JavaScript and `FileId` and `KeyId` in .NET, when `jazmin.open` is
  given an online key without its unlock token.

### Fixes
- **An update no longer loses what another program appends meanwhile** (Python 0.3.0 to 0.5.0, and the Rust core).
  `jazmin.update` did not take the file's lock (`<file>.lock`), as `jazmin.append` and the JavaScript and .NET
  libraries do. An append by another program during an update said it was done, and its rows were not in the new version;
  of two updates at the same time, one was lost. Now the second writer is refused with `OSError` ("Another writer is
  changing ..."). If you run several writers on one file, try again after that error.
- **Python: a new file is on storage before it is reported written** (TASKS H-67). `jazmin.write` and
  `Writer.finish()` closed a new file without flushing it, so after a power failure a file that was reported written
  could be short or empty. The JavaScript and .NET libraries have always flushed. Now Python does too, once, when
  the file is finished. It costs a few milliseconds a file: measured in Docker on one machine, the median for a file
  of 10 rows went from 0.08 ms to 6.7 ms (200 runs), for 10,000 rows from 2.6 ms to 9.9 ms (30 runs), and for 1,000,000
  rows from 334 ms to 343 ms (5 runs). Appends and updates flushed already. Spec 11 now says a writer of a new file
  should do this. The Rust core's `Writer` writes to any output and leaves the flush to its caller, as before.
- **A key's limit on what it may send back is kept when you allow less for a while** (TASKS H-60; also in JavaScript and
  .NET 1.8.9). When you changed a document's settings to allow no more than a key's limit does, the limit was left out of
  the file; when you then allowed more again, the key could send back all of it. Now the limit stays until you remove
  it (spec 7.9.1). **If you ever did this**, look at the owner's list of grants and grant those keys again with their
  limit: a lost limit doesn't come back, and the file can't show that it is gone.
- **An added row whose key names its partition, when a change file is applied** (TASKS H-68; also in JavaScript and
  .NET 1.8.9). When the partition column of a shared file is one of the columns that identify a row, a key granted one
  partition could add a row whose key names another: it was stored in the key's own partition, so the file could end
  with two rows of one key. A key granted every partition had such rows refused. Now the partition is taken from the
  key: the row is added when that partition is granted, and refused when it is not. No key could read or change rows
  outside its grant by this.
- **Applying a change file holds the file's lock from before it reads the file** (TASKS H-65; also in JavaScript and
  .NET 1.8.9). A row another program changed between the comparison and the writing was overwritten, where it should
  have been held as a conflict. While another writer is at work, `jazmin.apply_changes` is now refused at once
  ("Another writer is changing ..."). A dry run takes no lock, as before.
- **Removing a mask takes away what keys had by it only.** This is for files with the fault fixed in 0.5.0, where a
  mask gave keys another column, such as `note`: after the mask was taken away or replaced, keys could still read
  `note`. Now they can't, in any table. If you granted that group to a key yourself, grant it again.
- **A filter with a long `in` list is fast in the Rust core and the Python package** (found while measuring change
  files): a row's value was compared with every value of the list, so 10,000 ids looked for in 1,000,000 rows took
  11 seconds. A list of 16 values or more is now searched in order. Measured, 3 runs each: a count with 10,000 ids
  10.9 to 11.1 s before, 44 to 47 ms after; with 1,000 ids 111 to 118 ms, then 4 ms; 500 names 2.4 to 2.5 s, then 144
  to 149 ms. An append that deletes by 10,000 ids, or upserts 10,000 rows by id, went from 11 s to 116 to 135 ms and
  64 to 67 ms, and so did applying a change file of that size. The rows found are the same. The JavaScript and .NET
  libraries were not affected.
- **A grant whose expiry is not a date lets no change file be applied** (Python and the Rust core, TASKS H-55). An
  `expires` in the owner's list that was not text (a number, say) was taken as no expiry. No library writes such a
  value: this is for a file that other software wrote wrongly.

## 1.8.8 - 2026-12-20 (file format 1.0)
A security fix for masked columns; no change to the file format. It matters to you if you named a column group
`mask.<column>` or `mask.<column>.open` yourself in a file with masked columns: install it, and check that file as below.

- **Compatibility:** the same file format; every file a library wrote reads as before, and a file that has such a group
  already can still be updated and appended to. Writing a new file with one, or masking into one, now fails.

### Security
- **A mask could give keys a column they were not granted** (JavaScript and .NET, 1.7.0 to 1.8.7). Masking a column
  `card` uses two column groups, `mask.card` and `mask.card.open`. When the owner had given one of those names to a
  group of their own with another column in it, such as `note`, the mask took the group's name: every key with the
  default group could then read `note`, or every key that has `card` masked could. It needs a group with exactly such a
  name, and only the file's owner can cause it. Such a mask is now refused, in a new file and in an update, in any
  table, and nothing is written. **If you have such a group,** open the file with each key and look at the columns it
  sees (`reader.columns`), before and after opening the mask's lock; write it again with another group name if a key
  sees too much. Copies already given out stay readable. Files without masked columns, or whose groups have other names, are not affected. The spec (7.6.8) says it
  now. The 1.7 line has the fix in 1.7.11, and Python in 0.5.0.

### Changes
- **The READMEs and the package descriptions name every library:** JavaScript, .NET and Python read and write the same
  files.

## Python package 0.5.0 - 2026-12-20 (file format 1.0)

`pip install --upgrade jazmin`. **It writes pandas and Arrow tables as they are, and an update can now change almost
everything in a file**: its tables and their links, sort orders, indexes, nested fields, stored files, settings, saved
shapes, locks and masks. It also fixes text lookups in some files with compact indexes, and has a security fix for masked
columns. Section 27 of the [user guide](docs/USER-GUIDE.md#27-python-guide) shows each call. The file format is 1.0, as
before.

- **Compatibility:** every file an earlier version wrote reads as before, and calls written for 0.4.0 work unchanged, but
  for the masks refused below. An update keeps a file's compact indexes, where 0.4.0 wrote them plain. Ctrl+C stops an
  update; the file is then as it was.
- **Security: a mask could give keys a column they were not granted** (0.3.0 and 0.4.0, in new files). When you named a
  column group `mask.<column>` or `mask.<column>.open` yourself, with another column in it, every key that has
  `<column>` masked could read that column too: when the group was in another table, or the mask shows nothing. Such a
  mask is now refused and nothing is written. If you have such a group, open the file with each key and look at
  `reader.columns`, before and after opening the mask's lock; write it again with another group name if a key sees
  too much. JavaScript and .NET have the fix in
  1.8.8 and 1.7.11.
- **Fixed: Python could not look up text in some files with compact indexes.** In a file written by the JavaScript or
  .NET library with `compactIndexes`, a filter on an indexed text column could fail with "Unexpected end of data" when
  its values share a long start, such as account numbers. It never gave wrong rows. Python versions 0.1.0 to 0.4.0 have
  this fault; JavaScript and .NET do not. Until you can update, write such files with `compactIndexes: false`.
- **An update from Python or the Rust core masks columns, and changes and takes away masks** (TASKS H-48):
  `jazmin.update(..., masks={"card": {"lock": "pay", "show": {"last": 4}}, "salary": None})`, for each table, as the
  JavaScript library's `update` does. Every key that had a column gets it masked, or reads it again, and no other does.
  A table added by an update can have masked columns too. New test file
  `updates/rust-updated-mask-changes-access.jzm`, which JavaScript compares with its own update and .NET reads.
- **Python writes a pandas `DataFrame` or an Arrow table as it is** (#337, TASKS H-43): `jazmin.write("people.jzm",
  rows=frame)` makes the columns from the table's own, and `Writer.write_rows`, `jazmin.append` and `jazmin.update`
  take one in place of rows. Also pyarrow's `RecordBatch` and `RecordBatchReader`, and polars. Needs pyarrow
  (`pip install jazmin[arrow]`). Measured with 200,000 rows of seven columns: a DataFrame in 307 to 384 ms, where
  `frame.to_dict("records")` and its rows took 903 to 966 ms and 48 MB more memory.
- **An update from Python or the Rust core adds, changes and removes locks** (TASKS H-48): `jazmin.update(..., locks=[...],
  remove_locks=[...])`, as the JavaScript library's `update` does. A lock with a new password no longer opens with the
  old one; an online lock can go on with its unlock token. A lock that a masked column is under is not removed. New test
  file `updates/rust-updated-lock-changes-access.jzm`, which JavaScript compares with its own update and .NET reads.
- **An update from Python or the Rust core says how far it is, and can be stopped** (TASKS H-48):
  `jazmin.update(..., progress=report)`, with the stages the JavaScript library's `onProgress` has. An exception raised in
  the function stops the update and leaves the file as it was. Ctrl+C now does the same, with or without `progress`;
  until now it waited for the update to end. In the core: `Updating::on_progress`.
- **Python and the Rust core write compact indexes** (TASKS H-48): `compact_indexes=True` in `jazmin.write`,
  `jazmin.Writer` and `jazmin.update`, as the JavaScript library's `compactIndexes`. Until now an update turned a file's
  compact indexes into plain ones; now an update and an append keep them. Measured with 1,000,000 rows and three
  indexes: 4.3 MB instead of 17.8 MB, written in 1.2 s instead of 1.9 s. New test file `rust-paged-compact.jzm`, which
  JavaScript and .NET search.
- **An update from Python or the Rust core adds, removes and renames tables** (TASKS H-48): `jazmin.update(...,
  add_tables=[...], remove_tables=[...], rename_tables={...}, links=[...])`, as the JavaScript library's `update` does.
  The rows of a new table are read while it is written, so they need not all be in memory. Saved shapes, links, masked
  columns and the document's settings follow a new name, and a table they read is not removed. New test file
  `updates/rust-updated-tables-access.jzm`, which JavaScript compares with its own update and .NET reads.
- **An update from Python or the Rust core gives a table a new sort order** (TASKS H-48): `jazmin.update(...,
  sorted_by=[...])`, as the JavaScript library's `update` does. A table too large to sort in memory goes through
  encrypted temporary files, with the same small amount of memory whatever its size. An update that sets a sort column
  in more than 25,000 rows, refused until now, works too. New test file `updates/rust-updated-order.jzm`, which
  JavaScript compares with its own update and .NET reads.
- **An update from Python or the Rust core changes a table's indexes, and gives lists and objects new fields** (TASKS
  H-48): `jazmin.update(..., indexes={"name": ["sorted", "trigram"]}, columns=[...])`, for each table, as the JavaScript
  library's `update` does. New test file `updates/rust-updated-columns.jzm`, which JavaScript compares with its own
  update and .NET reads.
- **An update from Python or the Rust core changes a document's files, settings and saved shapes** (TASKS H-48):
  `jazmin.update(..., add_files=, remove_files=, package=, add_shapes=, remove_shapes=)`, as the JavaScript library's
  `update` does. New test file `updates/rust-updated-files-access.jzm`, which JavaScript compares with its own update
  and .NET reads.
- **The Rust core reads Arrow record batches** (`ArrowSchema`): the columns of a schema, and the rows of a batch.

## Python package 0.4.0 - 2026-12-19 (file format 1.0)

`pip install --upgrade jazmin`. **It updates files shared with access keys**, which 0.3.0 could only append
to, and grants and revokes keys. Updates and appends keep stored files, document settings, saved shapes, locks and
masked columns. An append also grants keys more, stores and removes files, and gives nested columns new fields.
Section 27 of the [user guide](docs/USER-GUIDE.md#27-python-guide) shows each call. The file format is 1.0, as before.

- **Compatibility:** what `jazmin.append` returns has one count more, `expired_grants_removed`.

- **`jazmin.update` updates files shared with access keys** (#337, TASKS H-48; the Rust core's `update` too): the
  owner changes rows and metadata, and with `grants=` and `revoke=` who may open the file. Keys not named keep what
  they had, an online key its unlock token and a limited key its limit on what it sends back; every new version has
  fresh secrets, so a revoked key opens nothing of it. JavaScript and .NET read the result, and the JavaScript library's own update of
  the same file gives every key the same rows. No change to the file format.
- **`jazmin.update` keeps stored files, the document's settings and saved shapes** (#337, TASKS H-48; the Rust core's
  `update` too), where it refused such files: each key sees of them what it saw, and limits on what keys send back
  stay. Stored files are copied a block at a time and checked against their SHA-256, without compressing them again.
- **`jazmin.update` keeps locks and masked columns** (#337, TASKS H-48; the Rust core's `update` too), where it refused
  such files: each key sees them as before, and the passwords and unlock tokens already given out open the new version.
  A row added or changed is masked, or not, by the mask's own rule. `jazmin.apply_changes` takes changes to such files
  too.
- **`jazmin.append` takes rows of new partitions, and files with locks, masked columns or expired grants** (#337, TASKS
  H-49; the Rust core's `append` too), where it refused them. The keys that are granted a new partition read it, and no
  other key does; grants that have expired are left out (`expired_grants_removed` in the result says how many); rows
  added are masked, or not, by the mask's own rule. JavaScript and .NET read the result, and the JavaScript library's
  own append to the same file gives every key the same rows. No change to the file format.
- **`jazmin.append` gives lists and objects new fields** (#337, TASKS H-49; the Rust core's `append` too) with
  `columns=`, as the JavaScript library's `append` does: they go at the end of the objects, and the rows written before
  have null in them.
- **`jazmin.append` adds, replaces and removes stored files** (#337, TASKS H-49; the Rust core's `append` too) with
  `add_files=` and `remove_files=`, as the JavaScript library's `append` does. The files that stay are not written
  again, and bytes the file has already are not stored twice; locks, actions, settings and saved shapes stay. In a
  shared file each key sees the files of its groups, also of a group the file did not have. No change to the file format.
- **`jazmin.append` grants keys access to a shared file** (#337, TASKS H-49; the Rust core's `append` too) with
  `grants=`, as the JavaScript library's `append` does: new keys, and more for keys that had a grant, without writing the
  file again. A grant that opens less than before is refused, as the key could still read the file with what it has:
  use `jazmin.update`. So is another unlock token for an online key, which keeps the one it has when none is given. No
  change to the file format.
- **`jazmin.apply_changes` takes changes in the middle of a sorted table** (TASKS H-50), by writing the document again;
  it refused them.

## 1.8.7 - 2026-12-19 (file format 1.0)
A security fix for unlock tokens; no change to the file format. If you replaced an online key's unlock token with
`append`, install it and run `compact` or `update` on those files once.

- **Compatibility:** the same file format; every file a library wrote reads as before. `append` no longer gives an online
  key another token: code that used it to replace one must use `update`.

### Security
- **An append keeps an online key's unlock token** (JavaScript and .NET, TASKS H-58). When `append` granted an online
  key again, the key got another token and the old one looked cancelled, but an append keeps the file's secrets: whoever
  had the key and the old token could still get at data added later, with modified software. The token now stays, and
  only `update` with a new grant replaces it. **If you cancelled a token with `append`, run `compact` or `update` on
  the file once.** No change to the file format; the spec (11.2) says it now.

## 1.8.6 - 2026-12-19 (file format 1.0)
A security fix for columns masked in some rows only (`mask: { rows }`); no change to the file format. If you use such
columns and update the files, install it and write those files again once (`update` or `compact`).

- **Compatibility:** the same file format; every file a library wrote reads as before. `keyColumns` naming a column
  masked in some rows only is now refused: it missed the rows that are not masked, and added a second row.

### Security
- **A changed row is masked when it comes to match the mask's `rows`** (JavaScript and .NET, TASKS H-57). In a column
  masked in some rows only, an `update` or a change file that set *another* column so that the row now matches (an
  "open" row set to "secret") left the value in `<column>_unmasked`, where every key granted the column reads it
  without the lock. So did a row given with its value in the unmasked column. Now each row written goes where `rows`
  says. Files changed this way by an earlier release keep such values until they are written again: any `update`, or
  `compact`, with this release masks them. Keys that had the earlier file could read them in it.

### Fixed
- **Setting a masked column to null leaves no old value** (JavaScript and .NET, TASKS H-57; the Rust core when it
  applies a change file). In a row that was not masked, the old value stayed in `<column>_unmasked`.
- **.NET: an update that gives a column a new mask, or removes it, sees the column's values in all its rows**, as the
  JavaScript library does: `Delete`, `Where` and `KeyColumns` missed those of the rows that were not masked.

## 1.8.5 - 2026-12-19 (file format 1.0)
Fixes for damaged files, empty passwords and export shapes, and a new minimum for Node.js 26; no change to the file
format. It also brings the format's conformance suite, which the JavaScript, .NET and Python libraries all pass.

- **Compatibility:** the same file format; every file a library wrote reads as before. In JavaScript an empty key or
  password (`''`) is now refused, where it was treated as none: leave the option out. Export shapes that group by a
  decimal column give one group for equal values. The times of a publisher result have milliseconds.

### Security
- **JavaScript: Node.js 26 needs 26.15.1 or later** (`engines`; it was 26.12.1). Node.js 26.0.0 to 26.15.0 have a
  critical flaw in `JSON.parse` (CVE-2026-143945): malformed, deeply nested JSON corrupts the process's memory. The
  library reads the JSON text in a file (`json` columns, metadata, settings) with it, so a file from someone else
  could reach it. npm warns on an older release; update Node.js, as the library cannot work round it. Node.js 22 and
  24 are not affected. See SECURITY.md, "Keep your runtime patched".

### Added
- **Conformance suite: the `write` level** (#337; TASKS H-37). Fifteen cases that prove a writer: each gives the
  columns, rows and options to write (every type, nested columns, small chunks, no rows, metadata, indexes, several
  tables, a declared order with text that ignores case and reads numbers), then the reads that check the file, or
  the error a writer must refuse it with. The JavaScript, .NET, Rust core and Python tests each write every case
  and read it back; with `JAZMIN_WRITTEN` set, they keep their files, and the JavaScript and .NET tests read every
  other writer's. CI has the core write them and the JavaScript and .NET libraries read them. A `describe` now
  also gives `sort`, the whole order, when a key compares text another way. See `spec/conformance/README.md`,
  "Writing".
- **A conformance suite for the file format** ([spec/conformance](spec/conformance/README.md), #337): 729 cases that any
  implementation can run to prove it reads JAZMIN files correctly. Each case names a fixture, how to open it, one thing
  to do and the result. First levels: `plain` (files with no key, damaged files included), `query` (every filter
  operator), `encrypted` (a key or a password, and what does not open a file) and the first part of `shared` (160
  cases: an access-controlled file with its owner key and with access keys that see some rows and columns, a key that
  expires, read at a given time, an online key with its unlock token, masked columns and their locks, and what does not open such a file) and the first part of `files` (225 cases: the package settings, what viewers may do with a file, the saved export shapes a key can use, an export shape run to JSON, the embedded files a key
  sees, a file whole and in parts, and the files each access key was granted). Both libraries run every case on every build. No code or file-format
  change.
- **Files whose chunk map is wrong, and conformance cases for them** (TASKS H-31; spec 7.6.5). The owner's chunk
  map of an access-controlled file says which partition holds each chunk, so that a lookup reads only those
  partitions. Seven new fixtures, `spec/fixtures/chunk-map/*.jzm`, hold the rows of `js-many-partitions-access.jzm`
  and a map that is wrong, one way each: chunks named in another partition, rows counted in another chunk, chunks
  with their true rows and a wrong first row, a chunk too few, a chunk too many, a partition the table does not have, and a partition the map's section does
  not list. They are signed and open as any file does (`js/scripts/make-chunk-map-fixtures.mjs` writes them
  through an internal option of the JavaScript writer; `npm test` checks that each committed file still holds
  its wrong map). 26 new cases at the level `shared` (698 in the suite, 151 at the level) read them with the
  owner key, by another indexed column, by row number and whole, and with access keys, and expect what the file
  with the right map gives. The JavaScript and .NET libraries, the Rust core and the Python package pass them
  unchanged: all read every partition's chunk directory when the map is wrong. The spec now also says that a
  partition the table does not have, or one the map's section does not list, counts as such a difference, and
  that a wrong map is never an error and never changes what a query returns. No reader or file-format change.
- **The conformance suite's level `signed`: publisher signatures** (#337; spec 6.9). 83 cases with a new operation,
  `verify-publisher`, which gives a reader everything it holds (the roots it trusts, the time, a revocation list, an
  online status answer, the file's key or password) and expects what it must conclude: the status and its reason, the
  publisher, the document's code, the times, the co-signers, the facts. Every file of `spec/fixtures/publisher` gives
  the answer of its `expected.json`, with no key and with each of its keys (35 cases); 11 cases give keys that do not
  read the facts, 18 a revocation list, an online status answer or neither, and 19 other roots than the test root, or
  none. The JavaScript and .NET libraries, the Rust core and the Python package pass all 83 and agree on each. No
  library or file-format change.
- **CI: what the Rust core writes is read by the JavaScript and .NET libraries in the same run** (#337; TASKS
  H-37). A new job has the core write its fixtures again (`rust-plain.jzm`, `rust-nested.jzm`,
  `rust-tables.jzm`), checks that they were written, and runs the JavaScript and .NET interop tests and
  conformance suite on the new files. Until now those libraries read the committed files only, so a mistake in
  the writer that the core's own reader does not notice (the statistics of nested columns) showed when a
  developer next wrote the fixtures. No change to any library.
- **Shared vectors for the check of an export shape** ([spec/conformance/shape-check.json](spec/conformance/shape-check.json),
  spec 10.4): 72 shapes, each accepted or refused at a named place. The JavaScript library, the browser reader, the
  .NET library and the Rust core run them on every build (`shape-check.test.js`, `ShapeCheckTests`, the core's
  unit test); they agree on every one, and their messages are the same word for word (a filter's wording apart, which is not compared).
- **Spec: clarifications for export shapes** (10.4): a `$limit` is a whole number however it is written (`5`, `5.0`,
  `0.5e1`), and `$filter` or `$xmlItem` given as `null` is as if not given. No file changes; .NET changed (see Fixed).
- **Spec: a clarification for the XML of an export shape** (10.4): two exports of the same shape and rows have the
  same elements, attributes and text; the whitespace between elements, the form of an empty element (`<a></a>` or
  `<a/>`) and the way a character is escaped are not significant. The JavaScript and .NET libraries differ in all
  three and always did. No file or library changes.
- **Spec: a clarification for groups in export shapes** (10.4): in a `$groupBy` key a float that is not a number
  (NaN) is a key of its own, as null is, and −0 and 0 are the same key. It is what the JavaScript and .NET
  libraries and the Rust core do. No file or library changes.
- **Spec: a clarification for saved export shapes** (6.8): a shape whose `table` the file does not have, or that
  links to a table it does not have, is not listed, as a shape that uses a column the key cannot see. It is what
  the JavaScript and .NET libraries do. No file or library changes.
- **Spec: package settings that are not a JSON object are damage** (6.8), found by writing the Rust reader from the
  document. The spec said the settings are "a JSON object as text" but not what a reader does with other valid
  JSON (an array, a number, `null`). Now: asking for the settings is a format error and the whole-file check
  fails, as for settings that repeat a name (#339); the file's rows still read. See "Fixed" for the libraries.
- **Spec: clarifications for time-limited access** (7.7), found the same way: the record of a key's last use (its
  name, its MAC, a record that cannot be read, when it is written, where it is kept), with a test vector; and what
  a reader does with an unlock token that is not one, is another file's, or comes with a key that needs none. No
  file or library changes.
- **Spec: clarifications for access-controlled files** (7.6.6, 7.7), found by writing the Rust reader from the
  document: the form of a key's expiry date, the default column group, online slots, one row by its id, and the
  whole-file check. No file or library changes.

### Fixed
- **All libraries: a table whose columns repeat a name is refused as damaged** (spec 6.2; TASKS H-5). Found by the
  long fuzz run: a damaged catalog with two columns of one name was read by the JavaScript, browser, .NET and core
  readers, each giving one column's values as the other's, and a JavaScript shape stopped with a `TypeError`. Each
  reader now gives a format error ("Catalog: two columns are named '...'"). Writers already refuse such a table, so
  no file a library wrote is affected. Spec 6.2 now says readers refuse it; two damaged fixtures show it.
- **JavaScript: an empty key or password given for a file with no key is refused when the file is opened.**
  `open` and `openAsync` given `password: ''` (or `key: ''`) read a file with no key, where a password that is
  not empty was refused (spec 7.5): the caller believes the file is protected. It is now `JazminKeyError` ("A key
  was supplied but the file is not encrypted"), as .NET, the Rust core and the Python package already did.
  `undefined` and `null` still mean that nothing was given. Compatibility: a call that passes an empty string
  for a file with no key now fails; leave the option out.
- **JavaScript: an empty password is refused when a file is written.** `write` and `JazminWriter` given
  `password: ''` wrote a file with no key and gave no error, so a caller who passed an empty password believed
  the file was protected. It is now `JazminValidationError` ("password must be a non-empty string"), as the browser
  writer already said; .NET, the Rust core and the Python package refused it already. A password that is not
  text (`0`, `false`) is refused the same way; `undefined` and `null` still mean no password. Compatibility: a
  call that passed an empty password and relied on getting a file with no key now fails; leave the option out.
- **JavaScript: the times of a publisher result keep their milliseconds** (spec 6.9.5, 6.9.6; H-32).
  `verifyPublisher` (the library, the browser reader and `jazmin verify`) gave `signedAt`, `timestamp`,
  `checkedAt` and `statusAnswer.from` cut to the whole second: a status answer timed `2026-10-17T11:59:00.250Z`
  gave `checkedAt` `2026-10-17T11:59:00Z`, where .NET gives the milliseconds. All four can have a fraction:
  `signed_at` is in milliseconds, and a timestamp's time and a statement's `time` and `from` may carry one. Every
  one of these times is now written with its milliseconds, three digits, **a whole second too**
  (`2026-10-17T11:59:00.250Z`, `2026-10-17T11:59:00.000Z`): text of one length, which sorts by time, and the form
  the libraries write a time in elsewhere. **This changes the text of every such time** (it was
  `2026-10-17T11:59:00Z`): a caller that compares one with stored text must compare instants or store the new
  form, and `jazmin verify` prints the longer text. These times are only given for a certified, withdrawn or
  superseded result, which needs a trusted root, and no release has one built in yet.
  Nothing about what is verified changes, and .NET does not change. Two new vectors in `spec/fixtures/publisher`
  have such times (`signed-milliseconds.jzm`, `superseded-milliseconds.jzm`, and an online status answer), with
  5 more conformance cases in the level `signed` (83; the suite has 672), which the JavaScript library failed
  before the fix. The vectors' generator has a new `--add`, which writes a new vector and changes no signed
  file that exists. The spec now says that a reader keeps the milliseconds (6.9.5). No file-format change.
- **The owner key and a lock that only masked columns use** (spec 7.6.8; H-23). `reader.locks` listed such a lock
  to the owner as open, yet `reader.unlock` of it with the owner key was refused: "No lock ... is visible with
  this key". It now does nothing, as for a lock of embedded files: every lock is open to the owner key. The
  JavaScript and .NET libraries and the Rust core (and so the Python package). A lock the file does not have is
  still refused, and so is one given less than its kind needs. Two more conformance cases. No file-format change.
- **.NET: an export shape's XML with a character XML 1.0 cannot hold is a `JazminValidationException`** (spec
  10.3, 10.4), as in the JavaScript library, with the same message. A value or a member's name with such a
  character (a control character other than tab, line feed and carriage return; U+FFFE; U+FFFF) gave the XML
  writer's own `ArgumentException`. Found by the conformance suite's new XML cases. Nothing that was written
  before changes.
- **An export shape's groups hold equal decimals together, however each was written** (spec 10.4; JavaScript
  library, browser reader and .NET). `$groupBy` on a decimal column made a group for each way a value was written:
  `1`, `1.0` and `1.00` were three groups, each with a part of the count and the totals. They are one group now, as
  the spec says ("key parts are equal as in filters: decimals by value"), as the Rust core and the Python package
  already did, and as filters, sorts, `$min`, `$max` and the keys of a link always compared them. The group's own
  columns show the value as its first row wrote it. **What changes for you:** only the output of a shape that
  groups by a decimal column holding one value at more than one scale: fewer groups, with their counts and totals
  combined. A file whose decimal column is written at one scale gives the output it gave. No file changes.
  Measured on a file of 2,000,000 rows, each shape five times before and after, in turn: 200,000 groups by a
  decimal column take 324 to 357 ms in JavaScript (293 to 317 ms before) and 438 to 490 ms in .NET (415 to 430 ms
  before), with the memory they took (JavaScript 255 to 315 MB, before 250 to 314 MB; .NET 159 to 164 MB, before
  154 to 159 MB); groups by a string column, and the output of every shape measured, are unchanged. New test
  files `js-decimals.jzm` and `dotnet-decimals.jzm` (from `spec/fixtures/decimals.json`: equal decimals written in
  several ways) and 20 conformance cases for them: rows as written, filters by value, groups, totals and sorts.
- **.NET: an export shape's `$limit` written as `5.0` or `1e2`, and a null `$xmlItem`, are accepted** (spec 10.4),
  as the JavaScript library, the browser reader and the Rust core accept them. .NET refused them ("must be a
  non-negative integer", "must be a valid XML element name"), so a shape written by hand, or saved in a file by the
  JavaScript library, could run in one library and be refused, or left out of the list of saved shapes, in the
  other. A limit too large for .NET to count is no limit. Found by the shared vectors below. `ShapeTests`.
- **JavaScript, .NET and the browser reader: package settings that are not a JSON object are damage** (#337; spec
  6.8). For a file whose settings are valid JSON of another kind (an array, a number, `null`), `reader.package`
  gave the value as it was in JavaScript and no settings in .NET, and the whole-file check passed in both. Now
  both fail with a format error ("Package settings are not a JSON object"), in `package` / `Package` and in
  `verify()` / `Verify()`, and the browser reader, which reads the settings when it opens a file, refuses the
  file. The file's rows still read in JavaScript and .NET. No writer writes such settings, so no conforming file
  is affected. New fixture `spec/fixtures/damaged/package-not-an-object.jzm`. No file-format change.
- **.NET: `Verify()` passed a file whose package settings cannot be read (#339).** A file whose package settings repeat
  a name in one object read its rows and passed `Verify()`, and failed only when the settings were asked for. The
  whole-file check now reads the settings and fails with a `JazminFormatException`, as `verify()` in JavaScript
  already did. Found by the conformance suite. No file-format change.

### Changed
- **Where to find JAZMIN:** the READMEs (the repository's, npm's and both NuGet packages') link to the website, the
  browser playground, the demos and JAZMIN Scout; the packages' home page is https://jazmin.smithsoft.co.za/
  (the repository link stays), and they carry more search keywords. No code or file-format change.

## Python package 0.3.0 - 2026-12-19 (file format 1.0)

`pip install --upgrade jazmin`. **The package writes files now**, as well as reading them: a file of one table or
several, with no key, encrypted with a key or a password, or shared with access keys, with indexes, sort orders,
links, embedded files, document settings and saved export shapes, as the JavaScript and .NET libraries write them
(CI reads what the core writes with both, in the same run). It changes files in place (`jazmin.update`,
`jazmin.append`, change files), reads what 0.2.0 had no calls for (online keys, locked files, masked columns, package
settings, export shapes to JSON and XML, Arrow), and checks publisher signatures (`jazmin.verify_publisher`). All of
it is in the Rust core ([rust/jazmin](rust/jazmin/README.md)) that the package is built on. Through its Python API
the package passes every level of the conformance suite: `plain`, `query`, `encrypted`, `shared`, `files`,
`signed` and `write`. Section 27 of the [user guide](docs/USER-GUIDE.md#27-python-guide) shows each call. The
file format is 1.0, as before.

### Added
- **Rust core and Python: `regroup`** (#337; TASKS H-46). In a file shared with access keys whose rows come with
  their partitions mixed, `WriteOptions::regroup` (Python `regroup=True`) stores each partition's rows together, in
  the order the JavaScript and .NET libraries' `regroup` keeps: rows held back by partition, at most 65,536 rows or
  about 16 MB. 200,000 rows in 100 partitions given mixed: 0.27 s, 30 MB and a file of 1.0 MB, against 5.4 s, 120 MB
  and 25 MB without it. New fixture `rust-regrouped-access.jzm`, which the JavaScript and .NET tests and the
  conformance suite read.
- **Rust core and Python: publisher signatures are verified** (#337; spec 6.9). `verify_publisher` (Rust:
  `jazmin::verify_publisher`, `verify_publisher_source`; Python: `jazmin.verify_publisher`, from a path or bytes)
  checks a file's publisher signature as the JavaScript and .NET libraries' `verifyPublisher` do, and gives the same
  results: the core and the Python package now pass the conformance suite's level `signed` (83 cases). Certificates
  are read by a strict DER reader of the core's own (spec 6.9.4); signatures are checked by aws-lc-rs. Like the other
  libraries it trusts only the built-in roots, and there are none yet, so a signed file is `signed`, never
  `certified`, until SmithSoft's certification service launches.
- **Rust core and Python: writing limits per key** (#337; spec 7.9.1). A grant's `edit` (`Grant::edit` with
  `EditLimit`; Python `{"edit": {"columns": [...], "add": False, "delete": False}}`) narrows what its key may send
  back. A limit that would widen the document's settings is refused. When a limit narrows something, the file keeps
  the settings as `editByKey`, every grant's limit in the owner directory and its key slot, and the writer feature
  `edit-limits`, as the JavaScript and .NET libraries write them. New fixture `edit-limits/rust-edit-limits.jzm`,
  which the JavaScript and .NET tests read and apply the JavaScript library's change file to, and the conformance
  suite's `package` cases read.
- **Rust core and Python: applying change files to a file shared with access keys** (#337; spec 7.8, 7.9,
  7.9.1). With the owner key, `apply_changes` finds the sender among the grants by the submission key that opens
  the change file (`key_id` names it when known), checks the grant's expiry against when the change file was
  written and when it arrived (`received_at`), and refuses each change outside the grant's partitions, column
  groups and limit, as the JavaScript and .NET libraries do; the rest is appended as the owner. Spec 7.9 now says
  these checks in detail: a null partition value is the partition named by the empty text, which the JavaScript
  and .NET libraries don't follow yet (TASKS H-51).
- **Rust core and Python: text orders** (#337; spec 6.7). `WriteOptions::sort` takes a table's order when it
  compares text ignoring case and accents (`SortKey::new("name").nocase()`), with the numbers inside it by value
  (`.natural()`), or both; Python takes such keys in `sorted_by` (`{"column": "name", "nocase": True}`), as the
  JavaScript library does. Rows out of the order are refused; `Table::sort` (Python `Reader.sort`) reads it back;
  appends and updates keep it, where the core refused such tables before. Folding is by Unicode 18.0, from tables
  made by `rust/jazmin/scripts/unicode-tables.mjs`. New fixture `text-orders/rust-text-orders.jzm`, which the JavaScript and
  .NET tests read and append to. Spec 6.7 now says each implementation folds by the Unicode version it has.
- **Rust core and Python: appending to a file shared with access keys** (#337; spec 11.2, 7.6). The file's owner
  appends with the owner key (`jazmin::append`, `jazmin.append(..., key=owner)`): the new rows are sealed with
  the file's own secrets in their partitions, each access key sees what its grant opens of them, the key slots
  and owner directory (grants and their limits) stay as they are, a new owner catalog holds the indexes and the
  chunk map, and the owner signs the new version. An access key is refused. Rows of a partition the table does
  not have yet, and files with a grant that has expired, are refused: both take new key slots (TASKS H-49). New
  fixture `rust-appended-access.jzm`, which the JavaScript and .NET tests read.
- **Rust core and Python: links between tables** (#337; spec 6.6). `WriteOptions::links` (Python `links=`) declares
  them, checked against the tables when written and kept in the metadata as `jazmin.links`; `Reader::links` reads
  them, and `Reader::check_links` checks each against the rows a reader sees (missing, empty, repeated targets), as
  the JavaScript and .NET libraries do. New fixture `spec/fixtures/links/links.json` with each library's file of it
  (`js-links.jzm` from `js/scripts/make-links-fixture.mjs`, `dotnet-links.jzm`, `rust-links.jzm`), checked by all
  four test suites.
- **Rust core and Python: change files sent with an access key** (#337; spec 7.8, 7.9.1). In a file shared with
  access keys, `write_changes` on the file opened with an access key seals the change file with that key's
  submission key, names the key as its sender, and refuses what the key's limit doesn't allow (columns, adding,
  deleting); a key whose limit was lost sends nothing, and the owner is told to change the file directly. New
  fixture `edit-limits/rust-edit-limits-sent.jzm`, which the JavaScript and .NET tests apply. Applying change files
  to a shared file is not in the core yet (TASKS H-50).
- **Python package: change files** (#337; spec 7.9). `jazmin.write_changes(reader, {"update": [...], "add": [...],
  "delete": [...]})` makes a change file (bytes) for a document whose package has `edit`, and
  `jazmin.apply_changes(path, change, overwrite=, dry_run=)` applies one, giving `file_changed`, the counts, the
  conflicts held and the changes refused, as the JavaScript library's `writeChanges` and `applyChanges` do. The
  tests apply the JavaScript, .NET and Rust change files. Not yet: files shared with access keys (TASKS H-50).
  Quickstart step 19.
- **Rust core: change files** (#337; spec 7.9). `write_changes` makes a change file for a document whose package has
  `edit` (rows updated, added and deleted, each with the values the sender saw), sealed with the file's key or
  password; `apply_changes` applies one, checking every change again against the document's settings as they are
  now: changes to rows that changed since the sender's copy, added keys that exist and rows that are gone are held
  as conflicts (`overwrite` applies them), changes the document does not allow are refused, and `dry_run` writes
  nothing. The changed rows are appended. New fixture `rust-edit-changes.jzm`, the core's change file for
  `rust-edit-key.jzm`: the JavaScript and .NET tests apply it, and the core applies theirs to both documents. Not
  yet (refused): files shared with access keys, and, in a sorted table, changes to rows that do not sort at its end
  in a file with document settings (TASKS H-50). No file-format change.
- **Rust core and Python: what a document may change, and how masked values show** (#337; spec 7.9, 7.6.8). The
  core writes the package's `edit` (`Package::edit`, `EditSettings`: the table, its key columns, the columns a
  change may set, whether rows may be added or deleted) and `masks` (`Package::masks`, `MaskSettings`, `Reveal`:
  how viewers show a masked column's revealed values), checked as the JavaScript writer checks them: key columns
  that identify a row, columns that exist, and added rows that can set every column that can't be empty. The
  Python package takes them in `package=`, as `Reader.package` gives them. New fixture `rust-edit-key.jzm`, with
  the settings of `js-edit-key.jzm`: the JavaScript and .NET tests apply their change files to it. Change files
  themselves are not written or applied by the core yet (TASKS H-47). No file-format change.
- **Python: `jazmin.append`** (#337; spec 11.2). Adds to a table of a file without writing the file again, as the
  JavaScript library's `append` does: `insert`, `upsert` with `key_columns`, `delete` (a filter), `table` and
  `metadata`. Gives the counts (`row_count`, `inserted`, `updated`, `deleted`, `append_count`,
  `deleted_row_count`). Rows are dicts or tuples, as `write` takes them. A file with a key or a password needs
  it; the new rows are encrypted with the file's own keys. The test appends to 400 rows of the dataset as
  `js-appended.jzm` was made, and compares the rows and filters with the JavaScript, .NET and Rust core files. The
  Rust core's new `Appending` takes the lock and opens the file once, then appends (a password's key is derived
  once). Refuses the files the core refuses (TASKS H-49). 200,000 rows: 73 to 78 ms and 20.2 MB. No file-format
  change.
- **Rust core: appends** (#337; spec 11.2). `jazmin::append(path, &Append)` adds rows to a table of a file after
  its last trailer, deletes the rows a filter matches, and upserts rows by key columns (the old rows deleted, the
  new ones added), as the JavaScript library's `append` does; the file before it is not changed but for the
  preamble's APPENDED flag, so a reader that opened it earlier keeps its version. The new sections are encrypted
  with the file's own keys (a key or a password). In a sorted table the rows are put in its order and must sort
  at or after its last row, deleted or not. One writer at a time: `<path>.lock` is held while it works. The
  sections are flushed to disk before the trailer and after it; an append that did not finish is cut off by the
  next, and one that fails leaves the file as it was. Gives the counts (`row_count`, `inserted`, `updated`,
  `deleted`, `append_count`, `deleted_row_count`). New fixture `rust-appended.jzm`, made as
  `js-appended.jzm` is; the JavaScript and .NET tests read it, and the JavaScript test appends to it again; the
  core appends to `js-appended.jzm` and `dotnet-appended.jzm`. Not yet (refused): files shared with access keys,
  tables with other text orders, files with a writer feature the core does not keep, new columns or fields, and
  stored files added or removed (TASKS H-49). 200,000 rows, 1,000 inserted, 1,000 upserted and 33,167 deleted:
  59 to 67 ms and 8.5 MB at most (the JavaScript library: 208 to 281 ms, 162 MB). No file-format change.
- **Python: `jazmin.update`** (#337; spec 11.1). Changes a file's rows and metadata and writes it again in its
  place, as the JavaScript library's `update` does: `insert`, `upsert` with `key_columns`, `delete` (a filter),
  `set` with `where`, and `metadata`, for the first table, and `tables` for others by name. Gives the counts
  (`row_count`, `inserted`, `updated`, `deleted`). Rows are dicts or tuples, as `write` takes them. A file
  with a key or a password is written again with it. The test makes `rust-update-tables.jzm` from
  `js-tables.jzm` and `update-changes.json` and compares every table. The Rust core's new `Updating` opens the
  file once, then applies the changes (a password's key is derived once). Refuses the files the core refuses
  (TASKS H-48). 200,000 rows: 413 to 424 ms and 21.9 MB. No file-format change.
- **Rust core: updates** (#337; spec 11.1). `jazmin::update(path, &Update)` changes a file's rows and metadata and
  writes it again in its place: for each table, rows inserted, upserted by key columns (an upserted row takes the
  place of the row with its key; later rows with that key go), deleted by a filter, and columns set in the rows a
  filter matches. In a sorted table, rows given and rows whose sort columns change are merged in at their place.
  Indexes, the sort order, column descriptions and metadata carry over; a file with a key or a password is
  written again with it (a password with the file's rounds). The new version is written beside the file and takes
  its place only when complete: if anything fails, the file is as it was. Gives each table's rows afterwards and
  the rows inserted, updated and deleted, as the JavaScript library counts them. New fixture
  `rust-update-tables.jzm`: `js-tables.jzm` with the changes of `spec/fixtures/update-changes.json`, which the
  JavaScript tests make themselves and compare, table by table. Not yet (refused, not rewritten without them):
  files shared with access keys, files with stored files, document settings or saved shapes, tables with other text
  orders, changes to tables, indexes or the sort order, and moving more than 25,000 rows whose sort columns change
  (TASKS H-48). No file-format change.
- **A Rust core, for more languages** ([rust/jazmin](rust/jazmin/README.md), #337): a third implementation of the
  format, which the Python package and later languages will be built on. It reads
  files with no key and files encrypted with a key or a password, and passes the conformance suite's levels `plain`
  (68 cases, damaged files included), `query` (148 cases: the whole filter language; a chunk whose statistics rule it out is not read, sorted indexes find the rows of a value, and trigram indexes find text inside a value) and
  `encrypted` (23 cases). It also reads files shared with access keys and embedded files (the first parts of the
  levels `shared` and `files`; described under "Python package 0.2.0" below). Its cryptography is aws-lc-rs, not its own. Not published. The JavaScript and .NET libraries are unchanged and stay the reference.
- **Rust core and Python package: online keys open a file with their unlock token** (#337; spec 7.7). An online
  access key was always refused. It now opens the file with the unlock token the owner's key service gives for that
  file: `OpenOptions::unlock_token` in the core, `jazmin.open(path, key=access_key, unlock_token=token)` in Python.
  Without a token it is refused as before (`JazminUnlockRequiredError`); a token that is mistyped, or is another
  file's, is a key error. Also new: `now`, the time a key that expires is checked against instead of the system
  clock (`OpenOptions::now`; in Python `now=`, a `datetime` with a time zone). The conformance suite gains 22
  cases for both, with the unlock tokens of the JavaScript-written fixtures in `spec/conformance/unlock-tokens.json`; the JavaScript and .NET
  libraries pass them unchanged. Not yet in the core: masked columns. No
  file-format change.
- **Python package: a file is written** (#337). `jazmin.Writer` and `jazmin.write` write a file with no key, of one
  table of scalar columns, through the core's writer: rows are dicts by the columns' names or tuples in their
  order, a column is a dict as `Reader.columns` gives it (so a table that was read can be written again), and
  one chunk of rows is in memory. A value must be of its column's Python type (`int`, `float`, `bool`, `str`,
  `bytes`, `Decimal`, a `datetime` with a time zone, and for `json` what `json.dumps` takes); nothing is converted
  that could lose something, and a row that is refused names its column and is not written. In a `with` block the
  file is finished at the end and removed if the block fails. 200,000 rows of 9 columns, five runs: 671 to 1,135
  ms from dicts (four runs 671 to 693 ms) and 611 to 650 ms from tuples, 14.5 to 14.8 MB; making the rows alone,
  199 to 204 ms and 11.4 to 11.5 MB. Not written yet: keys and passwords, lists and objects, indexes, rows
  straight from pandas or Arrow. No file-format change, no new dependency.
- **Python package: several tables are written** (#337; spec 6.2). `jazmin.Writer` takes `tables` in place of
  `columns` (each a dict with the table's `name` and `columns`, and when wanted its own `indexes` and
  `sorted_by`), with `start_table(name)` and the property `table`; `jazmin.write` takes `rows` as a dict of
  each table's rows by its name, where a table left out is written with no rows. Tables are written in any
  order, each once, and the file lists them as they were given. What is wrong in a table is
  `JazminValidationError` before a file is made and says which table; `jazmin.write` leaves no file when a row
  is refused or `rows` names a table that was not given. A file of one table is written as before. No file-format change.
- **Python package: locks and masked columns** (#337; spec 6.8.1, 7.6.8). In a file shared with access keys,
  `locks=` of `Writer` and `write` takes the file's locks (each a dict with `id`, `password`, `unlock_token`,
  `iterations`, `key_service`); `add_file(..., lock=)`, and `lock` in `files=`, put a stored file behind one;
  `jazmin.generate_file_unlock_token()` makes an online lock's token (`jzf1-...`); `package` takes `keyService`.
  A column's `"mask"` (`lock`, `show`, `rows`) masks it, as the Rust core does: with `tables`, in each table.
  Measured, 200,000 rows of 9 columns: no change without masks (472 to 491 ms against 476 to 486 ms before),
  612 to 625 ms with two masked columns. No file-format change.
- **Rust core: masked columns** (#337; spec 7.6.8). In a file shared with access keys, a column may be masked
  under a lock: a key granted it is told it is there and reads it once it opens the lock (a password, an
  unlock token, or both). `Access::masks` and `WriteTable::masks` take `Mask`s: the column, its lock, what a
  masked value shows (`MaskShow`: the last characters, the first and last, the value's form, or a column the
  owner fills), and optionally the rows that are masked, a filter (the others' values go to
  `<column>_unmasked`). Grants name the masked column's group, `mask.<column>`. A file with masked columns
  names the writer feature `masked-columns`. New fixture `rust-masks-access.jzm` (the masked columns of
  `js-masks-access.jzm`, with its tokens), which the JavaScript, .NET and Rust readers and the suite's masks
  cases read. No file-format change.
- **Rust core: locked stored files** (#337; spec 6.8.1, 6.8.2). In a file shared with access keys, a stored file
  may need a password, an unlock token from the owner's key service, or both, before a key that sees it reads
  it: `WriteOptions::locks` (`FileLock`), `StoreFile::lock`, and `generate_file_unlock_token` for the token
  (`jzf1-...`) of an online lock. The owner directory keeps every lock's key (and an online lock's secret), so
  the owner opens every lock; a file with locks names the writer feature `file-locks`. `Package::key_service`
  is the owner's key service for the file's online locks. New fixture `rust-locks-access.jzm` (the locked
  files of `js-locks-access.jzm`, with its tokens), which the JavaScript and .NET libraries and the suite's
  lock cases read. No file-format change.
- **Python package: embedded files, settings and saved shapes in a shared file** (#337; spec 6.8, 7.6).
  `files`, `package` and `shapes` now work with `access`, and a grant takes `"files"`: `"*"` or a list of
  file groups whose stored files and saved shapes its key sees, besides the group `"*"` and those named as its
  partitions. A grant's `files` that is not `"*"` or a list of names is a `TypeError`. No file-format change.
- **Rust core: embedded files, document settings and saved shapes in a shared file** (#337; spec 6.8, 7.6).
  A file shared with access keys now takes `Writer::add_file`, `package` and `shapes`, which were refused. Each
  file group has its own directory, encrypted with a secret that only keys seeing the group are given in their
  key slot; a key sees the group `*`, the groups named as the partitions it was granted, and the groups of its
  grant's new `files` (`Grant::files`: named, or all). Blocks carry their SHA-256, as readers check in shared
  files. A saved shape that a key sees and cannot run (a column it was not granted) is refused, naming the
  shape, the key's id and label, and the mistake. New fixtures `rust-files-access.jzm` and
  `rust-shapes-access.jzm`, which the JavaScript and .NET libraries read, and 42 conformance cases with them
  (2 of them new: 712 in all). Each directory now lists its files in the order of their paths, as the other writers do. No
  file-format change.
- **Python package: saved export shapes are written** (#337; spec 6.8, 10.4). `shapes` of `Writer` and `write`
  takes a list of dicts as `Reader.shapes` gives them back (`name`, `shape`, and when wanted `description`,
  `default`, `table`, `groups`), so the shapes of one file can be given to another. Each is checked against
  the tables before anything is written; a value of the wrong type is a `TypeError`, and what cannot be kept a
  `JazminValidationError`. No file-format change.
- **Rust core: saved export shapes are written** (#337; spec 6.8, 10.4). `WriteOptions.shapes` takes
  `SaveShape`s: a name, the shape, and when wanted a description, `default`, the table it reads and the file
  groups that see it. The rules are those of the JavaScript and .NET writers: a name of 1 to 200 characters
  given once, a description of at most 2000, a table of the file, at most one default for each group, at most
  1000 shapes; and each shape is checked against the columns of its table and of the tables it links to when
  the writer is made, so a shape that would not run is refused before anything is written. They are stored in
  the files' directory in the order of their names. `spec/fixtures/rust-shapes-key.jzm` holds the two tables of
  `js-tables.jzm` and the five shapes of `saved-shapes.json`: the JavaScript and .NET tests read it, the suite's
  cases on saved shapes in a file with a key include it in all four implementations (710 cases, as before), and
  CI writes it again in each run. Measured, 200,000 rows, five runs: 266 to 275 ms and 6.7 to 6.9 MB with
  no shapes, 270 to 277 ms and 6.5 to 6.9 MB as a document with a saved shape. Not written yet: shapes in a shared file. No file-format change.
- **Python package: the settings of a document are written** (#337; spec 6.8). `package` of `Writer` and
  `write` takes `allowedOrigins`, `allowWasm`, `online`, `pdf`, `pages` and `files` besides `entry` and `title`,
  under the names `Reader.package` gives them back with, so what is read from one file can be written to
  another; the `"pdf"` action of a stored file may be page settings for its PDFs. A value of the wrong type is
  a `TypeError`, a setting that is not known or not written yet (`edit`, `keyService`, `masks`) a
  `JazminValidationError`, and nothing is left of a file that is refused. No file-format change.
- **Rust core: the settings of a document are written** (#337; spec 6.8). `Package` has, besides `entry` and
  `title`: `allowed_origins`, `allow_wasm`, `online` (`Online::Required` or `Optional`), `pdf` (`PdfSettings`:
  format, landscape, margin, scale, print_background, prefer_css_page_size), `pages` (`Page`: path, title,
  online, table, pdf, actions) and `files`, the document's own files. `StoreFile.pdf` gives a file page
  settings for its PDFs, stored as its `pdf` action. The rules are those of the JavaScript and .NET writers:
  an origin is https with nothing after the host and port, `online` needs an origin, a page is a stored file
  listed once with a title, its table is one of the file's, the entry is one of the pages (the first when not
  given), and an own file or folder is stored. An origin is checked without a URL library, more narrowly than a
  browser would: a host name in lower case or an IPv4 address (TASKS H-47 (8)). `spec/fixtures/rust-document-key.jzm`
  holds the files, actions and page settings of `js-document-key.jzm`: the JavaScript and .NET tests read it, the
  suite's cases on a document include it in all four implementations (710 cases, as before), and CI writes it
  again in each run. Measured, 200,000 rows, five runs: 264 to 273 ms and 6.7 to 6.9 MB
  with no files, 269 to 279 ms and 6.7 to 6.9 MB as a document (269 to 274 ms and 271 to 276 ms before). Not written yet: `edit`, `keyService`, `masks`, saved shapes, locks, embedded
  files in shared files. No file-format change.
- **Python package: embedded files are written** (#337; spec 6.8). `Writer.add_file(path, content)` stores
  bytes, a bytearray or text (as UTF-8), and `Writer.add_file(path, file="on-disk.bin")` a file from disk, read
  a block at a time; `type`, `groups` and `actions` as the other libraries have them. `jazmin.write` takes
  `files`, a list of dicts, and both take `package` with `entry` and `title`. In files with no key, with a key
  and with a password; a shared file refuses them (TASKS H-47). Measured, a file of 300 MB of random bytes,
  five runs: from disk in 4.7 to 6.1 s with 12.6 to 13.3 MB of memory, with a key 4.5 to 5.8 s and 13.2 to
  13.4 MB, from `bytes` in 5.0 to 6.2 s with the 300 MB the caller holds; 200,000 rows with no files in 596 to
  616 ms and 15.7 to 15.9 MB (one first run of 2.4 s), as before. No file-format change.
- **Rust core: embedded files are written** (#337; spec 6.8), in files with no key, with a key and with a
  password. `Writer::add_file` stores bytes under a path, and `Writer::add_file_from` reads a source (a file on
  disk) twice, for its SHA-256 and then for its blocks, with one block of 256 KiB in memory. `StoreFile` gives
  the path, the media type (else from the extension), the groups and the actions; `WriteOptions.package`
  (`Package`) the page that opens first and a title. The same bytes are stored once; with a key each content
  has a random key of its own, and the files' directory is encrypted with the keyring's secret for files.
  `spec/fixtures/rust-files-key.jzm` holds the files and settings of `js-files-key.jzm`: the JavaScript, browser
  and .NET tests read it, and the suite's cases on embedded files in a file with a key include it in all four
  implementations (710 cases, as before). CI writes it again in each run. Measured: a file of
  300 MB of random bytes stored from disk in 4.5 to 4.7 s with 5.7 to 6.0 MB of memory at the most, with a key
  and without; 200,000 rows with no files in 269 to 274 ms and 6.6 to 6.8 MB. Not written yet (TASKS
  H-47): the other document settings, saved shapes, locks, and embedded files in shared files. Not in the
  Python package yet. No file-format change.
- **Python package: keys that expire and online keys are written** (#337; spec 7.7). A grant of `access` takes
  `"expires"` (a datetime with a time zone; microseconds are left off) and `"unlock_token"` (`jzu1-...`, from the
  new `jazmin.generate_unlock_token()`), which the core writes. A file written with the four grants of
  `js-access.jzm` gives each key the rows and columns that file gives it. A datetime with no time zone, and
  what is not an unlock token, are refused before a file is made. Measured, 200,000 rows shared with two plain keys, five runs:
  594 to 659 ms and 16.6 to 16.9 MB (605 to 648 ms and 16.3 to 16.6 MB before, measured earlier the same day). No
  file-format change.
- **Rust core: keys that expire and online keys are written** (#337; spec 7.7). A `Grant` takes `expires`
  (milliseconds since 1970 UTC) and `unlock_token` (`jzu1-...`, from the new `jazmin::generate_unlock_token()`),
  which makes it an online grant: its key slot is sealed under the key and the token's share together and marked
  online, and the share is kept in the owner directory, so the JavaScript and .NET libraries issue the same
  token from the file. The expiry is in the key's slot and in the owner directory, as the other writers write
  it. A grant whose time is not after the time the file is written is left out; a time that is not a date and
  text that is not an unlock token are refused before anything is written. `spec/fixtures/rust-access.jzm` now
  has the four grants of `js-access.jzm` (Carol's key online and expiring in 2099, Erin's expiring in 2099): the
  JavaScript, browser and .NET tests read it with each key as they read their own, and the suite's cases for
  Erin, for the clock and for the online key run on it in all four implementations, with nine new cases for
  its unlock token (710 cases; 160 at the level `shared`). Measured: 200,000 rows shared with two keys, one of them
  online and expiring, five runs: 271 to 286 ms and 6.9 to 7.1 MB, against 268 to 271 ms and 6.9 to 7.1 MB before
  (both keys plain); the file is about 140 bytes larger. Not written yet (TASKS H-46):
  masked columns, what a key may change and send back, embedded files and locks, appends. No file-format change.
- **Python package: files shared with access keys are written** (#337; spec 7.6). `jazmin.Writer` and
  `jazmin.write` take `access`: a dict with `partition_by`, `column_groups` (lists of column names by group
  name) and `grants` (each an access key with the partitions and the column groups it reads). The file's `key`
  is then its owner key, and `jazmin.generate_access_key(owner_key)` makes an access key. With `tables`, each
  table has its own `partition_by` and `column_groups`. The core does the work; what it refuses is refused
  before a file is made. Each key reads from a file written this way what it reads from the file the
  JavaScript library wrote with the same grants. Measured, 200,000 rows of 9 columns from tuples, a country at a time, five runs: 605 to 648 ms and 16.3 to
  16.6 MB shared (6 partitions, 2 column groups, 2 access keys), against 597 to 626 ms and 15.4 to 16.0 MB
  with no key and 589 to 618 ms with a key. Not yet: keys that expire,
  online keys, masked columns, embedded files (TASKS H-46). No file-format change.
- **Rust core: files shared with access keys are written** (#337; spec 7.6). `WriteOptions` takes `access` with
  the owner key in `key`: the column a table is partitioned by (`partition_by`), named column groups
  (`column_groups`) and grants, each an access key (`jza1-...`) with the partitions and the column groups it may
  read, or all of either, and a label. `jazmin::generate_access_key(owner_key)` makes an access key of an owner
  key. With several tables each `WriteTable` has its own partition column and groups, and the grants are the
  file's. A chunk holds rows of one partition and is written in a part for each column group, each encrypted
  with a key made from its partition's secret and its group's; every file has two new random secrets, from
  which those are derived, a key slot for the owner and for each grant with only what that key was granted, the
  SHA-256 of every section, and the owner's signature (ECDSA P-256, from aws-lc-rs) over the key slots and the
  header. The columns of a restricted group are named in a section that group's key opens, and the indexes are
  the owner's. What cannot be written is refused before anything is written and says why (no owner key, a
  password, a partition or sort column in a named group, a column in two groups, a key of another owner, a key
  granted twice, a column group no table has), and no key is shown when the options are printed.
  `spec/fixtures/rust-access.jzm` holds the shared dataset written by the core for the test keys of Bob and
  Sally: the JavaScript and .NET tests open it with the owner key and with each key and get the rows of
  `js-access.jzm`, and 37 of the suite's cases on shared files include it in all four implementations (701
  cases, as before). CI writes it again in each run before the other libraries read it. Not written yet (TASKS
  H-46): keys that expire and online keys, masked columns, what a key may change and send back, embedded files
  and locks, appends, and the owner's chunk map, which is optional. Measured, 200,000 rows of 9 columns, five
  runs: 265 to 273 ms and 6.9 to 7.2 MB shared (six partitions, two column groups, two access keys), against
  282 to 299 ms and 6.0 to 6.5 MB with a key and 280 to 309 ms and 6.1 to 6.6 MB with no key, which are what they
  were (the code before this change, in the same runs: 284 to 312 ms with a key and 285 to 298 ms with none). Not yet in the Python package's `Writer`. No file-format change, no
  new dependency. The specification now says that a table whose columns are all in named groups has no default
  group, and that the secrets in a key slot are base64 with padding. This adds signing to
  `rust/jazmin/src/crypto.rs`, `generate_access_key` and the partition id to `keys.rs`, and the key slots, the
  key-slot list and the signature section to `access.rs`, which need a second reviewer (CONTRIBUTING rule 5).
- **Python package: files are written with a key or a password** (#337; spec 7.1 to 7.5). `jazmin.Writer` and
  `jazmin.write` take `key` (`jzk1-...`) or `password` with `kdf_iterations` (600,000 when not given), and
  `jazmin.generate_key()` gives a new key. The core does the encryption: every section, after it is compressed.
  A key and a password together, an empty password, rounds outside 1,000 to 10,000,000 and a mistyped key are
  refused before a file is made, and a file that was there is left as it was. Measured, 200,000 rows of 9 columns from tuples, five runs: 613 to 640 ms and 15.9 to 16.0 MB with a key,
  against 603 to 645 ms and 15.5 to 15.8 MB with no key; 713 to 736 ms with a password of 600,000 rounds
  (TASKS H-44: the key is made from the password twice). No file-format change.
- **Rust core: files are written with a key or a password** (#337; spec 7.1 to 7.5). `WriteOptions` takes a
  `key` (`jzk1-...`) or a `password` with `kdf_iterations` (600,000 when not given; 1,000 to 10,000,000), and
  `jazmin::generate_key()` makes a new key. Every section is encrypted after it is compressed (AES-256-GCM from
  aws-lc-rs, a new random nonce each), with the key its name and its keyring group give, bound to the file's id
  and its envelope; each file has a new id, salt and keyring. A key and a password together, an empty password,
  rounds outside the range and a key that is mistyped are refused before anything is written, and neither is
  shown when the options are printed. `spec/fixtures/rust-key.jzm` and `rust-password.jzm` hold the shared
  dataset with its indexes, written by the core with the test key and test password: the JavaScript and .NET
  tests open them, use their indexes and check every section, and the suite's cases on files with a key or a
  password include them in all four implementations (two more `describe` cases, 701). CI writes them again in each
  run before the other libraries read them. Measured, 200,000 rows of 9 columns, five runs: 286 to 299 ms and 6.2 to
  6.6 MB with a key, against 286 to 297 ms and 6.2 to 6.4 MB with no key; 328 to 345 ms with a password (600,000
  rounds); with five indexes 603 to 613 ms with a key and 592 to 613 ms without. Not yet in the Python package's
  `Writer`. No file-format change, no new dependency. This adds `seal` to `rust/jazmin/src/crypto.rs` and
  `generate_key` to `keys.rs`, which need a second reviewer (CONTRIBUTING rule 5).
- **Rust core: several tables are written** (#337; spec 6.2). `Writer::with_tables` takes the file's tables
  (`WriteTable`: a name, the columns, and the table's own indexes and sort order); rows go to the first table
  until `start_table` starts another. Tables are written in any order, each once; the file lists them as they
  were declared, and one that is never started is written with no rows, as the JavaScript and .NET writers do.
  Each table's rows are numbered from 0 and its chunks, statistics and indexes are its own. What is wrong in a
  table is refused before anything is written and says which (`Table 'b': Column 'at': unknown index kind
  'hash'`); a table declared twice, without a name, or started twice is `Error::Validation`.
  `spec/fixtures/rust-tables.jzm` holds the two tables of `js-tables.jzm` written by the core: the JavaScript and
  .NET tests read it (the shape that links the two tables among them) and the suite's eight cases on several
  tables include it in all four implementations. A file of one table is written as before, in the time it took:
  200,000 rows in 288 to 292 ms, and 603 to 611 ms with five indexes (284 to 294 and 600 to 611 ms before), five
  runs. Not yet in the Python package's `Writer`. No file-format change, no new dependency.
- **Python package: indexes and a sort order are written** (#337; spec 8, 6.7). `jazmin.Writer` and
  `jazmin.write` take `indexes` (each the pair `(column, kind)` or a dict with `column` and `kind`, as
  `reader.indexes` gives them; `sorted` or `trigram`) and `sorted_by` (the names of the columns the rows come
  sorted by), so a file that was read can be written again with its indexes and its order. A row that is out of
  the order is `JazminValidationError` and is not written; an index or an order that cannot be is refused before
  a file is made; text where a list is meant is `TypeError`. 200,000 rows of 9 columns with five indexes and a
  sort order, five runs: 946 to 992 ms from tuples and 1,035 to 1,062 ms from dicts, 42.9 to 43.3 MB (without
  them, in the same runs, 618 to 639 ms, 674 to 719 ms, 14.7 to 14.8 MB); the file is the size of the one the
  core writes from Rust. No file-format change.
- **Rust core: indexes and a sort order are written** (#337; spec 8, 6.7). `WriteOptions` has `indexes`
  (a column and `sorted` or `trigram`, as a reader lists them) and `sorted_by` (the columns the rows come sorted
  by). A sorted index is on a column that has an order (bool, int, float, decimal, string, datetime), in pages of
  about 64 KiB with its directory and the rows of its nulls; a trigram index is on a string column. Rows that are
  not in the order the table declares are refused (`Row 7 is out of order for sorted_by [group, amount]`), nulls
  first; a sorted index on the first column of the order is not written, as in the other libraries, because
  readers find its values from the chunks' statistics. An index on a column that cannot have one, or of an unknown
  kind, is `Error::Validation`. `spec/fixtures/rust-plain.jzm` now has the six indexes of `js-plain.jzm`: the
  JavaScript and .NET tests check that they use them and get the rows the JavaScript writer's file gives, and the
  suite's `describe` and filters on it pass in all four implementations (699 cases, as before). Indexes are built
  in memory (TASKS H-42). 200,000 rows of 9 columns with five indexes and a sort order, five runs: 600 to 611 ms
  and 34.9 to 35.1 MB, a file of 4.84 MB (without indexes 284 to 294 ms, 6.0 to 6.2 MB, 2.82 MB); the JavaScript
  writer, the same rows and indexes, one thread: 751 to 786 ms, 255 to 257 MB, 5.43 MB. Not yet in the Python
  package's `Writer`. No file-format change, no new dependency.
- **Python package: lists and objects are written** (#337; spec 5.4). A column given to `jazmin.Writer` or
  `jazmin.write` may be of type `list` (with its `item`, whose name may be left out) or `object` (with its
  `fields`), as `reader.columns` gives them, so a table with such columns that was read can be written again. A
  list's value is a list or a tuple; an object's is a dict by its fields' names (a field left out is null, a name
  it has not is refused). A value that does not fit names where (`Column 'head.at.codes[]' is int: a value of
  type str cannot be written to it`), and its row is not written. Before, such a column was
  `JazminUnsupportedError`. 200,000 rows of an id and a list of up to three dicts, five runs: 480 to 502 ms and
  14.2 to 14.5 MB, of which making the rows is 135 to 141 ms; the file holds the same rows as the core's from
  Rust (1.73 MB; the JavaScript library read both, 0 rows differ). The same rows in a `json` column: 584 to
  605 ms, 2.16 MB. Rows of scalar columns take what they did (tuples 607 to 631 ms, dicts 672 to 703 ms; 611 to
  650 and 671 to 693 ms when the writer was added). No file-format change.
- **Rust core: lists and objects are written** (#337; spec 5.4). A column of a `Writer` may be a list (with its
  item) or an object (with its fields), to 64 levels below the column; their values are `Value::List` and
  `Value::Object`. Each part is kept in a stream of its own, encoded as a column of its type is, and the
  statistics of each part (the leaves of spec 6.4) are written, so the JavaScript and .NET readers pass over
  chunks for a filter on a field inside. The file lists the reader feature `nested-columns`. A value that is not
  as its column says is refused whole and names where (`Column 'head.tags[]': the value is not a string`).
  `spec/fixtures/rust-nested.jzm` holds the rows of `nested.json` written by the core: the JavaScript and .NET
  tests read it, and the conformance suite reads it in every library (one more case, 699; 15 cases now read
  it among their files, the ten nested filters among them). The example of spec 5.4 is written byte for byte.
  200,000 rows of an id and a list of up to three objects, five runs: 246 to 252 ms and 5.8 to 6.1 MB of
  memory, the file 1.73 MB; the JavaScript writer, the same rows, one thread: 401 to 440 ms, 138 to 157 MB,
  1.77 MB; the JavaScript library reads the same 200,000 rows from both and passes over the same chunks for a
  filter on a field. Writing scalar columns takes what it did (282 to 298 ms; 286 to 292 ms before). The
  message for a wrong value now says `an int`, not `a int`. The Python package does not write lists and objects
  yet (`JazminUnsupportedError`, as before). No file-format change, no new dependency.
- **Rust core: a file is written** (#337, the first part of writing). `Writer` takes rows and writes a file with no
  key, of one table whose columns are scalars (bool, int, float, decimal, string, datetime, binary, json), a chunk
  in memory at a time, with each chunk's statistics so that readers skip the chunks a filter rules out. Each
  column of a chunk is written in the encoding that takes the fewest bytes, by the rules of the JavaScript and
  .NET writers. The JavaScript, .NET and Python readers read what it writes: `spec/fixtures/rust-plain.jzm` holds
  the shared dataset written by the core, and the conformance suite reads it in every library (one more case,
  667; 161 cases now read it among their files). 200,000 rows of 9 columns, five runs: 288 to 289 ms and 6 MB
  of memory, the file 2.82 MB; the JavaScript writer, the same rows, one thread: 392 to 475 ms, 136 to 137 MB,
  3.05 MB. Not written yet: lists and objects, indexes, a sort order, several tables, keys and passwords,
  access-controlled files, appends; and Python has no `write` yet. No file-format change. No new dependency
  (DEFLATE is in the decompression library the core already has).
- **Rust core and Python package: the owner's lookups in a shared file read only the partitions that hold their
  rows** (#337; the chunk map, spec 7.6.5, which the JavaScript and .NET libraries already use). With the owner
  key, a filter that an index narrows, and a row by its number, read the chunk directories of those rows'
  partitions; before, every partition's directory was read, and the statistics of the filter's columns for every
  partition. One row by its id from 250,000 rows, file opened each time: 1,000 partitions, 8.6 to 8.9 ms ->
  1.8 to 2.4 ms and 5.9 to 6.1 MB -> 4.6 to 4.9 MB; 100 partitions, 3.5 to 5.3 ms -> 0.56 to 0.65 ms. The
  directories read are checked against the map, and every partition is read when they differ, when the file
  has no map, and once reading a part at a time has cost half of reading them all. Results do not change.
  No file-format change.
- **Rust core and Python package: a table as Arrow** (#337). The core writes the rows of a query as an Arrow IPC
  stream (the Apache Arrow columnar format), which any Arrow library reads: `Table::write_arrow` and
  `Table::arrow`. Python: `reader.to_arrow()` gives a pyarrow `Table` (`pip install jazmin[arrow]`), and
  `reader.to_arrow_ipc()` the stream as `bytes`, with no other package, for polars, DuckDB or a file. Both take
  the same filter, `select`, `offset`, `limit` and `reverse` as `find`. No Python value is made for a cell: on
  200,000 rows of 9 columns `to_arrow()` took 248 to 276 ms and 101 MB (pyarrow alone holds 52 MB) where
  `to_pandas()` took 836 to 893 ms and 322 to 324 MB, and `to_arrow().to_pandas()` 455 to 484 ms and 194 to
  201 MB. Types: `int` is int64, `float` double, `datetime` a timestamp in milliseconds (UTC), `list` a list and
  `object` a struct; a `decimal` is its text (`12.50`), because each value has its own number of digits after
  the point, and a `json` value is its JSON text (the extension type `arrow.json`). The core writes the format
  itself: no new dependency. `to_pandas` is unchanged.
- **Rust core and Python package: masked columns are read** (#337; spec 7.6.8). In an access-controlled file a
  column can be masked: a key that was granted it is told it is there and sees what the owner chose to show, and
  reads its values only once its lock is opened, with a password, an unlock token, or both. Python:
  `reader.masked` lists the table's masked columns (`column`, `type`, `group`, `lock`, the `shown` and
  `unmasked` columns when it has them, and `at`, its place among the columns), `reader.locks` now lists their
  locks too, and `reader.unlock("scores", password=...)` makes the column one of `reader.columns`, in every
  reader of the file; rows that were being read keep the columns they started with. In the core:
  `Table::masked` and `MaskedColumn`; after `Reader::unlock`, a table taken again with `Reader::table` has the
  column. Until now the core hid a masked column, as a reader from before masks does. New test files
  `js-masks-access.jzm` and `dotnet-masks-access.jzm`, written by the two libraries with three masked columns,
  one behind each kind of lock, and 47 conformance cases (operation `masked`), which the JavaScript and .NET
  libraries pass unchanged. The merged view of the JavaScript and .NET libraries, one column that shows each
  row's value or what it shows, is not in the core. The spec (7.6.8) now lists `table` among the members of a
  masked column in a key slot, as its own text and both writers already had it. No file-format change.
- **Rust core and Python package: embedded files behind locks are read** (#337; spec 6.8.1). In an
  access-controlled file a stored file can be behind a lock: a key that sees it reads it only once the lock is
  opened, with a password, with an unlock token from the owner's key service, or with both. Python:
  `reader.locks` lists the locks of the files the key sees (`id`, `kind`, `unlocked`, and for a lock that needs a
  token the `key_service` a viewer gets it from), each file in `reader.files` names its `lock`, and
  `reader.unlock("contracts", password=..., unlock_token=...)` opens one for as long as the file is open. A file
  whose lock is closed raises the new `JazminFileLockedError` (a `JazminKeyError`); a wrong password or token is
  a `JazminKeyError`; a lock the key does not see, or one given less than it needs, a `JazminValidationError`.
  The owner key opens every lock. In the core: `Reader::locks`, `Reader::unlock`, `EmbeddedFile::lock`,
  `LockInfo`, `LockKind` and `Error::FileLocked` (a locked file was `Error::Unsupported`). New test files
  `js-locks-access.jzm` and `dotnet-locks-access.jzm`, written by the two libraries with a lock of each kind,
  and 43 conformance cases (operation `locks`, `lock` in the list of files, `unlock` when opening), which the
  JavaScript and .NET libraries pass unchanged. The key derivations are the platform's (PBKDF2, HKDF and
  AES-256-GCM from aws-lc-rs, through the functions the core already had). No file-format change. For code that uses the core from Rust: `Error` has a new kind and `EmbeddedFile` a new
  field.
- **Rust core and Python package: an export shape is run to XML** (#337; spec 10.3, 10.4).
  `reader.to_xml(shape, filter=None, root="export")` in Python gives the XML of an export shape, for the same
  shapes as `to_json`: a dict or the name of a saved shape, with lists, groups, totals and links. In the core:
  `Table::write_shape_xml` (to anything that takes bytes, as the rows are read), `Table::shape_xml` and
  `Reader::saved_shape_xml`. After the XML declaration a root element holds the shape's value: an object's
  members are child elements, a list is an element whose items are child elements (`item`, or the list's
  `$xmlItem`), other values are text. A null, a float that is not finite and a `$one` that links no row are left
  out; a name that is not an XML name is written as `<field name="...">`; a value or a name with a character
  XML 1.0 cannot hold, and a root that is not an XML name, are a validation error. The text is the JavaScript
  library's, character for character, on every shape tried. Measured on a file of 2,000,000 rows (three runs
  each, in a Linux container): every row of seven columns (453 MB of XML) in 1.62 to 1.66 s with 6 MB of memory
  (JavaScript 4.40 to 4.58 s, 279 to 287 MB; .NET 2.49 to 3.61 s, 94 to 97 MB); groups with their first three
  rows in 0.38 to 0.39 s, 5 MB (JavaScript 2.44 to 2.52 s, 302 to 303 MB; .NET 2.12 to 3.26 s, 175 to 199 MB);
  2,000,000 orders each with its customer from another table (317 MB) in 1.53 to 1.54 s, 48 MB (JavaScript 1.58
  to 1.66 s, 272 to 273 MB). A shape's JSON takes the time it took, but for one shape with a link in every row,
  which is about 3% slower (five runs each, in turn: 947 to 975 ms before, 973 to 1,014 ms now). The conformance
  suite gains 28 cases (operation `shape` with `"format": "xml"`), compared by their elements, attributes and
  text, not their layout; the JavaScript library passes them unchanged and .NET after the fix under "Fixed". No
  file-format change.
- **Rust core and Python package: an export shape can link to the file's other tables** (#337; spec 10.4,
  "Links"). A shape run by the core (`reader.to_json` in Python) now runs `$from` with `$on`: the rows of another
  table that match a row, as a list (`$rows`, with its own filter, groups, sort and limit) or as one set (`$one`,
  with first values and totals; null when no row is linked). A link can be written for each row, for a group or
  for the whole set, inside another link, on several columns, and to the table the shape reads. The linked table
  is read once, with the same key, so an access key links only the rows and columns it was granted. A link keeps
  what it can still write: for `$one` without lists the first row and the totals of each key; for a list with a
  limit that many rows of each key; otherwise the rows of the columns it uses. The text is the JavaScript
  library's, character for character, on every shape tried. Measured on a file of 100,000 customers and
  2,000,000 orders (three runs each, in a Linux container): each order with its customer's name and country
  (163 MB of JSON) in 0.95 to 0.97 s with 48 MB of memory (JavaScript 0.81 to 0.83 s, 259 to 260 MB; .NET 1.18 to
  2.33 s, 118 to 124 MB); each customer with the count, sum and latest of its orders in 0.52 to 0.55 s, 63 MB
  (JavaScript 3.20 to 3.21 s, 388 to 402 MB; .NET 2.80 to 3.14 s, 164 to 168 MB); 20,000 customers each with
  their last three orders in 0.62 to 0.68 s, 93 MB (JavaScript 0.65 to 0.66 s, 271 to 278 MB; .NET 0.72 to
  0.78 s, 154 to 155 MB). The conformance suite gains 27 cases, which the JavaScript and .NET libraries pass
  unchanged. Writing a shape's rows is also a little faster (every row of 2,000,000, seven columns: 1.31 to
  1.33 s, was 1.44 to 1.46 s). Not yet in the core: XML output. No file-format change.
- **Rust core and Python package: an export shape is run, to JSON** (#337; spec 10.1, 10.4).
  `reader.to_json(shape, filter=None, pretty=False)` in Python gives the JSON text of an export shape: a dict, or
  the name of a shape saved in the file, which reads the table it was saved for. In the core:
  `Table::write_shape_json` (to anything that takes bytes, as the rows are read), `Table::shape_json` and
  `Reader::saved_shape_json`. Lists, groups, sorts, limits, filters, counts, sums, lowest and highest values,
  literal values and metadata are run; numbers are exact in the text (an int of any size, a decimal with its
  digits, a float with the shortest digits that give it back). The text is the JavaScript library's, character
  for character, on every shape tried. A list in file order is written as it is read; a sorted list with a limit
  keeps only the rows that can still be among the first; a group keeps its totals, and the rows its own lists
  read. Measured on a file of 2,000,000 rows (30 MB; three runs each, in a Linux container): 299 MB of JSON for
  every row in 1.44 to 1.46 s with 5 MB of memory at most (JavaScript 2.69 to 2.74 s, 280 to 290 MB; .NET 1.43 to
  2.58 s, 90 to 92 MB); groups with totals in 0.47 to 0.48 s, 5 MB (JavaScript 1.01 to 1.06 s, 171 to 174 MB;
  .NET 0.62 to 1.90 s, 88 to 89 MB); the ten highest of a sort in 0.20 s, 4 to 5 MB (JavaScript 0.91 to 0.94 s,
  423 to 432 MB; .NET 0.51 to 0.57 s, 276 to 282 MB). The conformance suite gains 48 cases (operation `shape`),
  which the JavaScript and .NET libraries pass unchanged. Not yet in the core: links to other tables (`$from`),
  which are checked and then refused as not supported, and XML output. A new example:
  `rust/jazmin/examples/shape_json.rs`. No file-format change.
- **Rust core and Python package: the saved export shapes a key can use are listed** (#337; spec 6.8, 10.4).
  `reader.shapes` in Python (`Reader::shapes()` in the core) gives a file's saved shapes in the order of their
  names: each `name`, `description`, `default`, `table` and `shape`. With an access key: the shapes of the file
  groups the key sees, less any that uses a column, in any table it reads or links to, that the key cannot see.
  For that the core checks a shape as spec 10.4 says (every mistake the JavaScript library reports, with the same
  message). Entries that are not well formed are ignored. Running a shape is not in the core yet. The core now
  lists embedded files and shapes in the order every library gives (by UTF-16 code unit; it differed for a few
  rare characters). The conformance suite gains 9 cases (operation `shapes`), which the JavaScript and .NET
  libraries pass unchanged. No file-format change.
- **Rust core and Python package: package settings, and what viewers may do with a file** (#337; spec 6.8).
  `reader.package` in Python (`Reader::package()` in the core) gives a file's package settings as the file holds
  them, or `None`; every key reads them. Each entry of `reader.files` has `actions`: what viewers may do with the
  file (`open`, `save`, `print`, `image`, `list`, `pdf`), as a reader takes them. An action that is not there is
  allowed; page settings a reader does not know count as allowed; a file seen through two file groups may do what
  either allows. They steer viewers: the library reads a file whatever they say. The conformance suite gains 19
  cases for both (operations `package` and `actions`), which the JavaScript and .NET libraries pass (two of them after the fix under "Fixed").
  Not yet in the core: locked files and saved export shapes. No file-format change.
- **Rust core and Python package: a key that expires records when it was last used** (#337; spec 7.7, check 3).
  The core checked a key's expiry against the clock, but kept no record, so a clock set back after the key was used
  went unnoticed. It now keeps the record the JavaScript and .NET libraries keep, in the same folder
  (`%LOCALAPPDATA%\Jazmin\access-state` on Windows, `~/.jazmin/access-state` elsewhere) and in the same form, so
  the three share it: a file opened with one library and then, with the clock set back, with another is refused.
  A clock more than five minutes behind the last use, and a record that was changed, are refused
  (`JazminAccessExpiredError`). Only a key that expires keeps a record. `OpenOptions::access_state` in the core and
  `access_state=` in Python choose another folder, or keep none. **Changed behaviour:** opening a file with a key
  that expires now writes one small file in that folder, and fails if it cannot be written. No file-format change;
  the JavaScript and .NET libraries are unchanged.

### Fixed
- **All libraries: a table whose columns repeat a name is refused as damaged** (spec 6.2; TASKS H-5). Found by the
  long fuzz run: a damaged catalog with two columns of one name was read by the JavaScript, browser, .NET and core
  readers, each giving one column's values as the other's, and a JavaScript shape stopped with a `TypeError`. Each
  reader now gives a format error ("Catalog: two columns are named '...'"). Writers already refuse such a table, so
  no file a library wrote is affected. Spec 6.2 now says readers refuse it; two damaged fixtures show it.
- **Python: a writer with a password makes its key once** (#337; TASKS H-44). `jazmin.Writer` and `jazmin.write`
  asked the core to check their options on a writer to nowhere, then made the real one, so a password was made into a
  key twice. The file is now opened first without being emptied, and emptied when the core first writes: the core is
  asked once, and a writer it refuses still leaves a file that was there as it was. `Writer()` with a password of
  600,000 rounds took 87–95 ms and takes 44–50 ms; with a key or none, about 0.9 ms and now under 0.1 ms.
- **Rust core: a cursor given to a table that did not make it is refused** (#337; TASKS H-24). `Table::next_rows`
  with another table's cursor, or one of the same table taken again (which may differ, before and after an unlock),
  panicked on a column past the table's; it now gives a validation error. The Python package always reads a cursor
  with its own table, so it was not affected.

### Changed
- **Python: `to_arrow` gives pyarrow the core's buffer, not a copy** (#337; TASKS H-28). The Arrow stream the core
  writes was copied into a `bytes` for pyarrow to read; pyarrow now reads the core's buffer itself
  (`pyarrow.foreign_buffer`, kept alive by the table), so the stream is held once. On 200,000 rows of every column
  type (a 20.3 MB table), the peak of a fresh process went from 43.6–43.8 MB to 25.7–26.2 MB above where it started,
  and the time from 159–224 ms to 131–170 ms. `to_arrow_ipc` still gives `bytes`, a copy.
- **Python: `decimal` and `datetime` are imported when a value needs them** (#337; TASKS H-38). A query imported
  both whatever its columns were; now `decimal` is imported for the first decimal value and `datetime` for the first
  time, so a program that reads or writes neither does not load them: about 1.4 ms of the first query or writer in a
  process with Python's files in the disk cache (the first `Writer()`: 14.3–14.9 ms before, 12.9–13.0 ms after), and
  up to 8 ms when they are not. The writer imports them the same way.
- **Rust core and Python: an upsert reads only the rows that may have its keys** (#337; TASKS H-49). To find the rows
  an upserted row replaces, `append` read every row's key; it now reads with a filter of the keys' values, so an index
  or the chunks' statistics skip the rest, and checks each row found by its whole key as before. Upserting 10 rows
  into a 1,000,000-row table by an indexed `id` took 59–63 ms and takes 22–25 ms; with a delete filter that reads
  every row as well, 109–115 ms and now 61–69 ms. A key with a null, a float key, or a key column named `and`, `or`
  or `not` is still looked for in every row. The same rows are replaced; no file-format change.
- **Rust core and Python: `chunk_bytes` counts text as the other writers do** (#337; TASKS H-46). Text is counted by
  its UTF-16 units, as the JavaScript and .NET writers count it, where the core counted its UTF-8 bytes: with text
  beyond ASCII the three now end chunks at the same rows (100 rows of accented, Chinese and emoji text with
  `chunk_bytes` 1,000: 9 chunks, as the JavaScript writer makes, where the core made 17). The same files are read the
  same way; only where a chunk ends can change. ASCII text is counted as before. Counting costs about 7 ms for 600,000
  strings of text beyond ASCII (20 MB).
- **Rust core and Python: a long `in` filter is quick** (#337). A list of 16 values or more is kept in order, so each
  chunk's statistics are checked against it with a binary search instead of against every value. On a 200,000-row
  shared file, a list of 500 ids took 175–183 ms and takes 9–11 ms; 100 ids no row has, 64–69 ms and now 5 ms; 500
  names spread over the file, 2.2–2.3 s and now 70–95 ms. Applying a change file looks rows up by key this way. The
  answers are unchanged.
- **Rust core: what a masked value shows is made 2.5 to 10 times as fast** (#337; spec 7.6.8). Each value was
  copied and made a list of characters first; the text is now worked on where it is, and text of ASCII alone is
  not walked for its characters. The same text is made: checked against the old way for every rule, with counts
  0 to 72, on 24 values (ASCII, letters above it, characters of four bytes, combining marks, emails, numbers,
  times). For 200,000 values, measured alone, five runs: a card number by its form 29.6 to 32.4 ms -> 6.1 to
  6.2 ms; the first and last letters 19.9 to 22.5 -> 2.0 to 2.1; an email 30.8 to 32.0 -> 4.2 to 4.5; text of
  letters above ASCII by its form 35.5 to 36.1 -> 13.3 to 13.6; an int's last digits 18.1 to 18.5 -> 3.7 to
  3.8. A shared file of 200,000 rows with one masked column: 299 to 313 ms -> 281 to 294 ms (seven runs
  each, alternating), with the same memory (7.8 to 8.2 MB). In the Python package, 200,000 rows with two masked
  columns: 608 to 627 ms and 18.8 to 19.5 MB -> 570 to 586 ms and 18.4 to 18.7 MB.
- **Rust core: a candidate row in no chunk is a format error** (TASKS H-40 (2)). The cursor of a lookup took it that
  the chunk it had been given for a candidate row held the row: for an owner of an access-controlled file that
  rests on the check of the chunk directories against the chunk map (spec 7.6.5). With that check made wrong on
  purpose, a lookup did not end, or stopped the program on an index out of range. The cursor now checks it and
  gives a format error that names the row (spec 11). No file reaches it while the check is right, so no result
  changes; with the check made wrong four ways, the conformance run now fails with the cases and files named.
  Lookups take as long as before (seven runs, twice: 0.8 to 1.3 ms and 1.2 to 1.8 ms either way on the files
  of 100 and 1,000 partitions), with the same peak memory.
- **Rust core and Python package: opening a shared file with thousands of partitions no longer costs the square of
  their number** (H-30). Three places compared each name with every other: the merge of the partitions that the
  header, the partition table and the appends name; the check that a key slot (and any JSON object the reader
  checks) repeats no name; and an access key's look-up of each partition in its own list. Each now sorts once.
  Measured in the core, 250,000 rows, best to worst median of three runs. Owner key, opening the table: 1,000
  partitions 1.07 -> 0.20 ms; 5,000, 21.9 -> 1.04 to 1.06 ms; 10,000, 83.5 to 83.7 -> 2.39 to 2.42 ms; 100,
  0.028 -> 0.023 ms. An access key that holds 5,000 of 10,000 partitions: opening the file 44.6 to 45.0 -> 3.22
  to 3.26 ms, its table 111.5 to 112.3 -> 10.7 to 11.0 ms, reading its 125,000 rows 56.8 to 57.7 -> 37.9 to
  38.7 ms; one that holds 500: 0.76 -> 0.36 ms and 10.0 to 10.2 -> 3.05 to 3.20 ms. Through Python, the file
  opened and one row read by its id with the owner key: 1,000 partitions 1.49 to 1.50 -> 0.77 to 0.80 ms; 10,000,
  71.6 to 73.6 -> 4.60 to 4.65 ms. Peak memory with one open in a process is as before (owner, 10,000
  partitions: 8.1 to 8.6 MB -> 8.4 to 8.7 MB, the ranges of seven runs; an access key with 5,000: 11.4 to 11.7 ->
  11.4 to 11.6 MB). Results do not change: a file whose key slot repeats a name is refused as before. Also
  measured, and not changed: the slow first use in a new Python process is the extension module being read
  from a mounted folder (first `open` 27 to 36 ms there, 0.22 to 0.48 ms from the container's own disk), not
  the library or its cryptography (docs/TASKS.md, H-30, H-35, H-38, H-39). No file-format change.

## Python package 0.2.0 - 2026-12-15 (file format 1.0)

`pip install --upgrade jazmin`. Reading only, as before; two kinds of file that 0.1.0 refused or had no calls for.
Both are in the Rust core ([rust/jazmin](rust/jazmin/README.md)) that the package is built on. Section 27 of the
[user guide](docs/USER-GUIDE.md#27-python-guide-reading) shows each call.

### Added
- **Files shared with access keys are read** (#337; user guide section 15, spec 7.6
  and 7.7): with the owner key, or with an access key (`jza1-...`), which reads the rows and columns it was granted and
  nothing else. The file's signature is checked before anything is read, and that it was signed by the owner of the
  key; every section read is checked against its digest; a key that has expired is refused. They pass the
  conformance suite's 56 `shared` cases. In Python: `jazmin.open(path, key=access_key)`, and two new exceptions,
  `JazminAccessExpiredError` and `JazminUnlockRequiredError` (both are `JazminKeyError`). Not yet: online keys
  (unlock tokens), masked columns (hidden), and the record of a key's last use. No file-format change, and the
  JavaScript and .NET libraries are unchanged.
- **Embedded files are listed and read** (#337; user guide section 19, spec 6.8): the list of
  files a key sees, a file whole (checked against its SHA-256) and a part of a file, which reads only the blocks that
  hold it. In an access-controlled file a key gets the files it was granted, and the whole-file check covers every
  embedded file. In Python: `reader.files`, `reader.read_file(path)` and `reader.read_file_range(path, start, end)`.
  They pass the conformance suite's 43 `files` cases. Not yet: locked files, package settings, export shapes. No
  file-format change, and the JavaScript and .NET libraries are unchanged.

### Changed
- A file shared with access keys raised `JazminUnsupportedError` in 0.1.0. It now opens with its owner key or an
  access key, or raises a `JazminKeyError`.

## Python package 0.1.0 - 2026-12-15 (file format 1.0)

The first release of [`jazmin` on PyPI](https://pypi.org/project/jazmin/) (`pip install jazmin`, Python 3.9 or
later; #337). It reads files; it does not write them yet. See [python/README.md](python/README.md) and section 27 of
the [user guide](docs/USER-GUIDE.md#27-python-guide-reading).

### Added
- **`import jazmin`: reading JAZMIN files from Python**, through the Rust core of this repository
  ([rust/jazmin](rust/jazmin/README.md)).
  - **Opens** files with no key and files encrypted with a key or a password, from a path or from bytes; a file
    with several tables; `verify()` checks every part of a file.
  - **Rows are dicts with Python's own types:** `Decimal` with its digits as written, a UTC `datetime`, `bytes`,
    lists and dicts. They are read a part of the table at a time, so a loop over a large file stays small in memory.
  - **Filters** are the format's filter language as dicts, the same as in JavaScript and .NET, with `select`,
    `offset`, `limit` and `reverse`; `count()` and `get()`.
  - **A filter reads only what may hold its rows:** chunk statistics, sorted indexes and trigram indexes are used as
    the other libraries use them.
  - **`to_pandas()`** when pandas is installed (`pip install jazmin[pandas]`), and `to_columns()` without it.
  - **Typed:** the package ships type stubs.
- **Ready-built wheels** for Linux (x86-64 and arm64; glibc 2.28 or later, and musl), Windows (x86-64 and arm64) and
  macOS (arm64 and x86-64), one for every Python from 3.9, and a source package. Each is installed and tested on its
  own system before it is published (`release-python.yml`, tags `python-v*`).
- **It passes the conformance suite's levels `plain`, `query` and `encrypted`** (223 cases) through its Python API.

### Not in this release
- Writing files.
- Files shared with access keys: refused with `JazminUnsupportedError`, never answered wrongly.
- Reading embedded files, and checking publisher signatures: the package has no calls for them yet.

## 1.8.4 - 2026-10-31 (file format 1.0)
A fix to PDF rendering in the JavaScript server renderer; no change to the file format.

### Fixed
- **JavaScript server PDF layout (#325):** `renderPdf` now applies the shown main page's `package.pages[].pdf` or
  recipient-visible directory page's `page.pdf`, above attachment layout settings and below script and caller
  overrides. Previously these stored page layouts were ignored. The final visible page after navigation determines
  the layout; invalid stored PDF settings fail with a contextual error. No file-format, key-access or action-policy
  changes; files without stored page layouts render as before.

## 1.8.3 - 2026-10-30 (file format 1.0)
Fixes for saved shapes, editable documents and portable HTML; no change to the file format.

- **Compatibility:** the same file format; every earlier file reads as before. A write that 1.8.2 and earlier accepted
  by mistake is now refused (see Fixed): authoring code that passed only because of its grant order will now throw.

### Fixed
- **Saved-shape check and grant order (#312):** when a shared file's saved shape used a column that a key could not
  see, the writer refused it or not depending on the order of the grants. A key that sees every column (`columns: '*'`)
  was checked first, and its result was reused for a key limited to the ordinary column group (`columns: ['*']`). Both
  libraries now check each kind of key separately, so every key that would see a shape must be able to use every
  column it names, in any grant order. A reader never exposed a hidden column or listed an unusable shape; only the
  write-time check was wrong. Files already written keep working; to find an affected file, open it with each
  restricted key and compare its shape list with the owner's.
- **Editable documents on a sorted table (#310):** `applyChanges` failed with "out of order for sortedBy" when a
  change edited any row but the last of a table with `sortedBy`, as an edit is an appended row. The refused append
  writes nothing; the change is now applied with a rewrite (`update`), in both libraries, so the table stays sorted
  and the conflict checks are unchanged. Rows that sort after the last row still append. The rewrite costs the file's
  size, not the change's (about 1.5 s for one row at 500,000 rows): for a large, often edited table, leave out
  `sortedBy` and give the key a `sorted` index instead, which an append keeps up to date. See
  docs/design/editable-documents.md.
- **Portable HTML and publisher verification (#308):** `portableHtml()` left out the viewer's publisher add-on
  (`jazmin-browser-publisher.js`), so a copy opened from disk, or offline, asked for it beside the HTML and the
  request failed: the file opened, but its publisher was never verified. The add-on is now inline with the others,
  as in the viewer's own Save as HTML, and a test keeps every add-on the viewer knows in a portable copy.
  Copies made by 1.8.0 to 1.8.2 need making again to verify offline.

## 1.8.2 - 2026-10-28 (file format 1.0)
A browser reader bug fix; no change to the file format.

- **Compatibility:** the same file format; every earlier file reads as before.

### Fixed
- **Browser access metadata:** the browser reader now exposes `access.visibleColumnGroups`, matching the JavaScript
  reader and listing only the column groups visible to the current key.

## 1.8.1 - 2026-10-26 (file format 1.0)
A security and viewer release. The .NET library guards against the Brotli decoder flaw (CVE-2026-111497) on runtimes
without Microsoft's fix; the viewer shows for every file whether it is signed, and says when a file is damaged; and
the browser reader checks a whole file as the libraries do.

- **Compatibility:** the same file format; every earlier file reads as before. On .NET 10 before 10.0.14 (and .NET 11
  previews before RC3) Brotli-compressed files are refused until the runtime is updated; deflate (the default) and
  uncompressed files are unaffected, as on an unfixed Node.js since 1.8.0. In the viewer, the publisher bar now shows
  for every file, as an icon: apps that read its badge find the name in `aria-label`, not in its text.

### Security
- **.NET Brotli decoder and CVE-2026-111497:** .NET 10.0.14 is the first patched runtime (Microsoft's advisory,
  dotnet/announcements#494, 25 October 2026), and 11.0.0-rc.3 for .NET 11 previews. The .NET library now refuses
  Brotli-compressed sections before invoking the decoder on earlier runtimes, .NET 11 previews before RC3 included
  (told apart by the runtime's framework description, as each reports version 11.0.0); deflate and uncompressed
  files remain readable. The Blazor sample now bundles the patched 10.0.14 runtime packages. Deploy .NET 10.0.14 or
  later before reading Brotli files.

### Viewer
- **Every file shows whether it is signed,** so a file from an unknown sender can be judged. The publisher bar now
  appears for every file, as an icon whose name shows on hover and to screen readers: an i for **Not signed** (who
  created the file, and whether it has been changed, can't be confirmed: rely on it only if you trust where it came
  from), a pen for **Signed** (not changed since it was signed, but who signed it isn't verified), a seal with a tick
  for a **Verified publisher**, and a warning sign for **Not valid**. Up to 1.8.0 a file without a signature showed no
  bar, and the badges were words. Verified publishers appear once SmithSoft's certification service launches (no date
  yet); until then no release builds in SmithSoft's roots. (1.8.0's notes said 1.8.1; the service now comes later.)
- **Damaged files are shown.** Once a file that isn't signed has opened, the viewer checks every part of it in the
  background (the browser reader's new `verify()`), and the bar shows a warning sign for **Damaged** if a part fails,
  also a part no page has read. Signed files are covered by their signature already; shared files are checked as
  their parts are read. A plain 5.9 MB file of 1,000,000 rows takes 28–34 ms and about 0.4 MB more memory; encrypted,
  154–203 ms and up to about 19 MB, freed straight after (Node 24 through the browser reader, five runs).

### Browser reader
- **`await reader.verify({ quick })`** checks every section of a file, as the library's `verify()` (User Guide 17.6),
  with the same result: for plain files and files with a key or password. A shared file is refused: it needs its
  owner key, which browsers never hold.

### Spec
- **Publisher signatures' object identifiers** (6.9.4): IANA assigned SmithSoft Private Enterprise Number 67330 on
  23 October 2026, so the `id-jazmin-*` identifiers are under `1.3.6.1.4.1.67330.1` (`.1` policy, `.2` document
  signing, `.3` status, `.4` confirmation, `.5` publisher kind, `.6` log). The libraries use the arc once
  SmithSoft's roots are built in, when its certification service launches; until then they trust no roots, as in
  1.8.0. Test vectors keep `2.999.1`.

### Releases and tests
- **npm's `latest` goes only to the newest release:** a patch for an older minor line (such as 1.7.x after 1.8.0) is
  published under `release-1.7`, so `npm install @smithsoft-studios/jazmin` keeps the newest. 1.7.3 had taken `latest`
  for a day.
- A .NET test of a refresh after a key expired no longer fails on a slow CI runner (it waited 1.5 s for a key that had
  expired before the reader opened).

## 1.8.0 - 2026-10-23 (file format 1.0)
Check a whole file, also the parts no query reads; write many changes as one append; keep readers open across
requests and pick up new versions; write shared files whose rows arrive mixed; and open files with many appends much
faster, in the libraries and the viewer. Publisher signatures and `jazmin verify` arrive (SmithSoft's roots follow in
1.8.1), with per-key limits on what a key may send back, and a guard for the Node.js Brotli flaw (CVE-2026-111497).

- **Compatibility:** the same file format; every earlier file reads as before. Files that use per-key edit limits name
  the writer feature `edit-limits` (older releases read them; see below for what they do with them). JavaScript needs
  Node.js 22.23.4, 24.22.1 or 26.12.1 or later: npm warns on others, and on a release without the Brotli fix
  Brotli-compressed sections are refused. Changes of behaviour: upserts (the last row for a key wins; empty keys match),
  a damaged chunk directory reported by the first query rather than by `open`, and .NET `Storage()` (below).

### Security
- **Brotli and CVE-2026-111497** (Node.js, October 2026: an out-of-bounds write in the Brotli decoder). A JAZMIN file
  from someone else can hold Brotli-compressed sections built to reach that flaw: a plain file, a change file, a
  submission, or a file encrypted with the sender's own key (encryption with a key you hold is checked before anything
  is decompressed, so others can't forge those). Node.js 22.23.4, 24.22.1 and 26.12.1 have the fix; 20.x and older,
  23.x and 25.x never will.
  - **The JavaScript library refuses to decompress Brotli on a Node.js release without the fix,** with a
    `JazminValidationError` that says to update. `JAZMIN_ALLOW_BROTLI=1` declares a build with the fix backported (some
    Linux distributions keep the version number). Files written with deflate or no compression, the default, are not
    affected. `package.json`'s `engines` now names the fixed releases, so npm warns on others.
  - **Both libraries refuse change files and submissions that use Brotli** (`applyChanges` / `ApplyChanges`,
    `fileSubmission` / `FileSubmission`), on every release, before anything is decompressed. People the owner doesn't
    control write these, and JAZMIN never writes them with Brotli (browsers can't), so nothing legitimate changes.
  - **Not affected:** the browser reader and the viewer, which don't decode Brotli.
  - **.NET:** the .NET runtime bundles the Brotli library too. No .NET advisory had been published by 23 October 2026,
    and the last .NET servicing update (13 October) came before the disclosure: apply the next one when it is out.
    Until then, avoid Brotli files from sources you don't trust (JAZMIN writes deflate unless asked otherwise); change
    files and submissions that use Brotli are already refused.
  - The other nine issues in the same Node.js release (TLS, DNS, keep-alive, `randomUUID`/`randomInt`, single
    executables, the Permission Model, ZipFile) don't touch the library: it makes no network connections and uses
    `randomBytes`. Applications using it should still update Node.js.

### Fixed
- **A file that changed on disk after it was opened in a browser** (#259). A File is a snapshot: once the file
  changes, browsers refuse to read it. The browser reader now throws `JazminFileChangedError` (a `JazminError`), "The
  file changed on disk since it was opened: open it again.", with the browser's error (Chrome: `NotReadableError`)
  as its `cause`. The viewer showed nothing when the next or previous page failed, leaving the old page and its line
  as they were; it now says so on its status line, with **Open again** (User Guide section 24). A file that doesn't
  change reads as before.
- **.NET: disposing a reader twice closed the file under its other tables' readers.** Each `Dispose()` let go of the
  shared file again, so a second call on one table's reader could close the file while another table's reader was
  still using it ("Cannot access a closed file"). A reader now lets go once, and a disposed reader's `OpenTable()`
  throws `ObjectDisposedException` even while other readers keep the file open. JavaScript was not affected.
- **.NET: `reader.Storage()` counted bytes another writer appended after the reader opened the file** as unused. It
  now measures the version the reader opened, as JavaScript's `storage()` does.
- **An append's upsert kept every row for a key given more than once** (#275). `append(f, { upsert: [{ id: 1, v: 'b' },
  { id: 1, v: 'c' }], keyColumns: ['id'] })` stored both rows. Now the last row for a key wins, as if the rows were
  upserted one after another: only `{ id: 1, v: 'c' }` is stored, the rows kept are appended in the order of their
  last rows, and `inserted` and `rowCount` count them once. In a sorted file only the last row has to sort after the
  existing rows; in a shared file the last row decides the partition. .NET `JazminFile.Append` does the same.
  `update()` and `JazminFile.Update` (`tables` included) already kept only the last row; that is now tested in both
  libraries. An append with no repeated key needs no more memory than before; one with a repeated key holds a little
  more, for the call's own rows only, while it picks the last rows. **Files written before this fix keep the duplicate
  rows they have, and a compaction doesn't remove them;** an upsert of that key (append or update) replaces them all
  with one row.
- **An append's upsert by a decimal key column failed in JavaScript** with "Do not know how to serialize a BigInt"; equal
  decimals now match whatever their scale (`'1.5'` and `'1.50'`), as in `update()` and .NET.
- **An append's upsert by one key column never matched an empty key.** A row upserted with `id: null` was added beside
  the file's rows with an empty `id` instead of replacing them. It now replaces them, as `update()` and composite keys
  already did, in both libraries.
- **JavaScript: an upsert by a float key took NaN, Infinity and -Infinity for the empty key** (`append()` and
  `update()`): in one call, `Infinity` and `-Infinity` were one key, and `NaN` replaced the rows with an empty key.
  Each is now a key of its own, as in .NET.
- **Opening a file on Windows while `update()` or `compact()` replaces it** (#275). Where the file can't be replaced
  in one step (always in JavaScript, which has no single-step way), its path is missing for an instant, and a reader
  opening it then failed with "file not found". `open`, `openAsync`, `inspect` and `JazminReader.Open` / `OpenAsync`
  / `JazminFile.Inspect` (and an append's own open of the file) now try again on Windows after 1, 3, 6, 12, 25 and
  50 ms, so they open the new version; a path that really is missing is reported about 0.1 s later than before.
  Other systems are unchanged.

### Added
- **`reader.verify()`: has the file changed? (#275, User Guide 17.6).** A reader checks each part of a file when it
  reads it, so a change in a part no query reads, such as an index you don't use, went unnoticed: in a user's trial,
  about half of the single-byte changes to an encrypted file passed a full read of every row. `verify()` (.NET
  `reader.Verify()`) checks every section of the current version, one at a time, and throws a format error naming the
  first that changed:
  - **Shared files:** each section's SHA-256 against the owner's signature (needs the owner key).
  - **Files with a key or password:** each section's authentication tag. A change to any section is caught.
  - **Plain files:** each section's checksum, which catches accidental damage only.

  Also the preamble and trailer values no checksum covers (reserved bytes; the password flag only on a password file,
  with an iteration count readers accept; the appended flag on an appended file; the trailer's key-slot and signature
  fields only in a shared file), a section reference outside the file (refused before anything is read for it), and a
  damaged end of file that makes readers fall back to the version before the last append. It returns `{ checkedBy,
  sections, bytes, unusedBytes, publisherBytes }` (.NET `JazminVerification`): bytes earlier versions left behind are
  counted, not checked, and in a file never appended to any such byte is a change; a publisher signature block is
  checked to be whole and counted apart (`jazmin verify` checks who signed it). Not caught, by design: a key file given
  the password flag and a valid iteration count (it reads as a password file opened with its derived key), and the
  appended flag set on a file never appended to (an append cut short leaves it). A section that can't be decrypted
  with the key the file opened with is reported as changed (a format error), not as a key error. Measured (five runs
  each, each in its own process):
  - **Node 24:** a 17 MB encrypted file of 200,000 rows with sorted and trigram indexes, 66–118 ms against 243–433 ms
    to read every row, peak memory about 22 MB above opening it.
  - **.NET 10:** a 2.7 MB encrypted file of 200,000 rows with the same indexes, 16–27 ms (78–97 ms for a process's first
    call), 262 KB allocated.

  **`verify({ quick: true })`** (.NET `Verify(quick: true)`) checks a plain file's sections by their checksums and
  envelopes without decompressing them: on a plain 2.3 MB file of 200,000 rows, 27 -> 3.6 ms in Node and 22 -> 4.5 ms
  in .NET (median of 5 runs). It leaves out the decompressed length in a compressed section's envelope, which no
  checksum covers; a query reading that section still finds a change there. Encrypted and shared files are checked in
  full either way.

  **`jazmin check <file>`** does the same from the command line (exit code 0 unchanged, 1 changed or damaged;
  `--quick` for the quick check, which says what it left out). No format change.
- **Batch writes and transactions (#275).** Each append flushes to disk twice, however few rows it has, so many small
  appends cost far more than one large one. `beginAppend(path, options)` collects `insert`, `upsert` and `delete`
  calls and writes them on `commit()` as one append: all or nothing, the file left byte for byte as it was if the
  commit fails; `rollback()` discards them, and nothing is locked until the commit. `openWriter(path, { maxDelay,
  maxRows })` merges many callers' calls into few appends (group commit): each call resolves with the result of the
  append that wrote it, a bad call fails alone, and the flushes to disk are awaited instead of blocking Node's event
  loop. Calls are written in call order, and the file ends up as running them one after another would; a call that
  one append can't write that way (a delete matching, or an upsert with the key of, a row an earlier call adds; in a
  table with masked columns, any delete after a call that adds rows) is refused by a transaction and starts a new
  append in the writer. **.NET:** `JazminFile.BeginAppend` (a disposable
  `JazminTransaction`; disposing without `Commit` rolls back) and `JazminFile.OpenWriter` (`JazminAppendWriter`:
  `InsertAsync` / `UpsertAsync` / `DeleteAsync` / `FlushAsync` / `DisposeAsync`, safe for concurrent callers). 100
  callers adding one row each to a 10,000-row file: one append each took 1,065 ms (median of 5 runs) in JavaScript and
  1,905 ms in .NET; through the writer 31 ms and 32 ms, in 1 and 2 appends (User Guide 17.7, `node
  bench/group-commit.mjs`). No format change: a batch is an ordinary append, byte for byte what `append()` writes for
  the same rows.
- **Readers kept open pick up new versions: `reader.changed()`, `reader.refresh()` and `JazminReaderCache` (#275, User
  Guide 20.10).** For dashboards, published views and one encrypted file per tenant. No format change.
  - **`changed()`** (.NET `Changed()`) says whether the file at the reader's path is no longer the version it opened:
    an append, a file `update()`, `compact()` or a key rotation replaced (a new file id), a copy of the file with
    another version put in its place (a backup restore, a sync tool; even of the same size), or a file that is gone. It
    opens the file and compares the file id, the size, the last 44 bytes and the header section's 16-byte envelope (its
    checksum); bytes left by an interrupted append are not a change. A file that grew is searched back for its trailer
    only through the bytes added since the last check, so a check while an append is being written, or after one was
    interrupted, stays cheap (64 MB left by an unfinished append, 5 runs: Node 91-104 -> 0.8-1.3 ms per
    `JazminReaderCache.open()`, .NET 37-47 -> 0.3-0.6 ms). On Windows a path missing while a file is replaced is tried
    again for about 100 ms.
  - **`refresh()`** (.NET `Refresh()`) returns a new reader of the new version, opened from the same path with the same
    options, or the same reader when nothing changed. The old reader keeps working until it is closed; a refresh that
    fails (key revoked or expired, file damaged) throws what `open()` would and leaves it untouched. A password file
    that was appended to reuses the key already derived from the password. Readers opened from bytes or a stream refuse
    both with `JazminValidationError` (.NET `JazminValidationException`); `openAsync` readers know their path.
  - **`new JazminReaderCache({ max })`** (.NET `new JazminReaderCache(max)`, thread-safe, `IDisposable`):
    `cache.open(path, options)` leases a reader (`lease.reader`, `lease.release()`, also `using`). An idle cached reader
    is checked with `changed()` and replaced when its file changed; a reader in use is never closed or replaced under
    its user (another request gets a reader of its own); the least recently used is closed first; an expired key is
    refused as `open()` refuses it. Entries are matched by path and an HMAC of key, password, unlock token, table and
    priority under a random secret of the cache. A reader whose lease opened a lock (`unlock()`) is closed when the
    lease is released, so the next request never sees what that lock opened. `clear()` and `close()` (.NET `Clear()`,
    `Dispose()`).
  - **Measured** (1,000 tenant files of 500 rows, each with its own key, one row looked up per request; 5 runs each,
    medians): **Node 24** 1.01 ms per request opening the file, 0.46 ms with the cache, which holds about 73 KB per
    reader (RSS 87 -> 196 MB); **.NET 10** 1.07 ms, 0.83 ms with the cache, about 55 KB per reader (working set 50 ->
    107 MB). Cached readers let go of their last decoded chunk and read buffers between requests (20 idle readers of
    200,000-row files: 0.2 MB instead of 6.4 MB in Node, 1.9 MB instead of 13.7 MB in .NET), and in .NET read without
    a 64 KB `FileStream` buffer. Opening a file per request is as fast as before (Node 1.02 ms, .NET 1.06 ms before this
    change, in the same runs).
- **Limits per key on what a key may send back (spec 7.9.1, #257).** A grant's `edit` (`columns`, `add`, `delete`)
  narrows the document's `package.edit` for that key: one shared document where a doctor may acknowledge a result and
  infection control may only add a note. `writeChanges` refuses what the key may not send ("Column 'ackAction' can't
  be changed with this key"), and the owner's `applyChanges` refuses it too, also from a change file made by hand and
  with `overwrite`. `reader.edit` is what this key may send now; `reader.access.edit` its own limit; the owner's
  `reader.access.grants[i].edit`. A limit can only narrow (writers refuse a wider one); a grant given again keeps it
  (`edit: null` removes it), and append, update, compaction and a new owner key carry it. **.NET:** `JazminGrant.Edit`
  (`JazminEditLimit`; `JazminEditLimit.None` removes one), `reader.Edit`, `Access.Edit` and `Access.Grants[i].Edit` /
  `EditLost` / `EditUnreadable`, with the same checks and messages; both libraries read and apply each other's files
  (`spec/fixtures/edit-limits`). **Browser reader and viewer:** `reader.edit`, `reader.access.edit` / `editLost` and
  `JazminBrowser.writeChanges` keep the key to its limit with the same messages; the web viewer gives a document
  `jazmin.edit` narrowed to what the key may change (so a page that draws its buttons from it offers only those), and its
  review dialog says so: "With your key you can change: ackNote. You can't add or delete rows."
  - **Older releases:** while a grant has a limit, the document's settings are stored as `package.editByKey` and the
    file names the writer feature `edit-limits`. Releases 1.0 to 1.7.2 still read the file with every key, but find
    no `edit`: their `applyChanges` refuses ("doesn't take changes") and their viewers offer no editing, so no older
    release applies a change beyond a limit. 1.7.x refuses to modify the file; a rewrite by 1.0 to 1.6.2 leaves a
    document that takes no changes, or keys that may send nothing until granted again (`editLost`). Checked against
    the published npm and NuGet 1.4.0, 1.6.2 and 1.7.2 (`compat-previous.mjs` and `compat-previous.cs`). Files without
    limits are written exactly as before.
- **Publisher signatures (spec 6.9): `verifyPublisher`** (.NET `JazminFile.VerifyPublisher`) checks who published a
  file, that it hasn't changed since, the facts signed with it and its document code, with the stored status, a
  revocation list or an online status answer (User Guide section 26). It reads the file's end and hashes the rest in
  1 MiB chunks. A certified result rests on the roots SmithSoft publishes, built into the official readers, so it
  can't be forged with a root of one's own; anyone can still sign with their own key, shown as signed by an unknown
  key. Both libraries give the results `spec/fixtures/publisher/expected.json` names for every test file.
  - **No roots in 1.8.0:** SmithSoft's roots are built in from 1.8.1. Until then every signed file shows as `signed`
    (by an unknown key, with no name), never `certified`, and a 1.8.0 library never shows `certified`: upgrade to 1.8.1
    for that. Nothing can be made to look certified in the meantime. Checking that a signed file hasn't changed since
    it was signed works now.
- **Publisher signatures in the browser reader:** `JazminBrowser.verifyPublisher(file, options)` in
  `jazmin-browser-publisher.js` (also in the full `jazmin-browser.js`; npm `…/browser/publisher`), with the libraries'
  results. A File or Blob is hashed in 1 MiB slices with the script's own SHA-256 (about 200 MB/s), never loaded whole.
  `js/scripts/publisher-test-build.mjs` makes a test build that trusts the test root instead, for tests and demos only;
  its results say `test: true` (User Guide 26.5).
- **The viewer shows who published a file** in a bar of its own (User Guide 26.6): Verified publisher or individual, the
  document code and, under Details, the certificate, time-stamp, co-signers, signed facts and revocation check;
  Withdrawn, Replaced, Signed (by an unknown key, no name) or Not valid with the reason. An encrypted file shows its
  publisher before the password and its facts after. A certified document is **sealed**: shown without the network.
  Embedded in another site's page, the viewer shows no name.
- **`jazmin verify <file>...`**: a file's publisher signature from the command line (User Guide 25 and 26.1): the
  status in plain words and, for a certified, withdrawn or replaced file, the publisher, the document's code and kind,
  the time-stamp, co-signers, the facts and how fresh the revocation check is (no name for a file signed by an unknown
  key). One line per file and a summary for several; `--json` prints the results; `--key`, `--password` (or
  `JAZMIN_KEY`, `JAZMIN_PASSWORD`) and `--revocation-list`. Exit code 0 only for `certified`, 1 for any other result,
  2 for a usage error. It trusts only the built-in roots: no option adds one.
- **`write()` with `regroup: true`** (.NET `JazminWriteOptions.Regroup`, #275): an access-controlled file whose rows
  arrive with partitions mixed is written with each partition's rows together, as `compact({ regroup: true })` does
  for an existing file. A chunk holds one partition, so 50,000 rows of 8 cities in random order made 43,835 one-row
  chunks: 11.9 MB written in 12-21 s with 422-467 MB peak memory in Node (3.2-3.4 s, 149-167 MB in .NET). With
  `regroup`: 0.46 MB in 16 chunks, 0.34-0.71 s and 96-136 MB (.NET 0.35-0.50 s, 69-81 MB), three runs each, from an
  array or a generator (User Guide 15.5). Rows are stored grouped by partition, each partition's rows in the order
  given, so row order and row numbers differ from the input. The writer holds back at most 65,536 rows or about 16 MB
  (as `chunkBytes` counts them), writing a partition once it fills a chunk and the largest ones at the limit; a row
  held keeps its own copy of its values. A `sortedBy` that doesn't start with the partition column is refused, as
  compaction refuses it. Off by default: files written without it are written as before. `writeAsync` and
  `JazminWriter` take it too; the browser writer doesn't write shared files, so it has nothing to regroup. The JS
  `reader.advise()` names it beside compaction for spread-out partitions. No format change: both libraries read
  either's files (`spec/fixtures/*-regrouped-access.jzm`).
- **Demo gallery:** `signatures.html`, eight signed files in a test build of the viewer, marked TEST.
- **Test files:** `spec/fixtures/publisher/signed-document.jzm`, a certified payslip with its page, whose package asks
  for a web font (the viewer's tests check it is shown without the network).

### Changed
- **Opening a file, and appending to it, no longer slow down as appends add up** (#275). A reader read every chunk
  directory (one more per append) when it opened a file; it now reads them when a query first needs them (JS and
  .NET), as the owner of a shared file already did. On an encrypted file of 200,000 rows with sorted and trigram
  indexes, after 400 one-row appends (Windows, median of 5 runs, before and after interleaved on a busy machine):
  open and close 34.4 -> 4.3 ms in JavaScript and 20.4 -> 2.5 ms in .NET (after 50 appends 5.7 -> 2.3 ms and 4.0 ->
  0.7 ms; without appends about 1 ms and 0.4 ms, unchanged); memory an open reader holds 1.9 -> 0.5 MB (JS, heap
  and buffers), allocated by one open 2.6 -> 0.6 MB (.NET); a one-row append 50 -> 25 ms in both (ranges 42-85 ->
  15-30 ms in JS, 40-95 -> 21-97 ms in .NET), its peak memory growth 7.0 -> 3.8 MB (JS) and its allocations 4.7 ->
  2.6 MB (.NET). **Still the same:** an append to a table with `sortedBy` or `sort` reads every directory, for the
  last row (after 400 appends 57 -> 44 ms in JS and 45 -> 41 ms in .NET, with overlapping ranges). A damaged chunk
  directory is now reported by the first query, with the same `JazminFormatError` / `JazminFormatException`, instead
  of by `open`. `explain({ analyze })` of a reader's first query counts the directories it reads (230 more bytes on
  `js-paged-key.jzm`); a count without a filter still reads only the header. An access key
  other than the owner's still reads its own directories when it opens the file. **The browser reader, and so the
  viewer, does the same** for files that aren't shared, with the same results from every read (find, query, count,
  columnArrays, estimate, explain, exports). On 200,000 encrypted rows after 1,000 one-row appends (the browser reader
  hosted in Node 24 on Windows; median of 7 rounds, each the median of 5 opens, before and after interleaved): open
  186 -> 7.5 ms (ranges 173-202 -> 7.2-8.6 ms), bytes read on opening 5.5 MB -> 9.7 KB, memory an open reader holds
  2.0 MB -> 0.22 MB; unencrypted, open 25 -> 6.9 ms. Opening and the first query together take as long as before
  (591 and 590 ms) and read the same bytes, which now include the directories. No format change.
- **.NET: writing a file with a trigram index takes less memory.** Each gram's row ids are kept as they are written
  (varint deltas, a byte or two each), as the JavaScript library already does, instead of a growing list of 8-byte
  numbers. Writing 200,000 rows with one trigram and two sorted indexes, median of 7 interleaved runs (range): peak
  working set 94.2 (93.5-100.3) -> 72.6 (72.3-72.8) MB, allocated 141.0 -> 98.3 MB, 1,110 (918-1,165) -> 1,062
  (1,022-1,104) ms. A shared write (partitioned, one grant) peaks at 101.3 -> 77.5 MB; compacting the file after 300
  appends at 113.7 -> 87.4 MB, and an update at 113.7 -> 90.7 MB, each allocating about 42 MB less, at the same speed.
  The files' data and index sections are byte for byte the same as before.
- **Filters allocate less as they check rows (JavaScript and the browser reader).** `and` and `or` are checked with
  plain loops instead of `every` and `some`, which made a function for every row checked. On a 200,000-row file, each
  call opening the file, median of 6 interleaved runs (range in brackets), memory allocated per call: a count with an
  indexed and an unindexed condition 9.13 [9.11-9.15] -> 4.93 [4.91-4.93] MB; a count of an `or` of conditions on every
  row 64.1 [64.0-64.5] -> 12.8 [12.7-12.8] MB, 69.1 [65.0-78.1] -> 59.0 [55.7-69.4] ms; a find over every row 41.4 [41.2-41.5] -> 34.1
  [34.0-34.3] MB; a lookup by index 0.80 [0.79-0.84] -> 0.68 [0.68-0.73] MB. The other times, and peak memory, stay
  within the runs' spread. The browser reader (run in Node) counts the `or` filter with 108.9 [104.8-109.1] -> 32.7
  [32.6-33.6] MB. The same rows are returned; no format change.
- **Applying a change file to a shared file of many keys is faster** when the sender isn't named (`keyId`): each key's
  submission key is now tried on the change file's header alone, the file read once, instead of opening the file with
  each key in turn. With 5,001 keys and the sender last: finding the sender took about 290 ms in JavaScript and about
  190 ms in .NET, now about 90 ms and 120 ms; a dry run of 10,000 changes about 580 to 485 ms (JS) and a median of 542
  to 488 ms (.NET). The same sender is found, and the same change files are refused.
- **The owner's list of grants is built once per reader** (`reader.access.grants`, `reader.Access.Grants`): applying
  and updating read it several times. With 5,000 grants a second read went from 13-35 ms to 0 ms in .NET and from 1.5-3.5
  ms to 0.2 ms in JavaScript (which still hands out new objects each time).
- **The browser reader and the viewer with a key spanning thousands of partitions (#258).** A browser answers each read
  of a File or Blob in another process, about half a millisecond each in Chrome however small, and the reader read
  each partition's directory, statistics and chunks one at a time. It now reads the sections it knows it needs (the
  partitions' directories on opening, their statistics, the chunks a count reads) together, in reads of up to 1 MiB,
  and decrypts up to 16 at a time; lookups and pages of rows read exactly as before. With 2,400 partitions (600,000
  rows grouped by customer) in Chrome: the first page 2.1-2.2 s -> 0.29-0.36 s, a filter counted 3.3-3.8 s -> 0.56-0.66 s,
  with the same memory held. No format change. `npm run bench:partitions` measures it (User Guide 9.13).
- **The JS writer keeps less memory per chunk of a shared file:** each chunk part's digest, kept until the file is
  finished, is now copied into Node's shared pool of small buffers instead of keeping a buffer of its own. Writing
  50,000 rows of 8 cities in random order (43,835 chunks of two parts), the heap held before `finish()` went from 59.4
  to 51.5 MB (about 95 bytes a digest) and the peak memory from 360-361 to 299-346 MB (five runs each, interleaved).
  The files are byte for byte the same.
  - **Then without an object per chunk:** what the writer keeps of each chunk until `finish()` writes the chunk
    directories (its place, row count, digests and statistics) is now kept in a few typed arrays, with the digests in
    one byte array and the statistics' bounds in another. A list or object column's leaf statistics are still objects.
    The same setup (43,744 chunks of two parts), seven runs each, interleaved, against the step above: the heap held
    before `finish()` went from 44.1 to 0.6 MB, with 6.4 to 21.2 MB held outside it (the arrays); the peak memory
    from 293-345 MB (median 335) to 251-273 MB (median 253); the time from 10.2-10.9 s to 8.3-8.9 s, of which
    `finish()` 0.48-0.52 s to 0.46-0.52 s. A plain write of 200,000 rows (49 chunks) and a regrouped write (16 chunks)
    stay as they were: 126-129 MB and 1.1-1.2 s, 95-97 MB and 0.34-0.42 s. The files are byte for byte the same.

## 1.7.7 - 2026-10-31 (file format 1.0)
A bug-fix patch for 1.7, as in 1.8.4.

- **JavaScript server PDF layout (#325):** `renderPdf` now applies the shown main page's `package.pages[].pdf` or
  recipient-visible directory page's `page.pdf`, above attachment layout settings and below script and caller
  overrides. Previously these stored page layouts were ignored. The final visible page after navigation determines
  the layout; invalid stored PDF settings fail with a contextual error. No file-format, key-access or action-policy
  changes; files without stored page layouts render as before.

## 1.7.6 - 2026-10-30 (file format 1.0)
A bug-fix patch for 1.7, as in 1.8.3.

- **Saved-shape check and grant order (#312):** when a shared file's saved shape used a column that a key could not
  see, the writer refused it or not depending on the order of the grants: a key that sees every column
  (`columns: '*'`) was checked first, and its result was reused for a key limited to the ordinary column group
  (`columns: ['*']`). Both libraries now check each kind of key separately. A reader never exposed a hidden column or
  listed an unusable shape; only the write-time check was wrong. Authoring code that passed only because of its grant
  order will now throw. No file-format change; files already written keep working.
- **Editable documents on a sorted table (#310):** `applyChanges` failed with "out of order for sortedBy" when a
  change edited any row but the last of a table with `sortedBy`, as an edit is an appended row. The refused append
  writes nothing; the change is now applied with a rewrite (`update`), in both libraries, so the table stays sorted
  and the conflict checks are unchanged. Rows that sort after the last row still append. The rewrite costs the file's
  size, not the change's (about 1.5 s for one row at 500,000 rows): for a large, often edited table, leave out
  `sortedBy` and give the key a `sorted` index instead, which an append keeps up to date. See
  docs/design/editable-documents.md.
- **Compatibility:** the same file format, no breaking change.

## 1.7.5 - 2026-10-28 (file format 1.0)
A bug-fix patch for 1.7, as in 1.8.2.

- **Browser access metadata:** the browser reader now exposes `access.visibleColumnGroups`, matching the JavaScript
  reader and the published type definitions. It lists only the column groups the current key can read. Before this, the
  browser reader left it out. No file-format change.
- **Compatibility:** the same file format, no breaking change.

## 1.7.4 - 2026-10-26 (file format 1.0)
A security patch for 1.7: the .NET library's guard against the Brotli decoder flaw (CVE-2026-111497), as in 1.8.1.
1.7.x has security fixes until 31 January 2027.

- **Compatibility:** the same file format, no breaking change. On .NET 10 before 10.0.14 (and .NET 11 previews before
  RC3) Brotli-compressed files are refused until the runtime is updated; deflate (the default) and uncompressed files
  are unaffected, as on an unfixed Node.js since 1.7.3.

### Security
- **.NET Brotli decoder and CVE-2026-111497:** Microsoft fixed the flaw in .NET 10.0.14 (SDK 10.0.114 or 10.0.403)
  and 11.0.0-rc.3 on 25 October 2026 ([advisory](https://github.com/dotnet/announcements/issues/494)). The .NET
  library now refuses Brotli-compressed sections before the decoder on an earlier runtime, .NET 11 previews before RC3
  included (told apart by the runtime's framework description, as each reports version 11.0.0), with a message that
  names 10.0.14. The Blazor sample uses the 10.0.14 packages. Update the deployed runtime before reading Brotli files;
  self-contained and NativeAOT apps are rebuilt with it.

## 1.7.3 - 2026-10-23 (file format 1.0)
A security patch for 1.7: a guard against the Node.js Brotli flaw (CVE-2026-111497). 1.7.x has security fixes until
31 January 2027; 1.8.0 has this guard too.

- **Compatibility:** the same file format, no breaking change. JavaScript now needs Node.js 22.23.4, 24.22.1 or
  26.12.1 or later (npm warns on others); on a release without the fix, Brotli-compressed sections are refused.

### Security
- **Brotli and CVE-2026-111497** (Node.js, October 2026: an out-of-bounds write in the Brotli decoder). A JAZMIN file
  from someone else can hold Brotli-compressed sections built to reach that flaw: a plain file, a change file, a
  submission, or a file encrypted with the sender's own key (encryption with a key you hold is checked before anything
  is decompressed, so others can't forge those). Node.js 22.23.4, 24.22.1 and 26.12.1 have the fix; 20.x and older,
  23.x and 25.x never will.
  - **The JavaScript library refuses to decompress Brotli on a Node.js release without the fix,** with a
    `JazminValidationError` that says to update. `JAZMIN_ALLOW_BROTLI=1` declares a build with the fix backported (some
    Linux distributions keep the version number). Files written with deflate or no compression, the default, are not
    affected. `package.json`'s `engines` now names the fixed releases, so npm warns on others.
  - **Both libraries refuse change files and submissions that use Brotli** (`applyChanges` / `ApplyChanges`,
    `fileSubmission` / `FileSubmission`), on every release, before anything is decompressed. People the owner doesn't
    control write these, and JAZMIN never writes them with Brotli (browsers can't), so nothing legitimate changes.
  - **Not affected:** the browser reader and the viewer, which don't decode Brotli.
  - **.NET:** the .NET runtime bundles the Brotli library too. No .NET advisory had been published by 23 October 2026,
    and the last .NET servicing update (13 October) came before the disclosure: apply the next one when it is out.
    Until then, avoid Brotli files from sources you don't trust (JAZMIN writes deflate unless asked otherwise); change
    files and submissions that use Brotli are already refused.
  - The other nine issues in the same Node.js release (TLS, DNS, keep-alive, `randomUUID`/`randomInt`, single
    executables, the Permission Model, ZipFile) don't touch the library: it makes no network connections and uses
    `randomBytes`. Applications using it should still update Node.js.

## 1.7.2 - 2026-10-20 (file format 1.0)
A security fix to `grantAccess()` in the JavaScript library, and a clearer error for a damaged owner key.

- **Compatibility:** the same file format, no breaking change. One change of behaviour, in `grantAccess()`: see below.

### Security
- **`grantAccess()` in the JavaScript library, every release from 1.0.0 to 1.7.1:** re-granting a key that already
  had a grant silently removed its expiry and its online (2FA) mode, so the key could open the file for longer, or
  without the key service, than the owner set. Only the file's owner can trigger it. The .NET library and the file
  format are not affected. Upgrade to 1.7.2; if you re-granted keys with an earlier release, check each grant's
  `expires` and `mode` in `reader.access.grants` (below). Severity: medium (CWE-281).

### Fixed
- **`grantAccess()` no longer widens a key it grants again** (JavaScript). Re-granting a key, for example to give it
  more rows, dropped what the call didn't give: a key that expired never expired, an online key (a key service, 2FA)
  became offline, and its label and file groups went. It now changes only what it is given and keeps the rest,
  including an online key's share, so tokens the key service issued still open it. A key not granted before gets every
  partition and column group unless given, as before. `update({ grant })` still replaces a grant whole. **If you
  re-granted keys with 1.7.1 or earlier,** check their expiry and mode in the owner's grants list
  (`reader.access.grants`) and set them again with `update({ grant })`. .NET's `GrantAccess` takes the whole
  `JazminGrant` and was not affected.
- **A shared file whose owner key isn't a point on the curve** now fails with the usual JAZMIN error ("the file's
  owner signature is invalid") in every library. It surfaced as the platform's own error: `TypeError` in Node, a
  WebCrypto `DataError` in the browser reader, and `PlatformNotSupportedException` in .NET on Windows.

## 1.7.1 - 2026-10-17 (file format 1.0)
Two fixes to the web viewer, and `estimate()` in the browser reader.

- **Compatibility:** the same file format, no breaking change. The .NET packages have no change beyond the version.

### Fixed
- **The viewer in the npm package was missing files:** `viewer/index.html` refers to its icons and app manifest, and
  registers `sw.js`, none of which npm 1.7.0 shipped. Served from `node_modules`, the tab icon and manifest failed to
  load and the viewer couldn't be installed or work offline. The package now has them (about 175 KB), and a test
  checks that it has every file the viewer refers to.
- **The viewer's page tabs after `jazmin.navigate()`:** a document page that went to another of the document's pages
  left the old tab highlighted (clicking it then did nothing) and kept the old page's table, buttons and network note.
  The viewer now shows that page as its tab. A sub-page that isn't a tab leaves the tabs as they are.

### Added
- **`estimate()` in the browser reader:** `await reader.estimate(filter, { offset })` says what a read will cost before
  it runs, with the same figures as the Node and .NET libraries (chunks, rows and bytes `find()` reads at most, and
  what `count()` reads). The demo gallery's "What will this read?" now asks the browser reader instead of figures
  saved when the site was built.

## 1.7.0 - 2026-10-16 (file format 1.0)
Long reads and rewrites say how far they have got and can be stopped, and a read's cost can be estimated before it
runs. Files can be read last row first and kept in orders that ignore case or compare numbers by value; very large
rewrites stay within a memory budget; and a page loads only the parts of the browser script it uses. In shared files,
stored files can be locked behind a password, a key service's 2FA, or both, and columns can be masked until a lock
opens, with the web viewer revealing one value at a time. A document can have several pages, shown as tabs, and can
say that it, or one of its pages, needs the internet.

- **Compatibility:** the same file format; every addition is optional, and 1.7 reads every earlier file. The
  published npm and NuGet 1.6.2 read a 1.7 file of each new kind as their users expect (other text orders, the new
  package settings, stored-file options, locked files, document pages, and masked columns for an access key and for
  the owner): a locked file is refused, and masked values are never shown. Releases 1.0 to 1.6 don't check writer
  features, so **don't append to a file with locked files with 1.0 to 1.6**: the locked files' keys would be lost
  (their update and compact fail safely). If they rewrite a file with masked columns, keys lose those columns (never
  getting them unmasked), and they leave out the newer settings they don't know (`keyService`, `online`, `pages`,
  `files`, `list`, actions by file group, the rest of a `sort` order); viewers of 1.0 to 1.6 show a document's entry
  page alone and list every file. Change such files with 1.7.
- **Speed and memory:** against the published 1.6.2 on 500,000 rows (each workload in its own process, the two
  versions taking turns; medians of 5 rounds, and 9 for any more than 10% apart): reading takes the same time and
  memory within noise in both libraries (open and count, a text search, a scan, every row, column arrays), and so do
  writing and, in JavaScript, updating (6% longer at most). In .NET the first update in a process takes about 200 ms
  longer (1,330 against 1,120 ms: more code to compile the first time it runs); later updates in the same process
  take the same time as 1.6.2 (548 to 592 against 567 to 600 ms).

### Added
- **Progress and Stop for long reads (JavaScript, #184).** `onProgress` (called after each chunk with `{ done, total,
  matches }`) and `signal` (an `AbortSignal`, checked before each chunk) on `count`, `find`, `findAsync`,
  `findBatchesAsync`, `columnArrays`, `explain({ analyze: true })` and the exports, as the browser reader has them.
  New `countAsync`, which gives the event loop a turn between chunks so a signal can stop it. Without the options,
  reads take the same time as 1.6.2. A stopped read throws an `AbortError`.
- **Progress and Stop for long reads (.NET, #184).** `JazminQueryOptions.Progress` (an `IProgress<JazminReadProgress>`:
  `Done`, `Total`, `Matches` after each chunk) and `JazminQueryOptions.CancellationToken` (checked before each chunk, so
  synchronous reads can be stopped too) for `Find`, `FindAsync` and `Explain(filter, true, options)`; `FindAsync`'s own
  token now also stops a read inside a batch. New overloads `Count(filter, progress, cancellationToken)` and
  `CountAsync(filter, progress, cancellationToken)`. Without them, reads take the same time as 1.6.2.
- **Progress and Stop for rewrites (JavaScript, #184).** `write()`, `update()` and `compact()` take `onProgress` and
  `signal`: they report `{ stage, done, total }` with the stages `sort` (rows put into a new sort order), `write` (rows
  written, after each chunk) and `indexes` (indexes built at the end). A stop leaves no file from `write()`, and the
  file as it was after `update()` or `compact()`, with no temporary file left.
- **Progress and Stop for rewrites (.NET, #184).** `JazminUpdate.Progress` and `JazminWriteOptions.Progress` (an
  `IProgress<JazminWriteProgress>`: `Stage` Sort, Write or Indexes, `Done`, `Total`), and a `CancellationToken` on both.
  New `JazminFile.Compact(path, JazminUpdate, regroup)` takes them for compacting. A stop leaves the file as it was after
  an update or compact; a writer created on a path deletes its file.
- **Estimates before a read (#185).** `reader.estimate(filter, { offset })` (.NET `reader.Estimate(filter, offset)`)
  says what a read would cost without reading a row, from chunk directories, statistics and indexes: the chunks, rows
  and stored bytes `find()` reads at most, and those `count()` reads (0 when indexes or statistics answer it). Both
  libraries give the same figures. `explain()` is unchanged.
- **Reading last first: `reverse: true` (#189, both libraries and the browser reader).** `find`, `rows`, `findAsync`,
  `findBatchesAsync`, exports, and the browser reader's `find` and `query` take `reverse: true` (.NET
  `JazminQueryOptions.Reverse`): the reader starts at the last chunk, so the newest rows of a file sorted by date come
  first as fast as the oldest, with any filter, index or key; `offset` and `limit` count from the end. Query APIs:
  `reverse()` (JS and the browser) and LINQ `Reverse()` (.NET) after the filters are read this way. On 1,000,000 rows,
  one account's newest 20 took 5.2 ms instead of 46.5 ms (count, then the last page). No format change.
- **Other text orders: ignoring case and accents, numbers by value (#189, both libraries; spec 6.7).** A key of a
  table's order can be `{ column, nocase, natural }` (`sortedBy` in JS; .NET `Sort` with `JazminSortKey`): `apple`,
  `Banana`, `Émile` with `nocase`, `A2` before `A10` with `natural`. Writers check rows against it; appends, updates
  (rows merged at their place, sort values set), compaction and re-sorts keep it. `reader.sort` / `Sort` gives it;
  `sortedBy` keeps the order's leading plain keys, so releases 1.0 to 1.6 read such files correctly (and drop the rest
  of the order if they append). Filters compare as before. Shared test vectors: `spec/fixtures/sort-orders.json`.
- **A smaller browser script: each page loads only what it uses (#187, TASKS P-26).** Besides the full
  `jazmin-browser.js` (unchanged for pages that load it), a core for reading files and JSON, CSV and XML exports
  (`jazmin-browser-core.js`, 184 KiB, 49 KiB gzipped: 57% of the full script's 321 KiB) and three add-ons loaded after it:
  `-shapes.js`, `-writer.js` and `-queries.js`. A call that needs an add-on that isn't loaded says which. They are built
  from `js/browser/src` by `js/scripts/build-browser.mjs`; npm exports `./browser/core`, `./browser/shapes`,
  `./browser/writer` and `./browser/queries`. The from-disk sample's pages load only what they use. **The viewer** loads
  the core and fetches the shapes and writer add-ons when first used; Save as HTML and `portableHtml` put them inline. A
  file with no saved shapes loads the core alone.
- **Stored files: `list: false`, and actions by file group (#188, both libraries, spec 6.8).** The action `list: false`
  keeps a stored file out of viewers' lists of files (one the document page uses, such as a script or a font; the page
  still loads it); the web viewer's Files tab leaves such files out. In access-controlled files a file can have its own
  actions for some of its groups (`groupActions` / `JazminFileInput.GroupActions`), for example downloads for one group
  and not another; a key that sees the file through several groups may do what any of them allows, and the owner sees
  each group's actions (`groupActions` / `JazminEmbeddedFile.GroupActions`). Update, compact and append keep them.
  Releases 1.0 to 1.6 read such files (ignoring `list`, taking the first group's actions); if they rewrite one, every
  group gets the first group's actions.
- **Locked stored files: a password, an unlock token from your key service, or both (#188, both libraries; spec 6.8.1).**
  In a shared file, `locks: { contracts: { password } | { online: true } | both }` and a file's `lock: 'contracts'`
  keep the file shut for a key that sees it until `reader.unlock('contracts', { password, unlockToken })`; `readFile`
  throws `JazminFileLockedError` before. `reader.locks` and `files[i].lock` say what is locked;
  `issueFileUnlockToken(path, owner, lockId)` gives a key service the `jzf1-` token. The owner key opens every lock;
  update, compact and append keep locks, and `locks` there adds, changes (a new password) or removes (`null`) them.
  Files that aren't shared refuse locks. .NET: `JazminWriteOptions.Locks`, `JazminFileInput.Lock`, `reader.Locks`,
  `reader.Unlock(id, password, unlockToken)`, `JazminEmbeddedFile.Lock`, `JazminFileLockedException`,
  `JazminFile.IssueFileUnlockToken`, and `Locks` on `JazminUpdate` / `JazminAppend`; files and tokens are the same in
  both libraries. `new JazminFileInput(path, new FileInfo(...)) { Lock = ..., GroupActions = ... }` gives a file read from
  disk the settings `FromFile` has no parameters for.
- **Key services for locks (#188, both libraries and the browser reader; spec 6.8.2).** `package.keyService` (.NET
  `JazminPackage.KeyService`) names the https service that gives out the tokens of a file's online locks, and a lock can
  name its own (`keyService` / `JazminLockOptions.KeyService`), for attachments locked for several providers. Readers give
  each lock's `keyService`; `listFileUnlockTokens` / `JazminFile.ListFileUnlockTokens` list a file's lock tokens for a
  service that stores them. Rewrites keep them; releases 1.0 to 1.6 drop `keyService` when they rewrite the settings.
- **Locked files in the browser and the web viewer (#188).** The browser reader lists locked files (`files()`, each
  with `lock`, and `locks()`) and opens them with `unlock(id, { password, unlockToken })`; reading one before throws
  `JazminFileLockedError`. The viewer's Files tab shows a locked file with a padlock and **Unlock…**, which asks for what
  the lock needs and refuses a wrong password or token; a document's page gets the file once it is unlocked (the viewer
  shows the document again), and a locked file no longer stops the document from showing.
- **The viewer signs in at a lock's key service (#188, spec 6.8.2).** For a lock whose file or lock names a key service,
  the viewer's **Unlock…** offers **Sign in at …**: the service opens in a window of its own, the person signs in and
  passes its 2FA there, and the service posts the token back; the viewer accepts it only from that service's origin and
  for the file and lock it asked about. The sample key service has the page (`GET /jazmin/unlock`), `POST /unlock-lock`
  and `POST /admin/locks`, and reads lock tokens from a tokens file (`locks`, from `ListFileUnlockTokens`) or with the
  owner key. A key service may be `http` on a loopback host (`localhost`, `127.0.0.1`, `[::1]`) for development.
- **Masked columns: shown masked until a password or 2FA (#190, both libraries; spec 7.6.8).** In a shared file a
  column's `mask: { lock, show, rows }` (.NET `JazminColumn.Mask`: `new JazminMask(lock) { Show =
  JazminMaskShow.KeepFormat(4), Rows = filter }`) keeps its values from keys granted it until `reader.unlock(lock, ...)`
  (the locks of stored files), which opens them in every table reader of the file. `reader.masked` (.NET
  `reader.Masked`) lists them with what they show (`<column>_shown`, made by a rule: the last characters, the first and
  last, the format kept, or a column the owner fills), for masking only some rows `<column>_unmasked`, and `at`, the
  column's place in `columns`. A masked column's shown and unmasked columns are in a column group of their own, granted
  only with it, so a key not granted the column sees nothing of it. A row's value is masked or unmasked by `rows` each
  time it is written. Update, compact and append keep the masks, and each library reads and changes the other's
  masked files. For the owner, `reader.locks` also lists locks only masked columns use, and `reader.masked` gives each
  one's `show` and `rows`, so tools can show and change them. `package.masks` (.NET `JazminPackage.Masks`,
  `JazminMaskView`) says how viewers show revealed values: one at a time or the column, for how long, masked again when
  the window is hidden or idle, and whether they may be exported (`export: false`).
- **Masks changed by an update (#190, spec 7.6.8).** `update(file, { masks: { column: { lock, show, rows } | null } })`
  (.NET `JazminUpdate.Masks`, and per table): mask a column for the keys that saw it, unmask one for the keys that had
  it masked (its made shown column and unmasked column fold back), or give it a new mask. No key gains access.
- **Exports give each masked column as one column (#190).** CSV, JSON and XML exports (`toCSV`/`exportFile`, the
  browser reader's, .NET `reader.ExportView` and `JazminJsonStream`) give a masked column as viewers show it: a row's
  unmasked value, else its value once unlocked, else what it shows. `revealMasked: false` (or a list of columns) keeps
  what values show even when unlocked; `masked: 'raw'` exports the columns as stored. `maskedView(reader, select,
  reveal)` does the same for tools that write rows themselves.
- **Masked columns in the browser reader and the web viewer (#190).** `reader.masked()` (with `at`), `locks()` and
  `unlock()` for masked columns, which builds every open table reader again with them. The viewer shows a masked column
  in its place with what it shows, Unlock… in its header, then Reveal one value at a time (or the column, if the file
  says so) with a countdown and Hide, masked again after the file's seconds (30 by default), when the window is hidden,
  or after 60 s without input; printing shows the masked text. Export still writes what values show unless **Include
  revealed values** is ticked in its menu (unticked by default, and never for a column with `export: false`); a shape
  that reads an unlocked masked column is refused unless it is ticked. A page around the viewer that passes
  `reportReveals: true` hears `jazmin:revealed` (column, lock, scope; never the value or row).
- **Document pages: several pages as tabs, and the document's own files (both libraries, the browser reader and the
  web viewer; spec 6.8).** `package.pages` (.NET `JazminPackage.Pages`, `JazminPage`) lists a document's pages in
  order, each with a `title` and optionally its own `online`, `table` (the table its queries read when they name
  none), `pdf` and `actions` (over its file's); `entry` is one of them (the first when left out). `package.files`
  (.NET `Files`) names the document's own files, paths or folders ending in `/`. In shared files a file's `page`
  (.NET `JazminFileInput.Page`) marks a page in its file groups' directories, so only their keys know of it
  (`files[i].page`, .NET `JazminEmbeddedFile.Page`). Writers check them with the same messages in both libraries;
  append, update and compact keep them, and follow renamed tables. The web viewer shows a tab per page, each with its
  own table, buttons and network note: offline, only a page that needs the network waits. Its Files tab leaves out
  the pages and the document's own files.
- **Documents that need the internet (#218, spec 6.8).** `package.online: 'required' | 'optional'` (.NET
  `JazminPackage.Online`, `JazminOnline`), with `allowedOrigins`. The web viewer says the document needs to be online;
  with `'required'`, offline, it shows a message instead of the document, and the document once back online.
- **A masked-columns demo in the gallery (#236).** The from-disk sample's `masked.html`: 40 staff with a bank account,
  an ID number, an email and directors' salaries masked; unlock with the demo password, reveal values one at a time,
  and export CSV and JSON masked and revealed side by side. Every demo page and sample now says what it shows and
  which feature it demonstrates; the quickstarts export a masked column both ways.
- **An online dashboard in the demo gallery (#218).** The from-disk sample's Documents page has a third document,
  `dashboard.jzm`: the Inter font from Google Fonts, Chart.js (an exact version, with its `integrity` hash) and icons
  from jsDelivr, with `online: 'required'`; without the charts it shows the figures as a table.

### Changed
- **Large rewrites in bounded memory (#186, both libraries).** Sorted indexes past 1,000,000 entries
  (`priority: 'memory'`) or 2,000,000 (`'balanced'`) write their sorted entries to temporary files, encrypted with a key
  made for them and never kept, and merge them into the index when the file is written; `'speed'` holds them all, as
  before. The index pages are byte for byte the same. A rewrite that changes the sort order now merges at most 256 sorted
  runs at once, making runs longer when there are more rows. On 25,000,000 rows (JavaScript), a new index on a text
  column peaked at 729 MB instead of 4,762 MB (`'memory'`), and a new sort order at 714 MB instead of 4,627 MB; in .NET
  at 515 MB instead of 4,730 MB, and 501 MB instead of 3,864 MB.
- **Writer features are checked (spec 12).** Append, update, compact and `rotateKey` refuse a file with a writer feature
  this library doesn't know, and `reader.writerFeatures` (.NET `WriterFeatures`) lists them; reading is unchanged. The
  first are `file-locks` and `masked-columns`.

### Fixed
- **Package settings in a file with no stored files are kept (both libraries).** Writers wrote the package settings
  only with stored files or saved shapes, so settings that make sense alone (`allowedOrigins` with `online`, or the
  1.7 `masks`) were dropped without a word. They are now written, appended and updated.
- **.NET, found by the long fuzz run:** a file whose package settings were damaged so that a setting had the wrong type
  (`allowedOrigins` holding `false`) made `reader.Package` throw an `InvalidOperationException` instead of reading.
  Settings of the wrong type are now left out, as with the other settings; the input is a damaged fixture.

## 1.6.2 - 2026-10-15 (file format 1.0)
A fix for sorted indexes on columns with millions of distinct values (JavaScript).

- **Compatibility:** the same file format, no API change. Index pages are byte-for-byte the same as 1.6.1 writes
  where 1.6.1 could write them. The .NET packages have no change beyond the version.
- **Fixed: a sorted index on a column with more than about 8 million distinct values (JavaScript).** When the values
  don't arrive in order (the rows are sorted by another column), the index builder keeps a lookup table of the values,
  and V8 refuses a `Map` more than 2²³ entries: writing or changing such a file stopped with "Map maximum
  size exceeded" (25,000,000 rows sorted by `id`, a sorted index on `name`). The builder now goes on in another `Map`
  when one is full; up to that size it is one `Map` as before. The same index pages, the same memory, no API change.
  .NET is not affected.

## 1.6.1 - 2026-10-15 (file format 1.0)
A fix for documents that edit a table other than the file's first, and a sample key service that never holds the
owner key.

- **Compatibility:** the same file format, no API change. Change files and files are unchanged.
- **Fixed: applying a change file to a shared file of several tables.** The sender's partitions and columns were
  checked against the file's first table instead of the table the document edits, so when that table wasn't first (or
  had another partition column or column groups), changes the sender was allowed to make were refused ("column … can't
  be changed by this sender", "the row is in partition …"). Both libraries (`applyChanges`, `JazminFile.ApplyChanges`);
  spec 7.9 says so. Change files and files are unchanged.
- **Samples:** the sample key service (`dotnet/samples/Jazmin.KeyService`) can run without the owner key: it reads
  the online grants' unlock tokens from a file listed on a trusted machine (`Jazmin__TokensFile`;
  `listUnlockTokens` / `JazminFile.ListUnlockTokens`), and lets the web pages in `Jazmin__AllowedOrigins` call it. The
  from-disk sample's new `two-factor.html` uses it: an authenticator app set up by QR code, the access key alone
  refused, the file opened with a code. No library change.

## 1.6.0 - 2026-10-14 (file format 1.0)
A file you already have can be changed in one rewrite that keeps everything else: its tables added, renamed or
removed, its indexes and sort order changed, links declared between its tables and checked against the rows, and a
value changed in every table that refers to it. `reader.storage()` says whether compacting would help, documents read
several tables, and the rules for filing records people send back are library API.

- **Compatibility:** the same file format. Links are names in the file's metadata (`jazmin.links`, spec 6.6), which
  1.0 to 1.5 read as metadata and keep when they append, update or compact. The published npm and NuGet 1.5.0 read
  files with links, added, renamed and re-keyed tables and a changed sort order exactly as 1.6 does, and npm 1.5.0
  reads all 46 interop fixtures as 1.6 does. 1.6 reads every earlier file.
- **Speed and memory:** against the published 1.5.0 on 300,000 rows (each workload in its own process, alternating;
  medians of 5 to 7 rounds), the same time and memory within noise: in Node writing, a lookup, a query, reading
  every row, JSON and CSV exports, a grouped shape, update and append; in .NET writing, a lookup, a LINQ query,
  reading every row, a JSON export, update and append.

### Added
- **Change rows in several tables in one rewrite, and set columns on the rows a filter matches** (`update()` /
  `compact()` `tables: { name: { insert, upsert, keyColumns, delete, set, where, indexes, sortedBy } }`, `set` and
  `where`; .NET `JazminUpdate.Tables` (`JazminTableChanges`), `Set`, `Where`, `JazminUpdateResult.Tables`): for example
  a client's key changed in every table that refers to it. Sorted tables stay sorted: a few rows whose sort column is
  set are found by the indexes and merged into place, at about the cost of a rewrite (20 rows of 1,000,000: 2.1–2.2 s
  and 241–249 MB, against 3.8–4.4 s and 322 MB through the full sort); many are re-sorted within the memory budget. A
  shared file's partition column can't be set. USER-GUIDE 23.7.
- **Links between tables** (`links` when writing or updating; `reader.links`, `reader.checkLinks()`, which also checks
  links given to it, `{ links }`; .NET `JazminWriteOptions.Links`, `JazminUpdate.Links`, `reader.Links`,
  `reader.CheckLinks(limit, links)`): declared once in the file's
  metadata (`jazmin.links`, names only; spec 6.6), checked when written (tables, columns, equal types), renamed with
  their tables, and checked against the rows: rows whose link finds nothing, rows with no value, and target values that
  repeat. Tables sorted by the link are walked side by side; 1,000,000 rows check in about 0.1 to 0.3 s. USER-GUIDE 23.6.
- **Add, remove and rename tables in an existing file** (`update()` / `compact()`: `addTables`, `removeTables`,
  `renameTables`; .NET `JazminUpdate.AddTables` with `JazminAddedTable`, `RemoveTables`, `RenameTables`): one rewrite
  that keeps everything else. An added table's rows are streamed (and sorted within the memory budget when it has
  `sortedBy`); in a shared file, a table with the same partition column is seen by each key for its own partitions.
  Saved shapes and the document's edits follow a rename, keep reading "the first table" by name, and a table they read
  can't be removed until they go too. USER-GUIDE 23.5.
- **Change an existing file's indexes and sort order** (`update()` and `compact()`: `indexes`, `sortedBy`; .NET
  `JazminUpdate.Indexes`, `SortedBy`): add, change or remove a column's sorted and text-search indexes, and give a
  table a new sort order (or none), in one rewrite that keeps everything else. A new sort order is applied within a
  memory budget (`sortRunRows`, by priority), through temporary files locked with a key made for them when the rows
  don't fit; rows with equal sort values keep their order. A column the file stops being sorted by gets a sorted index,
  so lookups on it stay fast. USER-GUIDE 16.1; `npm run bench:layout`.
- **`reader.storage()`** (.NET `reader.Storage()`): how a file's bytes are used, so a tool can tell whether compacting
  would help. It reports used and unused bytes (headers that appends replaced, embedded files replaced or removed, an
  interrupted append), deleted rows still stored (their bytes estimated), appends since the last full write, and per
  table the chunks, rows per chunk and index segments. It reads directories, never rows; shared files need the owner
  key. A file written in full measures 0 unused bytes, checked on every fixture of both libraries; the two libraries
  report the same numbers. USER-GUIDE 17.5; `npm run bench:storage`.
- **Documents read several tables:** a file's pages get `jazmin.tables` (each table's name, columns and row count) and
  `jazmin.table` (their own), and `jazmin.query` and `jazmin.count` take a `table` option, in the web viewer and in
  `renderPdf` / `renderImage`. A key's view holds in every table. In `renderPdf`, `filter` also limits each other
  table it fits; a table it doesn't fit is refused unless `tableFilters` gives it a filter (`null` reads it whole),
  so one client's statement can't show another client's rows. Additive: pages written for one table work as before.
  The from-disk demo's report reads each branch's target from its second table, on screen and in its PDF.
- **`fileSubmission()`** (.NET `JazminFile.FileSubmission`): the filing rules for records people send back (USER-GUIDE
  15.6) are now library API, in both libraries: the sender's grant and expiry, own partitions only, columns the
  sender may write, records sent again, and files checked by their first bytes and size, in one read and one append.
  A `dryRun` checks without writing; a batch that must not be filed throws `JazminSubmissionRejectedError` (.NET
  `JazminSubmissionRejectedException`) with the reason. The reference filing service (`js/examples/filing-service`)
  now calls it, with the same results and the same memory (about 6 MB for a 50-record change on a 100,000-row shared
  file); a filing takes 14–18 ms, as before, within about 1 ms.
- **`reader.readerFeatures`** (.NET `reader.ReaderFeatures`, the browser reader's `readerFeatures`): the reader
  features a file needs (spec 3.2), such as `index-deltas` (compact indexes) or `nested-columns`, so a tool can say
  which JAZMIN versions read it. `jazmin inspect` shows them too. Empty for files every 1.x release reads.
- **The owner's grant list gives each key's extra file groups** (`grants[i].files`, .NET `JazminGrantInfo.Files`), so a
  tool can change someone's grant without losing them: a new grant for a key replaces the old one whole, files included.

### Changed
- **Less memory for shared files with many chunks (JavaScript):** each chunk part's digest is no longer kept as an
  object of its own. A full count of a shared file with 250,000 chunks (every row a different partition) uses 151 MB
  instead of 233 MB, and takes 342 ms instead of 384 ms; other reads are within 4% (medians of 7 rounds, each in its
  own process, against the published 1.5.0).

### Fixed
- **.NET: `array.Contains(x.Column)` in LINQ on .NET 10.** C# 14, .NET 10's default, compiles it as
  `MemoryExtensions.Contains` over a span, which `AsQueryable<T>()` and `Query<T>()` refused with
  `NotSupportedException`. It is now read as `Enumerable.Contains` again: an `in` filter that indexes answer, for
  captured arrays and arrays written in the lambda alike. Lists and older C# versions were not affected.
- JavaScript: `update()` with `upsert` keyed on a decimal column failed ("Do not know how to serialize a BigInt").

## 1.5.0 - 2026-10-11 (file format 1.0)

A file can carry export shapes under names, and each key sees only the shapes it
can use; JavaScript queries can be written as arrow functions that the file's
indexes answer; and the browser reader and the viewer export, open files from
disk, and show a filter's first rows at once.

- **Files:** still format 1.0, with no new reader feature. Saved shapes are a
  new optional member of the file directories (spec 6.8; the shape language is
  now specified in spec 10.4). The published npm 1.4.0 reads all 46 interop
  fixtures exactly as 1.5 does, with every key, including the files with saved
  shapes written by both libraries (which NuGet 1.4.0 reads too), without the
  shapes; 1.5 reads 1.4's files.
- **Changed behaviour:**
  - 1.0 to 1.4 leave saved shapes out when they append to, update or compact a
    file. Rewrite such files with 1.5, or add the shapes again.
  - .NET `JazminWriter.Create` checks its options before it opens the file, and
    a writer refused after it opened its file removes it (both libraries); see
    Fixed.
- **Still deprecated, removed in 2.0:** getting a key's secret with
  `toString()` (use `export()`), and the reader's clock option.

### Added
- **Queries with arrow functions in JavaScript:** `from(reader).where((t) => t.city === 'Durban').select(…).toArray()`,
  LINQ-style, in Node and the browser (`await JazminBrowser.from(reader)…`). The where functions are read into filters
  the reader answers with its indexes, statistics and sort order, and only the columns the functions use are read;
  the functions still decide, so a function the library can't fully read gives the right rows, reading more of them.
  `select`, `orderBy` / `thenBy`, `skip` / `take`, `join`, `groupJoin`, `groupBy`, `count`, `sum`, `min`, `max`,
  `average`, `first`, `any`, and `explain()` (USER-GUIDE 8.4). The from-disk demo's queries across two tables use it.
- **A Blazor WebAssembly sample** ([dotnet/samples/Jazmin.Blazor](dotnet/samples/Jazmin.Blazor)): the .NET library
  in the browser, with no server. It makes a file of two tables and queries both with LINQ (lambda and query syntax:
  filters, a sub-query per client, joins, groups), each query shown as compiled. Unencrypted files only: .NET in the
  browser has no AES-GCM or ECDSA, which locked and shared files need.
- **A demo gallery** in the from-disk sample ([js/examples/from-disk](js/examples/from-disk)), opened by double-click
  with no server: **export shapes** (a chart's data from a saved shape in one call, the file's saved shapes as JSON,
  XML and JSON Schema, a shape lab that checks as you type), **several tables** (clients and their transactions linked
  by a saved shape), **documents** (a report that saves itself as a PDF in one click, with a small PDF writer stored in its file, and a task list that saves changes, shown in the viewer) and
  **one file, three people** (the same file opened with three access keys side by side). The statement and the
  1,000,000-row demo file carry saved shapes, which the viewer's Export menu lists. The several-tables demo also
  queries both tables in JavaScript, each query shown as it runs with the same query in C# LINQ.
- **The JAZMIN logo in the viewer and the demo:** the viewer's header shows the JAZMIN mark (2 KB, in its stylesheet,
  so saved copies of the viewer show it too); the from-disk demo's start page shows the logo, and its pages have the tab
  icon.
- **`JazminBrowser.scriptBytes(url)`:** the file inside a script (`portableScript`, `jazmin script`) as bytes, still
  locked, for example to hand it to the viewer in an iframe.
- **Export shapes saved in the file** (spec 6.8, a new optional member). A file can carry export shapes under names,
  with a description, the table each reads, and one marked as the default. Write them with `shapes` (JavaScript) or
  `JazminWriteOptions.Shapes` (.NET); change them with `addShapes` / `removeShapes` on update and append. Readers list
  them (`reader.shapes`, `reader.Shapes`, `await reader.shapes()` in the browser) and run one by name:
  `toJSON(reader, { shape: 'Monthly totals' })`, `JazminShape.FromFile(reader, "Monthly totals")`. Append, update,
  compaction and key rotation keep them. **In shared files each key sees only the shapes it can use:** a shape is saved
  for file groups (`groups`, as for embedded files), and every key that would see it must see every column it uses,
  or the write, or a later grant, is refused, naming the key and the column. The viewer lists a file's shapes under
  Export ▾ (JSON or XML, the default first) and can start its shape box from one; `jazmin inspect` lists them and
  `jazmin query --shape <name>` (or `--shape-file`) exports with one. Releases 1.0 to 1.4 read such files as before,
  without the shapes, and leave the shapes out when they append to, update or compact them (USER-GUIDE 21.7).
- **Exports in the browser and the viewer.** The browser reader writes JSON, CSV and XML: `JazminBrowser.toJSON` /
  `toCSV` / `toXML(reader, options)` give the same text as the libraries' exports (tested on every value type, nested
  columns, several tables, filters, a selection of columns, offset and limit, and each format's options), and
  `exportBlob(reader, format, options)` gives it as a Blob to save, with `{ signal, onProgress }` for long exports. The
  viewer's Export ▾ saves the rows the filter matches as CSV, JSON or XML, with progress and Stop; the from-disk
  sample's statement exports the transactions shown.
- **Export shapes in the browser and the viewer.** `JazminBrowser.toJSON` / `toXML` / `exportBlob` take `{ shape }` and
  give the libraries' output byte for byte (the golden shape cases, links between tables including a linked table too
  large to keep, the interop fixtures, the error messages), and `JazminBrowser.shapeSchema(reader, shape)` its JSON
  Schema; `{ maxLength }` stops a text export early, for previews. The viewer's Export ▾ → With a shape… checks a shape
  as it is typed, against the file's tables and the columns the key can see, previews it, shows its JSON Schema and
  exports it as JSON or XML. USER-GUIDE 21 shows a chart's data set made in one call.
- **The viewer shows a filter's first page at once, and counts the rest while the rows show.** Before, it showed
  nothing until it had counted every match: on a 500 MB file of 25,000,000 rows, `{ "amount": 88 }` (no index on
  amount) showed its rows after about 20 s; now they show after 0.4 s. While counting, the line above the rows gives the
  matches so far and how far it is, with Stop; then the total and how long the filter took. A page that takes a moment
  to find (few matches, or none) is searched under an overlay with the same progress and Stop (USER-GUIDE 24).
- **The page around the viewer can show a filter's rows:** `postMessage({ type: 'jazmin:filter', filter })` does what
  typing the filter in the viewer's Filter box does, once a file is open; only the page holding the viewer's iframe can
  send it (USER-GUIDE 24.4).
- **The from-disk sample is a demo** ([js/examples/from-disk](js/examples/from-disk)): realistic card transactions
  (`demo-data.mjs`); a statement page that opens by itself, with totals, spending by category and a search that says
  how long it took; a start page that asks for a file, then offers Try buttons for the demo file; and 1,000,000
  transactions, sorted by date and indexed on account, merchant (with text search), category and amount, which answer
  those filters in 10-80 ms, totals included, in the viewer (the text search 0.56 s). `make.mjs --rows` sets its size.
- **The browser reader reports progress and stops on request:** `count()`, `query()` and `find()` take
  `{ onProgress, signal }`. `onProgress({ done, total, matches })` is called after each chunk read; aborting the
  `AbortSignal` stops the read between chunks, rejecting with the signal's reason (an `AbortError`).
- **The viewer in your own page: your page can pass it the file.** A page that shows the viewer in an iframe, from a
  web server or from disk, can hand it a file the person chose there:
  `postMessage({ type: 'jazmin:open', file, name })`. The file stays on disk, and the viewer reads only the parts it
  needs. The page hears how the file opens (`jazmin:status`: `opened`, `locked` or `failed`) and nothing more: the key
  is typed in the viewer and the data stays there. Only the page holding the iframe can pass files: a document inside
  a file can't, and a viewer that isn't in a frame takes none (USER-GUIDE 24.4).
- **Opening files from disk, documented and measured** (USER-GUIDE 24.4, `npm run bench:viewer`): the viewer's folder
  opened as it is, the viewer in an iframe on your page, and your page passing the file. On a 201 MB file of
  10,000,000 rows, in Chrome, Edge and Firefox, each way opens it in 62-130 ms reading 0.07 MB, and finds one row by
  id in 59-81 ms reading 0.08 MB, with 19-35 MB of extra memory. The viewer tests (`npm run test:viewer`) open the
  viewer from disk and in a page, and pass it files from another site.
- **Small files from disk with no choosing: the file as a script.** A page opened from disk can't read a `.jzm` by its
  path, but it can load a script from any folder. `jazmin script file.jzm` (or `portableScript()` in Node,
  `JazminFile.PortableScript()` in .NET, which write the same text) makes the file into one, still encrypted, and the
  browser reader's `JazminBrowser.openScript(url, { password })` loads and opens it; a page can open several. The page
  holds the whole file in memory: best under about 20 MB (`npm run bench:viewer -- --script`: a 21 MB file opens in
  0.2-0.4 s and the page holds about 60-110 MB). Files over about 380 MB, which Chrome and Edge can't load as a script,
  are refused (USER-GUIDE 24.4).
- **A sample of both, from disk:** [js/examples/from-disk](js/examples/from-disk) builds a folder you can copy anywhere
  and double-click, with a page that opens a small statement with no choosing (`data.js` names it), a start page that
  asks for a file (Browse, or drop it) and then opens it in the viewer, and the viewer; its README explains how both
  work. The viewer tests build it and use both pages. The quickstart (step 18) and the .NET sample (step 20) make a file into a script.

### Fixed
- **A sorted index on text whose smallest value is the empty text (`''`) answers lookups.** Readers of every release
  (both libraries and the browser reader) refused to use such an index ("Index page has no first key"): its first
  page's first key, the empty text, is stored as no bytes, which they took for a missing key. The files were always
  written correctly; the readers now read them, so nothing needs writing again.
- **A file with one named table keeps the name when it is rewritten.** Update, compaction, a new owner key and
  `grantAccess` / `revokeAccess` wrote a file whose only table had a name (`tables: [{ name: 'clients', … }]`) back with
  an unnamed table, in both libraries: opening it with `{ table: 'clients' }` then failed. Its partition column and
  column groups were kept; now its name is too. Files already rewritten keep the unnamed table until written again
  with a name.
- **The viewer no longer says "Opening…" while a locked file waits for its key.** The message stayed at the bottom of
  the window once the key was asked for; now it clears, and the unlock form's Open button says "Opening…" while the
  key is tried.
- **`write()` (JavaScript) leaves no file behind when it can't finish one.** A file refused when it was finished, for
  example for package settings naming a file it doesn't store, stayed on disk unfinished; now it is removed, as it
  already was when a row was refused.
- **The viewer gives back an export's memory.** It kept the last file it saved (an export or a change file) until the
  next one, so a large export's memory stayed in use while the file was open. Now nothing keeps it once the download
  has had a minute to start: a minute after exporting 1,000,000 rows as JSON (121 MB) in Chrome, the browser used
  63–70 MB more than before the file was opened, not 187–192 MB. Exports take as long as before.
- **A writer refused for an option no longer empties the file or keeps it open.** `JazminWriter.Create` (.NET)
  opened the file before checking the options, so an option it refused (a key and a password, say) left an empty
  file, emptied a file already at that path, and kept the file open until garbage collection; trying again at once
  failed with "being used by another process". Now the options are checked first. In both libraries, a writer refused
  after the file is opened (a stored file given twice, say) now closes it and removes it, where it left an empty file
  open; an append refused that way leaves the file as it was, where it left the file's flags changed.

## 1.4.0 - 2026-10-09 (file format 1.0)

Lists and objects can be stored as columns of their fields, a file's document
can be printed and edited, and queries do less work: a text search reads only
the parts of its index it needs, a lookup decodes only the row it returns, and
Node writes an indexed file with half the memory.

- **Files:** still format 1.0, with one opt-in reader feature,
  `nested-columns`. Only files with nested columns need 1.4 to read: 1.0 to
  1.3 refuse them, naming the unknown column type. Every other file 1.4
  writes is read by 1.3.0, with the same tables, rows and embedded files
  (tested with the published npm and NuGet 1.3.0 on every interop variant,
  written by both libraries and the browser writer), and 1.4 reads theirs.
- **Changed behaviour:**
  - A file's new document settings (file `actions`, the page settings
    `package.pdf`, `package.edit`) are left out when 1.3 or older appends to
    the file, updates or compacts it. Rewrite such files with 1.4.
  - `explain()` may report `'scan'` for a text search where it reported
    `'index'`: when the word is in most rows, the reader scans. The rows are
    the same.
  - A query that reads a few rows of a chunk reads each column only as far as
    those rows, so damage further on in the chunk is not seen by that query.
    Reading every row still checks every value.
  - `{ "column": null }` (and `ne` null) filters work for json and binary
    columns; before, both libraries refused them.
- **Still deprecated, removed in 2.0:** getting a key's secret with
  `toString()` (use `export()`), and the reader's clock option.

### Added
- **Nested columns (opt-in): lists and objects stored as columns of their fields** instead of JSON text, in both
  libraries, the browser reader and writer, and the viewer. Each field is stored as a column is, and values are
  read back straight from the stored values.
  - **.NET:** `JazminSerializerSettings.NestedColumns`, or `[JazminNested]` per property, for lists, arrays and
    classes; `JazminColumn.ListOf` / `ObjectOf` for schemas written by hand (USER-GUIDE 6.2, sample 17).
  - **JavaScript:** `list` columns with an `item` and `object` columns with `fields` (USER-GUIDE 4.2, quickstart
    15). Values come back in the forms of their types (`Date`, `Buffer`, decimal text, `bigint`), with every field.
  - 5,000 companies with departments, employees and projects, compared with JSON columns:
    - .NET: file 4.03 -> 2.48 MB; writing 685 -> 330 ms, 413 -> 91 MB allocated; reading every company 1,615 ->
      435 ms, 345 -> 145 MB; a LINQ report over 6 nested fields 960 -> 466 ms, 390 -> 195 MB; one company by id
      0.58 -> 0.65 ms, 238 -> 207 KB.
    - Node.js: file 4.32 -> 2.64 MB; writing 1,327 -> 604 ms; reading every company 385 -> 227 ms (peak 584 ->
      504 MB); a report over 6 nested fields 495 -> 345 ms; one company by id 0.84 -> 0.97 ms (peak 88 -> 76 MB).
    - A lookup decodes only its row's part of each stream.
  - **File format:** a new reader feature, `nested-columns` (spec 5.4): `list` and `object` column types, stored
    with a new column encoding (5). Only files that use nested columns need it, and they need this release or
    later to read: versions 1.0 to 1.3 refuse them with an "unknown type" error (tested with the published 1.2.0
    packages). Files without nested columns are unchanged. Interop fixtures: each library reads the other's.
  - **.NET LINQ reads only the nested fields a query uses,** at any depth; the other fields' streams are passed over.
    The report above: 384 -> 312 ms, 195 -> 130 MB allocated. Objects returned whole, passed to a method, compared
    or grouped by are read whole.
  - A row whose nested value is bad deep inside is refused whole, with the value's place in the message
    (`Column 'lines[].qty': ...`); the rows before and after are written.
  - Untyped rows and JSON, CSV and XML output show nested values as JSON. Dates are written as `datetime` columns
    write them (with milliseconds), and floats that are not finite as `null` (rewriting a file keeps them).
  - **Fields can be added by appending** (spec 5.4, 11.2): new fields go at the end of an object, and rows written
    before read them as null. .NET's `JazminFile.Append` and `Update` add the new members of nested objects from
    their classes, or take grown definitions in `JazminAppend.Columns` / `JazminUpdate.Columns`; JavaScript's
    `append` takes them in `columns`. Removing, renaming or retyping fields needs the file written again. A .NET
    member the definition lacks is never left out silently.
  - **Filters on nested columns:** `any` and `all` on a list's items, `match` on an object's fields, to any depth
    (spec 9.2, USER-GUIDE 8.1), in both libraries and the browser reader. The conditions of one `any` apply to the
    same item; a null list or object matches nothing; an empty list fails `any` and passes `all`. .NET builds them
    with `JazminFilter.Any`, `All`, `Match` and `Itself`. Interop fixture `nested-filters.json`.
  - **A nested column a filter checks but the rows don't return is decoded with only the fields the filter reads,**
    in both libraries (`find` with a `select` without it, `count`). Node.js, 5,000 companies: the names of those
    with an employee of a given id 186 -> 35-40 ms, peak 197 -> 80 MB; counting those with employees hired after
    2020 162-176 -> 43-57 ms, peak 197 -> 88 MB. Checking an item no longer makes an array of its fields.
  - **Statistics of the fields inside nested columns** (spec 6.4, an optional addition that older readers ignore):
    min, max and counts of each field per chunk, so `any` and `match` skip chunks where no item can match, in both
    libraries (the browser writer writes them too). 5,000 companies, the names of those with an employee of a given
    id: Node.js 35-40 -> 4.4 ms, peak 80 -> 61 MB; .NET LINQ 13 -> 3 ms, 6 -> 1 MB allocated. They help when a
    field's values are grouped by chunk; files grow 0.4%, and writing takes no measurable longer.
  - **The browser reader (and the viewer) filter as the library does** (USER-GUIDE 24.2): the filter's columns first,
    nested ones with only the fields it reads when the rows don't return them; the returned columns only for chunks
    with matching rows, their text values only for those rows; and the statistics of nested fields to skip chunks. Its
    reads, chunks and decoded columns now equal the library's for nested filters too. 5,000 companies, the names of
    those with an employee of a given id: 411 -> 7 ms, peak 197 -> 66 MB; a nested filter whose values are in every
    chunk: 384 -> 183 ms, 199 -> 113 MB. 200,000 plain rows, 667 returned whole: 240 -> 160 ms, the same peak.
  - **.NET LINQ conditions on nested columns become those filters** (USER-GUIDE 8.3): `Any` and `All` with a
    lambda, `Contains` on a list of values, and member chains such as `o.Ship.City`. They're checked as chunks are
    decoded, with only the fields they and the query read. 5,000 companies: the names of those with an employee of
    a given id 25 -> 13 ms, 23 -> 6 MB allocated; the same companies returned whole 167 -> 91 ms, 143 -> 99 MB.
    Queries need no settings for this or for reading only the fields they use: the file says which columns are
    nested.
- **Print-ready documents** (USER-GUIDE 19.3, 19.4, 24.1):
  - **What viewers may do with each embedded file:** `actions: { open, save, print, pdf, image }`, set when the
    file is added (JS `files` / `addFiles`; .NET `JazminFileInput.Actions`), read back from `files` /
    `Files[i].Actions`, and kept by append, update and compaction. Each is allowed when left out. They steer
    viewers; they don't lock the file. The viewer hides Download for files with `save: false`.
  - **Page settings for PDFs:** `package.pdf` for the document and `actions.pdf` for one page (`format`,
    `landscape`, `margin`, `scale`, `printBackground`, `preferCSSPageSize`), checked when written. New optional
    JSON members (spec 6.8): releases 1.0-1.3 read such files and ignore them, but drop them when they rewrite
    the file.
  - **The document API:** `jazmin.mode` (`'view'`, or `'print'` when rendered), `jazmin.filter`,
    `jazmin.actions`, `jazmin.setActions()` and `jazmin.savePdf()`; `jazmin.print()` follows the actions.
  - **JavaScript:** `renderPdf({ filter })` renders one document per account (or any filter) from one file, with
    the page settings of the package, the page's file and the page itself, over `pdfDefaults` (a viewer's paper
    size); `checkPageSettings()` cleans settings a page asks for before they reach a browser; `renderImage()` makes
    a PNG or JPEG; `portableHtml()` makes the viewer's "Save as HTML" page without a browser.

- **Editable documents** (USER-GUIDE 19.5, spec 7.9): a template can let people change, add and delete rows
  (`package.edit`: the key columns, the columns a change may set, whether rows may be added or deleted).
  `writeChanges(reader, changes)` makes a change file with the values the person saw, sealed with a shared file's
  submission key (or the file's own key); `applyChanges(path, changeFile, { key })` applies it as the document allows
  changes now. In a shared file the sender is found by submission key and may change only its grant's partitions and
  columns. Rows changed since the sender's copy are held as conflicts (before, wanted, now) unless `overwrite: true`;
  `dryRun` shows what would happen. Readers also give `fileId` and, for an access key, `access.keyId`.
  - **In documents:** `jazmin.edit` and `jazmin.saveChanges({ update, add, delete })` (USER-GUIDE 24.1). The web
    viewer checks the changes, shows them and asks, then saves a change file; in a PDF there is nothing to save.
    The browser reader makes the same change files (`JazminBrowser.writeChanges`), and gives `fileId`,
    `appendCount` and `access.keyId`.
  - **.NET:** `JazminPackage.Edit` (`JazminEditSettings`), `JazminFile.WriteChanges(reader, JazminChanges)` and
    `JazminFile.ApplyChanges(path, change, JazminApplyChangesOptions)` with the same rules and results
    (`JazminChangesResult`: `Conflicts`, `Refused`); `JazminReader.FileId` and `Access.KeyId`. Change files are read
    across the libraries (fixtures `*-edit-key.jzm`, `*-edit-changes.jzm`).

- **A reference benchmark beside Parquet, Arrow IPC, SQLite and MessagePack** (USER-GUIDE 9.12), in Node.js
  (`js/bench/formats`) and .NET (`dotnet/bench/Jazmin.FormatBenchmarks`), kept apart from the libraries, with each
  operation's time and peak memory. JAZMIN makes the smallest files (with its indexes) and reads every row fastest.
  SQLite finds one row by id faster and with almost no memory, and Parquet and Arrow sum one column faster: those
  gaps, and what this release closed, are TASKS P-25. Counts are made as each library documents: `count()` in Node,
  `AsQueryable<T>().Count(predicate)` in .NET, with no object per matching row.

### Fixed
- **Filters:** `{ "column": null }` (and `{ "ne": null }`) works for json and binary columns too, as spec 9.1 says;
  both libraries refused it. .NET reads whole numbers in JSON filters as integers, so ids beyond 2^53 compare
  exactly, and compares numbers with `decimal` columns.

### Changed
- **.NET LINQ compiles a query's in-memory part once per shape,** and reuses it with each call's values (the rows
  read, captured variables, sub-queries). Before, `EnumerableQuery` compiled it on every call: a lookup that returns
  one field (`q.Where(c => c.Id == id).Select(c => c.Name)`) took 1.05 ms, now 0.34 ms, the time of a lookup that
  returns whole rows. Conditions checked in memory, and `reader.Query<T>(predicate)`, compile once too. A shape that
  can't be taken apart runs as before.
- **.NET: a query that reads one chunk decodes it at once,** without handing it to a background task: lookups, and
  the first chunk of a scan. Opening a file and reading one row by id: 0.70 -> 0.60 ms. A lookup that scans the one
  chunk its filter leaves still went to a task; it no longer does (TASKS P-25).
- **A query that needs only a few rows of a chunk decodes only their values** (TASKS P-25), in Node and the browser
  reader, when an index names few rows of a chunk or few of its rows match. The values between them are stepped over
  without being made, in every encoding.
  - Node, finding one customer by id among 200,000 (open -> row): 1.15 -> 0.70 ms once Node has optimised the code,
    2.7 -> 1.9 ms in USER-GUIDE 9.12, peak memory 1.6 -> 0.3 MB.
  - Node, one reader kept open: a scan matching 1 row in 70 takes 40 -> 30 ms, and one matching 1 row in 9 takes
    46 -> 36 ms.
  - The browser reader (the viewer) does this for the fewest rows (up to 1/32 of a chunk's; the library's limit is
    1/8): finding a row by id with an open file 1.8 -> 1.3-1.4 ms.
  - .NET reads each column only as far as the last row a query needs: the returned columns as far as the last
    matching row, and with index candidates the filter's columns as far as the last candidate. With the chunk decoded
    on the query's thread (above), finding one customer by id with LINQ (open -> object) takes 0.63 -> 0.49 ms once
    warm, and 1.15 -> 0.7-0.9 ms after 3 warm-up calls; `Find` returning every column 0.49 -> 0.37 ms. USER-GUIDE
    9.12: 1.6 -> 1.2 ms, peak memory 6.3 -> 0.7 MB.
- **Node: writing a file with indexes takes about half the memory** (TASKS P-25). Text indexes keep each gram's row
  ids as the bytes the file stores (differences as varints, about a byte each) instead of arrays of numbers, and
  sorted indexes keep later row ids only for keys that repeat. The files are byte for byte the same. Writing the
  benchmark's 200,000 customers with its 3 indexes: peak memory 196-205 -> 101-102 MB, 503-528 -> 417-446 ms;
  USER-GUIDE 9.12, where each measure runs in a process of its own: 181-185 -> 124 MB.
- **.NET: a text index is read into a pooled buffer,** given back when the reader is closed (TASKS P-25). Each
  query that opened a file and searched it allocated the index afresh: 2.6 MB for 200,000 rows, on the large-object
  heap, with a full collection every third query. A search for a rare word: 1.4-1.7 -> 1.0-1.2 ms, 3.1 -> 0.5 MB
  allocated, and no full collections. A common word (the index is read, then the rows scanned): 3.5-7 -> 1.6-2.8 ms
  more than a scan.
- **Text search with a trigram index is faster and uses less memory** (TASKS P-25), in both libraries and the browser
  reader. No file changes.
  - Only the row lists of the pieces a search uses are decoded, rarest first; before, the whole index was decoded
    on the first search.
  - When even the rarest piece of the text is in over a quarter of the rows a scan reads, spread across them, the
    reader scans instead (USER-GUIDE 9.8). Common text in rows that sit together still uses the index.
  - USER-GUIDE 9.12, `name contains 'Ndlovu'` (1 row in 8): Node 35.0 -> 16.6 ms and 34 -> 12 MB; .NET 20.2 ->
    17.6 ms and 49 -> 34 MB.
  - Rare text gains most. On the same customers, a name in no row: Node 12.7 -> 1.3 ms, .NET 6.8 -> 2.3 ms. On
    200,000 e-mail addresses in Node, a rare one 37 -> 5.3 ms (a scan: 26 ms), one in every row 94 -> 36 ms (a scan:
    35 ms).

## 1.3.0 - 2026-10-08 (file format 1.0)

Export shapes now nest rows from several tables of a file, and queries do far
less work for the same results. Filtered queries decode the columns they
return only for the rows that match. .NET LINQ reads only the columns a
query uses, reads sub-queries per row once, and reads JSON columns straight
into your types.

- **Files:** still format 1.0, with no new options. Versions 1.2.0 of both
  libraries read files written by 1.3.0, and 1.3.0 reads theirs (tested with
  the published packages).
- **Changed behaviour:**
  - .NET reports a JSON value that is not valid JSON when the value is read,
    not when its chunk is decoded. The exception types are the same as
    before.
  - `explain` with `analyze` counts only the filter's columns as decoded for
    a chunk without matching rows.
  - .NET LINQ holds a sub-query's table in memory while the query runs. It
    reads only the columns the query uses, and holds no table larger than
    the reader's priority allows.
- **Still deprecated, removed in 2.0:** getting a key's secret with
  `toString()` (use `export()`), and the reader's clock option.

### Added
- **Export shapes across tables: `$from`, `$on` and `$one`.** In a file with several tables, a list in a shape can
  take its rows from another table, linked to the row it is written for. One export then nests customers, their
  orders, each order's lines and each line's product (USER-GUIDE 21.6; design note section 7).
  - Only the columns the shape uses are read from each table. The export's filter picks the parents, and the links
    follow. A key sees only its partitions and columns, in every table.
  - **Fast when each linked table is sorted by its link:** it is read once, in step with its parents, holding one
    parent's rows. 100,000 customers, 1M orders and 2.5M lines (360 MB of JSON): .NET 4.5 s / 84 MB, Node 7.2 s /
    220 MB; one customer 0.17 s / 0.08 s.
  - **Otherwise,** small linked tables are kept by key (up to 10,000, 100,000 or 1,000,000 rows by priority), and
    larger ones are read per batch of parents (2,500, 10,000 or 20,000). The same export with orders and lines in
    time order takes 19 s / 238 MB in .NET and 27 s / 578 MB in Node.
  - No file format change.
- **Examples of LINQ across tables (.NET):** lambda and query syntax over each table's `AsQueryable<T>()`
  (USER-GUIDE 23.2, sample 15).

### Changed
- **Filtered queries decode less: the columns they return are decoded only for rows that match** (JS and .NET). A
  scan decodes the filter's columns first. It decodes the other columns only for chunks with matching rows, and makes
  their text, decimal, json and binary values only for those rows. 2.5M order lines, every column returned:
  - `order_id in` 2,000 ids: JS 774 -> 347 ms; .NET 344 -> 261 ms, 375 -> 132 MB allocated.
  - One product's lines (`sku` equal): JS 1.1 s -> 344 ms; .NET 369 -> 231 ms, 318 -> 130 MB allocated.
  - .NET checks the filter on the threads that decode ahead, and compares integers and dates as stored (no object
    per value), in `Count` too.
  - `explain` with `analyze`: `columnsDecoded` counts only the filter's columns for a chunk without matching rows.
- **.NET: json columns are read straight into typed members,** from their stored UTF-8, with no text or `JsonNode`
  in between. An untyped row still gives a `JsonNode`, made when the value is first read. A LINQ report over
  200,000 orders whose customer and items are `json` columns: 6.8 s -> 3.1 s, 1,629 -> 965 MB allocated. Read-ahead
  no longer holds whole chunks of `JsonNode` trees. Errors are as before: JSON that is not valid is a
  `JazminFormatException` (now when the value is read), and valid JSON that does not fit the member is a
  `JazminValidationException`.
- **.NET LINQ: sub-queries of other tables inside a lambda are read once,** instead of once per outer row.
  - When the condition pairs a member with a value of the outer row (`orders.Where(o => o.CustomerId == c.Id)`),
    the table is read once and kept by that member (a hash join). Other sub-queries run as LINQ to Objects over
    their rows, read once.
  - The first outer rows still run their own queries (with indexes), so a query for one customer reads no whole
    table. Tables over 1,000,000 rows (100,000 with priority `Memory`, 10,000,000 with `Speed`) keep a query per row.
  - Results are those of LINQ to Objects. 5,000 customers and 50,000 orders: the latest 5 orders of each customer
    with product and payment, 64 s / 9.9 GB -> 0.43 s / 56 MB; the same code over in-memory lists takes 2.1 s.
- **.NET LINQ reads only the columns a whole query uses.** `AsQueryable<T>()` now finds the members a query reads
  wherever it reads them: `Where`, `Select`, `SelectMany`, `GroupBy`, `Join` (also with another table), nested
  queries, anonymous objects and groups. Before, only queries ending in `Select` or an aggregate read fewer columns.
  Every column is still read when the rows may be used in ways the query doesn't show (returned, passed to a method,
  compared or sorted whole, cast, a computed property). 200,000 orders of 10 members, grouped by region with
  amounts summed: 1.1 s -> 0.25 s, 261 -> 57 MB allocated.
- **.NET: filters with `and` / `or` make no objects per row checked.** Each row used to create a lambda and its
  closure.
- **JS: export shapes are written 2-2.6 times faster, with less memory.** Each template is compiled once into a
  function per place in the output, so a list's rows cost one call each instead of work per value. The output is the
  same, byte for byte (a new test compares 30 exports recorded with 1.2.0).
  - 2.5M rows x 16 columns, one item per row: 30 s -> 11.3-13.1 s. Grouped by customer and order: 25.8 s ->
    10.5-13.6 s, peak memory 301 -> 214 MB.
  - 1M transactions for 10,000 clients, sorted by client: 2.8-3.0 s -> 1.9 s, peak memory 285 -> 147 MB.
- **Shapes over unsorted files: `priority: 'speed'` reads them in fewer passes.** Groups with nested lists are
  collected in batches, one pass over the file per batch: 100,000 rows by default, 1,000,000 with a reader opened
  with priority `speed`. 1M rows of 10,000 groups: JS 9.1 -> 4.0 s (559 MB peak), .NET 9.4 -> 5.3 s (381 MB).
  `memory` keeps the default: smaller batches saved little memory for several times the time.
- **.NET: grouping by one column builds no text per row,** so the export above went from 12.6 to 9.4 s.

### Fixed
- **Long `in` lists were slow: every row was compared with every listed value** (JS, the browser reader and .NET).
  20,000 values against 100,000 rows took 24 s in JS and 7.3 s in .NET. Rows are now checked against a hash set of
  the listed keys, and chunk statistics against the keys in order: the same count now takes 18 ms in JS, 44 ms in the
  browser reader and 36 ms in .NET.
  - **Also faster in .NET LINQ:** `ids.Contains(x.Id)` becomes an `in` condition.
  - **Same results:** decimals still compare by value (`7.5` equals `7.50`), -0 equals 0, and NaN and null in a list
    match nothing.

## 1.2.0 - 2026-10-08 (file format 1.0)

Choose memory or speed first, give a file (or a shared file) a new key without
rewriting it, query .NET files with LINQ the reader runs, and serve a file's
embedded files and documents from a server, with a new package for ASP.NET
Core. Typed and wide reads in .NET are several times faster.

- **Files:** still format 1.0. Version 1.1.0 reads and appends to files
  written by 1.2.0 (tested with the published package), except files written
  with the new, opt-in `compactIndexes`: those need 1.2.0 or later, and older
  readers refuse them, naming what they lack.
- **New package:** `Jazmin.AspNetCore` (NuGet), for ASP.NET Core endpoints.
- **Changed behaviour:** readers refuse a file whose own JSON repeats a name
  (neither library writes one); .NET `ToXml` declares UTF-8; new files with
  `sortedBy` have no index on their first sort column (see Fixed and Changed).
- **Still deprecated, removed in 2.0:** getting a key's secret with
  `toString()` (use `export()`), and the reader's clock option.

### Fixed
- **Viewer: a document's `jazmin.query(…, { orderBy })` sorted decimals as
  text.** `"99.00"` came after `"100.00"` in descending order, because
  decimals are exact strings. They are now compared by value, as the
  libraries compare them; other types sort as before.
- **Viewer: fonts, audio and video from a package's allowed origins were
  blocked.** A template could load scripts, styles, images and data from the
  origins its package settings allow (`allowedOrigins`), but not fonts or
  media: Google Fonts, for example, failed even with both of its origins
  listed. They now load from those origins, and still from no others.
  Packages without `allowedOrigins` are unchanged.
- **.NET: `Query<T>` with a condition gave wrong results on files that
  preserve references** (`PreserveReferencesHandling.Objects`). In those
  files a repeated object is stored once; later rows only refer to it and
  store no values of their own.
  - **Before:** the condition was checked against stored values, so rows
    that only referred to a matching object were missed (1 match instead
    of 3 in the test), and a referring row whose earlier row was filtered
    out failed with "A row refers to object ..., which no earlier row
    defines". `QueryAsync<T>` was affected too.
  - **Now:** for these files every row is read in order and the condition
    is checked on each object, as LINQ over the list does. Other files are
    unaffected.
- **JS: writes with Node heap options ran up to 20% slower in 1.1.0.** The
  fix for parallel writes under `node -e` gave the compression workers the
  process's Node options explicitly, and passed that way, heap options such
  as `--max-old-space-size` slowed them. Workers again inherit the options
  as they are, unless code given on the command line must be left out.
  - **With the guide's server options** (`--max-old-space-size=64
    --max-semi-space-size=2`), a wide write (200,000 rows x 300 columns)
    went back from 23.3 to 19.8 s; its peak memory is 123 MB again, as in
    1.0.0 (98 MB in 1.1.0).
  - **Without Node options:** no change.
- **JS: a column named `__proto__` is read as an ordinary field (#68).** In
  JavaScript, assigning to `__proto__` sets an object's prototype instead of
  adding a field.
  - **Before:** the column was missing from rows read (`rows`, `find`,
    `get`), from `columnArrays()`, and from CSV and XML imports; a CSV
    import with that header failed. A hostile file with a `json` column of
    that name could make its value each row's prototype, so rows seemed to
    have fields the file doesn't declare. No code ran, and nothing outside
    the row objects changed.
  - **Now:** that name becomes a field like any other, in the library and
    the browser reader. Other column names are unaffected, and reading is
    as fast as before.
  - **Not affected:** .NET.
- **Some damaged files failed with a .NET or JavaScript error instead of a
  JAZMIN error.** The first long fuzz run found three causes in .NET; one of
  them was in JS too. Each now fails with `JazminFormatException` /
  `JazminFormatError`, and `spec/fixtures/damaged/` holds files that showed
  them, so both test suites keep checking.
  - **A name repeated in one object of the reader's own JSON:** the
    metadata, column attributes, package settings, an embedded-file
    directory, a key slot or the owner directory. Neither library writes
    such JSON, so only damaged or hand-made files are affected.
    - **Before:** .NET threw `ArgumentException` when the object was first
      used; JS kept the last value, as `JSON.parse` does.
    - **Now:** both libraries and the browser reader reject the file, as
      the spec now says (section 2). `{"id":1,"id":2}` is rejected; the same
      name in different objects or at different levels is not.
    - **Cost:** checked once per file. A 177 KB owner directory (1,000
      grants) takes about 0.5 ms more to read in JS.
    - **Not checked:** values of `json` columns, your own data. Checking
      them would make them about 1.5 times slower to read in .NET.
  - **A dictionary column whose size didn't fit its stream:**
    `OverflowException` or `IndexOutOfRangeException` in .NET, `RangeError`
    in JS.
  - **.NET: an index directory whose offsets added up past the largest
    number:** `OverflowException`.
  - **Not affected:** files the libraries wrote, and the speed of reading
    them.
- **Security notes: what package scanners report (SECURITY.md).** Why the
  reader generates code (`new Function`), and why that is safe; the one
  environment variable the library reads; file access; and the one URL in
  the package, which is never fetched. A new test checks that column names
  built to break out of the generated code never run.
- **.NET: XML text from `ToXml` declares UTF-8.** `JazminConvert.ToXml` and
  `JazminShape.ToXml` declared `encoding="utf-16"`, the encoding of a .NET
  string in memory.
  - **Before:** saved as UTF-8, as `File.WriteAllText` and web responses
    save it, the file was refused by readers that trust the declaration,
    such as `XmlDocument.Load`.
  - **Now:** the text declares `utf-8`, as the JavaScript library's does.
  - **Unchanged:** the XML itself, and XML written to a stream or
    `TextWriter`, which declares that writer's encoding.

### Changed
- **.NET: JSON exports of wide tables are about 3 times faster.**
  `JazminConvert.ToJson` and `JsonFormat.Write` looked up every value by
  column name, one column after another; they now read a query's values by
  position. 200,000 rows x 300 columns: 24.4 s -> 7.4 s, with the same
  bytes and memory.
- **.NET: typed rows read only the columns their type maps.** `Query<T>`,
  `Rows<T>` and `AsQueryable<T>` decoded every column of the file, and built
  each object from a row of boxed values; they now decode the type's columns
  only and build objects straight from the decoded columns, as
  `DeserializeEnumerable` does. Same objects.
  - **200,000 rows x 300 columns, a type mapping 9:** every row 3.2-3.7 s
    -> 0.31 s; `Query<T>(condition).Count()` 3.3-3.9 s -> 0.38 s.
  - **500,000 rows, a type mapping every column:** 0.31-0.41 s -> 0.21 s,
    at the same memory.
- **.NET: reading a wide row's values by name is up to 5 times faster.**
  `row["name"]` (and `TryGetValue`, `ContainsKey`, `Get<T>`, `GetDecimal`)
  checked the row's column names one at a time. The rows of a query now
  share a name lookup, built the first time a value is read by name; rows of
  8 columns or fewer still check each name, which is faster for so few.
  - **200,000 rows x 300 columns, every value by name:** 15.1 s -> 3.1 s
    (by position: 2.6 s). Three values near the end of each row: 2.2-2.5 s
    -> 2.0 s, the time to walk the rows.
  - **Memory:** each row object is 8 bytes smaller; the lookup is one per
    query.
  - **Unchanged:** names match exactly, as before, and reading by position
    or into typed objects.
- **Files with `sortedBy` are smaller: no `sorted` index on the leading sort
  column.** Readers find that column's values from chunk statistics, and
  have never used such an index; the spec already said writers should not
  build it (6.7). Both writers now leave it out (TASKS P-13).
  - **Proposals benchmark** (200,000 transactions, sorted by time, four
    sorted indexes): the file is 8.0 MB instead of 9.2 MB, its indexes
    3.4 MB instead of 4.6 MB.
  - **Unchanged:** query results and bytes read (the benchmark's check
    passes); a `trigram` index on that column is still written.
  - **Compatible both ways:** 1.1.0 reads these files, and appends to them,
    with the same results, and these libraries append to files that still
    have the index (checked against the published 1.1.0).
  - **`reader.indexes`** no longer lists that index for new files.
- **JS: trigram indexes are built faster.** Grams of ASCII text are keyed as
  small integers, which V8 looks up fastest, and the builder remembers the
  grams of up to 4,096 values (a value seen again only adds its row): the
  index is byte for byte the same.
  - **Building alone, 200,000 values:** repeated names 70.7 -> 37.0 ms;
    unique e-mail addresses 122.6 -> 95.8 ms; text with non-ASCII
    characters 107.4 -> 93.0 ms.
  - **The benchmark's write with 3 indexes:** 354 -> 281 ms (2.08 -> 1.70
    times a write without indexes; TASKS P-5 aims for 1.5).
- **JS: writing decimals is faster.**
  Format 1.0 stores a decimal as a scale and an integer, and the writer
  worked each value out with BigInt arithmetic two or three times (its
  canonical text, its encoding, the chunk statistics): a write of 300 mixed
  columns became 41% slower. Decimals of up to 15 digits now take a path
  without BigInt that gives the same text, bytes and statistics (checked
  against the BigInt path on random values); longer ones keep it.
  - **Wide write** (200,000 rows × 300 columns): 18.5 -> 14.4 s. With
    1,000,000 rows: 69 s, against 81.8 s for `JSON.stringify`.
- **.NET: opening a file to read a few rows is about 1.5 times faster (#70).**
  On the benchmark, finding one record by id (open the file, look it up)
  went from about 2.0 to 1.4 ms, and from 2.0 to 1.3 ms encrypted.
  - **Why:** the code that turns a row into an object is compiled while the
    program runs. It was kept for one reader only, so every file opened
    compiled it again: most of a lookup's time, plus clean-up work later.
  - **Now:** it is reused by every reader of a file with the same columns
    (names, types and order). A file whose columns differ gets its own.
  - **Reading whole files:** each call saves one compile, and calls without
    settings no longer miss the cache (each made its own default settings).
  - **Unchanged:** each read still converts with its own settings, a reader
    reused for many lookups is as fast as before, and memory use is the same.
  - **Safer with threads:** the whole-file cache keeps a file's columns and
    their code in one record, so a reader on another thread can't pair one
    with the other.
- **Windows: `update()` and `compact()` work while readers have the file open
  (JS and .NET, TASKS W-1).** Before, they failed with "Windows does not
  allow replacing an open file".
  - **Now:** readers that have the file open keep reading the version they
    opened, as on Linux and macOS, and see the new one when they open the
    file again.
  - **How:** readers already open files so that they may be renamed. .NET
    replaces the file in one step (a POSIX-style rename), or where that isn't
    supported, in two: the open file is moved aside, the new version takes
    its place, and the old one is deleted. JS uses the two steps, since Node
    has no single-step way, so for an instant the file's name is missing.
  - **Still refused:** a program that holds the file without allowing it to
    be renamed (some editors and backup tools). The error now says so, and
    the file is left as it was.
- **`columnArrays()` is faster and leaner (JS and the browser reader).**
  Values go from the decoded columns straight into the arrays: no object per
  row, no `Date` per date, and a full read hands over each chunk's rows at
  once. One million rows, two columns:
  - **Node:** two number columns 170 -> 121 ms; a date and a number 218 ->
    135 ms, with peak memory 201 -> about 150 MB.
  - **Browser reader:** 790 -> 300 ms, and 930-990 -> 305 ms with a date
    (peak memory 241-272 -> about 170 MB).
- **Browser reader: integers are read with numbers, as the library reads
  them.** Every integer, length and count went through BigInt arithmetic.
  Reading every row of one million: 1.33-1.37 s -> 0.80 s, peak memory
  about 232 -> 164 MB. Values beyond ±2^53 are still BigInts.
- **.NET writer: less clean-up work per write.** Spare column buffers are
  kept in a queue instead of a `ConcurrentBag`, which held a `ThreadLocal`
  that was never disposed (one per partition, per write). About 3% on the
  write loop.

### Added
- **.NET: a new package, `Jazmin.AspNetCore`: `app.MapJazminFiles(pattern,
  resolver)` serves a file's embedded files from an ASP.NET Core endpoint.**
  The resolver picks the file and key per request (from route values and the
  user): only what that key can see is served (404 otherwise; 403 for a key
  that cannot open the file). Byte ranges, HEAD and 304s (ETags are the
  SHA-256) come from ASP.NET over a stream that decodes a block at a time;
  pages and SVG get the viewer's document policy and a sandbox. A separate
  package, so apps without ASP.NET keep a `Jazmin` without it.
- **JS: serving a file's embedded files, and its document as a PDF (TASKS
  F-3).**
  - **`serveFiles(reader, { prefix })`**, a Node request handler (http,
    Express), and **`createFileHandler(reader)`** for request interception:
    only the files the key can see, one byte range per request (from the
    blocks it falls in), ETags from each file's SHA-256, and pages and SVG
    served with the document's security policy and a sandbox, so a stored
    page cannot act as your site.
  - **`renderPdf({ file, key, browser })`** prints the file's document in a
    Playwright or Puppeteer browser you supply, with the viewer's
    `window.jazmin` API answered from the file: one template serves the
    viewer and PDFs (a test renders the viewer's test template and gets the
    same answers). Each document gets a browser context of its own and can
    reach only its files and allowed origins. About 0.3-0.5 s per PDF.
  - **The library still has no dependencies.** Its tests use
    `playwright-core` and `puppeteer-core` (development only, no browser
    download: the installed Chrome or Edge).
- **.NET: LINQ queries that run in the reader: `reader.AsQueryable<T>()`
  (TASKS J-2).** Write the query with the usual LINQ operators; the reader
  does as much of it as it can, and the rest runs in memory. Results are
  always those LINQ gives over a list.
  - **In the reader:** `Where` (and the condition of `Count`, `Any`,
    `First`, `Single`, `Last`) becomes a filter that uses indexes and chunk
    statistics, as in `Query<T>`; `Skip`/`Take` its offset and limit;
    `Count`/`LongCount`/`Any` are answered without building objects;
    `OrderBy`/`ThenBy` along the file's `sortedBy` columns cost nothing.
    A `Select`, or `Sum`/`Average`/`Min`/`Max` with a selector, reads only
    the columns it uses.
  - **200,000 rows x 300 columns, a type mapping 9 of them** (`Query<T>`
    1.1.0 with LINQ to Objects -> `AsQueryable`): a page at row 150,000
    2.5-2.7 s -> 0.05 s (63 -> 35 MB); `OrderBy(id).Take(10)` on a file
    sorted by id 3.5 s -> 0.05 s (100 -> 35 MB); `Count(condition)`
    3.3-3.9 s -> 0.25 s; a condition and two columns 3.6 s -> 0.35 s.
  - **Files that preserve references** (`PreserveReferencesHandling.Objects`)
    run the whole query in memory: their rows refer to earlier rows.
- **A new owner key for a shared file: `rotateOwnerKey()` /
  `JazminFile.RotateOwnerKey`**, for when the owner key may have leaked.
  - **Every access key is replaced:** each one carries a stamp of the owner
    key that issued it, and readers check it, so none can survive the
    change. Each new key opens exactly what the old one did: rows, columns,
    embedded files, label, expiry and mode. The result lists them with the
    id of the key each replaces, to hand out.
  - **Online keys need new unlock tokens,** issued with the new owner key.
    Expired grants are dropped.
  - **The file is rewritten** with fresh secrets. Neither the old owner key
    nor any old access key opens it afterwards.
  - **Checked across libraries:** each library reads the other's re-keyed
    shared file with the new keys, every key seeing what it saw before.
- **.NET: rows as a JSON stream or JSON tokens (TASKS J-3).** For code that
  already consumes JSON (user guide 11.2):
  - **`JazminJsonStream`:** a query's rows as UTF-8 JSON, written as it is
    read, for any System.Text.Json pipeline or an HTTP response. It gives
    the same bytes as `JazminConvert.ToJson`, holding about 64 KiB at a
    time.
  - **`JazminJsonReader`:** the same rows as tokens, one at a time, as
    Newtonsoft's `JsonReader` gives them (`Read`, `TokenType`, `Value`,
    `Depth`, `Path`), with no JSON text written or parsed. `json` columns
    come as nested tokens.
  - **200,000 rows x 300 columns** (1.3 GB of JSON): the stream 7.1 s at
    63 MB, the tokens 4.8 s at 62 MB.
  - **No new dependency:** Newtonsoft.Json is not needed.
- **Change a file's key or password: `rotateKey()` / `JazminFile.RotateKey`
  (TASKS S-2).** The file is encrypted again under a new key or password,
  and only the new one opens it: its master key, file id, salt and every
  section's key are new.
  - **Rows are not decoded:** each section is decrypted and encrypted again
    as it is stored, so the file keeps its layout. A 176 MB file of 200,000
    rows x 300 columns: 0.7 s at 138 MB in Node (a full rewrite: 33 s,
    about 450 MB), 0.7 s at 45 MB in .NET (14 s, 120 MB).
  - **Files with appends** are compacted first, so their earlier versions,
    still under the old key, are not kept.
  - **Keys and passwords can change places.**
  - **Shared (access-controlled) files:** see `rotateOwnerKey` below.
  - **Checked across libraries:** each library reads the files the other
    rotated, with the same rows and embedded files.
- **Compact indexes, opt-in: `compactIndexes` (.NET `CompactIndexes`).**
  Sorted indexes store each key as its difference from the previous one
  (text: only the part after what it shares with the previous key), and
  each entry's first row id the same way. Part of TASKS P-13.
  - **Smaller files:** 200,000 rows indexed on an id, a code and a date:
    1.8 MB instead of 4.5 MB. The time-sorted proposals benchmark file:
    7.0 MB instead of 8.0 MB (its indexes 2.4 MB instead of 3.4 MB).
  - **Lookups as fast or faster** (5-16% less time in Node, 4-14% in .NET):
    pages are cut where they would be without the option, so a lookup
    decodes as many entries, and there is less to read and decompress.
  - **A new format feature,** `index-deltas` (spec 8.1). Readers before 1.2
    refuse such files with a message that names it, so the option is off
    by default until 2.0. Appends keep a file's choice; `update` and
    `compact` keep it unless told otherwise.
  - **Checked across libraries:** fixtures written by each
    (`js-paged-compact.jzm`, `dotnet-paged-compact.jzm`) are read by the
    other and by the browser reader; the published 1.1.0 refuses them.
- **Choose memory or speed first: the `priority` setting.** `'memory'`,
  `'balanced'` (the default, as before) or `'speed'` (.NET:
  `JazminPriority`), on reads and writes, updates and appends, and .NET's
  `JazminSerializerSettings`. It sets how many threads work at once and how
  far a scan decodes ahead. The file written and the rows read are the same
  whichever is chosen, and an explicit `maxDegreeOfParallelism` still wins.
  Measured on 200,000 rows x 300 columns (user guide 20.4):
  - **`memory`:** everything on the calling thread. .NET queries of a few
    columns use 49 MB instead of 54 MB but take about 3 times as long; .NET
    writes 68 MB instead of 79 MB (11.2 s instead of 4.3 s); Node writes
    233 MB instead of 257 MB (19.6 s instead of 15.0 s).
  - **`speed`:** .NET reads decode up to 8 chunks ahead instead of 4, and up
    to 1,024 columns in flight instead of 128. Queries of a few columns:
    0.19 s instead of 0.27 s (65 MB instead of 54 MB). Reading every row of
    a 300-column table: 2.10 s instead of 2.29 s (95 MB instead of 60 MB).
    Writes are as balanced in both libraries, because more threads did not
    write faster.
  - **`speed` in Node reads:** scans decompress (and decrypt) the next
    chunks on worker threads while rows are built (TASKS P-4): up to 4, or
    2 when a scan decodes more than a quarter of the columns. Queries of 3
    columns: 0.24 s instead of 0.66 s (196 MB instead of 125 MB); reading
    every row: 4.34 s instead of 4.80 s (256 MB instead of 226 MB). Workers
    start from a scan's third chunk; files with one column group only.
- **Large XML files are imported without loading them (TASKS C-2):**
  `importXMLFile(path, target, options)` and `JazminConvert.FromXmlFile`, as
  CSV below.
  - **A 1 GB XML file (4.6 million rows):** .NET 11 s at 65 MB peak memory;
    Node 48 s at 86 MB (with the same flags). `fromXML` took 1.3 GB for a
    200 MB file.
  - **JavaScript:** a reader of the canonical XML shape that takes bytes a
    block at a time; `fromXML` uses it, and gives the same rows as before
    (checked against the previous parser on 50,000 random documents, whole
    and in pieces). Tags without attributes are read from the bytes.
  - **.NET:** `XmlFormat.ReadRows(XmlReader)`, which `Parse` uses. A file is
    read as UTF-8 (or as a byte order mark says): `ToXml` returns a string
    whose declaration says UTF-16, and a reader trusting it refuses the
    UTF-8 file such a string is usually saved as.
- **Large CSV files are imported without loading them (TASKS C-2):**
  `importCSVFile(path, target, options)` and `JazminConvert.FromCsvFile`.
  - **How:** the file is read twice, a block at a time: once to work out the
    column types (as `fromCSV` does), then to write the rows. With `columns`
    given, each value is read as its column's type (a CSV export imports back
    exactly) and the file is read once.
  - **A 1 GB CSV file (10 million rows):** .NET 14 s at 63 MB peak memory;
    Node 44 s at 92 MB (with `--max-old-space-size=64
    --max-semi-space-size=2`). `fromCSV` took 1.6 GB for a 200 MB file.
  - **Also:** `readCsvRecords(path)` / `CsvFormat.ReadRecords(reader)` give a
    file's records one at a time; `fromCSV` / `FromCsv` read the same records
    as before (checked against the previous parser on random input).
- **.NET profiling tools (`dotnet/profiling`).** `ProfDrive` runs one path
  at a time (lookup, lookup on a reused reader, read all, write) with no
  forced garbage collection between runs, so a CPU trace shows the library's
  own work; `analyze.js` summarizes a trace. The README explains how to
  record one.
- **The benchmark's `streaming` mode** says how to run it when no data file
  is given, instead of crashing.
- **User guide: GraphQL resolvers that decode only the fields a query asks
  for** (section 8.2), with totals from `count()` and pages after a known id.
  The example was checked with graphql-js: aliases, `__typename` and
  fragments (which read every column) give the right results.

## 1.1.0 - 2026-10-06 (file format 1.0)

People in the field can now send records back from a phone (#13), and the
owner of a shared file finds records without reading every person's part.
Queries read less, and appends to shared files stay fast with many people.

- **Upgrade if you write decimals from JavaScript:** 1.0.0 could damage
  decimals of more than about 20 digits (see Fixed).
- **Files:** still format 1.0. Version 1.0.0 opens files written by 1.1.0
  (tested with the published packages); the new owner-only parts are skipped.
- **Changed behaviour:** browsers refuse a shared file's master key (see
  Changed).
- **Deprecated, removed in 2.0:** getting a key's secret text with
  `toString()` (use `export()`), and the reader's clock option (see
  Deprecated).

### Fixed
- **JS: parallel writes hung in code run with `node -e` or `node -p`.**
  - **The bug:** worker threads take the process's Node options, so they ran
    the command-line code instead of their own file. That code wrote again
    and started more workers, until the writer gave up two minutes later
    with an error. Scripts in files were not affected.
  - **Now:** the workers get the process's options without the code given on
    the command line (`-e`, `-p`, `--eval`, `--print`, `--input-type`).
- **JS writer: long decimals could be written damaged (data loss).** A
  decimal's integer part is written as a variable-length number. For values
  with more than about 20 significant digits, the 1.0.0 JS writer could
  drop the end of it without any error.
  - **Statistics (from about 33 digits):** a chunk's min/max bounds could
    not be read, so a range query such as `{ d: { lt: '1000' } }` failed with
    "Unexpected end of data". The Node and browser readers were affected.
  - **The rows themselves (longer values):** depending on where a value fell
    in the write buffer, the stored data was damaged. A file with 80-digit
    decimals could not be read back ("Varint too long").
  - **Fix:** the writer makes room for the whole number. Values up to the
    format's 256-digit maximum are tested: rows, statistics, sorted indexes,
    filters, encryption, the browser reader, and .NET reading the files.
  - **Not affected:** the .NET writer and the readers.
  - **What to do:** open any file written with JS 1.0.0 that holds such
    decimals. If it reads, `compact()` it with this version, which writes its
    statistics again. If it doesn't, write it again from its source data.
- **Browser reader: NaN no longer matches filters on float columns.**
  - **The bug:** a row whose float value was `NaN` matched `eq`, `in`,
    `gte` and `lte` conditions on any value. `{ score: 5 }` returned it,
    and `count()` counted it. The library has never matched it.
  - **Now:** the browser reader compares as the library does. NaN matches
    no comparison except `ne`.
- **Parallel JS writes stop their worker threads gracefully.**
  - **The change:** a finished or aborted write used to terminate its
    compression workers straight away, sometimes mid-compression. Each worker
    now finishes what it was given and then ends; one that doesn't stop
    within 10 seconds is still terminated.
  - **Why:** forced termination is the likely cause of an intermittent Node 26
    crash on Windows in CI (`Assertion failed: init_done_ && "close before
    init"`). It didn't reproduce locally, so CI will confirm the fix.

### Changed
- **Appends to shared files no longer slow down with the number of people
  (JS and .NET).** A one-record append to a file with 1,000 partitions: JS
  57 -> 16 ms, .NET 41 -> 23 ms; with 100: JS 16 -> 12 ms, .NET 16 -> 14 ms.
  - **No chunk directories read:** an append read every partition's. It
    needs only the partition list, and, in a sorted table, the last chunk's
    partition, which the chunk map names.
  - **Each person's key handled once:** an append parsed every grant's key
    three or four times, checking its checksum and working out its id each
    time (two hashes). Keys from the owner directory, which the owner key
    authenticates, are parsed once without the checksum; a key's id and
    text are kept once worked out; ids are not needed at all when the
    append changes no grants.
  - **Partition ids worked out when needed:** each is a keyed hash, and an
    append rarely needs them all.
- **Owner lookups in shared files no longer read every partition (JS and
  .NET; a new optional part of the format, spec 7.6.5).** The file keeps a
  chunk map for the owner: which partition each chunk of records is in. An
  owner's index lookup reads only the partitions holding its records.
  - **Finding one record by id, 250,000 records:** 1,000 partitions, JS 49
    -> 2.0 ms and .NET 28 -> 2.7 ms; 100 partitions, JS 4.9 -> 1.7 ms and
    .NET 5.0 -> 3.1 ms. `get(rowId)` uses the map too.
  - **The map is written whole by a full write or compaction.** An append
    writes only the chunks appended since, so a batch grows the file by a
    few hundred bytes, not the whole map.
  - **Only the owner reads it** (it reveals every partition's size). Readers
    check the chunk directories against it, and read every partition when
    they differ.
  - **Older files** get a map at their next compaction or full rewrite;
    until then they read as before. Readers that don't know the map ignore
    it.
  - **Lookups the index answers** were limited to index lookups of under
    8 KB. The limit now grows with the number of partitions (8 KB each),
    since the alternative reads a section per partition: an id lookup in a
    large file now skips every partition's statistics, as intended.
- **Faster owner lookups and appends in shared files (JS and .NET).**
  - **Lookups through a small index match** (an id, a few values) no longer
    read the statistics of every partition: the index already narrows the
    rows to check. With 100 partitions, finding one record by id read 218
    sections in JS; it now reads 12 times from disk.
  - **Appends work out their result** (row, append and deleted-row counts)
    instead of opening the file again. A one-record append to a shared file
    with 100 partitions: JS 15.6 -> 13.3 ms, .NET 15.9 -> 14.4 ms.
  - **JS reads an owner's many small catalog sections in a few reads**
    (chunk directories, statistics: one per partition), when there are 16 or
    more close together.
  - The filing service files a batch in about 30 ms, down from about 40.
- **Faster, leaner index building for rows that arrive almost in order (JS and
  .NET).** Sorted indexes are built from ascending runs, merged when the
  index is written. Before, one row out of order switched the builder to a
  lookup table of every key. Compaction that regroups partitions, and
  appends after the rest, are the common cases.
  - **.NET:** compacting a 250,000-record shared file peaks at 68 MB
    instead of 81 MB, and takes 680 ms instead of 739 ms.
  - **Unchanged:** keys in no particular order still use the table; the
    index bytes are identical (checked against the reference builder).
- **Fewer disk writes (JS):** sections up to 256 KB are written in batches of
  up to 1 MB, instead of up to 8 KB in batches of 64 KB. Each write is a
  system call, slow with real-time scanning on Windows. Compacting a
  250,000-record shared file went from about 600 to 565 ms.
- **The filing service compacts on one thread:** in a shared file, 2 worker
  threads made compaction about 5% faster for about 35 MB more.
- **The filing benchmark measures memory on one run.** It measured the peak
  over six runs in one process, so it reported 318 MB for a compaction that
  peaks at 148 MB (115 MB on one thread).
- **Browsers refuse a shared file's master key (#13).** The viewer and the
  browser reader no longer open an access-controlled file with its master
  (owner) key.
  - **The message:** it says to use an access key, and how to create a
    full-read one (`grantAccess(file, owner, key, { rows: '*', columns: '*' })`).
  - **The viewer** also clears the key box after refusing, so the master key
    isn't left in the page.
  - **Unchanged:** one-key and password files open as before. The Node and
    .NET libraries still take master keys, on servers and in tools.
  - **Breaking:** pages that opened shared files with the master key must
    switch to an access key. See `docs/design/browser-writer.md`.
- **Writing indexes is faster (TASKS P-5).** On the benchmark, a write with
  3 indexes went from 164 to 94 ms in .NET, now faster than Newtonsoft's
  103 ms, and from 343 to 309 ms in Node.
  - **Sorted index builder:** no list per key, and no lookups while keys
    arrive in order (ids, a sorted column). In .NET its entries stay off the
    large object heap, which had forced a full garbage collection on every
    write with a unique-key index.
  - **.NET:** index pages are compressed in parallel.
  - **Output:** index pages are byte-for-byte the same as before.
- **`count()` reads as little as it can (#16),** in both libraries and the
  browser reader (USER-GUIDE §9.10).
  - **From an index alone:** when sorted indexes answer the filter exactly
    (one condition, or a range on one column), no rows are read.
  - **Whole chunks:** chunks whose statistics prove every row matches are
    counted by their row counts, without being read.
  - **Fewer columns:** elsewhere only the filter's columns are decoded.
    Before, `count()` ran a full `find()`.
  - **Measured:** 12 monthly counts over a year went from 5,771 KB read in
    104 ms to 1,062 KB in 15 ms, and one account's count in a time-sorted
    file from 4,766 KB in 81 ms to 57 KB in 1.2 ms.
  - **Also:** the last decoded chunk is reused by the next query whenever it
    holds the columns that query needs. Before, reuse needed the exact same
    column set.
- **Paging reads only what the page needs (#8).** Chunks wholly before the
  `offset` are counted by their row counts instead of being read and decoded
  (USER-GUIDE §9.7).
  - **When:** with no filter; when chunk statistics prove every row matches;
    or, in access-controlled files, when the filter names one partition.
  - **Measured:** a deep page went from 3,563 KB to 97 KB read (59 ms to
    1.7 ms), and the newest 50 rows from 4,709 KB to 82 KB.
  - **Limits:** a page that ends on a chunk boundary no longer reads the next
    chunk.
  - **.NET:** it no longer reads chunks ahead of a limited query's need. A
    filtered, limited query reads ahead gradually.
  - **Browser reader:** it pages without a filter the same way, and `query()`
    without a filter returns `total` from the row count.

- **The browser reader plans queries like the library (#10).**
  - **What it uses:** chunk statistics, binary search on the leading sort
    column, offsets that skip whole chunks, and sorted and trigram indexes (in
    files that aren't access-controlled), with the same cost rules.
  - **Measured:** a lookup by id in a 9.7 MB file went from reading the whole
    file (4,895 KB, 303 ms) to 150 KB (14 ms), and the last account's page
    went from 4,895 KB to 85 KB. That's the same as Node.
  - **API:** `query(filter, { total: false })` reads only the page. `count()`
    counts chunks whose every row matches without reading them.
    `explain(filter, { analyze: true })` reports what a query read, as in the
    library. Only the filter's and selected columns are decoded.
  - **Alignment:** `{ eq: null }` / `{ ne: null }` mean "is null" / "is not
    null", as in the libraries. An unknown `select` column is an error.
  - **Viewer:** template queries no longer count every match to page.
- **Query planning (#7):** queries choose between indexes and a scan by what
  each reads (USER-GUIDE §9.8).
  - **One lookup per column:** range conditions on one column make one bounded
    index lookup, instead of one lookup per bound.
  - **Index only when cheaper:** an index lookup is made only when it reads
    less than scanning the chunks the filter leaves. Its cost is estimated from
    the index directory before any page is read, and lookups up to 8 KB are
    always made. Text-search indexes load only when used.
  - **Index results narrow the scan:** only the chunks a scan would read are
    read, and only the candidate rows in them are checked, with the scan's
    column decoding.
  - **Measured:** a keyset page within an account went from 3,785 KB / 109 ms
    to 102 KB / 2.2 ms (.NET: 99 to 2.3 ms). One day across all accounts went
    from 7,467 KB / 206 ms to 4,938 KB / 70 ms (.NET: 148 to 32 ms).
  - **.NET main benchmark:** a lookup by id went from 3.7 to 2.1 ms, and an
    indexed filter from 40 to 12 ms, allocating 1.1 MB instead of 2.5 MB.
- **Only the columns a query uses are decoded (#11).**
  - **Now everywhere:** index lookups and access-controlled reads now decode
    only the columns the filter uses and those `select` returns, as scans
    already did. In access-controlled files, a column group none of whose
    columns is needed is not read at all.
  - **No rows built up front:** in JS, a decoded chunk is kept as columns, and
    rows are built only for the rows a query looks at. That saves time, and the
    memory of a decoded chunk.
  - **Measured, one column through an index:** JS 75.6 to 33.7 ms; .NET 66.3
    to 29.3 ms.
  - **Measured, one column of an access-controlled file:** JS 128 to 70 ms;
    .NET 95 to 71 ms. The rest of that time is decrypting and decompressing
    each chunk part, which holds every column (#23 would split them).

### Added
- **A reference filing service (#13),** in `js/examples/filing-service`.
  - **`fileBatch()`** files the records a phone sends back into the shared
    file.
    - **Refused:** unknown or revoked keys; batches that don't open
      with the sender's submission key; columns the shared file doesn't have, or
      has with another type; rows for another person's partition.
    - **Records sent again (#55):** a row whose id is already filed
      changes the filed record; the last to arrive wins. Allowed for anyone
      whose grant covers the record's partition. A change can't move a record
      to another partition. Only non-empty values change a field, so a phone
      sends just what changed. A row that changes nothing (a batch sent
      twice) counts as a duplicate.
    - **Columns:** a sender writes only the columns its grant covers, in new
      records too. Columns the shared file doesn't have are ignored, not
      rejected; the result names them (`ignoredColumns`).
    - **One read per batch:** the shared file is opened once for the grant,
      the records and the files (about 2 ms faster per batch). A record keeps, adds or drops files through its list; files
      no record lists any more are removed. `onDuplicate: 'skip'` keeps the
      first version instead.
    - **Keys that expire:** a batch is filed only if it was written (by the
      phone's clock) and received (by the server's clock, `receivedAt`)
      before the expiry. The first write after the expiry removes the grant,
      so the README shows filing each upload as it arrives. The inbox runner
      takes each batch's arrival time from its file's modified time.
    - **Files with records:** each row lists its files (photos, PDFs) in an
      `attachments` column. Refused: files a row lists that the batch doesn't
      hold, files no row lists, files whose first bytes aren't PDF, JPEG, PNG
      or WebP, and files over 10 MB (50 MB per batch). Each file is stored at
      `attachments/<key id>/<sha256>.<ext>`, for the keys that see the row's
      partition, and the row's list becomes `[{ path, name, type, size }]`.
  - **A benchmark, `npm run bench:filing`:** filing costs about 40 ms per
    batch at 10,000 to 250,000 records (the README has the figures).
  - **`inbox.mjs`** files every batch in a folder on a schedule, then compacts
    and regroups.
  - **The owner key** comes from a secret, never a page or a phone.
- **Writing files in the browser (#13).** `JazminBrowser.createWriter(options)`
  and `JazminBrowser.write(rows, options)` write files with one key, a
  password or no key, and return a `Blob` (USER-GUIDE §24.3). They're made for
  sending records back: records captured on a phone and sent to the owner
  later.
  - **What it uses:** only the browser's own encryption, randomness and
    compression, and no other code.
  - **The same file as the library:** given the same rows, options and random
    bytes, it writes exactly the library's bytes. Tests check this with and
    without a key or password, and with and without compression.
  - **Embedded files:** `writer.addFile({ path, content })` or the `files`
    option, with a `File`, `Blob`, bytes or text. Several files per record,
    and identical content stored once.
  - **Read by both libraries:** the new fixtures `browser-plain.jzm`,
    `browser-key.jzm`, `browser-password.jzm` and `browser-files-key.jzm` are
    read in the Node and .NET interop tests. The viewer CI jobs write a file
    with two attachments in each browser, which the library then reads.
  - **Refused:** shared files (their master key stays off web pages),
    indexes, several tables, viewer package settings, `sortedBy` and Brotli.
- **Which columns each column group holds: `access.groupColumns`** (owner
  only; .NET `Access.GroupColumns`). The filing service uses it to keep the
  columns a sender can't see when they change a record.
- **When a file was written: `reader.writtenAt`** (.NET `WrittenAt`, and in
  the browser reader). It is the last append or, without one, when the file
  was written, by the writer's clock. The filing service uses it to refuse
  batches written after a key expired.
- **Submission keys (#13, spec 7.8).** A person sends records back to the
  owner in a small file locked with their submission key.
  - **Where the key comes from:** the writer seals it into that person's key
    slot of the shared file. So a file locked with it shows the sender opened
    the shared file with their access key; a leaked access key alone isn't
    enough. The owner derives the same key.
  - **JavaScript:** `reader.submissionKey`, `ownerKey.submissionKey(keyId)`,
    and `accessKeyOf(path, ownerKey, keyId)` to check a sender's grant.
  - **.NET:** `reader.SubmissionKey`, `ownerKey.SubmissionKey(keyId)` and
    `JazminFile.AccessKeyOf`.
  - **Browser:** `reader.submissionKey`, as key text.
  - **Older shared files** get the key at the owner's next rewrite. Readers
    that don't know the new key-slot field ignore it.
- **`columnArrays()` for charts (#19),** in the library and the browser
  reader (USER-GUIDE §9.11).
  - **What it returns:** column values as arrays instead of an object per
    row: numbers and dates in a `Float64Array`, bools in a `Uint8Array`,
    other types in plain arrays. A null bitmap covers the typed arrays.
  - **Measured:** 200,000 rows of a date and an amount keep 3.3 MB instead
    of 30.7 MB (Node), and 3.8 MB instead of 34.8 MB (browser reader), in the
    same time.
- **`compact({ regroup: true })` (#17):** each partition's rows are written
  together in an access-controlled file (.NET:
  `JazminFile.Compact(path, owner, regroup: true)`).
  - **Why:** appends from many people leave one chunk per append, and plain
    compaction keeps them.
  - **Measured:** on a simulated year of syncs (50 people, 37,500
    appends), the file went from 7,241 KB to 538 KB. One person's rows went
    from 125 KB read to 10 KB (USER-GUIDE §17.4).
  - **Limits:** it needs a file without `sortedBy`, or sorted by the
    partition column first.
  - **Advice:** `advise()` now suggests it, and spots spread-out partitions
    by where their chunks lie. Before, it compared chunk sizes, which missed
    files where every chunk is small, and it suggested plain `compact()`,
    which doesn't merge them.
- **The viewer is tested in the iPhone simulator, on demand (#9).**
  `npm run test:viewer -- --browser ios` drives Safari in the iOS simulator.
  A CI workflow runs it only when asked: from the Actions tab, with
  `gh workflow run`, or with the `ios-simulator` label on a pull request.
  All 12 checks pass on iOS 18.7.
- **The viewer is tested in Safari (#9).** `npm run test:viewer` drives
  Safari through `safaridriver`, built into macOS, and CI runs its checks on
  macOS beside Chrome and Firefox on Linux.
  - **Phones:** CONTRIBUTING has a phone check for each release, on an
    iPhone and an Android phone.
  - **One difference:** Safari's automation can't open files from disk, so in
    Safari CI opens the "Save as HTML" copy from a web server. The phone
    check covers opening it from disk.
- **User guide: fetching many rows by position (#27).** Section 9.9 shows
  why to sort row positions before calling `get()`. On the benchmark,
  fetching one day's 549 rows in time order read 53,815 KB in 673 ms; sorted
  by position first, 4,895 KB in 62 ms.
- **The `jazmin` command-line tool (#15):** commands `inspect`, `query`
  (JSON lines, JSON or CSV), `explain --analyze`, `advise`, `convert` and
  `keygen`, installed with the npm package (USER-GUIDE §25).
  - **Keys** come from the environment or files, and are never printed except
    by `keygen`.
- **Layout advice (#14):** `reader.advise({ columns })` and `jazmin advise`
  read only directories and statistics.
  - **What they report:** how many chunks the rows of one value lie in, and
    what a lookup costs.
  - **What they suggest:** a `sortedBy` or `chunkRows` that would make those
    lookups read less, and partitions `compact({ regroup: true })` would merge.
  - **On the benchmark's time-sorted file,** they recommend sorting by
    account, then time, for account lookups.
- **Open files by URL in the browser (#12):** `JazminBrowser.openUrl(url, {
  key, headers })` reads a file from a web server or object storage with HTTP
  range requests (USER-GUIDE §24).
  - **What's downloaded:** only the parts a query needs. On a 3 MB file,
    opening it and reading one account's page took 3 requests and 256 KB.
  - **Any source:** `open()` also accepts any `{ size, read(offset, length) }`
    object.
- **`explain(filter, { analyze: true })` (#6):** runs a query and reports
  what it read (USER-GUIDE §9.6): rows, bytes, chunks, index pages and column
  streams decoded, plus the time. In .NET it's
  `Explain(filter, analyze: true, options)`, with the result in
  `JazminPlan.Cost`. Both libraries report the same numbers for the same file
  and query, except where .NET's read-ahead reads more (#8). A plain
  `explain(filter)` is unchanged.
- **Query cost benchmark (#5):** `npm run bench:proposals` measures the rows,
  bytes read and time of 25 queries on 200,000 seeded transactions.
  - **What it covers:** lookups, account pages, keyset and date-range pages,
    deep pages, one-column sums, access-controlled reads, `get()` by position,
    and the browser reader.
  - **CI check:** fails when a query reads more than 10% more bytes than the
    recorded baseline, or returns different rows (docs/CONTRIBUTING.md,
    "Measuring what a query reads").

### Deprecated
Both are removed in 2.0 (docs/SECURITY-REVIEW.md, D1 and D2); they still work
in 1.x.
- **Getting a key's secret text with `toString()` (JS and .NET).** Use the
  new **`export()`** (.NET `Export()`) on `JazminKey` and `JazminAccessKey`.
  - **Why:** a key put into a log line or an error message prints its full
    secret.
  - **From 2.0:** `toString()` won't print the secret; an access key prints
    only its id. Code that saves or sends keys with `toString()` would then
    store the id instead, so switch to `export()` now.
  - **Warnings:** JS editors strike through `key.toString()` (TypeScript
    typings). .NET can't flag it: `ToString()` overrides `object.ToString`.
- **The reader's clock option: JS `now`, .NET `JazminReadOptions.Now`.**
  - **Why:** setting it back lets an expired key open the file.
  - **From 2.0:** expiry is checked against the system clock only.
  - **Warnings:** .NET reports `CS0618` (obsolete) where it's used; JS
    editors strike it through.

## 1.0.0 - 2026-10-04 (file format 1.0)

The first published release.

### Changed
- **File format 1.0** ([design note](docs/design/format-1.0.md),
  [spec draft-03](docs/rfc/draft-jazmin-format-03.md),
  [`spec/jazmin.proto`](spec/jazmin.proto)). Files written by earlier
  pre-release versions are refused with *"This file uses a pre-release JAZMIN
  draft format. Write it again from its source data."*
  - **Catalog in Protocol Buffers:** the header, chunk directories, statistics,
    partition tables and index directories are Protocol Buffers messages,
    encoded and decoded by a small built-in codec (no new dependency).
  - **Columnar only:** every chunk stores one stream per column. The row
    layout and its options (`layout`, `JazminLayout`) are gone.
  - **Features instead of minor versions:** the header lists reader and writer
    features (none in 1.0). A reader refuses a file that needs a feature it
    does not know, naming it.
  - **Partitions:** `rowGroupBy` is now `partitionBy`, and `visibleRowGroups`
    is now `visiblePartitions` (.NET: `PartitionBy`, `VisiblePartitions`).
    Grants keep `rows`.
  - **Per-partition chunk directories (P-7):** a key holder reads only the key
    slots, the header and its own partitions' directories. The owner reads a
    partition's directory when it first needs it.
  - **Statistics for access keys:** scans with an access key skip chunks of
    its partitions, as in ordinary files.
  - **Hidden column names (S-6):** the names and types of a restricted column
    group are locked with that group's secret. A filter on a column a key
    cannot see reports an unknown column.
  - **Incremental appends (P-9):** an append writes its new chunks, a
    directory segment per partition it changed and a small header. Key slots
    are rewritten only when grants or partitions change.
  - **Ordered decimals:** decimals are stored as a scale and an integer,
    compared by value (12.5 equals 12.50), and can be indexed, used in range
    filters, `$min` / `$max` and `$sort`.
  - **One sorted index kind,** in pages of about 64 KiB; a small index is one
    page. Index, postings and deleted-rows sections start with an encoding
    byte.
  - **Tables:** the header holds a list of tables. The libraries write and
    read one; the multi-table API is D-3.
  - **Signature section:** the owner signature has its own section, so key
    slots can be reused by appends.
  - **Key slots in pages (P-16):** a key holder reads a short signed list of
    pages and the one page that holds its slot, so its open does not grow with
    the number of keys (.NET: 1.4 ms with 1, 5,000 or 50,000 keys; it was
    12.6 ms with 5,000).
  - Measured against the previous format (JS, Node 24):

    | | Before | 1.0 |
    |---|---:|---:|
    | Open a file with 10,000 chunks | 2.7 ms | 0.95 ms |
    | Access key: open, 5,000 partitions | 5.0 ms | 1.1 ms |
    | Owner: open + read one section, 5,000 partitions | 8.7 ms, 276 MB peak | 1.4 ms, 80 MB peak |
    | Single-key file: open + read one section | 1.27 ms, 91 MB peak | 1.12 ms, 74 MB peak |
    | Bytes added by an append, 5,000 chunks | 114–236 KB | 0.4–1 KB |
    | Access-controlled file, 5,000 partitions | 9.5 MB | 11.5 MB (statistics, which the old format did not have) |

    In .NET, a file with 10,000 chunks opens in 1.4 ms (was 6.2 ms) and an
    access key opens a 5,000-partition file in 1.4 ms (was 8.0 ms).
- **A new file without rows still lists its indexes,** so later appends and
  updates keep them (both libraries).
- **Supported platforms: .NET 10 and Node.js 22 or later.** .NET 8 support
  ends in November 2026 and Node.js 20 reached end of life in April 2026.
  Nothing has been released yet, so no users are affected.
  - The .NET library, tests, samples and benchmarks now build only for
    `net10.0`.
  - CI tests Node 22, 24 and 26. A separate, non-blocking job runs the .NET
    tests on the next .NET release while it is a preview.
- **Fixed: parallel JS writes hung on Node 26.** Node 26 no longer lets
  `Buffer.allocUnsafe` memory be handed between threads. Workers now hand
  over only the buffers Node allows and copy the rest. If a reply still
  cannot be sent, they copy it instead of failing silently.

### Added
- **Packages ready to publish (R-1).**
  - **Names:** npm `@smithsoft-studios/jazmin` and NuGet `Jazmin`. npm refuses the plain
    name `jazmin` as too close to the `jasmine` package.
  - **Contents:** the npm and NuGet packages now include a README, the MIT
    licence and repository links. The NuGet package has the JAZMIN icon, and
    .NET debugging symbols come as a `.snupkg`.
  - **CI check:** every pull request installs each packed package into an
    empty project and runs the samples there.
  - **Release workflow:** a version tag publishes both packages, after
    approval (docs/CONTRIBUTING.md, "Releasing").
- **The JAZMIN viewer (F-2):** open `.jzm` files in a browser
  (USER-GUIDE §24). Nothing is uploaded, and files are read in slices.
  - **Three forms:** an installable app (Chrome and Edge open `.jzm` files
    with it, also offline), a hosted page, and "Save as HTML" (the viewer and
    the file in one HTML file).
  - **What it shows:** the package's document, the data (filters, paging,
    tables) and the embedded files.
  - **Keys:** master keys, passwords, owner keys, and access keys, with an
    unlock token for online keys.
  - **Documents** run in a sandbox with the `window.jazmin` API. Queries run in
    the viewer, so the key never reaches the template.
  - **Browser reader:** `@smithsoft-studios/jazmin/browser` (`js/browser/jazmin-browser.js`) is
    read-only and has no dependencies. It reads every fixture except Brotli
    ones, with the same results as the library.
  - **Tested** in Chrome, Edge and Firefox (`npm run test:viewer`; CI runs
    Chrome and Firefox).
- **.NET serializer: Newtonsoft-style options (J-4, J-5)** in
  `JazminSerializerSettings` (USER-GUIDE §6.3, §7):
  - **Custom converters:** `JazminConverter<T>` in `Converters`, or
    `[JazminConverter(typeof(...))]` on a property or a type (counterpart of
    `JsonConverter`).
  - **Naming strategies:** `NamingStrategy = JazminNamingStrategy.CamelCase`
    (also `SnakeCase`, `KebabCase`). Names given with `[JazminProperty]` or
    `[JsonPropertyName]` stay as written.
  - **`DefaultValueHandling`:** `Ignore` stores default values as null,
    `Populate` fills them in when reading, and `IgnoreAndPopulate` does both.
    A default is the property's `[DefaultValue]`, or the type's default.
  - **Polymorphic types,** opt-in with System.Text.Json's `[JsonDerivedType]`
    on the base type. A `$type` column records each row's type, and only the
    listed types are ever created: unlike Newtonsoft's `TypeNameHandling`, the
    data cannot name a type to load.
  - **`PreserveReferencesHandling.Objects`:** an object that appears more than
    once is stored once (`$id` / `$ref`, as Newtonsoft writes them), and
    reading gives back the same instance. Inside json columns, System.Text.Json
    preserves references within each value.
  - LINQ predicates on converted properties, or with defaults stored as null,
    run in memory after reading. Maps that depend on settings are cached per
    settings instance.
- **Several tables in one file (D-3),** like the sheets of a workbook
  ([design](docs/design/several-tables.md), USER-GUIDE §23). No format
  change: format 1.0 already holds a list of tables.
  - **Writing:** declare the tables (`tables` / .NET `Tables` with
    `JazminTable`), then write them one after another with `startTable` /
    `StartTable`. JS `write()` takes rows by table name. Each table has its
    own columns, sort order, chunk size and, in access-controlled files,
    partitions and column groups. Keys, grants and metadata are file-wide.
  - **Reading:** the `table` option (.NET `Table`) picks a table by name; the
    first is the default. `tables` / `Tables` lists the names, and
    `openTable` / `OpenTable` reads another table of the same open file,
    reusing its keys and checks.
  - **Access follows the link:** partition and column-group names are shared
    by every table, so a key granted client `C1` sees `C1` in each table.
  - **Changing one table:** `append`, `update` and `compact` take a `table`
    option; a full rewrite copies the other tables.
  - On a statement file (20,000 clients, 300,000 transactions), two tables
    were 8% smaller, wrote 27% faster, read every transaction 18% faster and
    served one client's statement 10% faster than one flat table.
  - Interop fixtures `*-tables.jzm` and `*-tables-access.jzm`.
- **Columnar layout:** each chunk stores one stream per column, with
  per-type encodings:
  - delta for integers and dates;
  - a dictionary for repeated text;
  - bit-packed booleans;
  - floats stored as exact scaled decimals.

  On the benchmark data, files are 61% smaller than gzipped JSON (deflate),
  and both reads and writes are faster. Readers can skip columns that a query
  does not select. Spec section 5.4.
- **Async APIs (J-1):** the same results as the synchronous APIs, without
  holding up a server.
  - **JS:** `openAsync`; `findAsync` / `rowsAsync`, which read chunks with
    non-blocking reads, two ahead, and give the event loop back between
    chunks; `findBatchesAsync`, which yields one array per chunk and runs as
    fast as `find`; `writeAsync`, `writeRowsAsync` and `finishAsync`, which
    take async iterables and wait for compression workers without blocking.
  - **.NET:** `JazminReader.OpenAsync`; `FindAsync` / `RowsAsync` /
    `QueryAsync<T>` / `RowsAsync<T>` (`IAsyncEnumerable`), which decode on a
    thread-pool thread in batches of 512 while you await; `JazminWriter`
    `WriteValuesAsync` / `WriteRowsAsync` / `FinishAsync` and
    `IAsyncDisposable`; `JazminSerializer` `DeserializeAsync`,
    `DeserializeAsyncEnumerable` and `SerializeAsync` (from an
    `IAsyncEnumerable`).
  - Guide section 22.
- **Export shapes (no format change):** a JSON template turns rows into
  nested JSON or XML, for example one entry per client (details taken once)
  with its transactions and totals.
  - Nodes: columns (in a set, the first row's value), literals, `$value`,
    `$meta`, nested objects, and `$rows` lists with `$filter`, `$groupBy`,
    `$sort`, `$limit` and `$xmlItem`.
  - Aggregates `$count`, `$sum`, `$min` and `$max`; `int` and `decimal` sums
    are exact.
  - Shapes are validated against the columns a key can see before any data
    is read.
  - Every list is a query on the file: only the columns used are decoded, and
    groups stream when the file is sorted by them.
  - JSON Schema of the output: JS `shapeSchema`, .NET `ToJsonSchema`.
  - API: JS `toJSON`/`toXML`/`exportFile` with `{ shape }` and
    `compileShape`; .NET `JazminShape`.
  - Guide section 21; `docs/design/export-shapes.md`; shared fixture
    `spec/fixtures/shape.json`.
- **Sorted indexes in pages (spec 8.1):**
  - A sorted index is stored as pages of about 64 KiB plus a small directory,
    so a lookup reads one page instead of the whole index.
  - Range and `startsWith` queries read only the pages they span. Readers
    keep at most 8 decoded pages per index.
  - On 5M unique values, opening a file and looking up one value takes
    10.6 ms / 58 MB, against 886 ms / 730 MB with the index in one piece.
  - Indexes are declared as before.
  - Interop fixtures `js-paged-key.jzm` / `dotnet-paged-key.jzm`.
- **Embedded files:** store HTML, scripts, fonts, images, video,
  PDFs or any bytes alongside the data (spec 6.8).
  - Identical content is stored once.
  - Files are stored in 256 KiB blocks, so readers can read ranges or stream.
  - Each stored content has its own random key.
  - In access-controlled files, each file lists the groups that may see it:
    everyone, several groups, or one. Grants can add named file groups
    (`files`), and keys never learn the names of files they cannot see.
  - API: JS `files` / `addFile` / `readFile` / `readFileRange` / `openFile`;
    .NET `Files` / `AddFile` / `ReadFile` / `ReadFileRange` / `OpenFile` (a
    seekable stream).
  - `package` settings for viewers.
  - `append` / `update` take `addFiles` / `removeFiles`, and compaction drops
    unreferenced content.

### Performance
- **Columnar reads decode only the columns a query uses** (filter and select),
  in both libraries. On a 1M-row × 300-column file, a 2-condition filter went
  from 17.1 s to 5.4 s (Node), and summing 3 columns in .NET went from about
  the full-read time to 5.8 s.
- **New wide benchmark** (`bench/wide.js`, `-- wide` in .NET): 1M rows ×
  200–450 columns against streamed JSON.
- **Column statistics are stored outside the header:** loaded only for the
  columns a query filters on. Opening a 1M-row × 300-column file now takes
  0.01–0.03 s and 34–63 MB, whatever the column count (spec 6.4).
- **.NET writes run in parallel:** chunks are encoded, compressed and
  encrypted on worker threads and written in order
  (`JazminWriteOptions.MaxDegreeOfParallelism`, default up to 16; 1 = calling
  thread only). Columns are buffered in typed arrays and buffers are pooled.
  Wide write: 52.9 s → 11.3 s (System.Text.Json: 14.8 s); garbage collections
  per write dropped from 282 to about 5.
- **.NET reads decode into typed column arrays** (no boxing until a value is
  read), decode chunks ahead on worker threads within a memory budget
  (`JazminReadOptions.MaxDegreeOfParallelism`, default up to 4), and
  `DeserializeEnumerable<T>` builds objects straight from the column arrays.
  On the wide file: lookup 0.69 s → 0.08 s, sum of 3 columns 5.8 s → 1.1 s,
  read every row 16.7 s → 10.4 s; peak read memory 220–640 MB → 45–67 MB.
- **JavaScript reads and writes use less memory:**
  - reads reuse one file buffer across chunks and decompress straight into a
    buffer of the known size (no 16 KB pieces joined into a second copy);
  - full scans of columnar files build each row object only when it is
    consumed;
  - the columnar writer keeps a chunk's values in typed buffers (numbers in a
    `Float64Array`, strings as a dictionary) rather than JS arrays; files are
    byte-for-byte the same as before.

  On 100,000 rows × 300 columns: summing 3 columns 437 ms / 123 MB →
  319 ms / 94 MB; a 2-condition filter 454 ms / 120 MB → 334 ms / 90 MB; read
  every row 1.73 s → 1.62 s; write about 5% faster, with memory on par with
  `JSON.stringify`.
- **Guide:** how to keep Node.js memory low (`--max-semi-space-size=8`, §20.5).
- **JavaScript writes compress chunks on worker threads**
  (`maxDegreeOfParallelism`, default up to 2; 1 = main thread only; also
  accepted by `append`, `update` and `compact`).
  - The API stays synchronous.
  - Workers start only from the third chunk, so small files never pay for
    them.
  - Workers hand every buffer back to the main thread, so memory stays
    bounded.

  On 1M rows × 300 columns, writing takes 66 s against 86 s on one thread
  and 83 s for `JSON.stringify`, at 307 MB.

No file format change. Files written are byte-for-byte the same as before.
- **.NET:** reading a whole file into objects (`DeserializeObject<List<T>>`,
  `DeserializeEnumerable<T>`) decodes each chunk straight into your objects,
  with no boxing and no per-row arrays. It is about 2× faster than
  System.Text.Json on the benchmark (58 ms vs 116 ms on .NET 8).
  - Booleans and small integers no longer allocate when decoded.
  - Repeated short strings (codes, statuses, categories) share one instance.
- **JavaScript:**
  - Full scans decode chunks straight into row objects, and string decoding is
    faster: reading every row takes 96 ms, against 109 ms for `JSON.parse`
    (before: 176 ms).
  - Rows are built with one object shape.
- **Both:** trigram indexes build without temporary strings, so writing with
  3 indexes is about 45% faster in JavaScript and 25% faster in .NET.
- **Benchmarks** now run a warm-up first, for every contender alike.

### Fixed
- **Faster JS reads after a full garbage collection.** Every full collection
  made V8 discard the JS reader's optimised decoding code, so the next read
  ran slowly. Lookups in the benchmark took 3.6–8.7 ms, slowest on Node 26.
  They now take 2.7–3.0 ms, and full reads, filters and text searches are
  13–25% faster.
  - **Who gains:** the benchmark collects garbage before every run, so it
    shows the gain on every read. In a long-running process, it applies to the
    first reads after each full collection. Reads between collections were
    already fast.
- **Damaged files fail with a JAZMIN error** (found by fuzzing the readers,
  S-5). Before, a damaged file could fail with a raw `SyntaxError`,
  `TypeError`, `RangeError`, zlib error or `JsonException`. In .NET it could
  also run out of memory. Both readers now raise `JazminFormatError` /
  `JazminFormatException` for:
  - bad JSON in a json column, metadata, column attributes, embedded-file
    directories and package settings;
  - catalog fields with the wrong wire type, and out-of-range dates;
  - corrupt compressed data;
  - counts larger than their data could hold (postings, index pages, trigram
    indexes, a chunk's rows, the table's chunks and columns);
  - malformed embedded-file directories, and blocks of the wrong length.
- **A damaged length can no longer reserve gigabytes:** a section's declared
  decompressed size used to size its buffer up front (up to 4 GB). Buffers
  above 64 MiB now grow as the data arrives, and decompression stops at the
  declared size.
- **.NET typed reads** (`Rows<T>`, `Query<T>`, `DeserializeObject<T>`) raise
  `JazminValidationException` when converting a value to the property's type
  fails, for example text into a `Guid`. Before, they raised
  `InvalidCastException` or `FormatException`. The original exception is the
  inner exception.
- New fuzzers: `js/scripts/fuzz.js`, and `FuzzTests.LongRun` in .NET; see
  [CONTRIBUTING](docs/CONTRIBUTING.md#fuzzing-the-readers).
  `spec/fixtures/damaged/` keeps the damaged files that once failed with the
  wrong error.

### Security
From the internal security review (S-4,
[review package](docs/SECURITY-REVIEW.md)):
- **Appends can no longer narrow a grant.** An append keeps the file's
  secrets, so a narrowed key could still read the appended data. `append`
  now refuses with *"The grant for … is narrower than before"*. Use `update`
  or `compact`, which re-lock the file.
- **Readers refuse more hostile input** (spec 7.2, 7.6.4, 7.6.5):
  - password iteration counts outside 1,000 to 10,000,000 (writers keep to
    the same range);
  - key-slot and signature sections that are compressed or encrypted;
  - in access-controlled files, sections listed without a digest;
  - in encrypted files, embedded content without a key;
  - JavaScript: an unreadable expiry date, which now counts as expired.
- **The owner directory is stored uncompressed,** so its size does not hint
  at the grants and names it holds.
- `update` and `compact` keep the file's permissions on Linux and macOS.
- The signing-key cache no longer holds owner keys (JavaScript) and stays
  small (.NET).
- .NET: a filter can no longer name a hidden column's placeholder.
- **Sample key service:**
  - a confirmed authenticator can be replaced only after an admin reset;
  - code checks are serialised per user;
  - lockouts double each time, up to a day;
  - confirming respects the lockout;
  - codes are accepted within ±30 s;
  - a damaged file in the folder no longer breaks unlocks.
- **Docs:** online expiry, and what every key holder can see (spec 13).

## 0.3.0 - 2026-10-02 (file format 1.2)

### Added
- **Append-only updates:** JS `append()`, .NET `JazminFile.Append`. These
  support insert, upsert, delete, metadata and grants.
  - Changes are written after the existing data; existing bytes are never
    modified, so open readers keep working.
  - Cost depends on the size of the change (63 ms against 2.7 s for a full
    rewrite on a 1.37M-row file).
  - Deleted and replaced rows are recorded in a deletes section.
  - Each append adds an index segment, and readers combine the segments.
- **Compaction:** JS `compact()`, .NET `JazminFile.Compact`, with an optional
  `autoCompact` threshold on appends.
- **Crash recovery:** after an interrupted append, readers use the last
  complete version (`recovered`), and the next append cleans up the leftover
  bytes. A failed append leaves the file byte-for-byte unchanged.
- **One writer at a time:** `append`, `update` and `compact` share a
  `<path>.lock` lock file.
- **Reader properties:** `appendCount`, `deletedRowCount`, `recovered`.
- **Time-limited access:** grants take `expires` / `expiresIn` (JS `'2h'`,
  `'14d'`, `'5y'`; .NET `Expires` / `ExpiresIn`) and a mode.
  - **Offline:** the expiry is sealed and signed in the key's slot. Readers
    refuse after it, refuse a clock earlier than the signed file date, and
    detect a clock set back using a per-user, HMAC-protected last-seen record
    (shared by JS and .NET).
  - **Online:** the slot also needs an unlock token (`jzu1-...`) from the
    owner's key service. Tools: `issueUnlockToken` / `IssueUnlockToken`,
    `listUnlockTokens` / `ListUnlockTokens`, `inspect` / `Inspect` (file id
    without a key).
  - Updates, appends and compactions drop expired grants
    (`expiredGrantsRemoved`).
  - New errors: `JazminAccessExpiredError` / `Exception` and
    `JazminUnlockRequiredError` / `Exception` (with `fileId`, `keyId`).
- **Sample key service with 2FA** (`dotnet/samples/Jazmin.KeyService`, .NET 10):
  issues unlock tokens only after a valid authenticator code (TotpAuthSharp),
  with replay protection and lockout. CI now also installs .NET 10.

### Changed
- The .NET library now builds for both .NET 8 and .NET 10; each app uses the
  build that matches its runtime. .NET 8 support ends in November 2026.
  On .NET 10, reads and writes are faster, but deflate files are up to 9%
  bigger (a different zlib engine); `CompressionLevel = 9` restores the .NET 8
  size at the cost of slower writes. See guide §9.1.
- .NET readers open files in a mode that lets appends proceed while they are
  open.
- On Windows, a full rewrite of a file that another process has open now
  fails with a clear error. Before, it gave a raw `EPERM` / access-denied
  error. The original file is untouched either way.

### Fixed
- The JS writer's `now` option now also sets the file's `created` and
  `modified` dates.
- JS `JazminReader.close()` could be called twice, and the second call threw
  `EBADF`. That error could hide the real error in failure paths.

## 0.2.0 - 2026-10-02 (file format 1.1)

### Added
- **Access-controlled files:** one owner key issues access keys (`jza1-...`). Each
  access key sees only its granted row groups and/or column groups. Files are
  signed by the owner, and only the owner key can update them or grant access.
  JS: `access` writer option, `createAccessKey`, `grantAccess`, `revokeAccess`.
  .NET: `JazminAccessOptions`, `JazminGrant`, `CreateAccessKey`, `JazminFile.GrantAccess` / `RevokeAccess`.
- **Updates:** insert, upsert by key columns, delete by filter, and metadata
  changes, written as a new version that atomically replaces the file.
  JS `update()`, .NET `JazminFile.Update`.
- **`sortedBy`:** the writer enforces row order; readers binary-search
  chunks; updates keep the order.
- **Streaming JSON import** of any size, from a JSON array or JSON Lines:
  JS `importJSONFile` / `readJsonObjects`, .NET `JazminConvert.FromJsonFile`.
- .NET `JazminWriter.Abort()`.
- Benchmarks: section-by-section workload (Node), streaming JSON comparison
  (Node, .NET), access control at scale (Node, .NET).
- CI on Ubuntu and Windows with Node 20 and 24, checking interop both ways.

### Changed
- **Faster reads:**
  - the index on the leading `sortedBy` column is no longer loaded;
  - binary search over sorted chunks;
  - .NET: compiled object materializer, exact LINQ translation without
    compiling the predicate, and faster header parsing;
  - faster CRC-32.
- The JS reader `rowCount` counts only the rows the key can see
  (`hiddenRowCount` gives the rest).
- Readers reject files with unknown preamble flags.
- .NET tests write `dotnet-*.jzm` interop files to a temp folder unless
  `JAZMIN_WRITE_FIXTURES=1` is set.

### Fixed
- .NET LINQ: `Query<T>(l => l.Section == x)` failed with "unknown column" when
  the file's column differed in case (for example `section`).
- .NET LINQ: range comparisons on enums, and culture-sensitive
  `StartsWith(string)`, could be translated in ways that dropped rows that
  should have matched.

## 0.1.0 - 2026-10-01 (file format 1.0)

- First release: format specification, JavaScript/TypeScript and .NET
  libraries, JSON/CSV/XML conversion, indexes, AES-256-GCM encryption,
  Newtonsoft-style .NET API, interop fixtures, benchmarks and user guide.
