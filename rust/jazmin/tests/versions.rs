//! First-class versions (spec 11.3): `versions()` lists a file's versions newest-first, and `as_of` opens an earlier
//! one. Covers the `previous` chain this writer writes, the backward-scan fallback for files written without it
//! (the released libraries' appended fixtures), encrypted files, and compaction collapsing the history.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jazmin::{append, compact, generate_key, Append, Column, OpenOptions, Query, Reader, Type, Update, Value, WriteOptions, Writer};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("jazmin-versions-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn columns() -> Vec<Column> {
    ["id", "country"]
        .iter()
        .map(|name| Column {
            name: (*name).into(),
            column_type: if *name == "id" { Type::Int } else { Type::String },
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        })
        .collect()
}

fn row(id: i64, country: &str) -> Vec<Value> {
    vec![Value::Int(id), Value::String(country.into())]
}

fn create(path: &Path, rows: &[Vec<Value>], options: WriteOptions) {
    let mut writer = Writer::new(std::fs::File::create(path).unwrap(), columns(), &options).unwrap();
    for row in rows {
        writer.write_row(row.clone()).unwrap();
    }
    writer.finish().unwrap();
}

fn count(path: &Path, as_of: Option<u64>, key: Option<&str>) -> u64 {
    let options = OpenOptions {
        key: key.map(str::to_owned),
        as_of,
        ..OpenOptions::default()
    };
    let reader = Reader::open_path_with(path, &options).unwrap();
    reader.table(None).unwrap().count(None).unwrap()
}

#[test]
fn an_as_of_reader_is_a_fixed_snapshot() {
    let folder = Folder::new();
    let path = folder.0.join("v.jzm");
    create(&path, &[row(1, "ZA"), row(2, "BW")], WriteOptions::default()); // version 0: 2 rows
    let reader = Reader::open_path_with(
        &path,
        &OpenOptions {
            as_of: Some(0),
            ..OpenOptions::default()
        },
    )
    .unwrap();
    assert_eq!(reader.table(None).unwrap().count(None).unwrap(), 2);
    append(
        &path,
        &Append {
            insert: vec![row(3, "NA")],
            ..Append::default()
        },
    )
    .unwrap(); // version 1: 3 rows
               // A reader pinned to an earlier version is a fixed snapshot: it never reports changed, and refresh hands back the
               // same version rather than rescanning to it on every append (or failing after a compaction).
    assert!(!reader.changed().unwrap());
    let refreshed = reader.refresh().unwrap();
    assert_eq!(refreshed.table(None).unwrap().count(None).unwrap(), 2);
}

#[test]
fn a_new_file_has_one_version() {
    let folder = Folder::new();
    let path = folder.0.join("v.jzm");
    create(
        &path,
        &[row(1, "ZA"), row(2, "BW")],
        WriteOptions {
            created: Some(1000),
            note: Some("initial import".into()),
            ..WriteOptions::default()
        },
    );
    let reader = Reader::open_path(&path).unwrap();
    let versions = reader.versions().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].version, 0);
    assert_eq!(versions[0].written_at, 1000);
    assert_eq!(versions[0].note.as_deref(), Some("initial import"));
    assert_eq!(versions[0].rows.iter().map(|(_, n)| *n).collect::<Vec<_>>(), [2]);
}

