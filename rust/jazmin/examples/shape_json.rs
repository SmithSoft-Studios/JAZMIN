//! Runs an export shape (spec 10.4) on a file and writes its JSON, or its XML, to standard output: a template that turns a
//! table's rows into nested JSON, with lists, groups, sorts, limits and totals.
//!
//! ```text
//! cargo run --release --example shape_json -- people.jzm '{"$groupBy":"country","$rows":{"country":"country","people":{"$count":true}}}'
//! cargo run --release --example shape_json -- people.jzm '{"$rows":{"id":"id","name":"name"}}' '{"country":"ZA"}' > za.json
//! JAZMIN_KEY=jzk1-... cargo run --release --example shape_json -- secret.jzm 'People by country'
//! ```
//!
//! The second argument is the shape as JSON, or the name of a shape saved in the file. A third argument is a filter
//! (spec 9) that narrows the rows the shape is given. A file's key or password is taken from the environment
//! (`JAZMIN_KEY`, `JAZMIN_PASSWORD`), so that it is not left in the shell's history. `JAZMIN_PRETTY=1` indents the
//! output. `JAZMIN_TABLE` names the table a shape reads, in a file of several: the first one without it. A shape
//! can link to the file's other tables (`$from`). `JAZMIN_XML=export` writes XML, under a root element of that name.
//! `JAZMIN_SCHEMA=1` writes, instead of running the shape, a JSON Schema (draft 2020-12) of the shape's JSON output,
//! without reading a row.
//!
//! Prints, to standard error, the bytes written, the time taken and, on Linux, the most memory the process held.

use std::io::Write;
use std::time::Instant;

use jazmin::{Json, OpenOptions, Reader, ShapeOptions};

/// Counts what passes through to the output.
struct Counted<W: Write> {
    out: W,
    bytes: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        let written = self.out.write(buffer)?;
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().ok_or("usage: shape_json <file.jzm> <shape or name> [filter]")?;
    let shape = arguments.next().ok_or("usage: shape_json <file.jzm> <shape or name> [filter]")?;
    let filter = arguments.next().map(|text| Json::parse(&text).ok_or("the filter is not JSON")).transpose()?;
    let options = OpenOptions {
        key: std::env::var("JAZMIN_KEY").ok(),
        password: std::env::var("JAZMIN_PASSWORD").ok(),
        unlock_token: std::env::var("JAZMIN_UNLOCK_TOKEN").ok(),
        now: None,
        access_state: jazmin::AccessState::Off,
        as_of: None,
    };
    let shape_options = ShapeOptions {
        filter,
        pretty: std::env::var_os("JAZMIN_PRETTY").is_some(),
    };
    let started = Instant::now();
    let reader = Reader::open_path_with(&path, &options)?;
    let mut out = Counted {
        out: std::io::BufWriter::new(std::io::stdout().lock()),
        bytes: 0,
    };
    // JAZMIN_SCHEMA describes the shape's JSON output as a JSON Schema (draft 2020-12), without reading a row.
    if std::env::var_os("JAZMIN_SCHEMA").is_some() {
        let schema = match Json::parse(&shape) {
            Some(shape) => reader.table(std::env::var("JAZMIN_TABLE").ok().as_deref())?.shape_schema(&shape)?,
            None => reader.saved_shape_schema(&shape)?,
        };
        writeln!(out, "{schema}")?;
        out.flush()?;
        eprintln!("schema described in {} ms", started.elapsed().as_millis());
        return Ok(());
    }
    let xml = std::env::var("JAZMIN_XML").ok();
    match (Json::parse(&shape), &xml) {
        // The shape itself: it reads the table named, or the file's first, and is written as its rows are read.
        (Some(shape), root) => {
            let table = reader.table(std::env::var("JAZMIN_TABLE").ok().as_deref())?;
            match root {
                Some(root) => table.write_shape_xml(&shape, &shape_options, root, &mut out)?,
                None => table.write_shape_json(&shape, &shape_options, &mut out)?,
            }
        }
        // Not JSON: the name of a saved shape, which reads the table it was saved for.
        (None, Some(root)) => out.write_all(reader.saved_shape_xml(&shape, &shape_options, root)?.as_bytes())?,
        (None, None) => out.write_all(reader.saved_shape_json(&shape, &shape_options)?.as_bytes())?,
    }
    out.flush()?;
    eprintln!("{} bytes written in {} ms", out.bytes, started.elapsed().as_millis());
    // Linux: the peak resident set size of this process.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            eprintln!("peak memory: {}", line["VmHWM:".len()..].trim());
        }
    }
    Ok(())
}
