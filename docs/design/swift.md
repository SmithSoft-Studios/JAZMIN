# JAZMIN for Swift

A design note for issue **#571**, step 6 of [more-languages.md](more-languages.md) ("Go, Swift and C++ come almost
free once the core has a C header"). This proposes a **Swift package on the existing C interface**
([rust/jazmin-c/include/jazmin.h](../../rust/jazmin-c/include/jazmin.h)), so that apps for iPhone, iPad and Mac — and
Swift programs on Linux — read and write JAZMIN files with the Rust core doing the work, exactly as the Java library
already does through the same header.

**No file format change. No change to the JavaScript, .NET, Python, Java, C, Go or C++ libraries.** As with Java, Go
and C++, this note is approved by the owner **before any code** is written; the decisions at the end are the owner's.

Read "Before starting" in the Go design note first — it applies unchanged: do this only when users ask; nothing in the
C interface is missing for parity with Java 0.2.0; and the build of the core for every system and the question of
publishing it are shared by Go, Swift and C++, settled once.

## What it is

A SwiftPM package, `Jazmin`, that wraps the C interface in Swift-idiomatic types. Swift imports C headers natively, so
there is **no hand-written FFI shim** — the package declares the C library as a target, imports `jazmin.h`, and calls
`jazmin_*` directly; the Swift code holds no knowledge of the format. It mirrors Java 0.2.0's surface (reading and
writing), because the C interface does the work and the Swift layer is thin.

The audience is **apps on Apple systems** that open `.jzm` files offline — files with a key, shared files read with an
access key, stored files behind locks, publisher signatures — which today can only be shown in the web viewer. Swift on
Linux is served too if it costs little (decision 3). Windows is not a target: Swift runs there, but iPhone/iPad/Mac is
the reason for this binding.

> **Built on a Mac by CI, not on anyone's desk.** The Apple artifacts (an XCFramework, built with `xcodebuild`) can only
> be produced on macOS. They are built and tested on GitHub's **macOS runners** — as the repository already runs
> [ios-simulator.yml](../../.github/workflows/ios-simulator.yml) and the macOS legs of `c-package.yml`, `cpp.yml` and
> `java-package.yml` — so a developer on Windows or Linux needs no Mac to work on the package or to see CI prove it.
> The only steps that need a Mac in hand are the owner's at release: signing the XCFramework with the owner's Apple
> developer identity (decision 6) and one run on a real device before the first release.

## How it looks to a Swift programmer

A sketch; the exact names are settled in the first pull request, following Swift's API design guidelines.

```swift
import Jazmin

// Reading
let reader = try JazminReader(path: "people.jzm", options: OpenOptions(key: key))
let count = try reader.count(filter: #"{"country": "ZA"}"#)
let rows = try reader.query(Query(filter: #"{"country": "ZA"}"#, select: ["id", "name"], limit: 10))
while let piece = try rows.next() {
    // piece: Data — the next bytes of an Arrow IPC stream (schema, then a batch each call, then nil at the end)
}
let page = try reader.readFile("index.html")        // a stored file, whole or a byte range

// Writing
let writer = try JazminWriter.create(path: "new.jzm", options: CreateOptions(columns: columns, key: key))
try writer.rows(arrowData)                           // a piece of an Arrow IPC stream
let written = try writer.finish()                    // what it did, decoded from the C library's JSON
```

- **Types** are `JazminReader`, `JazminWriter`, `RowStream`, `FileStream`, `Secrets`; methods are `lowerCamelCase` with
  argument labels. An option is called what the JavaScript library calls it, as in C and Java.
- **Options are Swift structs**; the JSON the C interface documents is built inside them (Foundation's `JSONEncoder` /
  `JSONSerialization`). Filters and export shapes stay JSON **text**, as in Java, because they are the same text in
  every library and in the user guide. Answers (`describe`, `files`, `access`) come back as Swift structs decoded with
  `JSONDecoder`, tolerant of members the package does not know, as the header asks.
