//! Updates (spec 11.1): a file's rows and metadata changed, written again in its place, as the JavaScript and .NET
//! libraries change them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jazmin::{
    update, Access, AccessState, Column, Error, Grant, Granted, Json, OpenOptions, Query, Reader, TableChanges, Type, Update, Updated, Updating, Value,
    WriteOptions, Writer,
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
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    let owner = match member(&keys, "key") {
        Some(Json::String(text)) => text.clone(),
        _ => panic!(),
    };
    for (name, said) in [("js-locks-access.jzm", "file-locks"), ("js-masks-access.jzm", "file-locks")] {
        let path = folder.copy(name);
        let bytes = std::fs::read(&path).unwrap();
        match update(
            &path,
            &Update {
                key: Some(owner.clone()),
                ..Update::default()
            },
        ) {
            Err(Error::Unsupported(message)) => assert!(message.contains(said), "{name}: {message}"),
            other => panic!("{name}: {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
    }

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
        update(&path, &Update { key: Some(owner.clone()), password: Some("x".into()), ..Update::default() }),
        Err(Error::Validation(message)) if message.contains("not both")
    ));
    assert_eq!(folder.names(), ["js-locks-access.jzm", "js-masks-access.jzm", "js-tables.jzm"]);
}

/// In a sorted table, rows whose sort columns `set` changes move to their new place; more than the core holds are
/// refused, and the file is left as it was.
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
    let bytes = std::fs::read(&path).unwrap();
    match update(
        &path,
        &Update {
            tables: vec![(String::new(), set("{}", 0))],
            ..Update::default()
        },
    ) {
        Err(Error::Unsupported(message)) => assert!(message.contains("30000 rows"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read(&path).unwrap(), bytes);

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
