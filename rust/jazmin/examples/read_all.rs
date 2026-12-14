//! Reads every row of every table of a file, one chunk in memory at a time, then checks the whole file.
//!
//! ```text
//! cargo run --release --example read_all -- people.jzm
//! cargo run --release --example read_all -- people.jzm '{"country":"ZA","score":{"gt":100}}'
//! ```
//!
//! With a filter (spec 9) as the second argument, only the rows it selects are read.
//!
//! Prints the rows read, the time taken and, on Linux, the most memory the process held.

use std::time::Instant;

use jazmin::{Json, Query, Reader};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: read_all <file.jzm> [filter]")?;
    let filter = std::env::args()
        .nth(2)
        .map(|text| Json::parse(&text).ok_or("the filter is not JSON"))
        .transpose()?;
    let query = Query { filter, ..Query::default() };
    let started = Instant::now();
    let reader = Reader::open_path(&path)?;
    let mut rows = 0u64;
    let mut values = 0u64;
    for name in reader.tables() {
        reader.table(Some(name))?.for_each_row(&query, |row| {
            rows += 1;
            values += row.len() as u64;
        })?;
    }
    let read = started.elapsed();
    let verified = reader.verify()?;
    println!("{rows} rows, {values} values read in {} ms", read.as_millis());
    println!(
        "{} sections ({} bytes) checked by {} in {} ms",
        verified.sections,
        verified.bytes,
        verified.checked_by.name(),
        (started.elapsed() - read).as_millis()
    );
    // Linux: the peak resident set size of this process.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("peak memory: {}", line["VmHWM:".len()..].trim());
        }
    }
    Ok(())
}
