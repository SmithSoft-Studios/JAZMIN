//! Appends (spec 11.2): rows added after a file's last trailer, rows deleted and upserted, as the JavaScript and .NET
//! libraries append them; the file before it unchanged but for its flags.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jazmin::{append, Append, Appended, Appending, Column, Error, Json, OpenOptions, Query, Reader, Type, Value, WriteOptions, Writer};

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
            deleted_row_count: 10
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
            deleted_row_count: 4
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

    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    let shared = folder.copy("js-access.jzm");
    let bytes = std::fs::read(&shared).unwrap();
    let given = Append {
        key: keys.get("key").and_then(Json::as_str).map(str::to_owned),
        insert: Vec::new(),
        ..Append::default()
    };
    assert!(matches!(append(&shared, &given), Err(Error::Unsupported(m)) if m.contains("shared")));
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
