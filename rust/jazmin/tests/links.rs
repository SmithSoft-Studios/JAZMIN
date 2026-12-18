//! Links between a file's tables (spec 6.6, metadata `jazmin.links`): declared when written, checked against the
//! tables, read back, and checked against the rows, as the JavaScript and .NET libraries do.

use std::path::PathBuf;

use jazmin::{
    append, generate_access_key, Append, Column, Error, Json, Link, LinkCheck, LinkMethod, LinkSide, OpenOptions, Reader, Type, Value, WriteOptions,
    WriteTable, Writer,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
}

fn links_fixture() -> Json {
    Json::parse(&std::fs::read_to_string(fixture("links/links.json")).unwrap()).unwrap()
}

fn type_named(name: &str) -> Type {
    match name {
        "string" => Type::String,
        "int" => Type::Int,
        "decimal" => Type::Decimal,
        other => panic!("{other}"),
    }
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

/// A value of `links.json`, as a column of its type holds it.
fn value(json: &Json, column_type: Type) -> Value {
    match (json, column_type) {
        (Json::Null, _) => Value::Null,
        (Json::String(text), Type::Decimal) => Value::Decimal(text.clone()),
        (Json::String(text), _) => Value::String(text.clone()),
        (Json::Number(n), _) => Value::Int(n.parse().unwrap()),
        (other, _) => panic!("{other:?}"),
    }
}

fn side(json: &Json) -> LinkSide {
    LinkSide {
        table: json.get("table").and_then(Json::as_str).unwrap().to_owned(),
        columns: json
            .get("columns")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_owned())
            .collect(),
    }
}

fn links_of(json: &Json) -> Vec<Link> {
    json.get("links")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|link| Link {
            name: link.get("name").and_then(Json::as_str).unwrap().to_owned(),
            from: side(link.get("from").unwrap()),
            to: side(link.get("to").unwrap()),
        })
        .collect()
}

/// The tables of `links.json`, and their rows.
fn tables_of(json: &Json) -> Vec<(WriteTable, Vec<Vec<Value>>)> {
    json.get("tables")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|table| {
            let columns: Vec<Column> = table
                .get("columns")
                .and_then(Json::as_array)
                .unwrap()
                .iter()
                .map(|c| {
                    column(
                        c.get("name").and_then(Json::as_str).unwrap(),
                        type_named(c.get("type").and_then(Json::as_str).unwrap()),
                    )
                })
                .collect();
            let rows = table
                .get("rows")
                .and_then(Json::as_array)
                .unwrap()
                .iter()
                .map(|row| row.as_array().unwrap().iter().zip(&columns).map(|(v, c)| value(v, c.column_type)).collect())
                .collect();
            let sorted_by = table
                .get("sortedBy")
                .and_then(Json::as_array)
                .map(|names| names.iter().map(|n| n.as_str().unwrap().to_owned()).collect())
                .unwrap_or_default();
            let write = WriteTable {
                name: table.get("name").and_then(Json::as_str).unwrap().to_owned(),
                columns,
                sorted_by,
                ..WriteTable::default()
            };
            (write, rows)
        })
        .collect()
}

fn write_tables(tables: &[(WriteTable, Vec<Vec<Value>>)], options: &WriteOptions) -> jazmin::Result<Vec<u8>> {
    let mut writer = Writer::with_tables(Vec::new(), tables.iter().map(|(table, _)| table.clone()).collect(), options)?;
    for (n, (table, rows)) in tables.iter().enumerate() {
        if n > 0 {
            writer.start_table(&table.name)?;
        }
        for row in rows {
            writer.write_row(row.clone())?;
        }
    }
    writer.finish()
}

/// A check as `links.json` writes it.
fn check_json(check: &LinkCheck) -> Json {
    let values = |rows: &[Vec<Value>]| {
        Json::Array(
            rows.iter()
                .map(|row| {
                    Json::Array(
                        row.iter()
                            .map(|v| match v {
                                Value::String(text) => Json::String(text.clone()),
                                Value::Int(n) => Json::Number(n.to_string()),
                                other => panic!("{other:?}"),
                            })
                            .collect(),
                    )
                })
                .collect(),
        )
    };
    let number = |n: u64| Json::Number(n.to_string());
    Json::Object(vec![
        ("name".into(), Json::String(check.link.name.clone())),
        ("rows".into(), number(check.rows)),
        ("empty".into(), number(check.empty)),
        ("missing".into(), number(check.missing)),
        ("examples".into(), values(&check.examples)),
        ("duplicateTargets".into(), number(check.duplicate_targets)),
        ("duplicateExamples".into(), values(&check.duplicate_examples)),
        ("method".into(), Json::String(check.method.name().into())),
    ])
}

