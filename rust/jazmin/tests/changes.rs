//! Change files (spec 7.9): made by the core as the JavaScript and .NET libraries make them, and theirs applied by the
//! core; changes held when a row changed since the sender's copy, and refused when the document does not allow them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jazmin::{
    append, apply_changes, update, write_changes, Access, Append, Applied, ApplyOptions, ChangedColumn, Changes, Column, ColumnGroup, ConflictKind, EditLimit,
    EditSettings, Error, FileLock, Grant, Granted, Json, Mask, OpenOptions, Package, Query, Reader, StoreFile, Type, Update, Value, WriteOptions, Writer,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
}

fn test_key() -> String {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    keys.get("key").and_then(Json::as_str).unwrap().to_owned()
}

/// A folder of its own for each test, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("jazmin-changes-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn copy(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::copy(fixture(name), &path).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn named(values: &[(&str, Value)]) -> Vec<(String, Value)> {
    values.iter().map(|(name, value)| ((*name).to_owned(), value.clone())).collect()
}

/// EDIT_CHANGES of js/test/fixture-helpers.js.
fn edit_changes() -> Changes {
    Changes {
        update: vec![named(&[
            ("claim", text("C-1")),
            ("status", text("paid")),
            ("amount", Value::Decimal("99.95".into())),
            ("due", Value::DateTime(1_793_491_200_000)),
        ])],
        add: vec![named(&[
            ("claim", text("C-9")),
            ("region", text("B")),
            ("status", text("new")),
            ("note", text("from the document")),
        ])],
        delete: vec![named(&[("claim", text("C-2"))])],
    }
}

/// EDIT_AFTER of js/test/fixture-helpers.js: the rows once the changes are applied, by claim.
fn edit_after() -> Vec<Vec<Value>> {
    vec![
        vec![
            text("C-1"),
            text("A"),
            text("paid"),
            Value::Decimal("99.95".into()),
            Value::DateTime(1_793_491_200_000),
            Value::Null,
        ],
        vec![text("C-3"), text("B"), text("closed"), Value::Decimal("7.25".into()), Value::Null, Value::Null],
        vec![text("C-9"), text("B"), text("new"), Value::Null, Value::Null, text("from the document")],
    ]
}

fn keyed() -> ApplyOptions {
    ApplyOptions {
        key: Some(test_key()),
        ..ApplyOptions::default()
    }
}

fn rows_by_claim(path: &Path, key: Option<String>) -> Vec<Vec<Value>> {
    let options = key.map(OpenOptions::key).unwrap_or_default();
    let reader = Reader::open_path_with(path, &options).unwrap();
    reader.verify().unwrap();
    let mut rows = reader.table(None).unwrap().rows(&Query::default()).unwrap().rows;
    rows.sort_by(|a, b| format!("{:?}", a[0]).cmp(&format!("{:?}", b[0])));
    rows
}

fn applied(updated: u64, added: u64, deleted: u64, file_changed: bool) -> Applied {
    Applied {
        file_changed,
        updated,
        added,
        deleted,
        ..Applied::default()
    }
}

/// `spec/fixtures/rust-edit-changes.jzm`: EDIT_CHANGES made on `rust-edit-key.jzm` by the core, as
/// `js-edit-changes.jzm` was made on `js-edit-key.jzm`. The JavaScript and .NET tests apply it to the core's document;
/// the core applies it, and the JavaScript change file, to both documents.
#[test]
fn the_change_file_is_the_one_the_other_libraries_make() {
    let source = Reader::open_path_with(fixture("rust-edit-key.jzm"), &OpenOptions::key(test_key())).unwrap();
    let made = write_changes(&source, &edit_changes(), Some(&test_key()), None).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::write(fixture("rust-edit-changes.jzm"), &made).unwrap();
    }
    // Its columns, rows and metadata are those of the JavaScript library's, but for the file it was made on.
    let ours = Reader::open_with(made.clone(), &OpenOptions::key(test_key())).unwrap();
    let theirs = Reader::open_path_with(fixture("js-edit-changes.jzm"), &OpenOptions::key(test_key())).unwrap();
    let (a, b) = (ours.table(None).unwrap(), theirs.table(None).unwrap());
    assert_eq!(a.columns(), b.columns());
    assert_eq!(a.rows(&Query::default()).unwrap().rows, b.rows(&Query::default()).unwrap().rows);
    let meta = |reader: &Reader| {
        let mut meta = reader.metadata().get("jazmin.changes").unwrap().as_object().unwrap().to_vec();
        meta.retain(|(name, _)| name != "file" && name != "based");
        meta
    };
    assert_eq!(meta(&ours), meta(&theirs));
    let based = ours.metadata().get("jazmin.changes").and_then(|meta| meta.get("based")).unwrap();
    assert_eq!(based.get("appendCount"), Some(&Json::Number("0".into())));
    assert!(based.get("writtenAt").and_then(Json::as_str).unwrap().ends_with('Z'));
    assert!(
        matches!(Reader::open_with(made.clone(), &OpenOptions::default()), Err(Error::Key(_))),
        "sealed with the file's key"
    );

    let folder = Folder::new();
    for (document, change, changed) in [
        ("rust-edit-key.jzm", made.clone(), false),
        ("rust-edit-key.jzm", std::fs::read(fixture("js-edit-changes.jzm")).unwrap(), true),
        ("js-edit-key.jzm", std::fs::read(fixture("js-edit-changes.jzm")).unwrap(), false),
        ("js-edit-key.jzm", made.clone(), true),
    ] {
        let path = folder.copy(document);
        assert_eq!(apply_changes(&path, &change, &keyed()).unwrap(), applied(1, 1, 1, changed), "{document}");
        assert_eq!(rows_by_claim(&path, Some(test_key())), edit_after(), "{document}");
        std::fs::remove_file(&path).unwrap();
    }
    if let Ok(theirs) = std::fs::read(fixture("rust-edit-changes.jzm")) {
        let path = folder.copy("rust-edit-key.jzm");
        assert_eq!(apply_changes(&path, &theirs, &keyed()).unwrap(), applied(1, 1, 1, false));
    }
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

/// A document of people that changes its rows: id (the key), name (can't be empty) and score.
fn people(path: &Path, edit: EditSettings, sorted: bool) {
    let options = WriteOptions {
        package: Some(Package {
            edit: Some(edit),
            ..Package::default()
        }),
        sorted_by: if sorted { vec!["id".into()] } else { Vec::new() },
        chunk_rows: 2,
        ..WriteOptions::default()
    };
    let columns = vec![
        column("id", Type::Int, false),
        column("name", Type::String, false),
        column("score", Type::Float, true),
    ];
    let mut writer = Writer::new(std::fs::File::create(path).unwrap(), columns, &options).unwrap();
    for id in [10, 20, 30, 40] {
        writer
            .write_row(vec![Value::Int(id), text(&format!("p{id}")), Value::Float(id as f64 / 10.0)])
            .unwrap();
    }
    writer.finish().unwrap();
}

fn everything() -> EditSettings {
    EditSettings {
        key: vec!["id".into()],
        columns: vec!["name".into(), "score".into()],
        add: Some(true),
        delete: Some(true),
        ..EditSettings::default()
    }
}

fn folder_names(folder: &Folder) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&folder.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn open(path: &Path) -> Reader {
    Reader::open_path(path).unwrap()
}

