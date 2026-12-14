//! The reader beyond what the conformance suite asks: where the bytes come from, requests it refuses, files it does
//! not read yet, and damage of every kind.

use std::fs;
use std::path::PathBuf;

use jazmin::{Error, Json, Query, Reader, Value};

fn fixture(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
}

fn bytes(name: &str) -> Vec<u8> {
    fs::read(fixture(name)).unwrap()
}

/// Everything a reader can be asked of a file: every table's rows, then the whole-file check.
fn read_all(bytes: Vec<u8>) -> jazmin::Result<u64> {
    let reader = Reader::open(bytes)?;
    let mut rows = 0;
    for name in reader.tables() {
        rows += reader.table(Some(name))?.rows(&Query::default())?.rows.len() as u64;
    }
    reader.verify()?;
    Ok(rows)
}

#[test]
fn a_file_in_memory_reads_like_a_file_on_disk() {
    let from_disk = Reader::open_path(fixture("js-plain.jzm"))
        .unwrap()
        .table(None)
        .unwrap()
        .rows(&Query::default())
        .unwrap();
    let from_memory = Reader::open(bytes("js-plain.jzm"))
        .unwrap()
        .table(None)
        .unwrap()
        .rows(&Query::default())
        .unwrap();
    assert_eq!(from_disk.rows.len(), 500);
    assert_eq!(from_disk, from_memory);
}

#[test]
fn the_whole_file_check_counts_every_byte() {
    let all = bytes("js-plain.jzm");
    let verified = Reader::open(all.clone()).unwrap().verify().unwrap();
    // A file never appended to: every byte is the preamble, a section or the trailer.
    assert_eq!(verified.bytes + 64 + 44, all.len() as u64);
    assert_eq!((verified.unused_bytes, verified.publisher_bytes), (0, 0));
    assert!(verified.sections > 3);
    let appended = Reader::open(bytes("js-appended.jzm")).unwrap().verify().unwrap();
    assert!(appended.unused_bytes > 0); // the header and trailer the append replaced
}