#[test]
fn appends_make_versions_newest_first_with_their_own_notes() {
    let folder = Folder::new();
    let path = folder.0.join("v.jzm");
    create(
        &path,
        &[row(1, "ZA"), row(2, "BW")],
        WriteOptions {
            created: Some(1000),
            ..WriteOptions::default()
        },
    );
    append(
        &path,
        &Append {
            insert: vec![row(3, "NA")],
            now: Some(2000),
            note: Some("added NA".into()),
            ..Append::default()
        },
    )
    .unwrap();
    append(
        &path,
        &Append {
            insert: vec![row(4, "ZW"), row(5, "MZ")],
            now: Some(3000),
            note: Some("added ZW, MZ".into()),
            ..Append::default()
        },
    )
    .unwrap();

    let reader = Reader::open_path(&path).unwrap();
    let versions = reader.versions().unwrap();
    // Newest first: version 2, then 1, then 0.
    assert_eq!(versions.iter().map(|v| v.version).collect::<Vec<_>>(), [2, 1, 0]);
    assert_eq!(versions.iter().map(|v| v.written_at).collect::<Vec<_>>(), [3000, 2000, 1000]);
    assert_eq!(
        versions.iter().map(|v| v.note.clone()).collect::<Vec<_>>(),
        [Some("added ZW, MZ".into()), Some("added NA".into()), None]
    );
    // Each version's live row count: 5, then 3, then 2.
    assert_eq!(versions.iter().map(|v| v.rows[0].1).collect::<Vec<_>>(), [5, 3, 2]);
}

#[test]
fn open_as_of_sees_only_that_version() {
    let folder = Folder::new();
    let path = folder.0.join("v.jzm");
    create(&path, &[row(1, "ZA"), row(2, "BW")], WriteOptions::default());
    append(
        &path,
        &Append {
            insert: vec![row(3, "NA")],
            ..Append::default()
        },
    )
    .unwrap();
    append(
        &path,
        &Append {
            insert: vec![row(4, "ZW"), row(5, "MZ")],
            ..Append::default()
        },
    )
    .unwrap();

    assert_eq!(count(&path, Some(0), None), 2);
    assert_eq!(count(&path, Some(1), None), 3);
    assert_eq!(count(&path, Some(2), None), 5);
    assert_eq!(count(&path, None, None), 5); // the newest

    // A version past the newest is a validation error.
    let options = OpenOptions {
        as_of: Some(3),
        ..OpenOptions::default()
    };
    assert!(Reader::open_path_with(&path, &options).is_err());
}

#[test]
fn as_of_an_earlier_version_shows_the_rows_of_that_version() {
    let folder = Folder::new();
    let path = folder.0.join("v.jzm");
    create(&path, &[row(1, "ZA")], WriteOptions::default());
    append(
        &path,
        &Append {
            insert: vec![row(2, "BW")],
            ..Append::default()
        },
    )
    .unwrap();

    let options = OpenOptions {
        as_of: Some(0),
        ..OpenOptions::default()
    };
    let reader = Reader::open_path_with(&path, &options).unwrap();
    let rows = reader.table(None).unwrap().rows(&Query::default()).unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0], Value::Int(1));
}

#[test]
fn compact_collapses_the_history_to_one_version_with_its_note() {
    let folder = Folder::new();
    let path = folder.0.join("v.jzm");
    create(
        &path,
        &[row(1, "ZA")],
        WriteOptions {
            created: Some(1000),
            note: Some("first".into()),
            ..WriteOptions::default()
        },
    );
    append(
        &path,
        &Append {
            insert: vec![row(2, "BW")],
            note: Some("second".into()),
            ..Append::default()
        },
    )
    .unwrap();
    assert_eq!(Reader::open_path(&path).unwrap().versions().unwrap().len(), 2);

    compact(
        &path,
        &Update {
            note: Some("compacted".into()),
            ..Update::default()
        },
    )
    .unwrap();
    let versions = Reader::open_path(&path).unwrap().versions().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].version, 0);
    assert_eq!(versions[0].note.as_deref(), Some("compacted"));
    assert_eq!(versions[0].rows[0].1, 2);
}

