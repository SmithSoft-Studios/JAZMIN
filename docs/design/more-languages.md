# More languages: Python first, on one shared core, proved by a conformance suite

Status: **decided by the owner on 2026-12-14** (the cryptography library, decision 4, included: aws-lc-rs). Step 1: the
conformance suite is in [spec/conformance](../../spec/conformance/README.md), with the levels `plain`, `query` and
`encrypted`, and both libraries pass it. Step 2 has started: the core in [rust/jazmin](../../rust/jazmin/README.md)
passes the levels `plain`, `query` (with chunk statistics and both kinds of index) and
`encrypted`. The Python package, [python](../../python/README.md), reads through the core and passes the same levels;
its first release is 0.1.0. Task L-1 in [TASKS.md](../TASKS.md). Nothing
here changes the file format, the JavaScript library or the .NET library.

No figure for Rust or Python appears in this note, because nothing has been built or measured. Each step below says
what it must measure.

## Today

- JAZMIN has two libraries, JavaScript and .NET. Each is written in its own language with no runtime dependencies,
  about 22,000 and 27,000 lines of source.
- They are kept in step by hand: a change to what files or filters do is made twice, with matching tests.
- The proof that they agree is `spec/fixtures`: 61 entries, among them the same data written by each library, 22
  damaged files a reader must refuse, and the signed files of spec 6.9.
- The expected results are split. Some are data (`dataset.json`, `nested-filters.json`, `shape-expected.json`,
  `publisher/expected.json`). The rest are written twice as code: in `js/test/fixture-helpers.js` and in
  `dotnet/tests/Jazmin.Tests/InteropTests.cs` (which key sees which rows and columns, which rows an appended file
  still holds, the files a document carries).

A third implementation cannot use the half that is code. It would have to copy it a third time.

## What stays as it is

**The JavaScript and .NET libraries stay native and stay the reference.** They are not replaced, wrapped or rebuilt on
the new core:

- A native core is no faster where the measured gaps are (task P-25).
- It would end the pure installs (`npm install`, `dotnet add package`, nothing to compile or download per platform).
- The browser reader and the viewer are JavaScript and have to stay so.

The new core serves only the languages JAZMIN does not have yet. There are then three implementations of the format:
JavaScript, .NET and the core, with every other language on top of the core.

## The proposal in short

1. **A conformance suite**: the fixtures with their expected results as data, so an implementation can prove itself
   from the spec and the suite alone. The JavaScript and .NET tests move onto it first.
2. **One core written in Rust**, reading first.
3. **A Python package on that core.** Python is the first new language.
4. Then shared files, embedded files and signature checks; then writing.
5. Then a C header on the same core, and through it Java, Go, Swift and C++.

## Why Python first

- JAZMIN holds lists of records. The people who move records between formats work mostly in Python: scripts,
  notebooks, pandas, data pipelines. Reading a `.jzm` into a DataFrame is the feature most likely to bring new users.
- It is a third package index, with a different audience from npm and NuGet.
- Java users are mostly teams that adopt a format after it is established. Go, Swift and C++ come almost free once
  the core has a C header.

## Why one core in Rust, and not a library per language

| Option | For | Against |
|---|---|---|
| **A. Rust core, thin bindings per language** (recommended) | One more implementation to keep in step, not one per language. Memory-safe when reading untrusted files, which spec 11 demands ("never a crash or an over-read"). Python wheels need no compiler on the user's machine | A new language in the repository. A build per platform for each release |
| B. Pure Python library | Simple install. Easy for Python users to read | A third full copy that serves Python alone. Byte-level decoding in Python is slow; the speed would have to come from C extensions anyway |
| C. Python calling the .NET or Node library | Little new code | Every user must install a second runtime. Not acceptable for a package |
| D. Core in C | Reaches every language | Hand-managed memory in the code that reads untrusted files |
| E. Rust core for everything, JavaScript and .NET included | One implementation | Rejected above: loses the pure installs and the browser reader for no measured gain |

Rust has no AES-GCM, HKDF, PBKDF2, ECDSA, Deflate or Brotli of its own; they come from published crates. That
needs two decisions from the owner (4 and 5 below), because both libraries today have **no runtime dependencies** and
use **only the platform's cryptography** ([CONTRIBUTING](../CONTRIBUTING.md), "How we work").

## The conformance suite

### What it is

