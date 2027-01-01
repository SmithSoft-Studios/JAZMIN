//! Lists the versions a file holds, and reads a table as of an earlier version (spec 11.3).
//!
//! Run: `cargo run --example versions -- <file.jzm> [as-of-version]`. With a version number it prints that version's
//! row counts; without one it lists every version, newest first. For an encrypted file set `JAZMIN_KEY` (an
//! access-controlled file needs its owner key to list versions).

use jazmin::{OpenOptions, Reader};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().ok_or("usage: versions <file.jzm> [as-of-version]")?;
    let as_of = arguments.next().map(|text| text.parse::<u64>()).transpose()?;

    let options = OpenOptions {
        key: std::env::var("JAZMIN_KEY").ok(),
        password: std::env::var("JAZMIN_PASSWORD").ok(),
        as_of,
        ..OpenOptions::default()
    };
    let reader = Reader::open_path_with(&path, &options)?;

    match as_of {
        Some(version) => {
            // Opened as of that version: only what it held is visible.
            for table in reader.tables() {
                let count = reader.table(Some(table))?.count(None)?;
                println!("as of version {version}: {table} has {count} rows");
            }
        }
        None => {
            for version in reader.versions()? {
                let note = version.note.as_deref().unwrap_or("");
                let rows: Vec<String> = version.rows.iter().map(|(name, count)| format!("{name}={count}")).collect();
                println!("version {} (written_at {}) {} {note}", version.version, version.written_at, rows.join(" "));
            }
        }
    }
    Ok(())
}