#[test]
fn an_encrypted_file_lists_and_opens_its_versions() {
    let folder = Folder::new();
    let path = folder.0.join("v.jzm");
    let key = generate_key().unwrap();
    create(
        &path,
        &[row(1, "ZA")],
        WriteOptions {
            key: Some(key.clone()),
            note: Some("v0".into()),
            ..WriteOptions::default()
        },
    );
    append(
        &path,
        &Append {
            insert: vec![row(2, "BW")],
            key: Some(key.clone()),
            note: Some("v1".into()),
            ..Append::default()
        },
    )
    .unwrap();

    let options = OpenOptions {
        key: Some(key.clone()),
        ..OpenOptions::default()
    };
    let reader = Reader::open_path_with(&path, &options).unwrap();
    let versions = reader.versions().unwrap();
    assert_eq!(versions.iter().map(|v| v.version).collect::<Vec<_>>(), [1, 0]);
    assert_eq!(
        versions.iter().map(|v| v.note.clone()).collect::<Vec<_>>(),
        [Some("v1".into()), Some("v0".into())]
    );
    assert_eq!(count(&path, Some(0), Some(&key)), 1);
    assert_eq!(count(&path, Some(1), Some(&key)), 2);
}

#[test]
fn an_old_appended_fixture_enumerates_by_the_backward_scan() {
    // js-appended.jzm and rust-appended.jzm were written by the released libraries, before `previous` existed, so
    // they carry no chain link: versions() must fall back to the backward trailer scan (spec 11.3) and still list
    // every version. 400 rows written, 100 appended, the 10 rows with id < 10 deleted (see tests/append.rs).
    for name in ["js-appended.jzm", "rust-appended.jzm"] {
        let reader = Reader::open_path(fixture(name)).unwrap();
        let versions = reader.versions().unwrap();
        assert_eq!(versions.iter().map(|v| v.version).collect::<Vec<_>>(), [1, 0], "{name}");
        // No writer set a note on these.
        assert!(versions.iter().all(|v| v.note.is_none()), "{name}");
        // The appended version has 490 live rows (500 - 10 deleted); version 0 has the first 400.
        assert_eq!(versions[0].rows[0].1, 490, "{name} newest");
        assert_eq!(versions[1].rows[0].1, 400, "{name} version 0");
        // Opening as of version 0 shows only the first 400 rows.
        let options = OpenOptions {
            as_of: Some(0),
            ..OpenOptions::default()
        };
        let at_zero = Reader::open_path_with(fixture(name), &options).unwrap();
        assert_eq!(at_zero.table(None).unwrap().count(None).unwrap(), 400, "{name} as_of 0");
    }
}

#[test]
fn reads_a_versioned_fixture_written_by_the_javascript_and_dotnet_libraries() {
    // js-versioned.jzm (js/scripts/make-versioned-fixtures.mjs) and dotnet-versioned.jzm (the .NET InteropTests) hold
    // the same versions, each with a `previous` link and a note: v0 {1,2,3}, append {4,5} "added east africa", append
    // {6} delete 1 "added NA, dropped 1". The core reads the fields whichever library wrote them (spec 11.3).
    for name in ["js-versioned.jzm", "dotnet-versioned.jzm"] {
        let reader = Reader::open_path(fixture(name)).unwrap();
        let versions = reader.versions().unwrap();
        assert_eq!(versions.iter().map(|v| v.version).collect::<Vec<_>>(), [2, 1, 0], "{name}");
        assert_eq!(
            versions.iter().map(|v| v.note.as_deref()).collect::<Vec<_>>(),
            [Some("added NA, dropped 1"), Some("added east africa"), Some("first write")],
            "{name}"
        );
        assert_eq!(versions.iter().map(|v| v.rows[0].1).collect::<Vec<_>>(), [5, 5, 3], "{name} live rows");
        for (k, rows) in [(0u64, 3u64), (1, 5), (2, 5)] {
            let options = OpenOptions {
                as_of: Some(k),
                ..OpenOptions::default()
            };
            let at = Reader::open_path_with(fixture(name), &options).unwrap();
            assert_eq!(at.table(None).unwrap().count(None).unwrap(), rows, "{name} as_of {k}");
        }
    }
}
