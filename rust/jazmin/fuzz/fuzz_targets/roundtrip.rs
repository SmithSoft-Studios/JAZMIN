// Fuzz the write -> read roundtrip: the fuzzer's bytes drive the rows of a small three-column table (id, name,
// active); the library writes the file, reads it back, and asserts the rows come back exactly as written. The
// property is that what the writer writes, the reader reads unchanged — a mismatch, panic or crash is a bug. The
// stable-Rust floor under this target is rust/jazmin/tests/fuzz_smoke.rs, which runs everywhere.
#![no_main]

use jazmin::{Column, Query, Reader, Type, Value, WriteOptions, Writer};
use libfuzzer_sys::fuzz_target;

fn column(name: &str, column_type: Type, nullable: bool) -> Column {
    Column { name: name.into(), column_type, nullable, description: None, attributes: None, item: None, fields: Vec::new() }
}

fuzz_target!(|data: &[u8]| {
    let columns = vec![
        column("id", Type::Int, false),
        column("name", Type::String, true),
        column("active", Type::Bool, true),
    ];
    let Ok(mut writer) = Writer::new(Vec::new(), columns.clone(), &WriteOptions::default()) else { return };
    let mut bytes = data.iter().copied();
    let mut wrote: Vec<Vec<Value>> = Vec::new();
    let mut id = 0i64;
    while let Some(tag) = bytes.next() {
        let name = if tag & 1 == 0 {
            Value::Null
        } else {
            let len = (bytes.next().unwrap_or(0) % 12) as usize;
            Value::String((0..len).map(|_| char::from(b'a' + bytes.next().unwrap_or(0) % 26)).collect())
        };
        let active = match (tag >> 1) & 3 {
            0 => Value::Null,
            1 => Value::Bool(true),
            _ => Value::Bool(false),
        };
        let row = vec![Value::Int(id), name, active];
        if writer.write_row(row.clone()).is_err() {
            return;
        }
        wrote.push(row);
        id += 1;
        if id > 2000 {
            break;
        }
    }
    let Ok(file) = writer.finish() else { return };
    let reader = Reader::open(file).expect("a file this library wrote must open");
    let table = reader.table(None).expect("its one table");
    assert_eq!(table.count(None).expect("count"), wrote.len() as u64);
    let found = table.rows(&Query::default()).expect("its rows");
    assert_eq!(found.rows, wrote, "the rows read back are the rows written");
});