/// The rows' ids and names, by id: an append puts changed rows after the others.
fn ids_and_names(path: &Path) -> Vec<(i64, String)> {
    let reader = open(path);
    let mut rows: Vec<(i64, String)> = reader
        .table(None)
        .unwrap()
        .rows(&Query::default())
        .unwrap()
        .rows
        .into_iter()
        .map(|row| match (&row[0], &row[1]) {
            (Value::Int(id), Value::String(name)) => (*id, name.clone()),
            other => panic!("{other:?}"),
        })
        .collect();
    rows.sort();
    rows
}

#[test]
fn rows_changed_since_the_senders_copy_are_held() {
    let folder = Folder::new();
    let path = folder.0.join("people.jzm");
    people(&path, everything(), false);
    let sender = open(&path);
    let change = write_changes(
        &sender,
        &Changes {
            update: vec![
                named(&[("id", Value::Int(10)), ("name", text("ten"))]),
                named(&[("id", Value::Int(20)), ("score", Value::Float(9.0))]),
            ],
            add: vec![named(&[("id", Value::Int(50)), ("name", text("fifty"))])],
            delete: vec![named(&[("id", Value::Int(30))]), named(&[("id", Value::Int(40))])],
        },
        None,
        None,
    )
    .unwrap();
    drop(sender);
    // Meanwhile the owner changed row 10's name and row 30's score, added 50 and deleted 40.
    let meanwhile = write_changes(
        &open(&path),
        &Changes {
            update: vec![
                named(&[("id", Value::Int(10)), ("name", text("TEN")), ("score", Value::Float(5.0))]),
                named(&[("id", Value::Int(30)), ("score", Value::Null)]),
            ],
            add: vec![named(&[("id", Value::Int(50)), ("name", text("owner's"))])],
            delete: vec![named(&[("id", Value::Int(40))])],
        },
        None,
        None,
    )
    .unwrap();
    assert_eq!(apply_changes(&path, &meanwhile, &ApplyOptions::default()).unwrap(), applied(2, 1, 1, false));
    let before = std::fs::read(&path).unwrap();

    let dry = ApplyOptions {
        dry_run: true,
        ..ApplyOptions::default()
    };
    let result = apply_changes(&path, &change, &dry).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before, "a dry run writes nothing");
    assert_eq!((result.updated, result.added, result.deleted), (1, 0, 0), "only row 20's score goes in");
    assert!(result.refused.is_empty());
    type Held = (String, Vec<(String, Value)>, ConflictKind);
    let kinds: Vec<Held> = result.conflicts.iter().map(|c| (c.op.clone(), c.key.clone(), c.kind)).collect();
    assert_eq!(
        kinds,
        [
            ("add".to_owned(), named(&[("id", Value::Int(50))]), ConflictKind::Exists),
            ("update".to_owned(), named(&[("id", Value::Int(10))]), ConflictKind::Changed),
            ("delete".to_owned(), named(&[("id", Value::Int(30))]), ConflictKind::Changed),
            ("delete".to_owned(), named(&[("id", Value::Int(40))]), ConflictKind::Missing),
        ]
    );
    assert_eq!(
        result.conflicts[1].columns,
        [ChangedColumn {
            name: "name".into(),
            before: text("p10"),
            wanted: Some(text("ten")),
            now: text("TEN"),
        }],
        "the score the sender did not set is not compared"
    );
    assert_eq!(
        result.conflicts[2].columns,
        [ChangedColumn {
            name: "score".into(),
            before: Value::Float(3.0),
            wanted: None,
            now: Value::Null,
        }]
    );
    assert_eq!(apply_changes(&path, &change, &ApplyOptions::default()).unwrap(), result);
    assert_eq!(
        ids_and_names(&path),
        [(10, "TEN".into()), (20, "p20".into()), (30, "p30".into()), (50, "owner's".into())]
    );

    // Overwriting applies the held changes; a row that is gone stays gone.
    let overwrite = ApplyOptions {
        overwrite: true,
        ..ApplyOptions::default()
    };
    let result = apply_changes(&path, &change, &overwrite).unwrap();
    assert_eq!((result.updated, result.added, result.deleted, result.conflicts.len()), (3, 0, 1, 1));
    assert_eq!(ids_and_names(&path), [(10, "ten".into()), (20, "p20".into()), (50, "fifty".into())]);
}

#[test]
fn what_the_document_does_not_allow_is_refused_when_applied() {
    let folder = Folder::new();
    let sender = folder.0.join("sender.jzm");
    people(&sender, everything(), false);
    let change = write_changes(
        &open(&sender),
        &Changes {
            update: vec![
                named(&[("id", Value::Int(10)), ("score", Value::Float(1.0))]),
                named(&[("id", Value::Int(20)), ("name", text("twenty"))]),
            ],
            add: vec![named(&[("id", Value::Int(50)), ("score", Value::Float(5.0))])],
            delete: vec![named(&[("id", Value::Int(30))])],
        },
        None,
        None,
    );
    // An added row without a name: the sender's document lets it through, as the other libraries' do, and the file's
    // check refuses it.
    let change = change.unwrap();
    // The document as it is now: names only, no deletes.
    let target = folder.0.join("target.jzm");
    people(
        &target,
        EditSettings {
            columns: vec!["name".into()],
            delete: Some(false),
            ..everything()
        },
        false,
    );
    let result = apply_changes(&target, &change, &ApplyOptions::default()).unwrap();
    let refused: Vec<(String, String)> = result.refused.iter().map(|r| (r.op.clone(), r.reason.clone())).collect();
    assert_eq!(
        refused,
        [
            ("add".to_owned(), "column 'score' can't be changed by this sender".to_owned()),
            ("update".to_owned(), "column 'score' can't be changed by this sender".to_owned()),
            ("delete".to_owned(), "the document doesn't allow deleting rows".to_owned()),
        ]
    );
    assert_eq!((result.updated, result.file_changed), (1, true));
    assert_eq!(ids_and_names(&target)[1], (20, "twenty".into()));
    // Added rows must set every column that can't be empty.
    let change = write_changes(
        &open(&sender),
        &Changes {
            add: vec![named(&[("id", Value::Int(60)), ("score", Value::Float(6.0))])],
            ..Changes::default()
        },
        None,
        None,
    )
    .unwrap();
    let result = apply_changes(&sender, &change, &ApplyOptions::default()).unwrap();
    assert_eq!(result.refused[0].reason, "column 'name' can't be empty");
    assert_eq!(result.added, 0);
}

#[test]
fn a_sorted_table_takes_changes_at_their_place() {
    let folder = Folder::new();
    let path = folder.0.join("sorted.jzm");
    people(&path, everything(), true);
    let change = write_changes(
        &open(&path),
        &Changes {
            update: vec![named(&[("id", Value::Int(20)), ("name", text("twenty"))])],
            add: vec![named(&[("id", Value::Int(25)), ("name", text("between"))])],
            ..Changes::default()
        },
        None,
        None,
    )
    .unwrap();
    // The rows go in their place by writing the file again, which keeps the document's settings.
    let settings = open(&path).package().unwrap();
    let mut expected = ids_and_names(&path);
    let result = apply_changes(&path, &change, &ApplyOptions::default()).unwrap();
    assert_eq!((result.updated, result.added, result.file_changed), (1, 1, false));
    let at = expected.iter().position(|(id, _)| *id == 20).unwrap();
    expected[at].1 = "twenty".into();
    expected.insert(at + 1, (25, "between".into()));
    assert_eq!(ids_and_names(&path), expected);
    open(&path).verify().unwrap();
    assert!(settings.is_some() && open(&path).package().unwrap() == settings);
    assert_eq!(folder_names(&folder), ["sorted.jzm"]);
    // Rows that sort at the end are appended.
    let change = write_changes(
        &open(&path),
        &Changes {
            add: vec![named(&[("id", Value::Int(50)), ("name", text("last"))])],
            update: vec![named(&[("id", Value::Int(40)), ("name", text("forty"))])],
            ..Changes::default()
        },
        None,
        None,
    )
    .unwrap();
    assert_eq!(apply_changes(&path, &change, &ApplyOptions::default()).unwrap(), applied(1, 1, 0, false));
    let reader = open(&path);
    let ids: Vec<Value> = reader
        .table(None)
        .unwrap()
        .rows(&Query::default())
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row[0].clone())
        .collect();
    assert_eq!(ids, [10, 20, 25, 30, 40, 50].map(Value::Int), "in order");
}

