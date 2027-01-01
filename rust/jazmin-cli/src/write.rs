//! Building a JAZMIN file from data or from a write spec, over the core writer. Shared by `create`, `append` and
//! `convert`.
//!
//! Two ways in:
//!
//! - **A data file** (`--from`): JSON, JSON Lines, CSV or XML. The columns are inferred (or taken from a spec), and
//!   the rows are streamed into the writer, so a file larger than memory still imports.
//! - **A write spec** (`--spec`): a JSON object in the shape of a conformance `write` case — `columns` (or `tables`),
//!   `rows`, `sortedBy`, `chunkRows`, `codec`, `metadata`, `kdfIterations` and stored `files`. This is the full,
//!   explicit surface (every type, nested columns, indexes, several tables). A key or a password never goes in the
//!   spec: it is given with `--key-*` / `--password-*` (secrets, never on the command line), as everywhere else.
//!
//! The spec parsing mirrors the core's own conformance writer (`rust/jazmin/tests/conformance.rs`), so the tool
//! writes byte-for-byte what the bindings write for the same input.

use std::fs;
use std::io::Write;
use std::path::Path;

use jazmin::{
    csv_columns, datetime_from_text, json_columns_bytes, xml_columns, Access, AddFile, Append, Changes, Codec, Column, ColumnGroup, CsvRows, EditLimit,
    EditSettings, FileContent, FileLock, Grant, Granted, Index, Json, JsonRows, Mask, MaskShow, Package, SortKey, StoreFile, TableChanges, Type, Update, Value,
    WriteOptions, WriteTable, Writer, XmlRows,
};

use crate::Fail;

/// The data formats a file can be imported from, or exported to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// A JSON array of objects, or JSON Lines (one object a line).
    Json,
    /// JSON Lines, one object a line.
    JsonLines,
    Csv,
    Xml,
    /// A JAZMIN file.
    Jazmin,
}

impl Format {
    /// The format a path's extension names, for `convert`.
    pub fn of_path(path: &str) -> Result<Format, Fail> {
        let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "jzm" => Ok(Format::Jazmin),
            "json" => Ok(Format::Json),
            "jsonl" | "ndjson" => Ok(Format::JsonLines),
            "csv" | "tsv" => Ok(Format::Csv),
            "xml" => Ok(Format::Xml),
            other => Err(Fail::Usage(format!(
                "'{path}': the extension '{other}' is not one of jzm, json, jsonl, csv or xml"
            ))),
        }
    }

    /// The format a `--from NAME` names, defaulting to the path's extension.
    pub fn named(name: &str) -> Result<Format, Fail> {
        match name {
            "json" => Ok(Format::Json),
            "jsonl" | "ndjson" => Ok(Format::JsonLines),
            "csv" => Ok(Format::Csv),
            "xml" => Ok(Format::Xml),
            other => Err(Fail::Usage(format!("format is '{other}', not json, jsonl, csv or xml"))),
        }
    }
}

/// How an import reads a data file: the delimiter for CSV, and whether to infer types and detect dates.
pub struct ImportOptions {
    pub delimiter: char,
    pub infer_types: bool,
    pub detect_dates: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            delimiter: ',',
            infer_types: true,
            detect_dates: false,
        }
    }
}

/// The columns a data file has: inferred from the file itself (JSON/CSV/XML), so the row pass can match them.
fn import_columns(path: &str, format: Format, options: &ImportOptions) -> Result<Vec<Column>, Fail> {
    match format {
        Format::Json | Format::JsonLines => {
            let bytes = fs::read(path)?;
            Ok(json_columns_bytes(&bytes, options.detect_dates)?)
        }
        Format::Csv => Ok(csv_columns(fs::File::open(path)?, options.delimiter, options.infer_types)?),
        Format::Xml => Ok(xml_columns(fs::File::open(path)?, options.infer_types)?),
        Format::Jazmin => Err(Fail::Usage("a JAZMIN file is not imported as data".to_owned())),
    }
}

