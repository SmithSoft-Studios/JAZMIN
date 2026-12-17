//! Updates (spec 11.1): a file's rows and metadata changed, written again in its place, as the JavaScript and .NET
//! libraries change them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jazmin::{update, Column, Error, Json, OpenOptions, Query, Reader, TableChanges, Type, Update, Updated, Updating, Value, WriteOptions, Writer};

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
    for (name, said) in [
        ("js-access.jzm", "shared with access keys"),
        ("js-files-key.jzm", "stored files"),
        ("js-shapes-key.jzm", "saved export shapes"),
    ] {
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
    assert_eq!(folder.names(), ["js-access.jzm", "js-files-key.jzm", "js-shapes-key.jzm", "js-tables.jzm"]);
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
