//! JSON read into a table (spec 10.1) against the shared vectors, `spec/conformance/json.json` (`reads`), which hold
//! the JavaScript library's answers: the columns and rows that JSON gives, and what is refused. The same vectors the
//! JavaScript and .NET libraries run, so the three read a file alike.

use std::path::PathBuf;

use jazmin::{json_columns, write_csv, Column, Error, Json, JsonRows, Query, Reader, Type, WriteOptions, Writer};

fn spec(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec").join(path)
}

fn vectors() -> Json {
    Json::parse(&std::fs::read_to_string(spec("conformance/json.json")).unwrap()).unwrap()
}

fn text<'a>(entry: &'a Json, name: &str) -> Option<&'a str> {
    entry.get(name).and_then(Json::as_str)
}

fn type_named(name: &str) -> Type {
    [
        Type::Int,
        Type::String,
        Type::Float,
        Type::Bool,
        Type::Decimal,
        Type::DateTime,
        Type::Binary,
        Type::Json,
    ]
    .into_iter()
    .find(|column_type| column_type.name() == name)
    .unwrap_or_else(|| panic!("{name}"))
}

fn column(name: &str, column_type: Type, nullable: bool) -> Column {
    Column {
        name: name.into(),
        column_type,
        nullable,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    }
}

/// The columns of a vector's entry, when they are given (its name says so). The result's columns stand in `columns`
/// either way; the given ones are told apart by the name, as in the CSV vectors.
fn given_columns(entry: &Json, name: &str) -> Option<Vec<Column>> {
    if !name.starts_with("columns given") {
        return None;
    }
    Some(
        entry
            .get("columns")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .map(|c| {
                column(
                    text(c, "name").unwrap(),
                    type_named(text(c, "type").unwrap()),
                    c.get("nullable").and_then(Json::as_bool).unwrap(),
                )
            })
            .collect(),
    )
}

/// JSON text made into a file in memory, as a caller does it: the columns worked out or given, then the rows.
fn file_of(json: &str, detect_dates: bool, given: Option<Vec<Column>>) -> Result<Vec<u8>, Error> {
    let columns = match given {
        Some(columns) => columns,
        None => json_columns(json.as_bytes(), detect_dates)?,
    };
    let mut rows = JsonRows::new(json.as_bytes(), columns.clone())?;
    let mut writer = Writer::new(Vec::new(), columns, &WriteOptions::default())?;
    while let Some(row) = rows.next_row()? {
        writer.write_row(row)?;
    }
    writer.finish()
}

fn written(reader: &Reader) -> (String, u64) {
    let mut out = Vec::new();
    let rows = write_csv(
        &reader.table(None).unwrap(),
        &Query::default(),
        ",",
        "\r\n",
        Some(&jazmin::RevealMasked::All),
        &mut out,
    )
    .unwrap();
    (String::from_utf8(out).unwrap(), rows)
}

#[test]
fn json_text_gives_the_columns_and_rows_the_other_libraries_read() {
    let vectors = vectors();
    let reads = vectors.get("reads").and_then(Json::as_array).unwrap();
    assert!(reads.len() >= 17, "the vectors were read");
    let mut differ = Vec::new();
    for entry in reads {
        let name = text(entry, "name").unwrap();
        let json = text(entry, "json").unwrap();
        let file = file_of(json, false, given_columns(entry, name));
        match (file, text(entry, "error")) {
            (Err(Error::Validation(message)), Some(expected)) => {
                if message != expected {
                    differ.push(format!("{name}: refused with '{message}', expected '{expected}'"));
                }
            }
            (Err(error), _) => differ.push(format!("{name}: {error}")),
            (Ok(_), Some(expected)) => differ.push(format!("{name}: read, expected '{expected}'")),
            (Ok(file), None) => {
                let reader = Reader::open(file).unwrap();
                let columns: Vec<String> = reader
                    .table(None)
                    .unwrap()
                    .columns()
                    .iter()
                    .map(|c| format!("{} {} {}", c.name, c.column_type.name(), c.nullable))
                    .collect();
                let expected: Vec<String> = entry
                    .get("columns")
                    .and_then(Json::as_array)
                    .unwrap()
                    .iter()
                    .map(|c| {
                        format!(
                            "{} {} {}",
                            text(c, "name").unwrap(),
                            text(c, "type").unwrap(),
                            c.get("nullable").and_then(Json::as_bool).unwrap()
                        )
                    })
                    .collect();
                let (again, rows) = written(&reader);
                let wanted_rows = entry.get("rows").and_then(Json::as_f64).unwrap() as u64;
                if columns != expected || rows != wanted_rows || again != text(entry, "written").unwrap() {
                    differ.push(format!(
                        "{name}: {columns:?} {rows} {again:?}, expected {expected:?} {wanted_rows} {:?}",
                        text(entry, "written").unwrap()
                    ));
                }
            }
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}
