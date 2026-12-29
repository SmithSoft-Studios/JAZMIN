//! The reader beyond what the conformance suite asks: where the bytes come from, requests it refuses, files it does
//! not read yet, and damage of every kind.

use std::fs;
use std::path::PathBuf;

use jazmin::{append, AccessState, Append, CheckedBy, Error, Json, OpenOptions, Query, Reader, ShapeOptions, Value};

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
fn the_quick_whole_file_check_matches_the_full_one() {
    // A plain file: the quick check gives the same result as the full one, section for section and byte for byte.
    for name in ["js-plain.jzm", "dotnet-plain.jzm", "browser-plain.jzm", "rust-plain.jzm", "js-appended.jzm"] {
        let reader = Reader::open(bytes(name)).unwrap();
        let full = reader.verify().unwrap();
        let quick = reader.verify_quick().unwrap();
        assert_eq!(quick, full, "{name}");
        assert_eq!(quick.checked_by, CheckedBy::Checksum, "{name}");
    }
    // A file with a key is checked the same either way: the tag covers the envelope, so the quick check decrypts too.
    for name in ["js-key.jzm", "dotnet-key.jzm"] {
        let reader = Reader::open_with(bytes(name), &with_key(test_secret("key"))).unwrap();
        assert_eq!(reader.verify_quick().unwrap(), reader.verify().unwrap(), "{name}");
    }
    // Damage where the rows are: the quick check catches a changed payload (its CRC-32) as the full check does, and
    // it checks a subset of what the full check does, so it never fails on a file the full check passes.
    let whole = bytes("js-plain.jzm");
    let mut caught = 0;
    for at in (64..whole.len() - 44).step_by(499) {
        let mut damaged = whole.clone();
        damaged[at] ^= 0x55;
        let Ok(reader) = Reader::open(damaged) else { continue };
        let full = reader.verify();
        let quick = reader.verify_quick();
        if quick.is_err() {
            assert!(full.is_err(), "{at}: the quick check failed where the full check passed");
        }
        if matches!(full, Err(Error::Format(_))) && matches!(quick, Err(Error::Format(_))) {
            caught += 1;
        }
    }
    assert!(caught > 3, "{caught} damaged files caught by both checks");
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
/// Spec 6.8.1. A file behind a lock is listed with its lock and read once the lock is opened: by a password, by
/// an unlock token, or by both. The owner key opens every lock.
/// FNV-1a, 64 bits: enough to say that a stream is the one that was checked.
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[test]
fn rows_as_an_arrow_stream() {
    let table = |name: &str| Reader::open_path(fixture(name)).unwrap().table(None).unwrap();
    let filter = |text: &str| Query {
        filter: Some(Json::parse(text).unwrap()),
        ..Query::default()
    };
    const END: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
    // The streams pyarrow 26.0.1 read and found valid, with every value equal to the rows (python/tests has the
    // same check for every build that has pyarrow). A change to the bytes shows here, with no Arrow library.
    for (name, rows, length, expected) in [
        ("js-plain.jzm", 500, PLAIN_LENGTH, PLAIN_STREAM),
        ("js-nested.jzm", 150, NESTED_LENGTH, NESTED_STREAM),
    ] {
        let mut stream = Vec::new();
        assert_eq!(table(name).write_arrow(&Query::default(), &mut stream).unwrap(), rows, "{name}");
        assert_eq!((stream.len(), fingerprint(&stream)), (length, expected), "{name}");
        assert_eq!(
            (&stream[..4], &stream[stream.len() - 8..], stream.len() % 8),
            (&[0xff; 4][..], &END[..], 0),
            "{name}"
        );
        assert_eq!(table(name).arrow(&Query::default()).unwrap(), stream, "{name}");
    }
    // The two libraries' files hold the same rows in the same chunks: the same stream.
    assert_eq!(fingerprint(&table("dotnet-plain.jzm").arrow(&Query::default()).unwrap()), PLAIN_STREAM);
    assert_eq!(fingerprint(&table("dotnet-nested.jzm").arrow(&Query::default()).unwrap()), NESTED_STREAM);
    // A query: its rows and its columns only. With no rows the stream is the schema and the end.
    let plain = table("js-plain.jzm");
    let mut some = Vec::new();
    let query = Query {
        select: Some(vec!["score".into(), "id".into()]),
        limit: Some(7),
        ..filter(r#"{"country":"ZA"}"#)
    };
    assert_eq!(plain.write_arrow(&query, &mut some).unwrap(), 7);
    let none = plain.arrow(&filter(r#"{"id":-1}"#)).unwrap();
    let all = plain.arrow(&Query::default()).unwrap();
    assert!(
        some.len() < all.len() / 10 && none.len() < 1500 && none.ends_with(&END),
        "{} {} {}",
        some.len(),
        none.len(),
        all.len()
    );
    // Few rows from each of many chunks are one record batch, not one for each chunk.
    let sparse = plain.arrow(&filter(r#"{"id":{"in":[1,100,200,300,400,499]}}"#)).unwrap();
    assert_eq!(sparse.windows(4).filter(|w| *w == [0xff; 4]).count(), 3, "schema, one batch, end");
    // A query that does not fit the table writes nothing.
    let mut out = Vec::new();
    assert_eq!(plain.write_arrow(&filter(r#"{"nobody":1}"#), &mut out).unwrap_err().kind(), "validation");
    assert!(out.is_empty());
    // What cannot be written is the caller's error, as it was given.
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("the disk is full"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    assert_eq!(plain.write_arrow(&Query::default(), &mut Full).unwrap_err().kind(), "io");
}

const PLAIN_LENGTH: usize = 48272;
const PLAIN_STREAM: u64 = 14272958028118921548;
const NESTED_LENGTH: usize = 32464;
const NESTED_STREAM: u64 = 15566277309303752090;

#[test]
fn a_masked_column_is_a_column_once_its_lock_is_opened() {
    use jazmin::LockKind::{Both, Online, Password};
    let tokens = Json::parse(&fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let token = |lock: &str| {
        let of_file = tokens.get("js-masks-access.jzm").unwrap();
        of_file.get(&format!("lock-{lock}")).unwrap().as_str().unwrap().to_owned()
    };
    let names = |table: &jazmin::Table| -> Vec<String> { table.columns().iter().map(|c| c.name.clone()).collect() };
    let masked = |table: &jazmin::Table| -> Vec<(String, String, String, jazmin::LockKind, bool, usize)> {
        let list = table.masked().unwrap().into_iter();
        list.map(|m| (m.column, m.type_name, m.lock.id, m.lock.kind, m.lock.unlocked, m.at)).collect()
    };
    let listed = |column: &str, type_name: &str, lock: &str, kind, unlocked, at| (column.to_owned(), type_name.to_owned(), lock.to_owned(), kind, unlocked, at);
    let one = |table: &jazmin::Table, id: u64, column: &str| {
        let query = Query {
            select: Some(vec![column.into()]),
            filter: Some(Json::parse(&format!("{{\"id\":{id}}}")).unwrap()),
            ..Query::default()
        };
        table.rows(&query).map(|found| found.rows[0][0].clone())
    };
    for file in ["js-masks-access.jzm", "dotnet-masks-access.jzm", "rust-masks-access.jzm"] {
        let open = |who: &str| Reader::open_path_with(fixture(file), &with_key(test_secret(who))).unwrap();
        // The owner reads every column, and is told which are masked for others.
        let owner = open("key");
        let table = owner.table(None).unwrap();
        assert_eq!(
            names(&table),
            [
                "id",
                "name",
                "country",
                "score",
                "balance",
                "joined",
                "active",
                "blob",
                "extra",
                "name_shown",
                "name_unmasked"
            ],
            "{file}"
        );
        assert_eq!(
            masked(&table),
            [
                listed("name", "string", "names", Online, true, 1),
                listed("score", "float", "scores", Password, true, 3),
                listed("joined", "datetime", "dates", Both, true, 5)
            ],
            "{file}"
        );
        assert_eq!(one(&table, 155, "score").unwrap(), Value::Float(-1.25), "{file}");
        // Bob was granted two of the three: they are listed, and are not columns yet.
        let bob = open("bob");
        let before = bob.table(None).unwrap();
        let closed = ["id", "country", "active", "extra", "name_shown", "name_unmasked"];
        assert_eq!(names(&before), closed, "{file}");
        assert_eq!(
            masked(&before),
            [
                listed("name", "string", "names", Online, false, 1),
                listed("score", "float", "scores", Password, false, 2)
            ],
            "{file}"
        );
        let name = &before.masked().unwrap()[0];
        assert_eq!(
            (name.group.as_str(), name.shown.as_deref(), name.unmasked.as_deref()),
            ("mask.name", Some("name_shown"), Some("name_unmasked")),
            "{file}"
        );
        assert_eq!(before.masked().unwrap()[1].shown, None, "{file}");
        let locks: Vec<(String, bool)> = bob.locks().unwrap().into_iter().map(|l| (l.id, l.unlocked)).collect();
        assert_eq!(locks, [("names".to_owned(), false), ("scores".to_owned(), false)], "{file}");
        assert_eq!(one(&before, 155, "score").unwrap_err().kind(), "validation", "{file}");
        // What a masked name shows, and the names of the rows that are not masked, are ordinary columns.
        assert!(
            matches!(one(&before, 155, "name_shown").unwrap(), Value::String(shown) if shown.starts_with("P••••")),
            "{file}"
        );
        assert_eq!(one(&before, 155, "name_unmasked").unwrap(), Value::Null, "{file}");
        assert_eq!(one(&before, 5, "name_unmasked").unwrap(), Value::String("Person 5 Smith".into()), "{file}");
        assert_eq!(one(&before, 5, "name_shown").unwrap(), Value::Null, "{file}");
        // A wrong password, a lock given less than it needs, a lock that is not his.
        let refused = |lock: &str, password: Option<&str>, token: Option<&str>| {
            let error = bob.unlock(lock, password, token).unwrap_err();
            (error.kind(), error.to_string())
        };
        assert_eq!(
            refused("scores", Some("see-score"), None),
            ("key", "Wrong password for lock 'scores'".into()),
            "{file}"
        );
        assert_eq!(
            refused("scores", None, None),
            ("validation", "Lock 'scores' needs its password".into()),
            "{file}"
        );
        assert_eq!(
            refused("dates", Some("see-dates"), None),
            ("validation", "No lock 'dates' is visible with this key".into()),
            "{file}"
        );
        assert_eq!(
            refused("names", Some("x"), None),
            ("validation", "Lock 'names' needs an unlock token from the file owner's key service".into()),
            "{file}"
        );
        assert_eq!(names(&bob.table(None).unwrap()), closed, "{file}");
        // The password: the column is where it was defined, in a table taken from any copy of the reader.
        let copy = bob.clone();
        bob.unlock("scores", Some("see-scores"), None).unwrap();
        bob.unlock("scores", Some("anything"), None).unwrap();
        let after = copy.table(None).unwrap();
        assert_eq!(
            names(&after),
            ["id", "country", "score", "active", "extra", "name_shown", "name_unmasked"],
            "{file}"
        );
        assert_eq!(one(&after, 155, "score").unwrap(), Value::Float(-1.25), "{file}");
        assert_eq!(
            masked(&after),
            [
                listed("name", "string", "names", Online, false, 1),
                listed("score", "float", "scores", Password, true, 2)
            ],
            "{file}"
        );
        // A table taken before keeps the columns it had.
        assert_eq!(names(&before), closed, "{file}");
        assert_eq!(one(&before, 155, "score").unwrap_err().kind(), "validation", "{file}");
        // Erin was granted none of them: to her the file has no masked column and no lock.
        let erin = open("erin");
        assert!(erin.table(None).unwrap().masked().unwrap().is_empty(), "{file}");
        assert!(erin.locks().unwrap().is_empty(), "{file}");
        assert_eq!(names(&erin.table(None).unwrap()), ["id", "country", "active", "extra"], "{file}");
        assert_eq!(
            erin.unlock("scores", Some("see-scores"), None).unwrap_err().to_string(),
            "No lock 'scores' is visible with this key",
            "{file}"
        );
    }
    // An unlock token, and a password with one: the tokens of the file the JavaScript library wrote.
    let sally = Reader::open_path_with(fixture("js-masks-access.jzm"), &with_key(test_secret("sally"))).unwrap();
    let wrong = sally.unlock("names", None, Some(&token("dates"))).unwrap_err();
    assert_eq!((wrong.kind(), wrong.to_string()), ("key", "Wrong unlock token for lock 'names'".into()));
    let wrong = sally.unlock("dates", Some("see-scores"), Some(&token("dates"))).unwrap_err();
    assert_eq!(wrong.to_string(), "Wrong password or unlock token for lock 'dates'");
    sally.unlock("names", None, Some(&token("names"))).unwrap();
    sally.unlock("dates", Some("see-dates"), Some(&token("dates"))).unwrap();
    let table = sally.table(None).unwrap();
    assert_eq!(
        names(&table),
        [
            "id",
            "name",
            "country",
            "balance",
            "joined",
            "active",
            "blob",
            "extra",
            "name_shown",
            "name_unmasked"
        ]
    );
    assert_eq!(one(&table, 152, "name").unwrap(), Value::String("Person 152 Johnson".into()));
    assert_eq!(
        jazmin::datetime_text(match one(&table, 152, "joined").unwrap() {
            Value::DateTime(ms) => ms,
            other => panic!("{other:?}"),
        }),
        "2015-02-14T08:00:00.000Z"
    );
    let unlocked: Vec<bool> = sally.locks().unwrap().into_iter().map(|l| l.unlocked).collect();
    assert_eq!(unlocked, [true, true, false]);
    // A file with no access keys has no masked columns.
    assert!(Reader::open_path(fixture("js-plain.jzm"))
        .unwrap()
        .table(None)
        .unwrap()
        .masked()
        .unwrap()
        .is_empty());
}

#[test]
fn a_locked_file_is_read_once_its_lock_is_opened() {
    use jazmin::LockKind::{Both, Online, Password};
    let tokens = Json::parse(&fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let token = |lock: &str| {
        tokens
            .get("js-locks-access.jzm")
            .unwrap()
            .get(&format!("lock-{lock}"))
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    };
    let locks =
        |reader: &Reader| -> Vec<(String, jazmin::LockKind, bool)> { reader.locks().unwrap().into_iter().map(|l| (l.id, l.kind, l.unlocked)).collect() };
    let listed = |id: &str, kind, unlocked| (id.to_owned(), kind, unlocked);
    for file in ["js-locks-access.jzm", "dotnet-locks-access.jzm"] {
        let open = |who: &str| Reader::open_path_with(fixture(file), &with_key(test_secret(who))).unwrap();
        // The owner: every lock is open, and each names where a viewer gets its token.
        let owner = open("key");
        assert_eq!(
            locks(&owner),
            [
                listed("board", Both, true),
                listed("contracts", Password, true),
                listed("payroll", Online, true)
            ],
            "{file}"
        );
        let services: Vec<Option<String>> = owner.locks().unwrap().into_iter().map(|l| l.key_service).collect();
        assert_eq!(
            services,
            [Some("https://keys.example/jazmin".into()), None, Some("https://pay.example/unlock".into())],
            "{file}"
        );
        assert_eq!(owner.read_file("contracts/za.txt").unwrap(), b"Contract for ZA", "{file}");
        assert_eq!(owner.read_file("pay/slips.bin").unwrap().len(), 600_000, "{file}");
        owner.unlock("contracts", Some("anything"), None).unwrap();
        // Bob sees the files of ZA: the payroll file and its lock are not his to know of.
        let bob = open("bob");
        assert_eq!(locks(&bob), [listed("board", Both, false), listed("contracts", Password, false)], "{file}");
        let of = |path: &str| bob.files().unwrap().into_iter().find(|f| f.path == path).unwrap().lock;
        assert_eq!((of("contracts/za.txt").as_deref(), of("index.html")), (Some("contracts"), None), "{file}");
        assert_eq!(bob.read_file("index.html").unwrap(), b"<h1>JAZMIN locks</h1>", "{file}");
        let locked = bob.read_file("contracts/za.txt").unwrap_err();
        assert!(
            matches!(&locked, Error::FileLocked(m) if m == "File 'contracts/za.txt' is locked (lock 'contracts'): unlock it with its password"),
            "{locked}"
        );
        assert!(
            matches!(bob.read_file_range("contracts/terms.txt", 0, Some(5)), Err(Error::FileLocked(_))),
            "{file}"
        );
        assert!(
            matches!(bob.unlock("contracts", Some("open-contract"), None), Err(Error::Key(m)) if m == "Wrong password for lock 'contracts'"),
            "{file}"
        );
        assert!(
            matches!(bob.unlock("contracts", None, Some("jzf1-AAAA")), Err(Error::Validation(m)) if m == "Lock 'contracts' needs its password"),
            "{file}"
        );
        assert!(
            matches!(bob.unlock("payroll", Some("x"), None), Err(Error::Validation(m)) if m == "No lock 'payroll' is visible with this key"),
            "{file}"
        );
        assert!(matches!(bob.unlock("board", Some("board-password"), None), Err(Error::Validation(_))), "{file}");
        assert!(matches!(bob.read_file("contracts/za.txt"), Err(Error::FileLocked(_))), "{file}");
        // One password opens both files of the lock, in every copy of the reader, and leaves the other lock closed.
        let copy = bob.clone();
        bob.unlock("contracts", Some("open-contracts"), None).unwrap();
        bob.unlock("contracts", Some("not looked at: the lock is open"), None).unwrap();
        assert_eq!(copy.read_file("contracts/za.txt").unwrap(), b"Contract for ZA", "{file}");
        assert_eq!(bob.read_file_range("contracts/terms.txt", 6, Some(9)).unwrap(), b"for", "{file}");
        assert_eq!(locks(&copy), [listed("board", Both, false), listed("contracts", Password, true)], "{file}");
        assert!(
            matches!(bob.read_file("board/minutes.txt"), Err(Error::FileLocked(m)) if m.ends_with("its password and an unlock token from the file owner's key service")),
            "{file}"
        );
        // Another reader of the same file starts with every lock closed.
        assert!(matches!(open("bob").read_file("contracts/za.txt"), Err(Error::FileLocked(_))), "{file}");
        // An online lock: a token, which only the file it was made for takes.
        let sally = open("sally");
        assert!(matches!(sally.unlock("payroll", None, None), Err(Error::Validation(_))), "{file}");
        assert!(matches!(sally.unlock("payroll", None, Some("jzf1-AAAA")), Err(Error::Key(_))), "{file}");
        assert!(
            matches!(sally.unlock("payroll", None, Some(&token("board"))), Err(Error::Key(m)) if m == "Wrong unlock token for lock 'payroll'"),
            "{file}"
        );
        if file.starts_with("js-") {
            sally.unlock("payroll", None, Some(&token("payroll"))).unwrap();
            let slips = sally.read_file("pay/slips.bin").unwrap();
            assert!(slips.iter().enumerate().all(|(i, b)| *b == ((i * 17 + 3) & 255) as u8), "{file}");
            assert_eq!(
                sally.read_file_range("pay/slips.bin", 262_140, Some(262_148)).unwrap(),
                slips[262_140..262_148],
                "{file}"
            );
            assert!(
                matches!(sally.unlock("board", Some("board-password"), Some(&token("payroll"))), Err(Error::Key(m)) if m == "Wrong password or unlock token for lock 'board'")
            );
            sally.unlock("board", Some("board-password"), Some(&token("board"))).unwrap();
            assert_eq!(sally.read_file("board/minutes.txt").unwrap(), b"Minutes of the board");
        } else {
            assert!(matches!(sally.unlock("payroll", None, Some(&token("payroll"))), Err(Error::Key(_))), "{file}");
        }
    }
    // A file with no locks.
    let plain = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    assert!(plain.locks().unwrap().is_empty());
    assert!(matches!(plain.unlock("contracts", Some("x"), None), Err(Error::Validation(_))));
}

fn test_secret(name: &str) -> String {
    let keys = Json::parse(&fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
    keys.get(name)
        .and_then(Json::as_str)
        .unwrap_or_else(|| panic!("keys.json has no '{name}'"))
        .to_owned()
}

/// Opens with a key, and keeps no record of a key's last use (spec 7.7): the tests leave nothing behind, and
/// read files at times a record would refuse. `the_last_use_of_a_key_is_recorded` tests the record.
fn with_key(text: impl Into<String>) -> OpenOptions {
    OpenOptions {
        access_state: AccessState::Off,
        ..OpenOptions::key(text)
    }
}

fn every_row(reader: &Reader) -> jazmin::Rows {
    reader.table(None).unwrap().rows(&Query::default()).unwrap()
}

#[test]
fn a_file_with_a_key_or_a_password_holds_the_rows_of_the_plain_file() {
    let plain = every_row(&Reader::open_path(fixture("js-plain.jzm")).unwrap());
    for name in ["js-key.jzm", "dotnet-key.jzm", "browser-key.jzm"] {
        let reader = Reader::open_path_with(fixture(name), &with_key(test_secret("key"))).unwrap();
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
    let verified = Reader::open_with(all.clone(), &with_key(test_secret("key"))).unwrap().verify().unwrap();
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
    assert_eq!(kind("js-key.jzm", with_key(test_secret("bob"))), Some("key")); // an access key
    assert_eq!(kind("js-key.jzm", with_key(&key[..key.len() - 1])), Some("key")); // cut short
    assert_eq!(kind("js-key.jzm", with_key(key.to_uppercase())), Some("key")); // mistyped
    assert_eq!(kind("js-key.jzm", with_key("")), Some("key"));
    assert_eq!(kind("js-password.jzm", OpenOptions::default()), Some("key"));
    assert_eq!(kind("js-password.jzm", OpenOptions::password("not-the-password")), Some("key"));
    assert_eq!(kind("js-password.jzm", OpenOptions::password("")), Some("key"));
    assert_eq!(kind("js-password.jzm", with_key(key.clone())), Some("key"));
    // A file with no key is not read with one: the caller believes it is protected (spec 7.5).
    assert_eq!(kind("js-plain.jzm", with_key(key.clone())), Some("key"));
    assert_eq!(kind("js-plain.jzm", OpenOptions::password(password.clone())), Some("key"));
    // An empty password was still given: it is refused as any other is.
    assert_eq!(kind("js-plain.jzm", OpenOptions::password("")), Some("key"));
    // Both at once is a mistake in the call.
    assert_eq!(
        kind(
            "js-key.jzm",
            OpenOptions {
                key: Some(key.clone()),
                password: Some(password),
                ..OpenOptions::default()
            }
        ),
        Some("validation")
    );
    // An access-controlled file opens with its owner key or an access key, and with nothing else.
    assert_eq!(kind("js-access.jzm", with_key(key)), None);
    assert_eq!(kind("js-access.jzm", OpenOptions::default()), Some("key"));
    assert_eq!(kind("js-access.jzm", OpenOptions::password("jazmin-interop")), Some("key"));
}

#[test]
fn secrets_are_not_printed() {
    let options = with_key(test_secret("key"));
    let printed = format!("{options:?}");
    assert_eq!(
        printed,
        "OpenOptions { key: set, password: none, unlock_token: none, now: None, access_state: Off }"
    );
    let error = Reader::open_path_with(fixture("js-plain.jzm"), &options).err().unwrap().to_string();
    assert!(!error.contains(&test_secret("key")[5..]), "{error}");
}

/// A file with a key: any changed byte is found. Every byte of a small file is changed in turn, everything is read
/// with the right key, and nothing may be read without an error: every byte is the preamble (checked by `verify`,
/// or part of what the keys are derived from), a section (its tag) or the trailer (its CRC-32).
#[test]
fn a_changed_byte_of_an_encrypted_file_is_always_found() {
    let options = with_key(test_secret("key"));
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

/// An access-controlled file, with its owner key: any changed byte is found. Bytes of a small file are changed in
/// turn, everything is read, and nothing may be read without an error: every byte is the preamble, a section
/// (the signature covers the header and the key-slot list, and a digest every other section), or the trailer.
///
/// Changing every byte of both files takes minutes, so each run changes every byte of the first 256 and the last
/// 8 KiB (the preamble, and the header, key slots, signature and trailer), and one byte in 32 of the rest, not
/// the same ones in the two files. Set `JAZMIN_EVERY_BYTE` to change them all.
#[test]
fn a_changed_byte_of_a_shared_file_is_always_found_by_its_owner() {
    let options = with_key(test_secret("key"));
    let read_all = |bytes: Vec<u8>| -> jazmin::Result<()> {
        let reader = Reader::open_with(bytes, &options)?;
        for name in reader.tables() {
            reader.table(Some(name))?.rows(&Query::default())?;
        }
        reader.verify().map(|_| ())
    };
    let every_byte = std::env::var_os("JAZMIN_EVERY_BYTE").is_some();
    for (n, file) in ["js-access.jzm", "dotnet-access.jzm"].into_iter().enumerate() {
        let original = bytes(file);
        read_all(original.clone()).unwrap();
        let (mut format, mut key) = (0u32, 0u32);
        for at in 0..original.len() {
            if !every_byte && at >= 256 && at + 8192 < original.len() && at % 32 != n * 16 {
                continue;
            }
            let change = [0x01u8, 0x80, 0xff][at % 3];
            let mut damaged = original.clone();
            damaged[at] ^= change;
            match read_all(damaged) {
                Ok(()) => panic!("{file}, byte {at} ^ {change:#x}: read with no error"),
                Err(Error::Format(_)) => format += 1,
                Err(Error::Key(_)) => key += 1,
                Err(other) => panic!("{file}, byte {at} ^ {change:#x}: a {} error: {other}", other.kind()),
            }
        }
        println!(
            "{file}: of {} changes, {format} are a format error, {key} a key error, none is read",
            format + key
        );
    }
}

/// An access key reads what it was granted and nothing else, whatever is done to the file (spec 7.6.6): with every
/// byte changed in turn, Bob's key gives an error or exactly Bob's rows, never other rows or other values. A change
/// that Bob's key does not notice is in a part of the file it never reads: another key's partitions, columns or
/// slot, or the owner's sections.
#[test]
fn an_access_key_gives_its_own_rows_or_an_error() {
    let options = with_key(test_secret("bob"));
    let read = |bytes: Vec<u8>| -> jazmin::Result<jazmin::Rows> { Reader::open_with(bytes, &options)?.table(None)?.rows(&Query::default()) };
    let original = bytes("js-access.jzm");
    let expected = read(original.clone()).unwrap();
    assert_eq!(expected.rows.len(), 80);
    let names: Vec<&str> = expected.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "name", "country", "score", "joined", "active", "extra"]);
    let (mut refused, mut unread) = (0u32, 0u32);
    // Every byte of the first 256 and the last 8 KiB, and one in 32 of the rest.
    for at in (0..original.len()).filter(|at| *at < 256 || at + 8192 >= original.len() || at % 32 == 7) {
        let change = [0x01u8, 0x80, 0xff][at % 3];
        let mut damaged = original.clone();
        damaged[at] ^= change;
        match read(damaged) {
            Ok(rows) => {
                assert_eq!(rows, expected, "byte {at} ^ {change:#x}: other rows");
                unread += 1;
            }
            Err(Error::Format(_) | Error::Key(_)) => refused += 1,
            Err(other) => panic!("byte {at} ^ {change:#x}: a {} error: {other}", other.kind()),
        }
    }
    // Bob's partition is a sixth of the rows: most of the file is not his to read, and some of it is.
    assert!(refused > 1000 && unread > refused, "{refused} refused, {unread} unread");
    println!(
        "of {} changes, {refused} are refused, {unread} are in parts this key does not read",
        refused + unread
    );
}

/// The 600,000 bytes of `docs/za.bin` and `docs/shared.bin` in the files fixtures.
fn pattern() -> Vec<u8> {
    (0..600_000u32).map(|i| ((i * 31 + 7) & 255) as u8).collect()
}

/// Embedded files (spec 6.8): the bytes that were stored come back, whole and in parts, from a file with a key
/// and from an access-controlled file, by each key that was granted them.
#[test]
fn embedded_files_are_the_bytes_that_were_stored() {
    let pattern = pattern();
    for (file, who, sees) in [
        (
            "js-files-key.jzm",
            "key",
            vec!["docs/shared.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html"],
        ),
        (
            "dotnet-files-key.jzm",
            "key",
            vec!["docs/shared.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html"],
        ),
        (
            "js-files-access.jzm",
            "key",
            vec!["docs/shared.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html"],
        ),
        ("dotnet-files-access.jzm", "bob", vec!["docs/za.bin", "empty.txt", "img/logo.svg", "index.html"]),
        ("js-files-access.jzm", "sally", vec!["docs/shared.bin", "empty.txt", "index.html"]),
        (
            "dotnet-files-access.jzm",
            "erin",
            vec!["docs/shared.bin", "docs/za.bin", "empty.txt", "index.html"],
        ),
    ] {
        let reader = Reader::open_path_with(fixture(file), &with_key(test_secret(who))).unwrap();
        let listed = reader.files().unwrap();
        assert_eq!(listed.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), sees, "{file} {who}");
        for f in &listed {
            let bytes = reader.read_file(&f.path).unwrap();
            assert_eq!(bytes.len() as u64, f.size, "{file} {who} {}", f.path);
            match f.path.as_str() {
                "index.html" => assert_eq!(bytes, b"<h1>JAZMIN interop</h1>", "{file} {who}"),
                "empty.txt" => assert!(bytes.is_empty() && f.media_type == "text/plain", "{file} {who}: {}", f.media_type),
                "img/logo.svg" => assert_eq!(bytes, br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#, "{file} {who}"),
                _ => assert!(bytes == pattern, "{file} {who} {}", f.path),
            }
        }
        // Parts of a file of three blocks, at every edge of a block and of the file.
        if let Some(path) = sees.iter().find(|path| path.ends_with(".bin")) {
            const BLOCK: u64 = 256 * 1024;
            for (start, end) in [
                (0, 1),
                (BLOCK - 1, BLOCK),
                (BLOCK - 1, BLOCK + 1),
                (BLOCK, 2 * BLOCK),
                (2 * BLOCK - 3, 600_000),
                (599_999, 600_000),
                (600_000, 600_000),
                (7, 7),
            ] {
                let part = reader.read_file_range(path, start, Some(end)).unwrap();
                assert!(part == pattern[start as usize..end as usize], "{file} {who} {path} {start}..{end}");
            }
            assert!(reader.read_file_range(path, 599_990, None).unwrap() == pattern[599_990..]);
            assert!(reader.read_file_range(path, 599_990, Some(u64::MAX)).unwrap() == pattern[599_990..]);
            assert!(matches!(reader.read_file_range(path, 600_001, None), Err(Error::Validation(_))));
            assert!(matches!(reader.read_file_range(path, 9, Some(8)), Err(Error::Validation(_))));
        }
        // A file this key was not granted is a path that is not there; so is one the file does not have.
        for path in ["docs/shared.bin", "docs/za.bin", "img/logo.svg", "docs/none.bin", "", "/index.html"] {
            if !sees.contains(&path) {
                assert!(matches!(reader.read_file(path), Err(Error::Validation(_))), "{file} {who} {path}");
                assert!(
                    matches!(reader.read_file_range(path, 0, Some(1)), Err(Error::Validation(_))),
                    "{file} {who} {path}"
                );
            }
        }
    }
    // A file with no embedded files, and one with no key.
    assert!(Reader::open_path(fixture("js-plain.jzm")).unwrap().files().unwrap().is_empty());
}

/// A changed byte in an embedded file is found: by the whole-file check alone, with nothing else read (a file with
/// a key, and an access-controlled file by its owner), and by reading the files (an access key, which cannot check
/// the whole file). A byte in each 4 KiB of the file is changed, and every byte of the last 2 KiB, so every block
/// and every directory is met many times.
#[test]
fn a_changed_byte_of_an_embedded_file_is_found() {
    for (file, who, whole_file) in [
        ("js-files-key.jzm", "key", true),
        ("dotnet-files-access.jzm", "key", true),
        ("js-files-access.jzm", "bob", false),
    ] {
        let options = with_key(test_secret(who));
        let read_all = |bytes: Vec<u8>| -> jazmin::Result<Vec<u8>> {
            let reader = Reader::open_with(bytes, &options)?;
            let mut read = Vec::new();
            if whole_file {
                reader.verify()?;
                return Ok(read);
            }
            for f in reader.files()? {
                read.extend_from_slice(f.path.as_bytes());
                read.extend_from_slice(&reader.read_file(&f.path)?);
            }
            Ok(read)
        };
        let original = bytes(file);
        let expected = read_all(original.clone()).unwrap();
        let (mut refused, mut unread) = (0u32, 0u32);
        for at in (0..original.len()).filter(|at| at % 4096 == 1999 || at + 2048 >= original.len()) {
            let change = [0x01u8, 0x80, 0xff][at % 3];
            let mut damaged = original.clone();
            damaged[at] ^= change;
            match read_all(damaged) {
                // Only an access key may meet a change it does not notice: in a part of the file it never reads.
                Ok(read) if !whole_file => {
                    assert!(read == expected, "{file} {who}, byte {at} ^ {change:#x}: other bytes");
                    unread += 1;
                }
                Ok(_) => panic!("{file} {who}, byte {at} ^ {change:#x}: read with no error"),
                Err(Error::Format(_) | Error::Key(_)) => refused += 1,
                Err(other) => panic!("{file} {who}, byte {at} ^ {change:#x}: a {} error: {other}", other.kind()),
            }
        }
        assert!(refused > 100, "{file} {who}: {refused} refused");
        println!(
            "{file} with {who}: of {} changes, {refused} are refused, {unread} are in parts this key does not read",
            refused + unread
        );
    }
}

/// Spec 7.7, check 3: a key that expires leaves a record of when it last opened the file, and is refused when the
/// clock is later set back, or when the record was changed. The JavaScript and .NET libraries keep the same record
/// in the same place, so the record one of them wrote is read here.
#[test]
fn the_last_use_of_a_key_is_recorded() {
    let folder = std::env::temp_dir().join(format!("jazmin-last-seen-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let open = |file: &str, name: &str, now: i64, state: &AccessState| {
        let options = OpenOptions {
            now: Some(now),
            access_state: state.clone(),
            ..OpenOptions::key(test_secret(name))
        };
        Reader::open_path_with(fixture(file), &options)
            .map(|_| ())
            .map_err(|e| (e.kind(), e.to_string()))
    };
    let kept = AccessState::Directory(folder.clone());
    let minutes = |n: i64| n * 60_000;
    let last = 4_070_908_800_000; // 2099-01-01T00:00:00.000Z, when Erin's key expires
                                  // What the JavaScript library writes for Erin's key at that moment, for each file: the name and the text.
    let written = [
        (
            "js-access.jzm",
            "8d9ab708ab9967451502eb2f08054285.e0703e848ad7379b.json",
            r#"{"lastSeen":4070908800000,"mac":"e24b6b78a387922e528bccaad366e8aefb6d1721fe93b9246a840d5a953f46c2"}"#,
        ),
        (
            "dotnet-access.jzm",
            "edf282f8a85f7e2c127bf781743e284c.e0703e848ad7379b.json",
            r#"{"lastSeen":4070908800000,"mac":"bb8c1d92129ae742d6c4130142adadbaea4f4258e7aa194601fdd0d531adfe4b"}"#,
        ),
    ];
    let start = last - minutes(60 * 24 * 365);
    for (n, (file, name, text)) in written.into_iter().enumerate() {
        // No record, and no folder, until a key that expires opens the file: Bob's and the owner's do not expire.
        if n == 0 {
            open(file, "bob", start, &kept).unwrap();
            open(file, "key", start, &kept).unwrap();
            assert!(!folder.exists());
        }
        let record = folder.join(name);
        let read = || fs::read_to_string(&record).unwrap();
        open(file, "erin", start, &kept).unwrap();
        let first = read();
        assert!(first.starts_with(&format!("{{\"lastSeen\":{start},\"mac\":\"")), "{first}");
        // Later: the record moves on. Earlier by five minutes or less: allowed, and the record stays.
        open(file, "erin", start + minutes(10), &kept).unwrap();
        let second = read();
        assert_ne!(second, first);
        open(file, "erin", start + minutes(5), &kept).unwrap();
        assert_eq!(read(), second, "{file}");
        // Earlier by more: refused, with the record as it was. Without a record it is not noticed.
        let (kind, why) = open(file, "erin", start + minutes(5) - 1, &kept).unwrap_err();
        assert!(kind == "access-expired" && why.contains("Clock rollback"), "{file}: {why}");
        assert_eq!(read(), second, "{file}");
        open(file, "erin", start + minutes(5) - 1, &AccessState::Off).unwrap();
        // The same bytes as the JavaScript library writes for the same moment, so the libraries share a record.
        open(file, "erin", last, &kept).unwrap();
        assert_eq!(read(), text, "{file}");
        // A record that was changed: another time under the old MAC, a MAC of another file's record, text that
        // is not a record, bytes that are not text. Each is refused, and is not written over.
        let other = written[1 - n].2;
        let forged = text.replace("4070908800000", "1000");
        for changed in [
            forged.as_bytes(),
            other.as_bytes(),
            b"{}",
            b"",
            b"[1]",
            b"\xff\xfe",
            br#"{"lastSeen":1.5,"mac":"00"}"#,
        ] {
            fs::write(&record, changed).unwrap();
            let (kind, why) = open(file, "erin", last, &kept).unwrap_err();
            assert!(kind == "access-expired" && why.contains("was modified"), "{file}: {why}");
            assert_eq!(fs::read(&record).unwrap(), changed, "{file}");
        }
        // A key that has expired is refused before the record is looked at or written.
        fs::remove_file(&record).unwrap();
        assert_eq!(open(file, "erin", last + 1, &kept).unwrap_err().0, "access-expired");
        assert!(!record.exists(), "{file}");
        // Nothing else is left in the folder.
        open(file, "erin", last, &kept).unwrap();
        let names: Vec<String> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert!(names.iter().all(|name| name.ends_with(".json")) && names.len() == n + 1, "{names:?}");
    }
    fs::remove_dir_all(&folder).unwrap();
}

/// An online key (spec 7.7), beyond the conformance cases: what it reads with its unlock token is what a key
/// with the same grant reads, the token is checked before it is used, and it opens nothing by itself.
#[test]
fn an_online_key_needs_its_unlock_token() {
    let tokens = Json::parse(&fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
    let token = |file: &str| tokens.get(file).and_then(|of| of.get("carol")).and_then(Json::as_str).unwrap().to_owned();
    // The files the JavaScript library wrote: the suite has tokens for those only (spec/conformance/README.md).
    {
        let (file, other) = ("js-access.jzm", "js-regrouped-access.jzm");
        let open = |name: &str, token: Option<String>| {
            let options = OpenOptions {
                unlock_token: token,
                ..with_key(test_secret(name))
            };
            Reader::open_path_with(fixture(file), &options)
        };
        assert!(matches!(open("carol", None), Err(Error::UnlockRequired(_))), "{file}");
        // Carol and Erin were granted the same rows and columns: with her token Carol reads what Erin reads.
        let (carol, erin) = (open("carol", Some(token(file))).unwrap(), open("erin", None).unwrap());
        assert_eq!(every_row(&carol), every_row(&erin), "{file}");
        assert_eq!(every_row(&carol).rows.len(), 500, "{file}");
        assert!(
            matches!(carol.verify(), Err(Error::Validation(_))),
            "{file}: only the owner checks the whole file"
        );
        // The token of another file, one mistyped, and text that is not a token: a key error each, with the reason.
        let refused = |token: String| open("carol", Some(token)).err().map(|e| (e.kind(), e.to_string())).unwrap();
        let (kind, why) = refused(token(other));
        assert!(kind == "key" && why.contains("not valid for this key and file"), "{file}: {why}");
        let mistyped = token(file).replace("jzu1-", "jzu1-A");
        for text in [mistyped.as_str(), "jzu1-", "jzu1-AAAA", "", &test_secret("carol")] {
            assert_eq!(refused(text.into()).0, "key", "{file}: {text}");
        }
        // The token is half of what opens the slot: with another key it opens nothing, and it is not a key.
        assert!(open("bob", Some(token(file))).is_ok(), "{file}: a key that needs no token does not use one");
        let alone = Reader::open_path_with(fixture(file), &with_key(token(file)));
        assert!(matches!(alone, Err(Error::Key(_))), "{file}");
        // A token that is not one is refused whichever key it came with.
        assert!(matches!(open("bob", Some("jzu1-AAAA".into())), Err(Error::Key(_))), "{file}");
    }
    // Carol's token for a file with embedded files: she lists and reads what her grant gives.
    {
        let file = "js-files-access.jzm";
        let options = OpenOptions {
            unlock_token: Some(token(file)),
            ..with_key(test_secret("carol"))
        };
        let reader = Reader::open_path_with(fixture(file), &options).unwrap();
        assert!(!reader.files().unwrap().is_empty(), "{file}");
        assert_eq!(reader.read_file("index.html").unwrap().len(), 23, "{file}");
    }
}

/// What an access-controlled file gives each key (spec 7.6.6), beyond the conformance cases: one row by its number,
/// and what only the owner may do.
#[test]
fn a_shared_file_by_key() {
    for file in ["js-access.jzm", "dotnet-access.jzm"] {
        let open = |name: &str| Reader::open_path_with(fixture(file), &with_key(test_secret(name))).unwrap();
        let owner = open("key");
        let whole = owner.table(None).unwrap();
        let bob = open("bob");
        let part = bob.table(None).unwrap();
        // Row numbers are the file's, whatever the key: Bob reads his rows by them, and no others.
        let ids: Vec<u64> = (0..500).filter(|row| part.get(*row).is_ok()).collect();
        assert_eq!(ids.len(), 80, "{file}");
        for row in &ids {
            let (mine, all) = (part.get(*row).unwrap(), whole.get(*row).unwrap());
            assert_eq!(all[2], Value::String("ZA".into()), "{file} row {row}");
            // The same values, without the two columns Bob was not given (balance and blob, at 4 and 7).
            let shown: Vec<&Value> = all.iter().enumerate().filter(|(i, _)| *i != 4 && *i != 7).map(|(_, v)| v).collect();
            assert_eq!(mine.iter().collect::<Vec<_>>(), shown, "{file} row {row}");
        }
        assert!(matches!(part.get(1), Err(Error::Key(_))), "{file}: a row of another partition");
        assert!(matches!(part.get(500), Err(Error::Validation(_))), "{file}");
        assert!(part.indexes().is_empty() && !whole.indexes().is_empty(), "{file}");
        // Only the owner can check the whole file.
        assert_eq!(owner.verify().unwrap().checked_by.name(), "signature", "{file}");
        assert!(matches!(bob.verify(), Err(Error::Validation(_))), "{file}");
        assert!(owner.is_encrypted() && bob.is_encrypted());
    }
    // A key's text is checked before anything is tried with it.
    let mistyped = test_secret("bob").replace("jza1-", "jza1-A");
    for text in [mistyped.as_str(), "jza1-", "jza1-AAAA"] {
        let refused = Reader::open_path_with(fixture("js-access.jzm"), &with_key(text));
        assert!(matches!(refused, Err(Error::Key(_))), "{text}");
    }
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

/// The order of two cells of one column, as the format orders them (spec 5.2); `None` when either is null.
fn cell_order(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        (Value::Int(a), Value::Int(b)) | (Value::DateTime(a), Value::DateTime(b)) => Some(a.cmp(b)),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
        (Value::String(a), Value::String(b)) => Some(a.encode_utf16().cmp(b.encode_utf16())),
        // The fixtures' decimals have few digits: a float holds them exactly enough to order them.
        (Value::Decimal(a), Value::Decimal(b)) => a.parse::<f64>().unwrap().partial_cmp(&b.parse::<f64>().unwrap()),
        _ => None,
    }
}

/// A cell as a filter's value.
fn cell_json(value: &Value) -> Option<String> {
    Some(match value {
        Value::Bool(v) => v.to_string(),
        Value::Int(v) | Value::DateTime(v) => v.to_string(),
        Value::Float(v) if v.is_finite() => format!("{v:?}"),
        Value::Decimal(v) => format!("\"{v}\""),
        Value::String(v) => {
            let mut text = String::from("\"");
            for c in v.chars() {
                match c {
                    '"' | '\\' => text.extend(['\\', c]),
                    c if (c as u32) < 0x20 => text.push_str(&format!("\\u{:04x}", c as u32)),
                    c => text.push(c),
                }
            }
            text + "\""
        }
        _ => return None,
    })
}

#[test]
fn chunk_statistics_never_change_what_a_filter_selects() {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let mut filters = 0;
    for file in [
        "js-plain.jzm",
        "dotnet-plain.jzm",
        "js-appended.jzm",
        "dotnet-appended.jzm",
        "js-brotli.jzm",
        "dotnet-paged-compact.jzm",
    ] {
        let table = Reader::open_path(fixture(file)).unwrap().table(None).unwrap();
        let all = table.rows(&Query::default()).unwrap();
        let ids: Vec<usize> = (0..all.rows.len()).collect();
        for (c, column) in all.columns.iter().enumerate() {
            // Values to compare with: the first and the last cell, and some between, so that a value falls at the
            // start, the end and the middle of chunks.
            let samples: Vec<&Value> = all.rows.iter().step_by(61).chain(all.rows.last()).map(|row| &row[c]).collect();
            type Expected<'a> = Box<dyn Fn(&Value) -> bool + 'a>;
            let mut checks: Vec<(String, Expected)> = vec![
                (format!(r#"{{"{}":{{"isNull":true}}}}"#, column.name), Box::new(|v| *v == Value::Null)),
                (format!(r#"{{"{}":{{"isNull":false}}}}"#, column.name), Box::new(|v| *v != Value::Null)),
            ];
            for (k, sample) in samples.iter().copied().enumerate() {
                let Some(json) = cell_json(sample) else { continue };
                type Holds = fn(Option<std::cmp::Ordering>) -> bool;
                let operators: [(&str, Holds); 6] = [
                    ("eq", |o| o == Some(Equal)),
                    ("ne", |o| o.is_some_and(|o| o != Equal)),
                    ("gt", |o| o == Some(Greater)),
                    ("gte", |o| matches!(o, Some(Greater | Equal))),
                    ("lt", |o| o == Some(Less)),
                    ("lte", |o| matches!(o, Some(Less | Equal))),
                ];
                for (operator, holds) in operators {
                    let name = &column.name;
                    checks.push((
                        format!(r#"{{"{name}":{{"{operator}":{json}}}}}"#),
                        Box::new(move |v| holds(cell_order(v, sample))),
                    ));
                    checks.push((
                        format!(r#"{{"not":{{"{name}":{{"{operator}":{json}}}}}}}"#),
                        Box::new(move |v| !holds(cell_order(v, sample))),
                    ));
                }
                // Two values at once, and a range between two samples.
                let other = samples[(k + 3) % samples.len()];
                if let Some(other_json) = cell_json(other) {
                    checks.push((
                        format!(r#"{{"{}":{{"in":[{json},{other_json}]}}}}"#, column.name),
                        Box::new(move |v| cell_order(v, sample) == Some(Equal) || cell_order(v, other) == Some(Equal)),
                    ));
                    checks.push((
                        format!(r#"{{"{}":{{"gte":{json},"lt":{other_json}}}}}"#, column.name),
                        Box::new(move |v| matches!(cell_order(v, sample), Some(Greater | Equal)) && cell_order(v, other) == Some(Less)),
                    ));
                }
            }
            for (filter, expected) in checks {
                filters += 1;
                let wanted: Vec<usize> = ids.iter().copied().filter(|i| expected(&all.rows[*i][c])).collect();
                let query = Query {
                    filter: Some(Json::parse(&filter).unwrap_or_else(|| panic!("{filter}"))),
                    ..Query::default()
                };
                let rows = |query: &Query| table.rows(query).unwrap_or_else(|e| panic!("{file} {filter}: {e}")).rows;
                assert!(rows(&query).iter().eq(wanted.iter().map(|i| &all.rows[*i])), "{file} {filter}");
                assert_eq!(table.count(query.filter.as_ref()).unwrap(), wanted.len() as u64, "{file} {filter}: count");
                // A page from the end, and another column than the filter's.
                let other = (c + 1) % all.columns.len();
                let page = Query {
                    select: Some(vec![all.columns[other].name.clone()]),
                    offset: 5,
                    limit: Some(70),
                    reverse: true,
                    ..query.clone()
                };
                assert!(
                    rows(&page)
                        .iter()
                        .map(|row| &row[0])
                        .eq(wanted.iter().rev().skip(5).take(70).map(|i| &all.rows[*i][other])),
                    "{file} {filter}: a page"
                );
            }
        }
    }
    assert!(filters > 3000, "only {filters} filters were checked");
}

/// Bytes in memory that count what is read of them.
struct Counted {
    bytes: Vec<u8>,
    read: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl jazmin::Source for Counted {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.read.fetch_add(buf.len() as u64, std::sync::atomic::Ordering::Relaxed);
        self.bytes.read_at(offset, buf)
    }
}

#[test]
fn a_filter_reads_only_the_chunks_that_may_hold_its_rows() {
    use jazmin::Source;
    use std::sync::atomic::Ordering::Relaxed;
    let read = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let source = Counted {
        bytes: bytes("js-plain.jzm"),
        read: read.clone(),
    };
    assert!(!source.is_empty());
    let table = Reader::open(source).unwrap().table(None).unwrap();
    let query = |filter: &str| Query {
        filter: Json::parse(filter),
        ..Query::default()
    };
    // The bytes a call reads, after the table's chunk directory and the id column's statistics are in memory.
    table.count(Some(&Json::parse(r#"{"id":{"lt":0}}"#).unwrap())).unwrap();
    let cost = |call: &mut dyn FnMut() -> u64| {
        let before = read.load(Relaxed);
        let rows = call();
        (rows, read.load(Relaxed) - before)
    };
    let (rows, everything) = cost(&mut || table.rows(&Query::default()).unwrap().rows.len() as u64);
    assert_eq!(rows, 500);
    // The file has 8 chunks, in the order of id: ten rows of one chunk, and the page of the id column's index.
    let (rows, few) = cost(&mut || table.rows(&query(r#"{"id":{"gte":300,"lt":310}}"#)).unwrap().rows.len() as u64);
    assert_eq!(rows, 10);
    assert!(few * 2 < everything, "{few} of {everything} bytes were read for ten rows of one chunk");
    // Rows that no chunk can hold: nothing is read.
    let (rows, none) = cost(&mut || table.rows(&query(r#"{"id":{"lt":-5}}"#)).unwrap().rows.len() as u64);
    assert_eq!((rows, none), (0, 0));
    // A filter that every row meets is counted from the statistics alone (an index is not asked about a `not`).
    let (rows, counted) = cost(&mut || table.count(Some(&Json::parse(r#"{"not":{"id":{"lt":0}}}"#).unwrap())).unwrap());
    assert_eq!((rows, counted), (500, 0));
    // A range is counted from the index: no chunk is read.
    let (rows, counted) = cost(&mut || table.count(Some(&Json::parse(r#"{"id":{"gte":300}}"#).unwrap())).unwrap());
    assert_eq!(rows, 200);
    assert!(counted * 2 < everything, "{counted} of {everything} bytes were read to count rows from 300");
}

#[test]
fn an_index_finds_rows_that_statistics_cannot() {
    use std::sync::atomic::Ordering::Relaxed;
    for file in [
        "js-plain.jzm",
        "dotnet-plain.jzm",
        "js-appended.jzm",
        "dotnet-appended.jzm",
        "js-paged-compact.jzm",
        "dotnet-paged-compact.jzm",
        "js-key.jzm",
    ] {
        let read = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let source = Counted {
            bytes: bytes(file),
            read: read.clone(),
        };
        let options = if file == "js-key.jzm" {
            with_key(test_secret("key"))
        } else {
            OpenOptions::default()
        };
        let table = Reader::open_with(source, &options).unwrap().table(None).unwrap();
        assert!(table.indexes().iter().any(|index| index.column == "name" && index.kind == "sorted"), "{file}");
        let all = table.rows(&Query::default()).unwrap();
        let at = |name: &str| all.columns.iter().position(|c| c.name == name).unwrap();
        let (name, country) = (at("name"), at("country"));
        let cost = |call: &mut dyn FnMut() -> u64| {
            let before = read.load(Relaxed);
            let rows = call();
            (rows, read.load(Relaxed) - before)
        };
        let (_, everything) = cost(&mut || table.rows(&Query::default()).unwrap().rows.len() as u64);
        // Names are in no order in the file, so every chunk's statistics allow any name: a scan reads them all.
        let wanted = all
            .rows
            .iter()
            .rev()
            .find_map(|row| if let Value::String(s) = &row[name] { Some(s.clone()) } else { None })
            .unwrap();
        let expected: Vec<&Vec<Value>> = all.rows.iter().filter(|row| row[name] == Value::String(wanted.clone())).collect();
        let filter = Json::parse(&format!(r#"{{"name":{}}}"#, cell_json(&Value::String(wanted.clone())).unwrap())).unwrap();
        let query = Query {
            filter: Some(filter.clone()),
            ..Query::default()
        };
        table.rows(&query).unwrap(); // the index's directory and the column's statistics are in memory after this
        let mut found = Vec::new();
        let (_, lookup) = cost(&mut || {
            found = table.rows(&query).unwrap().rows;
            found.len() as u64
        });
        assert!(found.iter().eq(expected.iter().copied()), "{file}: rows named {wanted}");
        assert!(
            lookup * 2 < everything,
            "{file}: {lookup} of {everything} bytes were read for {} row(s) by name",
            found.len()
        );
        // Counting the rows of one value, or of none, reads the index only.
        let za = all.rows.iter().filter(|row| row[country] == Value::String("ZA".into())).count() as u64;
        let (rows, counted) = cost(&mut || table.count(Some(&Json::parse(r#"{"country":"ZA"}"#).unwrap())).unwrap());
        assert_eq!(rows, za, "{file}");
        assert!(
            za > 0 && counted * 2 < everything,
            "{file}: {counted} of {everything} bytes were read to count a country"
        );
        // A search for text that few rows hold reads the trigram index and their chunks; for text that none holds,
        // the index alone.
        let rare = &wanted[..wanted.len().min(9)];
        let search = Query {
            filter: Json::parse(&format!(
                r#"{{"name":{{"contains":{}}}}}"#,
                cell_json(&Value::String(rare.to_string())).unwrap()
            )),
            ..Query::default()
        };
        let (rows, searched) = cost(&mut || table.rows(&search).unwrap().rows.len() as u64);
        let (none, unfound) = cost(&mut || {
            table
                .rows(&Query {
                    filter: Json::parse(r#"{"name":{"contains":"qqqq"}}"#),
                    ..Query::default()
                })
                .unwrap()
                .rows
                .len() as u64
        });
        assert_eq!(none, 0, "{file}");
        assert!(
            rows > 0 && unfound > 0 && unfound < searched && searched < everything,
            "{file}: {unfound} and {searched} of {everything} bytes were read for searches in text ({rows} rows)"
        );
        let nulls = all.rows.iter().filter(|row| row[name] == Value::Null).count() as u64;
        assert_eq!(table.count(Some(&Json::parse(r#"{"name":null}"#).unwrap())).unwrap(), nulls, "{file}");
        // Lookups together: both, either, a start of text, a list, and values no row has.
        let checks: Vec<(&str, Check)> = vec![
            (r#"{"name":{"startsWith":"Person 4"},"country":"ZA"}"#, {
                let check: Check =
                    Box::new(move |row| matches!(&row[name], Value::String(s) if s.starts_with("Person 4")) && row[country] == Value::String("ZA".into()));
                check
            }),
            (
                r#"{"or":[{"country":"NA"},{"name":{"startsWith":"Person 49"}},{"name":null}]}"#,
                Box::new(move |row| {
                    row[country] == Value::String("NA".into())
                        || matches!(&row[name], Value::String(s) if s.starts_with("Person 49"))
                        || row[name] == Value::Null
                }),
            ),
            (
                r#"{"country":{"in":["BW","nowhere","ZW"]}}"#,
                Box::new(move |row| matches!(&row[country], Value::String(s) if s == "BW" || s == "ZW")),
            ),
            (r#"{"country":"nowhere"}"#, Box::new(|_| false)),
            // Searches inside text, which a trigram index narrows; the last two it cannot (text outside ASCII without
            // regard to case, and fewer than three characters).
            (
                r#"{"name":{"contains":"son 4"}}"#,
                Box::new(move |row| matches!(&row[name], Value::String(s) if s.contains("son 4"))),
            ),
            (
                r#"{"name":{"icontains":"SMITH"},"country":"ZA"}"#,
                Box::new(move |row| matches!(&row[name], Value::String(s) if s.contains("Smith")) && row[country] == Value::String("ZA".into())),
            ),
            (
                r#"{"or":[{"name":{"contains":"Zoë"}},{"country":"NA"}]}"#,
                Box::new(move |row| matches!(&row[name], Value::String(s) if s.contains("Zoë")) || row[country] == Value::String("NA".into())),
            ),
            (
                r#"{"name":{"contains":"smith"}}"#,
                Box::new(move |row| matches!(&row[name], Value::String(s) if s.contains("smith"))),
            ),
            (r#"{"name":{"icontains":"qqqq"}}"#, Box::new(|_| false)),
            (
                r#"{"name":{"icontains":"ZOË"}}"#,
                Box::new(move |row| matches!(&row[name], Value::String(s) if s.contains("Zoë"))),
            ),
            (
                r#"{"name":{"contains":"49"}}"#,
                Box::new(move |row| matches!(&row[name], Value::String(s) if s.contains("49"))),
            ),
            (r#"{"name":{"gt":"Person 3","lte":"Person 31"},"country":{"ne":"ZA"}}"#, {
                Box::new(move |row| {
                    matches!(&row[name], Value::String(s) if s.as_str() > "Person 3" && s.as_str() <= "Person 31")
                        && matches!(&row[country], Value::String(s) if s != "ZA")
                })
            }),
        ];
        for (filter, expected) in checks {
            let wanted: Vec<&Vec<Value>> = all.rows.iter().filter(|row| expected(row)).collect();
            let query = Query {
                filter: Some(Json::parse(filter).unwrap()),
                ..Query::default()
            };
            assert!(table.rows(&query).unwrap().rows.iter().eq(wanted.iter().copied()), "{file} {filter}");
            assert_eq!(table.count(query.filter.as_ref()).unwrap(), wanted.len() as u64, "{file} {filter}: count");
            let page = Query {
                offset: 2,
                limit: Some(9),
                reverse: true,
                ..query
            };
            assert!(
                table.rows(&page).unwrap().rows.iter().eq(wanted.iter().rev().skip(2).take(9).copied()),
                "{file} {filter}: a page"
            );
        }
    }
}

/// Package settings are a JSON object (spec 6.8). The damaged fixture's are an array, valid JSON: the rows read, and
/// asking for the settings or checking the whole file says the file is damaged.
#[test]
fn package_settings_that_are_not_an_object_are_damage() {
    let reader = Reader::open_path(fixture("damaged/package-not-an-object.jzm")).unwrap();
    assert_eq!(reader.table(None).unwrap().rows(&Query::default()).unwrap().rows.len(), 10);
    assert_eq!(reader.files().unwrap().len(), 1);
    assert!(matches!(reader.package(), Err(Error::Format(message)) if message.contains("not a JSON object")));
    assert!(matches!(reader.verify(), Err(Error::Format(message)) if message.contains("not a JSON object")));
    // Settings that repeat a name are damage of the same kind.
    let reader = Reader::open_path(fixture("damaged/package-duplicate-name.jzm")).unwrap();
    assert!(matches!(reader.package(), Err(Error::Format(_))));
    assert!(matches!(reader.verify(), Err(Error::Format(_))));
}

/// Spec 10.4. The text is the JavaScript library's for the same shape and file, character for character.
#[test]
fn a_shape_gives_the_text_the_javascript_library_gives() {
    let reader = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = reader.table(None).unwrap();
    let shape = r#"{"title":{"$meta":"title"},"none":{"$rows":"id","$limit":0},"empty":{},"byCountry":{"$groupBy":"country","$limit":2,"$rows":{"country":"country","n":{"$count":true},"ids":{"$rows":"id","$limit":2},"extra":"extra"}}}"#;
    let shape = Json::parse(shape).unwrap();
    let pretty = ShapeOptions {
        pretty: true,
        ..ShapeOptions::default()
    };
    let expected = r#"{
  "title": "JAZMIN interop dataset",
  "none": [],
  "empty": {},
  "byCountry": [
    {
      "country": null,
      "n": 20,
      "ids": [
        0,
        25
      ],
      "extra": null
    },
    {
      "country": "NA",
      "n": 100,
      "ids": [
        1,
        6
      ],
      "extra": {"i":1,"tags":["x",false]}
    }
  ]
}
"#;
    assert_eq!(table.shape_json(&shape, &pretty).unwrap(), expected);
    let compact = r#"{"title":"JAZMIN interop dataset","none":[],"empty":{},"byCountry":[{"country":null,"n":20,"ids":[0,25],"extra":null},{"country":"NA","n":100,"ids":[1,6],"extra":{"i":1,"tags":["x",false]}}]}"#;
    assert_eq!(table.shape_json(&shape, &ShapeOptions::default()).unwrap(), compact);
    assert_eq!(
        table.shape_json(&Json::parse(r#"{"$rows":"id","$limit":2}"#).unwrap(), &pretty).unwrap(),
        "[\n  0,\n  1\n]\n"
    );
    assert_eq!(table.shape_json(&Json::parse("{}").unwrap(), &pretty).unwrap(), "{}\n");
}

/// A shape is written as its rows are read, to anything that takes bytes; what the writer refuses is the error.
#[test]
fn a_shape_is_written_to_a_writer() {
    struct Refuses;
    impl std::io::Write for Refuses {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("no room"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let reader = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = reader.table(None).unwrap();
    let shape = Json::parse(r#"{"$rows":{"id":"id","name":"name"}}"#).unwrap();
    let mut out = Vec::new();
    table.write_shape_json(&shape, &ShapeOptions::default(), &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), table.shape_json(&shape, &ShapeOptions::default()).unwrap());
    assert!(matches!(table.write_shape_json(&shape, &ShapeOptions::default(), &mut Refuses), Err(Error::Io(error)) if error.to_string() == "no room"));
}

/// Spec 10.4, "Links": a link reads another table of the file with the same key. The text is the JavaScript
/// library's for the same shapes and file.
#[test]
fn a_shape_links_to_another_table() {
    let reader = Reader::open_path_with(fixture("js-shapes-key.jzm"), &OpenOptions::key(test_secret("key"))).unwrap();
    let people = reader.table(None).unwrap();
    let countries = reader.table(Some("countries")).unwrap();
    let run = |table: &jazmin::Table, shape: &str| table.shape_json(&Json::parse(shape).unwrap(), &ShapeOptions::default());
    // One linked row for each row; a null links nothing.
    let one = r#"{"$rows":{"id":"id","country":{"$from":"countries","$on":{"country":"country"},"$one":{"people":"people"}}},"$limit":3}"#;
    assert_eq!(
        run(&people, one).unwrap(),
        r#"[{"id":0,"country":null},{"id":1,"country":{"people":100}},{"id":2,"country":{"people":100}}]"#
    );
    // The linked rows as a list, with the list's own sort and limit, and as one set with its totals.
    let many = r#"{"$rows":{"country":"country","last":{"$from":"people","$on":{"country":"country"},"$rows":"id","$sort":["-id"],"$limit":2},"all":{"$from":"people","$on":{"country":"country"},"$one":{"$count":true}}},"$limit":2}"#;
    let expected = r#"[{"country":"BW","last":[497,492],"all":100},{"country":"Côte d’Ivoire","last":[9007199254740993,494],"all":100}]"#;
    assert_eq!(run(&countries, many).unwrap(), expected);
    // At the top of a shape the link is made on the first row of the set: here that row has no country.
    let top = r#"{"$from":"countries","$on":{"country":"country"},"$rows":"people"}"#;
    assert_eq!(run(&people, top).unwrap(), "[]");
    let filtered = ShapeOptions {
        filter: Json::parse(r#"{"country":"ZA"}"#),
        ..ShapeOptions::default()
    };
    assert_eq!(people.shape_json(&Json::parse(top).unwrap(), &filtered).unwrap(), "[80]");
    // A mistake in a link is found before any row is read, as in every library.
    let mistake = r#"{"$rows":{"c":{"$from":"towns","$on":{"country":"country"},"$one":"people"}}}"#;
    assert!(matches!(run(&people, mistake), Err(Error::Validation(message)) if message == "Shape at shape[].c.$from: unknown table 'towns'"));
    // Saved shapes run by name, each on the table it was saved for; one of them has a link.
    let saved = reader.saved_shape_json("People with country", &ShapeOptions::default()).unwrap();
    assert_eq!(
        saved,
        r#"[{"id":0,"country":null},{"id":1,"country":{"people":100}},{"id":2,"country":{"people":100}},{"id":3,"country":{"people":100}}]"#
    );
    let saved = reader.saved_shape_json("Countries", &ShapeOptions::default()).unwrap();
    assert!(saved.starts_with(r#"[{"code":"BW","people":100},"#), "{saved}");
    assert!(
        matches!(reader.saved_shape_json("Nothing", &ShapeOptions::default()), Err(Error::Validation(message)) if message == "No saved shape 'Nothing' is visible with this key")
    );
}

/// Spec 5.4, 10.4: a shape describes its JSON output as a JSON Schema (draft 2020-12), without reading a row. The
/// schema matches the one the JavaScript and .NET libraries give (`shapeSchema`, `ToJsonSchema`).
#[test]
fn a_shape_describes_its_json_schema() {
    let reader = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = reader.table(None).unwrap();
    let shape =
        Json::parse(r#"{"rows":{"$rows":{"id":"id","name":"name","extra":"extra"}},"n":{"$count":true},"best":{"$max":"score"},"label":{"$value":"v1"}}"#)
            .unwrap();
    let schema = table.shape_schema(&shape).unwrap();
    assert_eq!(
        schema.get("$schema").and_then(Json::as_str),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert_eq!(schema.get("additionalProperties"), Some(&Json::Bool(false)));
    let properties = schema.get("properties").unwrap();
    assert_eq!(properties.get("n").unwrap().to_string(), r#"{"type":"integer","minimum":0}"#);
    assert_eq!(properties.get("best").unwrap().to_string(), r#"{"type":["number","null"]}"#); // $max of a float
    assert_eq!(properties.get("label").unwrap().to_string(), r#"{"const":"v1"}"#);
    let item = properties.get("rows").unwrap().get("items").unwrap();
    assert_eq!(item.get("additionalProperties"), Some(&Json::Bool(false)));
    assert_eq!(item.get("properties").unwrap().get("extra").unwrap().to_string(), "{}"); // a json column allows any value

    // A link: a `$one` is a nullable object described from the linked table; a saved shape is described by name.
    let reader = Reader::open_path_with(fixture("js-shapes-key.jzm"), &OpenOptions::key(test_secret("key"))).unwrap();
    let people = reader.table(None).unwrap();
    let linked = Json::parse(r#"{"$rows":{"id":"id","country":{"$from":"countries","$on":{"country":"country"},"$one":{"people":"people"}}}}"#).unwrap();
    let schema = people.shape_schema(&linked).unwrap();
    assert_eq!(schema.get("type").and_then(Json::as_str), Some("array"));
    let country = schema.get("items").unwrap().get("properties").unwrap().get("country").unwrap();
    assert_eq!(country.get("type").unwrap().to_string(), r#"["object","null"]"#);
    assert!(
        country.get("properties").unwrap().get("people").is_some(),
        "the linked table's member is described"
    );
    let saved = reader.saved_shape_schema("Countries").unwrap();
    assert_eq!(
        saved.get("$schema").and_then(Json::as_str),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert!(matches!(reader.saved_shape_schema("Nothing"), Err(Error::Validation(message)) if message == "No saved shape 'Nothing' is visible with this key"));
}

/// Spec 10.3, 10.4. The text is the JavaScript library's for the same shape and file, character for character.
#[test]
fn a_shape_gives_the_xml_the_javascript_library_gives() {
    let reader = Reader::open_path(fixture("js-plain.jzm")).unwrap();
    let table = reader.table(None).unwrap();
    let shape = r#"{"title":{"$meta":"title"},"none":{"$rows":"id","$limit":0},"first name":{"$rows":{"id":"id","name":"name","extra":"extra","score":"score"},"$filter":{"id":{"in":[0,1]}},"$xmlItem":"person"},"text":{"$value":"<&>\"'"},"n":{"$count":true}}"#;
    let shape = Json::parse(shape).unwrap();
    let options = ShapeOptions::default();
    let expected = r#"<?xml version="1.0" encoding="UTF-8"?>
<people>
  <title>JAZMIN interop dataset</title>
  <none>
  </none>
  <field name="first name">
    <person>
      <id>0</id>
    </person>
    <person>
      <id>1</id>
      <name>Person 1 Smith</name>
      <extra>{&quot;i&quot;:1,&quot;tags&quot;:[&quot;x&quot;,false]}</extra>
      <score>-39.75</score>
    </person>
  </field>
  <text>&lt;&amp;&gt;&quot;'</text>
  <n>500</n>
</people>
"#;
    assert_eq!(table.shape_xml(&shape, &options, "people").unwrap(), expected);
    // To a writer, the same bytes; and `pretty` changes nothing.
    let mut out = Vec::new();
    let pretty = ShapeOptions {
        pretty: true,
        ..ShapeOptions::default()
    };
    table.write_shape_xml(&shape, &pretty, "people", &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), expected);
    // An empty shape, and the root's name.
    let empty = Json::parse("{}").unwrap();
    assert_eq!(
        table.shape_xml(&empty, &options, "export").unwrap(),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<export>\n</export>\n"
    );
    assert_eq!(
        table.shape_xml(&empty, &options, "xmlThing").unwrap(),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<field name=\"xmlThing\">\n</field>\n"
    );
    for root in ["two words", "1st", "", "a<b"] {
        assert!(
            matches!(table.shape_xml(&empty, &options, root), Err(Error::Validation(message)) if message == format!("'{root}' is not a valid XML element name")),
            "{root}"
        );
    }
    // A character XML 1.0 cannot hold, in a value or in a name, is the caller's mistake.
    for shape in [r#"{"bell":{"$value":"a\u0007b"}}"#, r#"{"a\u0001b":"id"}"#, r#"{"end":{"$value":"￾"}}"#] {
        let refused = table.shape_xml(&Json::parse(shape).unwrap(), &options, "export");
        assert!(
            matches!(refused, Err(Error::Validation(message)) if message == "Value contains characters that XML 1.0 cannot represent"),
            "{shape}"
        );
    }
    let lines = table
        .shape_xml(&Json::parse(r#"{"lines":{"$value":"a\tb\nc"}}"#).unwrap(), &options, "export")
        .unwrap();
    assert!(lines.contains("<lines>a\tb\nc</lines>"), "{lines}");
}

/// The linked table is read with the same key: an access key links only the rows it was granted.
#[test]
fn a_link_reads_what_the_key_sees() {
    let open = |who: &str| {
        let options = OpenOptions {
            access_state: AccessState::Off,
            ..OpenOptions::key(test_secret(who))
        };
        Reader::open_path_with(fixture("js-shapes-access.jzm"), &options).unwrap()
    };
    let shape =
        Json::parse(r#"{"$rows":{"country":"country","said":"people","seen":{"$from":"people","$on":{"country":"country"},"$one":{"$count":true}}}}"#).unwrap();
    let options = ShapeOptions::default();
    let owner = open("key").table(Some("countries")).unwrap().shape_json(&shape, &options).unwrap();
    assert!(owner.starts_with(r#"[{"country":"BW","said":100,"seen":100},"#), "{owner}");
    let bob = open("bob").table(Some("countries")).unwrap().shape_json(&shape, &options).unwrap();
    assert_eq!(bob, r#"[{"country":"ZA","said":80,"seen":80}]"#);
    // Bob does not see the balance column, in a linked table as in his own.
    let hidden = Json::parse(r#"{"$rows":{"total":{"$from":"people","$on":{"country":"country"},"$one":{"$sum":"balance"}}}}"#).unwrap();
    let refused = open("bob").table(Some("countries")).unwrap().shape_json(&hidden, &options);
    assert!(
        matches!(refused, Err(Error::Validation(message)) if message == "Shape at shape[].total.$one.$sum: unknown or hidden column 'balance' in table 'people'"),
        "bob"
    );
}

/// The owner's chunk map (spec 7.6.5): an index lookup, and a row by its number, read the chunk directories of the
/// partitions that hold the rows and no others. What is found is what reading every partition finds.
#[test]
fn the_owner_finds_rows_through_the_chunk_map() {
    use std::sync::atomic::Ordering::Relaxed;
    let options = with_key(test_secret("key"));
    let query = |filter: &str| Query {
        filter: Some(Json::parse(filter).unwrap()),
        ..Query::default()
    };
    for writer in ["js", "dotnet"] {
        // The last of these has no chunk map: it is read as before.
        for name in [
            "access",
            "appended-access",
            "many-partitions-access",
            "regrouped-access",
            "tables-access",
            "files-access",
        ] {
            let file = format!("{writer}-{name}.jzm");
            let all = bytes(&file);
            let whole = Reader::open_with(all.clone(), &options).unwrap();
            for table_name in whole.tables() {
                // A table that has read every partition, and one that has read nothing yet for each question.
                let full = whole.table(Some(table_name)).unwrap();
                let expected = full.rows(&Query::default()).unwrap();
                let fresh = || Reader::open_with(all.clone(), &options).unwrap().table(Some(table_name)).unwrap();
                let column = full.columns()[0].name.clone();
                let n = expected.rows.len();
                let value = |k: usize| cell_json(&expected.rows[k][0]).unwrap();
                let mut filters = vec![format!(r#"{{"{column}":{{"in":[{},{},{}]}}}}"#, value(0), value(n / 2), value(n - 1))];
                for k in [0, n / 2, n - 1] {
                    filters.push(format!(r#"{{"{column}":{}}}"#, value(k)));
                    filters.push(format!(r#"{{"{column}":{{"gte":{},"lte":{}}}}}"#, value(k.saturating_sub(2)), value(k)));
                }
                let again = fresh();
                for filter in &filters {
                    let found = full.rows(&query(filter)).unwrap().rows;
                    assert!(!found.is_empty(), "{file} {table_name} {filter}");
                    for table in [&fresh(), &again] {
                        assert_eq!(table.rows(&query(filter)).unwrap().rows, found, "{file} {table_name} {filter}");
                        assert_eq!(
                            table.count(query(filter).filter.as_ref()).unwrap(),
                            found.len() as u64,
                            "{file} {table_name} {filter}"
                        );
                    }
                    let paged = Query {
                        reverse: true,
                        offset: 1,
                        limit: Some(2),
                        select: Some(vec![column.clone()]),
                        ..query(filter)
                    };
                    assert_eq!(
                        fresh().rows(&paged).unwrap().rows,
                        full.rows(&paged).unwrap().rows,
                        "{file} {table_name} {filter} paged"
                    );
                }
                // A row by its number: also one that was deleted, and one past the end.
                let one = fresh();
                for row in 0..n as u64 + 30 {
                    let found = format!("{:?}", full.get(row));
                    assert_eq!(format!("{:?}", one.get(row)), found, "{file} {table_name} row {row}");
                    if row % 37 == 0 {
                        assert_eq!(format!("{:?}", fresh().get(row)), found, "{file} {table_name} row {row}");
                    }
                }
                // After the lookups, everything is still there.
                assert_eq!(again.rows(&Query::default()).unwrap().rows, expected.rows, "{file} {table_name}");
                assert_eq!(one.rows(&Query::default()).unwrap().rows, expected.rows, "{file} {table_name}");
            }
        }

        // What is read: this file has a partition for each row, 120 of them. Bytes are counted from when the table
        // is open, by a reader that has read nothing else.
        let cost = |call: &dyn Fn(&jazmin::Table) -> usize| {
            let read = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
            let source = Counted {
                bytes: bytes(&format!("{writer}-many-partitions-access.jzm")),
                read: read.clone(),
            };
            let table = Reader::open_with(source, &options).unwrap().table(None).unwrap();
            let before = read.load(Relaxed);
            let rows = call(&table);
            (rows, read.load(Relaxed) - before)
        };
        // No row has this score, which the statistics show: every chunk directory is read, and no chunk.
        let (rows, every_directory) = cost(&|table| table.rows(&query(r#"{"score":{"lt":-1000000}}"#)).unwrap().rows.len());
        assert_eq!(rows, 0);
        let (rows, lookup) = cost(&|table| table.rows(&query(r#"{"id":57}"#)).unwrap().rows.len());
        assert_eq!(rows, 1);
        assert!(
            lookup * 2 < every_directory,
            "{writer}: a lookup read {lookup} bytes; every chunk directory is {every_directory}"
        );
        let (_, one_row) = cost(&|table| table.get(57).unwrap().len());
        assert!(
            one_row * 2 < every_directory,
            "{writer}: a row by its number read {one_row} bytes; every chunk directory is {every_directory}"
        );
    }
}

/// A cursor goes with the table that made it (TASKS H-24): another table, or the same table taken again (which may
/// differ, before and after an unlock), gives an error, not a panic.
#[test]
fn a_cursor_is_refused_by_a_table_that_did_not_make_it() {
    let reader = Reader::open_path(fixture("js-tables.jzm")).unwrap();
    let names: Vec<String> = reader.tables().iter().map(|name| (*name).to_owned()).collect();
    assert!(names.len() >= 2, "{names:?}");
    let first = reader.table(Some(&names[0])).unwrap();
    let second = reader.table(Some(&names[1])).unwrap();
    let again = reader.table(Some(&names[0])).unwrap();
    for (made_by, used_with) in [(&first, &second), (&second, &first), (&first, &again)] {
        let mut cursor = made_by.cursor(&Query::default()).unwrap();
        assert!(
            matches!(used_with.next_rows(&mut cursor), Err(Error::Validation(m)) if m.contains("another table")),
            "a cursor of one table used with another"
        );
        // Its own table still reads it from the start.
        let rows = made_by.next_rows(&mut cursor).unwrap().unwrap();
        assert!(!rows.is_empty());
    }
}

/// The Arrow stream a piece at a time: the same bytes, and a stream that gave an error never looks whole.
#[test]
fn an_arrow_stream_in_pieces() {
    for name in ["js-plain.jzm", "js-nested.jzm"] {
        let table = Reader::open_path(fixture(name)).unwrap().table(None).unwrap();
        for limit in [None, Some(0), Some(7)] {
            let query = Query { limit, ..Query::default() };
            let mut cursor = table.arrow_cursor(&query).unwrap();
            let mut pieces = Vec::new();
            while let Some(piece) = table.next_arrow(&mut cursor).unwrap() {
                pieces.push(piece);
            }
            // The schema, one batch (the tables are small) unless there are no rows, and the end.
            assert_eq!(pieces.len(), if limit == Some(0) { 2 } else { 3 }, "{name} {limit:?}");
            assert_eq!(pieces.concat(), table.arrow(&query).unwrap(), "{name} {limit:?}");
            assert_eq!(table.next_arrow(&mut cursor).unwrap(), None, "{name}: nothing after the end");
        }
        let one = Query {
            offset: 3,
            limit: Some(1),
            ..Query::default()
        };
        assert_eq!(table.arrow_row(3).unwrap(), table.arrow(&one).unwrap(), "{name}");
        assert_eq!(table.arrow_row(1 << 40).unwrap_err().kind(), "validation");
    }
    // Damaged where the rows are: an error, and after it never the end that would make the stream look whole.
    let whole = std::fs::read(fixture("js-plain.jzm")).unwrap();
    let mut failed = 0;
    for at in (64..whole.len()).step_by(499) {
        let mut damaged = whole.clone();
        damaged[at] ^= 0x55;
        let Ok(table) = Reader::open(damaged).and_then(|reader| reader.table(None)) else {
            continue;
        };
        let Ok(mut cursor) = table.arrow_cursor(&Query::default()) else {
            continue;
        };
        while let Some(piece) = table.next_arrow(&mut cursor).transpose() {
            let Err(error) = piece else { continue };
            assert_eq!(error.kind(), "format", "{at}");
            assert!(table.next_arrow(&mut cursor).is_err(), "{at}: whole after an error");
            failed += 1;
            break;
        }
    }
    assert!(failed > 3, "{failed} streams failed");
}

/// A positioned window of live rows (`arrow_rows`): a convenience that is byte-for-byte a read with the same
/// `offset` and `limit`, and a window clamped to the live rows that are there — never an error on an overrun.
#[test]
fn an_arrow_window_of_rows() {
    for name in ["js-plain.jzm", "js-nested.jzm"] {
        let table = Reader::open_path(fixture(name)).unwrap().table(None).unwrap();
        let total = table.row_count();
        // `arrow_rows(start, count)` is `arrow(Query { offset: start, limit: Some(count) })`, the same bytes.
        let slice = |start: u64, count: u64| {
            table
                .arrow(&Query {
                    offset: start,
                    limit: Some(count),
                    ..Query::default()
                })
                .unwrap()
        };
        // Windows at the start, across chunk boundaries (js-plain has 8 chunks of about 62 rows), and to the end.
        for (start, count) in [(0, 1), (0, 10), (0, total), (3, 1), (55, 20), (60, 70), (total / 2, total), (total - 1, 1)] {
            assert_eq!(
                table.arrow_rows(start, count).unwrap(),
                slice(start, count),
                "{name}: window [{start}, +{count})"
            );
        }
        // The edges: count zero and a start at or past the end give a valid empty stream (schema, no rows, end);
        // a count that overruns the end is clamped to the rows that are there, never an error.
        let empty = slice(0, 0);
        for (start, count) in [(0, 0), (total / 2, 0), (total, 5), (total, 0), (total + 100, 1), (1 << 40, 7)] {
            assert_eq!(table.arrow_rows(start, count).unwrap(), empty, "{name}: empty window [{start}, +{count})");
        }
        assert_eq!(table.arrow_rows(total - 3, 1000).unwrap(), slice(total - 3, 1000), "{name}: overrun clamped");
    }
}

/// A window is of LIVE rows: deleted rows are not counted and not given, as a query's `offset` and `limit` are, so
/// `arrow_rows` stays byte-for-byte a read with the same offset and limit even once rows are deleted (the plain
/// fixtures have no deleted rows). It is not the stored-index `arrow_row`, which would fail on a deleted row.
#[test]
fn an_arrow_window_of_live_rows_skips_deletions() {
    let folder = std::env::temp_dir().join(format!("jazmin-arrow-window-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("deleted.jzm");
    std::fs::copy(fixture("js-plain.jzm"), &path).unwrap();
    // Delete rows scattered through the table (ids 10..60), so a window crosses live and deleted rows.
    let done = append(
        &path,
        &Append {
            delete: Json::parse(r#"{"id": {"gte": 10, "lt": 60}}"#),
            ..Append::default()
        },
    )
    .unwrap();
    assert!(done.deleted > 0 && done.deleted_row_count > 0, "the append deleted rows");

    let table = Reader::open_path(&path).unwrap().table(None).unwrap();
    let live = table.row_count();
    assert!(live < 500, "{live} live rows of a 500-row file: some are deleted");
    let slice = |start: u64, count: u64| {
        table
            .arrow(&Query {
                offset: start,
                limit: Some(count),
                ..Query::default()
            })
            .unwrap()
    };
    // Windows over the deleted region, straddling it, and to the end: each is the live-row window, byte-for-byte a
    // read with the same offset and limit (a stored-index read would give other rows here, or fail on a deleted one).
    for (start, count) in [(0, live), (0, 20), (5, 10), (live / 2, 30), (live - 1, 1), (live - 5, 1000)] {
        assert_eq!(table.arrow_rows(start, count).unwrap(), slice(start, count), "live window [{start}, +{count})");
    }
    // The whole window is every live row: the full default read, deleted rows left out.
    assert_eq!(table.arrow_rows(0, live).unwrap(), table.arrow(&Query::default()).unwrap(), "all live rows");

    std::fs::remove_dir_all(&folder).unwrap();
}