/// Streams the rows of a data file into `write_row`, matching the given columns. The file is read a second time (the
/// first inferred the columns), so the rows never all sit in memory.
pub fn stream_rows(
    path: &str,
    format: Format,
    columns: &[Column],
    options: &ImportOptions,
    mut write_row: impl FnMut(Vec<Value>) -> Result<(), Fail>,
) -> Result<(), Fail> {
    match format {
        Format::Json | Format::JsonLines => {
            let bytes = fs::read(path)?;
            let mut rows = JsonRows::from_bytes(&bytes, columns.to_vec())?;
            while let Some(row) = rows.next_row()? {
                write_row(row)?;
            }
        }
        Format::Csv => {
            let mut rows = CsvRows::new(fs::File::open(path)?, options.delimiter, columns.to_vec(), true)?;
            while let Some(row) = rows.next_row()? {
                write_row(row)?;
            }
        }
        Format::Xml => {
            let mut rows = XmlRows::new(fs::File::open(path)?, columns.to_vec(), true)?;
            while let Some(row) = rows.next_row()? {
                write_row(row)?;
            }
        }
        Format::Jazmin => return Err(Fail::Usage("a JAZMIN file is not imported as data".to_owned())),
    }
    Ok(())
}

/// Options for a new file that do not come from the data: how it is chunked and compressed, its order, and its
/// encryption. The spec may set the same; a flag on the command line wins.
#[derive(Default)]
pub struct CreateOptions {
    pub key: Option<String>,
    pub password: Option<String>,
    pub kdf_iterations: Option<u32>,
    pub chunk_rows: Option<usize>,
    pub codec: Option<Codec>,
    pub sorted_by: Vec<String>,
}

impl CreateOptions {
    /// Lays the command-line options over the base the spec built.
    fn onto(&self, mut base: WriteOptions) -> WriteOptions {
        if self.key.is_some() {
            base.key = self.key.clone();
        }
        if self.password.is_some() {
            base.password = self.password.clone();
        }
        if let Some(n) = self.kdf_iterations {
            base.kdf_iterations = n;
        }
        if let Some(n) = self.chunk_rows {
            base.chunk_rows = n;
        }
        if let Some(codec) = self.codec {
            base.codec = codec;
        }
        if !self.sorted_by.is_empty() {
            base.sorted_by = self.sorted_by.clone();
        }
        base
    }
}

/// A new file, written beside the target and renamed into place only when it is complete. On any error the partial
/// file is removed and the target is left as it was (spec 11: a refused write leaves nothing behind). `build` writes
/// the file to the writer it is given and returns its result and the writer, which `finish` hands back.
fn atomically<T>(path: &str, build: impl FnOnce(std::io::BufWriter<fs::File>) -> Result<(T, std::io::BufWriter<fs::File>), Fail>) -> Result<T, Fail> {
    let tmp = format!("{path}.tmp-{}", std::process::id());
    let result = (|| {
        let out = std::io::BufWriter::new(fs::File::create(&tmp)?);
        let (value, out) = build(out)?;
        out.into_inner().map_err(|e| Fail::from(e.into_error()))?;
        Ok(value)
    })();
    match result {
        Ok(value) => {
            fs::rename(&tmp, path)?;
            Ok(value)
        }
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            Err(error)
        }
    }
}

/// Creates a file at `path` by importing a data file, with the columns inferred from it. Returns the rows written.
pub fn create_from(path: &str, from: &str, format: Format, import: &ImportOptions, options: &CreateOptions) -> Result<u64, Fail> {
    let columns = import_columns(from, format, import)?;
    let write = options.onto(WriteOptions::default());
    atomically(path, |out| {
        let mut writer = Writer::new(out, columns.clone(), &write)?;
        let mut rows = 0u64;
        stream_rows(from, format, &columns, import, |row| {
            rows += 1;
            Ok(writer.write_row(row)?)
        })?;
        Ok((rows, writer.finish()?))
    })
}

