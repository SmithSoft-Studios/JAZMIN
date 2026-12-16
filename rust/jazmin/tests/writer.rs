//! What the writer writes, read back by the reader: the rows, the statistics a filter trusts, and what is refused.

use std::path::PathBuf;

use jazmin::{Codec, Column, Error, Json, Query, Reader, Type, Value, WriteOptions, Writer};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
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

fn write(columns: &[Column], rows: &[Vec<Value>], options: &WriteOptions) -> Vec<u8> {
    let mut writer = Writer::new(Vec::new(), columns.to_vec(), options).unwrap();
    for row in rows {
        writer.write_row(row.clone()).unwrap();
    }
    assert_eq!(writer.row_count(), rows.len() as u64);
    writer.finish().unwrap()
}

fn query(filter: &str) -> Query {
    Query {
        filter: Some(Json::parse(filter).unwrap_or_else(|| panic!("{filter}"))),
        ..Query::default()
    }
}

/// Values as text, so that floats that are not numbers and negative zero compare.
fn shown(rows: &[Vec<Value>]) -> Vec<String> {
    rows.iter().map(|row| format!("{row:?}")).collect()
}

#[test]
fn the_rows_of_a_fixture_written_again_are_the_same_rows() {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap().table(None).unwrap();
    let expected = source.rows(&Query::default()).unwrap();
    for (codec, chunk_rows) in [
        (Codec::Deflate, 64),
        (Codec::None, 64),
        (Codec::Deflate, 4096),
        (Codec::Deflate, 1),
        (Codec::Deflate, 7),
    ] {
        let options = WriteOptions {
            codec,
            chunk_rows,
            ..WriteOptions::default()
        };
        let bytes = write(source.columns(), &expected.rows, &options);
        let reader = Reader::open(bytes.clone()).unwrap();
        let table = reader.table(None).unwrap();
        assert_eq!(table.columns(), source.columns());
        assert_eq!(table.row_count(), 500);
        assert_eq!(table.rows(&Query::default()).unwrap().rows, expected.rows, "{codec:?} {chunk_rows}");
        // Every byte is accounted for, and every section is whole.
        let verified = reader.verify().unwrap();
        assert_eq!(verified.checked_by.name(), "checksum");
        // Filters give what they give on the file the rows came from: the statistics are right.
        for filter in [
            r#"{"id":7}"#,
            r#"{"id":{"gte":120,"lt":131}}"#,
            r#"{"id":{"lt":0}}"#,
            r#"{"score":{"gt":40}}"#,
            r#"{"score":{"lte":-38.75}}"#,
            r#"{"country":"ZA"}"#,
            r#"{"country":{"in":["NA","BW"]},"active":true}"#,
            r#"{"name":{"gte":"Person 3","lt":"Person 4"}}"#,
            r#"{"name":null}"#,
            r#"{"balance":"5.05"}"#,
            r#"{"balance":{"gt":"400"}}"#,
            r#"{"joined":{"gte":"2015-01-10T00:00:00.000Z","lt":"2015-01-11T00:00:00.000Z"}}"#,
            r#"{"active":false}"#,
            r#"{"active":null}"#,
            r#"{"not":{"id":{"lt":490}}}"#,
            r#"{"or":[{"id":3},{"score":{"gt":61}}]}"#,
        ] {
            let found = source.rows(&query(filter)).unwrap().rows;
            assert_eq!(table.rows(&query(filter)).unwrap().rows, found, "{codec:?} {chunk_rows} {filter}");
            assert_eq!(
                table.count(query(filter).filter.as_ref()).unwrap(),
                found.len() as u64,
                "{codec:?} {chunk_rows} {filter}"
            );
        }
        for row in [0, 63, 64, 499] {
            assert_eq!(table.get(row).unwrap(), expected.rows[row as usize]);
        }
        if chunk_rows == 64 {
            let stored = write(
                source.columns(),
                &expected.rows,
                &WriteOptions {
                    codec: Codec::None,
                    chunk_rows,
                    ..WriteOptions::default()
                },
            );
            assert!(
                codec == Codec::None || bytes.len() < stored.len(),
                "{} bytes compressed, {} stored",
                bytes.len(),
                stored.len()
            );
        }
    }
}

