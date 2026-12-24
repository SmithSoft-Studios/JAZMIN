//! Each masked column as one column (spec 7.6.8): `Table::masked_view`, and CSV written with it. The conformance
//! suite's `merged` cases hold the libraries to one answer; these are the cases it does not have.

use jazmin::{
    arrow_piece, write_csv, Access, AccessState, ArrowPiece, ArrowSchema, Column, Error, FileLock, Grant, Granted, Json, Mask, MaskShow, OpenOptions, Query,
    Reader, RevealMasked, Table, Type, Value, WriteOptions, Writer,
};

fn column(name: &str, column_type: Type) -> Column {
    Column {
        name: name.into(),
        column_type,
        nullable: true,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

const DAY: i64 = 86_400_000;

/// Four payments: the card is masked in every row and shows its last two characters; the amount and the day are
/// masked from the third payment on, and show nothing.
fn payments() -> (Vec<u8>, String, String, String) {
    let owner = jazmin::generate_key().unwrap();
    let (bob, erin) = (jazmin::generate_access_key(&owner).unwrap(), jazmin::generate_access_key(&owner).unwrap());
    let lock = |id: &str| FileLock {
        password: Some(format!("open the {id}")),
        iterations: 1000,
        ..FileLock::new(id)
    };
    let later = Some(Json::parse(r#"{"id": {"gte": 3}}"#).unwrap());
    let options = WriteOptions {
        key: Some(owner.clone()),
        locks: vec![lock("cards"), lock("pay")],
        access: Some(Access {
            grants: vec![
                Grant {
                    key: bob.clone(),
                    columns: Granted::Named(names(&["*", "mask.card", "mask.paid", "mask.day"])),
                    ..Grant::default()
                },
                Grant {
                    key: erin.clone(),
                    columns: Granted::Named(names(&["*"])),
                    ..Grant::default()
                },
            ],
            masks: vec![
                Mask {
                    show: MaskShow::Last(2),
                    ..Mask::new("card", "cards")
                },
                Mask {
                    rows: later.clone(),
                    ..Mask::new("paid", "pay")
                },
                Mask {
                    rows: later,
                    ..Mask::new("day", "pay")
                },
            ],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let columns = vec![
        column("id", Type::Int),
        column("card", Type::String),
        column("paid", Type::Float),
        column("day", Type::DateTime),
        column("note", Type::String),
    ];
    let mut writer = Writer::new(Vec::new(), columns, &options).unwrap();
    let rows = [
        (1, "4000-1234", Some(10.5), "a"),
        (2, "5500-0022", Some(1.0), "b"),
        (3, "6011-0033", Some(99.25), "c"),
        (4, "3400-0044", None, "d"),
    ];
    for (id, card, paid, note) in rows {
        writer
            .write_row(vec![
                Value::Int(id),
                Value::String(card.into()),
                paid.map_or(Value::Null, Value::Float),
                if paid.is_some() { Value::DateTime(id * DAY) } else { Value::Null },
                Value::String(note.into()),
            ])
            .unwrap();
    }
    (writer.finish().unwrap(), owner, bob, erin)
}

fn open(bytes: &[u8], key: &str) -> Reader {
    let options = OpenOptions {
        access_state: AccessState::Off,
        ..OpenOptions::key(key)
    };
    Reader::open_with(bytes.to_vec(), &options).unwrap()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

/// The columns of an Arrow IPC stream as `name:type`, and its rows.
fn arrow_seen(stream: &[u8]) -> (Vec<String>, Vec<Vec<Value>>) {
    let (mut at, mut schema, mut columns, mut rows) = (0, None, Vec::new(), Vec::new());
    loop {
        match arrow_piece(&stream[at..]).unwrap() {
            ArrowPiece::Schema(length) => {
                let read = ArrowSchema::read(&stream[at..at + length]).unwrap();
                columns = read.columns().unwrap();
                schema = Some(read);
                at += length;
            }
            ArrowPiece::Batch(length) => {
                let batch = schema.as_ref().unwrap().rows(&stream[at..at + length], &columns).unwrap();
                rows.extend(batch.map(Result::unwrap));
                at += length;
            }
            ArrowPiece::End(length) => {
                assert_eq!(at + length, stream.len(), "nothing follows the end of the stream");
                break;
            }
            ArrowPiece::More => panic!("the stream is not whole"),
        }
    }
    (
        columns.iter().map(|column| format!("{}:{}", column.name, column.column_type.name())).collect(),
        rows,
    )
}

/// The stream of the view a piece at a time, which is the stream whole.
fn arrow_merged(table: &Table, query: &Query, reveal: &RevealMasked) -> Vec<u8> {
    let whole = table.arrow_merged(query, reveal).unwrap();
    let mut cursor = table.arrow_cursor_merged(query, reveal).unwrap();
    let mut pieces = Vec::new();
    while let Some(piece) = table.next_arrow(&mut cursor).unwrap() {
        pieces.push(piece);
    }
    assert!(pieces.len() >= 2, "a schema and an end at least");
    assert!(pieces.concat() == whole, "the pieces are the whole stream");
    whole
}

/// The view's columns as `name:type`, and its rows: as rows, and as an Arrow stream, which must give the same.
fn seen(reader: &Reader, select: Option<&[&str]>, reveal: &RevealMasked, query: &Query) -> (Vec<String>, Vec<Vec<Value>>) {
    let table = reader.table(None).unwrap();
    let select = select.map(names);
    let view = table.masked_view(select.as_deref(), reveal).unwrap().expect("the table has masked columns");
    let rows: Vec<Vec<Value>> = table.rows(&view.query(query)).unwrap().rows.into_iter().map(|row| view.row(row)).collect();
    let columns: Vec<String> = view
        .columns()
        .iter()
        .map(|column| format!("{}:{}", column.name, column.column_type.name()))
        .collect();
    let merged = Query {
        select: select.clone(),
        ..query.clone()
    };
    let stream = arrow_merged(&table, &merged, reveal);
    assert_eq!(arrow_seen(&stream), (columns.clone(), rows.clone()), "as an Arrow stream");
    // The view's select names each column once, as a select does (spec 9.5).
    let read = view.select();
    assert!(read.iter().enumerate().all(|(at, name)| !read[..at].contains(name)), "{read:?}");
    (columns, rows)
}

const DOTS: &str = "••••";

#[test]
fn a_masked_column_is_one_column_where_it_was_defined() {
    let (bytes, owner, bob, erin) = payments();
    let all = Query::default();

    // Nothing unlocked: what each value shows, and a row that is not masked gives its value as text.
    let reader = open(&bytes, &bob);
    let table = reader.table(None).unwrap();
    let view = table.masked_view(None, &RevealMasked::All).unwrap().unwrap();
    assert_eq!(view.select(), ["id", "card_shown", "paid_unmasked", "day_unmasked", "note"]);
    let (columns, rows) = seen(&reader, None, &RevealMasked::All, &all);
    assert_eq!(columns, ["id:int", "card:string", "paid:string", "day:string", "note:string"]);
    assert_eq!(
        rows,
        [
            vec![Value::Int(1), text("••••34"), text("10.5"), text("1970-01-02T00:00:00.000Z"), text("a")],
            vec![Value::Int(2), text("••••22"), text("1"), text("1970-01-03T00:00:00.000Z"), text("b")],
            vec![Value::Int(3), text("••••33"), text(DOTS), text(DOTS), text("c")],
            vec![Value::Int(4), text("••••44"), text(DOTS), text(DOTS), text("d")],
        ]
    );

    // The columns asked for, in the order asked; the rows of the query.
    let query = Query {
        filter: Json::parse(r#"{"id": {"gte": 2}}"#),
        reverse: true,
        offset: 1,
        limit: Some(2),
        ..Query::default()
    };
    let (columns, rows) = seen(&reader, Some(&["note", "paid", "id"]), &RevealMasked::All, &query);
    assert_eq!(columns, ["note:string", "paid:string", "id:int"]);
    assert_eq!(rows, [vec![text("c"), text(DOTS), Value::Int(3)], vec![text("b"), text("1"), Value::Int(2)]]);
    let view = table.masked_view(Some(&names(&["note", "paid", "id"])), &RevealMasked::All).unwrap().unwrap();
    assert_eq!(view.select(), ["note", "paid_unmasked", "id"]);
    // A column the view does not have: one the table does not, and a shown or unmasked column.
    for name in ["nope", "card_shown", "paid_unmasked"] {
        match table.masked_view(Some(&names(&["id", name])), &RevealMasked::All) {
            Err(Error::Validation(message)) => assert_eq!(message, format!("Unknown column '{name}'")),
            other => panic!("{name}: {other:?}"),
        }
    }

    // One lock opened: its columns give their values, with their own types; an empty value is empty.
    reader.unlock("pay", Some("open the pay"), None).unwrap();
    // The table taken before the lock was opened does not have the columns: they stay as they were.
    let stale = table.masked_view(None, &RevealMasked::All).unwrap().unwrap();
    assert_eq!(stale.columns()[2].column_type, Type::String);
    let (columns, rows) = seen(&reader, None, &RevealMasked::All, &all);
    assert_eq!(columns, ["id:int", "card:string", "paid:float", "day:datetime", "note:string"]);
    let paid: Vec<_> = rows.iter().map(|row| (row[2].clone(), row[3].clone())).collect();
    assert_eq!(
        paid,
        [
            (Value::Float(10.5), Value::DateTime(DAY)),
            (Value::Float(1.0), Value::DateTime(2 * DAY)),
            (Value::Float(99.25), Value::DateTime(3 * DAY)),
            (Value::Null, Value::Null),
        ]
    );
    assert!(
        rows.iter().all(|row| matches!(&row[1], Value::String(card) if card.starts_with(DOTS))),
        "the card's lock is closed"
    );
    // Not revealed: what they show, though unlocked. An empty value is known to be empty.
    let (columns, rows) = seen(&reader, None, &RevealMasked::Nothing, &all);
    assert_eq!(columns, ["id:int", "card:string", "paid:string", "day:string", "note:string"]);
    let paid: Vec<_> = rows.iter().map(|row| row[2].clone()).collect();
    assert_eq!(paid, [text("10.5"), text("1"), text(DOTS), Value::Null]);
    // Some revealed: a column whose lock is closed is not, whatever is asked.
    let (columns, rows) = seen(&reader, Some(&["card", "paid", "day"]), &RevealMasked::Only(names(&["card", "day"])), &all);
    assert_eq!(columns, ["card:string", "paid:string", "day:datetime"]);
    assert_eq!(rows[2], [text("••••33"), text(DOTS), Value::DateTime(3 * DAY)]);

    // The owner reads every column: all are revealed, or none.
    let reader = open(&bytes, &owner);
    let (columns, rows) = seen(&reader, None, &RevealMasked::All, &all);
    assert_eq!(columns, ["id:int", "card:string", "paid:float", "day:datetime", "note:string"]);
    assert_eq!(rows[0], [Value::Int(1), text("4000-1234"), Value::Float(10.5), Value::DateTime(DAY), text("a")]);
    assert_eq!(rows[3], [Value::Int(4), text("3400-0044"), Value::Null, Value::Null, text("d")]);
    let (_, rows) = seen(&reader, None, &RevealMasked::Nothing, &all);
    assert_eq!(rows[2], [Value::Int(3), text("••••33"), text(DOTS), text(DOTS), text("c")]);

    // A key that was granted no masked column has no such view, nor has a table with none.
    let reader = open(&bytes, &erin);
    assert!(reader.table(None).unwrap().masked_view(None, &RevealMasked::All).unwrap().is_none());
    // As an Arrow stream such a table is as it is stored, with the columns asked for in the order asked.
    let table = reader.table(None).unwrap();
    for select in [None, Some(names(&["note", "id"]))] {
        let query = Query {
            select,
            limit: Some(3),
            ..Query::default()
        };
        assert!(arrow_merged(&table, &query, &RevealMasked::Nothing) == table.arrow(&query).unwrap());
    }
}

/// What the view does not have is refused when its Arrow stream is asked for, before any of it is given.
#[test]
fn an_arrow_stream_of_the_view_refuses_what_the_view_refuses() {
    let (bytes, _, bob, erin) = payments();
    let reader = open(&bytes, &bob);
    let table = reader.table(None).unwrap();
    for name in ["nope", "card_shown", "paid_unmasked"] {
        let query = Query {
            select: Some(names(&["id", name])),
            ..Query::default()
        };
        match table.arrow_cursor_merged(&query, &RevealMasked::All) {
            Err(Error::Validation(message)) => assert_eq!(message, format!("Unknown column '{name}'"), "{name}"),
            other => panic!("{name}: {other:?}"),
        }
        assert!(matches!(table.arrow_merged(&query, &RevealMasked::All), Err(Error::Validation(_))), "{name}");
    }
    // A filter names the columns as the file stores them, as for the rows; one the key cannot read is refused.
    let stored = Query {
        filter: Json::parse(r#"{"card_shown": "••••22"}"#),
        select: Some(names(&["id", "card"])),
        ..Query::default()
    };
    assert_eq!(
        arrow_seen(&arrow_merged(&table, &stored, &RevealMasked::All)),
        (vec!["id:int".to_owned(), "card:string".to_owned()], vec![vec![Value::Int(2), text("••••22")]])
    );
    let hidden = Query {
        filter: Json::parse(r#"{"card": "5500-0022"}"#),
        ..Query::default()
    };
    assert!(
        matches!(table.arrow_cursor_merged(&hidden, &RevealMasked::All), Err(Error::Validation(_))),
        "the card's lock is closed"
    );
    // The stream as stored is what it was: three columns for a masked column, and nothing merged.
    let as_stored = arrow_seen(&table.arrow(&Query::default()).unwrap()).0;
    assert_eq!(
        as_stored,
        ["id:int", "note:string", "card_shown:string", "paid_unmasked:float", "day_unmasked:datetime"]
    );
    // A masked column that the key was not granted is not a column of its view of the table.
    let reader = open(&bytes, &erin);
    let query = Query {
        select: Some(names(&["card"])),
        ..Query::default()
    };
    assert!(matches!(
        reader.table(None).unwrap().arrow_cursor_merged(&query, &RevealMasked::All),
        Err(Error::Validation(_))
    ));
}

#[test]
fn csv_has_each_masked_column_as_one_column() {
    let (bytes, _, bob, erin) = payments();
    let reader = open(&bytes, &bob);
    let csv = |reader: &Reader, query: &Query, reveal: Option<&RevealMasked>| {
        let mut out = Vec::new();
        let rows = write_csv(&reader.table(None).unwrap(), query, ",", "\n", reveal, &mut out).unwrap();
        (String::from_utf8(out).unwrap(), rows)
    };
    let all = Query::default();
    let merged =
        "id,card,paid,day,note\n1,••••34,10.5,1970-01-02T00:00:00.000Z,a\n2,••••22,1,1970-01-03T00:00:00.000Z,b\n3,••••33,••••,••••,c\n4,••••44,••••,••••,d\n";
    assert_eq!(csv(&reader, &all, Some(&RevealMasked::All)), (merged.to_owned(), 4));
    // As stored: the shown and the unmasked columns, each on its own.
    let (stored, rows) = csv(&reader, &all, None);
    assert_eq!(rows, 4);
    assert_eq!(stored.lines().next(), Some("id,note,card_shown,paid_unmasked,day_unmasked"));
    assert_eq!(stored.lines().nth(3), Some("3,c,••••33,,"));
    // The columns and rows a query asks for.
    let query = Query {
        select: Some(names(&["paid", "id"])),
        filter: Json::parse(r#"{"note": {"in": ["b", "c"]}}"#),
        ..Query::default()
    };
    assert_eq!(csv(&reader, &query, Some(&RevealMasked::All)).0, "paid,id\n1,2\n••••,3\n");
    reader.unlock("pay", Some("open the pay"), None).unwrap();
    assert_eq!(csv(&reader, &query, Some(&RevealMasked::All)).0, "paid,id\n1,2\n99.25,3\n");
    assert_eq!(csv(&reader, &query, Some(&RevealMasked::Nothing)).0, "paid,id\n1,2\n••••,3\n");
    // A key with no masked column: the table as it is, either way.
    let reader = open(&bytes, &erin);
    assert_eq!(csv(&reader, &all, Some(&RevealMasked::All)), csv(&reader, &all, None));
    assert_eq!(csv(&reader, &all, None).0.lines().next(), Some("id,note"));
}

/// A masked column defined last stands last; two masked columns may show the values of one column the owner
/// fills, which is read once and given for each; and a column asked for twice is refused (spec 9.5).
#[test]
fn a_masked_column_at_the_end_and_a_column_needed_twice() {
    let owner = jazmin::generate_key().unwrap();
    let bob = jazmin::generate_access_key(&owner).unwrap();
    let banded = |column: &str| Mask {
        show: MaskShow::Column("band".into()),
        ..Mask::new(column, "pay")
    };
    let options = WriteOptions {
        key: Some(owner.clone()),
        locks: vec![FileLock {
            password: Some("open the pay".into()),
            iterations: 1000,
            ..FileLock::new("pay")
        }],
        access: Some(Access {
            grants: vec![Grant {
                key: bob.clone(),
                columns: Granted::Named(names(&["*", "mask.low", "mask.high", "mask.pin"])),
                ..Grant::default()
            }],
            masks: vec![banded("low"), banded("high"), Mask::new("pin", "pay")],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let columns = vec![
        column("id", Type::Int),
        column("band", Type::String),
        column("low", Type::Int),
        column("high", Type::Int),
        column("pin", Type::String),
    ];
    let mut writer = Writer::new(Vec::new(), columns, &options).unwrap();
    for (id, band) in [(1, "B2"), (2, "C1")] {
        writer
            .write_row(vec![Value::Int(id), text(band), Value::Int(id * 10), Value::Int(id * 20), text("0000")])
            .unwrap();
    }
    let bytes = writer.finish().unwrap();
    let all = Query::default();

    let reader = open(&bytes, &bob);
    let (columns, rows) = seen(&reader, None, &RevealMasked::All, &all);
    assert_eq!(columns, ["id:int", "low:string", "high:string", "pin:string"]);
    assert_eq!(
        rows,
        [
            vec![Value::Int(1), text("B2"), text("B2"), text(DOTS)],
            vec![Value::Int(2), text("C1"), text("C1"), text(DOTS)]
        ]
    );
    let table = reader.table(None).unwrap();
    assert_eq!(table.masked_view(None, &RevealMasked::All).unwrap().unwrap().select(), ["id", "band"]);
    let (columns, rows) = seen(&reader, Some(&["high", "pin", "id", "low"]), &RevealMasked::All, &all);
    assert_eq!(columns, ["high:string", "pin:string", "id:int", "low:string"]);
    assert_eq!(rows[1], [text("C1"), text(DOTS), Value::Int(2), text("C1")]);
    // A column asked for twice, masked or not: refused, as rows, as an Arrow stream and as CSV.
    for (select, name) in [
        (&["pin", "id", "high", "id"][..], "id"),
        (&["high", "id", "high"], "high"),
        (&["low", "low"], "low"),
    ] {
        let query = Query {
            select: Some(names(select)),
            ..Query::default()
        };
        let words = format!("Column '{name}' is in select more than once");
        let refused = |result: Result<(), Error>| {
            assert!(
                matches!(&result, Err(Error::Validation(message)) if *message == words),
                "{select:?}: {result:?}"
            )
        };
        refused(table.masked_view(query.select.as_deref(), &RevealMasked::All).map(|_| ()));
        refused(table.masked_view(query.select.as_deref(), &RevealMasked::Nothing).map(|_| ()));
        refused(table.arrow_cursor_merged(&query, &RevealMasked::All).map(|_| ()));
        refused(table.arrow_merged(&query, &RevealMasked::All).map(|_| ()));
        refused(table.csv_cursor(&query, ",", "\n", Some(&RevealMasked::All)).map(|_| ()));
        let mut out = Vec::new();
        refused(write_csv(&table, &query, ",", "\n", Some(&RevealMasked::All), &mut out).map(|_| ()));
        assert!(out.is_empty(), "nothing is written");
    }
    // A name that is not a column of the view is said first.
    let unknown = table.masked_view(Some(&names(&["id", "nope", "id"])), &RevealMasked::All);
    assert!(
        matches!(&unknown, Err(Error::Validation(message)) if message == "Unknown column 'nope'"),
        "{unknown:?}"
    );
    let mut out = Vec::new();
    write_csv(&reader.table(None).unwrap(), &all, ",", "\n", Some(&RevealMasked::All), &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "id,low,high,pin\n1,B2,B2,••••\n2,C1,C1,••••\n");

    reader.unlock("pay", Some("open the pay"), None).unwrap();
    let (columns, rows) = seen(&reader, None, &RevealMasked::All, &all);
    assert_eq!(columns, ["id:int", "low:int", "high:int", "pin:string"]);
    assert_eq!(rows[1], [Value::Int(2), Value::Int(20), Value::Int(40), text("0000")]);
    let (_, rows) = seen(&reader, None, &RevealMasked::Only(names(&["high"])), &all);
    assert_eq!(rows[0], [Value::Int(1), text("B2"), Value::Int(20), text(DOTS)]);
}
