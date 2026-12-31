# JAZMIN for Swift

A Swift binding for JAZMIN, built on the C interface (`rust/jazmin-c`). See the design in
[docs/design/swift.md](../docs/design/swift.md).

This is the **development** package. It builds the binding against the C library this repository produces, so the whole
monorepo's CI can prove it against the same core and fixtures as every other binding. The **published** package —
carrying a prebuilt XCFramework for Apple platforms, in its own repository — is a separate, release-time matter.

> **Status:** reading (#571). The package opens files and reads them — `query` (rows as an Arrow IPC stream), `count`,
> `describe`, `export`/`exportCSV`, `row`/`rows`, `readFile`/`openFile` (stored files), `verify`, `unlock` (open a
> lock) and `shapeSchema` — and passes **every reading level the shared conformance suite has** (`plain`, `query`,
> `encrypted`, `shared`, `merged`, `files` and `signed`) in full. Writing comes next, then packaging.

## Building and testing from a checkout

You need a Swift toolchain (6.x or 5.9+) and Rust. First build the C library and copy its header beside the module map:

```sh
# --features test-roots so the signed level's verify-publisher cases can link jazmin_test_verify_publisher.
(cd rust && cargo build --release --package jazmin-c --features test-roots)
cp rust/jazmin-c/include/jazmin.h swift/Sources/CJazmin/jazmin.h
cp rust/jazmin-c/include/jazmin.h swift/Sources/CJazminTestRoots/jazmin.h
```

Then, from `swift/`:

```sh
swift test \
  -Xlinker -L"$PWD/../rust/target/release" \
  -Xlinker -rpath -Xlinker "$PWD/../rust/target/release"
```

`-L` tells the linker where `libjazmin_c` is; `-rpath` lets the test binary find it at run time. `-ljazmin_c` itself
comes from the module map.

### No local toolchain? Use Docker (Linux)

The official Swift images run the binding's tests on Linux without installing anything on your machine — good for the
platform-neutral bulk of the binding. Apple-specific pieces (iOS/macOS, the XCFramework, signing) still need macOS, and
run on CI.

```sh
# Build the Linux C library (keep the heavy target dir off a Windows bind mount — it is far slower there):
docker run --rm -e CARGO_TARGET_DIR=/ct -v "$PWD":/w -w /w/rust rust:latest \
  bash -c "cargo build --release --package jazmin-c --features test-roots && cp /ct/release/libjazmin_c.so /w/rust/target/release/"
# Then test in a Swift container. Use swift:latest, not an older tag: the glibc the two images carry must match (a
# rust:latest .so needs glibc 2.38+, which swift:latest (Ubuntu 24.04) has but swift:5.9 (22.04) does not):
docker run --rm -v "$PWD":/w -w /w/swift swift:latest bash -c '
  cp ../rust/jazmin-c/include/jazmin.h Sources/CJazmin/jazmin.h &&
  cp ../rust/jazmin-c/include/jazmin.h Sources/CJazminTestRoots/jazmin.h &&
  swift test --scratch-path /tmp/build \
    -Xlinker -L/w/rust/target/release -Xlinker -rpath -Xlinker /w/rust/target/release'
```

On a Windows host prefix each `docker run` with `MSYS_NO_PATHCONV=1` (from Git Bash), so the `-w /w/...` paths are not
rewritten, and use the checkout's absolute path in place of `"$PWD"`.

## Layout

- `Sources/CJazmin/` — the C interface as a Swift module (a module map; the header is copied in, not committed).
- `Sources/CJazminTestRoots/` — a test-only C shim over `jazmin_test_verify_publisher` (the test-roots entry for
  publisher verification, not in the public header). Presents a primitive-only boundary to Swift so it does not clash
  with `CJazmin`; its `jazmin.h` is copied in at build time, like `CJazmin`'s.
- `Sources/Jazmin/` — the Swift API.
- `Tests/JazminTests/` — the tests, including the shared conformance suite (`ConformanceTests.swift`). The suite
  compares decoded cell values, so the tests decode the query's Arrow IPC with a small reader kept to the test target
  (`ArrowIPC.swift`); the package itself depends on no Arrow library and hands rows back as raw Arrow IPC `Data`, for
  the caller's Arrow library to read.
