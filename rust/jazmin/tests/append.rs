//! Appends (spec 11.2): rows added after a file's last trailer, rows deleted and upserted, as the JavaScript and .NET
//! libraries append them; the file before it unchanged but for its flags.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jazmin::{
    append, generate_access_key, generate_unlock_token, write_changes, Access, AccessState, AddFile, Append, Appended, Appending, Changes, Column, ColumnGroup,
    EditLimit, Error, FileContent, Grant, Granted, Json, OpenOptions, Query, Reader, SaveShape, StoreFile, Type, Value, WriteOptions, WriteTable, Writer,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
}

/// A folder of its own for each test, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("jazmin-append-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn copy(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::copy(fixture(name), &path).unwrap();
        path
    }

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

fn filter(text: &str) -> Option<Json> {
    Some(Json::parse(text).unwrap())
}

fn rows(path: &Path, table: Option<&str>, options: &OpenOptions, filter: Option<Json>) -> Vec<Vec<Value>> {
    let reader = Reader::open_path_with(path, options).unwrap();
    reader.verify().unwrap();
    let table = reader.table(table).unwrap();
    table.rows(&Query { filter, ..Query::default() }).unwrap().rows
}

fn int(value: &Value) -> i64 {
    match value {
        Value::Int(i) => *i,
        other => panic!("not an int: {other:?}"),
    }
}

fn ids(rows: &[Vec<Value>]) -> Vec<i64> {
    rows.iter().map(|row| int(&row[0])).collect()
}

/// The dataset's columns, rows, indexes and metadata, as `js-plain.jzm` has them.
fn dataset() -> (Vec<Column>, Vec<Vec<Value>>, WriteOptions) {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let options = WriteOptions {
        chunk_rows: 64,
        metadata: Some(source.metadata().clone()),
        indexes: table.indexes(),
        ..WriteOptions::default()
    };
    (table.columns().to_vec(), table.rows(&Query::default()).unwrap().rows, options)
}

fn write(path: &Path, columns: &[Column], rows: &[Vec<Value>], options: &WriteOptions) {
    let mut writer = Writer::new(std::fs::File::create(path).unwrap(), columns.to_vec(), options).unwrap();
    for row in rows {
        writer.write_row(row.clone()).unwrap();
    }
    writer.finish().unwrap();
}

/// Filters that the indexes of the dataset answer, and some that read chunks.
const FILTERS: [&str; 7] = [
    r#"{"country": "NA"}"#,
    r#"{"name": {"contains": "son 49"}}"#,
    r#"{"id": {"gte": 395, "lt": 405}}"#,
    r#"{"id": 450}"#,
    r#"{"id": 5}"#,
    r#"{"country": {"in": ["ZW", "BW"]}, "id": {"gt": 380}}"#,
    r#"{"active": true}"#,
];

/// `spec/fixtures/rust-appended.jzm`: 400 rows of the dataset written, the last 100 appended and the rows with an id
/// under 10 deleted, as `js-appended.jzm` was made. The JavaScript and .NET libraries read it in their own tests.
/// `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_appended_fixture_is_the_one_the_other_libraries_make() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("appended.jzm");
    write(&path, &columns, &all[..400], &options);
    let done = append(
        &path,
        &Append {
            insert: all[400..].to_vec(),
            delete: filter(r#"{"id": {"lt": 10}}"#),
            chunk_rows: Some(64),
            ..Append::default()
        },
    )
    .unwrap();
    assert_eq!(
        done,
        Appended {
            row_count: 490,
            inserted: 100,
            updated: 0,
            deleted: 10,
            append_count: 1,
            deleted_row_count: 10,
            expired_grants_removed: 0,
        }
    );
    assert_eq!(folder.names(), ["appended.jzm"], "no lock file is left");
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("rust-appended.jzm")).unwrap();
    }
    let theirs = fixture("js-appended.jzm");
    for given in [&path, &fixture("rust-appended.jzm"), &theirs] {
        let reader = Reader::open_path(given).unwrap();
        let table = reader.table(None).unwrap();
        assert_eq!(table.row_count(), 490);
        assert_eq!(table.indexes(), options.indexes);
        assert_eq!(reader.metadata(), options.metadata.as_ref().unwrap());
        assert_eq!(rows(given, None, &OpenOptions::default(), None), all[10..].to_vec(), "{}", given.display());
        for text in FILTERS {
            assert_eq!(
                rows(given, None, &OpenOptions::default(), filter(text)),
                rows(&theirs, None, &OpenOptions::default(), filter(text)),
                "{text} in {}",
                given.display()
            );
        }
        assert!(table.get(5).is_err(), "a deleted row is not given");
        assert_eq!(int(&table.get(450).unwrap()[0]), 450);
    }
}

