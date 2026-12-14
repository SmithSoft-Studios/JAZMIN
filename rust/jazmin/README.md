# jazmin (Rust)

A reader for [JAZMIN](https://jazmin.smithsoft.co.za/) files: a compact, indexed, optionally encrypted file format
for tables of data. This crate is the shared core for the languages that come after JavaScript and .NET (the plan:
[docs/design/more-languages.md](../../docs/design/more-languages.md)).

**Version 0.1 reads files that need no key.** It is not published yet; `jazmin` 0.0.0 on crates.io is an empty
placeholder that holds the name.

## What it passes

The format has a conformance suite, [spec/conformance](../../spec/conformance/README.md): cases that any
implementation runs against the shared fixtures.

| Level | Cases | This crate |
|---|---|---|
| `plain`: files with no key, damaged files included | 64 | **passes all** |
| `query`: every filter operator | 136 | **passes all** |
| `encrypted`: a key or a password | 23 | not yet (such a file is refused with a key error) |

A file this version does not handle is refused with an error that says so (`Error::Key`), never answered wrongly.

**Filters are answered by reading rows.** This version does not use a file's indexes or chunk statistics yet: a
filter gives the right rows, one chunk in memory at a time, but every chunk of the table is read.

## Use

```rust
use jazmin::{Json, Query, Reader};

let reader = Reader::open_path("people.jzm")?;
let table = reader.table(None)?; // the first table; Some("name") for another
println!("{} rows", table.row_count());

// A page of rows, in memory.
let page = table.rows(&Query { select: Some(vec!["id".into(), "name".into()]), limit: Some(10), ..Query::default() })?;

// Every row of a large table, one chunk in memory at a time.
table.for_each_row(&Query::default(), |row| { /* ... */ })?;

// A filter (spec 9), as JSON: the same language as the JavaScript and .NET libraries.
let filter = Json::parse(r#"{"country":"ZA","or":[{"name":{"icontains":"smith"}},{"score":{"gt":80}}]}"#);
let how_many = table.count(filter.as_ref())?;
let found = table.rows(&Query { filter, ..Query::default() })?;

let row = table.get(250)?;  // one row by its number
reader.verify()?;           // every section of the file, not only those that were read
```

`examples/read_all.rs` is a complete program: `cargo run --release --example read_all -- people.jzm`.

## Values

| Column type | `Value` |
|---|---|
| `bool`, `int`, `float`, `string`, `binary` | `Bool`, `Int(i64)`, `Float(f64)`, `String`, `Binary(Vec<u8>)` |
| `decimal` | `Decimal(String)`: the canonical text, such as `12.50` (the digits after the point are part of the value) |
| `datetime` | `DateTime(i64)`: milliseconds since 1970-01-01T00:00Z; `datetime_text` writes it as text |
| `json` | `Json`: the value, with numbers kept as their text |
| `list`, `object` | `List(Vec<Value>)`; `Object(Vec<Value>)`, one value per field in the order of `Column::fields` |
| a null cell | `Null` |

## Filters

The whole language of spec 9: `eq`, `ne`, `in`, `gt`, `gte`, `lt`, `lte`, `contains`, `icontains`, `startsWith`,
`isNull`, `and`, `or`, `not`, and `any`, `all` and `match` on lists and objects. A filter that does not fit the table
(an unknown column or operator, an operator that does not fit the column's type, a value that cannot be converted)
is `Error::Validation`.

Three things to know about values in a filter:

- **A date and time needs `Z` or an offset** (`2015-03-14T22:00:00Z`, `2015-03-14T22:00+02:00`), or is a date alone
  (`2015-03-14`, midnight UTC). One with neither is refused: what it means depends on the computer's time zone.
- **A whole number is taken as written**, also beyond 2^53 (`{"id": 9007199254740993}`).
- **`icontains` compares in lower case** by Unicode's rules, as the JavaScript library does.

## Untrusted files

Every length, offset and count in a file is treated as untrusted (spec 11): damage gives `Error::Format`, never a
crash or an over-read. The crate has no `unsafe` code. Its tests change every byte of a fixture in turn and read
everything each time, and run every file of `spec/fixtures/damaged`.

## Dependencies

Two, for decompression only, with what they need themselves. Versions are fixed by `rust/Cargo.lock`.

| Crate | For | Licence |
|---|---|---|
| `miniz_oxide` (and `adler2`) | Deflate | MIT OR Zlib OR Apache-2.0 (`adler2`: 0BSD OR MIT OR Apache-2.0) |
| `brotli-decompressor` (and `alloc-no-stdlib`, `alloc-stdlib`) | Brotli | BSD-3-Clause/MIT (the two others: BSD-3-Clause) |

The Protocol Buffers reader, CRC-32, the JSON parser and the decimal arithmetic are the crate's own, as in the
JavaScript and .NET libraries.

## Speed and memory

Measured on every change that could move them, against the JavaScript and .NET libraries, several runs each, and
improved where a profile shows how. The figures of each change are in its pull request.

```bash
node rust/bench/make-file.mjs big.jzm          # 200,000 rows, 9 columns, the same every time (from the repository root)
cd rust
cargo run --release --example read_all -- ../big.jzm                                           # every row
cargo run --release --example read_all -- ../big.jzm '{"country":"ZA","score":{"gt":100}}'     # the rows of a filter
```

The example prints the time and, on Linux, the most memory the process held. To see where the time goes on Linux:
build with `CARGO_PROFILE_RELEASE_DEBUG=1`, then `perf record -g target/release/examples/read_all ../big.jzm` and
`perf report --no-children`.

What a reader does to stay small and fast: one chunk of a table in memory at a time; a filter's columns are decoded
first, and the other columns only for the rows that match (text is not checked or copied, JSON not parsed, for the
rest); a page of rows, or one row by its number, is built the same way.

Known and not done yet: a file's indexes and chunk statistics are not used, so a filter reads every chunk; lists and
objects are decoded for every row of a chunk.

## Working on it

In `rust/` (the toolchain is fixed by `rust-toolchain.toml`):

```bash
cargo test --locked                                  # unit tests, the reader's tests, the conformance suite
cargo test --locked --test conformance -- --ignored --nocapture   # how far the other levels are
cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings
```

A level is added to `LEVELS` in `tests/conformance.rs` when every one of its cases passes; from then on a failing
case fails the build.
