//! Writes a file again in full with `jazmin::compact` (spec 11.1), in its place, and prints the rows it has, its size
//! before and after, the time taken and, on Linux, the most memory the process held.
//!
//! ```text
//! cargo run --release --example write_rows -- people.jzm 200000
//! cargo run --release --example append_rows -- people.jzm
//! cargo run --release --example compact_file -- people.jzm
//! ```
//!
//! The rows that appends deleted or replaced are left out, the versions before the last are gone, and each index is
//! one piece again. With a key in `JAZMIN_KEY`, or a password in `JAZMIN_PASSWORD`, the file is opened and written
//! again with it; a file shared with access keys is compacted by its owner, with the owner key in `JAZMIN_KEY`.
//! Set `JAZMIN_REGROUP=1` to store each partition's rows together (a file shared with access keys, partitioned, with
//! no sort order or one that starts with the partition column): appends from many keys leave each partition in many
//! small chunks, and regrouping merges them. The result also says how many grants were dropped for expiry (spec 7.7).

use std::time::Instant;

use jazmin::{compact, Update};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: compact_file <file.jzm>")?;
    let given = Update {
        key: std::env::var("JAZMIN_KEY").ok(),
        password: std::env::var("JAZMIN_PASSWORD").ok(),
        regroup: std::env::var("JAZMIN_REGROUP").is_ok_and(|value| value != "0" && !value.is_empty()),
        ..Update::default()
    };
    let started = Instant::now();
    let done = compact(&path, &given)?;
    let rows: u64 = done.tables.iter().map(|(_, table)| table.row_count).sum();
    let tables = match done.tables.len() {
        1 => "1 table".to_owned(),
        several => format!("{several} tables"),
    };
    println!(
        "{rows} rows in {tables}, {} bytes before and {} after, {} expired grants dropped, in {} ms",
        done.bytes_before,
        done.bytes_after,
        done.expired_grants_removed,
        started.elapsed().as_millis()
    );
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("peak memory: {}", line["VmHWM:".len()..].trim());
        }
    }
    Ok(())
}