/// Creates a file at `path` from a write spec (a JSON object in the shape of a conformance `write` case). Returns the
/// rows written across its tables.
pub fn create_spec(path: &str, spec: &Json, options: &CreateOptions) -> Result<u64, Fail> {
    no_secret_in_spec(spec)?;
    // A shared file's access (partitions, grants, column groups, masks) and its locks, with the masks taken from the
    // single table's columns (the only shape a `sequences` case has); the document's edit settings (spec 7.9).
    let access = access_of(spec)?;
    let locks = locks_of(spec.get("locks"))?;
    let package = spec.get("edit").map(package_of);
    let mut write = WriteOptions {
        kdf_iterations: match spec.get("kdfIterations").and_then(Json::as_f64) {
            // Refuse a value that is not a whole number inside the 32-bit range, rather than let `as u32` wrap it
            // (which could quietly weaken a password-derived key by folding a high count into the accepted range).
            Some(n) if n.is_finite() && n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&n) => n as u32,
            Some(_) => return Err(Fail::Usage(format!("kdfIterations is a whole number from 0 to {}", u32::MAX))),
            None => WriteOptions::default().kdf_iterations,
        },
        chunk_rows: match spec.get("chunkRows").and_then(Json::as_f64) {
            Some(n) => n as usize,
            None => WriteOptions::default().chunk_rows,
        },
        codec: match spec.get("codec").and_then(Json::as_str) {
            Some("none") => Codec::None,
            Some("deflate") | None => Codec::Deflate,
            Some(other) => return Err(Fail::Usage(format!("codec is '{other}', not none or deflate"))),
        },
        metadata: spec.get("metadata").cloned(),
        access,
        locks,
        package,
        ..WriteOptions::default()
    };

    let tables: Vec<(WriteTable, Vec<Vec<Value>>)> = match spec.get("tables").and_then(Json::as_array) {
        Some(tables) => tables.iter().map(table_of).collect::<Result<_, _>>()?,
        None => vec![table_of(spec)?],
    };
    if tables.is_empty() {
        return Err(Fail::Usage("a spec has 'columns' (or 'tables')".to_owned()));
    }
    // For a single table the indexes and order live in the write options; for several they stay with each table.
    if spec.get("tables").is_none() {
        let (table, _) = &tables[0];
        write.indexes = table.indexes.clone();
        write.sorted_by = table.sorted_by.clone();
        write.sort = table.sort.clone();
    }
    let write = options.onto(write);

    let several = spec.get("tables").is_some();
    let files: Vec<(StoreFile, Vec<u8>)> = spec
        .get("files")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(store_file_of)
        .collect::<Result<_, _>>()?;
    atomically(path, |out| {
        let mut writer = if several {
            Writer::with_tables(out, tables.iter().map(|(t, _)| t.clone()).collect(), &write)?
        } else {
            Writer::new(out, tables[0].0.columns.clone(), &write)?
        };
        for (n, (table, rows)) in tables.iter().enumerate() {
            if n > 0 {
                writer.start_table(&table.name)?;
            }
            for row in rows {
                writer.write_row(row.clone())?;
            }
        }
        for (file, bytes) in &files {
            writer.add_file(file, bytes)?;
        }
        let count = tables.iter().map(|(_, rows)| rows.len() as u64).sum();
        Ok((count, writer.finish()?))
    })
}

/// A key or a password never goes in a spec file (it may be a secret put there by mistake): it is given with a
/// secret option instead.
fn no_secret_in_spec(spec: &Json) -> Result<(), Fail> {
    for name in ["key", "password"] {
        if spec.get(name).is_some() {
            return Err(Fail::Usage(format!(
                "a {name} does not go in the spec; give it with --{name}-file, --{name}-env or --{name}-stdin"
            )));
        }
    }
    Ok(())
}

/// One table of a spec: its definition (columns, indexes, order) and its rows as values.
fn table_of(given: &Json) -> Result<(WriteTable, Vec<Vec<Value>>), Fail> {
    let columns_json = given
        .get("columns")
        .and_then(Json::as_array)
        .ok_or_else(|| Fail::Usage("a table has a 'columns' list".to_owned()))?;
    let columns: Vec<Column> = columns_json.iter().map(column_of).collect::<Result<_, _>>()?;

    let mut indexes = Vec::new();
    for (column, given) in columns.iter().zip(columns_json) {
        for kind in given.get("index").and_then(Json::as_array).into_iter().flatten() {
            indexes.push(Index {
                column: column.name.clone(),
                kind: kind.as_str().ok_or_else(|| Fail::Usage("an index kind is text".to_owned()))?.to_owned(),
            });
        }
    }

    let keys = sort_keys(given.get("sortedBy"))?;
    let (sorted_by, sort) = if keys.iter().all(|k| !k.nocase && !k.natural) {
        (keys.into_iter().map(|k| k.column).collect(), Vec::new())
    } else {
        (Vec::new(), keys)
    };

    let rows = given.get("rows").and_then(Json::as_array).into_iter().flatten();
    let rows: Vec<Vec<Value>> = rows
        .map(|row| {
            columns
                .iter()
                .map(|c| native(c, row.get(&c.name).unwrap_or(&Json::Null)))
                .collect::<Result<_, _>>()
        })
        .collect::<Result<_, _>>()?;

    let name = given.get("name").and_then(Json::as_str).unwrap_or_default().to_owned();
    Ok((
        WriteTable {
            name,
            columns,
            indexes,
            sorted_by,
            sort,
            ..WriteTable::default()
        },
        rows,
    ))
}

