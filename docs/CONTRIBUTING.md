# Maintaining and extending JAZMIN

This page describes how we work on JAZMIN: test-first, KISS, SOLID where it
helps, and two implementations that must always read each other's files.

## Repository layout

```
docs/rfc/          The format specification (normative)
docs/              User guide, research, backlog, this file
spec/fixtures/     Shared interop dataset + files written by each implementation
spec/conformance/   The conformance suite: cases any implementation runs against the fixtures
js/src/            JavaScript library (no runtime dependencies)
js/test/           node:test suites (interop.test.js reads spec/fixtures)
js/examples/       Runnable JS and TypeScript examples used in the guide
js/bench/          Benchmark vs JSON
dotnet/src/Jazmin  .NET library (no third-party dependencies)
dotnet/tests/      xUnit tests (InteropTests reads AND writes spec/fixtures)
dotnet/samples/    Runnable .NET examples used in the guide
dotnet/bench/      Benchmark vs Newtonsoft.Json and System.Text.Json
rust/jazmin/       Rust core for more languages: reads files, with or without a key (see its README)
rust/jazmin-c/     The C interface on the Rust core: include/jazmin.h (see its README)
python/            Python package: the Rust core behind `import jazmin` (see its README)
java/              Java library: calls the C interface through java.lang.foreign (see its README)
go/                Go module: calls the C interface through purego, no cgo (see its README)
cpp/               C++ header-only layer over the C interface, and the C library's archives (see docs/design/cpp.md)
```

## Everyday commands

```bash
# JavaScript (in js/)
npm test                       # all tests, including interop with .NET-written files
npm run typecheck              # TypeScript definitions + example
npm run bench                  # node --expose-gc gives the memory rows
npm run bench:proposals        # bytes read, rows and time per query (see below)
npm run test:viewer            # the viewer in every browser found (Safari: run "sudo safaridriver --enable" once)
npm run test:viewer -- --browser ios   # Safari in the iPhone simulator (a Mac with Xcode; boot a simulator first)
node scripts/build-browser.mjs # after changing js/browser/src: writes jazmin-browser.js, the core and its add-ons
node scripts/make-conformance.mjs   # after changing the suite's cases: writes spec/conformance (see below)
node scripts/make-chunk-map-fixtures.mjs --check   # spec/fixtures/chunk-map: each file still holds its wrong chunk map (without --check: writes the files that are missing)
node examples/quickstart.mjs

# .NET (in dotnet/)
dotnet test                    # all tests (writes its interop files to a temp folder)
JAZMIN_WRITE_FIXTURES=1 dotnet test   # also refresh spec/fixtures/dotnet-*.jzm (after format changes)
dotnet run --project samples/Jazmin.Samples

# Rust core (in rust/)
cargo test --locked            # its tests and the conformance suite's levels it passes
JAZMIN_WRITE_FIXTURES=1 cargo test --locked --test writer   # also write spec/fixtures/rust-*.jzm again (CI does, and has the other libraries read them)
cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings

# C interface (in rust/): after changing rust/jazmin-c/src/lib.rs, make its header again (rust/jazmin-c/README.md)
cargo build --release --locked --package jazmin-c --features test-roots   # test-roots: only for the suite, never in a library given out
python jazmin-c/tests/conformance.py target/release/libjazmin_c.so        # the suite through the built library; needs pyarrow

# Java library (in java/; Java 22 or later and Maven; the C library built as above, with test-roots)
JAZMIN_LIBRARY=$PWD/../rust/target/release/libjazmin_c.so mvn -B test   # its tests and the suite, reading and writing
# The jar with the C library inside is built by .github/workflows/java-package.yml (java/README.md, "How the jar is built")

# Python package (in python/, in a virtual environment with maturin)
maturin develop --release      # builds the module into python/jazmin
python -m unittest discover -s tests -v   # its tests and the conformance suite, through the Python API
dotnet run -c Release -f net10.0 --project bench/Jazmin.Benchmarks
```

On a machine without a Rust toolchain, build and test the core in Docker instead. The image in `rust/Dockerfile`
holds the pinned toolchain plus CMake and Clang (all that `aws-lc-rs` needs; its `prebuilt-nasm` pin means no NASM):

