# JAZMIN for Go

Status: **approach decided by the owner, 2026-12-29: option A, `purego`** (decision 1), with the `purego`
dependency exception accepted (decision 4). The other decisions are taken as recommended below, except the **module
path (decision 5), which is still the owner's to set.** Phase 3 of
[the roadmap](../ROADMAP.md) ("new languages, on a now-complete C interface: #570 Go → #572 C++ → #571 Swift"),
and the Go part of step 3 of [c-header.md](c-header.md), whose interface was shaped for Go from the start (its errors
are not kept per thread "because Go moves work between threads"). Issue #570. **No change to the file format, to the
Rust core or to the C interface** — this note adds a binding and nothing else. Nothing is built until the owner has
answered the decisions below.

No speed or memory figure appears here, because nothing has been built or measured. The steps below say what each
must measure, as the Python, C and Java notes did.

## What it is

A Go module, `jazmin`, that reads and writes JAZMIN files by calling the C interface
([rust/jazmin-c](../../rust/jazmin-c/README.md)). It has no Go code that knows the file format: the Rust core does the
work, as it does for Python, C and Java. So Go reads and writes exactly what the others do, and passes the same
conformance suite.

The JavaScript, .NET, Python, C and Java libraries do not change. This is a sibling of [java.md](java.md): the same
core, the same C interface, the same proof. Where a decision here matches Java's, it says so.

## How it looks to a Go programmer

A sketch; the exact names are settled in the first pull request.

```go
import "go.smithsoft.co.za/jazmin"   // module path decided (decision 5)

r, err := jazmin.Open("people.jzm", jazmin.WithKey(key))
if err != nil {
    log.Fatal(err)
}
defer r.Close()

n, err := r.Count(jazmin.Filter(`{"country": "ZA"}`))
desc, err := r.Describe()                              // tables, columns, metadata, links
shape, err := r.Export(`{"$rows": {"id": "id", "name": "name"}}`)

// Rows are an Arrow IPC stream: an io.Reader the caller reads with Apache Arrow for Go.
rows, err := r.Query(jazmin.NewQuery().Filter(`{"country": "ZA"}`).Limit(10))
defer rows.Close()
// ipc.NewReader(rows) ...

w, err := jazmin.Create("new.jzm", jazmin.NewCreateOptions().Columns(columns).WithKey(key))
if err != nil {
    log.Fatal(err)
}
defer w.Close()                                        // gives up an unfinished writer, as in C
if _, err := w.Rows(arrowStream); err != nil {         // an io.Reader or []byte of Arrow IPC
    log.Fatal(err)
}
written, err := w.Finish()
```

- **Everything that holds a C object has `Close() error`**: a reader, a row stream, a writer, a secrets set. The
  idiom is `defer x.Close()`. Go has no deterministic destructor, so each also gets a `runtime.SetFinalizer` backstop
  that frees it if the program forgets — a safety net, never the intended path. A writer that was not finished is
  given up when closed, as in C. `Close` is safe to call twice; use after close returns an error, never a crash.
- **Errors are Go `error` values.** One exported sentinel for each status of the C interface, matched with
  `errors.Is`: `ErrFormat`, `ErrKey`, `ErrUnlockRequired`, `ErrAccessExpired`, `ErrFileLocked`, `ErrValidation`,
  `ErrUnsupported`. A file that can't be read or written is wrapped around the underlying `os`/`io` error. The
  concrete type is `*jazmin.Error`, carrying the kind and the C message. These are the same kinds the .NET and Java
  libraries use.
- **Goroutines** follow the C rules: one reader may be used from many goroutines at once; a row stream, a writer and
  a secrets set by one goroutine at a time. The C interface does not keep errors per thread — it was built that way
  for Go, which moves work between threads (c-header.md).
- **Names** are Go's: exported `CamelCase`, options built by functional options (`jazmin.WithKey`) or a small options
  struct, as the package settles in its first PR. What an option *means* is what the JavaScript library calls it, as
  in C and Java.

## How it works

1. **Go calls the C interface. Which way is decision 1 — the central choice of this note.** The two candidates are
   below under the decisions; the rest of this section is written for the recommended one (option A, `purego`), and
   notes where option B (`cgo`) would differ.
2. **The native library travels with the module**, one prebuilt file per system — Linux (amd64, arm64), macOS
   (arm64, amd64) and Windows (amd64) — embedded with `//go:embed`. On first use the module copies the right one to a
   folder of the user's own and loads it, exactly as the Java jar does (about 40 ms, once). An environment variable,
   `JAZMIN_LIBRARY`, names a library to load instead, for systems that forbid extraction or that are not in the list.
   *(Option B links the Rust static library into the Go binary at build time, so there is nothing to extract and the
   result is one static binary — see decision 1.)*
