//! Other text orders (spec 6.7): text sorted ignoring case and accents (nocase), with the numbers inside it by value
//! (natural), or both; written, checked, read, and kept by appends and updates.

use std::path::{Path, PathBuf};

use jazmin::{append, update, Append, Column, Error, Json, Query, Reader, SortKey, TableChanges, Type, Update, Value, WriteOptions, WriteTable, Writer};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
}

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

fn text(s: &str) -> Value {
    Value::String(s.into())
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jazmin-text-orders-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

/// A file of one table of a string column `s`, with these values in this order.
fn written(values: &[&str], key: SortKey) -> jazmin::Result<Vec<u8>> {
    let options = WriteOptions {
        sort: vec![key],
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(Vec::new(), vec![column("s", Type::String)], &options)?;
    for value in values {
        writer.write_row(vec![text(value)])?;
    }
    writer.finish()
}

fn refused(result: jazmin::Result<impl std::fmt::Debug>, message: &str) {
    match result {
        Err(Error::Validation(got)) => assert_eq!(got, message),
        other => panic!("{other:?}"),
    }
}

/// The vectors every library checks (`sort-orders.json`): each list is in order for its comparison, so it is
/// written as it is, and each of its values written after the one after it is refused.
#[test]
fn the_shared_vectors_are_in_order_and_each_pair_turned_round_is_not() {
    let vectors = Json::parse(&std::fs::read_to_string(fixture("sort-orders.json")).unwrap()).unwrap();
    for (name, key) in [
        ("nocase", SortKey::new("s").nocase()),
        ("natural", SortKey::new("s").natural()),
        ("naturalNocase", SortKey::new("s").nocase().natural()),
    ] {
        let Some(Json::Array(list)) = vectors.get(name) else { panic!("{name}") };
        let list: Vec<&str> = list.iter().map(|value| value.as_str().unwrap()).collect();
        written(&list, key.clone()).unwrap_or_else(|error| panic!("{name}: {error}"));
        for pair in list.windows(2) {
            assert!(written(&[pair[1], pair[0]], key.clone()).is_err(), "{name}: {} then {}", pair[1], pair[0]);
        }
    }
}

fn names_table() -> Vec<Column> {
    vec![column("region", Type::String), column("name", Type::String), column("n", Type::Int)]
}

fn names(reader: &Reader, query: &Query) -> Vec<String> {
    let rows = reader.table(None).unwrap().rows(query).unwrap().rows;
    rows.iter()
        .map(|row| match &row[1] {
            Value::String(name) => name.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn write_names(names: &[&str], options: &WriteOptions) -> jazmin::Result<Vec<u8>> {
    let mut writer = Writer::new(Vec::new(), names_table(), options)?;
    for (n, name) in names.iter().enumerate() {
        writer.write_row(vec![text("A"), text(name), Value::Int(n as i64)])?;
    }
    writer.finish()
}

/// Without natural, `file10` comes before `File2`.
const NAMES: [&str; 10] = ["apple", "Banana", "café", "Cafe2", "Émile", "file1", "file10", "File2", "zebra", "Zoë"];

#[test]
fn a_table_sorted_ignoring_case_and_accents_is_written_in_that_order_and_read_so() {
    let options = WriteOptions {
        sort: vec![SortKey::new("name").nocase()],
        indexes: vec![jazmin::Index {
            column: "name".into(),
            kind: "sorted".into(),
        }],
        chunk_rows: 3,
        ..WriteOptions::default()
    };
    let reader = Reader::open(write_names(&NAMES, &options).unwrap()).unwrap();
    reader.verify().unwrap();
    let table = reader.table(None).unwrap();
    assert!(
        table.sorted_by().is_empty(),
        "no plain leading key: readers that don't know sort see an unsorted table"
    );
    assert_eq!(table.sort(), [SortKey::new("name").nocase()]);
    assert!(
        table.indexes().iter().any(|index| index.column == "name" && index.kind == "sorted"),
        "a leading key with another text order keeps its sorted index"
    );
    assert_eq!(names(&reader, &Query::default()), NAMES);
    let backwards: Vec<&str> = NAMES.iter().rev().copied().collect();
    assert_eq!(
        names(
            &reader,
            &Query {
                reverse: true,
                ..Query::default()
            }
        ),
        backwards
    );
    let banana = Query {
        filter: Some(Json::parse(r#"{"name": "Banana"}"#).unwrap()),
        ..Query::default()
    };
    assert_eq!(names(&reader, &banana), ["Banana"], "filters compare as before");

    // The messages of the JavaScript library, with the core's names.
    let nocase = WriteOptions {
        sort: vec![SortKey::new("name").nocase()],
        ..WriteOptions::default()
    };
    refused(write_names(&["b", "A"], &nocase), "Row 1 is out of order for sorted_by [name (nocase)]");
    let plain = WriteOptions {
        sorted_by: vec!["name".into()],
        ..WriteOptions::default()
    };
    // Plainly, 'B' < 'a': the same rows are out of order for a plain sorted_by.
    refused(write_names(&NAMES, &plain), "Row 1 is out of order for sorted_by [name]");
    let on_int = WriteOptions {
        sort: vec![SortKey::new("n").natural()],
        ..WriteOptions::default()
    };
    refused(write_names(&NAMES, &on_int), "sort: nocase and natural are for string columns ('n' is int)");
    let both = WriteOptions {
        sorted_by: vec!["region".into()],
        sort: vec![SortKey::new("name").nocase()],
        ..WriteOptions::default()
    };
    refused(write_names(&NAMES, &both), "Give sorted_by or sort, not both");
    let twice = WriteOptions {
        sort: vec![SortKey::new("name").nocase(), SortKey::new("name")],
        ..WriteOptions::default()
    };
    refused(write_names(&NAMES, &twice), "sort: column 'name' is there twice");
}

#[test]
fn a_plain_leading_key_stays_sorted_by_and_an_order_of_plain_keys_writes_no_sort() {
    let mut writer = Writer::new(
        Vec::new(),
        names_table(),
        &WriteOptions {
            sort: vec![SortKey::new("region"), SortKey::new("name").natural()],
            indexes: vec![jazmin::Index {
                column: "region".into(),
                kind: "sorted".into(),
            }],
            ..WriteOptions::default()
        },
    )
    .unwrap();
    for region in ["A", "B", "C"] {
        for (n, name) in ["x1", "x2", "x10", "x20", "x100"].iter().enumerate() {
            writer.write_row(vec![text(region), text(name), Value::Int(n as i64)]).unwrap();
        }
    }
    let reader = Reader::open(writer.finish().unwrap()).unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!(table.sorted_by(), ["region"]);
    assert_eq!(table.sort(), [SortKey::new("region"), SortKey::new("name").natural()]);
    assert!(
        table.indexes().is_empty(),
        "the plain leading key is found from the statistics: no sorted index"
    );
    assert_eq!(names(&reader, &Query::default())[..5], ["x1", "x2", "x10", "x20", "x100"]);

    let plain = WriteOptions {
        sort: vec![SortKey::new("region"), SortKey::new("name")],
        ..WriteOptions::default()
    };
    let reader = Reader::open(write_names(&["a", "b"], &plain).unwrap()).unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!((table.sorted_by(), table.sort()), (&["region".to_owned(), "name".to_owned()][..], &[][..]));
}

fn names_at(path: &Path) -> Vec<String> {
    names(&Reader::open_path(path).unwrap(), &Query::default())
}

fn row(name: &str, n: i64) -> Vec<Value> {
    vec![text("A"), text(name), Value::Int(n)]
}

#[test]
fn appends_and_updates_keep_the_order() {
    let path = temp("kept.jzm");
    let order = vec![SortKey::new("name").nocase().natural()];
    let options = WriteOptions {
        sort: order.clone(),
        chunk_rows: 2,
        ..WriteOptions::default()
    };
    std::fs::write(&path, write_names(&["file1", "File2", "file10"], &options).unwrap()).unwrap();
    append(
        &path,
        &Append {
            insert: vec![row("FILE20", 3), row("file11", 4)],
            ..Append::default()
        },
    )
    .unwrap();
    refused(
        append(
            &path,
            &Append {
                insert: vec![row("file3", 5)],
                ..Append::default()
            },
        ),
        "Row 5 is out of order for sorted_by [name (nocase, natural)]. Appended rows must sort at or after the \
         table's last row; update the file to put them in the middle",
    );
    assert_eq!(names_at(&path), ["file1", "File2", "file10", "file11", "FILE20"]);
    assert_eq!(Reader::open_path(&path).unwrap().table(None).unwrap().sort(), order);

    let changes = |changes: TableChanges| Update {
        tables: vec![(String::new(), changes)],
        ..Update::default()
    };
    update(
        &path,
        &changes(TableChanges {
            insert: vec![row("file3", 5), row("File15", 6)],
            ..TableChanges::default()
        }),
    )
    .unwrap();
    assert_eq!(
        names_at(&path),
        ["file1", "File2", "file3", "file10", "file11", "File15", "FILE20"],
        "an update puts rows in their place"
    );
    update(
        &path,
        &changes(TableChanges {
            set: vec![("name".into(), text("file12"))],
            set_where: Some(Json::parse(r#"{"n": 0}"#).unwrap()),
            ..TableChanges::default()
        }),
    )
    .unwrap();
    assert_eq!(
        names_at(&path),
        ["File2", "file3", "file10", "file11", "file12", "File15", "FILE20"],
        "a row whose sort value is set moves"
    );
    let reader = Reader::open_path(&path).unwrap();
    reader.verify().unwrap();
    assert_eq!(reader.table(None).unwrap().sort(), order, "the update keeps the order");
    let _ = std::fs::remove_file(&path);
}

/// The file the other libraries read: two tables, one sorted ignoring case and accents with a sorted index on that
/// column, one with a plain leading key and then numbers by value. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_fixture_has_both_orders() {
    let people = WriteTable {
        name: "people".into(),
        columns: vec![column("name", Type::String), column("n", Type::Int)],
        sort: vec![SortKey::new("name").nocase()],
        indexes: vec![jazmin::Index {
            column: "name".into(),
            kind: "sorted".into(),
        }],
        ..WriteTable::default()
    };
    let files = WriteTable {
        name: "files".into(),
        columns: vec![column("region", Type::String), column("name", Type::String)],
        sort: vec![SortKey::new("region"), SortKey::new("name").nocase().natural()],
        ..WriteTable::default()
    };
    let mut writer = Writer::with_tables(Vec::new(), vec![people, files], &WriteOptions::default()).unwrap();
    for (n, name) in ["apple", "Banana", "café", "Cafe2", "Émile", "zebra", "Zoë"].iter().enumerate() {
        writer.write_row(vec![text(name), Value::Int(n as i64)]).unwrap();
    }
    writer.start_table("files").unwrap();
    for (region, name) in [
        ("A", "file1"),
        ("A", "File2"),
        ("A", "file10"),
        ("B", "item 3"),
        ("B", "Item 20"),
        ("B", "ítem 100"),
    ] {
        writer.write_row(vec![text(region), text(name)]).unwrap();
    }
    let bytes = writer.finish().unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::write(fixture("text-orders/rust-text-orders.jzm"), &bytes).unwrap();
    }
    let reader = Reader::open_path(fixture("text-orders/rust-text-orders.jzm")).unwrap();
    reader.verify().unwrap();
    let people = reader.table(Some("people")).unwrap();
    assert_eq!((people.sorted_by(), people.sort()), (&[][..], &[SortKey::new("name").nocase()][..]));
    let files = reader.table(Some("files")).unwrap();
    assert_eq!(files.sorted_by(), ["region"]);
    assert_eq!(files.sort(), [SortKey::new("region"), SortKey::new("name").nocase().natural()]);
}