```bash
docker build -t jazmin-rust rust/
# source mounted read-only, the build dir kept inside the container so a bind mount does not slow it down:
docker run --rm -v "$PWD":/work:ro -e CARGO_TARGET_DIR=/tmp/target jazmin-rust \
  bash -lc 'cd /work/rust && cargo test --locked'
```

When you change the format, run `JAZMIN_WRITE_FIXTURES=1 dotnet test` before
`npm test`, so that the JavaScript side reads fresh .NET files. CI always does
this.

## The conformance suite

[spec/conformance](../spec/conformance/README.md) holds cases that any implementation of the format can run: a
fixture, how to open it, one thing to do, and the result. Both libraries run every case in their ordinary tests
(`conformance.test.js`, `ConformanceTests`).

- **The cases are listed in `js/scripts/make-conformance.mjs`**, which writes each expected result from the JavaScript
  library. The .NET tests then run the written files, so a case the two libraries answer differently fails the build.
- **To add or change a case,** edit the list, run the script, then `npm test` and `dotnet test`. Never edit the files
  under `spec/conformance/cases` and `rows` by hand: `npm test` fails when they are not what the script writes.
- **The schema is held in step.** The script checks every case file against `spec/conformance/case.schema.json` and
  fails when one does not match, so a case that uses a new member needs that member added to the schema in the same
  change. The validator is a development dependency of `js/`, not of the library.
- **A change in what readers return** (a new operator, a new type) gets a case here, beside its tests in both
  libraries. **A change in what writers write or refuse** gets a `write` case (`writeGroup` in the same script):
  every library's tests write it and read it back.
- **Where the libraries disagree,** the spec decides; where the spec does not say, add the missing sentence to it.

## Measuring what a query reads

