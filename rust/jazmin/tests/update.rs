//! Updates (spec 11.1): a file's rows and metadata changed, written again in its place, as the JavaScript and .NET
//! libraries change them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jazmin::{
    append, grant_access, revoke_access, rotate_key, rotate_owner_key, update, update_with, Access, AccessState, AddFile, AddRow, Append, Column, ColumnGroup,
    EditLimit, EditSettings, Error, FileContent, FileLock, Grant, GrantChange, Granted, Index, Json, Link, LinkSide, LockKind, Mask, MaskShow, OpenOptions,
    Package, Page, Query, Reader, RotatedOwner, SaveShape, SortKey, StoreFile, TableChanges, Type, Update, Updated, Updating, Value, WriteOptions, WriteTable,
    Writer,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
}

/// A folder of its own for each test, removed when it ends.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("jazmin-update-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    /// A copy of a fixture in the folder.
    fn copy(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::copy(fixture(name), &path).unwrap();
        path
    }

    /// The names of the files in the folder: an update leaves none of its own behind.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

/// Days since 1970-01-01 of a date (the civil calendar).
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era_days - 719_468
}

/// A canonical value of `dataset.json` (and `update-changes.json`) as the column's value.
fn value_of(column: &Column, json: &Json) -> Value {
    match (column.column_type, json) {
        (_, Json::Null) => Value::Null,
        (Type::Int, Json::String(text)) => Value::Int(text.parse().unwrap()),
        (Type::Float, Json::Number(n)) => Value::Float(n.parse().unwrap()),
        (Type::Decimal, Json::String(text)) => Value::Decimal(text.clone()),
        (Type::String, Json::String(text)) => Value::String(text.clone()),
        (Type::Bool, Json::Bool(b)) => Value::Bool(*b),
        (Type::DateTime, Json::String(text)) => {
            let part = |range: std::ops::Range<usize>| text[range].parse::<i64>().unwrap();
            let day = days(part(0..4), part(5..7), part(8..10));
            Value::DateTime(((day * 24 + part(11..13)) * 60 + part(14..16)) * 60_000 + part(17..19) * 1000 + part(20..23))
        }
        (Type::Json, json) => Value::Json(json.clone()),
        (other, json) => panic!("{other:?} from {json:?}"),
    }
}

fn member<'a>(json: &'a Json, name: &str) -> Option<&'a Json> {
    match json {
        Json::Object(members) => members.iter().find(|(known, _)| known == name).map(|(_, value)| value),
        _ => None,
    }
}

fn row_of(columns: &[Column], json: &Json) -> Vec<Value> {
    columns
        .iter()
        .map(|column| value_of(column, member(json, &column.name).unwrap_or(&Json::Null)))
        .collect()
}

/// A table's changes from `update-changes.json`, by its columns.
fn changes_of(columns: &[Column], json: &Json) -> TableChanges {
    let rows = |name: &str| match member(json, name) {
        Some(Json::Array(rows)) => rows.iter().map(|row| row_of(columns, row)).collect(),
        _ => Vec::new(),
    };
    let names = |name: &str| match member(json, name) {
        Some(Json::Array(names)) => names.iter().map(|n| if let Json::String(n) = n { n.clone() } else { panic!() }).collect(),
        _ => Vec::new(),
    };
    TableChanges {
        insert: rows("insert"),
        upsert: rows("upsert"),
        key_columns: names("keyColumns"),
        delete: member(json, "delete").cloned(),
        set: match member(json, "set") {
            Some(Json::Object(members)) => members
                .iter()
                .map(|(name, value)| (name.clone(), value_of(columns.iter().find(|c| c.name == *name).unwrap(), value)))
                .collect(),
            _ => Vec::new(),
        },
        set_where: member(json, "where").cloned(),
        ..TableChanges::default()
    }
}

fn rows(path: &Path, table: &str, options: &OpenOptions) -> Vec<Vec<Value>> {
    let reader = Reader::open_path_with(path, options).unwrap();
    let table = reader.table(Some(table)).unwrap();
    table.rows(&Query::default()).unwrap().rows
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text,
        other => panic!("{other:?}"),
    }
}

fn int(value: &Value) -> i64 {
    match value {
        Value::Int(n) => *n,
        other => panic!("{other:?}"),
    }
}

/// `spec/fixtures/rust-update-tables.jzm`: `js-tables.jzm` with the changes of `update-changes.json`. The
/// JavaScript tests make the same update and compare the two files. Written again with `JAZMIN_WRITE_FIXTURES=1`.
#[test]
fn the_update_fixture_is_the_update_the_other_libraries_make() {
    let folder = Folder::new();
    let path = folder.copy("js-tables.jzm");
    let given = Json::parse(&std::fs::read_to_string(fixture("update-changes.json")).unwrap()).unwrap();
    let before = Reader::open_path(&path).unwrap();
    let mut changes = Update {
        metadata: member(&given, "metadata").cloned(),
        ..Update::default()
    };
    for name in ["people", "countries"] {
        let columns = before.table(Some(name)).unwrap().columns().to_vec();
        changes
            .tables
            .push((name.to_owned(), changes_of(&columns, member(member(&given, "tables").unwrap(), name).unwrap())));
    }
    let (people_before, columns_before) = {
        let table = before.table(Some("people")).unwrap();
        (table.rows(&Query::default()).unwrap().rows, table.columns().to_vec())
    };
    let indexes_before: Vec<_> = ["people", "countries"].iter().map(|name| before.table(Some(name)).unwrap().indexes()).collect();
    drop(before);

    let done = update(&path, &changes).unwrap();
    assert_eq!(
        done,
        vec![
            (
                "people".to_owned(),
                Updated {
                    row_count: 404,
                    inserted: 2,
                    updated: 11,
                    deleted: 98
                }
            ),
            (
                "countries".to_owned(),
                Updated {
                    row_count: 8,
                    inserted: 3,
                    updated: 2,
                    deleted: 0
                }
            ),
        ]
    );
    assert_eq!(folder.names(), ["js-tables.jzm"]);

    let after = Reader::open_path(&path).unwrap();
    after.verify().unwrap();
    assert_eq!(after.tables(), ["people", "countries"]);
    assert_eq!(
        format!("{:?}", after.metadata()),
        format!(
            "{:?}",
            Json::parse(r#"{"title":"JAZMIN interop dataset","version":2,"updated":"by the update fixture"}"#).unwrap()
        )
    );
    let people = after.table(Some("people")).unwrap();
    assert_eq!(people.columns(), columns_before.as_slice(), "descriptions and attributes carry over");
    let indexes_after: Vec<_> = ["people", "countries"].iter().map(|name| after.table(Some(name)).unwrap().indexes()).collect();
    // The people's indexes carry over. The countries' sorted index on their first sort column is not written again:
    // the order finds those values (spec 6.7), as the JavaScript and .NET updates do.
    assert_eq!(format!("{:?}", indexes_after[0]), format!("{:?}", indexes_before[0]));
    assert_eq!(format!("{:?}", indexes_before[1]), r#"[Index { column: "country", kind: "sorted" }]"#);
    assert!(indexes_after[1].is_empty());
    assert_eq!(after.table(Some("countries")).unwrap().sorted_by(), ["country"]);

    let people = people.rows(&Query::default()).unwrap().rows;
    // The file's rows in their order, NA deleted but for the rows upserted (1 and 21 are in NA): 1, 20 and 21
    // replaced where they were.
    let kept: Vec<&Vec<Value>> = people_before
        .iter()
        .filter(|row| row[2] != Value::String("NA".into()) || [1, 20, 21].contains(&int(&row[0])))
        .collect();
    assert_eq!(people.len(), kept.len() + 2);
    for (row, was) in people.iter().zip(&kept) {
        assert_eq!(row[0], was[0], "the order of the rows");
        match int(&row[0]) {
            1 => assert_eq!(text(&row[1]), "Person 1 Kept"),
            20 => assert_eq!((text(&row[1]), text(&row[2])), ("Person 20 Last", "ZW")),
            21 => assert_eq!(text(&row[1]), "Person 21 Upserted"),
            id if id < 10 => assert_eq!((&row[3], &row[6]), (&Value::Float(1.5), &Value::Bool(false)), "set on row {id}"),
            _ => assert_eq!(row, *was),
        }
    }
    let added: Vec<i64> = people[kept.len()..].iter().map(|row| int(&row[0])).collect();
    assert_eq!(added, [9000, 9001], "inserted rows, then upserted rows with a new key");

    let countries = rows(&path, "countries", &OpenOptions::default());
    let order: Vec<(&str, i64)> = countries.iter().map(|row| (text(&row[0]), int(&row[1]))).collect();
    assert_eq!(
        order,
        [
            ("AA", 0),
            ("AB", 80),
            ("BW", 999),
            ("Côte d’Ivoire", 100),
            ("NA", 100),
            ("NA", 1),
            ("ZW", 100),
            ("ZZ", 2)
        ]
    );
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("rust-update-tables.jzm")).unwrap();
    }
}