/// The order a table's rows come in (spec 6.7): a column name, or `{ column, nocase, natural }` for text compared
/// another way.
fn sort_keys(given: Option<&Json>) -> Result<Vec<SortKey>, Fail> {
    given
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|key| match key {
            Json::String(name) => Ok(SortKey::new(name)),
            _ => Ok(SortKey {
                column: key
                    .get("column")
                    .and_then(Json::as_str)
                    .ok_or_else(|| Fail::Usage("a sort key has a 'column'".to_owned()))?
                    .to_owned(),
                nocase: matches!(key.get("nocase"), Some(Json::Bool(true))),
                natural: matches!(key.get("natural"), Some(Json::Bool(true))),
            }),
        })
        .collect()
}

/// A column: its name, type, and whether it is nullable, with a list's item and an object's fields.
fn column_of(given: &Json) -> Result<Column, Fail> {
    let text = |name: &str| given.get(name).and_then(Json::as_str).map(str::to_owned);
    let type_name = text("type").ok_or_else(|| Fail::Usage("a column has a 'type'".to_owned()))?;
    Ok(Column {
        name: text("name").unwrap_or_else(|| "item".to_owned()),
        column_type: type_named(&type_name)?,
        nullable: !matches!(given.get("nullable"), Some(Json::Bool(false))),
        description: text("description"),
        attributes: given.get("attributes").cloned(),
        item: match given.get("item") {
            Some(item) => Some(Box::new(column_of(item)?)),
            None => None,
        },
        fields: given
            .get("fields")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(column_of)
            .collect::<Result<_, _>>()?,
    })
}

fn type_named(name: &str) -> Result<Type, Fail> {
    Ok(match name {
        "bool" => Type::Bool,
        "int" => Type::Int,
        "float" => Type::Float,
        "decimal" => Type::Decimal,
        "string" => Type::String,
        "datetime" => Type::DateTime,
        "binary" => Type::Binary,
        "json" => Type::Json,
        "list" => Type::List,
        "object" => Type::Object,
        other => {
            return Err(Fail::Usage(format!(
                "'{other}' is not a type: bool, int, float, decimal, string, datetime, binary, json, list or object"
            )))
        }
    })
}

/// A value as a spec writes it (README, "Values"): int/decimal/datetime/binary as text, float as a number or a
/// special-value name, and lists and objects nested.
pub fn native(column: &Column, value: &Json) -> Result<Value, Fail> {
    if matches!(value, Json::Null) {
        return Ok(Value::Null);
    }
    let text = || {
        value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Fail::Usage(format!("{}: a {} value is text, not {value}", column.name, type_text(column.column_type))))
    };
    Ok(match column.column_type {
        Type::Bool => Value::Bool(matches!(value, Json::Bool(true))),
        Type::Int => Value::Int(
            text()?
                .parse()
                .map_err(|_| Fail::Usage(format!("{}: '{}' is not an int", column.name, text().unwrap_or_default())))?,
        ),
        Type::Float => match value {
            Json::String(s) => Value::Float(match s.as_str() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                other => return Err(Fail::Usage(format!("{}: '{other}' is not a float", column.name))),
            }),
            _ => Value::Float(value.as_f64().ok_or_else(|| Fail::Usage(format!("{}: {value} is not a float", column.name)))?),
        },
        Type::Decimal => Value::Decimal(text()?),
        Type::String => Value::String(text()?),
        Type::DateTime => {
            let t = text()?;
            Value::DateTime(datetime_from_text(&t).ok_or_else(|| Fail::Usage(format!("{}: '{t}' is not a datetime", column.name)))?)
        }
        Type::Binary => Value::Binary(unbase64(&text()?)?),
        Type::Json => Value::Json(value.clone()),
        Type::List => {
            let item = column
                .item
                .as_deref()
                .ok_or_else(|| Fail::Usage(format!("{}: a list column has an 'item'", column.name)))?;
            let items = value
                .as_array()
                .ok_or_else(|| Fail::Usage(format!("{}: a list value is an array", column.name)))?;
            Value::List(items.iter().map(|v| native(item, v)).collect::<Result<_, _>>()?)
        }
        Type::Object => Value::Object(
            column
                .fields
                .iter()
                .map(|field| native(field, value.get(&field.name).unwrap_or(&Json::Null)))
                .collect::<Result<_, _>>()?,
        ),
    })
}

