//! What a C program can do wrong, and what it may do at once. The files themselves are tested by the conformance suite
//! through the built library (tests/conformance.py), and every function from C and C++ (tests/every_function.c).

use std::ffi::{CStr, CString};
use std::ptr::{null, null_mut};

use super::*;

fn fixture(name: &str) -> CString {
    CString::new(format!("{}/../../spec/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// One of the test keys.
fn key(name: &str) -> CString {
    let keys = std::fs::read_to_string(fixture("keys.json").to_str().unwrap()).unwrap();
    CString::new(Json::parse(&keys).unwrap().get(name).unwrap().as_str().unwrap()).unwrap()
}

/// What a call gave: its status, and its message (the error is freed).
fn outcome(run: impl FnOnce(*mut *mut jazmin_error) -> jazmin_status) -> (jazmin_status, String) {
    let mut error = null_mut();
    let status = run(&mut error);
    assert_eq!(status == JAZMIN_OK, error.is_null(), "an error is given when the call failed, and only then");
    let message = unsafe { CStr::from_ptr(jazmin_error_message(error)) }.to_str().unwrap().to_owned();
    unsafe { jazmin_error_free(error) };
    (status, message)
}

fn open_with(name: &str, key: Option<&CStr>, options: Option<&CStr>) -> Result<*mut jazmin_reader, (jazmin_status, String)> {
    let mut reader = null_mut();
    let (path, text) = (fixture(name), |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr));
    let got = outcome(|error| unsafe { jazmin_open_path(path.as_ptr(), text(key), null(), null(), text(options), &mut reader, error) });
    if got.0 == JAZMIN_OK {
        Ok(reader)
    } else {
        assert!(reader.is_null());
        Err(got)
    }
}

/// A call that fills in a buffer: its bytes.
fn bytes_of(run: impl FnOnce(*mut jazmin_buffer, *mut *mut jazmin_error) -> jazmin_status) -> Result<Vec<u8>, (jazmin_status, String)> {
    // What was in the caller's struct before does not matter.
    let mut out = jazmin_buffer {
        data: std::ptr::dangling(),
        len: 77,
        owner: std::ptr::dangling_mut(),
    };
    let got = outcome(|error| run(&mut out, error));
    if got.0 != JAZMIN_OK {
        assert!(out.data.is_null() && out.len == 0 && out.owner.is_null(), "emptied when the call fails");
        return Err(got);
    }
    let bytes = if out.data.is_null() {
        Vec::new()
    } else {
        assert_eq!(unsafe { *out.data.add(out.len) }, 0, "a zero byte after the bytes");
        unsafe { std::slice::from_raw_parts(out.data, out.len) }.to_vec()
    };
    unsafe { jazmin_buffer_free(&mut out) };
    assert!(out.data.is_null() && out.len == 0 && out.owner.is_null(), "emptied when it is freed");
    unsafe { jazmin_buffer_free(&mut out) }; // and again: nothing happens
    Ok(bytes)
}

fn describe_text(reader: *const jazmin_reader, what: &CStr) -> Result<String, (jazmin_status, String)> {
    bytes_of(|out, error| unsafe { jazmin_describe(reader, what.as_ptr(), out, error) }).map(|b| String::from_utf8(b).unwrap())
}

fn query_of(reader: *const jazmin_reader, table: Option<&CStr>, query: Option<&CStr>) -> Result<*mut jazmin_stream, (jazmin_status, String)> {
    let mut stream = null_mut();
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    let got = outcome(|error| unsafe { jazmin_query(reader, text(table), text(query), &mut stream, error) });
    if got.0 == JAZMIN_OK {
        Ok(stream)
    } else {
        assert!(stream.is_null());
        Err(got)
    }
}

/// The rest of a stream, which is then freed.
fn drain(stream: *mut jazmin_stream) -> Vec<u8> {
    let mut all = Vec::new();
    loop {
        let piece = bytes_of(|out, error| unsafe { jazmin_stream_next(stream, out, error) }).unwrap();
        if piece.is_empty() {
            unsafe { jazmin_stream_free(stream) };
            return all;
        }
        all.extend(piece);
    }
}

#[test]
fn null_is_refused_where_it_may_not_be_and_freed_without_harm() {
    unsafe {
        jazmin_buffer_free(null_mut());
        jazmin_error_free(null_mut());
        jazmin_reader_free(null_mut());
        jazmin_stream_free(null_mut());
        assert_eq!(CStr::from_ptr(jazmin_error_message(null())), c"");
    }
    let reader = open_with("js-plain.jzm", None, None).unwrap();
    let refused = |got: (jazmin_status, String), argument: &str| assert_eq!(got, (JAZMIN_VALIDATION, format!("{argument} is NULL")));
    let path = fixture("js-plain.jzm");
    let (mut buffer, mut number, mut other, mut stream) = (EMPTY, 0u64, null_mut(), null_mut());
    let (b, n) = (&raw mut buffer, &raw mut number);
    let (no, nothing) = (null::<c_char>(), null::<jazmin_reader>());
    unsafe {
        refused(outcome(|e| jazmin_open_path(no, no, no, no, no, &mut other, e)), "path");
        refused(outcome(|e| jazmin_open_path(path.as_ptr(), no, no, no, no, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_open_memory(null(), 4, no, no, no, no, &mut other, e)), "data");
        refused(outcome(|e| jazmin_open_memory(b"JAZM".as_ptr(), 4, no, no, no, no, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_describe(nothing, c"file".as_ptr(), b, e)), "reader");
        refused(outcome(|e| jazmin_describe(reader, no, b, e)), "what");
        refused(outcome(|e| jazmin_describe(reader, c"file".as_ptr(), null_mut(), e)), "out");
        refused(outcome(|e| jazmin_query(nothing, no, no, &mut stream, e)), "reader");
        refused(outcome(|e| jazmin_query(reader, no, no, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_stream_next(null_mut(), b, e)), "stream");
        refused(outcome(|e| jazmin_count(nothing, no, no, n, e)), "reader");
        refused(outcome(|e| jazmin_count(reader, no, no, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_get_row(nothing, no, 0, b, e)), "reader");
        refused(outcome(|e| jazmin_get_row(reader, no, 0, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_export(nothing, no, c"{}".as_ptr(), no, b, e)), "reader");
        refused(outcome(|e| jazmin_export(reader, no, no, no, b, e)), "shape_json");
        refused(outcome(|e| jazmin_export(reader, no, c"{}".as_ptr(), no, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_read_file(nothing, c"a".as_ptr(), 0, 1, b, e)), "reader");
        refused(outcome(|e| jazmin_read_file(reader, no, 0, 1, b, e)), "path");
        refused(outcome(|e| jazmin_read_file(reader, c"a".as_ptr(), 0, 1, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_unlock(nothing, c"a".as_ptr(), no, no, e)), "reader");
        refused(outcome(|e| jazmin_unlock(reader, no, no, no, e)), "lock");
        refused(outcome(|e| jazmin_verify(nothing, b, e)), "reader");
        refused(outcome(|e| jazmin_verify(reader, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_check_links(nothing, 1, b, e)), "reader");
        refused(outcome(|e| jazmin_check_links(reader, 1, null_mut(), e)), "out");
        refused(outcome(|e| jazmin_verify_publisher(no, no, no, no, b, e)), "path");
        refused(outcome(|e| jazmin_verify_publisher(path.as_ptr(), no, no, no, null_mut(), e)), "out");
        // No place for the error: the status says it all the same.
        assert_eq!(jazmin_describe(reader, c"nothing".as_ptr(), b, null_mut()), JAZMIN_VALIDATION);
        assert_eq!(jazmin_count(reader, no, no, n, null_mut()), JAZMIN_OK);
        assert_eq!(number, 500);
        jazmin_reader_free(reader);
    }
}

#[test]
fn text_that_is_wrong_is_refused_by_name_and_never_repeated() {
    let refused = |options: &CStr, message: &str| assert_eq!(open_with("js-plain.jzm", None, Some(options)), Err((JAZMIN_VALIDATION, message.to_owned())));
    refused(c"{", "options_json is not valid JSON, or repeats a name in one object");
    refused(c"[]", "options_json is not a JSON object");
    refused(c"{\"now\":1,\"now\":2}", "options_json is not valid JSON, or repeats a name in one object");
    // A key put in the options by mistake: refused, and not repeated.
    refused(
        c"{\"key\":\"jzk1-secret\"}",
        "options_json has no option 'key': the options are now, accessState",
    );
    refused(c"{\"now\":\"today\"}", "options_json: now is not a whole number of milliseconds since 1970");
    refused(c"{\"now\":1.5}", "options_json: now is not a whole number of milliseconds since 1970");
    refused(
        c"{\"accessState\":true}",
        "options_json: accessState is not a folder, or false to keep no record",
    );
    refused(
        c"{\"accessState\":\"\"}",
        "options_json: accessState is not a folder, or false to keep no record",
    );
    let (status, message) = open_with("js-key.jzm", Some(c"jzk1-\xff\xfe"), None).unwrap_err();
    assert_eq!((status, message.as_str()), (JAZMIN_VALIDATION, "key is not UTF-8 text"));
    let (status, message) = open_with("js-key.jzm", Some(c"jzk1-not-a-real-key"), None).unwrap_err();
    assert!(status != JAZMIN_OK && !message.contains("not-a-real-key"), "{status} {message}");

    let reader = open_with("js-plain.jzm", None, Some(c"{\"now\":null}")).unwrap();
    let refused = |query: &CStr, message: &str| assert_eq!(query_of(reader, None, Some(query)), Err((JAZMIN_VALIDATION, message.to_owned())));
    refused(c"{\"select\":\"id\"}", "query_json: select is not a list of column names");
    refused(c"{\"select\":[1]}", "query_json: select is not a list of column names");
    refused(c"{\"limit\":-1}", "query_json: limit is not a whole number from 0");
    refused(c"{\"offset\":1.0}", "query_json: offset is not a whole number from 0");
    refused(c"{\"reverse\":1}", "query_json: reverse is not true or false");
    refused(
        c"{\"where\":{}}",
        "query_json has no option 'where': the options are filter, select, offset, limit, reverse",
    );
    for query in [c"{\"select\":[\"nobody\"]}", c"{\"filter\":{\"nobody\":1}}", c"{\"filter\":7}"] {
        assert_eq!(query_of(reader, None, Some(query)).unwrap_err().0, JAZMIN_VALIDATION, "{query:?}");
    }
    assert_eq!(query_of(reader, Some(c"nowhere"), None).unwrap_err().0, JAZMIN_VALIDATION);
    assert_eq!(
        describe_text(reader, c"everything").unwrap_err(),
        (
            JAZMIN_VALIDATION,
            "what is 'everything', and not one of file, files, locks, masked, package and shapes".to_owned()
        )
    );
    let export = |shape: &CStr, options: &CStr| {
        bytes_of(|out, error| unsafe { jazmin_export(reader, null(), shape.as_ptr(), options.as_ptr(), out, error) })
            .unwrap_err()
            .1
    };
    let rows = c"{\"$rows\":{\"id\":\"id\"}}";
    assert_eq!(export(rows, c"{\"format\":\"csv\"}"), "options_json: format is not \"json\" or \"xml\"");
    assert_eq!(export(rows, c"{\"root\":\"a\"}"), "options_json: root is for XML: give \"format\": \"xml\" too");
    assert_eq!(
        export(rows, c"{\"format\":\"xml\",\"pretty\":true}"),
        "options_json: pretty is for JSON, not for XML"
    );
    let saved = bytes_of(|out, error| unsafe { jazmin_export(reader, c"".as_ptr(), c"\"a\"".as_ptr(), null(), out, error) });
    assert_eq!(saved.unwrap_err().1, "A saved shape reads the table it was saved for: give no table with it");
    let publisher = |options: &CStr| {
        let path = fixture("js-plain.jzm");
        bytes_of(|out, error| unsafe { jazmin_verify_publisher(path.as_ptr(), null(), null(), options.as_ptr(), out, error) })
    };
    assert_eq!(publisher(c"{\"revocationList\":1}").unwrap_err().1, "options_json: revocationList is not text");
    assert_eq!(
        publisher(c"{\"statusAnswer\":{\"nonce\":\"a\"}}").unwrap_err().1,
        "statusAnswer needs its answer and its nonce"
    );
    assert!(publisher(c"{}").unwrap().starts_with(b"{\"status\":\"none\""));
    unsafe { jazmin_reader_free(reader) };
}

#[test]
fn every_kind_of_error_has_its_status() {
    let kinds = [
        (Error::Format("x".into()), JAZMIN_FORMAT),
        (Error::Key("x".into()), JAZMIN_KEY),
        (Error::UnlockRequired("x".into()), JAZMIN_UNLOCK_REQUIRED),
        (Error::AccessExpired("x".into()), JAZMIN_ACCESS_EXPIRED),
        (Error::FileLocked("x".into()), JAZMIN_FILE_LOCKED),
        (Error::Validation("x".into()), JAZMIN_VALIDATION),
        (Error::Unsupported("x".into()), JAZMIN_UNSUPPORTED),
        (Error::Io(std::io::Error::other("x")), JAZMIN_IO),
    ];
    for (error, status) in kinds {
        assert_eq!(outcome(|e| unsafe { call(e, || Err(error)) }).0, status);
    }
    // A fault in the library stops at its edge, and a zero byte does not cut a message short.
    let (status, message) = outcome(|e| unsafe { call(e, || panic!("a test of a fault: this message is expected")) });
    assert_eq!((status, message.as_str()), (JAZMIN_INTERNAL, "A fault in the JAZMIN library: please report it"));
    assert_eq!(outcome(|e| unsafe { call(e, || Err(invalid("a\0b"))) }).1, "a\u{fffd}b");
    assert_eq!(open_with("no-such-file.jzm", None, None).unwrap_err().0, JAZMIN_IO);
    assert_eq!(open_with("js-key.jzm", None, None).unwrap_err().0, JAZMIN_KEY);
}

#[test]
fn a_stream_lives_on_after_its_reader_and_is_whole_or_an_error() {
    let reader = open_with("js-plain.jzm", None, None).unwrap();
    let whole = drain(query_of(reader, None, None).unwrap());
    let stream = query_of(reader, None, None).unwrap();
    let first = bytes_of(|out, error| unsafe { jazmin_stream_next(stream, out, error) }).unwrap();
    unsafe { jazmin_reader_free(reader) };
    assert_eq!([first, drain(stream)].concat(), whole);

    // From memory, which is the caller's again once the file is open; and damaged, an error that does not go away.
    let mut bytes = std::fs::read(fixture("js-plain.jzm").to_str().unwrap()).unwrap();
    let open = |bytes: &[u8]| {
        let mut reader = null_mut();
        let got = outcome(|e| unsafe { jazmin_open_memory(bytes.as_ptr(), bytes.len(), null(), null(), null(), null(), &mut reader, e) });
        (got.0 == JAZMIN_OK).then_some(reader)
    };
    let reader = open(&bytes).unwrap();
    let (good, mut failed) = (bytes.clone(), 0);
    bytes.fill(0);
    assert_eq!(drain(query_of(reader, None, None).unwrap()), whole);
    unsafe { jazmin_reader_free(reader) };
    for at in (64..good.len()).step_by(1501) {
        let mut damaged = good.clone();
        damaged[at] ^= 0x55;
        let Some(reader) = open(&damaged) else { continue };
        if let Ok(stream) = query_of(reader, None, None) {
            let next = || bytes_of(|out, error| unsafe { jazmin_stream_next(stream, out, error) });
            let end = loop {
                match next() {
                    Ok(piece) if piece.is_empty() => break None,
                    Ok(_) => {}
                    Err(error) => break Some(error.0),
                }
            };
            if let Some(status) = end {
                assert_eq!(status, JAZMIN_FORMAT);
                assert!(next().is_err(), "it gives no end after an error");
                failed += 1;
            }
            unsafe { jazmin_stream_free(stream) };
        }
        unsafe { jazmin_reader_free(reader) };
    }
    assert!(failed > 0);
}

/// A pointer that other threads may use too: what the header allows for a reader.
struct Shared(*const jazmin_reader);
unsafe impl Sync for Shared {}

#[test]
fn one_reader_for_several_threads_also_while_a_lock_is_opened() {
    let sally = key("sally");
    let reader = open_with("js-masks-access.jzm", Some(&sally), Some(c"{\"accessState\":false}")).unwrap();
    let columns = |reader| {
        let file = Json::parse(&describe_text(reader, c"file").unwrap()).unwrap();
        file.get("tables").unwrap().as_array().unwrap()[0]
            .get("columns")
            .unwrap()
            .as_array()
            .unwrap()
            .len()
    };
    let masked = Json::parse(&describe_text(reader, c"masked").unwrap()).unwrap();
    let locks: Vec<CString> = masked
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.get("lock").unwrap())
        .filter(|lock| lock.get("kind").unwrap().as_str() == Some("password"))
        .map(|lock| CString::new(lock.get("id").unwrap().as_str().unwrap()).unwrap())
        .collect();
    assert!(!locks.is_empty());
    let before = columns(reader);
    let open = query_of(reader, None, None).unwrap();
    let was = drain(query_of(reader, None, None).unwrap());
    let shared = Shared(reader);
    std::thread::scope(|scope| {
        for _ in 0..6 {
            let shared = &shared;
            scope.spawn(move || {
                for _ in 0..4 {
                    assert!(!drain(query_of(shared.0, None, None).unwrap()).is_empty());
                    assert!(columns(shared.0) >= before);
                }
            });
        }
        let refused = outcome(|e| unsafe { jazmin_unlock(reader, locks[0].as_ptr(), c"not-the-password".as_ptr(), null(), e) });
        assert_eq!(refused.0, JAZMIN_KEY);
        assert!(!refused.1.contains("not-the-password"));
        let opened = outcome(|e| unsafe { jazmin_unlock(reader, locks[0].as_ptr(), c"see-scores".as_ptr(), null(), e) });
        assert_eq!(opened, (JAZMIN_OK, String::new()));
    });
    assert!(columns(reader) > before, "the masked column is a column now, also after tables were kept");
    assert_eq!(drain(open), was, "a stream that was open keeps its columns");
    unsafe { jazmin_reader_free(reader) };
}

// ---- writing (docs/design/c-header-writing.md) ----

/// A folder of its own for a test, removed when the test ends.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("jazmin-c-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn file(&self, name: &str) -> CString {
        CString::new(self.0.join(name).to_str().unwrap()).unwrap()
    }

    /// The names of what is in it.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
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

/// The pieces of the Arrow stream of a fixture's rows: its schema, its batches and its end.
fn pieces_of(name: &str, query: Option<&CStr>) -> Vec<Vec<u8>> {
    let reader = open_with(name, None, None).unwrap();
    let stream = query_of(reader, None, query).unwrap();
    let mut pieces = Vec::new();
    loop {
        let piece = bytes_of(|out, error| unsafe { jazmin_stream_next(stream, out, error) }).unwrap();
        if piece.is_empty() {
            break;
        }
        pieces.push(piece);
    }
    unsafe {
        jazmin_stream_free(stream);
        jazmin_reader_free(reader);
    }
    pieces
}

/// The options of a file of one table for the Arrow data that starts with `schema`.
fn columns_for(schema: &[u8]) -> CString {
    let columns = bytes_of(|out, error| unsafe { jazmin_arrow_columns(schema.as_ptr(), schema.len(), out, error) }).unwrap();
    CString::new(format!("{{\"columns\":{}}}", String::from_utf8(columns).unwrap())).unwrap()
}

fn create(path: &CStr, key: Option<&CStr>, password: Option<&CStr>, options: &CStr) -> Result<*mut jazmin_writer, (jazmin_status, String)> {
    let mut writer = null_mut();
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    let got = outcome(|error| unsafe { jazmin_create(path.as_ptr(), text(key), text(password), null(), options.as_ptr(), &mut writer, error) });
    if got.0 == JAZMIN_OK {
        Ok(writer)
    } else {
        assert!(writer.is_null());
        Err(got)
    }
}

fn rows(writer: *mut jazmin_writer, table: Option<&CStr>, data: &[u8]) -> (jazmin_status, String) {
    let table = table.map_or(null(), CStr::as_ptr);
    outcome(|error| unsafe { jazmin_writer_rows(writer, table, c"insert".as_ptr(), data.as_ptr(), data.len(), error) })
}

fn finish(writer: *mut jazmin_writer) -> Result<String, (jazmin_status, String)> {
    bytes_of(|out, error| unsafe { jazmin_writer_finish(writer, out, error) }).map(|b| String::from_utf8(b).unwrap())
}

/// Every row of a file's first table, as one Arrow stream.
fn all_rows(path: &CStr, key: Option<&CStr>, password: Option<&CStr>) -> Result<Vec<u8>, (jazmin_status, String)> {
    let mut reader = null_mut();
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    let got = outcome(|error| unsafe { jazmin_open_path(path.as_ptr(), text(key), text(password), null(), null(), &mut reader, error) });
    if got.0 != JAZMIN_OK {
        return Err(got);
    }
    let all = drain(query_of(reader, None, None).unwrap());
    unsafe { jazmin_reader_free(reader) };
    Ok(all)
}

const OK: (jazmin_status, &str) = (JAZMIN_OK, "");

fn ok(got: (jazmin_status, String)) {
    assert_eq!((got.0, got.1.as_str()), OK);
}

#[test]
fn a_file_is_written_from_arrow_pieces_however_they_are_cut() {
    let folder = Folder::new("cut");
    let pieces = pieces_of("js-plain.jzm", None);
    let whole: Vec<u8> = pieces.concat();
    let options = columns_for(&pieces[0]);
    let expected = all_rows(&fixture("js-plain.jzm"), None, None).unwrap();

    // Piece by piece, as reading gave them; all at once; and without the mark that ends the stream.
    let given: [(&str, Vec<&[u8]>); 3] = [
        ("pieces.jzm", pieces.iter().map(Vec::as_slice).collect()),
        ("whole.jzm", vec![&whole]),
        ("no-end.jzm", vec![&whole[..whole.len() - 8]]),
    ];
    for (name, parts) in given {
        let path = folder.file(name);
        let writer = create(&path, None, None, &options).unwrap();
        for part in parts {
            ok(rows(writer, None, part));
        }
        assert_eq!(
            folder.names().iter().filter(|n| n.ends_with(".jzm")).count(),
            0,
            "nothing at the path before the end"
        );
        let done = finish(writer).unwrap();
        assert_eq!(done, r#"[{"table":"","rowCount":500,"inserted":500,"updated":0,"deleted":0}]"#);
        unsafe { jazmin_writer_free(writer) };
        assert_eq!(all_rows(&path, None, None).unwrap(), expected, "{name}");
        std::fs::remove_file(path.to_str().unwrap()).unwrap();
        assert_eq!(folder.names(), Vec::<String>::new(), "nothing is left beside it");
    }

    // A small stream a byte at a time, and in pieces of every other length: each cut falls at every place in turn.
    let small: Vec<u8> = pieces_of("js-plain.jzm", Some(c"{\"limit\":7}")).concat();
    let mut written = Vec::new();
    for size in (1..small.len()).step_by(37).chain([1, 2, 3, 5, 8, small.len()]) {
        let path = folder.file("small.jzm");
        let writer = create(&path, None, None, &options).unwrap();
        for part in small.chunks(size) {
            ok(rows(writer, None, part));
        }
        finish(writer).unwrap();
        unsafe { jazmin_writer_free(writer) };
        written.push(all_rows(&path, None, None).unwrap());
    }
    assert!(written.iter().all(|rows| *rows == written[0]));
    assert_eq!(written[0], small, "the rows that were given");
}

#[test]
fn a_file_that_is_given_up_leaves_nothing_and_the_one_that_was_there_stays() {
    let folder = Folder::new("given-up");
    let pieces = pieces_of("js-plain.jzm", Some(c"{\"limit\":7}"));
    let options = columns_for(&pieces[0]);
    let path = folder.file("report.jzm");
    let before = b"what was here before".to_vec();
    std::fs::write(path.to_str().unwrap(), &before).unwrap();
    let there = || std::fs::read(path.to_str().unwrap()).unwrap();

    // Freed before it is finished, at each step.
    for steps in 0..pieces.len() {
        let writer = create(&path, None, None, &options).unwrap();
        for piece in &pieces[..steps] {
            ok(rows(writer, None, piece));
        }
        assert_eq!(folder.names().len(), 2, "it is written beside the path");
        unsafe { jazmin_writer_free(writer) };
        assert_eq!((there(), folder.names()), (before.clone(), vec!["report.jzm".to_owned()]));
    }

    // Failed: bytes that are no Arrow stream, a stream cut short, rows before a schema, a row the table refuses.
    let batch_first = &pieces[1];
    let short = &pieces.concat()[..pieces[0].len() + 20];
    let ended = [pieces.concat(), batch_first.clone()].concat();
    let cases: [(&[u8], bool, &str); 4] = [
        // A stream that has ended takes its schema with it: rows after it need a schema of their own.
        (&ended, false, "The Arrow data has rows before its schema"),
        (b"not an Arrow stream at all", false, "The Arrow data is damaged"),
        (batch_first, false, "The Arrow data has rows before its schema"),
        (short, true, "The Arrow data ends in the middle of a message"),
    ];
    for (data, at_the_end, message) in cases {
        let writer = create(&path, None, None, &options).unwrap();
        let got = rows(writer, None, data);
        let got = if at_the_end {
            ok(got);
            finish(writer).unwrap_err()
        } else {
            got
        };
        assert_eq!(got.1, message);
        assert_ne!(got.0, JAZMIN_OK);
        // It takes nothing more, and what it wrote is gone already.
        assert_eq!((there(), folder.names()), (before.clone(), vec!["report.jzm".to_owned()]));
        let again = rows(writer, None, &pieces[0]);
        assert_eq!(
            again,
            (JAZMIN_VALIDATION, "The writer failed earlier, and takes nothing more: free it".to_owned())
        );
        assert_eq!(finish(writer).unwrap_err(), again);
        unsafe { jazmin_writer_free(writer) };
    }

    // Finished: the new file is in its place, and the writer takes nothing more.
    let writer = create(&path, None, None, &options).unwrap();
    for piece in &pieces {
        ok(rows(writer, None, piece));
    }
    assert_eq!(there(), before, "as it was until the end");
    finish(writer).unwrap();
    let after = (JAZMIN_VALIDATION, "The writer is finished: it takes nothing more".to_owned());
    assert_eq!(rows(writer, None, &pieces[0]), after);
    assert_eq!(finish(writer).unwrap_err(), after);
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(all_rows(&path, None, None).unwrap(), pieces.concat());
    assert_eq!(folder.names(), vec!["report.jzm".to_owned()]);
}

#[test]
fn a_new_file_is_refused_for_what_is_wrong_with_it_and_no_message_repeats_a_value() {
    let folder = Folder::new("refused");
    let path = folder.file("new.jzm");
    let refused = |options: &CStr| create(&path, None, None, options).unwrap_err();
    let invalid = |options: &CStr, message: &str| assert_eq!(refused(options), (JAZMIN_VALIDATION, message.to_owned()));
    let columns = r#""columns":[{"name":"id","type":"int"}]"#;
    let with = |rest: &str| CString::new(format!("{{{columns},{rest}}}")).unwrap();

    invalid(c"{}", "options_json needs columns, or tables");
    invalid(c"[]", "options_json is not a JSON object");
    invalid(
        c"{\"columns\":[],\"tables\":[]}",
        "options_json has columns and tables: give columns for one table with no name, or tables",
    );
    invalid(c"{\"columns\":{}}", "columns is not a list of columns");
    invalid(c"{\"columns\":[{\"type\":\"int\"}]}", "columns[0] needs a name");
    invalid(c"{\"columns\":[{\"name\":\"id\"}]}", "columns[0] needs a type");
    invalid(
        c"{\"columns\":[{\"name\":\"id\",\"type\":\"jzk1-secret\"}]}",
        "columns[0]: type is not a column type: bool, int, float, decimal, string, datetime, binary, json, list or object",
    );
    invalid(c"{\"tables\":[{\"name\":\"t\"}]}", "tables[0] needs its columns");
    invalid(
        c"{\"columns\":[{\"name\":\"o\",\"type\":\"object\",\"fields\":[{\"name\":\"a\",\"type\":\"int\",\"index\":[\"sorted\"]}]}]}",
        "columns[0].fields[0]: an index is on a column of the table, not on what is inside one",
    );
    invalid(&with(r#""codec":"jzk1-secret""#), "options_json: codec is not \"deflate\" or \"none\"");
    invalid(&with(r#""level":11"#), "options_json: level is not 0 (fastest) to 10 (smallest)");
    invalid(&with(r#""chunkRows":0"#), "options_json: chunkRows is not a whole number from 1");
    invalid(&with(r#""metadata":"jzk1-secret""#), "options_json: metadata is not a JSON object");
    invalid(&with(r#""sortedBy":[{"nocase":true}]"#), "sortedBy[0] needs its column");
    // A member that is not known is named, and its value is not: it may be a secret in the wrong place.
    let unknown = refused(&with(r#""password":"jzk1-secret""#));
    assert_eq!(unknown.0, JAZMIN_VALIDATION);
    assert!(
        unknown.1.starts_with("options_json has no option 'password': the options are columns, tables,"),
        "{}",
        unknown.1
    );
    assert!(!unknown.1.contains("secret"));
    // What the design has and this version does not write yet.
    for later in ["access", "locks", "package", "shapes", "regroup"] {
        let got = refused(&with(&format!("\"{later}\":{{\"key\":\"jzk1-secret\"}}")));
        assert_eq!(
            got,
            (JAZMIN_UNSUPPORTED, format!("options_json: '{later}' is not written through this interface yet"))
        );
    }
    // What the core refuses: a column twice, a key with a password.
    let twice = refused(c"{\"columns\":[{\"name\":\"id\",\"type\":\"int\"},{\"name\":\"id\",\"type\":\"int\"}]}");
    assert_eq!(twice.0, JAZMIN_VALIDATION);
    let both = create(&path, Some(&key("key")), Some(c"correct horse"), &with(r#""level":1"#)).unwrap_err();
    assert_eq!(both.0, JAZMIN_VALIDATION);
    assert!(!both.1.contains("correct horse") && !both.1.contains("jzk1-"), "{}", both.1);
    // A folder that is not there.
    let nowhere = folder.file("no-such-folder/new.jzm");
    assert_eq!(create(&nowhere, None, None, &with(r#""level":1"#)).unwrap_err().0, JAZMIN_IO);
    // None of it left anything.
    assert_eq!(folder.names(), Vec::<String>::new());

    // NULL, and a way of giving rows that a new file has not.
    let writer = create(&path, None, None, &with(r#""level":1"#)).unwrap();
    let (no, mut out, mut made) = (null::<c_char>(), EMPTY, null_mut());
    let null_is = |got: (jazmin_status, String), argument: &str| assert_eq!(got, (JAZMIN_VALIDATION, format!("{argument} is NULL")));
    unsafe {
        null_is(outcome(|e| jazmin_create(no, no, no, null(), c"{}".as_ptr(), &mut made, e)), "path");
        null_is(outcome(|e| jazmin_create(path.as_ptr(), no, no, null(), no, &mut made, e)), "options_json");
        null_is(outcome(|e| jazmin_create(path.as_ptr(), no, no, null(), c"{}".as_ptr(), null_mut(), e)), "out");
        null_is(outcome(|e| jazmin_writer_rows(null_mut(), no, c"insert".as_ptr(), null(), 0, e)), "writer");
        null_is(outcome(|e| jazmin_writer_rows(writer, no, no, null(), 0, e)), "how");
        null_is(outcome(|e| jazmin_writer_rows(writer, no, c"insert".as_ptr(), null(), 3, e)), "data");
        null_is(outcome(|e| jazmin_writer_finish(null_mut(), &mut out, e)), "writer");
        null_is(outcome(|e| jazmin_writer_finish(writer, null_mut(), e)), "out");
        null_is(outcome(|e| jazmin_arrow_columns(null(), 3, &mut out, e)), "data");
        null_is(outcome(|e| jazmin_arrow_columns(b"x".as_ptr(), 1, null_mut(), e)), "out");
        jazmin_writer_free(null_mut());
        // No bytes at all are no rows.
        ok(outcome(|e| jazmin_writer_rows(writer, no, c"insert".as_ptr(), null(), 0, e)));
        let upsert = outcome(|e| jazmin_writer_rows(writer, no, c"upsert".as_ptr(), null(), 0, e));
        assert_eq!(upsert, (JAZMIN_VALIDATION, "how is \"insert\" for a new file".to_owned()));
        let other = outcome(|e| jazmin_writer_rows(writer, c"people".as_ptr(), c"insert".as_ptr(), null(), 0, e));
        assert_eq!(other, (JAZMIN_VALIDATION, "The file has no table 'people'".to_owned()));
        // Neither of those was about the rows: the writer goes on, and writes a file of no rows.
        assert_eq!(finish(writer).unwrap(), r#"[{"table":"","rowCount":0,"inserted":0,"updated":0,"deleted":0}]"#);
        jazmin_writer_free(writer);
    }
    assert_eq!(folder.names(), vec!["new.jzm".to_owned()]);

    // The columns of Arrow data that is not there whole, or is not a schema.
    let pieces = pieces_of("js-plain.jzm", Some(c"{\"limit\":2}"));
    let columns_of = |data: &[u8]| bytes_of(|out, error| unsafe { jazmin_arrow_columns(data.as_ptr(), data.len(), out, error) });
    let part = columns_of(&pieces[0][..pieces[0].len() - 1]).unwrap_err();
    assert_eq!(part, (JAZMIN_VALIDATION, "The Arrow data does not hold its schema whole".to_owned()));
    let batch = columns_of(&pieces[1]).unwrap_err();
    assert_eq!(batch, (JAZMIN_VALIDATION, "The Arrow data does not start with its schema".to_owned()));
    assert_eq!(
        columns_of(b"JAZMIN is not Arrow").unwrap_err(),
        (JAZMIN_FORMAT, "The Arrow data is damaged".to_owned())
    );
    // More may follow the schema.
    assert_eq!(columns_of(&pieces.concat()).unwrap(), columns_of(&pieces[0]).unwrap());
}

#[test]
fn a_file_of_tables_takes_each_tables_rows_one_after_another() {
    let folder = Folder::new("tables");
    let path = folder.file("tables.jzm");
    let pieces = pieces_of("js-plain.jzm", Some(c"{\"limit\":5,\"select\":[\"id\",\"name\"]}"));
    let stream = pieces.concat();
    let columns = String::from_utf8(bytes_of(|out, error| unsafe { jazmin_arrow_columns(stream.as_ptr(), stream.len(), out, error) }).unwrap()).unwrap();
    let options = format!(r#"{{"tables":[{{"name":"a","columns":{columns}}},{{"name":"b","columns":{columns}}},{{"name":"c","columns":{columns}}}]}}"#);
    let options = CString::new(options).unwrap();

    // The second table first, then the third, in two streams one after the other; the first is given none.
    let writer = create(&path, None, None, &options).unwrap();
    ok(rows(writer, Some(c"b"), &stream));
    ok(rows(writer, Some(c"c"), &stream));
    ok(rows(writer, Some(c"c"), &stream));
    let done = finish(writer).unwrap();
    assert_eq!(
        done,
        concat!(
            r#"[{"table":"a","rowCount":0,"inserted":0,"updated":0,"deleted":0},"#,
            r#"{"table":"b","rowCount":5,"inserted":5,"updated":0,"deleted":0},"#,
            r#"{"table":"c","rowCount":10,"inserted":10,"updated":0,"deleted":0}]"#
        )
    );
    unsafe { jazmin_writer_free(writer) };
    let mut reader = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
    }));
    let count = |table: &CStr| {
        let mut count = 0u64;
        ok(outcome(|error| unsafe { jazmin_count(reader, table.as_ptr(), null(), &mut count, error) }));
        count
    };
    assert_eq!((count(c"a"), count(c"b"), count(c"c")), (0, 5, 10));
    unsafe { jazmin_reader_free(reader) };

    // A table that was left takes no more, and neither does the first once another was given rows.
    for (first, back) in [(c"b", c"a"), (c"c", c"b")] {
        let writer = create(&path, None, None, &options).unwrap();
        ok(rows(writer, Some(c"b"), &stream));
        ok(rows(writer, Some(first), &stream[..0]));
        let got = rows(writer, Some(back), &stream);
        let name = back.to_str().unwrap();
        let message = format!("Table '{name}' was left when rows were given for another: a table's rows are given one after another");
        assert_eq!(got, (JAZMIN_VALIDATION, message));
        unsafe { jazmin_writer_free(writer) };
    }
    // A stream that is cut off when the next table starts.
    let writer = create(&path, None, None, &options).unwrap();
    ok(rows(writer, Some(c"b"), &stream[..stream.len() - 30]));
    let got = rows(writer, Some(c"c"), &stream);
    assert_eq!(got, (JAZMIN_VALIDATION, "The Arrow data ends in the middle of a message".to_owned()));
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(folder.names(), vec!["tables.jzm".to_owned()]);
}

#[test]
fn a_file_written_with_a_key_or_a_password_opens_with_it_only() {
    let folder = Folder::new("encrypted");
    let pieces = pieces_of("js-plain.jzm", Some(c"{\"limit\":7}"));
    let stream = pieces.concat();
    let made = String::from_utf8(bytes_of(|out, error| unsafe { jazmin_generate(c"key".as_ptr(), null(), out, error) }).unwrap()).unwrap();
    let made = CString::new(made).unwrap();
    let options = columns_for(&pieces[0]);
    let fast = CString::new(options.to_str().unwrap().replacen('{', "{\"kdfIterations\":1000,", 1)).unwrap();
    let cases: [(&str, Option<&CStr>, Option<&CStr>, &CStr); 2] =
        [("key.jzm", Some(&made), None, &options), ("password.jzm", None, Some(c"correct horse"), &fast)];
    for (name, key, password, options) in cases {
        let path = folder.file(name);
        let writer = create(&path, key, password, options).unwrap();
        ok(rows(writer, None, &stream));
        finish(writer).unwrap();
        unsafe { jazmin_writer_free(writer) };
        assert_eq!(all_rows(&path, key, password).unwrap(), stream);
        assert_eq!(all_rows(&path, None, None).unwrap_err().0, JAZMIN_KEY);
        let bytes = std::fs::read(path.to_str().unwrap()).unwrap();
        assert!(!bytes.windows(5).any(|w| w == b"Thabo"), "no name of a row is in the file as it is");
    }
}

#[test]
fn secrets_are_made_and_kept_under_names_that_no_message_repeats() {
    let generate = |what: &CStr, owner: Option<&CStr>| {
        let owner = owner.map_or(null(), CStr::as_ptr);
        bytes_of(|out, error| unsafe { jazmin_generate(what.as_ptr(), owner, out, error) }).map(|b| String::from_utf8(b).unwrap())
    };
    let owner = CString::new(generate(c"key", None).unwrap()).unwrap();
    assert!(owner.to_str().unwrap().starts_with("jzk1-"));
    assert!(generate(c"accessKey", Some(&owner)).unwrap().starts_with("jza1-"));
    assert!(generate(c"unlockToken", None).unwrap().starts_with("jzu1-"));
    assert!(generate(c"fileUnlockToken", None).unwrap().starts_with("jzf1-"));
    assert_ne!(generate(c"key", None).unwrap(), generate(c"key", None).unwrap());
    let refused = |got: Result<String, (jazmin_status, String)>, message: &str| assert_eq!(got.unwrap_err(), (JAZMIN_VALIDATION, message.to_owned()));
    refused(generate(c"accessKey", None), "An access key is made with the file's key: owner_key is NULL");
    refused(generate(c"key", Some(&owner)), "owner_key is for \"accessKey\" only");
    refused(
        generate(c"jzk1-secret", None),
        "what is \"key\", \"accessKey\", \"unlockToken\" or \"fileUnlockToken\"",
    );
    let not_owner = generate(c"accessKey", Some(c"jza1-not-an-owner-key")).unwrap_err();
    assert_eq!(not_owner.0, JAZMIN_KEY);
    assert!(!not_owner.1.contains("not-an-owner-key"), "{}", not_owner.1);

    let mut secrets = null_mut();
    ok(outcome(|error| unsafe { jazmin_secrets_new(&mut secrets, error) }));
    let set = |name: &CStr, value: &CStr| outcome(|error| unsafe { jazmin_secrets_set(secrets, name.as_ptr(), value.as_ptr(), error) });
    ok(set(c"doctor", c"jza1-one"));
    ok(set(c"nurse", c"jza1-two"));
    assert_eq!(
        set(c"doctor", c"jza1-three"),
        (JAZMIN_VALIDATION, "The secrets have that name already".to_owned())
    );
    assert_eq!(set(c"", c"jza1-three"), (JAZMIN_VALIDATION, "A secret's name is not empty".to_owned()));
    unsafe {
        let null_is = |got: (jazmin_status, String), argument: &str| assert_eq!(got, (JAZMIN_VALIDATION, format!("{argument} is NULL")));
        null_is(outcome(|e| jazmin_secrets_new(null_mut(), e)), "out");
        null_is(outcome(|e| jazmin_secrets_set(null_mut(), c"a".as_ptr(), c"b".as_ptr(), e)), "secrets");
        null_is(outcome(|e| jazmin_secrets_set(secrets, null(), c"b".as_ptr(), e)), "name");
        null_is(outcome(|e| jazmin_secrets_set(secrets, c"a".as_ptr(), null(), e)), "value");
        let mut out = EMPTY;
        null_is(outcome(|e| jazmin_generate(null(), null(), &mut out, e)), "what");
        null_is(outcome(|e| jazmin_generate(c"key".as_ptr(), null(), null_mut(), e)), "out");
        jazmin_secrets_free(secrets);
        jazmin_secrets_free(null_mut());
    }
}
