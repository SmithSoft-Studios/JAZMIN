//! A transaction (spec 11.2): several calls written as one append, all of them or none, with one pair of flushes to
//! disk. The calls are written in call order, and each call's delete and upsert see the file as the earlier calls
//! leave it, so the file ends as running the calls one at a time — each its own `append` — would. A committed batch
//! is byte-for-byte the file one `append` with the merged rows writes.
//!
//! ```text
//! cargo run --release --example write_rows -- people.jzm 200000
//! cargo run --release --example transaction -- people.jzm
//! ```
//!
//! With a key in `JAZMIN_KEY`, or a password in `JAZMIN_PASSWORD`, the file is opened with it.

use std::time::Instant;

use jazmin::{begin_append, Append, Json, Value};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: transaction <file.jzm>")?;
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

    // begin_append takes append()'s options, without the rows: give those through the transaction's calls. No lock is
    // taken, and the file is not opened, until commit().
    let options = Append {
        key_columns: vec!["id".into()],
        key: std::env::var("JAZMIN_KEY").ok(),
        password: std::env::var("JAZMIN_PASSWORD").ok(),
        ..Append::default()
    };
    let mut tx = begin_append(&path, options)?;
    tx.insert((1_000_000..1_000_500).map(|i| row(i, "Inserted")).collect())?;
    tx.upsert((100_000..100_500).map(|i| row(i, "Upserted")).collect())?;
    tx.delete(Json::parse(r#"{"country": "NA"}"#).unwrap())?;

    let started = Instant::now();
    let done = tx.commit()?; // the three calls as one append; or tx.rollback() to discard them
    println!(
        "{} rows afterwards: {} inserted, {} updated, {} deleted, append {} (the batch counts once), in {} ms",
        done.row_count,
        done.inserted,
        done.updated,
        done.deleted,
        done.append_count,
        started.elapsed().as_millis()
    );
    Ok(())
}
