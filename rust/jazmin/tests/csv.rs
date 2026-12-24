//! CSV (spec 10.2) against the shared vectors, `spec/conformance/csv.json`, which hold the JavaScript library's
//! answers: the columns and rows that CSV text gives, what is refused, and the CSV text that files give.

use std::path::PathBuf;

use jazmin::{csv_columns, write_csv, Column, CsvReader, CsvRecord, CsvRows, Error, Json, Query, Reader, Type, Value, WriteOptions, Writer};

fn spec(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec").join(path)
}

fn vectors() -> Json {
    Json::parse(&std::fs::read_to_string(spec("conformance/csv.json")).unwrap()).unwrap()
}

fn text<'a>(entry: &'a Json, name: &str) -> Option<&'a str> {
    entry.get(name).and_then(Json::as_str)
}

/// The bytes of an entry: its text (`csv`), or the bytes of a file, which stand in the entry as hex (`hex`).
fn bytes_of(entry: &Json) -> Vec<u8> {
    match text(entry, "hex") {
        Some(hex) => (0..hex.len()).step_by(2).map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap()).collect(),
        None => text(entry, "csv").unwrap().as_bytes().to_vec(),
    }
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

fn written(reader: &Reader, table: Option<&str>, query: &Query, delimiter: &str, newline: &str) -> Result<(String, u64), Error> {
    let mut out = Vec::new();
    let rows = write_csv(
        &reader.table(table).unwrap(),
        query,
        delimiter,
        newline,
        Some(&jazmin::RevealMasked::All),
        &mut out,
    );
    // Nothing is written of what is refused.
    assert!(rows.is_ok() || out.is_empty(), "{} bytes written of a table that was refused", out.len());
    Ok((String::from_utf8(out).unwrap(), rows?))
}

/// The delimiter an entry is read with: a comma when it gives none. `None`: one that the core cannot be given, its
/// delimiter being a `char` (no character, or more than one), so the type refuses what the entry says is refused.
fn delimiter_of(entry: &Json) -> Option<char> {
    let Some(given) = text(entry, "delimiter") else { return Some(',') };
    let mut characters = given.chars();
    match (characters.next(), characters.next()) {
        (Some(delimiter), None) => Some(delimiter),
        _ => {
            assert!(text(entry, "error").is_some(), "a delimiter that is not one character is refused: {entry}");
            None
        }
    }
}

/// The rows an entry of `writes` asks for. `None`: a negative offset or limit (spec 9.6), which the core cannot be
/// given, its counts being unsigned, so the type refuses what the entry says is refused.
fn query_of(entry: &Json) -> Option<Query> {
    let whole = |name: &str| entry.get(name).and_then(Json::as_f64);
    if whole("offset").is_some_and(|n| n < 0.0) || whole("limit").is_some_and(|n| n < 0.0) {
        assert!(text(entry, "error").is_some(), "a negative count is refused: {entry}");
        return None;
    }
    Some(Query {
        select: entry
            .get("select")
            .and_then(Json::as_array)
            .map(|names| names.iter().map(|n| n.as_str().unwrap().to_owned()).collect()),
        filter: entry.get("filter").cloned(),
        offset: whole("offset").map_or(0, |n| n as u64),
        limit: whole("limit").map(|n| n as u64),
        reverse: entry.get("reverse").and_then(Json::as_bool).unwrap_or(false),
    })
}