/// What `links.json` says of a file written from it: its links, its metadata, and each link's check.
fn assert_as_the_fixture_says(reader: &Reader, what: &str) {
    let source = links_fixture();
    let links = links_of(&source);
    assert_eq!(reader.links(), links, "{what}");
    assert_eq!(reader.metadata().get("title"), source.get("metadata").and_then(|m| m.get("title")), "{what}");
    let checks: Vec<Json> = reader.check_links(10).unwrap().iter().map(check_json).collect();
    assert_eq!(Json::Array(checks), *source.get("checks").unwrap(), "{what}");
}

/// `spec/fixtures/links/rust-links.jzm`, written from `links.json`, read by the JavaScript and .NET tests; and
/// `js-links.jzm` and `dotnet-links.jzm`, the other libraries', read here. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn links_are_written_read_and_checked_as_the_fixture_says() {
    let source = links_fixture();
    let options = WriteOptions {
        metadata: source.get("metadata").cloned(),
        links: Some(links_of(&source)),
        ..WriteOptions::default()
    };
    let written = write_tables(&tables_of(&source), &options).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::write(fixture("links/rust-links.jzm"), &written).unwrap();
    }
    let reader = Reader::open(written).unwrap();
    reader.verify().unwrap();
    assert_as_the_fixture_says(&reader, "written now");
    for name in ["rust-links.jzm", "js-links.jzm", "dotnet-links.jzm"] {
        assert_as_the_fixture_says(&Reader::open_path(fixture(&format!("links/{name}"))).unwrap(), name);
    }
    // A limit gives the first examples only; the counts stay.
    let first = &reader.check_links(1).unwrap()[0];
    assert_eq!((first.missing, first.examples.len()), (3, 1));
}

