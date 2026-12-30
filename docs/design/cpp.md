# JAZMIN for C++

Status: **approved by the owner, 2026-12-30.** All of decisions 1 to 8 are taken as recommended below — decision 1:
one release line, `c-v0.1.0`, the archive carrying the C library and the header together; decision 2: archives per
system (option A), with B in the README and C later. The work begins with step 1 (the C library given out). Approved
as [java.md](java.md) was before the Java library and [go.md](go.md) before the Go module. Phase 3 of
[the roadmap](../ROADMAP.md) ("new languages, on a now-complete C interface: #570 Go → #572 C++ → #571 Swift"), and
step 6 of [more-languages.md](more-languages.md) ("Go, Swift and C++ come almost free once the core has a C header").
Issue #572. **No change to the file format, to the Rust core, to the C interface, or to any other library** — this
note adds a C++ layer over the existing C interface, and the machinery to give the C library out, and nothing else.

No speed or memory figure appears here, because nothing has been built or measured. The steps below say what each
must measure, as the Python, C, Java and Go notes did.

## What it is

A header-only C++ layer, `jazmin.hpp`, over the C interface ([rust/jazmin-c](../../rust/jazmin-c/README.md)). It frees
what it is given by itself (RAII), gives errors as C++ errors, and takes C++ types. It has no C++ code that knows the
file format: the Rust core does the work, as it does for Python, C, Java and Go, so C++ reads and writes exactly what
the others do and passes the same conformance suite.

The header is a layer, not a second library to build or ship: it is compiled into the user's program, over the C
library. The C interface already compiles as C++ — the header is `extern "C"`-guarded, and CI builds
`rust/jazmin-c/tests/every_function.c` as C++17 with warnings as errors on Linux, macOS and Windows — so a C++ program
can call it today, freeing every reader, stream, writer, buffer, error and secrets set by hand, on every path,
exceptions included. This note is the layer that means its users do not have to
([c-header.md](c-header.md), "Safety": "The packages on top of it exist so that their users can't").

The JavaScript, .NET, Python, C, Java and Go libraries do not change. This is a sibling of [java.md](java.md) and
[go.md](go.md): the same core, the same C interface, the same proof. Where a decision here matches theirs, it says so.

One thing C++ needs that Go did not: **the C library must be given out first.** A header-only layer is of no use
without the C library, and today the C library is built from this repository only
([rust/jazmin-c/README.md](../../rust/jazmin-c/README.md): "It is not published"). So decision 2 — how the C library
reaches a C++ program — is the C library's first release on its own, and the first step of the work.

## How it looks to a C++ programmer

A sketch; the exact names are settled in the first pull request.

```cpp
#include <jazmin.hpp>

auto reader = jazmin::open("people.jzm", jazmin::open_options{}.key(key));
std::uint64_t n = reader.count(R"({"country": "ZA"})");

auto rows = reader.query(jazmin::query{}.filter(R"({"country": "ZA"})").select({"id", "name"}).limit(10));
while (auto piece = rows.next()) {
    use(piece->data(), piece->size());   // the next bytes of an Arrow IPC stream
}

auto writer = jazmin::create("new.jzm", jazmin::create_options{}.columns(columns).key(key));
writer.rows(arrow_bytes);                // bytes of an Arrow IPC stream
jazmin::written done = writer.finish();  // gives up the file if the writer is destroyed before finish()
```

- **Names** are the standard library's style: `snake_case`, in the namespace `jazmin`. What an option is called in its
  JSON is what the JavaScript library calls it, as in C, Java and Go.
