//! Writes a file of rows made up here, one chunk in memory at a time, then reads it back and checks it whole.
//!
//! ```text
//! cargo run --release --example write_rows -- people.jzm 200000
//! cargo run --release --example write_rows -- people.jzm 200000 indexed
//! ```
//!
//! With `indexed` the file has a sorted index on `name`, `country`, `joined` and `active`, a trigram index on
//! `name`, and declares that its rows are sorted by `id`.
//!
//! With a key in the environment variable `JAZMIN_KEY` (`jzk1-...`), or a password in `JAZMIN_PASSWORD`, the file is
//! encrypted with it (a key belongs in neither a command line nor a source file):
//!
//! ```text
//! JAZMIN_KEY=jzk1-... cargo run --release --example write_rows -- people.jzm 200000
//! ```
//!
//! With `shared` the file is shared with access keys (it needs `JAZMIN_KEY`, the owner key): its rows come country
//! by country, each country a partition, `balance` and `blob` are a column group of their own, and two access keys
//! are made here: one for the rows of ZA without that group, and one for every row and column, which expires in 90
//! days and is an online key: it opens the file only with its unlock token (spec 7.7).
//!
//! ```text
//! JAZMIN_KEY=jzk1-... cargo run --release --example write_rows -- people.jzm 200000 shared
//! ```
//!
//! With `files` the file stores a page and an image too (spec 6.8), which are listed when it is read back:
//!
//! ```text
//! cargo run --release --example write_rows -- people.jzm 200000 files
//! cargo run --release --example write_rows -- people.jzm 200000 files video.mp4    # and a file from disk
//! ```
//!
//! With `shared-files` the shared file stores them, for every key (it needs `JAZMIN_KEY`).
//!
//! With `shared-masked` the shared file masks two columns under a password (spec 7.6.8): `name`, showing its first and
//! last characters, in the rows with an id of 100,000 or more, and `score`, showing nothing. The first key is given
//! `name`, masked.
//!
//! Prints the rows written, the file's size, the time taken and, on Linux, the most memory the process held.

use std::fs::File;
use std::io::BufWriter;
use std::time::Instant;

