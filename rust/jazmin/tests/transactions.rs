//! Several calls as one append (GitHub #275): the core transaction API ([`jazmin::begin_append`]) and the batched
//! engine under it ([`jazmin::Appending::apply_calls`], throw and split). The cases mirror the JavaScript and .NET
//! tests (`js/test/transactions.test.js`, `dotnet/tests/Jazmin.Tests/TransactionTests.cs`) so the three libraries
//! give the same results, and one test proves a committed batch is byte-for-byte the file a single `append` writes.

use std::fs;
use std::path::{Path, PathBuf};

use jazmin::{append, begin_append, Append, AppendCall, Appending, ClashMode, Column, Error, Json, Query, Reader, Type, Value, WriteOptions, Writer};

const NOW: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z, so two appends of the same rows write the same bytes

fn dir() -> PathBuf {
    let path = std::env::temp_dir().join(format!("jazmin-tx-{}-{}", std::process::id(), fastish()));
    fs::create_dir_all(&path).unwrap();
    path
}

fn fastish() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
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

fn columns() -> Vec<Column> {
    vec![column("id", Type::Int, false), column("v", Type::String, true)]
}

fn row(id: i64, v: &str) -> Vec<Value> {
    vec![Value::Int(id), Value::String(v.into())]
}

/// A file with rows (id, v) = (1, a), (2, b), (3, c).
fn base(path: &Path, options: WriteOptions) {
    let mut writer = Writer::new(fs::File::create(path).unwrap(), columns(), &options).unwrap();
    for r in [row(1, "a"), row(2, "b"), row(3, "c")] {
        writer.write_row(r).unwrap();
    }
    writer.finish().unwrap();
}

fn plain() -> WriteOptions {
    WriteOptions {
        created: Some(NOW),
        ..WriteOptions::default()
    }
}

/// A call: ("insert" | "upsert", rows) or ("delete", filter).
enum Call {
    Insert(Vec<Vec<Value>>),
    Upsert(Vec<Vec<Value>>),
    Delete(Json),
}

/// The rows (id, v) of a file, in order, with v left out when null (ids must be non-null here).
fn rows_of(path: &Path) -> Vec<(i64, Option<String>)> {
    rows_nullable(path).into_iter().map(|(id, v)| (id.expect("a null id"), v)).collect()
}

/// The rows (id, v) of a file whose id column may be null.
fn rows_nullable(path: &Path) -> Vec<(Option<i64>, Option<String>)> {
    let reader = Reader::open_path(path).unwrap();
    let table = reader.table(None).unwrap();
    table
        .rows(&Query::default())
        .unwrap()
        .rows
        .iter()
        .map(|row| {
            let id = match row[0] {
                Value::Int(n) => Some(n),
                Value::Null => None,
                ref other => panic!("id not an int: {other:?}"),
            };
            let v = match &row[1] {
                Value::String(s) => Some(s.clone()),
                Value::Null => None,
                other => panic!("v not a string: {other:?}"),
            };
            (id, v)
        })
        .collect()
}

/// The same calls, one `append` each: what a transaction must match. Returns the summed (inserted, updated, deleted).
fn sequential(path: &Path, calls: &[Call], key_columns: &[&str]) -> (u64, u64, u64) {
    let mut sums = (0, 0, 0);
    for call in calls {
        let mut options = Append {
            key_columns: key_columns.iter().map(|s| (*s).to_owned()).collect(),
            now: Some(NOW),
            ..Append::default()
        };
        match call {
            Call::Insert(rows) => options.insert = rows.clone(),
            Call::Upsert(rows) => options.upsert = rows.clone(),
            Call::Delete(filter) => options.delete = Some(filter.clone()),
        }
        let r = append(path, &options).unwrap();
        sums = (sums.0 + r.inserted, sums.1 + r.updated, sums.2 + r.deleted);
    }
    sums
}

fn run(tx: &mut jazmin::Transaction, calls: &[Call]) {
    for call in calls {
        match call {
            Call::Insert(rows) => tx.insert(rows.clone()).unwrap(),
            Call::Upsert(rows) => tx.upsert(rows.clone()).unwrap(),
            Call::Delete(filter) => tx.delete(filter.clone()).unwrap(),
        }
    }
}

fn opts(key_columns: &[&str]) -> Append {
    Append {
        key_columns: key_columns.iter().map(|s| (*s).to_owned()).collect(),
        now: Some(NOW),
        ..Append::default()
    }
}