- **RAII.** `jazmin::reader`, `jazmin::stream`, `jazmin::writer`, `jazmin::secrets` and `jazmin::buffer` each hold their
  C object and free it in the destructor with the matching `_free` function. They can be moved, not copied. `close()`
  frees sooner; closing twice is fine; a call on an object that was moved from or closed is a `jazmin::error`, not a
  crash. A writer destroyed before `finish()` gives the file up, and the file that was there is as it was (the C
  interface's rule). A stream works after its reader is destroyed, as in C. A `jazmin_error` is freed as soon as its
  message is copied.
- **Errors are C++ errors, exceptions by default:** `jazmin::error` (from `std::runtime_error`) carries the kind and
  the message, with a derived class per kind (`key_error`, `file_locked_error`, …), mapped from the C statuses as Java
  maps them (the table under decision 3). A program built with `-fno-exceptions` uses the `error_info&` overloads
  instead (decision 3).
- **Threads, as the C interface defines them:** a `const jazmin::reader&` may be used from several threads at once; a
  stream, a writer and a secrets set by one thread at a time. There is no lock inside — C++ programs do not expect one
  and would pay for it on every call; the README says so, as the C interface does.
- **Options are C++ types; the JSON is made inside**, as Java's option classes are. A filter (spec 9) and an export
  shape (spec 10.4) stay JSON text, because they are the same text in every library and in the user guide. What the
  file says of itself comes back as C++ structs (`description`, `files`, `access`, …), read from the C library's JSON.
- **Bytes** given to C are a pointer and a length (`const std::uint8_t*`, `std::size_t`, or a `std::span` where C++20
  is there); bytes from C are a `jazmin::buffer` that frees itself and gives `data()`, `size()` and `str()`, copying
  nothing unless the caller asks.
- **Secrets** (keys, passwords, tokens) are a `jazmin::secret`, with no `operator<<` and no conversion to text, that
  overwrites its bytes with zeros when destroyed. Each goes to C as a parameter of its own or in a `jazmin_secrets`
  set under a name the wrapper makes — never in JSON — and no error message repeats one.
- **Rows as Arrow are optional.** The core header passes Arrow IPC bytes and needs no Arrow. A second header,
  `jazmin_arrow.hpp`, used only when the program has Arrow C++, wraps a stream for
  `arrow::ipc::RecordBatchStreamReader` and writes rows from a `RecordBatchReader` (decision 6).

## How it works

1. **The header calls the C interface.** Every function is a few lines over its C function: it turns C++ arguments into
   C ones (paths to UTF-8, options to JSON, secrets into a `jazmin_secrets` set), makes the call, turns a non-OK status
   into an error (an exception or an `error_info`), and wraps what comes back (a handle in an RAII type, bytes in a
   `jazmin::buffer`, JSON into a struct).
2. **RAII frees everything.** Each handle lives in a move-only holder whose deleter calls the C `_free`; the destructor
   frees, `close()` frees sooner, and a moved-from or closed object is empty and refuses use with an error.
3. **It checks the C interface version two ways.** At compile time a `static_assert` that `JAZMIN_ABI_VERSION` is the
   one the header was written for; at run time, once on first use, `jazmin_abi_version()` against that same number,
   refusing a C library of another version with a message that names both — the same check Java and Go make.
4. **Rows are an Arrow IPC stream** in bytes, as in C, Java and Go: the header passes the bytes and does not read them.
   The C interface gives an Arrow **IPC stream**, not Arrow's C data interface (`ArrowArrayStream`), so a reader of it
   is `arrow::ipc::RecordBatchStreamReader`, not `arrow::ImportRecordBatchReader` — in the optional `jazmin_arrow.hpp`,
   never in `jazmin.hpp`.
5. **Options are C++ values; the JSON is built inside** (decision 5), so a caller never writes a name by hand and a
   secret cannot reach the JSON by mistake. Filters and export shapes are the exception, as in the other libraries.
6. **Secrets never go into JSON**, as in C, Java and Go.

## What a user needs

- **A C++17 compiler** (decision 4): GCC, Clang, Apple Clang or MSVC. Tested as C++17 and C++20; `std::span` and
  `std::u8string` are used where C++20 is there.
- **The C library for their system**, which the archives of decision 2 carry (shared or static), with the headers, the
  CMake config and `jazmin.pc`. Nothing downloads at build time.
- **For rows: Arrow C++**, which the user adds and includes through `jazmin_arrow.hpp`, exactly as a Java user adds
  Apache Arrow — never pulled in by `jazmin.hpp` itself.
- **CMake or pkg-config.** `find_package(jazmin 0.1 CONFIG REQUIRED)` gives `jazmin::c` (the C library),
  `jazmin::jazmin` (the header, an interface target on `jazmin::c`) and, when Arrow C++ is found, `jazmin::arrow`; or
  `pkg-config --cflags --libs jazmin` for a program that does not use CMake.

## What the header depends on

- `jazmin.hpp` depends on **nothing but the C++ standard library and the C library** (`jazmin.h`). No third-party
  dependency, which is the rule the other libraries' users have.
- The **test runner** needs, for the tests only, a JSON parser for the cases and an Arrow reader for the rows. Arrow
  C++ is large to build in CI; nanoarrow (with its IPC reader) is a small, pinned alternative used by the tests. Neither
  is needed by a user of `jazmin.hpp`.
- **Arrow C++** is used by `jazmin_arrow.hpp` and by one test job, never by the core header (decision 6).

## How the C library reaches a C++ program

This is decision 2, and the C library's first release on its own. It publishes the C interface for the first time, with
"may still change until 1.0" ([c-header.md](c-header.md), decision 5).

| Option | How | Security | Cost |
|---|---|---|---|
| **A. Archives per system, with each release** (recommended) | One archive per system holding `include/jazmin.h`, `jazmin.hpp`, `jazmin_arrow.hpp`, the shared and static libraries (`.so`/`.a`, `.dylib`/`.a`, `.dll`/import-lib/`.lib`), `lib/cmake/jazmin/*.cmake` and `lib/pkgconfig/jazmin.pc` | Built in CI from the tag with the shared build of #570; the SHA-256 of each archive in the release notes, with a build-provenance record. Nothing downloads at build time | A release line for the C library, which the owner approves; the C interface becomes public |
| B. CMake builds the Rust code | `FetchContent` of this repository, building `rust/jazmin-c` with cargo (Corrosion or a custom command) | Nothing prebuilt to trust | Needs the Rust toolchain (`rust/rust-toolchain.toml`), a C compiler, and on Windows NASM or AWS-LC's prebuilt objects ([core-cryptography.md](core-cryptography.md)) |
| C. vcpkg and Conan | A port or recipe that builds from source | As B, through each registry's review | Later, if users ask (decision 8) |

**Recommended: A**, archives per system, with **B written in the README** for systems the archives do not cover
(Alpine, Windows on arm64), and C later. A static link needs the system libraries the Rust core uses; the CMake config
and `jazmin.pc` (`Libs.private`) list them, taken from `rustc --print native-static-libs` when the archive is built,
never guessed. A program that links two Rust static libraries can fail to link (each carries the Rust standard
library); the README says so and points to the shared library.

## Steps

Each is one pull request, as for C, Java and Go. Nothing binary is committed; the archives are built in CI.

1. **The C library, given out.** The shared build (with #570) that builds `rust/jazmin-c` for every system — Linux
   x86-64 and arm64 (glibc 2.28), macOS arm64 and x86-64, Windows x86-64 — and packs an archive per system with the
   headers, the CMake config and `jazmin.pc`; a program built and run **from an archive alone**, with `find_package`
   and with `pkg-config`, on each system (as "Use the jar" does for Java). The release workflow
   (`.github/workflows/c-package.yml`) prints each archive's SHA-256 and, only for a tag and after the owner's approval
   in the `release` environment, attaches them. Publishing waits for the owner.
2. **`jazmin.hpp`, reading.** The RAII types and errors, every reading function of the C interface, and the conformance
   suite's reading levels through the wrapper — `plain`, `query`, `encrypted`, `shared`, `files`, `signed`, `merged`,
   each file by its path and from bytes, as Java's `ConformanceTest`. Damaged files refused (every file in
   `spec/fixtures/damaged`), a brief fuzz target, the `error_info&` overloads and one build with `JAZMIN_NO_EXCEPTIONS`,
   under AddressSanitizer, UndefinedBehaviorSanitizer and valgrind, on GCC/Clang/Apple-Clang/MSVC and C++17/C++20. Time
   and memory measured against C, Java and Python on the same file, in one session, several runs.
3. **`jazmin.hpp`, writing.** `create`/`append`/`update` with the option types; a writer's `rows`/`upsert`/`csv`/
   `upsert_csv`/`file`/`finish`; `write_changes` and `apply_changes`; key generation and `rotate_key`/
   `rotate_owner_key`; `arrow_columns` and `csv_columns`. The `write` and `sequences` levels, the CSV vectors
   (`spec/conformance/csv.json`) and the new-key checks; the files it writes read by the JavaScript and .NET libraries
   in CI (folder `cpp/`, as Java's). ThreadSanitizer on the one-reader-many-threads test.
4. **`jazmin_arrow.hpp`.** The optional Arrow C++ header, its one test job and the examples (`cpp/examples/read.cpp`,
   `write.cpp`), with reading into Arrow record batches measured against pyarrow on the same stream.

## Not in the first version

- **A C++ reader of the format.** The header calls the Rust core and has no C++ code that knows the format.
- **Rows as C++ values without Arrow** (a row as a struct or a map). As in Java and Go: Arrow-only first.
- **C++20 modules, coroutines and `async`.**
- **vcpkg and Conan** (decision 8), and **Alpine and Windows-on-arm64 archives** (option B covers them).
- **Progress reports, stopping a long call, and the owner's side of online keys.** They need C-interface additions
  first (#570, "Before starting"), and are added behind the same API later, as in C, Java and Go.
- **Any change to the C interface, the Rust core, Java or the file format**, and moving Java onto the shared build.

## Decisions

**All taken as recommended, by the owner, 2026-12-30.** Each carries its recommendation below.

1. **The release line.** **A (recommended):** one line for the C library and the C++ header together, `c-v0.1.0`, the
   archive carrying both — the header is only a layer on the C library and a user takes both at once. **B:** two lines
   (`c-v…` and `cpp-v…`), which is more releases to approve and a table of which header goes with which library.
2. **How the C library reaches C++ users** (the table above). **Recommended: A**, archives per system with each
   release, B in the README, C later. This publishes the C interface for the first time.
3. **Exceptions.** **Recommended: both** — exceptions by default, and an `error_info&` last-argument `noexcept`
   overload of every fallible function, as `std::filesystem` offers alongside its throwing forms; with
   `JAZMIN_NO_EXCEPTIONS` defined only the overloads are declared, so `-fno-exceptions` builds. A `std::error_category`
   turns a kind into a `std::error_code`. The kind mapping:

   | C status | Java | C++ |
   |---|---|---|
   | `JAZMIN_FORMAT` (1) | `JazminFormatException` | `jazmin::format_error` |
   | `JAZMIN_KEY` (2) | `JazminKeyException` | `jazmin::key_error` |
   | `JAZMIN_UNLOCK_REQUIRED` (3) | `JazminUnlockRequiredException` | `jazmin::unlock_required_error` (from `key_error`) |
   | `JAZMIN_ACCESS_EXPIRED` (4) | `JazminAccessExpiredException` | `jazmin::access_expired_error` (from `key_error`) |
   | `JAZMIN_FILE_LOCKED` (5) | `JazminFileLockedException` | `jazmin::file_locked_error` (from `key_error`) |
   | `JAZMIN_VALIDATION` (6) | `JazminValidationException` | `jazmin::validation_error` |
   | `JAZMIN_UNSUPPORTED` (7) | `JazminUnsupportedException` | `jazmin::unsupported_error` |
   | `JAZMIN_IO` (8) | `IOException` | `jazmin::io_error` |
   | `JAZMIN_INTERNAL` (99) and any other | `JazminException` | `jazmin::error` |

4. **The C++ standard.** **Recommended: C++17 at least** (what CI already compiles the header as), tested with C++20
   too, with `std::span` and `std::u8string` used where C++20 is there.
5. **JSON inside the header.** **A (recommended):** a small JSON writer and reader inside the header, as Java has
   (`Json.java`, 386 lines) — no dependency, the rule for the other libraries. **B:** nlohmann/json as a dependency,
   well known but one every user must have at an agreeing version. **C:** no JSON in the header, options as JSON text
   written by the caller as in C — simplest, but every name mistake shows only at run time and a secret could reach the
   text by mistake.
6. **Arrow.** **Recommended:** an optional `jazmin_arrow.hpp` for Arrow C++, never needed by `jazmin.hpp`, as Java
   keeps Arrow out of its jar. Other option: no Arrow header, an example in the README only.
7. **What the first release covers.** **Recommended: every function of the header** (Java 0.2.0's set — Java calls all
   40). Each C++ function is a few lines over its C function, so leaving writing out saves little. Other option:
   reading first.
8. **vcpkg and Conan.** **Recommended: not now**; when users ask, each as its own issue.