#[test]
fn requests_that_are_wrong_are_validation_errors() {
    let reader = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = reader.table(None).unwrap();
    let kind = |query: Query| table.rows(&query).unwrap_err().kind();
    let filter = |text: &str| Query {
        filter: Some(Json::parse(text).unwrap()),
        ..Query::default()
    };
    assert_eq!(
        kind(Query {
            select: Some(vec!["nobody".into()]),
            ..Query::default()
        }),
        "validation"
    );
    assert_eq!(kind(filter(r#"{"nobody":1}"#)), "validation");
    assert_eq!(kind(filter(r#"{"id":{"near":1}}"#)), "validation");
    assert_eq!(kind(filter(r#"{"id":"abc"}"#)), "validation");
    assert_eq!(kind(filter(r#"{"blob":{"gt":1}}"#)), "validation");
    assert_eq!(kind(filter("[]")), "validation");
    assert_eq!(reader.table(Some("nobody")).err().map(|e| e.kind()), Some("validation"));
}

#[test]
fn the_part_of_the_filter_language_not_built_yet_is_refused_not_answered() {
    let table = Reader::open_path(fixture("js-plain.jzm")).unwrap().table(None).unwrap();
    for text in [
        r#"{"or":[{"id":1},{"id":2}]}"#,
        r#"{"name":{"contains":"Smith"}}"#,
        r#"{"id":{"in":[1,2]}}"#,
        r#"{"balance":{"gt":"1.50"}}"#,
        r#"{"joined":{"lt":"2016-01-01"}}"#,
    ] {
        let error = table
            .rows(&Query {
                filter: Some(Json::parse(text).unwrap()),
                ..Query::default()
            })
            .unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)), "{text}: {error}");
    }
}

#[test]
fn the_filters_this_version_knows() {
    let table = Reader::open_path(fixture("js-plain.jzm")).unwrap().table(None).unwrap();
    let ids = |text: &str| -> Vec<i64> {
        let query = Query {
            filter: Some(Json::parse(text).unwrap()),
            select: Some(vec!["id".into()]),
            ..Query::default()
        };
        table
            .rows(&query)
            .unwrap()
            .rows
            .iter()
            .map(|row| if let Value::Int(id) = row[0] { id } else { panic!("an id is an int") })
            .collect()
    };
    assert_eq!(ids(r#"{"id":{"gte":3,"lt":6}}"#), [3, 4, 5]);
    assert_eq!(ids(r#"{"id":"7"}"#), [7]);
    assert_eq!(ids(r#"{"id":{"lte":2},"name":null}"#), [0]);
    assert_eq!(ids(r#"{"id":{"lt":4},"name":{"isNull":false},"country":{"ne":"NA"}}"#), [2, 3]);
    let count = |text: &str| table.count(Some(&Json::parse(text).unwrap())).unwrap();
    assert_eq!(count(r#"{"id":{"lt":250}}"#), 250);
    assert_eq!(
        count(r#"{"id":{"lt":250},"score":null}"#) + count(r#"{"id":{"lt":250},"score":{"isNull":false}}"#),
        250
    );
    assert_eq!(table.count(None).unwrap(), 500);
}

#[test]
fn a_file_that_needs_a_key_is_refused_with_a_key_error() {
    for name in ["js-key.jzm", "dotnet-key.jzm", "js-password.jzm", "js-access.jzm"] {
        if !fixture(name).exists() {
            continue;
        }
        let error = Reader::open_path(fixture(name)).err().unwrap_or_else(|| panic!("{name} opened"));
        assert!(matches!(error, Error::Key(_)), "{name}: {error}");
    }
    assert!(matches!(Reader::open_path(fixture("js-key.jzm")), Err(Error::Key(_))));
}

#[test]
fn what_is_not_a_jazmin_file_is_a_format_error() {
    let all = bytes("js-plain.jzm");
    let format = |bytes: Vec<u8>| matches!(Reader::open(bytes), Err(Error::Format(_)));
    assert!(format(Vec::new()));
    assert!(format(vec![0; 200]));
    assert!(format(all[..all.len() - 1].to_vec())); // cut short
    assert!(format(all[..100].to_vec()));
    let mut draft = all.clone();
    draft[..4].copy_from_slice(b"JZMN");
    assert!(format(draft));
    let mut flags = all.clone();
    flags[5] = 0x80; // a flag no reader knows
    assert!(format(flags));
    let mut junk = all.clone();
    junk.extend_from_slice(&[7; 100]); // bytes after the trailer of a file never appended to
    assert!(format(junk));
    assert!(matches!(Reader::open_path(fixture("no-such-file.jzm")), Err(Error::Io(_))));
}

#[test]
fn an_append_that_did_not_finish_leaves_the_version_before_it_readable() {
    let whole = bytes("js-appended.jzm");
    let mut cut = whole.clone();
    cut.extend_from_slice(&[0xA5; 5000]); // the start of another append, never finished
    let reader = Reader::open(cut).unwrap();
    assert_eq!(reader.table(None).unwrap().count(None).unwrap(), 490);
    assert_eq!(
        reader.table(None).unwrap().rows(&Query::default()).unwrap(),
        Reader::open(whole).unwrap().table(None).unwrap().rows(&Query::default()).unwrap()
    );
    // The whole-file check says that the file does not end where its last version ends.
    assert!(matches!(reader.verify(), Err(Error::Format(_))));
}

/// Spec 11: damage gives a format error, never a crash, a hang or another kind of error. Every byte of a small file
/// is changed in turn (one bit, the top bit or every bit, by its place), and everything is read each time.
#[test]
fn a_changed_byte_never_crashes_the_reader() {
    let original = bytes("js-tables.jzm");
    let expected = read_all(original.clone()).unwrap();
    let (mut refused, mut read) = (0u32, 0u32);
    for at in 0..original.len() {
        let change = [0x01u8, 0x80, 0xff][at % 3];
        let mut damaged = original.clone();
        damaged[at] ^= change;
        match read_all(damaged) {
            Ok(_) => read += 1,
            Err(Error::Format(_)) => refused += 1,
            // The preamble's flags can say "this file has a key": then it is a key error, as for a file that has one.
            Err(Error::Key(_)) if at == 4 => refused += 1,
            Err(other) => panic!("byte {at} ^ {change:#x}: a {} error: {other}", other.kind()),
        }
    }
    assert!(expected > 0 && refused > read, "{refused} changes refused, {read} read");
    println!("{} bytes: {refused} changes refused, {read} read without an error", original.len());
}
