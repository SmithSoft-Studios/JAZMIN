//! The reader beyond what the conformance suite asks: where the bytes come from, requests it refuses, files it does
//! not read yet, and damage of every kind.

use std::fs;
use std::path::PathBuf;

use jazmin::{CheckedBy, Error, Json, OpenOptions, Query, Reader, Value};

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
    assert_eq!(kind(filter(r#"{"name":{"any":"x"}}"#)), "validation");
    assert_eq!(kind(filter(r#"{"joined":"2015-01-02T12:00:00"}"#)), "validation"); // no Z, no offset
    assert_eq!(kind(filter("[]")), "validation");
    assert_eq!(reader.table(Some("nobody")).err().map(|e| e.kind()), Some("validation"));
}

/// Whether a row, read with no filter, is one a filter should select.
type Check = Box<dyn Fn(&Vec<Value>) -> bool>;

/// The filter language against a real file: each answer is worked out here from the rows themselves, read with no
/// filter, so the filter code is not checked against itself.
#[test]
fn a_filter_selects_the_rows_it_describes() {
    let table = Reader::open_path(fixture("js-plain.jzm")).unwrap().table(None).unwrap();
    let all = table.rows(&Query::default()).unwrap();
    let at = |name: &str| all.columns.iter().position(|c| c.name == name).unwrap();
    let (id, name, country, score, balance, joined) = (at("id"), at("name"), at("country"), at("score"), at("balance"), at("joined"));
    let text = |v: &Value| if let Value::String(s) = v { Some(s.clone()) } else { None };
    let number = |v: &Value| if let Value::Float(f) = v { Some(*f) } else { None };
    let checks: Vec<(&str, Check)> = vec![
        (
            r#"{"or":[{"country":"ZA"},{"score":{"gt":80}}]}"#,
            Box::new(move |r| text(&r[country]).as_deref() == Some("ZA") || number(&r[score]).is_some_and(|s| s > 80.0)),
        ),
        (r#"{"not":{"country":"ZA"}}"#, Box::new(move |r| text(&r[country]).as_deref() != Some("ZA"))),
        (r#"{"country":{"ne":"ZA"}}"#, Box::new(move |r| text(&r[country]).is_some_and(|c| c != "ZA"))),
        (
            r#"{"name":{"icontains":"SMITH"},"id":{"in":[1,"6",11,9999]}}"#,
            Box::new(move |r| text(&r[name]).is_some_and(|n| n.contains("Smith")) && matches!(r[id], Value::Int(1 | 6 | 11))),
        ),
        (
            r#"{"name":{"startsWith":"Person 4"},"score":{"isNull":false}}"#,
            Box::new(move |r| text(&r[name]).is_some_and(|n| n.starts_with("Person 4")) && r[score] != Value::Null),
        ),
        (
            r#"{"balance":{"gte":"100","lt":101.5}}"#,
            Box::new(move |r| matches!(&r[balance], Value::Decimal(d) if (100.0..101.5).contains(&d.parse::<f64>().unwrap()))),
        ),
        (
            r#"{"joined":{"lt":"2015-01-02T12:00+02:00"}}"#,
            Box::new(move |r| matches!(r[joined], Value::DateTime(ms) if ms < 1_420_192_800_000)),
        ),
        (
            r#"{"and":[{"id":{"gte":10}},{"id":{"lt":20}},{"not":{"or":[{"id":12},{"id":"13"}]}}]}"#,
            Box::new(move |r| matches!(r[id], Value::Int(10 | 11 | 14..=19))),
        ),
    ];
    for (filter, expected) in checks {
        let query = Query {
            filter: Some(Json::parse(filter).unwrap()),
            ..Query::default()
        };
        let found = table.rows(&query).unwrap().rows;
        let wanted: Vec<&Vec<Value>> = all.rows.iter().filter(|row| expected(row)).collect();
        assert!(
            !wanted.is_empty() && wanted.len() < all.rows.len(),
            "{filter} selects {} of {} rows: not a useful check",
            wanted.len(),
            all.rows.len()
        );
        assert_eq!(found.iter().collect::<Vec<_>>(), wanted, "{filter}");
        assert_eq!(table.count(query.filter.as_ref()).unwrap(), wanted.len() as u64, "{filter}");
        // A page of them, the last first.
        let page = Query {
            offset: 1,
            limit: Some(3),
            reverse: true,
            ..query.clone()
        };
        assert_eq!(
            table.rows(&page).unwrap().rows.iter().collect::<Vec<_>>(),
            wanted.iter().rev().skip(1).take(3).copied().collect::<Vec<_>>(),
            "{filter}, a page"
        );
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

/// A test key from `spec/fixtures/keys.json`: made up, and published on purpose.
fn test_secret(name: &str) -> String {
    let keys = Json::parse(&fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    keys.get(name)
        .and_then(Json::as_str)
        .unwrap_or_else(|| panic!("keys.json has no '{name}'"))
        .to_owned()
}

fn every_row(reader: &Reader) -> jazmin::Rows {
    reader.table(None).unwrap().rows(&Query::default()).unwrap()
}

#[test]
fn a_file_with_a_key_or_a_password_holds_the_rows_of_the_plain_file() {
    let plain = every_row(&Reader::open_path(fixture("js-plain.jzm")).unwrap());
    for name in ["js-key.jzm", "dotnet-key.jzm", "browser-key.jzm"] {
        let reader = Reader::open_path_with(fixture(name), &OpenOptions::key(test_secret("key"))).unwrap();
        assert!(reader.is_encrypted());
        assert_eq!(every_row(&reader), plain, "{name}");
        assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Encryption);
    }
    for name in ["js-password.jzm", "dotnet-password.jzm", "browser-password.jzm"] {
        let reader = Reader::open_path_with(fixture(name), &OpenOptions::password(test_secret("password"))).unwrap();
        assert_eq!(every_row(&reader), plain, "{name}");
        assert_eq!(reader.verify().unwrap().checked_by, CheckedBy::Encryption);
    }
    // From memory as from disk, and every byte of the file is the preamble, a section or the trailer.
    let all = bytes("js-key.jzm");
    let verified = Reader::open_with(all.clone(), &OpenOptions::key(test_secret("key"))).unwrap().verify().unwrap();
    assert_eq!(verified.bytes + 64 + 44, all.len() as u64);
}

#[test]
fn what_does_not_open_a_file_is_a_key_error() {
    let kind = |name: &str, options: OpenOptions| Reader::open_path_with(fixture(name), &options).err().map(|e| e.kind());
    let key = test_secret("key");
    let password = test_secret("password");
    // A key whose text is right in form, and wrong for the file: the test key with its bytes read backwards.
    assert_eq!(kind("js-key.jzm", OpenOptions::default()), Some("key"));
    assert_eq!(kind("js-key.jzm", OpenOptions::password(password.clone())), Some("key"));
    assert_eq!(kind("js-key.jzm", OpenOptions::key(test_secret("bob"))), Some("key")); // an access key
    assert_eq!(kind("js-key.jzm", OpenOptions::key(&key[..key.len() - 1])), Some("key")); // cut short
    assert_eq!(kind("js-key.jzm", OpenOptions::key(key.to_uppercase())), Some("key")); // mistyped
    assert_eq!(kind("js-key.jzm", OpenOptions::key("")), Some("key"));
    assert_eq!(kind("js-password.jzm", OpenOptions::default()), Some("key"));
    assert_eq!(kind("js-password.jzm", OpenOptions::password("not-the-password")), Some("key"));
    assert_eq!(kind("js-password.jzm", OpenOptions::password("")), Some("key"));
    assert_eq!(kind("js-password.jzm", OpenOptions::key(key.clone())), Some("key"));
    // A file with no key is not read with one: the caller believes it is protected (spec 7.5).
    assert_eq!(kind("js-plain.jzm", OpenOptions::key(key.clone())), Some("key"));
    assert_eq!(kind("js-plain.jzm", OpenOptions::password(password.clone())), Some("key"));
    // Both at once is a mistake in the call.
    assert_eq!(
        kind(
            "js-key.jzm",
            OpenOptions {
                key: Some(key.clone()),
                password: Some(password)
            }
        ),
        Some("validation")
    );
    // Shared files are not read yet: with a key that is said, without one it is a key error as for any such file.
    assert_eq!(kind("js-access.jzm", OpenOptions::key(key)), Some("unsupported"));
    assert_eq!(kind("js-access.jzm", OpenOptions::default()), Some("key"));
}

#[test]
fn secrets_are_not_printed() {
    let options = OpenOptions::key(test_secret("key"));
    let printed = format!("{options:?}");
    assert_eq!(printed, "OpenOptions { key: set, password: none }");
    let error = Reader::open_path_with(fixture("js-plain.jzm"), &options).err().unwrap().to_string();
    assert!(!error.contains(&test_secret("key")[5..]), "{error}");
}

/// A file with a key: any changed byte is found. Every byte of a small file is changed in turn, everything is read
/// with the right key, and nothing may be read without an error: every byte is the preamble (checked by `verify`,
/// or part of what the keys are derived from), a section (its tag) or the trailer (its CRC-32).
#[test]
fn a_changed_byte_of_an_encrypted_file_is_always_found() {
    let options = OpenOptions::key(test_secret("key"));
    let read_all = |bytes: Vec<u8>| -> jazmin::Result<()> {
        let reader = Reader::open_with(bytes, &options)?;
        for name in reader.tables() {
            reader.table(Some(name))?.rows(&Query::default())?;
        }
        reader.verify().map(|_| ())
    };
    let original = bytes("js-key.jzm");
    read_all(original.clone()).unwrap();
    let (mut format, mut key) = (0u32, 0u32);
    for at in 0..original.len() {
        let change = [0x01u8, 0x80, 0xff][at % 3];
        let mut damaged = original.clone();
        damaged[at] ^= change;
        match read_all(damaged) {
            Ok(()) => panic!("byte {at} ^ {change:#x}: read with no error"),
            Err(Error::Format(_)) => format += 1,
            Err(Error::Key(_)) => key += 1,
            Err(other) => panic!("byte {at} ^ {change:#x}: a {} error: {other}", other.kind()),
        }
    }
    println!("{} bytes: {format} changes are a format error, {key} a key error, none is read", original.len());
}

#[test]
fn a_cursor_gives_the_rows_a_chunk_at_a_time() {
    let table = Reader::open_path(fixture("js-plain.jzm")).unwrap().table(None).unwrap();
    for query in [
        Query::default(),
        Query {
            reverse: true,
            offset: 7,
            limit: Some(130),
            ..Query::default()
        },
        Query {
            filter: Json::parse(r#"{"id":{"gte":95,"lt":310}}"#),
            select: Some(vec!["name".into(), "id".into()]),
            offset: 3,
            ..Query::default()
        },
        Query {
            limit: Some(0),
            ..Query::default()
        },
    ] {
        let all = table.rows(&query).unwrap();
        let mut cursor = table.cursor(&query).unwrap();
        assert_eq!(cursor.columns(), &all.columns[..]);
        let (mut rows, mut calls) = (Vec::new(), 0);
        while let Some(more) = table.next_rows(&mut cursor).unwrap() {
            assert!(!more.is_empty());
            rows.extend(more);
            calls += 1;
        }
        assert_eq!(rows, all.rows);
        assert!(all.rows.len() < 200 || calls > 1, "{} rows came in {calls} call(s)", all.rows.len());
        assert_eq!(table.next_rows(&mut cursor).unwrap(), None); // and stays at the end
    }
    assert!(matches!(
        table.cursor(&Query {
            select: Some(vec!["nobody".into()]),
            ..Query::default()
        }),
        Err(Error::Validation(_))
    ));
}
