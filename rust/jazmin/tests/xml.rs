//! XML (spec 10.3) against the shared vectors, `spec/conformance/xml.json`, which hold the JavaScript library's
//! answers: the columns and rows that XML text gives, what is refused (with the exact message where the rule is the
//! spec's, otherwise just that it is refused), and the CSV text that files give.

use std::path::PathBuf;

use jazmin::{write_csv, xml_columns, Column, Error, Json, Query, Reader, Type, WriteOptions, Writer, XmlRows};

fn spec(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec").join(path)
}

fn vectors() -> Json {
    Json::parse(&std::fs::read_to_string(spec("conformance/xml.json")).unwrap()).unwrap()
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
        Type::List,
        Type::Object,
    ]
    .into_iter()
    .find(|column_type| column_type.name() == name)
    .unwrap_or_else(|| panic!("{name}"))
}

/// A column from its definition in a vector: a list keeps its item and an object its fields, so the writer takes it.
fn column(c: &Json) -> Column {
    Column {
        name: text(c, "name").unwrap_or("item").into(),
        column_type: type_named(text(c, "type").unwrap()),
        nullable: c.get("nullable").and_then(Json::as_bool).unwrap_or(true),
        description: None,
        attributes: None,
        item: c.get("item").map(|item| Box::new(column(item))),
        fields: c
            .get("fields")
            .and_then(Json::as_array)
            .map(|fields| fields.iter().map(column).collect())
            .unwrap_or_default(),
    }
}

/// The bytes of an entry: its text (`xml`), or the bytes of a file, which stand in the entry as hex (`hex`).
fn bytes_of(entry: &Json) -> Vec<u8> {
    match text(entry, "hex") {
        Some(hex) => (0..hex.len()).step_by(2).map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap()).collect(),
        None => text(entry, "xml").unwrap().as_bytes().to_vec(),
    }
}

/// XML text made into a file in memory, as a caller does it: the columns worked out or given, then the rows.
fn file_of(xml: &[u8], infer_types: bool, given: Option<Vec<Column>>) -> Result<Vec<u8>, Error> {
    let by_name = given.is_some();
    let columns = match given {
        Some(columns) => columns,
        None => xml_columns(xml, infer_types)?,
    };
    let mut rows = XmlRows::new(xml, columns.clone(), by_name)?;
    let mut writer = Writer::new(Vec::new(), columns, &WriteOptions::default())?;
    while let Some(row) = rows.next_row()? {
        writer.write_row(row)?;
    }
    writer.finish()
}

fn written(reader: &Reader) -> Result<(String, u64), Error> {
    let mut out = Vec::new();
    let rows = write_csv(
        &reader.table(None).unwrap(),
        &Query::default(),
        ",",
        "\r\n",
        Some(&jazmin::RevealMasked::All),
        &mut out,
    );
    Ok((String::from_utf8(out).unwrap(), rows?))
}

#[test]
fn xml_text_gives_the_columns_and_rows_the_other_libraries_read() {
    let vectors = vectors();
    let reads = vectors.get("reads").and_then(Json::as_array).unwrap();
    // The bytes of files: a file is UTF-8 text, and one with bytes that are not is refused, wherever they stand.
    let bytes = vectors.get("bytes").and_then(Json::as_array).unwrap();
    assert!(
        reads.len() >= 487 && bytes.len() >= 98,
        "the vectors were read: {} reads, {} bytes",
        reads.len(),
        bytes.len()
    );
    let not_utf8 = bytes.iter().filter(|entry| text(entry, "error") == Some("XML is not UTF-8 text")).count();
    assert!(not_utf8 >= 83, "the files that are not UTF-8: {not_utf8}");
    let mut differ = Vec::new();
    let (mut read, mut refused, mut by_message) = (0, 0, 0);
    for entry in reads.iter().chain(bytes.iter()) {
        let name = text(entry, "name").unwrap();
        let xml = bytes_of(entry);
        let infer = entry.get("inferTypes").and_then(Json::as_bool).unwrap_or(true);
        let given = entry
            .get("columns")
            .filter(|_| name.starts_with("columns given"))
            .map(|columns| columns.as_array().unwrap().iter().map(column).collect::<Vec<_>>());
        let file = file_of(&xml, infer, given);
        if entry.get("refused").and_then(Json::as_bool) == Some(true) {
            // The text is not well-formed XML (or has a DOCTYPE, or a name a namespace-aware parser refuses first):
            // every library refuses it, each in the words of its own parser, so only that it is refused is asserted.
            match file {
                Err(Error::Validation(_)) => refused += 1,
                other => differ.push(format!("{name}: {other:?}, expected a refusal")),
            }
            continue;
        }
        match (file, text(entry, "error")) {
            (Err(Error::Validation(message)), Some(expected)) => {
                by_message += 1;
                if message != expected {
                    differ.push(format!("{name}: refused with '{message}', expected '{expected}'"));
                }
            }
            (Err(error), _) => differ.push(format!("{name}: {error}")),
            (Ok(_), Some(expected)) => differ.push(format!("{name}: read, expected '{expected}'")),
            (Ok(file), None) => {
                read += 1;
                let reader = Reader::open(file).unwrap();
                let table = reader.table(None).unwrap();
                let columns: Vec<String> = table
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
                let (again, rows) = written(&reader).unwrap();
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
    assert!(
        read >= 81 && refused >= 194 && by_message >= 212,
        "{read} read, {refused} refused, {by_message} by message"
    );
}

/// What is wrong with the text or with how it is read is refused with the record and the column, as both libraries say it.
#[test]
fn xml_that_does_not_fit_its_columns_is_refused_by_row_and_column() {
    let refused = |xml: &str, column_type: Type| {
        let mut of = column(&Json::parse(&format!("{{\"name\":\"v\",\"type\":\"{}\"}}", column_type.name())).unwrap());
        if column_type == Type::List {
            of.item = Some(Box::new(Column {
                name: "item".into(),
                column_type: Type::Int,
                nullable: true,
                description: None,
                attributes: None,
                item: None,
                fields: Vec::new(),
            }));
        }
        match file_of(xml.as_bytes(), true, Some(vec![of])) {
            Err(Error::Validation(message)) => message,
            other => panic!("{xml:?}: {other:?}"),
        }
    };
    for (xml, column_type, message) in [
        (
            "<jazmin><row><v>1</v></row><row><v>x</v></row></jazmin>",
            Type::Int,
            "XML row 2, column 'v': not a whole number that an int holds",
        ),
        (
            "<jazmin><row><v>1.5</v></row></jazmin>",
            Type::Int,
            "XML row 1, column 'v': not a whole number that an int holds",
        ),
        ("<jazmin><row><v></v></row></jazmin>", Type::Float, "XML row 1, column 'v': not a number"),
        ("<jazmin><row><v>yes</v></row></jazmin>", Type::Bool, "XML row 1, column 'v': not true or false"),
        (
            "<jazmin><row><v>[1]</v></row></jazmin>",
            Type::List,
            "XML column 'v': a list or an object column is not read from XML",
        ),
    ] {
        assert_eq!(refused(xml, column_type), message, "{xml:?}");
    }
    // A value that reads only as itself when the columns are worked out: an int in both rows stays an int.
    let file = file_of(b"<jazmin><row><v>1</v></row><row><v>2</v></row></jazmin>", true, None).unwrap();
    assert_eq!(written(&Reader::open(file).unwrap()).unwrap().0, "v\r\n1\r\n2\r\n");
}
