//! What the writer writes, read back by the reader: the rows, the statistics a filter trusts, and what is refused.

use std::path::PathBuf;

use jazmin::{
    Access, AccessState, CheckedBy, Codec, Column, ColumnGroup, EditSettings, Error, FileLock, Grant, Granted, GroupFileActions, GroupPage, Index, Json, Mask,
    MaskSettings, MaskShow, Online, OpenOptions, Package, Page, PdfMargin, PdfSettings, Query, Reader, Reveal, SaveShape, SavedShape, ShapeOptions, StoreFile,
    Type, Value, WriteOptions, WriteTable, Writer,
};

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
        row(i64::MIN, f64::NAN, "", "0", -62_135_596_800_000, false, b"", "false"),
        row(
            i64::MAX,
            -0.0,
            &long,
            &format!("-{digits}.{}", "1".repeat(6)),
            253_402_300_799_999,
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
    assert_eq!(
        refused(vec![column("tags", Type::List, true)], &defaults),
        ("validation", "Column 'tags': a list needs its item".into())
    );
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
    assert_eq!(
        refuse(vec![Value::Float(1.0), Value::Null, Value::Null]),
        "Column 'id': the value is not an int"
    );
    // One millisecond past 9999-12-31T23:59:59.999Z (year 10000), and one before 0001-01-01T00:00:00Z (year 0):
    // the format holds only years 1 to 9999 (spec 5.1).
    assert_eq!(
        refuse(vec![Value::Int(1), Value::DateTime(253_402_300_800_000), Value::Null]),
        "Column 'when': the datetime is out of range"
    );
    assert_eq!(
        refuse(vec![Value::Int(1), Value::DateTime(-62_135_596_800_001), Value::Null]),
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

/// The datetime boundaries (spec 5.1) are written and read back unchanged: 0001-01-01T00:00:00.000Z and
/// 9999-12-31T23:59:59.999Z, with 1969-12-31T23:59:59.999Z and the epoch between them.
#[test]
fn datetime_boundaries_round_trip() {
    let columns = [column("when", Type::DateTime, false)];
    let instants = [-62_135_596_800_000, -1, 0, 253_402_300_799_999];
    let rows: Vec<Vec<Value>> = instants.iter().map(|ms| vec![Value::DateTime(*ms)]).collect();
    let bytes = write(&columns, &rows, &WriteOptions::default());
    let table = Reader::open(bytes).unwrap().table(None).unwrap();
    assert_eq!(table.rows(&Query::default()).unwrap().rows, rows);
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

fn list(name: &str, item: Column, nullable: bool) -> Column {
    Column {
        item: Some(Box::new(item)),
        ..column(name, Type::List, nullable)
    }
}

fn object(name: &str, fields: Vec<Column>, nullable: bool) -> Column {
    Column {
        fields,
        ..column(name, Type::Object, nullable)
    }
}

fn text(v: &str) -> Value {
    Value::String(v.into())
}

/// The example of spec 5.4, byte for byte: a list of objects with a text and a list of text, in three rows.
#[test]
fn the_specifications_example_of_a_nested_column() {
    let staff = list(
        "staff",
        object(
            "item",
            vec![column("name", Type::String, true), list("tags", column("item", Type::String, true), true)],
            true,
        ),
        true,
    );
    let rows = vec![
        vec![Value::List(vec![
            Value::Object(vec![text("A"), Value::List(vec![text("x")])]),
            Value::Object(vec![Value::Null, Value::List(vec![])]),
        ])],
        vec![Value::Null],
        vec![Value::List(vec![])],
    ];
    let options = WriteOptions {
        codec: Codec::None,
        ..WriteOptions::default()
    };
    let file = write(std::slice::from_ref(&staff), &rows, &options);
    let part: [u8; 24] = [
        0x17, 0x15, 0x02, 0x03, 0x00, 0x04, 0x00, 0x10, 0x05, 0x04, 0x10, 0x02, 0x01, 0x41, 0x09, 0x05, 0x03, 0x00, 0x02, 0x00, 0x03, 0x00, 0x01, 0x78,
    ];
    assert!(file.windows(part.len()).any(|bytes| bytes == part), "the chunk part of spec 5.4");
    let reader = Reader::open(file).unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!(table.columns(), [staff]);
    // A reader that does not know lists and objects must refuse the file (spec 12); one of scalars says nothing.
    assert_eq!(reader.reader_features(), ["nested-columns"]);
    let plain = write(&[column("id", Type::Int, false)], &[vec![Value::Int(1)]], &options);
    assert!(Reader::open(plain).unwrap().reader_features().is_empty());
    assert_eq!(table.rows(&Query::default()).unwrap().rows, rows);
    assert_eq!(table.get(0).unwrap(), rows[0]);
    reader.verify().unwrap();
}

/// Lists and objects of every type, inside each other, over many chunks: what is written is what is read.
#[test]
fn lists_and_objects_are_read_back_as_written() {
    let columns = vec![
        column("id", Type::Int, false),
        list("numbers", column("item", Type::Int, false), false),
        list("grid", list("item", column("item", Type::Float, true), true), true),
        object(
            "head",
            vec![
                column("name", Type::String, false),
                column("since", Type::DateTime, true),
                column("pay", Type::Decimal, true),
                column("on", Type::Bool, true),
                column("raw", Type::Binary, true),
                column("more", Type::Json, true),
                object(
                    "at",
                    vec![column("city", Type::String, true), list("codes", column("item", Type::Int, true), true)],
                    true,
                ),
            ],
            true,
        ),
    ];
    let rows: Vec<Vec<Value>> = (0..300i64)
        .map(|i| {
            let numbers = Value::List((0..i % 5).map(|k| Value::Int(i * 10 + k)).collect());
            let grid = match i % 7 {
                0 => Value::Null,
                1 => Value::List(vec![]),
                _ => Value::List(
                    (0..i % 3 + 1)
                        .map(|r| {
                            if (i + r) % 4 == 0 {
                                Value::Null
                            } else {
                                Value::List((0..r + 1).map(|c| if c == 2 { Value::Null } else { Value::Float(c as f64 / 4.0) }).collect())
                            }
                        })
                        .collect(),
                ),
            };
            let head = if i % 11 == 0 {
                Value::Null
            } else {
                Value::Object(vec![
                    text(["Ann", "Bob", "Zoë 👋"][i as usize % 3]),
                    if i % 4 == 0 {
                        Value::Null
                    } else {
                        Value::DateTime(1_420_070_400_000 + i * 86_400_000)
                    },
                    if i % 5 == 0 {
                        Value::Null
                    } else {
                        Value::Decimal(format!("{}.{:02}", i * 3, i % 100))
                    },
                    if i % 6 == 0 { Value::Null } else { Value::Bool(i % 2 == 0) },
                    if i % 9 == 0 {
                        Value::Null
                    } else {
                        Value::Binary(vec![i as u8; (i % 4) as usize])
                    },
                    if i % 8 == 0 {
                        Value::Null
                    } else {
                        Value::Json(Json::parse(&format!(r#"{{"n":{i},"l":[1,null]}}"#)).unwrap())
                    },
                    if i % 3 == 0 {
                        Value::Null
                    } else {
                        Value::Object(vec![
                            if i % 2 == 0 { Value::Null } else { text(["Durban", "Paarl"][i as usize % 2]) },
                            if i % 10 == 1 {
                                Value::Null
                            } else {
                                Value::List((0..i % 4).map(|k| if k == 1 { Value::Null } else { Value::Int(k - 2) }).collect())
                            },
                        ])
                    },
                ])
            };
            vec![Value::Int(i), numbers, grid, head]
        })
        .collect();
    for (chunk_rows, codec) in [(4096, Codec::Deflate), (7, Codec::None), (1, Codec::Deflate)] {
        let options = WriteOptions {
            chunk_rows,
            codec,
            ..WriteOptions::default()
        };
        let reader = Reader::open(write(&columns, &rows, &options)).unwrap();
        let table = reader.table(None).unwrap();
        assert_eq!(table.columns(), columns);
        assert_eq!(table.rows(&Query::default()).unwrap().rows, rows, "chunks of {chunk_rows}");
        assert_eq!(table.get(299).unwrap(), rows[299]);
        // A filter on a scalar column still passes over chunks, beside nested columns.
        let found = table.rows(&query(r#"{"id":{"gte":290}}"#)).unwrap();
        assert_eq!(found.rows, rows[290..]);
        reader.verify().unwrap();
    }
    // Lists that grow by one: their lengths are kept as differences.
    let long = [list("long", column("item", Type::Bool, false), false)];
    let rows: Vec<Vec<Value>> = (0..40)
        .map(|i| vec![Value::List((0..100 + i).map(|k| Value::Bool(k % 3 == 0)).collect())])
        .collect();
    let reader = Reader::open(write(&long, &rows, &WriteOptions::default())).unwrap();
    assert_eq!(reader.table(None).unwrap().rows(&Query::default()).unwrap().rows, rows);
    // A table with no rows, and one whose lists and objects are all null or empty.
    let reader = Reader::open(write(&columns[2..], &[], &WriteOptions::default())).unwrap();
    assert_eq!(reader.table(None).unwrap().columns(), &columns[2..]);
    let empty = vec![vec![Value::Null, Value::Null], vec![Value::List(vec![]), Value::Null]];
    let reader = Reader::open(write(&columns[2..], &empty, &WriteOptions::default())).unwrap();
    assert_eq!(reader.table(None).unwrap().rows(&Query::default()).unwrap().rows, empty);
}

#[test]
fn a_list_or_object_that_is_not_as_its_column_says_is_refused() {
    let new = |column: Column| Writer::new(Vec::new(), vec![column], &WriteOptions::default());
    let refused = |column: Column, what: &str| match new(column) {
        Err(Error::Validation(message)) => assert!(message.contains(what), "{message}"),
        other => panic!("{what}: {:?}", other.map(|_| ())),
    };
    refused(column("a", Type::List, true), "a list needs its item");
    refused(column("a", Type::Object, true), "an object needs at least one field");
    refused(
        Column {
            fields: vec![column("x", Type::Int, true)],
            ..list("a", column("item", Type::Int, true), true)
        },
        "a list has no fields",
    );
    refused(
        Column {
            item: Some(Box::new(column("item", Type::Int, true))),
            ..object("a", vec![column("x", Type::Int, true)], true)
        },
        "an object has no item",
    );
    refused(
        Column {
            item: Some(Box::new(column("item", Type::Int, true))),
            ..column("a", Type::Int, true)
        },
        "only a list has an item",
    );
    refused(
        Column {
            fields: vec![column("x", Type::Int, true)],
            ..column("a", Type::String, true)
        },
        "only an object has fields",
    );
    refused(object("a", vec![column("x", Type::Int, true), column("x", Type::String, true)], true), "'a.x'");
    refused(object("a", vec![column("", Type::Int, true)], true), "non-empty name");
    refused(list("a", object("item", vec![column("x", Type::List, true)], true), true), "'a[].x'");
    let mut bad_attributes = column("x", Type::Int, true);
    bad_attributes.attributes = Json::parse("[1]");
    refused(object("a", vec![bad_attributes], true), "attributes");
    // 64 levels below the column are written; one more is not (spec 5.1).
    let deep = |levels: usize| (0..levels).fold(column("item", Type::Int, true), |inner, _| list("item", inner, true));
    assert!(new(list("a", deep(63), true)).is_ok());
    refused(list("a", deep(64), true), "more than 64 levels");

    let columns = vec![
        list("tags", column("item", Type::String, false), true),
        object(
            "head",
            vec![column("name", Type::String, false), list("codes", column("item", Type::Int, true), true)],
            false,
        ),
    ];
    let good = vec![Value::List(vec![text("a")]), Value::Object(vec![text("Ann"), Value::Null])];
    let mut writer = Writer::new(Vec::new(), columns.clone(), &WriteOptions::default()).unwrap();
    let mut refused = |at: usize, value: Value, what: &str| {
        let mut row = good.clone();
        row[at] = value;
        match writer.write_row(row) {
            Err(Error::Validation(message)) => assert!(message.contains(what), "{message}"),
            other => panic!("{what}: {other:?}"),
        }
    };
    refused(0, text("a"), "Column 'tags': the value is not a list");
    refused(0, Value::List(vec![text("a"), Value::Null]), "Column 'tags[]': null");
    refused(0, Value::List(vec![Value::Int(1)]), "Column 'tags[]': the value is not a string");
    refused(1, Value::Null, "Column 'head': null");
    refused(1, Value::List(vec![]), "Column 'head': the value is not an object");
    refused(1, Value::Object(vec![text("Ann")]), "Column 'head': an object of 2 fields has 1 values");
    refused(1, Value::Object(vec![Value::Null, Value::Null]), "Column 'head.name': null");
    refused(
        1,
        Value::Object(vec![text("Ann"), Value::List(vec![Value::Int(1), text("2")])]),
        "Column 'head.codes[]': the value is not an int",
    );
    // A refused row leaves nothing behind: the rows around it are the file.
    writer.write_row(good.clone()).unwrap();
    assert_eq!(writer.row_count(), 1);
    let reader = Reader::open(writer.finish().unwrap()).unwrap();
    assert_eq!(reader.table(None).unwrap().rows(&Query::default()).unwrap().rows, [good]);
}

fn index(column: &str, kind: &str) -> Index {
    Index {
        column: column.into(),
        kind: kind.into(),
    }
}

fn ids(table: &jazmin::Table, filter: &str) -> Vec<Value> {
    table
        .rows(&query(filter))
        .unwrap_or_else(|error| panic!("{filter}: {error}"))
        .rows
        .into_iter()
        .map(|row| row[0].clone())
        .collect()
}

/// A file with indexes answers every filter as the same rows without indexes do, and as the JavaScript writer's
/// file with the same indexes does.
#[test]
fn indexes_give_the_rows_that_reading_every_row_gives() {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap().table(None).unwrap();
    let rows = source.rows(&Query::default()).unwrap().rows;
    let indexed = WriteOptions {
        chunk_rows: 64,
        indexes: source.indexes(),
        ..WriteOptions::default()
    };
    assert_eq!(source.indexes().len(), 6, "id, name (two), country, joined, active");
    let plain = WriteOptions {
        chunk_rows: 64,
        ..WriteOptions::default()
    };
    let with = Reader::open(write(source.columns(), &rows, &indexed)).unwrap();
    with.verify().unwrap();
    let with = with.table(None).unwrap();
    let without = Reader::open(write(source.columns(), &rows, &plain)).unwrap().table(None).unwrap();
    assert_eq!(with.indexes(), source.indexes());
    assert!(without.indexes().is_empty());
    assert_eq!(with.rows(&Query::default()).unwrap().rows, rows);
    for filter in [
        r#"{"id":250}"#,
        r#"{"id":{"in":[3,499,500,-1]}}"#,
        r#"{"id":{"gte":490}}"#,
        r#"{"id":{"lt":7}}"#,
        r#"{"name":{"contains":"son"}}"#,
        r#"{"name":{"icontains":"SMITH"}}"#,
        r#"{"name":{"contains":"zz-nowhere"}}"#,
        r#"{"name":{"startsWith":"Person 4"}}"#,
        r#"{"name":null}"#,
        r#"{"country":"ZA"}"#,
        r#"{"country":{"in":["NA","BW"]},"active":true}"#,
        r#"{"country":null}"#,
        r#"{"joined":{"gte":"2020-01-01T00:00:00Z","lt":"2020-03-01T00:00:00Z"}}"#,
        r#"{"active":false}"#,
        r#"{"active":null}"#,
        r#"{"or":[{"id":5},{"country":"ZW"}]}"#,
        r#"{"country":"ZA","name":{"contains":"Smith"}}"#,
    ] {
        let expected = ids(&without, filter);
        assert_eq!(ids(&with, filter), expected, "{filter}");
        assert_eq!(ids(&source, filter), expected, "{filter}: the JavaScript writer's file");
    }
}

/// Keys of every type that has an order, with what an index must get right: nulls, text in UTF-16 order, decimals
/// that are equal with other digits, floats that are zero either way or not numbers; and enough keys for pages.
#[test]
fn a_sorted_index_of_each_type_and_of_many_pages() {
    let columns = vec![
        column("id", Type::Int, false),
        column("text", Type::String, true),
        column("amount", Type::Decimal, true),
        column("score", Type::Float, true),
        column("when", Type::DateTime, true),
        column("on", Type::Bool, true),
        column("n", Type::Int, true),
    ];
    let words = ["", "a", "B", "Zoë 👋", "\u{ffff}", "\u{10000}", "apple", "Apple"];
    let amounts = ["1.0", "1.00", "1", "-0", "0.0", "12.50", "-12.5", "007"];
    let scores = [0.0, -0.0, f64::NAN, 1.5, -1.5, f64::INFINITY, f64::NEG_INFINITY, 2.0];
    let n = 40_000i64;
    let rows: Vec<Vec<Value>> = (0..n)
        .map(|i| {
            let k = i as usize;
            vec![
                Value::Int(i),
                // Many distinct keys, so that the index has several pages; a few that repeat; and nulls.
                if i % 13 == 0 {
                    Value::Null
                } else if i % 5 == 0 {
                    text(words[k % 8])
                } else {
                    // A third of them start past U+FFFF and a third just below it: in UTF-16 order the first come first.
                    text(&format!("{}key {:06} {}", ["", "\u{ff5e}", "😀"][k % 3], (i * 7919) % n, "x".repeat(k % 9)))
                },
                if i % 11 == 0 { Value::Null } else { Value::Decimal(amounts[k % 8].into()) },
                if i % 17 == 0 { Value::Null } else { Value::Float(scores[k % 8]) },
                if i % 19 == 0 {
                    Value::Null
                } else {
                    Value::DateTime(1_420_070_400_000 - (i % 1000) * 86_400_000)
                },
                if i % 3 == 0 { Value::Null } else { Value::Bool(i % 2 == 0) },
                if i % 7 == 0 { Value::Null } else { Value::Int((i * 31) % 997 - 400) },
            ]
        })
        .collect();
    let indexed = WriteOptions {
        indexes: vec![
            index("text", "sorted"),
            index("amount", "sorted"),
            index("score", "sorted"),
            index("when", "sorted"),
            index("on", "sorted"),
            index("n", "sorted"),
            index("text", "trigram"),
            index("text", "sorted"),
        ],
        ..WriteOptions::default()
    };
    let bytes = write(&columns, &rows, &indexed);
    let plain = write(&columns, &rows, &WriteOptions::default());
    // The index on the text has more than one page of 64 KiB: the file grew by more than that.
    assert!(bytes.len() > plain.len() + 3 * 64 * 1024, "{} and {}", bytes.len(), plain.len());
    let reader = Reader::open(bytes).unwrap();
    reader.verify().unwrap();
    let with = reader.table(None).unwrap();
    let without = Reader::open(plain).unwrap().table(None).unwrap();
    // An index named twice is there once.
    assert_eq!(with.indexes().len(), 7);
    for filter in [
        r#"{"text":""}"#,
        r#"{"text":"Apple"}"#,
        r#"{"text":"\uffff"}"#,
        r#"{"text":{"gte":"\uffff"}}"#,
        r#"{"text":{"gt":"Zoë 👋"}}"#,
        r#"{"text":{"lt":"B"}}"#,
        r#"{"text":"key 000007 xxxxxxxx"}"#,
        r#"{"text":"\uff5ekey 007919 x"}"#,
        r#"{"text":"😀key 015838 xx"}"#,
        r#"{"text":"key 023757 xxx"}"#,
        r#"{"text":{"gte":"😀key 03"}}"#,
        r#"{"text":{"gte":"😀key 03","lt":"\uff5e"}}"#,
        r#"{"text":{"startsWith":"\uff5ekey 01"}}"#,
        r#"{"text":{"startsWith":"😀key 0399"}}"#,
        r#"{"text":{"gt":"\uff5ekey 039"}}"#,
        r#"{"text":{"in":["key 020000 ","key 039999 xxx","none"]}}"#,
        r#"{"text":{"startsWith":"key 0123"}}"#,
        r#"{"text":{"gte":"key 039990"}}"#,
        r#"{"text":{"lte":"key 000009 xxxxxxxxx","gte":"key"}}"#,
        r#"{"text":{"contains":"0123 xx"}}"#,
        r#"{"text":{"icontains":"APPLE"}}"#,
        r#"{"text":null}"#,
        r#"{"amount":"1"}"#,
        r#"{"amount":"1.000"}"#,
        r#"{"amount":"0"}"#,
        r#"{"amount":{"gt":"0"}}"#,
        r#"{"amount":{"lt":"0"}}"#,
        r#"{"amount":{"in":["7","12.5"]}}"#,
        r#"{"amount":null}"#,
        r#"{"score":0}"#,
        r#"{"score":{"gt":1.5}}"#,
        r#"{"score":{"lte":-1.5}}"#,
        r#"{"score":{"gte":0,"lt":2}}"#,
        r#"{"score":null}"#,
        r#"{"when":"2015-01-01T00:00:00Z"}"#,
        r#"{"when":{"lt":"2012-06-01T00:00:00Z"}}"#,
        r#"{"when":null}"#,
        r#"{"on":true}"#,
        r#"{"on":false}"#,
        r#"{"on":null}"#,
        r#"{"n":-400}"#,
        r#"{"n":{"gte":590}}"#,
        r#"{"n":{"in":[0,1,2,596]}}"#,
        r#"{"n":null,"on":true}"#,
    ] {
        let expected = ids(&without, filter);
        assert_eq!(ids(&with, filter), expected, "{filter}");
        assert_eq!(with.count(query(filter).filter.as_ref()).unwrap(), expected.len() as u64, "{filter}");
    }
    assert!(!ids(&with, r#"{"text":"\uffff"}"#).is_empty());
    for filter in [
        r#"{"text":"\uff5ekey 007919 x"}"#,
        r#"{"text":"😀key 015838 xx"}"#,
        r#"{"text":"key 023757 xxx"}"#,
        r#"{"text":{"startsWith":"😀key 0399"}}"#,
    ] {
        assert!(!ids(&with, filter).is_empty(), "{filter}");
    }
    assert!(!ids(&with, r#"{"amount":"1.000"}"#).is_empty());
    assert!(!ids(&with, r#"{"score":0}"#).is_empty());

    // A table with no rows lists its indexes, and one whose indexed column is all null has an index of no keys.
    let empty = Reader::open(write(&columns, &[], &indexed)).unwrap();
    empty.verify().unwrap();
    assert_eq!(empty.table(None).unwrap().indexes().len(), 7);
    assert!(ids(&empty.table(None).unwrap(), r#"{"text":"a"}"#).is_empty());
    let nulls: Vec<Vec<Value>> = (0..10)
        .map(|i| vec![Value::Int(i), Value::Null, Value::Null, Value::Null, Value::Null, Value::Null, Value::Null])
        .collect();
    let reader = Reader::open(write(&columns, &nulls, &indexed)).unwrap();
    reader.verify().unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!(ids(&table, r#"{"text":null,"n":null}"#).len(), 10);
    assert!(ids(&table, r#"{"n":{"gte":0}}"#).is_empty());
}

#[test]
fn rows_come_in_the_order_the_table_declares() {
    let columns = vec![
        column("id", Type::Int, false),
        column("group", Type::String, true),
        column("amount", Type::Decimal, true),
        column("score", Type::Float, true),
    ];
    let options = WriteOptions {
        chunk_rows: 4,
        sorted_by: vec!["group".into(), "amount".into()],
        indexes: vec![index("group", "sorted"), index("amount", "sorted"), index("group", "trigram")],
        ..WriteOptions::default()
    };
    let row = |id: i64, group: Option<&str>, amount: Option<&str>| {
        vec![
            Value::Int(id),
            group.map_or(Value::Null, text),
            amount.map_or(Value::Null, |a| Value::Decimal(a.into())),
            Value::Float(f64::NAN),
        ]
    };
    // Nulls first; equal rows; decimals by value, text in UTF-16 order.
    let rows = vec![
        row(0, None, None),
        row(1, None, Some("5")),
        row(2, Some(""), Some("-1")),
        row(3, Some("alpha"), None),
        row(4, Some("alpha"), Some("1.0")),
        row(5, Some("alpha"), Some("1.00")),
        row(6, Some("alpha"), Some("10")),
        row(7, Some("beta"), Some("2")),
        // In UTF-16 order a character past U+FFFF, two units from D800, comes before U+FFFF.
        row(8, Some("\u{10000}"), Some("0")),
        row(9, Some("\u{ffff}"), Some("0")),
    ];
    let mut writer = Writer::new(Vec::new(), columns.clone(), &options).unwrap();
    for (n, r) in rows.iter().enumerate() {
        writer.write_row(r.clone()).unwrap();
        if n == 6 {
            // A row before the last one, by the first column and by the second; it is not written.
            for early in [
                row(99, Some("alph"), Some("99")),
                row(99, Some("alpha"), Some("9.99")),
                row(99, None, None),
                row(99, Some("alpha"), None),
            ] {
                match writer.write_row(early) {
                    Err(Error::Validation(message)) => assert_eq!(message, "Row 7 is out of order for sorted_by [group, amount]"),
                    other => panic!("{other:?}"),
                }
            }
            assert_eq!(writer.row_count(), 7);
        }
    }
    let reader = Reader::open(writer.finish().unwrap()).unwrap();
    reader.verify().unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!(table.sorted_by(), ["group", "amount"]);
    assert_eq!(shown(&table.rows(&Query::default()).unwrap().rows), shown(&rows));
    // The first column of the order has no sorted index: its values are found from the chunks' statistics.
    assert_eq!(table.indexes(), [index("amount", "sorted"), index("group", "trigram")]);
    for (filter, expected) in [
        (r#"{"group":"alpha"}"#, vec![3, 4, 5, 6]),
        (r#"{"group":{"gte":"beta"}}"#, vec![7, 8, 9]),
        (r#"{"group":null}"#, vec![0, 1]),
        (r#"{"group":""}"#, vec![2]),
        (r#"{"amount":"1"}"#, vec![4, 5]),
        (r#"{"group":{"contains":"lph"}}"#, vec![3, 4, 5, 6]),
        (r#"{"group":"alpha","amount":{"gte":"1"}}"#, vec![4, 5, 6]),
    ] {
        assert_eq!(ids(&table, filter), expected.into_iter().map(Value::Int).collect::<Vec<_>>(), "{filter}");
    }

    let refused = |options: WriteOptions, what: &str| match Writer::new(Vec::new(), columns.clone(), &options) {
        Err(Error::Validation(message)) => assert!(message.contains(what), "{message}"),
        other => panic!("{what}: {:?}", other.map(|_| ())),
    };
    let sorted_by = |names: &[&str]| WriteOptions {
        sorted_by: names.iter().map(|name| name.to_string()).collect(),
        ..WriteOptions::default()
    };
    let indexes = |indexes: Vec<Index>| WriteOptions {
        indexes,
        ..WriteOptions::default()
    };
    refused(sorted_by(&["nowhere"]), "sorted_by: unknown column 'nowhere'");
    refused(sorted_by(&["id", "id"]), "sorted_by: column 'id' is there twice");
    refused(indexes(vec![index("nowhere", "sorted")]), "'nowhere'");
    refused(indexes(vec![index("id", "trigram")]), "Column 'id': a trigram index is not supported on int");
    refused(indexes(vec![index("id", "hash")]), "Column 'id': unknown index kind 'hash'");
    let other = vec![
        column("j", Type::Json, true),
        column("b", Type::Binary, true),
        list("l", column("item", Type::Int, true), true),
    ];
    for (name, kind) in [("j", "json"), ("b", "binary"), ("l", "list")] {
        for options in [sorted_by(&[name]), indexes(vec![index(name, "sorted")])] {
            match Writer::new(Vec::new(), other.clone(), &options) {
                Err(Error::Validation(message)) => assert!(message.contains(kind), "{message}"),
                other => panic!("{name}: {:?}", other.map(|_| ())),
            }
        }
    }
}

/// The tables of `js-tables.jzm` as a writer takes them, and their rows.
fn tables_fixture() -> (Vec<WriteTable>, Vec<Vec<Vec<Value>>>, Json) {
    let source = Reader::open_path(fixture("js-tables.jzm")).unwrap();
    assert_eq!(source.tables(), ["people", "countries"]);
    let mut tables = Vec::new();
    let mut rows = Vec::new();
    for name in ["people", "countries"] {
        let table = source.table(Some(name)).unwrap();
        tables.push(WriteTable {
            masks: Vec::new(),
            name: name.into(),
            columns: table.columns().to_vec(),
            indexes: table.indexes(),
            sorted_by: table.sorted_by().to_vec(),
            ..WriteTable::default()
        });
        rows.push(table.rows(&Query::default()).unwrap().rows);
    }
    assert_eq!((rows[0].len(), rows[1].len()), (500, 5));
    (tables, rows, source.metadata().clone())
}

#[test]
fn several_tables_are_read_back_as_written() {
    let (tables, rows, _) = tables_fixture();
    let options = WriteOptions {
        chunk_rows: 64,
        ..WriteOptions::default()
    };
    let mut writer = Writer::with_tables(Vec::new(), tables.clone(), &options).unwrap();
    // Rows go to the first table until another is started.
    assert_eq!(writer.table(), "people");
    assert_eq!(writer.columns().len(), 9);
    for row in &rows[0] {
        writer.write_row(row.clone()).unwrap();
    }
    assert_eq!(writer.row_count(), 500);
    writer.start_table("countries").unwrap();
    assert_eq!((writer.table(), writer.columns().len(), writer.row_count()), ("countries", 3, 0));
    for row in &rows[1] {
        writer.write_row(row.clone()).unwrap();
    }
    assert_eq!(writer.row_count(), 5);
    let bytes = writer.finish().unwrap();

    let reader = Reader::open(bytes).unwrap();
    reader.verify().unwrap();
    assert_eq!(reader.tables(), ["people", "countries"]);
    let source = Reader::open_path(fixture("js-tables.jzm")).unwrap();
    for (n, name) in ["people", "countries"].into_iter().enumerate() {
        let table = reader.table(Some(name)).unwrap();
        assert_eq!(table.columns(), tables[n].columns.as_slice(), "{name}");
        assert_eq!(shown(&table.rows(&Query::default()).unwrap().rows), shown(&rows[n]), "{name}");
        assert_eq!(table.row_count(), rows[n].len() as u64);
        assert_eq!(table.sorted_by(), tables[n].sorted_by.as_slice());
    }
    // The first table is the one that is read when none is named.
    assert_eq!(reader.table(None).unwrap().row_count(), 500);
    let (people, countries) = (reader.table(Some("people")).unwrap(), reader.table(Some("countries")).unwrap());
    assert_eq!(people.indexes(), tables[0].indexes);
    // The countries are sorted by country: the sorted index asked for on it is not written.
    assert_eq!(tables[1].indexes, [index("country", "sorted")]);
    assert!(countries.indexes().is_empty());
    // Each table's rows are numbered from 0, and its indexes and statistics are its own.
    for filter in [
        r#"{"id":250}"#,
        r#"{"country":"ZA"}"#,
        r#"{"name":{"contains":"son"}}"#,
        r#"{"active":null}"#,
        r#"{"score":{"gt":40}}"#,
    ] {
        assert_eq!(ids(&people, filter), ids(&source.table(Some("people")).unwrap(), filter), "{filter}");
    }
    for filter in [
        r#"{"country":"ZA"}"#,
        r#"{"people":{"gte":100}}"#,
        r#"{"country":{"gt":"NA"}}"#,
        r#"{"firstId":null}"#,
    ] {
        assert_eq!(ids(&countries, filter), ids(&source.table(Some("countries")).unwrap(), filter), "{filter}");
        assert_eq!(
            countries.count(query(filter).filter.as_ref()).unwrap(),
            ids(&countries, filter).len() as u64,
            "{filter}"
        );
    }
    assert_eq!(ids(&countries, r#"{"country":"ZA"}"#).len(), 1);
    match reader.table(Some("nobody")) {
        Err(Error::Validation(message)) => assert!(message.contains("'people', 'countries'"), "{message}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

#[test]
fn tables_are_started_once_and_one_never_started_is_empty() {
    let id = |name: &str| WriteTable {
        masks: Vec::new(),
        name: name.into(),
        columns: vec![column("id", Type::Int, false), column("at", Type::String, true)],
        indexes: vec![index("id", "sorted")],
        sorted_by: vec!["at".into()],
        ..WriteTable::default()
    };
    let nested = WriteTable {
        masks: Vec::new(),
        name: "deep".into(),
        columns: vec![list("tags", column("item", Type::String, true), true)],
        ..WriteTable::default()
    };
    let tables = vec![id("a"), id("b"), id("c"), nested, id("e")];
    let mut writer = Writer::with_tables(Vec::new(), tables.clone(), &WriteOptions::default()).unwrap();
    let row = |n: i64, at: &str| vec![Value::Int(n), text(at)];
    writer.write_row(row(1, "m")).unwrap();
    writer.write_row(row(2, "z")).unwrap();
    let refused = |result: jazmin::Result<()>, what: &str| match result {
        Err(Error::Validation(message)) => assert_eq!(message, what),
        other => panic!("{what}: {other:?}"),
    };
    refused(writer.write_row(row(3, "a")), "Row 2 is out of order for sorted_by [at]");
    refused(writer.start_table("nope"), "start_table: no table 'nope' was declared");
    refused(writer.start_table("a"), "Table 'a' has already been written");
    // Another table, out of the order they were declared in. Its order starts again: "a" may follow the "z" of a.
    writer.start_table("c").unwrap();
    writer.write_row(row(7, "a")).unwrap();
    refused(writer.write_row(vec![Value::Int(1)]), "A row has 1 values and the table 2 columns");
    refused(writer.start_table("a"), "Table 'a' has already been written");
    refused(writer.start_table("c"), "Table 'c' has already been written");
    writer.start_table("deep").unwrap();
    writer.write_row(vec![Value::List(vec![text("x")])]).unwrap();
    writer.start_table("b").unwrap();
    refused(writer.start_table("c"), "Table 'c' has already been written");
    for n in 0..10_000 {
        writer.write_row(row(n, &format!("{n:05}"))).unwrap();
    }
    let reader = Reader::open(writer.finish().unwrap()).unwrap();
    reader.verify().unwrap();
    // As they were declared; "e" was never started.
    assert_eq!(reader.tables(), ["a", "b", "c", "deep", "e"]);
    assert_eq!(reader.reader_features(), ["nested-columns"]);
    let counts: Vec<u64> = reader.tables().iter().map(|name| reader.table(Some(name)).unwrap().row_count()).collect();
    assert_eq!(counts, [2, 10_000, 1, 1, 0]);
    for name in ["a", "b", "c", "e"] {
        let table = reader.table(Some(name)).unwrap();
        assert_eq!(table.indexes(), [index("id", "sorted")], "{name}");
        assert_eq!(table.sorted_by(), ["at"], "{name}");
    }
    assert_eq!(ids(&reader.table(Some("a")).unwrap(), r#"{"id":2}"#), [Value::Int(2)]);
    assert_eq!(
        ids(&reader.table(Some("b")).unwrap(), r#"{"id":{"gte":9998}}"#),
        [Value::Int(9998), Value::Int(9999)]
    );
    assert_eq!(ids(&reader.table(Some("b")).unwrap(), r#"{"at":"00007"}"#), [Value::Int(7)]);
    assert_eq!(ids(&reader.table(Some("c")).unwrap(), r#"{"id":{"lte":7}}"#), [Value::Int(7)]);
    assert!(ids(&reader.table(Some("e")).unwrap(), r#"{"id":7}"#).is_empty());
    assert_eq!(
        reader.table(Some("deep")).unwrap().rows(&Query::default()).unwrap().rows,
        [vec![Value::List(vec![text("x")])]]
    );

    // A file of one table has no table to start, and its table has no name.
    let mut one = Writer::new(Vec::new(), vec![column("id", Type::Int, false)], &WriteOptions::default()).unwrap();
    assert_eq!(one.table(), "");
    refused(one.start_table(""), "Table '' has already been written");
    refused(one.start_table("a"), "start_table: no table 'a' was declared");
    assert_eq!(Reader::open(one.finish().unwrap()).unwrap().tables(), [""]);

    let declared = |tables: Vec<WriteTable>, options: WriteOptions, what: &str| match Writer::with_tables(Vec::new(), tables, &options) {
        Err(Error::Validation(message)) => assert_eq!(message, what),
        other => panic!("{what}: {:?}", other.map(|_| ())),
    };
    declared(Vec::new(), WriteOptions::default(), "At least one table is required");
    declared(vec![id("a"), id("")], WriteOptions::default(), "Each table needs a name");
    declared(vec![id("a"), id("b"), id("a")], WriteOptions::default(), "Table 'a' is declared twice");
    let with = WriteOptions {
        indexes: vec![index("id", "sorted")],
        ..WriteOptions::default()
    };
    declared(vec![id("a")], with, "With tables, give indexes and sorted_by in each table");
    let with = WriteOptions {
        sorted_by: vec!["id".into()],
        ..WriteOptions::default()
    };
    declared(vec![id("a")], with, "With tables, give indexes and sorted_by in each table");
    // What is wrong in a table is found before anything is written, and says which table.
    let mut wrong = id("b");
    wrong.indexes = vec![index("at", "hash")];
    declared(
        vec![id("a"), wrong],
        WriteOptions::default(),
        "Table 'b': Column 'at': unknown index kind 'hash'",
    );
    let mut wrong = id("c");
    wrong.sorted_by = vec!["nowhere".into()];
    declared(
        vec![id("a"), id("b"), wrong],
        WriteOptions::default(),
        "Table 'c': sorted_by: unknown column 'nowhere'",
    );
    let mut wrong = id("b");
    wrong.columns.clear();
    declared(vec![id("a"), wrong], WriteOptions::default(), "Table 'b': At least one column is required");
}

/// `spec/fixtures/rust-tables.jzm`: the two tables of `js-tables.jzm`, read by the other libraries' tests and by the
/// conformance suite. Written again with `JAZMIN_WRITE_FIXTURES=1`.
#[test]
fn the_tables_fixture_that_the_other_libraries_read() {
    let (tables, rows, metadata) = tables_fixture();
    if std::env::var("JAZMIN_WRITE_FIXTURES").is_ok() {
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(metadata.clone()),
            ..WriteOptions::default()
        };
        let mut writer = Writer::with_tables(Vec::new(), tables.clone(), &options).unwrap();
        for (n, table) in rows.iter().enumerate() {
            if n > 0 {
                writer.start_table(&tables[n].name).unwrap();
            }
            for row in table {
                writer.write_row(row.clone()).unwrap();
            }
        }
        std::fs::write(fixture("rust-tables.jzm"), writer.finish().unwrap()).unwrap();
    }
    let reader = Reader::open_path(fixture("rust-tables.jzm")).unwrap();
    reader.verify().unwrap();
    assert_eq!(reader.tables(), ["people", "countries"]);
    assert_eq!(reader.metadata(), &metadata);
    for (n, table) in tables.iter().enumerate() {
        let written = reader.table(Some(&table.name)).unwrap();
        assert_eq!(written.columns(), table.columns.as_slice());
        assert_eq!(shown(&written.rows(&Query::default()).unwrap().rows), shown(&rows[n]));
    }
}

/// `spec/fixtures/rust-nested.jzm`: the rows of `nested.json` (as `js-nested.jzm` holds them), written by this
/// writer. The JavaScript and .NET libraries read it in their own tests. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_nested_fixture_that_the_other_libraries_read() {
    let source = Reader::open_path(fixture("js-nested.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let expected = table.rows(&Query::default()).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let options = WriteOptions {
            chunk_rows: 16,
            metadata: Some(source.metadata().clone()),
            ..WriteOptions::default()
        };
        std::fs::write(fixture("rust-nested.jzm"), write(table.columns(), &expected.rows, &options)).unwrap();
    }
    let reader = Reader::open_path(fixture("rust-nested.jzm")).unwrap();
    let written = reader.table(None).unwrap();
    assert_eq!(written.columns(), table.columns());
    assert_eq!(written.rows(&Query::default()).unwrap().rows, expected.rows);
    reader.verify().unwrap();
}

/// `spec/fixtures/rust-paged-compact.jzm`: the rows of `js-paged-compact.jzm` with compact indexes (spec 8.1, encoding 1),
/// which the other libraries' tests search. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn compact_indexes_find_what_plain_ones_do() {
    let source = Reader::open_path(fixture("js-paged-compact.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    let options = |compact_indexes| WriteOptions {
        metadata: Some(source.metadata().clone()),
        indexes: table.indexes(),
        compact_indexes,
        ..WriteOptions::default()
    };
    let compact = write(table.columns(), &rows, &options(true));
    let plain = write(table.columns(), &rows, &options(false));
    assert!(compact.len() < plain.len());
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::write(fixture("rust-paged-compact.jzm"), &compact).unwrap();
    }
    let (compact, plain) = (Reader::open(compact).unwrap(), Reader::open(plain).unwrap());
    assert_eq!(compact.reader_features(), ["index-deltas"]);
    assert!(plain.reader_features().is_empty());
    compact.verify().unwrap();
    for filter in [
        r#"{"id": 7}"#,
        r#"{"id": {"gte": 490}}"#,
        r#"{"country": "NA"}"#,
        r#"{"name": {"startsWith": "Person 4"}}"#,
        r#"{"name": null}"#,
        r#"{"joined": {"lt": "2016-01-01T00:00:00Z"}}"#,
        r#"{"active": true}"#,
    ] {
        let found = |reader: &Reader| {
            reader
                .table(None)
                .unwrap()
                .rows(&Query {
                    filter: Json::parse(filter),
                    ..Query::default()
                })
                .unwrap()
                .rows
        };
        assert!(!found(&plain).is_empty(), "{filter}");
        assert!(found(&compact) == found(&plain), "{filter}");
    }
    // A file with no sorted index does not need the feature, and does not name it.
    let none = WriteOptions {
        indexes: Vec::new(),
        ..options(true)
    };
    assert!(Reader::open(write(table.columns(), &rows, &none)).unwrap().reader_features().is_empty());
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
            indexes: table.indexes(),
            ..WriteOptions::default()
        };
        std::fs::write(fixture("rust-plain.jzm"), write(table.columns(), &expected.rows, &options)).unwrap();
    }
    let reader = Reader::open_path(fixture("rust-plain.jzm")).unwrap();
    let written = reader.table(None).unwrap();
    assert_eq!(written.columns(), table.columns());
    assert_eq!(written.indexes(), table.indexes());
    assert_eq!(written.rows(&Query::default()).unwrap().rows, expected.rows);
    assert_eq!(reader.metadata(), source.metadata());
    reader.verify().unwrap();
}

fn test_secret(name: &str) -> String {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    keys.get(name)
        .and_then(Json::as_str)
        .unwrap_or_else(|| panic!("keys.json has no '{name}'"))
        .to_owned()
}

/// Opens with a key or a password, and keeps no record of a key's use: the tests leave nothing behind.
fn opened(bytes: &[u8], options: OpenOptions) -> jazmin::Result<Reader> {
    let options = OpenOptions {
        access_state: AccessState::Off,
        ..options
    };
    Reader::open_with(bytes.to_vec(), &options)
}

fn has(bytes: &[u8], text: &[u8]) -> bool {
    bytes.windows(text.len()).any(|window| window == text)
}

/// A file with a key (spec 7.2 to 7.5): the rows and the indexes of the plain file, for who has the key, and
/// nothing for anyone else.
#[test]
fn a_file_with_a_key_holds_the_rows_and_opens_with_that_key_only() {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    let key = jazmin::generate_key().unwrap();
    for codec in [Codec::Deflate, Codec::None] {
        let plain = WriteOptions {
            chunk_rows: 64,
            codec,
            metadata: Some(source.metadata().clone()),
            indexes: table.indexes(),
            ..WriteOptions::default()
        };
        let with_key = WriteOptions {
            key: Some(key.clone()),
            ..plain.clone()
        };
        let bytes = write(table.columns(), &rows, &with_key);
        let unlocked = write(table.columns(), &rows, &plain);

        // The preamble (spec 4.1): encrypted, not with a password; a salt; no password rounds.
        assert_eq!(&bytes[..4], b"JZM1");
        assert_eq!(bytes[4..8], [1, 0, 0, 0]);
        assert_ne!(bytes[8..24], [0; 16]);
        assert_ne!(bytes[24..56], [0; 32]);
        assert_eq!(bytes[56..64], [0; 8]);
        assert_eq!(unlocked[4..8], [0; 4]);
        assert_eq!(unlocked[24..64], [0; 40]);

        let reader = opened(&bytes, OpenOptions::key(key.clone())).unwrap();
        assert!(reader.is_encrypted());
        assert_eq!(reader.metadata(), source.metadata());
        // Every section is opened with the key its name gives, or this fails (spec 7.4, 7.5).
        assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Encryption);
        let written = reader.table(None).unwrap();
        assert_eq!(written.columns(), table.columns());
        assert_eq!(written.indexes(), table.indexes());
        assert_eq!(written.rows(&Query::default()).unwrap().rows, rows);
        for filter in [
            r#"{"id":250}"#,
            r#"{"id":{"gte":490}}"#,
            r#"{"name":{"contains":"son"}}"#,
            r#"{"name":{"startsWith":"Person 4"}}"#,
            r#"{"name":null}"#,
            r#"{"country":{"in":["NA","BW"]},"active":true}"#,
            r#"{"joined":{"gte":"2020-01-01T00:00:00Z","lt":"2020-03-01T00:00:00Z"}}"#,
            r#"{"active":false}"#,
        ] {
            assert_eq!(ids(&written, filter), ids(&table, filter), "{filter}");
        }

        // Nothing opens it but its key: each is refused as a key error, never as a damaged file.
        let other = jazmin::generate_key().unwrap();
        for (what, options) in [
            ("no key", OpenOptions::default()),
            ("another key", OpenOptions::key(other)),
            ("a password", OpenOptions::password("jazmin-interop")),
            ("the key as a password", OpenOptions::password(key.clone())),
        ] {
            assert!(matches!(opened(&bytes, options), Err(Error::Key(_))), "{what}");
        }

        // What a plain file shows is not in it: a column's name, the metadata, a value (stored as it is with no
        // codec).
        for text in [&b"country"[..], b"joined", b"Person 1", b"interop dataset"] {
            if codec == Codec::None {
                assert!(has(&unlocked, text), "the plain file has {:?}", String::from_utf8_lossy(text));
            }
            assert!(!has(&bytes, text), "{codec:?}: {:?} is readable", String::from_utf8_lossy(text));
        }
        // Each section is longer by a nonce and a tag (28 bytes) and by no more, and the header by its keyring (two
        // secrets of 32 bytes, 70 bytes as they are written): sections are compressed, then encrypted.
        if codec == Codec::None {
            let sections = (bytes.len() - unlocked.len() - 70) / 28;
            // (To the byte it is a little more: the sections that follow lie further on, and an offset can take a byte more.)
            assert!((21..100).contains(&sections), "{sections}");
        } else {
            assert!(bytes.len() > unlocked.len() + 70 + 28 * 20 && bytes.len() < unlocked.len() + 4096);
        }
    }
}

/// Each file has an id, a salt and a keyring of its own (spec 7.5), so what one file's sections are encrypted
/// with is not what another's are, with the same key and the same rows.
#[test]
fn two_files_with_one_key_share_no_id_salt_or_bytes() {
    let columns = [column("id", Type::Int, false), column("name", Type::String, true)];
    let rows: Vec<Vec<Value>> = (0..200).map(|i| vec![Value::Int(i), text(&format!("name {i}"))]).collect();
    let options = WriteOptions {
        key: Some(test_secret("key")),
        chunk_rows: 50,
        codec: Codec::None,
        created: Some(1_700_000_000_000),
        ..WriteOptions::default()
    };
    let (one, two) = (write(&columns, &rows, &options), write(&columns, &rows, &options));
    assert_eq!(one.len(), two.len());
    assert_ne!(one[8..24], two[8..24], "the file's id");
    assert_ne!(one[24..56], two[24..56], "the salt");
    // After the preamble no run of 16 bytes at the same place is the same: nonces and ciphertext differ everywhere
    // but in the envelopes' lengths.
    let same = (64..one.len() - 44 - 16).filter(|&at| one[at..at + 16] == two[at..at + 16]).count();
    assert_eq!(same, 0);
    for bytes in [&one, &two] {
        let reader = opened(bytes, OpenOptions::key(test_secret("key"))).unwrap();
        assert_eq!(reader.table(None).unwrap().rows(&Query::default()).unwrap().rows, rows);
    }
    // A section moved from one file into the other is refused: its file's id is bound to it (spec 7.4).
    // The first section, a chunk, with its envelope (16 bytes, the payload's length at 8): its checksum is right
    // where it now is, and it is not what this file's key opens.
    let length = 16 + u32::from_le_bytes(two[72..76].try_into().unwrap()) as usize;
    assert_eq!(one[72..76], two[72..76]);
    let mut mixed = one.clone();
    mixed[64..64 + length].copy_from_slice(&two[64..64 + length]);
    let reader = opened(&mixed, OpenOptions::key(test_secret("key"))).unwrap();
    assert!(reader.verify().is_err());
    assert!(reader.table(None).unwrap().rows(&Query::default()).is_err());
}

/// A file with a password (spec 7.2): the key is made from the password, the file's salt and the rounds the
/// preamble records.
#[test]
fn a_file_with_a_password_opens_with_that_password_only() {
    let columns = [column("id", Type::Int, false), column("name", Type::String, true)];
    let rows: Vec<Vec<Value>> = (0..300).map(|i| vec![Value::Int(i), text(&format!("name {i}"))]).collect();
    for (rounds, expected) in [(Some(1000), 1000u32), (Some(4321), 4321), (None, 600_000)] {
        let mut options = WriteOptions {
            password: Some("correct horse \u{1F40E}".into()),
            chunk_rows: 100,
            indexes: vec![index("id", "sorted"), index("name", "trigram")],
            ..WriteOptions::default()
        };
        if let Some(rounds) = rounds {
            options.kdf_iterations = rounds;
        }
        let bytes = write(&columns, &rows, &options);
        assert_eq!(bytes[4..8], [3, 0, 0, 0], "encrypted, with a password");
        assert_ne!(bytes[24..56], [0; 32]);
        assert_eq!(bytes[56..60], expected.to_le_bytes());
        assert_eq!(bytes[60..64], [0; 4]);
        let reader = opened(&bytes, OpenOptions::password("correct horse \u{1F40E}")).unwrap();
        assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Encryption);
        let table = reader.table(None).unwrap();
        assert_eq!(table.rows(&Query::default()).unwrap().rows, rows);
        assert_eq!(ids(&table, r#"{"name":{"contains":"me 29"}}"#).len(), 11);
        if expected == 1000 {
            for (what, options) in [
                ("no password", OpenOptions::default()),
                ("another password", OpenOptions::password("correct horse")),
                ("a key", OpenOptions::key(test_secret("key"))),
            ] {
                assert!(matches!(opened(&bytes, options), Err(Error::Key(_))), "{what}");
            }
            // The rounds are part of the key: the same password with another count in the preamble does not open it.
            let mut changed = bytes.clone();
            changed[56..60].copy_from_slice(&1001u32.to_le_bytes());
            assert!(matches!(opened(&changed, OpenOptions::password("correct horse \u{1F40E}")), Err(Error::Key(_))));
        }
    }
    // The rounds are not looked at for a file with a key, or with no key.
    let unused = WriteOptions {
        kdf_iterations: 0,
        key: Some(test_secret("key")),
        ..WriteOptions::default()
    };
    let bytes = write(&columns, &rows, &unused);
    assert_eq!(bytes[56..60], [0; 4]);
    opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap();
    let unused = WriteOptions {
        kdf_iterations: 0,
        ..WriteOptions::default()
    };
    assert_eq!(write(&columns, &rows, &unused)[4..8], [0; 4]);
}

#[test]
fn a_key_or_a_password_that_cannot_be_used_is_refused_and_nothing_is_written() {
    let columns = vec![column("id", Type::Int, false)];
    let key = test_secret("key");
    let refused = |options: WriteOptions| match Writer::new(Vec::new(), columns.clone(), &options) {
        Ok(_) => panic!("{options:?} was taken"),
        Err(error) => error,
    };
    let with = |key: Option<&str>, password: Option<&str>, kdf_iterations: u32| WriteOptions {
        key: key.map(str::to_owned),
        password: password.map(str::to_owned),
        kdf_iterations,
        ..WriteOptions::default()
    };
    let both = refused(with(Some(&key), Some("secret"), 1000));
    assert!(matches!(&both, Error::Validation(m) if m == "Give a key or a password, not both"), "{both}");
    let empty = refused(with(None, Some(""), 1000));
    assert!(matches!(&empty, Error::Validation(m) if m == "The password is empty"), "{empty}");
    for rounds in [0, 1, 999, 10_000_001, u32::MAX] {
        let error = refused(with(None, Some("secret"), rounds));
        assert!(
            matches!(&error, Error::Validation(m) if m == "kdf_iterations must be from 1000 to 10000000"),
            "{rounds}: {error}"
        );
    }
    for rounds in [1000, 10_000] {
        assert!(
            Writer::new(Vec::new(), columns.clone(), &with(None, Some("secret"), rounds)).is_ok(),
            "{rounds}"
        );
    }
    // A key that is not a key: mistyped (its checksum shows it), cut short, empty, or an access key.
    let mut mistyped = key.clone().into_bytes();
    mistyped[10] = if mistyped[10] == b'A' { b'B' } else { b'A' };
    let mistyped = String::from_utf8(mistyped).unwrap();
    for wrong in [mistyped.as_str(), &key[..key.len() - 1], "", "jzk1-", "secret", &test_secret("bob")] {
        let error = refused(with(Some(wrong), None, 600_000));
        assert!(matches!(error, Error::Key(_)), "{wrong:?}: {error}");
    }
    // What is printed of the options shows neither.
    let shown = format!("{:?}{:?}", with(Some(&key), None, 1000), with(None, Some("hunter2-secret"), 1000));
    assert!(!shown.contains(&key[5..]) && !shown.contains("hunter2"), "{shown}");
    assert!(shown.contains("kdf_iterations: 1000"));
}

/// Every kind of section a writer writes, in a file with a key: two tables, nested columns, a trigram index, sorted
/// indexes of one section and of many pages with null cells, and a table with no rows. `verify` opens each section
/// with the key that its name and its kind give (spec 7.3, 7.4): one name the writer has wrong and it fails.
#[test]
fn every_kind_of_section_is_encrypted_under_its_own_name() {
    let people = WriteTable {
        masks: Vec::new(),
        name: "people".into(),
        columns: vec![
            column("id", Type::Int, false),
            column("name", Type::String, true),
            list("tags", column("item", Type::String, true), true),
            object("home", vec![column("city", Type::String, true), column("floor", Type::Int, true)], true),
        ],
        indexes: vec![index("id", "sorted"), index("name", "sorted"), index("name", "trigram")],
        ..WriteTable::default()
    };
    let codes = WriteTable {
        masks: Vec::new(),
        name: "codes".into(),
        columns: vec![column("code", Type::String, false), column("n", Type::Int, true)],
        indexes: vec![index("n", "sorted")],
        sorted_by: vec!["code".into()],
        ..WriteTable::default()
    };
    let empty = WriteTable {
        masks: Vec::new(),
        name: "empty".into(),
        columns: vec![column("x", Type::Float, true)],
        indexes: vec![index("x", "sorted")],
        ..WriteTable::default()
    };
    let person = |i: i64| {
        vec![
            Value::Int(i),
            if i % 7 == 0 {
                Value::Null
            } else {
                text(&format!("person {i:06} of the long names that fill pages"))
            },
            if i % 5 == 0 {
                Value::Null
            } else {
                Value::List(vec![text("a"), Value::Null, text(&format!("t{}", i % 3))])
            },
            if i % 4 == 0 {
                Value::Null
            } else {
                Value::Object(vec![text("George"), Value::Int(i % 9)])
            },
        ]
    };
    let people_rows: Vec<Vec<Value>> = (0..6000).map(person).collect();
    let code_rows: Vec<Vec<Value>> = (0..500)
        .map(|i| vec![text(&format!("c{i:04}")), if i % 3 == 0 { Value::Null } else { Value::Int(i % 11) }])
        .collect();
    let key = jazmin::generate_key().unwrap();
    let mut sizes = Vec::new();
    for key in [Some(key.clone()), None] {
        let options = WriteOptions {
            chunk_rows: 500,
            codec: Codec::None,
            key: key.clone(),
            ..WriteOptions::default()
        };
        let mut writer = Writer::with_tables(Vec::new(), vec![people.clone(), codes.clone(), empty.clone()], &options).unwrap();
        for row in &people_rows {
            writer.write_row(row.clone()).unwrap();
        }
        writer.start_table("codes").unwrap();
        for row in &code_rows {
            writer.write_row(row.clone()).unwrap();
        }
        let bytes = writer.finish().unwrap();
        sizes.push(bytes.len());
        let reader = opened(&bytes, key.map_or_else(OpenOptions::default, OpenOptions::key)).unwrap();
        reader.verify().unwrap();
        assert_eq!(reader.tables(), ["people", "codes", "empty"]);
        let table = reader.table(Some("people")).unwrap();
        assert_eq!(shown(&table.rows(&Query::default()).unwrap().rows), shown(&people_rows));
        assert_eq!(ids(&table, r#"{"name":{"startsWith":"person 0059"}}"#).len(), 85);
        assert_eq!(ids(&table, r#"{"name":null}"#).len(), 858);
        assert_eq!(ids(&table, r#"{"name":{"contains":"005998 of"}}"#), [Value::Int(5998)]);
        assert_eq!(ids(&table, r#"{"id":{"gte":5990}}"#).len(), 10);
        let table = reader.table(Some("codes")).unwrap();
        assert_eq!(shown(&table.rows(&Query::default()).unwrap().rows), shown(&code_rows));
        let found = table.rows(&query(r#"{"n":null}"#)).unwrap().rows;
        assert_eq!(found.len(), 167);
        let found = table.rows(&query(r#"{"n":10}"#)).unwrap().rows;
        assert_eq!(found.len(), 30);
        assert!(reader.table(Some("empty")).unwrap().rows(&Query::default()).unwrap().rows.is_empty());
    }
    // The file with a key is longer by 28 bytes a section. 31 sections if the index of names were one page: it is several.
    let sections = (sizes[0] - sizes[1] - 70) / 28;
    assert!((34..100).contains(&sections), "{sections}");
}

/// `spec/fixtures/rust-key.jzm` and `rust-password.jzm`: the rows and indexes of the shared dataset, written by this
/// writer with the published test key and test password of `keys.json`. The JavaScript and .NET libraries read
/// them in their own tests. `JAZMIN_WRITE_FIXTURES=1` writes them again.
#[test]
fn the_fixtures_with_a_key_and_a_password_that_the_other_libraries_read() {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let expected = table.rows(&Query::default()).unwrap();
    let rounds = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    let rounds = rounds.get("kdfIterations").and_then(Json::as_f64).unwrap() as u32;
    let options = WriteOptions {
        chunk_rows: 64,
        metadata: Some(source.metadata().clone()),
        indexes: table.indexes(),
        ..WriteOptions::default()
    };
    let with_key = WriteOptions {
        key: Some(test_secret("key")),
        ..options.clone()
    };
    let with_password = WriteOptions {
        password: Some(test_secret("password")),
        kdf_iterations: rounds,
        ..options
    };
    for (name, options, open) in [
        ("rust-key.jzm", with_key, OpenOptions::key(test_secret("key"))),
        ("rust-password.jzm", with_password, OpenOptions::password(test_secret("password"))),
    ] {
        if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
            std::fs::write(fixture(name), write(table.columns(), &expected.rows, &options)).unwrap();
        }
        let reader = opened(&std::fs::read(fixture(name)).unwrap(), open).unwrap();
        assert!(reader.is_encrypted(), "{name}");
        let written = reader.table(None).unwrap();
        assert_eq!(written.columns(), table.columns(), "{name}");
        assert_eq!(written.indexes(), table.indexes(), "{name}");
        assert_eq!(written.rows(&Query::default()).unwrap().rows, expected.rows, "{name}");
        assert_eq!(reader.metadata(), source.metadata(), "{name}");
        assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Encryption, "{name}");
    }
}

fn group(name: &str, columns: &[&str]) -> ColumnGroup {
    ColumnGroup {
        name: name.into(),
        columns: columns.iter().map(|column| (*column).to_owned()).collect(),
    }
}

fn named(names: &[&str]) -> Granted {
    Granted::Named(names.iter().map(|name| (*name).to_owned()).collect())
}

fn grant(key: &str, rows: Granted, columns: Granted) -> Grant {
    Grant {
        key: key.into(),
        rows,
        columns,
        ..Grant::default()
    }
}

/// The rows of `rows` whose value in column `by` is one of `partitions` (as a partition is named: the text, the
/// digits, the empty text for null), with the columns at `keep` only: what a key granted them reads.
fn granted_rows(rows: &[Vec<Value>], by: usize, partitions: &[&str], keep: &[usize]) -> Vec<Vec<Value>> {
    let name = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Int(n) => n.to_string(),
        Value::Null => String::new(),
        other => panic!("{other:?} names no partition"),
    };
    rows.iter()
        .filter(|row| partitions.contains(&name(&row[by]).as_str()))
        .map(|row| keep.iter().map(|at| row[*at].clone()).collect())
        .collect()
}

fn error_of<T>(result: jazmin::Result<T>, what: &str) -> Error {
    match result {
        Ok(_) => panic!("{what}: taken"),
        Err(error) => error,
    }
}

/// The key-slot pages a shared file has: the count its key-slot list gives, found by the trailer (spec 4.2, 7.6.4).
fn key_slot_pages(bytes: &[u8]) -> u32 {
    let trailer = &bytes[bytes.len() - 44..];
    let list = u64::from_le_bytes(trailer[12..20].try_into().unwrap()) as usize;
    u32::from_le_bytes(bytes[list + 16..list + 20].try_into().unwrap())
}

/// A file shared with access keys (spec 7.6): its owner reads every row, column and index, and checks the whole file
/// by its signature; each access key reads the partitions and the column groups it was granted, and nothing else;
/// nothing else opens the file. The rows are the dataset's as they come: nearly every row changes the partition.
#[test]
fn a_shared_file_gives_its_owner_everything_and_each_key_its_grant() {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    let owner = jazmin::generate_key().unwrap();
    let key = || jazmin::generate_access_key(&owner).unwrap();
    let (bob, sally, nulls, all, absent, stranger) = (key(), key(), key(), key(), key(), key());
    for codec in [Codec::Deflate, Codec::None] {
        let options = WriteOptions {
            chunk_rows: 64,
            codec,
            metadata: Some(source.metadata().clone()),
            indexes: table.indexes(),
            key: Some(owner.clone()),
            access: Some(Access {
                masks: Vec::new(),
                partition_by: Some("country".into()),
                column_groups: vec![group("pii", &["blob", "balance"])],
                grants: vec![
                    Grant {
                        label: Some("Bob the holder".into()),
                        ..grant(&bob, named(&["ZA"]), named(&["*"]))
                    },
                    grant(&sally, named(&["BW", "NA", "BW"]), Granted::All),
                    // The rows with no country, and the restricted columns without the others.
                    grant(&nulls, named(&[""]), named(&["pii", "pii"])),
                    grant(&all, Granted::All, Granted::All),
                    // A partition the file has not: the key opens the file and reads no row.
                    grant(&absent, named(&["XX"]), Granted::All),
                ],
            }),
            ..WriteOptions::default()
        };
        let bytes = write(table.columns(), &rows, &options);

        // The preamble (spec 4.1, 7.6): encrypted and access-controlled, never with a password; a salt; no rounds.
        assert_eq!(&bytes[..4], b"JZM1");
        assert_eq!(bytes[4..8], [5, 0, 0, 0]);
        assert_ne!(bytes[8..24], [0; 16]);
        assert_ne!(bytes[24..56], [0; 32]);
        assert_eq!(bytes[56..64], [0; 8]);
        assert_eq!(key_slot_pages(&bytes), 1);

        // The owner: everything, as from the file with no key.
        let reader = opened(&bytes, OpenOptions::key(owner.clone())).unwrap();
        assert!(reader.is_encrypted());
        assert_eq!(reader.metadata(), source.metadata());
        let verified = reader.verify().unwrap();
        assert_eq!(verified.checked_by, CheckedBy::Signature);
        assert_eq!(verified.checked_by.name(), "signature");
        assert_eq!(verified.unused_bytes, 0);
        // The owner directory is read, and is JSON the reader takes: no lock in it.
        assert!(reader.locks().unwrap().is_empty());
        let written = reader.table(None).unwrap();
        assert_eq!(written.columns(), table.columns());
        assert_eq!(written.indexes(), table.indexes());
        assert_eq!(written.row_count(), 500);
        assert_eq!(written.rows(&Query::default()).unwrap().rows, rows, "{codec:?}");
        for filter in [
            r#"{"id":250}"#,
            r#"{"id":{"gte":490}}"#,
            r#"{"name":{"contains":"son"}}"#,
            r#"{"name":{"startsWith":"Person 4"}}"#,
            r#"{"name":null}"#,
            r#"{"country":{"in":["NA","BW"]},"active":true}"#,
            r#"{"country":null}"#,
            r#"{"balance":{"gt":"400"}}"#,
            r#"{"joined":{"gte":"2020-01-01T00:00:00Z","lt":"2020-03-01T00:00:00Z"}}"#,
            r#"{"active":false}"#,
        ] {
            assert_eq!(ids(&written, filter), ids(&table, filter), "{codec:?} {filter}");
            assert_eq!(
                written.count(query(filter).filter.as_ref()).unwrap(),
                ids(&table, filter).len() as u64,
                "{filter}"
            );
        }
        for row in [0, 1, 63, 64, 250, 499] {
            assert_eq!(written.get(row).unwrap(), rows[row as usize]);
        }

        // Each access key: the rows of its partitions, with the columns of its column groups, in the file's order.
        let every: Vec<usize> = (0..9).collect();
        let open: Vec<usize> = vec![0, 1, 2, 3, 5, 6, 8]; // without balance (4) and blob (7)
        for (who, key, partitions, keep) in [
            ("bob", &bob, vec!["ZA"], open.clone()),
            ("sally", &sally, vec!["BW", "NA"], every.clone()),
            ("nulls", &nulls, vec![""], vec![4, 7]),
            ("all", &all, vec!["ZA", "NA", "BW", "ZW", "Côte d’Ivoire", ""], every.clone()),
            ("absent", &absent, vec![], every.clone()),
        ] {
            let reader = opened(&bytes, OpenOptions::key(key.clone())).unwrap_or_else(|error| panic!("{who}: {error}"));
            assert!(reader.is_encrypted());
            assert_eq!(reader.metadata(), source.metadata(), "{who}");
            let part = reader.table(None).unwrap();
            let columns: Vec<Column> = keep.iter().map(|at| table.columns()[*at].clone()).collect();
            assert_eq!(part.columns(), columns, "{who}");
            let expected = granted_rows(&rows, 2, &partitions, &keep);
            assert_eq!(part.rows(&Query::default()).unwrap().rows, expected, "{codec:?} {who}");
            assert_eq!(part.row_count(), expected.len() as u64, "{who}");
            assert_eq!(part.count(None).unwrap(), expected.len() as u64, "{who}");
            // Row numbers are the file's: a row of its partitions by its number, and no other row.
            let mut read = 0;
            for row in 0..500u64 {
                let mine = partitions.contains(&rows[row as usize][2].as_str_or_empty());
                match part.get(row) {
                    Ok(values) => {
                        assert!(mine, "{who}: row {row} is of another partition");
                        assert_eq!(
                            values,
                            keep.iter().map(|at| rows[row as usize][*at].clone()).collect::<Vec<_>>(),
                            "{who} row {row}"
                        );
                        read += 1;
                    }
                    Err(Error::Key(_)) => assert!(!mine, "{who}: row {row} is refused"),
                    Err(other) => panic!("{who} row {row}: {other}"),
                }
            }
            assert_eq!(read, expected.len(), "{who}");
            // Only the owner has the indexes and checks the whole file.
            assert!(part.indexes().is_empty(), "{who}");
            assert!(matches!(reader.verify(), Err(Error::Validation(_))), "{who}");
            if keep.contains(&0) {
                let found = part.rows(&query(r#"{"id":{"gte":100,"lt":300}}"#)).unwrap().rows;
                let expected: Vec<Vec<Value>> = expected
                    .iter()
                    .filter(|row| matches!(row[0], Value::Int(id) if (100..300).contains(&id)))
                    .cloned()
                    .collect();
                assert_eq!(found, expected, "{who}");
            } else {
                // A column the key was not given is no column to it (spec 7.6.6).
                assert!(matches!(part.rows(&query(r#"{"id":1}"#)), Err(Error::Validation(_))), "{who}");
            }
        }

        // Nothing else opens it: each is refused as a key error, never as a damaged file.
        let other_owner = jazmin::generate_key().unwrap();
        for (what, options) in [
            ("no key", OpenOptions::default()),
            ("a key that was granted nothing", OpenOptions::key(stranger.clone())),
            ("another owner's key", OpenOptions::key(other_owner.clone())),
            (
                "another owner's access key",
                OpenOptions::key(jazmin::generate_access_key(&other_owner).unwrap()),
            ),
            ("a password", OpenOptions::password("jazmin-interop")),
            ("the owner key as a password", OpenOptions::password(owner.clone())),
        ] {
            let error = error_of(opened(&bytes, options), what);
            assert!(matches!(error, Error::Key(_)), "{what}: {error}");
        }

        // What a plain file shows is not in it: a column's name, a group's, a label, the metadata, a value, a key.
        for text in [
            &b"country"[..],
            b"balance",
            b"Person 1",
            b"interop dataset",
            b"Bob the holder",
            &bob.as_bytes()[5..],
            &owner.as_bytes()[5..],
        ] {
            assert!(!has(&bytes, text), "{codec:?}: {:?} is readable", String::from_utf8_lossy(text));
        }
    }
}

trait PartitionName {
    fn as_str_or_empty(&self) -> &str;
}

impl PartitionName for Value {
    fn as_str_or_empty(&self) -> &str {
        match self {
            Value::String(text) => text,
            _ => "",
        }
    }
}

/// A small shared file for the tests that change it: three partitions of several chunks, a restricted column group,
/// an index of each kind, nulls. Gives the file, its rows, the owner key and the key of partition `b` without the
/// restricted group.
fn small_shared_file() -> (Vec<u8>, Vec<Vec<Value>>, String, String) {
    let columns = [
        column("id", Type::Int, false),
        column("part", Type::String, true),
        column("name", Type::String, true),
        column("secret", Type::Float, true),
    ];
    let rows: Vec<Vec<Value>> = (0..40)
        .map(|i| {
            vec![
                Value::Int(i),
                if i >= 36 { Value::Null } else { text(["a", "b", "c"][(i / 6 % 3) as usize]) },
                if i % 7 == 0 { Value::Null } else { text(&format!("name {i}")) },
                Value::Float(f64::from(i as i32) / 4.0),
            ]
        })
        .collect();
    let owner = jazmin::generate_key().unwrap();
    let holder = jazmin::generate_access_key(&owner).unwrap();
    let options = WriteOptions {
        chunk_rows: 4,
        codec: Codec::None,
        key: Some(owner.clone()),
        indexes: vec![index("id", "sorted"), index("name", "sorted"), index("name", "trigram")],
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("part".into()),
            column_groups: vec![group("hidden", &["secret"])],
            grants: vec![
                grant(&holder, named(&["b"]), named(&["*"])),
                grant(&jazmin::generate_access_key(&owner).unwrap(), Granted::All, Granted::All),
            ],
        }),
        ..WriteOptions::default()
    };
    (write(&columns, &rows, &options), rows, owner, holder)
}

/// Any changed byte of a shared file this writer wrote is found by its owner: every byte is the preamble, a section
/// the signature covers (the header and the key-slot list), a section a digest covers, or the trailer.
#[test]
fn a_changed_byte_of_a_shared_file_that_was_written_is_found_by_its_owner() {
    let (original, rows, owner, _) = small_shared_file();
    let read_all = |bytes: &[u8]| -> jazmin::Result<Vec<Vec<Value>>> {
        let reader = opened(bytes, OpenOptions::key(owner.clone()))?;
        let rows = reader.table(None)?.rows(&Query::default())?.rows;
        reader.locks()?;
        reader.verify()?;
        Ok(rows)
    };
    assert_eq!(read_all(&original).unwrap(), rows);
    let (mut format, mut key) = (0u32, 0u32);
    for at in 0..original.len() {
        let change = [0x01u8, 0x80, 0xff][at % 3];
        let mut damaged = original.clone();
        damaged[at] ^= change;
        match read_all(&damaged) {
            Ok(_) => panic!("byte {at} of {} ^ {change:#x}: read with no error", original.len()),
            Err(Error::Format(_)) => format += 1,
            Err(Error::Key(_)) => key += 1,
            Err(other) => panic!("byte {at} ^ {change:#x}: a {} error: {other}", other.kind()),
        }
    }
    assert_eq!(format + key, original.len() as u32);
    assert!(format > key, "{format} format errors, {key} key errors");
    println!("{} bytes: {format} changes are a format error, {key} a key error, none is read", original.len());
    // A file cut short, or with bytes after its end, is no file.
    for cut in [1, 44, 45, 200] {
        assert!(matches!(read_all(&original[..original.len() - cut]), Err(Error::Format(_))), "{cut}");
    }
    assert!(read_all(&[&original[..], &[0]].concat()).is_err());
}

/// An access key reads its own rows or nothing, whatever is done to the file: with every byte changed in turn, the
/// key of partition `b` gives an error or exactly its rows, never other rows or other values.
#[test]
fn an_access_key_of_a_written_file_gives_its_own_rows_or_an_error() {
    let (original, rows, _, holder) = small_shared_file();
    let read = |bytes: &[u8]| -> jazmin::Result<jazmin::Rows> { opened(bytes, OpenOptions::key(holder.clone()))?.table(None)?.rows(&Query::default()) };
    let expected = read(&original).unwrap();
    assert_eq!(expected.rows, granted_rows(&rows, 1, &["b"], &[0, 1, 2]));
    assert_eq!(expected.rows.len(), 12);
    let (mut refused, mut unread) = (0u32, 0u32);
    for at in 0..original.len() {
        let change = [0x01u8, 0x80, 0xff][at % 3];
        let mut damaged = original.clone();
        damaged[at] ^= change;
        match read(&damaged) {
            Ok(found) => {
                assert_eq!(found, expected, "byte {at} ^ {change:#x}: other rows");
                unread += 1;
            }
            Err(Error::Format(_) | Error::Key(_)) => refused += 1,
            Err(other) => panic!("byte {at} ^ {change:#x}: a {} error: {other}", other.kind()),
        }
    }
    // Most of the file is not this key's to read: other partitions, the restricted group, the owner's sections.
    assert!(refused > 300 && unread > 300, "{refused} refused, {unread} unread");
    println!(
        "of {} changes, {refused} are refused, {unread} are in parts this key does not read",
        refused + unread
    );
}

/// The sections a file is made of, as the owner's check counts them.
fn sections(bytes: &[u8], owner: &str) -> usize {
    opened(bytes, OpenOptions::key(owner)).unwrap().verify().unwrap().sections
}

/// Many partitions and many keys: above 64 partitions the table lists them in a section of its own (spec 6.3), and
/// the key slots fill several pages (spec 7.6.4). The partition column is an `int`, some rows have none, and a
/// partition's rows come in two runs: each run is chunks of its own, and the partition has them all.
#[test]
fn many_partitions_and_many_keys() {
    let columns = [
        column("tenant", Type::Int, true),
        column("n", Type::Int, false),
        column("note", Type::String, true),
        column("cost", Type::Decimal, true),
    ];
    let rows_of = |partitions: i64| -> Vec<Vec<Value>> {
        let row = |tenant: Option<i64>, n: i64| {
            vec![
                tenant.map_or(Value::Null, Value::Int),
                Value::Int(n),
                text(&format!("note {n}")),
                Value::Decimal(format!("{n}.50")),
            ]
        };
        let mut rows: Vec<Vec<Value>> = (0..partitions * 3).map(|n| row(Some(n / 3 - 2), n)).collect();
        // Tenant -2 again, then rows of no tenant, then tenant 7 again (when there is one).
        rows.extend((0..5).map(|n| row(Some(-2), 10_000 + n)));
        rows.extend((0..4).map(|n| row(None, 20_000 + n)));
        rows.extend((0..2).map(|n| row(Some(7), 30_000 + n)));
        rows
    };
    let owner = jazmin::generate_key().unwrap();
    let options = |grants: Vec<Grant>| WriteOptions {
        chunk_rows: 2,
        key: Some(owner.clone()),
        indexes: vec![index("n", "sorted")],
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("tenant".into()),
            column_groups: vec![group("money", &["cost"])],
            grants,
        }),
        ..WriteOptions::default()
    };

    // 300 tenants (and the rows of none): each of 150 keys has two tenants, every second key without the costs.
    let rows = rows_of(300);
    let keys: Vec<String> = (0..150).map(|_| jazmin::generate_access_key(&owner).unwrap()).collect();
    let tenants = |k: usize| [(k as i64 * 2 - 2).to_string(), (k as i64 * 2 - 1).to_string()];
    let mut grants: Vec<Grant> = keys
        .iter()
        .enumerate()
        .map(|(k, key)| grant(key, Granted::Named(tenants(k).to_vec()), if k % 2 == 0 { Granted::All } else { named(&["*"]) }))
        .collect();
    let (no_tenant, everything) = (jazmin::generate_access_key(&owner).unwrap(), jazmin::generate_access_key(&owner).unwrap());
    grants.push(grant(&no_tenant, named(&[""]), Granted::All));
    grants.push(grant(&everything, Granted::All, Granted::All));
    let bytes = write(&columns, &rows, &options(grants));
    // A key of all 301 partitions has a slot of about 25 KB; the others fill pages of about 16 KiB.
    let pages = key_slot_pages(&bytes);
    assert!((4..=10).contains(&pages), "{pages} key-slot pages");

    let reader = opened(&bytes, OpenOptions::key(owner.clone())).unwrap();
    assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Signature);
    let table = reader.table(None).unwrap();
    assert_eq!(table.rows(&Query::default()).unwrap().rows, rows);
    assert_eq!(ids(&table, r#"{"n":{"gte":10000}}"#).len(), 11);
    assert_eq!(table.rows(&query(r#"{"n":451}"#)).unwrap().rows, [rows[451].clone()]);
    assert_eq!(table.rows(&query(r#"{"tenant":-2}"#)).unwrap().rows.len(), 8);
    for (k, key) in keys.iter().enumerate() {
        let reader = opened(&bytes, OpenOptions::key(key.clone())).unwrap_or_else(|error| panic!("key {k}: {error}"));
        let part = reader.table(None).unwrap();
        let keep: &[usize] = if k % 2 == 0 { &[0, 1, 2, 3] } else { &[0, 1, 2] };
        let names = tenants(k);
        let expected = granted_rows(&rows, 0, &[names[0].as_str(), names[1].as_str()], keep);
        // Tenant -2 has 8 rows and tenant 7 has 5; the others 3.
        assert_eq!(expected.len(), [11, 6, 6, 6, 8].get(k).copied().unwrap_or(6), "key {k}");
        assert_eq!(part.rows(&Query::default()).unwrap().rows, expected, "key {k}");
        assert_eq!(part.columns().len(), keep.len(), "key {k}");
    }
    let part = opened(&bytes, OpenOptions::key(no_tenant)).unwrap().table(None).unwrap();
    assert_eq!(part.rows(&Query::default()).unwrap().rows, rows[905..909]);
    let part = opened(&bytes, OpenOptions::key(everything)).unwrap().table(None).unwrap();
    assert_eq!(part.rows(&Query::default()).unwrap().rows, rows);
    let stranger = jazmin::generate_access_key(&owner).unwrap();
    assert!(matches!(opened(&bytes, OpenOptions::key(stranger)), Err(Error::Key(_))));

    // 64 partitions are listed in the header; one more, and they are in a section of their own: a partition is its
    // directory, a statistics block and a chunk part for each of the two column groups, for each of its two
    // chunks here, and the 65th brings one section more than that.
    let counted: Vec<usize> = [61i64, 62, 63, 64]
        .iter()
        .map(|partitions| {
            // With the rows of tenant -2 and 7 again and of none: `partitions` + 1 partitions.
            let rows = rows_of(*partitions);
            let bytes = write(&columns, &rows, &options(Vec::new()));
            let table = opened(&bytes, OpenOptions::key(owner.clone())).unwrap().table(None).unwrap();
            assert_eq!(table.rows(&Query::default()).unwrap().rows, rows, "{partitions}");
            sections(&bytes, &owner)
        })
        .collect();
    // A tenant more is 3 rows: two chunks (4 parts), its directory and 2 statistics blocks: 7 sections. (The index
    // of 3 more numbers stays one page.)
    assert_eq!(counted[1] - counted[0], 7, "{counted:?}");
    assert_eq!(counted[2] - counted[1], 7, "{counted:?}");
    assert_eq!(counted[3] - counted[2], 8, "{counted:?}: the 65th partition brings the partition table");
}

/// Several tables in a shared file: a partition's name and a column group's name are of every table (spec 7.6.2),
/// each table has its own partition column and column groups, and the owner has each table's indexes. A table
/// with no partition column is one partition, `*`; a table that was never started is there, with no rows.
#[test]
fn several_tables_share_the_names_of_partitions_and_column_groups() {
    let (mut tables, rows, metadata) = tables_fixture();
    // people: by country, balance and blob restricted. countries: by country, its count restricted too.
    tables[0].partition_by = Some("country".into());
    tables[0].column_groups = vec![group("pii", &["balance", "blob"])];
    tables[1].partition_by = Some("country".into());
    tables[1].column_groups = vec![group("counts", &[tables[1].columns[1].name.as_str()])];
    let notes = WriteTable {
        masks: Vec::new(),
        name: "notes".into(),
        columns: vec![
            column("at", Type::Int, false),
            column("note", Type::String, true),
            column("cost", Type::Float, true),
        ],
        indexes: vec![index("note", "trigram")],
        sorted_by: vec!["at".into()],
        column_groups: vec![group("pii", &["cost"])],
        ..WriteTable::default()
    };
    let empty = WriteTable {
        masks: Vec::new(),
        name: "empty".into(),
        columns: vec![column("x", Type::Float, true), column("y", Type::String, true)],
        indexes: vec![index("x", "sorted")],
        partition_by: Some("y".into()),
        column_groups: vec![group("pii", &["x"])],
        ..WriteTable::default()
    };
    tables.push(notes);
    tables.push(empty);
    let note_rows: Vec<Vec<Value>> = (0..300)
        .map(|i| vec![Value::Int(i), text(&format!("note number {i}")), Value::Float(i as f64)])
        .collect();
    let owner = jazmin::generate_key().unwrap();
    let key = || jazmin::generate_access_key(&owner).unwrap();
    let (bob, whole, counter) = (key(), key(), key());
    let options = WriteOptions {
        chunk_rows: 64,
        metadata: Some(metadata),
        key: Some(owner.clone()),
        access: Some(Access {
            masks: Vec::new(),
            grants: vec![
                grant(&bob, named(&["ZA"]), named(&["*", "counts"])),
                // The partition of a table with no partition column is named `*`.
                grant(&whole, named(&["*"]), Granted::All),
                grant(&counter, Granted::All, named(&["counts"])),
            ],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let mut writer = Writer::with_tables(Vec::new(), tables.clone(), &options).unwrap();
    // The tables in another order than they were declared in.
    for row in &rows[0] {
        writer.write_row(row.clone()).unwrap();
    }
    writer.start_table("notes").unwrap();
    for row in &note_rows {
        writer.write_row(row.clone()).unwrap();
    }
    writer.start_table("countries").unwrap();
    for row in &rows[1] {
        writer.write_row(row.clone()).unwrap();
    }
    let bytes = writer.finish().unwrap();

    let reader = opened(&bytes, OpenOptions::key(owner.clone())).unwrap();
    assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Signature);
    assert_eq!(reader.tables(), ["people", "countries", "notes", "empty"]);
    for (t, name) in ["people", "countries"].into_iter().enumerate() {
        let table = reader.table(Some(name)).unwrap();
        assert_eq!(table.columns(), tables[t].columns, "{name}");
        // (A sorted index on the first column of the sort order is not written: readers do not use one.)
        assert_eq!(table.indexes(), if t == 0 { tables[t].indexes.clone() } else { Vec::new() }, "{name}");
        assert_eq!(table.sorted_by(), tables[t].sorted_by, "{name}");
        assert_eq!(table.rows(&Query::default()).unwrap().rows, rows[t], "{name}");
    }
    let people = reader.table(Some("people")).unwrap();
    assert_eq!(ids(&people, r#"{"name":{"contains":"son 49"}}"#).len(), 10);
    assert_eq!(ids(&people, r#"{"id":{"gte":495}}"#).len(), 5);
    let notes = reader.table(Some("notes")).unwrap();
    assert_eq!(notes.rows(&Query::default()).unwrap().rows, note_rows);
    assert_eq!(notes.indexes(), [index("note", "trigram")]);
    assert_eq!(notes.sorted_by(), ["at"]);
    assert_eq!(ids(&notes, r#"{"note":{"contains":"number 29"}}"#).len(), 11);
    let empty = reader.table(Some("empty")).unwrap();
    assert_eq!(empty.columns(), tables[3].columns);
    assert_eq!(empty.indexes(), [index("x", "sorted")]);
    assert!(empty.rows(&Query::default()).unwrap().rows.is_empty());

    // Bob: the rows of ZA in both tables that have it, with the default group and the counts; nothing of notes.
    let reader = opened(&bytes, OpenOptions::key(bob)).unwrap();
    assert_eq!(reader.tables(), ["people", "countries", "notes", "empty"]);
    let table = reader.table(Some("people")).unwrap();
    assert_eq!(
        table.rows(&Query::default()).unwrap().rows,
        granted_rows(&rows[0], 2, &["ZA"], &[0, 1, 2, 3, 5, 6, 8])
    );
    let table = reader.table(Some("countries")).unwrap();
    assert_eq!(table.columns(), tables[1].columns);
    let za = granted_rows(&rows[1], 0, &["ZA"], &[0, 1, 2]);
    assert_eq!((za.len(), table.rows(&Query::default()).unwrap().rows), (1, za));
    let table = reader.table(Some("notes")).unwrap();
    assert_eq!(table.columns(), &tables[2].columns[..2]);
    assert!(table.rows(&Query::default()).unwrap().rows.is_empty());
    assert_eq!(reader.table(Some("empty")).unwrap().columns(), &tables[3].columns[1..]);

    // The key of the partition `*`: the notes whole, and no row of the tables that are divided by country.
    let reader = opened(&bytes, OpenOptions::key(whole)).unwrap();
    assert_eq!(reader.table(Some("notes")).unwrap().rows(&Query::default()).unwrap().rows, note_rows);
    assert!(reader.table(Some("people")).unwrap().rows(&Query::default()).unwrap().rows.is_empty());
    assert!(reader.table(Some("countries")).unwrap().rows(&Query::default()).unwrap().rows.is_empty());

    // The key of the counts only: that column of every country, and no column of the other tables.
    let reader = opened(&bytes, OpenOptions::key(counter)).unwrap();
    let table = reader.table(Some("countries")).unwrap();
    assert_eq!(table.columns(), &tables[1].columns[1..2]);
    assert_eq!(
        table.rows(&Query::default()).unwrap().rows,
        granted_rows(&rows[1], 0, &["ZA", "NA", "BW", "ZW", "Côte d’Ivoire", ""], &[1])
    );
    let table = reader.table(Some("people")).unwrap();
    assert!(table.columns().is_empty() && table.rows(&Query::default()).unwrap().rows.is_empty());
}

/// Lists and objects in a restricted column group (spec 5.4, 7.6.5): their definitions are in the group's own
/// section, and their values in its chunk parts, for the keys that were given the group.
#[test]
fn nested_columns_in_a_restricted_column_group() {
    let columns = [
        column("id", Type::Int, false),
        list("tags", column("item", Type::String, true), true),
        column("team", Type::String, false),
        object(
            "home",
            vec![
                column("city", Type::String, true),
                list("floors", column("item", Type::Int, false), true),
                object("at", vec![column("x", Type::Float, true)], true),
            ],
            true,
        ),
    ];
    let rows: Vec<Vec<Value>> = (0..200)
        .map(|i| {
            vec![
                Value::Int(i),
                if i % 5 == 0 {
                    Value::Null
                } else {
                    Value::List((0..i % 4).map(|t| if t == 2 { Value::Null } else { text(&format!("t{t}")) }).collect())
                },
                text(["red", "blue"][(i / 50 % 2) as usize]),
                if i % 6 == 0 {
                    Value::Null
                } else {
                    Value::Object(vec![
                        text(&format!("city {}", i % 9)),
                        Value::List((0..i % 3).map(Value::Int).collect()),
                        if i % 4 == 0 {
                            Value::Null
                        } else {
                            Value::Object(vec![Value::Float(i as f64 / 8.0)])
                        },
                    ])
                },
            ]
        })
        .collect();
    let owner = jazmin::generate_key().unwrap();
    let (with, without) = (jazmin::generate_access_key(&owner).unwrap(), jazmin::generate_access_key(&owner).unwrap());
    let options = WriteOptions {
        chunk_rows: 30,
        key: Some(owner.clone()),
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("team".into()),
            column_groups: vec![group("nested", &["home", "tags"])],
            grants: vec![grant(&with, named(&["blue"]), Granted::All), grant(&without, named(&["red"]), named(&["*"]))],
        }),
        ..WriteOptions::default()
    };
    let bytes = write(&columns, &rows, &options);
    let reader = opened(&bytes, OpenOptions::key(owner)).unwrap();
    assert_eq!(reader.reader_features(), ["nested-columns"]);
    reader.verify().unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!(table.columns(), columns);
    assert_eq!(table.rows(&Query::default()).unwrap().rows, rows);
    assert_eq!(table.rows(&query(r#"{"id":{"gte":100,"lt":103}}"#)).unwrap().rows, rows[100..103]);

    let reader = opened(&bytes, OpenOptions::key(with)).unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!(table.columns(), columns);
    assert_eq!(table.rows(&Query::default()).unwrap().rows, granted_rows(&rows, 2, &["blue"], &[0, 1, 2, 3]));
    let reader = opened(&bytes, OpenOptions::key(without)).unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!(table.columns(), [columns[0].clone(), columns[2].clone()]);
    assert_eq!(table.rows(&Query::default()).unwrap().rows, granted_rows(&rows, 2, &["red"], &[0, 2]));
}

/// A shared file with no rows, and one with no grants: files that their owner reads.
#[test]
fn a_shared_file_with_no_rows_or_no_grants() {
    let columns = [column("id", Type::Int, false), column("part", Type::String, true)];
    let owner = jazmin::generate_key().unwrap();
    let holder = jazmin::generate_access_key(&owner).unwrap();
    let options = |grants: Vec<Grant>| WriteOptions {
        key: Some(owner.clone()),
        indexes: vec![index("id", "sorted")],
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("part".into()),
            column_groups: vec![group("all", &["id"])],
            grants,
        }),
        ..WriteOptions::default()
    };
    let bytes = write(&columns, &[], &options(vec![grant(&holder, Granted::All, Granted::All)]));
    for key in [&owner, &holder] {
        let reader = opened(&bytes, OpenOptions::key(key.clone())).unwrap();
        let table = reader.table(None).unwrap();
        assert_eq!(table.columns(), columns);
        assert_eq!(table.row_count(), 0);
        assert!(table.rows(&Query::default()).unwrap().rows.is_empty());
    }
    let reader = opened(&bytes, OpenOptions::key(owner.clone())).unwrap();
    reader.verify().unwrap();
    assert_eq!(reader.table(None).unwrap().indexes(), [index("id", "sorted")]);

    let rows: Vec<Vec<Value>> = (0..10).map(|i| vec![Value::Int(i), text("p")]).collect();
    let bytes = write(&columns, &rows, &options(Vec::new()));
    let reader = opened(&bytes, OpenOptions::key(owner.clone())).unwrap();
    reader.verify().unwrap();
    assert_eq!(reader.table(None).unwrap().rows(&Query::default()).unwrap().rows, rows);
    assert!(matches!(opened(&bytes, OpenOptions::key(holder)), Err(Error::Key(_))));
    assert_eq!(key_slot_pages(&bytes), 1);
}

/// What cannot be a shared file is refused before anything is written, and says what is wrong.
#[test]
fn a_shared_file_that_cannot_be_written_is_refused_and_says_why() {
    let columns = vec![
        column("id", Type::Int, false),
        column("part", Type::String, true),
        column("score", Type::Float, true),
        column("note", Type::String, true),
    ];
    let owner = test_secret("key");
    let (bob, sally) = (test_secret("bob"), test_secret("sally"));
    let base = || Access {
        masks: Vec::new(),
        partition_by: Some("part".into()),
        column_groups: vec![group("pii", &["note"])],
        grants: vec![grant(&bob, named(&["a"]), named(&["*", "pii"])), grant(&sally, Granted::All, Granted::All)],
    };
    let options = |access: Access| WriteOptions {
        key: Some(owner.clone()),
        access: Some(access),
        ..WriteOptions::default()
    };
    assert!(Writer::new(Vec::new(), columns.clone(), &options(base())).is_ok());
    let refused = |options: WriteOptions, what: &str| match Writer::new(Vec::new(), columns.clone(), &options) {
        Ok(_) => panic!("{what}: taken"),
        Err(Error::Validation(message)) => assert_eq!(message, what),
        Err(other) => panic!("{what}: a {} error: {other}", other.kind()),
    };
    let needs_owner = "An access-controlled file needs the owner's master key (jzk1-...) as `key`";

    // The key: the owner's master key, and never a password.
    refused(WriteOptions { key: None, ..options(base()) }, needs_owner);
    let with_password = WriteOptions {
        key: None,
        password: Some("jazmin-interop".into()),
        ..options(base())
    };
    refused(with_password, needs_owner);
    let both = WriteOptions {
        password: Some("jazmin-interop".into()),
        ..options(base())
    };
    refused(both, "Give a key or a password, not both");
    refused(
        WriteOptions {
            key: Some(bob.clone()),
            ..options(base())
        },
        needs_owner,
    );
    for wrong in ["", "jzk1-", "secret", &owner[..owner.len() - 1]] {
        let error = error_of(
            Writer::new(
                Vec::new(),
                columns.clone(),
                &WriteOptions {
                    key: Some(wrong.into()),
                    ..options(base())
                },
            ),
            wrong,
        );
        assert!(matches!(error, Error::Key(_)), "{wrong:?}: {error}");
    }

    // The partition column.
    let partition_by = |name: &str| Access {
        masks: Vec::new(),
        partition_by: Some(name.into()),
        ..base()
    };
    refused(options(partition_by("nope")), "partition_by: unknown column 'nope'");
    refused(options(partition_by("score")), "partition_by must be a string or int column");
    refused(
        options(partition_by("note")),
        "The partition column 'note' must stay in the default column group",
    );
    assert!(Writer::new(Vec::new(), columns.clone(), &options(partition_by("id"))).is_ok());

    // The column groups.
    let groups = |column_groups: Vec<ColumnGroup>| Access {
        masks: Vec::new(),
        column_groups,
        grants: Vec::new(),
        ..base()
    };
    let long = "g".repeat(65);
    for name in ["*", "", "two words", "a/b", "é", "pii\n", "\n", long.as_str()] {
        refused(options(groups(vec![group(name, &["note"])])), &format!("Invalid column group name '{name}'"));
    }
    for name in ["A-z_0.9", &long[..64]] {
        assert!(
            Writer::new(Vec::new(), columns.clone(), &options(groups(vec![group(name, &["note"])]))).is_ok(),
            "{name}"
        );
    }
    refused(options(groups(vec![group("pii", &[])])), "Column group 'pii' needs at least one column");
    refused(
        options(groups(vec![group("pii", &["note", "nope"])])),
        "Column group 'pii': unknown column 'nope'",
    );
    refused(
        options(groups(vec![group("pii", &["note"]), group("more", &["score", "note"])])),
        "Column 'note' is in two column groups",
    );
    refused(options(groups(vec![group("pii", &["note", "note"])])), "Column 'note' is in two column groups");
    refused(
        options(groups(vec![group("pii", &["note"]), group("pii", &["score"])])),
        "Column group 'pii' is there twice",
    );
    let sorted = WriteOptions {
        sorted_by: vec!["id".into(), "score".into()],
        ..options(groups(vec![group("pii", &["score"])]))
    };
    refused(sorted, "The sorted_by column 'score' must stay in the default column group");
    // Every column in a named group: the table has no default group, and so no partition column.
    refused(
        options(groups(vec![group("a", &["id", "part"]), group("b", &["score", "note"])])),
        "The partition column 'part' must stay in the default column group",
    );
    let no_default = Access {
        masks: Vec::new(),
        partition_by: None,
        ..groups(vec![group("a", &["id", "part"]), group("b", &["score", "note"])])
    };
    assert!(Writer::new(Vec::new(), columns.clone(), &options(no_default.clone())).is_ok());

    // The grants.
    let grants = |grants: Vec<Grant>| Access { grants, ..base() };
    refused(
        options(grants(vec![grant(&bob, Granted::All, named(&["*", "nope"]))])),
        "grant 0: unknown column group 'nope'",
    );
    // A table with no default group has no group `*` to grant.
    let named_default = Access {
        masks: Vec::new(),
        grants: vec![grant(&sally, Granted::All, Granted::All), grant(&bob, Granted::All, named(&["*"]))],
        ..no_default
    };
    refused(options(named_default), "grant 1: unknown column group '*'");
    refused(
        options(grants(vec![
            grant(&sally, Granted::All, Granted::All),
            grant(&owner, Granted::All, Granted::All),
        ])),
        "grant 1: key must be an access key (jza1-...)",
    );
    let twice = options(grants(vec![
        grant(&bob, named(&["a"]), Granted::All),
        grant(&sally, Granted::All, Granted::All),
        grant(&bob, named(&["b"]), Granted::All),
    ]));
    match Writer::new(Vec::new(), columns.clone(), &twice) {
        Err(Error::Validation(message)) => {
            assert!(
                message.starts_with("The same access key is granted twice (") && message.len() == 55,
                "{message}"
            );
        }
        other => panic!("{:?}", other.map(|_| ())),
    }
    // A key that another owner issued (spec 7.6.7), and text that is no key.
    let foreign = jazmin::generate_access_key(&jazmin::generate_key().unwrap()).unwrap();
    match Writer::new(Vec::new(), columns.clone(), &options(grants(vec![grant(&foreign, Granted::All, Granted::All)]))) {
        Err(Error::Validation(message)) => {
            assert!(
                message.starts_with("Access key ") && message.ends_with(" was issued by a different owner key"),
                "{message}"
            );
            assert_eq!(message.len(), 11 + 16 + 36, "{message}");
        }
        other => panic!("{:?}", other.map(|_| ())),
    }
    let mistyped = bob.replace("jza1-", "jza1-A");
    for wrong in [mistyped.as_str(), "jza1-", "", "bob"] {
        let error = error_of(
            Writer::new(Vec::new(), columns.clone(), &options(grants(vec![grant(wrong, Granted::All, Granted::All)]))),
            wrong,
        );
        assert!(matches!(&error, Error::Key(message) if message.starts_with("grant 0: ")), "{wrong:?}: {error}");
    }

    // Several tables: the partition column and the column groups are each table's, and what is wrong names its table.
    let table = |name: &str, partition_by: Option<&str>, column_groups: Vec<ColumnGroup>| WriteTable {
        masks: Vec::new(),
        name: name.into(),
        columns: columns.clone(),
        partition_by: partition_by.map(str::to_owned),
        column_groups,
        ..WriteTable::default()
    };
    let with_tables = |tables: Vec<WriteTable>, options: &WriteOptions, what: &str| match Writer::with_tables(Vec::new(), tables, options) {
        Ok(_) => panic!("{what}: taken"),
        Err(Error::Validation(message)) => assert_eq!(message, what),
        Err(other) => panic!("{what}: a {} error: {other}", other.kind()),
    };
    let file = options(Access {
        masks: Vec::new(),
        grants: vec![grant(&bob, named(&["a"]), named(&["*", "pii"]))],
        ..Access::default()
    });
    let good = vec![table("one", Some("part"), vec![group("pii", &["note"])]), table("two", None, Vec::new())];
    assert!(Writer::with_tables(Vec::new(), good.clone(), &file).is_ok());
    with_tables(good.clone(), &options(base()), "With tables, give partition_by and column_groups in each table");
    with_tables(
        vec![table("one", None, Vec::new()), table("two", Some("score"), Vec::new())],
        &file,
        "Table 'two': partition_by must be a string or int column",
    );
    with_tables(
        vec![table("one", None, vec![group("other", &["note"])]), table("two", None, Vec::new())],
        &file,
        "grant 0: unknown column group 'pii'",
    );
    // Without `access` the file is not shared: a table cannot be divided.
    let plain = WriteOptions::default();
    with_tables(
        good.clone(),
        &plain,
        "Table 'one': partition_by and column_groups need an access-controlled file (the access option)",
    );
    with_tables(
        vec![table("one", None, Vec::new()), table("two", Some("part"), Vec::new())],
        &WriteOptions {
            key: Some(owner.clone()),
            ..WriteOptions::default()
        },
        "Table 'two': partition_by and column_groups need an access-controlled file (the access option)",
    );

    // What is printed of the options shows no key.
    let shown = format!("{:?}", options(base()));
    assert!(
        !shown.contains(&owner[5..]) && !shown.contains(&bob[5..]) && !shown.contains(&sally[5..]),
        "{shown}"
    );
    assert!(shown.contains("pii") && shown.contains("(not shown)"), "{shown}");
}

/// Two files written with one owner key and the same rows and grants share no id, no salt and no secret (spec
/// 7.6.7): what a key was given in one opens nothing in the other, and no section is the same bytes.
#[test]
fn two_shared_files_of_one_owner_share_nothing() {
    let (one, rows, owner, holder) = small_shared_file();
    let (two, ..) = small_shared_file();
    assert_ne!(one[8..24], two[8..24]);
    assert_ne!(one[24..56], two[24..56]);
    // The same owner key and access key, written twice: no run of 16 bytes of the one is in the other.
    let columns = [column("id", Type::Int, false), column("part", Type::String, true)];
    let small: Vec<Vec<Value>> = (0..8).map(|i| vec![Value::Int(i), text("p")]).collect();
    let options = WriteOptions {
        key: Some(owner.clone()),
        codec: Codec::None,
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("part".into()),
            grants: vec![grant(&holder, Granted::All, Granted::All)],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let (first, second) = (write(&columns, &small, &options), write(&columns, &small, &options));
    assert_eq!(first.len(), second.len());
    // What is encrypted: everything before the key-slot pages, and the header after them. (The key slots are found
    // by ids that are a key's in every file, and the signature section shows the owner's public key.)
    let parts = |bytes: &[u8]| {
        let trailer = &bytes[bytes.len() - 44..];
        let at = |field: usize| u64::from_le_bytes(trailer[field..field + 8].try_into().unwrap()) as usize;
        let length = |field: usize| u32::from_le_bytes(trailer[field..field + 4].try_into().unwrap()) as usize;
        let (list, signature) = (at(12), at(24));
        let first_page = u64::from_le_bytes(bytes[list + 28..list + 36].try_into().unwrap()) as usize;
        assert_eq!(at(0), list + length(20), "the header follows the key-slot list");
        (64..first_page, first_page..list, at(0)..signature, signature + 16..signature + 16 + 65)
    };
    let (data, slots, header, public) = parts(&first);
    assert_eq!(parts(&second), (data.clone(), slots.clone(), header.clone(), public.clone()));
    assert_eq!(first[public.clone()], second[public]);
    assert_ne!(first[slots.clone()], second[slots.clone()]);
    // The sealed bundles differ too: the slots' table, which is the same, is 4 + 2 x 16 bytes.
    assert!(
        first[slots.start + 16 + 36..slots.end]
            .iter()
            .zip(&second[slots.start + 16 + 36..slots.end])
            .filter(|(a, b)| a == b)
            .count()
            < 16
    );
    let mut seen = std::collections::HashSet::new();
    for region in [data.clone(), header.clone()] {
        for at in region.start..region.end - 16 {
            seen.insert(&first[at..at + 16]);
        }
    }
    let shared = [data, header]
        .into_iter()
        .flat_map(|region| region.start..region.end - 16)
        .filter(|at| seen.contains(&second[*at..*at + 16]))
        .count();
    assert_eq!(shared, 0);
    for bytes in [&first, &second] {
        for key in [&owner, &holder] {
            let table = opened(bytes, OpenOptions::key(key.clone())).unwrap().table(None).unwrap();
            assert_eq!(table.rows(&Query::default()).unwrap().rows, small);
        }
    }
    assert_eq!(rows.len(), 40);
}

/// `spec/fixtures/rust-access.jzm`: the shared dataset as `js-access.jzm` has it (divided by country, with the
/// balance and the blob in the column group `pii`), written by this writer with the published test keys of
/// `keys.json` and the grants of that file that neither expire nor need a key service: Bob's and Sally's. The
/// JavaScript and .NET libraries read it in their own tests. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_shared_fixture_that_the_other_libraries_read() {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(source.metadata().clone()),
            indexes: table.indexes(),
            key: Some(test_secret("key")),
            access: Some(Access {
                masks: Vec::new(),
                partition_by: Some("country".into()),
                column_groups: vec![group("pii", &["balance", "blob"])],
                grants: vec![
                    Grant {
                        label: Some("Bob".into()),
                        ..grant(&test_secret("bob"), named(&["ZA"]), named(&["*"]))
                    },
                    Grant {
                        label: Some("Sally".into()),
                        ..grant(&test_secret("sally"), named(&["BW", "NA"]), Granted::All)
                    },
                    // Carol's key is an online key that expires, and Erin's expires (spec 7.7).
                    Grant {
                        label: Some("Carol".into()),
                        expires: Some(FIXTURE_EXPIRY),
                        unlock_token: Some(CAROL_TOKEN.into()),
                        ..grant(&test_secret("carol"), Granted::All, named(&["*"]))
                    },
                    Grant {
                        label: Some("Erin".into()),
                        expires: Some(FIXTURE_EXPIRY),
                        ..grant(&test_secret("erin"), Granted::All, named(&["*"]))
                    },
                ],
            }),
            ..WriteOptions::default()
        };
        std::fs::write(fixture("rust-access.jzm"), write(table.columns(), &rows, &options)).unwrap();
    }
    let bytes = std::fs::read(fixture("rust-access.jzm")).unwrap();
    let other = std::fs::read(fixture("js-access.jzm")).unwrap();
    // Each key reads what it reads of the JavaScript writer's file.
    // Carol's key needs the unlock token of each file: this file's is the one it was written with, and the
    // JavaScript writer's is in the suite's list of tokens.
    let tokens = Json::parse(&std::fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let theirs = tokens.get("js-access.jzm").and_then(|file| file.get("carol")).and_then(Json::as_str).unwrap();
    let with = |name: &str, token: &str| OpenOptions {
        unlock_token: (name == "carol").then(|| token.to_owned()),
        ..OpenOptions::key(test_secret(name))
    };
    for name in ["key", "bob", "sally", "carol", "erin"] {
        let reader = opened(&bytes, with(name, CAROL_TOKEN)).unwrap_or_else(|error| panic!("{name}: {error}"));
        let expected = opened(&other, with(name, theirs)).unwrap();
        assert_eq!(reader.metadata(), expected.metadata(), "{name}");
        let (written, theirs) = (reader.table(None).unwrap(), expected.table(None).unwrap());
        assert_eq!(written.columns(), theirs.columns(), "{name}");
        assert_eq!(written.indexes(), theirs.indexes(), "{name}");
        assert_eq!(written.row_count(), theirs.row_count(), "{name}");
        assert_eq!(written.rows(&Query::default()).unwrap(), theirs.rows(&Query::default()).unwrap(), "{name}");
        for row in 0..500 {
            match (written.get(row), theirs.get(row)) {
                (Ok(mine), Ok(other)) => assert_eq!(mine, other, "{name} row {row}"),
                (Err(Error::Key(_)), Err(Error::Key(_))) => {}
                (mine, other) => panic!("{name} row {row}: {:?} and {:?}", mine.map(|_| ()), other.map(|_| ())),
            }
        }
    }
    let owner = opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap();
    assert_eq!(owner.verify().unwrap().checked_by, CheckedBy::Signature);
    assert_eq!(owner.table(None).unwrap().rows(&Query::default()).unwrap().rows, rows);
    assert_eq!(owner.table(None).unwrap().indexes(), table.indexes());
    // Carol's key alone, and with the token of the other file, opens nothing; after 2099 neither key does.
    assert!(matches!(opened(&bytes, OpenOptions::key(test_secret("carol"))), Err(Error::UnlockRequired(_))));
    assert!(matches!(opened(&bytes, with("carol", theirs)), Err(Error::Key(_))));
    for name in ["carol", "erin"] {
        let late = OpenOptions {
            now: Some(FIXTURE_EXPIRY + 1),
            ..with(name, CAROL_TOKEN)
        };
        assert!(matches!(opened(&bytes, late), Err(Error::AccessExpired(_))), "{name}");
    }
}

const MINUTE: i64 = 60_000;

/// When the keys of Carol and Erin expire in the fixtures: 2099-01-01T00:00:00.000Z.
const FIXTURE_EXPIRY: i64 = 4_070_908_800_000;

/// The unlock token of Carol's key in `rust-access.jzm`. Made up for the fixture and published on purpose, as the
/// keys of `keys.json` are: the file is written again with it, so the token in the suite's list stays the file's.
const CAROL_TOKEN: &str = "jzu1-OM_mTEK-T4K7sleSKAlfMWdve9iPzyVqsbgkA7oWNL5MPGvZ";

/// A small shared file written at `created`, with what the test gives of each grant. Its rows, and the owner key.
fn limited_file(created: i64, grants: impl FnOnce(&str) -> Vec<Grant>) -> jazmin::Result<(Vec<u8>, Vec<Vec<Value>>, String)> {
    let columns = [
        column("id", Type::Int, false),
        column("part", Type::String, true),
        column("secret", Type::Float, true),
    ];
    let rows: Vec<Vec<Value>> = (0..24)
        .map(|i| vec![Value::Int(i), text(["a", "b", "c"][(i / 8) as usize]), Value::Float(f64::from(i as i32) / 4.0)])
        .collect();
    let owner = jazmin::generate_key().unwrap();
    let options = WriteOptions {
        chunk_rows: 4,
        created: Some(created),
        key: Some(owner.clone()),
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("part".into()),
            column_groups: vec![group("hidden", &["secret"])],
            grants: grants(&owner),
        }),
        ..WriteOptions::default()
    };
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, columns.to_vec(), &options)?;
    for row in &rows {
        writer.write_row(row.clone())?;
    }
    writer.finish()?;
    Ok((out, rows, owner))
}

fn opened_at(bytes: &[u8], key: &str, now: i64, unlock_token: Option<&str>) -> jazmin::Result<Reader> {
    let options = OpenOptions {
        now: Some(now),
        unlock_token: unlock_token.map(str::to_owned),
        ..OpenOptions::key(key)
    };
    opened(bytes, options)
}

fn all_rows(reader: &Reader) -> Vec<Vec<Value>> {
    reader.table(None).unwrap().rows(&Query::default()).unwrap().rows
}

/// A grant may expire (spec 7.7): its key opens the file until that time and not after, nor when the clock is more
/// than five minutes behind the time the file was written. The other keys and the owner are not limited by it.
#[test]
fn a_key_that_expires_opens_the_file_until_its_time() {
    let created = 1_800_000_000_000;
    let expires = created + 90 * 24 * 60 * MINUTE + 7;
    let (mut limited, mut lasting) = (String::new(), String::new());
    let (bytes, rows, owner) = limited_file(created, |owner| {
        limited = jazmin::generate_access_key(owner).unwrap();
        lasting = jazmin::generate_access_key(owner).unwrap();
        vec![
            Grant {
                expires: Some(expires),
                ..grant(&limited, named(&["b"]), named(&["*"]))
            },
            grant(&lasting, named(&["a"]), Granted::All),
        ]
    })
    .unwrap();
    let hers = granted_rows(&rows, 1, &["b"], &[0, 1]);
    for now in [created, created + 1, expires - 1, expires, created - 5 * MINUTE] {
        let reader = opened_at(&bytes, &limited, now, None).unwrap_or_else(|error| panic!("{now}: {error}"));
        assert_eq!(all_rows(&reader), hers, "{now}");
    }
    for now in [expires + 1, expires + 400 * 24 * 60 * MINUTE, created - 5 * MINUTE - 1, 0] {
        let error = error_of(opened_at(&bytes, &limited, now, None), "a key past its time");
        assert!(matches!(error, Error::AccessExpired(_)), "{now}: {error:?}");
    }
    // A key with no expiry and the owner open the file at any time.
    for now in [0, created, expires + 1] {
        assert_eq!(
            all_rows(&opened_at(&bytes, &lasting, now, None).unwrap()),
            granted_rows(&rows, 1, &["a"], &[0, 1, 2]),
            "{now}"
        );
        let reader = opened_at(&bytes, &owner, now, None).unwrap();
        assert_eq!(all_rows(&reader), rows, "{now}");
        assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Signature);
    }
    // The time is in the key's own slot, not beside it: an unlock token changes nothing for a key that is not online.
    let token = jazmin::generate_unlock_token().unwrap();
    assert_eq!(all_rows(&opened_at(&bytes, &limited, created, Some(&token)).unwrap()), hers);
    assert!(matches!(opened_at(&bytes, &limited, expires + 1, Some(&token)), Err(Error::AccessExpired(_))));
}

/// A grant whose time is not after the time the file is written is left out (spec 7.7): its key has no slot, as a
/// key that was never granted. One a millisecond later is kept.
#[test]
fn a_grant_that_has_expired_when_the_file_is_written_is_left_out() {
    let created = 1_800_000_000_000;
    let mut keys: Vec<String> = Vec::new();
    let (bytes, rows, owner) = limited_file(created, |owner| {
        keys = (0..5).map(|_| jazmin::generate_access_key(owner).unwrap()).collect();
        let token = jazmin::generate_unlock_token().unwrap();
        vec![
            Grant {
                expires: Some(created - 1),
                ..grant(&keys[0], Granted::All, Granted::All)
            },
            Grant {
                expires: Some(created),
                ..grant(&keys[1], Granted::All, Granted::All)
            },
            Grant {
                expires: Some(created + 1),
                ..grant(&keys[2], Granted::All, Granted::All)
            },
            Grant {
                expires: Some(created - 400 * 24 * 60 * MINUTE),
                unlock_token: Some(token),
                ..grant(&keys[3], Granted::All, Granted::All)
            },
            grant(&keys[4], Granted::All, Granted::All),
        ]
    })
    .unwrap();
    for at in [0, 1, 3] {
        let error = error_of(opened_at(&bytes, &keys[at], created, None), "a grant that had expired");
        assert!(matches!(error, Error::Key(_)), "{at}: {error:?}");
    }
    for at in [2, 4] {
        assert_eq!(all_rows(&opened_at(&bytes, &keys[at], created, None).unwrap()), rows, "{at}");
    }
    assert_eq!(
        opened_at(&bytes, &owner, created, None).unwrap().verify().unwrap().checked_by,
        CheckedBy::Signature
    );
    // Left out, a grant is still checked: a key of another owner is refused whenever it expires.
    let error = error_of(
        limited_file(created, |_| {
            let other = jazmin::generate_access_key(&jazmin::generate_key().unwrap()).unwrap();
            vec![Grant {
                expires: Some(created - 1),
                ..grant(&other, Granted::All, Granted::All)
            }]
        }),
        "another owner's key",
    );
    assert!(matches!(error, Error::Validation(_)), "{error:?}");
    // A time the readers could not read back, one outside the years 0 to 9999, is refused, and the grant is named.
    for wrong in [i64::MIN, i64::MAX, 8_640_000_000_000_001, 253_402_300_800_000, -62_167_219_200_001] {
        let error = error_of(
            limited_file(created, |owner| {
                vec![Grant {
                    expires: Some(wrong),
                    ..grant(&jazmin::generate_access_key(owner).unwrap(), Granted::All, Granted::All)
                }]
            }),
            "a time that is no date",
        );
        assert!(
            matches!(&error, Error::Validation(message) if message.starts_with("grant 0: ")),
            "{wrong}: {error:?}"
        );
    }
    // The last millisecond of the year 9999 is a time a key may expire at.
    let mut key = String::new();
    let (bytes, rows, _) = limited_file(created, |owner| {
        key = jazmin::generate_access_key(owner).unwrap();
        vec![Grant {
            expires: Some(253_402_300_799_999),
            ..grant(&key, Granted::All, Granted::All)
        }]
    })
    .unwrap();
    assert_eq!(all_rows(&opened_at(&bytes, &key, 253_402_300_799_999, None).unwrap()), rows);
    // With no grant left the file is its owner's alone.
    let mut key = String::new();
    let (bytes, rows, owner) = limited_file(created, |owner| {
        key = jazmin::generate_access_key(owner).unwrap();
        vec![Grant {
            expires: Some(created),
            ..grant(&key, Granted::All, Granted::All)
        }]
    })
    .unwrap();
    assert!(matches!(opened_at(&bytes, &key, created, None), Err(Error::Key(_))));
    assert_eq!(all_rows(&opened_at(&bytes, &owner, created, None).unwrap()), rows);
}

/// An online grant (spec 7.7): its key opens the file only with the grant's unlock token, which the owner keeps
/// and gives out. Another token is refused as a wrong key is.
#[test]
fn an_online_key_opens_the_file_with_its_unlock_token_only() {
    let created = 1_800_000_000_000;
    let expires = created + 60 * MINUTE;
    let tokens: Vec<String> = (0..3).map(|_| jazmin::generate_unlock_token().unwrap()).collect();
    assert!(tokens.iter().all(|token| token.starts_with("jzu1-") && token.len() == 53), "{tokens:?}");
    assert_ne!(tokens[0], tokens[1]);
    let mut keys: Vec<String> = Vec::new();
    let (bytes, rows, owner) = limited_file(created, |owner| {
        keys = (0..3).map(|_| jazmin::generate_access_key(owner).unwrap()).collect();
        vec![
            Grant {
                unlock_token: Some(tokens[0].clone()),
                ..grant(&keys[0], named(&["c"]), named(&["*"]))
            },
            Grant {
                unlock_token: Some(tokens[1].clone()),
                expires: Some(expires),
                ..grant(&keys[1], Granted::All, Granted::All)
            },
            grant(&keys[2], named(&["a"]), Granted::All),
        ]
    })
    .unwrap();
    // Without its token an online key is told that it needs one, and not what the file holds.
    for at in [0, 1] {
        let error = error_of(opened_at(&bytes, &keys[at], created, None), "an online key alone");
        assert!(matches!(error, Error::UnlockRequired(_)), "{at}: {error:?}");
    }
    assert_eq!(
        all_rows(&opened_at(&bytes, &keys[0], created, Some(&tokens[0])).unwrap()),
        granted_rows(&rows, 1, &["c"], &[0, 1])
    );
    assert_eq!(all_rows(&opened_at(&bytes, &keys[1], created, Some(&tokens[1])).unwrap()), rows);
    // Another grant's token, and a token of no grant, open nothing.
    for (at, token) in [(0, &tokens[1]), (1, &tokens[0]), (0, &tokens[2])] {
        let error = error_of(opened_at(&bytes, &keys[at], created, Some(token)), "another token");
        assert!(matches!(error, Error::Key(_)), "{at}: {error:?}");
    }
    // An online key that expires is refused after its time, token or no token.
    assert!(opened_at(&bytes, &keys[1], expires, Some(&tokens[1])).is_ok());
    assert!(matches!(
        opened_at(&bytes, &keys[1], expires + 1, Some(&tokens[1])),
        Err(Error::AccessExpired(_))
    ));
    // The key that is not online opens with no token and with any; the owner needs none.
    assert_eq!(
        all_rows(&opened_at(&bytes, &keys[2], created, None).unwrap()),
        granted_rows(&rows, 1, &["a"], &[0, 1, 2])
    );
    assert!(opened_at(&bytes, &keys[2], created, Some(&tokens[0])).is_ok());
    let reader = opened_at(&bytes, &owner, created, None).unwrap();
    assert_eq!(all_rows(&reader), rows);
    assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Signature);
    // The token is not in the file as it is given, nor are its bytes: the share is in the owner's directory only.
    assert!(!has(&bytes, tokens[0].as_bytes()) && !has(&bytes, &tokens[0].as_bytes()[5..40]));

    // What is not an unlock token is refused before a file is made, and the grant is named.
    let mistyped = format!("jzu1-{}{}", if tokens[0].as_bytes()[5] == b'A' { 'B' } else { 'A' }, &tokens[0][6..]);
    for (wrong, says) in [
        ("", "jzu1-"),
        ("secret", "jzu1-"),
        (keys[0].as_str(), "jzu1-"),
        (&tokens[0][..51], "length"),
        (mistyped.as_str(), "checksum"),
    ] {
        let error = error_of(
            limited_file(created, |owner| {
                vec![
                    grant(&jazmin::generate_access_key(owner).unwrap(), Granted::All, Granted::All),
                    Grant {
                        unlock_token: Some(wrong.to_owned()),
                        ..grant(&jazmin::generate_access_key(owner).unwrap(), Granted::All, Granted::All)
                    },
                ]
            }),
            wrong,
        );
        assert!(
            matches!(&error, Error::Key(message) if message.starts_with("grant 1: ") && message.contains(says)),
            "{wrong}: {error:?}"
        );
    }
}

/// The same grants written twice with the same unlock token: the token opens both files (spec 7.7: a share stays
/// the same when a file is written again), though the two share no salt and no slot bytes.
#[test]
fn an_unlock_token_given_again_opens_the_file_written_again() {
    let created = 1_800_000_000_000;
    let owner = jazmin::generate_key().unwrap();
    let key = jazmin::generate_access_key(&owner).unwrap();
    let token = jazmin::generate_unlock_token().unwrap();
    let columns = [column("id", Type::Int, false)];
    let rows: Vec<Vec<Value>> = (0..5).map(|i| vec![Value::Int(i)]).collect();
    let file = || {
        let options = WriteOptions {
            created: Some(created),
            key: Some(owner.clone()),
            access: Some(Access {
                masks: Vec::new(),
                grants: vec![Grant {
                    unlock_token: Some(token.clone()),
                    ..grant(&key, Granted::All, Granted::All)
                }],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        write(&columns, &rows, &options)
    };
    let (one, two) = (file(), file());
    assert_ne!(one[24..56], two[24..56]);
    for bytes in [&one, &two] {
        assert_eq!(all_rows(&opened_at(bytes, &key, created, Some(&token)).unwrap()), rows);
        assert!(matches!(opened_at(bytes, &key, created, None), Err(Error::UnlockRequired(_))));
    }
}

fn stored(path: &str) -> StoreFile {
    StoreFile {
        path: path.into(),
        ..StoreFile::default()
    }
}

/// 600,000 bytes that do not compress to nothing: three blocks of a stored file.
fn pattern() -> Vec<u8> {
    (0..600_000u32).map(|i| ((i * 31 + 7) & 255) as u8).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    // The reader gives a file's SHA-256 as it checked it: the tests compare what two files give.
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, vec![column("id", Type::Int, false)], &WriteOptions::default()).unwrap();
    writer.add_file(&stored("x"), bytes).unwrap();
    writer.finish().unwrap();
    Reader::open(out).unwrap().files().unwrap()[0].sha256.clone()
}

/// A file with embedded files (spec 6.8), in each kind of file that is not shared. The files given, with what
/// each should read as: path, type, bytes, actions.
/// What a stored file should read as: its path, type, bytes and actions.
type Expected = (String, String, Vec<u8>, String);

fn file_with_files(options: &WriteOptions) -> (Vec<u8>, Vec<Expected>) {
    let columns = vec![column("id", Type::Int, false), column("name", Type::String, true)];
    let mut out = Vec::new();
    let options = WriteOptions {
        chunk_rows: 8,
        package: Some(Package {
            entry: Some("index.html".into()),
            title: Some("A \"document\"".into()),
            ..Package::default()
        }),
        ..options.clone()
    };
    let mut writer = Writer::new(&mut out, columns, &options).unwrap();
    let big = pattern();
    writer.add_file(&stored("index.html"), b"<h1>Hello</h1>").unwrap();
    // Files may come between rows: a chunk being gathered is not disturbed.
    for i in 0..20 {
        writer.write_row(vec![Value::Int(i), text(&format!("name {i}"))]).unwrap();
        if i == 5 {
            writer.add_file(&stored("data/big.bin"), &big).unwrap();
        }
    }
    let actions = StoreFile {
        actions: vec![("save".into(), false), ("print".into(), true), ("list".into(), false)],
        media_type: Some("application/x-custom".into()),
        groups: vec!["b".into(), "a".into(), "b".into()],
        ..stored("data/copy.bin")
    };
    // The same bytes under another path are stored once; an empty file has no blocks.
    writer.add_file_from(&actions, &mut std::io::Cursor::new(big.clone())).unwrap();
    writer.add_file(&stored("empty.txt"), b"").unwrap();
    writer
        .add_file(&stored("img/Logo.SVG"), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        .unwrap();
    writer.add_file(&stored("no extension"), "caf\u{e9}".as_bytes()).unwrap();
    writer.finish().unwrap();
    let expected = vec![
        ("data/big.bin", "application/octet-stream", big.clone(), "{}"),
        ("data/copy.bin", "application/x-custom", big, r#"{"save":false,"print":true,"list":false}"#),
        ("empty.txt", "text/plain", Vec::new(), "{}"),
        ("img/Logo.SVG", "image/svg+xml", b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec(), "{}"),
        ("index.html", "text/html", b"<h1>Hello</h1>".to_vec(), "{}"),
        ("no extension", "application/octet-stream", "caf\u{e9}".as_bytes().to_vec(), "{}"),
    ];
    (
        out,
        expected
            .into_iter()
            .map(|(path, kind, bytes, actions)| (path.to_owned(), kind.to_owned(), bytes, actions.to_owned()))
            .collect(),
    )
}

/// Embedded files are read back as they were stored, from a file with no key, with a key and with a password: the
/// path, the type (given, or from the path's extension), the bytes whole and in part, and what viewers may do.
#[test]
fn embedded_files_are_read_back_as_they_were_stored() {
    let key = jazmin::generate_key().unwrap();
    let kinds = [
        (WriteOptions::default(), OpenOptions::default()),
        (
            WriteOptions {
                key: Some(key.clone()),
                ..WriteOptions::default()
            },
            OpenOptions::key(key.clone()),
        ),
        (
            WriteOptions {
                password: Some("files".into()),
                kdf_iterations: 1000,
                codec: Codec::None,
                ..WriteOptions::default()
            },
            OpenOptions::password("files"),
        ),
    ];
    for (n, (options, open)) in kinds.into_iter().enumerate() {
        let (bytes, expected) = file_with_files(&options);
        let reader = opened(&bytes, open).unwrap_or_else(|error| panic!("{n}: {error}"));
        let files = reader.files().unwrap();
        assert_eq!(
            files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(),
            expected.iter().map(|file| file.0.as_str()).collect::<Vec<_>>()
        );
        for (file, (path, kind, content, actions)) in files.iter().zip(&expected) {
            assert_eq!(&file.media_type, kind, "{n} {path}");
            assert_eq!(file.size, content.len() as u64, "{n} {path}");
            assert_eq!(file.sha256, sha256_hex(content), "{n} {path}");
            assert_eq!(file.actions.to_string(), *actions, "{n} {path}");
            assert_eq!(file.lock, None);
            assert_eq!(&reader.read_file(path).unwrap(), content, "{n} {path}");
        }
        // Part of a file of several blocks, across the end of a block.
        let big = &expected[0].2;
        assert_eq!(reader.read_file_range("data/big.bin", 262_100, Some(262_200)).unwrap(), big[262_100..262_200]);
        assert_eq!(reader.read_file_range("data/copy.bin", 599_990, None).unwrap(), big[599_990..]);
        assert_eq!(
            reader.package().unwrap().unwrap().to_string(),
            r#"{"entry":"index.html","title":"A \"document\""}"#
        );
        // The rows are untouched, and the whole file checks, every byte of it accounted for.
        assert_eq!(reader.table(None).unwrap().row_count(), 20);
        assert_eq!(all_rows(&reader)[19], vec![Value::Int(19), text("name 19")]);
        let verified = reader.verify().unwrap();
        assert_eq!(verified.unused_bytes, 0, "{n}");
        // The 600,000 bytes are in the file once, not twice.
        assert!(bytes.len() < 700_000, "{n}: {} bytes", bytes.len());
        // With a key nothing of a file is in the clear, nor a path.
        let clear = has(&bytes, b"<h1>Hello</h1>") || has(&bytes, b"index.html") || has(&bytes, &big[1000..1040]);
        assert_eq!(clear, n == 0, "{n}");
    }
}

/// A file with no embedded files has nothing of them: no member in its header, and with a key no secret for them.
#[test]
fn a_file_with_no_embedded_files_says_nothing_of_them() {
    let columns = [column("id", Type::Int, false)];
    for options in [
        WriteOptions::default(),
        WriteOptions {
            key: Some(jazmin::generate_key().unwrap()),
            ..WriteOptions::default()
        },
    ] {
        let bytes = write(&columns, &[vec![Value::Int(1)]], &options);
        let open = options.key.clone().map_or_else(OpenOptions::default, OpenOptions::key);
        let reader = opened(&bytes, open).unwrap();
        assert!(reader.files().unwrap().is_empty());
        assert_eq!(reader.package().unwrap(), None);
    }
    // Package settings alone make a file with settings and no files; an entry needs its file.
    let titled = WriteOptions {
        package: Some(Package {
            title: Some("Only a title".into()),
            ..Package::default()
        }),
        ..WriteOptions::default()
    };
    let reader = Reader::open(write(&columns, &[], &titled)).unwrap();
    assert!(reader.files().unwrap().is_empty());
    assert_eq!(reader.package().unwrap().unwrap().to_string(), r#"{"title":"Only a title"}"#);
    assert_eq!(reader.verify().unwrap().unused_bytes, 0);
}

/// Each stored content has a key of its own in a file with a key (spec 6.8): two files of the same bytes written
/// with one key share no block bytes, and the same bytes stored in two files are not the same bytes on disk.
#[test]
fn stored_contents_are_encrypted_each_with_a_key_of_its_own() {
    let key = jazmin::generate_key().unwrap();
    let options = WriteOptions {
        key: Some(key.clone()),
        codec: Codec::None,
        ..WriteOptions::default()
    };
    let file = || {
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, vec![column("id", Type::Int, false)], &options).unwrap();
        writer.add_file(&stored("a.bin"), &[7u8; 5000]).unwrap();
        writer.add_file(&stored("b.bin"), &[8u8; 5000]).unwrap();
        writer.finish().unwrap();
        out
    };
    let (one, two) = (file(), file());
    // A run of one byte would show in the clear, and two contents under one key and nonce would differ in one bit.
    for bytes in [&one, &two] {
        assert!(!has(bytes, &[7u8; 64]) && !has(bytes, &[8u8; 64]));
        let reader = opened(bytes, OpenOptions::key(key.clone())).unwrap();
        assert_eq!(reader.read_file("a.bin").unwrap(), [7u8; 5000]);
        assert_eq!(reader.read_file("b.bin").unwrap(), [8u8; 5000]);
        assert_eq!(reader.verify().unwrap().unused_bytes, 0);
    }
    // The two contents are the first sections of each file, after the preamble and a section's envelope: no 16
    // bytes of the one file's are anywhere in the other file.
    let shared_run = one[76..10_000].chunks(16).any(|run| has(&two, run));
    assert!(!shared_run, "two files of one key share 16 bytes of a stored file");
    // Another key does not open it, and with no key nothing is listed.
    assert!(matches!(opened(&one, OpenOptions::key(jazmin::generate_key().unwrap())), Err(Error::Key(_))));
}

/// A source that is read from: the file is read twice, once for its SHA-256 and once for its blocks, a block in
/// memory at a time. A source that changes between the two is refused, and the file cannot be finished.
#[test]
fn a_file_is_stored_from_a_source_that_is_read_twice() {
    struct Changing {
        inner: std::io::Cursor<Vec<u8>>,
        rewinds: u32,
        change_on: u32,
        change: &'static str,
    }
    impl std::io::Read for Changing {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            // Small reads: a block is filled over many of them.
            let n = buffer.len().min(70_001);
            self.inner.read(&mut buffer[..n])
        }
    }
    impl std::io::Seek for Changing {
        fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
            if to == std::io::SeekFrom::Start(0) {
                self.rewinds += 1;
                if self.rewinds == self.change_on {
                    match self.change {
                        "a byte" => self.inner.get_mut()[300_000] ^= 1,
                        "longer" => self.inner.get_mut().push(1),
                        "a block longer" => self.inner.get_mut().extend_from_slice(&[1u8; 262_144]),
                        "shorter" => self.inner.get_mut().truncate(599_999),
                        "a block shorter" => self.inner.get_mut().truncate(262_144),
                        _ => self.inner.get_mut().clear(),
                    }
                }
            }
            self.inner.seek(to)
        }
    }
    let big = pattern();
    let source = |change_on, change| Changing {
        inner: std::io::Cursor::new(big.clone()),
        rewinds: 0,
        change_on,
        change,
    };
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, vec![column("id", Type::Int, false)], &WriteOptions::default()).unwrap();
    writer.add_file_from(&stored("big.bin"), &mut source(0, "")).unwrap();
    writer.finish().unwrap();
    let reader = Reader::open(out).unwrap();
    assert_eq!(reader.read_file("big.bin").unwrap(), big);
    assert_eq!(reader.files().unwrap()[0].sha256, sha256_hex(&big));

    for change in ["a byte", "longer", "a block longer", "shorter", "a block shorter", "empty"] {
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, vec![column("id", Type::Int, false)], &WriteOptions::default()).unwrap();
        let error = error_of(writer.add_file_from(&stored("big.bin"), &mut source(2, change)), change);
        assert!(
            matches!(&error, Error::Validation(message) if message.contains("big.bin") && message.contains("changed")),
            "{change}: {error:?}"
        );
        assert!(matches!(writer.finish(), Err(Error::Validation(_))), "{change}");
    }
}

/// What cannot be stored is refused and says why, and a refusal leaves the writer as it was.
#[test]
fn a_file_that_cannot_be_stored_is_refused() {
    let columns = vec![column("id", Type::Int, false)];
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, columns.clone(), &WriteOptions::default()).unwrap();
    writer.add_file(&stored("a/b.txt"), b"one").unwrap();
    let long = "x".repeat(1025);
    for (path, says) in [
        ("", "1 to 1024"),
        (long.as_str(), "1 to 1024"),
        ("/a.txt", "Invalid file path"),
        ("a//b.txt", "Invalid file path"),
        ("a/./b.txt", "Invalid file path"),
        ("a/../b.txt", "Invalid file path"),
        ("a/b/", "Invalid file path"),
        ("a\\b.txt", "Invalid file path"),
        ("a/b.txt", "added twice"),
    ] {
        let error = error_of(writer.add_file(&stored(path), b"two"), path);
        assert!(matches!(&error, Error::Validation(message) if message.contains(says)), "{path}: {error:?}");
    }
    for (file, says) in [
        (
            StoreFile {
                actions: vec![("delete".into(), true)],
                ..stored("c.txt")
            },
            "unknown action 'delete'",
        ),
        (
            StoreFile {
                actions: vec![("save".into(), true), ("save".into(), false)],
                ..stored("c.txt")
            },
            "twice",
        ),
        (
            StoreFile {
                groups: vec![String::new()],
                ..stored("c.txt")
            },
            "group name",
        ),
        (
            StoreFile {
                groups: vec!["g".repeat(257)],
                ..stored("c.txt")
            },
            "group name",
        ),
        (
            StoreFile {
                media_type: Some(String::new()),
                ..stored("c.txt")
            },
            "type",
        ),
    ] {
        let error = error_of(writer.add_file(&file, b"two"), says);
        assert!(
            matches!(&error, Error::Validation(message) if message.contains(says) && message.contains("c.txt")),
            "{says}: {error:?}"
        );
    }
    // A path of 1,024 characters, and a group that names everyone among others, are taken.
    let everyone = StoreFile {
        groups: vec!["team".into(), "*".into()],
        ..stored(&"y".repeat(1024))
    };
    writer.add_file(&everyone, b"three").unwrap();
    writer.finish().unwrap();
    let reader = Reader::open(out).unwrap();
    assert_eq!(reader.files().unwrap().len(), 2);
    assert_eq!(reader.read_file("a/b.txt").unwrap(), b"one");

    // An entry that is not a stored file is refused when the file is finished.
    let options = WriteOptions {
        package: Some(Package {
            entry: Some("index.html".into()),
            ..Package::default()
        }),
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(Vec::new(), columns.clone(), &options).unwrap();
    writer.add_file(&stored("Index.html"), b"x").unwrap();
    let error = error_of(writer.finish(), "an entry that is not stored");
    assert!(
        matches!(&error, Error::Validation(message) if message.contains("package.entry 'index.html'")),
        "{error:?}"
    );
}

/// The files of `js-files-key.jzm`, written by this writer with the same key: `rust-files-key.jzm`, which the other
/// libraries' tests and the conformance suite read. Set JAZMIN_WRITE_FIXTURES to write it again.
#[test]
fn the_fixture_with_embedded_files_that_the_other_libraries_read() {
    let other = opened(&std::fs::read(fixture("js-files-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    let table = other.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(other.metadata().clone()),
            indexes: table.indexes(),
            key: Some(test_secret("key")),
            package: Some(Package {
                entry: Some("index.html".into()),
                title: Some("Interop".into()),
                ..Package::default()
            }),
            ..WriteOptions::default()
        };
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, table.columns().to_vec(), &options).unwrap();
        let grouped = |path: &str, groups: &[&str]| StoreFile {
            groups: groups.iter().map(|group| (*group).to_owned()).collect(),
            ..stored(path)
        };
        // The files of the JavaScript fixtures (js/test/fixture-helpers.js, fixtureFiles).
        writer.add_file(&stored("index.html"), b"<h1>JAZMIN interop</h1>").unwrap();
        writer.add_file(&grouped("docs/za.bin", &["ZA"]), &pattern()).unwrap();
        writer.add_file(&grouped("docs/shared.bin", &["BW", "NA"]), &pattern()).unwrap();
        writer
            .add_file(&grouped("img/logo.svg", &["template"]), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
            .unwrap();
        writer.add_file(&stored("empty.txt"), b"").unwrap();
        for row in &rows {
            writer.write_row(row.clone()).unwrap();
        }
        writer.finish().unwrap();
        std::fs::write(fixture("rust-files-key.jzm"), out).unwrap();
    }
    let reader = opened(&std::fs::read(fixture("rust-files-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    assert_eq!(reader.files().unwrap(), other.files().unwrap());
    assert_eq!(reader.files().unwrap().len(), 5);
    for file in reader.files().unwrap() {
        assert_eq!(reader.read_file(&file.path).unwrap(), other.read_file(&file.path).unwrap(), "{}", file.path);
    }
    assert_eq!(reader.package().unwrap(), other.package().unwrap());
    assert_eq!(reader.metadata(), other.metadata());
    assert_eq!(all_rows(&reader), rows);
    assert_eq!(reader.table(None).unwrap().indexes(), table.indexes());
    assert_eq!(reader.verify().unwrap().unused_bytes, 0);
}

/// A document with every setting this version writes (spec 6.8).
fn document() -> Package {
    let page = |path: &str, title: &str| Page {
        path: path.into(),
        title: title.into(),
        ..Page::default()
    };
    Package {
        title: Some("Report".into()),
        allowed_origins: vec!["https://api.example.com".into(), "https://cdn.example.com:8443".into()],
        allow_wasm: Some(true),
        pdf: Some(PdfSettings {
            format: Some("Letter".into()),
            landscape: Some(true),
            margin: Some(PdfMargin {
                top: Some("12mm".into()),
                left: Some("0".into()),
                ..PdfMargin::default()
            }),
            scale: Some(0.9),
            print_background: Some(false),
            prefer_css_page_size: Some(true),
        }),
        online: Some(Online::Optional),
        pages: vec![
            page("index.html", "Summary"),
            Page {
                online: Some(Online::Required),
                table: Some("people".into()),
                pdf: Some(PdfSettings {
                    format: Some("A5".into()),
                    scale: Some(2.0),
                    ..PdfSettings::default()
                }),
                actions: vec![("print".into(), false), ("image".into(), true)],
                ..page("pages/people.html", "People")
            },
        ],
        files: vec!["lib/".into(), "style.css".into()],
        ..Package::default()
    }
}

/// A file of two tables with the files `document` names, and what `change` makes of its settings.
fn document_file(change: impl FnOnce(&mut Package)) -> jazmin::Result<Vec<u8>> {
    let mut package = document();
    change(&mut package);
    let options = WriteOptions {
        package: Some(package),
        ..WriteOptions::default()
    };
    let table = |name: &str| WriteTable {
        masks: Vec::new(),
        name: name.into(),
        columns: vec![column("id", Type::Int, false)],
        ..WriteTable::default()
    };
    let mut out = Vec::new();
    let mut writer = Writer::with_tables(&mut out, vec![table("people"), table("countries")], &options)?;
    for path in ["index.html", "pages/people.html", "lib/app.js", "style.css", "data.csv"] {
        writer.add_file(&stored(path), path.as_bytes())?;
    }
    writer.write_row(vec![Value::Int(1)])?;
    writer.finish()?;
    Ok(out)
}

#[test]
fn the_settings_of_a_document_are_read_back() {
    let reader = Reader::open(document_file(|_| {}).unwrap()).unwrap();
    let expected = r#"{"entry":"index.html","title":"Report",
        "allowedOrigins":["https://api.example.com","https://cdn.example.com:8443"],"allowWasm":true,
        "pdf":{"format":"Letter","landscape":true,"margin":{"top":"12mm","left":"0"},"scale":0.9,
               "printBackground":false,"preferCSSPageSize":true},
        "online":"optional",
        "pages":[{"path":"index.html","title":"Summary"},
                 {"path":"pages/people.html","title":"People","online":"required","table":"people",
                  "pdf":{"format":"A5","scale":2},"actions":{"print":false,"image":true}}],
        "files":["lib/","style.css"]}"#;
    assert_eq!(reader.package().unwrap(), Some(Json::parse(expected).unwrap()));
    assert_eq!(reader.verify().unwrap().unused_bytes, 0);

    // With pages the first is the entry when none is given; one that is given is one of the pages.
    let entry = |bytes: Vec<u8>| Reader::open(bytes).unwrap().package().unwrap().unwrap().get("entry").cloned();
    let second = document_file(|package| package.entry = Some("pages/people.html".into())).unwrap();
    assert_eq!(entry(second), Some(Json::String("pages/people.html".into())));
    // What is not given is not written; settings with nothing in them are an empty object.
    let bare = document_file(|package| *package = Package::default()).unwrap();
    assert_eq!(Reader::open(bare).unwrap().package().unwrap(), Some(Json::parse("{}").unwrap()));
    let wasm = document_file(|package| {
        *package = Package {
            allow_wasm: Some(false),
            pdf: Some(PdfSettings::default()),
            ..Package::default()
        }
    });
    assert_eq!(
        Reader::open(wasm.unwrap()).unwrap().package().unwrap(),
        Json::parse(r#"{"allowWasm":false,"pdf":{}}"#)
    );
}

#[test]
fn page_settings_for_the_pdfs_of_a_file_are_its_pdf_action() {
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, vec![column("id", Type::Int, false)], &WriteOptions::default()).unwrap();
    let page = StoreFile {
        actions: vec![("print".into(), false)],
        pdf: Some(PdfSettings {
            format: Some("A5".into()),
            margin: Some(PdfMargin {
                top: Some("12mm".into()),
                bottom: Some("0.5in".into()),
                ..PdfMargin::default()
            }),
            ..PdfSettings::default()
        }),
        ..stored("index.html")
    };
    writer.add_file(&page, b"<h1>Page</h1>").unwrap();
    // The action is `pdf`: it is given as allowed or not, or as page settings, not both.
    let both = StoreFile {
        actions: vec![("pdf".into(), true)],
        ..page.clone()
    };
    let error = error_of(
        writer.add_file(
            &StoreFile {
                path: "two.html".into(),
                ..both
            },
            b"",
        ),
        "pdf twice",
    );
    assert!(
        matches!(&error, Error::Validation(message) if message.contains("two.html") && message.contains("pdf")),
        "{error:?}"
    );
    let bad = StoreFile {
        pdf: Some(PdfSettings {
            format: Some("A7".into()),
            ..PdfSettings::default()
        }),
        ..stored("three.html")
    };
    let error = error_of(writer.add_file(&bad, b""), "a format that is not known");
    assert!(
        matches!(&error, Error::Validation(message) if message.contains("three.html") && message.contains("A7")),
        "{error:?}"
    );
    writer.finish().unwrap();
    let reader = Reader::open(out).unwrap();
    let files = reader.files().unwrap();
    assert_eq!(files.len(), 1);
    let expected = r#"{"print":false,"pdf":{"format":"A5","margin":{"top":"12mm","bottom":"0.5in"}}}"#;
    assert_eq!(files[0].actions, Json::parse(expected).unwrap());
}

#[test]
fn settings_of_a_document_that_cannot_be_are_refused() {
    type Change = fn(&mut Package);
    let cases: Vec<(&str, Change, &str)> = vec![
        (
            "an origin with a path",
            |p| p.allowed_origins = vec!["https://api.example.com/".into()],
            "must be an https origin",
        ),
        (
            "an origin that is not https",
            |p| p.allowed_origins = vec!["http://api.example.com".into()],
            "must be an https origin",
        ),
        (
            "an origin in capitals",
            |p| p.allowed_origins = vec!["https://API.example.com".into()],
            "must be an https origin",
        ),
        (
            "an origin with the port it has anyway",
            |p| p.allowed_origins = vec!["https://api.example.com:443".into()],
            "must be an https origin",
        ),
        (
            "an origin with a user",
            |p| p.allowed_origins = vec!["https://me@example.com".into()],
            "must be an https origin",
        ),
        (
            "an origin that is no address",
            |p| p.allowed_origins = vec!["*".into()],
            "must be an https origin",
        ),
        ("online with no origin", |p| p.allowed_origins.clear(), "online needs allowedOrigins"),
        (
            "a page that needs the network, with no origin",
            |p| (p.allowed_origins.clear(), p.online = None).1,
            "pages[1].online needs allowedOrigins",
        ),
        (
            "a format that is not known",
            |p| p.pdf.as_mut().unwrap().format = Some("B5".into()),
            "package.pdf.format: 'B5'",
        ),
        ("a scale too small", |p| p.pdf.as_mut().unwrap().scale = Some(0.09), "package.pdf.scale"),
        ("a scale too large", |p| p.pdf.as_mut().unwrap().scale = Some(2.01), "package.pdf.scale"),
        (
            "a scale that is no number",
            |p| p.pdf.as_mut().unwrap().scale = Some(f64::NAN),
            "package.pdf.scale",
        ),
        (
            "a margin with no unit",
            |p| p.pdf.as_mut().unwrap().margin.as_mut().unwrap().top = Some("12".into()),
            "package.pdf.margin.top: '12'",
        ),
        (
            "a margin in a unit that is not known",
            |p| p.pdf.as_mut().unwrap().margin.as_mut().unwrap().left = Some("1em".into()),
            "package.pdf.margin.left: '1em'",
        ),
        (
            "a margin below nothing",
            |p| p.pdf.as_mut().unwrap().margin.as_mut().unwrap().left = Some("-1mm".into()),
            "package.pdf.margin.left",
        ),
        (
            "a page that is not stored",
            |p| p.pages[1].path = "nothing.html".into(),
            "package.pages[1].path 'nothing.html' is not one of the stored files",
        ),
        ("a page with no path", |p| p.pages[0].path.clear(), "package.pages[0].path is required"),
        ("a page with no title", |p| p.pages[1].title.clear(), "package.pages[1].title is required"),
        (
            "a page twice",
            |p| p.pages[1].path = "index.html".into(),
            "package.pages: 'index.html' is listed twice",
        ),
        (
            "an entry that is not a page",
            |p| p.entry = Some("data.csv".into()),
            "package.entry 'data.csv' is not one of package.pages",
        ),
        (
            "an entry that is not stored",
            |p| p.entry = Some("nothing.html".into()),
            "package.entry 'nothing.html' is not one of package.pages",
        ),
        (
            "a page of a table that is not there",
            |p| p.pages[1].table = Some("cities".into()),
            "package.pages[1].table 'cities' is not a table of the file",
        ),
        (
            "a page of a table with no name",
            |p| p.pages[1].table = Some(String::new()),
            "package.pages[1].table must be a table name",
        ),
        (
            "a page's format",
            |p| p.pages[1].pdf.as_mut().unwrap().format = Some("a4".into()),
            "package.pages[1].pdf.format: 'a4'",
        ),
        (
            "a page's action that is not known",
            |p| p.pages[1].actions.push(("save".into(), false)),
            "package.pages[1].actions: unknown action 'save'",
        ),
        (
            "a page's action twice",
            |p| p.pages[1].actions.push(("print".into(), true)),
            "package.pages[1].actions: 'print' is there twice",
        ),
        (
            "an own file that is not stored",
            |p| p.files.push("nothing.js".into()),
            "package.files: 'nothing.js' is not one of the stored files",
        ),
        (
            "an own folder with nothing in it",
            |p| p.files.push("lib".into()),
            "package.files: 'lib' is not one of the stored files",
        ),
        (
            "an own folder that is not there",
            |p| p.files.push("img/".into()),
            "package.files: no stored file is in the folder 'img/'",
        ),
        (
            "an own file twice",
            |p| p.files.push("style.css".into()),
            "package.files: 'style.css' is listed twice",
        ),
        ("an own file with no name", |p| p.files.push(String::new()), "package.files"),
    ];
    for (what, change, says) in cases {
        let error = error_of(document_file(change), what);
        assert!(matches!(&error, Error::Validation(message) if message.contains(says)), "{what}: {error:?}");
    }
    // What does not need the stored files is refused before anything is written.
    let options = WriteOptions {
        package: Some(Package {
            allowed_origins: vec!["ftp://example.com".into()],
            ..Package::default()
        }),
        ..WriteOptions::default()
    };
    let refused = Writer::new(Vec::new(), vec![column("id", Type::Int, false)], &options);
    assert!(matches!(refused, Err(Error::Validation(_))));
}

/// `rust-document-key.jzm`: the files, their actions and the settings of `js-document-key.jzm` (DOCUMENT_FILES and
/// DOCUMENT_PACKAGE in js/test/fixture-helpers.js), which the JavaScript and .NET tests read.
#[test]
fn the_fixture_of_a_document_that_the_other_libraries_read() {
    let other = opened(&std::fs::read(fixture("js-document-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    let table = other.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(other.metadata().clone()),
            indexes: table.indexes(),
            key: Some(test_secret("key")),
            package: Some(Package {
                entry: Some("index.html".into()),
                title: Some("Document".into()),
                pdf: Some(PdfSettings {
                    format: Some("Letter".into()),
                    landscape: Some(true),
                    scale: Some(0.9),
                    ..PdfSettings::default()
                }),
                ..Package::default()
            }),
            ..WriteOptions::default()
        };
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, table.columns().to_vec(), &options).unwrap();
        let page = StoreFile {
            actions: vec![("print".into(), false)],
            pdf: Some(PdfSettings {
                format: Some("A5".into()),
                margin: Some(PdfMargin {
                    top: Some("12mm".into()),
                    ..PdfMargin::default()
                }),
                ..PdfSettings::default()
            }),
            ..stored("index.html")
        };
        writer.add_file(&page, b"<h1>JAZMIN interop document</h1>").unwrap();
        let data = StoreFile {
            actions: vec![("open".into(), false), ("save".into(), false)],
            ..stored("data.csv")
        };
        writer.add_file(&data, b"a,b\n1,2\n").unwrap();
        writer.add_file(&stored("logo.svg"), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
        for row in &rows {
            writer.write_row(row.clone()).unwrap();
        }
        writer.finish().unwrap();
        std::fs::write(fixture("rust-document-key.jzm"), out).unwrap();
    }
    let reader = opened(&std::fs::read(fixture("rust-document-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    assert_eq!(reader.files().unwrap(), other.files().unwrap());
    assert_eq!(reader.files().unwrap().len(), 3);
    for file in reader.files().unwrap() {
        assert_eq!(reader.read_file(&file.path).unwrap(), other.read_file(&file.path).unwrap(), "{}", file.path);
    }
    assert_eq!(reader.package().unwrap(), other.package().unwrap());
    assert_eq!(all_rows(&reader), rows);
    assert_eq!(reader.verify().unwrap().unused_bytes, 0);
}

/// What `rust-edit-key.jzm` lets its document change (EDIT_SETTINGS in js/test/fixture-helpers.js), and how its
/// viewers show the note column's revealed values.
fn edit_package() -> Package {
    Package {
        entry: Some("index.html".into()),
        edit: Some(EditSettings {
            key: vec!["claim".into()],
            columns: ["region", "status", "amount", "due", "note"].map(String::from).to_vec(),
            add: Some(true),
            delete: Some(true),
            ..EditSettings::default()
        }),
        masks: vec![(
            "note".into(),
            MaskSettings {
                reveal: Some(Reveal::Column),
                seconds: Some(30),
                when_hidden: Some(true),
                idle_seconds: Some(120),
                export: Some(false),
            },
        )],
        ..Package::default()
    }
}

/// `rust-edit-key.jzm`: the rows and edit settings of `js-edit-key.jzm` (spec 7.9), with mask settings for viewers
/// (spec 7.6.8). The JavaScript and .NET tests apply their change files to it.
#[test]
fn the_fixture_of_a_document_that_changes_its_rows() {
    let other = opened(&std::fs::read(fixture("js-edit-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    let table = other.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let options = WriteOptions {
            key: Some(test_secret("key")),
            package: Some(edit_package()),
            ..WriteOptions::default()
        };
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, table.columns().to_vec(), &options).unwrap();
        writer.add_file(&stored("index.html"), b"<h1>Claims</h1>").unwrap();
        for row in &rows {
            writer.write_row(row.clone()).unwrap();
        }
        writer.finish().unwrap();
        std::fs::write(fixture("rust-edit-key.jzm"), out).unwrap();
    }
    let reader = opened(&std::fs::read(fixture("rust-edit-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    let package = reader.package().unwrap().unwrap();
    let theirs = other.package().unwrap().unwrap();
    assert_eq!(package.get("edit"), theirs.get("edit"));
    assert_eq!(package.get("entry"), theirs.get("entry"));
    assert_eq!(
        package.get("masks"),
        Some(&Json::parse(r#"{"note": {"reveal": "column", "seconds": 30, "whenHidden": true, "idleSeconds": 120, "export": false}}"#).unwrap())
    );
    assert_eq!(all_rows(&reader), rows);
    reader.verify().unwrap();
}

#[test]
fn edit_settings_that_do_not_fit_are_refused() {
    let columns = vec![
        column("claim", Type::String, false),
        column("region", Type::String, false),
        column("note", Type::String, true),
        column("blob", Type::Binary, true),
    ];
    let refused = |change: &dyn Fn(&mut Package)| {
        let mut package = edit_package();
        let edit = package.edit.as_mut().unwrap();
        edit.columns = vec!["region".into(), "note".into()];
        change(&mut package);
        let options = WriteOptions {
            package: Some(package),
            ..WriteOptions::default()
        };
        match Writer::new(Vec::new(), columns.clone(), &options) {
            Err(Error::Validation(message)) => message,
            Ok(_) => panic!("written"),
            Err(other) => panic!("{other:?}"),
        }
    };
    let edit = |change: fn(&mut EditSettings)| move |package: &mut Package| change(package.edit.as_mut().unwrap());
    assert_eq!(
        refused(&edit(|e| e.key.clear())),
        "package.edit.key: give the column (or columns) that identify a row"
    );
    assert_eq!(
        refused(&edit(|e| e.key = vec!["claim".into(), "claim".into()])),
        "package.edit.key names a column twice"
    );
    assert_eq!(
        refused(&edit(|e| e.columns.push(String::new()))),
        "package.edit.columns must be a list of column names"
    );
    assert_eq!(
        refused(&edit(|e| e.columns.push("claim".into()))),
        "package.edit.columns: 'claim' is a key column, which changes can't alter"
    );
    assert_eq!(
        refused(&edit(|e| {
            e.columns.clear();
            e.add = Some(false);
            e.delete = None;
        })),
        "package.edit allows nothing: give columns, add or delete"
    );
    assert_eq!(
        refused(&edit(|e| e.table = Some("other".into()))),
        "package.edit.table: the file has no table 'other'"
    );
    assert_eq!(refused(&edit(|e| e.key = vec!["id".into()])), "package.edit.key: no column 'id'");
    assert_eq!(
        refused(&edit(|e| e.key = vec!["blob".into()])),
        "package.edit.key: 'blob' is a binary column; keys are string, int, decimal, datetime or bool columns"
    );
    assert_eq!(refused(&edit(|e| e.columns.push("age".into()))), "package.edit.columns: no column 'age'");
    assert_eq!(
        refused(&edit(|e| e.columns = vec!["note".into()])),
        "package.edit.add: column 'region' can't be empty, so added rows must set it: list it in columns"
    );
    assert_eq!(
        refused(&|p: &mut Package| p.masks[0].1.seconds = Some(86_401)),
        "package.masks.note.seconds: a whole number of seconds from 0 to 86400"
    );
    assert_eq!(
        refused(&|p: &mut Package| p.masks[0].1.idle_seconds = Some(90_000)),
        "package.masks.note.idleSeconds: a whole number of seconds from 0 to 86400"
    );
    assert_eq!(
        refused(&|p: &mut Package| p.masks.push(p.masks[0].clone())),
        "package.masks: 'note' is there twice"
    );
    // A document that only deletes rows allows something.
    let only_delete = |package: &mut Package| {
        let edit = package.edit.as_mut().unwrap();
        edit.columns.clear();
        edit.add = None;
        edit.delete = Some(true);
    };
    let mut package = edit_package();
    only_delete(&mut package);
    let options = WriteOptions {
        package: Some(package),
        ..WriteOptions::default()
    };
    assert!(Writer::new(Vec::new(), columns.clone(), &options).is_ok());
    // Added rows need not set the partition column: the sender's partition is theirs.
    let owner = jazmin::generate_key().unwrap();
    let mut package = edit_package();
    package.edit.as_mut().unwrap().columns = vec!["note".into()];
    let shared = |package: Package| WriteOptions {
        key: Some(owner.clone()),
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("region".into()),
            column_groups: Vec::new(),
            grants: vec![grant(&jazmin::generate_access_key(&owner).unwrap(), Granted::All, Granted::All)],
        }),
        package: Some(package),
        ..WriteOptions::default()
    };
    assert!(Writer::new(Vec::new(), columns.clone(), &shared(package)).is_ok());
    // Without a table named, the first table's columns.
    let tables = |first: Vec<Column>, second: Vec<Column>| {
        vec![
            WriteTable {
                name: "first".into(),
                columns: first,
                ..WriteTable::default()
            },
            WriteTable {
                name: "second".into(),
                columns: second,
                ..WriteTable::default()
            },
        ]
    };
    let other = vec![column("id", Type::Int, false)];
    let mut package = edit_package();
    package.edit.as_mut().unwrap().columns = vec!["region".into(), "note".into()];
    let options = WriteOptions {
        package: Some(package),
        ..WriteOptions::default()
    };
    assert!(Writer::with_tables(Vec::new(), tables(columns.clone(), other.clone()), &options).is_ok());
    assert!(matches!(
        Writer::with_tables(Vec::new(), tables(other, columns.clone()), &options),
        Err(Error::Validation(m)) if m == "package.edit.key: no column 'claim'"
    ));
    // Without add, a column that can't be empty needs no setting; and the limits are inclusive.
    let mut package = edit_package();
    let edit = package.edit.as_mut().unwrap();
    edit.columns = vec!["note".into()];
    edit.add = None;
    package.masks[0].1.seconds = Some(86_400);
    package.masks[0].1.idle_seconds = Some(0);
    let options = WriteOptions {
        package: Some(package),
        ..WriteOptions::default()
    };
    assert!(Writer::new(Vec::new(), columns, &options).is_ok());
}

fn save(name: &str, shape: &str) -> SaveShape {
    SaveShape::new(name, Json::parse(shape).unwrap())
}

/// Two tables for saved shapes: people (id, name, country) and countries (country, people).
fn shape_tables() -> Vec<WriteTable> {
    let table = |name: &str, columns: Vec<Column>| WriteTable {
        masks: Vec::new(),
        name: name.into(),
        columns,
        ..WriteTable::default()
    };
    vec![
        table(
            "people",
            vec![
                column("id", Type::Int, false),
                column("name", Type::String, true),
                column("country", Type::String, false),
            ],
        ),
        table("countries", vec![column("country", Type::String, false), column("people", Type::Int, false)]),
    ]
}

fn file_with_shapes(shapes: Vec<SaveShape>, key: Option<String>) -> jazmin::Result<Vec<u8>> {
    let options = WriteOptions {
        shapes,
        key,
        ..WriteOptions::default()
    };
    let mut writer = Writer::with_tables(Vec::new(), shape_tables(), &options)?;
    for (id, name, country) in [(1, "Thandi", "ZA"), (2, "Sipho", "ZA"), (3, "Naledi", "BW")] {
        writer.write_row(vec![Value::Int(id), Value::String(name.into()), Value::String(country.into())])?;
    }
    writer.start_table("countries")?;
    writer.write_row(vec![Value::String("ZA".into()), Value::Int(2)])?;
    writer.write_row(vec![Value::String("BW".into()), Value::Int(1)])?;
    writer.finish()
}

#[test]
fn saved_shapes_are_read_back_and_run() {
    let by_country = r#"{"$groupBy":"country","$sort":["country"],"$rows":{"country":"country","people":{"$count":true}}}"#;
    let shapes = vec![
        SaveShape {
            description: Some("How many people live in each country".into()),
            default: true,
            ..save("People by country", by_country)
        },
        SaveShape {
            table: Some("countries".into()),
            groups: vec!["finance".into(), "audit".into(), "finance".into()],
            ..save("Countries", r#"{"$rows":{"code":"country","people":"people"}}"#)
        },
        // The first table named is as none named; a description of nothing is none.
        SaveShape {
            table: Some("people".into()),
            description: Some(String::new()),
            ..save("Ids", r#"{"$rows":"id","$limit":2}"#)
        },
        save(
            "With country",
            r#"{"$rows":{"id":"id","country":{"$from":"countries","$on":{"country":"country"},"$one":{"people":"people"}}}}"#,
        ),
    ];
    let expected = |name: &str, description: Option<&str>, default: bool, table: Option<&str>| SavedShape {
        name: name.into(),
        description: description.map(str::to_owned),
        default,
        table: table.map(str::to_owned),
        shape: shapes.iter().find(|shape| shape.name == name).unwrap().shape.clone(),
    };
    let key = jazmin::generate_key().unwrap();
    for key in [None, Some(key)] {
        let bytes = file_with_shapes(shapes.clone(), key.clone()).unwrap();
        let options = key.clone().map_or_else(OpenOptions::default, OpenOptions::key);
        let reader = opened(&bytes, options).unwrap();
        // In the order of their names.
        assert_eq!(
            reader.shapes().unwrap(),
            [
                expected("Countries", None, false, Some("countries")),
                expected("Ids", None, false, None),
                expected("People by country", Some("How many people live in each country"), true, None),
                expected("With country", None, false, None),
            ]
        );
        let run = |name: &str| reader.saved_shape_json(name, &ShapeOptions::default()).unwrap();
        assert_eq!(run("People by country"), r#"[{"country":"BW","people":1},{"country":"ZA","people":2}]"#);
        assert_eq!(run("Countries"), r#"[{"code":"ZA","people":2},{"code":"BW","people":1}]"#);
        assert_eq!(run("Ids"), "[1,2]");
        assert!(
            run("With country").starts_with(r#"[{"id":1,"country":{"people":2}}"#),
            "{}",
            run("With country")
        );
        // Shapes alone make a file with a directory and no files; they are in it, compressed or encrypted.
        assert!(reader.files().unwrap().is_empty());
        assert_eq!(reader.package().unwrap(), None);
        assert_eq!(reader.verify().unwrap().unused_bytes, 0);
        assert!(!has(&bytes, b"People by country"));
    }
    // No shapes: no directory.
    let bare = Reader::open(file_with_shapes(Vec::new(), None).unwrap()).unwrap();
    assert!(bare.shapes().unwrap().is_empty());
}

#[test]
fn saved_shapes_that_cannot_be_kept_are_refused() {
    let rows = r#"{"$rows":"id"}"#;
    let long = "x".repeat(201);
    let cases: Vec<(&str, Vec<SaveShape>, &str)> = vec![
        ("no name", vec![save("", rows)], "shapes[0]: name must be text of 1 to 200 characters"),
        (
            "a name of spaces",
            vec![save("one", rows), save("  ", rows)],
            "shapes[1]: name must be text of 1 to 200 characters",
        ),
        (
            "a name too long",
            vec![save(&long, rows)],
            "shapes[0]: name must be text of 1 to 200 characters",
        ),
        ("a shape that is a list", vec![save("a", "[1]")], "Saved shape 'a': the shape must be an object"),
        (
            "a shape that is text",
            vec![save("a", r#""id""#)],
            "Saved shape 'a': the shape must be an object",
        ),
        (
            "a description too long",
            vec![SaveShape {
                description: Some("d".repeat(2001)),
                ..save("a", rows)
            }],
            "Saved shape 'a': description must be text of at most 2000 characters",
        ),
        (
            "a table with no name",
            vec![SaveShape {
                table: Some(String::new()),
                ..save("a", rows)
            }],
            "Saved shape 'a': table must name a table",
        ),
        (
            "a table that is not there",
            vec![SaveShape {
                table: Some("cities".into()),
                ..save("a", rows)
            }],
            "Saved shape 'a': unknown table 'cities'",
        ),
        (
            "a group with no name",
            vec![SaveShape {
                groups: vec![String::new()],
                ..save("a", rows)
            }],
            "Saved shape 'a': invalid group name ''",
        ),
        (
            "a name twice",
            vec![save("a", rows), save("b", rows), save("a", rows)],
            "Saved shape 'a' is given twice",
        ),
        (
            "two defaults for everyone",
            vec![
                SaveShape {
                    default: true,
                    ..save("a", rows)
                },
                SaveShape {
                    default: true,
                    groups: vec!["x".into(), "*".into()],
                    ..save("b", rows)
                },
            ],
            "Saved shapes 'a' and 'b' are both the default for everyone",
        ),
        (
            "two defaults for a group",
            vec![
                SaveShape {
                    default: true,
                    groups: vec!["x".into(), "y".into()],
                    ..save("a", rows)
                },
                SaveShape {
                    default: true,
                    groups: vec!["y".into()],
                    ..save("b", rows)
                },
            ],
            "Saved shapes 'a' and 'b' are both the default for group 'y'",
        ),
        ("a column that is not there", vec![save("a", r#"{"$rows":"salary"}"#)], "Saved shape 'a': "),
        (
            "a column of the other table",
            vec![SaveShape {
                table: Some("countries".into()),
                ..save("a", rows)
            }],
            "Saved shape 'a': ",
        ),
        (
            "a link to a table that is not there",
            vec![save(
                "a",
                r#"{"$rows":{"c":{"$from":"cities","$on":{"country":"country"},"$one":{"people":"people"}}}}"#,
            )],
            "Saved shape 'a': ",
        ),
        (
            "an operator that is not known",
            vec![save("a", r#"{"$rows":"id","$shuffle":true}"#)],
            "Saved shape 'a': ",
        ),
    ];
    for (what, shapes, says) in cases {
        let error = error_of(file_with_shapes(shapes, None), what);
        assert!(matches!(&error, Error::Validation(message) if message.contains(says)), "{what}: {error:?}");
    }
    // A default in each of two groups, and the longest name and description, are kept.
    let kept = vec![
        SaveShape {
            default: true,
            groups: vec!["x".into()],
            description: Some("d".repeat(2000)),
            ..save(&"n".repeat(200), rows)
        },
        SaveShape {
            default: true,
            groups: vec!["y".into()],
            ..save("b", rows)
        },
    ];
    assert_eq!(Reader::open(file_with_shapes(kept, None).unwrap()).unwrap().shapes().unwrap().len(), 2);
    // At most 1000 in a file.
    let many = |count: usize| (0..count).map(|n| save(&format!("shape {n}"), rows)).collect::<Vec<_>>();
    let error = error_of(file_with_shapes(many(1001), None), "1001 shapes");
    assert!(
        matches!(&error, Error::Validation(message) if message.contains("at most 1000 saved shapes")),
        "{error:?}"
    );
    assert_eq!(Reader::open(file_with_shapes(many(1000), None).unwrap()).unwrap().shapes().unwrap().len(), 1000);
}

/// `rust-shapes-key.jzm`: the tables of `js-tables.jzm` with the saved shapes of `saved-shapes.json`, as
/// `js-shapes-key.jzm` holds them, which the JavaScript and .NET tests read.
#[test]
fn the_fixture_with_saved_shapes_that_the_other_libraries_read() {
    let other = opened(&std::fs::read(fixture("js-shapes-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let (tables, rows, metadata) = tables_fixture();
        let given = Json::parse(&std::fs::read_to_string(fixture("saved-shapes.json")).unwrap()).unwrap();
        let text = |shape: &Json, name: &str| shape.get(name).and_then(Json::as_str).map(str::to_owned);
        let shapes = given.get("shapes").and_then(Json::as_array).unwrap().iter();
        let shapes = shapes.map(|shape| SaveShape {
            description: text(shape, "description"),
            default: shape.get("default").and_then(Json::as_bool).unwrap_or(false),
            table: text(shape, "table"),
            groups: shape
                .get("groups")
                .and_then(Json::as_array)
                .unwrap_or_default()
                .iter()
                .map(|group| group.as_str().unwrap().to_owned())
                .collect(),
            ..SaveShape::new(&text(shape, "name").unwrap(), shape.get("shape").unwrap().clone())
        });
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(metadata),
            key: Some(test_secret("key")),
            shapes: shapes.collect(),
            ..WriteOptions::default()
        };
        let mut writer = Writer::with_tables(Vec::new(), tables.clone(), &options).unwrap();
        for (n, table) in rows.iter().enumerate() {
            if n > 0 {
                writer.start_table(&tables[n].name).unwrap();
            }
            for row in table {
                writer.write_row(row.clone()).unwrap();
            }
        }
        std::fs::write(fixture("rust-shapes-key.jzm"), writer.finish().unwrap()).unwrap();
    }
    let reader = opened(&std::fs::read(fixture("rust-shapes-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    assert_eq!(reader.shapes().unwrap(), other.shapes().unwrap());
    assert_eq!(reader.shapes().unwrap().len(), 5);
    for shape in reader.shapes().unwrap() {
        let run = |reader: &Reader| reader.saved_shape_json(&shape.name, &ShapeOptions::default()).unwrap();
        assert_eq!(run(&reader), run(&other), "{}", shape.name);
    }
    assert_eq!(reader.tables(), other.tables());
    assert_eq!(reader.metadata(), other.metadata());
    assert_eq!(reader.verify().unwrap().unused_bytes, 0);
}

/// The grants of the shared fixtures (js/test/fixture-helpers.js, accessFixture): Bob, Sally, Carol and Erin.
fn fixture_grants() -> Vec<Grant> {
    vec![
        Grant {
            label: Some("Bob".into()),
            ..grant(&test_secret("bob"), named(&["ZA"]), named(&["*"]))
        },
        Grant {
            label: Some("Sally".into()),
            ..grant(&test_secret("sally"), named(&["BW", "NA"]), Granted::All)
        },
        Grant {
            label: Some("Carol".into()),
            expires: Some(FIXTURE_EXPIRY),
            unlock_token: Some(CAROL_TOKEN.into()),
            ..grant(&test_secret("carol"), Granted::All, named(&["*"]))
        },
        Grant {
            label: Some("Erin".into()),
            expires: Some(FIXTURE_EXPIRY),
            ..grant(&test_secret("erin"), Granted::All, named(&["*"]))
        },
    ]
}

fn in_groups(path: &str, groups: &[&str]) -> StoreFile {
    StoreFile {
        groups: groups.iter().map(|group| (*group).to_owned()).collect(),
        ..stored(path)
    }
}

/// Embedded files in a shared file (spec 6.8): each file group has a directory of its own, which a key opens when
/// the group is everyone's, is one of the partitions it was granted, or is one of the file groups it was granted.
#[test]
fn embedded_files_in_a_shared_file_are_seen_by_their_groups() {
    let owner = jazmin::generate_key().unwrap();
    let key = || jazmin::generate_access_key(&owner).unwrap();
    let (bob, sally, every_row, every_file, nothing, kenya) = (key(), key(), key(), key(), key(), key());
    let options = WriteOptions {
        chunk_rows: 4,
        key: Some(owner.clone()),
        package: Some(Package {
            entry: Some("index.html".into()),
            title: Some("Shared".into()),
            ..Package::default()
        }),
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("country".into()),
            column_groups: Vec::new(),
            grants: vec![
                Grant {
                    files: Some(named(&["template", "template"])),
                    ..grant(&bob, named(&["ZA"]), Granted::All)
                },
                grant(&sally, named(&["BW", "NA"]), Granted::All),
                grant(&every_row, Granted::All, Granted::All),
                Grant {
                    files: Some(Granted::All),
                    ..grant(&every_file, named(&[]), Granted::All)
                },
                Grant {
                    files: Some(named(&[])),
                    ..grant(&nothing, named(&[]), Granted::All)
                },
                // A partition the file has not: the key that was granted it sees its files all the same.
                grant(&kenya, named(&["KE"]), Granted::All),
            ],
        }),
        ..WriteOptions::default()
    };
    let columns = vec![column("id", Type::Int, false), column("country", Type::String, false)];
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, columns, &options).unwrap();
    let big = pattern();
    let logo = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    writer.add_file(&stored("index.html"), b"<h1>Shared</h1>").unwrap();
    writer.add_file(&in_groups("docs/za.bin", &["ZA"]), &big).unwrap();
    for i in 0..30 {
        writer.write_row(vec![Value::Int(i), text(["ZA", "BW"][(i % 2) as usize])]).unwrap();
    }
    // The same bytes for other groups are stored once; what viewers may do is kept in each group's directory.
    let no_save = StoreFile {
        actions: vec![("save".into(), false)],
        ..in_groups("docs/shared.bin", &["NA", "BW", "NA"])
    };
    writer.add_file(&no_save, &big).unwrap();
    writer.add_file(&in_groups("img/logo.svg", &["template"]), logo).unwrap();
    writer.add_file(&in_groups("board/minutes.txt", &["board"]), b"minutes").unwrap();
    writer.add_file(&in_groups("ke/note.txt", &["KE"]), b"habari").unwrap();
    writer.add_file(&in_groups("both.txt", &["ZA", "*"]), b"both").unwrap();
    writer.add_file(&stored("empty.txt"), b"").unwrap();
    writer.finish().unwrap();
    let bytes = out;

    let content = |path: &str| -> Vec<u8> {
        match path {
            "index.html" => b"<h1>Shared</h1>".to_vec(),
            "docs/za.bin" | "docs/shared.bin" => big.clone(),
            "img/logo.svg" => logo.to_vec(),
            "board/minutes.txt" => b"minutes".to_vec(),
            "ke/note.txt" => b"habari".to_vec(),
            "both.txt" => b"both".to_vec(),
            _ => Vec::new(),
        }
    };
    let everything = [
        "board/minutes.txt",
        "both.txt",
        "docs/shared.bin",
        "docs/za.bin",
        "empty.txt",
        "img/logo.svg",
        "index.html",
        "ke/note.txt",
    ];
    let views: [(&str, &String, &[&str], u64); 7] = [
        ("owner", &owner, &everything, 30),
        ("bob", &bob, &["both.txt", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html"], 15),
        ("sally", &sally, &["both.txt", "docs/shared.bin", "empty.txt", "index.html"], 15),
        // Every partition the file has: ZA and BW, and so neither the template nor what is Kenya's.
        (
            "every row",
            &every_row,
            &["both.txt", "docs/shared.bin", "docs/za.bin", "empty.txt", "index.html"],
            30,
        ),
        ("every file", &every_file, &everything, 0),
        ("nothing", &nothing, &["both.txt", "empty.txt", "index.html"], 0),
        ("kenya", &kenya, &["both.txt", "empty.txt", "index.html", "ke/note.txt"], 0),
    ];
    for (who, key, paths, rows) in views {
        let reader = opened(&bytes, OpenOptions::key(key.clone())).unwrap_or_else(|error| panic!("{who}: {error}"));
        let files = reader.files().unwrap();
        assert_eq!(files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), paths, "{who}");
        for file in &files {
            let expected = content(&file.path);
            assert_eq!(file.size, expected.len() as u64, "{who} {}", file.path);
            assert_eq!(file.sha256, sha256_hex(&expected), "{who} {}", file.path);
            assert_eq!(reader.read_file(&file.path).unwrap(), expected, "{who} {}", file.path);
            let actions = if file.path == "docs/shared.bin" { r#"{"save":false}"# } else { "{}" };
            assert_eq!(file.actions.to_string(), actions, "{who} {}", file.path);
            assert_eq!(file.media_type == "image/svg+xml", file.path == "img/logo.svg");
        }
        for hidden in everything.iter().filter(|path| !paths.contains(path)) {
            let error = error_of(reader.read_file(hidden), who);
            assert!(matches!(&error, Error::Validation(why) if why.contains("visible")), "{who} {hidden}: {error}");
        }
        if paths.contains(&"docs/za.bin") {
            assert_eq!(reader.read_file_range("docs/za.bin", 262_100, Some(262_200)).unwrap(), big[262_100..262_200]);
        }
        assert_eq!(reader.package().unwrap().unwrap().to_string(), r#"{"entry":"index.html","title":"Shared"}"#);
        assert_eq!(reader.table(None).unwrap().row_count(), rows, "{who}");
    }
    let reader = opened(&bytes, OpenOptions::key(owner.clone())).unwrap();
    let verified = reader.verify().unwrap();
    assert_eq!(verified.checked_by, CheckedBy::Signature);
    assert_eq!(verified.unused_bytes, 0);
    // The 600,000 bytes are in the file once; nothing of a file is in the clear, nor a path, nor a group's name.
    assert!(bytes.len() < 700_000, "{} bytes", bytes.len());
    for clear in [&b"<h1>Shared</h1>"[..], b"index.html", b"template", b"board", b"minutes", &big[1000..1040]] {
        assert!(!has(&bytes, clear));
    }
    // A changed byte in a block of a file is found by the key that reads it.
    let mut changed = bytes.clone();
    let at = changed.len() / 2;
    changed[at] ^= 1;
    let reader = opened(&changed, OpenOptions::key(bob.clone())).unwrap();
    assert!(reader.read_file("docs/za.bin").is_err());
}

/// A shared file with settings and no files, with files and no grants, and with files no key was given.
#[test]
fn a_shared_file_with_settings_or_files_alone() {
    let owner = jazmin::generate_key().unwrap();
    let holder = jazmin::generate_access_key(&owner).unwrap();
    let options = |package: Option<Package>, grants: Vec<Grant>| WriteOptions {
        key: Some(owner.clone()),
        package,
        access: Some(Access {
            masks: Vec::new(),
            partition_by: None,
            column_groups: Vec::new(),
            grants,
        }),
        ..WriteOptions::default()
    };
    let columns = || vec![column("id", Type::Int, false)];
    let title = Package {
        title: Some("Only a title".into()),
        ..Package::default()
    };
    let bytes = write(
        &columns(),
        &[vec![Value::Int(1)]],
        &options(Some(title), vec![grant(&holder, Granted::All, Granted::All)]),
    );
    for key in [&owner, &holder] {
        let reader = opened(&bytes, OpenOptions::key(key.clone())).unwrap();
        assert!(reader.files().unwrap().is_empty());
        assert_eq!(reader.package().unwrap().unwrap().to_string(), r#"{"title":"Only a title"}"#);
        assert_eq!(all_rows(&reader), [vec![Value::Int(1)]]);
    }
    // No grants: the owner reads the files. A group no key was given: only the owner reads its file.
    for grants in [Vec::new(), vec![grant(&holder, Granted::All, Granted::All)]] {
        let granted = !grants.is_empty();
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, columns(), &options(None, grants)).unwrap();
        writer.add_file(&in_groups("a.txt", &["board"]), b"a").unwrap();
        writer.finish().unwrap();
        let reader = opened(&out, OpenOptions::key(owner.clone())).unwrap();
        assert_eq!(reader.read_file("a.txt").unwrap(), b"a");
        assert_eq!(reader.package().unwrap(), None);
        assert_eq!(reader.verify().unwrap().unused_bytes, 0);
        if granted {
            let reader = opened(&out, OpenOptions::key(holder.clone())).unwrap();
            assert!(reader.files().unwrap().is_empty());
        }
    }
    // A settings entry must be stored, in a shared file as in any other.
    let entry = Package {
        entry: Some("index.html".into()),
        ..Package::default()
    };
    let mut out = Vec::new();
    let writer = Writer::new(&mut out, columns(), &options(Some(entry), Vec::new())).unwrap();
    let error = error_of(writer.finish(), "an entry that is not stored");
    assert!(matches!(&error, Error::Validation(why) if why.contains("package.entry")), "{error}");
}

/// `rust-files-access.jzm` is `js-files-access.jzm` as this writer writes it: the files of the fixtures, each in
/// its groups, and the fixture grants with the file group `template` for Bob. Each key reads of it what it reads
/// of the JavaScript writer's file. Written again with `JAZMIN_WRITE_FIXTURES=1`; the other libraries read it.
#[test]
fn the_shared_fixture_with_embedded_files_that_the_other_libraries_read() {
    let other = std::fs::read(fixture("js-files-access.jzm")).unwrap();
    let source = opened(&other, OpenOptions::key(test_secret("key"))).unwrap();
    let table = source.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let mut grants = fixture_grants();
        grants[0].files = Some(named(&["template"]));
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(source.metadata().clone()),
            indexes: table.indexes(),
            key: Some(test_secret("key")),
            package: Some(Package {
                entry: Some("index.html".into()),
                title: Some("Interop".into()),
                ..Package::default()
            }),
            access: Some(Access {
                masks: Vec::new(),
                partition_by: Some("country".into()),
                column_groups: vec![group("pii", &["balance", "blob"])],
                grants,
            }),
            ..WriteOptions::default()
        };
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, table.columns().to_vec(), &options).unwrap();
        // The files of the JavaScript fixtures (js/test/fixture-helpers.js, fixtureFiles).
        writer.add_file(&stored("index.html"), b"<h1>JAZMIN interop</h1>").unwrap();
        writer.add_file(&in_groups("docs/za.bin", &["ZA"]), &pattern()).unwrap();
        writer.add_file(&in_groups("docs/shared.bin", &["BW", "NA"]), &pattern()).unwrap();
        writer
            .add_file(&in_groups("img/logo.svg", &["template"]), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
            .unwrap();
        writer.add_file(&stored("empty.txt"), b"").unwrap();
        for row in &rows {
            writer.write_row(row.clone()).unwrap();
        }
        writer.finish().unwrap();
        std::fs::write(fixture("rust-files-access.jzm"), out).unwrap();
    }
    let bytes = std::fs::read(fixture("rust-files-access.jzm")).unwrap();
    let tokens = Json::parse(&std::fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let theirs = tokens
        .get("js-files-access.jzm")
        .and_then(|file| file.get("carol"))
        .and_then(Json::as_str)
        .unwrap();
    let with = |name: &str, token: &str| OpenOptions {
        unlock_token: (name == "carol").then(|| token.to_owned()),
        ..OpenOptions::key(test_secret(name))
    };
    let mut seen = Vec::new();
    for name in ["key", "bob", "sally", "carol", "erin"] {
        let reader = opened(&bytes, with(name, CAROL_TOKEN)).unwrap_or_else(|error| panic!("{name}: {error}"));
        let expected = opened(&other, with(name, theirs)).unwrap();
        assert_eq!(reader.files().unwrap(), expected.files().unwrap(), "{name}");
        for file in reader.files().unwrap() {
            assert_eq!(
                reader.read_file(&file.path).unwrap(),
                expected.read_file(&file.path).unwrap(),
                "{name} {}",
                file.path
            );
        }
        assert_eq!(reader.package().unwrap(), expected.package().unwrap(), "{name}");
        assert_eq!(all_rows(&reader), all_rows(&expected), "{name}");
        seen.push(reader.files().unwrap().len());
    }
    assert_eq!(seen, [5, 4, 3, 4, 4]);
    let owner = opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap();
    let verified = owner.verify().unwrap();
    assert_eq!((verified.checked_by, verified.unused_bytes), (CheckedBy::Signature, 0));
    assert_eq!(owner.table(None).unwrap().indexes(), table.indexes());
    assert_eq!(owner.metadata(), source.metadata());
}

/// A small shared file of people and countries with saved shapes: `secret` is in the column group `hidden`.
fn shared_with_shapes(shapes: Vec<SaveShape>, owner: &str, grants: Vec<Grant>, countries: &[&str]) -> jazmin::Result<Vec<u8>> {
    let table = |name: &str, columns: Vec<Column>, groups: Vec<ColumnGroup>| WriteTable {
        masks: Vec::new(),
        name: name.into(),
        columns,
        partition_by: Some("country".into()),
        column_groups: groups,
        ..WriteTable::default()
    };
    let people = vec![
        column("id", Type::Int, false),
        column("country", Type::String, false),
        column("secret", Type::Int, true),
    ];
    let tables = vec![
        table("people", people, vec![group("hidden", &["secret"])]),
        table(
            "countries",
            vec![column("country", Type::String, false), column("people", Type::Int, false)],
            Vec::new(),
        ),
    ];
    let options = WriteOptions {
        shapes,
        key: Some(owner.to_owned()),
        access: Some(Access {
            masks: Vec::new(),
            partition_by: None,
            column_groups: Vec::new(),
            grants,
        }),
        ..WriteOptions::default()
    };
    let mut writer = Writer::with_tables(Vec::new(), tables, &options)?;
    for (id, country) in countries.iter().enumerate() {
        writer.write_row(vec![Value::Int(id as i64 + 1), text(country), Value::Int(id as i64 * 10)])?;
    }
    writer.start_table("countries")?;
    for country in ["BW", "ZA"].iter().filter(|country| countries.contains(country)) {
        let people = countries.iter().filter(|other| other == &country).count();
        writer.write_row(vec![text(country), Value::Int(people as i64)])?;
    }
    writer.finish()
}

/// Saved shapes in a shared file (spec 6.8, 10.4): a key lists the shapes of the file groups it sees, and runs
/// them over the rows it reads.
#[test]
fn saved_shapes_in_a_shared_file_are_listed_by_their_groups() {
    let owner = jazmin::generate_key().unwrap();
    let key = || jazmin::generate_access_key(&owner).unwrap();
    let (south, finance, every_row) = (key(), key(), key());
    let grants = vec![
        grant(&south, named(&["ZA"]), named(&["*"])),
        Grant {
            files: Some(named(&["finance"])),
            ..grant(&finance, named(&["BW"]), Granted::All)
        },
        grant(&every_row, Granted::All, named(&["*", "hidden"])),
    ];
    let shapes = vec![
        SaveShape {
            default: true,
            description: Some("Everyone's".into()),
            ..save("Ids", r#"{"$rows":"id"}"#)
        },
        SaveShape {
            groups: vec!["finance".into()],
            default: true,
            ..save("Secrets", r#"{"$rows":{"id":"id","secret":"secret"}}"#)
        },
        SaveShape {
            groups: vec!["ZA".into(), "BW".into()],
            table: Some("countries".into()),
            ..save("Countries", r#"{"$rows":{"code":"country","people":"people"}}"#)
        },
        SaveShape {
            groups: vec!["BW".into()],
            ..save(
                "With country",
                r#"{"$rows":{"id":"id","in":{"$from":"countries","$on":{"country":"country"},"$one":"people"}}}"#,
            )
        },
    ];
    let bytes = shared_with_shapes(shapes, &owner, grants, &["ZA", "BW", "ZA"]).unwrap();
    // Who, with which key, and each shape it lists with what the shape gives.
    type View<'a> = (&'a str, &'a String, &'a [(&'a str, &'a str)]);
    let views: [View; 4] = [
        (
            "owner",
            &owner,
            &[
                ("Countries", r#"[{"code":"BW","people":1},{"code":"ZA","people":2}]"#),
                ("Ids", "[1,2,3]"),
                ("Secrets", r#"[{"id":1,"secret":0},{"id":2,"secret":10},{"id":3,"secret":20}]"#),
                ("With country", r#"[{"id":1,"in":2},{"id":2,"in":1},{"id":3,"in":2}]"#),
            ],
        ),
        ("south", &south, &[("Countries", r#"[{"code":"ZA","people":2}]"#), ("Ids", "[1,3]")]),
        (
            "finance",
            &finance,
            &[
                ("Countries", r#"[{"code":"BW","people":1}]"#),
                ("Ids", "[2]"),
                ("Secrets", r#"[{"id":2,"secret":10}]"#),
                ("With country", r#"[{"id":2,"in":1}]"#),
            ],
        ),
        (
            "every row",
            &every_row,
            &[
                ("Countries", r#"[{"code":"BW","people":1},{"code":"ZA","people":2}]"#),
                ("Ids", "[1,2,3]"),
                ("With country", r#"[{"id":1,"in":2},{"id":2,"in":1},{"id":3,"in":2}]"#),
            ],
        ),
    ];
    for (who, key, expected) in views {
        let reader = opened(&bytes, OpenOptions::key(key.clone())).unwrap_or_else(|error| panic!("{who}: {error}"));
        let shapes = reader.shapes().unwrap();
        assert_eq!(
            shapes.iter().map(|shape| shape.name.as_str()).collect::<Vec<_>>(),
            expected.iter().map(|e| e.0).collect::<Vec<_>>(),
            "{who}"
        );
        for (name, json) in expected {
            assert_eq!(reader.saved_shape_json(name, &ShapeOptions::default()).unwrap(), *json, "{who} {name}");
        }
        let ids = shapes.iter().find(|shape| shape.name == "Ids").unwrap();
        assert_eq!((ids.description.as_deref(), ids.default), (Some("Everyone's"), true), "{who}");
        assert!(reader.files().unwrap().is_empty(), "{who}");
    }
    let reader = opened(&bytes, OpenOptions::key(owner.clone())).unwrap();
    let verified = reader.verify().unwrap();
    assert_eq!((verified.checked_by, verified.unused_bytes), (CheckedBy::Signature, 0));
    assert!(!has(&bytes, b"finance") && !has(&bytes, b"Secrets") && !has(&bytes, b"$rows"));
}

/// Every key that sees a saved shape must see every column the shape uses (its text names them): a shape that
/// does not fit a key that sees it is refused, and the refusal names the shape, the key and how the key sees it.
#[test]
fn a_saved_shape_that_a_key_sees_and_cannot_run_is_refused() {
    let owner = jazmin::generate_key().unwrap();
    let holder = jazmin::generate_access_key(&owner).unwrap();
    let secret = |groups: &[&str]| SaveShape {
        groups: groups.iter().map(|group| (*group).to_owned()).collect(),
        ..save("Secrets", r#"{"$rows":{"id":"id","secret":"secret"}}"#)
    };
    let narrow = |rows: Granted, files: Option<Granted>| Grant {
        label: Some("Thandi".into()),
        files,
        ..grant(&holder, rows, named(&["*"]))
    };
    let refused = |shape: SaveShape, grant: Grant, countries: &[&str], how: &str| {
        let error = error_of(shared_with_shapes(vec![shape], &owner, vec![grant], countries), how);
        let Error::Validation(why) = &error else { panic!("{how}: {error}") };
        assert!(why.starts_with("Saved shape 'Secrets' doesn't fit access key "), "{why}");
        assert!(why.contains(&format!("(Thandi), which sees it ({how}): ")), "{why}");
        assert!(why.contains("secret"), "{why}");
        assert!(!why.contains("jza1-"), "{why}");
    };
    // For everyone; for a file group the key was granted, by name and with every file group; for a partition it
    // was granted, in the file or not; and for a partition the file has, when the key was granted every partition.
    refused(secret(&[]), narrow(named(&[]), None), &["ZA"], "a shape for everyone");
    refused(
        secret(&["finance"]),
        narrow(named(&[]), Some(named(&["finance"]))),
        &["ZA"],
        "file group 'finance'",
    );
    refused(secret(&["finance"]), narrow(named(&[]), Some(Granted::All)), &["ZA"], "file group 'finance'");
    refused(secret(&["audit", "ZA"]), narrow(named(&["ZA"]), None), &["ZA"], "file group 'ZA'");
    refused(secret(&["KE"]), narrow(named(&["KE"]), None), &["ZA"], "file group 'KE'");
    refused(secret(&["ZA"]), narrow(Granted::All, None), &["BW", "ZA"], "file group 'ZA'");
    // What is known before any row is refused before anything is written.
    let options = WriteOptions {
        shapes: vec![secret(&[])],
        key: Some(owner.clone()),
        access: Some(Access {
            masks: Vec::new(),
            partition_by: None,
            column_groups: vec![group("hidden", &["secret"])],
            grants: vec![narrow(named(&[]), None)],
        }),
        ..WriteOptions::default()
    };
    let columns = vec![column("id", Type::Int, false), column("secret", Type::Int, true)];
    let mut out = Vec::new();
    assert!(Writer::new(&mut out, columns, &options).is_err());
    assert!(out.is_empty());

    // A key that does not see the shape is no reason to refuse it; nor is one that sees its columns.
    let fits = |shape: SaveShape, grant: Grant, countries: &[&str], lists: bool| {
        let bytes = shared_with_shapes(vec![shape], &owner, vec![grant], countries).unwrap();
        let reader = opened(&bytes, OpenOptions::key(holder.clone())).unwrap();
        assert_eq!(reader.shapes().unwrap().len(), usize::from(lists));
    };
    fits(secret(&["finance"]), narrow(named(&["ZA"]), None), &["ZA"], false);
    fits(secret(&["finance"]), narrow(named(&["ZA"]), Some(named(&["audit"]))), &["ZA"], false);
    // Every partition, and the shape is for one the file has not.
    fits(secret(&["ZA"]), narrow(Granted::All, None), &["BW"], false);
    let wide = Grant {
        files: Some(named(&["finance"])),
        ..grant(&holder, named(&["ZA"]), Granted::All)
    };
    fits(secret(&["finance"]), wide, &["ZA"], true);
    // A grant whose time has passed when the file is written is left out, and so is not looked at.
    let passed = Grant {
        expires: Some(1000),
        ..narrow(named(&[]), None)
    };
    assert!(shared_with_shapes(vec![secret(&[])], &owner, vec![passed], &["ZA"]).is_ok());
}

/// `rust-shapes-access.jzm` is `js-shapes-access.jzm` as this writer writes it: the tables fixture shared with the
/// fixture grants, Sally's key also seeing the file group `finance`, with the saved shapes of `saved-shapes.json`.
/// Written again with `JAZMIN_WRITE_FIXTURES=1`; the other libraries read it.
#[test]
fn the_shared_fixture_with_saved_shapes_that_the_other_libraries_read() {
    let other = std::fs::read(fixture("js-shapes-access.jzm")).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let (mut tables, rows, metadata) = tables_fixture();
        for table in &mut tables {
            table.partition_by = Some("country".into());
        }
        tables[0].column_groups = vec![group("pii", &["balance", "blob"])];
        let given = Json::parse(&std::fs::read_to_string(fixture("saved-shapes.json")).unwrap()).unwrap();
        let text = |shape: &Json, name: &str| shape.get(name).and_then(Json::as_str).map(str::to_owned);
        let shapes = given.get("shapes").and_then(Json::as_array).unwrap().iter();
        let shapes = shapes.map(|shape| SaveShape {
            description: text(shape, "description"),
            default: shape.get("default").and_then(Json::as_bool).unwrap_or(false),
            table: text(shape, "table"),
            groups: shape
                .get("groups")
                .and_then(Json::as_array)
                .unwrap_or_default()
                .iter()
                .map(|group| group.as_str().unwrap().to_owned())
                .collect(),
            ..SaveShape::new(&text(shape, "name").unwrap(), shape.get("shape").unwrap().clone())
        });
        let mut grants = fixture_grants();
        grants[1].files = Some(named(&["finance"]));
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(metadata),
            key: Some(test_secret("key")),
            shapes: shapes.collect(),
            access: Some(Access {
                masks: Vec::new(),
                partition_by: None,
                column_groups: Vec::new(),
                grants,
            }),
            ..WriteOptions::default()
        };
        let mut writer = Writer::with_tables(Vec::new(), tables.clone(), &options).unwrap();
        for (n, table) in rows.iter().enumerate() {
            if n > 0 {
                writer.start_table(&tables[n].name).unwrap();
            }
            for row in table {
                writer.write_row(row.clone()).unwrap();
            }
        }
        std::fs::write(fixture("rust-shapes-access.jzm"), writer.finish().unwrap()).unwrap();
    }
    let bytes = std::fs::read(fixture("rust-shapes-access.jzm")).unwrap();
    let tokens = Json::parse(&std::fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let theirs = tokens
        .get("js-shapes-access.jzm")
        .and_then(|file| file.get("carol"))
        .and_then(Json::as_str)
        .unwrap();
    let with = |name: &str, token: &str| OpenOptions {
        unlock_token: (name == "carol").then(|| token.to_owned()),
        ..OpenOptions::key(test_secret(name))
    };
    let mut seen = Vec::new();
    for name in ["key", "bob", "sally", "carol", "erin"] {
        let reader = opened(&bytes, with(name, CAROL_TOKEN)).unwrap_or_else(|error| panic!("{name}: {error}"));
        let expected = opened(&other, with(name, theirs)).unwrap();
        assert_eq!(reader.shapes().unwrap(), expected.shapes().unwrap(), "{name}");
        for shape in reader.shapes().unwrap() {
            let run = |reader: &Reader| reader.saved_shape_json(&shape.name, &ShapeOptions::default()).unwrap();
            assert_eq!(run(&reader), run(&expected), "{name} {}", shape.name);
        }
        assert_eq!(reader.tables(), expected.tables(), "{name}");
        assert_eq!(reader.metadata(), expected.metadata(), "{name}");
        seen.push(reader.shapes().unwrap().len());
    }
    assert_eq!(seen, [5, 4, 4, 4, 4]);
    let owner = opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap();
    let verified = owner.verify().unwrap();
    assert_eq!((verified.checked_by, verified.unused_bytes), (CheckedBy::Signature, 0));
}

fn lock(id: &str, password: Option<&str>, unlock_token: Option<&str>) -> FileLock {
    FileLock {
        password: password.map(str::to_owned),
        unlock_token: unlock_token.map(str::to_owned),
        iterations: 1000,
        ..FileLock::new(id)
    }
}

fn locked(path: &str, id: &str, groups: &[&str]) -> StoreFile {
    StoreFile {
        lock: Some(id.into()),
        ..in_groups(path, groups)
    }
}

/// Locked stored files in a shared file (spec 6.8.1): a key that sees a locked file lists it with its lock, and
/// reads it once the lock is opened with its password, its unlock token, or both. The owner key opens every lock.
#[test]
fn locked_files_open_with_their_lock_only() {
    let owner = jazmin::generate_key().unwrap();
    let holder = jazmin::generate_access_key(&owner).unwrap();
    let (payroll, board) = (jazmin::generate_file_unlock_token().unwrap(), jazmin::generate_file_unlock_token().unwrap());
    assert!(payroll.starts_with("jzf1-") && payroll != board);
    let options = WriteOptions {
        key: Some(owner.clone()),
        package: Some(Package {
            key_service: Some("https://keys.example/jazmin".into()),
            ..Package::default()
        }),
        locks: vec![
            lock("contracts", Some("open-contracts"), None),
            FileLock {
                key_service: Some("https://pay.example/unlock".into()),
                ..lock("payroll", None, Some(&payroll))
            },
            lock("board", Some("board-password"), Some(&board)),
            // A lock no file uses is kept all the same.
            lock("spare", Some("spare-password"), None),
        ],
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("country".into()),
            column_groups: Vec::new(),
            grants: vec![grant(&holder, Granted::All, Granted::All)],
        }),
        ..WriteOptions::default()
    };
    let columns = vec![column("id", Type::Int, false), column("country", Type::String, false)];
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, columns, &options).unwrap();
    let big = pattern();
    writer.add_file(&stored("index.html"), b"<h1>Locks</h1>").unwrap();
    writer.add_file(&locked("contracts/za.txt", "contracts", &["ZA"]), b"Contract for ZA").unwrap();
    writer.add_file(&locked("contracts/terms.txt", "contracts", &[]), b"Terms").unwrap();
    writer.add_file(&locked("pay/slips.bin", "payroll", &["BW"]), &big).unwrap();
    writer.add_file(&locked("board/minutes.txt", "board", &[]), b"Minutes").unwrap();
    // The same bytes with no lock, and under another lock, are other contents: a lock is of a content.
    writer.add_file(&stored("terms-copy.txt"), b"Terms").unwrap();
    writer.add_file(&locked("board/terms.txt", "board", &[]), b"Terms").unwrap();
    for i in 0..10 {
        writer.write_row(vec![Value::Int(i), text(["ZA", "BW"][(i % 2) as usize])]).unwrap();
    }
    writer.finish().unwrap();
    let bytes = out;
    let content = |path: &str| -> Vec<u8> {
        match path {
            "index.html" => b"<h1>Locks</h1>".to_vec(),
            "contracts/za.txt" => b"Contract for ZA".to_vec(),
            "pay/slips.bin" => big.clone(),
            "board/minutes.txt" => b"Minutes".to_vec(),
            _ => b"Terms".to_vec(),
        }
    };
    let lock_of = |path: &str| match path {
        "contracts/za.txt" | "contracts/terms.txt" => Some("contracts"),
        "pay/slips.bin" => Some("payroll"),
        "board/minutes.txt" | "board/terms.txt" => Some("board"),
        _ => None,
    };

    // The access key lists every file with its lock, reads the files that have none, and no locked one.
    let reader = opened(&bytes, OpenOptions::key(holder.clone())).unwrap();
    assert_eq!(reader.writer_features(), ["file-locks"]);
    let files = reader.files().unwrap();
    assert_eq!(files.len(), 7);
    for file in &files {
        assert_eq!(file.lock.as_deref(), lock_of(&file.path), "{}", file.path);
        assert_eq!(file.size, content(&file.path).len() as u64, "{}", file.path);
        match file.lock {
            None => assert_eq!(reader.read_file(&file.path).unwrap(), content(&file.path)),
            Some(_) => assert!(matches!(reader.read_file(&file.path), Err(Error::FileLocked(_))), "{}", file.path),
        }
    }
    let listed = |reader: &Reader| -> Vec<(String, &'static str, bool, Option<String>)> {
        reader
            .locks()
            .unwrap()
            .into_iter()
            .map(|lock| (lock.id, lock.kind.name(), lock.unlocked, lock.key_service))
            .collect()
    };
    let service = |text: &str| Some(text.to_owned());
    assert_eq!(
        listed(&reader),
        [
            ("board".to_owned(), "both", false, service("https://keys.example/jazmin")),
            ("contracts".to_owned(), "password", false, None),
            ("payroll".to_owned(), "online", false, service("https://pay.example/unlock")),
        ]
    );
    // A wrong password or token opens nothing; what a lock needs is all it takes.
    assert!(matches!(reader.unlock("contracts", Some("open"), None), Err(Error::Key(_))));
    assert!(matches!(reader.unlock("payroll", None, Some(&board)), Err(Error::Key(_))));
    assert!(matches!(reader.unlock("board", Some("board-password"), None), Err(Error::Validation(_))));
    assert!(matches!(reader.unlock("board", Some("board-passwor"), Some(&board)), Err(Error::Key(_))));
    assert!(matches!(reader.unlock("spare", Some("spare-password"), None), Err(Error::Validation(_))));
    reader.unlock("contracts", Some("open-contracts"), None).unwrap();
    assert_eq!(reader.read_file("contracts/za.txt").unwrap(), b"Contract for ZA");
    assert_eq!(reader.read_file("contracts/terms.txt").unwrap(), b"Terms");
    assert!(matches!(reader.read_file("board/terms.txt"), Err(Error::FileLocked(_))));
    reader.unlock("payroll", None, Some(&payroll)).unwrap();
    assert_eq!(reader.read_file_range("pay/slips.bin", 262_100, Some(262_200)).unwrap(), big[262_100..262_200]);
    reader.unlock("board", Some("board-password"), Some(&board)).unwrap();
    for file in &files {
        assert_eq!(reader.read_file(&file.path).unwrap(), content(&file.path), "{}", file.path);
    }
    assert!(listed(&reader).iter().all(|lock| lock.2));

    // The owner reads every file with no password or token, and lists every lock, the one no file uses too.
    let reader = opened(&bytes, OpenOptions::key(owner.clone())).unwrap();
    for file in reader.files().unwrap() {
        assert_eq!(reader.read_file(&file.path).unwrap(), content(&file.path), "{}", file.path);
    }
    let ids: Vec<(String, bool)> = reader.locks().unwrap().into_iter().map(|lock| (lock.id, lock.unlocked)).collect();
    let open = |id: &str| (id.to_owned(), true);
    assert_eq!(ids, [open("board"), open("contracts"), open("payroll"), open("spare")]);
    let verified = reader.verify().unwrap();
    assert_eq!((verified.checked_by, verified.unused_bytes), (CheckedBy::Signature, 0));
    // Nothing of a password or of a token is in the file.
    for clear in ["open-contracts", "board-password", &payroll[5..], &board[5..]] {
        assert!(!has(&bytes, clear.as_bytes()), "{clear}");
    }
    // Two files with the same locks share no salt: each lock key is the file's own.
    let mut again = Vec::new();
    let mut writer = Writer::new(
        &mut again,
        vec![column("id", Type::Int, false), column("country", Type::String, false)],
        &options,
    )
    .unwrap();
    writer.add_file(&locked("contracts/terms.txt", "contracts", &[]), b"Terms").unwrap();
    writer.finish().unwrap();
    let other = opened(&again, OpenOptions::key(holder.clone())).unwrap();
    assert!(matches!(other.unlock("contracts", Some("board-password"), None), Err(Error::Key(_))));
    other.unlock("contracts", Some("open-contracts"), None).unwrap();
    assert_eq!(other.read_file("contracts/terms.txt").unwrap(), b"Terms");
    // A file with no locks names no writer feature.
    let plain = WriteOptions {
        locks: Vec::new(),
        package: None,
        ..options.clone()
    };
    let bytes = write(&[column("id", Type::Int, false), column("country", Type::String, false)], &[], &plain);
    assert!(opened(&bytes, OpenOptions::key(owner)).unwrap().writer_features().is_empty());
}

/// Locks that cannot be are refused before anything is written, and so is a file that names a lock it was not
/// given. A file that is not shared takes no locks: its one key would open them all.
#[test]
fn locks_that_cannot_be_are_refused() {
    let owner = jazmin::generate_key().unwrap();
    let token = jazmin::generate_file_unlock_token().unwrap();
    let columns = || vec![column("id", Type::Int, false)];
    let shared = |locks: Vec<FileLock>| WriteOptions {
        key: Some(owner.clone()),
        locks,
        access: Some(Access::default()),
        ..WriteOptions::default()
    };
    let refused = |options: WriteOptions, says: &str| {
        let mut out = Vec::new();
        let error = error_of(Writer::new(&mut out, columns(), &options).map(|_| ()), says);
        assert!(
            matches!(&error, Error::Validation(why) | Error::Key(why) if why.contains(says)),
            "{says}: {error}"
        );
        assert!(out.is_empty(), "{says}");
    };
    let long = "x".repeat(65);
    for (locks, says) in [
        (vec![lock("", Some("p"), None)], "A lock id is 1 to 64 characters"),
        (vec![lock(&long, Some("p"), None)], "A lock id is 1 to 64 characters"),
        (vec![lock("a", None, None)], "Lock 'a': give a password, an unlock token, or both"),
        (vec![lock("a", Some(""), None)], "Lock 'a': the password is empty"),
        (vec![lock("a", Some("p"), None), lock("a", Some("q"), None)], "Lock 'a' is given twice"),
        (
            vec![FileLock {
                iterations: 999,
                ..lock("a", Some("p"), None)
            }],
            "Lock 'a': iterations must be from 1000 to 10000000",
        ),
        (
            vec![FileLock {
                iterations: 10_000_001,
                ..lock("a", Some("p"), None)
            }],
            "Lock 'a': iterations must be from 1000 to 10000000",
        ),
        (vec![lock("a", None, Some("jzu1-AAAA"))], "Lock 'a': A file unlock token starts with 'jzf1-'"),
        (
            // The last character changed, to one it is not, so the checksum no longer fits.
            vec![lock(
                "a",
                None,
                Some(&format!("{}{}", &token[..token.len() - 1], if token.ends_with('A') { 'B' } else { 'A' })),
            )],
            "Lock 'a': Unlock token",
        ),
        (
            vec![FileLock {
                key_service: Some("https://keys.example/".into()),
                ..lock("a", Some("p"), None)
            }],
            "Lock 'a': keyService is for locks that take an unlock token",
        ),
        (
            vec![FileLock {
                key_service: Some("http://keys.example/".into()),
                ..lock("a", None, Some(&token))
            }],
            "Lock 'a': keyService must be an https address",
        ),
    ] {
        refused(shared(locks), says);
    }
    let not_shared = WriteOptions {
        key: Some(owner.clone()),
        locks: vec![lock("a", Some("p"), None)],
        ..WriteOptions::default()
    };
    refused(not_shared, "Locks need a file shared with access keys");
    let key_service = WriteOptions {
        package: Some(Package {
            key_service: Some("https://user@keys.example/".into()),
            ..Package::default()
        }),
        ..shared(Vec::new())
    };
    refused(key_service, "package.keyService must be an https address");
    // A file may name only a lock it was given.
    let mut writer = Writer::new(Vec::new(), columns(), &shared(vec![lock("a", Some("p"), None)])).unwrap();
    let error = error_of(writer.add_file(&locked("x.txt", "b", &[]), b"x"), "an unknown lock");
    assert!(matches!(&error, Error::Validation(why) if why == "File 'x.txt': no lock 'b' (a)"), "{error}");
    // In a file that is not shared a lock is refused there too.
    let mut writer = Writer::new(Vec::new(), columns(), &WriteOptions::default()).unwrap();
    assert!(matches!(writer.add_file(&locked("x.txt", "a", &[]), b"x"), Err(Error::Validation(_))));
    // The password and the token are not shown when the options are printed.
    let printed = format!("{:?}", shared(vec![lock("a", Some("secret-password"), Some(&token))]));
    assert!(!printed.contains("secret-password") && !printed.contains(&token[5..]), "{printed}");
}

/// `rust-locks-access.jzm` is `js-locks-access.jzm` as this writer writes it: its files and locks, the online ones
/// with the unlock tokens the suite lists for the JavaScript file, and its settings. Each key lists and opens what
/// it does in the JavaScript writer's file. Written again with `JAZMIN_WRITE_FIXTURES=1`.
#[test]
fn the_fixture_with_locks_that_the_other_libraries_read() {
    let other = std::fs::read(fixture("js-locks-access.jzm")).unwrap();
    let tokens = Json::parse(&std::fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let token = |file: &str, name: &str| tokens.get(file).and_then(|file| file.get(name)).and_then(Json::as_str).unwrap().to_owned();
    let (payroll, board) = (token("js-locks-access.jzm", "lock-payroll"), token("js-locks-access.jzm", "lock-board"));
    let source = opened(&other, OpenOptions::key(test_secret("key"))).unwrap();
    let table = source.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        let mut grants = fixture_grants();
        grants[0].files = Some(named(&["template"]));
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(source.metadata().clone()),
            indexes: table.indexes(),
            key: Some(test_secret("key")),
            package: Some(Package {
                entry: Some("index.html".into()),
                title: Some("Interop locks".into()),
                key_service: Some("https://keys.example/jazmin".into()),
                ..Package::default()
            }),
            // The locks of the JavaScript fixtures (js/test/fixture-helpers.js, FIXTURE_LOCKS).
            locks: vec![
                lock("contracts", Some("open-contracts"), None),
                FileLock {
                    key_service: Some("https://pay.example/unlock".into()),
                    ..lock("payroll", None, Some(&payroll))
                },
                lock("board", Some("board-password"), Some(&board)),
            ],
            access: Some(Access {
                masks: Vec::new(),
                partition_by: Some("country".into()),
                column_groups: vec![group("pii", &["balance", "blob"])],
                grants,
            }),
            ..WriteOptions::default()
        };
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, table.columns().to_vec(), &options).unwrap();
        // The files of js/test/fixture-helpers.js, lockFixtureFiles.
        let slips: Vec<u8> = (0..600_000u32).map(|i| ((i * 17 + 3) & 255) as u8).collect();
        writer.add_file(&stored("index.html"), b"<h1>JAZMIN locks</h1>").unwrap();
        writer
            .add_file(&in_groups("img/logo.svg", &["template"]), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
            .unwrap();
        writer.add_file(&locked("contracts/za.txt", "contracts", &["ZA"]), b"Contract for ZA").unwrap();
        writer
            .add_file(&locked("contracts/terms.txt", "contracts", &[]), b"Terms for every reader")
            .unwrap();
        writer.add_file(&locked("pay/slips.bin", "payroll", &["BW", "NA"]), &slips).unwrap();
        writer.add_file(&locked("board/minutes.txt", "board", &[]), b"Minutes of the board").unwrap();
        for row in &rows {
            writer.write_row(row.clone()).unwrap();
        }
        writer.finish().unwrap();
        std::fs::write(fixture("rust-locks-access.jzm"), out).unwrap();
    }
    let bytes = std::fs::read(fixture("rust-locks-access.jzm")).unwrap();
    let carol = token("js-locks-access.jzm", "carol");
    let with = |name: &str, token: &str| OpenOptions {
        unlock_token: (name == "carol").then(|| token.to_owned()),
        ..OpenOptions::key(test_secret(name))
    };
    let mut seen = Vec::new();
    for name in ["key", "bob", "sally", "carol", "erin"] {
        let reader = opened(&bytes, with(name, CAROL_TOKEN)).unwrap_or_else(|error| panic!("{name}: {error}"));
        let expected = opened(&other, with(name, &carol)).unwrap();
        assert_eq!(reader.files().unwrap(), expected.files().unwrap(), "{name}");
        assert_eq!(reader.locks().unwrap(), expected.locks().unwrap(), "{name}");
        assert_eq!(reader.package().unwrap(), expected.package().unwrap(), "{name}");
        assert_eq!(reader.writer_features(), expected.writer_features(), "{name}");
        for lock in reader.locks().unwrap().iter().filter(|lock| !lock.unlocked) {
            let (password, token) = match lock.id.as_str() {
                "contracts" => (Some("open-contracts"), None),
                "payroll" => (None, Some(payroll.as_str())),
                _ => (Some("board-password"), Some(board.as_str())),
            };
            reader.unlock(&lock.id, password, token).unwrap();
            expected.unlock(&lock.id, password, token).unwrap();
        }
        for file in reader.files().unwrap() {
            assert_eq!(
                reader.read_file(&file.path).unwrap(),
                expected.read_file(&file.path).unwrap(),
                "{name} {}",
                file.path
            );
        }
        seen.push((reader.files().unwrap().len(), reader.locks().unwrap().len()));
    }
    assert_eq!(seen, [(6, 3), (5, 2), (4, 3), (5, 3), (5, 3)]);
    let owner = opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap();
    let verified = owner.verify().unwrap();
    assert_eq!((verified.checked_by, verified.unused_bytes), (CheckedBy::Signature, 0));
    assert_eq!(all_rows(&owner), rows);
}

// ---- masked columns (spec 7.6.8) ----

fn masked_names(table: &jazmin::Table) -> Vec<(String, bool)> {
    table.masked().unwrap().into_iter().map(|m| (m.column, m.lock.unlocked)).collect()
}

fn column_names(table: &jazmin::Table) -> Vec<String> {
    table.columns().iter().map(|c| c.name.clone()).collect()
}

fn column_values(table: &jazmin::Table, column: &str) -> jazmin::Result<Vec<Value>> {
    let query = Query {
        select: Some(vec![column.into()]),
        ..Query::default()
    };
    Ok(table.rows(&query)?.rows.into_iter().map(|mut row| row.remove(0)).collect())
}

/// A table with a card number masked under a password (showing its form and last digits), and a salary masked under
/// an unlock token in the rows with an id of 2 or more (showing nothing).
fn masked_options(token: &str) -> (Vec<Column>, WriteOptions) {
    let columns = vec![
        column("id", Type::Int, false),
        column("card", Type::String, true),
        column("salary", Type::Float, true),
        column("country", Type::String, true),
    ];
    let options = WriteOptions {
        key: Some(test_secret("key")),
        locks: vec![lock("cards", Some("open-cards"), None), lock("pay", None, Some(token))],
        access: Some(Access {
            partition_by: Some("country".into()),
            masks: vec![
                Mask {
                    show: MaskShow::KeepFormat { last: 4 },
                    ..Mask::new("card", "cards")
                },
                Mask {
                    rows: Some(Json::parse("{\"id\":{\"gte\":2}}").unwrap()),
                    ..Mask::new("salary", "pay")
                },
            ],
            grants: vec![
                grant(&test_secret("bob"), Granted::All, named(&["*", "mask.card"])),
                grant(&test_secret("sally"), Granted::All, Granted::All),
                grant(&test_secret("erin"), Granted::All, named(&["*"])),
            ],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    (columns, options)
}

fn masked_file(token: &str) -> Vec<u8> {
    let (columns, options) = masked_options(token);
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, columns, &options).unwrap();
    assert_eq!(
        writer.columns().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["id", "card", "salary", "country", "card_shown", "salary_unmasked"]
    );
    for i in 0..4i64 {
        let row = vec![
            Value::Int(i),
            Value::String(format!("4111-1111-1111-482{i}")),
            Value::Float(i as f64 * 1000.5),
            Value::String("ZA".into()),
        ];
        writer.write_row(row).unwrap();
    }
    // A row with the columns the masks add is taken too: what they hold is made again.
    let full = vec![
        Value::Int(4),
        Value::Null,
        Value::Float(9.0),
        Value::String("ZA".into()),
        Value::String("given".into()),
        Value::Float(1.0),
    ];
    writer.write_row(full).unwrap();
    let short = writer.write_row(vec![Value::Int(5)]).unwrap_err();
    assert_eq!(short.to_string(), "A row has 1 values and the table 6 columns");
    writer.finish().unwrap();
    out
}

#[test]
fn masked_columns_are_seen_masked_until_their_lock_opens() {
    let token = jazmin::generate_file_unlock_token().unwrap();
    let bytes = masked_file(&token);
    let open = |who: &str| opened(&bytes, OpenOptions::key(test_secret(who))).unwrap();
    let text = |s: &str| Value::String(s.into());
    // The owner reads every column, and is told which are masked for others.
    let owner = open("key");
    assert_eq!(owner.writer_features(), ["file-locks", "masked-columns"]);
    let table = owner.table(None).unwrap();
    assert_eq!(column_names(&table), ["id", "card", "salary", "country", "card_shown", "salary_unmasked"]);
    assert_eq!(masked_names(&table), [("card".to_owned(), true), ("salary".to_owned(), true)]);
    let shown: Vec<Value> = (0..4).map(|i| text(&format!("••••-••••-••••-482{i}"))).chain([Value::Null]).collect();
    assert_eq!(column_values(&table, "card_shown").unwrap(), shown);
    // The rows with an id under 2 are not masked: their salaries are in the unmasked column, and the given values of
    // the columns the masks add are made again.
    assert_eq!(
        column_values(&table, "salary").unwrap(),
        [Value::Null, Value::Null, Value::Float(2001.0), Value::Float(3001.5), Value::Float(9.0)]
    );
    assert_eq!(
        column_values(&table, "salary_unmasked").unwrap(),
        [Value::Float(0.0), Value::Float(1000.5), Value::Null, Value::Null, Value::Null]
    );
    type Listed = (String, String, Option<String>, Option<String>, usize);
    let masks: Vec<Listed> = table
        .masked()
        .unwrap()
        .into_iter()
        .map(|m| (m.column, m.group, m.shown, m.unmasked, m.at))
        .collect();
    assert_eq!(
        masks,
        [
            ("card".into(), "mask.card".into(), Some("card_shown".into()), None, 1),
            ("salary".into(), "mask.salary".into(), None, Some("salary_unmasked".into()), 2)
        ]
    );
    // Bob was granted the card, masked: he reads what it shows, and the card once he opens its lock.
    let bob = open("bob");
    let before = bob.table(None).unwrap();
    assert_eq!(column_names(&before), ["id", "country", "card_shown"]);
    assert_eq!(masked_names(&before), [("card".to_owned(), false)]);
    // Where it was defined: after id, the one column before it that Bob reads.
    assert_eq!(before.masked().unwrap()[0].at, 1);
    assert_eq!(column_values(&before, "card_shown").unwrap(), shown);
    assert_eq!(column_values(&before, "card").unwrap_err().kind(), "validation");
    assert_eq!(bob.locks().unwrap().into_iter().map(|l| l.id).collect::<Vec<_>>(), ["cards"]);
    assert_eq!(
        bob.unlock("cards", Some("open-card"), None).unwrap_err().to_string(),
        "Wrong password for lock 'cards'"
    );
    bob.unlock("cards", Some("open-cards"), None).unwrap();
    let after = bob.table(None).unwrap();
    assert_eq!(column_names(&after), ["id", "card", "country", "card_shown"]);
    let cards: Vec<Value> = (0..4).map(|i| text(&format!("4111-1111-1111-482{i}"))).chain([Value::Null]).collect();
    assert_eq!(column_values(&after, "card").unwrap(), cards);
    // Sally was granted every group: both masked, the unmasked salaries readable, the rest once the token is given.
    let sally = open("sally");
    let table = sally.table(None).unwrap();
    assert_eq!(column_names(&table), ["id", "country", "card_shown", "salary_unmasked"]);
    assert_eq!(masked_names(&table), [("card".to_owned(), false), ("salary".to_owned(), false)]);
    assert_eq!(table.masked().unwrap().iter().map(|m| m.at).collect::<Vec<_>>(), [1, 1]);
    assert_eq!(column_values(&table, "salary_unmasked").unwrap()[1], Value::Float(1000.5));
    let wrong = jazmin::generate_file_unlock_token().unwrap();
    assert_eq!(
        sally.unlock("pay", None, Some(&wrong)).unwrap_err().to_string(),
        "Wrong unlock token for lock 'pay'"
    );
    sally.unlock("pay", None, Some(&token)).unwrap();
    assert_eq!(column_values(&sally.table(None).unwrap(), "salary").unwrap()[3], Value::Float(3001.5));
    // Erin was granted none: to her the file has no masked column, no lock, and none of the columns they add.
    let erin = open("erin");
    let table = erin.table(None).unwrap();
    assert_eq!(column_names(&table), ["id", "country"]);
    assert!(table.masked().unwrap().is_empty());
    assert!(erin.locks().unwrap().is_empty());
}

#[test]
fn masks_that_cannot_be_are_refused() {
    let token = jazmin::generate_file_unlock_token().unwrap();
    let refused = |change: &dyn Fn(&mut Vec<Column>, &mut WriteOptions)| {
        let (mut columns, mut options) = masked_options(&token);
        change(&mut columns, &mut options);
        error_of(Writer::new(Vec::new(), columns, &options), "masks").to_string()
    };
    fn masks(options: &mut WriteOptions) -> &mut Vec<Mask> {
        &mut options.access.as_mut().unwrap().masks
    }
    let rows = |text: &str| Some(Json::parse(text).unwrap());
    type Change<'a> = Box<dyn Fn(&mut Vec<Column>, &mut WriteOptions) + 'a>;
    let cases: Vec<(Change, &str)> = vec![
        (Box::new(|_, o| masks(o)[0].column = "nope".into()), "Column 'nope': mask: no column 'nope'"),
        (
            Box::new(|c, o| {
                c.push(column("extra", Type::Json, true));
                masks(o)[0].column = "extra".into();
            }),
            "Column 'extra': mask: a json column can't be masked",
        ),
        (
            Box::new(|_, o| masks(o)[0].lock = "other".into()),
            "Column 'card': mask: no lock 'other' (locks: cards, pay)",
        ),
        (
            Box::new(|_, o| {
                o.locks.clear();
                masks(o).truncate(1);
            }),
            "Column 'card': mask: no lock 'cards' (no locks given)",
        ),
        (
            Box::new(|_, o| masks(o)[0].lock = String::new()),
            "Column 'card': mask needs the lock that opens it (one of locks)",
        ),
        (
            Box::new(|_, o| masks(o)[0].show = MaskShow::Last(65)),
            "Column 'card': mask: show.last must be a whole number from 0 to 64",
        ),
        (
            Box::new(|_, o| masks(o)[0].show = MaskShow::FirstLast { first: 65, last: 0 }),
            "Column 'card': mask: show.first must be a whole number from 0 to 64",
        ),
        (
            Box::new(|_, o| masks(o)[0].show = MaskShow::Column("x".into())),
            "Column 'card': mask: show.column 'x' is not a column",
        ),
        (Box::new(|_, o| masks(o)[1].column = "card".into()), "Column 'card' is masked twice"),
        (
            Box::new(|c, _| c.push(column("card_shown", Type::String, true))),
            "Column 'card': mask: a column 'card_shown' is there already; name the column the shown values are made in with MaskShow::Column, or rename it",
        ),
        (
            Box::new(|c, _| c.push(column("salary_unmasked", Type::Float, true))),
            "Column 'salary': mask: a column 'salary_unmasked' is there already, for the rows that aren't masked: rename it",
        ),
        (Box::new(|_, o| masks(o)[1].rows = rows("{\"nope\":1}")), "Column 'salary': mask: rows: "),
        (
            Box::new(|_, o| masks(o)[0].column = "country".into()),
            "The partition column 'country' must stay in the default column group",
        ),
        (
            Box::new(|_, o| o.access.as_mut().unwrap().column_groups.push(group("pii", &["card"]))),
            "Column 'card' is in two column groups",
        ),
        (
            Box::new(|_, o| o.access.as_mut().unwrap().grants[0].columns = named(&["*", "mask.cards"])),
            "grant 0: unknown column group 'mask.cards'",
        ),
    ];
    for (n, (change, expected)) in cases.into_iter().enumerate() {
        let message = refused(&*change);
        assert!(message.starts_with(expected), "case {n}: {message}");
    }
    // Masked columns are of a shared file.
    let table = |name: &str| WriteTable {
        name: name.into(),
        columns: vec![column("id", Type::Int, false), column("card", Type::String, true)],
        masks: vec![Mask::new("card", "cards")],
        ..WriteTable::default()
    };
    let plain = WriteOptions {
        key: Some(test_secret("key")),
        ..WriteOptions::default()
    };
    assert_eq!(
        error_of(Writer::with_tables(Vec::new(), vec![table("a")], &plain), "no access").to_string(),
        "Column 'card': masked columns need an access-controlled file (spec 7.6.8): only its keys can be given a column masked"
    );
    // With tables, each table has its own masks, and a masked group is of one table.
    let (_, mut options) = masked_options(&token);
    options.access.as_mut().unwrap().partition_by = None;
    assert_eq!(
        error_of(Writer::with_tables(Vec::new(), vec![table("a")], &options), "masks of the file").to_string(),
        "With tables, give masks in each table"
    );
    let shared = WriteOptions {
        access: Some(Access {
            masks: Vec::new(),
            ..options.access.clone().unwrap()
        }),
        ..options.clone()
    };
    let shared = WriteOptions {
        access: Some(Access {
            partition_by: None,
            grants: Vec::new(),
            ..shared.access.clone().unwrap()
        }),
        ..shared
    };
    assert_eq!(
        error_of(Writer::with_tables(Vec::new(), vec![table("a"), table("b")], &shared), "two tables").to_string(),
        "Column 'card': a masked column group is of one table ('mask.card' is in two)"
    );
    let mut b = table("b");
    b.masks[0].lock = "nope".into();
    assert_eq!(
        error_of(Writer::with_tables(Vec::new(), vec![table("a"), b], &shared), "in a table").to_string(),
        "Table 'b': Column 'card': mask: no lock 'nope' (locks: cards, pay)"
    );
}

/// rust-masks-access.jzm: the dataset with the masked columns of js-masks-access.jzm (js/test/fixture-helpers.js,
/// maskFixtureColumns, MASK_LOCKS and masksAccessFixture), with its unlock tokens. Each key sees the same columns,
/// masked columns and rows as in the JavaScript file, before and after it opens the locks it sees.
#[test]
fn the_fixture_with_masked_columns_that_the_other_libraries_read() {
    let other = std::fs::read(fixture("js-masks-access.jzm")).unwrap();
    let tokens = Json::parse(&std::fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let token = |name: &str| {
        let of_file = tokens.get("js-masks-access.jzm").unwrap();
        of_file.get(name).and_then(Json::as_str).unwrap().to_owned()
    };
    let (names, dates) = (token("lock-names"), token("lock-dates"));
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        // The dataset's rows and columns as they are before any masking: those of the locks fixture.
        let source = opened(&std::fs::read(fixture("js-locks-access.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
        let table = source.table(None).unwrap();
        let rows = table.rows(&Query::default()).unwrap().rows;
        let mut grants = fixture_grants();
        grants[0].columns = named(&["*", "mask.score", "mask.name"]);
        let options = WriteOptions {
            chunk_rows: 64,
            metadata: Some(source.metadata().clone()),
            indexes: table.indexes(),
            key: Some(test_secret("key")),
            locks: vec![
                lock("scores", Some("see-scores"), None),
                lock("names", None, Some(&names)),
                lock("dates", Some("see-dates"), Some(&dates)),
            ],
            access: Some(Access {
                partition_by: Some("country".into()),
                column_groups: vec![group("pii", &["balance", "blob"])],
                grants,
                masks: vec![
                    Mask::new("score", "scores"),
                    Mask {
                        show: MaskShow::FirstLast { first: 1, last: 2 },
                        rows: Some(Json::parse("{\"id\":{\"gte\":100}}").unwrap()),
                        ..Mask::new("name", "names")
                    },
                    Mask::new("joined", "dates"),
                ],
            }),
            ..WriteOptions::default()
        };
        let mut out = Vec::new();
        let mut writer = Writer::new(&mut out, table.columns().to_vec(), &options).unwrap();
        for row in rows {
            writer.write_row(row).unwrap();
        }
        writer.finish().unwrap();
        std::fs::write(fixture("rust-masks-access.jzm"), out).unwrap();
    }
    let bytes = std::fs::read(fixture("rust-masks-access.jzm")).unwrap();
    let carol = token("carol");
    let with = |name: &str, token: &str| OpenOptions {
        unlock_token: (name == "carol").then(|| token.to_owned()),
        ..OpenOptions::key(test_secret(name))
    };
    let mut seen = Vec::new();
    for name in ["key", "bob", "sally", "carol", "erin"] {
        let reader = opened(&bytes, with(name, CAROL_TOKEN)).unwrap_or_else(|error| panic!("{name}: {error}"));
        let expected = opened(&other, with(name, &carol)).unwrap();
        assert_eq!(reader.writer_features(), expected.writer_features(), "{name}");
        assert_eq!(reader.locks().unwrap(), expected.locks().unwrap(), "{name}");
        let same = |reader: &Reader, expected: &Reader, when: &str| {
            let (mine, theirs) = (reader.table(None).unwrap(), expected.table(None).unwrap());
            assert_eq!(mine.columns(), theirs.columns(), "{name} {when}");
            assert_eq!(mine.masked().unwrap(), theirs.masked().unwrap(), "{name} {when}");
            assert_eq!(all_rows(reader), all_rows(expected), "{name} {when}");
        };
        same(&reader, &expected, "before");
        let locks = reader.locks().unwrap();
        for lock in locks.iter().filter(|lock| !lock.unlocked) {
            let (password, token) = match lock.id.as_str() {
                "scores" => (Some("see-scores"), None),
                "names" => (None, Some(names.as_str())),
                _ => (Some("see-dates"), Some(dates.as_str())),
            };
            reader.unlock(&lock.id, password, token).unwrap();
            expected.unlock(&lock.id, password, token).unwrap();
        }
        same(&reader, &expected, "after");
        seen.push((reader.table(None).unwrap().masked().unwrap().len(), locks.len()));
    }
    assert_eq!(seen, [(3, 3), (2, 2), (3, 3), (0, 0), (0, 0)]);
}

/// A masked column whose shown values the owner gives, in a column of the table (\`MaskShow::Column\`): the writer
/// adds no column and keeps the owner's values, which stay in the owner's group.
#[test]
fn a_masked_column_can_show_a_column_the_owner_fills() {
    let columns = vec![
        column("id", Type::Int, false),
        column("card", Type::String, true),
        column("hint", Type::String, true),
    ];
    let options = WriteOptions {
        key: Some(test_secret("key")),
        locks: vec![lock("cards", Some("open-cards"), None)],
        access: Some(Access {
            masks: vec![Mask {
                show: MaskShow::Column("hint".into()),
                ..Mask::new("card", "cards")
            }],
            grants: vec![
                grant(&test_secret("bob"), Granted::All, named(&["*", "mask.card"])),
                grant(&test_secret("erin"), Granted::All, named(&["*"])),
            ],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, columns, &options).unwrap();
    assert_eq!(writer.columns().len(), 3);
    for (i, hint) in ["visa", "amex"].iter().enumerate() {
        let row = vec![Value::Int(i as i64), Value::String(format!("card {i}")), Value::String((*hint).into())];
        writer.write_row(row).unwrap();
    }
    writer.finish().unwrap();
    let hints = vec![Value::String("visa".into()), Value::String("amex".into())];
    for who in ["key", "bob", "erin"] {
        let reader = opened(&out, OpenOptions::key(test_secret(who))).unwrap();
        let table = reader.table(None).unwrap();
        assert_eq!(column_values(&table, "hint").unwrap(), hints, "{who}");
        let shown: Vec<Option<String>> = table.masked().unwrap().into_iter().map(|m| m.shown).collect();
        assert_eq!(shown, if who == "erin" { vec![] } else { vec![Some("hint".to_owned())] }, "{who}");
    }
}

/// `spec/fixtures/rust-regrouped-access.jzm`: the shared dataset as `js-regrouped-access.jzm` has it, written with
/// `regroup` from rows whose countries come mixed: chunks of 64 rows, each country's rows together, in the order the
/// JavaScript and .NET writers keep. The other libraries read it in their own tests and in the conformance suite.
/// `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_regrouped_fixture_keeps_the_order_of_the_other_libraries() {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let rows = table.rows(&Query::default()).unwrap().rows;
    let options = WriteOptions {
        chunk_rows: 64,
        metadata: Some(source.metadata().clone()),
        indexes: table.indexes(),
        key: Some(test_secret("key")),
        regroup: true,
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("country".into()),
            column_groups: vec![group("pii", &["balance", "blob"])],
            grants: fixture_grants(),
        }),
        ..WriteOptions::default()
    };
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::write(fixture("rust-regrouped-access.jzm"), write(table.columns(), &rows, &options)).unwrap();
    }
    let ids = |bytes: &[u8], key: &str| -> Vec<Value> {
        let reader = opened(bytes, OpenOptions::key(test_secret(key))).unwrap();
        let rows = reader.table(None).unwrap().rows(&Query::default()).unwrap().rows;
        rows.into_iter().map(|row| row[0].clone()).collect()
    };
    let theirs = std::fs::read(fixture("js-regrouped-access.jzm")).unwrap();
    for bytes in [
        std::fs::read(fixture("rust-regrouped-access.jzm")).unwrap(),
        write(table.columns(), &rows, &options),
    ] {
        // The rows were given mixed: stored grouped, as the JavaScript writer stores them, for each key.
        for key in ["key", "bob", "sally"] {
            assert_eq!(ids(&bytes, key), ids(&theirs, key), "{key}");
        }
        let written = opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap();
        assert_eq!(written.verify().unwrap().checked_by, CheckedBy::Signature);
        let mut mine = written.table(None).unwrap().rows(&Query::default()).unwrap().rows;
        let mut given = rows.clone();
        let id = |row: &Vec<Value>| match row[0] {
            Value::Int(id) => id,
            _ => panic!("an id"),
        };
        mine.sort_by_key(id);
        given.sort_by_key(id);
        assert_eq!(mine, given);
    }
    assert_ne!(
        ids(&theirs, "key"),
        rows.iter().map(|row| row[0].clone()).collect::<Vec<_>>(),
        "the rows came mixed"
    );
}

/// `regroup` needs a shared file with a partition column, and a sort order that starts with it, or none.
#[test]
fn regroup_is_refused_where_it_would_change_nothing_or_break_the_order() {
    let columns = vec![column("id", Type::Int, false), column("country", Type::String, false)];
    let owner = test_secret("key");
    let shared = |partition_by: Option<&str>| Access {
        partition_by: partition_by.map(str::to_owned),
        grants: vec![grant(&test_secret("bob"), Granted::All, Granted::All)],
        ..Access::default()
    };
    let options = |access: Option<Access>, sorted_by: &[&str]| WriteOptions {
        key: Some(owner.clone()),
        regroup: true,
        access,
        sorted_by: sorted_by.iter().map(|name| (*name).to_owned()).collect(),
        ..WriteOptions::default()
    };
    let refused = |options: WriteOptions| match Writer::new(Vec::new(), columns.clone(), &options) {
        Err(Error::Validation(message)) => message,
        other => panic!("{:?}", other.map(|_| ())),
    };
    assert_eq!(refused(options(None, &[])), "regroup applies to access-controlled files with partition_by");
    assert_eq!(
        refused(options(Some(shared(None)), &[])),
        "regroup applies to access-controlled files with partition_by"
    );
    assert_eq!(
        refused(options(Some(shared(Some("country"))), &["id"])),
        "regroup would break the sort order [id]: it needs no sorted_by, or one that starts with the partition column \
         'country' (then rows are already grouped)"
    );
    // Sorted by the partition column: the rows come grouped, and are written as they come.
    let mut writer = Writer::new(Vec::new(), columns.clone(), &options(Some(shared(Some("country"))), &["country", "id"])).unwrap();
    for (id, country) in [(2, "BW"), (1, "NA"), (3, "ZA")] {
        writer.write_row(vec![Value::Int(id), Value::String(country.into())]).unwrap();
    }
    let reader = opened(&writer.finish().unwrap(), OpenOptions::key(owner.clone())).unwrap();
    let ids: Vec<Value> = reader
        .table(None)
        .unwrap()
        .rows(&Query::default())
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row[0].clone())
        .collect();
    assert_eq!(ids, [Value::Int(2), Value::Int(1), Value::Int(3)]);
}

/// A writer says how far it is after each chunk of rows and each index, and what its listener refuses stops it.
#[test]
fn a_writer_reports_each_chunk_and_index_and_can_be_stopped() {
    let columns = [column("id", Type::Int, false), column("name", Type::String, false)];
    let options = WriteOptions {
        chunk_rows: 100,
        indexes: ["id", "name"]
            .map(|column| Index {
                column: column.into(),
                kind: "sorted".into(),
            })
            .to_vec(),
        ..WriteOptions::default()
    };
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = seen.clone();
    let mut writer = Writer::new(Vec::new(), columns.to_vec(), &options).unwrap();
    writer.on_progress(move |at| {
        heard.lock().unwrap().push((at.stage.name(), at.done, at.total));
        Ok(())
    });
    for id in 0..250 {
        writer.write_row(vec![Value::Int(id), Value::String(format!("n{id}"))]).unwrap();
        // Only whole chunks are reported while rows come.
        assert_eq!(seen.lock().unwrap().len() as i64, (id + 1) / 100, "after row {id}");
    }
    let file = writer.finish().unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            ("write", 100, None),
            ("write", 200, None),
            ("write", 250, None),
            ("indexes", 1, Some(2)),
            ("indexes", 2, Some(2))
        ]
    );
    assert_eq!(Reader::open(file).unwrap().table(None).unwrap().row_count(), 250);

    let mut writer = Writer::new(Vec::new(), columns.to_vec(), &options).unwrap();
    writer.on_progress(|at| match at.done {
        200 => Err(Error::Validation("enough".into())),
        _ => Ok(()),
    });
    let stopped = (0..250)
        .map(|id| writer.write_row(vec![Value::Int(id), Value::String(format!("n{id}"))]))
        .find(Result::is_err);
    assert_eq!(stopped.unwrap().unwrap_err().to_string(), "enough");
}

// ---- Per-file enrichment on embedded files (spec 6.8): group_actions and page, surfaced in the public API ----

/// Builds a shared file whose `report.html` is seen through two file groups (ZA and the file group `template`)
/// with per-group actions that differ, and which is a page of the document. Bob is granted ZA and `template`, so
/// he sees the file through both; Sally is granted neither. The owner key opens every group.
fn enriched_shared_file() -> Vec<u8> {
    let mut grants = fixture_grants();
    grants[0].files = Some(named(&["template"])); // Bob also sees the 'template' file group
    let options = WriteOptions {
        chunk_rows: 64,
        key: Some(test_secret("key")),
        package: Some(Package {
            entry: Some("index.html".into()),
            title: Some("Enriched".into()),
            ..Package::default()
        }),
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("country".into()),
            column_groups: Vec::new(),
            grants,
        }),
        ..WriteOptions::default()
    };
    let columns = vec![column("id", Type::Int, false), column("country", Type::String, false)];
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, columns, &options).unwrap();
    writer.add_file(&stored("index.html"), b"<h1>Enriched</h1>").unwrap();
    let report = StoreFile {
        group_actions: vec![
            (
                "ZA".into(),
                GroupFileActions {
                    actions: vec![("print".into(), false), ("pdf".into(), false)],
                    pdf: None,
                },
            ),
            (
                "template".into(),
                GroupFileActions {
                    actions: vec![("print".into(), true)],
                    pdf: None,
                },
            ),
        ],
        page: Some(GroupPage {
            title: "Report".into(),
            order: Some(2),
            ..GroupPage::default()
        }),
        ..in_groups("report.html", &["ZA", "template"])
    };
    writer.add_file(&report, b"<h1>Report</h1>").unwrap();
    for i in 0..30 {
        writer.write_row(vec![Value::Int(i), text(["ZA", "BW", "NA"][(i % 3) as usize])]).unwrap();
    }
    writer.finish().unwrap();
    out
}

/// The owner surfaces a shared file's groups, its per-group actions (when they differ), and its page (spec 6.8).
#[test]
fn the_owner_surfaces_group_actions_groups_and_page() {
    let bytes = enriched_shared_file();
    let owner = opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap();
    let files = owner.files().unwrap();
    let report = files.iter().find(|f| f.path == "report.html").expect("the owner sees report.html");
    assert_eq!(report.groups.as_deref(), Some(&["ZA".to_owned(), "template".to_owned()][..]));
    let group_actions = report.group_actions.as_ref().expect("the owner sees each group's actions when they differ");
    assert_eq!(group_actions.get("ZA").unwrap().to_string(), r#"{"print":false,"pdf":false}"#);
    assert_eq!(group_actions.get("template").unwrap().to_string(), r#"{"print":true}"#);
    assert_eq!(report.page.as_ref().unwrap().to_string(), r#"{"title":"Report","order":2}"#);
    // Seen through both groups the owner may do what either allows: print (true in template) and pdf (allowed, left out by one).
    assert_eq!(report.actions.to_string(), r#"{"print":true}"#);
}

/// A key that sees the file through several groups gets the union of their actions, the page, but no groups or
/// group_actions (those are the owner's); a key that sees neither group does not see the file at all (spec 6.8).
#[test]
fn a_multi_group_key_gets_the_union_and_a_single_group_key_does_not_see_it() {
    let bytes = enriched_shared_file();
    let bob = opened(&bytes, OpenOptions::key(test_secret("bob"))).unwrap();
    let files = bob.files().unwrap();
    let report = files
        .iter()
        .find(|f| f.path == "report.html")
        .expect("Bob sees report.html through ZA and template");
    assert_eq!(report.actions.to_string(), r#"{"print":true}"#);
    assert!(report.group_actions.is_none(), "only the owner sees group_actions");
    assert!(report.groups.is_none(), "an access key is not told the groups");
    assert!(report.page.is_some(), "the page is surfaced to a key that sees the file");
    // Sally is granted BW and NA, neither ZA nor template: the file is, to her, not there.
    let sally = opened(&bytes, OpenOptions::key(test_secret("sally"))).unwrap();
    assert!(sally.files().unwrap().iter().all(|f| f.path != "report.html"));
}

/// A file that is not shared (a file with a key): every library surfaces its groups (spec 6.8).
#[test]
fn a_single_key_file_surfaces_its_groups() {
    let reader = opened(&std::fs::read(fixture("js-files-key.jzm")).unwrap(), OpenOptions::key(test_secret("key"))).unwrap();
    let files = reader.files().unwrap();
    let by = |path: &str| files.iter().find(|f| f.path == path).unwrap();
    assert_eq!(by("docs/za.bin").groups.as_deref(), Some(&["ZA".to_owned()][..]));
    assert_eq!(by("docs/shared.bin").groups.as_deref(), Some(&["BW".to_owned(), "NA".to_owned()][..]));
    assert_eq!(by("index.html").groups.as_deref(), Some(&["*".to_owned()][..]));
    // A file that is not shared is not told group_actions or a page.
    assert!(by("index.html").group_actions.is_none());
    assert!(by("index.html").page.is_none());
}

/// group_actions and a page need an access-controlled file: a file that is not shared refuses them (spec 6.8).
#[test]
fn group_actions_and_page_need_an_access_controlled_file() {
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, vec![column("id", Type::Int, false)], &WriteOptions::default()).unwrap();
    let with_groups = StoreFile {
        group_actions: vec![(
            "*".into(),
            GroupFileActions {
                actions: vec![("print".into(), false)],
                pdf: None,
            },
        )],
        ..stored("a.txt")
    };
    let error = error_of(writer.add_file(&with_groups, b"x"), "group_actions without access");
    assert!(matches!(&error, Error::Validation(why) if why.contains("access-controlled")), "{error}");
}

/// Back-compat, whole-file: a shared file written WITHOUT group_actions or a page reads back exactly as before —
/// no groups surfaced by an access key, no page, no group_actions, and the file's own actions unchanged. (The
/// exact bytes of a file are never reproducible: a file's id and its creation time are not fixed. The directory,
/// the only thing this change touches, is pinned byte-for-byte in the core's own unit tests.)
#[test]
fn a_shared_file_without_enrichment_reads_back_unchanged() {
    let mut grants = fixture_grants();
    grants[0].files = Some(named(&["template"]));
    let options = WriteOptions {
        chunk_rows: 64,
        key: Some(test_secret("key")),
        access: Some(Access {
            masks: Vec::new(),
            partition_by: Some("country".into()),
            column_groups: Vec::new(),
            grants,
        }),
        ..WriteOptions::default()
    };
    let columns = vec![column("id", Type::Int, false), column("country", Type::String, false)];
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, columns, &options).unwrap();
    let plain = StoreFile {
        actions: vec![("save".into(), false)],
        ..in_groups("logo.svg", &["template"])
    };
    writer.add_file(&plain, b"<svg/>").unwrap();
    for i in 0..3 {
        writer.write_row(vec![Value::Int(i), text(["ZA", "BW", "NA"][i as usize])]).unwrap();
    }
    writer.finish().unwrap();
    // The owner: groups surfaced (as always for the owner), but no page and no group_actions.
    let owner = opened(&out, OpenOptions::key(test_secret("key"))).unwrap();
    let file = owner.files().unwrap().into_iter().find(|f| f.path == "logo.svg").unwrap();
    assert_eq!(file.groups.as_deref(), Some(&["template".to_owned()][..]));
    assert_eq!(file.actions.to_string(), r#"{"save":false}"#);
    assert!(file.group_actions.is_none());
    assert!(file.page.is_none());
    // Bob (an access key granted template): the file's own actions, and nothing about groups or pages.
    let bob = opened(&out, OpenOptions::key(test_secret("bob"))).unwrap();
    let file = bob.files().unwrap().into_iter().find(|f| f.path == "logo.svg").unwrap();
    assert_eq!(file.actions.to_string(), r#"{"save":false}"#);
    assert!(file.groups.is_none() && file.group_actions.is_none() && file.page.is_none());
}

/// Asserts the owner's view of `report.html` in the enriched fixture (spec 6.8): its groups, the per-group actions
/// (which differ, so they are surfaced), and its page. Shared by the core's own read and the interop fixture.
fn assert_enriched_owner(reader: &Reader) {
    let files = reader.files().unwrap();
    let report = files.iter().find(|f| f.path == "report.html").expect("the owner sees report.html");
    assert_eq!(report.groups.as_deref(), Some(&["ZA".to_owned(), "template".to_owned()][..]));
    let group_actions = report.group_actions.as_ref().expect("the owner sees each group's actions when they differ");
    assert_eq!(group_actions.get("ZA").unwrap().to_string(), r#"{"print":false,"pdf":false}"#);
    assert_eq!(group_actions.get("template").unwrap().to_string(), r#"{"print":true}"#);
    assert_eq!(report.page.as_ref().unwrap().to_string(), r#"{"title":"Report","order":2}"#);
    assert_eq!(report.actions.to_string(), r#"{"print":true}"#);
}

/// `spec/fixtures/rust-files-enriched.jzm`: a shared file the CORE writes with a file's per-group actions and a
/// page (spec 6.8), which `js/` and `dotnet/` read in their own tests. Written again with `JAZMIN_WRITE_FIXTURES=1`
/// (its bytes change each time: a file's id and its content keys are random). The values are deterministic.
#[test]
fn the_enriched_fixture_the_other_libraries_read() {
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::write(fixture("rust-files-enriched.jzm"), enriched_shared_file()).unwrap();
    }
    let bytes = std::fs::read(fixture("rust-files-enriched.jzm")).unwrap();
    assert_enriched_owner(&opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap());
    // Bob sees report.html through ZA and template: what any group allows, and the page, but not the owner's view.
    let bob = opened(&bytes, OpenOptions::key(test_secret("bob"))).unwrap();
    let report = bob.files().unwrap().into_iter().find(|f| f.path == "report.html").unwrap();
    assert_eq!(report.actions.to_string(), r#"{"print":true}"#);
    assert!(report.group_actions.is_none() && report.groups.is_none() && report.page.is_some());
}

/// Interop the other way (spec 6.8): a fixture the JavaScript library wrote with a file's per-group actions and a
/// page, read by the CORE, surfaces the same groups, group_actions and page the reference reports.
#[test]
fn the_core_reads_the_reference_written_enriched_fixture() {
    let bytes = std::fs::read(fixture("js-files-enriched.jzm")).unwrap();
    assert_enriched_owner(&opened(&bytes, OpenOptions::key(test_secret("key"))).unwrap());
    let bob = opened(&bytes, OpenOptions::key(test_secret("bob"))).unwrap();
    let report = bob.files().unwrap().into_iter().find(|f| f.path == "report.html").unwrap();
    assert_eq!(report.actions.to_string(), r#"{"print":true}"#);
    assert!(report.page.is_some());
}