/// A table that is not sorted: an upserted row takes the place of the first row with its key, and later rows with
/// that key go; inserted rows, then upserted rows with a new key, come at the end.
#[test]
fn rows_change_where_they_are() {
    let folder = Folder::new();
    let path = folder.0.join("people.jzm");
    let columns = vec![column("id", Type::Int), column("name", Type::String), column("score", Type::Float)];
    let row = |id: i64, name: &str, score: f64| vec![Value::Int(id), Value::String(name.into()), Value::Float(score)];
    let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns, &WriteOptions::default()).unwrap();
    for given in [row(1, "a", 1.0), row(2, "b", 2.0), row(1, "a again", 3.0), row(3, "c", -0.0), row(4, "d", 4.0)] {
        writer.write_row(given).unwrap();
    }
    writer.finish().unwrap();

    let changes = TableChanges {
        upsert: vec![row(1, "one", 10.0), row(5, "five", 5.0), row(1, "one, last", 11.0)],
        key_columns: vec!["id".into()],
        insert: vec![row(6, "six", 6.0)],
        delete: Json::parse(r#"{"name": "d"}"#),
        set: vec![("name".into(), Value::String("zero".into()))],
        set_where: Json::parse(r#"{"score": 0}"#),
        ..TableChanges::default()
    };
    let done = update(
        &path,
        &Update {
            tables: vec![(String::new(), changes)],
            ..Update::default()
        },
    )
    .unwrap();
    assert_eq!(
        done,
        [(
            String::new(),
            Updated {
                row_count: 5,
                inserted: 2,
                updated: 2,
                deleted: 2
            }
        )]
    );
    let names: Vec<String> = rows(&path, "", &OpenOptions::default()).iter().map(|row| text(&row[1]).to_owned()).collect();
    assert_eq!(names, ["one, last", "b", "zero", "six", "five"], "-0 is matched by 0");

    // Keys compare as filters do: a float key of 0 is the row whose key is -0.
    let by_score = TableChanges {
        upsert: vec![row(7, "by score", 0.0)],
        key_columns: vec!["score".into()],
        ..TableChanges::default()
    };
    let done = update(
        &path,
        &Update {
            tables: vec![(String::new(), by_score)],
            ..Update::default()
        },
    )
    .unwrap();
    assert_eq!(
        done[0].1,
        Updated {
            row_count: 5,
            inserted: 0,
            updated: 1,
            deleted: 0
        }
    );
    let names: Vec<String> = rows(&path, "", &OpenOptions::default()).iter().map(|row| text(&row[1]).to_owned()).collect();
    assert_eq!(names, ["one, last", "b", "by score", "six", "five"]);
}

/// A file with a key, and one with a password, are written again with them: the password with its rounds.
#[test]
fn in_two_steps_the_columns_are_known_before_the_changes() {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    let Some(Json::String(password)) = member(&keys, "password") else {
        panic!("password")
    };
    let folder = Folder::new();
    let path = folder.copy("js-password.jzm");
    let opened = Updating::open(&path, None, Some(password)).unwrap();
    let table = &opened.tables()[0];
    assert_eq!(table.name(), "");
    let at = table.columns().iter().position(|column| column.name == "score").unwrap();
    assert_eq!(table.columns()[at].column_type, Type::Float);
    // The key or password is the one it was opened with: those given to apply are not read.
    let given = Update {
        tables: vec![(
            String::new(),
            TableChanges {
                delete: Json::parse(r#"{"id": {"gte": 10}}"#),
                ..TableChanges::default()
            },
        )],
        password: Some("not the password".into()),
        ..Update::default()
    };
    assert_eq!(
        opened.apply(&given).unwrap()[0].1,
        Updated {
            row_count: 10,
            inserted: 0,
            updated: 0,
            deleted: 490
        }
    );
    assert_eq!(rows(&path, "", &OpenOptions::password(password.as_str())).len(), 10);
    assert_eq!(folder.names(), ["js-password.jzm"]);
    assert!(matches!(Updating::open(&path, Some("jzk1-x"), Some(password)), Err(Error::Validation(_))));
}

#[test]
fn an_encrypted_file_stays_encrypted_with_its_key_or_password() {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    let secret = |name: &str| match member(&keys, name) {
        Some(Json::String(text)) => text.clone(),
        _ => panic!("{name}"),
    };
    let folder = Folder::new();
    for (name, options, given) in [
        (
            "js-key.jzm",
            OpenOptions::key(secret("key")),
            Update {
                key: Some(secret("key")),
                ..Update::default()
            },
        ),
        (
            "js-password.jzm",
            OpenOptions::password(secret("password")),
            Update {
                password: Some(secret("password")),
                ..Update::default()
            },
        ),
    ] {
        let path = folder.copy(name);
        let before = rows(&path, "", &options);
        let given = Update {
            tables: vec![(
                String::new(),
                TableChanges {
                    delete: Json::parse(r#"{"id": {"gte": 100}}"#),
                    ..TableChanges::default()
                },
            )],
            ..given
        };
        assert_eq!(
            update(&path, &given).unwrap()[0].1,
            Updated {
                row_count: 100,
                inserted: 0,
                updated: 0,
                deleted: 400
            }
        );
        assert_eq!(rows(&path, "", &options), before[..100].to_vec(), "{name}");
        assert!(matches!(Reader::open_path(&path), Err(Error::Key(_))), "{name}: still encrypted");
        let bytes = std::fs::read(&path).unwrap();
        if name == "js-password.jzm" {
            assert_eq!(u32::from_le_bytes(bytes[56..60].try_into().unwrap()), 1000, "the file's rounds");
        }
        // Without the key, or with another, nothing is written.
        for wrong in [
            Update::default(),
            Update {
                password: Some("not it".into()),
                ..Update::default()
            },
        ] {
            assert!(matches!(update(&path, &wrong), Err(Error::Key(_))), "{name}");
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
        }
    }
    assert_eq!(folder.names(), ["js-key.jzm", "js-password.jzm"]);
}

/// What the core cannot write again is refused, and so are changes that cannot be: the file is left as it was.
#[test]
fn what_cannot_be_updated_is_refused_and_the_file_stays() {
    let folder = Folder::new();
    let path = folder.copy("js-tables.jzm");
    let bytes = std::fs::read(&path).unwrap();
    let id = |n: i64| vec![Value::Int(n), Value::Null, Value::Null];
    let refused = |changes: Vec<(&str, TableChanges)>, said: &str| {
        let given = Update {
            tables: changes.into_iter().map(|(name, c)| (name.to_owned(), c)).collect(),
            ..Update::default()
        };
        match update(&path, &given) {
            Err(Error::Validation(message)) => assert!(message.contains(said), "{said}: {message}"),
            other => panic!("{said}: {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{said}");
    };
    refused(vec![("nobody", TableChanges::default())], "The file has no table 'nobody'");
    refused(
        vec![("people", TableChanges::default()), ("people", TableChanges::default())],
        "Table 'people': its changes are given twice",
    );
    refused(
        vec![(
            "countries",
            TableChanges {
                upsert: vec![id(1)],
                ..TableChanges::default()
            },
        )],
        "upsert needs key_columns",
    );
    refused(
        vec![(
            "people",
            TableChanges {
                key_columns: vec!["blob".into()],
                ..TableChanges::default()
            },
        )],
        "a binary column does not identify a row",
    );
    refused(
        vec![(
            "people",
            TableChanges {
                key_columns: vec!["nothing".into()],
                ..TableChanges::default()
            },
        )],
        "key_columns: unknown column 'nothing'",
    );
    refused(
        vec![(
            "people",
            TableChanges {
                set: vec![("score".into(), Value::Float(1.0))],
                ..TableChanges::default()
            },
        )],
        "set and set_where go together",
    );
    refused(
        vec![(
            "people",
            TableChanges {
                set_where: Json::parse("{}"),
                ..TableChanges::default()
            },
        )],
        "set and set_where go together",
    );
    refused(
        vec![(
            "people",
            TableChanges {
                set: vec![("score".into(), Value::String("high".into()))],
                set_where: Json::parse("{}"),
                ..TableChanges::default()
            },
        )],
        "Table 'people': set: Column 'score'",
    );
    refused(
        vec![(
            "people",
            TableChanges {
                set: vec![("id".into(), Value::Null)],
                set_where: Json::parse("{}"),
                ..TableChanges::default()
            },
        )],
        "Table 'people': set: Column 'id'",
    );
    refused(
        vec![(
            "countries",
            TableChanges {
                insert: vec![vec![Value::Null]],
                ..TableChanges::default()
            },
        )],
        "a row has 1 values and the table 3 columns",
    );
    refused(
        vec![(
            "countries",
            TableChanges {
                delete: Json::parse(r#"{"nothing": 1}"#),
                ..TableChanges::default()
            },
        )],
        "nothing",
    );
    // A row the writer refuses (a value of the wrong type) stops the update: nothing is written.
    refused(
        vec![(
            "countries",
            TableChanges {
                insert: vec![vec![Value::Int(1), Value::Null, Value::Null]],
                ..TableChanges::default()
            },
        )],
        "Column 'country'",
    );
    // Rows inserted out of the sort order cannot be: they are merged in at their place, so this one is not refused.
    assert!(matches!(
        update(&path, &Update { key: Some(test_key("key")), password: Some("x".into()), ..Update::default() }),
        Err(Error::Validation(message)) if message.contains("not both")
    ));
    assert_eq!(folder.names(), ["js-tables.jzm"]);
}

/// In a sorted table, rows whose sort columns `set` changes move to their new place; with more of them than are held, every
/// row is sorted.
#[test]
fn rows_set_in_a_sorted_table_move_to_their_place() {
    let folder = Folder::new();
    let path = folder.0.join("sorted.jzm");
    let columns = vec![column("n", Type::Int), column("tag", Type::String)];
    let options = WriteOptions {
        sorted_by: vec!["n".into()],
        chunk_rows: 1000,
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns.clone(), &options).unwrap();
    for n in 0..30_000 {
        writer.write_row(vec![Value::Int(n), Value::String(format!("{}", n % 3))]).unwrap();
    }
    writer.finish().unwrap();
    let set = |filter: &str, n: i64| TableChanges {
        set: vec![("n".into(), Value::Int(n))],
        set_where: Json::parse(filter),
        ..TableChanges::default()
    };
    let done = update(
        &path,
        &Update {
            tables: vec![(String::new(), set(r#"{"n": {"lt": 3}}"#, 15_000))],
            ..Update::default()
        },
    )
    .unwrap();
    assert_eq!(
        done[0].1,
        Updated {
            row_count: 30_000,
            inserted: 0,
            updated: 3,
            deleted: 0
        }
    );
    let after = rows(&path, "", &OpenOptions::default());
    let around: Vec<(i64, &str)> = after[14_995..15_002].iter().map(|row| (int(&row[0]), text(&row[1]))).collect();
    // After the rows equal to them, in the order they were in.
    assert_eq!(
        around,
        [
            (14_998, "1"),
            (14_999, "2"),
            (15_000, "0"),
            (15_000, "0"),
            (15_000, "1"),
            (15_000, "2"),
            (15_001, "1")
        ]
    );
    assert_eq!(int(&after[0][0]), 3);

    // More than are held: each is at its new place, and rows equal in the order stay in the order they were in.
    let done = update(&path, &first("", set(r#"{"n": {"gte": 1000}}"#, 5))).unwrap();
    assert_eq!((done[0].1.row_count, done[0].1.updated), (30_000, 29_003));
    let sorted = rows(&path, "", &OpenOptions::default());
    let mut expected = after;
    expected.iter_mut().filter(|row| int(&row[0]) >= 1000).for_each(|row| row[0] = Value::Int(5));
    expected.sort_by_key(|row| int(&row[0]));
    assert!(sorted == expected);
}

// Files shared with access keys (spec 7.6, 11.1).

/// A made-up key of `spec/fixtures/keys.json`.
fn test_key(name: &str) -> String {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    match member(&keys, name) {
        Some(Json::String(text)) => text.clone(),
        other => panic!("{name}: {other:?}"),
    }
}

/// Carol's unlock token of a fixture, from `spec/conformance/unlock-tokens.json`.
fn carol_token(file: &str) -> Option<String> {
    let tokens = Json::parse(&std::fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    match member(&tokens, file).and_then(|of| member(of, "carol")) {
        Some(Json::String(token)) => Some(token.clone()),
        _ => None,
    }
}

/// Opens a file with a key of `keys.json`, keeping no record of its use.
fn open_as(path: &Path, name: &str, token: Option<&str>) -> Result<Reader, Error> {
    let options = OpenOptions {
        access_state: AccessState::Off,
        unlock_token: token.map(str::to_owned),
        ..OpenOptions::key(test_key(name))
    };
    Reader::open_path_with(path, &options)
}

/// What a key reads of every table: its name, the columns the key sees, and its rows, in order.
fn view(reader: &Reader) -> Vec<(String, Vec<String>, Vec<Vec<Value>>)> {
    reader
        .tables()
        .into_iter()
        .map(|name| {
            let table = reader.table(Some(name)).unwrap();
            let columns = table.columns().iter().map(|column| column.name.clone()).collect();
            (name.to_owned(), columns, table.rows(&Query::default()).unwrap().rows)
        })
        .collect()
}

fn seen_ids(path: &Path, name: &str, token: Option<&str>) -> Vec<i64> {
    let mut ids: Vec<i64> = view(&open_as(path, name, token).unwrap())[0].2.iter().map(|row| int(&row[0])).collect();
    ids.sort_unstable();
    ids
}

fn named(names: &[&str]) -> Granted {
    Granted::Named(names.iter().map(|name| (*name).to_owned()).collect())
}

fn owned(update: Update) -> Update {
    Update {
        key: Some(test_key("key")),
        ..update
    }
}

/// An update with no grants given keeps every grant as it was, in files of every writer: each key sees the rows and
/// columns it saw, an online key with the token it had, and the new version has an id and a salt of its own.
#[test]
fn a_shared_file_keeps_its_grants() {
    let folder = Folder::new();
    for name in [
        "js-access.jzm",
        "dotnet-access.jzm",
        "rust-access.jzm",
        "js-tables-access.jzm",
        "dotnet-tables-access.jzm",
        "js-many-partitions-access.jzm",
        "dotnet-many-partitions-access.jzm",
        "js-appended-access.jzm",
        "dotnet-appended-access.jzm",
        "rust-appended-access.jzm",
        "js-regrouped-access.jzm",
    ] {
        let path = folder.copy(name);
        let token = carol_token(name);
        let many = name.contains("many-partitions");
        let keys: &[&str] = if many { &["key", "bob", "sally"] } else { &["key", "bob", "sally", "erin"] };
        let views = |path: &Path| keys.iter().map(|key| view(&open_as(path, key, None).unwrap())).collect::<Vec<_>>();
        let online = |path: &Path| token.as_ref().map(|token| view(&open_as(path, "carol", Some(token)).unwrap()));
        let (before, before_online) = (views(&path), online(&path));
        let bytes = std::fs::read(&path).unwrap();
        let indexes = open_as(&path, "key", None).unwrap().table(None).unwrap().indexes();

        update(&path, &owned(Update::default())).unwrap_or_else(|error| panic!("{name}: {error}"));

        let owner = open_as(&path, "key", None).unwrap();
        owner.verify().unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(owner.table(None).unwrap().indexes(), indexes, "{name}");
        assert!(views(&path) == before, "{name}: a key sees something else");
        assert!(online(&path) == before_online, "{name}: the online key sees something else");
        if !many {
            match open_as(&path, "carol", None) {
                Err(Error::UnlockRequired(_)) => {}
                other => panic!("{name}: an online key opened without its token: {:?}", other.map(|_| ()).err()),
            }
        }
        let after = std::fs::read(&path).unwrap();
        assert_ne!(after[8..24], bytes[8..24], "{name}: a new version has a new id");
        assert_ne!(after[24..56], bytes[24..56], "{name}: a new version has a new salt");
    }
}

/// `spec/fixtures/updates/rust-updated-access.jzm`: `js-access.jzm` updated by its owner. Bob is revoked, Sally is granted
/// fewer rows, Carol and Erin keep their grants; rows are changed, deleted, and added, one in a partition that is new.
/// The JavaScript and .NET libraries read it in their own tests, and JavaScript makes the same update itself.
/// `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_owner_updates_rows_and_grants_of_a_shared_file() {
    let folder = Folder::new();
    let path = folder.copy("js-access.jzm");
    let columns = open_as(&path, "key", None).unwrap().table(None).unwrap().columns().to_vec();
    let row = |id: i64, name: &str, country: &str| {
        let mut row = vec![Value::Null; columns.len()];
        row[0] = Value::Int(id);
        for (column, value) in [("name", name), ("country", country)] {
            row[columns.iter().position(|c| c.name == column).unwrap()] = Value::String(value.into());
        }
        row
    };
    let bytes = std::fs::read(&path).unwrap();
    let before = seen_ids(&path, "key", None);
    let done = update(
        &path,
        &owned(Update {
            tables: vec![(
                String::new(),
                TableChanges {
                    insert: vec![row(501, "Added", "BW"), row(502, "Elsewhere", "XX")],
                    upsert: vec![row(100, "Replaced", "BW")],
                    key_columns: vec!["id".into()],
                    delete: Json::parse(r#"{"id": {"lt": 10}}"#),
                    ..TableChanges::default()
                },
            )],
            metadata: Json::parse(r#"{"updatedBy": "the Rust core"}"#),
            revoke: vec![test_key("bob")],
            grants: vec![Grant {
                key: test_key("sally"),
                rows: named(&["BW"]),
                label: Some("Sally".into()),
                ..Grant::default()
            }],
            ..Update::default()
        }),
    )
    .unwrap();
    let deleted = before.iter().filter(|id| **id < 10).count() as u64;
    assert_eq!((done[0].1.inserted, done[0].1.updated, done[0].1.deleted), (2, 1, deleted));
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("updates/rust-updated-access.jzm")).unwrap();
    }
    assert_eq!(folder.names(), ["js-access.jzm"]);

    let owner = open_as(&path, "key", None).unwrap();
    owner.verify().unwrap();
    let mut expected: Vec<i64> = before.iter().copied().filter(|id| *id >= 10).collect();
    expected.extend([501, 502]);
    expected.sort_unstable();
    assert_eq!(seen_ids(&path, "key", None), expected);
    // Revoked: the new version opens nothing for Bob, and the old one, a copy he may have, still does.
    assert!(matches!(open_as(&path, "bob", None), Err(Error::Key(message)) if message.contains("not been granted")));
    let old = folder.0.join("old.jzm");
    std::fs::write(&old, bytes).unwrap();
    assert!(open_as(&old, "bob", None).is_ok());
    // Sally sees Botswana's rows only, the ones added and replaced with them, and every column still.
    let sally = open_as(&path, "sally", None).unwrap();
    let country = columns.iter().position(|column| column.name == "country").unwrap();
    let hers = &view(&sally)[0];
    assert_eq!(hers.1.len(), columns.len());
    assert!(hers.2.iter().all(|row| row[country] == Value::String("BW".into())));
    assert!([100, 501].iter().all(|id| hers.2.iter().any(|row| int(&row[0]) == *id)));
    // Carol and Erin have every partition, the new one too, and not the column group they did not have.
    let token = carol_token("js-access.jzm");
    for (key, token) in [("carol", token.as_deref()), ("erin", None)] {
        assert_eq!(seen_ids(&path, key, token), expected, "{key}");
        assert!(!view(&open_as(&path, key, token).unwrap())[0].1.contains(&"balance".to_owned()), "{key}");
    }
}

#[test]
fn what_an_update_of_a_shared_file_refuses() {
    let folder = Folder::new();
    let path = folder.copy("js-access.jzm");
    let bytes = std::fs::read(&path).unwrap();
    let refused = |given: Update| {
        let error = update(&path, &given).expect_err("it was not refused");
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{error}");
        error
    };
    for key in ["bob", "erin"] {
        let error = refused(Update {
            key: Some(test_key(key)),
            ..Update::default()
        });
        assert!(
            matches!(&error, Error::Key(message) if message == "Only the file owner's master key can modify this file"),
            "{key}: {error}"
        );
    }
    let grant = |name: &str| Grant {
        key: test_key(name),
        ..Grant::default()
    };
    let not_valid = |given: Update, said: &str| match refused(owned(given)) {
        Error::Validation(message) => assert!(message.contains(said), "{said}: {message}"),
        other => panic!("{said}: {other:?}"),
    };
    not_valid(
        Update {
            revoke: vec![test_key("key")],
            ..Update::default()
        },
        "revoke takes access keys (jza1-...)",
    );
    not_valid(
        Update {
            grants: vec![grant("bob"), grant("bob")],
            ..Update::default()
        },
        "is granted twice",
    );
    not_valid(
        Update {
            grants: vec![grant("bob")],
            revoke: vec![test_key("bob")],
            ..Update::default()
        },
        "is both granted and revoked",
    );
    not_valid(
        Update {
            grants: vec![Grant {
                columns: named(&["salaries"]),
                ..grant("bob")
            }],
            ..Update::default()
        },
        "unknown column group 'salaries'",
    );
    let elsewhere = jazmin::generate_access_key(&jazmin::generate_key().unwrap()).unwrap();
    not_valid(
        Update {
            grants: vec![Grant {
                key: elsewhere,
                ..Grant::default()
            }],
            ..Update::default()
        },
        "was issued by a different owner key",
    );
    not_valid(
        Update {
            tables: vec![(
                String::new(),
                TableChanges {
                    set: vec![("country".into(), Value::String("ZA".into()))],
                    set_where: Json::parse(r#"{"id": 12}"#),
                    ..TableChanges::default()
                },
            )],
            ..Update::default()
        },
        "set changes the partition column 'country'",
    );
    assert!(matches!(
        refused(owned(Update {
            revoke: vec!["jza1-mistyped".into()],
            ..Update::default()
        })),
        Error::Key(_)
    ));
    assert_eq!(folder.names(), ["js-access.jzm"]);

    // Grants are of shared files only.
    let plain = folder.copy("js-key.jzm");
    for given in [
        Update {
            grants: vec![grant("bob")],
            ..Update::default()
        },
        Update {
            revoke: vec![test_key("bob")],
            ..Update::default()
        },
    ] {
        match update(&plain, &owned(given)) {
            Err(Error::Validation(message)) => assert!(message.contains("apply only to files shared with access keys"), "{message}"),
            other => panic!("{other:?}"),
        }
    }
}

/// A file of one column shared with these grants.
fn shared(path: &Path, created: Option<i64>, grants: Vec<Grant>) {
    let options = WriteOptions {
        key: Some(test_key("key")),
        created,
        access: Some(Access { grants, ..Access::default() }),
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(Vec::new(), vec![column("id", Type::Int), column("note", Type::String)], &options).unwrap();
    writer.write_row(vec![Value::Int(1), Value::Null]).unwrap();
    std::fs::write(path, writer.finish().unwrap()).unwrap();
}

/// A grant whose time has passed is left out of the new version (spec 7.7), and one that has time left keeps it.
#[test]
fn an_update_drops_grants_that_have_expired() {
    let folder = Folder::new();
    let path = folder.0.join("expiring.jzm");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let day = 86_400_000;
    let grant = |name: &str, expires: i64| Grant {
        key: test_key(name),
        expires: Some(expires),
        ..Grant::default()
    };
    shared(&path, Some(now - 2 * day), vec![grant("bob", now - day), grant("sally", now + day)]);
    assert!(matches!(open_as(&path, "bob", None), Err(Error::AccessExpired(_))));
    update(&path, &owned(Update::default())).unwrap();
    assert!(matches!(open_as(&path, "bob", None), Err(Error::Key(message)) if message.contains("not been granted")));
    assert_eq!(seen_ids(&path, "sally", None), [1]);
    // The time itself was kept: a reader whose clock is after it is refused.
    let later = OpenOptions {
        access_state: AccessState::Off,
        now: Some(now + 2 * day),
        ..OpenOptions::key(test_key("sally"))
    };
    assert!(matches!(Reader::open_path_with(&path, &later), Err(Error::AccessExpired(_))));
}

/// Keys, passwords and tokens are not printed.
#[test]
fn an_updates_keys_are_not_printed() {
    let given = owned(Update {
        password: Some("a secret".into()),
        revoke: vec![test_key("bob")],
        grants: vec![Grant {
            key: test_key("sally"),
            ..Grant::default()
        }],
        ..Update::default()
    });
    let printed = format!("{given:?}");
    for secret in [test_key("key"), test_key("bob"), test_key("sally"), "a secret".into()] {
        assert!(!printed.contains(&secret), "{printed}");
    }
}

/// The files, settings and saved shapes a key sees, with every file's bytes.
#[allow(clippy::type_complexity)]
fn document(reader: &Reader) -> (Vec<(jazmin::EmbeddedFile, Vec<u8>)>, Option<Json>, Vec<jazmin::SavedShape>) {
    let files = reader.files().unwrap();
    (
        files.into_iter().map(|file| (file.clone(), reader.read_file(&file.path).unwrap())).collect(),
        reader.package().unwrap(),
        reader.shapes().unwrap().to_vec(),
    )
}

/// An update keeps the stored files with their bytes, types and actions, the document's settings and the saved
/// shapes, in files of every writer: each key sees of them what it saw.
#[test]
fn an_update_keeps_files_settings_and_shapes() {
    let folder = Folder::new();
    for name in [
        "js-files-key.jzm",
        "dotnet-files-key.jzm",
        "rust-files-key.jzm",
        "browser-files-key.jzm",
        "js-document-key.jzm",
        "dotnet-document-key.jzm",
        "rust-document-key.jzm",
        "js-edit-key.jzm",
        "dotnet-edit-key.jzm",
        "rust-edit-key.jzm",
        "js-shapes-key.jzm",
        "dotnet-shapes-key.jzm",
        "rust-shapes-key.jzm",
        "js-files-access.jzm",
        "dotnet-files-access.jzm",
        "rust-files-access.jzm",
        "js-shapes-access.jzm",
        "dotnet-shapes-access.jzm",
        "rust-shapes-access.jzm",
    ] {
        let path = folder.copy(name);
        let keys: &[&str] = if name.contains("-access") {
            &["key", "bob", "sally", "erin"]
        } else {
            &["key"]
        };
        let seen = |path: &Path| {
            let of = |key: &&str| open_as(path, key, None).ok().map(|reader| (document(&reader), view(&reader)));
            keys.iter().map(of).collect::<Vec<_>>()
        };
        let before = seen(&path);
        let (files, settings, shapes) = &before[0].as_ref().unwrap().0;
        assert!(!files.is_empty() || settings.is_some() || !shapes.is_empty(), "{name}: nothing to keep");

        update(&path, &owned(Update::default())).unwrap_or_else(|error| panic!("{name}: {error}"));

        open_as(&path, "key", None).unwrap().verify().unwrap_or_else(|error| panic!("{name}: {error}"));
        for (n, (before, after)) in before.iter().zip(seen(&path)).enumerate() {
            assert!(*before == after, "{name}: {} sees something else", keys[n]);
        }
    }
}

/// A document whose grants limit what keys send back keeps its settings and every limit: the same change files are
/// taken, and the same refused, after an update as before it.
#[test]
fn an_update_keeps_a_document_with_limits() {
    let folder = Folder::new();
    for name in ["js-edit-limits.jzm", "dotnet-edit-limits.jzm", "rust-edit-limits.jzm"] {
        let path = folder.0.join(name);
        std::fs::copy(fixture("edit-limits").join(name), &path).unwrap();
        let before = document(&open_as(&path, "key", None).unwrap());
        assert!(before.1.as_ref().unwrap().get("edit").is_some(), "{name}");
        update(&path, &owned(Update::default())).unwrap_or_else(|error| panic!("{name}: {error}"));
        let reader = open_as(&path, "key", None).unwrap();
        reader.verify().unwrap();
        assert!(reader.writer_features().iter().any(|feature| feature == "edit-limits"), "{name}");
        assert!(document(&reader) == before, "{name}");
        // An older library finds no settings it knows, so it lets no key send more than its limit (spec 7.9.1).
        drop(reader);
        update(&path, &owned(Update::default())).unwrap_or_else(|error| panic!("{name}, again: {error}"));
    }
}

/// `spec/fixtures/updates/rust-updated-document-access.jzm`: `js-document-access.jzm` (`js/scripts/make-update-fixture.mjs`)
/// updated by its owner: rows deleted and added, and Sally granted a second partition. Each file group's keys are told
/// of a file what they were told before: its actions for that group, and the page only that group knows of. The
/// JavaScript library makes the same update in its tests and compares; .NET reads it. `JAZMIN_WRITE_FIXTURES=1` writes
/// it again.
#[test]
fn a_shared_document_keeps_what_each_group_is_told() {
    let folder = Folder::new();
    let path = folder.0.join("document.jzm");
    std::fs::copy(fixture("updates/js-document-access.jzm"), &path).unwrap();
    let seen = |path: &Path, key: &str| document(&open_as(path, key, None).unwrap());
    let before: Vec<_> = ["key", "bob", "sally", "erin"].map(|key| seen(&path, key)).into();
    update(
        &path,
        &owned(Update {
            tables: vec![(
                String::new(),
                TableChanges {
                    insert: vec![vec![Value::Int(61), Value::String("ZA".into()), Value::String("added".into()), Value::Int(1)]],
                    delete: Json::parse(r#"{"id": {"lt": 4}}"#),
                    ..TableChanges::default()
                },
            )],
            grants: vec![Grant {
                key: test_key("sally"),
                rows: named(&["BW", "NA"]),
                columns: named(&["*"]),
                files: Some(named(&["B"])),
                label: Some("Sally".into()),
                ..Grant::default()
            }],
            ..Update::default()
        }),
    )
    .unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("updates/rust-updated-document-access.jzm")).unwrap();
    }
    let owner = open_as(&path, "key", None).unwrap();
    owner.verify().unwrap();
    for (key, before) in ["key", "bob", "sally", "erin"].iter().zip(&before) {
        assert!(seen(&path, key) == *before, "{key}");
    }
    let actions = |key: &str| {
        let (files, ..) = seen(&path, key);
        let report = files.iter().find(|(file, _)| file.path == "report.html").unwrap();
        report.0.actions.to_string()
    };
    assert_eq!(actions("bob"), r#"{"save":false}"#);
    assert_eq!(actions("sally"), r#"{"print":false,"pdf":{"format":"A5"}}"#);
    assert_eq!(seen_ids(&path, "sally", None).len(), 38);

    // A key granted fewer columns keeps its limit, also where it names a column the key no longer sees.
    let fewer = |files: Option<Granted>| {
        owned(Update {
            grants: vec![Grant {
                key: test_key("bob"),
                columns: named(&["*"]),
                files,
                ..Grant::default()
            }],
            ..Update::default()
        })
    };
    // But not with a file group whose saved shape names a column that is hidden from the key.
    match update(&path, &fewer(Some(named(&["A"])))) {
        Err(Error::Validation(message)) => assert!(message.contains("'Amounts' doesn't fit access key"), "{message}"),
        other => panic!("{other:?}"),
    }
    update(&path, &fewer(None)).unwrap();
    let owner = open_as(&path, "key", None).unwrap();
    assert!(owner.writer_features().iter().any(|feature| feature == "edit-limits"));
    let bob = seen(&path, "bob");
    assert!(!bob.0.iter().any(|(file, _)| file.path == "board.html"));
    assert_eq!(bob.2.len(), 1);
    // A limit given is checked against the document's settings.
    let mut wider = fewer(None);
    wider.grants[0].edit = Some(jazmin::EditLimit {
        delete: Some(true),
        ..jazmin::EditLimit::default()
    });
    match update(&path, &wider) {
        Err(Error::Validation(message)) => assert!(message.contains("doesn't allow deleting rows"), "{message}"),
        other => panic!("{other:?}"),
    }
}

// A table's definition changed by an update: its indexes, and the fields of its lists and objects (spec 5.4, 8).

/// The changes of the first table only.
fn first(name: &str, changes: TableChanges) -> Update {
    Update {
        tables: vec![(name.into(), changes)],
        ..Update::default()
    }
}

fn indexed(given: &[(&str, &[&str])]) -> TableChanges {
    TableChanges {
        indexes: given
            .iter()
            .map(|(column, kinds)| ((*column).to_owned(), kinds.iter().map(|kind| (*kind).to_owned()).collect()))
            .collect(),
        ..TableChanges::default()
    }
}

fn indexes_at(path: &Path, options: &OpenOptions) -> String {
    let reader = Reader::open_path_with(path, options).unwrap();
    reader.verify().unwrap();
    let indexes = reader.table(None).unwrap().indexes();
    indexes
        .iter()
        .map(|index| format!("{}:{}", index.column, index.kind))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Each case's indexes are those the JavaScript library gives for the same update.
#[test]
fn an_update_changes_the_indexes() {
    let folder = Folder::new();
    let path = folder.0.join("indexes.jzm");
    let columns = || {
        vec![
            column("id", Type::Int),
            column("n", Type::String),
            column("b", Type::Binary),
            column("s", Type::String),
        ]
    };
    let make = |sorted: bool| {
        let options = WriteOptions {
            indexes: vec![jazmin::Index {
                column: "n".into(),
                kind: "sorted".into(),
            }],
            sorted_by: if sorted { vec!["id".into()] } else { Vec::new() },
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns(), &options).unwrap();
        for (id, text) in [(1, "quick"), (2, "brown")] {
            writer
                .write_row(vec![Value::Int(id), Value::String(text.into()), Value::Null, Value::String(text.into())])
                .unwrap();
        }
        writer.finish().unwrap();
    };
    let none = OpenOptions::default();
    for (given, sorted, after) in [
        (indexed(&[]), false, "n:sorted"),
        (indexed(&[("s", &["sorted", "trigram"])]), false, "n:sorted s:sorted s:trigram"),
        // In the order of the columns, whatever the order they are given in.
        (indexed(&[("s", &["trigram"]), ("id", &["sorted"])]), false, "id:sorted n:sorted s:trigram"),
        (indexed(&[("n", &[])]), false, ""),
        (indexed(&[("n", &["trigram"])]), false, "n:trigram"),
        (indexed(&[("s", &["sorted", "sorted"])]), false, "n:sorted s:sorted"),
        // The order finds the first sort column's values: it has no sorted index (spec 6.7).
        (indexed(&[("id", &["sorted"])]), true, "n:sorted"),
    ] {
        make(sorted);
        update(&path, &first("", given)).unwrap();
        assert_eq!(indexes_at(&path, &none), after);
    }
    // What the new index finds is what the rows give.
    make(false);
    update(&path, &first("", indexed(&[("s", &["trigram"])]))).unwrap();
    let found = |text: &str| {
        let query = Query {
            filter: Json::parse(&format!(r#"{{"s": {{"contains": "{text}"}}}}"#)),
            ..Query::default()
        };
        Reader::open_path(&path).unwrap().table(None).unwrap().rows(&query).unwrap().rows.len()
    };
    assert_eq!((found("row"), found("xyz")), (1, 0));

    let before = std::fs::read(&path).unwrap();
    for (given, why) in [
        (indexed(&[("zz", &["sorted"])]), "indexes: unknown column 'zz'"),
        (indexed(&[("zz", &[])]), "indexes: unknown column 'zz'"),
        (indexed(&[("s", &["sorted"]), ("s", &[])]), "indexes: column 's' is there twice"),
        (indexed(&[("s", &["hash"])]), "unknown index kind 'hash'"),
        (indexed(&[("b", &["sorted"])]), "a sorted index is not supported on binary"),
        (indexed(&[("id", &["trigram"])]), "a trigram index is not supported on int"),
    ] {
        match update(&path, &first("", given)) {
            Err(Error::Validation(message)) => assert!(message.contains(why), "{message}"),
            other => panic!("{why}: {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), before, "{why}");
        assert_eq!(folder.names(), ["indexes.jzm"], "{why}");
    }
}

/// In a shared file each key finds by a new index the rows its grant opens, and no others.
#[test]
fn a_shared_file_gets_indexes_for_each_key() {
    let folder = Folder::new();
    let path = folder.copy("js-access.jzm");
    let found = |key: &str| {
        let reader = open_as(&path, key, None).unwrap();
        let query = Query {
            filter: Json::parse(r#"{"score": {"gte": 0}, "name": {"contains": "son 1"}}"#),
            ..Query::default()
        };
        reader.table(None).unwrap().rows(&query).unwrap().rows
    };
    let before = ["key", "bob", "sally", "erin"].map(found);
    update(
        &path,
        &owned(first(
            "",
            indexed(&[("score", &["sorted"]), ("name", &["trigram"]), ("id", &[]), ("balance", &["sorted"])]),
        )),
    )
    .unwrap();
    let after = indexes_at(&path, &OpenOptions::key(test_key("key")));
    assert!(
        after.contains("name:trigram") && after.contains("score:sorted") && after.contains("balance:sorted") && !after.contains("id:"),
        "{after}"
    );
    assert!(before.iter().any(|rows| !rows.is_empty()));
    assert!(["key", "bob", "sally", "erin"].map(found) == before);
}

/// `column` with a field that may be null added at its end (for a list, at the end of its items').
fn with_field(column: &Column, field: Column) -> Column {
    let mut grown = column.clone();
    match &mut grown.item {
        Some(item) => item.fields.push(field),
        None => grown.fields.push(field),
    }
    grown
}

/// `spec/fixtures/updates/rust-updated-columns.jzm`: `js-nested.jzm` with new fields in its lists and objects, at each
/// depth, an index, and rows inserted, set and deleted with them. The JavaScript library makes the same update in its
/// tests and compares; .NET reads it. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn an_update_gives_lists_and_objects_new_fields() {
    let folder = Folder::new();
    let path = folder.copy("js-nested.jzm");
    let (columns, before) = {
        let reader = Reader::open_path(&path).unwrap();
        let table = reader.table(None).unwrap();
        (table.columns().to_vec(), table.rows(&Query::default()).unwrap().rows)
    };
    let mut staff = with_field(&columns[1], column("shift", Type::String));
    let projects = &mut staff.item.as_mut().unwrap().fields[8];
    *projects = with_field(projects, column("done", Type::Bool));
    let mut head = columns[2].clone();
    head.fields[1] = with_field(&head.fields[1], column("alt", Type::Float));
    let head = with_field(&head, column("note", Type::String));
    let text = |text: &str| Value::String(text.into());
    let at = |alt: f64| Value::Object(vec![Value::Float(1.5), Value::Null, Value::Float(alt)]);
    let person = |done: bool| {
        let mut fields = vec![Value::Null; 10];
        fields[0] = text("New");
        fields[8] = Value::List(vec![Value::Object(vec![text("P9"), Value::Int(3), Value::Bool(done)])]);
        fields[9] = text("night");
        Value::List(vec![Value::Object(fields), Value::Null])
    };
    let changes = TableChanges {
        columns: vec![head, staff],
        indexes: vec![("id".into(), vec!["sorted".into()])],
        insert: vec![vec![Value::Int(1000), person(true), Value::Null, Value::Null]],
        upsert: vec![vec![Value::Int(7), person(false), Value::Null, Value::Null]],
        key_columns: vec!["id".into()],
        set: vec![("head".into(), Value::Object(vec![text("George"), at(12.5), text("set")]))],
        set_where: Json::parse(r#"{"id": {"lt": 3}}"#),
        delete: Json::parse(r#"{"id": {"gte": 140}}"#),
        ..TableChanges::default()
    };
    let done = update(&path, &first("", changes)).unwrap();
    assert_eq!(
        done[0].1,
        Updated {
            row_count: 141,
            inserted: 1,
            updated: 4,
            deleted: 10
        }
    );
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("updates/rust-updated-columns.jzm")).unwrap();
    }
    assert_eq!(indexes_at(&path, &OpenOptions::default()), "id:sorted");
    let reader = Reader::open_path(&path).unwrap();
    let table = reader.table(None).unwrap();
    assert_eq!(table.columns()[1].item.as_ref().unwrap().fields.last().unwrap().name, "shift");
    let rows = table.rows(&Query::default()).unwrap().rows;
    // A row that no change touched has null in each new field, where it has an object at all.
    let (old, new) = (&before[4], &rows[4]);
    let items = |row: &[Value]| match &row[1] {
        Value::List(items) => items.clone(),
        other => panic!("{other:?}"),
    };
    let (Value::Object(was), Value::Object(is)) = (&items(old)[0], &items(new)[0]) else {
        panic!("not an object")
    };
    assert_eq!((&is[..8], &is[9]), (&was[..8], &Value::Null));
    let (Value::List(was), Value::List(is)) = (&was[8], &is[8]) else {
        panic!("not a list")
    };
    let (Value::Object(was), Value::Object(is)) = (&was[0], &is[0]) else {
        panic!("not an object")
    };
    assert_eq!((&is[..2], &is[2]), (&was[..], &Value::Null));
    assert_eq!(rows[1][2], Value::Object(vec![text("George"), at(12.5), text("set")]));
    assert_eq!(rows[7][1], person(false));
}

/// A filter of an update may name a field it adds: in the rows of the file it is null.
#[test]
fn filters_of_an_update_see_the_fields_it_adds() {
    let folder = Folder::new();
    for sorted in [false, true] {
        let path = folder.0.join("tasks.jzm");
        let mut tasks = column("tasks", Type::List);
        tasks.item = Some(Box::new(Column {
            fields: vec![column("title", Type::String)],
            ..column("item", Type::Object)
        }));
        let options = WriteOptions {
            sorted_by: if sorted { vec!["id".into()] } else { Vec::new() },
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), vec![column("id", Type::Int), tasks.clone()], &options).unwrap();
        let item = |title: &str| Value::List(vec![Value::Object(vec![Value::String(title.into())])]);
        for (id, tasks) in [(1, item("a")), (2, Value::Null), (3, item("c"))] {
            writer.write_row(vec![Value::Int(id), tasks]).unwrap();
        }
        writer.finish().unwrap();
        let changes = TableChanges {
            columns: vec![with_field(&tasks, column("hours", Type::Int))],
            delete: Json::parse(r#"{"tasks": {"any": {"hours": null, "title": "a"}}}"#),
            // In the sorted table the rows it sets move, which are looked for first.
            set: vec![("id".into(), Value::Int(9))],
            set_where: Json::parse(r#"{"tasks": {"any": {"hours": null, "title": "c"}}}"#),
            ..TableChanges::default()
        };
        let done = update(&path, &first("", changes)).unwrap();
        assert_eq!(
            done[0].1,
            Updated {
                row_count: 2,
                inserted: 0,
                updated: 1,
                deleted: 1
            },
            "sorted: {sorted}"
        );
        let rows = Reader::open_path(&path).unwrap().table(None).unwrap().rows(&Query::default()).unwrap().rows;
        let widened = Value::List(vec![Value::Object(vec![Value::String("c".into()), Value::Null])]);
        assert_eq!(rows, [vec![Value::Int(2), Value::Null], vec![Value::Int(9), widened]]);

        // Another change to a column is refused (the rules are an append's, spec 5.4).
        let refused = |column: Column| match update(
            &path,
            &first(
                "",
                TableChanges {
                    columns: vec![column],
                    ..TableChanges::default()
                },
            ),
        ) {
            Err(Error::Validation(message)) => message,
            other => panic!("{other:?}"),
        };
        assert!(refused(column("new", Type::Int)).contains("columns: unknown column 'new'"));
        assert!(refused(tasks).contains("fields cannot be removed"));
    }
}

/// Any number of rows may move in a sorted table, also when the filter may name a new field.
#[test]
fn many_rows_move_in_a_table_given_new_fields() {
    let folder = Folder::new();
    let path = folder.0.join("many.jzm");
    let mut task = column("task", Type::Object);
    task.fields = vec![column("title", Type::String)];
    let options = WriteOptions {
        sorted_by: vec!["id".into()],
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), vec![column("id", Type::Int), task.clone()], &options).unwrap();
    for id in 0..25_001 {
        writer.write_row(vec![Value::Int(id), Value::Null]).unwrap();
    }
    writer.finish().unwrap();
    let moving = |rows: &str| {
        let changes = TableChanges {
            columns: vec![with_field(&task, column("hours", Type::Int))],
            set: vec![("id".into(), Value::Int(-1))],
            set_where: Json::parse(rows),
            ..TableChanges::default()
        };
        update(&path, &first("", changes))
    };
    assert_eq!(
        moving("{}").unwrap()[0].1,
        Updated {
            row_count: 25_001,
            inserted: 0,
            updated: 25_001,
            deleted: 0
        }
    );
    assert_eq!(folder.names(), ["many.jzm"]);
}

/// Each case's order, indexes and first rows are those the JavaScript library gives for the same update.
#[test]
fn an_update_gives_a_table_a_new_order() {
    let folder = Folder::new();
    let nocase = |name: &str| SortKey::new(name).nocase().natural();
    let key = |name: &str| SortKey::new(name);
    let all = "name:trigram name:sorted country:sorted joined:sorted active:sorted";
    // From no order to one, and from that one to others.
    for (from, to, indexes, after, declared) in [
        (None, vec![key("id")], vec![], all.to_owned(), "id"),
        (
            None,
            vec![key("name")],
            vec![],
            format!("id:sorted {}", all.replace(" name:sorted", "")),
            "name",
        ),
        (None, vec![nocase("name"), key("id")], vec![], format!("id:sorted {all}"), ""),
        (Some("id"), vec![], vec![], format!("id:sorted {all}"), ""),
        (
            Some("id"),
            vec![key("country"), key("id")],
            vec![],
            format!("id:sorted {}", all.replace(" country:sorted", "")),
            "country id",
        ),
        (Some("id"), vec![nocase("name")], vec![], format!("id:sorted {all}"), ""),
        (Some("id"), vec![key("id"), key("name")], vec![], all.to_owned(), "id name"),
        (Some("id"), vec![], vec![("id".to_owned(), vec![])], all.to_owned(), ""),
    ] {
        let path = folder.copy("js-plain.jzm");
        let order = |order: Vec<SortKey>, indexes| TableChanges {
            sorted_by: Some(order),
            indexes,
            ..TableChanges::default()
        };
        if let Some(from) = from {
            update(&path, &first("", order(vec![key(from)], Vec::new()))).unwrap();
        }
        update(&path, &first("", order(to.clone(), indexes))).unwrap();
        assert_eq!(indexes_at(&path, &OpenOptions::default()), after, "{to:?}");
        let reader = Reader::open_path(&path).unwrap();
        let table = reader.table(None).unwrap();
        assert_eq!(table.sorted_by().join(" "), declared, "{to:?}");
        assert_eq!(table.row_count(), 500);
        assert_eq!(table.sort().len(), if to.iter().any(|key| key.nocase) { to.len() } else { 0 });
    }
    let path = folder.copy("js-plain.jzm");
    let before = std::fs::read(&path).unwrap();
    for (order, why) in [
        (vec![key("zz")], "sorted_by: unknown column 'zz'"),
        (vec![nocase("id")], "nocase and natural are for string columns"),
        (vec![key("id"), key("id")], "is there twice"),
        (vec![key("extra")], "cannot be sorted"),
    ] {
        match update(
            &path,
            &first(
                "",
                TableChanges {
                    sorted_by: Some(order),
                    ..TableChanges::default()
                },
            ),
        ) {
            Err(Error::Validation(message)) => assert!(message.contains(why), "{message}"),
            other => panic!("{why}: {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), before, "{why}");
    }
}

/// `spec/fixtures/updates/rust-updated-order.jzm`: `js-plain.jzm` put in an order that compares text by itself (spec
/// 6.7), with rows inserted, upserted, set and deleted in the same update. The JavaScript library makes the same update in
/// its tests and compares every row; .NET reads it. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn rows_changed_in_the_same_update_are_in_the_new_order() {
    let folder = Folder::new();
    let path = folder.copy("js-plain.jzm");
    let row = |id: i64, name: &str| {
        let mut row = vec![Value::Null; 9];
        (row[0], row[1]) = (Value::Int(id), Value::String(name.into()));
        row
    };
    let changes = TableChanges {
        sorted_by: Some(vec![SortKey::new("name").nocase().natural()]),
        insert: vec![row(1000, "person 2 ndlovu"), row(1001, "Émile"), row(1002, "emile")],
        upsert: vec![row(7, "PERSON 10"), row(1003, "person 9")],
        key_columns: vec!["id".into()],
        set: vec![("name".into(), Value::String("Person 2 NDLOVU".into()))],
        set_where: Json::parse(r#"{"id": {"gte": 490}}"#),
        delete: Json::parse(r#"{"country": "NA"}"#),
        ..TableChanges::default()
    };
    let done = update(&path, &first("", changes)).unwrap()[0].1;
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("updates/rust-updated-order.jzm")).unwrap();
    }
    let reader = Reader::open_path(&path).unwrap();
    reader.verify().unwrap();
    let rows = reader.table(None).unwrap().rows(&Query::default()).unwrap().rows;
    assert_eq!(rows.len() as u64, done.row_count);
    let at = |id: i64| rows.iter().position(|row| row[0] == Value::Int(id)).unwrap();
    // Equal in the order: the file's rows, as they were, then those inserted.
    assert!(at(2) < at(490) && at(490) < at(1000));
    assert_eq!((at(1001) + 1, at(1003) < at(7)), (at(1002), true));
}

/// A shared file, in which each partition is a part of its own, takes a new order too: each key's rows are in it.
#[test]
fn a_shared_file_gets_a_new_order() {
    let folder = Folder::new();
    for name in ["js-access.jzm", "js-masks-access.jzm"] {
        let path = folder.copy(name);
        let seen = |key: &str| {
            let reader = open_as(&path, key, None).unwrap();
            let table = reader.table(None).unwrap();
            let at = table.columns().iter().position(|column| column.name == "id").unwrap();
            let mut rows = table.rows(&Query::default()).unwrap().rows;
            let ids: Vec<i64> = rows.iter().map(|row| if let Value::Int(id) = row[at] { id } else { panic!() }).collect();
            rows.sort_by_key(|row| if let Value::Int(id) = row[at] { id } else { panic!() });
            (ids, rows)
        };
        let before = ["key", "bob", "sally", "erin"].map(seen);
        let order = vec![SortKey::new("country"), SortKey::new("id")];
        update(
            &path,
            &owned(first(
                "",
                TableChanges {
                    sorted_by: Some(order),
                    ..TableChanges::default()
                },
            )),
        )
        .unwrap();
        open_as(&path, "key", None).unwrap().verify().unwrap();
        for ((_, rows), key) in before.iter().zip(["key", "bob", "sally", "erin"]) {
            let (ids, after) = seen(key);
            assert!(*rows == after, "{name}: {key}");
            let country = open_as(&path, key, None)
                .unwrap()
                .table(None)
                .unwrap()
                .columns()
                .iter()
                .position(|column| column.name == "country")
                .unwrap();
            let text = |id: i64| {
                rows.iter()
                    .find(|row| row.contains(&Value::Int(id)))
                    .map(|row| format!("{:?}", row[country]))
                    .unwrap()
            };
            assert!(
                ids.windows(2)
                    .all(|two| (text(two[0]), two[0]) < (text(two[1]), two[1]) || text(two[0]) == "Null"),
                "{name}: {key}"
            );
        }
    }
}

// A document changed by an update: its files, its settings and its saved shapes (spec 6.8, 11.1).

/// A file to add: its path, the groups that see it and its bytes.
fn added(path: &str, groups: &[&str], bytes: &[u8]) -> AddFile {
    AddFile {
        file: StoreFile {
            path: path.into(),
            groups: groups.iter().map(|group| (*group).to_owned()).collect(),
            ..StoreFile::default()
        },
        content: FileContent::Bytes(bytes.to_vec()),
    }
}

fn shape(name: &str, text: &str) -> SaveShape {
    SaveShape::new(name, Json::parse(text).unwrap())
}

/// A file with two stored files, settings and a default shape, with no key or with one.
fn small_document(folder: &Folder, key: Option<&str>) -> PathBuf {
    let path = folder.0.join(format!("small-{}.jzm", key.unwrap_or("none")));
    let options = WriteOptions {
        key: key.map(test_key),
        package: Some(Package {
            entry: Some("index.html".into()),
            title: Some("T".into()),
            ..Package::default()
        }),
        shapes: vec![SaveShape {
            default: true,
            ..shape("S", r#"{"$rows":"id"}"#)
        }],
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), vec![column("id", Type::Int)], &options).unwrap();
    writer.add_file(&added("index.html", &[], b"").file, b"<p>").unwrap();
    writer.add_file(&added("a.txt", &[], b"").file, b"a").unwrap();
    writer.write_row(vec![Value::Int(1)]).unwrap();
    writer.finish().unwrap();
    path
}

/// What a reader is told of a document, short: its settings, its paths with their bytes, its shapes (a star on a default).
fn told(reader: &Reader) -> (String, String, String) {
    let files = reader.files().unwrap().into_iter().map(|file| {
        let bytes = reader.read_file(&file.path).unwrap();
        format!("{}={}", file.path, String::from_utf8_lossy(&bytes))
    });
    let shapes = reader.shapes().unwrap().iter();
    let shapes = shapes.map(|shape| format!("{}{} {}", shape.name, if shape.default { "*" } else { "" }, shape.shape));
    (
        reader.package().unwrap().map_or_else(|| "none".into(), |settings| settings.to_string()),
        files.collect::<Vec<_>>().join(" "),
        shapes.collect::<Vec<_>>().join(" "),
    )
}

/// Each case's result is the JavaScript library's for the same update.
#[test]
fn an_update_changes_files_settings_and_shapes() {
    let folder = Folder::new();
    for key in [None, Some("key")] {
        let after = |change: Update| {
            let path = small_document(&folder, key);
            update(
                &path,
                &Update {
                    key: key.map(test_key),
                    ..change
                },
            )
            .unwrap();
            let reader = Reader::open_path_with(&path, &key.map_or_else(OpenOptions::default, |key| OpenOptions::key(test_key(key)))).unwrap();
            reader.verify().unwrap();
            assert_eq!(reader.table(None).unwrap().row_count(), 1);
            told(&reader)
        };
        let settings = r#"{"entry":"index.html","title":"T"}"#;
        let one = r#"S* {"$rows":"id"}"#;
        let same = |files: &str| (settings.to_owned(), files.to_owned(), one.to_owned());
        let gone = |paths: &[&str]| paths.iter().map(|path| (*path).to_owned()).collect::<Vec<_>>();

        // Files: added, replaced, removed; removed and added in one update is replaced; a path named twice goes once.
        let add = |files: Vec<AddFile>| Update {
            add_files: files,
            ..Update::default()
        };
        assert_eq!(after(add(vec![added("b.txt", &[], b"b")])), same("a.txt=a b.txt=b index.html=<p>"));
        assert_eq!(after(add(vec![added("a.txt", &[], b"new")])), same("a.txt=new index.html=<p>"));
        assert_eq!(after(add(vec![added("index.html", &[], b"a")])), same("a.txt=a index.html=a"));
        let remove = |paths: &[&str]| Update {
            remove_files: gone(paths),
            ..Update::default()
        };
        assert_eq!(after(remove(&["a.txt", "a.txt"])), same("index.html=<p>"));
        assert_eq!(
            after(Update {
                add_files: vec![added("a.txt", &[], b"again")],
                ..remove(&["a.txt"])
            }),
            same("a.txt=again index.html=<p>")
        );

        // Settings: those given take the place of the file's, all of them.
        let settle = |package: Package| Update {
            package: Some(package),
            ..Update::default()
        };
        let titled = || Package {
            title: Some("N".into()),
            ..Package::default()
        };
        assert_eq!(after(settle(titled())).0, r#"{"title":"N"}"#);
        assert_eq!(after(settle(Package::default())).0, "{}");
        // The first page may go with settings that do not name it, and they may name a file that comes.
        assert_eq!(
            after(Update {
                package: Some(titled()),
                ..remove(&["index.html"])
            })
            .1,
            "a.txt=a"
        );
        let moved = Package {
            pages: vec![Page {
                path: "new.html".into(),
                title: "New".into(),
                ..Page::default()
            }],
            files: vec!["img/".into()],
            ..Package::default()
        };
        let files = vec![added("new.html", &[], b"n"), added("img/x.txt", &[], b"x")];
        assert_eq!(
            after(Update {
                add_files: files,
                ..settle(moved)
            })
            .0,
            r#"{"entry":"new.html","pages":[{"path":"new.html","title":"New"}],"files":["img/"]}"#
        );

        // Shapes: added after those that stay, one of a name the file has in its place, and removed.
        let shapes = |add: Vec<SaveShape>, remove: &[&str]| Update {
            add_shapes: add,
            remove_shapes: gone(remove),
            ..Update::default()
        };
        let other = r#"{"$rows":{"n":"id"}}"#;
        assert_eq!(after(shapes(vec![shape("A", other)], &[])).2, format!("A {other} {one}"));
        assert_eq!(after(shapes(vec![shape("S", other)], &[])).2, format!("S {other}"));
        assert_eq!(after(shapes(vec![shape("S", other)], &["S"])).2, format!("S {other}"));
        assert_eq!(
            after(shapes(Vec::new(), &["S"])),
            (settings.to_owned(), "a.txt=a index.html=<p>".into(), String::new())
        );
    }
}

/// What is wrong is refused with the file as it was, before a new version is written; only the bytes of the files
/// added are read while it is.
#[test]
fn what_cannot_be_changed_in_a_document_is_refused() {
    let folder = Folder::new();
    let path = small_document(&folder, None);
    let before = std::fs::read(&path).unwrap();
    let paths = |paths: &[&str]| paths.iter().map(|path| (*path).to_owned()).collect::<Vec<_>>();
    let entry = |entry: &str| {
        Some(Package {
            entry: Some(entry.into()),
            ..Package::default()
        })
    };
    let default = |name: &str| SaveShape {
        default: true,
        ..shape(name, r#"{"$rows":"id"}"#)
    };
    let cases = [
        (
            Update {
                remove_files: paths(&["x"]),
                ..Update::default()
            },
            "remove_files: no file 'x'",
        ),
        (
            Update {
                remove_files: paths(&["index.html"]),
                ..Update::default()
            },
            "the document's settings (package) name 'index.html'",
        ),
        (
            Update {
                remove_files: paths(&["a.txt"]),
                package: entry("a.txt"),
                ..Update::default()
            },
            "package.entry 'a.txt' is not one of the stored files",
        ),
        (
            Update {
                package: entry("no.html"),
                ..Update::default()
            },
            "package.entry 'no.html' is not one of the stored files",
        ),
        (
            Update {
                add_files: vec![added("n", &[], b"1"), added("n", &[], b"2")],
                ..Update::default()
            },
            "File 'n' is added twice",
        ),
        (
            Update {
                add_files: vec![added("../n", &[], b"1")],
                ..Update::default()
            },
            "../n",
        ),
        (
            Update {
                remove_shapes: paths(&["Q"]),
                ..Update::default()
            },
            "remove_shapes: no saved shape 'Q'",
        ),
        (
            Update {
                add_shapes: vec![default("Z")],
                ..Update::default()
            },
            "both the default",
        ),
        (
            Update {
                add_shapes: vec![shape("Z", r#"{"$rows":"nothing"}"#)],
                ..Update::default()
            },
            "nothing",
        ),
        (
            Update {
                package: Some(Package {
                    edit: Some(EditSettings {
                        key: vec!["no".into()],
                        ..EditSettings::default()
                    }),
                    ..Package::default()
                }),
                ..Update::default()
            },
            "no",
        ),
    ];
    for (change, why) in cases {
        match update(&path, &change) {
            Err(Error::Validation(message)) => assert!(message.contains(why), "{message}"),
            other => panic!("{why}: {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), before, "{why}");
        assert_eq!(folder.names(), ["small-none.jzm"], "{why}");
    }
    // A file on disk that is not there. Settings that name no stored file are refused before it is looked for: nothing
    // of the new version is written by then.
    let missing = |package: Option<Package>| Update {
        add_files: vec![AddFile {
            content: FileContent::Path(folder.0.join("nowhere")),
            ..added("n", &[], b"")
        }],
        package,
        ..Update::default()
    };
    assert!(matches!(update(&path, &missing(None)), Err(Error::Io(_))));
    assert!(matches!(update(&path, &missing(entry("no.html"))), Err(Error::Validation(_))));
    assert_eq!(folder.names(), ["small-none.jzm"]);
}

/// A file added from disk is stored a block at a time, behind a lock when it names one.
#[test]
fn files_added_to_a_shared_file_take_its_groups_and_locks() {
    let folder = Folder::new();
    let path = folder.copy("js-locks-access.jzm");
    let bytes: Vec<u8> = (0..600_000u32).map(|n| (n * 7 % 251) as u8).collect();
    let on_disk = folder.0.join("big.bin");
    std::fs::write(&on_disk, &bytes).unwrap();
    let mut locked = AddFile {
        content: FileContent::Path(on_disk),
        ..added("contracts/big.bin", &[], b"")
    };
    locked.file.lock = Some("contracts".into());
    update(
        &path,
        &owned(Update {
            add_files: vec![locked],
            ..Update::default()
        }),
    )
    .unwrap();
    let erin = open_as(&path, "erin", None).unwrap();
    assert!(matches!(erin.read_file("contracts/big.bin"), Err(Error::FileLocked(_))));
    erin.unlock("contracts", Some("open-contracts"), None).unwrap();
    assert!(erin.read_file("contracts/big.bin").unwrap() == bytes);
    assert_eq!(erin.read_file("contracts/terms.txt").unwrap(), b"Terms for every reader");
    // A lock the file has not.
    let mut other = added("x", &[], b"x");
    other.file.lock = Some("nothing".into());
    match update(
        &path,
        &owned(Update {
            add_files: vec![other],
            ..Update::default()
        }),
    ) {
        Err(Error::Validation(message)) => assert!(message.contains("no lock 'nothing'"), "{message}"),
        other => panic!("{other:?}"),
    }
}

/// The settings given must fit what only a file group's directory says: a page of its own (spec 6.8).
#[test]
fn settings_given_fit_the_pages_of_file_groups() {
    let folder = Folder::new();
    let path = folder.0.join("document.jzm");
    std::fs::copy(fixture("updates/js-document-access.jzm"), &path).unwrap();
    let edit = EditSettings {
        key: vec!["id".into()],
        columns: vec!["amount".into()],
        ..EditSettings::default()
    };
    let listed = Package {
        pages: vec![Page {
            path: "board.html".into(),
            title: "Board".into(),
            ..Page::default()
        }],
        edit: Some(edit.clone()),
        ..Package::default()
    };
    match update(
        &path,
        &owned(Update {
            package: Some(listed),
            ..Update::default()
        }),
    ) {
        Err(Error::Validation(message)) => assert!(message.contains("'board.html': its page is also in package.pages"), "{message}"),
        other => panic!("{other:?}"),
    }
    // A limit a key keeps is stored with the new settings (spec 7.9.1), which allow more than it does.
    let titled = Package {
        title: Some("New".into()),
        edit: Some(EditSettings { add: Some(true), ..edit }),
        ..Package::default()
    };
    update(
        &path,
        &owned(Update {
            package: Some(titled),
            ..Update::default()
        }),
    )
    .unwrap();
    let owner = open_as(&path, "key", None).unwrap();
    assert!(owner.writer_features().iter().any(|feature| feature == "edit-limits"));
    let bob = document(&open_as(&path, "bob", None).unwrap());
    assert_eq!(bob.1.unwrap().get("title").and_then(Json::as_str), Some("New"));
}

/// `spec/fixtures/updates/rust-updated-files-access.jzm`: `js-document-access.jzm` with its files, settings and saved
/// shapes changed by its owner. The JavaScript library makes the same update in its tests and compares what each key
/// sees; .NET reads it. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn a_shared_documents_files_settings_and_shapes_change_for_its_groups() {
    let folder = Folder::new();
    let path = folder.0.join("document.jzm");
    std::fs::copy(fixture("updates/js-document-access.jzm"), &path).unwrap();
    let mut terms = added("notes/terms.txt", &["B"], b"Terms for B");
    terms.file.actions = vec![("save".into(), false)];
    update(
        &path,
        &owned(Update {
            remove_files: vec!["copy.html".into(), "empty.txt".into()],
            add_files: vec![
                added("report.html", &["A", "B"], b"<h1>New report</h1>"),
                terms,
                added("again.html", &[], b"<!doctype html><title>Claims</title><h1>Claims</h1>"),
            ],
            package: Some(Package {
                entry: Some("again.html".into()),
                title: Some("Claims 2026".into()),
                files: vec!["data/".into()],
                edit: Some(EditSettings {
                    key: vec!["id".into()],
                    columns: vec!["amount".into()],
                    add: Some(true),
                    ..EditSettings::default()
                }),
                ..Package::default()
            }),
            remove_shapes: vec!["Amounts".into()],
            add_shapes: vec![
                shape("Notes", r#"{"$rows":{"note":"note"}}"#),
                SaveShape {
                    default: true,
                    groups: vec!["B".into()],
                    ..shape("Ids", r#"{"$rows":"id"}"#)
                },
            ],
            ..Update::default()
        }),
    )
    .unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("updates/rust-updated-files-access.jzm")).unwrap();
    }
    open_as(&path, "key", None).unwrap().verify().unwrap();
    let seen = |key: &str| {
        let (files, settings, shapes) = document(&open_as(&path, key, None).unwrap());
        assert_eq!(settings.unwrap().get("title").and_then(Json::as_str), Some("Claims 2026"), "{key}");
        let paths: Vec<String> = files.into_iter().map(|(file, _)| file.path).collect();
        let shapes: Vec<String> = shapes.into_iter().map(|shape| shape.name).collect();
        (paths.join(" "), shapes.join(" "))
    };
    let of = |paths: &str, shapes: &str| (paths.to_owned(), shapes.to_owned());
    assert_eq!(seen("bob"), of("again.html board.html data/log.txt index.html report.html", "Notes"));
    assert_eq!(seen("sally"), of("again.html data/log.txt index.html notes/terms.txt report.html", "Ids Notes"));
    assert_eq!(
        seen("erin"),
        of("again.html board.html data/log.txt index.html notes/terms.txt report.html", "Ids Notes")
    );
}

// Locks and masked columns (spec 6.8.1, 7.6.8, 11.1).

/// A token of `spec/conformance/unlock-tokens.json`, given out for a fixture: it has none for the .NET library's.
fn token_of(file: &str, name: &str) -> Option<String> {
    let tokens = Json::parse(&std::fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let token = tokens.get(file).and_then(|of| of.get(name)).and_then(Json::as_str);
    assert!(token.is_some() || file.starts_with("dotnet-"), "{file}: no token '{name}'");
    token.map(str::to_owned)
}

/// Opens the locks a key sees, with the passwords of the fixtures and the tokens given out for `file`, and counts them.
fn open_locks(reader: &Reader, file: &str) -> usize {
    let mut opened = 0;
    for lock in reader.locks().unwrap().iter().filter(|lock| !lock.unlocked) {
        let password = match lock.id.as_str() {
            "contracts" => Some("open-contracts"),
            "board" => Some("board-password"),
            "scores" => Some("see-scores"),
            "dates" => Some("see-dates"),
            _ => None,
        };
        let token = match lock.kind {
            LockKind::Password => None,
            _ => match token_of(file, &format!("lock-{}", lock.id)) {
                None => continue,
                token => token,
            },
        };
        reader
            .unlock(&lock.id, password, token.as_deref())
            .unwrap_or_else(|error| panic!("{file}: {}: {error}", lock.id));
        opened += 1;
    }
    opened
}

/// What a key is told of the locks, the files and the masked columns, what it reads of them (a file behind a closed
/// lock: none), and the rows.
fn seen_behind_locks(reader: &Reader) -> impl PartialEq {
    let files: Vec<_> = reader
        .files()
        .unwrap()
        .into_iter()
        .map(|file| {
            let bytes = match reader.read_file(&file.path) {
                Ok(bytes) => Some(bytes),
                Err(Error::FileLocked(_)) => None,
                Err(error) => panic!("{}: {error}", file.path),
            };
            (file, bytes)
        })
        .collect();
    (
        reader.locks().unwrap(),
        files,
        reader.table(None).unwrap().masked().unwrap(),
        reader.package().unwrap(),
        view(reader),
    )
}

/// The fixtures with locks, and the file whose tokens open them.
const BEHIND_LOCKS: [(&str, &str); 6] = [
    ("js-locks-access.jzm", "js-locks-access.jzm"),
    ("dotnet-locks-access.jzm", "dotnet-locks-access.jzm"),
    ("rust-locks-access.jzm", "js-locks-access.jzm"),
    ("js-masks-access.jzm", "js-masks-access.jzm"),
    ("dotnet-masks-access.jzm", "dotnet-masks-access.jzm"),
    ("rust-masks-access.jzm", "js-masks-access.jzm"),
];

/// An update keeps every lock and every masked column, in files of every writer: each key sees what it saw, with its
/// locks closed and with them open, and the passwords and tokens given out before open them.
#[test]
fn an_update_keeps_locks_and_masked_columns() {
    let folder = Folder::new();
    for (name, tokens) in BEHIND_LOCKS {
        let path = folder.copy(name);
        let carol = carol_token(name);
        let mut keys = vec!["key", "bob", "sally", "erin"];
        keys.extend(carol.as_ref().map(|_| "carol"));
        let open = |key: &str| open_as(&path, key, carol.as_deref().filter(|_| key == "carol")).unwrap();
        let seen = || {
            let mut seen = Vec::new();
            let mut opened = 0;
            for key in &keys {
                let reader = open(key);
                let closed = seen_behind_locks(&reader);
                opened += open_locks(&reader, tokens);
                seen.push((closed, seen_behind_locks(&reader)));
            }
            assert!(opened >= if name.starts_with("dotnet-") { 2 } else { 5 }, "{name}: {opened} locks opened");
            seen
        };
        let before = seen();
        let features = open("key").writer_features().to_vec();
        // Twice: what the core wrote is kept as well as what the other libraries wrote.
        for round in ["once", "twice"] {
            update(&path, &owned(Update::default())).unwrap_or_else(|error| panic!("{name}: {error}"));
            let owner = open("key");
            owner.verify().unwrap_or_else(|error| panic!("{name} {round}: {error}"));
            assert_eq!(owner.writer_features(), features, "{name} {round}");
            for ((key, before), after) in keys.iter().zip(&before).zip(seen()) {
                assert!(before.0 == after.0, "{name} {round}: {key} sees something else with its locks closed");
                assert!(before.1 == after.1, "{name} {round}: {key} sees something else with its locks open");
            }
        }
        // A wrong password still opens nothing.
        let sally = open("sally");
        for lock in sally.locks().unwrap().iter().filter(|lock| lock.kind == LockKind::Password) {
            assert!(matches!(sally.unlock(&lock.id, Some("not it"), None), Err(Error::Key(_))), "{name}");
        }
    }
}

/// An append keeps every lock and every masked column too, when it writes the key slots again for a new partition and
/// when it does not: the rows the keys had look the same, with the locks closed and open.
#[test]
fn an_append_keeps_locks_and_masked_columns() {
    let folder = Folder::new();
    for (name, tokens) in BEHIND_LOCKS {
        let path = folder.copy(name);
        let open = |key: &str| open_as(&path, key, None).unwrap();
        let features = open("key").writer_features().to_vec();
        let seen = || {
            let mut seen = Vec::new();
            for key in ["key", "bob", "sally", "erin"] {
                let reader = open(key);
                let closed = seen_behind_locks(&reader);
                let opened = open_locks(&reader, tokens);
                seen.push((key, closed, opened, seen_behind_locks(&reader)));
            }
            seen
        };
        let columns = open("key").table(None).unwrap().columns().to_vec();
        for country in ["XX", "ZA"] {
            let before = seen();
            let row = columns.iter().map(|column| match column.name.as_str() {
                "id" => Value::Int(7000),
                "country" => Value::String(country.into()),
                _ => Value::Null,
            });
            let given = |insert: Vec<Vec<Value>>, delete: Option<&str>| Append {
                insert,
                delete: delete.and_then(Json::parse),
                key: Some(test_key("key")),
                ..Append::default()
            };
            append(&path, &given(vec![row.collect()], None)).unwrap_or_else(|error| panic!("{name}: {error}"));
            append(&path, &given(Vec::new(), Some(r#"{"id": 7000}"#))).unwrap();
            let owner = open("key");
            owner.verify().unwrap_or_else(|error| panic!("{name} {country}: {error}"));
            assert_eq!(owner.writer_features(), features, "{name} {country}");
            for (before, after) in before.iter().zip(&seen()) {
                assert!(before == after, "{name} {country}: {} sees something else", before.0);
            }
        }
    }
}

/// Rows appended to a table with a masked column are masked by the mask's rule, whichever column their value came in;
/// columns that do not identify a row are refused as key columns.
#[test]
fn appended_rows_are_masked_by_the_rule() {
    let folder = Folder::new();
    let path = folder.0.join("cards.jzm");
    let text = |text: &str| Value::String(text.into());
    for (what, kind, card_value, open_value, expected) in [
        ("masked", "secret", text("z4444"), Value::Null, "z4444 ••••44 -"),
        ("not masked", "open", text("z4444"), Value::Null, "- - z4444"),
        ("masked, in the other column", "secret", Value::Null, text("z4444"), "z4444 ••••44 -"),
        ("no value", "secret", Value::Null, Value::Null, "- - -"),
    ] {
        cards(&path, MaskShow::Last(2), None);
        let row = vec![Value::Int(3), card_value, text(kind), Value::Null, open_value];
        let given = |key_columns: &str| Append {
            upsert: vec![row.clone()],
            key_columns: vec![key_columns.into()],
            key: Some(test_key("key")),
            ..Append::default()
        };
        for refused in ["card", "card_unmasked"] {
            let error = append(&path, &given(refused)).unwrap_err().to_string();
            assert!(error.contains("does not identify a row"), "{error}");
        }
        append(&path, &given("id")).unwrap();
        assert_eq!(card(&path, 3), expected, "{what}");
        assert_eq!(card(&path, 1), "x1111 ••••11 -", "{what}");
        let bob = open_as(&path, "bob", None).unwrap();
        let names: Vec<_> = bob.table(None).unwrap().columns().iter().map(|c| c.name.clone()).collect();
        assert_eq!(names, ["id", "kind", "card_shown", "card_unmasked"], "{what}");
    }
}

/// In a file of several tables, each table's rows are masked by its own masks, and a new partition of one table keeps
/// what the keys were granted of the others' column groups.
#[test]
fn an_append_to_one_table_keeps_the_masks_of_another() {
    let folder = Folder::new();
    let path = folder.0.join("tables.jzm");
    let table = |name: &str, masks: Vec<Mask>| WriteTable {
        name: name.into(),
        columns: vec![column("id", Type::Int), column("card", Type::String), column("region", Type::String)],
        partition_by: Some("region".into()),
        masks,
        ..WriteTable::default()
    };
    let mask = Mask {
        show: MaskShow::Last(2),
        ..Mask::new("card", "cards")
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        locks: vec![FileLock {
            password: Some("open the cards".into()),
            iterations: 1000,
            ..FileLock::new("cards")
        }],
        access: Some(Access {
            grants: vec![Grant {
                key: test_key("bob"),
                ..Grant::default()
            }],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let tables = vec![table("plain", Vec::new()), table("masked", vec![mask])];
    let mut writer = Writer::with_tables(Vec::new(), tables, &options).unwrap();
    let row = |id: i64, region: &str| vec![Value::Int(id), Value::String(format!("x{id}{id}")), Value::String(region.into())];
    writer.write_row(row(11, "north")).unwrap();
    writer.start_table("masked").unwrap();
    writer.write_row(row(22, "north")).unwrap();
    std::fs::write(&path, writer.finish().unwrap()).unwrap();
    for (name, id, region) in [("plain", 33, "north"), ("plain", 44, "south"), ("masked", 55, "north"), ("masked", 66, "east")] {
        let mut given = row(id, region);
        if name == "masked" {
            given.push(Value::Null);
        }
        let given = Append {
            table: Some(name.into()),
            insert: vec![given],
            key: Some(test_key("key")),
            ..Append::default()
        };
        append(&path, &given).unwrap_or_else(|error| panic!("{name} {id}: {error}"));
    }
    open_as(&path, "key", None).unwrap().verify().unwrap();
    let bob = open_as(&path, "bob", None).unwrap();
    let values = |table: &str, column: &str| -> Vec<String> {
        let query = Query {
            select: Some(vec![column.into()]),
            ..Query::default()
        };
        let rows = bob.table(Some(table)).unwrap().rows(&query).unwrap().rows;
        rows.iter().map(|row| text(&row[0]).to_owned()).collect()
    };
    assert_eq!(values("plain", "card"), ["x1111", "x3333", "x4444"]);
    assert_eq!(values("masked", "card_shown"), ["••••22", "••••55", "••••66"]);
    bob.unlock("cards", Some("open the cards"), None).unwrap();
    assert_eq!(values("masked", "card"), ["x2222", "x5555", "x6666"]);
}

/// `spec/fixtures/updates/rust-appended-masks-access.jzm`: rows appended by its owner to `js-masks-access.jzm`, of a
/// partition it has and of a new one. The JavaScript library makes the same append in its tests and compares what each
/// key sees; .NET reads it. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_fixture_with_masks_appended_to_that_the_other_libraries_read() {
    let folder = Folder::new();
    let path = folder.copy("js-masks-access.jzm");
    let appending = jazmin::Appending::open(&path, Some(&test_key("key")), None).unwrap();
    let columns = appending.reader().table(None).unwrap().columns().to_vec();
    let row = |id: i64, country: &str| {
        let of = |column: &Column| match column.name.as_str() {
            "id" => Value::Int(id),
            "name" => Value::String(format!("Person {id} Okafor")),
            "country" => Value::String(country.into()),
            "score" => Value::Float(1.5),
            _ => Value::Null,
        };
        columns.iter().map(of).collect::<Vec<_>>()
    };
    let given = Append {
        insert: vec![row(1000, "ZA"), row(1001, "XX"), row(-1, "XX")],
        delete: Json::parse(r#"{"id": {"lt": 3}}"#),
        key: Some(test_key("key")),
        ..Append::default()
    };
    let done = appending.apply(&given).unwrap();
    assert_eq!((done.inserted, done.deleted, done.append_count), (3, 3, 1));
    let made = fixture("updates/rust-appended-masks-access.jzm");
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, &made).unwrap();
    }
    for path in [path, made] {
        let owner = open_as(&path, "key", None).unwrap();
        owner.verify().unwrap();
        assert_eq!(owner.table(None).unwrap().masked().unwrap().len(), 3);
        let count = |key: &str| {
            let reader = open_as(&path, key, None).unwrap();
            let query = Query {
                filter: Json::parse(r#"{"country": "XX"}"#),
                ..Query::default()
            };
            let table = reader.table(None).unwrap();
            table.rows(&query).unwrap().rows.len()
        };
        assert_eq!((count("key"), count("bob"), count("sally"), count("erin")), (2, 0, 0, 2));
    }
}

/// `spec/fixtures/updates/rust-updated-locks-access.jzm` and `rust-updated-masks-access.jzm`: `js-locks-access.jzm` and
/// `js-masks-access.jzm` updated by their owner. The JavaScript library makes the same updates in its tests and
/// compares what each key sees; .NET reads them. `JAZMIN_WRITE_FIXTURES=1` writes them again.
#[test]
fn the_fixtures_with_locks_updated_that_the_other_libraries_read() {
    let folder = Folder::new();
    let json = |text: &str| Json::parse(text);
    let text = |text: &str| Value::String(text.into());
    for (name, made) in [
        ("js-locks-access.jzm", "updates/rust-updated-locks-access.jzm"),
        ("js-masks-access.jzm", "updates/rust-updated-masks-access.jzm"),
    ] {
        let path = folder.copy(name);
        let updating = Updating::open(&path, Some(&test_key("key")), None).unwrap();
        let columns = updating.tables()[0].columns().to_vec();
        let row = |id: i64, name: &str, score: f64| {
            let of = |column: &Column| match column.name.as_str() {
                "id" => Value::Int(id),
                "name" => Value::String(name.into()),
                "country" => Value::String("ZA".into()),
                "score" => Value::Float(score),
                _ => Value::Null,
            };
            columns.iter().map(of).collect::<Vec<_>>()
        };
        let changes = TableChanges {
            insert: vec![row(1000, "Person 1000 Okafor", 1.5), row(-1, "Person -1 Okafor", 2.5)],
            delete: json(r#"{"id": {"lt": 3}}"#),
            set: vec![("name".into(), text("Renamed Person")), ("score".into(), Value::Float(7.25))],
            set_where: json(r#"{"id": {"in": [5, 150]}}"#),
            ..TableChanges::default()
        };
        // Bob's key is revoked, and Erin's is given every column: masked ones masked.
        let given = Update {
            tables: vec![(String::new(), changes)],
            revoke: vec![test_key("bob")],
            grants: vec![Grant {
                key: test_key("erin"),
                label: Some("Erin".into()),
                ..Grant::default()
            }],
            ..Update::default()
        };
        let done = updating.apply(&given).unwrap();
        assert_eq!((done[0].1.inserted, done[0].1.updated), (2, 2), "{name}");
        if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
            std::fs::copy(&path, fixture(made)).unwrap();
        }
        let source = name;
        for path in [path, fixture(made)] {
            let owner = open_as(&path, "key", None).unwrap();
            owner.verify().unwrap();
            assert!(matches!(open_as(&path, "bob", None), Err(Error::Key(_))));
            let erin = open_as(&path, "erin", None).unwrap();
            if source != "js-masks-access.jzm" {
                assert_eq!((erin.files().unwrap().len(), open_locks(&erin, source)), (5, 3));
                for file in erin.files().unwrap() {
                    erin.read_file(&file.path).unwrap();
                }
                continue;
            }
            let one = |reader: &Reader, id: i64| {
                let query = Query {
                    select: Some(["name_shown", "name_unmasked"].map(str::to_owned).to_vec()),
                    filter: Json::parse(&format!(r#"{{"id": {id}}}"#)),
                    ..Query::default()
                };
                reader.table(None).unwrap().rows(&query).unwrap().rows.remove(0)
            };
            assert_eq!(erin.table(None).unwrap().masked().unwrap().len(), 3);
            assert!(!erin
                .table(None)
                .unwrap()
                .columns()
                .iter()
                .any(|c| ["name", "score", "joined"].contains(&c.name.as_str())));
            for (id, shown) in [(150, "R••••on"), (1000, "P••••or")] {
                assert_eq!(one(&erin, id), [text(shown), Value::Null], "{id}");
            }
            for (id, open) in [(5, "Renamed Person"), (-1, "Person -1 Okafor")] {
                assert_eq!(one(&erin, id), [Value::Null, text(open)], "{id}");
            }
            assert_eq!(open_locks(&erin, source), 3);
            assert!(erin.table(None).unwrap().columns().iter().any(|c| c.name == "name"));
        }
    }
}

/// A shared file of cards, masked in the rows marked secret; `sorted`: by this column.
fn cards(path: &Path, show: MaskShow, sorted: Option<&str>) {
    let mask = Mask {
        show,
        rows: Json::parse(r#"{"kind": "secret"}"#),
        ..Mask::new("card", "cards")
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        locks: vec![FileLock {
            password: Some("open the cards".into()),
            iterations: 1000,
            ..FileLock::new("cards")
        }],
        sorted_by: sorted.into_iter().map(str::to_owned).collect(),
        access: Some(Access {
            grants: vec![Grant {
                key: test_key("bob"),
                ..Grant::default()
            }],
            masks: vec![mask],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let columns = vec![column("id", Type::Int), column("card", Type::String), column("kind", Type::String)];
    let mut writer = Writer::new(Vec::new(), columns, &options).unwrap();
    for (id, card, kind) in [(1, "x1111", "secret"), (2, "x2222", "open")] {
        writer
            .write_row(vec![Value::Int(id), Value::String(card.into()), Value::String(kind.into())])
            .unwrap();
    }
    std::fs::write(path, writer.finish().unwrap()).unwrap();
}

/// The cards as stored: the masked value, what it shows, and the value that is not masked ("-" for none).
fn card(path: &Path, id: i64) -> String {
    let reader = open_as(path, "key", None).unwrap();
    let query = Query {
        select: Some(["card", "card_shown", "card_unmasked"].map(str::to_owned).to_vec()),
        filter: Json::parse(&format!(r#"{{"id": {id}}}"#)),
        ..Query::default()
    };
    let row = reader.table(None).unwrap().rows(&query).unwrap().rows.remove(0);
    let word = |value: &Value| match value {
        Value::Null => "-".to_owned(),
        other => text(other).to_owned(),
    };
    row.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// A row added or changed is masked, or not, by the mask's own rule: also when the change is to the column the rule
/// looks at, and an empty value set leaves nothing of the old one.
#[test]
fn a_changed_row_is_masked_by_the_rule() {
    let folder = Folder::new();
    let path = folder.0.join("cards.jzm");
    let text = |text: &str| Value::String(text.into());
    let filter = |text: &str| Json::parse(text);
    let set = |name: &str, value: Value, id: i64| TableChanges {
        set: vec![(name.into(), value)],
        set_where: filter(&format!(r#"{{"id": {id}}}"#)),
        ..TableChanges::default()
    };
    // As the file has them: id, card, kind, card_shown, card_unmasked.
    let row = |id: i64, card: Value, kind: &str, open: Value| vec![Value::Int(id), card, text(kind), Value::Null, open];
    let upsert = |row: Vec<Value>| TableChanges {
        upsert: vec![row],
        key_columns: vec!["id".into()],
        ..TableChanges::default()
    };
    let insert = |row: Vec<Value>| TableChanges {
        insert: vec![row],
        ..TableChanges::default()
    };
    let both = |a: (&str, Value), b: (&str, Value)| TableChanges {
        set: vec![(a.0.into(), a.1), (b.0.into(), b.1)],
        set_where: filter(r#"{"id": 2}"#),
        ..TableChanges::default()
    };
    for sorted in [None, Some("id")] {
        for (what, changes, id, expected) in [
            ("nothing", TableChanges::default(), 1, "x1111 ••••11 -"),
            ("nothing", TableChanges::default(), 2, "- - x2222"),
            ("a masked value", set("card", text("y3333"), 1), 1, "y3333 ••••33 -"),
            ("a value not masked", set("card", text("y3333"), 2), 2, "- - y3333"),
            ("no value, masked", set("card", Value::Null, 1), 1, "- - -"),
            ("no value, not masked", set("card", Value::Null, 2), 2, "- - -"),
            ("now masked", set("kind", text("secret"), 2), 2, "x2222 ••••22 -"),
            ("moved and emptied", both(("id", Value::Int(8)), ("card", Value::Null)), 8, "- - -"),
            ("moved and masked", both(("id", Value::Int(8)), ("kind", text("secret"))), 8, "x2222 ••••22 -"),
            ("no longer masked", set("kind", text("open"), 1), 1, "- - x1111"),
            ("added, masked", insert(row(3, text("z4444"), "secret", Value::Null)), 3, "z4444 ••••44 -"),
            ("added, not masked", insert(row(3, text("z4444"), "open", Value::Null)), 3, "- - z4444"),
            (
                "added in the other column",
                insert(row(3, Value::Null, "secret", text("z4444"))),
                3,
                "z4444 ••••44 -",
            ),
            ("given again as it is", upsert(row(2, Value::Null, "open", text("x2222"))), 2, "- - x2222"),
            (
                "given again, now masked",
                upsert(row(2, Value::Null, "secret", text("x2222"))),
                2,
                "x2222 ••••22 -",
            ),
        ] {
            cards(&path, MaskShow::Last(2), sorted);
            let changes = vec![(String::new(), changes)];
            update(
                &path,
                &owned(Update {
                    tables: changes,
                    ..Update::default()
                }),
            )
            .unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(card(&path, id), expected, "{what}");
            // Nothing a key reads with its lock closed has the masked value.
            let bob = open_as(&path, "bob", None).unwrap();
            let table = bob.table(None).unwrap();
            let names: Vec<_> = table.columns().iter().map(|c| c.name.as_str()).collect();
            assert_eq!(names, ["id", "kind", "card_shown", "card_unmasked"], "{what}");
        }
    }
    // Of rows given twice the last one counts, and is masked as any other.
    cards(&path, MaskShow::Last(2), None);
    let twice = TableChanges {
        upsert: vec![row(2, text("first"), "open", Value::Null), row(2, Value::Null, "secret", text("last"))],
        key_columns: vec!["id".into()],
        ..TableChanges::default()
    };
    let given = owned(Update {
        tables: vec![(String::new(), twice)],
        ..Update::default()
    });
    update(&path, &given).unwrap();
    assert_eq!(card(&path, 2), "last ••••st -");

    // The columns the writer makes are not set, and do not identify a row; the file stays.
    cards(&path, MaskShow::Last(2), None);
    let bytes = std::fs::read(&path).unwrap();
    let refused = |changes: TableChanges, said: &str| {
        let given = owned(Update {
            tables: vec![(String::new(), changes)],
            ..Update::default()
        });
        match update(&path, &given) {
            Err(Error::Validation(message) | Error::Unsupported(message)) => assert!(message.contains(said), "{message}"),
            other => panic!("{said}: {other:?}"),
        }
    };
    for name in ["card_shown", "card_unmasked"] {
        refused(set(name, text("other"), 1), "made from the masked column 'card': set 'card'");
    }
    for name in ["card", "card_unmasked"] {
        let by_card = TableChanges {
            key_columns: vec![name.into()],
            ..upsert(row(9, text("x2222"), "open", Value::Null))
        };
        refused(by_card, "does not identify a row");
    }
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    // A column of shown values that the owner fills is the owner's to set.
    cards(&path, MaskShow::Column("kind".into()), None);
    let changed = owned(Update {
        tables: vec![(String::new(), set("kind", text("secret"), 2))],
        ..Update::default()
    });
    update(&path, &changed).unwrap();
}

/// Masks in two tables stay each in its own, and the same bytes stored under two locks and under none stay three
/// contents: one lock opened does not open the other's file.
#[test]
fn locks_and_masks_stay_apart() {
    let folder = Folder::new();
    let path = folder.0.join("apart.jzm");
    let lock = |id: &str| FileLock {
        password: Some(format!("open the {id}")),
        iterations: 1000,
        ..FileLock::new(id)
    };
    let table = |name: &str, masked: &str| WriteTable {
        name: name.into(),
        columns: vec![column("id", Type::Int), column(masked, Type::String), column("kind", Type::String)],
        masks: vec![Mask {
            rows: Json::parse(r#"{"kind": "secret"}"#),
            ..Mask::new(masked, name)
        }],
        ..WriteTable::default()
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        locks: vec![lock("cards"), lock("phones")],
        access: Some(Access {
            grants: vec![Grant {
                key: test_key("bob"),
                ..Grant::default()
            }],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let mut writer = Writer::with_tables(Vec::new(), vec![table("cards", "card"), table("phones", "phone")], &options).unwrap();
    for (name, lock) in [("plain.txt", None), ("cards.txt", Some("cards")), ("phones.txt", Some("phones"))] {
        let file = StoreFile {
            path: name.into(),
            lock: lock.map(str::to_owned),
            ..StoreFile::default()
        };
        writer.add_file(&file, b"the same bytes").unwrap();
    }
    for name in ["cards", "phones"] {
        if writer.table() != name {
            writer.start_table(name).unwrap();
        }
        writer
            .write_row(vec![Value::Int(1), Value::String(format!("{name} 1")), Value::String("open".into())])
            .unwrap();
    }
    std::fs::write(&path, writer.finish().unwrap()).unwrap();

    let changes = TableChanges {
        set: vec![("kind".into(), Value::String("secret".into()))],
        set_where: Json::parse("{}"),
        ..TableChanges::default()
    };
    let given = owned(Update {
        tables: vec![("phones".into(), changes)],
        ..Update::default()
    });
    update(&path, &given).unwrap();

    let bob = open_as(&path, "bob", None).unwrap();
    let columns = |table: &str| bob.table(Some(table)).unwrap().columns().iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    let first = |table: &str| bob.table(Some(table)).unwrap().rows(&Query::default()).unwrap().rows.remove(0);
    let text = |text: &str| Value::String(text.into());
    bob.unlock("cards", Some("open the cards"), None).unwrap();
    assert_eq!(columns("cards"), ["id", "card", "kind", "card_unmasked"]);
    assert_eq!(first("cards"), [Value::Int(1), Value::Null, text("open"), text("cards 1")]);
    assert_eq!(columns("phones"), ["id", "kind", "phone_unmasked"]);
    assert_eq!(first("phones"), [Value::Int(1), text("secret"), Value::Null]);
    assert_eq!(bob.read_file("plain.txt").unwrap(), b"the same bytes");
    assert_eq!(bob.read_file("cards.txt").unwrap(), b"the same bytes");
    assert!(matches!(bob.read_file("phones.txt"), Err(Error::FileLocked(_))));
    bob.unlock("phones", Some("open the phones"), None).unwrap();
    assert_eq!(first("phones"), [Value::Int(1), text("phones 1"), text("secret"), Value::Null]);
    assert_eq!(bob.read_file("phones.txt").unwrap(), b"the same bytes");
}

// Tables added, removed and renamed (spec 11.1).

fn rename(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(from, to)| ((*from).to_owned(), (*to).to_owned())).collect()
}

fn link(name: &str, from: (&str, &str), to: (&str, &str)) -> Link {
    let side = |(table, column): (&str, &str)| LinkSide {
        table: table.into(),
        columns: vec![column.into()],
    };
    Link {
        name: name.into(),
        from: side(from),
        to: side(to),
    }
}

fn table_names(path: &Path, options: &OpenOptions) -> Vec<String> {
    let reader = Reader::open_path_with(path, options).unwrap();
    reader.verify().unwrap();
    reader.tables().into_iter().map(str::to_owned).collect()
}

/// `spec/fixtures/updates/rust-updated-tables-access.jzm`: `js-tables-access.jzm`, shared with access keys, with a table
/// renamed and one added, put in an order that its rows do not come in, with a link and a saved shape over both. Each
/// key sees of the new table the partitions it was granted already. The JavaScript library makes the same update in its
/// tests and compares every key's view; .NET reads it. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn a_table_added_to_a_shared_file_is_seen_by_the_grants_it_has() {
    let folder = Folder::new();
    let path = folder.copy("js-tables-access.jzm");
    let keys = ["key", "bob", "sally", "erin"];
    let before = keys.map(|key| view(&open_as(&path, key, None).unwrap()));
    let visits = WriteTable {
        name: "visits".into(),
        columns: vec![column("country", Type::String), column("day", Type::Int), column("note", Type::String)],
        indexes: vec![Index {
            column: "day".into(),
            kind: "sorted".into(),
        }],
        sort: vec![SortKey::new("note").nocase().natural()],
        partition_by: Some("country".into()),
        ..WriteTable::default()
    };
    let countries = ["ZA", "NA", "BW", "ZW", "Côte d’Ivoire"];
    let shape = Json::parse(r#"{"$rows": {"country": "country", "visits": {"$from": "visits", "$on": {"country": "country"}, "$rows": "note"}}}"#).unwrap();
    let changes = Update {
        add_tables: vec![visits],
        rename_tables: rename(&[("countries", "lands")]),
        links: Some(vec![link("land", ("visits", "country"), ("lands", "country"))]),
        add_shapes: vec![SaveShape {
            table: Some("lands".into()),
            ..SaveShape::new("Visits", shape)
        }],
        ..Update::default()
    };
    let mut asked = Vec::new();
    let done = update_with(&path, &owned(changes), &mut |table, add| {
        asked.push(table);
        (0..60i64).try_for_each(|n| {
            let country = countries[(n % 5) as usize];
            let note = if n % 2 == 0 { format!("Note {}", 60 - n) } else { format!("note {}", 60 - n) };
            add(vec![Value::String(country.into()), Value::Int(n), Value::String(note)])
        })
    })
    .unwrap();
    assert_eq!(asked, [0]);
    assert_eq!(done.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["people", "lands", "visits"]);
    assert_eq!(
        done[2].1,
        Updated {
            row_count: 60,
            inserted: 60,
            updated: 0,
            deleted: 0
        }
    );
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("updates/rust-updated-tables-access.jzm")).unwrap();
    }
    for (key, before) in keys.iter().zip(before) {
        let reader = open_as(&path, key, None).unwrap();
        let after = view(&reader);
        // The tables there were: what the key saw, under the new name.
        assert_eq!((&after[0].2, &after[1].2), (&before[0].2, &before[1].2), "{key}");
        assert_eq!(after[1].0, "lands");
        // The table added: the countries the key sees in the others, in order.
        let lands: Vec<&str> = after[1].2.iter().map(|row| text(&row[0])).collect();
        let visits = &after[2].2;
        assert_eq!(visits.len(), 12 * lands.len(), "{key}");
        assert!(visits.iter().all(|row| lands.contains(&text(&row[0]))), "{key}");
        let order: Vec<i64> = visits.iter().map(|row| 60 - int(&row[1])).collect();
        assert!(order.is_sorted(), "{key}: {order:?}");
        assert_eq!(reader.links(), [link("land", ("visits", "country"), ("lands", "country"))]);
    }
}

/// What reads a table follows its new name: a shape, the document's edits and pages, and links. And a table that one of
/// them reads is not removed: the error names what reads it, and the file stays as it was.
#[test]
fn what_reads_a_table_follows_its_name() {
    let folder = Folder::new();
    let path = folder.0.join("document.jzm");
    let table = |name: &str| WriteTable {
        name: name.into(),
        columns: vec![column("id", Type::Int), column("of", Type::Int)],
        ..WriteTable::default()
    };
    let lines = Json::parse(r#"{"$rows": {"id": "id", "lines": {"$from": "tx", "$on": {"of": "id"}, "$rows": "id"}}}"#).unwrap();
    let edit = |table: Option<&str>| EditSettings {
        table: table.map(str::to_owned),
        key: vec!["id".into()],
        columns: vec!["of".into()],
        ..EditSettings::default()
    };
    let page = |path: &str, table: &str| Page {
        path: path.into(),
        title: path.into(),
        table: Some(table.into()),
        ..Page::default()
    };
    let write = || {
        let options = WriteOptions {
            package: Some(Package {
                entry: Some("index.html".into()),
                pages: vec![page("index.html", "clients"), page("lines.html", "tx")],
                edit: Some(edit(None)),
                ..Package::default()
            }),
            shapes: vec![
                SaveShape::new("Ids", Json::parse(r#"{"$rows": "id"}"#).unwrap()),
                SaveShape {
                    table: Some("clients".into()),
                    ..SaveShape::new("Lines", lines.clone())
                },
            ],
            links: Some(vec![link("client", ("tx", "of"), ("clients", "id"))]),
            ..WriteOptions::default()
        };
        let mut writer = Writer::with_tables(
            std::fs::File::create(&path).unwrap(),
            vec![table("clients"), table("tx"), table("notes")],
            &options,
        )
        .unwrap();
        for path in ["index.html", "lines.html"] {
            writer
                .add_file(
                    &StoreFile {
                        path: path.into(),
                        ..StoreFile::default()
                    },
                    b"<p>x",
                )
                .unwrap();
        }
        writer.write_row(vec![Value::Int(1), Value::Null]).unwrap();
        writer.start_table("tx").unwrap();
        writer.write_row(vec![Value::Int(7), Value::Int(1)]).unwrap();
        writer.start_table("notes").unwrap();
        writer.finish().unwrap();
    };
    write();
    let names = rename(&[("clients", "people"), ("tx", "lines")]);
    update(
        &path,
        &Update {
            rename_tables: names.clone(),
            ..Update::default()
        },
    )
    .unwrap();
    assert_eq!(table_names(&path, &OpenOptions::default()), ["people", "lines", "notes"]);
    let reader = Reader::open_path(&path).unwrap();
    let settings = reader.package().unwrap().unwrap().to_string();
    assert!(
        settings.contains(r#""table":"people""#) && settings.contains(r#""table":"lines""#) && !settings.contains("clients"),
        "{settings}"
    );
    let shapes = reader.shapes().unwrap();
    // They read the first table, which a file does not name again.
    assert!(shapes.iter().all(|shape| shape.table.is_none()), "{shapes:?}");
    assert!(shapes.iter().any(|shape| shape.shape.to_string().contains(r#""$from":"lines""#)), "{shapes:?}");
    assert_eq!(reader.links(), [link("client", ("lines", "of"), ("people", "id"))]);
    assert!(reader.check_links(5).unwrap().iter().all(|link| link.missing == 0 && link.rows == 1));
    drop(reader);

    // Settings given name tables by either name, and two tables may change names.
    write();
    let package = Package {
        entry: Some("index.html".into()),
        edit: Some(edit(Some("people"))),
        ..Package::default()
    };
    update(
        &path,
        &Update {
            rename_tables: names,
            package: Some(package),
            ..Update::default()
        },
    )
    .unwrap();
    assert!(Reader::open_path(&path)
        .unwrap()
        .package()
        .unwrap()
        .unwrap()
        .to_string()
        .contains(r#""table":"people""#));
    write();
    update(
        &path,
        &Update {
            rename_tables: rename(&[("clients", "tx"), ("tx", "clients")]),
            ..Update::default()
        },
    )
    .unwrap();
    assert_eq!(Reader::open_path(&path).unwrap().links(), [link("client", ("clients", "of"), ("tx", "id"))]);

    write();
    let bytes = std::fs::read(&path).unwrap();
    let remove = |name: &str| Update {
        remove_tables: vec![name.into()],
        ..Update::default()
    };
    let bare = || {
        Some(Package {
            entry: Some("index.html".into()),
            ..Package::default()
        })
    };
    let shapes = || vec!["Ids".to_owned(), "Lines".to_owned()];
    for (changes, why) in [
        (remove("clients"), "The document's edits change table 'clients', which is being removed"),
        (remove("tx"), "table 'tx' is being removed: change the page first"),
        (
            Update {
                package: bare(),
                ..remove("clients")
            },
            "Saved shape 'Ids' reads table 'clients', which is being removed",
        ),
        (
            Update {
                package: bare(),
                ..remove("tx")
            },
            "Saved shape 'Lines' reads table 'tx', which is being removed",
        ),
        (
            Update {
                package: bare(),
                remove_shapes: shapes(),
                ..remove("tx")
            },
            "Link 'client' uses table 'tx', which is being removed",
        ),
        (
            Update {
                package: Some(Package {
                    pages: vec![page("index.html", "tx")],
                    ..Package::default()
                }),
                ..remove("tx")
            },
            "table 'tx' is not a table of the file",
        ),
        (remove("nope"), "remove_tables: the file has no table 'nope'"),
        (
            Update {
                rename_tables: rename(&[("nope", "x")]),
                ..Update::default()
            },
            "rename_tables: the file has no table 'nope'",
        ),
        (
            Update {
                rename_tables: rename(&[("notes", "")]),
                ..Update::default()
            },
            "'notes' needs a non-empty new name",
        ),
        (
            Update {
                rename_tables: rename(&[("notes", "a"), ("notes", "b")]),
                ..Update::default()
            },
            "'notes' is given two names",
        ),
        (
            Update {
                rename_tables: rename(&[("notes", "tx")]),
                ..Update::default()
            },
            "Table 'tx' would be in the file twice",
        ),
        (
            Update {
                rename_tables: rename(&[("notes", "x")]),
                ..remove("notes")
            },
            "table 'notes' is being removed",
        ),
        (
            Update {
                add_tables: vec![table("notes")],
                ..Update::default()
            },
            "Table 'notes' would be in the file twice",
        ),
        (
            Update {
                add_tables: vec![table("")],
                ..Update::default()
            },
            "each table needs a name",
        ),
        (
            Update {
                add_tables: vec![WriteTable {
                    partition_by: Some("id".into()),
                    ..table("p")
                }],
                ..Update::default()
            },
            "partition",
        ),
        (
            Update {
                links: Some(vec![link("x", ("notes", "nope"), ("tx", "id"))]),
                ..Update::default()
            },
            "has no column 'nope'",
        ),
        (
            Update {
                remove_tables: vec!["clients".into(), "tx".into(), "notes".into()],
                ..Update::default()
            },
            "A file needs at least one table",
        ),
        (
            Update {
                remove_tables: vec!["notes".into()],
                ..first("notes", TableChanges::default())
            },
            "Table 'notes' is being removed: its rows can't change too",
        ),
    ] {
        match update(&path, &changes) {
            Err(Error::Validation(message)) => assert!(message.contains(why), "{why}: {message}"),
            other => panic!("{why}: {other:?}"),
        }
        assert!(std::fs::read(&path).unwrap() == bytes, "{why}");
    }
    assert_eq!(folder.names(), ["document.jzm"]);
    update(
        &path,
        &Update {
            package: bare(),
            remove_shapes: shapes(),
            links: Some(Vec::new()),
            ..remove("clients")
        },
    )
    .unwrap();
    assert_eq!(table_names(&path, &OpenOptions::default()), ["tx", "notes"]);
    let reader = Reader::open_path(&path).unwrap();
    assert!(reader.links().is_empty() && reader.metadata().get("jazmin.links").is_none());
    assert_eq!(rows(&path, "tx", &OpenOptions::default()), [[Value::Int(7), Value::Int(1)]]);
}

/// A file's single unnamed table is named before another joins it; and a file may change all its tables.
#[test]
fn a_table_with_no_name_gets_one() {
    let folder = Folder::new();
    let path = folder.copy("js-plain.jzm");
    let added = || WriteTable {
        name: "added".into(),
        columns: vec![column("n", Type::Int)],
        sorted_by: vec!["n".into()],
        ..WriteTable::default()
    };
    let before = rows(&path, "", &OpenOptions::default());
    match update(
        &path,
        &Update {
            add_tables: vec![added()],
            ..Update::default()
        },
    ) {
        Err(Error::Validation(message)) => assert!(message.contains("name it first"), "{message}"),
        other => panic!("{other:?}"),
    }
    let changes = Update {
        add_tables: vec![added()],
        rename_tables: rename(&[("", "people")]),
        ..first(
            "",
            TableChanges {
                delete: Json::parse(r#"{"id": 0}"#),
                ..TableChanges::default()
            },
        )
    };
    let numbers = [3i64, 1, 2];
    let done = update_with(&path, &changes, &mut |_, add| numbers.iter().try_for_each(|n| add(vec![Value::Int(*n)]))).unwrap();
    assert_eq!((done[0].0.as_str(), done[0].1.deleted, done[1].1.row_count), ("people", 1, 3));
    assert_eq!(rows(&path, "people", &OpenOptions::default()), before[1..]);
    let sorted: Vec<i64> = rows(&path, "added", &OpenOptions::default()).iter().map(|row| int(&row[0])).collect();
    assert_eq!(sorted, [1, 2, 3]);

    // Rows that do not fit, and an error from the caller, leave the file as it was.
    let bytes = std::fs::read(&path).unwrap();
    let more = |name: &str| Update {
        add_tables: vec![WriteTable { name: name.into(), ..added() }],
        ..Update::default()
    };
    for (row, why) in [
        (vec![], "a row has 0 values and the table 1 columns"),
        (vec![Value::String("x".into())], "add_tables: 'more'"),
    ] {
        match update_with(&path, &more("more"), &mut |_, add| add(row.clone())) {
            Err(Error::Validation(message)) => assert!(message.contains(why), "{message}"),
            other => panic!("{why}: {other:?}"),
        }
    }
    assert!(update_with(&path, &more("more"), &mut |_, _| Err(Error::Validation("stop".into()))).is_err());
    assert!(std::fs::read(&path).unwrap() == bytes);
    assert_eq!(folder.names(), ["js-plain.jzm"]);

    // Every table removed, and one in their place: it is the first.
    let all = Update {
        remove_tables: vec!["people".into(), "added".into()],
        ..more("only")
    };
    update_with(&path, &all, &mut |_, add| add(vec![Value::Int(5)])).unwrap();
    assert_eq!(table_names(&path, &OpenOptions::default()), ["only"]);
    assert_eq!(rows(&path, "only", &OpenOptions::default()), [[Value::Int(5)]]);
}

/// A table with a masked column (spec 7.6.8) stays masked when the table before it goes and it is renamed, and a masked
/// column of a table that goes is gone with it. A grant of a column group the file no longer has is refused, as the
/// JavaScript library does.
#[test]
fn masks_stay_with_their_table() {
    let folder = Folder::new();
    let path = folder.0.join("masks.jzm");
    let access_key = test_key("bob");
    let table = |name: &str| WriteTable {
        name: name.into(),
        columns: vec![column("id", Type::Int), column("name", Type::String)],
        ..WriteTable::default()
    };
    let write = || {
        let options = WriteOptions {
            key: Some(test_key("key")),
            locks: vec![FileLock {
                password: Some("open the pay".into()),
                iterations: 1000,
                ..FileLock::new("pay")
            }],
            access: Some(Access {
                grants: vec![Grant {
                    columns: named(&["*"]),
                    key: access_key.clone(),
                    ..Grant::default()
                }],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let masked = WriteTable {
            masks: vec![Mask {
                show: MaskShow::Last(2),
                ..Mask::new("name", "pay")
            }],
            ..table("staff")
        };
        let mut writer = Writer::with_tables(std::fs::File::create(&path).unwrap(), vec![table("first"), masked], &options).unwrap();
        writer.write_row(vec![Value::Int(1), Value::String("open".into())]).unwrap();
        writer.start_table("staff").unwrap();
        writer.write_row(vec![Value::Int(2), Value::String("hidden name".into())]).unwrap();
        writer.finish().unwrap();
    };
    write();
    let before = view(&open_as(&path, "bob", None).unwrap()).remove(1);
    assert!(!format!("{before:?}").contains("hidden name"));
    let gone = |name: &str| {
        owned(Update {
            remove_tables: vec![name.into()],
            ..Update::default()
        })
    };
    update(
        &path,
        &Update {
            rename_tables: rename(&[("staff", "team")]),
            ..gone("first")
        },
    )
    .unwrap();
    let after = view(&open_as(&path, "bob", None).unwrap());
    assert_eq!(after, [("team".to_owned(), before.1, before.2)]);
    // Once more: the mask is found at its new place.
    update(&path, &owned(Update::default())).unwrap();
    assert_eq!(view(&open_as(&path, "bob", None).unwrap()), after);

    write();
    update(&path, &gone("staff")).unwrap();
    assert_eq!(
        view(&open_as(&path, "bob", None).unwrap())[0].2,
        [[Value::Int(1), Value::String("open".into())]]
    );
    let masked = WriteTable {
        masks: vec![Mask {
            show: MaskShow::Last(2),
            ..Mask::new("name", "pay")
        }],
        ..table("new")
    };
    // A table added with a mask: its column goes to the keys whose grants name its group. Bob's names only the others.
    let add = |grants: Vec<Grant>| {
        owned(Update {
            add_tables: vec![masked.clone()],
            grants,
            ..Update::default()
        })
    };
    let mut row = |_: usize, add: &mut AddRow| add(vec![Value::Int(3), Value::String("hidden name".into())]);
    update_with(&path, &add(Vec::new()), &mut row).unwrap();
    assert_eq!(view(&open_as(&path, "bob", None).unwrap())[1].1, ["id"]);
    write();
    update(&path, &gone("staff")).unwrap();
    let given = Grant {
        key: access_key.clone(),
        columns: named(&["*", "mask.name"]),
        ..Grant::default()
    };
    update_with(&path, &add(vec![given]), &mut row).unwrap();
    let bob = open_as(&path, "bob", None).unwrap();
    assert_eq!(view(&bob)[1].2, [[Value::Int(3), Value::String("••••me".into())]]);
    bob.unlock("pay", Some("open the pay"), None).unwrap();
    assert_eq!(view(&bob)[1].2[0][1], Value::String("hidden name".into()));
}

/// A key keeps no group of a table that is gone: the update is refused until the key is granted again, or revoked.
#[test]
fn a_grant_of_a_removed_tables_group_is_refused() {
    let folder = Folder::new();
    let path = folder.0.join("groups.jzm");
    let bob = test_key("bob");
    let table = |name: &str| WriteTable {
        name: name.into(),
        columns: vec![column("id", Type::Int), column("pay", Type::Int)],
        ..WriteTable::default()
    };
    let grouped = WriteTable {
        column_groups: vec![ColumnGroup {
            name: "money".into(),
            columns: vec!["pay".into()],
        }],
        ..table("pays")
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        access: Some(Access {
            grants: vec![Grant {
                columns: named(&["*", "money"]),
                key: bob.clone(),
                ..Grant::default()
            }],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let mut writer = Writer::with_tables(std::fs::File::create(&path).unwrap(), vec![table("people"), grouped], &options).unwrap();
    writer.start_table("pays").unwrap();
    writer.finish().unwrap();
    let remove = |grants: Vec<Grant>| {
        owned(Update {
            remove_tables: vec!["pays".into()],
            grants,
            ..Update::default()
        })
    };
    match update(&path, &remove(Vec::new())) {
        Err(Error::Validation(message)) => assert!(message.contains("unknown column group 'money'"), "{message}"),
        other => panic!("{other:?}"),
    }
    update(
        &path,
        &remove(vec![Grant {
            columns: named(&["*"]),
            key: bob.clone(),
            ..Grant::default()
        }]),
    )
    .unwrap();
    assert_eq!(view(&open_as(&path, "bob", None).unwrap()).len(), 1);
}

/// A limit granted as the table it is for gets a new name is checked against that table, and a limit a key has stays.
/// Links given in the metadata itself are written as they are given.
#[test]
fn a_limit_is_checked_against_the_renamed_table() {
    let folder = Folder::new();
    let path = folder.0.join("limits.jzm");
    let table = |name: &str, groups: Vec<ColumnGroup>| WriteTable {
        name: name.into(),
        columns: vec![column("id", Type::Int), column("pay", Type::Int)],
        column_groups: groups,
        ..WriteTable::default()
    };
    let money = ColumnGroup {
        name: "money".into(),
        columns: vec!["pay".into()],
    };
    // It sees the group of the column it may set, and not the columns of no group.
    let granted = |key: &str| Grant {
        key: test_key(key),
        columns: named(&["money"]),
        edit: Some(jazmin::EditLimit {
            columns: Some(vec!["pay".into()]),
            add: Some(false),
            ..jazmin::EditLimit::default()
        }),
        ..Grant::default()
    };
    let edit = EditSettings {
        table: Some("pays".into()),
        key: vec!["id".into()],
        columns: vec!["pay".into()],
        add: Some(true),
        ..EditSettings::default()
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        access: Some(Access {
            grants: vec![granted("bob")],
            ..Access::default()
        }),
        package: Some(Package {
            edit: Some(edit),
            ..Package::default()
        }),
        links: Some(vec![link("pay", ("pays", "id"), ("people", "id"))]),
        ..WriteOptions::default()
    };
    let mut writer = Writer::with_tables(
        std::fs::File::create(&path).unwrap(),
        vec![table("people", Vec::new()), table("pays", vec![money])],
        &options,
    )
    .unwrap();
    writer.start_table("pays").unwrap();
    writer.finish().unwrap();
    let given = link("given", ("salaries", "id"), ("people", "id"));
    let metadata = Json::Object(vec![("jazmin.links".into(), Link::list_json(std::slice::from_ref(&given)))]);
    update(
        &path,
        &owned(Update {
            rename_tables: rename(&[("pays", "salaries")]),
            grants: vec![granted("sally")],
            metadata: Some(metadata),
            ..Update::default()
        }),
    )
    .unwrap();
    let owner = open_as(&path, "key", None).unwrap();
    assert!(owner.writer_features().iter().any(|feature| feature == "edit-limits"));
    assert!(owner.package().unwrap().unwrap().to_string().contains(r#""table":"salaries""#));
    assert_eq!(owner.links(), [given]);
}

/// An update and an append write sorted indexes as the file has them, compact (spec 8.1) or not, and an update changes
/// them when told to.
#[test]
fn compact_indexes_stay_as_the_file_has_them() {
    let folder = Folder::new();
    for name in ["js-paged-compact.jzm", "dotnet-paged-compact.jzm", "js-plain.jzm"] {
        let path = folder.copy(name);
        let mut compact = name.contains("compact");
        let check = |compact: bool, rows: u64| {
            let reader = Reader::open_path(&path).unwrap();
            reader.verify().unwrap();
            assert_eq!(reader.reader_features().iter().any(|feature| feature == "index-deltas"), compact, "{name}");
            let table = reader.table(None).unwrap();
            assert_eq!(table.row_count(), rows);
            for (filter, found) in [(r#"{"id": 900}"#, u64::from(rows > 500)), (r#"{"id": {"lt": 100}}"#, 100)] {
                assert_eq!(table.count(Json::parse(filter).as_ref()).unwrap(), found, "{name} {filter}");
            }
        };
        update(&path, &Update::default()).unwrap();
        check(compact, 500);
        let size = std::fs::metadata(&path).unwrap().len();
        compact = !compact;
        update(
            &path,
            &Update {
                compact_indexes: Some(compact),
                ..Update::default()
            },
        )
        .unwrap();
        check(compact, 500);
        assert_eq!(std::fs::metadata(&path).unwrap().len() < size, compact, "{name}");
        let table = Reader::open_path(&path).unwrap().table(None).unwrap();
        let mut row = table.get(1).unwrap();
        row[0] = Value::Int(900);
        append(
            &path,
            &Append {
                insert: vec![row],
                ..Append::default()
            },
        )
        .unwrap();
        check(compact, 501);
    }
    // The index of appended rows is compact too, and so takes less.
    let grown = [true, false].map(|compact| {
        let path = folder.copy("js-paged-compact.jzm");
        let only = Update {
            compact_indexes: Some(compact),
            ..Update::default()
        };
        update(&path, &only).unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        let row = Reader::open_path(&path).unwrap().table(None).unwrap().get(1).unwrap();
        let rows = (0..3000).map(|n| {
            let mut row = row.clone();
            row[0] = Value::Int(1_000_000 + n);
            row
        });
        append(
            &path,
            &Append {
                insert: rows.collect(),
                ..Append::default()
            },
        )
        .unwrap();
        std::fs::metadata(&path).unwrap().len() - size
    });
    assert!(grown[0] < grown[1], "{grown:?}");
}

/// An update reports the rows it sorts and writes and the indexes it builds, as the JavaScript library's does, and stops
/// where it is told to: the file is then as it was, with nothing left beside it.
#[test]
fn an_update_reports_how_far_it_is_and_stops_when_told() {
    use jazmin::{Progress, Stage};
    use std::sync::{Arc, Mutex};
    let folder = Folder::new();
    let path = folder.copy("js-plain.jzm");
    let run = |update: &Update, stop: Option<Progress>| {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let heard = seen.clone();
        let updating = Updating::open(&path, None, None).unwrap().on_progress(move |progress| {
            heard.lock().unwrap().push(progress);
            match stop == Some(progress) {
                true => Err(Error::Validation("stopped here".into())),
                false => Ok(()),
            }
        });
        let done = updating.apply_with(update, &mut |_, add| (0..70).try_for_each(|n| add(vec![Value::Int(70 - n)])));
        let seen = seen.lock().unwrap().clone();
        (done, seen)
    };
    let at = |stage, done, total| Progress { stage, done, total };
    let table = Reader::open_path(&path).unwrap().table(None).unwrap();
    // The column the rows are put in the order of needs no sorted index: the order is one.
    let indexes = table.indexes().len() as u64 - 1;
    let id = table.columns()[0].clone();
    drop(table);
    let sorting = Update {
        tables: vec![(
            String::new(),
            TableChanges {
                sorted_by: Some(vec![SortKey::new("name")]),
                ..TableChanges::default()
            },
        )],
        chunk_rows: Some(200),
        ..Update::default()
    };
    let mut expected = vec![at(Stage::Sort, 500, Some(500))];
    expected.extend([200, 400, 500].map(|done| at(Stage::Write, done, Some(500))));
    expected.extend((1..=indexes).map(|done| at(Stage::Indexes, done, Some(indexes))));
    let before = std::fs::read(&path).unwrap();
    let beside = || std::fs::read_dir(path.parent().unwrap()).unwrap().count();
    let files = beside();
    for stop in &expected {
        let (done, seen) = run(&sorting, Some(*stop));
        assert!(matches!(done, Err(Error::Validation(why)) if why == "stopped here"), "{stop:?}");
        assert_eq!(seen.last(), Some(stop));
        assert!(std::fs::read(&path).unwrap() == before, "{stop:?}");
        assert_eq!(beside(), files, "{stop:?}");
    }
    let (done, seen) = run(&sorting, None);
    done.unwrap();
    assert_eq!(seen, expected);
    // A table is added: how many rows it has is not known. Its rows count on from those of the tables before.
    let adding = Update {
        add_tables: vec![WriteTable {
            name: "more".into(),
            columns: vec![id],
            sorted_by: vec!["id".into()],
            ..WriteTable::default()
        }],
        rename_tables: vec![(String::new(), "people".into())],
        ..Update::default()
    };
    let (done, seen) = run(&adding, None);
    done.unwrap();
    let of = |stage| seen.iter().filter(|progress| progress.stage == stage).copied().collect::<Vec<_>>();
    assert_eq!(of(Stage::Sort), [at(Stage::Sort, 70, None)]);
    assert_eq!(of(Stage::Write), [at(Stage::Write, 500, None), at(Stage::Write, 570, None)]);
}

/// A long sort is reported every 25,000 rows; a table that is removed is not in the total.
#[test]
fn a_long_sort_is_reported_and_a_removed_table_is_not_counted() {
    use jazmin::Stage;
    use std::sync::{Arc, Mutex};
    let folder = Folder::new();
    let path = folder.copy("js-tables.jzm");
    let run = |update: &Update, rows: i64| {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let heard = seen.clone();
        let updating = Updating::open(&path, None, None).unwrap().on_progress(move |progress| {
            heard.lock().unwrap().push(progress);
            Ok(())
        });
        updating
            .apply_with(update, &mut |_, add| (0..rows).try_for_each(|n| add(vec![Value::Int(rows - n)])))
            .unwrap();
        let seen = seen.lock().unwrap().clone();
        seen
    };
    let tables = || Reader::open_path(&path).unwrap().tables().into_iter().map(str::to_owned).collect::<Vec<_>>();
    let names = tables();
    let kept = Reader::open_path(&path).unwrap().table(Some(&names[0])).unwrap().row_count();
    let removing = Update {
        remove_tables: names[1..].to_vec(),
        links: Some(Vec::new()),
        ..Update::default()
    };
    let seen = run(&removing, 0);
    let written = seen.iter().rfind(|progress| progress.stage == Stage::Write).unwrap();
    assert_eq!((written.done, written.total), (kept, Some(kept)));
    let adding = Update {
        add_tables: vec![WriteTable {
            name: "long".into(),
            columns: vec![Reader::open_path(fixture("js-plain.jzm")).unwrap().table(None).unwrap().columns()[0].clone()],
            sorted_by: vec!["id".into()],
            ..WriteTable::default()
        }],
        ..Update::default()
    };
    let sorted = run(&adding, 60_000).into_iter().filter(|progress| progress.stage == Stage::Sort);
    assert_eq!(sorted.map(|progress| progress.done).collect::<Vec<_>>(), [25_000, 50_000, 60_000]);
    assert_eq!(tables(), [names[0].as_str(), "long"]);
}

/// `spec/fixtures/updates/rust-updated-lock-changes-access.jzm`: `js-locks-access.jzm` with its locks changed by the
/// owner: one given another password, one a password beside its token, one removed and one added. The JavaScript library
/// makes the same update in its tests and compares what each key sees; .NET reads it. `JAZMIN_WRITE_FIXTURES=1`
/// writes it again.
#[test]
fn locks_are_added_changed_and_removed() {
    let folder = Folder::new();
    let path = folder.copy("js-locks-access.jzm");
    let token = token_of("js-locks-access.jzm", "lock-payroll");
    let lock = |id: &str, password: &str| FileLock {
        password: Some(password.into()),
        iterations: 1000,
        ..FileLock::new(id)
    };
    let changes = owned(Update {
        locks: vec![
            lock("contracts", "changed-contracts"),
            FileLock {
                online: true,
                ..lock("payroll", "pay-password")
            },
            lock("extra", "open-extra"),
        ],
        remove_locks: vec!["board".into()],
        add_files: vec![AddFile {
            file: StoreFile {
                path: "extra.txt".into(),
                lock: Some("extra".into()),
                ..StoreFile::default()
            },
            content: FileContent::Bytes(b"Behind a new lock".to_vec()),
        }],
        ..Update::default()
    });
    update(&path, &changes).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("updates/rust-updated-lock-changes-access.jzm")).unwrap();
    }
    for path in [path.clone(), fixture("updates/rust-updated-lock-changes-access.jzm")] {
        let owner = open_as(&path, "key", None).unwrap();
        owner.verify().unwrap();
        let sally = open_as(&path, "sally", None).unwrap();
        let read = |name: &str| sally.read_file(name).map(|bytes| bytes.len());
        for (name, size) in [("contracts/terms.txt", 22), ("pay/slips.bin", 600_000), ("extra.txt", 17)] {
            assert!(matches!(read(name), Err(Error::FileLocked { .. })), "{name}");
            assert_eq!(owner.read_file(name).unwrap().len(), size, "{name}");
        }
        assert_eq!(read("board/minutes.txt").unwrap(), 20); // its lock is gone
        let locks: Vec<(String, LockKind, Option<String>)> = sally.locks().unwrap().into_iter().map(|lock| (lock.id, lock.kind, lock.key_service)).collect();
        let service = Some("https://pay.example/unlock".to_owned());
        let expected = [
            ("contracts", LockKind::Password, None),
            ("extra", LockKind::Password, None),
            ("payroll", LockKind::Both, service),
        ];
        assert_eq!(locks, expected.map(|(id, kind, service)| (id.to_owned(), kind, service)));
        // The old password opens nothing, and neither does the token without the password it now needs too.
        assert!(matches!(sally.unlock("contracts", Some("open-contracts"), None), Err(Error::Key(_))));
        assert!(sally.unlock("payroll", None, token.as_deref()).is_err());
        sally.unlock("contracts", Some("changed-contracts"), None).unwrap();
        sally.unlock("payroll", Some("pay-password"), token.as_deref()).unwrap();
        sally.unlock("extra", Some("open-extra"), None).unwrap();
        assert_eq!(
            (read("contracts/terms.txt").unwrap(), read("pay/slips.bin").unwrap(), read("extra.txt").unwrap()),
            (22, 600_000, 17)
        );
    }

    // The service of a lock given again stays, or goes when it is given empty; a token given anew takes the old one's place.
    let change = |lock: FileLock| {
        update(
            &path,
            &owned(Update {
                locks: vec![lock],
                ..Update::default()
            }),
        )
    };
    let service = || {
        let locks = open_as(&path, "sally", None).unwrap().locks().unwrap();
        locks.into_iter().find(|lock| lock.id == "payroll").unwrap().key_service
    };
    let online = || FileLock {
        online: true,
        ..FileLock::new("payroll")
    };
    change(online()).unwrap();
    assert_eq!(service().as_deref(), Some("https://pay.example/unlock"));
    // A lock that takes a password only forgets its service, also for when it takes a token again.
    let other = jazmin::generate_file_unlock_token().unwrap();
    let with_other = |key_service: Option<&str>| FileLock {
        unlock_token: Some(other.clone()),
        key_service: key_service.map(str::to_owned),
        ..FileLock::new("payroll")
    };
    change(lock("payroll", "pay-password")).unwrap();
    change(with_other(None)).unwrap();
    assert_eq!(service().as_deref(), Some("https://keys.example/jazmin")); // the file's
    change(with_other(Some("https://pay.example/again"))).unwrap();
    assert_eq!(service().as_deref(), Some("https://pay.example/again"));
    change(FileLock {
        key_service: Some(String::new()),
        ..online()
    })
    .unwrap();
    assert_eq!(service().as_deref(), Some("https://keys.example/jazmin")); // the file's
    let sally = open_as(&path, "sally", None).unwrap();
    assert!(sally.unlock("payroll", None, token.as_deref()).is_err());
    sally.unlock("payroll", None, Some(&other)).unwrap();
    // Every lock removed: the file no longer names the feature.
    let ids = ["contracts", "extra", "payroll"].map(str::to_owned).to_vec();
    update(
        &path,
        &owned(Update {
            remove_locks: ids,
            ..Update::default()
        }),
    )
    .unwrap();
    let owner = open_as(&path, "key", None).unwrap();
    assert!(owner.locks().unwrap().is_empty() && !owner.writer_features().iter().any(|feature| feature == "file-locks"));
}

/// A masked column's lock is changed as a file's is, and cannot be removed: the column would be open to every key that
/// was given it masked.
#[test]
fn a_lock_of_a_masked_column_is_changed_and_not_removed() {
    let folder = Folder::new();
    let path = folder.copy("js-masks-access.jzm");
    let sees = |reader: &Reader| reader.table(None).unwrap().columns().iter().any(|column| column.name == "score");
    let scores = FileLock {
        password: Some("changed".into()),
        iterations: 1000,
        ..FileLock::new("scores")
    };
    update(
        &path,
        &owned(Update {
            locks: vec![scores.clone()],
            ..Update::default()
        }),
    )
    .unwrap();
    let bob = open_as(&path, "bob", None).unwrap();
    assert!(!sees(&bob));
    assert!(matches!(bob.unlock("scores", Some("see-scores"), None), Err(Error::Key(_))));
    bob.unlock("scores", Some("changed"), None).unwrap();
    assert!(sees(&bob));
    drop(bob);

    let before = std::fs::read(&path).unwrap();
    let remove = |id: &str| Update {
        remove_locks: vec![id.into()],
        ..Update::default()
    };
    let change = |lock: FileLock| Update {
        locks: vec![lock],
        ..Update::default()
    };
    for (given, why) in [
        (remove("scores"), "column 'score' is masked under lock 'scores'"),
        (remove("gone"), "no lock 'gone' to remove"),
        (
            Update {
                locks: vec![scores.clone()],
                ..remove("scores")
            },
            "lock 'scores' is also in locks",
        ),
        (
            change(FileLock {
                online: true,
                ..scores.clone()
            }),
            "it has no unlock token to go on with",
        ),
        (change(FileLock::new("scores")), "give a password, an unlock token, or both"),
        (
            change(FileLock {
                key_service: Some("https://keys.example/a".into()),
                ..scores.clone()
            }),
            "keyService is for locks",
        ),
    ] {
        let refused = update(&path, &owned(given)).unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
        assert!(std::fs::read(&path).unwrap() == before, "{why}");
    }
    let plain = folder.copy("js-plain.jzm");
    for given in [remove("scores"), change(scores)] {
        assert!(matches!(update(&plain, &given), Err(Error::Validation(_))));
    }
}

/// The columns and the rows a key reads of a table, as text: "-" for null.
fn read_as(path: &Path, name: &str, table: Option<&str>) -> String {
    let reader = open_as(path, name, None).unwrap();
    let table = reader.table(table).unwrap();
    let word = |value: &Value| match value {
        Value::Null => "-".to_owned(),
        Value::Int(n) => n.to_string(),
        other => text(other).to_owned(),
    };
    let columns: Vec<&str> = table.columns().iter().map(|column| column.name.as_str()).collect();
    let mut lines = vec![columns.join(" ")];
    let rows = table.rows(&Query::default()).unwrap().rows;
    lines.extend(rows.iter().map(|row| row.iter().map(word).collect::<Vec<_>>().join(" ")));
    let masked: Vec<String> = table.masked().unwrap().into_iter().map(|mask| mask.column).collect();
    format!("{} [{}]", lines.join("|"), masked.join(" "))
}

fn changes(given: TableChanges) -> Update {
    owned(Update {
        tables: vec![(String::new(), given)],
        ..Update::default()
    })
}

/// A mask given, changed or taken away (spec 7.6.8), with the rows changed in the same update: filters, keys and values
/// set name the column, wherever the old mask kept its values.
#[test]
fn a_tables_masks_change() {
    let folder = Folder::new();
    let path = folder.0.join("cards.jzm");
    let text = |text: &str| Value::String(text.into());
    let last = |column: &str, last: u32, rows: Option<&str>| Mask {
        show: MaskShow::Last(last),
        rows: rows.and_then(Json::parse),
        ..Mask::new(column, "cards")
    };
    let masked = |masks: Vec<Mask>| TableChanges {
        masks,
        ..TableChanges::default()
    };
    let unmasked = || TableChanges {
        unmask: vec!["card".into()],
        ..TableChanges::default()
    };
    let where_card = |card: &str| Json::parse(&format!(r#"{{"card": "{card}"}}"#));
    // As the file has them: id, card, kind, card_shown, card_unmasked.
    let row = |id: i64, card: Value, open: Value| vec![Value::Int(id), card, text("open"), text("not used"), open];
    for sorted in [None, Some("id")] {
        for (what, given, owner, bob) in [
            (
                "unmasked",
                unmasked(),
                "id card kind|1 x1111 secret|2 x2222 open []",
                "id card kind|1 x1111 secret|2 x2222 open []",
            ),
            (
                "every row masked",
                masked(vec![last("card", 1, None)]),
                "id card kind card_shown|1 x1111 secret ••••1|2 x2222 open ••••2 [card]",
                "id kind card_shown|1 secret ••••1|2 open ••••2 [card]",
            ),
            (
                "other rows masked",
                masked(vec![last("card", 1, Some(r#"{"kind": "open"}"#))]),
                "id card kind card_shown card_unmasked|1 - secret - x1111|2 x2222 open ••••2 - [card]",
                "id kind card_shown card_unmasked|1 secret - x1111|2 open ••••2 - [card]",
            ),
            (
                "another column masked too",
                masked(vec![last("kind", 1, None)]),
                "id card kind card_shown card_unmasked kind_shown|1 x1111 secret ••••11 - ••••t|2 - open - x2222 ••••n [card kind]",
                "id card_shown card_unmasked kind_shown|1 ••••11 - ••••t|2 - x2222 ••••n [card kind]",
            ),
            (
                "deleted by a value that was not masked",
                TableChanges {
                    delete: where_card("x2222"),
                    ..unmasked()
                },
                "id card kind|1 x1111 secret []",
                "id card kind|1 x1111 secret []",
            ),
            (
                "set where a value was not masked",
                TableChanges {
                    set: vec![("kind".into(), text("set"))],
                    set_where: where_card("x2222"),
                    ..unmasked()
                },
                "id card kind|1 x1111 secret|2 x2222 set []",
                "id card kind|1 x1111 secret|2 x2222 set []",
            ),
            (
                "moved where a value was not masked",
                TableChanges {
                    set: vec![("id".into(), Value::Int(0))],
                    set_where: where_card("x2222"),
                    ..unmasked()
                },
                if sorted.is_some() {
                    "id card kind|0 x2222 open|1 x1111 secret []"
                } else {
                    "id card kind|1 x1111 secret|0 x2222 open []"
                },
                if sorted.is_some() {
                    "id card kind|0 x2222 open|1 x1111 secret []"
                } else {
                    "id card kind|1 x1111 secret|0 x2222 open []"
                },
            ),
            (
                "the column itself set",
                TableChanges {
                    set: vec![("card".into(), text("y3333"))],
                    set_where: Json::parse("{}"),
                    ..masked(vec![last("card", 1, None)])
                },
                "id card kind card_shown|1 y3333 secret ••••3|2 y3333 open ••••3 [card]",
                "id kind card_shown|1 secret ••••3|2 open ••••3 [card]",
            ),
            (
                "rows given, in either column",
                TableChanges {
                    insert: vec![row(3, Value::Null, text("z4444")), row(4, text("z5555"), text("lost"))],
                    ..unmasked()
                },
                "id card kind|1 x1111 secret|2 x2222 open|3 z4444 open|4 z5555 open []",
                "id card kind|1 x1111 secret|2 x2222 open|3 z4444 open|4 z5555 open []",
            ),
            (
                "rows found by the column",
                TableChanges {
                    upsert: vec![
                        row(2, text("x2222"), Value::Null),
                        row(2, Value::Null, text("x2222")),
                        row(3, text("z"), Value::Null),
                    ],
                    key_columns: vec!["card".into()],
                    ..masked(vec![last("card", 1, None)])
                },
                "id card kind card_shown|1 x1111 secret ••••1|2 x2222 open ••••2|3 z open •••• [card]",
                "id kind card_shown|1 secret ••••1|2 open ••••2|3 open •••• [card]",
            ),
            (
                "in a new order",
                TableChanges {
                    sorted_by: Some(vec![SortKey::new("kind")]),
                    ..unmasked()
                },
                "id card kind|2 x2222 open|1 x1111 secret []",
                "id card kind|2 x2222 open|1 x1111 secret []",
            ),
        ] {
            cards(&path, MaskShow::Last(2), sorted);
            update(&path, &changes(given)).unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(read_as(&path, "key", None), owner, "{what}, sorted by {sorted:?}");
            assert_eq!(read_as(&path, "bob", None), bob, "{what}, sorted by {sorted:?}");
            open_as(&path, "key", None).unwrap().verify().unwrap();
        }
    }
    // Shown values that the owner fills stay when the mask goes.
    cards(&path, MaskShow::Column("kind".into()), None);
    update(&path, &changes(unmasked())).unwrap();
    assert_eq!(read_as(&path, "bob", None), "id card kind|1 x1111 secret|2 x2222 open []");

    // A column that goes takes its index with it.
    cards(&path, MaskShow::Last(2), None);
    let indexed = TableChanges {
        indexes: vec![("card_unmasked".into(), vec!["sorted".into()]), ("id".into(), vec!["sorted".into()])],
        ..TableChanges::default()
    };
    update(&path, &changes(indexed)).unwrap();
    update(&path, &changes(unmasked())).unwrap();
    let indexes = open_as(&path, "key", None).unwrap().table(None).unwrap().indexes();
    assert_eq!(indexes.iter().map(|index| index.column.as_str()).collect::<Vec<_>>(), ["id"]);

    // The lock can go with its last mask, or be changed with it.
    cards(&path, MaskShow::Last(2), None);
    let gone = Update {
        remove_locks: vec!["cards".into()],
        ..changes(unmasked())
    };
    update(&path, &gone).unwrap();
    assert!(open_as(&path, "key", None).unwrap().locks().unwrap().is_empty());
    let new = FileLock {
        password: Some("another".into()),
        iterations: 1000,
        ..FileLock::new("new")
    };
    let under_new = Update {
        locks: vec![new],
        ..changes(masked(vec![Mask::new("card", "new")]))
    };
    update(&path, &under_new).unwrap();
    let bob = open_as(&path, "bob", None).unwrap();
    assert_eq!(bob.table(None).unwrap().columns().len(), 2);
    bob.unlock("new", Some("another"), None).unwrap();
    assert_eq!(bob.table(None).unwrap().columns().len(), 3);
    drop(bob);

    // What cannot be done is refused, and the file stays.
    cards(&path, MaskShow::Last(2), None);
    let before = std::fs::read(&path).unwrap();
    let index = |name: &str| vec![(name.to_owned(), vec!["sorted".to_owned()])];
    for (given, why) in [
        (changes(masked(vec![Mask::new("gone", "cards")])), "no column 'gone'"),
        (
            changes(masked(vec![Mask::new("card_shown", "cards"), Mask::new("card", "cards")])),
            "no column 'card_shown'",
        ),
        (changes(masked(vec![Mask::new("card", "other")])), "no lock 'other' (locks: cards)"),
        (changes(masked(vec![Mask::new("kind", "cards"), Mask::new("kind", "cards")])), "masked twice"),
        (
            changes(TableChanges {
                masks: vec![Mask::new("card", "cards")],
                ..unmasked()
            }),
            "'card' is both masked and unmasked",
        ),
        (
            changes(TableChanges {
                unmask: vec!["kind".into()],
                ..TableChanges::default()
            }),
            "column 'kind' is not masked",
        ),
        (
            changes(TableChanges {
                indexes: index("card_unmasked"),
                ..unmasked()
            }),
            "'card_unmasked' goes with its mask",
        ),
        (
            changes(TableChanges {
                set: vec![("card_shown".into(), text("x"))],
                set_where: Json::parse("{}"),
                ..unmasked()
            }),
            "unknown column 'card_shown'",
        ),
        (
            changes(TableChanges {
                insert: vec![vec![Value::Int(1)]],
                ..unmasked()
            }),
            "a row has 1 values and the table 5 columns",
        ),
        (
            Update {
                remove_locks: vec!["cards".into()],
                ..changes(masked(vec![Mask::new("card", "cards")]))
            },
            "no lock 'cards'",
        ),
        (
            Update {
                remove_locks: vec!["cards".into()],
                ..changes(masked(vec![Mask::new("kind", "cards")]))
            },
            "'card' is masked under lock 'cards'",
        ),
    ] {
        let refused = update(&path, &given).unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
        assert!(std::fs::read(&path).unwrap() == before, "{why}");
    }
    let plain = folder.copy("js-plain.jzm");
    for given in [
        masked(vec![Mask::new("name", "x")]),
        TableChanges {
            unmask: vec!["name".into()],
            ..TableChanges::default()
        },
    ] {
        let given = Update {
            tables: vec![(String::new(), given)],
            ..Update::default()
        };
        let refused = update(&plain, &given).unwrap_err().to_string();
        assert!(refused.contains("masks need a file shared with access keys"), "{refused}");
    }
}

/// Who reads a column whose mask changes: every key that had the column, and no other; and nothing else is lost or given.
#[test]
fn the_keys_of_a_column_stay_when_its_mask_changes() {
    let folder = Folder::new();
    let path = folder.0.join("groups.jzm");
    type Groups<'a> = &'a [(&'a str, &'a [&'a str])];
    let write = |tables: &[(&str, Groups)], bob: &[&str]| {
        let tables: Vec<WriteTable> = tables
            .iter()
            .map(|(name, groups)| WriteTable {
                name: (*name).into(),
                columns: vec![column("id", Type::Int), column("card", Type::String), column("note", Type::String)],
                column_groups: groups
                    .iter()
                    .map(|(name, columns)| ColumnGroup {
                        name: (*name).into(),
                        columns: columns.iter().map(|name| (*name).to_owned()).collect(),
                    })
                    .collect(),
                ..WriteTable::default()
            })
            .collect();
        let grant = |key: &str, columns: Granted| Grant {
            key: test_key(key),
            columns,
            ..Grant::default()
        };
        let options = WriteOptions {
            key: Some(test_key("key")),
            locks: vec![FileLock {
                password: Some("open".into()),
                iterations: 1000,
                ..FileLock::new("cards")
            }],
            access: Some(Access {
                grants: vec![grant("sally", Granted::All), grant("bob", named(bob)), grant("erin", named(&["*"]))],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let names: Vec<String> = tables.iter().map(|table| table.name.clone()).collect();
        let mut writer = Writer::with_tables(Vec::new(), tables, &options).unwrap();
        for (at, name) in names.iter().enumerate() {
            if at > 0 {
                writer.start_table(name).unwrap();
            }
            writer
                .write_row(vec![Value::Int(1), Value::String("x1111".into()), Value::String("n".into())])
                .unwrap();
        }
        std::fs::write(&path, writer.finish().unwrap()).unwrap();
    };
    let mask = |table: &str, columns: &[&str]| {
        let masks = columns.iter().map(|column| Mask {
            show: MaskShow::Last(1),
            ..Mask::new(column, "cards")
        });
        let given = TableChanges {
            masks: masks.collect(),
            ..TableChanges::default()
        };
        owned(Update {
            tables: vec![(table.into(), given)],
            ..Update::default()
        })
    };
    let unmask = |table: &str| {
        let given = TableChanges {
            unmask: vec!["card".into()],
            ..TableChanges::default()
        };
        owned(Update {
            tables: vec![(table.into(), given)],
            ..Update::default()
        })
    };
    let sees = |table: &str| ["sally", "bob", "erin"].map(|name| read_as(&path, name, Some(table)));
    let plain = "id card note|1 x1111 n []".to_owned();
    let masked = "id note card_shown|1 n ••••1 [card]".to_owned();

    // Masked, unmasked and masked again: each key that had the column has it each time.
    write(&[("t", &[])], &["*"]);
    for _ in 0..2 {
        update(&path, &mask("t", &["card"])).unwrap();
        assert_eq!(sees("t"), [masked.clone(), masked.clone(), masked.clone()]);
        update(&path, &unmask("t")).unwrap();
        assert_eq!(sees("t"), [plain.clone(), plain.clone(), plain.clone()]);
    }

    // From a group of its own, and from one it shares: only the keys granted the group. An emptied group goes.
    for group in [&["card"][..], &["card", "note"]] {
        write(&[("t", &[("private", group)])], &["*", "private"]);
        let before = read_as(&path, "erin", Some("t"));
        update(&path, &mask("t", &["card"])).unwrap();
        assert_eq!(sees("t"), [masked.clone(), masked.clone(), before.clone()]);
        update(&path, &unmask("t")).unwrap();
        assert_eq!(sees("t"), [plain.clone(), plain.clone(), before]);
    }

    // A group that another table has too stays granted for that one.
    write(&[("t", &[("private", &["card"])]), ("u", &[("private", &["card", "note"])])], &["*", "private"]);
    let erin = "id|1 []".to_owned();
    update(&path, &mask("t", &["card"])).unwrap();
    assert_eq!(sees("u"), [plain.clone(), plain.clone(), erin.clone()]);
    assert_eq!(sees("t")[1], masked);
    // Two tables' columns are not put in one masked group, nor with columns that are not masked: neither is given with
    // the other, or locked with it.
    let before = std::fs::read(&path).unwrap();
    let refused = update(&path, &mask("u", &["card"])).unwrap_err().to_string();
    assert!(
        refused.contains("the column group 'mask.card' that it needs has other columns, in table 't'"),
        "{refused}"
    );
    assert!(std::fs::read(&path).unwrap() == before);
    update(&path, &unmask("t")).unwrap();
    let refused = update(&path, &mask("u", &["card"])).unwrap_err().to_string();
    assert!(refused.contains("'mask.card' that it needs"), "{refused}");
    let both = Update {
        tables: ["t", "u"].iter().flat_map(|table| mask(table, &["card"]).tables).collect(),
        ..mask("t", &[])
    };
    let refused = update(&path, &both).unwrap_err().to_string();
    assert!(refused.contains("a masked column group is of one table"), "{refused}");

    // A key granted in the same update gets the column masked, as every key that has its group does; one revoked gets nothing.
    write(&[("t", &[])], &["*"]);
    let granted = Update {
        grants: vec![Grant {
            key: test_key("carol"),
            columns: named(&["*"]),
            ..Grant::default()
        }],
        revoke: vec![test_key("erin")],
        ..mask("t", &["card", "note"])
    };
    update(&path, &granted).unwrap();
    assert_eq!(read_as(&path, "carol", Some("t")), "id card_shown note_shown|1 ••••1 •••• [card note]");
    assert!(matches!(open_as(&path, "erin", None), Err(Error::Key(_))));
}

/// A mask's column groups with other columns in them would give keys those columns: refused in a new file, in an update
/// that masks a column and in one that adds the table they are in. The file stays as it was.
#[test]
fn a_mask_whose_groups_have_other_columns_is_refused() {
    let folder = Folder::new();
    let path = folder.0.join("clash.jzm");
    let mask = |column: &str, show: MaskShow| Mask {
        show,
        ..Mask::new(column, "cards")
    };
    let table = |name: &str, masks: Vec<Mask>, groups: &[(&str, &str)]| WriteTable {
        name: name.into(),
        columns: ["id", "card", "note", "card.open"].map(|name| column(name, Type::String)).to_vec(),
        column_groups: groups
            .iter()
            .map(|(name, column)| ColumnGroup {
                name: (*name).into(),
                columns: vec![(*column).into()],
            })
            .collect(),
        masks,
        ..WriteTable::default()
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        locks: vec![FileLock {
            password: Some("open".into()),
            iterations: 1000,
            ..FileLock::new("cards")
        }],
        access: Some(Access {
            grants: vec![Grant {
                key: test_key("bob"),
                columns: named(&["*"]),
                ..Grant::default()
            }],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let write = |tables: Vec<WriteTable>| Writer::with_tables(Vec::new(), tables, &options).and_then(Writer::finish);
    let expect = |error: Error, group: &str, table: &str| {
        let expected =
            format!("Column 'card': mask: the column group '{group}' that it needs has other columns, in table '{table}': give that group another name");
        assert!(matches!(&error, Error::Validation(message) if *message == expected), "{error}");
    };
    for show in [MaskShow::Last(2), MaskShow::None] {
        for (place, group) in [("t", "mask.card"), ("t", "mask.card.open"), ("u", "mask.card"), ("u", "mask.card.open")] {
            let groups = |name: &str| if name == place { vec![(group, "note")] } else { Vec::new() };
            let tables = |masks: Vec<Mask>| vec![table("t", masks, &groups("t")), table("u", Vec::new(), &groups("u"))];
            expect(write(tables(vec![mask("card", show.clone())])).unwrap_err(), group, place);

            std::fs::write(&path, write(tables(Vec::new())).unwrap()).unwrap();
            let before = std::fs::read(&path).unwrap();
            let changes = TableChanges {
                masks: vec![mask("card", show.clone())],
                ..TableChanges::default()
            };
            let masked = owned(Update {
                tables: vec![("t".into(), changes)],
                ..Update::default()
            });
            expect(update(&path, &masked).unwrap_err(), group, place);
            assert!(std::fs::read(&path).unwrap() == before);

            if place == "u" {
                std::fs::write(
                    &path,
                    write(vec![table("t", vec![mask("card", show.clone())], &[]), table("old", Vec::new(), &[])]).unwrap(),
                )
                .unwrap();
                let added = owned(Update {
                    remove_tables: vec!["old".into()],
                    add_tables: vec![table("u", Vec::new(), &groups("u"))],
                    ..Update::default()
                });
                expect(update(&path, &added).unwrap_err(), group, place);
            }
        }
        // Another mask's group: the column 'card.open' would share that of what 'card' shows.
        let other = || mask("card.open", MaskShow::None);
        let one = vec![table("t", vec![mask("card", show.clone()), other()], &[])];
        expect(write(one).unwrap_err(), "mask.card.open", "t");
        let two = vec![table("t", vec![mask("card", show.clone())], &[]), table("u", vec![other()], &[])];
        expect(write(two).unwrap_err(), "mask.card.open", "u");
    }
}

/// A file of an earlier release whose mask shares a column group (JavaScript 1.8.7 wrote it) is still updated and
/// appended to; its mask given again is checked.
#[test]
fn a_file_whose_mask_shares_a_column_group_still_changes() {
    let folder = Folder::new();
    let path = folder.0.join("old.jzm");
    std::fs::copy(fixture("updates/js-1.8.7-mask-group-clash.jzm"), &path).unwrap();
    let row = vec![vec![Value::Int(2), Value::String("x1111".into()), Value::String("private".into())]];
    let changes = TableChanges {
        insert: row,
        ..TableChanges::default()
    };
    let given = owned(Update {
        tables: vec![("u".into(), changes)],
        ..Update::default()
    });
    update(&path, &given).unwrap();
    assert_eq!(read_as(&path, "bob", Some("u")), "id card note|1 x1111 u|2 x1111 private []");
    assert_eq!(read_as(&path, "bob", Some("t")), "id note card_shown|1 t ••••11 [card]");
    let again = TableChanges {
        masks: vec![Mask::new("card", "cards")],
        ..TableChanges::default()
    };
    let refused = update(
        &path,
        &owned(Update {
            tables: vec![("t".into(), again)],
            ..Update::default()
        }),
    );
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("'mask.card.open' that it needs has other columns, in table 'u'"), "{refused}");
}

/// With a mask, keys lose its open group, in every table: in a file of an earlier release they may have been given it by
/// the mask only. Also when the mask shows nothing, so that the group has no column of its own.
#[test]
fn a_mask_taken_away_takes_its_open_group_from_grants() {
    for (name, before, t, u) in [
        (
            "js-1.8.7-mask-group-clash.jzm",
            "id card note|1 x1111 u []",
            "id card note|1 x1111 t []",
            "id card|1 x1111 []",
        ),
        (
            "js-1.8.7-mask-group-clash-bare.jzm",
            "id card note|1 x1111 u []",
            "id card note|1 x1111 t []",
            "id card|1 x1111 []",
        ),
    ] {
        let folder = Folder::new();
        let path = folder.0.join("old.jzm");
        std::fs::copy(fixture(&format!("updates/{name}")), &path).unwrap();
        assert_eq!(read_as(&path, "bob", Some("u")), before, "{name}");
        let unmask = TableChanges {
            unmask: vec!["card".into()],
            ..TableChanges::default()
        };
        let given = owned(Update {
            tables: vec![("t".into(), unmask)],
            ..Update::default()
        });
        update(&path, &given).unwrap();
        assert_eq!([read_as(&path, "bob", Some("t")), read_as(&path, "bob", Some("u"))], [t, u], "{name}");
    }
}

/// A change of masks writes every grant that lists its column groups again, with the masked groups it then has (spec
/// 7.6.8). The grant keeps everything else it had (11.1), its limit too (7.9.1): .NET 1.8.0 to 1.8.9 lost the limit
/// here, so its key could send back all that the document allows.
#[test]
fn a_grant_keeps_everything_else_when_masks_change() {
    let folder = Folder::new();
    let path = folder.0.join("cards.jzm");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let token = jazmin::generate_unlock_token().unwrap();
    let limit = EditLimit {
        columns: Some(Vec::new()),
        add: Some(false),
        delete: Some(false),
    };
    let bob = Grant {
        key: test_key("bob"),
        rows: named(&["A"]),
        columns: named(&["*", "notes"]),
        label: Some("Bob".into()),
        expires: Some(now + 86_400_000),
        unlock_token: Some(token.clone()),
        files: Some(named(&["board"])),
        edit: Some(limit.clone()),
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        locks: vec![FileLock {
            password: Some("open the cards".into()),
            iterations: 1000,
            ..FileLock::new("cards")
        }],
        access: Some(Access {
            partition_by: Some("ward".into()),
            column_groups: vec![ColumnGroup {
                name: "notes".into(),
                columns: vec!["note".into()],
            }],
            grants: vec![bob.clone()],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let columns = ["id", "ward", "card", "note"].map(|name| column(name, if name == "id" { Type::Int } else { Type::String }));
    let mut writer = Writer::new(Vec::new(), columns.to_vec(), &options).unwrap();
    for (id, ward) in [(1, "A"), (2, "B")] {
        let text = |text: &str| Value::String(text.into());
        writer.write_row(vec![Value::Int(id), text(ward), text("x1111"), text("seen")]).unwrap();
    }
    std::fs::write(&path, writer.finish().unwrap()).unwrap();

    // The grant as the owner's file has it, without its column groups, and those apart. Its limit is not in it
    // (`grant_for` gives the limit asked for): the owner's list and the key's own reader say it, below.
    let stands = |path: &Path| {
        let opened = Updating::open(path, Some(&test_key("key")), None).unwrap();
        let grant = opened.grant_for(&test_key("bob"), &GrantChange::default()).unwrap();
        let Granted::Named(mut groups) = grant.columns.clone() else {
            panic!("every column group")
        };
        groups.sort();
        let rest = Grant {
            columns: Granted::All,
            ..grant
        };
        (parts(&rest), groups.join(" "))
    };
    let (was, groups) = stands(&path);
    assert_eq!(groups, "* notes");
    let masked = |show: MaskShow| TableChanges {
        masks: vec![Mask {
            show,
            ..Mask::new("card", "cards")
        }],
        ..TableChanges::default()
    };
    let unmasked = TableChanges {
        unmask: vec!["card".into()],
        ..TableChanges::default()
    };
    for (what, changes, groups) in [
        ("a column is masked", masked(MaskShow::None), "* mask.card notes"),
        ("what the mask shows is changed", masked(MaskShow::Last(2)), "* mask.card mask.card.open notes"),
        ("the mask shows nothing again", masked(MaskShow::None), "* mask.card notes"),
        ("the mask is taken away", unmasked, "* mask.card notes"),
    ] {
        let given = owned(Update {
            tables: vec![(String::new(), changes)],
            ..Update::default()
        });
        update(&path, &given).unwrap_or_else(|error| panic!("{what}: {error}"));
        let (now, has) = stands(&path);
        assert_eq!(now, was, "{what}");
        assert_eq!(has, groups, "{what}");
        // The limit: in the owner's list, and told to the key's own reader.
        let owner = open_as(&path, "key", None).unwrap();
        assert!(owner.writer_features().iter().any(|feature| feature == "edit-limits"), "{what}");
        let listed = owner.table(None).unwrap().access().unwrap().unwrap().owner.unwrap().grants;
        assert_eq!(
            (listed.len(), listed[0].edit.clone(), listed[0].edit_lost, listed[0].online),
            (1, Some(limit.clone()), false, true),
            "{what}"
        );
        let reader = open_as(&path, "bob", Some(&token)).unwrap();
        let key = reader.table(None).unwrap().access().unwrap().unwrap().key.unwrap();
        assert_eq!((key.edit, key.edit_lost), (Some(limit.clone()), false), "{what}");
    }
}

/// `spec/fixtures/updates/rust-updated-mask-changes-access.jzm`: `js-masks-access.jzm` with one mask changed, one taken
/// away, two given and one kept, by its owner. The JavaScript library makes the same update in its tests and compares
/// what each key sees; .NET reads it. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_fixture_with_masks_changed_that_the_other_libraries_read() {
    let folder = Folder::new();
    let path = folder.copy("js-masks-access.jzm");
    let given = TableChanges {
        masks: vec![
            Mask {
                show: MaskShow::Last(3),
                rows: Json::parse(r#"{"id": {"lt": 200}}"#),
                ..Mask::new("name", "scores")
            },
            Mask {
                show: MaskShow::KeepFormat { last: 2 },
                ..Mask::new("balance", "extra")
            },
            Mask::new("active", "names"),
        ],
        unmask: vec!["score".into()],
        delete: Json::parse(r#"{"name": "Person 1 Smith"}"#),
        set: vec![("name".into(), Value::String("Renamed Person".into()))],
        set_where: Json::parse(r#"{"id": {"in": [5, 250]}}"#),
        ..TableChanges::default()
    };
    let extra = FileLock {
        password: Some("open-extra".into()),
        iterations: 1000,
        ..FileLock::new("extra")
    };
    let update_given = Update {
        locks: vec![extra],
        ..changes(given)
    };
    let done = update(&path, &update_given).unwrap();
    assert_eq!((done[0].1.row_count, done[0].1.updated, done[0].1.deleted), (499, 2, 1));
    let made = fixture("updates/rust-updated-mask-changes-access.jzm");
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, &made).unwrap();
    }
    for path in [path, made] {
        open_as(&path, "key", None).unwrap().verify().unwrap();
        for (name, columns, masked) in [
            ("bob", "id country score extra name_shown name_unmasked", "name active"),
            ("erin", "id country extra", "active"),
            (
                "sally",
                "id country score blob extra name_shown name_unmasked balance_shown",
                "name balance joined active",
            ),
        ] {
            let seen = open_as(&path, name, None).unwrap();
            let table = seen.table(None).unwrap();
            let names: Vec<&str> = table.columns().iter().map(|column| column.name.as_str()).collect();
            assert_eq!(names.join(" "), columns, "{name}");
            let told: Vec<String> = table.masked().unwrap().into_iter().map(|mask| mask.column).collect();
            assert_eq!(told.join(" "), masked, "{name}");
        }
    }
}

/// One writer at a time (spec 11.2): the lock is held from before the file is read until the new version is in its
/// place, so an append in between is refused, where its rows would have been lost.
#[test]
fn another_writer_is_refused_while_an_update_is_at_work() {
    let folder = Folder::new();
    let path = folder.copy("js-plain.jzm");
    let another = |result: Result<(), Error>| match result {
        Err(Error::Io(error)) => assert!(error.to_string().contains("Another writer"), "{error}"),
        other => panic!("{other:?}"),
    };
    let (held, report) = (path.clone(), std::sync::Arc::new(AtomicUsize::new(0)));
    let heard = report.clone();
    let updating = Updating::open(&path, None, None).unwrap();
    another(append(&path, &Append::default()).map(drop));
    another(update(&path, &Update::default()).map(drop));
    let updating = updating.on_progress(move |_| {
        assert!(matches!(append(&held, &Append::default()), Err(Error::Io(_))), "an append during the update");
        heard.fetch_add(1, Ordering::Relaxed);
        Ok(())
    });
    updating.apply(&Update::default()).unwrap();
    assert!(report.load(Ordering::Relaxed) > 0);
    assert_eq!(folder.names(), ["js-plain.jzm"], "the lock is given back");

    // Opened and not applied, or refused: the lock is given back and the file is as it was.
    let before = std::fs::read(&path).unwrap();
    drop(Updating::open(&path, None, None).unwrap());
    let unknown = Update {
        remove_files: vec!["nothing.txt".into()],
        ..Update::default()
    };
    assert!(matches!(update(&path, &unknown), Err(Error::Validation(_))));
    assert!(Updating::open(fixture("js-key.jzm"), Some("jzk1-x"), None).is_err());
    assert!(!fixture("js-key.jzm.lock").exists());
    assert_eq!(folder.names(), ["js-plain.jzm"]);

    // Another writer's lock stays.
    let lock = folder.0.join("js-plain.jzm.lock");
    std::fs::write(&lock, b"").unwrap();
    another(update(&path, &Update::default()).map(drop));
    assert!(lock.exists());
    assert!(std::fs::read(&path).unwrap() == before);
}

/// A file with appends behind it, compacted: the rows are the same, what the appends left behind is gone, and the
/// sizes are the file's before and after.
#[test]
fn compacting_writes_the_file_again_and_says_what_it_saved() {
    let folder = Folder::new();
    let path = folder.0.join("people.jzm");
    let columns = vec![column("id", Type::Int), column("name", Type::String)];
    let row = |id: i64| vec![Value::Int(id), Value::String(format!("person {id}"))];
    let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns, &WriteOptions::default()).unwrap();
    (0..2000).for_each(|id| writer.write_row(row(id)).unwrap());
    writer.finish().unwrap();
    for step in 0..5 {
        let change = Append {
            insert: vec![row(2000 + step)],
            delete: Json::parse(&format!(r#"{{"id": {{"lt": {}}}}}"#, (step + 1) * 100)),
            ..Append::default()
        };
        append(&path, &change).unwrap();
    }
    let before = rows(&path, "", &OpenOptions::default());
    let size = std::fs::metadata(&path).unwrap().len();
    assert_eq!(before.len(), 1505);

    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = seen.clone();
    let opened = Updating::open(&path, None, None).unwrap().on_progress(move |at| {
        heard.lock().unwrap().push((at.stage.name(), at.done, at.total));
        Ok(())
    });
    let done = opened.compact(&Update::default()).unwrap();
    assert_eq!(
        done.tables,
        [(
            String::new(),
            Updated {
                row_count: 1505,
                ..Updated::default()
            }
        )]
    );
    assert_eq!(done.bytes_before, size);
    assert_eq!(done.bytes_after, std::fs::metadata(&path).unwrap().len());
    assert!(done.bytes_after < done.bytes_before, "{done:?}");
    assert_eq!(seen.lock().unwrap().last(), Some(&("write", 1505, Some(1505))));
    assert_eq!(rows(&path, "", &OpenOptions::default()), before);
    assert_eq!(folder.names(), ["people.jzm"]);

    // Again, with nothing to gain, and with a change to how it is written; a second compact of the same file.
    let again = jazmin::compact(
        &path,
        &Update {
            level: Some(0),
            ..Update::default()
        },
    )
    .unwrap();
    assert_eq!((again.tables[0].1.row_count, again.bytes_before), (1505, done.bytes_after));
    assert!(again.bytes_after > again.bytes_before, "{again:?}");
    // What is refused leaves the file as it was.
    let wrong = jazmin::compact(
        &path,
        &Update {
            key: Some(jazmin::generate_key().unwrap()),
            ..Update::default()
        },
    );
    assert!(wrong.is_err());
    assert_eq!(std::fs::metadata(&path).unwrap().len(), again.bytes_after);
    assert_eq!(folder.names(), ["people.jzm"]);
}

/// A file of three wards, each row with a note in a column group of its own, shared as `grants` say.
fn wards(path: &Path, grants: Vec<Grant>) {
    let options = WriteOptions {
        key: Some(test_key("key")),
        access: Some(Access {
            partition_by: Some("ward".into()),
            column_groups: vec![ColumnGroup {
                name: "notes".into(),
                columns: vec!["note".into()],
            }],
            grants,
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let columns = vec![column("id", Type::Int), column("ward", Type::String), column("note", Type::String)];
    let mut writer = Writer::new(Vec::new(), columns, &options).unwrap();
    for (id, ward) in [(1, "A"), (2, "B"), (3, "C")] {
        writer
            .write_row(vec![Value::Int(id), Value::String(ward.into()), Value::String(format!("note {id}"))])
            .unwrap();
    }
    std::fs::write(path, writer.finish().unwrap()).unwrap();
}

/// Everything a grant says, to compare two of them.
type Parts = (
    String,
    Granted,
    Granted,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<Granted>,
    Option<EditLimit>,
);

fn parts(grant: &Grant) -> Parts {
    let grant = grant.clone();
    (
        grant.key,
        grant.rows,
        grant.columns,
        grant.label,
        grant.expires,
        grant.unlock_token,
        grant.files,
        grant.edit,
    )
}

/// The columns a key sees.
fn seen_columns(path: &Path, name: &str, token: Option<&str>) -> Vec<String> {
    view(&open_as(path, name, token).unwrap())[0].1.clone()
}

/// `grant_access` gives a key more, or something else, and keeps what it is not given: the rows, the column groups,
/// the label, the time it expires, that it is an online key and its unlock token, its file groups and its limit. So
/// granting a key again never widens it by accident. A key not yet granted gets every row and column group.
#[test]
fn a_key_granted_again_keeps_what_it_is_not_given() {
    let folder = Folder::new();
    let path = folder.0.join("wards.jzm");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let day = 86_400_000;
    let token = jazmin::generate_unlock_token().unwrap();
    let limit = EditLimit {
        columns: Some(Vec::new()),
        add: Some(false),
        delete: None,
    };
    let bob = Grant {
        key: test_key("bob"),
        rows: named(&["A"]),
        columns: named(&["*"]),
        label: Some("Bob".into()),
        expires: Some(now + day),
        unlock_token: Some(token.clone()),
        files: Some(named(&["board"])),
        edit: None,
    };
    wards(&path, vec![bob.clone()]);
    let owner = test_key("key");
    assert_eq!(seen_ids(&path, "bob", Some(&token)), [1]);
    assert_eq!(seen_columns(&path, "bob", Some(&token)), ["id", "ward"]);

    // More rows, and nothing else given.
    let more = GrantChange {
        rows: Some(named(&["A", "B"])),
        ..GrantChange::default()
    };
    let opened = Updating::open(&path, Some(&owner), None).unwrap();
    let expected = Grant {
        rows: named(&["A", "B"]),
        ..bob.clone()
    };
    assert_eq!(parts(&opened.grant_for(&test_key("bob"), &more).unwrap()), parts(&expected));
    drop(opened);
    grant_access(&path, &owner, &test_key("bob"), &more).unwrap();
    assert_eq!(seen_ids(&path, "bob", Some(&token)), [1, 2]);
    assert_eq!(seen_columns(&path, "bob", Some(&token)), ["id", "ward"]);
    // Still an online key, with the token it had, and still until the time it had.
    assert!(matches!(open_as(&path, "bob", None), Err(Error::UnlockRequired(_))));
    let later = OpenOptions {
        access_state: AccessState::Off,
        unlock_token: Some(token.clone()),
        now: Some(now + 2 * day),
        ..OpenOptions::key(test_key("bob"))
    };
    assert!(matches!(Reader::open_path_with(&path, &later), Err(Error::AccessExpired(_))));

    // A new label and other columns: the rows are kept, not widened to every row.
    let relabel = GrantChange {
        columns: Some(Granted::All),
        label: Some("Bob (audit)".into()),
        ..GrantChange::default()
    };
    grant_access(&path, &owner, &test_key("bob"), &relabel).unwrap();
    assert_eq!(seen_ids(&path, "bob", Some(&token)), [1, 2]);
    assert_eq!(seen_columns(&path, "bob", Some(&token)), ["id", "ward", "note"]);
    let opened = Updating::open(&path, Some(&owner), None).unwrap();
    let kept = opened.grant_for(&test_key("bob"), &GrantChange::default()).unwrap();
    let expected = Grant {
        rows: named(&["A", "B"]),
        columns: Granted::All,
        label: Some("Bob (audit)".into()),
        ..bob.clone()
    };
    assert_eq!(parts(&kept), parts(&expected));
    // A key not yet granted: every row and column group, no label, no end, not online; or what it is given.
    let fresh = opened.grant_for(&test_key("sally"), &GrantChange::default()).unwrap();
    let new = Grant {
        key: test_key("sally"),
        ..Grant::default()
    };
    assert_eq!(parts(&fresh), parts(&new));
    assert_eq!((&fresh.rows, &fresh.columns), (&Granted::All, &Granted::All));
    drop(opened);
    let some = GrantChange {
        rows: Some(named(&["C"])),
        columns: Some(named(&["*"])),
        label: Some("Sally".into()),
        edit: Some(limit.clone()),
    };
    let opened = Updating::open(&path, Some(&owner), None).unwrap();
    let given = opened.grant_for(&test_key("sally"), &some).unwrap();
    assert_eq!(
        (given.rows, given.label.as_deref(), given.edit),
        (named(&["C"]), Some("Sally"), Some(limit.clone()))
    );
    drop(opened);
    grant_access(&path, &owner, &test_key("sally"), &some).unwrap();
    assert_eq!(seen_ids(&path, "sally", None), [3]);
    assert_eq!(seen_columns(&path, "sally", None), ["id", "ward"]);
    assert_eq!(seen_ids(&path, "bob", Some(&token)), [1, 2]);
    // A grant with no end is built on as well.
    let relabel = GrantChange {
        label: Some("Sally (night)".into()),
        ..GrantChange::default()
    };
    grant_access(&path, &owner, &test_key("sally"), &relabel).unwrap();
    assert_eq!(seen_ids(&path, "sally", None), [3]);
    assert_eq!(seen_columns(&path, "sally", None), ["id", "ward"]);

    // Taken away: the key opens nothing of the new version, and the others are as they were.
    revoke_access(&path, &owner, &test_key("bob")).unwrap();
    assert!(matches!(open_as(&path, "bob", Some(&token)), Err(Error::Key(message)) if message.contains("not been granted")));
    assert_eq!(seen_ids(&path, "sally", None), [3]);
    assert_eq!(folder.names(), ["wards.jzm"]);
}

/// A grant whose time has passed is not built on: the key is granted as one that never was.
#[test]
fn a_key_whose_grant_has_expired_is_granted_as_new() {
    let folder = Folder::new();
    let path = folder.0.join("wards.jzm");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let past = Grant {
        key: test_key("bob"),
        rows: named(&["A"]),
        columns: named(&["*"]),
        label: Some("Bob".into()),
        expires: Some(now + 1500),
        ..Grant::default()
    };
    wards(&path, vec![past]);
    let owner = test_key("key");
    let opened = Updating::open(&path, Some(&owner), None).unwrap();
    let still = opened.grant_for(&test_key("bob"), &GrantChange::default()).unwrap();
    assert_eq!(
        (still.rows, still.label.as_deref(), still.expires),
        (named(&["A"]), Some("Bob"), Some(now + 1500))
    );
    std::thread::sleep(std::time::Duration::from_millis(1600));
    let after = opened.grant_for(&test_key("bob"), &GrantChange::default()).unwrap();
    let new = Grant {
        key: test_key("bob"),
        ..Grant::default()
    };
    assert_eq!(parts(&after), parts(&new));
    drop(opened);
    assert!(matches!(open_as(&path, "bob", None), Err(Error::AccessExpired(_))));
    let rows = GrantChange {
        rows: Some(named(&["B"])),
        ..GrantChange::default()
    };
    grant_access(&path, &owner, &test_key("bob"), &rows).unwrap();
    assert_eq!(seen_ids(&path, "bob", None), [2]);
    assert_eq!(seen_columns(&path, "bob", None), ["id", "ward", "note"]);
}

/// What `grant_access` and `revoke_access` refuse, each leaving the file as it was.
#[test]
fn what_granting_and_revoking_refuse() {
    let folder = Folder::new();
    let path = folder.0.join("wards.jzm");
    wards(
        &path,
        vec![Grant {
            key: test_key("bob"),
            ..Grant::default()
        }],
    );
    let bytes = std::fs::read(&path).unwrap();
    let owner = test_key("key");
    let none = GrantChange::default();
    let message = |result: Result<Vec<(String, Updated)>, Error>| result.unwrap_err().to_string();
    // The owner key is what grants and revokes: an access key, another owner key and an owner key in place of an access key.
    assert!(matches!(grant_access(&path, &test_key("bob"), &test_key("sally"), &none), Err(Error::Key(_))));
    assert!(matches!(
        grant_access(&path, &jazmin::generate_key().unwrap(), &test_key("sally"), &none),
        Err(Error::Key(_))
    ));
    assert!(matches!(revoke_access(&path, &test_key("bob"), &test_key("bob")), Err(Error::Key(_))));
    assert_eq!(
        message(grant_access(&path, &owner, &owner, &none)),
        "grant_access takes an access key (jza1-...)"
    );
    assert_eq!(message(revoke_access(&path, &owner, &owner)), "revoke takes access keys (jza1-...)");
    assert!(grant_access(&path, &owner, "jza1-nonsense", &none).is_err());
    // A column group the file has not.
    let unknown = GrantChange {
        columns: Some(named(&["nothing"])),
        ..GrantChange::default()
    };
    assert!(matches!(grant_access(&path, &owner, &test_key("sally"), &unknown), Err(Error::Validation(_))));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(folder.names(), ["wards.jzm"]);
    // A file that is not shared has no grants.
    let plain = folder.copy("js-plain.jzm");
    let said = message(grant_access(&plain, &owner, &test_key("sally"), &none));
    assert!(said.contains("not encrypted") || said.contains("shared with access keys"), "{said}");
}

/// Opens a file with a key given as text, and perhaps an unlock token, keeping no record of its use.
fn open_with(path: &Path, key: &str, token: Option<&str>) -> Result<Reader, Error> {
    let options = OpenOptions {
        access_state: AccessState::Off,
        unlock_token: token.map(str::to_owned),
        ..OpenOptions::key(key)
    };
    Reader::open_path_with(path, &options)
}

fn ids_with(path: &Path, key: &str, token: Option<&str>) -> Vec<i64> {
    view(&open_with(path, key, token).unwrap())[0].2.iter().map(|row| int(&row[0])).collect()
}

/// A file's key is changed for another key or a password: only the new one opens the result, also what appends
/// left of earlier versions, and the rows are the same.
#[test]
fn a_files_key_is_changed_for_another_or_for_a_password() {
    let folder = Folder::new();
    let path = folder.0.join("people.jzm");
    let (first, second) = (jazmin::generate_key().unwrap(), jazmin::generate_key().unwrap());
    let options = WriteOptions {
        key: Some(first.clone()),
        ..WriteOptions::default()
    };
    let columns = vec![column("id", Type::Int), column("name", Type::String)];
    let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns, &options).unwrap();
    (0..300).for_each(|id| writer.write_row(vec![Value::Int(id), Value::String(format!("person {id}"))]).unwrap());
    writer.finish().unwrap();
    let more = Append {
        insert: vec![vec![Value::Int(300), Value::String("late".into())]],
        delete: Json::parse(r#"{"id": {"lt": 10}}"#),
        ..Append::default()
    };
    jazmin::Appending::open(&path, Some(&first), None).unwrap().apply(&more).unwrap();
    let before = rows(&path, "", &OpenOptions::key(&first));
    assert_eq!(before.len(), 291);
    let bytes = std::fs::read(&path).unwrap();

    // What is refused leaves the file as it was.
    let refused = |result: Result<u64, Error>| result.unwrap_err().to_string();
    assert!(matches!(rotate_key(&path, Some(&second), None, Some(&second), None, None), Err(Error::Key(_))));
    assert!(matches!(rotate_key(&path, None, None, Some(&second), None, None), Err(Error::Key(_))));
    assert_eq!(
        refused(rotate_key(&path, Some(&first), None, None, None, None)),
        "Give the new key or the new password: one of the two"
    );
    assert_eq!(
        refused(rotate_key(&path, Some(&first), None, Some(&second), Some("words"), None)),
        "Give the new key or the new password: one of the two"
    );
    let access = jazmin::generate_access_key(&second).unwrap();
    assert_eq!(
        refused(rotate_key(&path, Some(&first), None, Some(&access), None, None)),
        "The new key must be a file's key (jzk1-...)"
    );
    assert!(rotate_key(&path, Some(&first), None, None, Some("words"), Some(10)).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(folder.names(), ["people.jzm"]);

    // Another key.
    let size = rotate_key(&path, Some(&first), None, Some(&second), None, None).unwrap();
    assert_eq!(size, std::fs::metadata(&path).unwrap().len());
    assert!(matches!(open_with(&path, &first, None), Err(Error::Key(_))));
    assert_eq!(rows(&path, "", &OpenOptions::key(&second)), before);
    let after = std::fs::read(&path).unwrap();
    assert_ne!(after[8..24], bytes[8..24], "a new id");
    assert_ne!(after[24..56], bytes[24..56], "a new salt");
    // Nothing of the versions before is left under the old key: the file is one version.
    assert!(after.len() < bytes.len());

    // A password, with its rounds, and from a password back to a key.
    rotate_key(&path, Some(&second), None, None, Some("correct horse"), Some(1000)).unwrap();
    assert!(matches!(open_with(&path, &second, None), Err(Error::Key(_))));
    let rounds = std::fs::read(&path).unwrap()[56..60].try_into().map(u32::from_le_bytes).unwrap();
    assert_eq!(rounds, 1000, "the rounds the new password is made into a key with");
    assert_eq!(rows(&path, "", &OpenOptions::password("correct horse")), before);
    assert!(matches!(rotate_key(&path, None, Some("wrong"), Some(&first), None, None), Err(Error::Key(_))));
    rotate_key(&path, None, Some("correct horse"), Some(&first), None, None).unwrap();
    assert!(Reader::open_path_with(&path, &OpenOptions::password("correct horse")).is_err());
    assert_eq!(rows(&path, "", &OpenOptions::key(&first)), before);
    assert_eq!(folder.names(), ["people.jzm"]);

    // A file with no key has none to change, and a shared file has an owner key.
    let plain = folder.copy("js-plain.jzm");
    assert_eq!(
        refused(rotate_key(&plain, None, None, Some(&second), None, None)),
        "The file is not encrypted: it has no key to change"
    );
    let shared_file = folder.0.join("wards.jzm");
    wards(&shared_file, Vec::new());
    assert_eq!(
        refused(rotate_key(&shared_file, Some(&test_key("key")), None, Some(&second), None, None)),
        "A file shared with access keys has an owner key: rotate_owner_key gives it a new one"
    );
}

/// A shared file gets a new owner key, and with it a new access key for every grant, since an access key says whose
/// it is: each grant keeps its rows, columns, label and time, an online one with a new unlock token. The old keys
/// and tokens open nothing of the new version, and a grant whose time has passed is left out.
#[test]
fn a_shared_file_gets_a_new_owner_key_and_new_access_keys() {
    let folder = Folder::new();
    let path = folder.0.join("wards.jzm");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let day = 86_400_000;
    let token = jazmin::generate_unlock_token().unwrap();
    let bob = Grant {
        key: test_key("bob"),
        rows: named(&["A"]),
        columns: named(&["*"]),
        label: Some("Bob".into()),
        expires: Some(now + day),
        unlock_token: Some(token.clone()),
        ..Grant::default()
    };
    let erin = Grant {
        key: test_key("erin"),
        expires: Some(now + 1200),
        ..Grant::default()
    };
    let sally = Grant {
        key: test_key("sally"),
        rows: named(&["B", "C"]),
        ..Grant::default()
    };
    wards(&path, vec![bob, erin, sally]);
    let owner = test_key("key");
    let bytes = std::fs::read(&path).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1300));

    // What is refused leaves the file as it was.
    let refused = |result: Result<RotatedOwner, Error>| result.err().unwrap().to_string();
    assert!(matches!(rotate_owner_key(&path, &test_key("sally"), None), Err(Error::Key(_))));
    assert!(matches!(rotate_owner_key(&path, &jazmin::generate_key().unwrap(), None), Err(Error::Key(_))));
    assert_eq!(
        refused(rotate_owner_key(&path, &owner, Some(&test_key("sally")))),
        "The new key must be an owner key (jzk1-...)"
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);

    let new_owner = jazmin::generate_key().unwrap();
    let done = rotate_owner_key(&path, &owner, Some(&new_owner)).unwrap();
    assert_eq!(done.owner_key, new_owner);
    let said: Vec<_> = done
        .access_keys
        .iter()
        .map(|key| (key.label.as_deref(), key.online, key.expires, key.unlock_token.is_some()))
        .collect();
    assert_eq!(said, [(Some("Bob"), true, Some(now + day), true), (None, false, None, false)]);
    let (new_bob, new_sally) = (&done.access_keys[0], &done.access_keys[1]);
    assert!(new_bob.previous.len() == 16 && new_bob.previous != new_sally.previous);
    assert!(new_bob.key.starts_with("jza1-") && new_bob.key != test_key("bob"));
    let new_token = new_bob.unlock_token.clone().unwrap();
    assert_ne!(new_token, token);

    // The old keys and the old token open nothing.
    assert!(matches!(open_with(&path, &owner, None), Err(Error::Key(_))));
    assert!(open_as(&path, "bob", Some(&token)).is_err());
    assert!(open_as(&path, "sally", None).is_err());
    assert!(open_as(&path, "erin", None).is_err());
    assert!(open_with(&path, &new_bob.key, Some(&token)).is_err());
    assert!(matches!(open_with(&path, &new_bob.key, None), Err(Error::UnlockRequired(_))));
    // The new ones open what the old ones did.
    assert_eq!(ids_with(&path, &new_owner, None), [1, 2, 3]);
    assert_eq!(ids_with(&path, &new_bob.key, Some(&new_token)), [1]);
    assert_eq!(view(&open_with(&path, &new_bob.key, Some(&new_token)).unwrap())[0].1, ["id", "ward"]);
    assert_eq!(ids_with(&path, &new_sally.key, None), [2, 3]);
    assert_eq!(view(&open_with(&path, &new_sally.key, None).unwrap())[0].1, ["id", "ward", "note"]);
    let later = OpenOptions {
        access_state: AccessState::Off,
        unlock_token: Some(new_token.clone()),
        now: Some(now + 2 * day),
        ..OpenOptions::key(&new_bob.key)
    };
    assert!(matches!(Reader::open_path_with(&path, &later), Err(Error::AccessExpired(_))));
    // The new owner goes on as owner: the new keys are its own.
    grant_access(
        &path,
        &new_owner,
        &new_sally.key,
        &GrantChange {
            rows: Some(named(&["C"])),
            ..GrantChange::default()
        },
    )
    .unwrap();
    assert_eq!(ids_with(&path, &new_sally.key, None), [3]);
    // With no new key given, one is made.
    let again = rotate_owner_key(&path, &new_owner, None).unwrap();
    assert!(again.owner_key.starts_with("jzk1-") && again.owner_key != new_owner);
    assert_eq!(ids_with(&path, &again.owner_key, None), [1, 2, 3]);
    assert_eq!(again.access_keys.len(), 2);
    assert!(!format!("{again:?}").contains("jz"), "keys are not printed");
    assert_eq!(folder.names(), ["wards.jzm"]);

    // A file that is not shared has no owner key.
    let plain = folder.copy("js-plain.jzm");
    assert!(rotate_owner_key(&plain, &owner, None).is_err());
    let own = folder.0.join("own.jzm");
    let options = WriteOptions {
        key: Some(owner.clone()),
        ..WriteOptions::default()
    };
    std::fs::write(
        &own,
        Writer::new(Vec::new(), vec![column("id", Type::Int)], &options).unwrap().finish().unwrap(),
    )
    .unwrap();
    assert_eq!(
        refused(rotate_owner_key(&own, &owner, None)),
        "The file is not shared with access keys: rotate_key changes its key"
    );
}

/// What a key service asks of a file with the owner key (spec 7.7): the unlock tokens of its online keys, one of
/// them for a key that may still have it, and the access key an id names.
#[test]
fn the_owner_lists_and_issues_the_unlock_tokens_of_online_keys() {
    let folder = Folder::new();
    let path = folder.0.join("wards.jzm");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let until = now + 86_400_000;
    let (bobs, erins) = (jazmin::generate_unlock_token().unwrap(), jazmin::generate_unlock_token().unwrap());
    let bob = Grant {
        key: test_key("bob"),
        rows: named(&["A"]),
        label: Some("Bob".into()),
        expires: Some(until),
        unlock_token: Some(bobs.clone()),
        ..Grant::default()
    };
    let sally = Grant {
        key: test_key("sally"),
        label: Some("Sally".into()),
        ..Grant::default()
    };
    let erin = Grant {
        key: test_key("erin"),
        unlock_token: Some(erins.clone()),
        ..Grant::default()
    };
    wards(&path, vec![bob, sally, erin]);
    let owner = test_key("key");
    let bytes = std::fs::read(&path).unwrap();

    // The online keys, in the file's order of grants; an offline key has no token.
    let listed = jazmin::list_unlock_tokens(&path, &owner).unwrap();
    let said: Vec<_> = listed.iter().map(|one| (one.label.as_deref(), one.expires, one.token.as_str())).collect();
    assert_eq!(said, [(Some("Bob"), Some(until), bobs.as_str()), (None, None, erins.as_str())]);
    let (bob_id, erin_id) = (listed[0].key_id.clone(), listed[1].key_id.clone());
    assert!(bob_id.len() == 16 && bob_id != erin_id && bob_id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(!format!("{listed:?}").contains("jzu1-"), "tokens are not printed");

    // One token: by the key or by its id, until the time the grant ends.
    assert_eq!(jazmin::issue_unlock_token(&path, &owner, &test_key("bob"), None).unwrap(), bobs);
    assert_eq!(jazmin::issue_unlock_token(&path, &owner, &bob_id, None).unwrap(), bobs);
    assert_eq!(jazmin::issue_unlock_token(&path, &owner, &bob_id, Some(until)).unwrap(), bobs);
    assert_eq!(jazmin::issue_unlock_token(&path, &owner, &erin_id, Some(until * 2)).unwrap(), erins);
    match jazmin::issue_unlock_token(&path, &owner, &bob_id, Some(until + 1)) {
        Err(Error::AccessExpired(message)) => assert!(message.starts_with(&format!("Access for key {bob_id} expired at 20")), "{message}"),
        other => panic!("{other:?}"),
    }
    let refused = |result: Result<String, Error>| match result {
        Err(Error::Validation(message)) => message,
        other => panic!("{other:?}"),
    };
    let sally_id = jazmin::access_key_id(&test_key("sally")).unwrap();
    assert_eq!(
        refused(jazmin::issue_unlock_token(&path, &owner, &test_key("sally"), None)),
        format!("Key {sally_id} is an offline grant - it needs no unlock token")
    );
    let stranger = jazmin::generate_access_key(&owner).unwrap();
    let stranger_id = jazmin::access_key_id(&stranger).unwrap();
    assert_eq!(
        refused(jazmin::issue_unlock_token(&path, &owner, &stranger, None)),
        format!("Key {stranger_id} has no grant in this file")
    );
    assert_eq!(
        refused(jazmin::issue_unlock_token(&path, &owner, "00000000000000ff", None)),
        "Key 00000000000000ff has no grant in this file"
    );
    assert_eq!(
        refused(jazmin::issue_unlock_token(&path, &owner, &owner, None)),
        "Give an access key (jza1-...) or its id"
    );
    assert!(matches!(jazmin::issue_unlock_token(&path, &owner, "bob", None), Err(Error::Key(_))));
    // An id is 16 digits: fewer are taken for a key, which they are not.
    assert!(matches!(jazmin::issue_unlock_token(&path, &owner, &bob_id[..15], None), Err(Error::Key(_))));
    assert!(matches!(jazmin::access_key_of(&path, &owner, ""), Err(Error::Key(_))));

    // The key an id names.
    assert_eq!(jazmin::access_key_id(&test_key("bob")).unwrap(), bob_id);
    assert_eq!(jazmin::access_key_of(&path, &owner, &bob_id).unwrap(), test_key("bob"));
    assert_eq!(jazmin::access_key_of(&path, &owner, &test_key("sally")).unwrap(), test_key("sally"));
    assert_eq!(
        refused(jazmin::access_key_of(&path, &owner, &stranger)),
        format!("Key {stranger_id} has no grant in this file")
    );
    assert!(matches!(jazmin::access_key_id(&owner), Err(Error::Validation(_))));

    // Only the owner key: another key is refused, an access key and a file that is not shared have no such list.
    let tokens = "Unlock tokens exist only for access-controlled files, and need the owner key";
    let keys = "Access keys are listed only in access-controlled files, and only for the owner key";
    assert!(matches!(
        jazmin::list_unlock_tokens(&path, &jazmin::generate_key().unwrap()),
        Err(Error::Key(_))
    ));
    assert_eq!(refused(jazmin::list_unlock_tokens(&path, &test_key("sally")).map(|_| String::new())), tokens);
    assert_eq!(refused(jazmin::issue_unlock_token(&path, &test_key("sally"), &bob_id, None)), tokens);
    assert_eq!(refused(jazmin::access_key_of(&path, &test_key("sally"), &bob_id)), keys);
    let own = folder.0.join("own.jzm");
    let options = WriteOptions {
        key: Some(owner.clone()),
        ..WriteOptions::default()
    };
    std::fs::write(
        &own,
        Writer::new(Vec::new(), vec![column("id", Type::Int)], &options).unwrap().finish().unwrap(),
    )
    .unwrap();
    assert_eq!(refused(jazmin::list_unlock_tokens(&own, &owner).map(|_| String::new())), tokens);
    assert_eq!(refused(jazmin::access_key_of(&own, &owner, &bob_id)), keys);
    // Asking changes nothing, and leaves no file beside it.
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(folder.names(), ["own.jzm", "wards.jzm"]);

    // The tokens are the same after an update, and new after the owner key is changed: what is listed is what opens.
    grant_access(
        &path,
        &owner,
        &test_key("sally"),
        &GrantChange {
            rows: Some(named(&["B"])),
            ..GrantChange::default()
        },
    )
    .unwrap();
    assert_eq!(jazmin::issue_unlock_token(&path, &owner, &bob_id, None).unwrap(), bobs);
    let rotated = rotate_owner_key(&path, &owner, None).unwrap();
    let listed = jazmin::list_unlock_tokens(&path, &rotated.owner_key).unwrap();
    let new_bob = &rotated.access_keys[0];
    assert_eq!(listed[0].token, new_bob.unlock_token.clone().unwrap());
    assert_eq!(listed[0].key_id, jazmin::access_key_id(&new_bob.key).unwrap());
    assert_eq!(ids_with(&path, &new_bob.key, Some(&listed[0].token)), [1]);
}

/// The unlock tokens of a file's online locks (spec 6.8.1), for the owner key.
#[test]
fn the_owner_lists_and_issues_the_unlock_tokens_of_online_locks() {
    let folder = Folder::new();
    let path = folder.0.join("locked.jzm");
    let (vault, both) = (jazmin::generate_file_unlock_token().unwrap(), jazmin::generate_file_unlock_token().unwrap());
    let locks = vec![
        FileLock {
            unlock_token: Some(vault.clone()),
            ..FileLock::new("vault")
        },
        FileLock {
            password: Some("open the cards".into()),
            iterations: 1000,
            ..FileLock::new("cards")
        },
        FileLock {
            password: Some("open both".into()),
            iterations: 1000,
            unlock_token: Some(both.clone()),
            key_service: Some("https://keys.example/locks".into()),
            ..FileLock::new("both")
        },
    ];
    let options = WriteOptions {
        key: Some(test_key("key")),
        locks,
        access: Some(Access {
            grants: vec![Grant {
                key: test_key("bob"),
                ..Grant::default()
            }],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    std::fs::write(
        &path,
        Writer::new(Vec::new(), vec![column("id", Type::Int)], &options).unwrap().finish().unwrap(),
    )
    .unwrap();
    let owner = test_key("key");

    // Those a token opens, by id.
    let listed = jazmin::list_file_unlock_tokens(&path, &owner).unwrap();
    let said: Vec<_> = listed
        .iter()
        .map(|one| (one.lock_id.as_str(), one.kind, one.key_service.as_deref(), one.token.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("both", LockKind::Both, Some("https://keys.example/locks"), both.as_str()),
            ("vault", LockKind::Online, None, vault.as_str())
        ]
    );
    assert!(!format!("{listed:?}").contains("jzf1-"), "tokens are not printed");
    assert_eq!(jazmin::issue_file_unlock_token(&path, &owner, "vault").unwrap(), vault);
    assert_eq!(jazmin::issue_file_unlock_token(&path, &owner, "both").unwrap(), both);
    let refused = |result: Result<String, Error>| match result {
        Err(Error::Validation(message)) => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refused(jazmin::issue_file_unlock_token(&path, &owner, "cards")),
        "Lock 'cards' is a password lock: it has no unlock token"
    );
    assert_eq!(refused(jazmin::issue_file_unlock_token(&path, &owner, "none")), "No lock 'none' in this file");
    let need = "File unlock tokens exist only for access-controlled files, and need the owner key";
    assert_eq!(refused(jazmin::issue_file_unlock_token(&path, &test_key("bob"), "vault")), need);
    assert_eq!(refused(jazmin::list_file_unlock_tokens(&path, &test_key("bob")).map(|_| String::new())), need);
    assert!(matches!(
        jazmin::list_file_unlock_tokens(&path, &jazmin::generate_key().unwrap()),
        Err(Error::Key(_))
    ));
    // A shared file with no locks has none to list.
    let plain = folder.0.join("wards.jzm");
    wards(&plain, Vec::new());
    assert!(jazmin::list_file_unlock_tokens(&plain, &owner).unwrap().is_empty());
    assert_eq!(
        refused(jazmin::issue_file_unlock_token(&plain, &owner, "vault")),
        "No lock 'vault' in this file"
    );
}

/// What a file says of itself to anyone, with no key: its id and what it uses.
#[test]
fn a_file_is_inspected_with_no_key() {
    let folder = Folder::new();
    let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let said = |path: &Path| {
        let info = jazmin::inspect(path).unwrap();
        assert_eq!(info.file_id, hex(&std::fs::read(path).unwrap()[8..24]));
        assert_eq!(info.version, "1.0");
        (info.encrypted, info.password_protected, info.access_controlled, info.appended)
    };
    assert_eq!(said(&folder.copy("js-plain.jzm")), (false, false, false, false));
    let shared = folder.0.join("wards.jzm");
    wards(&shared, Vec::new());
    assert_eq!(said(&shared), (true, false, true, false));
    let more = Append {
        insert: vec![vec![Value::Int(4), Value::String("A".into()), Value::Null]],
        key: Some(test_key("key")),
        ..Append::default()
    };
    append(&shared, &more).unwrap();
    assert_eq!(said(&shared), (true, false, true, true));
    let worded = folder.0.join("worded.jzm");
    let options = WriteOptions {
        password: Some("correct horse".into()),
        kdf_iterations: 1000,
        ..WriteOptions::default()
    };
    std::fs::write(
        &worded,
        Writer::new(Vec::new(), vec![column("id", Type::Int)], &options).unwrap().finish().unwrap(),
    )
    .unwrap();
    assert_eq!(said(&worded), (true, true, false, false));

    let format = |path: &Path| match jazmin::inspect(path) {
        Err(Error::Format(message)) => message,
        other => panic!("{other:?}"),
    };
    let other = folder.0.join("other.txt");
    std::fs::write(&other, vec![b'x'; 200]).unwrap();
    assert_eq!(format(&other), "Not a JAZMIN file (bad magic)");
    std::fs::write(&other, b"JZM1 and no more").unwrap();
    assert_eq!(format(&other), "Not a JAZMIN file (bad magic)");
    let mut draft = vec![0u8; 64];
    draft[..4].copy_from_slice(b"JZMN");
    std::fs::write(&other, draft).unwrap();
    assert_eq!(
        format(&other),
        "This file uses a pre-release JAZMIN draft format. Write it again from its source data."
    );
    assert!(matches!(jazmin::inspect(folder.0.join("none.jzm")), Err(Error::Io(_))));
}