#[test]
fn changes_that_cannot_be_sent_are_refused_before_a_file_is_made() {
    let folder = Folder::new();
    let path = folder.0.join("people.jzm");
    people(&path, everything(), false);
    let reader = open(&path);
    let refused = |changes: Changes| match write_changes(&reader, &changes, None, None) {
        Err(Error::Validation(message)) => message,
        other => panic!("{other:?}"),
    };
    let row = |values: &[(&str, Value)]| vec![named(values)];
    assert_eq!(refused(Changes::default()), "No changes to save");
    assert_eq!(
        refused(Changes {
            update: row(&[("id", Value::Int(10))]),
            ..Changes::default()
        }),
        "Changes: the update of id 10 changes nothing"
    );
    assert_eq!(
        refused(Changes {
            update: row(&[("name", text("x"))]),
            ..Changes::default()
        }),
        "Changes: a row to update without its key column 'id'"
    );
    assert_eq!(
        refused(Changes {
            update: row(&[("id", Value::Int(10)), ("age", Value::Int(3))]),
            ..Changes::default()
        }),
        "Column 'age' can't be changed through this document"
    );
    assert_eq!(
        refused(Changes {
            delete: row(&[("id", Value::Int(10)), ("name", text("x"))]),
            ..Changes::default()
        }),
        "Changes: give the rows to delete by their key only ('name' isn't a key column)"
    );
    assert_eq!(
        refused(Changes {
            update: row(&[("id", Value::Int(10)), ("name", text("x"))]),
            delete: row(&[("id", Value::Int(10))]),
            ..Changes::default()
        }),
        "Changes: id 10 appears twice: one change per row"
    );
    assert_eq!(
        refused(Changes {
            add: row(&[("id", Value::Int(10)), ("name", text("x"))]),
            ..Changes::default()
        }),
        "A row with id 10 is already there: change it instead"
    );
    assert_eq!(
        refused(Changes {
            update: row(&[("id", Value::Int(11)), ("name", text("x"))]),
            ..Changes::default()
        }),
        "No row with id 11 is visible with this key"
    );
    assert!(matches!(
        write_changes(
            &reader,
            &Changes {
                update: row(&[("id", Value::Int(10)), ("score", text("high"))]),
                ..Changes::default()
            },
            None,
            None
        ),
        Err(Error::Validation(_))
    ));

    let no_deletes = folder.0.join("no-deletes.jzm");
    people(&no_deletes, EditSettings { delete: None, ..everything() }, false);
    assert!(matches!(
        write_changes(&open(&no_deletes), &Changes { delete: row(&[("id", Value::Int(10))]), ..Changes::default() }, None, None),
        Err(Error::Validation(m)) if m == "This document doesn't allow deleting rows"
    ));
    let plain = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    assert!(matches!(
        write_changes(&plain, &Changes::default(), None, None),
        Err(Error::Validation(m)) if m == "This file's document doesn't allow changes (it has no package.edit)"
    ));
    let keyed = Reader::open_path_with(fixture("rust-edit-key.jzm"), &OpenOptions::key(test_key())).unwrap();
    assert!(matches!(
        write_changes(&keyed, &Changes { delete: row(&[("claim", text("C-1"))]), ..Changes::default() }, None, None),
        Err(Error::Validation(m)) if m == "Give the key or password the file opens with, to seal its changes with"
    ));
}