/// Links are checked against the tables when written, with the JavaScript library's messages; none removes them.
#[test]
fn links_are_checked_when_written() {
    let source = links_fixture();
    let tables = tables_of(&source);
    let client = links_of(&source).remove(0);
    let refused = |links: Vec<Link>, message: &str| {
        let options = WriteOptions {
            links: Some(links),
            ..WriteOptions::default()
        };
        match write_tables(&tables, &options) {
            Err(Error::Validation(got)) => assert_eq!(got, message),
            other => panic!("{other:?}"),
        }
    };
    let with = |change: &dyn Fn(&mut Link)| {
        let mut link = client.clone();
        change(&mut link);
        vec![link]
    };
    refused(with(&|l| l.to.table = "nope".into()), "Link 'client': to table 'nope' isn't in the file");
    refused(
        with(&|l| l.to.columns = vec!["nope".into()]),
        "Link 'client': table 'clients' has no column 'nope'",
    );
    refused(
        with(&|l| l.to.columns = vec!["name".into(), "clientId".into()]),
        "Link 'client': from and to need as many columns",
    );
    refused(vec![client.clone(), client.clone()], "Link 'client' is declared twice");
    refused(
        with(&|l| l.from.columns = vec!["amount".into()]),
        "Link 'client': transactions.amount is decimal but clients.clientId is string",
    );
    refused(with(&|l| l.name = String::new()), "links[0] needs a name");
    refused(
        with(&|l| l.from.columns = Vec::new()),
        "Link 'client': from.columns: a non-empty list of column names",
    );

    // No links: the metadata's are removed, and the rest of it kept.
    let metadata = Json::parse(r#"{"title": "Statements", "jazmin.links": []}"#).unwrap();
    let options = WriteOptions {
        metadata: Some(metadata),
        links: Some(Vec::new()),
        ..WriteOptions::default()
    };
    let reader = Reader::open(write_tables(&tables, &options).unwrap()).unwrap();
    assert_eq!(reader.metadata(), &Json::parse(r#"{"title": "Statements"}"#).unwrap());
    assert_eq!(reader.links(), []);
}

/// A list in the metadata that is not well formed reads as no links; links given without `links`, in the metadata,
/// are kept as they are.
#[test]
fn links_that_are_not_well_formed_read_as_none() {
    let tables = tables_of(&links_fixture());
    for (text, links) in [
        (r#"{"jazmin.links": 5}"#, 0),
        (r#"{"jazmin.links": [{"name": "x"}]}"#, 0),
        (
            r#"{"jazmin.links": [{"name": "a", "from": {"columns": ["id"]}, "to": {"table": "employees", "columns": ["managerId"]}}]}"#,
            1,
        ),
    ] {
        let options = WriteOptions {
            metadata: Some(Json::parse(text).unwrap()),
            ..WriteOptions::default()
        };
        let reader = Reader::open(write_tables(&tables, &options).unwrap()).unwrap();
        assert_eq!(reader.links().len(), links, "{text}");
        // A side without a table is the file's one unnamed table.
        assert!(reader.links().iter().all(|link| link.from.table.is_empty()), "{text}");
    }
}

/// A link within one table, and the file as it reads after an append: a manager deleted, and the missing one added.
#[test]
fn a_link_within_a_table_is_checked_as_the_file_reads_now() {
    let source = links_fixture();
    let tables: Vec<_> = tables_of(&source).into_iter().filter(|(table, _)| table.name == "employees").collect();
    let manager = links_of(&source).remove(2);
    let options = WriteOptions {
        links: Some(vec![manager]),
        ..WriteOptions::default()
    };
    let path = std::env::temp_dir().join(format!("jazmin-links-{}.jzm", std::process::id()));
    std::fs::write(&path, write_tables(&tables, &options).unwrap()).unwrap();
    let check = |path: &PathBuf| {
        let check = Reader::open_path(path).unwrap().check_links(10).unwrap().remove(0);
        (check.rows, check.empty, check.missing, check.examples, check.method)
    };
    assert_eq!(check(&path), (5, 1, 2, vec![vec![Value::Int(9)], vec![Value::Int(4)]], LinkMethod::Hash));
    append(
        &path,
        &Append {
            insert: vec![vec![Value::Int(4), Value::Int(3)]],
            delete: Some(Json::parse(r#"{"id": 1}"#).unwrap()),
            ..Append::default()
        },
    )
    .unwrap();
    // The added row is the manager (4) that was missing.
    assert_eq!(check(&path), (5, 0, 2, vec![vec![Value::Int(1)], vec![Value::Int(9)]], LinkMethod::Hash));
    let _ = std::fs::remove_file(&path);
}

/// In a file shared with access keys each key checks the rows it sees; the tables are read a partition at a time,
/// so the keys of the target are held even when the tables are sorted by the link.
#[test]
fn each_key_checks_the_links_of_the_rows_it_sees() {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    let owner = keys.get("key").and_then(Json::as_str).unwrap().to_owned();
    let ann = generate_access_key(&owner).unwrap();
    let source = links_fixture();
    let tables: Vec<_> = tables_of(&source)
        .into_iter()
        .filter(|(table, _)| table.name == "clients" || table.name == "transactions")
        .map(|(mut table, rows)| {
            table.partition_by = Some("clientId".into());
            let rows = rows
                .into_iter()
                .filter(|row| row[0] != Value::Null && row[1] != Value::String("Ben again".into()))
                .collect();
            (table, rows)
        })
        .collect();
    let options = WriteOptions {
        key: Some(owner.clone()),
        access: Some(jazmin::Access {
            grants: vec![jazmin::Grant {
                key: ann.clone(),
                rows: jazmin::Granted::Named(vec!["C1".into(), "C3".into()]),
                ..jazmin::Grant::default()
            }],
            ..jazmin::Access::default()
        }),
        links: Some(vec![links_of(&source).remove(0)]),
        ..WriteOptions::default()
    };
    let written = write_tables(&tables, &options).unwrap();
    let check = |key: &str| {
        let check = Reader::open_with(written.clone(), &OpenOptions::key(key))
            .unwrap()
            .check_links(10)
            .unwrap()
            .remove(0);
        (check.rows, check.missing, check.examples, check.duplicate_targets, check.method)
    };
    let text = |t: &str| vec![Value::String(t.into())];
    assert_eq!(check(&ann), (3, 1, vec![text("C3")], 0, LinkMethod::Hash));
    // C2 and C6 repeat.
    assert_eq!(check(&owner), (6, 3, vec![text("C3"), text("C5"), text("C5")], 2, LinkMethod::Hash));
}
