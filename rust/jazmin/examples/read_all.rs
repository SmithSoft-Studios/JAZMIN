//! Reads every row of every table of a file, one chunk in memory at a time, then every embedded file the key sees,
//! then checks the whole file. With an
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

use jazmin::{CheckedBy, Error, Json, OpenOptions, Query, Reader};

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
        unlock_token: std::env::var("JAZMIN_UNLOCK_TOKEN").ok(),
        now: None,
        // A measurement leaves nothing behind, unless JAZMIN_ACCESS_STATE names a folder for the record of a
        // key's last use (spec 7.7).
        access_state: match std::env::var_os("JAZMIN_ACCESS_STATE") {
            Some(folder) => jazmin::AccessState::Directory(folder.into()),
            None => jazmin::AccessState::Off,
        },
        as_of: None,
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
    // Embedded files (spec 6.8), when the file has any: each one whole. `JAZMIN_FILE_RANGE=start-end` reads that
    // part of each instead, which takes only the blocks that hold it; `JAZMIN_FILE_STREAM=1` streams each one block
    // by block with `open_file`, holding about one block in memory at a time rather than the whole file.
    let range = std::env::var("JAZMIN_FILE_RANGE").ok().and_then(|text| {
        let (start, end) = text.split_once('-')?;
        Some((start.parse::<u64>().ok()?, end.parse::<u64>().ok()?))
    });
    let stream = std::env::var("JAZMIN_FILE_STREAM").is_ok_and(|text| text != "0" && !text.is_empty());
    let files = reader.files()?;
    let mut file_bytes = 0u64;
    for file in &files {
        file_bytes += match range {
            Some((start, end)) => reader.read_file_range(&file.path, start.min(file.size), Some(end))?.len() as u64,
            None if stream => {
                let mut read = 0u64;
                for block in reader.open_file(&file.path)? {
                    read += block?.len() as u64;
                }
                read
            }
            None => reader.read_file(&file.path)?.len() as u64,
        };
    }
    let files_read = started.elapsed() - read;
    println!(
        "opened in {} ms; {rows} rows, {values} values read in {} ms",
        opened.as_millis(),
        read.as_millis()
    );
    if !files.is_empty() {
        println!("{} embedded files, {file_bytes} bytes read in {} ms", files.len(), files_read.as_millis());
    }
    let read = started.elapsed();
    match reader.verify() {
        Ok(verified) => {
            println!(
                "{} sections ({} bytes) checked by {} in {} ms",
                verified.sections,
                verified.bytes,
                verified.checked_by.name(),
                (started.elapsed() - read).as_millis()
            );
            // The quick check of a plain file: each section's CRC-32 and envelope, without decompressing it.
            if verified.checked_by == CheckedBy::Checksum {
                let before = started.elapsed();
                reader.verify_quick()?;
                println!("quick check in {} ms", (started.elapsed() - before).as_millis());
            }
        }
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
