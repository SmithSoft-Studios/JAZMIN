# JAZMIN for Swift

A Swift binding for JAZMIN, built on the C interface (`rust/jazmin-c`). See the design in
[docs/design/swift.md](../docs/design/swift.md).

This is the **development** package. It builds the binding against the C library this repository produces, so the whole
monorepo's CI can prove it against the same core and fixtures as every other binding. The **published** package —
carrying a prebuilt XCFramework for Apple platforms, in its own repository — is a separate, release-time matter.

> **Status:** foundation slice (#571). The package, the C module, and the error and lifetime types are in place and
> tested. Reading a file's rows comes next, then writing.

## Building and testing from a checkout

You need a Swift toolchain (6.x or 5.9+) and Rust. First build the C library and copy its header beside the module map:

```sh
(cd rust && cargo build --release --package jazmin-c)
cp rust/jazmin-c/include/jazmin.h swift/Sources/CJazmin/jazmin.h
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
  bash -c "cargo build --release --package jazmin-c && cp /ct/release/libjazmin_c.so /w/rust/target/release/"
# Then test in a Swift container:
docker run --rm -v "$PWD":/w -w /w/swift swift:5.9 bash -c '
  cp ../rust/jazmin-c/include/jazmin.h Sources/CJazmin/jazmin.h &&
  swift test --scratch-path /tmp/build \
    -Xlinker -L/w/rust/target/release -Xlinker -rpath -Xlinker /w/rust/target/release'
```

## Layout

- `Sources/CJazmin/` — the C interface as a Swift module (a module map; the header is copied in, not committed).
- `Sources/Jazmin/` — the Swift API.
- `Tests/JazminTests/` — the tests.
