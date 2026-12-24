//! A query's `select` names a column once (spec 9.5). Named twice it is refused, in every way rows are asked for,
//! as the JavaScript and .NET libraries refuse it. Before, a row held the column twice, and the Arrow stream two
//! columns of one name, which this library's own reader of Arrow data refused. The core's own reads are not a
//! caller's select, and go on as they did: a link's side and an upsert's key columns may name a column twice.

use jazmin::{
    append, write_csv, Append, Column, Error, Json, Link, LinkMethod, LinkSide, Query, Reader, RevealMasked, Type, Value, WriteOptions, WriteTable, Writer,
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

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn people() -> Vec<u8> {
    let columns = vec![column("id", Type::Int), column("name", Type::String), column("city", Type::String)];
    let mut writer = Writer::new(Vec::new(), columns, &WriteOptions::default()).unwrap();
    for (id, name) in [(1, "Ann"), (2, "Ben"), (3, "Cy")] {
        writer.write_row(vec![Value::Int(id), text(name), text("Paarl")]).unwrap();
    }
    writer.finish().unwrap()
}

/// Every way the rows of a query are asked for, and what each gives: the error's words, or how many rows were given
/// before it ended.
fn ways(reader: &Reader, query: &Query) -> Vec<(&'static str, Result<usize, String>)> {
    let table = reader.table(None).unwrap();
    let said = |error: Error| match error {
        Error::Validation(message) => message,
        other => panic!("{other:?}"),
    };
    let mut given = 0;
    let pushed = table.for_each_row(query, |_| given += 1).map(|()| 0).map_err(said);
    assert!(pushed.is_ok() || given == 0, "no row is given before a select is refused");
    let pulled = table.cursor(query).map_err(said).map(|mut cursor| {
        let mut rows = 0;
        while let Some(more) = table.next_rows(&mut cursor).unwrap() {
            rows += more.len();
        }
        rows
    });
    let arrow_pulled = |merged: bool| {
        let cursor = if merged {
            table.arrow_cursor_merged(query, &RevealMasked::All)
        } else {
            table.arrow_cursor(query)
        };
        cursor.map_err(said).map(|mut cursor| {
            let mut pieces = 0;
            while table.next_arrow(&mut cursor).unwrap().is_some() {
                pieces += 1;
            }
            pieces
        })
    };
    let csv = |reveal: Option<&RevealMasked>| {
        let mut out = Vec::new();
        let written = write_csv(&table, query, ",", "\n", reveal, &mut out).map(|rows| rows as usize).map_err(said);
        assert!(written.is_ok() || out.is_empty(), "nothing is written before a select is refused");
        written
    };
    let mut stream = Vec::new();
    vec![
        ("rows", table.rows(query).map(|rows| rows.rows.len()).map_err(said)),
        ("for_each_row", pushed.map(|_| given)),
        ("cursor", pulled),
        ("arrow", table.arrow(query).map(|stream| stream.len()).map_err(said)),
        (
            "write_arrow",
            table.write_arrow(query, &mut stream).map(|written| written as usize).map_err(said),
        ),
        ("arrow_cursor", arrow_pulled(false)),
        (
            "arrow_merged",
            table.arrow_merged(query, &RevealMasked::All).map(|stream| stream.len()).map_err(said),
        ),
        ("arrow_cursor_merged", arrow_pulled(true)),
        ("write_csv", csv(None)),
        ("write_csv, masked columns as one", csv(Some(&RevealMasked::All))),
        ("csv_cursor", table.csv_cursor(query, ",", "\n", None).map(|_| 0).map_err(said)),
    ]
}

#[test]
fn a_select_that_names_a_column_twice_is_refused_however_rows_are_asked_for() {
    let reader = Reader::open(people()).unwrap();
    let query = |select: &[&str]| Query {
        select: Some(names(select)),
        filter: Json::parse(r#"{"id": {"gte": 2}}"#),
        ..Query::default()
    };
    for (select, name) in [
        (&["id", "id"][..], "id"),
        (&["id", "name", "id"], "id"),
        (&["name", "id", "name", "id"], "name"),
        (&["id", "name", "name", "name"], "name"),
    ] {
        // Whichever row is asked for first, and also where no row matches: it is refused before a row is looked for.
        for (reverse, filter) in [(false, None), (true, None), (false, Some(r#"{"id": -1}"#)), (true, Some(r#"{"id": -1}"#))] {
            let asked = Query { reverse, ..query(select) };
            let asked = match filter {
                Some(filter) => Query {
                    filter: Json::parse(filter),
                    ..asked
                },
                None => asked,
            };
            for (way, gave) in ways(&reader, &asked) {
                assert_eq!(
                    gave,
                    Err(format!("Column '{name}' is in select more than once")),
                    "{way}, {select:?}, {filter:?}"
                );
            }
        }
    }
    // A name that is not a column is said first.
    for (way, gave) in ways(&reader, &query(&["id", "nope", "id"])) {
        assert_eq!(gave, Err("Unknown column 'nope'".to_owned()), "{way}");
    }
    // Each column once: read, in the order asked.
    for (way, gave) in ways(&reader, &query(&["name", "id"])) {
        assert!(gave.is_ok(), "{way}: {gave:?}");
    }
    let table = reader.table(None).unwrap();
    let rows = table.rows(&query(&["name", "id"])).unwrap();
    assert_eq!(rows.columns.iter().map(|column| column.name.as_str()).collect::<Vec<_>>(), ["name", "id"]);
    assert_eq!(rows.rows, [vec![text("Ben"), Value::Int(2)], vec![text("Cy"), Value::Int(3)]]);
    // A count reads no column, and takes no select.
    assert_eq!(table.count(Json::parse(r#"{"id": {"gte": 2}}"#).as_ref()).unwrap(), 2);
}

/// Two tables sorted by their link columns, `transactions` by `clientId, clientId`, with the links and rows of the
/// test below: written by the JavaScript library, as the core's writer refuses a table sorted by a column twice.
const SORTED_BY_A_COLUMN_TWICE: &[&str] = &[
    "4a5a4d310000000075a3d1c824181e74f9441e68b8a9354b000000000000000000000000000000000000000000000000000000000000000000000000",
    "00000000010000001b00000016000000fb08dae3e365607236647236627236617236e101f11823201c00000000000d0000000d0000007df298330a0b",
    "0a0100120243311a024334000000000c0000000c00000090ad43f40a0a0a0100120243311a0158000000002600000026000000cf711e340a01001201",
    "001a01042201402a01263a090a010012040866101d3a0a0a01011205088301101c000000000f0000000f0000003b033bb90e10010243310243320243",
    "34024339000000000d0000000d000000839a525a0a0b0a0101120243311a024339000000001c0000001c00000094acc5920a01001201001a01052202",
    "d5012a011f3a0a0a0100120508f401101d01000000c1010000ce000000cb1afa8e93e8787a75f52a13a3654cd54a598955b999797a399979d9c54a56",
    "d1d54a7989b9a94a564a49f925194a3a4a6945f9b94a56d54a2589493920e192a2c4bce2c4e492ccfcbc62251da5e4fc9cd2dc3c9046a5e49cccd4bc",
    "12cf1490288c195baba354928fac1f22855b6b620e445fad0ec22589c9d9585c42ac49e82e20d507b5b1b5569e5cec50eb0498a4e4b818b584788438",
    "606a245885b839188558c1164ab02ac125942042062c0e8c5eec42ac1cf31905ccac5cb878905d20c0282588611e92117096012bd494894c023a003d",
    "01000000000000de00000000000000000000000000000000000000000000000000000022c6d7244a5a4d31",
];

/// A link is not a select: a side may name a column twice (one column of this table against two of the other), and
/// the link is checked as before, as the other libraries check it: the side it points from and the side it points
/// to, with the target's keys held, and with both tables read side by side.
#[test]
fn a_link_whose_side_names_a_column_twice_is_still_checked() {
    let twice = LinkSide {
        table: "transactions".into(),
        columns: names(&["clientId", "clientId"]),
    };
    let pair = LinkSide {
        table: "clients".into(),
        columns: names(&["clientId", "altId"]),
    };
    let link = |name: &str, from: &LinkSide, to: &LinkSide| Link {
        name: name.into(),
        from: from.clone(),
        to: to.clone(),
    };
    let tables = vec![
        WriteTable {
            name: "clients".into(),
            columns: vec![column("clientId", Type::String), column("altId", Type::String)],
            ..WriteTable::default()
        },
        WriteTable {
            name: "transactions".into(),
            columns: vec![column("clientId", Type::String)],
            ..WriteTable::default()
        },
    ];
    let options = WriteOptions {
        links: Some(vec![link("both", &twice, &pair), link("back", &pair, &twice)]),
        ..WriteOptions::default()
    };
    let mut writer = Writer::with_tables(Vec::new(), tables, &options).unwrap();
    for (id, alt) in [("C1", "C1"), ("C2", "X"), ("C4", "C4"), ("C4", "C4")] {
        writer.write_row(vec![text(id), text(alt)]).unwrap();
    }
    writer.start_table("transactions").unwrap();
    for id in [None, Some("C1"), Some("C2"), Some("C4"), Some("C9")] {
        writer.write_row(vec![id.map_or(Value::Null, text)]).unwrap();
    }
    let sorted: Vec<u8> = SORTED_BY_A_COLUMN_TWICE
        .concat()
        .as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    for (bytes, method) in [(writer.finish().unwrap(), LinkMethod::Hash), (sorted, LinkMethod::Merge)] {
        let reader = Reader::open(bytes).unwrap();
        reader.verify().unwrap();
        let checks = reader.check_links(10).unwrap();
        let (both, back) = (&checks[0], &checks[1]);
        assert_eq!((both.link.name.as_str(), back.link.name.as_str()), ("both", "back"));
        assert_eq!((both.rows, both.empty, both.missing, both.duplicate_targets), (5, 1, 2, 1), "{method:?}");
        assert_eq!(both.examples, [vec![text("C2"), text("C2")], vec![text("C9"), text("C9")]]);
        assert_eq!(both.duplicate_examples, [vec![text("C4"), text("C4")]]);
        assert_eq!((back.rows, back.empty, back.missing, back.duplicate_targets), (4, 0, 1, 0), "{method:?}");
        assert_eq!(back.examples, [vec![text("C2"), text("X")]]);
        assert!(back.duplicate_examples.is_empty());
        assert_eq!((&both.method, &back.method), (&method, &method));
    }
}

/// Names are compared as they are: two columns whose names differ by case only are two columns.
#[test]
fn columns_whose_names_differ_by_case_only_are_both_selected() {
    let mut writer = Writer::new(Vec::new(), vec![column("a", Type::Int), column("A", Type::Int)], &WriteOptions::default()).unwrap();
    writer.write_row(vec![Value::Int(1), Value::Int(2)]).unwrap();
    let reader = Reader::open(writer.finish().unwrap()).unwrap();
    let table = reader.table(None).unwrap();
    let select = |list: &[&str]| Query {
        select: Some(names(list)),
        ..Query::default()
    };
    assert_eq!(table.rows(&select(&["A", "a"])).unwrap().rows, [vec![Value::Int(2), Value::Int(1)]]);
    assert!(matches!(table.rows(&select(&["A", "a", "A"])), Err(Error::Validation(message)) if message == "Column 'A' is in select more than once"));
}

/// Nor are an upsert's key columns a select: a key that names a column twice finds the rows it found before.
#[test]
fn an_upsert_whose_key_names_a_column_twice_replaces_the_rows_it_did() {
    let path = std::env::temp_dir().join(format!("jazmin-select-twice-{}.jzm", std::process::id()));
    std::fs::write(&path, people()).unwrap();
    let done = append(
        &path,
        &Append {
            upsert: vec![vec![Value::Int(2), text("Bea"), text("Paarl")], vec![Value::Int(9), text("Ida"), text("Paarl")]],
            key_columns: names(&["id", "id"]),
            ..Append::default()
        },
    );
    let rows = Reader::open_path(&path).and_then(|reader| reader.table(None)?.rows(&Query::default()));
    std::fs::remove_file(&path).unwrap();
    let done = done.unwrap();
    assert_eq!((done.row_count, done.inserted, done.updated), (4, 1, 1));
    let read: Vec<(Value, Value)> = rows.unwrap().rows.into_iter().map(|row| (row[0].clone(), row[1].clone())).collect();
    assert_eq!(
        read,
        [
            (Value::Int(1), text("Ann")),
            (Value::Int(3), text("Cy")),
            (Value::Int(2), text("Bea")),
            (Value::Int(9), text("Ida"))
        ]
    );
}
