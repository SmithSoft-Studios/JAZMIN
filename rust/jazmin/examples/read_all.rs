//! Reads every row of every table of a file, one chunk in memory at a time, then checks the whole file. With an
//! access key (`jza1-...`) it reads the rows and columns the key was granted; only the owner key checks the file.
//!
//! ```text
//! cargo run --release --example read_all -- people.jzm
//! cargo run --release --example read_all -- people.jzm '{"country":"ZA","score":{"gt":100}}'
//! JAZMIN_KEY=jzk1-... cargo run --release --example read_all -- secret.jzm
//! ```
//!
//! With a filter (spec 9) as the second argument, only the rows it selects are read. A file's key or password is
//! taken from the environment (`JAZMIN_KEY`, `JAZMIN_PASSWORD`), so that it is not left in the shell's history.
//!
//! Prints the rows read, the time taken and, on Linux, the most memory the process held.

use std::time::Instant;

use jazmin::{Error, Json, OpenOptions, Query, Reader};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: read_all <file.jzm> [filter]")?;
    let filter = std::env::args()
        .nth(2)
        .map(|text| Json::parse(&text).ok_or("the filter is not JSON"))
        .transpose()?;
    let query = Query { filter, ..Query::default() };
    let options = OpenOptions {
        key: std::env::var("JAZMIN_KEY").ok(),
        password: std::env::var("JAZMIN_PASSWORD").ok(),
    };
    let started = Instant::now();
    let reader = Reader::open_path_with(&path, &options)?;
    let opened = started.elapsed();
    let mut rows = 0u64;
    let mut values = 0u64;
    for name in reader.tables() {
        reader.table(Some(name))?.for_each_row(&query, |row| {
            rows += 1;
            values += row.len() as u64;
        })?;
    }
    let read = started.elapsed();
    println!(
        "opened in {} ms; {rows} rows, {values} values read in {} ms",
        opened.as_millis(),
        read.as_millis()
    );
    match reader.verify() {
        Ok(verified) => println!(
            "{} sections ({} bytes) checked by {} in {} ms",
            verified.sections,
            verified.bytes,
            verified.checked_by.name(),
            (started.elapsed() - read).as_millis()
        ),
        // An access key cannot open the sections of other keys.
        Err(Error::Validation(why)) => println!("not checked: {why}"),
        Err(other) => return Err(other.into()),
    }
    // Linux: the peak resident set size of this process.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("peak memory: {}", line["VmHWM:".len()..].trim());
        }
    }
    Ok(())
}
