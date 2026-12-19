//! Updates a file the `write_rows` example wrote (spec 11.1), and prints what was done, the time taken and, on Linux,
//! the most memory the process held.
//!
//! ```text
//! cargo run --release --example write_rows -- people.jzm 200000
//! cargo run --release --example update_rows -- people.jzm
//! ```
//!
//! The changes: the rows of NA deleted, `score` set to 0 in the rows with an id under 20,000, 1,000 rows upserted
//! by id (ids 100,000 to 100,999, which the file has when it has that many rows) and 1,000 rows inserted after
//! the others (ids from 1,000,000). With a key in `JAZMIN_KEY`, or a password in `JAZMIN_PASSWORD`, the file is
//! opened and written again with it.

use std::time::Instant;

use jazmin::{update, Json, TableChanges, Update, Value};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: update_rows <file.jzm>")?;
    let row = |i: i64, name: &str| {
        vec![
            Value::Int(i),
            Value::String(format!("Person {i} {name}")),
            Value::String("ZA".into()),
            Value::Float(1.5),
            Value::Decimal(format!("{i}.00")),
            Value::DateTime(1_700_000_000_000 + i),
            Value::Bool(true),
            Value::Null,
            Value::Null,
        ]
    };
    let changes = TableChanges {
        delete: Json::parse(r#"{"country": "NA"}"#),
        set: vec![("score".into(), Value::Float(0.0))],
        set_where: Json::parse(r#"{"id": {"lt": 20000}}"#),
        upsert: (100_000..101_000).map(|i| row(i, "Upserted")).collect(),
        key_columns: vec!["id".into()],
        insert: (1_000_000..1_001_000).map(|i| row(i, "Inserted")).collect(),
        ..TableChanges::default()
    };
    let given = Update {
        tables: vec![(String::new(), changes)],
        key: std::env::var("JAZMIN_KEY").ok(),
        password: std::env::var("JAZMIN_PASSWORD").ok(),
        ..Update::default()
    };
    let started = Instant::now();
    let done = update(&path, &given)?;
    let (_, done) = &done[0];
    println!(
        "{} rows afterwards: {} inserted, {} updated, {} deleted, in {} ms",
        done.row_count,
        done.inserted,
        done.updated,
        done.deleted,
        started.elapsed().as_millis()
    );
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("peak memory: {}", line["VmHWM:".len()..].trim());
        }
    }
    Ok(())
}