/// Rows of a spec (an `insert` list), as values of the given columns. A column a row leaves out is null.
pub fn rows_from_spec(rows: &Json, columns: &[Column]) -> Result<Vec<Vec<Value>>, Fail> {
    rows.as_array()
        .ok_or_else(|| Fail::Usage("'rows' is a list of row objects".to_owned()))?
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|c| native(c, row.get(&c.name).unwrap_or(&Json::Null)))
                .collect::<Result<_, _>>()
        })
        .collect()
}

fn type_text(t: Type) -> &'static str {
    match t {
        Type::Bool => "bool",
        Type::Int => "int",
        Type::Float => "float",
        Type::Decimal => "decimal",
        Type::String => "string",
        Type::DateTime => "datetime",
        Type::Binary => "binary",
        Type::Json => "json",
        Type::List => "list",
        Type::Object => "object",
    }
}

/// A stored file (spec 6.8): its path and what it is, and its bytes as text, base64, or a unit repeated to a size.
fn store_file_of(given: &Json) -> Result<(StoreFile, Vec<u8>), Fail> {
    let file = StoreFile {
        path: given
            .get("path")
            .and_then(Json::as_str)
            .ok_or_else(|| Fail::Usage("a stored file has a 'path'".to_owned()))?
            .to_owned(),
        media_type: given.get("type").and_then(Json::as_str).map(str::to_owned),
        groups: given
            .get("groups")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect(),
        actions: members(given.get("actions"))
            .into_iter()
            .filter_map(|(name, value)| value.as_bool().map(|a| (name, a)))
            .collect(),
        lock: given.get("lock").and_then(Json::as_str).map(str::to_owned),
        ..StoreFile::default()
    };
    let content = given
        .get("content")
        .ok_or_else(|| Fail::Usage(format!("stored file '{}' has 'content'", file.path)))?;
    Ok((file, stored_bytes(content)?))
}

/// A stored file's bytes: its `text` as UTF-8, its `base64`, or a `repeat` unit (base64) to a `size`.
fn stored_bytes(content: &Json) -> Result<Vec<u8>, Fail> {
    if let Some(text) = content.get("text").and_then(Json::as_str) {
        return Ok(text.as_bytes().to_vec());
    }
    if let Some(b64) = content.get("base64").and_then(Json::as_str) {
        return unbase64(b64);
    }
    let unit = unbase64(
        content
            .get("repeat")
            .and_then(Json::as_str)
            .ok_or_else(|| Fail::Usage("a stored file's content is 'text', 'base64' or 'repeat' + 'size'".to_owned()))?,
    )?;
    let size = content
        .get("size")
        .and_then(Json::as_f64)
        .ok_or_else(|| Fail::Usage("a repeated stored file has a 'size'".to_owned()))?;
    if !(size.is_finite() && size >= 0.0 && size.fract() == 0.0) {
        return Err(Fail::Usage("a repeated stored file's 'size' is a whole number of bytes".to_owned()));
    }
    let size = size as usize;
    if unit.is_empty() {
        return Err(Fail::Usage("a repeated stored file's unit is not empty".to_owned()));
    }
    // Try to reserve first, so an unreasonable size is a clean usage error instead of an allocation abort that would
    // bypass the exit-code contract.
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| Fail::Usage(format!("a repeated stored file of {size} bytes is too large to hold in memory")))?;
    bytes.extend((0..size).map(|i| unit[i % unit.len()]));
    Ok(bytes)
}

/// The members of a JSON object, or none.
fn members(given: Option<&Json>) -> Vec<(String, Json)> {
    match given {
        Some(Json::Object(members)) => members.clone(),
        _ => Vec::new(),
    }
}