#[test]
fn csv_text_gives_the_columns_and_rows_the_other_libraries_read() {
    let vectors = vectors();
    let reads = vectors.get("reads").and_then(Json::as_array).unwrap();
    // The bytes of files: a file is UTF-8 text, and one with bytes that are not is refused, wherever they stand.
    let bytes = vectors.get("bytes").and_then(Json::as_array).unwrap();
    assert!(reads.len() >= 161 && bytes.len() >= 109, "the vectors were read");
    let not_utf8 = bytes.iter().filter(|entry| text(entry, "error") == Some("CSV is not UTF-8 text")).count();
    assert!(not_utf8 >= 94, "the files that are not UTF-8");
    let mut differ = Vec::new();
    let mut by_the_type = 0;
    for entry in reads.iter().chain(bytes.iter()) {
        let name = text(entry, "name").unwrap();
        let csv = bytes_of(entry);
        let Some(delimiter) = delimiter_of(entry) else {
            by_the_type += 1;
            continue;
        };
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
        let file = file_of(&csv, delimiter, infer, given);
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
                let (again, rows) = written(&reader, None, &Query::default(), ",", "\r\n").unwrap();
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
    assert!(by_the_type >= 3, "{by_the_type} delimiters that are not one character");
}

#[test]
fn files_give_the_csv_text_the_other_libraries_write() {
    let vectors = vectors();
    let writes = vectors.get("writes").and_then(Json::as_array).unwrap();
    assert!(writes.len() >= 29, "the vectors were read");
    let (mut refused, mut by_the_type) = (0, 0);
    for entry in writes {
        let reader = Reader::open_path(spec("fixtures").join(text(entry, "fixture").unwrap())).unwrap();
        let Some(query) = query_of(entry) else {
            by_the_type += 1;
            continue;
        };
        let csv = written(
            &reader,
            text(entry, "table"),
            &query,
            text(entry, "delimiter").unwrap_or(","),
            text(entry, "newline").unwrap_or("\r\n"),
        );
        // A delimiter or a line end that has no meaning is refused, with the words the other libraries use.
        match (csv, text(entry, "error")) {
            (Ok((csv, _)), None) => assert_eq!(csv, text(entry, "csv").unwrap(), "{entry}"),
            (Err(Error::Validation(message)), Some(expected)) => {
                assert_eq!(message, expected, "{entry}");
                refused += 1;
            }
            (csv, _) => panic!("{entry}: {csv:?}"),
        }
    }
    assert!(refused >= 11 && by_the_type >= 4, "{refused} refused, {by_the_type} by the type");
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
        .filter_map(|entry| Some((text(entry, "csv").unwrap().to_owned(), delimiter_of(entry)?)))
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

/// The rows of CSV text, or why it is refused: read whole, or given `cut` bytes at a time.
fn rows_of(csv: &[u8], delimiter: char, columns: &[Column], cut: Option<usize>) -> Result<Vec<Vec<Value>>, String> {
    let mut all = Vec::new();
    let read = (|| match cut {
        None => {
            let mut rows = CsvRows::new(csv, delimiter, columns.to_vec(), true)?;
            while let Some(row) = rows.next_row()? {
                all.push(row);
            }
            Ok(())
        }
        Some(cut) => {
            let mut rows = CsvRows::pieces(delimiter, columns.to_vec(), true)?;
            let mut keep = |row| {
                all.push(row);
                Ok(())
            };
            for piece in csv.chunks(cut) {
                rows.take(piece, &mut keep)?;
            }
            rows.end(&mut keep)
        }
    })();
    read.map(|()| all).map_err(|error: Error| error.to_string())
}

/// CSV text that is given a piece at a time, cut anywhere (in a quote's pair, a CRLF, a character, the byte order
/// mark, the header), gives the rows of the whole text, and is refused for the same reason when it is refused.
#[test]
fn csv_given_a_piece_at_a_time_gives_the_rows_of_the_whole_text() {
    let vectors = vectors();
    let mut texts: Vec<(String, char)> = vectors
        .get("reads")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .filter_map(|entry| Some((text(entry, "csv").unwrap().to_owned(), delimiter_of(entry)?)))
        .collect();
    texts.push(("a§b§c\r\n\"x\"\"§\"§§\"\"\r\r\n§\n\"é\r\n§👋\"\"\"§z§1".to_owned(), '§'));
    let long = "y".repeat(200_000);
    texts.push((format!("a,b\n\"{long}\"\"\",{long}\n1,2"), ','));
    texts.push(("a,b\n1,\"open".to_owned(), ','));
    texts.push(("\u{feff}".to_owned(), ','));
    let (mut read, mut refused) = (0, 0);
    for (csv, delimiter) in &texts {
        // The columns the text makes, each as text; a text that has none is refused when its rows are asked for.
        let columns = csv_columns(csv.as_bytes(), *delimiter, false).unwrap_or_else(|_| vec![column("a", Type::String, true)]);
        let whole = rows_of(csv.as_bytes(), *delimiter, &columns, None);
        match &whole {
            Ok(_) => read += 1,
            Err(_) => refused += 1,
        }
        for cut in [1, 2, 3, 5, 7, 4096, 70_000, usize::MAX] {
            if csv.len() > 10_000 && cut < 7 {
                continue;
            }
            assert_eq!(
                rows_of(csv.as_bytes(), *delimiter, &columns, Some(cut)),
                whole,
                "{cut} bytes at a time: {:?}",
                &csv[..csv.len().min(80)]
            );
        }
    }
    assert!(read >= 25 && refused >= 3, "{read} read, {refused} refused");
    // A value that is not of its column's type is refused with its line, as in the whole text; rows before it were given.
    let columns = [column("n", Type::Int, true)];
    let mut rows = CsvRows::pieces(',', columns.to_vec(), true).unwrap();
    let mut given = Vec::new();
    let mut keep = |row| {
        given.push(row);
        Ok(())
    };
    rows.take(b"n\n1\n2\nx", &mut keep).unwrap();
    assert_eq!(
        rows.take(b"y\n3\n4\n", &mut keep).unwrap_err().to_string(),
        "CSV line 4, column 'n': not a whole number that an int holds"
    );
    // After an error it takes no more, and is not ended as if it were whole: the rows after the wrong one are not given.
    const NO_MORE: &str = "This CSV text gave an error: it takes no more";
    assert_eq!(rows.take(b"5\n6\n", &mut keep).unwrap_err().to_string(), NO_MORE);
    assert_eq!(rows.end(&mut keep).unwrap_err().to_string(), NO_MORE);
    assert_eq!(given, [vec![Value::Int(1)], vec![Value::Int(2)]]);
    // A header that names a column the table has not is refused when the header has come whole, and not before.
    let mut rows = CsvRows::pieces(',', columns.to_vec(), true).unwrap();
    rows.take(b"n,oth", &mut |_| Ok(())).unwrap();
    assert_eq!(
        rows.take(b"er\n1,2\n", &mut |_| Ok(())).unwrap_err().to_string(),
        "CSV column 'other' is not one of the columns given"
    );
    // What the caller's own function refuses is what the call gives.
    let mut rows = CsvRows::pieces(',', columns.to_vec(), true).unwrap();
    let stopped = rows.take(b"n\n1\n2\n3\n", &mut |_| Err(Error::Validation("enough".into())));
    assert_eq!(stopped.unwrap_err().to_string(), "enough");
    assert_eq!(rows.take(b"4\n", &mut |_| Ok(())).unwrap_err().to_string(), NO_MORE);
    // Nothing given at all is no CSV: it has no header.
    let rows = CsvRows::pieces(',', columns.to_vec(), true).unwrap();
    assert_eq!(rows.end(&mut |_| Ok(())).unwrap_err().to_string(), "CSV has no header row");
}

/// The rows a query selects as CSV, a piece at a time: the pieces one after another are the text [`write_csv`] gives,
/// each ends with a record's end, and none is much larger than a block however many rows a chunk has.
#[test]
fn a_tables_csv_a_piece_at_a_time_is_the_text_written_whole() {
    let vectors = vectors();
    let writes = vectors.get("writes").and_then(Json::as_array).unwrap();
    let pieces = |reader: &Reader, table: Option<&str>, query: &Query, delimiter: &str, newline: &str| {
        let table = reader.table(table).unwrap();
        let mut cursor = table.csv_cursor(query, delimiter, newline, Some(&jazmin::RevealMasked::All)).unwrap();
        let mut all = Vec::new();
        while let Some(piece) = table.next_csv(&mut cursor).unwrap() {
            assert!(!piece.is_empty(), "a piece has bytes");
            all.push(String::from_utf8(piece).unwrap());
        }
        assert!(table.next_csv(&mut cursor).unwrap().is_none(), "nothing after the end");
        (all, cursor.rows())
    };
    for entry in writes {
        let reader = Reader::open_path(spec("fixtures").join(text(entry, "fixture").unwrap())).unwrap();
        let (delimiter, newline) = (text(entry, "delimiter").unwrap_or(","), text(entry, "newline").unwrap_or("\r\n"));
        let Some(query) = query_of(entry) else { continue };
        if let Some(expected) = text(entry, "error") {
            // Refused when the pieces are asked for, as the whole text is, and in the same words.
            let table = reader.table(text(entry, "table")).unwrap();
            let refused = table.csv_cursor(&query, delimiter, newline, Some(&jazmin::RevealMasked::All)).map(|_| ());
            assert_eq!(refused.unwrap_err().to_string(), expected, "{entry}");
            continue;
        }
        let (all, rows) = pieces(&reader, text(entry, "table"), &query, delimiter, newline);
        assert_eq!(all.concat(), text(entry, "csv").unwrap(), "{entry}");
        assert_eq!(rows, written(&reader, text(entry, "table"), &query, delimiter, newline).unwrap().1, "{entry}");
    }
    // A table of many rows in few chunks: many pieces, each whole records and near a block in size.
    let mut writer = Writer::new(
        Vec::new(),
        vec![column("id", Type::Int, false), column("text", Type::String, true)],
        &WriteOptions::default(),
    )
    .unwrap();
    for id in 0..60_000 {
        let text = if id % 5 == 0 {
            Value::Null
        } else {
            Value::String(format!("row {id}, \"quoted\"\r\nand on"))
        };
        writer.write_row(vec![Value::Int(id), text]).unwrap();
    }
    let reader = Reader::open(writer.finish().unwrap()).unwrap();
    let (all, rows) = pieces(&reader, None, &Query::default(), ",", "\r\n");
    let (whole, written_rows) = written(&reader, None, &Query::default(), ",", "\r\n").unwrap();
    assert_eq!((rows, written_rows), (60_000, 60_000));
    assert!(all.concat() == whole, "the pieces are the whole text");
    assert!(all.len() > 20, "{} pieces", all.len());
    for piece in &all {
        assert!(piece.ends_with("\r\n") && piece.len() < 70_000, "a piece of {} bytes", piece.len());
    }
    // Rows that end where a piece does: nothing follows them, and no piece of nothing is given for it.
    let table = reader.table(None).unwrap();
    let mut cursor = table.csv_cursor(&Query::default(), ",", "\r\n", None).unwrap();
    let first = String::from_utf8(table.next_csv(&mut cursor).unwrap().unwrap()).unwrap();
    let as_many = Query {
        limit: Some(cursor.rows()),
        ..Query::default()
    };
    assert_eq!(pieces(&reader, None, &as_many, ",", "\r\n"), (vec![first], cursor.rows()));
    // No rows: the header alone, in one piece.
    let none = Query {
        limit: Some(0),
        ..Query::default()
    };
    assert_eq!(pieces(&reader, None, &none, ";", "\n"), (vec!["id;text\n".to_owned()], 0));
    // What is wrong is said when the rows are asked for, as for the whole text.
    let table = reader.table(None).unwrap();
    let refused = |query: &Query, delimiter: &str| table.csv_cursor(query, delimiter, "\n", None).map(|_| ()).unwrap_err().to_string();
    assert_eq!(refused(&Query::default(), ""), "The CSV delimiter is one character");
    assert_eq!(refused(&Query::default(), ";;"), "The CSV delimiter is one character");
    assert_eq!(refused(&Query::default(), "e\u{301}"), "The CSV delimiter is one character");
    for meaning in ["\"", "\r", "\n"] {
        assert_eq!(refused(&Query::default(), meaning), "The CSV delimiter can't be a quote or a line end");
    }
    for end in ["", "x", "\n\r", "\r\n\r\n", "\u{2028}", " \n"] {
        let refused = table.csv_cursor(&Query::default(), ",", end, None).map(|_| ()).unwrap_err().to_string();
        assert_eq!(refused, "The line end of CSV is \"\\r\\n\", \"\\n\" or \"\\r\"", "{end:?}");
    }
    for (delimiter, end) in [("\u{1F600}", "\r"), ("\0", "\r\n"), (" ", "\n")] {
        assert!(table.csv_cursor(&Query::default(), delimiter, end, None).is_ok(), "{delimiter:?} {end:?}");
    }
    let unknown = Query {
        select: Some(vec!["nothing".into()]),
        ..Query::default()
    };
    assert_eq!(
        refused(&unknown, ","),
        write_csv(&table, &unknown, ",", "\n", None, &mut Vec::new()).unwrap_err().to_string()
    );
    // A cursor is its own table's.
    let other = Reader::open_path(spec("fixtures/js-plain.jzm")).unwrap().table(None).unwrap();
    let mut cursor = table.csv_cursor(&Query::default(), ",", "\n", None).unwrap();
    assert!(other.next_csv(&mut cursor).is_err(), "another table's cursor is refused");
    // And having given an error, it gives no rows after it: it is never taken for whole.
    assert!(table.next_csv(&mut cursor).is_err(), "a stream that failed stays failed");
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
        // What other readers of numbers, dates and Base64 take, and a field of CSV is not: a sign that is not written,
        // half a second with no seconds before it, and padding that is not the text's own.
        ("v\n+5\n", Type::Int, "CSV line 2, column 'v': not a whole number that an int holds"),
        ("v\n1.5.5\n", Type::Decimal, "CSV line 2, column 'v': not a decimal, such as -12.50"),
        (
            "v\n2026-03-14T22:00.5Z\n",
            Type::DateTime,
            "CSV line 2, column 'v': not a date and time, such as 2026-03-14T22:00:00.000Z",
        ),
        ("v\nAQ=\n", Type::Binary, "CSV line 2, column 'v': not bytes as Base64 text"),
        ("v\nAQID====\n", Type::Binary, "CSV line 2, column 'v': not bytes as Base64 text"),
        ("v\n[1]\n", Type::List, "CSV column 'v': a list or an object column is not read from CSV"),
    ] {
        assert_eq!(refused(csv, column_type), message, "{csv:?}");
    }
    assert_eq!(refused("v\n1,5\n", Type::Decimal), "CSV line 2 has more fields than the header");
    // The JSON text null is a null, as a field left empty is: a json column has no other null.
    let file = file_of(b"v\nnull\n1\n\n", ',', true, Some(vec![column("v", Type::Json, true)])).unwrap();
    assert_eq!(
        written(&Reader::open(file).unwrap(), None, &Query::default(), ",", "\n").unwrap().0,
        "v\n\n1\n\n"
    );
    assert!(matches!(
        file_of(b"v\nnull\n", ',', true, Some(vec![column("v", Type::Json, false)])),
        Err(Error::Validation(_))
    ));
    // A float that is no number is read back as it is written.
    let file = file_of(b"v\nNaN\nInfinity\n-Infinity\n-0\n", ',', true, Some(vec![column("v", Type::Float, false)])).unwrap();
    assert_eq!(
        written(&Reader::open(file).unwrap(), None, &Query::default(), ",", "\n").unwrap().0,
        "v\nNaN\nInfinity\n-Infinity\n0\n"
    );
    for (csv, message) in [(&b"a\n\xff\n"[..], "CSV is not UTF-8 text"), (b"\xff\n1\n", "CSV is not UTF-8 text")] {
        assert_eq!(file_of(csv, ',', true, None).unwrap_err().to_string(), message);
    }
    // The columns are worked out from every field of the text, and a field that is not UTF-8 is refused then: not
    // only one of the header, and not only when the rows are read.
    // The last two: a character cut in two by the delimiter, whose halves are text only when put together again.
    let cut = ["a,b\nx".as_bytes(), b"\xc3,\xa9y\n"].concat();
    let cut_in_quotes = ["a,b\n\"x".as_bytes(), b"\xe5\x90\",\"\x8d\"\n"].concat();
    // A character cut in two by the quote that closes a field: the quote is not in the field, and the bytes on its
    // two sides are one character only when it is left out.
    let cut_by_quote = ["a\n\"x".as_bytes(), b"\xc3\"\xa9\n"].concat();
    let cut_by_quote_of_three = ["a,b\n1,\"".as_bytes(), b"\xe2\x82\"\xac\n"].concat();
    let cut_by_quote_of_four = ["a\n\"".as_bytes(), b"\xf0\"\x9f\x91\x8b\n"].concat();
    let cut_by_quote_at_the_last = ["a\n\"".as_bytes(), b"\xf0\x9f\x91\"\x8b\n"].concat();
    let cut_by_quote_after_the_first_of_three = ["a\n\"x".as_bytes(), b"\xe2\"\x82\xac\n"].concat();
    for csv in [
        &cut_by_quote,
        &cut_by_quote_of_three,
        &cut_by_quote_of_four,
        &cut_by_quote_at_the_last,
        &cut_by_quote_after_the_first_of_three,
    ] {
        for given in [None, Some(vec![column("a", Type::String, true), column("b", Type::String, true)])] {
            let refused = file_of(csv, ',', true, given).map(|file| file.len());
            assert_eq!(refused.map_err(|error| error.to_string()), Err("CSV is not UTF-8 text".to_owned()), "{csv:?}");
        }
    }
    // The same characters whole, on either side of the quote, are read.
    let whole = "a\n\"x\u{e9}\"\u{20ac}\u{1f44b}\n\"\u{1f44b}\"\n".as_bytes();
    let file = file_of(whole, ',', true, None).unwrap();
    assert_eq!(
        written(&Reader::open(file).unwrap(), None, &Query::default(), ",", "\n").unwrap().0,
        "a\nx\u{e9}\u{20ac}\u{1f44b}\n\u{1f44b}\n"
    );
    // A record after one that is not text is looked at for itself: a reader that goes on is not told that every
    // later record is cut too.
    let mut records = CsvReader::new(&b"\"x\xc3\"\xa9,y\n\"x\xc3\xa9\",y\n"[..], ',').unwrap();
    let mut record = CsvRecord::default();
    assert!(records.next(&mut record).unwrap());
    assert_eq!(record.field(1).map_err(|error| error.to_string()), Err("CSV is not UTF-8 text".to_owned()));
    assert!(records.next(&mut record).unwrap());
    assert_eq!((record.field(0).unwrap(), record.field(1).unwrap()), (Some("x\u{e9}"), Some("y")));
    for csv in [
        &b"a\n\xff\n"[..],
        &cut_by_quote,
        &cut_by_quote_of_three,
        &cut_by_quote_of_four,
        b"a,b\nx,\xc3\x28\n",
        b"\xff\n1\n",
        b"a\n1\n\"\xff\"\n",
        b"a\nx\ny\n\xff\n",
        &cut,
        &cut_in_quotes,
    ] {
        for infer in [true, false] {
            let refused = csv_columns(csv, ',', infer).map(|columns| columns.len());
            assert_eq!(refused.map_err(|error| error.to_string()), Err("CSV is not UTF-8 text".to_owned()), "{csv:?}");
        }
    }
    assert_eq!(csv_columns("a,b\nZoë,名前\n".as_bytes(), ',', true).unwrap().len(), 2);
    // A header that names a column twice. With the columns given, both fields would go to the one column and one of
    // the two values would be lost without a word. The first thing wrong with a header, from the left, is the one said.
    let two = || vec![column("id", Type::Int, true), column("name", Type::String, true)];
    for (csv, message) in [
        ("id,name,id\n1,x,2\n", "CSV column 'id' is in the header more than once"),
        ("name,name\n", "CSV column 'name' is in the header more than once"),
        ("id,id,nme\n", "CSV column 'id' is in the header more than once"),
        ("id,nme,id\n", "CSV column 'nme' is not one of the columns given"),
    ] {
        assert_eq!(file_of(csv.as_bytes(), ',', true, Some(two())).unwrap_err().to_string(), message, "{csv:?}");
        assert_eq!(rows_of(csv.as_bytes(), ',', &two(), Some(1)).unwrap_err(), message, "{csv:?}, a byte at a time");
    }
    // With the columns worked out, the table would have two columns of one name, which no table has.
    assert_eq!(file_of(b"id,id\n1,2\n", ',', true, None).unwrap_err().to_string(), "Duplicate column 'id'");
    for delimiter in ['"', '\r', '\n'] {
        assert_eq!(
            csv_columns(&b"a\n"[..], delimiter, true).unwrap_err().to_string(),
            "The CSV delimiter can't be a quote or a line end"
        );
    }
    let reader = Reader::open_path(spec("fixtures/js-plain.jzm")).unwrap();
    let empty = write_csv(&reader.table(None).unwrap(), &Query::default(), "", "\n", None, &mut Vec::new());
    assert_eq!(empty.unwrap_err().to_string(), "The CSV delimiter is one character");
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
    let (csv, rows) = written(&reader, None, &Query::default(), ",", "\r\n").unwrap();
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
    assert!(written(&reader, None, &Query::default(), ";", "\n").unwrap().0.contains("\na,b\n\"a;b\"\n"));
}