#[test]
fn values_at_the_edges_are_read_back_as_they_were_written() {
    let columns = [
        column("n", Type::Int, true),
        column("f", Type::Float, true),
        column("s", Type::String, true),
        column("d", Type::Decimal, true),
        column("t", Type::DateTime, true),
        column("b", Type::Bool, true),
        column("x", Type::Binary, true),
        column("j", Type::Json, true),
    ];
    let long = format!("{}{}", "é".repeat(63), "😀 and more"); // a pair of code units at the 64th place
    let digits = "9".repeat(250);
    let json = |text: &str| Value::Json(Json::parse(text).unwrap());
    let row = |n: i64, f: f64, s: &str, d: &str, t: i64, b: bool, x: &[u8], j: &str| {
        vec![
            Value::Int(n),
            Value::Float(f),
            Value::String(s.into()),
            Value::Decimal(d.into()),
            Value::DateTime(t),
            Value::Bool(b),
            Value::Binary(x.to_vec()),
            json(j),
        ]
    };
    let mut rows = vec![
        row(i64::MIN, f64::NAN, "", "0", -8_640_000_000_000_000, false, b"", "null"),
        row(
            i64::MAX,
            -0.0,
            &long,
            &format!("-{digits}.{}", "1".repeat(6)),
            8_640_000_000_000_000,
            true,
            &[0, 255, 7],
            r#"{"a":[1,2.50,{"b":null}],"a":"again"}"#,
        ),
        row(0, f64::INFINITY, "\u{ffff}", "12.50", 0, true, &[1; 300], "1e400"),
        row(-1, f64::NEG_INFINITY, "\u{10000}", "-0.00", 1, false, b"x", r#""text""#),
        row(1, 0.1, "a", &format!("{digits}.5"), -1, true, b"y", "[]"),
        row(2, 1e300, "b", "0.000000000000000000001", 1_420_070_400_000, false, b"z", "true"),
        row(3, 5e-324, "a", "12.5", 1_420_070_400_001, false, b"z", "0"),
        row(1 << 53, 123456.789, "b", "18446744073709551616", 2, true, b"", "{}"),
        vec![Value::Null; 8],
    ];
    // Runs that each encoding is chosen for: numbers that climb, floats with few digits, text that repeats.
    for i in 0..200i64 {
        rows.push(row(
            1000 + i,
            i as f64 / 8.0,
            ["ZA", "NA", "BW"][i as usize % 3],
            &format!("{}.{:02}", i, i % 100),
            1_420_070_400_000 + i * 3_600_000,
            i % 3 == 0,
            &[i as u8],
            "7",
        ));
        if i % 50 == 0 {
            rows.push(vec![Value::Null; 8]);
        }
    }
    for chunk_rows in [3, 50, 4096] {
        let options = WriteOptions {
            chunk_rows,
            ..WriteOptions::default()
        };
        let bytes = write(&columns, &rows, &options);
        let reader = Reader::open(bytes).unwrap();
        let table = reader.table(None).unwrap();
        // A decimal is read back in its canonical text: negative zero is zero.
        let mut expected = rows.clone();
        expected[3][3] = Value::Decimal("0.00".into());
        assert_eq!(shown(&table.rows(&Query::default()).unwrap().rows), shown(&expected), "{chunk_rows}");
        reader.verify().unwrap();
        // The statistics hide no row from a filter, at the ends of each type's range.
        let count = |filter: &str| table.count(query(filter).filter.as_ref()).unwrap_or_else(|error| panic!("{filter}: {error}"));
        assert_eq!(count(&format!(r#"{{"n":{}}}"#, i64::MIN)), 1);
        assert_eq!(count(&format!(r#"{{"n":{{"gte":{}}}}}"#, i64::MAX)), 1);
        assert_eq!(count(r#"{"n":{"gte":1000,"lt":1010}}"#), 10);
        assert_eq!(count(r#"{"f":0}"#), 2, "negative zero is zero");
        assert_eq!(count(r#"{"f":{"gt":1e299}}"#), 2);
        assert_eq!(count(r#"{"f":{"lt":-1e299}}"#), 1);
        assert_eq!(count(r#"{"f":0.125}"#), 1);
        assert_eq!(count(&format!(r#"{{"s":"{long}"}}"#)), 1);
        assert_eq!(count(&format!(r#"{{"s":{{"gte":"{long}"}}}}"#)), 3, "by code unit, a pair comes before U+FFFF");
        assert_eq!(count(r#"{"s":""}"#), 1);
        // U+FFFF is the greatest text here and U+10000 is not: bounds in another order would hide it.
        assert_eq!(count("{\"s\":\"\u{ffff}\"}"), 1);
        assert_eq!(count("{\"s\":\"\u{10000}\"}"), 1);
        assert_eq!(count(r#"{"s":"NA"}"#), 67);
        assert_eq!(count(r#"{"d":"12.5"}"#), 2, "12.5 is 12.50");
        assert_eq!(count(r#"{"d":"0"}"#), 3, "0, -0.00 and 0.00");
        assert_eq!(count(&format!(r#"{{"d":{{"gte":"{digits}"}}}}"#)), 1);
        assert_eq!(count(&format!(r#"{{"d":{{"lt":"-{digits}"}}}}"#)), 1);
        assert_eq!(count(r#"{"d":"18446744073709551616"}"#), 1);
        assert_eq!(count(r#"{"t":{"lt":"1970-01-01T00:00:00.000Z"}}"#), 2);
        assert_eq!(count(r#"{"b":true}"#), 4 + 67);
        assert_eq!(count(r#"{"n":null}"#), 1 + 4);
        assert_eq!(count(r#"{"not":{"n":null}}"#), rows.len() as u64 - 5);
    }
}

#[test]
fn a_table_with_no_rows_is_a_file() {
    let columns = [column("id", Type::Int, false), column("name", Type::String, true)];
    let reader = Reader::open(write(&columns, &[], &WriteOptions::default())).unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!((table.columns(), table.row_count()), (&columns[..], 0));
    assert!(table.rows(&query(r#"{"id":1}"#)).unwrap().rows.is_empty());
    reader.verify().unwrap();
}

#[test]
fn what_cannot_be_written_is_refused_and_names_its_column() {
    let columns = vec![
        column("id", Type::Int, false),
        column("when", Type::DateTime, true),
        column("amount", Type::Decimal, true),
    ];
    let refused = |columns: Vec<Column>, options: &WriteOptions| match Writer::new(Vec::new(), columns, options) {
        Err(error) => (error.kind(), error.to_string()),
        Ok(_) => panic!("accepted"),
    };
    let defaults = WriteOptions::default();
    assert_eq!(refused(Vec::new(), &defaults), ("validation", "At least one column is required".into()));
    assert_eq!(refused(vec![column("", Type::Int, true)], &defaults).0, "validation");
    assert_eq!(
        refused(vec![column("a", Type::Int, true), column("a", Type::Bool, true)], &defaults),
        ("validation", "Duplicate column 'a'".into())
    );
    assert_eq!(refused(vec![column("tags", Type::List, true)], &defaults).0, "unsupported");
    assert_eq!(
        refused(
            columns.clone(),
            &WriteOptions {
                chunk_rows: 0,
                ..defaults.clone()
            }
        )
        .0,
        "validation"
    );
    assert_eq!(refused(columns.clone(), &WriteOptions { level: 11, ..defaults.clone() }).0, "validation");
    assert_eq!(
        refused(
            columns.clone(),
            &WriteOptions {
                metadata: Json::parse("[]"),
                ..defaults.clone()
            }
        )
        .0,
        "validation"
    );

    let mut writer = Writer::new(Vec::new(), columns.clone(), &defaults).unwrap();
    let mut refuse = |row: Vec<Value>| match writer.write_row(row) {
        Err(Error::Validation(message)) => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refuse(vec![Value::Null, Value::Null, Value::Null]),
        "Column 'id': null in a column that cannot be null"
    );
    assert_eq!(refuse(vec![Value::Float(1.0), Value::Null, Value::Null]), "Column 'id': the value is not a int");
    assert_eq!(
        refuse(vec![Value::Int(1), Value::DateTime(8_640_000_000_000_001), Value::Null]),
        "Column 'when': the datetime is out of range"
    );
    assert_eq!(
        refuse(vec![Value::Int(1), Value::Null, Value::Decimal("1e5".into())]),
        "Column 'amount': '1e5' is not a decimal"
    );
    assert_eq!(refuse(vec![Value::Int(1)]), "A row has 1 values and the table 3 columns");
    // A row that was refused is not in the file.
    writer.write_row(vec![Value::Int(1), Value::Null, Value::Decimal("1.5".into())]).unwrap();
    let table = Reader::open(writer.finish().unwrap()).unwrap().table(None).unwrap();
    assert_eq!(
        table.rows(&Query::default()).unwrap().rows,
        [vec![Value::Int(1), Value::Null, Value::Decimal("1.5".into())]]
    );
}

/// A place to write to that takes so many bytes and no more.
struct Full(usize);

impl std::io::Write for Full {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.0 {
            return Err(std::io::Error::other("the disk is full"));
        }
        self.0 -= bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failure_to_write_is_an_error_and_ends_the_file() {
    let columns = vec![column("id", Type::Int, false)];
    assert_eq!(
        Writer::new(Full(10), columns.clone(), &WriteOptions::default()).err().map(|e| e.kind()),
        Some("io")
    );
    let options = WriteOptions {
        chunk_rows: 2,
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(Full(70), columns, &options).unwrap();
    writer.write_row(vec![Value::Int(1)]).unwrap();
    assert_eq!(writer.write_row(vec![Value::Int(2)]).unwrap_err().kind(), "io");
    assert_eq!(writer.write_row(vec![Value::Int(3)]).unwrap_err().kind(), "validation");
    assert_eq!(writer.finish().err().map(|e| e.kind()), Some("validation"));
}

#[test]
fn metadata_and_what_describes_a_column_are_kept() {
    let mut amount = column("amount", Type::Decimal, false);
    amount.description = Some("What was paid".into());
    amount.attributes = Json::parse(r#"{"unit":"ZAR","digits":2}"#);
    let options = WriteOptions {
        metadata: Json::parse(r#"{"title":"Payments","n":1}"#),
        created: Some(1_420_070_400_000),
        ..WriteOptions::default()
    };
    let reader = Reader::open(write(&[amount.clone()], &[vec![Value::Decimal("10.00".into())]], &options)).unwrap();
    assert_eq!(reader.table(None).unwrap().columns(), [amount]);
    assert_eq!(Some(reader.metadata()), options.metadata.as_ref());
    assert_eq!(reader.created(), 1_420_070_400_000);
}

/// `spec/fixtures/rust-plain.jzm`: the rows of the shared dataset, written by this writer. The JavaScript and .NET
/// libraries read it in their own tests, as they read each other's files. `JAZMIN_WRITE_FIXTURES=1` writes it again
/// (its bytes change each time: a file's id is random).
#[test]
fn the_fixture_that_the_other_libraries_read() {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let expected = table.rows(&Query::default()).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(source.metadata().clone()),
            ..WriteOptions::default()
        };
        std::fs::write(fixture("rust-plain.jzm"), write(table.columns(), &expected.rows, &options)).unwrap();
    }
    let reader = Reader::open_path(fixture("rust-plain.jzm")).unwrap();
    let written = reader.table(None).unwrap();
    assert_eq!(written.columns(), table.columns());
    assert_eq!(written.rows(&Query::default()).unwrap().rows, expected.rows);
    assert_eq!(reader.metadata(), source.metadata());
    reader.verify().unwrap();
}