/// Standard Base64 (RFC 4648) to bytes; padding is optional, white space is not allowed.
fn unbase64(text: &str) -> Result<Vec<u8>, Fail> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0u32);
    for c in text.bytes().filter(|c| *c != b'=') {
        let v = ALPHABET
            .iter()
            .position(|a| *a == c)
            .ok_or_else(|| Fail::Usage("not valid base64".to_owned()))? as u32;
        bits = (bits << 6) | v;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Ok(out)
}

// --- Shared files and changes (spec 7.6, 7.9, 11.2): grants, masks, locks, document settings, and the Append,
// Update and Changes a management command or a `sequences` step builds, mirroring the core's own conformance writer.

/// A secret in a shared-file spec — a grant's key, a lock's password, a revoked key — is never the value itself:
/// it names an environment variable (`{"env":"NAME"}`) or a file (`{"file":"PATH"}`) that holds it (design §5), so
/// the real key stays out of the spec, as the bindings keep it out of their options. A single trailing newline is
/// dropped from a file; an environment variable is taken as-is.
fn secret_ref(given: &Json, what: &str) -> Result<String, Fail> {
    if let Some(name) = given.get("env").and_then(Json::as_str) {
        return std::env::var(name).map_err(|_| Fail::Usage(format!("{what}: the environment variable {name} is not set")));
    }
    if let Some(path) = given.get("file").and_then(Json::as_str) {
        let text = fs::read_to_string(path).map_err(|e| Fail::Usage(format!("{what}: cannot read {path}: {e}")))?;
        return Ok(without_newline(text));
    }
    Err(Fail::Usage(format!(
        "{what} in a spec names an environment variable or a file, not the value: {{\"env\":\"NAME\"}} or {{\"file\":\"PATH\"}}"
    )))
}

fn without_newline(mut text: String) -> String {
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    text
}

/// The items of a JSON array, or none.
fn list(given: Option<&Json>) -> Vec<Json> {
    given.and_then(Json::as_array).map(<[Json]>::to_vec).unwrap_or_default()
}

/// The strings of a JSON array (a list of names), or none.
fn names(given: &Json) -> Vec<String> {
    given.as_array().into_iter().flatten().filter_map(Json::as_str).map(str::to_owned).collect()
}

fn strings(given: Option<&Json>) -> Vec<String> {
    given.map(names).unwrap_or_default()
}

fn flag(given: Option<&Json>) -> Option<bool> {
    match given {
        Some(Json::Bool(flag)) => Some(*flag),
        _ => None,
    }
}

/// The access of a shared file (spec 7.6): the partition column, the grants, the named column groups, and the masks
/// its columns carry. `None` when the spec names no `access` and no column is masked: a file one key opens whole.
fn access_of(spec: &Json) -> Result<Option<Access>, Fail> {
    let masks = masks_of(spec.get("columns"))?;
    let access = spec.get("access");
    if access.is_none() && masks.is_empty() {
        return Ok(None);
    }
    let empty = Json::Object(Vec::new());
    let access = access.unwrap_or(&empty);
    Ok(Some(Access {
        partition_by: access.get("partitionBy").and_then(Json::as_str).map(str::to_owned),
        grants: list(access.get("grants")).iter().map(grant_of).collect::<Result<_, _>>()?,
        column_groups: members(access.get("columnGroups"))
            .into_iter()
            .map(|(name, columns)| ColumnGroup {
                name,
                columns: names(&columns),
            })
            .collect(),
        masks,
    }))
}

/// The masks a table's columns carry (spec 7.6.8): each column with a `mask` member gives one.
fn masks_of(columns: Option<&Json>) -> Result<Vec<Mask>, Fail> {
    columns
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|column| Some(mask_of(column.get("name")?.as_str()?, column.get("mask")?)))
        .collect()
}

/// A column's mask (spec 7.6.8): the lock that opens it, what a masked value shows, and the rows that are masked.
fn mask_of(column: &str, given: &Json) -> Result<Mask, Fail> {
    let lock = given
        .get("lock")
        .and_then(Json::as_str)
        .ok_or_else(|| Fail::Usage(format!("the mask on '{column}' has a 'lock'")))?;
    let number = |name: &str| given.get("show").and_then(|show| show.get(name)).and_then(Json::as_f64).map(|n| n as u32);
    let show = match given.get("show") {
        None | Some(Json::String(_)) => MaskShow::None,
        Some(show) => match (show.get("column").and_then(Json::as_str), show.get("keepFormat"), number("first")) {
            (Some(name), ..) => MaskShow::Column(name.to_owned()),
            (_, Some(_), _) => MaskShow::KeepFormat {
                last: number("last").unwrap_or(4),
            },
            (_, _, Some(first)) => MaskShow::FirstLast {
                first,
                last: number("last").unwrap_or(0),
            },
            _ => MaskShow::Last(number("last").unwrap_or(0)),
        },
    };
    Ok(Mask {
        show,
        rows: given.get("rows").cloned(),
        ..Mask::new(column, lock)
    })
}