A folder of **cases**. Each case names a fixture, how to open it, one thing to do, and the result that must come
back. Cases are JSON, so any language reads them with its own test tools. There is no shared runner and no driver
program: each implementation's tests load the cases and run them, as `interop.test.js` and `InteropTests` load the
fixtures today.

```
spec/conformance/
  README.md            the case format, the levels, how an implementation claims a level
  case.schema.json     a JSON Schema for case files
  cases/
    plain/*.json       one file per group of cases
    query/*.json
    encrypted/*.json
    shared/*.json
    files/*.json
    signed/*.json
    write/*.json
```

The fixtures stay where they are, in `spec/fixtures`. The suite adds no copies of them.

### A case

As built (the full description is in [spec/conformance/README.md](../../spec/conformance/README.md)):

```json
{
  "id": "encrypted/key/find",
  "spec": ["7.3", "9.2"],
  "files": ["js-key.jzm", "dotnet-key.jzm", "browser-key.jzm", "js-paged-key.jzm", "dotnet-paged-key.jzm"],
  "open": { "key": { "$ref": "fixtures/keys.json#/key" } },
  "do": { "op": "find", "filter": { "country": "ZA", "score": { "gte": 50 } }, "select": ["id"] },
  "expect": { "rows": [{ "id": "360" }, { "id": "365" }, { "id": "370" }] }
}
```

(The real case expects 20 rows; three are shown.) And a refusal:

```json
{
  "id": "encrypted/refused/key-file-with-an-access-key",
  "spec": ["7.5", "7.6"],
  "files": ["js-key.jzm", "dotnet-key.jzm"],
  "open": { "key": { "$ref": "fixtures/keys.json#/bob" } },
  "do": { "op": "open" },
  "expect": { "error": "key" }
}
```

- **`files`**: the case runs once for each file, and each must give the same result. This is how the suite says
  "the same from either writer".
- **`$ref`** points into a file under `spec/` (here the made-up keys, published on purpose), so no case repeats a
  secret.
- **`spec`** lists the sections a case proves. A section with no case is a visible gap.
- **`do`** is one of a small fixed list, described below.
- **`expect.error`** is a *kind* of error, never its wording. The kinds are the error classes both libraries already
  share: `format`, `key`, `validation`, `access-expired`, `unlock-required`, `file-locked`, `submission-rejected`.

### What a case can do

Built so far: `open`, `describe`, `rows`, `find`, `count`, `get`, `verify` and `read-all` (for damaged files). The
others come with their levels.

| `do` | Result compared |
|---|---|
| `describe` | Tables, columns (name, type, nullable), indexes, row count, sort order, metadata, the header's features |
| `rows` | Every row the key may see, in file order, and the count of hidden rows |
| `find`, `count` | The rows a filter selects (spec 9), and how many, with `select`, `offset`, `limit`, `reverse` |
| `get` | One row by its number |
| `files` | The embedded files the key may see: path, actions, size, and the SHA-256 of the bytes |
| `shape` | The JSON an export shape gives (spec 10.4) |
| `verify` | The result of checking a whole file, and for signed files the answer of spec 6.9.8 |
| `apply` | A change file applied to a copy of a document (spec 7.9): what was updated, added, deleted, refused |
| `write` | See "Writers" below |

Only results are compared. How a reader got there (which index, how many bytes) is not part of the suite; the
benchmarks keep checking that for the two reference libraries.

### How values are written in a case

The form `dataset.json` already uses, which is the JSON mapping of spec 10.1 made exact:

| Type | In a case |
|---|---|
| `int` | A string of digits (`"360"`), so that values beyond 2^53 survive every JSON parser |
| `decimal` | A string, the canonical text of spec 5.1 (`"12.50"`) |
| `float` | A JSON number; NaN and ±Infinity as the strings `"NaN"`, `"Infinity"`, `"-Infinity"` |
| `datetime` | `"YYYY-MM-DDTHH:mm:ss.sssZ"` |
| `binary` | base64 |
| `bool`, `string`, `json` | As JSON |
| `list`, `object` | An array, or an object with every field in position order, their items in these same forms |

Rows are compared value by value after parsing. No hash of rows is used, so number formatting cannot make two
correct implementations disagree. The fixtures are small (500 rows), so expected rows are written out in full.

### Levels

An implementation claims levels, and its README lists them. A level is passed when every case in it passes.

