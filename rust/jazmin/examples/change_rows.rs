//! Changes made through a document (spec 7.9), on a file the `write_rows` example wrote: the file is copied into a
//! document that lets its rows change, a change file is made on it (1,000 rows updated, 100 added, 100 deleted) and
//! applied. Prints the time each step took and, on Linux, the most memory the process held.
//!
//! ```text
//! cargo run --release --example write_rows -- people.jzm 200000
//! cargo run --release --example change_rows -- people.jzm document.jzm
//! ```

use std::time::Instant;

use jazmin::{apply_changes, write_changes, ApplyOptions, Changes, EditSettings, Package, Query, Reader, Value, WriteOptions, Writer};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (from, to) = match (args.next(), args.next()) {
        (Some(from), Some(to)) => (from, to),
        _ => return Err("usage: change_rows <people.jzm> <document.jzm>".into()),
    };
    // The document: the rows of the file, and what may change in them.
    let started = Instant::now();
    {
        let source = Reader::open_path(&from)?;
        let table = source.table(None)?;
        let options = WriteOptions {
            indexes: vec![jazmin::Index {
                column: "id".into(),
                kind: "sorted".into(),
            }],
            package: Some(Package {
                edit: Some(EditSettings {
                    key: vec!["id".into()],
                    columns: vec!["name".into(), "score".into(), "active".into()],
                    add: Some(true),
                    delete: Some(true),
                    ..EditSettings::default()
                }),
                ..Package::default()
            }),
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(std::fs::File::create(&to)?, table.columns().to_vec(), &options)?;
        let mut cursor = table.cursor(&Query::default())?;
        while let Some(rows) = table.next_rows(&mut cursor)? {
            for row in rows {
                writer.write_row(row)?;
            }
        }
        writer.finish()?;
    }
    println!("document written in {} ms", started.elapsed().as_millis());

    let named = |pairs: Vec<(&str, Value)>| pairs.into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
    let changes = Changes {
        update: (0..1000)
            .map(|i| named(vec![("id", Value::Int(i * 150)), ("name", Value::String(format!("Changed {i}")))]))
            .collect(),
        add: (0..100)
            .map(|i| named(vec![("id", Value::Int(1_000_000 + i)), ("name", Value::String(format!("Added {i}")))]))
            .collect(),
        delete: (0..100).map(|i| named(vec![("id", Value::Int(i * 150 + 7))])).collect(),
    };
    let started = Instant::now();
    let change = write_changes(&Reader::open_path(&to)?, &changes, None, None)?;
    println!("change file of {} bytes made in {} ms", change.len(), started.elapsed().as_millis());
    let started = Instant::now();
    let done = apply_changes(&to, &change, &ApplyOptions::default())?;
    println!(
        "applied in {} ms: {} updated, {} added, {} deleted, {} held, {} refused",
        started.elapsed().as_millis(),
        done.updated,
        done.added,
        done.deleted,
        done.conflicts.len(),
        done.refused.len()
    );
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("peak memory: {}", line["VmHWM:".len()..].trim());
        }
    }
    Ok(())
}