use jazmin::{
    Access, AccessState, Column, ColumnGroup, FileLock, Grant, Granted, Index, Json, Mask, MaskShow, OpenOptions, Package, Page, PdfSettings, Reader,
    SaveShape, ShapeOptions, StoreFile, Type, Value, WriteOptions, Writer,
};

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: write_rows <file.jzm> [rows] [indexed|shared]")?;
    let rows: i64 = std::env::args().nth(2).map_or(Ok(1000), |text| text.parse())?;
    let index = |column: &str, kind: &str| Index {
        column: column.into(),
        kind: kind.into(),
    };
    let options = match std::env::args().nth(3).as_deref() {
        Some("indexed") => WriteOptions {
            indexes: vec![
                index("name", "sorted"),
                index("name", "trigram"),
                index("country", "sorted"),
                index("joined", "sorted"),
                index("active", "sorted"),
            ],
            sorted_by: vec!["id".into()],
            ..WriteOptions::default()
        },
        // With `files` the file is a small document: a page that opens first, and an image (spec 6.8).
        Some("files" | "shared-files") => WriteOptions {
            package: Some(Package {
                title: Some("People".into()),
                // Its pages, shown as tabs: the first opens first. PDFs of the document are A4, on their side.
                pages: vec![Page {
                    path: "index.html".into(),
                    title: "Everyone".into(),
                    ..Page::default()
                }],
                pdf: Some(PdfSettings {
                    format: Some("A4".into()),
                    landscape: Some(true),
                    ..PdfSettings::default()
                }),
                // The image is the document's own: viewers keep it out of their lists of files.
                files: vec!["img/".into()],
                ..Package::default()
            }),
            ..WriteOptions::default()
        },
        Some("shared" | "shared-masked") | None => WriteOptions::default(),
        Some(other) => return Err(format!("'{other}' is not known: indexed, shared, files, shared-files or shared-masked").into()),
    };
    let files = matches!(std::env::args().nth(3).as_deref(), Some("files" | "shared-files"));
    // A document keeps an export shape by name too (spec 6.8, 10.4), which is run when the file is read back.
    let options = match files {
        true => WriteOptions {
            shapes: vec![SaveShape {
                description: Some("How many people live in each country".into()),
                default: true,
                ..SaveShape::new(
                    "People by country",
                    Json::parse(r#"{"$groupBy":"country","$sort":["country"],"$rows":{"country":"country","people":{"$count":true}}}"#).ok_or("the shape")?,
                )
            }],
            ..options
        },
        false => options,
    };
    let shared = matches!(std::env::args().nth(3).as_deref(), Some("shared" | "shared-files" | "shared-masked"));
    let masked = std::env::args().nth(3).as_deref() == Some("shared-masked");
    // A key or a password from the environment: the file is encrypted with it, and read back with it.
    let secret = |name: &str| std::env::var(name).ok().filter(|text| !text.is_empty());
    let mut options = WriteOptions {
        key: secret("JAZMIN_KEY"),
        password: secret("JAZMIN_PASSWORD"),
        ..options
    };
    // Shared with two access keys, made here for the owner key: what each may read is sealed for it in the file.
    let mut access_keys = Vec::new();
    let unlock_token = jazmin::generate_unlock_token()?;
    if shared {
        let owner = options.key.as_deref().ok_or("shared: give the owner key in JAZMIN_KEY")?;
        access_keys = vec![jazmin::generate_access_key(owner)?, jazmin::generate_access_key(owner)?];
        options.access = Some(Access {
            masks: Vec::new(),
            partition_by: Some("country".into()),
            column_groups: vec![ColumnGroup {
                name: "pii".into(),
                columns: vec!["balance".into(), "blob".into()],
            }],
            grants: vec![
                Grant {
                    key: access_keys[0].clone(),
                    rows: Granted::Named(vec!["ZA".into()]),
                    columns: Granted::Named(vec!["*".into()]),
                    label: Some("ZA, without pii".into()),
                    ..Grant::default()
                },
                Grant {
                    key: access_keys[1].clone(),
                    rows: Granted::All,
                    columns: Granted::All,
                    expires: Some(now_ms() + 90 * 24 * 60 * 60 * 1000),
                    unlock_token: Some(unlock_token.clone()),
                    ..Grant::default()
                },
            ],
        });
    }
    if let (true, Some(access)) = (masked, options.access.as_mut()) {
        options.locks = vec![FileLock {
            password: Some("a long passphrase for the names".into()),
            iterations: 1000,
            ..FileLock::new("people")
        }];
        access.masks = vec![
            Mask {
                show: MaskShow::FirstLast { first: 1, last: 2 },
                rows: Json::parse(r#"{"id":{"gte":100000}}"#),
                ..Mask::new("name", "people")
            },
            Mask::new("score", "people"),
        ];
        access.grants[0].columns = Granted::Named(vec!["*".into(), "mask.name".into()]);
    }
    let open = OpenOptions {
        key: options.key.clone(),
        password: options.password.clone(),
        ..OpenOptions::default()
    };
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
    let mut writer = Writer::new(BufWriter::new(File::create(&path)?), columns, &options)?;
    for i in 0..rows {
        let text = |value: Option<String>| value.map_or(Value::Null, Value::String);
        writer.write_row(vec![
            Value::Int(i),
            text((i % 97 != 0).then(|| format!("Person {i} {}", surnames[i as usize % 5]))),
            // A chunk holds rows of one partition: the rows of a shared file come country by country.
            text(
                countries
                    .get(if shared { (i * 6 / rows) as usize } else { i as usize % 6 })
                    .map(|country| country.to_string()),
            ),
            Value::Float((i % 4001) as f64 / 8.0 - 250.0),
            Value::Decimal(format!("{i}.{:02}", i % 100)),
            Value::DateTime(1_420_070_400_000 + i * 3_600_000),
            if i % 3 == 0 { Value::Null } else { Value::Bool(i % 2 == 0) },
            Value::Binary(vec![i as u8, (i >> 8) as u8, 7]),
            Value::Json(Json::parse(&format!(r#"{{"i":{i},"tags":["x",{}]}}"#, i % 2 == 0)).ok_or("not JSON")?),
        ])?;
    }
    if files {
        let stored = |path: &str| StoreFile {
            path: path.into(),
            ..StoreFile::default()
        };
        writer.add_file(&stored("index.html"), b"<h1>People</h1><img src=\"img/dot.svg\">")?;
        // Bytes that come from a source, as a file on disk does, are read a block at a time. Viewers offer no
        // "save" for this one.
        let dot = StoreFile {
            actions: vec![("save".into(), false)],
            ..stored("img/dot.svg")
        };
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><circle cx=\"4\" cy=\"4\" r=\"4\"/></svg>";
        writer.add_file_from(&dot, &mut std::io::Cursor::new(&svg[..]))?;
        // A fifth argument names a file on disk to store as well: it is read a block at a time, however large.
        if let Some(on_disk) = std::env::args().nth(4) {
            let name = std::path::Path::new(&on_disk)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("the file to store needs a name")?;
            let started = Instant::now();
            writer.add_file_from(&stored(&format!("attached/{name}")), &mut File::open(&on_disk)?)?;
            println!("stored {on_disk} in {} ms", started.elapsed().as_millis());
        }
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

    let reader = Reader::open_path_with(&path, &open)?;
    let table = reader.table(None)?;
    let verified = reader.verify()?;
    println!("read back: {} rows, checked by {}", table.row_count(), verified.checked_by.name());
    for mask in table.masked()? {
        println!("masks {} under the lock {}, showing {:?}", mask.column, mask.lock.id, mask.shown);
    }
    for file in reader.files()? {
        println!("stores {} ({}, {} bytes)", file.path, file.media_type, file.size);
    }
    for shape in reader.shapes()? {
        let text = reader.saved_shape_json(&shape.name, &ShapeOptions::default())?;
        println!(
            "keeps the shape '{}', which gives {} bytes of JSON: {}...",
            shape.name,
            text.len(),
            &text[..text.len().min(60)]
        );
    }
    if let Some(package) = reader.package()? {
        let mut settings = String::new();
        for (name, _) in package.as_object().unwrap_or_default() {
            settings.push_str(if settings.is_empty() { "" } else { ", " });
            settings.push_str(name);
        }
        println!("a document with: {settings}");
    }
    if !table.indexes().is_empty() {
        let started = Instant::now();
        let found = table.count(Json::parse(r#"{"name":{"contains":"99999"}}"#).as_ref())?;
        println!(
            "{} indexes; {found} rows whose name contains 99999, found in {} microseconds",
            table.indexes().len(),
            started.elapsed().as_micros()
        );
    }
    for (n, key) in access_keys.iter().enumerate() {
        // The second key is the online one. No record of its use is kept here (`access_state`): by default a key
        // that expires leaves one in the user's own folder, so that a clock set back is noticed.
        let options = OpenOptions {
            unlock_token: (n == 1).then(|| unlock_token.clone()),
            access_state: AccessState::Off,
            ..OpenOptions::key(key.clone())
        };
        let reader = Reader::open_path_with(&path, &options)?;
        let table = reader.table(None)?;
        println!("an access key reads {} rows of {} columns", table.count(None)?, table.columns().len());
    }
    Ok(())
}