/// What one access key opens (spec 7.6.4): its key (a secret), the partitions and column groups it reads, the file
/// groups it sees, a label, when it expires, an online unlock token, and the limit on what it may send back.
fn grant_of(given: &Json) -> Result<Grant, Fail> {
    let key = secret_ref(given.get("key").ok_or_else(|| Fail::Usage("a grant has a 'key'".to_owned()))?, "a grant's key")?;
    let granted = |name: &str| given.get(name).filter(|list| list.as_array().is_some()).map(names);
    Ok(Grant {
        key,
        rows: granted("rows").map_or(Granted::All, Granted::Named),
        columns: granted("columns").map_or(Granted::All, Granted::Named),
        files: granted("files").map(Granted::Named),
        label: given.get("label").and_then(Json::as_str).map(str::to_owned),
        expires: match given.get("expires").and_then(Json::as_str) {
            Some(text) => Some(datetime_from_text(text).ok_or_else(|| Fail::Usage(format!("a grant's 'expires' is a datetime: '{text}'")))?),
            None => None,
        },
        unlock_token: match given.get("unlockToken") {
            Some(token) => Some(secret_ref(token, "a grant's unlock token")?),
            None => None,
        },
        edit: given.get("edit").map(|limit| EditLimit {
            columns: limit.get("columns").map(names),
            add: flag(limit.get("add")),
            delete: flag(limit.get("delete")),
        }),
    })
}

/// The locks of a shared file (spec 6.8.1), each by id, with a password or an online unlock token.
fn locks_of(given: Option<&Json>) -> Result<Vec<FileLock>, Fail> {
    list(given).iter().map(lock_of).collect()
}

fn lock_of(given: &Json) -> Result<FileLock, Fail> {
    let id = given
        .get("id")
        .and_then(Json::as_str)
        .ok_or_else(|| Fail::Usage("a lock has an 'id'".to_owned()))?;
    Ok(FileLock {
        password: match given.get("password") {
            Some(password) => Some(secret_ref(password, "a lock's password")?),
            None => None,
        },
        iterations: given
            .get("iterations")
            .and_then(Json::as_f64)
            .map_or(FileLock::new("").iterations, |n| n as u32),
        online: matches!(given.get("online"), Some(Json::Bool(true))),
        unlock_token: match given.get("unlockToken") {
            Some(token) => Some(secret_ref(token, "a lock's unlock token")?),
            None => None,
        },
        key_service: given.get("keyService").and_then(Json::as_str).map(str::to_owned),
        ..FileLock::new(id)
    })
}

/// The document's settings (spec 7.9): what keys may send back as change files.
fn package_of(edit: &Json) -> Package {
    let edit = edit.get("key").map(|key| EditSettings {
        table: edit.get("table").and_then(Json::as_str).map(str::to_owned),
        key: names(key),
        columns: edit.get("columns").map(names).unwrap_or_default(),
        add: flag(edit.get("add")),
        delete: flag(edit.get("delete")),
    });
    Package { edit, ..Package::default() }
}

/// Stored files a step adds or replaces (spec 6.8).
fn add_files_of(given: Option<&Json>) -> Result<Vec<AddFile>, Fail> {
    list(given)
        .iter()
        .map(|given| {
            let (file, bytes) = store_file_of(given)?;
            Ok(AddFile {
                file,
                content: FileContent::Bytes(bytes),
            })
        })
        .collect()
}

/// The keys a spec revokes (spec 7.6): each a secret, like a grant's key.
fn revoke_of(given: Option<&Json>) -> Result<Vec<String>, Fail> {
    list(given).iter().map(|key| secret_ref(key, "a revoked key")).collect()
}