/// Calls that do not see each other's rows: one append writes what the calls would, one after another.
fn independent_calls() -> Vec<Call> {
    vec![
        Call::Insert(vec![row(10, "x"), row(11, "y")]),
        Call::Delete(Json::parse(r#"{"id": 2}"#).unwrap()),
        Call::Upsert(vec![row(3, "C"), row(12, "z")]),
        Call::Insert(vec![row(13, "w")]),
        Call::Delete(Json::parse(r#"{"v": "a"}"#).unwrap()),
        Call::Upsert(vec![row(1, "A")]), // deleted by the call before: added again, as an insert
    ]
}

#[test]
fn a_transaction_commits_its_calls_as_one_append_matching_them_run_in_turn() {
    let dir = dir();
    let expected = dir.join("seq.jzm");
    base(&expected, plain());
    let counts = sequential(&expected, &independent_calls(), &["id"]);

    let path = dir.join("tx.jzm");
    base(&path, plain());
    let mut tx = begin_append(&path, opts(&["id"])).unwrap();
    run(&mut tx, &independent_calls());
    let result = tx.commit().unwrap();

    let want = rows_of(&expected);
    assert_eq!(rows_of(&path), want);
    assert_eq!((result.inserted, result.updated, result.deleted), counts);
    assert_eq!(result.row_count, want.len() as u64);
    assert_eq!(result.append_count, 1);
}

#[test]
fn a_transaction_writes_the_same_bytes_as_one_append_with_the_same_rows() {
    let dir = dir();
    let a = dir.join("a.jzm");
    let b = dir.join("b.jzm");
    base(&a, plain());
    fs::copy(&a, &b).unwrap();
    append(
        &a,
        &Append {
            insert: vec![row(10, "x"), row(11, "y"), row(12, "z")],
            delete: Some(Json::parse(r#"{"id": 2}"#).unwrap()),
            now: Some(NOW),
            ..Append::default()
        },
    )
    .unwrap();

    let mut tx = begin_append(
        &b,
        Append {
            now: Some(NOW),
            ..Append::default()
        },
    )
    .unwrap();
    tx.insert(vec![row(10, "x")]).unwrap();
    tx.delete(Json::parse(r#"{"id": 2}"#).unwrap()).unwrap();
    tx.insert(vec![row(11, "y"), row(12, "z")]).unwrap();
    tx.commit().unwrap();

    assert_eq!(
        fs::read(&a).unwrap(),
        fs::read(&b).unwrap(),
        "a committed batch is byte-for-byte a single append"
    );
}

#[test]
fn a_failing_commit_leaves_the_file_byte_for_byte_and_ends_the_transaction() {
    let dir = dir();
    let path = dir.join("fail.jzm");
    base(&path, plain());
    let before = fs::read(&path).unwrap();
    let mut tx = begin_append(&path, opts(&["id"])).unwrap();
    tx.insert(vec![row(10, "x")]).unwrap();
    tx.delete(Json::parse(r#"{"id": 1}"#).unwrap()).unwrap();
    tx.insert(vec![vec![Value::Int(11), Value::Int(42)]]).unwrap(); // v is not a string

    assert!(matches!(tx.commit(), Err(Error::Validation(_))));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(!path.with_file_name("fail.jzm.lock").exists());
    let failed = |e: Error| matches!(e, Error::Validation(m) if m.contains("failed"));
    assert!(failed(tx.insert(vec![row(12, "z")]).unwrap_err()));
    assert!(failed(tx.commit().unwrap_err()));
}

#[test]
fn rollback_discards_the_calls_and_a_finished_transaction_refuses_more() {
    let dir = dir();
    let path = dir.join("rollback.jzm");
    base(&path, plain());
    let before = fs::read(&path).unwrap();
    let mut tx = begin_append(&path, Append::default()).unwrap();
    tx.insert(vec![row(10, "x")]).unwrap();
    tx.rollback().unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    let rolled = |e: Error| matches!(e, Error::Validation(m) if m.contains("rolled back"));
    assert!(rolled(tx.insert(vec![row(11, "y")]).unwrap_err()));
    assert!(rolled(tx.commit().unwrap_err()));

    let mut done = begin_append(&path, Append::default()).unwrap();
    done.insert(vec![row(10, "x")]).unwrap();
    done.commit().unwrap();
    let committed = |e: Error| matches!(e, Error::Validation(m) if m.contains("committed"));
    assert!(committed(done.delete(Json::parse(r#"{"id": 1}"#).unwrap()).unwrap_err()));
    assert!(committed(done.rollback().unwrap_err()));
}

#[test]
fn dropping_a_transaction_without_commit_discards_it() {
    let dir = dir();
    let path = dir.join("drop.jzm");
    base(&path, plain());
    let before = fs::read(&path).unwrap();
    {
        let mut tx = begin_append(&path, Append::default()).unwrap();
        tx.insert(vec![row(10, "x")]).unwrap();
        // dropped here without commit
    }
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(!path.with_file_name("drop.jzm.lock").exists());
}

#[test]
fn a_transaction_holds_no_lock_until_commit() {
    let dir = dir();
    let path = dir.join("nolock.jzm");
    base(&path, plain());
    let mut tx = begin_append(&path, Append::default()).unwrap();
    tx.insert(vec![row(10, "x")]).unwrap();
    assert!(!path.with_file_name("nolock.jzm.lock").exists());
    append(
        &path,
        &Append {
            insert: vec![row(20, "other")],
            now: Some(NOW),
            ..Append::default()
        },
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(rows_of(&path).iter().map(|(id, _)| *id).collect::<Vec<_>>(), [1, 2, 3, 20, 10]);
}

#[test]
fn a_transaction_refuses_a_call_that_would_see_a_row_an_earlier_call_adds() {
    let dir = dir();
    for (calls, needle) in [
        (
            vec![Call::Insert(vec![row(10, "x")]), Call::Delete(Json::parse(r#"{"id": 10}"#).unwrap())],
            "call 2 (delete) matches a row that call 1 (insert) adds",
        ),
        (
            vec![Call::Insert(vec![row(10, "x")]), Call::Upsert(vec![row(10, "y")])],
            "call 2 (upsert) has the key of a row that call 1 (insert) adds",
        ),
        (
            vec![Call::Upsert(vec![row(10, "x")]), Call::Upsert(vec![row(10, "y")])],
            "call 2 (upsert) has the key of a row that call 1 (upsert) adds",
        ),
    ] {
        let path = dir.join(format!("clash-{}.jzm", fastish()));
        base(&path, plain());
        let before = fs::read(&path).unwrap();
        let mut tx = begin_append(&path, opts(&["id"])).unwrap();
        run(&mut tx, &calls);
        match tx.commit() {
            Err(Error::Validation(message)) => assert!(message.contains(needle), "got: {message}"),
            other => panic!("expected a clash, got {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), before, "a refused commit writes nothing");
    }

    // Not clashes: a delete before the insert, and a later insert of a key an earlier upsert wrote.
    let path = dir.join("fine.jzm");
    base(&path, plain());
    let mut tx = begin_append(&path, opts(&["id"])).unwrap();
    tx.delete(Json::parse(r#"{"id": 10}"#).unwrap()).unwrap();
    tx.insert(vec![row(10, "x")]).unwrap();
    tx.upsert(vec![row(11, "y")]).unwrap();
    tx.insert(vec![row(11, "z")]).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        rows_of(&path),
        [
            (1, Some("a".into())),
            (2, Some("b".into())),
            (3, Some("c".into())),
            (10, Some("x".into())),
            (11, Some("y".into())),
            (11, Some("z".into()))
        ]
    );
}

#[test]
fn upserts_the_last_row_for_a_key_in_a_call_wins_and_an_empty_key_is_a_key() {
    let dir = dir();
    let nullable = vec![column("id", Type::Int, true), column("v", Type::String, true)];
    let start = |name: &str| {
        let path = dir.join(name);
        let mut writer = Writer::new(fs::File::create(&path).unwrap(), nullable.clone(), &plain()).unwrap();
        writer.write_row(vec![Value::Null, Value::String("n".into())]).unwrap();
        writer.write_row(row(1, "a")).unwrap();
        writer.finish().unwrap();
        path
    };
    let calls = vec![
        Call::Upsert(vec![row(1, "b"), vec![Value::Null, Value::String("m".into())], row(1, "c")]), // id 1 once, as "c"
        Call::Insert(vec![row(2, "x")]),
    ];
    let expected = start("seq.jzm");
    let counts = sequential(&expected, &calls, &["id"]);
    let path = start("tx.jzm");
    let mut tx = begin_append(&path, opts(&["id"])).unwrap();
    run(&mut tx, &calls);
    let result = tx.commit().unwrap();
    assert_eq!(rows_nullable(&path), rows_nullable(&expected));
    assert_eq!(
        rows_nullable(&path),
        [(None, Some("m".into())), (Some(1), Some("c".into())), (Some(2), Some("x".into()))]
    );
    assert_eq!((result.inserted, result.updated, result.deleted), counts);

    // A later call upserting the empty key of a row an earlier call adds would see that row: a clash, as for any key.
    let clash = start("clash.jzm");
    let mut tx = begin_append(&clash, opts(&["id"])).unwrap();
    tx.insert(vec![vec![Value::Null, Value::String("n2".into())]]).unwrap();
    tx.upsert(vec![vec![Value::Null, Value::String("m".into())]]).unwrap();
    match tx.commit() {
        Err(Error::Validation(message)) => assert!(
            message.contains("call 2 (upsert) has the key of a row that call 1 (insert) adds"),
            "got: {message}"
        ),
        other => panic!("expected a clash, got {other:?}"),
    }
}

#[test]
fn sorted_files_a_call_whose_rows_sort_before_an_earlier_calls_is_refused() {
    let dir = dir();
    let path = dir.join("sorted.jzm");
    base(
        &path,
        WriteOptions {
            sorted_by: vec!["id".into()],
            created: Some(NOW),
            ..WriteOptions::default()
        },
    );
    let mut tx = begin_append(&path, Append::default()).unwrap();
    tx.insert(vec![row(20, "x")]).unwrap();
    tx.insert(vec![row(10, "y")]).unwrap();
    match tx.commit() {
        Err(Error::Validation(message)) => {
            assert!(
                message.contains("call 2 (insert) has rows that sort before those call 1 (insert) adds"),
                "got: {message}"
            );
        }
        other => panic!("expected a clash, got {other:?}"),
    }
    let mut ok = begin_append(&path, Append::default()).unwrap();
    ok.insert(vec![row(11, "y"), row(10, "x")]).unwrap(); // within one call: sorted, as append does
    ok.insert(vec![row(20, "z")]).unwrap();
    ok.commit().unwrap();
    assert_eq!(rows_of(&path).iter().map(|(id, _)| *id).collect::<Vec<_>>(), [1, 2, 3, 10, 11, 20]);
}

#[test]
fn begin_append_refuses_rows_in_its_options_and_upsert_without_key_columns() {
    let dir = dir();
    let path = dir.join("options.jzm");
    base(&path, plain());
    assert!(begin_append(
        &path,
        Append {
            insert: vec![row(1, "x")],
            ..Append::default()
        }
    )
    .is_err());
    assert!(begin_append(
        &path,
        Append {
            upsert: vec![row(1, "x")],
            ..Append::default()
        }
    )
    .is_err());
    assert!(begin_append(
        &path,
        Append {
            delete: Some(Json::parse(r#"{"id": 1}"#).unwrap()),
            ..Append::default()
        }
    )
    .is_err());
    let mut tx = begin_append(&path, Append::default()).unwrap();
    match tx.upsert(vec![row(1, "x")]) {
        Err(Error::Validation(message)) => assert!(message.contains("key_columns"), "got: {message}"),
        other => panic!("expected an error about key_columns, got {other:?}"),
    }
}

#[test]
fn several_deletes_each_row_counts_once_for_the_first_call_that_deletes_it() {
    let dir = dir();
    let dated = vec![column("id", Type::Int, false), column("at", Type::Int, true)];
    let make = |name: &str| {
        let path = dir.join(name);
        let mut writer = Writer::new(fs::File::create(&path).unwrap(), dated.clone(), &plain()).unwrap();
        for i in 0..6 {
            writer.write_row(vec![Value::Int(i), Value::Int(i)]).unwrap();
        }
        writer.finish().unwrap();
        path
    };
    let calls = vec![
        Call::Delete(Json::parse(r#"{"at": {"lt": 2}}"#).unwrap()),
        Call::Upsert(vec![vec![Value::Int(1), Value::Int(100)], vec![Value::Int(4), Value::Int(101)]]),
        Call::Delete(Json::parse(r#"{"at": {"lte": 4}}"#).unwrap()),
    ];
    let expected = make("seq.jzm");
    let counts = sequential(&expected, &calls, &["id"]);
    let path = make("tx.jzm");
    let mut tx = begin_append(&path, opts(&["id"])).unwrap();
    run(&mut tx, &calls);
    let result = tx.commit().unwrap();
    assert_eq!((result.inserted, result.updated, result.deleted), counts);

    let ids_at = |p: &Path| {
        let r = Reader::open_path(p).unwrap();
        r.table(None)
            .unwrap()
            .rows(&Query::default())
            .unwrap()
            .rows
            .iter()
            .map(|row| match (&row[0], &row[1]) {
                (Value::Int(a), Value::Int(b)) => (*a, *b),
                other => panic!("{other:?}"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(ids_at(&path), ids_at(&expected));
}

// --- The batched engine directly: split mode and its `taken` count (the foundation a group writer sits on) ---

/// Opens the file, writes `calls` with the given clash mode, and returns the result and how many calls were taken.
fn apply(path: &Path, options: &Append, calls: &[AppendCall], mode: ClashMode) -> (jazmin::Appended, usize) {
    Appending::open(path, options.key.as_deref(), options.password.as_deref())
        .unwrap()
        .apply_calls(options, calls, mode)
        .unwrap()
}

fn insert_call(rows: Vec<Vec<Value>>) -> AppendCall {
    AppendCall {
        insert: rows,
        ..AppendCall::default()
    }
}

fn upsert_call(rows: Vec<Vec<Value>>) -> AppendCall {
    AppendCall {
        upsert: rows,
        ..AppendCall::default()
    }
}

fn delete_call(filter: &str) -> AppendCall {
    AppendCall {
        delete: Some(Json::parse(filter).unwrap()),
        ..AppendCall::default()
    }
}

#[test]
fn split_mode_stops_before_a_clash_and_reports_the_taken_count() {
    let dir = dir();
    // insert 10 | delete 10 (sees it) | insert 11 | upsert 11 (sees it) | insert 12 : three appends, split at 1 then 2.
    let expected = dir.join("seq.jzm");
    base(&expected, plain());
    let seq_calls = vec![
        Call::Insert(vec![row(10, "x")]),
        Call::Delete(Json::parse(r#"{"id": 10}"#).unwrap()),
        Call::Insert(vec![row(11, "y")]),
        Call::Upsert(vec![row(11, "Y")]),
        Call::Insert(vec![row(12, "z")]),
    ];
    sequential(&expected, &seq_calls, &["id"]);

    let path = dir.join("split.jzm");
    base(&path, plain());
    let options = opts(&["id"]);
    let mut remaining: Vec<AppendCall> = vec![
        insert_call(vec![row(10, "x")]),
        delete_call(r#"{"id": 10}"#),
        insert_call(vec![row(11, "y")]),
        upsert_call(vec![row(11, "Y")]),
        insert_call(vec![row(12, "z")]),
    ];
    let mut takens = Vec::new();
    let mut appends = 0;
    while !remaining.is_empty() {
        let (result, taken) = apply(&path, &options, &remaining, ClashMode::Split);
        assert!(taken >= 1, "a split always takes at least the first call");
        appends += 1;
        assert_eq!(result.append_count, appends);
        takens.push(taken);
        remaining.drain(0..taken);
    }
    assert_eq!(takens, [1, 2, 2], "split points mirror the JS/.NET group-writer test (appends 1,2,2,3,3)");
    assert_eq!(rows_of(&path), rows_of(&expected));
}

#[test]
fn split_mode_on_an_empty_key_clash_matches_the_calls_run_in_turn() {
    let dir = dir();
    let nullable = vec![column("id", Type::Int, true), column("v", Type::String, true)];
    let start = |name: &str| {
        let path = dir.join(name);
        let mut writer = Writer::new(fs::File::create(&path).unwrap(), nullable.clone(), &plain()).unwrap();
        writer.write_row(vec![Value::Null, Value::String("n".into())]).unwrap();
        writer.write_row(row(1, "a")).unwrap();
        writer.finish().unwrap();
        path
    };
    // insert (null, n2) | upsert [(null, m), (null, m2)] : the upsert sees the inserted empty key, so it splits.
    let seq = vec![
        Call::Insert(vec![vec![Value::Null, Value::String("n2".into())]]),
        Call::Upsert(vec![
            vec![Value::Null, Value::String("m".into())],
            vec![Value::Null, Value::String("m2".into())],
        ]),
    ];
    let expected = start("seq.jzm");
    sequential(&expected, &seq, &["id"]);

    let path = start("split.jzm");
    let options = opts(&["id"]);
    let mut remaining = vec![
        insert_call(vec![vec![Value::Null, Value::String("n2".into())]]),
        upsert_call(vec![
            vec![Value::Null, Value::String("m".into())],
            vec![Value::Null, Value::String("m2".into())],
        ]),
    ];
    let (_, first) = apply(&path, &options, &remaining, ClashMode::Split);
    assert_eq!(first, 1, "the upsert of an added empty key splits into a new append");
    remaining.drain(0..first);
    apply(&path, &options, &remaining, ClashMode::Split);
    assert_eq!(rows_nullable(&path), rows_nullable(&expected));
    assert_eq!(rows_nullable(&path), [(Some(1), Some("a".into())), (None, Some("m2".into()))]);
}

// The masked-column clash (any delete after an adding call, since the writer rewrites rows as it stores them) is a
// focused unit test on the engine's clash detection in src/append.rs: a masked file's positional rows carry the
// generated unmasked column, which that test does not need to construct.