- **Reading surface** (Java's, from [java/README.md](../../java/README.md)): `describe`/`describeJson`, `count`,
  `query` (filter, select, offset, limit, reverse; masked columns as one and `reveal`), `getRow`, `exportCsv`,
  `export`/`exportSaved`, `files`/`readFile`, `locks`/`unlock`, `maskedColumns`, `shapes`, `packageSettings`,
  `access`, `verify`, `checkLinks`, `verifyPublisher`.
- **Writing surface**: `create`/`append`/`update` with a struct for every option (`CreateOptions`, `AppendOptions`,
  `UpdateOptions`, `TableChange`, `Grant`, `LockSpec`, `Mask`, `FileSpec`, `ShapeSpec`); a writer's `rows`, `upsert`,
  `csv`, `upsertCsv`, `file`, `finish`; `writeChanges`/`applyChanges`; `newKey`/`newAccessKey`/`newUnlockToken`/
  `newFileUnlockToken`; `rotateKey`/`rotateOwnerKey`; `arrowColumns`/`csvColumns`.

## How it works

- **Swift imports the C interface directly.** The package has a C target that vends `jazmin.h` with a module map; the
  Swift target imports it and calls the functions. No generated or hand-written bridging code; no C or C++ of ours.
- **The library is prebuilt** (SwiftPM cannot compile Rust for the user — see packaging). On Apple systems it is a
  static library inside an XCFramework; on Linux a system library or a binary static target (decision 3).
- **Errors.** `JazminError` is a `struct` conforming to `Error`, with a `kind` and a message. `Kind` is a **struct of
  static values** (`.format`, `.key`, `.unlockRequired`, `.accessExpired`, `.fileLocked`, `.validation`,
  `.unsupported`, `.io`, `.internal`), not an `enum`, so a kind added later does not break an app's `switch`.
  `isKeyError` is true for `.key`, `.unlockRequired`, `.accessExpired` and `.fileLocked`, as Java groups the last three
  under `JazminKeyException`. The kinds map from the C statuses as Java maps them. A call after `close()` throws
  `.closed`. No JAZMIN error ends the program — no `fatalError`, no `try!`.
- **Lifetime.** `JazminReader`, `RowStream`, `FileStream` and `JazminWriter` are **final classes** that free their C
  object in `deinit`. `close()` frees it sooner; closing twice is fine; a call after closing throws. A writer closed or
  released before `finish()` gives the file up (the file that was there is left as it was). A stream still works after
  its reader is closed, as in C. `~Copyable` structs were weighed (they make a double free a compile error) but are
  harder to keep in collections and need a newer Swift; decision 4.
- **Threads, as the C interface defines them.** `JazminReader` is `Sendable` (`@unchecked`, with a lock: each call
  takes a read lock and `close()` the write lock, so closing waits for calls under way, as in Java). `RowStream`,
  `FileStream`, `JazminWriter` and `Secrets` are **not** `Sendable`, so Swift 6's language mode refuses to share them
  between tasks. Calls are synchronous and block the calling thread, as file reading does; an `async` layer is left for
  later.
- **Rows as Arrow.** The package gives and takes the Arrow IPC bytes (`Data` pieces, and an `InputStream`); it does not
  depend on Arrow. The C interface gives an Arrow **IPC stream**, not Arrow's C data interface, so a reader of it is
  Apache Arrow's `RecordBatchStreamReader`, never the C data interface. Rows as Swift values can come later, as Java
  plans `jazmin-arrow` and C++ ships the optional `jazmin_arrow.hpp`.
- **Secrets.** Keys, passwords and tokens are a `JazminSecret` type whose `description`, `debugDescription` and
  `customMirror` give a fixed mark, so `print`, `dump`, interpolation and `os_log` cannot show one; it does not conform
  to `Encodable`. Each secret goes to C as its own parameter or in a `jazmin_secrets` set under a name the package
  makes, never in JSON; the C copy is zeroed and freed after the call. No error message repeats one.

## Where the package lives — decision 1

SwiftPM finds a package by its **git repository** and needs `Package.swift` at that repository's **root**; its versions
are the repository's tags that read as version numbers. In this repository the tags `v1.0.0`–`v1.8.11` of the
JavaScript/.NET releases would read as Swift-package versions, none of which has a `Package.swift`, and the package
could not keep its own version line from 0.1. So a SwiftPM package cannot sit at the root here.

The project's norm, though, is **one monorepo, one CI run against the same commit** as the core and the conformance
suite (as `python/`, `java/`, `go/`, `cpp/` all are). The two pulls are reconciled by **developing the package in
`swift/` here and publishing it from a tag-clean location**:

| Option | How | Trade |
|---|---|---|
| **A. Develop in `swift/` here; publish to a dedicated repo** (recommended) | The package source lives in `swift/` and CI builds and tests it here against the core and the suite. A release copies `Package.swift` and the sources to a small dedicated repository (e.g. `SmithSoft-Studios/jazmin-swift`) whose tags are the package's versions from 0.1, and whose `Package.swift` points `binaryTarget` at the release's XCFramework zip | Keeps monorepo CI; adds a one-time publish repo the owner creates, synced at release (like the Go vanity path and the Java Maven group — a release-time, owner step) |
| B. A standalone repo from the start | The package is developed in its own repository | Loses the single CI run against the core and the suite at one commit; the suite and `spec/fixtures` must be vendored or submoduled |
| C. Package at the root here | — | Impossible: the `v1.*` tags clash, as above |

**Recommended: A** — the Swift form of Go's "develop here, assemble and publish the natives at release" (go.md,
decisions 5–6). It is the one real structural choice; the rest follows.