`npm run bench:proposals` (in `js/`) writes 200,000 seeded card and account
transactions three ways: sorted by time, sorted by account, and
access-controlled. It then runs the queries behind the improvement proposals
(GitHub issues #5 to #27): lookups, account pages, keyset pages, date ranges,
deep pages, one-column sums, and `get()` by position.

For each query it prints the rows returned, the bytes read from the file and
the median time of 5 runs, each on a freshly opened reader.

- **Bytes and rows are the same on every machine**, so CI checks them against
  `js/bench/proposals-baseline.json`. The build fails if a query reads more
  than 10% more bytes, or returns different rows.
- **Times depend on the machine.** Compare them only with each other, from
  one run.
- **When a change makes a query read less**, run
  `node bench/proposals.mjs --update-baseline` and commit the new baseline in
  the same pull request. Quote the before and after numbers in the PR.

## Fuzzing the readers

A reader must reject a damaged file with a JAZMIN error (`JazminError` /
`JazminException`): never another exception, a hang or a runaway memory
allocation. The fuzzers check this by reading thousands of damaged files.
They damage plain files section by section and give each damaged section a
correct CRC-32 again, so that the damage reaches the decoders instead of
stopping at the checksum. They also feed damaged section payloads to each
decoder directly.

Both test suites run a short fuzz with fixed seeds (`fuzz.test.js`,
`FuzzTests`). They also read every file in `spec/fixtures/damaged/`: inputs
that once failed with the wrong error.

The Rust core has the same fuzzer (`rust/jazmin/tests/fuzz.rs`), over the
files in `spec/fixtures` that open with no key, the test key, the password or
an access key, and over the publisher vectors, damaged in their signature
block and verified with the test root. There every error is a JAZMIN error, so
what it looks for is a panic, a hang (20 seconds) or an allocation of more than
256 MiB at once (the test's allocator refuses it and the process stops). Its
short run is part of `cargo test`. For longer runs:

```bash
# JavaScript (in js/): the corpus and any failing inputs are saved in --out
node scripts/fuzz.js --minutes 60 --out fuzz-findings
node scripts/fuzz.js --replay 1234 --out fuzz-findings   # rerun one seed

# .NET (in dotnet/)
JAZMIN_FUZZ_MINUTES=60 JAZMIN_FUZZ_OUT=fuzz-findings dotnet test --filter LongRun

# The Rust core (in rust/): stops on arithmetic that overflows, as the long run does
export CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true
JAZMIN_FUZZ_MINUTES=60 JAZMIN_FUZZ_OUT=fuzz-findings cargo test --release --test fuzz -- --ignored long_run
JAZMIN_FUZZ_REPLAY=1234 cargo test --release --test fuzz -- --ignored long_run   # rerun one seed
```

A run that the core's allocator stopped leaves `current.txt` in its findings
folder, naming the seed it was on.

The long run before a release uses the **Fuzz (long run)** workflow, on
demand (`gh workflow run fuzz.yml`): five jobs per library, each over its own
seeds for 300 minutes, so about 25 hours of fuzzing per library in about 5
hours. A job that finds something fails and uploads its findings.

Each finding is saved as `seed-<n>.bin` with `seed-<n>.txt`, which holds
the error and whether the input was a whole file or a raw section payload.
Fix the cause in every library it reaches. Then copy a whole-file finding to
`spec/fixtures/damaged/<what-was-wrong>.jzm`, so that both suites keep
checking it.

## How we work

1. **Test first.** For a bug, first write a test that fails and shows the bug,
   then fix it. For a feature, first write the test that describes it.
   Keep each test focused on one behaviour.
2. **Both sides, same behaviour.** A change to behaviour that can be seen in
   files or filters needs a matching change and matching tests in *both*
   implementations. Keep file and function names parallel:

   | JavaScript | .NET |
   |---|---|
   | `binary.js` | `Format/Binary.cs` |
   | `section.js` | `Format/SectionCodec.cs` |
   | `indexes.js` | `Format/Indexes.cs` |
   | `filter.js` | `Query/BoundFilter.cs` |
   | `reader.js` / `writer.js` | `JazminReader.cs` / `JazminWriter.cs` |

3. **KISS.** Prefer a plain function to a new abstraction. Add an interface
   only when a second real implementation exists, as `IIndexBuilder` does for
   the sorted and trigram indexes.
4. **No runtime dependencies** in the core libraries. Test and benchmark
   projects may have them. For example, the benchmark uses Newtonsoft as a
   baseline.
5. **No custom cryptography.** Use the platform's AES-GCM, HKDF and PBKDF2
   only. Any change under `keys.js` / `Crypto.cs` needs a second reviewer, and so
   does `rust/jazmin/src/crypto.rs`, `keys.rs`, `locks.rs`, and `publisher.rs` and `der.rs` (publisher
   signatures): the Rust core takes its cryptography from aws-lc-rs (docs/design/core-cryptography.md).
6. **Errors explain themselves.** Every exception says what was wrong and
   where (row, column, section).

## Changing the file format

The format is a public contract. Files written today must stay readable.
Format 1.0 has no minor versions: additions are *features* that the header
lists (spec section 5), as Delta Lake does.

| Change | Allowed as | Required steps |
|---|---|---|
| New optional catalog field (more statistics, a new setting) that readers can ignore | No feature needed: readers skip Protocol Buffers fields they don't know | Update the RFC and `spec/jazmin.proto`; add fixtures |
| New codec, column encoding, value type or unit, index or postings encoding | A **reader feature**: a reader that does not know it refuses the file, naming it. Files list it only when they use it | Update the RFC; add fixtures written with and without the feature |
| Something a writer (including one that appends) must understand | A **writer feature** | As above |
| Changing the meaning or encoding of anything already specified | Major version (new magic, `JZM2`) only | RFC update, migration notes, readers keep supporting 1.0 |
| Bug fix in an implementation that produced off-spec files | Patch | Add a regression test; document affected versions |

Steps for a format change:

1. Update `docs/rfc/draft-jazmin-format-XX.md`. Bump the draft number and add
   a change-log entry.
2. Write failing tests on both sides.
3. Implement in JavaScript, then in .NET, or the other way round.
4. Update `js/scripts/make-fixtures.js` if the dataset needs new cases. Then
   run `npm run fixtures`, `JAZMIN_WRITE_FIXTURES=1 dotnet test` and
   `npm test`, in that order.
5. Commit the regenerated `spec/fixtures/*` files. They are the proof that the
   two implementations agree.

## Recipes

**Add a codec**

1. Assign the next codec id in the RFC (section 4.3).
2. Add it to `CODEC` in `constants.js` and `JazminCodec`.
3. Add compress/decompress branches in `section.js` and `SectionCodec.cs`.
4. Add a fixture `js-<codec>.jzm` and its .NET counterpart.

**Add a data type**

1. Update the RFC (section 5.1, the key form, and the JSON/CSV/XML mapping).
2. Update `types.js` (normalize/encode/decode) and `Values.cs`.
3. Update the CSV/XML text mapping, the TypeScript `JazminType`, and the .NET
   `TypeMap.Infer`.
4. Add the type to the interop dataset.

**Add an index kind**

1. Specify the payload in the RFC (section 8).
2. Add a builder and a reader in `indexes.js` / `Indexes.cs`, and register
   it in `INDEX_CODECS` / `LoadIndex`.
3. Teach `candidates` / `FilterEngine.Candidates` which operators it answers.
4. Add a test proving that results equal a full scan.

**Add a filter operator**

1. Update the RFC (section 9.2).
2. Update `filter.js` and `BoundFilter.cs` (validation, evaluation, index
   planning and statistics pruning).
3. Update the TypeScript `Condition`.
4. If it maps to C#, update `ExpressionTranslator`. The translation must
   produce a superset of the true matches; add a `LinqTests` case that
   compares against LINQ-to-Objects.

## Releasing

The packages are published together by `.github/workflows/release.yml`: the
npm package, and the NuGet packages `Jazmin` and (from 1.2.0) `Jazmin.AspNetCore`,
all with the same version.
It runs when a version tag is pushed. A published version number can never
be reused on npm or NuGet, so check before approving.

The workflow publishes with *trusted publishing*: each registry trusts this
repository's release workflow and gives it a key that lasts about an hour.
No long-lived npm or NuGet key is stored anywhere.

**Once, before the first release:**
- **Release environment (done):** only `v*` tags can publish through the
  `release` environment, and each release waits for a maintainer's approval
  (Settings, Environments, `release`).
- **NuGet:** on nuget.org, open your account menu, then **Trusted
  Publishing**, and add a policy:
  - owner `SmithSoft-Studios`, repository `JAZMIN`;
  - workflow file `release.yml`, environment `release`.

  Then save your nuget.org user name (the profile name, not the email) as a
  repository secret: `gh secret set NUGET_USER`.

  *Or, with a NuGet API key:* create a key on nuget.org that can push new
  packages, limited to the glob `Jazmin*` (it must cover `Jazmin.AspNetCore`
  too; a key limited to `Jazmin` cannot create it), and save it with
  `gh secret set NUGET_API_KEY`. The workflow then uses the key instead of
  trusted publishing. Trusted publishing is safer, because no key is stored.
- **npm organisation (done):** the package is published as `@smithsoft-studios/jazmin` under the
  `smithsoft-studios` npm organisation. npm refuses the plain name `jazmin`
  as too close to the `jasmine` package. An npm token must be allowed to
  publish to that organisation.
- **npm, first version:** npm can only trust a workflow for a package that
  already exists, so the first version needs one of these:
  - **A short-lived token:** on npmjs.com, under Access Tokens, create a
    granular token with read and write access to packages, allowed to bypass
    two-factor sign-in, expiring in 7 days. Save it with
    `gh secret set NPM_TOKEN`, and delete it after the release.
  - **By hand:** run `npm login` (two-factor sign-in in the browser), then
    `npm publish ./smithsoft-studios-jazmin-1.0.0.tgz --access public`, using the file that
    `check-packages.sh` makes, before pushing the tag. The workflow then sees
    the version is already on npm and skips it.
- **npm, afterwards (done 2026-10-06):** on npmjs.com, open `@smithsoft-studios/jazmin`, then **Settings**, then
  **Trusted publishing**. Add GitHub Actions with organization
  `SmithSoft-Studios`, repository `JAZMIN`, workflow `release.yml` and
  environment `release`. Later releases need no npm token: the `NPM_TOKEN`
  secret is deleted, and the first release after it (1.2.0) is the first
  published this way.
- **Signing:** npm *provenance* is a signed record of the commit and workflow
  that built the package; it is added because the repository is public.
  nuget.org signs every package it accepts.

**Each release:**
1. Work through the checklist below on `main`.
2. Tag and push: `git tag v1.2.3 && git push origin v1.2.3`.
3. The workflow first checks the packages:
   - the tag matches both package versions;
   - the tests pass;
   - each package installs in an empty project and its sample runs there.
4. Then it publishes, after approval if a reviewer is required. A pre-release such as
   `1.0.0-rc.1` goes to npm's `next` tag, so `npm install @smithsoft-studios/jazmin` still gets
   the last full release.
5. Each publish job skips a version that is already on its registry, so a
   release that failed halfway can simply be re-run.
6. Only the newest release becomes npm's `latest`. A patch for an older minor line (1.7.4 after 1.8.0, tagged
   on `release/1.7`) goes to a tag of its own, `release-1.7`, so `npm install` keeps the newest. NuGet always
   offers the highest version. (1.7.3 was published before this rule and took `latest`; it was moved back with
   `npm dist-tag add @smithsoft-studios/jazmin@1.8.0 latest`, which needs an npm login.)

To check the packages yourself, run `bash .github/scripts/check-packages.sh`
from the repository root (in Git Bash on Windows). CI runs it on every pull
request.

### Releasing the Python package

The Python package (`jazmin` on PyPI) has its own version, in `python/Cargo.toml`, and its own workflow,
`.github/workflows/release-python.yml`. Its tags start with `python-v`, so they never start the release above, and a
`v*` tag never publishes the Python package. A version number on PyPI can never be reused.

The workflow builds one wheel per system (Linux x86-64 and arm64, for glibc and for musl; Windows x86-64 and arm64;
macOS arm64 and x86-64) and the source package. It installs each on the system it is for, into the oldest and the
newest Python, and runs the tests and the conformance suite against the installed package. A pull request that
touches the workflow or the package's build settings runs all of that without publishing; so does a run started by
hand (Actions, "Release (Python)", Run workflow).

**Once, before the first release (owner):**
- **Release environment:** allow the tag pattern `python-v*` next to `v*` (Settings, Environments, `release`,
  Deployment branches and tags), so that a Python tag can reach the approval step.
- **PyPI:** on pypi.org, open the project `jazmin`, then **Publishing**, and add a trusted publisher (GitHub): owner
  `SmithSoft-Studios`, repository `JAZMIN`, workflow `release-python.yml`, environment `release`. No key is stored:
  PyPI gives each approved run a key that lasts a few minutes.

**Each release:**
1. On `main`: set the version in `python/Cargo.toml` (and `python/Cargo.lock`: `cargo update -p jazmin-python`), move
   the Python entries of `CHANGELOG.md` under that version, and merge.
2. Tag and push: `git tag python-v0.1.0 && git push origin python-v0.1.0`.
3. The workflow checks that the tag matches the version, builds and tests everything, then waits for approval and
   publishes the eight wheels and the source package together.
4. A version already on PyPI is skipped, so a release that failed halfway can be re-run.

To build and test a Linux wheel yourself, the way the workflow does (needs Docker), from the repository root:
`docker run --rm -v "$PWD:/io" -w /io quay.io/pypa/manylinux_2_28_x86_64 sh .github/scripts/python-wheel-linux.sh manylinux_2_28`.

### Releasing the Java library

The Java library (`za.co.smithsoft:jazmin` on Maven Central) has its own version, in `java/pom.xml`, and is released
by the workflow that builds and tests its jar, `.github/workflows/java-package.yml`. Its tags start with `java-v`,
so they start no other release. **A version on Maven Central can never be changed or taken away.**

Every run of the workflow builds the jar with the C library for five systems inside, uses it on each of them, and
makes the bundle Maven Central takes, signed with a key made for that run and thrown away. Only a run that a tag
started goes further: it checks that the tag matches the version, waits for approval, signs the files that were
tested with the release key, sends them, and waits for Maven Central's own checks. Maven Central then holds the
version until **Publish** is clicked.

**Once, before the first release (owner):**
- **Release environment:** allow the tag pattern `java-v*` (Settings, Environments, `release`, Deployment branches
  and tags), and give the environment four secrets: `MAVEN_GPG_PRIVATE_KEY`, `MAVEN_GPG_PASSPHRASE`,
  `CENTRAL_TOKEN_USERNAME` and `CENTRAL_TOKEN_PASSWORD`.
- **Maven Central:** the namespace `za.co.smithsoft` is verified at central.sonatype.com, and the public half of
  the signing key is on a public keyserver.

**Each release:**
1. On `main`: set the version in `java/pom.xml` (no `-SNAPSHOT`), move the Java entries of `CHANGELOG.md` under
   that version, and merge.
2. Tag and push: `git tag java-v0.1.0 && git push origin java-v0.1.0`.
3. Approve the run when it asks. When it is green, Maven Central has checked the version and holds it.
4. At central.sonatype.com, **Publishing**, **Deployments**: look at what was sent, then **Publish** (or **Drop**, and
   nothing is public).
5. On `main`: set the next version with `-SNAPSHOT`.

### Releasing the C library (and the C++ header)

The C library (`rust/jazmin-c`) is given out as a per-system archive — the header, the shared and static libraries, a
CMake package (`find_package(jazmin)`) and pkg-config — for Linux (x86-64, arm64), macOS (arm64, x86-64) and Windows
(x86-64). The archives are built by `.github/workflows/c-package.yml`, which also builds and runs a program from each
archive alone, with CMake and with pkg-config. It has its own version line from `0.1.0`, in `rust/jazmin-c/Cargo.toml`
(`docs/design/cpp.md`, decision 1: the C++ header `jazmin.hpp`, once written, travels in the same archive on the same
tag). The library given out carries no function for the test certificates; the workflow checks this.

A release:

1. On `main`: set the version in `rust/jazmin-c/Cargo.toml`, move the C and C++ entries of `CHANGELOG.md` under that
   version, and merge.
2. Tag and push: `git tag c-v0.1.0 && git push origin c-v0.1.0` (one tag at a time; `release.yml` starts on `v*`, so a
   `c-v*` tag does not start it).
3. Approve the run when it asks (the `release` environment, which the owner sets up once with the required reviewers).
   When it is green, the archives that were tested are attached to the release, each with its SHA-256 in
   `SHA256SUMS.txt`; nothing is built again.

## Release checklist

- [ ] `npm test`, `npm run typecheck`, `dotnet test` all pass on a clean checkout
- [ ] Fixtures regenerated, if the format changed, and committed
- [ ] Benchmarks re-run; USER-GUIDE section 9 updated if the numbers moved by more than 10%
- [ ] No slower than the previous release, on a quiet machine: `node --expose-gc js/bench/compare-previous.mjs` and
      `dotnet run -c Release dotnet/bench/compare-previous/compare-previous.cs` (median time and peak memory per
      workload); a workload more than 10% slower runs again with `--only "<workload>" --rounds 9` before it counts
- [ ] Versions bumped together (`js/package.json`, `Jazmin.csproj`); `CHANGELOG.md` and RFC change log updated
- [ ] TASKS.md statuses updated
- [ ] The previous release reads this one's files: `node js/scripts/compat-previous.mjs --out <folder>`
      (npm), then `dotnet run -c Release dotnet/scripts/compat-previous.cs -- <folder>` (NuGet). Each kind of file
      added since then is read as its users expect; add a check when a release adds one, and move the versions on
- [ ] Phone check of the viewer (below), results in the release notes

### Phone check

CI tests the viewer in Chrome, Firefox and Safari on computers. Safari in the
iPhone simulator runs only when asked, because it takes about 8 minutes of a
macOS runner. To run it:
- **From the Actions tab:** choose "iPhone simulator", then "Run workflow".
- **From the command line:** `gh workflow run ios-simulator.yml --ref <branch>`.
- **On a pull request:** add the label `ios-simulator`.

Run it before a release, and when a change touches the viewer or the browser
reader.

A simulator runs the real iPhone browser engine, but it has none of a phone's
memory limits. So before each release, also check by hand on one iPhone
(Safari) and one Android phone (Chrome):

1. **Host the viewer:** put `js/viewer` and `js/browser` side by side on an
   HTTPS server the phones can reach. Installing needs HTTPS.
2. **Open a file:** on each phone, open the viewer, then choose
   `spec/fixtures/js-files-access.jzm` with the file picker.
3. **Keys:** try the owner key first: for a shared file, the viewer refuses
   it and clears the box (browsers open shared files only with access keys).
   Then unlock it with bob's access key: 80 rows. Both keys are in
   `spec/fixtures/keys.json`.
4. **Data:** the first page of rows shows, and the next page opens.
5. **Document and files:** the document shows, and `img/logo.svg` opens from
   the file list.
6. **Offline:** install the viewer (Add to Home Screen), switch on flight
   mode, start it from the home screen and open the file again.
7. **Save as HTML:** save a copy, open it from the phone's files app and
   unlock it with bob's key.
8. **Sign in at a key service** (not run in the simulator, which can't bring
   the viewer back from the sign-in window): with the sample key service
   (`dotnet/samples/Jazmin.KeyService`) on HTTPS, open a file whose lock names
   it, tap **Unlock…**, then **Sign in at …**, sign in in the window that
   opens, and go back to the viewer: the locked file opens.

Record each step's result for both phones in the release notes, including
anything that didn't work.
