//! CSV (spec 10.2) against the shared vectors, `spec/conformance/csv.json`, which hold the JavaScript library's
//! answers: the columns and rows that CSV text gives, what is refused, and the CSV text that files give.

use std::path::PathBuf;

use jazmin::{csv_columns, write_csv, Column, CsvReader, CsvRecord, CsvRows, Error, Json, Query, Reader, Type, WriteOptions, Writer};

fn spec(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec").join(path)
}

fn vectors() -> Json {
    Json::parse(&std::fs::read_to_string(spec("conformance/csv.json")).unwrap()).unwrap()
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

/// CSV text made into a file in memory, as a caller does it: the columns worked out or given, then the rows.
fn file_of(csv: &[u8], delimiter: char, infer_types: bool, given: Option<Vec<Column>>) -> Result<Vec<u8>, Error> {
    let by_name = given.is_some();
    let columns = match given {
        Some(columns) => columns,
        None => csv_columns(csv, delimiter, infer_types)?,
    };
    let mut rows = CsvRows::new(csv, delimiter, columns.clone(), by_name)?;
    let mut writer = Writer::new(Vec::new(), columns, &WriteOptions::default())?;
    while let Some(row) = rows.next_row()? {
        writer.write_row(row)?;
    }
    writer.finish()
}

fn written(reader: &Reader, table: Option<&str>, query: &Query, delimiter: &str, newline: &str) -> (String, u64) {
    let mut out = Vec::new();
    let rows = write_csv(
        &reader.table(table).unwrap(),
        query,
        delimiter,
        newline,
        Some(&jazmin::RevealMasked::All),
        &mut out,
    )
    .unwrap();
    (String::from_utf8(out).unwrap(), rows)
}

#[test]
fn csv_text_gives_the_columns_and_rows_the_other_libraries_read() {
    let vectors = vectors();
    let reads = vectors.get("reads").and_then(Json::as_array).unwrap();
    assert!(reads.len() >= 31, "the vectors were read");
    let mut differ = Vec::new();
    for entry in reads {
        let name = text(entry, "name").unwrap();
        let csv = text(entry, "csv").unwrap();
        let delimiter = text(entry, "delimiter").map_or(',', |d| d.chars().next().unwrap());
        let infer = entry.get("inferTypes").and_then(Json::as_bool).unwrap_or(true);
        let given = entry.get("columns").filter(|_| entry.get("written").is_none() || entry.get("rows").is_some());
        // An entry's own `columns` are those it gives when it has no answer; with an answer they are the answer's,
        // and the ones given are told apart by the entry's name.
        let given = given.filter(|_| name.starts_with("columns given")).map(|columns| {
            let columns = columns.as_array().unwrap().iter();
            columns
                .map(|c| column(text(c, "name").unwrap(), type_named(text(c, "type").unwrap()), true))
                .collect::<Vec<_>>()
        });
        let file = file_of(csv.as_bytes(), delimiter, infer, given);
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
                let (again, rows) = written(&reader, None, &Query::default(), ",", "\r\n");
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

#[test]
fn files_give_the_csv_text_the_other_libraries_write() {
    let vectors = vectors();
    let writes = vectors.get("writes").and_then(Json::as_array).unwrap();
    assert!(writes.len() >= 7, "the vectors were read");
    for entry in writes {
        let reader = Reader::open_path(spec("fixtures").join(text(entry, "fixture").unwrap())).unwrap();
        let whole = |name: &str| entry.get(name).and_then(Json::as_f64).map(|n| n as u64);
        let query = Query {
            select: entry
                .get("select")
                .and_then(Json::as_array)
                .map(|names| names.iter().map(|n| n.as_str().unwrap().to_owned()).collect()),
            filter: entry.get("filter").cloned(),
            offset: whole("offset").unwrap_or(0),
            limit: whole("limit"),
            reverse: entry.get("reverse").and_then(Json::as_bool).unwrap_or(false),
        };
        let (csv, _) = written(
            &reader,
            text(entry, "table"),
            &query,
            text(entry, "delimiter").unwrap_or(","),
            text(entry, "newline").unwrap_or("\r\n"),
        );
        assert_eq!(csv, text(entry, "csv").unwrap(), "{entry}");
    }
}

/// Every record of CSV text, read through a reader that gives `step` bytes at a time.
fn records(csv: &[u8], delimiter: char, step: usize) -> Result<Vec<Vec<Option<String>>>, Error> {
    struct Slow<'a>(&'a [u8], usize);
    impl std::io::Read for Slow<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let take = self.1.min(self.0.len()).min(out.len());
            out[..take].copy_from_slice(&self.0[..take]);
            self.0 = &self.0[take..];
            Ok(take)
        }
    }
    let mut reader = CsvReader::new(Slow(csv, step), delimiter)?;
    let mut record = CsvRecord::default();
    let mut all = Vec::new();
    while reader.next(&mut record)? {
        all.push(
            (0..record.len())
                .map(|at| record.field(at).map(|f| f.map(str::to_owned)))
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    Ok(all)
}

/// However the input is cut into blocks (a quote and its pair, a CR and its LF, a delimiter of several bytes, a byte
/// order mark, a character of several bytes), the records are the same.
#[test]
fn records_are_the_same_however_the_input_arrives() {
    let vectors = vectors();
    let mut texts: Vec<(String, char)> = vectors
        .get("reads")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|entry| {
            (
                text(entry, "csv").unwrap().to_owned(),
                text(entry, "delimiter").map_or(',', |d| d.chars().next().unwrap()),
            )
        })
        .collect();
    texts.push(("a§§b§\"x\"\"§\"\"\"§\r\n\"\"\r\r\n§\n\"é\r\n§👋\"\"\"§z".to_owned(), '§'));
    // A field longer than a block, in quotes and not.
    let long = "y".repeat(200_000);
    texts.push((format!("a,b\n\"{long}\"\"\",{long}\n"), ','));
    for (csv, delimiter) in &texts {
        let whole = records(csv.as_bytes(), *delimiter, usize::MAX).map_err(|e| e.to_string());
        for step in [1, 2, 3, 5, 7] {
            if csv.len() > 10_000 && step < 7 {
                continue;
            }
            assert_eq!(
                records(csv.as_bytes(), *delimiter, step).map_err(|e| e.to_string()),
                whole,
                "{step} bytes at a time: {csv:?}"
            );
        }
    }
    let long_one = records(texts.last().unwrap().0.as_bytes(), ',', usize::MAX).unwrap();
    assert_eq!(long_one[1][0].as_ref().unwrap().len(), 200_001);
    assert_eq!(long_one[1][1].as_ref().unwrap().len(), 200_000);
    let odd = records(texts[texts.len() - 2].0.as_bytes(), '§', usize::MAX).unwrap();
    let field = |text: &str| Some(text.to_owned());
    assert_eq!(
        odd,
        [
            vec![field("a"), None, field("b"), field("x\"§\""), None],
            vec![field("")],
            vec![None],
            vec![None, None],
            vec![field("é\r\n§👋\""), field("z")],
        ]
    );
}

/// What is wrong with the text or with how it is read is refused, with the record and the column.
#[test]
fn csv_that_does_not_fit_its_columns_is_refused_by_line_and_column() {
    let refused = |csv: &str, column_type: Type| {
        let mut of = column("v", column_type, true);
        if column_type == Type::List {
            of.item = Some(Box::new(column("item", Type::Int, true)));
        }
        match file_of(csv.as_bytes(), ',', true, Some(vec![of])) {
            Err(Error::Validation(message)) => message,
            other => panic!("{csv:?}: {other:?}"),
        }
    };
    for (csv, column_type, message) in [
        ("v\n1\nx\n", Type::Int, "CSV line 3, column 'v': not a whole number that an int holds"),
        (
            "v\n9223372036854775808\n",
            Type::Int,
            "CSV line 2, column 'v': not a whole number that an int holds",
        ),
        ("v\n1.5\n", Type::Int, "CSV line 2, column 'v': not a whole number that an int holds"),
        ("v\n\"\"\n", Type::Float, "CSV line 2, column 'v': not a number"),
        ("v\ninf\n", Type::Float, "CSV line 2, column 'v': not a number"),
        ("v\n0x10\n", Type::Float, "CSV line 2, column 'v': not a number"),
        ("v\nyes\n", Type::Bool, "CSV line 2, column 'v': not true or false"),
        (
            "v\n14 March 2026\n",
            Type::DateTime,
            "CSV line 2, column 'v': not a date and time, such as 2026-03-14T22:00:00.000Z",
        ),
        (
            "v\n2026-03-14T22:00:00\n",
            Type::DateTime,
            "CSV line 2, column 'v': not a date and time, such as 2026-03-14T22:00:00.000Z",
        ),
        ("v\n!!\n", Type::Binary, "CSV line 2, column 'v': not bytes as Base64 text"),
        ("v\n{\n", Type::Json, "CSV line 2, column 'v': not JSON text"),
        ("v\n[1]\n", Type::List, "CSV column 'v': a list or an object column is not read from CSV"),
    ] {
        assert_eq!(refused(csv, column_type), message, "{csv:?}");
    }
    assert_eq!(refused("v\n1,5\n", Type::Decimal), "CSV line 2 has more fields than the header");
    // A decimal that is none is the writer's to refuse.
    assert!(matches!(
        file_of(b"v\n1.5.5\n", ',', true, Some(vec![column("v", Type::Decimal, true)])),
        Err(Error::Validation(_))
    ));
    // A float that is no number is read back as it is written.
    let file = file_of(b"v\nNaN\nInfinity\n-Infinity\n-0\n", ',', true, Some(vec![column("v", Type::Float, false)])).unwrap();
    assert_eq!(
        written(&Reader::open(file).unwrap(), None, &Query::default(), ",", "\n").0,
        "v\nNaN\nInfinity\n-Infinity\n0\n"
    );
    for (csv, message) in [(&b"a\n\xff\n"[..], "CSV is not UTF-8 text"), (b"\xff\n1\n", "CSV is not UTF-8 text")] {
        assert_eq!(file_of(csv, ',', true, None).unwrap_err().to_string(), message);
    }
    for delimiter in ['"', '\r', '\n'] {
        assert_eq!(
            csv_columns(&b"a\n"[..], delimiter, true).unwrap_err().to_string(),
            "The CSV delimiter can't be a quote or a line end"
        );
    }
    let reader = Reader::open_path(spec("fixtures/js-plain.jzm")).unwrap();
    let empty = write_csv(&reader.table(None).unwrap(), &Query::default(), "", "\n", None, &mut Vec::new());
    assert_eq!(empty.unwrap_err().to_string(), "The CSV delimiter is empty");
}

/// A field is in quotes when it is empty, or has a quote, a line end, the delimiter or white space at an end, and
/// then reads back as it was.
#[test]
fn text_that_needs_quotes_gets_them_and_reads_back() {
    let texts = [
        "",
        " ",
        "a b",
        " a",
        "a ",
        "\ta",
        "a\u{a0}",
        "\u{feff}a",
        "a\u{3000}",
        "a,b",
        "a;b",
        "a\"b",
        "\"",
        "a\rb",
        "a\nb",
        "é",
        "null",
    ];
    let mut writer = Writer::new(Vec::new(), vec![column("t, \"x\"", Type::String, true)], &WriteOptions::default()).unwrap();
    for text in texts {
        writer.write_row(vec![jazmin::Value::String(text.into())]).unwrap();
    }
    writer.write_row(vec![jazmin::Value::Null]).unwrap();
    let reader = Reader::open(writer.finish().unwrap()).unwrap();
    let (csv, rows) = written(&reader, None, &Query::default(), ",", "\r\n");
    assert_eq!(rows, 18);
    assert_eq!(
        csv,
        "\"t, \"\"x\"\"\"\r\n\"\"\r\n\" \"\r\na b\r\n\" a\"\r\n\"a \"\r\n\"\ta\"\r\n\"a\u{a0}\"\r\n\"\u{feff}a\"\r\n\"a\u{3000}\"\r\n\"a,b\"\r\na;b\r\n\"a\"\"b\"\r\n\"\"\"\"\r\n\"a\rb\"\r\n\"a\nb\"\r\né\r\nnull\r\n\r\n"
    );
    let back = records(csv.as_bytes(), ',', 4).unwrap();
    let expected: Vec<Vec<Option<String>>> = std::iter::once("t, \"x\"")
        .chain(texts)
        .map(|text| vec![Some(text.to_owned())])
        .chain([vec![None]])
        .collect();
    assert_eq!(back, expected);
    // With another delimiter, that one is what needs quotes.
    assert!(written(&reader, None, &Query::default(), ";", "\n").0.contains("\na,b\n\"a;b\"\n"));
}