#[test]
fn a_change_file_for_another_document_is_refused() {
    let folder = Folder::new();
    let people_file = folder.0.join("people.jzm");
    people(&people_file, everything(), false);
    let before = std::fs::read(&people_file).unwrap();
    let refused = |change: &[u8], options: &ApplyOptions| match apply_changes(&people_file, change, options) {
        Err(Error::Validation(message)) => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refused(&std::fs::read(fixture("js-plain.jzm")).unwrap(), &ApplyOptions::default()),
        "This is not a change file (version 1)"
    );
    assert_eq!(
        refused(&std::fs::read(fixture("js-edit-changes.jzm")).unwrap(), &ApplyOptions::default()),
        "The change file doesn't open with this file's key: it was made for another file"
    );
    let change = write_changes(
        &open(&people_file),
        &Changes {
            delete: vec![named(&[("id", Value::Int(10))])],
            ..Changes::default()
        },
        None,
        None,
    )
    .unwrap();
    // A document with a key takes change files sealed with it: one that is not is refused.
    let claims = folder.copy("rust-edit-key.jzm");
    assert_eq!(
        match apply_changes(&claims, &change, &keyed()) {
            Err(Error::Validation(message)) => message,
            other => panic!("{other:?}"),
        },
        "The change file doesn't open with this file's key: it was made for another file"
    );
    // Another key.
    let by_name = folder.0.join("by-name.jzm");
    people(
        &by_name,
        EditSettings {
            key: vec!["name".into()],
            columns: vec!["score".into()],
            ..EditSettings::default()
        },
        false,
    );
    assert_eq!(
        match apply_changes(&by_name, &change, &ApplyOptions::default()) {
            Err(Error::Validation(message)) => message,
            other => panic!("{other:?}"),
        },
        "The change file is for table '' by [\"id\"]; this file's document changes '' by [\"name\"]"
    );
    // The same key, another type.
    let other = folder.0.join("other.jzm");
    let options = WriteOptions {
        package: Some(Package {
            edit: Some(EditSettings {
                key: vec!["id".into()],
                columns: vec!["name".into()],
                ..EditSettings::default()
            }),
            ..Package::default()
        }),
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(
        std::fs::File::create(&other).unwrap(),
        vec![column("id", Type::String, false), column("name", Type::Int, true)],
        &options,
    )
    .unwrap();
    writer.write_row(vec![text("10"), Value::Int(1)]).unwrap();
    writer.finish().unwrap();
    assert_eq!(
        match apply_changes(&other, &change, &ApplyOptions::default()) {
            Err(Error::Validation(message)) => message,
            other => panic!("{other:?}"),
        },
        "Column 'id' is int in the change file, string in this file"
    );
    assert_eq!(std::fs::read(&people_file).unwrap(), before);
    let no_edit = folder.copy("js-plain.jzm");
    assert!(matches!(
        apply_changes(&no_edit, &change, &ApplyOptions::default()),
        Err(Error::Validation(m)) if m == "The file doesn't take changes: its document has no package.edit"
    ));
}

/// A change file another program made, with rows the core would not send: each is refused, and the rest applies.
#[test]
fn rows_a_sender_should_not_have_sent_are_refused() {
    let folder = Folder::new();
    let path = folder.0.join("people.jzm");
    people(&path, everything(), false);
    let file_id = {
        let made = write_changes(
            &open(&path),
            &Changes {
                delete: vec![named(&[("id", Value::Int(40))])],
                ..Changes::default()
            },
            None,
            None,
        )
        .unwrap();
        Reader::open_with(made, &OpenOptions::default())
            .unwrap()
            .metadata()
            .get("jazmin.changes")
            .unwrap()
            .get("file")
            .cloned()
            .unwrap()
    };
    let columns = vec![
        column("jazmin.op", Type::String, false),
        column("jazmin.set", Type::Json, true),
        column("id", Type::Int, true),
        column("name", Type::String, true),
        column("jazmin.before.name", Type::String, true),
    ];
    let meta = Json::parse(&format!(
        r#"{{"jazmin.changes": {{"version": 1, "file": {file_id}, "table": "", "key": ["id"], "columns": ["name"], "sender": null,
            "based": {{"writtenAt": "2026-12-18T00:00:00.000Z", "appendCount": 0}}}}}}"#
    ))
    .unwrap();
    let options = WriteOptions {
        metadata: Some(meta),
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(Vec::new(), columns, &options).unwrap();
    let names = |list: &str| Value::Json(Json::parse(list).unwrap());
    for row in [
        vec![text("update"), names(r#"["name"]"#), Value::Null, text("nobody"), text("p10")],
        vec![text("rename"), names(r#"["name"]"#), Value::Int(10), text("x"), text("p10")],
        vec![text("update"), Value::Null, Value::Int(20), text("x"), text("p20")],
        vec![text("update"), names(r#"["name"]"#), Value::Int(30), text("thirty"), text("p30")],
    ] {
        writer.write_row(row).unwrap();
    }
    let change = writer.finish().unwrap();
    let result = apply_changes(&path, &change, &ApplyOptions::default()).unwrap();
    let refused: Vec<(String, String)> = result.refused.iter().map(|r| (r.op.clone(), r.reason.clone())).collect();
    assert_eq!(
        refused,
        [
            ("update".to_owned(), "no key".to_owned()),
            ("rename".to_owned(), "unknown operation 'rename'".to_owned()),
            ("update".to_owned(), "no list of the columns it sets".to_owned()),
        ]
    );
    assert_eq!((result.updated, result.file_changed), (1, false));
    assert_eq!(ids_and_names(&path)[2], (30, "thirty".into()));
}

fn access_key(name: &str) -> String {
    let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    keys.get(name).and_then(Json::as_str).unwrap().to_owned()
}

fn acks(values: &[(&str, &str)]) -> Vec<(String, Value)> {
    values.iter().map(|(name, value)| ((*name).to_owned(), text(value))).collect()
}

/// `spec/fixtures/edit-limits/rust-edit-limits-sent.jzm`: bob's changes to `js-edit-limits.jzm`, sealed with his
/// submission key (spec 7.8). The JavaScript and .NET tests apply it with the owner key.
#[test]
fn an_access_key_holder_sends_changes_to_a_shared_file() {
    let file = fixture("edit-limits/js-edit-limits.jzm");
    let bob = Reader::open_path_with(&file, &OpenOptions::key(access_key("bob"))).unwrap();
    let changes = Changes {
        update: vec![acks(&[("ack", "A-1"), ("ackAction", "acknowledged"), ("ackNote", "seen")])],
        add: vec![acks(&[("ack", "A-9"), ("ward", "W2"), ("ackNote", "from the ward")])],
        delete: vec![acks(&[("ack", "A-2")])],
    };
    let made = write_changes(&bob, &changes, None, None).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::write(fixture("edit-limits/rust-edit-limits-sent.jzm"), &made).unwrap();
    }
    // A key or a password given is not used: the submission key seals it.
    assert!(write_changes(&bob, &changes, Some(&access_key("key")), None).is_ok());
    for key in ["key", "bob"] {
        assert!(Reader::open_with(made.clone(), &OpenOptions::key(access_key(key))).is_err(), "{key}");
    }
}

#[test]
fn a_keys_limit_narrows_what_it_sends() {
    let file = fixture("edit-limits/js-edit-limits.jzm");
    let refused = |key: &str, file: &Path, changes: Changes| match write_changes(
        &Reader::open_path_with(file, &OpenOptions::key(access_key(key))).unwrap(),
        &changes,
        None,
        None,
    ) {
        Err(Error::Validation(message)) => message,
        other => panic!("{other:?}"),
    };
    // Sally may set ackNote only, and neither add nor delete.
    let update = |column: &str| Changes {
        update: vec![acks(&[("ack", "A-1"), (column, "x")])],
        ..Changes::default()
    };
    assert_eq!(
        refused("sally", &file, update("ackAction")),
        "Column 'ackAction' can't be changed with this key"
    );
    assert_eq!(
        refused("sally", &file, update("result")),
        "Column 'result' can't be changed through this document"
    );
    assert_eq!(
        refused(
            "sally",
            &file,
            Changes {
                add: vec![acks(&[("ack", "A-9"), ("ward", "W1")])],
                ..Changes::default()
            }
        ),
        "This key can't add rows"
    );
    assert_eq!(
        refused(
            "sally",
            &file,
            Changes {
                delete: vec![acks(&[("ack", "A-2")])],
                ..Changes::default()
            }
        ),
        "This key can't delete rows"
    );
    let sally = Reader::open_path_with(&file, &OpenOptions::key(access_key("sally"))).unwrap();
    assert!(write_changes(&sally, &update("ackNote"), None, None).is_ok());
    // Carol may send nothing.
    assert_eq!(refused("carol", &file, update("ackNote")), "This key can't send changes to this document");
    // Sally's limit lost, as an older release's append leaves it: she may send nothing.
    let lost = fixture("edit-limits/js-edit-limits-lost.jzm");
    assert_eq!(
        refused("sally", &lost, update("ackNote")),
        "This key's limits were lost: ask the file's owner to grant it again"
    );
    assert!(write_changes(
        &Reader::open_path_with(&lost, &OpenOptions::key(access_key("bob"))).unwrap(),
        &update("ackNote"),
        None,
        None
    )
    .is_ok());
    // The owner changes the file directly.
    let owner = Reader::open_path_with(&file, &OpenOptions::key(access_key("key"))).unwrap();
    match write_changes(&owner, &update("ackNote"), None, None) {
        Err(Error::Validation(message)) => assert_eq!(message, "A shared file's owner changes it directly (update, append), not with a change file"),
        other => panic!("{other:?}"),
    }
}

/// The rows of an edit-limits file, by ack: ward, ackAction, ackNote.
fn acks_of(path: &Path) -> Vec<(String, Vec<Value>)> {
    let reader = Reader::open_path_with(path, &OpenOptions::key(access_key("key"))).unwrap();
    reader.verify().unwrap();
    let mut rows: Vec<(String, Vec<Value>)> = reader
        .table(None)
        .unwrap()
        .rows(&Query::default())
        .unwrap()
        .rows
        .into_iter()
        .map(|row| match &row[0] {
            Value::String(ack) => (ack.clone(), vec![row[1].clone(), row[3].clone(), row[4].clone()]),
            other => panic!("{other:?}"),
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

fn owner_applies() -> ApplyOptions {
    ApplyOptions {
        key: Some(access_key("key")),
        ..ApplyOptions::default()
    }
}

/// `edit-limits/<writer>-edit-limits-changes.jzm`, sally's change file outside her limit, made by hand by the
/// JavaScript and .NET fixtures: applied by the owner as `edit-limits.json` says (spec 7.9.1). On the file whose
/// limits were lost, each change is refused. The core's file (`rust-edit-limits.jzm`) takes the JavaScript library's
/// change file: it was made with the same keys, so its sender's submission key opens it.
#[test]
fn the_other_libraries_limited_change_files_apply_as_the_fixture_says() {
    let limits = Json::parse(&std::fs::read_to_string(fixture("edit-limits/edit-limits.json")).unwrap()).unwrap();
    let applied = limits.get("applied").unwrap();
    let count = |name: &str| applied.get(name).and_then(Json::as_f64).unwrap() as u64;
    let folder = Folder::new();
    for writer in ["js", "dotnet", "rust"] {
        let path = folder.0.join(format!("{writer}.jzm"));
        std::fs::copy(fixture(&format!("edit-limits/{writer}-edit-limits.jzm")), &path).unwrap();
        let made_by = if writer == "rust" { "js" } else { writer };
        let change = std::fs::read(fixture(&format!("edit-limits/{made_by}-edit-limits-changes.jzm"))).unwrap();
        let done = apply_changes(&path, &change, &owner_applies()).unwrap();
        assert_eq!(
            (done.updated, done.added, done.deleted),
            (count("updated"), count("added"), count("deleted")),
            "{writer}"
        );
        assert!(done.conflicts.is_empty(), "{writer}");
        let refused: Vec<(String, String, String)> = done
            .refused
            .iter()
            .map(|refusal| (refusal.op.clone(), format!("{:?}", refusal.key[0].1), refusal.reason.clone()))
            .collect();
        let expected: Vec<(String, String, String)> = applied
            .get("refused")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .map(|refusal| {
                let ack = refusal.get("key").and_then(|key| key.get("ack")).and_then(Json::as_str).unwrap();
                (
                    refusal.get("op").and_then(Json::as_str).unwrap().to_owned(),
                    format!("{:?}", text(ack)),
                    refusal.get("reason").and_then(Json::as_str).unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(refused, expected, "{writer}");
        let after = applied.get("after").unwrap();
        for (ack, values) in acks_of(&path) {
            let wanted = after.get(&ack).unwrap();
            let value = |name: &str| wanted.get(name).and_then(Json::as_str).map_or(Value::Null, text);
            assert_eq!(values[1..], [value("ackAction"), value("ackNote")], "{writer} {ack}");
        }
        // The same change file on the file whose limit for sally was lost: every change refused, nothing written. The
        // core writes no such file: it is what an older release's append leaves.
        if writer == "rust" {
            continue;
        }
        let lost = folder.0.join(format!("{writer}-lost.jzm"));
        std::fs::copy(fixture(&format!("edit-limits/{writer}-edit-limits-lost.jzm")), &lost).unwrap();
        let before = std::fs::read(&lost).unwrap();
        let done = apply_changes(&lost, &change, &owner_applies()).unwrap();
        let reason = limits.get("lost").and_then(|lost| lost.get("refused")).and_then(Json::as_str).unwrap();
        assert_eq!((done.updated, done.added, done.deleted), (0, 0, 0), "{writer}");
        assert_eq!(done.refused.len(), 4, "{writer}");
        assert!(done.refused.iter().all(|refusal| refusal.reason == reason), "{writer}: {:?}", done.refused);
        assert_eq!(std::fs::read(&lost).unwrap(), before, "{writer}: nothing was written");
    }
}

/// `edit-limits/rust-edit-limits-sent.jzm`, bob's changes made by the core, applied by the core to the JavaScript
/// and .NET files as their own libraries apply it; and a change file the core makes with sally's key, within her
/// limit, applied too.
#[test]
fn the_owner_applies_change_files_sent_with_an_access_key() {
    let folder = Folder::new();
    let change = std::fs::read(fixture("edit-limits/rust-edit-limits-sent.jzm")).unwrap();
    for writer in ["js", "dotnet"] {
        let path = folder.0.join(format!("{writer}.jzm"));
        std::fs::copy(fixture(&format!("edit-limits/{writer}-edit-limits.jzm")), &path).unwrap();
        let done = apply_changes(&path, &change, &owner_applies()).unwrap();
        assert_eq!((done.updated, done.added, done.deleted), (1, 1, 1), "{writer}");
        assert!(done.conflicts.is_empty() && done.refused.is_empty(), "{writer}: {done:?}");
        assert_eq!(done.file_changed, writer != "js", "{writer}: the change file was made on js-edit-limits.jzm");
        assert_eq!(done.sender.as_ref().map(String::len), Some(16), "{writer}");
        let rows = acks_of(&path);
        let v = |value: Option<&str>| value.map_or(Value::Null, text);
        assert_eq!(
            rows,
            [
                ("A-1".to_owned(), vec![v(Some("W1")), v(Some("acknowledged")), v(Some("seen"))]),
                ("A-3".to_owned(), vec![v(Some("W2")), v(None), v(None)]),
                ("A-9".to_owned(), vec![v(Some("W2")), v(None), v(Some("from the ward"))]),
            ],
            "{writer}"
        );
        // Sally may set ackNote: her change file, made by the core, is applied, and names her as its sender.
        let sally = Reader::open_path_with(&path, &OpenOptions::key(access_key("sally"))).unwrap();
        let note = Changes {
            update: vec![acks(&[("ack", "A-3"), ("ackNote", "isolation started")])],
            ..Changes::default()
        };
        let made = write_changes(&sally, &note, None, None).unwrap();
        drop(sally);
        let done = apply_changes(&path, &made, &owner_applies()).unwrap();
        assert_eq!((done.updated, done.file_changed), (1, false), "{writer}");
        assert_ne!(
            done.sender,
            apply_changes(
                &path,
                &change,
                &ApplyOptions {
                    dry_run: true,
                    ..owner_applies()
                }
            )
            .unwrap()
            .sender
        );
        assert_eq!(acks_of(&path)[1].1[2], text("isolation started"), "{writer}");
    }
}

/// A file with a lock and a masked column takes the changes of its keys too: the changed row is appended, and the lock
/// and the mask stay.
#[test]
fn a_file_with_locks_and_masked_columns_takes_changes() {
    let folder = Folder::new();
    let path = folder.0.join("cards.jzm");
    let options = WriteOptions {
        key: Some(access_key("key")),
        package: Some(Package {
            edit: Some(EditSettings {
                key: vec!["id".into()],
                columns: vec!["kind".into(), "card".into()],
                add: Some(true),
                ..EditSettings::default()
            }),
            ..Package::default()
        }),
        locks: vec![FileLock {
            password: Some("open the cards".into()),
            iterations: 1000,
            ..FileLock::new("cards")
        }],
        access: Some(Access {
            grants: vec![Grant {
                key: access_key("bob"),
                ..Grant::default()
            }],
            masks: vec![Mask {
                rows: Json::parse(r#"{"kind": "secret"}"#),
                ..Mask::new("card", "cards")
            }],
            ..Access::default()
        }),
        ..WriteOptions::default()
    };
    let columns = vec![
        column("id", Type::Int, false),
        column("card", Type::String, true),
        column("kind", Type::String, true),
    ];
    let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns, &options).unwrap();
    for (id, kind) in [(1, "secret"), (2, "open"), (3, "open")] {
        writer.write_row(vec![Value::Int(id), text(&format!("card {id}")), text(kind)]).unwrap();
    }
    let locked = StoreFile {
        path: "terms.txt".into(),
        lock: Some("cards".into()),
        ..StoreFile::default()
    };
    writer.add_file(&locked, b"the terms").unwrap();
    writer.finish().unwrap();

    let bob = || Reader::open_path_with(&path, &OpenOptions::key(access_key("bob"))).unwrap();
    let changes = Changes {
        update: vec![named(&[("id", Value::Int(2)), ("kind", text("secret"))])],
        ..Changes::default()
    };
    let made = write_changes(&bob(), &changes, None, None).unwrap();
    let done = apply_changes(&path, &made, &owner_applies()).unwrap();
    assert_eq!((done.updated, done.added, done.conflicts.len(), done.refused.len()), (1, 0, 0, 0));
    // The row Bob marked secret is masked now, by the mask's rule.
    let values = |reader: &Reader, column: &str| {
        let query = Query {
            select: Some(vec![column.into()]),
            ..Query::default()
        };
        reader.table(None).unwrap().rows(&query).unwrap().rows.into_iter().flatten().collect::<Vec<_>>()
    };
    let reader = bob();
    assert_eq!(values(&reader, "card_unmasked"), [Value::Null, text("card 3"), Value::Null]);
    assert!(values_refused(&reader, "card"));
    assert!(matches!(reader.read_file("terms.txt"), Err(Error::FileLocked(_))));
    reader.unlock("cards", Some("open the cards"), None).unwrap();
    assert_eq!(values(&reader, "card"), [text("card 1"), Value::Null, text("card 2")]);
    assert_eq!(reader.read_file("terms.txt").unwrap(), b"the terms");

    // With the lock open Bob empties a card that is not masked: no old value stays.
    let emptied = Changes {
        update: vec![named(&[("id", Value::Int(3)), ("card", Value::Null)])],
        ..Changes::default()
    };
    let made = write_changes(&reader, &emptied, None, None).unwrap();
    drop(reader);
    assert_eq!(apply_changes(&path, &made, &owner_applies()).unwrap().updated, 1);
    assert_eq!(values(&bob(), "card_unmasked"), [Value::Null, Value::Null, Value::Null]);
}

fn values_refused(reader: &Reader, column: &str) -> bool {
    let query = Query {
        select: Some(vec![column.into()]),
        ..Query::default()
    };
    reader.table(None).unwrap().rows(&query).is_err()
}

// ---- limits per key, written by the core (spec 7.9.1) ----

fn limit_of(value: Option<&Json>) -> Option<EditLimit> {
    let value = value?;
    Some(EditLimit {
        columns: value
            .get("columns")
            .and_then(Json::as_array)
            .map(|columns| columns.iter().map(|column| column.as_str().unwrap().to_owned()).collect()),
        add: value.get("add").and_then(Json::as_bool),
        delete: value.get("delete").and_then(Json::as_bool),
    })
}

/// The file of `edit-limits/edit-limits.json`, written by the core to `path`: its rows, its document (with
/// `package.edit`, or none when `edit` is false) and its grants as the fixture gives them, each then changed by
/// `change` (given the key's name). `groups`: the table's column groups.
fn write_limits(path: &Path, edit: bool, groups: Vec<ColumnGroup>, change: impl Fn(&str, Grant) -> Grant) -> Result<(), Error> {
    write_limits_with(path, edit.then_some(&|settings| settings), groups, change)
}

/// As [`write_limits`], with the document's settings changed by `document` (none when `None`).
fn write_limits_with(
    path: &Path,
    document: Option<&dyn Fn(EditSettings) -> EditSettings>,
    groups: Vec<ColumnGroup>,
    change: impl Fn(&str, Grant) -> Grant,
) -> Result<(), Error> {
    let limits = Json::parse(&std::fs::read_to_string(fixture("edit-limits/edit-limits.json")).unwrap()).unwrap();
    let list = |value: &Json| -> Vec<String> { value.as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect() };
    let columns: Vec<Column> = limits
        .get("columns")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|given| {
            column(
                given.get("name").and_then(Json::as_str).unwrap(),
                Type::String,
                given.get("nullable").and_then(Json::as_bool).unwrap_or(true),
            )
        })
        .collect();
    let settings = limits.get("package").and_then(|package| package.get("edit")).unwrap();
    let grants = limits
        .get("grants")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|grant| {
            let name = grant.get("key").and_then(Json::as_str).unwrap();
            let given = Grant {
                key: access_key(name),
                rows: match grant.get("rows").unwrap() {
                    Json::String(_) => Granted::All,
                    rows => Granted::Named(list(rows)),
                },
                columns: Granted::All,
                label: grant.get("label").and_then(Json::as_str).map(str::to_owned),
                edit: limit_of(grant.get("edit")),
                ..Grant::default()
            };
            change(name, given)
        })
        .collect();
    let options = WriteOptions {
        key: Some(access_key("key")),
        package: Some(Package {
            entry: Some("index.html".into()),
            edit: document.map(|document| {
                document(EditSettings {
                    key: list(settings.get("key").unwrap()),
                    columns: list(settings.get("columns").unwrap()),
                    add: settings.get("add").and_then(Json::as_bool),
                    delete: settings.get("delete").and_then(Json::as_bool),
                    ..EditSettings::default()
                })
            }),
            ..Package::default()
        }),
        access: Some(Access {
            partition_by: limits.get("partitionBy").and_then(Json::as_str).map(str::to_owned),
            column_groups: groups,
            grants,
            masks: Vec::new(),
        }),
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(std::fs::File::create(path).unwrap(), columns.clone(), &options)?;
    let file = limits.get("files").and_then(Json::as_array).unwrap()[0].clone();
    writer.add_file(
        &StoreFile {
            path: file.get("path").and_then(Json::as_str).unwrap().into(),
            ..StoreFile::default()
        },
        file.get("content").and_then(Json::as_str).unwrap().as_bytes(),
    )?;
    for row in limits.get("rows").and_then(Json::as_array).unwrap() {
        writer.write_row(
            columns
                .iter()
                .map(|column| row.get(&column.name).and_then(Json::as_str).map_or(Value::Null, text))
                .collect(),
        )?;
    }
    writer.finish()?;
    Ok(())
}

fn as_given(_: &str, grant: Grant) -> Grant {
    grant
}

fn limit_of_columns(names: &[&str]) -> EditLimit {
    EditLimit {
        columns: Some(names.iter().map(|name| (*name).to_owned()).collect()),
        ..EditLimit::default()
    }
}

/// `edit-limits/rust-edit-limits.jzm`: the file of `edit-limits.json`, its grants' limits written by the core. Each
/// key may send what its limit allows; the JavaScript library's change file for it applies as the fixture says (see
/// `the_other_libraries_limited_change_files_apply_as_the_fixture_says`); the JavaScript and .NET tests read it.
#[test]
fn the_core_writes_limits_per_key() {
    let folder = Folder::new();
    let path = folder.0.join("limits.jzm");
    write_limits(&path, true, Vec::new(), as_given).unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("edit-limits/rust-edit-limits.jzm")).unwrap();
    }
    let limits = Json::parse(&std::fs::read_to_string(fixture("edit-limits/edit-limits.json")).unwrap()).unwrap();
    let owner = Reader::open_path_with(&path, &OpenOptions::key(access_key("key"))).unwrap();
    owner.verify().unwrap();
    assert_eq!(owner.writer_features(), ["edit-limits"]);
    let edit = owner.package().unwrap().unwrap().get("edit").cloned();
    assert_eq!(edit.as_ref(), limits.get("package").and_then(|package| package.get("edit")));
    let sends = |key: &str, changes: &Changes| write_changes(&Reader::open_path_with(&path, &OpenOptions::key(access_key(key))).unwrap(), changes, None, None);
    let update = |column: &str| Changes {
        update: vec![acks(&[("ack", "A-1"), (column, "x")])],
        ..Changes::default()
    };
    let add = Changes {
        add: vec![acks(&[("ack", "A-9"), ("ward", "W1")])],
        ..Changes::default()
    };
    let delete = Changes {
        delete: vec![acks(&[("ack", "A-2")])],
        ..Changes::default()
    };
    let message = |result: Result<Vec<u8>, Error>| match result {
        Err(Error::Validation(message)) => message,
        other => panic!("{other:?}"),
    };
    // Bob has no limit: what the document allows. Sally sets ackNote only, and neither adds nor deletes.
    for changes in [update("ackAction"), update("ackNote"), add.clone(), delete.clone()] {
        assert!(sends("bob", &changes).is_ok());
    }
    assert!(sends("sally", &update("ackNote")).is_ok());
    assert_eq!(
        message(sends("sally", &update("ackAction"))),
        "Column 'ackAction' can't be changed with this key"
    );
    assert_eq!(message(sends("sally", &add)), "This key can't add rows");
    assert_eq!(message(sends("sally", &delete)), "This key can't delete rows");
    // Carol may send nothing.
    assert_eq!(message(sends("carol", &update("ackNote"))), "This key can't send changes to this document");
    // The owner checks a change file against the limit in the owner directory: sally's beyond hers is refused.
    let change = std::fs::read(fixture("edit-limits/js-edit-limits-changes.jzm")).unwrap();
    let done = apply_changes(&path, &change, &owner_applies()).unwrap();
    let wanted = limits
        .get("applied")
        .and_then(|applied| applied.get("refused"))
        .and_then(Json::as_array)
        .unwrap()
        .len();
    assert_eq!(done.refused.len(), wanted, "{done:?}");
}

/// `edit-limits/rust-edit-limits-kept.jzm`: the document's settings allow no more than sally's limit, so it narrows
/// nothing for now, and it is written all the same (spec 7.9.1). In each library's file it holds when an update lets the
/// document allow more again (TASKS H-60).
#[test]
fn a_limit_that_narrows_nothing_for_now_is_kept() {
    let folder = Folder::new();
    let path = folder.0.join("limits.jzm");
    let narrowed = |settings: EditSettings| EditSettings {
        columns: vec!["ackNote".into()],
        add: None,
        delete: None,
        ..settings
    };
    write_limits_with(&path, Some(&narrowed), Vec::new(), |name, grant| Grant {
        edit: grant.edit.filter(|_| name != "carol"),
        ..grant
    })
    .unwrap();
    if std::env::var_os("JAZMIN_WRITE_FIXTURES").is_some() {
        std::fs::copy(&path, fixture("edit-limits/rust-edit-limits-kept.jzm")).unwrap();
    }
    let others = ["js", "dotnet", "rust"].map(|writer| fixture(&format!("edit-limits/{writer}-edit-limits-kept.jzm")));
    let limits = Json::parse(&std::fs::read_to_string(fixture("edit-limits/edit-limits.json")).unwrap()).unwrap();
    let kept = limits.get("kept").unwrap();
    for made in std::iter::once(&path).chain(&others) {
        let path = folder.0.join("widened.jzm");
        std::fs::copy(made, &path).unwrap();
        let features = || {
            Reader::open_path_with(&path, &OpenOptions::key(access_key("key")))
                .unwrap()
                .writer_features()
                .to_vec()
        };
        assert_eq!(features(), ["edit-limits"], "{made:?}");
        let owner = Reader::open_path_with(&path, &OpenOptions::key(access_key("key"))).unwrap();
        assert_eq!(owner.package().unwrap().unwrap().get("edit"), kept.get("edit"), "{made:?}");
        drop(owner);
        let widened = Package {
            entry: Some("index.html".into()),
            edit: Some(EditSettings {
                key: vec!["ack".into()],
                columns: ["ward", "ackAction", "ackNote"].map(String::from).into(),
                add: Some(true),
                delete: Some(true),
                ..EditSettings::default()
            }),
            ..Package::default()
        };
        // An append and an update that change neither, then one that widens the settings.
        let key = Some(access_key("key"));
        let row = ["A-4", "W1", "x"].map(text).into_iter().chain([Value::Null, Value::Null]).collect();
        append(
            &path,
            &Append {
                key: key.clone(),
                insert: vec![row],
                ..Append::default()
            },
        )
        .unwrap();
        assert_eq!(features(), ["edit-limits"], "{made:?}");
        for package in [None, Some(widened)] {
            update(
                &path,
                &Update {
                    key: key.clone(),
                    package,
                    ..Update::default()
                },
            )
            .unwrap();
            assert_eq!(features(), ["edit-limits"], "{made:?}");
        }
        let sends = |key: &str, changes: Changes| {
            let reader = Reader::open_path_with(&path, &OpenOptions::key(access_key(key))).unwrap();
            write_changes(&reader, &changes, None, None)
        };
        let delete = || Changes {
            delete: vec![acks(&[("ack", "A-2")])],
            ..Changes::default()
        };
        let note = Changes {
            update: vec![acks(&[("ack", "A-1"), ("ackNote", "x")])],
            ..Changes::default()
        };
        assert!(sends("sally", note).is_ok(), "{made:?}");
        assert!(sends("bob", delete()).is_ok() && sends("carol", delete()).is_ok(), "{made:?}");
        match sends("sally", delete()) {
            Err(Error::Validation(message)) => assert_eq!(message, "This key can't delete rows", "{made:?}"),
            other => panic!("{made:?}: {other:?}"),
        }
    }
}

/// Limits that can never narrow anything are not written: the file is one without limits. One that can is, whatever
/// the document allows (spec 7.9.1).
#[test]
fn limits_are_written_only_when_they_can_narrow() {
    let folder = Folder::new();
    let path = folder.0.join("limits.jzm");
    let features = |path: &Path| {
        Reader::open_path_with(path, &OpenOptions::key(access_key("key")))
            .unwrap()
            .writer_features()
            .to_vec()
    };
    // Each would narrow settings that allow more, so it is written: every column the document allows, named; and no
    // adding or no deleting, where the document allows neither.
    let neither = |settings: EditSettings| EditSettings {
        add: None,
        delete: None,
        ..settings
    };
    for limit in [
        limit_of_columns(&["ward", "ackAction", "ackNote"]),
        EditLimit {
            add: Some(false),
            ..EditLimit::default()
        },
        EditLimit {
            delete: Some(false),
            ..EditLimit::default()
        },
    ] {
        write_limits_with(&path, Some(&neither), Vec::new(), |_, grant| Grant {
            edit: Some(limit.clone()),
            ..grant
        })
        .unwrap();
        assert_eq!(features(&path), ["edit-limits"], "{limit:?}");
    }
    let wide = EditLimit {
        add: Some(true),
        delete: Some(true),
        columns: None,
    };
    write_limits(&path, true, Vec::new(), |_, grant| Grant {
        edit: Some(wide.clone()),
        ..grant
    })
    .unwrap();
    assert!(features(&path).is_empty());
    let sally = Reader::open_path_with(&path, &OpenOptions::key(access_key("sally"))).unwrap();
    let update = Changes {
        update: vec![acks(&[("ack", "A-1"), ("ackAction", "x")])],
        ..Changes::default()
    };
    assert!(write_changes(&sally, &update, None, None).is_ok());
    write_limits(&path, true, Vec::new(), |_, grant| Grant { edit: None, ..grant }).unwrap();
    assert!(features(&path).is_empty());
    // A limit that only narrows the columns: written. Sally sets ward and ackNote, not ackAction, and adds rows (with
    // those columns) as the document allows.
    write_limits(&path, true, Vec::new(), |name, grant| Grant {
        edit: (name == "sally").then(|| limit_of_columns(&["ward", "ackNote"])),
        ..grant
    })
    .unwrap();
    assert_eq!(features(&path), ["edit-limits"]);
    let sally = Reader::open_path_with(&path, &OpenOptions::key(access_key("sally"))).unwrap();
    match write_changes(&sally, &update, None, None) {
        Err(Error::Validation(message)) => assert_eq!(message, "Column 'ackAction' can't be changed with this key"),
        other => panic!("{other:?}"),
    }
    let add = Changes {
        add: vec![acks(&[("ack", "A-9"), ("ward", "W1"), ("ackNote", "n")])],
        ..Changes::default()
    };
    let added = write_changes(&sally, &add, None, None);
    assert!(added.is_ok(), "{added:?}");
    // A limit that only takes deleting away narrows: written, with its flag alone.
    let no_delete = EditLimit {
        delete: Some(false),
        ..EditLimit::default()
    };
    write_limits(&path, true, Vec::new(), |name, grant| Grant {
        edit: (name == "sally").then(|| no_delete.clone()),
        ..grant
    })
    .unwrap();
    assert_eq!(features(&path), ["edit-limits"]);
    let sally = Reader::open_path_with(&path, &OpenOptions::key(access_key("sally"))).unwrap();
    assert!(write_changes(&sally, &update, None, None).is_ok());
    let delete = Changes {
        delete: vec![acks(&[("ack", "A-2")])],
        ..Changes::default()
    };
    match write_changes(&sally, &delete, None, None) {
        Err(Error::Validation(message)) => assert_eq!(message, "This key can't delete rows"),
        other => panic!("{other:?}"),
    }
    // No document settings: the limits are kept, and the file says it has them.
    write_limits(&path, false, Vec::new(), as_given).unwrap();
    assert_eq!(features(&path), ["edit-limits"]);
    let owner = Reader::open_path_with(&path, &OpenOptions::key(access_key("key"))).unwrap();
    assert_eq!(owner.package().unwrap().unwrap().get("edit"), None);
    write_limits(&path, false, Vec::new(), |_, grant| Grant {
        edit: Some(EditLimit::default()),
        ..grant
    })
    .unwrap();
    assert!(features(&path).is_empty());
}

/// A limit may only narrow the document's settings, within the grant's column groups (spec 7.9.1).
#[test]
fn a_limit_that_widens_is_refused() {
    let folder = Folder::new();
    let path = folder.0.join("limits.jzm");
    let sally = |limit: EditLimit, columns: Granted| {
        move |name: &str, grant: Grant| {
            if name == "sally" {
                Grant {
                    edit: Some(limit.clone()),
                    columns: columns.clone(),
                    ..grant
                }
            } else {
                grant
            }
        }
    };
    let notes = || {
        vec![ColumnGroup {
            name: "notes".into(),
            columns: vec!["ackNote".into()],
        }]
    };
    let refused = |groups: Vec<ColumnGroup>, change: &dyn Fn(&str, Grant) -> Grant| match write_limits(&path, true, groups, change) {
        Err(Error::Validation(message)) => message,
        other => panic!("{other:?}"),
    };
    let grant = "grant 1: edit";
    for (limit, message) in [
        (
            limit_of_columns(&["result"]),
            format!("{grant} can only narrow the document's: 'result' isn't an editable column"),
        ),
        (limit_of_columns(&["ackNote", "ackNote"]), format!("{grant}.columns names a column twice")),
        (limit_of_columns(&[""]), format!("{grant}.columns must be a list of column names")),
    ] {
        assert_eq!(refused(Vec::new(), &sally(limit, Granted::All)), message);
    }
    // In a document that adds and deletes, a limit may allow both; in one that doesn't, it may not.
    let allows = EditLimit {
        add: Some(true),
        delete: Some(true),
        ..EditLimit::default()
    };
    assert!(write_limits(&path, true, Vec::new(), sally(allows.clone(), Granted::All)).is_ok());
    // ackNote in the group 'notes': a grant of it may limit to ackNote; a grant of the columns in no group ('*') may not.
    let named = |names: &[&str]| Granted::Named(names.iter().map(|name| (*name).to_owned()).collect());
    assert!(write_limits(&path, true, notes(), sally(limit_of_columns(&["ackNote"]), named(&["notes"]))).is_ok());
    assert_eq!(
        refused(notes(), &sally(limit_of_columns(&["ackNote"]), named(&["*"]))),
        "grant 1: edit.columns: 'ackNote' isn't in a column group this key sees"
    );
    assert!(write_limits(&path, true, notes(), sally(limit_of_columns(&["ackAction"]), named(&["*"]))).is_ok());
}

/// A document that neither adds nor deletes rows: a limit that allows either is refused.
#[test]
fn a_limit_may_not_allow_what_the_document_does_not() {
    let folder = Folder::new();
    let path = folder.0.join("limits.jzm");
    let with = |limit: EditLimit| {
        move |name: &str, grant: Grant| {
            if name == "sally" {
                Grant {
                    edit: Some(limit.clone()),
                    ..grant
                }
            } else {
                Grant { edit: None, ..grant }
            }
        }
    };
    // Written with a document that allows only changes to columns (no add, no delete).
    let columns_only = |settings: EditSettings| EditSettings {
        add: None,
        delete: None,
        ..settings
    };
    let narrow_document = |limit: EditLimit| write_limits_with(&path, Some(&columns_only), Vec::new(), with(limit));
    for (flag, message) in [("add", "adding"), ("delete", "deleting")] {
        let limit = EditLimit {
            add: Some(flag == "add"),
            delete: Some(flag == "delete"),
            ..EditLimit::default()
        };
        match narrow_document(limit) {
            Err(Error::Validation(text)) => {
                assert_eq!(
                    text,
                    format!("grant 1: edit can only narrow the document's: the document doesn't allow {message} rows")
                )
            }
            other => panic!("{other:?}"),
        }
    }
}

/// Applying takes `<path>.lock` before it reads the file (spec 11.2): rows compared now could change before the write.
/// Another writer at work refuses it; a dry run writes nothing and needs no lock (TASKS H-65).
#[test]
fn applying_takes_the_lock_before_it_reads_the_file() {
    let folder = Folder::new();
    for sorted in [false, true] {
        let path = folder.0.join("people.jzm");
        people(&path, everything(), sorted);
        let changes = Changes {
            update: vec![named(&[("id", Value::Int(10)), ("name", text("ten"))])],
            ..Changes::default()
        };
        let change = write_changes(&open(&path), &changes, None, None).unwrap();
        let lock = folder.0.join("people.jzm.lock");
        std::fs::write(&lock, b"").unwrap();
        for bytes in [&change[..], b"not a change file"] {
            match apply_changes(&path, bytes, &ApplyOptions::default()) {
                Err(Error::Io(error)) => assert!(error.to_string().contains("Another writer"), "{error}"),
                other => panic!("{other:?}"),
            }
        }
        let dry = ApplyOptions {
            dry_run: true,
            ..ApplyOptions::default()
        };
        assert_eq!(apply_changes(&path, &change, &dry).unwrap().updated, 1);
        assert!(lock.exists(), "another writer's lock stays");
        std::fs::remove_file(&lock).unwrap();
        // The lock is given back, also when applying fails; a sorted table is written again under the same lock.
        assert!(apply_changes(&path, b"not a change file", &ApplyOptions::default()).is_err());
        assert_eq!(apply_changes(&path, &change, &ApplyOptions::default()).unwrap().updated, 1);
        assert_eq!(folder_names(&folder), ["people.jzm"]);
        assert_eq!(ids_and_names(&path)[0], (10, "ten".to_owned()));
    }
}
