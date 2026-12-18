//! Appends to a file the `write_rows` example wrote (spec 11.2), and prints what was done, the time taken and, on
//! Linux, the most memory the process held.
//!
//! ```text
//! cargo run --release --example write_rows -- people.jzm 200000
//! cargo run --release --example append_rows -- people.jzm
//! ```
//!
//! The append: 1,000 rows inserted (ids from 1,000,000), 1,000 rows upserted by id (ids 100,000 to 100,999, which
//! the file has when it has that many rows), and the rows of NA deleted. Only the new rows are written: the time
//! is that of finding the rows to delete and replace, and of the new rows. With a key in `JAZMIN_KEY`, or a
//! password in `JAZMIN_PASSWORD`, the file is opened with it.
//!
//! A file shared with access keys (`write_rows -- people.jzm 200000 shared`) is appended to by its owner: the
//! owner key in `JAZMIN_KEY`. The new rows go to their partitions, and each access key sees what its grant opens.

use std::time::Instant;

use jazmin::{append, Append, Json, Value};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: append_rows <file.jzm>")?;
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
    let given = Append {
        insert: (1_000_000..1_001_000).map(|i| row(i, "Inserted")).collect(),
        upsert: (100_000..101_000).map(|i| row(i, "Upserted")).collect(),
        key_columns: vec!["id".into()],
        delete: Json::parse(r#"{"country": "NA"}"#),
        key: std::env::var("JAZMIN_KEY").ok(),
        password: std::env::var("JAZMIN_PASSWORD").ok(),
        ..Append::default()
    };
    let started = Instant::now();
    let done = append(&path, &given)?;
    println!(
        "{} rows afterwards: {} inserted, {} updated, {} deleted, append {}, in {} ms",
        done.row_count,
        done.inserted,
        done.updated,
        done.deleted,
        done.append_count,
        started.elapsed().as_millis()
    );
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("peak memory: {}", line["VmHWM:".len()..].trim());
        }
    }
    Ok(())
}
