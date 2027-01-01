# Fuzzing the JAZMIN core

Coverage-guided fuzz targets for the reader, built on [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz)
(libFuzzer). They check the two properties a file format must hold under hostile input:

- **`decode`** — opening *arbitrary bytes* as a file and running every read (describe, versions, verify, count,
  rows, get) never panics, hangs or aborts. A malformed file is a clean `Err`, never a crash.
- **`roundtrip`** — a file the library *writes* reads back exactly as written: the fuzzer's bytes drive the rows,
  the library writes and re-reads them, and the two must match.

This is a standalone package (its `Cargo.toml` has an empty `[workspace]` table), so it is **not** part of the
`rust/` workspace: an ordinary `cargo build`/`cargo test` of the libraries never builds it and never needs a nightly
toolchain. That keeps libFuzzer — which needs a nightly compiler and a sanitizer runtime (clang) — out of the normal
build, where it is not portable (notably on Windows MSVC).

## Running

From `rust/jazmin` (requires a nightly toolchain and `cargo install cargo-fuzz`, on Linux or macOS):

```sh
cargo +nightly fuzz run decode
cargo +nightly fuzz run roundtrip
# time-boxed, e.g. five minutes each:
cargo +nightly fuzz run decode -- -max_total_time=300
```

### Seed corpus

Seed `decode` with the real files so it starts from valid and deliberately-damaged inputs rather than from noise:

```sh
mkdir -p fuzz/corpus/decode
cp ../../spec/fixtures/*.jzm ../../spec/fixtures/damaged/*.jzm fuzz/corpus/decode/
cargo +nightly fuzz run decode fuzz/corpus/decode
```

A crash is written to `fuzz/artifacts/<target>/`; reproduce it with `cargo +nightly fuzz run <target> <artifact>`.

## The portable floor

`rust/jazmin/tests/fuzz_smoke.rs` exercises the **same** two entry points on **stable** Rust, with no libFuzzer: it
reads every fixture, runs a bounded, time-boxed campaign of random fixture mutations, and checks the write→read
roundtrip over random rows. It runs in the ordinary `cargo test` on every platform, so the targets here stay honest
even where libFuzzer cannot run. Deep, coverage-guided exploration is what these cargo-fuzz targets add on top.