/// The appends of the other libraries go on: their segments, index segments and deleted rows are continued.
#[test]
fn the_core_appends_to_files_the_other_libraries_appended_to() {
    let (_, all, _) = dataset();
    let folder = Folder::new();
    for name in ["js-appended.jzm", "dotnet-appended.jzm"] {
        let path = folder.copy(name);
        let mut added = all[0].clone();
        added[0] = Value::Int(9000);
        added[1] = Value::String("Appended by the core".into());
        let done = append(
            &path,
            &Append {
                insert: vec![added.clone()],
                delete: filter(r#"{"id": {"lt": 20}}"#),
                ..Append::default()
            },
        )
        .unwrap();
        assert_eq!(
            (done.row_count, done.inserted, done.deleted, done.append_count, done.deleted_row_count),
            (481, 1, 10, 2, 20),
            "{name}"
        );
        let mut expected = all[20..].to_vec();
        expected.push(added);
        assert_eq!(rows(&path, None, &OpenOptions::default(), None), expected, "{name}");
        assert_eq!(
            ids(&rows(&path, None, &OpenOptions::default(), filter(r#"{"name": {"contains": "by the core"}}"#))),
            [9000],
            "{name}"
        );
        assert_eq!(
            ids(&rows(&path, None, &OpenOptions::default(), filter(r#"{"id": {"gte": 398, "lt": 402}}"#))),
            [398, 399, 400, 401],
            "{name}"
        );
    }
}

#[test]
fn appends_go_on_after_appends() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("people.jzm");
    write(&path, &columns, &all[..300], &options);
    let before = std::fs::read(&path).unwrap();
    let insert = |range: std::ops::Range<usize>| Append {
        insert: all[range].to_vec(),
        chunk_rows: Some(50),
        ..Append::default()
    };
    let first = append(&path, &insert(300..350)).unwrap();
    assert_eq!((first.row_count, first.append_count), (350, 1));
    let after = std::fs::read(&path).unwrap();
    assert_eq!(after[..4], before[..4]);
    assert_eq!(after[4] & 8, 8, "the APPENDED flag");
    assert_eq!(
        after[5..before.len() - 44],
        before[5..before.len() - 44],
        "nothing before the old trailer changes but the flags"
    );

    // An upserted row takes its key's place: the old row is deleted, the new one comes after the others. Of two with
    // one key, the last.
    let mut changed = all[20].clone();
    changed[1] = Value::String("Changed".into());
    let mut last = all[20].clone();
    last[1] = Value::String("Changed again".into());
    let second = append(
        &path,
        &Append {
            upsert: vec![changed, all[400].clone(), last],
            key_columns: vec!["id".into()],
            delete: filter(r#"{"id": {"in": [3, 4, 320]}}"#),
            ..Append::default()
        },
    )
    .unwrap();
    assert_eq!(
        second,
        Appended {
            row_count: 348,
            inserted: 1,
            updated: 1,
            deleted: 3,
            append_count: 2,
            deleted_row_count: 4,
            expired_grants_removed: 0,
        }
    );
    let third = append(&path, &insert(350..400)).unwrap();
    assert_eq!((third.row_count, third.append_count, third.deleted_row_count), (398, 3, 4));

    let read = rows(&path, None, &OpenOptions::default(), None);
    let mut expected: Vec<i64> = (0..350).filter(|id| ![3, 4, 20, 320].contains(id)).collect();
    expected.extend([400, 20]);
    expected.extend(350..400);
    assert_eq!(ids(&read), expected);
    assert_eq!(
        read[ids(&read).iter().position(|id| *id == 20).unwrap()][1],
        Value::String("Changed again".into())
    );
    // The indexes of every append are read together (spec 8.3).
    for text in [
        r#"{"id": 20}"#,
        r#"{"name": {"contains": "Changed"}}"#,
        r#"{"country": "NA"}"#,
        r#"{"id": {"gte": 340, "lt": 360}}"#,
    ] {
        let found = ids(&rows(&path, None, &OpenOptions::default(), filter(text)));
        let filter = jazmin_filter(text);
        let wanted: Vec<i64> = read.iter().filter(|row| filter(row)).map(|row| int(&row[0])).collect();
        assert_eq!(found, wanted, "{text}");
    }
    assert_eq!(folder.names(), ["people.jzm"]);
}

/// What a test filter selects, worked out by hand.
fn jazmin_filter(text: &str) -> impl Fn(&Vec<Value>) -> bool {
    let text = text.to_owned();
    move |row: &Vec<Value>| {
        let id = int(&row[0]);
        match text.as_str() {
            r#"{"id": 20}"# => id == 20,
            r#"{"name": {"contains": "Changed"}}"# => matches!(&row[1], Value::String(name) if name.contains("Changed")),
            r#"{"country": "NA"}"# => row[2] == Value::String("NA".into()),
            r#"{"id": {"gte": 340, "lt": 360}}"# => (340..360).contains(&id),
            other => panic!("{other}"),
        }
    }
}

#[test]
fn an_encrypted_file_takes_rows_sealed_with_its_own_keys() {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    let secret = |name: &str| keys.get(name).and_then(Json::as_str).unwrap().to_owned();
    let folder = Folder::new();
    for (name, open, given) in [
        (
            "js-key.jzm",
            OpenOptions::key(secret("key")),
            Append {
                key: Some(secret("key")),
                ..Append::default()
            },
        ),
        (
            "js-password.jzm",
            OpenOptions::password(secret("password")),
            Append {
                password: Some(secret("password")),
                ..Append::default()
            },
        ),
    ] {
        let path = folder.copy(name);
        let before = rows(&path, None, &open, None);
        let mut row = before[7].clone();
        row[0] = Value::Int(7000);
        let done = append(
            &path,
            &Append {
                insert: vec![row.clone()],
                delete: filter(r#"{"id": {"lt": 5}}"#),
                ..given
            },
        )
        .unwrap();
        assert_eq!((done.row_count, done.inserted, done.deleted), (496, 1, 5), "{name}");
        let after = rows(&path, None, &open, None);
        assert_eq!(after[..495], before[5..], "{name}");
        assert_eq!(after[495], row, "{name}");
        assert!(matches!(Reader::open_path(&path), Err(Error::Key(_))), "{name}: still encrypted");
        let text = std::fs::read(&path).unwrap();
        assert!(!text.windows(9).any(|w| w == b"Person 7 "), "{name}: no row is stored as it is");
    }
}

fn sorted_file(folder: &Folder) -> PathBuf {
    let path = folder.0.join("sorted.jzm");
    let column = |name: &str, column_type, nullable| Column {
        name: name.into(),
        column_type,
        nullable,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    let columns = vec![column("id", Type::Int, false), column("name", Type::String, true)];
    let options = WriteOptions {
        sorted_by: vec!["id".into()],
        chunk_rows: 2,
        ..WriteOptions::default()
    };
    let rows: Vec<Vec<Value>> = [10, 20, 30].iter().map(|id| vec![Value::Int(*id), Value::String(format!("p{id}"))]).collect();
    write(&path, &columns, &rows, &options);
    path
}

fn row(id: i64, name: &str) -> Vec<Value> {
    vec![Value::Int(id), Value::String(name.into())]
}

#[test]
fn a_sorted_table_takes_rows_at_or_after_its_last() {
    let folder = Folder::new();
    let path = sorted_file(&folder);
    // The rows are put in the order: those given out of it are fine, if none comes before the last row.
    let done = append(
        &path,
        &Append {
            insert: vec![row(50, "b"), row(30, "a"), row(40, "c")],
            ..Append::default()
        },
    )
    .unwrap();
    assert_eq!(done.row_count, 6);
    let names: Vec<Value> = rows(&path, None, &OpenOptions::default(), None).into_iter().map(|row| row[1].clone()).collect();
    assert_eq!(names, ["p10", "p20", "p30", "a", "c", "b"].map(|name| Value::String(name.into())));
    // Even a deleted last row bounds the order (spec 11.2).
    append(
        &path,
        &Append {
            delete: filter(r#"{"id": 50}"#),
            ..Append::default()
        },
    )
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    match append(
        &path,
        &Append {
            insert: vec![row(45, "before the last")],
            ..Append::default()
        },
    ) {
        Err(Error::Validation(message)) => assert!(message.contains("must sort at or after"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read(&path).unwrap(), before, "the file is as it was");
    assert_eq!(folder.names(), ["sorted.jzm"]);
    let reader = Reader::open_path(&path).unwrap();
    assert_eq!(reader.table(None).unwrap().sorted_by(), ["id"]);
}

#[test]
fn an_append_that_did_not_finish_is_cut_off_by_the_next() {
    let folder = Folder::new();
    let path = sorted_file(&folder);
    append(
        &path,
        &Append {
            insert: vec![row(40, "d")],
            ..Append::default()
        },
    )
    .unwrap();
    let whole = std::fs::read(&path).unwrap();
    // A writer stopped after writing some sections, and before its trailer.
    let mut broken = whole.clone();
    broken.extend_from_slice(&[7; 300]);
    std::fs::write(&path, &broken).unwrap();
    let reader = Reader::open_path(&path).unwrap();
    assert_eq!(
        ids(&reader.table(None).unwrap().rows(&Query::default()).unwrap().rows),
        [10, 20, 30, 40],
        "the last version is read"
    );
    assert!(reader.verify().is_err(), "the whole-file check says the file ends in an unfinished append");
    drop(reader);
    append(
        &path,
        &Append {
            insert: vec![row(60, "e")],
            ..Append::default()
        },
    )
    .unwrap();
    let after = std::fs::read(&path).unwrap();
    assert_eq!(after[..whole.len()], whole[..], "the bytes after the version are gone");
    assert_eq!(ids(&rows(&path, None, &OpenOptions::default(), None)), [10, 20, 30, 40, 60]);
}

#[test]
fn what_cannot_be_appended_is_refused_and_the_file_stays() {
    let folder = Folder::new();
    let path = sorted_file(&folder);
    let before = std::fs::read(&path).unwrap();
    let refused = |given: Append| {
        let result = append(&path, &given);
        assert_eq!(std::fs::read(&path).unwrap(), before, "{given:?}");
        result
    };
    assert!(
        matches!(refused(Append { insert: vec![vec![Value::Int(1)]], ..Append::default() }), Err(Error::Validation(m)) if m.contains("1 values and the table 2"))
    );
    assert!(matches!(
        refused(Append {
            insert: vec![row(99, "x"), vec![Value::String("1".into()), Value::Null]],
            ..Append::default()
        }),
        Err(Error::Validation(_))
    ));
    assert!(matches!(refused(Append { upsert: vec![row(99, "x")], ..Append::default() }), Err(Error::Validation(m)) if m.contains("key_columns")));
    assert!(
        matches!(refused(Append { upsert: vec![row(99, "x")], key_columns: vec!["age".into()], ..Append::default() }), Err(Error::Validation(m)) if m.contains("unknown column 'age'"))
    );
    assert!(matches!(
        refused(Append {
            delete: filter(r#"{"age": 1}"#),
            ..Append::default()
        }),
        Err(Error::Validation(_))
    ));
    assert!(matches!(
        refused(Append {
            table: Some("other".into()),
            ..Append::default()
        }),
        Err(Error::Validation(_))
    ));
    assert!(matches!(
        refused(Append {
            metadata: filter("[1]"),
            ..Append::default()
        }),
        Err(Error::Validation(_))
    ));
    assert!(matches!(
        refused(Append {
            key: Some("jzk1-x".into()),
            password: Some("x".into()),
            ..Append::default()
        }),
        Err(Error::Validation(_))
    ));
    // Refused once the file was changed: the APPENDED flag, set first, is taken off again.
    assert!(
        matches!(refused(Append { insert: vec![row(5, "before the first")], ..Append::default() }), Err(Error::Validation(m)) if m.contains("must sort at or after"))
    );
    // Another writer at work: its lock stays.
    let lock = folder.0.join("sorted.jzm.lock");
    std::fs::write(&lock, b"").unwrap();
    match refused(Append {
        insert: vec![row(99, "x")],
        ..Append::default()
    }) {
        Err(Error::Io(error)) => assert!(error.to_string().contains("Another writer"), "{error}"),
        other => panic!("{other:?}"),
    }
    assert!(lock.exists());
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(folder.names(), ["sorted.jzm"]);

    // A shared file takes appends from its owner only.
    let shared = folder.copy("js-access.jzm");
    let bytes = std::fs::read(&shared).unwrap();
    let given = Append {
        key: Some(test_key("bob")),
        insert: Vec::new(),
        ..Append::default()
    };
    assert!(matches!(append(&shared, &given), Err(Error::Key(m)) if m == "Only the file owner's master key can modify this file"));
    assert_eq!(std::fs::read(&shared).unwrap(), bytes);
}

#[test]
fn one_table_of_several_is_appended_to() {
    let folder = Folder::new();
    let path = folder.copy("js-tables.jzm");
    let people = rows(&path, Some("people"), &OpenOptions::default(), None);
    let countries = rows(&path, Some("countries"), &OpenOptions::default(), None);
    let mut added = countries[0].clone();
    added[0] = Value::String("ZZ".into());
    let done = append(
        &path,
        &Append {
            table: Some("countries".into()),
            insert: vec![added.clone()],
            delete: filter(r#"{"country": "NA"}"#),
            metadata: filter(r#"{"appended": true}"#),
            ..Append::default()
        },
    )
    .unwrap();
    assert_eq!((done.row_count, done.inserted, done.deleted), (countries.len() as u64, 1, 1));
    assert_eq!(rows(&path, Some("people"), &OpenOptions::default(), None), people);
    let mut expected: Vec<Vec<Value>> = countries.into_iter().filter(|row| row[0] != Value::String("NA".into())).collect();
    expected.push(added);
    assert_eq!(rows(&path, Some("countries"), &OpenOptions::default(), None), expected);
    let reader = Reader::open_path(&path).unwrap();
    assert_eq!(reader.metadata().get("appended"), Some(&Json::Bool(true)));
    assert_eq!(reader.tables(), ["people", "countries"]);
}

/// In two steps the columns are known before the rows are given; the lock is held between, and given back when the
/// append is dropped without being applied.
#[test]
fn in_two_steps_the_file_is_held_between() {
    let folder = Folder::new();
    let path = sorted_file(&folder);
    let before = std::fs::read(&path).unwrap();
    let opened = Appending::open(&path, None, None).unwrap();
    let names: Vec<String> = opened
        .reader()
        .table(None)
        .unwrap()
        .columns()
        .iter()
        .map(|column| column.name.clone())
        .collect();
    assert_eq!(names, ["id", "name"]);
    assert!(matches!(append(&path, &Append::default()), Err(Error::Io(e)) if e.to_string().contains("Another writer")));
    drop(opened);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(folder.names(), ["sorted.jzm"]);
    let opened = Appending::open(&path, None, None).unwrap();
    let done = opened
        .apply(&Append {
            insert: vec![row(40, "d")],
            ..Append::default()
        })
        .unwrap();
    assert_eq!((done.row_count, done.inserted), (4, 1));
    assert_eq!(folder.names(), ["sorted.jzm"]);
}

fn test_key(name: &str) -> String {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    keys.get(name).and_then(Json::as_str).unwrap().to_owned()
}

/// Opened with a key, keeping no record of a key's use.
fn keyed(name: &str) -> OpenOptions {
    OpenOptions {
        access_state: AccessState::Off,
        ..OpenOptions::key(test_key(name))
    }
}

/// What a key reads of a shared file: every row it sees, in order.
fn seen(path: &Path, name: &str, filter: Option<Json>) -> Vec<Vec<Value>> {
    let reader = Reader::open_path_with(path, &keyed(name)).unwrap();
    let table = reader.table(None).unwrap();
    table.rows(&Query { filter, ..Query::default() }).unwrap().rows
}

/// The shared dataset's settings and grants, as `js-access.jzm` has them: Bob's, Sally's, Carol's (an online key, with
/// the made-up unlock token of `rust-access.jzm`) and Erin's, which expires when the test says.
fn shared_options(options: &WriteOptions, erin_expires: i64) -> WriteOptions {
    let grant = |name: &str, label: &str, rows: Granted, columns: Granted| Grant {
        key: test_key(name),
        rows,
        columns,
        label: Some(label.into()),
        ..Grant::default()
    };
    let named = |names: &[&str]| Granted::Named(names.iter().map(|name| (*name).to_owned()).collect());
    WriteOptions {
        key: Some(test_key("key")),
        access: Some(Access {
            partition_by: Some("country".into()),
            column_groups: vec![ColumnGroup {
                name: "pii".into(),
                columns: vec!["balance".into(), "blob".into()],
            }],
            grants: vec![
                grant("bob", "Bob", named(&["ZA"]), named(&["*"])),
                grant("sally", "Sally", named(&["BW", "NA"]), Granted::All),
                Grant {
                    expires: Some(FIXTURE_EXPIRY),
                    unlock_token: Some(CAROL_TOKEN.into()),
                    ..grant("carol", "Carol", Granted::All, named(&["*"]))
                },
                Grant {
                    expires: Some(erin_expires),
                    ..grant("erin", "Erin", Granted::All, named(&["*"]))
                },
            ],
            masks: Vec::new(),
        }),
        ..options.clone()
    }
}

/// When the keys of Carol and Erin expire in the fixtures: 2099-01-01T00:00:00.000Z.
const FIXTURE_EXPIRY: i64 = 4_070_908_800_000;

/// The unlock token of Carol's key in `rust-access.jzm` (tests/writer.rs): made up and published on purpose.
const CAROL_TOKEN: &str = "jzu1-OM_mTEK-T4K7sleSKAlfMWdve9iPzyVqsbgkA7oWNL5MPGvZ";

/// `spec/fixtures/rust-appended-access.jzm`: the shared dataset's first 400 rows written, the last 100 appended by
/// the owner and the rows with an id under 10 deleted, as `js-appended-access.jzm` was made. Each key reads of it what
/// it reads of the JavaScript library's; the JavaScript and .NET libraries read it in their own tests.
#[test]
fn the_owner_appends_to_a_shared_file() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("appended-access.jzm");
    write(&path, &columns, &all[..400], &shared_options(&options, FIXTURE_EXPIRY));
    let before = std::fs::read(&path).unwrap();
    let done = append(
        &path,
        &Append {
            insert: all[400..].to_vec(),
            delete: filter(r#"{"id": {"lt": 10}}"#),
            chunk_rows: Some(64),
            key: Some(test_key("key")),
            ..Append::default()
        },
    )
    .unwrap();
    assert_eq!((done.row_count, done.inserted, done.deleted, done.append_count), (490, 100, 10, 1));
    assert_eq!(folder.names(), ["appended-access.jzm"], "no lock file is left");
    let after = std::fs::read(&path).unwrap();
    assert_eq!(after[..4], before[..4]);
    assert_eq!(after[5..before.len()], before[5..], "the file before it is unchanged but for its flags");
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("rust-appended-access.jzm")).unwrap();
    }
    let theirs = fixture("js-appended-access.jzm");
    let owner = Reader::open_path_with(&path, &keyed("key")).unwrap();
    owner.verify().unwrap();
    assert_eq!(owner.table(None).unwrap().indexes(), options.indexes);
    for name in ["key", "bob", "sally", "erin"] {
        assert_eq!(seen(&path, name, None), seen(&theirs, name, None), "{name}");
        for text in FILTERS {
            assert_eq!(ids(&seen(&path, name, filter(text))), ids(&seen(&theirs, name, filter(text))), "{name}: {text}");
        }
    }
    assert_eq!(sorted_ids(&seen(&path, "key", None)), sorted_ids(&all[10..]));
    // A second append goes on from the first: its segments are numbered after them.
    append(
        &path,
        &Append {
            insert: vec![all[499].clone()],
            delete: filter(r#"{"id": {"in": [10, 450]}}"#),
            key: Some(test_key("key")),
            ..Append::default()
        },
    )
    .unwrap();
    let owner = Reader::open_path_with(&path, &keyed("key")).unwrap();
    owner.verify().unwrap();
    let mut expected: Vec<i64> = ids(&all[11..]).into_iter().filter(|id| *id != 450).collect();
    expected.push(int(&all[499][0]));
    expected.sort_unstable();
    assert_eq!(sorted_ids(&seen(&path, "key", None)), expected);
    let last = Json::parse(&format!(r#"{{"id": {}}}"#, int(&all[499][0]))).unwrap();
    assert_eq!(seen(&path, "key", Some(last)).len(), 2, "the index finds both rows");
}

/// Sorted ids: the owner of a shared file reads rows partition by partition.
fn sorted_ids(rows: &[Vec<Value>]) -> Vec<i64> {
    let mut ids = ids(rows);
    ids.sort_unstable();
    ids
}

/// The other libraries' shared appends go on: their segments, deltas and owner catalogs. A copy of row 105 (in
/// partition ZA of one, in its own partition in the other) is added and row 420 deleted; each key sees what it saw,
/// but row 420, and the copy if it saw row 105.
#[test]
fn the_owner_appends_to_shared_files_the_other_libraries_appended_to() {
    let folder = Folder::new();
    for name in [
        "js-appended-access.jzm",
        "dotnet-appended-access.jzm",
        "js-many-partitions-access.jzm",
        "dotnet-many-partitions-access.jzm",
    ] {
        let path = folder.copy(name);
        let keys = ["key", "bob", "sally"];
        let before: Vec<Vec<Vec<Value>>> = keys.iter().map(|key| seen(&path, key, None)).collect();
        let copy = before[0].iter().find(|row| int(&row[0]) == 105).unwrap().clone();
        append(
            &path,
            &Append {
                insert: vec![copy.clone()],
                delete: filter(r#"{"id": 420}"#),
                key: Some(test_key("key")),
                ..Append::default()
            },
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        Reader::open_path_with(&path, &keyed("key"))
            .unwrap()
            .verify()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        for (key, saw) in keys.iter().zip(&before) {
            let mut expected: Vec<i64> = ids(saw).into_iter().filter(|id| *id != 420).collect();
            if expected.contains(&105) {
                expected.push(105);
            }
            expected.sort_unstable();
            assert_eq!(sorted_ids(&seen(&path, key, None)), expected, "{name}: {key}");
        }
        assert_eq!(
            seen(&path, "key", filter(r#"{"id": 105}"#)),
            [copy.clone(), copy.clone()],
            "{name}: the index finds both"
        );
        assert!(seen(&path, "key", filter(r#"{"id": 420}"#)).is_empty(), "{name}");
    }
}

/// Where the trailer says the key-slot list is (spec 4.2): another place when an append wrote the key slots again.
fn slots_at(path: &Path) -> u64 {
    let bytes = std::fs::read(path).unwrap();
    let trailer = &bytes[bytes.len() - 44..];
    u64::from_le_bytes(trailer[12..20].try_into().unwrap())
}

fn owned(insert: Vec<Vec<Value>>) -> Append {
    Append {
        insert,
        key: Some(test_key("key")),
        ..Append::default()
    }
}

#[test]
fn only_the_owner_appends_to_a_shared_file() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("shared.jzm");
    write(&path, &columns, &all[..400], &shared_options(&options, FIXTURE_EXPIRY));
    let before = std::fs::read(&path).unwrap();
    let given = Append {
        key: Some(test_key("bob")),
        ..owned(vec![all[0].clone()])
    };
    assert!(matches!(append(&path, &given), Err(Error::Key(message)) if message == "Only the file owner's master key can modify this file"));
    assert_eq!(std::fs::read(&path).unwrap(), before, "nothing was written");
    assert_eq!(folder.names(), ["shared.jzm"]);
}

/// Rows of a partition the file does not have (spec 11.2): the keys that are granted it get its secret, by name or
/// with every partition, and no other key does. In files of every writer, with a partition table and deltas too.
#[test]
fn a_new_partition_opens_for_the_keys_that_are_granted_it() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let country = columns.iter().position(|column| column.name == "country").unwrap();
    let row = |id: i64, place: &str| {
        let mut row = all[0].clone();
        row[0] = Value::Int(id);
        row[country] = Value::String(place.into());
        row
    };
    // Sally is granted XX by name, before the file has it.
    let ours = folder.0.join("ours.jzm");
    let mut given = shared_options(&options, FIXTURE_EXPIRY);
    given.access.as_mut().unwrap().grants[1].rows = Granted::Named(["BW", "NA", "XX"].map(str::to_owned).to_vec());
    write(&ours, &columns, &all[..400], &given);
    let mut files = vec![(ours, true)];
    for name in [
        "js-appended-access.jzm",
        "dotnet-appended-access.jzm",
        "js-many-partitions-access.jzm",
        "dotnet-many-partitions-access.jzm",
    ] {
        files.push((folder.copy(name), false));
    }
    for (path, sally) in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // The keys with every partition: the owner, and Erin where the file has her grant.
        let erin = Reader::open_path_with(&path, &keyed("erin")).is_ok();
        let keys: Vec<&str> = ["key", "bob", "sally", "erin"].into_iter().filter(|key| *key != "erin" || erin).collect();
        let before: Vec<Vec<i64>> = keys.iter().map(|key| sorted_ids(&seen(&path, key, None))).collect();
        let slots = slots_at(&path);
        append(&path, &owned(vec![row(9001, "XX")])).unwrap_or_else(|error| panic!("{name}: {error}"));
        let again = slots_at(&path);
        assert_ne!(again, slots, "{name}: the key slots are written again");
        // More rows of it: the key slots stay.
        append(&path, &owned(vec![row(9001, "XX")])).unwrap();
        assert_eq!(slots_at(&path), again, "{name}: the key slots stay");
        append(&path, &owned(vec![row(9003, "ZA")])).unwrap();
        // And another partition, the empty name among them.
        append(&path, &owned(vec![row(9004, ""), row(9005, "YY")])).unwrap();
        Reader::open_path_with(&path, &keyed("key"))
            .unwrap()
            .verify()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        for (key, before) in keys.iter().zip(before) {
            let added: &[i64] = match *key {
                // In the files of many partitions Sally is granted every one.
                "sally" if name.contains("many") => &[9001, 9001, 9003, 9004, 9005],
                "key" | "erin" => &[9001, 9001, 9003, 9004, 9005],
                "bob" if !name.contains("many") => &[9003],
                "sally" if sally => &[9001, 9001],
                _ => &[],
            };
            let mut expected = [&before[..], added].concat();
            expected.sort_unstable();
            assert!(sorted_ids(&seen(&path, key, None)) == expected, "{name}: {key}");
        }
        assert_eq!(ids(&seen(&path, "key", filter(r#"{"id": 9004}"#))), [9004], "{name}: by the index");
    }
}

/// The header lists at most 64 partitions, in the order of their ids; those an append adds above that go in a delta
/// (spec 11.2).
#[test]
fn partitions_are_added_to_the_header_up_to_its_limit() {
    let folder = Folder::new();
    let path = folder.0.join("partitions.jzm");
    let column = |name: &str, column_type: Type| Column {
        name: name.into(),
        column_type,
        nullable: true,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    let columns = [column("id", Type::Int), column("region", Type::Int)];
    let named = |names: &[&str]| Granted::Named(names.iter().map(|name| (*name).to_owned()).collect());
    let grant = |name: &str, rows: Granted| Grant {
        key: test_key(name),
        rows,
        ..Grant::default()
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        access: Some(Access {
            partition_by: Some("region".into()),
            grants: vec![grant("bob", named(&["61", "64", "66"])), grant("erin", Granted::All)],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let rows = |numbers: std::ops::RangeInclusive<i64>| numbers.map(|n| vec![Value::Int(n), Value::Int(n)]).collect::<Vec<_>>();
    write(&path, &columns, &rows(1..=60), &options);
    for (last, added) in [(62, 61..=62), (64, 63..=64), (65, 65..=65), (67, 66..=67)] {
        append(&path, &owned(rows(added))).unwrap();
        Reader::open_path_with(&path, &keyed("key")).unwrap().verify().unwrap();
        let every: Vec<i64> = (1..=last).collect();
        assert_eq!(sorted_ids(&seen(&path, "key", None)), every, "{last}");
        assert_eq!(sorted_ids(&seen(&path, "erin", None)), every, "{last}");
        let bobs: Vec<i64> = [61, 64, 66].into_iter().filter(|n| *n <= last).collect();
        assert_eq!(sorted_ids(&seen(&path, "bob", None)), bobs, "{last}");
    }
}

/// A shared file whose table had no rows has no partition yet: the first append gives it one, with or without a
/// partition column.
#[test]
fn the_first_rows_of_a_shared_file_can_be_appended() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    for partition_by in [Some("country".to_owned()), None] {
        let path = folder.0.join("empty.jzm");
        let mut given = shared_options(&options, FIXTURE_EXPIRY);
        let access = given.access.as_mut().unwrap();
        access.partition_by = partition_by.clone();
        if partition_by.is_none() {
            access.grants.iter_mut().for_each(|grant| grant.rows = Granted::All);
        }
        write(&path, &columns, &[], &given);
        append(&path, &owned(all[..50].to_vec())).unwrap();
        append(&path, &owned(all[50..60].to_vec())).unwrap();
        Reader::open_path_with(&path, &keyed("key")).unwrap().verify().unwrap();
        for key in ["key", "erin"] {
            assert_eq!(sorted_ids(&seen(&path, key, None)), ids(&all[..60]), "{partition_by:?}: {key}");
        }
        let bobs = seen(&path, "bob", None).len();
        assert!(
            if partition_by.is_some() { bobs < 60 && bobs > 0 } else { bobs == 60 },
            "{partition_by:?}: {bobs}"
        );
    }
}

/// A partition that another table of the file has is known to the keys already: the key slots stay.
#[test]
fn a_partition_of_another_table_takes_no_new_key_slots() {
    let folder = Folder::new();
    let path = folder.0.join("tables.jzm");
    let column = |name: &str, column_type: Type| Column {
        name: name.into(),
        column_type,
        nullable: true,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    let table = |name: &str| WriteTable {
        name: name.into(),
        columns: vec![column("id", Type::Int), column("region", Type::String)],
        partition_by: Some("region".into()),
        ..WriteTable::default()
    };
    let options = WriteOptions {
        key: Some(test_key("key")),
        access: Some(Access {
            grants: vec![Grant {
                key: test_key("bob"),
                rows: Granted::Named(vec!["north".into()]),
                ..Grant::default()
            }],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let row = |id: i64, region: &str| vec![Value::Int(id), Value::String(region.into())];
    let mut writer = Writer::with_tables(std::fs::File::create(&path).unwrap(), vec![table("one"), table("two")], &options).unwrap();
    writer.write_row(row(1, "north")).unwrap();
    writer.start_table("two").unwrap();
    writer.write_row(row(2, "south")).unwrap();
    writer.finish().unwrap();
    let slots = slots_at(&path);
    let to_two = |rows: Vec<Vec<Value>>| Append {
        table: Some("two".into()),
        ..owned(rows)
    };
    append(&path, &to_two(vec![row(3, "north")])).unwrap();
    assert_eq!(slots_at(&path), slots);
    append(&path, &to_two(vec![row(4, "east")])).unwrap();
    assert_ne!(slots_at(&path), slots);
    let of = |key: &str, table: &str| {
        let reader = Reader::open_path_with(&path, &keyed(key)).unwrap();
        let rows = reader.table(Some(table)).unwrap().rows(&Query::default()).unwrap().rows;
        sorted_ids(&rows)
    };
    assert_eq!((of("key", "one"), of("key", "two")), (vec![1], vec![2, 3, 4]));
    assert_eq!((of("bob", "one"), of("bob", "two")), (vec![1], vec![3]));
}

/// A grant that has expired since the file was written is left out by the next append (spec 11.2), with no row of a new
/// partition too: its key's slot goes. The other keys open what they opened.
#[test]
fn an_expired_grant_is_dropped() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let path = folder.0.join("expired.jzm");
    let written = WriteOptions {
        created: Some(now - 2 * 86_400_000),
        ..shared_options(&options, now - 86_400_000)
    };
    write(&path, &columns, &all[..400], &written);
    let refused = |name: &str| match Reader::open_path_with(&path, &keyed(name)) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("{name} opens it"),
    };
    let before = (refused("erin"), seen(&path, "bob", None), seen(&path, "sally", None));
    assert!(before.0.contains("expired"), "{}", before.0);
    // Deleting a row is an append too.
    let deleting = Append {
        delete: filter(r#"{"id": 0}"#),
        ..owned(Vec::new())
    };
    let done = append(&path, &deleting).unwrap();
    assert_eq!((done.expired_grants_removed, done.deleted), (1, 1));
    Reader::open_path_with(&path, &keyed("key")).unwrap().verify().unwrap();
    assert!(!refused("erin").contains("expired"), "her slot is gone: {}", refused("erin"));
    let kept = |rows: &[Vec<Value>]| rows.iter().filter(|row| int(&row[0]) != 0).cloned().collect::<Vec<_>>();
    assert_eq!(seen(&path, "bob", None), kept(&before.1));
    assert_eq!(seen(&path, "sally", None), kept(&before.2));
    let carol = OpenOptions {
        unlock_token: Some(CAROL_TOKEN.into()),
        ..keyed("carol")
    };
    let online = Reader::open_path_with(&path, &carol).unwrap();
    assert_eq!(online.table(None).unwrap().row_count(), 399, "the token given out opens the new version");
    // There is nothing left to drop: the key slots stay.
    let slots = slots_at(&path);
    let done = append(&path, &owned(vec![all[401].clone()])).unwrap();
    assert_eq!((done.expired_grants_removed, slots_at(&path)), (0, slots));
}

/// A partition named as a file group is (spec 6.8): a key with every partition comes to see the group's saved shapes,
/// and must be able to run them (spec 10.4). When it cannot, the append is refused and the file stays.
#[test]
fn a_new_partition_shows_no_key_a_shape_it_cannot_run() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("shapes.jzm");
    let country = columns.iter().position(|column| column.name == "country").unwrap();
    let mut row = all[0].clone();
    row[country] = Value::String("XX".into());
    for (column, fits) in [("balance", false), ("name", true)] {
        let given = WriteOptions {
            shapes: vec![SaveShape {
                groups: vec!["XX".into()],
                ..SaveShape::new("list", Json::parse(&format!(r#"{{"$rows": "{column}"}}"#)).unwrap())
            }],
            ..shared_options(&options, FIXTURE_EXPIRY)
        };
        write(&path, &columns, &all[..100], &given);
        let before = std::fs::read(&path).unwrap();
        let shapes = |name: &str| Reader::open_path_with(&path, &keyed(name)).unwrap().shapes().unwrap().len();
        assert_eq!(shapes("erin"), 0);
        let done = append(&path, &owned(vec![row.clone()]));
        if fits {
            done.unwrap();
            assert_eq!((shapes("erin"), shapes("bob")), (1, 0));
        } else {
            assert!(matches!(&done, Err(Error::Validation(message)) if message.contains("balance")), "{done:?}");
            assert_eq!(std::fs::read(&path).unwrap(), before, "the file stays");
        }
    }
}

fn plain(name: &str, column_type: Type) -> Column {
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

fn object(name: &str, fields: Vec<Column>) -> Column {
    Column {
        fields,
        ..plain(name, Type::Object)
    }
}

fn list(name: &str, item: Column) -> Column {
    Column {
        item: Some(Box::new(item)),
        ..plain(name, Type::List)
    }
}

/// Tasks as they were first, with a title; and as they are afterwards, with hours and tags too (spec 5.4).
fn tasks(grown: bool) -> Column {
    let mut fields = vec![plain("title", Type::String)];
    if grown {
        fields.extend([plain("hours", Type::Int), list("tags", plain("item", Type::String))]);
    }
    list("tasks", object("item", fields))
}

/// An append gives the objects of nested columns new fields at their end (spec 5.4, 11.2): the rows written before have
/// null in them, also for filters, and another append and an update keep them. In a shared file the new definition of a
/// column of a restricted group is in a section that only the keys with the group open.
#[test]
fn an_append_gives_nested_columns_new_fields() {
    let folder = Folder::new();
    let path = folder.0.join("grown.jzm");
    let text = |text: &str| Value::String(text.into());
    let columns = |grown| vec![plain("id", Type::Int), tasks(grown), plain("region", Type::String)];
    let old = |id: i64| vec![Value::Int(id), Value::List(vec![Value::Object(vec![text("old")])]), text("north")];
    let seen_as = |title: &str, hours: Value, tags: Value| Value::List(vec![Value::Object(vec![text(title), hours, tags])]);
    let new = |id: i64, hours: i64| {
        let value = seen_as("new", Value::Int(hours), Value::List(vec![text("x")]));
        vec![Value::Int(id), value, text("north")]
    };
    let grant = |name: &str, groups: &[&str]| Grant {
        key: test_key(name),
        columns: Granted::Named(groups.iter().map(|group| (*group).to_owned()).collect()),
        ..Grant::default()
    };
    for (what, key, group) in [("plain", false, None), ("shared", true, None), ("restricted", true, Some("work"))] {
        let mut options = WriteOptions {
            chunk_rows: 4,
            ..WriteOptions::default()
        };
        if key {
            options.key = Some(test_key("key"));
            options.access = Some(Access {
                partition_by: Some("region".into()),
                column_groups: group
                    .iter()
                    .map(|name| ColumnGroup {
                        name: (*name).to_owned(),
                        columns: vec!["tasks".into()],
                    })
                    .collect(),
                grants: vec![grant("bob", &["*"]), grant("sally", if group.is_some() { &["*", "work"] } else { &["*"] })],
                ..Access::default()
            });
        }
        write(&path, &columns(false), &(0..6).map(old).collect::<Vec<_>>(), &options);
        let given = |insert: Vec<Vec<Value>>, columns: Vec<Column>| Append {
            insert,
            columns,
            key: key.then(|| test_key("key")),
            ..Append::default()
        };
        assert!(
            append(&path, &given(vec![new(6, 8)], Vec::new())).is_err(),
            "{what}: the fields are not known yet"
        );
        append(&path, &given(vec![new(6, 8)], vec![tasks(true)])).unwrap_or_else(|error| panic!("{what}: {error}"));
        append(&path, &given(vec![new(7, 9)], Vec::new())).unwrap();
        let check = || {
            let open = |name: &str| Reader::open_path_with(&path, &if key { keyed(name) } else { OpenOptions::default() }).unwrap();
            let mut expected: Vec<Vec<Value>> = (0..6)
                .map(|id| vec![Value::Int(id), seen_as("old", Value::Null, Value::Null), text("north")])
                .collect();
            expected.extend([new(6, 8), new(7, 9)]);
            for name in if key { vec!["key", "sally"] } else { vec!["key"] } {
                let reader = open(name);
                let table = reader.table(None).unwrap();
                assert_eq!(table.columns(), columns(true), "{what}: {name}");
                assert_eq!(table.rows(&Query::default()).unwrap().rows, expected, "{what}: {name}");
                for (hours, found) in [(r#"{"eq": 8}"#, vec![6]), (r#"{"gte": 8}"#, vec![6, 7]), ("null", (0..6).collect())] {
                    let query = Query {
                        filter: filter(&format!(r#"{{"tasks": {{"any": {{"hours": {hours}}}}}}}"#)),
                        ..Query::default()
                    };
                    assert_eq!(ids(&table.rows(&query).unwrap().rows), found, "{what}: {name}: {hours}");
                }
            }
            if key {
                open("key").verify().unwrap();
                let bob = open("bob");
                let names: Vec<_> = bob.table(None).unwrap().columns().iter().map(|column| column.name.clone()).collect();
                let expected: &[&str] = if group.is_some() { &["id", "region"] } else { &["id", "tasks", "region"] };
                assert_eq!(names, expected, "{what}");
            }
        };
        check();
        let whole = jazmin::Update {
            key: key.then(|| test_key("key")),
            ..jazmin::Update::default()
        };
        jazmin::update(&path, &whole).unwrap();
        check();
    }
}

/// No other change to the columns is made by an append (spec 11.2): each is refused, and the file stays.
#[test]
fn other_changes_to_the_columns_are_refused() {
    let folder = Folder::new();
    let path = folder.0.join("columns.jzm");
    let head = |fields: Vec<Column>| object("head", fields);
    let required = |column: Column| Column { nullable: false, ..column };
    let (street, city) = (plain("street", Type::String), plain("city", Type::String));
    let columns = [plain("id", Type::Int), head(vec![street.clone(), city.clone()]), tasks(false)];
    write(&path, &columns, &[vec![Value::Int(1), Value::Null, Value::Null]], &WriteOptions::default());
    let before = std::fs::read(&path).unwrap();
    for (given, why) in [
        (plain("id", Type::Int), "'id' is not a list or object column"),
        (object("other", vec![street.clone()]), "unknown column 'other'"),
        (head(vec![street.clone()]), "fields cannot be removed"),
        (head(vec![city.clone(), street.clone()]), "fields cannot be renamed or reordered"),
        (head(vec![street.clone(), plain("city", Type::Int)]), "a string cannot become a int"),
        (required(head(vec![street.clone(), city.clone()])), "whether it may be null cannot change"),
        (
            head(vec![street.clone(), city.clone(), required(plain("zip", Type::String))]),
            "'head.zip': a field added later must allow null",
        ),
        (head(vec![street.clone(), city.clone(), city.clone()]), "the field is there twice"),
        (list("tasks", plain("item", Type::String)), "'tasks[]': a object cannot become a string"),
        (list("head", street.clone()), "a object cannot become a list"),
    ] {
        let given = Append {
            columns: vec![given],
            ..Append::default()
        };
        let error = append(&path, &given).unwrap_err();
        assert!(matches!(&error, Error::Validation(message) if message.contains(why)), "{why}: {error}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{why}");
    }
}

/// `spec/fixtures/rust-nested-grown.jzm`, made as `js-nested-grown.jzm` is: 100 rows of `nested.json` written before the
/// last fields of `staff` and `head` existed, the rest appended with them. The JavaScript and .NET libraries read it in
/// their own tests. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn the_grown_fixture_is_the_one_the_other_libraries_make() {
    let folder = Folder::new();
    let path = folder.0.join("grown.jzm");
    let source = Reader::open_path(fixture("js-nested.jzm")).unwrap();
    let table = source.table(None).unwrap();
    let columns = table.columns().to_vec();
    let all = table.rows(&Query::default()).unwrap().rows;
    let at = |name: &str| columns.iter().position(|column| column.name == name).unwrap();
    let (staff, head) = (at("staff"), at("head"));
    let mut before = columns.clone();
    before[staff].item.as_mut().unwrap().fields.pop();
    before[head].fields.pop();
    let stripped = |row: &Vec<Value>| {
        let mut row = row.clone();
        let strip = |value: &mut Value| {
            if let Value::Object(fields) = value {
                fields.pop();
            }
        };
        if let Value::List(items) = &mut row[staff] {
            items.iter_mut().for_each(strip);
        }
        strip(&mut row[head]);
        row
    };
    let options = WriteOptions {
        chunk_rows: 64,
        ..WriteOptions::default()
    };
    write(&path, &before, &all[..100].iter().map(stripped).collect::<Vec<_>>(), &options);
    let given = Append {
        insert: all[100..].to_vec(),
        columns: vec![columns[staff].clone(), columns[head].clone()],
        chunk_rows: Some(64),
        ..Append::default()
    };
    append(&path, &given).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("rust-nested-grown.jzm")).unwrap();
    }
    let theirs = rows(&fixture("js-nested-grown.jzm"), None, &OpenOptions::default(), None);
    for path in [path, fixture("rust-nested-grown.jzm")] {
        assert!(rows(&path, None, &OpenOptions::default(), None) == theirs, "{}", path.display());
    }
}

/// Each table of a shared file of several takes the owner's appends, and the other keeps its rows and indexes.
#[test]
fn the_owner_appends_to_each_table_of_a_shared_file() {
    let folder = Folder::new();
    for name in ["js-tables-access.jzm", "dotnet-tables-access.jzm", "rust-shapes-access.jzm"] {
        let path = folder.copy(name);
        for (table, other) in [("countries", "people"), ("people", "countries")] {
            let read = |table: &str, filter: Option<Json>| {
                let reader = Reader::open_path_with(&path, &keyed("key")).unwrap();
                reader.table(Some(table)).unwrap().rows(&Query { filter, ..Query::default() }).unwrap().rows
            };
            let (before, kept) = (read(table, None), read(other, None));
            // The row that sorts last, so that a sorted table takes it.
            let first = before
                .iter()
                .max_by(|a, b| match (&a[0], &b[0]) {
                    (Value::String(a), Value::String(b)) => a.cmp(b),
                    (a, b) => int(a).cmp(&int(b)),
                })
                .unwrap()
                .clone();
            let key = Reader::open_path_with(&path, &keyed("key")).unwrap().table(Some(table)).unwrap().columns()[0]
                .name
                .clone();
            append(
                &path,
                &Append {
                    table: Some(table.into()),
                    insert: vec![first.clone()],
                    key: Some(test_key("key")),
                    ..Append::default()
                },
            )
            .unwrap_or_else(|error| panic!("{name} {table}: {error}"));
            Reader::open_path_with(&path, &keyed("key")).unwrap().verify().unwrap();
            assert_eq!(read(table, None).len(), before.len() + 1, "{name} {table}");
            assert_eq!(read(other, None), kept, "{name} {other}");
            let value = match &first[0] {
                Value::String(text) => Json::String(text.clone()),
                Value::Int(n) => Json::parse(&n.to_string()).unwrap(),
                other => panic!("{other:?}"),
            };
            let found = read(table, Some(Json::Object(vec![(key, value)])));
            assert_eq!(found.len(), 2, "{name} {table}: the index finds both");
        }
    }
}

/// What each key may send back (spec 7.9.1) stays as it was: an append keeps the owner directory, and with it the
/// limits of the grants, and the writer feature `edit-limits`.
#[test]
fn an_append_keeps_what_each_key_may_send_back() {
    let folder = Folder::new();
    std::fs::create_dir_all(folder.0.join("edit-limits")).unwrap();
    for name in ["edit-limits/js-edit-limits.jzm", "edit-limits/dotnet-edit-limits.jzm"] {
        let path = folder.copy(name);
        let text = |value: &str| Value::String(value.into());
        append(
            &path,
            &Append {
                insert: vec![vec![text("A-4"), text("W2"), text("Ca 1.9"), Value::Null, Value::Null]],
                key: Some(test_key("key")),
                ..Append::default()
            },
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        let owner = Reader::open_path_with(&path, &keyed("key")).unwrap();
        owner.verify().unwrap();
        assert!(owner.writer_features().iter().any(|feature| feature == "edit-limits"), "{name}");
        let acks = |key: &str| ids_of(&seen(&path, key, None));
        assert_eq!(acks("bob"), ["A-1", "A-2", "A-3", "A-4"], "{name}");
        assert_eq!(acks("carol"), ["A-1", "A-2"], "{name}: W1 only");
        let sally = Reader::open_path_with(&path, &keyed("sally")).unwrap();
        let update = |column: &str| Changes {
            update: vec![vec![("ack".to_owned(), text("A-4")), (column.to_owned(), text("x"))]],
            ..Changes::default()
        };
        match write_changes(&sally, &update("ackAction"), None, None) {
            Err(Error::Validation(message)) => assert_eq!(message, "Column 'ackAction' can't be changed with this key", "{name}"),
            other => panic!("{name}: {other:?}"),
        }
        write_changes(&sally, &update("ackNote"), None, None).unwrap_or_else(|error| panic!("{name}: {error}"));

        // Rows of a new partition: the key slots are written again, each with its key's limit.
        let slots = slots_at(&path);
        append(&path, &owned(vec![vec![text("A-5"), text("W9"), text("Ca 1.9"), Value::Null, Value::Null]])).unwrap();
        assert_ne!(slots_at(&path), slots, "{name}");
        let owner = Reader::open_path_with(&path, &keyed("key")).unwrap();
        owner.verify().unwrap();
        assert!(owner.writer_features().iter().any(|feature| feature == "edit-limits"), "{name}");
        assert_eq!(ids_of(&seen(&path, "bob", None)).len(), 5, "{name}");
        assert_eq!(ids_of(&seen(&path, "carol", None)), ["A-1", "A-2"], "{name}: W1 only");
        let sally = Reader::open_path_with(&path, &keyed("sally")).unwrap();
        assert!(write_changes(&sally, &update("ackAction"), None, None).is_err(), "{name}");
        write_changes(&sally, &update("ackNote"), None, None).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// The first column's values, as text.
fn ids_of(rows: &[Vec<Value>]) -> Vec<String> {
    rows.iter()
        .map(|row| match &row[0] {
            Value::String(text) => text.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

/// An upsert finds the rows it replaces by their keys compared by value, as before: through a filter of the keys'
/// values, which an index or the chunks' statistics narrow, then each row found checked by its whole key; a key with a
/// null, or of a float column, is looked for in every row.
#[test]
fn upserts_find_the_rows_they_replace_by_value() {
    let folder = Folder::new();
    let column = |name: &str, column_type: Type| Column {
        name: name.into(),
        column_type,
        nullable: true,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    let columns = vec![
        column("id", Type::Int),
        column("code", Type::String),
        column("price", Type::Decimal),
        column("at", Type::DateTime),
        column("open", Type::Bool),
        column("score", Type::Float),
    ];
    let stored = |i: i64| {
        vec![
            Value::Int(i),
            if i % 50 == 7 { Value::Null } else { Value::String(format!("C{}", i % 40)) },
            Value::Decimal(format!("{}.50", i % 30)),
            Value::DateTime(1_700_000_000_000 + (i % 25) * 60_000),
            Value::Bool(i % 2 == 0),
            Value::Float(if i == 13 { f64::NAN } else { i as f64 / 4.0 }),
        ]
    };
    let rows: Vec<Vec<Value>> = (0..2000).map(stored).collect();
    let options = WriteOptions {
        chunk_rows: 100,
        indexes: vec![jazmin::Index {
            column: "id".into(),
            kind: "sorted".into(),
        }],
        ..WriteOptions::default()
    };
    let path = folder.0.join("upserted.jzm");
    // Each case: the key columns, the rows upserted, and how many keys the file has (rows replaced: each row whose
    // key is one of them).
    let with = |id: i64, code: Value, price: &str| {
        let mut row = stored(id);
        row[1] = code;
        row[2] = Value::Decimal(price.into());
        row
    };
    // The key columns, the rows upserted, and how many of their keys the file has.
    type Case<'a> = (&'a [&'a str], Vec<Vec<Value>>, u64, usize);
    let cases: Vec<Case> = vec![
        // By the indexed id: 3 of 4 ids are there.
        (&["id"], vec![stored(5), stored(1500), stored(1999), stored(5000)], 3, 3),
        // A decimal by its value: 12.5 is the 12.50 of rows 12, 42, 72, ...
        (&["price"], vec![with(9000, Value::String("x".into()), "12.5")], 1, 2000 / 30 + 1),
        // Two columns: each value is there, but not together (C3 has price 3.50, 33.50 is no price).
        (
            &["code", "price"],
            vec![with(9001, Value::String("C3".into()), "3.5"), with(9002, Value::String("C3".into()), "33.50")],
            1,
            0,
        ),
        // A null code: every row is read, and those with a null code and that price are replaced.
        (&["code", "price"], vec![with(9003, Value::Null, "7.50")], 1, 0),
        // A NaN key is the NaN of row 13: no filter finds it, so every row is read.
        (&["score"], vec![stored(13)], 1, 1),
        // A float key: every row is read.
        (
            &["score"],
            vec![{
                let mut r = stored(9004);
                r[5] = Value::Float(10.25);
                r
            }],
            1,
            1,
        ),
        // A time and a flag.
        (&["at", "open"], vec![stored(4)], 1, 0),
    ];
    for (keys, upsert, updated, _) in &cases {
        write(&path, &columns, &rows, &options);
        let key_columns: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
        let at: Vec<usize> = key_columns.iter().map(|k| columns.iter().position(|c| c.name == *k).unwrap()).collect();
        let done = append(
            &path,
            &Append {
                upsert: upsert.clone(),
                key_columns: key_columns.clone(),
                ..Append::default()
            },
        )
        .unwrap();
        // What a reading of every row says: the rows whose key, compared by value, is an upserted one's are gone.
        let same = |a: &Value, b: &Value| match (a, b) {
            (Value::Float(a), Value::Float(b)) if a.is_nan() => b.is_nan(),
            (Value::Decimal(a), Value::Decimal(b)) => a.trim_end_matches('0').trim_end_matches('.') == b.trim_end_matches('0').trim_end_matches('.'),
            _ => a == b,
        };
        let replaced = rows
            .iter()
            .filter(|row| upsert.iter().any(|u| at.iter().all(|i| same(&row[*i], &u[*i]))))
            .count() as u64;
        let matched_keys = upsert
            .iter()
            .filter(|u| rows.iter().any(|row| at.iter().all(|i| same(&row[*i], &u[*i]))))
            .count() as u64;
        assert_eq!(done.updated, matched_keys, "{keys:?}");
        assert_eq!(done.updated, *updated, "{keys:?}");
        assert_eq!(done.row_count, rows.len() as u64 - replaced + upsert.len() as u64, "{keys:?}");
        let after = self::rows(&path, None, &OpenOptions::default(), None);
        assert_eq!(after.len() as u64, done.row_count, "{keys:?}");
        for u in upsert {
            assert_eq!(
                after.iter().filter(|row| at.iter().all(|i| same(&row[*i], &u[*i]))).count(),
                1,
                "{keys:?}: {u:?}"
            );
        }
    }
}

/// A file to add: its path, the groups that see it, its lock and its bytes.
fn file(path: &str, groups: &[&str], lock: Option<&str>, bytes: &[u8]) -> AddFile {
    AddFile {
        file: StoreFile {
            path: path.into(),
            groups: groups.iter().map(|group| (*group).to_owned()).collect(),
            lock: lock.map(str::to_owned),
            ..StoreFile::default()
        },
        content: FileContent::Bytes(bytes.to_vec()),
    }
}

/// An append of stored files only.
fn refiled(key: Option<&str>, add_files: Vec<AddFile>, remove_files: &[&str]) -> Append {
    Append {
        add_files,
        remove_files: remove_files.iter().map(|path| (*path).to_owned()).collect(),
        key: key.map(test_key),
        ..Append::default()
    }
}

/// The paths a reader lists, in their order as text.
fn paths(reader: &Reader) -> Vec<String> {
    let mut paths: Vec<String> = reader.files().unwrap().into_iter().map(|file| file.path).collect();
    paths.sort();
    paths
}

type StoredFacts = (String, String, String, Option<String>, String, Option<Vec<u8>>);

/// Every path a reader lists with its type, its actions, its lock and its SHA-256, and its bytes when no lock is in the way.
fn stored(reader: &Reader) -> Vec<StoredFacts> {
    let mut files: Vec<_> = reader
        .files()
        .unwrap()
        .into_iter()
        .map(|file| {
            let bytes = reader.read_file(&file.path).ok();
            assert!(bytes.is_some() || file.lock.is_some(), "{} is read", file.path);
            (file.path, file.media_type, file.actions.to_string(), file.lock, file.sha256, bytes)
        })
        .collect();
    files.sort();
    files
}

/// Files are added, replaced and removed in files with no key and in files with one, as every library wrote them:
/// the rows, the settings and the other files stay, and the bytes the file has already are not stored again.
#[test]
fn stored_files_are_added_replaced_and_removed() {
    for name in ["js-files-key.jzm", "dotnet-files-key.jzm", "rust-files-key.jzm", "browser-files-key.jzm"] {
        let folder = Folder::new();
        let path = folder.copy(name);
        let before = std::fs::read(&path).unwrap();
        let reader = Reader::open_path_with(&path, &keyed("key")).unwrap();
        let (was, rows_before, package) = (stored(&reader), seen(&path, "key", None), reader.package().unwrap());
        let shared = reader.read_file("docs/shared.bin").unwrap();
        drop(reader);
        let on_disk = folder.0.join("large.bin");
        let large: Vec<u8> = (0..700_001u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        std::fs::write(&on_disk, &large).unwrap();
        let mut new = file("large.bin", &[], None, b"");
        new.content = FileContent::Path(on_disk);
        let added = vec![file("copy.bin", &["ZA"], None, &shared), file("empty.txt", &[], None, b"no longer"), new];
        let done = append(&path, &refiled(Some("key"), added, &["img/logo.svg"])).unwrap();
        assert_eq!((done.inserted, done.deleted, done.append_count), (0, 0, 1), "{name}");
        let after = std::fs::read(&path).unwrap();
        assert_eq!(after[5..before.len()], before[5..], "{name}: the file before it is unchanged but for its flags");
        assert!(
            after.len() - before.len() < large.len() + 20_000,
            "{name}: the bytes of the copy are not stored again"
        );

        let reader = Reader::open_path_with(&path, &keyed("key")).unwrap();
        reader.verify().unwrap();
        assert_eq!(reader.package().unwrap(), package, "{name}");
        assert_eq!(
            paths(&reader),
            ["copy.bin", "docs/shared.bin", "docs/za.bin", "empty.txt", "index.html", "large.bin"],
            "{name}"
        );
        assert_eq!(reader.read_file("copy.bin").unwrap(), shared, "{name}");
        assert_eq!(reader.read_file("empty.txt").unwrap(), b"no longer", "{name}");
        assert_eq!(reader.read_file("large.bin").unwrap(), large, "{name}");
        let kept = |files: Vec<StoredFacts>| -> Vec<_> { files.into_iter().filter(|file| file.0.starts_with("docs/") || file.0 == "index.html").collect() };
        assert_eq!(kept(stored(&reader)), kept(was), "{name}");
        assert_eq!(seen(&path, "key", None), rows_before, "{name}");

        // A second append goes on from the first: what was added is kept, and what was removed can be added again.
        let again = vec![file("img/logo.svg", &[], None, b"<svg/>"), file("last.bin", &[], None, &large)];
        append(&path, &refiled(Some("key"), again, &["large.bin"])).unwrap();
        assert!(
            std::fs::metadata(&path).unwrap().len() - (after.len() as u64) < 20_000,
            "{name}: known bytes are not stored again"
        );
        let reader = Reader::open_path_with(&path, &keyed("key")).unwrap();
        reader.verify().unwrap();
        assert_eq!(
            paths(&reader),
            [
                "copy.bin",
                "docs/shared.bin",
                "docs/za.bin",
                "empty.txt",
                "img/logo.svg",
                "index.html",
                "last.bin"
            ],
            "{name}"
        );
        assert_eq!(reader.read_file("img/logo.svg").unwrap(), b"<svg/>", "{name}");
        assert_eq!(reader.read_file("last.bin").unwrap(), large, "{name}");
        assert_eq!(reader.read_file("empty.txt").unwrap(), b"no longer", "{name}");

        // And an append of rows alone keeps the files as they are.
        append(
            &path,
            &Append {
                delete: filter(r#"{"id": {"lt": 10}}"#),
                key: Some(test_key("key")),
                ..Append::default()
            },
        )
        .unwrap();
        let after_rows = Reader::open_path_with(&path, &keyed("key")).unwrap();
        assert_eq!(stored(&after_rows), stored(&reader), "{name}");
    }
}

/// A file that has never stored a file takes its first from an append, in the same append as rows: with no key, with a
/// key and with a password, whose keyring has no secret for file directories until then.
#[test]
fn the_first_stored_file_can_come_with_an_append() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let key = || Some(test_key("key"));
    let password = || Some("a long password".to_owned());
    for (name, key, password) in [("plain", None, None), ("key", key(), None), ("password", None, password())] {
        let path = folder.0.join(format!("{name}.jzm"));
        let options = WriteOptions {
            key: key.clone(),
            password: password.clone(),
            kdf_iterations: 1000,
            ..options.clone()
        };
        write(&path, &columns, &all[..400], &options);
        let given = OpenOptions {
            key: key.clone(),
            password: password.clone(),
            ..OpenOptions::default()
        };
        let open = || Reader::open_path_with(&path, &given).unwrap();
        for n in 0..2 {
            let append_with = Append {
                insert: all[400 + 50 * n..450 + 50 * n].to_vec(),
                add_files: vec![file(&format!("{n}.txt"), &[], None, format!("file {n}").as_bytes())],
                key: key.clone(),
                password: password.clone(),
                ..Append::default()
            };
            assert_eq!(append(&path, &append_with).unwrap().inserted, 50, "{name}");
            open().verify().unwrap();
        }
        let reader = open();
        assert_eq!(paths(&reader), ["0.txt", "1.txt"], "{name}");
        assert_eq!(reader.read_file("0.txt").unwrap(), b"file 0", "{name}");
        assert_eq!(reader.read_file("1.txt").unwrap(), b"file 1", "{name}");
        assert_eq!(
            rows(&path, None, &given, None),
            all,
            "{name}: the rows before it are read with the keyring as it is now"
        );
        assert_eq!(rows(&path, None, &given, filter(r#"{"id": 7}"#)).len(), 1, "{name}: and the indexes");
    }
}

/// What cannot be done is refused before anything is written, or the file is put back as it was.
#[test]
fn what_cannot_be_done_with_stored_files_is_refused() {
    let folder = Folder::new();
    let path = folder.copy("js-files-key.jzm");
    let before = std::fs::read(&path).unwrap();
    let gone = folder.0.join("gone.bin");
    let mut missing = file("gone.bin", &[], None, b"");
    missing.content = FileContent::Path(gone);
    let twice = vec![file("a.txt", &[], None, b"a"), file("a.txt", &[], None, b"b")];
    let cases = [
        (refiled(Some("key"), vec![], &["nope.txt"]), "no file 'nope.txt'"),
        (refiled(Some("key"), vec![file("a.txt", &[], None, b"a")], &["a.txt"]), "no file 'a.txt'"),
        (refiled(Some("key"), vec![], &["index.html"]), "name 'index.html'"),
        (refiled(Some("key"), twice, &[]), "'a.txt' is added twice"),
        (refiled(Some("key"), vec![file("../a.txt", &[], None, b"a")], &[]), "Invalid file path"),
        (refiled(Some("key"), vec![file("a.txt", &[], Some("board"), b"a")], &[]), "no lock 'board'"),
    ];
    for (given, message) in cases {
        let error = append(&path, &given).unwrap_err();
        assert!(matches!(&error, Error::Validation(text) if text.contains(message)), "{message}: {error}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{message}");
    }
    let error = append(&path, &refiled(Some("key"), vec![file("a.txt", &[], None, b"a"), missing], &[])).unwrap_err();
    assert!(matches!(error, Error::Io(_)), "{error}");
    let reader = Reader::open_path_with(&path, &keyed("key")).unwrap();
    reader.verify().unwrap();
    assert_eq!(paths(&reader).len(), 5, "an append that failed changed nothing");

    // The first page may be replaced: the settings name a path that is there.
    append(
        &path,
        &refiled(Some("key"), vec![file("index.html", &[], None, b"<h1>New</h1>")], &["index.html"]),
    )
    .unwrap();
    assert_eq!(
        Reader::open_path_with(&path, &keyed("key")).unwrap().read_file("index.html").unwrap(),
        b"<h1>New</h1>"
    );
}

/// In a shared file each key sees the files of its groups. Files for a group that the file has leave the key slots as
/// they are; a group the file did not have gets a secret of its own, which the keys that are granted it receive.
#[test]
fn files_added_to_a_shared_file_are_seen_by_their_groups() {
    for name in ["js-files-access.jzm", "dotnet-files-access.jzm", "rust-files-access.jzm"] {
        let folder = Folder::new();
        let path = folder.copy(name);
        let before: Vec<_> = ["bob", "sally", "erin"]
            .iter()
            .map(|key| (seen(&path, key, None), stored(&open_as(&path, key))))
            .collect();
        let slots = slots_at(&path);
        let known = vec![file("za.txt", &["ZA"], None, b"for ZA"), file("all.txt", &[], None, b"for all")];
        append(&path, &refiled(Some("key"), known, &[])).unwrap();
        assert_eq!(slots_at(&path), slots, "{name}: no new group, no new key slots");
        assert_eq!(open_as(&path, "bob").read_file("za.txt").unwrap(), b"for ZA", "{name}");
        assert!(open_as(&path, "sally").read_file("za.txt").is_err(), "{name}");

        // BW is Sally's and Erin's. The file had a directory for BW already, but none for NM, which nobody but Erin has.
        let shared = open_as(&path, "key").read_file("docs/shared.bin").unwrap();
        let new = vec![file("nm.bin", &["NM"], None, &shared), file("bw.txt", &["BW", "ZA"], None, b"for two")];
        let size = std::fs::metadata(&path).unwrap().len();
        append(&path, &refiled(Some("key"), new, &["docs/za.bin", "za.txt"])).unwrap();
        assert!(
            std::fs::metadata(&path).unwrap().len() - size < 40_000,
            "{name}: known bytes are not stored again"
        );
        open_as(&path, "key").verify().unwrap();
        assert_eq!(
            paths(&open_as(&path, "bob")),
            ["all.txt", "bw.txt", "empty.txt", "img/logo.svg", "index.html"],
            "{name}"
        );
        let sally = paths(&open_as(&path, "sally"));
        assert_eq!(sally, ["all.txt", "bw.txt", "docs/shared.bin", "empty.txt", "index.html"], "{name}");
        for (key, (rows, files)) in ["bob", "sally", "erin"].iter().zip(&before) {
            assert_eq!(seen(&path, key, None), *rows, "{name}: {key} reads the rows it read");
            let after = stored(&open_as(&path, key));
            assert!(
                files.iter().filter(|file| file.0 != "docs/za.bin").all(|file| after.contains(file)),
                "{name}: {key}"
            );
        }
        assert_eq!(open_as(&path, "key").read_file("nm.bin").unwrap(), shared, "{name}");
    }
}

fn open_as(path: &Path, name: &str) -> Reader {
    Reader::open_path_with(path, &keyed(name)).unwrap()
}

/// A group named in a grant before the file had a file for it: the append that brings the first one gives the key its
/// secret, and no other key.
#[test]
fn a_new_file_group_opens_for_the_keys_that_are_granted_it() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("groups.jzm");
    let mut options = shared_options(&options, FIXTURE_EXPIRY);
    options.access.as_mut().unwrap().grants[0].files = Some(Granted::Named(vec!["reports".into()]));
    write(&path, &columns, &all, &options);
    let slots = slots_at(&path);
    append(
        &path,
        &refiled(
            Some("key"),
            vec![file("q1.txt", &["reports"], None, b"Q1"), file("us.txt", &["NA"], None, b"NA")],
            &[],
        ),
    )
    .unwrap();
    assert_ne!(slots_at(&path), slots, "the keys have the secrets of the new groups");
    let bob = open_as(&path, "bob");
    assert_eq!(paths(&bob), ["q1.txt"]);
    assert_eq!(bob.read_file("q1.txt").unwrap(), b"Q1");
    assert_eq!(
        paths(&open_as(&path, "sally")),
        ["us.txt"],
        "a file group named as a partition goes to the keys of its rows"
    );
    assert_eq!(open_as(&path, "sally").files().unwrap().len(), 1);
    for key in ["key", "bob", "sally", "erin"] {
        assert!(!seen(&path, key, None).is_empty(), "{key}");
    }
    open_as(&path, "key").verify().unwrap();
    // The last file of a group goes, and one of it comes back later.
    append(&path, &refiled(Some("key"), vec![], &["q1.txt"])).unwrap();
    assert!(paths(&open_as(&path, "bob")).is_empty());
    append(&path, &refiled(Some("key"), vec![file("q2.txt", &["reports"], None, b"Q2")], &[])).unwrap();
    assert_eq!(open_as(&path, "bob").read_file("q2.txt").unwrap(), b"Q2");
    assert_eq!(paths(&open_as(&path, "sally")), ["us.txt"]);
}

/// Files behind locks stay behind them, opened with the passwords they had, and a file added may be behind a lock that
/// the file has: the same bytes under a lock and without one are two contents.
#[test]
fn locked_files_stay_locked_and_locks_take_new_files() {
    for name in ["js-locks-access.jzm", "dotnet-locks-access.jzm", "rust-locks-access.jzm"] {
        let folder = Folder::new();
        let path = folder.copy(name);
        let before = stored(&open_as(&path, "key"));
        let new = vec![
            file("contracts/new.txt", &["ZA"], Some("contracts"), b"A new contract"),
            file("open.txt", &[], None, b"Terms for every reader"),
        ];
        append(&path, &refiled(Some("key"), new, &["board/minutes.txt"])).unwrap();
        let owner = open_as(&path, "key");
        owner.verify().unwrap();
        let after = stored(&owner);
        assert!(
            before.iter().filter(|file| file.0 != "board/minutes.txt").all(|file| after.contains(file)),
            "{name}"
        );
        assert_eq!(after.len(), before.len() + 1, "{name}");
        let bob = open_as(&path, "bob");
        assert_eq!(
            bob.read_file("open.txt").unwrap(),
            b"Terms for every reader",
            "{name}: not behind the lock of the same bytes"
        );
        assert!(bob.read_file("contracts/new.txt").is_err(), "{name}");
        assert!(bob.read_file("contracts/terms.txt").is_err(), "{name}");
        bob.unlock("contracts", Some("open-contracts"), None).unwrap();
        assert_eq!(bob.read_file("contracts/new.txt").unwrap(), b"A new contract", "{name}");
        assert_eq!(bob.read_file("contracts/terms.txt").unwrap(), b"Terms for every reader", "{name}");
        assert_eq!(bob.read_file("contracts/za.txt").unwrap(), b"Contract for ZA", "{name}");
        // Once more, now that the contents' ids have a gap where the removed one was.
        append(&path, &refiled(Some("key"), vec![file("more.txt", &[], None, b"more")], &["index.html"])).unwrap_err();
        append(&path, &refiled(Some("key"), vec![file("more.txt", &[], None, b"more")], &["img/logo.svg"])).unwrap();
        open_as(&path, "key").verify().unwrap();
        let bob = open_as(&path, "bob");
        bob.unlock("contracts", Some("open-contracts"), None).unwrap();
        assert_eq!(bob.read_file("contracts/new.txt").unwrap(), b"A new contract", "{name}");
        assert_eq!(bob.read_file("contracts/terms.txt").unwrap(), b"Terms for every reader", "{name}");
        assert_eq!(bob.read_file("contracts/za.txt").unwrap(), b"Contract for ZA", "{name}");
        let locks: Vec<String> = bob.locks().unwrap().into_iter().map(|lock| lock.id).collect();
        assert_eq!(locks, ["contracts"], "{name}: the last file behind the other lock Bob saw is gone");
    }
}

/// What viewers may do with the files, the page settings and the saved shapes stay as they are, for each key.
#[test]
fn actions_settings_and_saved_shapes_stay_when_files_change() {
    for (name, keys) in [
        ("js-document-key.jzm", &["key"][..]),
        ("dotnet-document-key.jzm", &["key"]),
        ("js-shapes-key.jzm", &["key"]),
        ("js-shapes-access.jzm", &["key", "bob", "sally", "erin"]),
        ("dotnet-shapes-access.jzm", &["key", "bob", "sally", "erin"]),
        ("rust-shapes-access.jzm", &["key", "bob", "sally", "erin"]),
    ] {
        let folder = Folder::new();
        let path = folder.copy(name);
        let facts = |key: &str| {
            let reader = open_as(&path, key);
            (stored(&reader), reader.shapes().unwrap().to_vec(), reader.package().unwrap())
        };
        let before: Vec<_> = keys.iter().map(|key| facts(key)).collect();
        append(&path, &refiled(Some("key"), vec![file("added.txt", &[], None, b"added")], &[])).unwrap();
        for (key, before) in keys.iter().zip(&before) {
            let mut after = facts(key);
            let at = after.0.iter().position(|file| file.0 == "added.txt").expect("the file is there");
            after.0.remove(at);
            assert_eq!(after, *before, "{name}: {key}");
        }
    }
}

/// `spec/fixtures/updates/rust-appended-files-access.jzm`: `js-files-access.jzm` after an append that adds a file for
/// a new group and one for an old one, replaces a file and removes another. The JavaScript and .NET libraries read it
/// in their own tests.
#[test]
fn the_appended_files_fixture_is_read_by_each_key() {
    let folder = Folder::new();
    let path = folder.copy("js-files-access.jzm");
    let pattern = open_as(&path, "key").read_file("docs/za.bin").unwrap();
    let added = vec![
        file("docs/copy.bin", &["ZA"], None, &pattern),
        file("empty.txt", &[], None, b"not empty now"),
        file("news/all.txt", &["news", "template"], None, b"news"),
        file("news/erin.txt", &["news"], None, b"for the keys with every row"),
    ];
    append(&path, &refiled(Some("key"), added, &["docs/shared.bin"])).unwrap();
    let written = fixture("updates/rust-appended-files-access.jzm");
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, &written).unwrap();
    }
    for path in [&path, &written] {
        open_as(path, "key").verify().unwrap();
        for (key, expected) in [
            (
                "key",
                &[
                    "docs/copy.bin",
                    "docs/za.bin",
                    "empty.txt",
                    "img/logo.svg",
                    "index.html",
                    "news/all.txt",
                    "news/erin.txt",
                ][..],
            ),
            (
                "bob",
                &["docs/copy.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html", "news/all.txt"],
            ),
            ("sally", &["empty.txt", "index.html"]),
        ] {
            let reader = open_as(path, key);
            assert_eq!(paths(&reader), expected, "{key}");
            assert_eq!(reader.read_file("empty.txt").unwrap(), b"not empty now", "{key}");
        }
        assert_eq!(open_as(path, "bob").read_file("docs/copy.bin").unwrap(), pattern);
        assert_eq!(open_as(path, "bob").read_file("news/all.txt").unwrap(), b"news");
    }
}

fn named(names: &[&str]) -> Granted {
    Granted::Named(names.iter().map(|name| (*name).to_owned()).collect())
}

fn granting(grants: Vec<Grant>) -> Append {
    Append {
        grants,
        key: Some(test_key("key")),
        ..Append::default()
    }
}

/// What a key given as text, with an unlock token when it is an online one, is told of a shared file: its ids, its
/// columns and its files; `None` when it opens nothing.
fn told(path: &Path, key: &str, token: Option<&str>) -> Option<(Vec<i64>, Vec<String>, Vec<String>)> {
    let options = OpenOptions {
        access_state: AccessState::Off,
        unlock_token: token.map(str::to_owned),
        ..OpenOptions::key(key)
    };
    let reader = match Reader::open_path_with(path, &options) {
        Ok(reader) => reader,
        Err(Error::Key(_) | Error::AccessExpired(_) | Error::UnlockRequired(_)) => return None,
        Err(error) => panic!("{error}"),
    };
    let table = reader.table(None).unwrap();
    let columns = table.columns().iter().map(|column| column.name.clone()).collect();
    Some((sorted_ids(&table.rows(&Query::default()).unwrap().rows), columns, paths(&reader)))
}

/// A key that had nothing is granted some, and one that had some is granted more, in the append that brings new rows, a
/// new partition and a new file group: each opens all it is granted, of the rows before as well, and no more. The keys
/// not named stay as they were.
#[test]
fn an_append_grants_new_keys_and_wider_access() {
    for name in ["js-files-access.jzm", "dotnet-files-access.jzm", "rust-files-access.jzm"] {
        let folder = Folder::new();
        let path = folder.copy(name);
        let owner_key = test_key("key");
        let [dina, online] = [(); 2].map(|()| generate_access_key(&owner_key).unwrap());
        let token = generate_unlock_token().unwrap();
        let all = seen(&path, "key", None);
        let country = open_as(&path, "key")
            .table(None)
            .unwrap()
            .columns()
            .iter()
            .position(|column| column.name == "country")
            .unwrap();
        let of = |rows: &[Vec<Value>], places: &[&str]| -> Vec<i64> {
            let there = |row: &&Vec<Value>| matches!(&row[country], Value::String(place) if places.contains(&place.as_str()));
            sorted_ids(&rows.iter().filter(there).cloned().collect::<Vec<_>>())
        };
        let (sally, erin) = (told(&path, &test_key("sally"), None).unwrap(), told(&path, &test_key("erin"), None).unwrap());
        assert!(told(&path, &dina, None).is_none(), "{name}");
        let mut row = all[0].clone();
        (row[0], row[country]) = (Value::Int(9000), Value::String("XX".into()));
        let before = std::fs::read(&path).unwrap();
        let done = append(
            &path,
            &Append {
                insert: vec![row],
                add_files: vec![file("news.txt", &["news"], None, b"news")],
                grants: vec![
                    Grant {
                        key: dina.clone(),
                        rows: named(&["NA", "XX"]),
                        columns: Granted::All,
                        files: Some(named(&["news"])),
                        label: Some("Dina".into()),
                        ..Grant::default()
                    },
                    Grant {
                        key: test_key("bob"),
                        rows: named(&["BW", "ZA"]),
                        files: Some(named(&["template"])),
                        ..Grant::default()
                    },
                    Grant {
                        key: online.clone(),
                        rows: named(&["XX"]),
                        unlock_token: Some(token.clone()),
                        ..Grant::default()
                    },
                ],
                ..granting(Vec::new())
            },
        )
        .unwrap();
        assert_eq!((done.inserted, done.expired_grants_removed), (1, 0), "{name}");
        let after = std::fs::read(&path).unwrap();
        assert_eq!(after[5..before.len()], before[5..], "{name}: nothing is written again");
        open_as(&path, "key").verify().unwrap();

        let (ids, columns, files) = told(&path, &dina, None).unwrap();
        let mut expected = of(&all, &["NA"]);
        expected.push(9000);
        assert_eq!(ids, expected, "{name}: Dina");
        assert!(columns.iter().any(|column| column == "balance"), "{name}");
        assert_eq!(files, ["docs/shared.bin", "empty.txt", "index.html", "news.txt"], "{name}");
        let (ids, columns, files) = told(&path, &test_key("bob"), None).unwrap();
        assert_eq!(ids, of(&all, &["BW", "ZA"]), "{name}: Bob");
        assert!(columns.iter().any(|column| column == "balance"), "{name}: every column now");
        assert_eq!(files, ["docs/shared.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html"], "{name}");
        assert!(told(&path, &online, None).is_none(), "{name}: not without its token");
        assert_eq!(told(&path, &online, Some(&token)).unwrap().0, [9000], "{name}");
        assert_eq!(told(&path, &test_key("sally"), None).unwrap(), sally, "{name}");
        let now = told(&path, &test_key("erin"), None).unwrap();
        assert_eq!((now.0.len(), &now.1), (erin.0.len() + 1, &erin.1), "{name}: Erin has every partition");

        // The grants are the file's from here on: an append that gives none keeps them.
        append(
            &path,
            &Append {
                delete: filter(r#"{"id": 9000}"#),
                ..granting(Vec::new())
            },
        )
        .unwrap();
        assert_eq!(told(&path, &dina, None).unwrap().0, of(&all, &["NA"]), "{name}");
        assert_eq!(told(&path, &online, Some(&token)).unwrap().0.len(), 0, "{name}");
    }
}

/// An append keeps the file's secrets, so it cannot take back what a key could read (spec 11.2): a grant that opens
/// less in any way is refused, and the file stays as it was. One that opens as much or more is taken.
#[test]
fn an_append_refuses_a_narrower_grant() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("narrow.jzm");
    let owner_key = test_key("key");
    let [key, online] = [(); 2].map(|()| generate_access_key(&owner_key).unwrap());
    let [token, other] = [(); 2].map(|()| generate_unlock_token().unwrap());
    let year = 365 * 24 * 3600 * 1000;
    let had = Grant {
        key: key.clone(),
        rows: named(&["ZA", "NA"]),
        columns: named(&["*", "pii"]),
        files: Some(named(&["a", "b"])),
        expires: Some(FIXTURE_EXPIRY),
        ..Grant::default()
    };
    let had_online = Grant {
        key: online.clone(),
        unlock_token: Some(token.clone()),
        ..Grant::default()
    };
    let mut shared = shared_options(&options, FIXTURE_EXPIRY);
    shared.access.as_mut().unwrap().grants = vec![had.clone(), had_online.clone()];
    write(&path, &columns, &all[..100], &shared);
    let before = std::fs::read(&path).unwrap();
    let narrower = [
        (
            "rows",
            Grant {
                rows: named(&["ZA", "BW"]),
                ..had.clone()
            },
        ),
        (
            "columns",
            Grant {
                columns: named(&["pii"]),
                ..had.clone()
            },
        ),
        (
            "files",
            Grant {
                files: Some(named(&["a"])),
                ..had.clone()
            },
        ),
        ("no files", Grant { files: None, ..had.clone() }),
        (
            "expiry",
            Grant {
                expires: Some(FIXTURE_EXPIRY - 1),
                ..had.clone()
            },
        ),
        (
            "online",
            Grant {
                unlock_token: Some(token.clone()),
                ..had.clone()
            },
        ),
        (
            "every partition",
            Grant {
                rows: named(&["ZA", "BW", "NA"]),
                ..had_online.clone()
            },
        ),
        (
            "every column",
            Grant {
                columns: named(&["*", "pii"]),
                ..had_online.clone()
            },
        ),
        (
            "an expiry",
            Grant {
                expires: Some(FIXTURE_EXPIRY),
                ..had_online.clone()
            },
        ),
        (
            "another token",
            Grant {
                unlock_token: Some(other),
                ..had_online.clone()
            },
        ),
    ];
    for (what, grant) in narrower {
        let given = Append {
            insert: vec![all[200].clone()],
            ..granting(vec![grant])
        };
        let error = append(&path, &given).unwrap_err();
        assert!(
            matches!(&error, Error::Validation(text) if text.contains(if what == "another token" { "another unlock token" } else { "narrower than before" })),
            "{what}: {error}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "{what}: the file stays");
    }
    let wider = [
        ("the same", had.clone()),
        ("the same, online", had_online.clone()),
        (
            "later",
            Grant {
                expires: Some(FIXTURE_EXPIRY + year),
                ..had.clone()
            },
        ),
        (
            "all rows",
            Grant {
                rows: Granted::All,
                expires: None,
                ..had.clone()
            },
        ),
        (
            "all",
            Grant {
                rows: Granted::All,
                columns: Granted::All,
                files: Some(Granted::All),
                expires: None,
                ..had.clone()
            },
        ),
        (
            "no token given",
            Grant {
                unlock_token: None,
                ..had_online.clone()
            },
        ),
    ];
    for (what, grant) in wider {
        append(&path, &granting(vec![grant])).unwrap_or_else(|error| panic!("{what}: {error}"));
        open_as(&path, "key").verify().unwrap();
    }
    assert_eq!(told(&path, &key, None).unwrap().0.len(), 100);
    // An online key stays one: without a token in its new grant, it keeps the one it has.
    assert!(told(&path, &online, None).is_none());
    assert_eq!(told(&path, &online, Some(&token)).unwrap().0.len(), 100);
}

/// Grants that make no sense are refused, before or after the file was changed: it is as it was.
#[test]
fn grants_an_append_cannot_give_are_refused() {
    let folder = Folder::new();
    let path = folder.copy("js-files-access.jzm");
    let before = std::fs::read(&path).unwrap();
    let key = generate_access_key(&test_key("key")).unwrap();
    let theirs = generate_access_key(&jazmin::generate_key().unwrap()).unwrap();
    let grant = |key: &str| Grant {
        key: key.into(),
        ..Grant::default()
    };
    let cases = [
        (vec![grant(&key), grant(&key)], "granted twice"),
        (vec![grant(&theirs)], "different owner key"),
        (vec![grant(&test_key("key"))], "must be an access key"),
        (
            vec![Grant {
                columns: named(&["pay"]),
                ..grant(&key)
            }],
            "unknown column group 'pay'",
        ),
    ];
    for (grants, message) in cases {
        let error = append(&path, &granting(grants)).unwrap_err();
        assert!(error.to_string().contains(message), "{message}: {error}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{message}");
    }
    for (name, owner) in [("js-plain.jzm", None), ("js-key.jzm", Some(test_key("key")))] {
        let path = folder.copy(name);
        let before = std::fs::read(&path).unwrap();
        let error = append(
            &path,
            &Append {
                key: owner,
                ..granting(vec![grant(&key)])
            },
        )
        .unwrap_err();
        assert!(
            matches!(&error, Error::Validation(text) if text.contains("only to files shared")),
            "{name}: {error}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "{name}");
    }
}

/// A grant that has expired can be given again, for longer; one given with a time that has passed opens nothing.
#[test]
fn an_expired_key_is_granted_again() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("expired.jzm");
    let mut shared = shared_options(&options, 1_600_000_000_000);
    shared.created = Some(1_500_000_000_000);
    write(&path, &columns, &all[..50], &shared);
    let erin = |expires| Grant {
        key: test_key("erin"),
        columns: named(&["*"]),
        expires,
        ..Grant::default()
    };
    assert!(told(&path, &test_key("erin"), None).is_none());
    let done = append(&path, &granting(vec![erin(Some(FIXTURE_EXPIRY))])).unwrap();
    assert_eq!(done.expired_grants_removed, 0);
    assert_eq!(told(&path, &test_key("erin"), None).unwrap().0.len(), 50);
    let gone = Grant {
        key: generate_access_key(&test_key("key")).unwrap(),
        expires: Some(1_600_000_000_000),
        ..Grant::default()
    };
    append(&path, &granting(vec![gone.clone()])).unwrap();
    assert!(told(&path, &gone.key, None).is_none());
}

/// Masked columns and locks stay, and a key granted a masked column is told of it as one that had it from the start. A
/// grant given again as it was first given is as wide as it was: the columns that go with a mask are added to it.
#[test]
fn an_append_grants_masked_columns() {
    for name in ["js-masks-access.jzm", "dotnet-masks-access.jzm", "rust-masks-access.jzm"] {
        let folder = Folder::new();
        let path = folder.copy(name);
        let key = generate_access_key(&test_key("key")).unwrap();
        let bob = Grant {
            key: test_key("bob"),
            rows: named(&["ZA"]),
            columns: named(&["*", "mask.score", "mask.name"]),
            label: Some("Bob".into()),
            ..Grant::default()
        };
        // Without the feature, a writer that does not know masks would write the file without them (spec 12).
        let features = open_as(&path, "key").writer_features().to_vec();
        assert!(features.iter().any(|feature| feature == "masked-columns"), "{name}");
        let before = told(&path, &test_key("bob"), None).unwrap();
        append(
            &path,
            &granting(vec![
                bob.clone(),
                Grant {
                    key: key.clone(),
                    ..bob.clone()
                },
            ]),
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        open_as(&path, "key").verify().unwrap();
        assert_eq!(open_as(&path, "key").writer_features(), features, "{name}");
        assert_eq!(told(&path, &test_key("bob"), None).unwrap(), before, "{name}");
        assert_eq!(told(&path, &key, None).unwrap(), before, "{name}");
        let options = OpenOptions {
            access_state: AccessState::Off,
            ..OpenOptions::key(key.clone())
        };
        let reader = Reader::open_path_with(&path, &options).unwrap();
        assert!(
            !reader.table(None).unwrap().columns().iter().any(|column| column.name == "score"),
            "{name}: behind its lock"
        );
        reader.unlock("scores", Some("see-scores"), None).unwrap();
        assert!(reader.table(None).unwrap().columns().iter().any(|column| column.name == "score"), "{name}");
        let less = Grant {
            columns: named(&["*", "mask.score"]),
            ..bob
        };
        assert!(append(&path, &granting(vec![less])).unwrap_err().to_string().contains("narrower"), "{name}");
    }
}

/// A key is not granted a group with a saved shape that uses a column it cannot see (spec 6.8).
#[test]
fn a_grant_that_shows_a_shape_the_key_cannot_run_is_refused() {
    let (columns, all, options) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("shape.jzm");
    let mut shared = shared_options(&options, FIXTURE_EXPIRY);
    shared.shapes = vec![SaveShape {
        groups: vec!["finance".into()],
        ..SaveShape::new("list", Json::parse(r#"{"$rows": "balance"}"#).unwrap())
    }];
    write(&path, &columns, &all[..50], &shared);
    let before = std::fs::read(&path).unwrap();
    let mut grant = Grant {
        key: generate_access_key(&test_key("key")).unwrap(),
        columns: named(&["*"]),
        files: Some(named(&["finance"])),
        ..Grant::default()
    };
    let error = append(&path, &granting(vec![grant.clone()])).unwrap_err();
    assert!(matches!(&error, Error::Validation(text) if text.contains("file group 'finance'")), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    grant.columns = Granted::All;
    append(&path, &granting(vec![grant.clone()])).unwrap();
    let options = OpenOptions {
        access_state: AccessState::Off,
        ..OpenOptions::key(grant.key)
    };
    assert_eq!(Reader::open_path_with(&path, &options).unwrap().shapes().unwrap().len(), 1);
}

/// `spec/fixtures/edit-limits/rust-edit-limits-granted.jzm`: `js-edit-limits.jzm` after an append that grants Erin a ward
/// with a limit of her own, and Carol a second ward: she keeps the limit she had. The JavaScript library makes the same
/// append in its tests and compares; .NET reads it. `JAZMIN_WRITE_FIXTURES=1` writes it again.
#[test]
fn a_key_keeps_its_limit_when_it_is_granted_more() {
    let folder = Folder::new();
    std::fs::create_dir_all(folder.0.join("edit-limits")).unwrap();
    let path = folder.copy("edit-limits/js-edit-limits.jzm");
    let given = vec![
        Grant {
            key: test_key("erin"),
            rows: named(&["W2"]),
            label: Some("Ward 2".into()),
            edit: Some(EditLimit {
                columns: Some(vec!["ackAction".into()]),
                add: Some(false),
                delete: Some(false),
            }),
            ..Grant::default()
        },
        Grant {
            key: test_key("carol"),
            rows: named(&["W1", "W2"]),
            label: Some("Read only".into()),
            ..Grant::default()
        },
    ];
    append(&path, &granting(given)).unwrap();
    let written = fixture("edit-limits/rust-edit-limits-granted.jzm");
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, &written).unwrap();
    }
    for path in [&path, &written] {
        open_as(path, "key").verify().unwrap();
        assert_eq!(open_as(path, "key").writer_features(), ["edit-limits"]);
        assert_eq!(ids_of(&seen(path, "erin", None)), ["A-3"]);
        assert_eq!(ids_of(&seen(path, "carol", None)), ["A-1", "A-2", "A-3"]);
        let set = |key: &str, column: &str| {
            let text = |value: &str| Value::String(value.into());
            let changes = Changes {
                update: vec![vec![("ack".into(), text("A-3")), (column.into(), text("x"))]],
                ..Changes::default()
            };
            write_changes(&open_as(path, key), &changes, None, None).is_ok()
        };
        assert!(set("erin", "ackAction") && !set("erin", "ackNote"));
        assert!(set("bob", "ackAction") && set("sally", "ackNote") && !set("sally", "ackAction"));
        assert!(!set("carol", "ackNote") && !set("carol", "ackAction"), "her limit is kept");
    }
    // A limit may only narrow what the document lets change.
    let wider = Grant {
        key: test_key("erin"),
        rows: named(&["W2"]),
        edit: Some(EditLimit {
            columns: Some(vec!["result".into()]),
            ..EditLimit::default()
        }),
        ..Grant::default()
    };
    assert!(append(&path, &granting(vec![wider]))
        .unwrap_err()
        .to_string()
        .contains("'result' isn't an editable column"));
}
