//! Writes a file of rows made up here, one chunk in memory at a time, then reads it back and checks it whole.
//!
//! ```text
//! cargo run --release --example write_rows -- people.jzm 200000
//! ```
//!
//! Prints the rows written, the file's size, the time taken and, on Linux, the most memory the process held.

use std::fs::File;
use std::io::BufWriter;
use std::time::Instant;

use jazmin::{Column, Json, Reader, Type, Value, WriteOptions, Writer};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: write_rows <file.jzm> [rows]")?;
    let rows: i64 = std::env::args().nth(2).map_or(Ok(1000), |text| text.parse())?;
    let column = |name: &str, column_type: Type, nullable: bool| Column {
        name: name.into(),
        column_type,
        nullable,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    let columns = vec![
        column("id", Type::Int, false),
        column("name", Type::String, true),
        column("country", Type::String, true),
        column("score", Type::Float, true),
        column("balance", Type::Decimal, true),
        column("joined", Type::DateTime, true),
        column("active", Type::Bool, true),
        column("blob", Type::Binary, true),
        column("extra", Type::Json, true),
    ];
    let surnames = ["Smith", "Ndlovu", "Zoë 👋", "van der Merwe", "Okafor"];
    let countries = ["ZA", "NA", "BW", "ZW", "Côte d’Ivoire"];

    let started = Instant::now();
    let mut writer = Writer::new(BufWriter::new(File::create(&path)?), columns, &WriteOptions::default())?;
    for i in 0..rows {
        let text = |value: Option<String>| value.map_or(Value::Null, Value::String);
        writer.write_row(vec![
            Value::Int(i),
            text((i % 97 != 0).then(|| format!("Person {i} {}", surnames[i as usize % 5]))),
            text(countries.get(i as usize % 6).map(|country| country.to_string())),
            Value::Float((i % 4001) as f64 / 8.0 - 250.0),
            Value::Decimal(format!("{i}.{:02}", i % 100)),
            Value::DateTime(1_420_070_400_000 + i * 3_600_000),
            if i % 3 == 0 { Value::Null } else { Value::Bool(i % 2 == 0) },
            Value::Binary(vec![i as u8, (i >> 8) as u8, 7]),
            Value::Json(Json::parse(&format!(r#"{{"i":{i},"tags":["x",{}]}}"#, i % 2 == 0)).ok_or("not JSON")?),
        ])?;
    }
    writer.finish()?;
    let written = started.elapsed();
    println!("{rows} rows, {} bytes written in {} ms", std::fs::metadata(&path)?.len(), written.as_millis());
    // Linux: the peak resident set size of this process, before the file is read back.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("peak memory: {}", line["VmHWM:".len()..].trim());
        }
    }

    let reader = Reader::open_path(&path)?;
    let table = reader.table(None)?;
    let verified = reader.verify()?;
    println!("read back: {} rows, checked by {}", table.row_count(), verified.checked_by.name());
    Ok(())
}