| Level | Covers | Spec |
|---|---|---|
| `plain` | Layout, sections, both codecs, every type, chunks, nested columns, several tables, appended and deleted rows, statistics. Refuses every file in `damaged/` with a format error, and a file that lists a reader feature it does not know | 4, 5, 6.1-6.7, 11, 12 |
| `query` | Filters, sorted and trigram indexes (results equal a full scan), sort orders, paging | 8, 9, 6.7 |
| `encrypted` | Files with a key or a password; wrong and missing keys | 7.1-7.5 |
| `shared` | Access-controlled files: each key's rows and columns, expiry, unlock tokens, masked columns | 7.6-7.8 |
| `files` | Embedded files and their actions, package settings, export shapes, saved shapes | 6.8, 10.4 |
| `signed` | Publisher signatures: every file in `publisher/` gives the answer in its `expected.json` | 6.9 |
| `write`, `write-encrypted`, `write-shared`, `append`, `changes` | Writing (below) | 11, 7.9 |

A reader that passes `plain` alone is honest and safe: by spec 12 it refuses what it does not understand, naming
the feature.

### Writers

Two writers never produce the same bytes: nonces and salts are random, and compressors differ. So a writer is not
compared byte for byte. A `write` case gives the rows and options; the implementation writes the file; then the
**JavaScript and .NET libraries read it** in CI, check it whole (`verify`), and compare its rows with the case. This
is what the two libraries already do for each other.

Built (2026-12-18): the level `write` (spec/conformance/README.md, "Writing"). A case's checks are reads in the
other levels' form, so every reader already runs them; the JavaScript library writes the expected results. The
JavaScript, .NET, core and Python tests each write every case and read it back, and in CI the JavaScript and .NET
libraries read what the core wrote.

Built (2026-12-18): the level `signed` in the core and the Python package (`verify_publisher`). Like the JavaScript
and .NET libraries, the core reads certificates with a strict DER reader of its own and builds in no roots; the
suite's test roots reach it only through a function for this repository's tests.

### Where expected results come from

An expected result enters the suite only when **the JavaScript and .NET libraries each produce it on their own**.
A script writes the result from one library; the other library's tests must then pass the case unchanged. Where they
disagree, the spec decides, and the loser has a bug. Where the spec does not say, that is a gap in the spec: it gets
an issue and the RFC gets the missing sentence. Finding those gaps is half the value of the suite.

### Not in the suite

Speed, memory and bytes read; the shape of each library's API; the viewer and Scout; hosting and key services.

## The core

- **Where:** in this repository, as `rust/` (the core) and `python/` (the package). The fixtures, the spec and the
  suite are here, and one CI run then proves all three implementations against the same commit.
- **First scope:** open, `describe`, `rows`, `find`, `get`, `verify`; levels `plain`, `query` and `encrypted`.
  Reading only.
- **Untrusted input:** no `unsafe` code in the decoders. The same fuzzing as the two libraries (damaged sections
  given a correct CRC again), and every file in `spec/fixtures/damaged`.
- **Memory first:** a reader holds one chunk at a time, as spec 11 asks. The first PR measures time and peak memory
  against the .NET and JavaScript libraries on the benchmark's 200,000 rows, several runs each.
- **Dependencies:** as few as possible, each named in the PR that adds it, pinned, and checked in CI for known
  vulnerabilities. Likely needs: AES-GCM, HKDF, PBKDF2, SHA-256 and (for `signed`) ECDSA P-256; Deflate and Brotli.
  The Protocol Buffers and CRC-32 code can be written by hand, as `js/src/proto.js` does.
- **Cryptography:** still no cryptography of our own. Which crates to trust is decision 4; the choice is made in a
  short comparison (who maintains each, what independent review it has had, how it builds on each platform) before
  any code uses one, and the second-reviewer rule for key code applies to the core as well.

## The Python package

How it could read (a sketch; names are settled in its own PR):

```python
import jazmin

with jazmin.open("customers.jzm", key=key) as reader:
    for row in reader.find({"country": "ZA", "name": {"icontains": "smith"}}):
        print(row["name"])

    frame = reader.to_pandas()        # only when pandas is installed
```

- **Filters** are the spec's own filter language (spec 9), as Python dicts. The same filter works in all three
  languages.
- **Types:** `int` to `int`, `decimal` to `decimal.Decimal`, `datetime` to a UTC `datetime`, `binary` to `bytes`,
  `json`, lists and objects to Python values.
