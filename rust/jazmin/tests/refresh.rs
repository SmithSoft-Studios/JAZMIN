//! Reader lifecycle (spec 11.2, J-11): `changed()` tells a reader its file has a new version, and `refresh()` opens
//! that version, leaving the old reader working until it is dropped. Only a reader opened from a path answers.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jazmin::{append, Append, Column, Error, OpenOptions, Query, Reader, Value, WriteOptions, Writer};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
}

/// A folder of its own for each test, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("jazmin-refresh-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The dataset's columns and rows, from `js-plain.jzm`.
fn dataset() -> (Vec<Column>, Vec<Vec<Value>>) {
    let source = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = source.table(None).unwrap();
    (table.columns().to_vec(), table.rows(&Query::default()).unwrap().rows)
}

fn write(path: &Path, columns: &[Column], rows: &[Vec<Value>], options: &WriteOptions) {
    let mut writer = Writer::new(std::fs::File::create(path).unwrap(), columns.to_vec(), options).unwrap();
    for row in rows {
        writer.write_row(row.clone()).unwrap();
    }
    writer.finish().unwrap();
}

fn count(reader: &Reader) -> u64 {
    reader.table(None).unwrap().row_count()
}

#[test]
fn an_unchanged_file_is_not_changed_and_refresh_returns_the_same_reader() {
    let (columns, rows) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("f.jzm");
    write(&path, &columns, &rows[..3], &WriteOptions::default());
    let reader = Reader::open_path(&path).unwrap();
    assert!(!reader.changed().unwrap());
    assert!(!reader.changed().unwrap()); // asked again, still no
    let same = reader.refresh().unwrap();
    assert_eq!(count(&same), 3);
    assert_eq!(count(&reader), 3);
}

#[test]
fn after_an_append_changed_is_true_and_refresh_opens_the_new_version() {
    let (columns, rows) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("f.jzm");
    write(&path, &columns, &rows[..3], &WriteOptions::default());
    let reader = Reader::open_path(&path).unwrap();
    append(
        &path,
        &Append {
            insert: rows[3..6].to_vec(),
            ..Append::default()
        },
    )
    .unwrap();
    assert!(reader.changed().unwrap());
    let fresh = reader.refresh().unwrap();
    assert_eq!(count(&fresh), 6);
    // The old reader keeps its version (the appended bytes come after the ones it reads).
    assert_eq!(count(&reader), 3);
    // Once refreshed to the new version, nothing more has changed.
    assert!(!fresh.changed().unwrap());
}

#[test]
fn a_file_replaced_by_a_new_version_is_changed_and_refresh_reads_it() {
    let (columns, rows) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("f.jzm");
    write(&path, &columns, &rows[..3], &WriteOptions::default());
    let reader = Reader::open_path(&path).unwrap();
    // A rewrite (update, compact or a key rotation) replaces the file with a new version and a new file id.
    let other = folder.0.join("other.jzm");
    write(&other, &columns, &rows[..5], &WriteOptions::default());
    std::fs::rename(&other, &path).unwrap();
    assert!(reader.changed().unwrap());
    assert_eq!(count(&reader.refresh().unwrap()), 5);
}

#[test]
fn an_unfinished_append_is_not_a_change() {
    use std::io::Write;
    let (columns, rows) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("f.jzm");
    write(&path, &columns, &rows[..3], &WriteOptions::default());
    let reader = Reader::open_path(&path).unwrap();
    // Bytes after the last trailer with no valid trailer of their own: what an interrupted append leaves behind.
    let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(&[0u8; 80]).unwrap();
    file.flush().unwrap();
    drop(file);
    assert!(!reader.changed().unwrap());
    assert_eq!(count(&reader.refresh().unwrap()), 3);
}

#[test]
fn a_reader_opened_from_bytes_refuses_changed_and_refresh() {
    let (columns, rows) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("f.jzm");
    write(&path, &columns, &rows[..3], &WriteOptions::default());
    let reader = Reader::open(std::fs::read(&path).unwrap()).unwrap();
    assert!(matches!(reader.changed(), Err(Error::Validation(_))));
    assert!(matches!(reader.refresh(), Err(Error::Validation(_))));
}

#[test]
fn a_password_file_refreshes_after_an_append() {
    let (columns, rows) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("f.jzm");
    let options = WriteOptions {
        password: Some("a strong secret".into()),
        kdf_iterations: 1000,
        ..WriteOptions::default()
    };
    write(&path, &columns, &rows[..3], &options);
    let reader = Reader::open_path_with(&path, &OpenOptions::password("a strong secret")).unwrap();
    append(
        &path,
        &Append {
            insert: rows[3..6].to_vec(),
            password: Some("a strong secret".into()),
            ..Append::default()
        },
    )
    .unwrap();
    assert!(reader.changed().unwrap());
    let fresh = reader.refresh().unwrap();
    assert_eq!(count(&fresh), 6);
}

// Replacing or removing an open file and still reading the version a reader holds relies on the file keeping its
// identity under the open handle, which is Unix behaviour; Windows coverage is in the JavaScript and .NET suites.

#[cfg(unix)]
#[test]
fn a_refresh_that_cannot_open_the_new_version_leaves_the_old_reader_working() {
    let (columns, rows) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("f.jzm");
    write(&path, &columns, &rows[..3], &WriteOptions::default());
    let reader = Reader::open_path(&path).unwrap(); // opened with no key
                                                    // The new version needs a key the old options do not have.
    let other = folder.0.join("other.jzm");
    write(
        &other,
        &columns,
        &rows[..5],
        &WriteOptions {
            key: Some(jazmin::generate_key().unwrap()),
            ..WriteOptions::default()
        },
    );
    std::fs::rename(&other, &path).unwrap();
    assert!(reader.changed().unwrap());
    assert!(matches!(reader.refresh(), Err(Error::Key(_))));
    assert_eq!(count(&reader), 3); // the old reader still reads its version
}

#[cfg(unix)]
#[test]
fn a_file_that_is_gone_counts_as_changed_and_refresh_fails() {
    let (columns, rows) = dataset();
    let folder = Folder::new();
    let path = folder.0.join("f.jzm");
    write(&path, &columns, &rows[..3], &WriteOptions::default());
    let reader = Reader::open_path(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(reader.changed().unwrap());
    assert!(reader.refresh().is_err());
}