3. **It checks the C library's version when it loads it** (`jazmin_abi_version`) and refuses one it was not built
   for, with a message that names both versions. The same check Java makes.
4. **Rows are an Arrow IPC stream**, as in C and Java: an `io.Reader` to read and an `io.Reader` or `[]byte` to write.
   The module passes the bytes and does not read them itself. Apache Arrow for Go
   (`github.com/apache/arrow-go`) reads and writes IPC streams; the module's tests and examples use it, but it is not
   a dependency of the module (decision 3).
5. **Options are Go values; the JSON is built inside.** A caller never writes JSON for options. Two things stay JSON
   text, because they are JAZMIN's own languages and are identical in every binding: a **filter** (spec 9) and an
   **export shape** (spec 10.4). What the file says of itself comes back as Go structs (`FileDescription`, `Column`,
   `StoredFile`, `Lock`, …), decoded from the C library's JSON by `encoding/json`.
6. **Secrets never go into JSON**, as in C and Java. A key, a password or an unlock token is given to an option as a
   `string` or `[]byte`; the module puts each into a `jazmin_secrets` set under a name of its own making and frees the
   set when the call ends. No secret appears in an error message.

## What a user needs

With option A (`purego`, recommended):

- **Go 1.21 or later.** CI tests the two most recent minor releases, as Go's own support policy does.
- **No C compiler, and no `cgo`.** The module builds with `CGO_ENABLED=0`, cross-compiles like any pure-Go module,
  and runs on the five systems above. This is the Go equivalent of Python's wheels and Java's lib-in-the-jar: nothing
  to compile per platform. It is why option A is recommended.
- **A writable folder for the extracted library on first use**, or `JAZMIN_LIBRARY` set, on a read-only or `noexec`
  filesystem (distroless, some containers). This is the one cost of option A, and the reason option B exists.
- **For rows: Apache Arrow for Go**, which the user adds, exactly as a Java user adds Apache Arrow.

With option B (`cgo`) the trade is reversed: a **C toolchain at build time** and `CGO_ENABLED=1`, in return for a
single static binary, no extraction and no module dependency. See decision 1.

## What the module depends on

- **Option A:** one module dependency, `github.com/ebitengine/purego`, pinned and audited in CI. This is the first Go
  dependency and needs the owner's sign-off as an exception to "no runtime dependencies"
  ([CONTRIBUTING](../CONTRIBUTING.md)) — the same kind of exception the Rust core was given for its cryptography and
  compression crates ([more-languages.md](more-languages.md), decisions 4 and 5). Apache Arrow for Go is used by the
  tests and the examples only, never by the module itself.
- **Option B:** nothing but the Go standard library and the bundled static archive. `cgo` is part of the Go
  toolchain, not a dependency.

Either way, the module carries no code that understands the format; all of that is the Rust core.

## Steps

Each is one pull request, as for C and Java.

1. **Reading.** `go/` in the repository, its own `go.mod`. Every reading function of the C interface; a runner for
   the conformance suite's reading levels, which reads rows with Apache Arrow for Go; CI on Linux, Windows and macOS
   on the two tested Go versions; an example (`go/examples`) and a row in [SAMPLES.md](../SAMPLES.md); a section in
   the [user guide](../USER-GUIDE.md). Time and memory measured against the C interface and the Python package on the
   same file, several runs, figures in the PR.
2. **Writing.** New files, appends, updates and change files, keys and secrets. The suite's `write` and `sequences`
   levels through Go, and the files it writes read by the JavaScript and .NET libraries in CI.
3. **Packaging.** The module with the native library for the five systems embedded (option A) or the static archives
   bundled (option B), built and proven by CI running both examples from a clean checkout on each system. Publishing
   is a release and is the owner's (decision 6): the step stops at a module CI builds and tests.

## Not in the first version