/// An append's changes from a spec: rows to insert or upsert, files to add or remove, grants to widen, a filter to
/// delete by, and metadata. The key, password and table are set by the command.
pub fn append_of(spec: &Json, columns: &[Column]) -> Result<Append, Fail> {
    let rows = |name: &str| match spec.get(name) {
        Some(rows) => rows_from_spec(rows, columns),
        None => Ok(Vec::new()),
    };
    Ok(Append {
        insert: match spec.get("insert").or_else(|| spec.get("rows")) {
            Some(rows) => rows_from_spec(rows, columns)?,
            None => Vec::new(),
        },
        upsert: rows("upsert")?,
        key_columns: strings(spec.get("keyColumns")),
        delete: spec.get("delete").cloned(),
        grants: list(spec.get("grants")).iter().map(grant_of).collect::<Result<_, _>>()?,
        add_files: add_files_of(spec.get("addFiles"))?,
        remove_files: strings(spec.get("removeFiles")),
        metadata: spec.get("metadata").cloned(),
        ..Append::default()
    })
}

/// An update's changes from a spec (spec 11.1): the single table's inserts, deletes, masks and unmasks, with grants,
/// revokes, locks, stored files and document settings. The key and password are set by the command.
pub fn update_of(spec: &Json, columns: &[Column]) -> Result<Update, Fail> {
    let rows = |name: &str| match spec.get(name) {
        Some(rows) => rows_from_spec(rows, columns),
        None => Ok(Vec::new()),
    };
    let masks = members(spec.get("masks"));
    let table = TableChanges {
        insert: rows("insert")?,
        upsert: rows("upsert")?,
        key_columns: strings(spec.get("keyColumns")),
        delete: spec.get("delete").cloned(),
        masks: masks
            .iter()
            .filter(|(_, mask)| !matches!(mask, Json::Null))
            .map(|(column, mask)| mask_of(column, mask))
            .collect::<Result<_, _>>()?,
        unmask: masks
            .iter()
            .filter(|(_, mask)| matches!(mask, Json::Null))
            .map(|(column, _)| column.clone())
            .collect(),
        ..TableChanges::default()
    };
    Ok(Update {
        tables: vec![(spec.get("table").and_then(Json::as_str).unwrap_or_default().to_owned(), table)],
        grants: list(spec.get("grants")).iter().map(grant_of).collect::<Result<_, _>>()?,
        revoke: revoke_of(spec.get("revoke"))?,
        locks: locks_of(spec.get("locks"))?,
        remove_locks: strings(spec.get("removeLocks")),
        add_files: add_files_of(spec.get("addFiles"))?,
        remove_files: strings(spec.get("removeFiles")),
        package: spec.get("edit").map(package_of),
        metadata: spec.get("metadata").cloned(),
        ..Update::default()
    })
}

/// The change file a reader's key proposes (spec 7.9): the rows it updates, adds and deletes, each as the members it
/// sets (the key columns and the columns it changes), converted to the table's columns.
pub fn changes_of(spec: &Json, columns: &[Column]) -> Result<Changes, Fail> {
    let rows = |name: &str| -> Result<Vec<Vec<(String, Value)>>, Fail> {
        list(spec.get(name))
            .iter()
            .map(|row| {
                let Json::Object(fields) = row else {
                    return Err(Fail::Usage(format!("a changed row in '{name}' is an object")));
                };
                fields
                    .iter()
                    .map(|(name, given)| {
                        let column = columns
                            .iter()
                            .find(|c| &c.name == name)
                            .ok_or_else(|| Fail::Usage(format!("'{name}' is not a column")))?;
                        Ok((name.clone(), native(column, given)?))
                    })
                    .collect::<Result<_, _>>()
            })
            .collect()
    };
    Ok(Changes {
        update: rows("update")?,
        add: rows("add")?,
        delete: rows("delete")?,
    })
}

/// Exports a table's rows to the writer in a data format, for `convert` out of a JAZMIN file. Returns how many rows.
pub fn export_rows(rows: &[Json], format: Format, out: &mut impl Write) -> Result<(), Fail> {
    match format {
        Format::Json => {
            writeln!(out, "{}", Json::Array(rows.to_vec()))?;
        }
        Format::JsonLines => {
            for row in rows {
                writeln!(out, "{row}")?;
            }
        }
        _ => return Err(Fail::Usage("rows are written as json or jsonl here".to_owned())),
    }
    Ok(())
}
