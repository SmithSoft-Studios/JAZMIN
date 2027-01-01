// A bounded, deterministic fuzz-style smoke test that runs on stable Rust (no nightly, no libFuzzer), so it runs in
// the ordinary test run and on every machine. It exercises the same two entry points the cargo-fuzz harness targets
// (jazmin/fuzz): decoding arbitrary bytes, and a write -> read roundtrip. The property is the same one libFuzzer
// checks: reading never panics, hangs or aborts — a malformed file is a clean `Err`, never a crash — and a file
// written by the library reads back as it was written. For deep, coverage-guided fuzzing run the cargo-fuzz targets
// on a nightly toolchain (see jazmin/fuzz/README.md); this test is the portable floor under that.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use jazmin::{Column, Query, Reader, Type, Value, WriteOptions, Writer};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures")
}

/// Every read a reader offers, run for its panic-freedom: the result is ignored, only a panic (returned as `Err` by
/// `catch_unwind`) is a failure. This mirrors `jazmin/fuzz/fuzz_targets/decode.rs`.
fn exercise(data: &[u8]) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(reader) = Reader::open(data.to_vec()) else { return };
        let _ = jazmin::describe::describe(&reader, "file");
        let _ = jazmin::describe::versions(&reader);
        let _ = reader.verify();
        let names: Vec<String> = reader.tables().into_iter().map(str::to_owned).collect();
        for name in names {
            let Ok(table) = reader.table(Some(&name)) else { continue };
            let _ = table.count(None);
            if let Ok(found) = table.rows(&Query::default()) {
                let rows = found.rows.len() as u64;
                for row in 0..rows.min(8) {
                    let _ = table.get(row);
                }
            }
        }
    }))
    .map_err(|_| "a read panicked".to_owned())
}

/// A tiny, dependency-free PRNG (xorshift64*), so the campaign is deterministic from its seed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn each_fixture() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in [fixtures(), fixtures().join("damaged")] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "jzm") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

// Every published fixture, and every deliberately damaged one, read from memory: none may panic. The damaged files
// (spec/conformance plain/damaged) are the real bytes that once made a reader fail the wrong way, so they are the
// seed corpus a fuzzer would start from.
#[test]
fn reading_every_fixture_never_panics() {
    let files = each_fixture();
    assert!(!files.is_empty(), "no fixtures found at {}", fixtures().display());
    let mut read = 0;
    for path in &files {
        let Ok(bytes) = std::fs::read(path) else { continue };
        if let Err(why) = exercise(&bytes) {
            panic!("{}: {why}", path.display());
        }
        read += 1;
    }
    println!("read {read} fixtures with no panic");
}

// Random mutations of the real fixtures — byte flips, truncations and splices — fed to the reader. A bounded,
// time-boxed campaign (a fixed iteration cap and a wall-clock budget), deterministic from its seed. The only
// property is panic-freedom: a mutated file is a clean `Err` or, by chance, still a valid file, never a crash.
#[test]
fn mutated_fixtures_never_panic() {
    let seeds: Vec<Vec<u8>> = each_fixture().iter().filter_map(|p| std::fs::read(p).ok()).filter(|b| !b.is_empty()).collect();
    assert!(!seeds.is_empty(), "no seed fixtures");

    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let budget = Duration::from_secs(20);
    let started = Instant::now();
    let mut runs = 0u64;
    for _ in 0..200_000u64 {
        if started.elapsed() > budget {
            break;
        }
        let mut data = seeds[rng.below(seeds.len())].clone();
        // A handful of edits per run: flip a byte, truncate, or splice in a run of bytes.
        for _ in 0..(1 + rng.below(6)) {
            match rng.below(3) {
                0 if !data.is_empty() => {
                    let at = rng.below(data.len());
                    data[at] ^= (rng.next() & 0xff) as u8;
                }
                1 if !data.is_empty() => {
                    data.truncate(rng.below(data.len()));
                }
                _ => {
                    let at = rng.below(data.len() + 1);
                    let run = rng.below(17);
                    let byte = (rng.next() & 0xff) as u8;
                    data.splice(at..at, std::iter::repeat_n(byte, run));
                }
            }
        }
        if let Err(why) = exercise(&data) {
            panic!("a mutation panicked ({why}); seed {:#x}, run {runs}", 0x9E37_79B9_7F4A_7C15u64);
        }
        runs += 1;
    }
    println!("{runs} mutated inputs read with no panic in {:?}", started.elapsed());
}

// A write -> read roundtrip over random rows: what the writer writes, the reader reads back unchanged. This mirrors
// `jazmin/fuzz/fuzz_targets/roundtrip.rs`. Deterministic from its seed; bounded by an iteration cap.
#[test]
fn write_then_read_roundtrips() {
    let columns = vec![
        Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        },
        Column {
            name: "name".into(),
            column_type: Type::String,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        },
        Column {
            name: "active".into(),
            column_type: Type::Bool,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        },
    ];
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    for trial in 0..200u64 {
        let count = rng.below(400);
        let mut wrote: Vec<Vec<Value>> = Vec::with_capacity(count);
        let mut writer = Writer::new(Vec::new(), columns.clone(), &WriteOptions::default()).expect("new writer");
        for i in 0..count {
            let name = if rng.below(4) == 0 {
                Value::Null
            } else {
                let len = rng.below(12);
                Value::String((0..len).map(|_| char::from(b'a' + (rng.below(26) as u8))).collect())
            };
            let active = match rng.below(3) {
                0 => Value::Null,
                1 => Value::Bool(true),
                _ => Value::Bool(false),
            };
            let row = vec![Value::Int(i as i64), name, active];
            writer.write_row(row.clone()).expect("write a row");
            wrote.push(row);
        }
        let bytes = writer.finish().expect("finish");

        let reader = Reader::open(bytes).expect("open what was written");
        let table = reader.table(None).expect("the table");
        assert_eq!(table.count(None).expect("count"), count as u64, "trial {trial}: row count");
        let found = table.rows(&Query::default()).expect("rows");
        assert_eq!(found.rows, wrote, "trial {trial}: the rows read back are the rows written");
    }
    println!("200 write->read roundtrips held");
}