- **Rows as Go values without Apache Arrow** (a row as a `map[string]any`, or as a struct of the caller's). Mirrors
  Java decision 3: Arrow-only first; a small optional helper can come later, or a reader of our own, neither proposed
  now. A user who wants a few rows as values can `Export` and read the JSON meanwhile.
- **Progress reports and cancellation on long writes** (`jazmin_writer_on_progress`). Deferred as in Java and C; it
  needs a C callback from Go (`purego.NewCallback`, or a `//export`ed function under `cgo`) and is added behind the
  same API later.
- **Files that are not on disk or in memory**, as in C.
- **GOOS/GOARCH outside the five systems above.** Others work if the user supplies a library with `JAZMIN_LIBRARY`
  (option A) or builds the core for that target (option B).

## How it is tested

| Check | Where |
|---|---|
| The conformance suite's reading levels through Go, rows read with Apache Arrow for Go | Linux, Windows, macOS; two Go versions |
| The `write` and `sequences` levels through Go (step 2), the files then read by JavaScript and .NET | Linux (written and read), Windows and macOS (written) |
| Each handle closed twice, used after it was closed, and never closed: an error or nothing, never a crash | All three |
| One reader used from several goroutines at once (`go test -race`) | All three |
| Every error kind (`errors.Is`), from a file that causes it | All three |
| No message repeats a key, a password or a token | All three |
| A C library of another ABI version is refused by name | Linux |
| `CGO_ENABLED=0` builds and runs (option A), or a static binary is produced (option B) | All three |
| Time and memory against the C interface and the Python package, several runs | Linux, figures in the PR |

## Decisions for the owner

1. **How Go calls the C interface. Decided (owner, 2026-12-29): A, `purego`.** This is the one real choice; the rest
   follows from it.

   | Option | For | Against |
   |---|---|---|
   | **A. `purego` + an embedded library** (recommended) | No C compiler for the user; `CGO_ENABLED=0` pure builds and easy cross-compilation, which Go users prize; no C code of ours; mirrors Java's "bundle the library, load on first use, no code in between" exactly | One module dependency (`purego`), the first Go dependency — needs the exception in "What the module depends on". Writes the library to a temp folder on first use, which fails on read-only/`noexec` filesystems unless `JAZMIN_LIBRARY` is set. Dynamic link only |
   | **B. `cgo` + a bundled static library** | No module dependency; links the Rust core statically into one self-contained binary; nothing extracted at runtime, so it works on read-only/distroless images; the common Go-wraps-Rust pattern | A C toolchain and `CGO_ENABLED=1` at **build** time for the user — the per-platform compile step JAZMIN has avoided everywhere else (Python wheels, the Java jar). Harder cross-compilation (a cross C toolchain). Slower builds |
   | C. Require the user to install `libjazmin` | Smallest module | Every user installs a native library first; not what a Go user expects. Rejected |

   Recommended: **A**, because "nothing to compile per platform for the user" is the principle behind the pure JS/.NET
   installs, the Python wheels and the Java jar, and A is the Go form of it. The cost is one audited dependency and the
   temp-extraction caveat. If read-only deployment turns out to matter, **B can be added later behind the same package
   API** (a build tag), as java.md said JNI could be added behind the Java classes — the two are not mutually
   exclusive at the API level.

   **Decided (owner, 2026-12-29): A.** Option B stays on record as the later-if-needed alternative behind the same API.

2. **In this repository, as `go/` with its own `go.mod`** (beside `python/`, `java/`, `rust/`), so one CI run proves
   it against the same commit as the core and the suite? Recommended, as for every other binding.

3. **Rows as an Arrow IPC stream only in the first version**, with Apache Arrow for Go as a test/example dependency,
   not a module dependency? Recommended, matching Java decision 3.

4. **The dependency exception for option A** (`github.com/ebitengine/purego`, pinned, CI-audited for known
   vulnerabilities): agreed, as the core's crypto/compression crates were, and the module otherwise keeps "no runtime
   dependencies"? Needed only if decision 1 is A. **Decided (owner, 2026-12-29): accepted** (decision 1 is A).

5. **The module path.** Go modules are named by where they are fetched from. Two candidates:
   - a vanity path, `go.smithsoft.co.za/jazmin`, served by a `go-import` meta tag on the domain the owner already
     holds — matches the Java group `za.co.smithsoft` and is independent of the hosting;
   - the repository path, `github.com/<org>/<repo>/go`, which needs no meta-tag server.

   The package name is `jazmin` either way. Which path? (The vanity path is the owner's to set up, like the Maven
   group and the PyPI name.)

   **Decided (owner, 2026-12-29): `go.smithsoft.co.za/jazmin`**, the vanity path. It needs a one-time `go-import`
   meta tag served on `smithsoft.co.za` (the owner's, at release time, like the Maven group and the PyPI name); the
   build and the suite in step 1 do not need it, since they refer to the module by its own path locally.

6. **Not published until the owner says so.** Steps 1 and 2 build and test it in the repository. "Publishing" a Go
   module is pushing a version tag so the module proxy and `pkg.go.dev` pick it up — a release, and the owner's, as
   for every package. Step 3 stops at a module CI builds. The release procedure would be added to
   [CONTRIBUTING](../CONTRIBUTING.md) ("Releasing"), beside the Python and Java ones.

7. **Go version floor: 1.21, with the two most recent minor releases tested in CI**? Recommended; it tracks Go's own
   support window, as Java tracks its long-term releases.