## Packaging the core for Swift

### Apple systems: an XCFramework of static libraries — decision 2

An XCFramework holds one library per platform with the header and a module map; Xcode and SwiftPM pick the right one.
Built with `xcodebuild -create-xcframework` from Rust static libraries:

| Slice | Rust targets | Form |
|---|---|---|
| iOS devices | `aarch64-apple-ios` | static |
| iOS Simulator | `aarch64-apple-ios-sim` + `x86_64-apple-ios` (`lipo`) | static |
| macOS | `aarch64-apple-darwin` + `x86_64-apple-darwin` (`lipo`) | static |

- **Static, not dynamic:** a static library is linked into the app and needs no signing or embedding of its own; a
  dynamic framework would. iOS keeps the device and simulator slices apart, and the simulator slice carries both CPUs.
- **Deployment targets** set to the oldest versions of decision 5, so an app's link does not warn about a newer build.
- **How the XCFramework reaches the user (decision 2):** **A — a `binaryTarget` with a URL and a SHA-256 checksum**
  (recommended). `Package.swift` names the release's zip and its checksum; SwiftPM downloads it and refuses it if the
  bytes differ. The checksum sits in the tagged `Package.swift`, built in CI from the tag, the SHA-256 also in the
  release notes. (B: commit the XCFramework in the repo — every version stays in git history. C: a SwiftPM build-tool
  plugin runs `cargo` — needs Rust on every Mac that builds the app, and plugins run sandboxed without the network; not
  what Swift users expect.)
- **Signing (decision 6):** Xcode shows whether an XCFramework is signed and by whom. Signing needs the owner's Apple
  developer identity, which is the owner's and never in this repository; done at release.

### Linux — decision 3

An XCFramework is Apple-only. On Linux the choices are a `.systemLibrary` target (a module map and `pkg-config:
jazmin`, the user installing or building `libjazmin_c` — the archive `c-package.yml` already produces), or a binary
static target if the Swift toolchain supports one for Linux (SE-0482; to check). **Decision 3** is whether Linux is in
the first release at all. Recommended: **Apple first**, with a Linux `.systemLibrary` target included if it costs
little, since the C archive already exists; a Linux binary target when SE-0482 lands. Linux also decides where the
interop files are written (below).

## What a user needs

- **Apple:** Xcode / a recent Swift toolchain; nothing to compile — the XCFramework is prebuilt and downloaded by
  SwiftPM. This is the Swift form of the pure JS/.NET installs, the Python wheels and the Java lib-in-the-jar.
- **Linux (if decision 3 includes it):** `libjazmin_c` installed or built, found by `pkg-config` (systemLibrary), or
  the binary target when available.
- **For rows:** Apache Arrow's Swift library, which the user adds, exactly as a Java user adds Apache Arrow. The package
  itself depends on nothing but the standard library and Foundation.

## Steps

Each is one pull request, as for C, Java, Go and C++.

1. **Reading.** `swift/` with `Package.swift`; the C target over `jazmin.h`; every reading function; the conformance
   suite's reading levels through the package; CI on macOS (`swift test`, and `xcodebuild test` on an iOS Simulator),
   and Linux if decision 3 says so; an example and a [SAMPLES.md](../SAMPLES.md) row; a [user guide](../USER-GUIDE.md)
   section. Time and memory measured against C and Java on the same files.
2. **Writing.** `create`/`append`/`update`, change files, keys and secrets. The suite's `write` and `sequences`
   levels and the CSV vectors through the package; the files it writes read by the JavaScript and .NET libraries in CI.
3. **Packaging.** The XCFramework built for the Apple slices (and the Linux form of decision 3), the `binaryTarget`
   wired, and a small app built against the released `Package.swift` alone for a device and a simulator — as "Use the
   jar" does for Java. Publishing (a version tag, the dedicated repo of decision 1) is the owner's.

## Not in the first version

- **Rows as Swift values without Apache Arrow** — Arrow-only first, as Java and Go; a small helper (or a `jazmin-arrow`
  equivalent) can come later. A caller who wants a few rows as values can `export` to JSON meanwhile.
- **Progress reports and cancellation on long writes** (`jazmin_writer_on_progress`) — deferred as in Java, C and Go;
  it needs a C callback from Swift, added behind the same API later.
- **An `async` layer** over the synchronous calls.
- **Windows as a target**, and Apple/Swift platforms beyond those built.

## How it is tested (test first)

Each piece starts with a failing test. Everything below runs on CI; nothing needs a Mac on a developer's desk.

