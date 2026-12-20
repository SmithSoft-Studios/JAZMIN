# jazmin-c: JAZMIN from C

A small C interface on the [Rust core](../jazmin/README.md), for languages that can call a C library. The header is
[include/jazmin.h](include/jazmin.h); why it is as it is: [docs/design/c-header.md](../../docs/design/c-header.md).

**Version 0.1 reads files:** rows, filters, export shapes, stored files, locks, masked columns, links and publisher
signatures, in files with no key, with a key or a password, and shared with access keys. Writing comes next. It is
not published: build it from this repository. Until 1.0 a function may still change between versions.

## Build it

```bash
cd rust
cargo build --release --locked --package jazmin-c
```

`rust/target/release` then has the library: `libjazmin_c.so` and `libjazmin_c.a` (Linux), `libjazmin_c.dylib` and
`libjazmin_c.a` (macOS), `jazmin_c.dll`, its import library `jazmin_c.dll.lib`, and `jazmin_c.lib` (Windows). Then, for
[the example](examples/read.c), in `rust/jazmin-c` on Linux:

```bash
gcc -Iinclude examples/read.c -o read -L../target/release -ljazmin_c -Wl,-rpath,"$PWD/../target/release"
./read ../../spec/fixtures/js-plain.jzm rows.arrows
```

## Use it

```c
jazmin_reader *reader;
jazmin_stream *stream;
jazmin_buffer piece;
jazmin_error *error;

if (jazmin_open_path("people.jzm", NULL, NULL, NULL, NULL, &reader, &error) != JAZMIN_OK) {
    fprintf(stderr, "%s\n", jazmin_error_message(error));
    jazmin_error_free(error);
    return 1;
}
/* ... the same check after every call ... */
jazmin_query(reader, NULL, "{\"filter\": {\"country\": \"ZA\"}, \"select\": [\"id\", \"name\"]}", &stream, &error);
while (jazmin_stream_next(stream, &piece, &error) == JAZMIN_OK && piece.len > 0) {
    /* piece.data, piece.len: the next bytes of an Arrow IPC stream */
    jazmin_buffer_free(&piece);
}
jazmin_stream_free(stream);
jazmin_reader_free(reader);
```

- **Rows are an [Arrow IPC stream](https://arrow.apache.org/docs/format/Columnar.html#ipc-streaming-format)**, a
  piece at a time. Give the pieces, one after another, to your language's Arrow library.
- **Everything else is JSON text:** the query, the options, and what `jazmin_describe` says of a file. An option that
  is not known is an error, so that a mistake in a name shows.
- **Keys, passwords and unlock tokens have parameters of their own.** Never put one in JSON. No error repeats one.
- **Free what you are given** with the matching function: `jazmin_buffer_free`, `jazmin_error_free`,
  `jazmin_stream_free`, `jazmin_reader_free`. A stream may outlive its reader.
- **Threads:** one reader for several threads at once; one stream for one thread at a time.

## How it is tested

CI builds the library on Linux, Windows and macOS, and on each:

- [tests/conformance.py](tests/conformance.py) runs every reading level of the
  [conformance suite](../../spec/conformance/README.md) through the built library (714 cases). pyarrow reads the rows.
- [tests/every_function.c](tests/every_function.c) calls every function, compiled as C11 and as C++17 with warnings as
  errors. On Linux it also runs under valgrind.
- `cargo test --package jazmin-c` gives each function what it must refuse (NULL, text that is not UTF-8, options that
  are wrong), and uses one reader from several threads while a lock is opened.

The `unsafe` code is in this crate only, in [src/lib.rs](src/lib.rs): it checks the pointers it is given and calls the
core, which forbids `unsafe`.

cbindgen 0.29.4 makes the header from `src/lib.rs`, and CI checks that it is up to date:

```bash
cargo install cbindgen --version 0.29.4 --locked
cbindgen --config cbindgen.toml --output include/jazmin.h      # in rust/jazmin-c
```

## Speed and memory

200,000 rows of nine columns ([rust/bench/make-file.mjs](../bench/make-file.mjs)), opened and read whole as an Arrow
stream of 22.2 MB, on Linux in Docker, 10 runs each, after the process's start:

| | Time | Most memory |
|---|---|---|
| C, a piece at a time ([rust/bench/c-stream.c](../bench/c-stream.c)) | 121 to 130 ms | 7.5 to 7.7 MB |
| Python, `to_arrow_ipc()`, the whole stream at once | 116 to 183 ms | 49.1 to 50.8 MB |