- **Tables for analysis:** pandas and Arrow are optional extras, never required by `pip install`.
- **Wheels:** built in CI for Windows, macOS and Linux, so that installing needs no compiler.
- **Names:** `jazmin` was free on PyPI and on crates.io on 2026-12-13 (both answered "not found"). PyPI may still
  refuse it as too close to an existing name, as npm did; then the fallback is a prefixed name.

## Steps

Each step has its own issue and pull requests, and its own go-ahead.

| Step | What | Done when |
|---|---|---|
| 0 | This note | The owner has answered the decisions below |
| 1 | The conformance suite for the reading levels. The JavaScript and .NET tests read their expectations from it; the constants written twice in test code go | Both libraries pass every case in CI. No library code changes. Spec gaps found are listed as issues |
| 2 | Rust core, reading: `plain`, `query`, `encrypted` | Passes those levels and the damaged files; fuzzed; time and memory measured beside the two libraries |
| 3 | Python package 0.1, read-only | Installs from a wheel into an empty environment on the three systems and runs a quickstart; guide section and sample added |
| 4 | `shared`, `files`, `signed` | Passes those levels |
| 5 | Writing: the `write` levels, then `append` and `changes` | The JavaScript and .NET libraries read every file it writes |
| 6 | A C header on the core ([c-header.md](c-header.md), decided 2026-12-20), then Java | Each binding passes the levels it claims |

Step 1 is useful by itself, even if no new language follows: it removes the expectations that are written twice,
and it tests the spec.

The further languages this step opened up are phase 3 of [the roadmap](../ROADMAP.md): Go (merged, `go.md`), C++
(`cpp.md`, in progress — step 1 gives the C library out as a per-system archive) and Swift next. Each is design-first
and binds the same C header.

## What it costs

- **A third implementation to keep in step.** A format addition is then built three times, or the core trails. It
  may trail safely: a file using a reader feature the core does not know is refused by name (spec 12). The suite's
  levels say exactly how far each implementation has come.
- **A longer CI run and a larger release** (wheels for three systems, two more package indexes).
- **Time not spent on other work.** Steps 2 to 5 are the largest item on the roadmap.

## Risks

| Risk | Answer |
|---|---|
| The spec is not enough to build from; the core ends up copying the JavaScript code's behaviour | Step 1 exists to find this early. Every gap becomes spec text |
| A wrong choice of cryptography crate | Decision 4, made before any code, with a second reviewer |
| The core reads a damaged file wrongly | No `unsafe` in decoders, the fuzzers, the damaged fixtures |
| Python results differ subtly from the other two (decimals, dates, big integers) | The value forms above are exact, and `plain` has a case for every type at its limits |
| PyPI refuses the name | Check by reserving the name early (decision 7) |

## Decisions for the owner

Decided by the owner on 2026-12-14: **yes to 1, 2, 3, 5, 6 and 8**, and 7 as written under it. Decision 4 was made the same day, from a written
comparison of the crates: see it below.

1. **Python first, on a Rust core** (option A)? Recommended.
2. **In this repository** (`rust/`, `python/`), not a new one? Recommended, so one CI run proves all three.
3. **Step 1 first, as its own piece of work**: the conformance suite, with the JavaScript and .NET tests moved onto
   it, before any Rust? Recommended.
4. **Cryptography for the core:** agree that the core uses published, reviewed crates (there is no platform
   cryptography in Rust), chosen in a written comparison that you approve before use?
   **Decided (owner, 2026-12-14): aws-lc-rs**, from the comparison in [core-cryptography.md](core-cryptography.md).
5. **Dependencies for the core:** agree to a short, pinned list (cryptography and compression), as an exception to
   "no runtime dependencies"? The JavaScript and .NET libraries keep the rule unchanged.
6. **Version numbers:** the core and the Python package start their own line at 0.1 and say which levels they pass,
   joining the shared version number only when they pass every level? Recommended.
7. **Names:** `jazmin` on PyPI and crates.io. Reserve them now with an empty first version, or wait for step 3?
   Reserving is the owner's action on each index.
   **Decided (owner, 2026-12-14): reserve now.** The two placeholders (version 0.0.0, no code) are in
   [packaging/name-placeholders](../../packaging/name-placeholders/README.md); the owner uploads them.
   The PyPI placeholder was removed once the real package was published (0.1.0, 2026-12-15).
8. **A read-only first Python release** is acceptable? Recommended: reading is what analysts need first.