| Check | Where |
|---|---|
| The conformance suite's reading levels through the package, rows read with Apache Arrow for Swift (or a tiny IPC reader in the test target only — decision 7) | macOS (`swift test`) and an iOS Simulator (`xcodebuild test`); Linux if decision 3 |
| `write`, `sequences` and the CSV vectors through the package (step 2); the files then read by JavaScript and .NET | the Linux build writes them, or the macOS job passes them to the existing "Core writes, JavaScript and .NET read" job (depends on decision 3) |
| The `signed` level, declaring `jazmin_test_verify_publisher` in a test-only C target against a `--features test-roots` build | macOS |
| Each handle closed twice, used after closing, released without `close()`; one reader from several tasks while another closes it; a stream after its reader is closed | macOS (and under Thread/Address Sanitizer, `swift test --sanitize=thread|address`) |
| Every error kind from a file that causes it; text that is not JSON refused before the C library is asked; a C library of another ABI version refused by name | macOS |
| No `print`, `dump`, interpolation or error message holds a key, a password or a token | macOS |
| Every `spec/fixtures` file still readable (including files written by releases 1.0.0–1.7.1); every `spec/fixtures/damaged` file gives a `JazminError`, never a crash; bytes flipped at many places give a `JazminError` or success, nothing else | macOS |
| Time and memory against C and Java, several runs, side by side | figures in the PR |

The iOS-Simulator tests may run on every pull request that touches `swift/`, or on demand as `ios-simulator.yml` does
(~8 minutes). The owner's steps, at release: signing (decision 6) and one run on a real device (a simulator has none of
a phone's memory limits).

## To check by building, in the first pull request

- That the core and AWS-LC build for the iOS targets (aws-lc-rs's supported platforms —
  [core-cryptography.md](core-cryptography.md)); the `--print native-static-libs` link flags each static slice needs
  (never guessed); and the size of each slice.
- Whether Apache Arrow's Swift library reads every type the core writes (lists, structs, timestamps with a zone,
  decimals as text). If not, the tiny IPC reader of decision 7 is used in the test target only.

## To check before the first release (owner's steps)

- Where the core keeps a key's last-use record on iOS (`accessState`; `rust/jazmin/src/access.rs`): an app writes only
  in its own container, so the package should default to the app's Application Support folder unless the app gives
  another.
- Whether Apple requires a privacy manifest for a binary library that reads a file's metadata (the core does, through
  `File::metadata`, when it replaces a file: `rust/jazmin/src/replace.rs`).

## Decisions for the owner

1. **Where the package lives.** Recommended **A**: develop in `swift/` here (monorepo CI against the core and the
   suite), publish to a dedicated repo (`jazmin-swift`) with its own version tags and a `binaryTarget` — the `v1.*`
   tags here make a root package impossible, and a standalone repo loses the single CI run.
2. **How the XCFramework reaches the user.** Recommended **A**: a `binaryTarget` with a release-zip URL and a SHA-256
   checksum in the tagged `Package.swift`.
3. **Linux in the first release?** Recommended: Apple first, a Linux `.systemLibrary` target if cheap (the C archive
   already exists), a binary Linux target when SE-0482 lands. This also fixes where interop files are written.
4. **Lifetime shape.** Recommended: final classes with `deinit` (works on the Swift floor of decision 5); `~Copyable`
   structs recorded as a later, compile-time-safe alternative needing a newer Swift.
5. **First release covers reading *and* writing** (mirror Java 0.2.0), with a Swift version floor and the oldest iOS /
   macOS deployment targets to support. Recommended, because most of the cost is packaging, not the API, so
   reading-only saves little. (The floor and targets are the owner's to set; a conservative start is suggested in the
   PR after the build check.)
6. **Signing** the XCFramework with the owner's Apple developer identity, at release — the identity is the owner's and
   never in this repository.
7. **Arrow for the tests:** Apache Arrow's Swift library as a **test/example** dependency if it reads every type the
   suite has; otherwise a small IPC reader in the test target only, never shipped. Settled by the build check in the
   first PR. **Resolved (step 2b): a small IPC reader in the test target.** Apache Arrow's Swift library does not read
   three of the types the core writes — the Arrow v27.0.0 implementation-status matrix leaves Swift's Timestamp, List
   and Struct cells blank, while every other language (C++, Java, Go, Rust, JS, C#) has them — and JAZMIN writes all
   three (datetimes, and nested list and object columns). So `swift/Tests/JazminTests/ArrowIPC.swift` decodes the Arrow
   IPC bytes for the tests, scoped to exactly the physical types JAZMIN emits; it ships in nothing, and the package
   still depends on no Arrow library (rows stay raw Arrow IPC `Data`).

Nothing is built until these are settled in the issue.
