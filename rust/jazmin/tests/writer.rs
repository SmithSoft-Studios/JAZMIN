//! What the writer writes, read back by the reader: the rows, the statistics a filter trusts, and what is refused.

use std::path::PathBuf;

use jazmin::{AccessState, CheckedBy, Codec, Column, Error, Index, Json, OpenOptions, Query, Reader, Type, Value, WriteOptions, WriteTable, Writer};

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
            name: name.into(),
            columns: table.columns().to_vec(),
            indexes: table.indexes(),
            sorted_by: table.sorted_by().to_vec(),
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
        name: name.into(),
        columns: vec![column("id", Type::Int, false), column("at", Type::String, true)],
        indexes: vec![index("id", "sorted")],
        sorted_by: vec!["at".into()],
    };
    let nested = WriteTable {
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
        name: "people".into(),
        columns: vec![
            column("id", Type::Int, false),
            column("name", Type::String, true),
            list("tags", column("item", Type::String, true), true),
            object("home", vec![column("city", Type::String, true), column("floor", Type::Int, true)], true),
        ],
        indexes: vec![index("id", "sorted"), index("name", "sorted"), index("name", "trigram")],
        sorted_by: Vec::new(),
    };
    let codes = WriteTable {
        name: "codes".into(),
        columns: vec![column("code", Type::String, false), column("n", Type::Int, true)],
        indexes: vec![index("n", "sorted")],
        sorted_by: vec!["code".into()],
    };
    let empty = WriteTable {
        name: "empty".into(),
        columns: vec![column("x", Type::Float, true)],
        indexes: vec![index("x", "sorted")],
        sorted_by: Vec::new(),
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
