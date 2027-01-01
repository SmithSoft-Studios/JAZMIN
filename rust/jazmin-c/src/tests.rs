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
        refused(outcome(|e| jazmin_get_rows(nothing, no, 0, 1, b, e)), "reader");
        refused(outcome(|e| jazmin_get_rows(reader, no, 0, 1, null_mut(), e)), "out");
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
fn a_window_of_rows_is_read_by_its_position() {
    let reader = open_with("js-plain.jzm", None, None).unwrap();
    let get_rows = |start: u64, count: u64| bytes_of(|out, error| unsafe { jazmin_get_rows(reader, null(), start, count, out, error) }).unwrap();
    // A window of live rows is the same bytes as a query with the same offset and limit (here, no rows are deleted).
    let query = |offset: u64, limit: u64| {
        let q = CString::new(format!("{{\"offset\":{offset},\"limit\":{limit}}}")).unwrap();
        drain(query_of(reader, None, Some(&q)).unwrap())
    };
    assert_eq!(get_rows(3, 1), query(3, 1));
    assert_eq!(get_rows(10, 25), query(10, 25));
    // A window of several rows is a stream of Arrow messages, each a multiple of eight bytes beginning with 0xff.
    let window = get_rows(0, 10);
    assert!(window.len() > get_rows(0, 1).len() && window.len() % 8 == 0 && window[0] == 0xff);
    // A start at or past the end gives a valid empty stream (schema, no rows), and a count that overruns is clamped.
    let empty = get_rows(500, 5);
    assert!(!empty.is_empty() && empty == get_rows(1 << 40, 1) && empty == get_rows(0, 0));
    assert_eq!(get_rows(499, 1000), query(499, 1000));
    unsafe { jazmin_reader_free(reader) };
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
        "options_json has no option 'key': the options are now, accessState, asOf",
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
    // A non-number asOf must be refused by name, not fall through to the accessState arms ("2" would set the
    // access-state folder and open the newest version; false would turn the record off).
    refused(
        c"{\"asOf\":\"2\"}",
        "options_json: asOf is not a version number: a whole number from 0",
    );
    refused(
        c"{\"asOf\":false}",
        "options_json: asOf is not a version number: a whole number from 0",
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
        "query_json has no option 'where': the options are filter, select, offset, limit, reverse, masked, reveal",
    );
    for query in [c"{\"select\":[\"nobody\"]}", c"{\"filter\":{\"nobody\":1}}", c"{\"filter\":7}"] {
        assert_eq!(query_of(reader, None, Some(query)).unwrap_err().0, JAZMIN_VALIDATION, "{query:?}");
    }
    assert_eq!(query_of(reader, Some(c"nowhere"), None).unwrap_err().0, JAZMIN_VALIDATION);
    assert_eq!(
        describe_text(reader, c"everything").unwrap_err(),
        (
            JAZMIN_VALIDATION,
            "what is 'everything', and not one of access, file, files, locks, masked, package and shapes".to_owned()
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

/// A new file written over one is its writer's alone while it is written, and has the file's permissions after (spec
/// 11, TASKS H-108). Where no file was, it has the permissions of any new file.
#[cfg(unix)]
#[test]
fn a_file_written_over_one_is_its_writers_alone_while_it_is_written_and_keeps_the_files_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("alone");
    let pieces = pieces_of("js-plain.jzm", Some(c"{\"limit\":7}"));
    let options = columns_for(&pieces[0]);
    let path = folder.file("report.jzm");
    let mode = |name: &str| std::fs::metadata(folder.0.join(name)).unwrap().permissions().mode() & 0o7777;
    let write = |look: &mut dyn FnMut()| {
        let writer = create(&path, None, None, &options).unwrap();
        look();
        for piece in &pieces {
            ok(rows(writer, None, piece));
        }
        finish(writer).unwrap();
        unsafe { jazmin_writer_free(writer) };
    };

    std::fs::write(folder.0.join("any"), "").unwrap();
    let any = mode("any");
    std::fs::remove_file(folder.0.join("any")).unwrap();
    write(&mut || {});
    assert_eq!(mode("report.jzm"), any, "where no file was");

    std::fs::set_permissions(folder.0.join("report.jzm"), std::fs::Permissions::from_mode(0o664)).unwrap();
    let mut seen = Vec::new();
    write(&mut || seen.extend(folder.names().iter().filter(|name| *name != "report.jzm").map(|name| mode(name))));
    assert_eq!(seen, [0o600], "one file beside it while it is written, for its writer alone");
    assert_eq!(mode("report.jzm"), 0o664);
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

/// A new secret of a kind, as jazmin_generate makes it.
fn generated(what: &CStr, owner: Option<&CStr>) -> CString {
    let owner = owner.map_or(null(), CStr::as_ptr);
    CString::new(bytes_of(|out, error| unsafe { jazmin_generate(what.as_ptr(), owner, out, error) }).unwrap()).unwrap()
}

/// A set of secrets with these in it, to be freed by the caller.
fn secrets_of(given: &[(&str, &CStr)]) -> *mut jazmin_secrets {
    let mut secrets = null_mut();
    ok(outcome(|error| unsafe { jazmin_secrets_new(&mut secrets, error) }));
    for (name, value) in given {
        let name = CString::new(*name).unwrap();
        ok(outcome(|error| unsafe { jazmin_secrets_set(secrets, name.as_ptr(), value.as_ptr(), error) }));
    }
    secrets
}

fn create_with(path: &CStr, key: Option<&CStr>, secrets: *const jazmin_secrets, options: &str) -> Result<*mut jazmin_writer, (jazmin_status, String)> {
    let mut writer = null_mut();
    let options = CString::new(options).unwrap();
    let key = key.map_or(null(), CStr::as_ptr);
    let got = outcome(|error| unsafe { jazmin_create(path.as_ptr(), key, null(), secrets, options.as_ptr(), &mut writer, error) });
    if got.0 == JAZMIN_OK {
        Ok(writer)
    } else {
        assert!(writer.is_null());
        Err(got)
    }
}

fn store(writer: *mut jazmin_writer, file: &str, data: &[u8], from: Option<&CStr>) -> (jazmin_status, String) {
    let file = CString::new(file).unwrap();
    let from = from.map_or(null(), CStr::as_ptr);
    outcome(|error| unsafe { jazmin_writer_file(writer, file.as_ptr(), data.as_ptr(), data.len(), from, error) })
}

/// A file opened with a key, and an unlock token when it has one.
fn opened(path: &CStr, key: &CStr, token: Option<&CStr>) -> Result<*mut jazmin_reader, (jazmin_status, String)> {
    let mut reader = null_mut();
    let token = token.map_or(null(), CStr::as_ptr);
    let got = outcome(|error| unsafe { jazmin_open_path(path.as_ptr(), key.as_ptr(), null(), token, null(), &mut reader, error) });
    if got.0 == JAZMIN_OK {
        Ok(reader)
    } else {
        Err(got)
    }
}

fn count_of(reader: *const jazmin_reader) -> u64 {
    let mut count = 0;
    ok(outcome(|error| unsafe { jazmin_count(reader, null(), null(), &mut count, error) }));
    count
}

/// A shape run over the first table, as JSON text.
fn exported(reader: *const jazmin_reader, shape: &CStr) -> Result<String, (jazmin_status, String)> {
    bytes_of(|out, error| unsafe { jazmin_export(reader, null(), shape.as_ptr(), null(), out, error) }).map(|b| String::from_utf8(b).unwrap())
}

fn stored_file(reader: *const jazmin_reader, path: &CStr) -> Result<Vec<u8>, (jazmin_status, String)> {
    bytes_of(|out, error| unsafe { jazmin_read_file(reader, path.as_ptr(), 0, u64::MAX, out, error) })
}

/// The names of the first table's columns, as this reader's key sees them.
fn column_names(reader: *const jazmin_reader) -> Vec<String> {
    let file = Json::parse(&describe_text(reader, c"file").unwrap()).unwrap();
    let columns = file.get("tables").and_then(Json::as_array).unwrap()[0]
        .get("columns")
        .and_then(Json::as_array)
        .unwrap();
    columns
        .iter()
        .map(|column| column.get("name").and_then(Json::as_str).unwrap().to_owned())
        .collect()
}

/// The columns of js-plain.jzm, with the name masked until the lock "names" is opened.
const STAFF: &str = r#""columns":[{"name":"id","type":"int"},
    {"name":"name","type":"string","mask":{"lock":"names","show":{"last":3}}},
    {"name":"country","type":"string"},{"name":"score","type":"float"},{"name":"balance","type":"decimal"},
    {"name":"joined","type":"datetime"},{"name":"active","type":"bool"},{"name":"blob","type":"binary"},
    {"name":"extra","type":"json"}]"#;

#[test]
fn a_shared_file_gives_each_key_what_its_grant_says_and_no_more() {
    let folder = Folder::new("shared");
    let path = folder.file("staff.jzm");
    let stream = pieces_of("js-plain.jzm", None).concat();
    let owner = generated(c"key", None);
    let [alice, bob, carol, dave, erin] = [(); 5].map(|_| generated(c"accessKey", Some(&owner)));
    let (carol_token, contract_token) = (generated(c"unlockToken", None), generated(c"fileUnlockToken", None));
    let secrets = secrets_of(&[
        ("alice", &alice),
        ("bob", &bob),
        ("carol", &carol),
        ("erin", &erin),
        ("carol's token", &carol_token),
        ("names password", c"three blind mice"),
        ("contract token", &contract_token),
    ]);
    let options = format!(
        r#"{{{STAFF}, "regroup": true, "chunkRows": 64,
        "access": {{"partitionBy": "country", "columnGroups": {{"pay": ["balance", "score"]}}, "grants": [
            {{"key": "alice", "rows": ["ZA"], "columns": ["*"], "label": "Alice"}},
            {{"key": "bob", "rows": "*", "columns": ["*", "pay", "mask.name"], "files": ["staff"], "edit": {{"columns": ["score"], "delete": false}}}},
            {{"key": "carol", "rows": ["NA", "BW"], "columns": "*", "unlockToken": "carol's token"}},
            {{"key": "erin", "expires": 1000}}]}},
        "locks": [{{"id": "names", "password": "names password", "iterations": 1000}}, {{"id": "contract", "unlockToken": "contract token"}}],
        "package": {{"title": "Staff", "entry": "index.html", "pdf": {{"format": "A4", "margin": {{"top": "12mm"}}, "scale": 0.9}},
            "edit": {{"key": ["id"], "columns": ["score", "active"], "add": false}}, "masks": {{"name": {{"reveal": "value", "seconds": 30}}}}}},
        "shapes": [{{"name": "ids", "shape": {{"$rows": "id"}}, "description": "Every id", "default": true}},
            {{"name": "pay", "shape": {{"$rows": "balance"}}, "groups": ["staff"]}}]}}"#
    );
    let writer = create_with(&path, Some(&owner), secrets, &options).unwrap();
    // The writer copied what it needs.
    unsafe { jazmin_secrets_free(secrets) };
    ok(store(writer, r#"{"path": "index.html", "type": "text/html"}"#, b"<p>Staff</p>", None));
    ok(rows(writer, None, &stream));
    ok(store(
        writer,
        r#"{"path": "contract.txt", "groups": ["staff"], "lock": "contract", "actions": {"save": false}}"#,
        b"The contract",
        None,
    ));
    // A file from disk, read a block at a time: 300,000 bytes is more than one block.
    let large: Vec<u8> = (0..300_000u32).map(|n| (n % 251) as u8).collect();
    let on_disk = folder.file("large.bin");
    std::fs::write(on_disk.to_str().unwrap(), &large).unwrap();
    ok(store(writer, r#"{"path": "data/large.bin"}"#, &[], Some(&on_disk)));
    assert!(finish(writer).unwrap().contains("\"rowCount\":500"));
    unsafe { jazmin_writer_free(writer) };

    // The owner reads everything: the name as it is, and what it shows to the others.
    let reader = opened(&path, &owner, None).unwrap();
    assert_eq!(count_of(reader), 500);
    assert_eq!(
        column_names(reader),
        ["id", "name", "country", "score", "balance", "joined", "active", "blob", "extra", "name_shown"]
    );
    assert_eq!(stored_file(reader, c"contract.txt").unwrap(), b"The contract");
    assert_eq!(stored_file(reader, c"data/large.bin").unwrap(), large);
    let package = describe_text(reader, c"package").unwrap();
    for part in [
        r#""title":"Staff""#,
        r#""entry":"index.html""#,
        r#""format":"A4""#,
        r#""top":"12mm""#,
        r#""key":["id"]"#,
        r#""seconds":30"#,
    ] {
        assert!(package.contains(part), "{part} in {package}");
    }
    let shapes = describe_text(reader, c"shapes").unwrap();
    assert!(shapes.contains(r#""name":"ids""#) && shapes.contains(r#""default":true"#), "{shapes}");
    assert_eq!(exported(reader, c"\"ids\"").unwrap().matches(',').count(), 499);
    unsafe { jazmin_reader_free(reader) };

    // Alice: the rows of ZA, and the columns in no group. Neither the pay nor the name, masked or not.
    let reader = opened(&path, &alice, None).unwrap();
    assert_eq!(count_of(reader), 80);
    assert_eq!(column_names(reader), ["id", "country", "joined", "active", "blob", "extra"]);
    assert_eq!(
        exported(reader, c"{\"$groupBy\":\"country\",\"$rows\":{\"c\":\"country\"}}").unwrap(),
        r#"[{"c":"ZA"}]"#
    );
    assert_eq!(stored_file(reader, c"contract.txt").unwrap_err().0, JAZMIN_VALIDATION);
    assert_eq!(stored_file(reader, c"index.html").unwrap(), b"<p>Staff</p>");
    let shapes = describe_text(reader, c"shapes").unwrap();
    assert!(
        shapes.contains(r#""name":"ids""#) && !shapes.contains(r#""name":"pay""#),
        "the shape of a group she is not in: {shapes}"
    );
    unsafe { jazmin_reader_free(reader) };

    // Bob: every row, the pay, and the name masked until the lock is opened with its password.
    let reader = opened(&path, &bob, None).unwrap();
    assert_eq!(count_of(reader), 500);
    assert_eq!(
        column_names(reader),
        ["id", "country", "score", "balance", "joined", "active", "blob", "extra", "name_shown"]
    );
    let one = c"{\"filter\":{\"id\":1}}";
    let name_of = |shape: &CStr| {
        bytes_of(|out, error| unsafe { jazmin_export(reader, null(), shape.as_ptr(), one.as_ptr(), out, error) }).map(|b| String::from_utf8(b).unwrap())
    };
    assert_eq!(
        name_of(c"{\"$rows\":\"name_shown\"}").unwrap(),
        "[\"••••ith\"]",
        "the last three characters of Person 1 Smith"
    );
    assert_eq!(name_of(c"{\"$rows\":\"name\"}").unwrap_err().0, JAZMIN_VALIDATION);
    assert_eq!(
        outcome(|error| unsafe { jazmin_unlock(reader, c"names".as_ptr(), c"three blind rats".as_ptr(), null(), error) }).0,
        JAZMIN_KEY
    );
    ok(outcome(|error| unsafe {
        jazmin_unlock(reader, c"names".as_ptr(), c"three blind mice".as_ptr(), null(), error)
    }));
    assert_eq!(name_of(c"{\"$rows\":\"name\"}").unwrap(), "[\"Person 1 Smith\"]");
    // The stored file of his group, behind its lock, which the token opens.
    assert_eq!(stored_file(reader, c"contract.txt").unwrap_err().0, JAZMIN_FILE_LOCKED);
    ok(outcome(|error| unsafe {
        jazmin_unlock(reader, c"contract".as_ptr(), null(), contract_token.as_ptr(), error)
    }));
    assert_eq!(stored_file(reader, c"contract.txt").unwrap(), b"The contract");
    let files = describe_text(reader, c"files").unwrap();
    assert!(files.contains(r#""save":false"#), "{files}");
    assert!(describe_text(reader, c"shapes").unwrap().contains(r#""name":"pay""#));
    // His limit on what he may send back was written: the file says that it has one.
    assert!(describe_text(reader, c"file")
        .unwrap()
        .contains(r#""writerFeatures":["file-locks","masked-columns","edit-limits"]"#));
    unsafe { jazmin_reader_free(reader) };

    // Carol: only together with her token. Dave was never granted, and Erin's grant had expired when it was written.
    assert_eq!(opened(&path, &carol, None).unwrap_err().0, JAZMIN_UNLOCK_REQUIRED);
    assert_eq!(opened(&path, &carol, Some(&contract_token)).unwrap_err().0, JAZMIN_KEY);
    let reader = opened(&path, &carol, Some(&carol_token)).unwrap();
    assert_eq!(count_of(reader), 200);
    unsafe { jazmin_reader_free(reader) };
    assert_eq!(opened(&path, &dave, None).unwrap_err().0, JAZMIN_KEY);
    assert_eq!(opened(&path, &erin, None).unwrap_err().0, JAZMIN_KEY);

    // Nothing that was given as a secret is in the file as it is.
    let bytes = std::fs::read(path.to_str().unwrap()).unwrap();
    for secret in [
        owner.to_bytes(),
        alice.to_bytes(),
        carol_token.to_bytes(),
        contract_token.to_bytes(),
        b"three blind mice",
        b"Person 1 Smith",
    ] {
        assert!(!bytes.windows(secret.len()).any(|window| window == secret));
    }
}

#[test]
fn a_shared_file_is_refused_for_what_is_wrong_with_it_and_no_message_repeats_a_secret() {
    let folder = Folder::new("shared-refused");
    let path = folder.file("refused.jzm");
    let owner = generated(c"key", None);
    let alice = generated(c"accessKey", Some(&owner));
    let secrets = secrets_of(&[("alice", &alice), ("a password", c"three blind mice")]);
    let refused = |rest: &str, secrets: *const jazmin_secrets| -> (jazmin_status, String) {
        let got = create_with(&path, Some(&owner), secrets, &format!("{{{STAFF}, {rest}}}")).unwrap_err();
        assert!(
            !got.1.contains("jza1-") && !got.1.contains("jzk1-") && !got.1.contains("three blind"),
            "{}",
            got.1
        );
        assert_eq!(folder.names(), Vec::<String>::new(), "nothing is left of a file that was refused");
        got
    };
    let names_lock = r#""locks": [{"id": "names", "password": "a password"}]"#;
    let invalid = |rest: &str, message: &str| assert_eq!(refused(&format!("{names_lock}, {rest}"), secrets), (JAZMIN_VALIDATION, message.to_owned()));

    // A secret where its name goes: the key itself, a name that is not there, no secrets at all.
    let no_such = "access.grants[0]: key is the name of a secret, and the secrets that were given have none of that name";
    invalid(&format!(r#""access": {{"grants": [{{"key": "{}"}}]}}"#, alice.to_str().unwrap()), no_such);
    invalid(r#""access": {"grants": [{"key": "Alice"}]}"#, no_such);
    assert_eq!(
        refused(r#""access": {"grants": [{"key": "alice"}]}"#, null()),
        (JAZMIN_VALIDATION, no_such.to_owned())
    );
    invalid(
        r#""access": {"grants": [{"key": "alice", "unlockToken": "jzu1-in-the-wrong-place"}]}"#,
        "access.grants[0]: unlockToken is the name of a secret, and the secrets that were given have none of that name",
    );
    assert_eq!(
        refused(r#""locks": [{"id": "names", "password": "three blind mice"}], "access": {}"#, secrets),
        (
            JAZMIN_VALIDATION,
            "locks[0]: password is the name of a secret, and the secrets that were given have none of that name".to_owned()
        )
    );

    // Members that are not known, or not what they must be.
    invalid(
        r#""access": {"grants": [{"rows": ["ZA"]}]}"#,
        "access.grants[0] needs its key: the name of an access key among the secrets",
    );
    invalid(
        r#""access": {"grants": [{"key": "alice", "rows": "ZA"}]}"#,
        "access.grants[0]: rows is not \"*\" or a list of partitions",
    );
    invalid(
        r#""access": {"grants": [{"key": "alice", "expires": "2030-01-01"}]}"#,
        "access.grants[0]: expires is not a whole number of milliseconds since 1970",
    );
    invalid(r#""access": {"grants": {"key": "alice"}}"#, "access.grants is not a list of grants");
    invalid(
        r#""access": {"columnGroups": [["balance"]]}"#,
        "access.columnGroups is not an object of lists of column names by group name",
    );
    let unknown = refused(
        &format!(r#"{names_lock}, "access": {{"grants": [{{"key": "alice", "mode": "online"}}]}}"#),
        secrets,
    );
    assert!(
        unknown.1.starts_with("access.grants[0] has no option 'mode': the options are key, rows,"),
        "{}",
        unknown.1
    );
    invalid(
        r#""access": {}, "package": {"online": "always"}"#,
        "package: online is not \"required\" or \"optional\"",
    );
    invalid(
        r#""access": {}, "package": {"masks": {"name": {"seconds": 86401}}}"#,
        "package.masks[0]: seconds is not a whole number of seconds from 0 to 86400",
    );
    invalid(r#""access": {}, "shapes": [{"name": "ids"}]"#, "shapes[0] needs its name and its shape");
    invalid(r#""access": {}, "regroup": "yes""#, "options_json: regroup is not true or false");
    assert_eq!(
        refused(r#""locks": [{"password": "a password"}], "access": {}"#, secrets),
        (JAZMIN_VALIDATION, "locks[0] needs its id".to_owned())
    );
    // The mask of the columns: its lock is missing from the options, or the file is not shared at all.
    assert_eq!(refused(r#""access": {}"#, secrets).0, JAZMIN_VALIDATION);
    assert_eq!(
        refused(names_lock, secrets),
        (
            JAZMIN_VALIDATION,
            "A masked column needs a file shared with access keys: give access as well".to_owned()
        )
    );
    let show = |show: &str| {
        let columns = format!(r#""columns":[{{"name":"name","type":"string","mask":{{"lock":"names","show":{show}}}}},{{"name":"country","type":"string"}}]"#);
        create_with(&path, Some(&owner), secrets, &format!(r#"{{{columns}, {names_lock}, "access": {{}}}}"#))
    };
    let bad = |given: &str, message: &str| assert_eq!(show(given).unwrap_err(), (JAZMIN_VALIDATION, message.to_owned()));
    bad(
        "\"all\"",
        "columns[0].mask: show is not \"none\", {\"last\": 4}, {\"first\": 1, \"last\": 2}, {\"keepFormat\": true, \"last\": 4} or {\"column\": \"name\"}",
    );
    bad("{}", "columns[0].mask.show needs last, first, keepFormat or column");
    bad(
        "{\"column\":\"country\",\"last\":2}",
        "columns[0].mask.show: column names the column the owner gives the shown values in, alone",
    );
    bad(
        "{\"keepFormat\":false}",
        "columns[0].mask.show with keepFormat is {\"keepFormat\": true, \"last\": 4}",
    );
    assert_eq!(show("{\"last\":65}").unwrap_err().0, JAZMIN_VALIDATION); // the core's limit
    for fine in [
        "\"none\"",
        "{\"last\":4}",
        "{\"first\":1}",
        "{\"first\":1,\"last\":2}",
        "{\"keepFormat\":true}",
        "{\"column\":\"country\"}",
    ] {
        unsafe { jazmin_writer_free(show(fine).unwrap()) };
    }
    unsafe { jazmin_secrets_free(secrets) };
    assert_eq!(folder.names(), Vec::<String>::new());
}

#[test]
fn a_stored_file_that_is_refused_is_not_stored_and_the_writer_goes_on() {
    let folder = Folder::new("stored");
    let path = folder.file("files.jzm");
    let writer = create(&path, None, None, c"{\"columns\":[{\"name\":\"id\",\"type\":\"int\"}]}").unwrap();
    ok(store(writer, r#"{"path": "a.txt"}"#, b"first", None));
    let refused = |file: &str, data: &[u8], from: Option<&CStr>, status: jazmin_status, message: &str| {
        let got = store(writer, file, data, from);
        assert_eq!(got.0, status, "{}", got.1);
        assert!(got.1.starts_with(message), "{}", got.1);
    };
    refused(r#"{"path": "a.txt"}"#, b"again", None, JAZMIN_VALIDATION, "File 'a.txt' is added twice");
    refused(r#"{"path": "../a.txt"}"#, b"x", None, JAZMIN_VALIDATION, "");
    refused(
        r#"{"path": "b.txt", "lock": "none"}"#,
        b"x",
        None,
        JAZMIN_VALIDATION,
        "File 'b.txt': no lock 'none' (the file has none)",
    );
    refused(r#"{"type": "text/plain"}"#, b"x", None, JAZMIN_VALIDATION, "file_json needs the file's path");
    refused(
        r#"{"path": "b.txt", "password": "jzk1-secret"}"#,
        b"x",
        None,
        JAZMIN_VALIDATION,
        "file_json has no option 'password': the options are path, type, groups, actions, pdf, lock",
    );
    refused(
        r#"{"path": "b.txt", "groups": "staff"}"#,
        b"x",
        None,
        JAZMIN_VALIDATION,
        "file_json: groups is not \"*\" or a list of file groups",
    );
    refused(
        r#"{"path": "b.txt", "actions": {"save": "no"}}"#,
        b"x",
        None,
        JAZMIN_VALIDATION,
        "file_json.actions: save is not true or false",
    );
    refused("not JSON", b"x", None, JAZMIN_VALIDATION, "file_json is not valid JSON");
    let missing = folder.file("not-there.bin");
    refused(r#"{"path": "b.txt"}"#, &[], Some(&missing), JAZMIN_IO, "");
    refused(
        r#"{"path": "b.txt"}"#,
        b"both",
        Some(&missing),
        JAZMIN_VALIDATION,
        "Give the file's bytes (data and len) or from_path, not both",
    );
    // And it goes on: the next file is stored, and the first is as it was given.
    ok(store(
        writer,
        r#"{"path": "b.txt", "type": "text/x-second", "groups": "*", "pdf": {"landscape": true}}"#,
        b"second",
        None,
    ));
    finish(writer).unwrap();
    let after = store(writer, r#"{"path": "c.txt"}"#, b"late", None);
    assert_eq!(after, (JAZMIN_VALIDATION, "The writer is finished: it takes nothing more".to_owned()));
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(
        outcome(|error| unsafe { jazmin_writer_file(null_mut(), c"{}".as_ptr(), null(), 0, null(), error) }),
        (JAZMIN_VALIDATION, "writer is NULL".to_owned())
    );

    let mut reader = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
    }));
    assert_eq!(stored_file(reader, c"a.txt").unwrap(), b"first");
    assert_eq!(stored_file(reader, c"b.txt").unwrap(), b"second");
    let files = describe_text(reader, c"files").unwrap();
    assert_eq!(files.matches("\"path\"").count(), 2, "{files}");
    assert!(files.contains("\"landscape\":true") && files.contains("\"type\":\"text/x-second\""), "{files}");
    unsafe { jazmin_reader_free(reader) };
}

#[test]
fn a_shared_file_of_tables_has_each_tables_own_partitions_groups_and_masks() {
    let folder = Folder::new("shared-tables");
    let path = folder.file("tables.jzm");
    let by_country = pieces_of("js-plain.jzm", Some(c"{\"select\":[\"id\",\"country\",\"score\",\"balance\",\"active\"]}")).concat();
    let all = pieces_of("js-plain.jzm", Some(c"{\"select\":[\"id\",\"country\",\"name\"]}")).concat();
    let owner = generated(c"key", None);
    let alice = generated(c"accessKey", Some(&owner));
    let secrets = secrets_of(&[("alice", &alice), ("names password", c"three blind mice")]);
    // In "all" only the names of the rows of ZA are masked: the others are in a column that needs no lock.
    let options = r#"{"tables": [
            {"name": "byCountry", "partitionBy": "country", "columnGroups": {"pay": ["balance", "score"]}, "columns": [
                {"name": "id", "type": "int"}, {"name": "country", "type": "string"}, {"name": "score", "type": "float"},
                {"name": "balance", "type": "decimal"}, {"name": "active", "type": "bool"}]},
            {"name": "all", "columns": [{"name": "id", "type": "int"}, {"name": "country", "type": "string"},
                {"name": "name", "type": "string", "mask": {"lock": "names", "show": {"first": 1}, "rows": {"country": "ZA"}}}]}],
        "access": {"grants": [{"key": "alice", "rows": ["ZA", "*"], "columns": ["*", "mask.name"]}]},
        "locks": [{"id": "names", "password": "names password", "iterations": 1000}]}"#;
    let writer = create_with(&path, Some(&owner), secrets, options).unwrap();
    unsafe { jazmin_secrets_free(secrets) };
    ok(rows(writer, Some(c"byCountry"), &by_country));
    ok(rows(writer, Some(c"all"), &all));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };

    let reader = opened(&path, &alice, None).unwrap();
    let count = |table: &CStr| {
        let mut count = 0;
        ok(outcome(|error| unsafe { jazmin_count(reader, table.as_ptr(), null(), &mut count, error) }));
        count
    };
    assert_eq!((count(c"byCountry"), count(c"all")), (80, 500));
    let file = Json::parse(&describe_text(reader, c"file").unwrap()).unwrap();
    let names: Vec<Vec<&str>> = file
        .get("tables")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|table| {
            let columns = table.get("columns").and_then(Json::as_array).unwrap();
            columns.iter().map(|column| column.get("name").and_then(Json::as_str).unwrap()).collect()
        })
        .collect();
    assert_eq!(names[0], ["id", "country", "active"]);
    assert_eq!(names[1], ["id", "country", "name_shown", "name_unmasked"]);
    let name_of = |column: &str, id: u32| {
        let (shape, options) = (
            CString::new(format!("{{\"$rows\":\"{column}\"}}")).unwrap(),
            CString::new(format!("{{\"filter\":{{\"id\":{id}}}}}")).unwrap(),
        );
        let got = bytes_of(|out, error| unsafe { jazmin_export(reader, c"all".as_ptr(), shape.as_ptr(), options.as_ptr(), out, error) });
        String::from_utf8(got.unwrap()).unwrap()
    };
    // Row 1 is of NA and row 5 of ZA.
    assert_eq!(
        (name_of("name_unmasked", 1), name_of("name_shown", 1)),
        ("[\"Person 1 Smith\"]".to_owned(), "[null]".to_owned())
    );
    assert_eq!(
        (name_of("name_unmasked", 5), name_of("name_shown", 5)),
        ("[null]".to_owned(), "[\"P••••\"]".to_owned())
    );
    unsafe { jazmin_reader_free(reader) };
}

/// An append started on a file, with these options.
fn append_to(path: &CStr, key: Option<&CStr>, secrets: *const jazmin_secrets, options: Option<&str>) -> Result<*mut jazmin_writer, (jazmin_status, String)> {
    let mut writer = null_mut();
    let options = options.map(|options| CString::new(options).unwrap());
    let (key, options) = (key.map_or(null(), CStr::as_ptr), options.as_ref().map_or(null(), |options| options.as_ptr()));
    let got = outcome(|error| unsafe { jazmin_append(path.as_ptr(), key, null(), secrets, options, &mut writer, error) });
    if got.0 == JAZMIN_OK {
        Ok(writer)
    } else {
        assert!(writer.is_null());
        Err(got)
    }
}

fn rows_as(writer: *mut jazmin_writer, how: &CStr, data: &[u8]) -> (jazmin_status, String) {
    outcome(|error| unsafe { jazmin_writer_rows(writer, null(), how.as_ptr(), data.as_ptr(), data.len(), error) })
}

/// Rows of js-plain.jzm as one Arrow stream: `count` of them from row `from`.
fn some_rows(from: u32, count: u32) -> Vec<u8> {
    let query = CString::new(format!("{{\"offset\":{from},\"limit\":{count}}}")).unwrap();
    pieces_of("js-plain.jzm", Some(&query)).concat()
}

/// A file with the first `count` rows of js-plain.jzm, written through the library.
fn plain_file(path: &CStr, count: u32) {
    let stream = some_rows(0, count);
    let writer = create(path, None, None, &columns_for(&stream)).unwrap();
    ok(rows(writer, None, &stream));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
}

fn ids_of(path: &CStr, key: Option<&CStr>) -> String {
    let mut reader = null_mut();
    let key = key.map_or(null(), CStr::as_ptr);
    ok(outcome(|error| unsafe {
        jazmin_open_path(path.as_ptr(), key, null(), null(), null(), &mut reader, error)
    }));
    let ids = exported(reader, c"{\"$rows\":\"id\"}").unwrap();
    unsafe { jazmin_reader_free(reader) };
    ids
}

#[test]
fn rows_are_appended_inserted_upserted_and_deleted_however_their_streams_are_cut() {
    let folder = Folder::new("append");
    let path = folder.file("grown.jzm");
    plain_file(&path, 7);
    let writer = append_to(
        &path,
        None,
        null(),
        Some(r#"{"keyColumns": ["id"], "delete": {"id": 0}, "metadata": {"appended": true}}"#),
    )
    .unwrap();
    // Rows 7 to 9 are inserted; 5 and 6 are there and are replaced, and 10 is new. The two streams come in pieces of
    // 5 bytes, a piece of the one after a piece of the other, and a second stream of rows to upsert follows the first.
    let (insert, upsert) = (some_rows(7, 3), [some_rows(5, 2), some_rows(10, 1)].concat());
    let (mut inserts, mut upserts) = (insert.chunks(5), upsert.chunks(5));
    loop {
        let (a, b) = (inserts.next(), upserts.next());
        if a.is_none() && b.is_none() {
            break;
        }
        if let Some(piece) = a {
            ok(rows_as(writer, c"insert", piece));
        }
        if let Some(piece) = b {
            ok(rows_as(writer, c"upsert", piece));
        }
    }
    assert_eq!(ids_of(&path, None), "[0,1,2,3,4,5,6]", "nothing is in the file before the append is finished");
    assert_eq!(
        finish(writer).unwrap(),
        r#"[{"table":"","rowCount":10,"inserted":4,"updated":2,"deleted":1,"appendCount":1,"deletedRowCount":3,"expiredGrantsRemoved":0}]"#
    );
    assert_eq!(
        rows_as(writer, c"insert", &insert),
        (JAZMIN_VALIDATION, "The writer is finished: it takes nothing more".to_owned())
    );
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(ids_of(&path, None), "[1,2,3,4,7,8,9,5,6,10]");
    assert_eq!(folder.names(), ["grown.jzm"], "the lock is given back, and nothing is beside the file");

    // With no options, and a stored file; then that file taken out again, and the metadata added to.
    let writer = append_to(&path, None, null(), None).unwrap();
    ok(rows_as(writer, c"insert", &some_rows(11, 1)));
    ok(store(writer, r#"{"path": "note.txt"}"#, b"added later", None));
    assert!(finish(writer)
        .unwrap()
        .contains(r#""rowCount":11,"inserted":1,"updated":0,"deleted":0,"appendCount":2"#));
    unsafe { jazmin_writer_free(writer) };
    let file_of = |path: &CStr| {
        let mut reader = null_mut();
        ok(outcome(|error| unsafe {
            jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
        }));
        let got = (
            stored_file(reader, c"note.txt").map_err(|error| error.0),
            describe_text(reader, c"file").unwrap(),
        );
        unsafe { jazmin_reader_free(reader) };
        got
    };
    let (note, file) = file_of(&path);
    assert_eq!(note.unwrap(), b"added later");
    assert!(file.contains(r#""metadata":{"appended":true}"#), "{file}");
    let writer = append_to(
        &path,
        None,
        null(),
        Some(r#"{"removeFiles": ["note.txt"], "metadata": {"by": "C"}, "codec": "none", "level": 0, "chunkRows": 2, "chunkBytes": 1000}"#),
    )
    .unwrap();
    assert!(finish(writer).unwrap().contains(r#""rowCount":11,"inserted":0"#));
    unsafe { jazmin_writer_free(writer) };
    let (note, file) = file_of(&path);
    assert_eq!(note.unwrap_err(), JAZMIN_VALIDATION);
    assert!(file.contains(r#""metadata":{"appended":true,"by":"C"}"#), "{file}");
}

#[test]
fn an_append_holds_the_files_lock_and_one_that_is_given_up_or_fails_leaves_the_file_as_it_was() {
    let folder = Folder::new("append-given-up");
    let path = folder.file("kept.jzm");
    plain_file(&path, 7);
    let before = std::fs::read(path.to_str().unwrap()).unwrap();
    let same = || assert!(std::fs::read(path.to_str().unwrap()).unwrap() == before, "the file is as it was");

    // While one append has the file, another is refused; once the first is freed, unfinished, the next has it.
    let first = append_to(&path, None, null(), None).unwrap();
    ok(rows_as(first, c"insert", &some_rows(7, 3)));
    let second = append_to(&path, None, null(), None).unwrap_err();
    assert_eq!(second.0, JAZMIN_IO, "{}", second.1);
    assert!(second.1.contains("Another writer is changing"), "{}", second.1);
    unsafe { jazmin_writer_free(first) };
    same();
    assert_eq!(folder.names(), ["kept.jzm"]);

    // Rows to upsert with no key columns: refused at the end, and nothing is appended.
    let writer = append_to(&path, None, null(), None).unwrap();
    ok(rows_as(writer, c"upsert", &some_rows(5, 2)));
    assert_eq!(finish(writer).unwrap_err().0, JAZMIN_VALIDATION);
    let after = (JAZMIN_VALIDATION, "The writer failed earlier, and takes nothing more: free it".to_owned());
    assert_eq!(rows_as(writer, c"insert", &some_rows(7, 1)), after);
    assert_eq!(finish(writer).unwrap_err(), after);
    assert_eq!(store(writer, r#"{"path": "a.txt"}"#, b"x", None), after);
    same();
    // It gave the lock back when it failed, before it was freed.
    let next = append_to(&path, None, null(), None).unwrap();
    unsafe { jazmin_writer_free(writer) };

    // What is refused at once, and leaves the append as it was.
    assert_eq!(
        rows_as(next, c"replace", &some_rows(7, 1)),
        (JAZMIN_VALIDATION, "how is \"insert\" or \"upsert\"".to_owned())
    );
    let other = outcome(|error| unsafe { jazmin_writer_rows(next, c"jzk1-secret".as_ptr(), c"insert".as_ptr(), null(), 0, error) });
    assert_eq!(
        other,
        (
            JAZMIN_VALIDATION,
            "An append is to one table: the one its options name, or the first".to_owned()
        )
    );
    ok(outcome(|error| unsafe {
        jazmin_writer_rows(next, c"".as_ptr(), c"insert".as_ptr(), null(), 0, error)
    }));
    // Arrow data that is damaged, or ends in the middle of a message, ends it.
    assert_eq!(rows_as(next, c"insert", b"not an Arrow stream").0, JAZMIN_FORMAT);
    assert_eq!(rows_as(next, c"insert", &some_rows(7, 1)), after);
    unsafe { jazmin_writer_free(next) };
    let cut = append_to(&path, None, null(), None).unwrap();
    let stream = some_rows(7, 1);
    ok(rows_as(cut, c"insert", &stream[..stream.len() - 20]));
    assert_eq!(
        finish(cut).unwrap_err(),
        (JAZMIN_VALIDATION, "The Arrow data ends in the middle of a message".to_owned())
    );
    unsafe { jazmin_writer_free(cut) };
    // A file that can't be stored is refused at the end, with the rows.
    let writer = append_to(&path, None, null(), None).unwrap();
    ok(rows_as(writer, c"insert", &some_rows(7, 1)));
    ok(store(writer, r#"{"path": "../outside.txt"}"#, b"x", None));
    assert_eq!(finish(writer).unwrap_err().0, JAZMIN_VALIDATION);
    unsafe { jazmin_writer_free(writer) };
    let missing = folder.file("not-there.bin");
    let writer = append_to(&path, None, null(), None).unwrap();
    ok(store(writer, r#"{"path": "b.bin"}"#, &[], Some(&missing)));
    assert_eq!(finish(writer).unwrap_err().0, JAZMIN_IO);
    unsafe { jazmin_writer_free(writer) };
    same();
    assert_eq!(folder.names(), ["kept.jzm"]);

    // The options: what is wrong is said before the lock is asked for, and no message repeats a value.
    let held = append_to(&path, None, null(), None).unwrap();
    let refused = |options: &str, message: &str| {
        let got = append_to(&path, None, null(), Some(options)).unwrap_err();
        assert_eq!(got.0, JAZMIN_VALIDATION);
        assert!(got.1.starts_with(message) && !got.1.contains("-secret"), "{}", got.1);
    };
    refused(
        r#"{"password": "jzk1-secret"}"#,
        "options_json has no option 'password': the options are table, delete, keyColumns,",
    );
    refused(r#"{"delete": "jzk1-secret"}"#, "options_json: delete is not a filter: a JSON object");
    refused(r#"{"keyColumns": "id"}"#, "keyColumns is not a list of column names");
    refused(r#"{"metadata": ["jzk1-secret"]}"#, "options_json: metadata is not a JSON object");
    refused(r#"{"removeFiles": [1]}"#, "removeFiles is not a list of stored paths");
    refused(r#"{"codec": "jzk1-secret"}"#, "options_json: codec is not \"deflate\" or \"none\"");
    refused(r#"{"level": 11}"#, "options_json: level is not 0 (fastest) to 10 (smallest)");
    refused(r#"{"chunkRows": 0}"#, "options_json: chunkRows is not a whole number from 1");
    refused(r#"{"chunkBytes": -1}"#, "options_json: chunkBytes is not a whole number from 0");
    refused(
        r#"{"columns": [{"name": "extra", "type": "json", "index": ["sorted"]}]}"#,
        "columns: an append gives no column an index or a mask",
    );
    refused(
        r#"{"grants": [{"key": "jza1-secret"}]}"#,
        "grants[0]: key is the name of a secret, and the secrets that were given have none of that name",
    );
    refused("not JSON", "options_json is not valid JSON");
    unsafe { jazmin_writer_free(held) };
    // What the file itself refuses: a table it has not, a column that can't be given fields.
    assert_eq!(append_to(&path, None, null(), Some(r#"{"table": "other"}"#)).unwrap_err().0, JAZMIN_VALIDATION);
    assert_eq!(
        append_to(&path, None, null(), Some(r#"{"columns": [{"name": "id", "type": "int"}]}"#))
            .unwrap_err()
            .0,
        JAZMIN_VALIDATION
    );
    assert_eq!(append_to(&folder.file("not-there.jzm"), None, null(), None).unwrap_err().0, JAZMIN_IO);
    assert_eq!(
        outcome(|error| unsafe { jazmin_append(null(), null(), null(), null(), null(), &mut null_mut(), error) }),
        (JAZMIN_VALIDATION, "path is NULL".to_owned())
    );
    same();
    assert_eq!(folder.names(), ["kept.jzm"]);
}

#[test]
fn a_shared_file_is_appended_to_by_its_owner_who_may_grant_more() {
    let folder = Folder::new("append-shared");
    let path = folder.file("shared.jzm");
    let owner = generated(c"key", None);
    let [alice, bob] = [(); 2].map(|_| generated(c"accessKey", Some(&owner)));
    let secrets = secrets_of(&[("alice", &alice), ("bob", &bob)]);
    // Of the 100 rows after the first 20, 16 are of ZA.
    let stream = some_rows(20, 100);
    let options = format!(
        r#"{{{}, "regroup": true, "access": {{"partitionBy": "country", "grants": [{{"key": "alice", "rows": ["ZA"]}}]}}}}"#,
        &columns_for(&stream).to_str().unwrap()[1..columns_for(&stream).to_bytes().len() - 1]
    );
    let writer = create_with(&path, Some(&owner), secrets, &options).unwrap();
    ok(rows(writer, None, &stream));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    let count = |key: &CStr| {
        opened(&path, key, None)
            .map(|reader| {
                let count = count_of(reader);
                unsafe { jazmin_reader_free(reader) };
                count
            })
            .map_err(|error| error.0)
    };
    assert_eq!((count(&owner), count(&alice), count(&bob)), (Ok(100), Ok(16), Err(JAZMIN_KEY)));

    // An access key can't append, and neither can no key.
    assert_eq!(append_to(&path, Some(&alice), null(), None).unwrap_err().0, JAZMIN_KEY);
    assert_eq!(append_to(&path, None, null(), None).unwrap_err().0, JAZMIN_KEY);
    // The owner adds 50 rows, and grants Bob the rows of NA: his key by its name, which must be among the secrets.
    let grant = r#"{"grants": [{"key": "bob", "rows": ["NA"], "label": "Bob"}]}"#;
    let no_such = "grants[0]: key is the name of a secret, and the secrets that were given have none of that name";
    assert_eq!(
        append_to(&path, Some(&owner), null(), Some(grant)).unwrap_err(),
        (JAZMIN_VALIDATION, no_such.to_owned())
    );
    let writer = append_to(&path, Some(&owner), secrets, Some(grant)).unwrap();
    unsafe { jazmin_secrets_free(secrets) };
    ok(rows_as(writer, c"insert", &some_rows(120, 50)));
    assert!(finish(writer).unwrap().contains(r#""rowCount":150,"inserted":50"#));
    unsafe { jazmin_writer_free(writer) };
    assert_eq!((count(&owner), count(&alice), count(&bob)), (Ok(150), Ok(24), Ok(30)));
}

/// An update started on a file, with these options.
fn update_of(path: &CStr, key: Option<&CStr>, secrets: *const jazmin_secrets, options: Option<&str>) -> Result<*mut jazmin_writer, (jazmin_status, String)> {
    let mut writer = null_mut();
    let options = options.map(|options| CString::new(options).unwrap());
    let (key, options) = (key.map_or(null(), CStr::as_ptr), options.as_ref().map_or(null(), |options| options.as_ptr()));
    let got = outcome(|error| unsafe { jazmin_update(path.as_ptr(), key, null(), secrets, options, &mut writer, error) });
    if got.0 == JAZMIN_OK {
        Ok(writer)
    } else {
        assert!(writer.is_null());
        Err(got)
    }
}

fn rows_for(writer: *mut jazmin_writer, table: &CStr, how: &CStr, data: &[u8]) -> (jazmin_status, String) {
    outcome(|error| unsafe { jazmin_writer_rows(writer, table.as_ptr(), how.as_ptr(), data.as_ptr(), data.len(), error) })
}

/// A shape run over a table of a file that has no key, and what the file says of itself.
fn seen(path: &CStr, table: Option<&CStr>, shape: &CStr) -> (Result<String, (jazmin_status, String)>, String) {
    let mut reader = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
    }));
    let table = table.map_or(null(), CStr::as_ptr);
    let rows = bytes_of(|out, error| unsafe { jazmin_export(reader, table, shape.as_ptr(), null(), out, error) });
    let file = describe_text(reader, c"file").unwrap();
    unsafe { jazmin_reader_free(reader) };
    (rows.map(|rows| String::from_utf8(rows).unwrap()), file)
}

#[test]
fn a_file_is_updated_with_rows_set_deleted_upserted_and_sorted_and_tables_added_renamed_and_removed() {
    let folder = Folder::new("update");
    let path = folder.file("changed.jzm");
    plain_file(&path, 7);
    let options = r#"{"tables": {"": {"delete": {"id": 0}, "where": {"id": {"in": [1, 2]}}, "keyColumns": ["id"],
            "set": {"country": "XX", "score": 1.5, "balance": "9.50", "joined": "2020-01-02T00:00:00.000Z", "active": null,
                "blob": "AQAH", "extra": {"a": [1]}},
            "sortedBy": [{"column": "country", "nocase": true}, "id"], "indexes": {"name": ["trigram"], "id": ["sorted"]}}},
        "renameTables": {"": "people"},
        "addTables": [{"name": "years", "columns": [{"name": "id", "type": "int"}], "sortedBy": ["id"]}],
        "links": [{"name": "of", "from": {"table": "years", "columns": ["id"]}, "to": {"table": "people", "columns": ["id"]}}],
        "addShapes": [{"name": "ids", "shape": {"$rows": "id"}, "table": "people"}],
        "package": {"title": "People", "entry": "note.txt"},
        "metadata": {"updated": true}, "codec": "deflate", "level": 9, "chunkRows": 4, "chunkBytes": 0, "compactIndexes": true}"#;
    let writer = update_of(&path, None, null(), Some(options)).unwrap();
    // Rows for the file's table, by the name it has now, in pieces of 5 bytes: 7 to 9 are new; 5 and 6 are replaced and
    // 10 is new. Rows for the table that is added come between them.
    let (insert, upsert) = (some_rows(7, 3), some_rows(5, 2));
    let years = pieces_of("js-plain.jzm", Some(c"{\"select\":[\"id\"],\"offset\":40,\"limit\":3,\"reverse\":true}")).concat();
    for (n, piece) in insert.chunks(5).enumerate() {
        ok(rows_for(writer, c"", c"insert", piece));
        if n == 3 {
            ok(rows_for(writer, c"years", c"insert", &years));
        }
    }
    upsert.chunks(5).for_each(|piece| ok(rows_as(writer, c"upsert", piece)));
    ok(rows_as(writer, c"upsert", &some_rows(10, 1)));
    ok(store(writer, r#"{"path": "note.txt"}"#, b"kept beside the rows", None));
    assert_eq!(
        ids_of(&path, None),
        "[0,1,2,3,4,5,6]",
        "nothing changes in the file before the update is finished"
    );
    let done = finish(writer).unwrap();
    assert_eq!(
        done, r#"[{"table":"people","rowCount":10,"inserted":4,"updated":4,"deleted":1},{"table":"years","rowCount":3,"inserted":3,"updated":0,"deleted":0}]"#,
        "two rows were set and two replaced"
    );
    assert_eq!(
        rows_as(writer, c"insert", &insert),
        (JAZMIN_VALIDATION, "The writer is finished: it takes nothing more".to_owned())
    );
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(folder.names(), ["changed.jzm"], "the lock is given back, and nothing is beside the file");

    // The rows in their new order, by country and then id; the two that were set have each value as it was given.
    let set = c"{\"$filter\":{\"country\":\"XX\"},\"$rows\":{\"id\":\"id\",\"s\":\"score\",\"b\":\"balance\",\"j\":\"joined\",\"a\":\"active\",\"blob\":\"blob\",\"x\":\"extra\"}}";
    let (rows, file) = seen(&path, Some(c"people"), set);
    let one = |id: u8| format!(r#"{{"id":{id},"s":1.5,"b":9.50,"j":"2020-01-02T00:00:00.000Z","a":null,"blob":"AQAH","x":{{"a":[1]}}}}"#);
    assert_eq!(rows.unwrap(), format!("[{},{}]", one(1), one(2)));
    for part in [
        r#""name":"people","#,
        r#""rowCount":10,"sortedBy":[],"sort":[{"column":"country","nocase":true},{"column":"id"}],"indexes":[{"column":"id","kind":"sorted"},{"column":"name","kind":"trigram"}]"#,
        r#"{"name":"years","columns":[{"name":"id","type":"int","nullable":true}],"rowCount":3,"sortedBy":["id"],"indexes":[]}"#,
        r#""metadata":{"updated":true,"#,
        r#""links":[{"name":"of","from":{"table":"years","columns":["id"]},"to":{"table":"people","columns":["id"]}}]"#,
    ] {
        assert!(file.contains(part), "{part} in {file}");
    }
    // The saved shape reads the table under its new name. The added table's rows were given last first, and are sorted.
    assert_eq!(seen(&path, None, c"\"ids\"").0.unwrap(), "[7,4,9,6,1,2,5,10,3,8]");
    assert_eq!(seen(&path, Some(c"years"), c"{\"$rows\":\"id\"}").0.unwrap(), "[457,458,459]");
    let note = |path: &CStr| {
        let mut reader = null_mut();
        ok(outcome(|error| unsafe {
            jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
        }));
        let note = stored_file(reader, c"note.txt").map_err(|error| error.0);
        unsafe { jazmin_reader_free(reader) };
        note
    };
    assert_eq!(note(&path).unwrap(), b"kept beside the rows");
    let described = |what: &CStr| {
        let mut reader = null_mut();
        ok(outcome(|error| unsafe {
            jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
        }));
        let text = describe_text(reader, what).unwrap();
        unsafe { jazmin_reader_free(reader) };
        text
    };
    assert_eq!(described(c"package"), r#"{"entry":"note.txt","title":"People"}"#);
    assert!(file.contains(r#""readerFeatures":["index-deltas"]"#), "the sorted index is compact: {file}");

    // With no options the file is written again as it is. Then what was added is taken away again.
    let writer = update_of(&path, None, null(), None).unwrap();
    assert!(finish(writer)
        .unwrap()
        .contains(r#"{"table":"people","rowCount":10,"inserted":0,"updated":0,"deleted":0}"#));
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(seen(&path, None, c"\"ids\"").0.unwrap(), "[7,4,9,6,1,2,5,10,3,8]");
    assert!(described(c"file").contains(r#""readerFeatures":["index-deltas"]"#), "the indexes stay compact");
    let writer = update_of(&path, None, null(), Some(r#"{"compactIndexes": false}"#)).unwrap();
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert!(described(c"file").contains(r#""readerFeatures":[]"#), "{}", described(c"file"));
    let options = r#"{"removeTables": ["years"], "links": [], "renameTables": {"people": "staff"}, "removeShapes": ["ids"],
        "removeFiles": ["note.txt"], "package": {}, "tables": {"people": {"sortedBy": [], "indexes": {"name": [], "id": []}}}, "codec": "none"}"#;
    let writer = update_of(&path, None, null(), Some(options)).unwrap();
    assert_eq!(
        finish(writer).unwrap(),
        r#"[{"table":"staff","rowCount":10,"inserted":0,"updated":0,"deleted":0}]"#
    );
    unsafe { jazmin_writer_free(writer) };
    let (rows, file) = seen(&path, Some(c"staff"), c"{\"$rows\":\"id\"}");
    assert_eq!(rows.unwrap(), "[7,4,9,6,1,2,5,10,3,8]", "with no order, the rows stay where they are");
    assert!(file.contains(r#""rowCount":10,"sortedBy":[],"indexes":[]}],"#), "{file}");
    assert!(file.contains(r#""links":[]"#) && !file.contains("years"), "{file}");
    assert_eq!(seen(&path, None, c"\"ids\"").0.unwrap_err().0, JAZMIN_VALIDATION);
    assert_eq!(note(&path).unwrap_err(), JAZMIN_VALIDATION);
    assert_eq!(described(c"package"), "{}");

    // A table added under the name another had: rows for that name are the new table's, and the table of the file
    // takes its rows under the name it gets. So too when the table of that name is removed.
    let ids = pieces_of("js-plain.jzm", Some(c"{\"select\":[\"id\"],\"limit\":2}")).concat();
    let more = r#""addTables": [{"name": "staff", "columns": [{"name": "id", "type": "int"}]}]"#;
    let writer = update_of(&path, None, null(), Some(&format!(r#"{{"renameTables": {{"staff": "people"}}, {more}}}"#))).unwrap();
    ok(rows_for(writer, c"staff", c"insert", &ids));
    ok(rows_for(writer, c"people", c"insert", &some_rows(11, 1)));
    assert_eq!(
        finish(writer).unwrap(),
        r#"[{"table":"people","rowCount":11,"inserted":1,"updated":0,"deleted":0},{"table":"staff","rowCount":2,"inserted":2,"updated":0,"deleted":0}]"#
    );
    unsafe { jazmin_writer_free(writer) };
    let writer = update_of(&path, None, null(), Some(&format!(r#"{{"removeTables": ["staff"], {more}}}"#))).unwrap();
    ok(rows_for(writer, c"staff", c"insert", &ids[..ids.len() / 2]));
    ok(rows_for(writer, c"staff", c"insert", &ids[ids.len() / 2..]));
    ok(rows_for(writer, c"staff", c"insert", &ids));
    assert_eq!(
        finish(writer).unwrap(),
        r#"[{"table":"people","rowCount":11,"inserted":0,"updated":0,"deleted":0},{"table":"staff","rowCount":4,"inserted":4,"updated":0,"deleted":0}]"#
    );
    unsafe { jazmin_writer_free(writer) };
}

#[test]
fn an_update_holds_the_files_lock_and_one_that_is_given_up_or_fails_leaves_the_file_as_it_was() {
    let folder = Folder::new("update-given-up");
    let path = folder.file("kept.jzm");
    plain_file(&path, 7);
    let before = std::fs::read(path.to_str().unwrap()).unwrap();
    let same = || {
        assert!(std::fs::read(path.to_str().unwrap()).unwrap() == before, "the file is as it was");
        assert_eq!(folder.names(), ["kept.jzm"], "no lock, and nothing beside the file");
    };

    // While an update has the file, neither another update nor an append gets it; once it is freed, the next does.
    let first = update_of(&path, None, null(), Some(r#"{"tables": {"": {"delete": {}}}}"#)).unwrap();
    ok(rows_as(first, c"insert", &some_rows(7, 3)));
    for second in [update_of(&path, None, null(), None), append_to(&path, None, null(), None)] {
        let second = second.unwrap_err();
        assert_eq!(second.0, JAZMIN_IO, "{}", second.1);
        assert!(second.1.contains("Another writer is changing"), "{}", second.1);
    }
    unsafe { jazmin_writer_free(first) };
    same();

    // Rows to upsert with no key columns: refused at the end. The writer takes nothing more, and has given the lock back.
    let writer = update_of(&path, None, null(), None).unwrap();
    ok(rows_as(writer, c"upsert", &some_rows(5, 2)));
    assert_eq!(finish(writer).unwrap_err().0, JAZMIN_VALIDATION);
    let after = (JAZMIN_VALIDATION, "The writer failed earlier, and takes nothing more: free it".to_owned());
    assert_eq!(rows_as(writer, c"insert", &some_rows(7, 1)), after);
    assert_eq!(finish(writer).unwrap_err(), after);
    assert_eq!(store(writer, r#"{"path": "a.txt"}"#, b"x", None), after);
    same();
    let next = update_of(
        &path,
        None,
        null(),
        Some(r#"{"addTables": [{"name": "more", "columns": [{"name": "id", "type": "int"}]}]}"#),
    );
    let next = next.unwrap();
    unsafe { jazmin_writer_free(writer) };

    // What is refused at once, and leaves the update as it was.
    let ids = pieces_of("js-plain.jzm", Some(c"{\"select\":[\"id\"],\"limit\":2}")).concat();
    assert_eq!(
        rows_as(next, c"replace", &some_rows(7, 1)),
        (JAZMIN_VALIDATION, "how is \"insert\" or \"upsert\"".to_owned())
    );
    assert_eq!(
        rows_for(next, c"more", c"upsert", &ids),
        (JAZMIN_VALIDATION, "how is \"insert\" for a table that the update adds".to_owned())
    );
    assert_eq!(
        rows_for(next, c"jzk1-secret", c"insert", &ids),
        (JAZMIN_VALIDATION, "The file has no table of that name, and the update adds none".to_owned())
    );
    assert_eq!(store(next, r#"{"path": 7}"#, b"x", None).0, JAZMIN_VALIDATION);
    ok(rows_for(next, c"more", c"insert", &ids));
    // Damaged Arrow data ends it.
    assert_eq!(
        rows_as(next, c"insert", b"not an Arrow stream"),
        (JAZMIN_FORMAT, "The Arrow data is damaged".to_owned())
    );
    assert_eq!(rows_for(next, c"more", c"insert", &ids), after);
    unsafe { jazmin_writer_free(next) };
    same();

    // Half a message at the end, a file that is not there, and changes the core refuses: each fails at the end.
    let alice = generated(c"accessKey", Some(&generated(c"key", None)));
    let secrets = secrets_of(&[("alice", &alice)]);
    let half = some_rows(7, 2);
    let writer = update_of(&path, None, null(), None).unwrap();
    ok(rows_as(writer, c"insert", &half[..half.len() / 2]));
    assert_eq!(
        finish(writer).unwrap_err(),
        (JAZMIN_VALIDATION, "The Arrow data ends in the middle of a message".to_owned())
    );
    unsafe { jazmin_writer_free(writer) };
    same();
    let writer = update_of(&path, None, null(), None).unwrap();
    ok(store(writer, r#"{"path": "gone.txt"}"#, &[], Some(&folder.file("not-there.txt"))));
    assert_eq!(finish(writer).unwrap_err().0, JAZMIN_IO);
    unsafe { jazmin_writer_free(writer) };
    same();
    for (options, message) in [
        (r#"{"tables": {"no such table": {"delete": {}}}}"#, "The file has no table 'no such table'"),
        (r#"{"removeTables": ["no such table"]}"#, "removeTables: the file has no table 'no such table'"),
        (
            r#"{"tables": {"": {"delete": {"no such column": 1}}}}"#,
            "Invalid filter: unknown column 'no such column'",
        ),
        (r#"{"tables": {"": {"indexes": {"id": ["hash"]}}}}"#, "Column 'id': unknown index kind 'hash'"),
        (
            r#"{"tables": {"": {"masks": {"name": {"lock": "pay"}}}}}"#,
            "The table: masks need a file shared with access keys (spec 7.6.8)",
        ),
        (r#"{"revoke": ["alice"]}"#, "grants and revoke apply only to files shared with access keys"),
    ] {
        let writer = update_of(&path, None, secrets, Some(options)).unwrap();
        assert_eq!(finish(writer).unwrap_err(), (JAZMIN_VALIDATION, message.to_owned()), "{options}");
        unsafe { jazmin_writer_free(writer) };
        same();
    }

    unsafe { jazmin_secrets_free(secrets) };

    // A file that is not there: nothing is made.
    assert_eq!(update_of(&folder.file("none.jzm"), None, null(), None).unwrap_err().0, JAZMIN_IO);
    same();
}

#[test]
fn an_update_is_refused_for_what_is_wrong_with_its_options_and_no_message_repeats_a_value() {
    let folder = Folder::new("update-refused");
    let path = folder.file("kept.jzm");
    plain_file(&path, 3);
    let before = std::fs::read(path.to_str().unwrap()).unwrap();
    for (options, message) in [
        (
            r#"{"table": "jzk1-secret"}"#,
            r#"options_json has no option 'table': the options are tables, addTables, removeTables, renameTables, links, metadata, note, removeFiles, package, addShapes, removeShapes, grants, revoke, locks, removeLocks, codec, level, chunkRows, chunkBytes, compactIndexes"#,
        ),
        (r#"[]"#, r#"options_json is not a JSON object"#),
        (r#"{"tables": ["jzk1-secret"]}"#, r#"tables is not an object of changes by table name"#),
        (r#"{"tables": {"jzk1-secret": "jzk1-secret"}}"#, r#"tables[0] is not a JSON object"#),
        (
            r#"{"tables": {"jzk1-secret": {"insert": []}}}"#,
            r#"tables[0] has no option 'insert': the options are delete, set, where, keyColumns, sortedBy, indexes, columns, masks, unmask"#,
        ),
        (
            r#"{"tables": {"": {"delete": "jzk1-secret"}}}"#,
            r#"tables[0]: delete is not a filter: a JSON object"#,
        ),
        (
            r#"{"tables": {"": {"where": ["jzk1-secret"]}}}"#,
            r#"tables[0]: where is not a filter: a JSON object"#,
        ),
        (
            r#"{"tables": {"": {"set": ["jzk1-secret"]}}}"#,
            r#"tables[0].set is not an object of values by column name"#,
        ),
        (
            r#"{"tables": {"": {"set": {"score": 1}}}}"#,
            "tables[0]: set and where go together: the values to set, and a filter of the rows they are set in ({} for every row)",
        ),
        (
            r#"{"tables": {"": {"where": {}}}}"#,
            "tables[0]: set and where go together: the values to set, and a filter of the rows they are set in ({} for every row)",
        ),
        (
            r#"{"tables": {"": {"keyColumns": "jzk1-secret"}}}"#,
            r#"tables[0].keyColumns is not a list of column names"#,
        ),
        (
            r#"{"tables": {"": {"sortedBy": [{"nocase": true}]}}}"#,
            r#"tables[0].sortedBy[0] needs its column"#,
        ),
        (
            r#"{"tables": {"": {"indexes": {"jzk1-secret": "jzk1-secret"}}}}"#,
            r#"tables[0].indexes[0] is not a list of kinds of index: "sorted", "trigram""#,
        ),
        (
            r#"{"tables": {"": {"columns": [{"name": "extra", "type": "object", "index": "sorted"}]}}}"#,
            r#"tables[0].columns[0].index is not a list of kinds of index: "sorted", "trigram""#,
        ),
        (
            r#"{"tables": {"": {"masks": {"jzk1-secret": {"show": {"last": 2}}}}}}"#,
            r#"tables[0].masks[0] needs its lock: the id of one of locks"#,
        ),
        (
            r#"{"tables": {"": {"masks": ["jzk1-secret"]}}}"#,
            r#"tables[0].masks is not an object of masks by column name"#,
        ),
        (r#"{"tables": {"": {"unmask": [7]}}}"#, r#"tables[0].unmask is not a list of column names"#),
        (r#"{"addTables": [{"name": "jzk1-secret"}]}"#, r#"addTables[0] needs its columns"#),
        (r#"{"addTables": {"name": "jzk1-secret"}}"#, r#"addTables is not a list of tables"#),
        (r#"{"removeTables": "jzk1-secret"}"#, r#"removeTables is not a list of table names"#),
        (r#"{"renameTables": {"jzk1-secret": 7}}"#, r#"renameTables: [0] is not text"#),
        (
            r#"{"renameTables": ["jzk1-secret"]}"#,
            r#"renameTables is not an object of new names by the names the tables have"#,
        ),
        (
            r#"{"links": [{"name": "of", "from": "jzk1-secret"}]}"#,
            r#"Link 'of': from needs { table, columns }"#,
        ),
        (r#"{"metadata": "jzk1-secret"}"#, r#"options_json: metadata is not a JSON object"#),
        (r#"{"removeFiles": ["a", 7]}"#, r#"removeFiles is not a list of stored paths"#),
        (r#"{"package": "jzk1-secret"}"#, r#"package is not a JSON object"#),
        (r#"{"addShapes": [{"name": "jzk1-secret"}]}"#, r#"addShapes[0] needs its name and its shape"#),
        (r#"{"removeShapes": "jzk1-secret"}"#, r#"removeShapes is not a list of names of saved shapes"#),
        (
            r#"{"grants": [{"key": "jzk1-secret"}]}"#,
            r#"grants[0]: key is the name of a secret, and the secrets that were given have none of that name"#,
        ),
        (
            r#"{"revoke": ["jzk1-secret"]}"#,
            r#"revoke: [0] is the name of a secret, and the secrets that were given have none of that name"#,
        ),
        (r#"{"revoke": "jzk1-secret"}"#, r#"revoke is not a list of names of secrets"#),
        (
            r#"{"locks": [{"id": "pay", "online": "jzk1-secret"}]}"#,
            r#"locks[0]: online is not true or false"#,
        ),
        (
            r#"{"locks": [{"id": "pay", "password": "jzk1-secret"}]}"#,
            r#"locks[0]: password is the name of a secret, and the secrets that were given have none of that name"#,
        ),
        (r#"{"removeLocks": [7]}"#, r#"removeLocks is not a list of ids of locks"#),
        (r#"{"codec": "jzk1-secret"}"#, r#"options_json: codec is not "deflate" or "none""#),
        (r#"{"level": 11}"#, r#"options_json: level is not 0 (fastest) to 10 (smallest)"#),
        (r#"{"chunkRows": 0}"#, r#"options_json: chunkRows is not a whole number from 1"#),
        (r#"{"chunkBytes": -1}"#, r#"options_json: chunkBytes is not a whole number from 0"#),
        (r#"{"compactIndexes": "jzk1-secret"}"#, r#"options_json: compactIndexes is not true or false"#),
        // What only the file's table can tell: said when the file is opened, and the lock is given back.
        (
            r#"{"tables": {"": {"set": {"jzk1-secret": 1}, "where": {}}}}"#,
            r#"tables[0].set[0] is for a column the table has not"#,
        ),
        (
            r#"{"tables": {"": {"set": {"id": "jzk1-secret"}, "where": {}}}}"#,
            r#"tables[0].set[0] is not a whole number that an int holds"#,
        ),
        (
            r#"{"tables": {"": {"set": {"joined": "jzk1-secret"}, "where": {}}}}"#,
            r#"tables[0].set[0] is not a date and time as text, such as "2026-03-14T22:00:00.000Z""#,
        ),
    ] {
        let got = update_of(&path, None, null(), Some(options)).unwrap_err();
        assert_eq!(got, (JAZMIN_VALIDATION, message.to_owned()), "{options}");
        assert!(!got.1.contains("jzk1-secret"), "{options}: {}", got.1);
        assert!(std::fs::read(path.to_str().unwrap()).unwrap() == before);
        assert_eq!(folder.names(), ["kept.jzm"], "{options}");
    }
    // New fields for a column the table has not: the core's message, which names the column. The lock is given back.
    let grown = r#"{"tables": {"": {"columns": [{"name": "more", "type": "object", "fields": [{"name": "a", "type": "int"}]}]}}}"#;
    assert_eq!(
        update_of(&path, None, null(), Some(grown)).unwrap_err(),
        (JAZMIN_VALIDATION, "columns: unknown column 'more'".to_owned())
    );
    assert_eq!(folder.names(), ["kept.jzm"]);
}

#[test]
fn a_shared_file_is_updated_by_its_owner_who_grants_revokes_and_changes_locks_and_masks() {
    let folder = Folder::new("update-shared");
    let path = folder.file("staff.jzm");
    let stream = pieces_of("js-plain.jzm", None).concat();
    let owner = generated(c"key", None);
    let [alice, bob, carol] = [(); 3].map(|_| generated(c"accessKey", Some(&owner)));
    let seal = generated(c"fileUnlockToken", None);
    let secrets = secrets_of(&[
        ("alice", &alice),
        ("bob", &bob),
        ("carol", &carol),
        ("names password", c"three blind mice"),
        ("new names password", c"see how they run"),
        ("seal token", &seal),
    ]);
    let options = format!(
        r#"{{{STAFF}, "regroup": true, "access": {{"partitionBy": "country", "grants": [
            {{"key": "alice", "rows": ["ZA"], "columns": ["*"]}},
            {{"key": "bob", "rows": "*", "columns": ["*", "mask.name"]}}]}},
        "locks": [{{"id": "names", "password": "names password", "iterations": 1000}}, {{"id": "seal", "unlockToken": "seal token"}}]}}"#
    );
    let writer = create_with(&path, Some(&owner), secrets, &options).unwrap();
    ok(rows(writer, None, &stream));
    ok(store(writer, r#"{"path": "note.txt", "lock": "seal"}"#, b"for all", None));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    let count = |key: &CStr| {
        opened(&path, key, None)
            .map(|reader| {
                let count = count_of(reader);
                unsafe { jazmin_reader_free(reader) };
                count
            })
            .map_err(|error| error.0)
    };
    assert_eq!(
        (count(&owner), count(&alice), count(&bob), count(&carol)),
        (Ok(500), Ok(80), Ok(500), Err(JAZMIN_KEY))
    );
    // Bob's first name, masked and as it is: with a password for the lock, and what the lock made of that password.
    let bob_sees = |password: &CStr| {
        let reader = opened(&path, &bob, None).unwrap();
        let unlocked = outcome(|error| unsafe { jazmin_unlock(reader, c"names".as_ptr(), password.as_ptr(), null(), error) }).0;
        let one = c"{\"filter\":{\"id\":1}}";
        let name_of = |shape: &CStr| {
            bytes_of(|out, error| unsafe { jazmin_export(reader, null(), shape.as_ptr(), one.as_ptr(), out, error) })
                .map(|b| String::from_utf8(b).unwrap())
                .map_err(|error| error.0)
        };
        let got = (
            unlocked,
            name_of(c"{\"$rows\":\"name_shown\"}"),
            name_of(c"{\"$rows\":\"name\"}"),
            column_names(reader),
        );
        unsafe { jazmin_reader_free(reader) };
        got
    };
    let seen = bob_sees(c"three blind mice");
    assert_eq!(
        (seen.0, seen.1.as_deref(), seen.2.as_deref()),
        (JAZMIN_OK, Ok("[\"••••ith\"]"), Ok("[\"Person 1 Smith\"]"))
    );

    // An access key can't update, and neither can no key. The file's lock is not left by either.
    assert_eq!(update_of(&path, Some(&alice), null(), None).unwrap_err().0, JAZMIN_KEY);
    assert_eq!(update_of(&path, None, null(), None).unwrap_err().0, JAZMIN_KEY);
    assert_eq!(folder.names(), ["staff.jzm"]);

    // The owner takes Alice's key away, grants Carol the rows of NA, gives the lock a new password, shows more of the
    // masked name, and deletes the rows of ZW.
    let options = r#"{"revoke": ["alice"], "grants": [{"key": "carol", "rows": ["NA"], "label": "Carol"}],
        "locks": [{"id": "names", "password": "new names password", "iterations": 1000}, {"id": "seal", "online": true}],
        "tables": {"": {"delete": {"country": "ZW"}, "masks": {"name": {"lock": "names", "show": {"last": 5}}}}}}"#;
    let writer = update_of(&path, Some(&owner), secrets, Some(options)).unwrap();
    let done = finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(done, r#"[{"table":"","rowCount":400,"inserted":0,"updated":0,"deleted":100}]"#);
    assert_eq!(
        (count(&owner), count(&alice), count(&bob), count(&carol)),
        (Ok(400), Err(JAZMIN_KEY), Ok(400), Ok(100)),
        "Alice's key opens nothing of the new version, and Carol's the rows of NA"
    );
    // The old password no longer opens the lock, and the new one does. Bob, who had the name masked, has the new mask.
    let old = bob_sees(c"three blind mice");
    assert_eq!((old.0, old.1.as_deref(), old.2), (JAZMIN_KEY, Ok("[\"••••Smith\"]"), Err(JAZMIN_VALIDATION)));
    let new = bob_sees(c"see how they run");
    assert_eq!(
        (new.0, new.1.as_deref(), new.2.as_deref()),
        (JAZMIN_OK, Ok("[\"••••Smith\"]"), Ok("[\"Person 1 Smith\"]"))
    );

    // The online lock went on with the token it had.
    let reader = opened(&path, &bob, None).unwrap();
    assert_eq!(stored_file(reader, c"note.txt").unwrap_err().0, JAZMIN_FILE_LOCKED);
    ok(outcome(|error| unsafe {
        jazmin_unlock(reader, c"seal".as_ptr(), null(), seal.as_ptr(), error)
    }));
    assert_eq!(stored_file(reader, c"note.txt").unwrap(), b"for all");
    unsafe { jazmin_reader_free(reader) };

    // Then the mask is taken away, and its lock with it: Bob reads the name as it is, with no password. With null
    // for the secrets, as nothing here names one.
    let options = r#"{"tables": {"": {"masks": {"name": null}}}, "removeLocks": ["names", "seal"]}"#;
    let writer = update_of(&path, Some(&owner), null(), Some(options)).unwrap();
    assert_eq!(finish(writer).unwrap(), r#"[{"table":"","rowCount":400,"inserted":0,"updated":0,"deleted":0}]"#);
    unsafe { jazmin_writer_free(writer) };
    let plain = bob_sees(c"see how they run");
    assert_eq!(
        (plain.0, plain.1, plain.2.as_deref()),
        (JAZMIN_VALIDATION, Err(JAZMIN_VALIDATION), Ok("[\"Person 1 Smith\"]"))
    );
    assert_eq!(plain.3, ["id", "name", "country", "score", "balance", "joined", "active", "blob", "extra"]);
    let reader = opened(&path, &bob, None).unwrap();
    // The file that was under the lock that was removed stays, and is read with no token.
    assert_eq!(describe_text(reader, c"locks").unwrap(), "[]");
    assert_eq!(stored_file(reader, c"note.txt").unwrap(), b"for all");
    unsafe { jazmin_reader_free(reader) };

    // "unmask" says the same as a mask of null, and a key to revoke is the name of a secret.
    let again = r#"{"tables": {"": {"masks": {"name": {"lock": "names", "show": {"last": 3}}}}},
        "locks": [{"id": "names", "password": "names password", "iterations": 1000}]}"#;
    let writer = update_of(&path, Some(&owner), secrets, Some(again)).unwrap();
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(bob_sees(c"three blind mice").1.as_deref(), Ok("[\"••••ith\"]"));
    let options = r#"{"tables": {"": {"unmask": ["name"]}}, "revoke": ["carol"]}"#;
    let writer = update_of(&path, Some(&owner), secrets, Some(options)).unwrap();
    unsafe { jazmin_secrets_free(secrets) };
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    let plain = bob_sees(c"three blind mice");
    assert_eq!((plain.1, plain.2.as_deref()), (Err(JAZMIN_VALIDATION), Ok("[\"Person 1 Smith\"]")));
    assert!(!plain.3.contains(&"name_shown".to_owned()), "{:?}", plain.3);
    assert_eq!((count(&bob), count(&carol)), (Ok(400), Err(JAZMIN_KEY)));
    assert_eq!(folder.names(), ["staff.jzm"]);
}

#[test]
fn an_update_gives_a_column_new_fields_and_sets_lists_and_objects_from_json() {
    let folder = Folder::new("update-nested");
    let path = folder.file("nested.jzm");
    let stream = pieces_of("js-nested.jzm", None).concat();
    let writer = create(&path, None, None, &columns_for(&stream)).unwrap();
    ok(rows(writer, None, &stream));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    let first = seen(&path, None, c"{\"$rows\":\"id\",\"$limit\":1}").0.unwrap();
    let id = first.trim_matches(['[', ']']);

    // The head office gets a postal code: a new field, at the end of the object. A value that is set has it; the
    // rows of the file read null in it. Values in lists and objects are given as filters have them.
    let options = format!(
        r#"{{"tables": {{"": {{"columns": [{{"name": "head", "type": "object", "fields": [{{"name": "city", "type": "string"}},
                {{"name": "at", "type": "object", "fields": [{{"name": "lat", "type": "float"}}, {{"name": "lng", "type": "float"}}]}},
                {{"name": "zip", "type": "string"}}]}}],
            "where": {{"id": {id}}}, "set": {{
                "head": {{"city": "Durban", "at": {{"lat": -29.5, "lng": 31.25}}, "zip": "4001"}},
                "staff": [{{"name": "Ayanda", "active": true, "pay": "1.50", "since": "2020-01-02", "photo": "AQ==", "extra": [1],
                    "tags": ["x"], "projects": [{{"code": "p", "hours": "7"}}, null]}}],
                "grid": [[1, null], []]}}}}}}}}"#
    );
    let writer = update_of(&path, None, null(), Some(&options)).unwrap();
    // Rows as the file had them, with no postal code, are still taken.
    ok(rows_as(writer, c"insert", &stream));
    assert_eq!(
        finish(writer).unwrap(),
        r#"[{"table":"","rowCount":300,"inserted":150,"updated":1,"deleted":0}]"#
    );
    unsafe { jazmin_writer_free(writer) };
    let shape = CString::new(format!(
        r#"{{"$filter":{{"id":{id}}},"$rows":{{"h":"head","s":"staff","g":"grid"}},"$limit":1}}"#
    ))
    .unwrap();
    assert_eq!(
        seen(&path, None, &shape).0.unwrap(),
        concat!(
            r#"[{"h":{"city":"Durban","at":{"lat":-29.5,"lng":31.25},"zip":"4001"},"#,
            r#""s":[{"name":"Ayanda","active":true,"score":null,"pay":1.50,"since":"2020-01-02T00:00:00.000Z","photo":"AQ==","extra":[1],"#,
            r#""tags":["x"],"projects":[{"code":"p","hours":7},null]}],"g":[[1,null],[]]}]"#
        )
    );
    assert_eq!(
        seen(
            &path,
            None,
            c"{\"$filter\":{\"head\":{\"match\":{\"at\":{\"match\":{\"lng\":30.875}}}}},\"$rows\":\"head\",\"$limit\":1}"
        )
        .0
        .unwrap(),
        r#"[{"city":"Durban","at":{"lat":-29.25,"lng":30.875},"zip":null}]"#,
        "a row of the file reads null in the new field"
    );
}

#[test]
fn how_a_version_is_written_is_read_from_its_four_options() {
    let (mut codec, mut level, mut chunk_rows, mut chunk_bytes) = (None, None, None, None);
    for (member, value) in [("codec", "\"none\""), ("level", "7"), ("chunkRows", "300"), ("chunkBytes", "4096")] {
        let value = Json::parse(value).unwrap();
        crate::appending::written("options_json", member, &value, (&mut codec, &mut level, &mut chunk_rows, &mut chunk_bytes)).unwrap();
    }
    assert!(matches!(codec, Some(jazmin::Codec::None)));
    assert_eq!((level, chunk_rows, chunk_bytes), (Some(7), Some(300), Some(4096)));
    let deflate = Json::parse("\"deflate\"").unwrap();
    crate::appending::written("options_json", "codec", &deflate, (&mut codec, &mut level, &mut chunk_rows, &mut chunk_bytes)).unwrap();
    assert!(matches!(codec, Some(jazmin::Codec::Deflate)));
}

/// When a file says it was written: "created" and "writtenAt" of `jazmin_describe`.
fn times_of(path: &CStr) -> (String, String) {
    let mut reader = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
    }));
    let file = Json::parse(&describe_text(reader, c"file").unwrap()).unwrap();
    unsafe { jazmin_reader_free(reader) };
    assert!(file.get("modified").is_none(), "an append's time is in writtenAt, as in the other libraries");
    let time = |name: &str| file.get(name).and_then(Json::as_str).unwrap().to_owned();
    (time("created"), time("writtenAt"))
}

#[test]
fn a_file_says_when_it_was_last_written_also_after_an_update() {
    let folder = Folder::new("written-at");
    let path = folder.file("a.jzm");
    plain_file(&path, 5);
    let (created, written) = times_of(&path);
    assert!(created.as_str() > "2026", "{created}");
    assert_eq!(written, created, "with no append, when it was created");

    std::thread::sleep(std::time::Duration::from_millis(5));
    let writer = append_to(&path, None, null(), None).unwrap();
    ok(rows_as(writer, c"insert", &some_rows(5, 2)));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    let (still, appended) = times_of(&path);
    assert_eq!(still, created, "an append leaves the time the file was created");
    assert!(appended > created, "{appended} {created}");

    // An update writes the file again: it was created then, and never appended to.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let writer = update_of(&path, None, null(), Some(r#"{"tables": {"": {"delete": {"id": 1}}}}"#)).unwrap();
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    let (again, updated) = times_of(&path);
    assert_eq!(updated, again);
    assert!(again > appended, "{again} {appended}");
}

fn change_of(reader: *const jazmin_reader, changes: &str, key: Option<&CStr>, password: Option<&CStr>) -> Result<Vec<u8>, (jazmin_status, String)> {
    let changes = CString::new(changes).unwrap();
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    bytes_of(|out, error| unsafe { jazmin_write_changes(reader, changes.as_ptr(), text(key), text(password), out, error) })
}

fn apply(path: &CStr, change: &[u8], key: Option<&CStr>, password: Option<&CStr>, options: Option<&str>) -> Result<String, (jazmin_status, String)> {
    let options = options.map(|options| CString::new(options).unwrap());
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    bytes_of(|out, error| unsafe {
        jazmin_apply_changes(
            path.as_ptr(),
            change.as_ptr(),
            change.len(),
            text(key),
            text(password),
            text(options.as_deref()),
            out,
            error,
        )
    })
    .map(|done| String::from_utf8(done).unwrap())
}

/// js-nested.jzm written again with a password, its document letting `head` and `grid` change by `id`.
fn nested_file(path: &CStr, edit: &str) {
    let stream = pieces_of("js-nested.jzm", None).concat();
    let columns = columns_for(&stream).into_string().unwrap();
    let options = format!(r#"{}, "package": {{"edit": {edit}}}}}"#, columns.trim_end_matches('}'));
    let writer = create(path, None, Some(c"open sesame"), &CString::new(options).unwrap()).unwrap();
    ok(rows(writer, None, &stream));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
}

fn with_password(path: &CStr) -> *mut jazmin_reader {
    let mut reader = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_open_path(path.as_ptr(), null(), c"open sesame".as_ptr(), null(), null(), &mut reader, error)
    }));
    reader
}

#[test]
fn a_change_file_is_made_and_applied_and_what_is_held_is_said_with_its_values() {
    let folder = Folder::new("changes");
    let path = folder.file("nested.jzm");
    nested_file(&path, r#"{"key": ["id"], "columns": ["head", "grid"], "add": true, "delete": true}"#);
    let password = Some(c"open sesame");
    let bytes = || std::fs::read(path.to_str().unwrap()).unwrap();
    let reader = with_password(&path);
    let asked = r#"{"update": [{"id": 1, "head": {"city": "Paarl", "at": {"lat": 1.5, "lng": 2}}}, {"id": 2, "grid": [[7], null]}],
        "add": [{"id": 900, "grid": [[1]]}], "delete": [{"id": 3}]}"#;
    let change = change_of(reader, asked, None, password).unwrap();
    unsafe { jazmin_reader_free(reader) };

    // A dry run says what would be done, and writes nothing; then the owner changes row 1 and deletes row 3.
    let before = bytes();
    let all = r#"{"sender":null,"fileChanged":false,"updated":2,"added":1,"deleted":1,"conflicts":[],"refused":[]}"#;
    assert_eq!(apply(&path, &change, None, password, Some(r#"{"dryRun": true}"#)).unwrap(), all);
    assert!(bytes() == before, "a dry run writes nothing");
    assert_eq!(folder.names(), ["nested.jzm"]);
    let mut writer = null_mut();
    let options = c"{\"tables\": {\"\": {\"where\": {\"id\": 1}, \"set\": {\"head\": {\"city\": \"Knysna\"}}, \"delete\": {\"id\": 3}}}}";
    ok(outcome(|error| unsafe {
        jazmin_update(path.as_ptr(), null(), c"open sesame".as_ptr(), null(), options.as_ptr(), &mut writer, error)
    }));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };

    // Row 1 changed since the sender's copy, and row 3 is gone: both are held, with what the sender saw, wanted and
    // what the file has now. The rest is written. A list and an object are given as an export gives them.
    let head = concat!(
        r#"{"op":"update","key":{"id":1},"kind":"changed","columns":[{"name":"head","before":{"city":null,"at":null},"#,
        r#""wanted":{"city":"Paarl","at":{"lat":1.5,"lng":2}},"now":{"city":"Knysna","at":null}}]}"#
    );
    let gone = r#"{"op":"delete","key":{"id":3},"kind":"missing"}"#;
    assert_eq!(
        apply(&path, &change, None, password, None).unwrap(),
        format!(r#"{{"sender":null,"fileChanged":true,"updated":1,"added":1,"deleted":0,"conflicts":[{head},{gone}],"refused":[]}}"#)
    );
    assert_eq!(folder.names(), ["nested.jzm"], "the lock is given back");
    // Applied again: the added row is there already.
    let again = apply(&path, &change, None, password, None).unwrap();
    assert!(
        again.starts_with(r#"{"sender":null,"fileChanged":true,"updated":0,"added":0,"deleted":0,"conflicts":[{"op":"add","key":{"id":900},"kind":"exists"},"#),
        "{again}"
    );
    assert!(
        again.contains(r#"{"name":"grid","before":[[],[1,null,2],[null]],"wanted":[[7],null],"now":[[7],null]}"#),
        "{again}"
    );
    // Overwriting applies what was held, but for the row that is gone.
    assert_eq!(
        apply(&path, &change, None, password, Some(r#"{"overwrite": true}"#)).unwrap(),
        format!(r#"{{"sender":null,"fileChanged":true,"updated":3,"added":0,"deleted":0,"conflicts":[{gone}],"refused":[]}}"#)
    );
    let reader = with_password(&path);
    assert_eq!(
        exported(
            reader,
            c"{\"$filter\":{\"id\":{\"in\":[1,2,3,900]}},\"$rows\":{\"id\":\"id\",\"h\":\"head\",\"g\":\"grid\"}}"
        )
        .unwrap(),
        concat!(
            r#"[{"id":900,"h":null,"g":[[1]]},{"id":1,"h":{"city":"Paarl","at":{"lat":1.5,"lng":2}},"g":[[],[1,null,1],[null]]},"#,
            r#"{"id":2,"h":{"city":"Durban","at":{"lat":-29.25,"lng":30.875}},"g":[[7],null]}]"#
        )
    );

    // What is wrong with the changes is refused, and no message repeats a value that was given for a column.
    for (asked, message) in [
        ("[]", "changes_json is not a JSON object"),
        ("{", "changes_json is not valid JSON, or repeats a name in one object"),
        (r#"{"remove": []}"#, "changes_json has no option 'remove': the options are update, add, delete"),
        (
            r#"{"update": {}}"#,
            "changes_json: update is not a list of rows, each an object of values by column name",
        ),
        (r#"{"delete": [7]}"#, "changes_json: delete[0] is not an object of values by column name"),
        (
            r#"{"update": [{"id": "secret value"}]}"#,
            "changes_json: update[0].id is not a whole number that an int holds",
        ),
        (
            r#"{"add": [{"id": 901}, {"id": 902, "head": {"town": "secret value"}}]}"#,
            "changes_json: add[1].head has a member that is not a field of the column",
        ),
        (
            r#"{"update": [{"id": 1, "nope": "secret value"}]}"#,
            "Column 'nope' can't be changed through this document",
        ),
        (
            r#"{"update": [{"id": 1, "staff": []}]}"#,
            "Column 'staff' can't be changed through this document",
        ),
        (r#"{"update": [{"grid": []}]}"#, "Changes: a row to update without its key column 'id'"),
        ("{}", "No changes to save"),
    ] {
        assert_eq!(
            change_of(reader, asked, None, password).unwrap_err(),
            (JAZMIN_VALIDATION, message.to_owned()),
            "{asked}"
        );
    }
    // A row is named by its key, which the caller gave.
    assert_eq!(
        change_of(reader, r#"{"add": [{"id": 1}]}"#, None, password).unwrap_err().1,
        "A row with id 1 is already there: change it instead"
    );
    let unsealed = change_of(reader, asked, None, None).unwrap_err();
    assert_eq!(
        unsealed,
        (
            JAZMIN_VALIDATION,
            "Give the key or password the file opens with, to seal its changes with".to_owned()
        )
    );
    let changes = CString::new(asked).unwrap();
    let null_in = |reader: *const jazmin_reader, changes: *const c_char, out: *mut jazmin_buffer| {
        outcome(|error| unsafe { jazmin_write_changes(reader, changes, null(), c"open sesame".as_ptr(), out, error) })
    };
    let mut out = EMPTY;
    assert_eq!(null_in(null(), changes.as_ptr(), &mut out), (JAZMIN_VALIDATION, "reader is NULL".to_owned()));
    assert_eq!(null_in(reader, null(), &mut out), (JAZMIN_VALIDATION, "changes_json is NULL".to_owned()));
    assert_eq!(null_in(reader, changes.as_ptr(), null_mut()), (JAZMIN_VALIDATION, "out is NULL".to_owned()));
    assert!(out.data.is_null() && out.owner.is_null());
    unsafe { jazmin_reader_free(reader) };

    // And with how it is applied: the file is as it was.
    let before = bytes();
    for (options, message) in [
        (r#"{"overwrite": 1}"#, "options_json: overwrite is not true or false"),
        (
            r#"{"dryrun": true}"#,
            "options_json has no option 'dryrun': the options are overwrite, dryRun, keyId, receivedAt",
        ),
        (r#"{"keyId": 5}"#, "options_json: keyId is not text"),
        (r#"{"receivedAt": -1}"#, "options_json: receivedAt is not a whole number from 0"),
        (
            r#"{"receivedAt": 18446744073709551615}"#,
            "options_json: receivedAt is not a time in milliseconds since 1970",
        ),
        ("[]", "options_json is not a JSON object"),
    ] {
        assert_eq!(
            apply(&path, &change, None, password, Some(options)).unwrap_err(),
            (JAZMIN_VALIDATION, message.to_owned())
        );
    }
    assert_eq!(apply(&path, &change, None, None, None).unwrap_err().0, JAZMIN_KEY);
    assert_eq!(apply(&path, &change, None, Some(c"not it"), None).unwrap_err().0, JAZMIN_KEY);
    assert_eq!(apply(&path, b"not a change file", None, password, None).unwrap_err().0, JAZMIN_FORMAT);
    assert_eq!(apply(&path, &change[..change.len() - 9], None, password, None).unwrap_err().0, JAZMIN_FORMAT);
    assert_eq!(apply(&folder.file("none.jzm"), &change, None, password, None).unwrap_err().0, JAZMIN_IO);
    let applying = |path: *const c_char, change: *const u8, len: usize, out: *mut jazmin_buffer| {
        outcome(|error| unsafe { jazmin_apply_changes(path, change, len, null(), c"open sesame".as_ptr(), null(), out, error) })
    };
    assert_eq!(
        applying(null(), change.as_ptr(), change.len(), &mut out),
        (JAZMIN_VALIDATION, "path is NULL".to_owned())
    );
    assert_eq!(applying(path.as_ptr(), null(), 4, &mut out), (JAZMIN_VALIDATION, "change is NULL".to_owned()));
    assert_eq!(
        applying(path.as_ptr(), change.as_ptr(), change.len(), null_mut()),
        (JAZMIN_VALIDATION, "out is NULL".to_owned())
    );
    assert!(bytes() == before, "a change file that is refused changes nothing");
    assert_eq!(folder.names(), ["nested.jzm"]);

    // A file whose document lets nothing change makes no change file.
    let plain = folder.file("plain.jzm");
    plain_file(&plain, 5);
    let mut reader = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_open_path(plain.as_ptr(), null(), null(), null(), null(), &mut reader, error)
    }));
    let refused = change_of(reader, r#"{"delete": [{"id": 1}]}"#, None, None).unwrap_err();
    assert_eq!(
        refused,
        (
            JAZMIN_VALIDATION,
            "This file's document doesn't allow changes (it has no package.edit)".to_owned()
        )
    );
    unsafe { jazmin_reader_free(reader) };
}

#[test]
fn a_shared_files_change_file_is_sealed_for_its_owner_who_learns_the_sender_and_holds_to_the_grant() {
    let folder = Folder::new("changes-shared");
    let path = folder.file("staff.jzm");
    let stream = pieces_of("js-plain.jzm", None).concat();
    let owner = generated(c"key", None);
    let [bob, carol] = [(); 2].map(|_| generated(c"accessKey", Some(&owner)));
    let secrets = secrets_of(&[("bob", &bob), ("carol", &carol)]);
    let columns = STAFF.replace(r#","mask":{"lock":"names","show":{"last":3}}"#, "");
    // Bob's grant ends with 2039, and Carol may change the score only.
    let options = format!(
        r#"{{{columns}, "access": {{"partitionBy": "country", "grants": [
            {{"key": "bob", "rows": "*", "columns": "*", "expires": 2208988800000}},
            {{"key": "carol", "rows": ["NA"], "columns": "*", "edit": {{"columns": ["score"]}}}}]}},
        "package": {{"edit": {{"key": ["id"], "columns": ["score", "active", "balance", "joined", "blob", "extra"], "delete": true}}}}}}"#
    );
    let writer = create_with(&path, Some(&owner), secrets, &options).unwrap();
    ok(rows(writer, None, &stream));
    finish(writer).unwrap();
    unsafe {
        jazmin_writer_free(writer);
        jazmin_secrets_free(secrets);
    }
    let made = |key: &CStr, asked: &str| {
        let reader = opened(&path, key, None).unwrap();
        let change = change_of(reader, asked, None, None);
        unsafe { jazmin_reader_free(reader) };
        change
    };
    // Values are given as filters have them: a decimal and a date as text, bytes as Base64.
    let asked = r#"{"update": [{"id": 1, "score": 9.5, "balance": "12.50", "joined": "2026-03-14T22:00:00Z", "blob": "AQID", "extra": {"a": [1]}}],
        "delete": [{"id": 2}]}"#;
    let change = made(&bob, asked).unwrap();
    let refused = |key: &CStr, asked: &str| made(key, asked).unwrap_err();
    assert_eq!(
        refused(&owner, asked),
        (
            JAZMIN_VALIDATION,
            "A shared file's owner changes it directly (update, append), not with a change file".to_owned()
        )
    );
    let limited = refused(&carol, r#"{"update": [{"id": 1, "active": false}]}"#);
    assert_eq!(limited, (JAZMIN_VALIDATION, "Column 'active' can't be changed with this key".to_owned()));
    made(&carol, r#"{"update": [{"id": 1, "score": 1}]}"#).unwrap();
    assert_eq!(
        refused(&carol, r#"{"update": [{"id": 2, "score": 1}]}"#).0,
        JAZMIN_VALIDATION,
        "a row of BW, which Carol does not see"
    );

    // The owner applies it, and learns who sent it. Only the owner does.
    let dry = |options: &str| apply(&path, &change, Some(&owner), None, Some(options));
    let done = dry(r#"{"dryRun": true}"#).unwrap();
    let sender = Json::parse(&done).unwrap().get("sender").and_then(Json::as_str).unwrap().to_owned();
    assert!(sender.len() == 16 && sender.bytes().all(|byte| byte.is_ascii_hexdigit()), "{sender}");
    let both = format!(r#"{{"sender":"{sender}","fileChanged":false,"updated":1,"added":0,"deleted":1,"conflicts":[],"refused":[]}}"#);
    assert_eq!(done, both);
    assert_eq!(
        apply(&path, &change, Some(&bob), None, None).unwrap_err(),
        (JAZMIN_VALIDATION, "A shared file's changes are applied with its owner key".to_owned())
    );
    // The sender may be named, and a change file that arrives after the sender's grant has ended is not taken.
    assert_eq!(dry(&format!(r#"{{"dryRun": true, "keyId": "{sender}"}}"#)).unwrap(), both);
    assert_eq!(
        dry(r#"{"dryRun": true, "keyId": "0000000000000000"}"#).unwrap_err(),
        (
            JAZMIN_VALIDATION,
            "Key 0000000000000000 has no grant in this file: unknown or revoked".to_owned()
        )
    );
    assert_eq!(dry(r#"{"dryRun": true, "receivedAt": 2208988800000}"#).unwrap(), both);
    let late = dry(r#"{"dryRun": true, "receivedAt": 2208988800001}"#).unwrap_err();
    assert_eq!(late.0, JAZMIN_VALIDATION);
    assert!(late.1.ends_with("after the key's access expired at 2040-01-01T00:00:00.000Z"), "{}", late.1);

    // The owner sets row 1 meanwhile: each value is given as an export to JSON gives it.
    let set = r#"{"tables": {"": {"where": {"id": 1}, "set": {"score": 1.25, "balance": "99999999999999999999.01",
        "joined": "2020-01-01T00:00:00Z", "blob": "/w==", "extra": [null]}}}}"#;
    let writer = update_of(&path, Some(&owner), null(), Some(set)).unwrap();
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(
        apply(&path, &change, Some(&owner), None, None).unwrap(),
        format!(
            concat!(
                r#"{{"sender":"{}","fileChanged":true,"updated":0,"added":0,"deleted":1,"conflicts":[{{"op":"update","key":{{"id":1}},"kind":"changed","#,
                r#""columns":[{{"name":"score","before":-39.75,"wanted":9.5,"now":1.25}},"#,
                r#"{{"name":"balance","before":1.01,"wanted":12.50,"now":99999999999999999999.01}},"#,
                r#"{{"name":"joined","before":"2015-01-01T07:00:00.000Z","wanted":"2026-03-14T22:00:00.000Z","now":"2020-01-01T00:00:00.000Z"}},"#,
                r#"{{"name":"blob","before":"AQAH","wanted":"AQID","now":"/w=="}},"#,
                r#"{{"name":"extra","before":{{"i":1,"tags":["x",false]}},"wanted":{{"a":[1]}},"now":[null]}}]}}],"refused":[]}}"#
            ),
            sender
        )
    );
    assert_eq!(folder.names(), ["staff.jzm"]);

    // Bob asks for two changes that the document allows; then the owner lets only the score change. The change that
    // is no longer allowed is refused, with the reason, and the one to the score is applied.
    let change = made(&bob, r#"{"update": [{"id": 3, "active": false}, {"id": 4, "score": 2.5}]}"#).unwrap();
    let narrowed = r#"{"package": {"edit": {"key": ["id"], "columns": ["score"]}}}"#;
    let writer = update_of(&path, Some(&owner), null(), Some(narrowed)).unwrap();
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(
        apply(&path, &change, Some(&owner), None, None).unwrap(),
        format!(
            r#"{{"sender":"{sender}","fileChanged":true,"updated":1,"added":0,"deleted":0,"conflicts":[],"refused":[{{"op":"update","key":{{"id":3}},"reason":"column 'active' can't be changed by this sender"}}]}}"#
        )
    );
}

fn csv_columns(data: Option<&[u8]>, from: Option<&CStr>, options: Option<&CStr>) -> Result<String, (jazmin_status, String)> {
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    let (at, len) = data.map_or((null(), 0), |data| (data.as_ptr(), data.len()));
    bytes_of(|out, error| unsafe { jazmin_csv_columns(at, len, text(from), text(options), out, error) }).map(|b| String::from_utf8(b).unwrap())
}

/// A piece of CSV text for a writer; `None` ends the text.
fn csv(writer: *mut jazmin_writer, table: Option<&CStr>, how: &CStr, data: Option<&[u8]>, options: Option<&CStr>) -> (jazmin_status, String) {
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    let (at, len) = data.map_or((null(), 0), |data| (data.as_ptr(), data.len()));
    outcome(|error| unsafe { jazmin_writer_csv(writer, text(table), how.as_ptr(), at, len, text(options), error) })
}

/// The pieces of the CSV of a table's rows.
fn csv_pieces(
    reader: *const jazmin_reader,
    table: Option<&CStr>,
    query: Option<&CStr>,
    options: Option<&CStr>,
) -> Result<Vec<String>, (jazmin_status, String)> {
    let mut stream = null_mut();
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    let got = outcome(|error| unsafe { jazmin_export_csv(reader, text(table), text(query), text(options), &mut stream, error) });
    if got.0 != JAZMIN_OK {
        assert!(stream.is_null());
        return Err(got);
    }
    let mut pieces = Vec::new();
    loop {
        let piece = bytes_of(|out, error| unsafe { jazmin_stream_next(stream, out, error) }).unwrap();
        if piece.is_empty() {
            // And nothing after the end, however often it is asked.
            assert!(bytes_of(|out, error| unsafe { jazmin_stream_next(stream, out, error) }).unwrap().is_empty());
            unsafe { jazmin_stream_free(stream) };
            return Ok(pieces);
        }
        pieces.push(String::from_utf8(piece).unwrap());
    }
}

/// The CSV of a file's first table, as written with `options`.
fn csv_of(path: &CStr, options: Option<&CStr>) -> String {
    let mut reader = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
    }));
    let text = csv_pieces(reader, None, None, options).unwrap().concat();
    unsafe { jazmin_reader_free(reader) };
    text
}

#[test]
fn the_columns_of_csv_text_are_worked_out_from_memory_or_from_a_file_on_disk() {
    let folder = Folder::new("csv-columns");
    let text = "id;name;score;active;\r\n1;Ann;2.5;true;x\r\n2;;-3;FALSE;\r\n";
    let columns = csv_columns(Some(text.as_bytes()), None, Some(c"{\"delimiter\":\";\"}")).unwrap();
    assert_eq!(
        columns,
        "[{\"name\":\"id\",\"type\":\"int\",\"nullable\":false},{\"name\":\"name\",\"type\":\"string\",\"nullable\":true},\
         {\"name\":\"score\",\"type\":\"float\",\"nullable\":false},{\"name\":\"active\",\"type\":\"bool\",\"nullable\":false},\
         {\"name\":\"column5\",\"type\":\"string\",\"nullable\":true}]"
    );
    // The same from a file on disk, which is read a block at a time.
    let path = folder.file("in.csv");
    std::fs::write(path.to_str().unwrap(), text).unwrap();
    assert_eq!(csv_columns(None, Some(&path), Some(c"{\"delimiter\":\";\"}")).unwrap(), columns);
    // Without inference every column is text; with a comma the header is one column.
    let all_text = csv_columns(Some(text.as_bytes()), None, Some(c"{\"delimiter\":\";\",\"inferTypes\":false}")).unwrap();
    assert_eq!(all_text.matches("\"type\":\"string\"").count(), 5, "{all_text}");
    let one = csv_columns(Some(b"a;b\n1;2\n"), None, None).unwrap();
    assert_eq!(one, "[{\"name\":\"a;b\",\"type\":\"string\",\"nullable\":false}]");
    // What is wrong.
    let refused = |data: Option<&[u8]>, from: Option<&CStr>, options: Option<&CStr>| csv_columns(data, from, options).unwrap_err();
    assert_eq!(refused(None, None, None), (JAZMIN_VALIDATION, "CSV has no header row".to_owned()));
    assert_eq!(refused(Some(b""), None, None), (JAZMIN_VALIDATION, "CSV has no header row".to_owned()));
    assert_eq!(
        refused(Some(b"a\n"), Some(&path), None),
        (JAZMIN_VALIDATION, "Give the CSV text (data and len) or from_path, not both".to_owned())
    );
    assert_eq!(refused(None, Some(&folder.file("none.csv")), None).0, JAZMIN_IO);
    assert_eq!(
        refused(Some(b"a\n1,2\n"), None, None),
        (JAZMIN_VALIDATION, "CSV line 2 has more fields than the header".to_owned())
    );
    assert_eq!(refused(Some(b"\xff\n1\n"), None, None), (JAZMIN_VALIDATION, "CSV is not UTF-8 text".to_owned()));
    // Every field is looked at, not the header's alone: from bytes and from a file.
    assert_eq!(
        refused(Some(b"a,b\n1,x\n2,\xff\n"), None, None),
        (JAZMIN_VALIDATION, "CSV is not UTF-8 text".to_owned())
    );
    let other = folder.file("latin1.csv");
    std::fs::write(other.to_str().unwrap(), b"name\nZo\xeb\n").unwrap();
    assert_eq!(refused(None, Some(&other), None), (JAZMIN_VALIDATION, "CSV is not UTF-8 text".to_owned()));
    for (options, message) in [
        (
            c"{\"delimeter\":\";\"}",
            "options_json has no option 'delimeter': the options are delimiter, inferTypes",
        ),
        (c"{\"delimiter\":\"\"}", "options_json: delimiter is not one character"),
        (c"{\"delimiter\":\";;\"}", "options_json: delimiter is not one character"),
        (c"{\"delimiter\":1}", "options_json: delimiter is not one character"),
        (c"{\"delimiter\":\"\\\"\"}", "The CSV delimiter can't be a quote or a line end"),
        (c"{\"delimiter\":\"\\n\"}", "The CSV delimiter can't be a quote or a line end"),
        (c"{\"inferTypes\":\"no\"}", "options_json: inferTypes is not true or false"),
        (c"[]", "options_json is not a JSON object"),
    ] {
        assert_eq!(
            refused(Some(b"a\n1\n"), None, Some(options)),
            (JAZMIN_VALIDATION, message.to_owned()),
            "{options:?}"
        );
    }
    let no_out = outcome(|error| unsafe { jazmin_csv_columns(text.as_ptr(), text.len(), null(), null(), null_mut(), error) });
    assert_eq!(no_out, (JAZMIN_VALIDATION, "out is NULL".to_owned()));
}

#[test]
fn a_tables_rows_are_given_as_csv_a_piece_at_a_time() {
    let reader = open_with("js-plain.jzm", None, None).unwrap();
    let pieces = csv_pieces(reader, None, None, None).unwrap();
    let whole = pieces.concat();
    assert!(whole.starts_with(
        "id,name,country,score,balance,joined,active,blob,extra\r\n0,,,,,,,,\r\n1,Person 1 Smith,NA,-39.75,1.01,2015-01-01T07:00:00.000Z,false,AQAH,"
    ));
    assert_eq!(whole.matches("\r\n").count(), 1 + count_of(reader) as usize);
    assert!(pieces.iter().all(|piece| piece.ends_with("\r\n")), "a piece is whole records");
    // A query's rows and columns, another delimiter and another line end.
    let some = csv_pieces(
        reader,
        None,
        Some(c"{\"filter\":{\"country\":\"NA\"},\"select\":[\"id\",\"name\"],\"limit\":2}"),
        Some(c"{\"delimiter\":\";\",\"newline\":\"\\n\"}"),
    );
    assert_eq!(some.unwrap().concat(), "id;name\n1;Person 1 Smith\n6;Person 6 Ndlovu\n");
    let none = csv_pieces(reader, None, Some(c"{\"limit\":0,\"select\":[\"id\"]}"), None).unwrap();
    assert_eq!(none, ["id\r\n"]);
    // What is wrong is said when the rows are asked for: no stream is given.
    for (query, options, message) in [
        (
            None,
            Some(c"{\"newline\":\"|\"}"),
            "options_json: newline is not \"\\r\\n\", \"\\n\" or \"\\r\"",
        ),
        (None, Some(c"{\"delimiter\":\"ab\"}"), "options_json: delimiter is not one character"),
        (None, Some(c"{\"delimiter\":\"\\r\"}"), "The CSV delimiter can't be a quote or a line end"),
        (
            None,
            Some(c"{\"masked\":\"some\"}"),
            "options_json: masked is not \"merge\" (each masked column as one column) or \"raw\" (as stored)",
        ),
        (
            None,
            Some(c"{\"reveal\":\"all\"}"),
            "options_json: reveal is not true, false or a list of column names",
        ),
        (
            None,
            Some(c"{\"masked\":\"raw\",\"reveal\":true}"),
            "options_json: reveal is for \"masked\": \"merge\"",
        ),
        (
            None,
            Some(c"{\"pretty\":true}"),
            "options_json has no option 'pretty': the options are delimiter, newline, masked, reveal",
        ),
        (Some(c"{\"select\":[\"nothing\"]}"), None, "Unknown column 'nothing'"),
    ] {
        let refused = csv_pieces(reader, None, query, options).unwrap_err();
        assert_eq!((refused.0, refused.1.as_str()), (JAZMIN_VALIDATION, message), "{query:?} {options:?}");
    }
    let no_table = csv_pieces(reader, Some(c"nothing"), None, None).unwrap_err();
    assert_eq!(no_table.0, JAZMIN_VALIDATION, "{no_table:?}");
    let no_out = outcome(|error| unsafe { jazmin_export_csv(reader, null(), null(), null(), null_mut(), error) });
    assert_eq!(no_out, (JAZMIN_VALIDATION, "out is NULL".to_owned()));
    let no_reader = outcome(|error| unsafe { jazmin_export_csv(null(), null(), null(), null(), &mut null_mut(), error) });
    assert_eq!(no_reader, (JAZMIN_VALIDATION, "reader is NULL".to_owned()));
    // The stream lives on after its reader, as one of Arrow does.
    let mut stream = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_export_csv(reader, null(), null(), null(), &mut stream, error)
    }));
    unsafe { jazmin_reader_free(reader) };
    assert_eq!(String::from_utf8(drain(stream)).unwrap(), whole);
}

#[test]
fn a_masked_column_is_one_column_in_csv_unless_the_columns_are_asked_for_as_stored() {
    let folder = Folder::new("csv-masked");
    let (path, alice) = cards(&folder);
    let reader = opened(&path, &alice, None).unwrap();
    let text = |options: Option<&CStr>| csv_pieces(reader, None, None, options).unwrap().concat();
    // The lock is shut: one column, with what the mask shows.
    let shut = text(None);
    assert_eq!(shut, "id,card\r\n1,••••1111\r\n2,••••5559\r\n");
    assert!(!text(Some(c"{\"masked\":\"raw\"}")).contains("4111111111111111"));
    // The lock is opened: the values, unless they are asked not to be revealed, all or by name.
    ok(outcome(|error| unsafe {
        jazmin_unlock(reader, c"cards".as_ptr(), c"open sesame".as_ptr(), null(), error)
    }));
    assert_eq!(text(None), "id,card\r\n1,4111111111111111\r\n2,5500005555555559\r\n");
    assert_eq!(text(Some(c"{\"reveal\":true}")), text(None));
    assert_eq!(text(Some(c"{\"reveal\":false}")), shut);
    assert_eq!(text(Some(c"{\"reveal\":[]}")), shut);
    assert_eq!(text(Some(c"{\"masked\":\"merge\",\"reveal\":[\"card\"]}")), text(None));
    // As stored: the columns the file has, which are more than the one, as jazmin_query gives them.
    let raw = text(Some(c"{\"masked\":\"raw\"}"));
    let stored = column_names(reader);
    assert_eq!(raw.lines().next().unwrap().split(',').collect::<Vec<_>>(), stored);
    assert!(stored.len() > 2, "{stored:?}");
    unsafe { jazmin_reader_free(reader) };
}

/// A shared file of two cards, the card masked (its last four characters show) until the lock "cards" is opened
/// with "open sesame": its path, and the access key that was granted the masked column.
fn cards(folder: &Folder) -> (CString, CString) {
    let path = folder.file("masked.jzm");
    let owner = generated(c"key", None);
    let alice = generated(c"accessKey", Some(&owner));
    let secrets = secrets_of(&[("alice", &alice), ("lock", c"open sesame")]);
    let options = r#"{"columns": [{"name": "id", "type": "int"},
            {"name": "card", "type": "string", "mask": {"lock": "cards", "show": {"last": 4}}}],
        "access": {"grants": [{"key": "alice", "rows": "*", "columns": ["*", "mask.card"]}]},
        "locks": [{"id": "cards", "password": "lock", "iterations": 1000}]}"#;
    let writer = create_with(&path, Some(&owner), secrets, options).unwrap();
    unsafe { jazmin_secrets_free(secrets) };
    ok(csv(writer, None, c"insert", Some(b"id,card\n1,4111111111111111\n2,5500005555555559\n"), None));
    ok(csv(writer, None, c"insert", None, None));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    (path, alice)
}

/// With "masked": "merge" in the query a masked column is one column of the Arrow stream, as it is in CSV; without
/// it the stream is what it was, the columns as the file stores them.
#[test]
fn a_masked_column_is_one_column_of_an_arrow_stream_when_the_query_asks_for_it() {
    let folder = Folder::new("arrow-masked");
    let (path, alice) = cards(&folder);
    let reader = opened(&path, &alice, None).unwrap();
    let stream = |query: Option<&CStr>| drain(query_of(reader, None, query).unwrap());
    // The stream's columns, as jazmin_arrow_columns reads them from its schema: name and type.
    let columns = |stream: &[u8]| {
        let columns = bytes_of(|out, error| unsafe { jazmin_arrow_columns(stream.as_ptr(), stream.len(), out, error) }).unwrap();
        let columns = Json::parse(std::str::from_utf8(&columns).unwrap()).unwrap();
        let text = |column: &Json, name: &str| column.get(name).and_then(Json::as_str).unwrap().to_owned();
        let all = columns.as_array().unwrap().iter();
        all.map(|column| format!("{}:{}", text(column, "name"), text(column, "type")))
            .collect::<Vec<_>>()
    };
    let has = |stream: &[u8], text: &str| stream.windows(text.len()).any(|part| part == text.as_bytes());
    let (first, second) = ("4111111111111111", "5500005555555559");

    // Nothing asked, or "raw": the columns as stored, byte for byte what the stream was before.
    let stored = stream(None);
    assert!(stream(Some(c"{\"masked\":\"raw\"}")) == stored);
    assert_eq!(columns(&stored), ["id:int", "card_shown:string"]);
    // The lock is shut: one column, with what the mask shows, and never the value.
    let shut = stream(Some(c"{\"masked\":\"merge\"}"));
    assert_eq!(columns(&shut), ["id:int", "card:string"]);
    assert!(has(&shut, "••••1111") && has(&shut, "••••5559") && !has(&shut, first) && !has(&shut, second));
    assert!(
        stream(Some(c"{\"masked\":\"merge\",\"reveal\":true}")) == shut,
        "a column whose lock is shut is not revealed"
    );
    // select names the view's columns, in the order asked; the filter names the columns as the file stores them.
    let picked = stream(Some(
        c"{\"masked\":\"merge\",\"select\":[\"card\",\"id\"],\"filter\":{\"card_shown\":\"••••5559\"}}",
    ));
    assert_eq!(columns(&picked), ["card:string", "id:int"]);
    assert!(has(&picked, "••••5559") && !has(&picked, "••••1111"));
    // What the view does not have is refused, and so is what is wrong with how it is asked.
    for (query, message) in [
        (c"{\"masked\":\"merge\",\"select\":[\"card_shown\"]}", "Unknown column 'card_shown'"),
        (c"{\"masked\":\"merge\",\"select\":[\"nothing\"]}", "Unknown column 'nothing'"),
        (c"{\"reveal\":true}", "query_json: reveal is for \"masked\": \"merge\""),
        (c"{\"masked\":\"raw\",\"reveal\":false}", "query_json: reveal is for \"masked\": \"merge\""),
        (
            c"{\"masked\":\"one\"}",
            "query_json: masked is not \"merge\" (each masked column as one column) or \"raw\" (as stored)",
        ),
        (
            c"{\"masked\":true}",
            "query_json: masked is not \"merge\" (each masked column as one column) or \"raw\" (as stored)",
        ),
        (
            c"{\"masked\":\"merge\",\"reveal\":\"card\"}",
            "query_json: reveal is not true, false or a list of column names",
        ),
        (
            c"{\"masked\":\"merge\",\"reveal\":[1]}",
            "query_json: reveal is not true, false or a list of column names",
        ),
    ] {
        assert_eq!(
            query_of(reader, None, Some(query)).unwrap_err(),
            (JAZMIN_VALIDATION, message.to_owned()),
            "{query:?}"
        );
    }
    // In jazmin_export_csv they are options, not part of the query.
    let (status, message) = csv_pieces(reader, None, Some(c"{\"masked\":\"merge\"}"), None).unwrap_err();
    assert_eq!(status, JAZMIN_VALIDATION);
    assert_eq!(
        message,
        "query_json has no option 'masked': the options are filter, select, offset, limit, reverse"
    );

    // The lock is opened: the values, with the column's own type, unless they are asked not to be revealed.
    ok(outcome(|error| unsafe {
        jazmin_unlock(reader, c"cards".as_ptr(), c"open sesame".as_ptr(), null(), error)
    }));
    let open = stream(Some(c"{\"masked\":\"merge\"}"));
    assert_eq!(columns(&open), ["id:int", "card:string"]);
    assert!(has(&open, first) && has(&open, second) && !has(&open, "••••"));
    assert!(stream(Some(c"{\"masked\":\"merge\",\"reveal\":[\"card\"]}")) == open);
    for hidden in [c"{\"masked\":\"merge\",\"reveal\":false}", c"{\"masked\":\"merge\",\"reveal\":[]}"] {
        assert!(stream(Some(hidden)) == shut, "{hidden:?}");
    }
    // As stored there are more columns now, the masked column itself among them.
    assert!(columns(&stream(None)).len() > 2);
    unsafe { jazmin_reader_free(reader) };
}

#[test]
fn a_file_is_written_from_csv_text_however_it_is_cut_and_gives_that_text_back() {
    let folder = Folder::new("csv-cut");
    let reader = open_with("js-plain.jzm", None, None).unwrap();
    let whole = csv_pieces(reader, None, None, None).unwrap().concat();
    // The table's own columns: each value is read as its column's type, and written as it was.
    let described = Json::parse(&describe_text(reader, c"file").unwrap()).unwrap();
    let columns = described.get("tables").and_then(Json::as_array).unwrap()[0].get("columns").unwrap().to_string();
    unsafe { jazmin_reader_free(reader) };
    let options = CString::new(format!("{{\"columns\":{columns}}}")).unwrap();
    for cut in [1, 2, 3, 7, 4096, 70_000, usize::MAX] {
        let path = folder.file(&format!("cut-{cut}.jzm"));
        let writer = create(&path, None, None, &options).unwrap();
        for piece in whole.as_bytes().chunks(cut.min(whole.len())) {
            ok(csv(writer, None, c"insert", Some(piece), None));
        }
        // A piece of no bytes is nothing, and does not end the text.
        ok(csv(writer, None, c"insert", Some(b""), None));
        ok(csv(writer, None, c"insert", None, None));
        let done = finish(writer).unwrap();
        unsafe { jazmin_writer_free(writer) };
        assert!(done.contains("\"rowCount\":500"), "{done}");
        assert_eq!(csv_of(&path, None), whole, "cut at {cut}");
    }
    // Two texts one after another, each with its own header: its columns in any order, and one left out is null. The
    // last record needs no line end. A text of another delimiter says so with every piece.
    let path = folder.file("two.jzm");
    let writer = create(
        &path,
        None,
        None,
        c"{\"columns\":[{\"name\":\"id\",\"type\":\"int\"},{\"name\":\"name\",\"type\":\"string\",\"nullable\":true}]}",
    )
    .unwrap();
    ok(csv(writer, None, c"insert", Some(b"id,name\n1,Ann\n2,\"B"), None));
    ok(csv(writer, None, c"insert", Some(b"ob\"\n3,"), None));
    ok(csv(writer, None, c"insert", None, None));
    ok(csv(writer, None, c"insert", Some(b"name;id\r\nDee;4\r\n"), Some(c"{\"delimiter\":\";\"}")));
    ok(csv(writer, None, c"insert", Some(b";5"), Some(c"{\"delimiter\":\";\"}")));
    ok(csv(writer, None, c"insert", None, Some(c"{\"delimiter\":\";\"}")));
    ok(csv(writer, None, c"insert", Some(b"id\n6"), None));
    ok(csv(writer, None, c"insert", None, None));
    // Arrow rows follow CSV text that has ended, and CSV text an Arrow stream that has.
    let arrow = pieces_of("js-plain.jzm", Some(c"{\"select\":[\"id\",\"name\"],\"filter\":{\"id\":7}}")).concat();
    ok(rows(writer, None, &arrow));
    ok(csv(writer, None, c"insert", Some(b"id,name\n8,Hal\n"), None));
    ok(csv(writer, None, c"insert", None, None));
    // A piece of no bytes begins no text: there is none to end before the file is finished.
    ok(csv(writer, None, c"insert", Some(b""), None));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(
        csv_of(&path, Some(c"{\"newline\":\"\\n\"}")),
        "id,name\n1,Ann\n2,Bob\n3,\n4,Dee\n5,\n6,\n7,Person 7 Zoë 👋\n8,Hal\n"
    );
}

#[test]
fn csv_text_that_is_wrong_or_not_ended_is_refused_and_the_writer_takes_nothing_more() {
    let folder = Folder::new("csv-refused");
    let path = folder.file("out.jzm");
    let options = c"{\"columns\":[{\"name\":\"id\",\"type\":\"int\"},{\"name\":\"name\",\"type\":\"string\",\"nullable\":true}]}";
    let refused = |steps: &dyn Fn(*mut jazmin_writer) -> (jazmin_status, String), message: &str| {
        let writer = create(&path, None, None, options).unwrap();
        let got = steps(writer);
        assert_eq!((got.0, got.1.as_str()), (JAZMIN_VALIDATION, message));
        // After it the writer takes nothing more, and nothing is left of the file.
        let after = csv(writer, None, c"insert", Some(b"id\n1\n"), None);
        assert_eq!(after.1, "The writer failed earlier, and takes nothing more: free it");
        assert_eq!(finish(writer).unwrap_err().1, "The writer failed earlier, and takes nothing more: free it");
        unsafe { jazmin_writer_free(writer) };
        assert_eq!(folder.names(), Vec::<String>::new());
    };
    const NOT_ENDED: &str = "The CSV text was not ended: after its last piece, call jazmin_writer_csv with data NULL";
    // A value that is not of its column's type, with its line; a column the table has not.
    refused(
        &|writer| csv(writer, None, c"insert", Some(b"id,name\n1,Ann\nx,Bob\n3,Cy\n"), None),
        "CSV line 3, column 'id': not a whole number that an int holds",
    );
    refused(
        &|writer| csv(writer, None, c"insert", Some(b"id,other\n1,Ann\n"), None),
        "CSV column 'other' is not one of the columns given",
    );
    // A header that names a column twice: one of the two values would be lost without a word.
    refused(
        &|writer| csv(writer, None, c"insert", Some(b"id,name,id\n1,Ann,2\n"), None),
        "CSV column 'id' is in the header more than once",
    );
    refused(
        &|writer| csv(writer, None, c"insert", Some(b"id,name\n1,Ann,9\n2,\n"), None),
        "CSV line 2 has more fields than the header",
    );
    refused(
        &|writer| csv(writer, None, c"insert", Some(b"id,name\n1,\xff\n2,x\n"), None),
        "CSV is not UTF-8 text",
    );
    // Text that ends inside quotes, and text with no header, are refused at its end.
    refused(
        &|writer| {
            ok(csv(writer, None, c"insert", Some(b"id,name\n1,\"Ann\n"), None));
            csv(writer, None, c"insert", None, None)
        },
        "CSV ends inside a quoted field",
    );
    refused(
        &|writer| {
            ok(csv(writer, None, c"insert", Some(b"\xef\xbb\xbf"), None));
            csv(writer, None, c"insert", None, None)
        },
        "CSV has no header row",
    );
    // So is text with nothing in it at all, which is what an end with no piece before it says: also after a text
    // that has ended, and after pieces of no bytes.
    refused(&|writer| csv(writer, None, c"insert", None, None), "CSV has no header row");
    refused(
        &|writer| {
            ok(csv(writer, None, c"insert", Some(b"id\n1\n"), None));
            ok(csv(writer, None, c"insert", None, None));
            ok(csv(writer, None, c"insert", Some(b""), None));
            csv(writer, None, c"insert", None, None)
        },
        "CSV has no header row",
    );
    // Text that was not ended: the file is not finished with it, and Arrow rows do not follow it.
    refused(
        &|writer| {
            ok(csv(writer, None, c"insert", Some(b"id,name\n1,Ann\n"), None));
            let got = bytes_of(|out, error| unsafe { jazmin_writer_finish(writer, out, error) });
            got.unwrap_err()
        },
        NOT_ENDED,
    );
    let arrow = pieces_of("js-plain.jzm", Some(c"{\"select\":[\"id\",\"name\"],\"limit\":1}")).concat();
    refused(
        &|writer| {
            ok(csv(writer, None, c"insert", Some(b"id,name\n1,Ann\n"), None));
            rows(writer, None, &arrow)
        },
        NOT_ENDED,
    );
    // And CSV text does not start in the middle of an Arrow message.
    refused(
        &|writer| {
            ok(rows(writer, None, &arrow[..arrow.len() / 2]));
            csv(writer, None, c"insert", Some(b"id\n1\n"), None)
        },
        "The Arrow data ends in the middle of a message",
    );
    // The delimiter is one for the whole text.
    refused(
        &|writer| {
            ok(csv(writer, None, c"insert", Some(b"id;name\n1;Ann\n"), Some(c"{\"delimiter\":\";\"}")));
            csv(writer, None, c"insert", Some(b"2;Bob\n"), None)
        },
        "options_json: the delimiter is the same for every piece of a CSV text",
    );
    // What is wrong with a call is said, and the writer goes on: nothing was taken.
    let writer = create(&path, None, None, options).unwrap();
    for (how, data, text, message) in [
        (
            c"insert",
            Some(&b"id\n1\n"[..]),
            Some(c"{\"delimiter\":\"\"}"),
            "options_json: delimiter is not one character",
        ),
        (
            c"insert",
            Some(&b"id\n1\n"[..]),
            Some(c"{\"inferTypes\":false}"),
            "options_json has no option 'inferTypes': the options are delimiter",
        ),
        (c"insert", None, Some(c"{\"x\":1}"), "options_json has no option 'x': the options are delimiter"),
        (c"upsert", None, None, "how is \"insert\" for a new file"),
        (c"upsert", Some(&b"id\n1\n"[..]), None, "how is \"insert\" for a new file"),
    ] {
        let got = csv(writer, None, how, data, text);
        assert_eq!((got.0, got.1.as_str()), (JAZMIN_VALIDATION, message));
    }
    let no_table = csv(writer, Some(c"nothing"), c"insert", Some(b"id\n1\n"), None);
    assert_eq!(no_table.1, "The file has no table 'nothing'");
    let null_len = outcome(|error| unsafe { jazmin_writer_csv(writer, null(), c"insert".as_ptr(), null(), 3, null(), error) });
    assert_eq!(null_len, (JAZMIN_VALIDATION, "data is NULL, which ends the text: len is then 0".to_owned()));
    let no_how = outcome(|error| unsafe { jazmin_writer_csv(writer, null(), null(), b"id\n".as_ptr(), 3, null(), error) });
    assert_eq!(no_how, (JAZMIN_VALIDATION, "how is NULL".to_owned()));
    ok(csv(writer, None, c"insert", Some(b"id\n1\n"), None));
    ok(csv(writer, None, c"insert", None, None));
    assert!(finish(writer).unwrap().contains("\"rowCount\":1"));
    unsafe { jazmin_writer_free(writer) };
    let no_writer = outcome(|error| unsafe { jazmin_writer_csv(null_mut(), null(), c"insert".as_ptr(), null(), 0, null(), error) });
    assert_eq!(no_writer, (JAZMIN_VALIDATION, "writer is NULL".to_owned()));
}

#[test]
fn csv_rows_are_appended_upserted_and_given_to_the_tables_of_a_file_and_of_an_update() {
    let folder = Folder::new("csv-append");
    let path = folder.file("people.jzm");
    plain_file(&path, 5);
    let before = ids_of(&path, None);
    // An append: rows to insert and rows to upsert are two texts, and pieces of the one come between pieces of the other.
    let writer = append_to(&path, None, null(), Some("{\"keyColumns\":[\"id\"]}")).unwrap();
    ok(csv(writer, None, c"insert", Some(b"id,name\n100,New "), None));
    ok(csv(writer, None, c"upsert", Some(b"name,id\nChanged,1\n"), None));
    ok(csv(writer, None, c"insert", Some(b"One\n"), None));
    ok(csv(writer, None, c"upsert", None, None));
    ok(csv(writer, None, c"insert", None, None));
    let done = finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert!(done.contains("\"inserted\":1,\"updated\":1"), "{done}");
    let text = csv_of(&path, Some(c"{\"newline\":\"\\n\"}"));
    assert!(text.contains("\n1,Changed,") && text.contains("\n100,New One,"), "{text}");
    assert_ne!(ids_of(&path, None), before);
    // An append whose text is not ended changes nothing.
    let size = std::fs::metadata(path.to_str().unwrap()).unwrap().len();
    let writer = append_to(&path, None, null(), None).unwrap();
    ok(csv(writer, None, c"insert", Some(b"id\n200\n"), None));
    assert_eq!(
        finish(writer).unwrap_err().1,
        "The CSV text was not ended: after its last piece, call jazmin_writer_csv with data NULL"
    );
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(std::fs::metadata(path.to_str().unwrap()).unwrap().len(), size);
    // An update: rows for a table of the file, and for one that it adds.
    let writer = update_of(
        &path,
        None,
        null(),
        Some(
            r#"{"tables": {"": {"keyColumns": ["id"]}}, "renameTables": {"": "people"},
                "addTables": [{"name": "notes", "columns": [{"name": "n", "type": "int"}, {"name": "note", "type": "string"}]}]}"#,
        ),
    )
    .unwrap();
    // By the name the table has now, and by the one the update gives it.
    ok(csv(writer, Some(c""), c"upsert", Some(b"id,name\n2,Two\n300,Three hundred\n"), None));
    ok(csv(writer, Some(c"people"), c"upsert", None, None));
    ok(csv(
        writer,
        Some(c"notes"),
        c"insert",
        Some(b"n\tnote\n1\t\"a\tb\"\n"),
        Some(c"{\"delimiter\":\"\\t\"}"),
    ));
    ok(csv(writer, Some(c"notes"), c"insert", None, None));
    let done = finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert!(done.contains("{\"table\":\"notes\",\"rowCount\":1,\"inserted\":1"), "{done}");
    let mut reader = null_mut();
    ok(outcome(|error| unsafe {
        jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, error)
    }));
    let text = csv_pieces(reader, Some(c"people"), None, Some(c"{\"newline\":\"\\n\"}")).unwrap().concat();
    assert!(text.contains("\n2,Two,") && text.contains("\n300,Three hundred,"), "{text}");
    assert_eq!(
        csv_pieces(reader, Some(c"notes"), None, Some(c"{\"delimiter\":\"\\t\"}")).unwrap().concat(),
        "n\tnote\r\n1\t\"a\tb\"\r\n"
    );
    unsafe { jazmin_reader_free(reader) };
}

// ---- new keys (docs/design/access-info-in-the-core.md, point 4) ----

fn rotate(
    path: &CStr,
    key: Option<&CStr>,
    password: Option<&CStr>,
    new_key: Option<&CStr>,
    new_password: Option<&CStr>,
    options: Option<&CStr>,
) -> Result<String, (jazmin_status, String)> {
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    bytes_of(|out, error| unsafe {
        jazmin_rotate_key(
            path.as_ptr(),
            text(key),
            text(password),
            text(new_key),
            text(new_password),
            text(options),
            out,
            error,
        )
    })
    .map(|b| String::from_utf8(b).unwrap())
}

fn rotate_owner(path: &CStr, owner: Option<&CStr>, new_owner: Option<&CStr>, made: *mut jazmin_secrets) -> Result<String, (jazmin_status, String)> {
    let text = |t: Option<&CStr>| t.map_or(null(), CStr::as_ptr);
    bytes_of(|out, error| unsafe { jazmin_rotate_owner_key(path.as_ptr(), text(owner), text(new_owner), made, out, error) })
        .map(|b| String::from_utf8(b).unwrap())
}

/// A secret of a set, by its name.
fn secret(secrets: *const jazmin_secrets, name: &str) -> Result<CString, (jazmin_status, String)> {
    let name = CString::new(name).unwrap();
    bytes_of(|out, error| unsafe { jazmin_secrets_get(secrets, name.as_ptr(), out, error) }).map(|b| CString::new(b).unwrap())
}

fn no_secrets() -> *mut jazmin_secrets {
    secrets_of(&[])
}

/// Seven rows of js-plain.jzm in a file with this key or password.
fn seven_rows(path: &CStr, key: Option<&CStr>, password: Option<&CStr>) -> Vec<u8> {
    let pieces = pieces_of("js-plain.jzm", Some(c"{\"limit\":7}"));
    let options = columns_for(&pieces[0]);
    let fast = CString::new(options.to_str().unwrap().replacen('{', "{\"kdfIterations\":1000,", 1)).unwrap();
    let writer = create(path, key, password, if password.is_some() { &fast } else { &options }).unwrap();
    ok(rows(writer, None, &pieces.concat()));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    pieces.concat()
}

#[test]
fn a_files_key_is_changed_for_another_or_a_password() {
    let folder = Folder::new("rotate");
    let path = folder.file("secret.jzm");
    let (first, second) = (generated(c"key", None), generated(c"key", None));
    let stream = seven_rows(&path, Some(&first), None);
    let before = std::fs::read(path.to_str().unwrap()).unwrap();

    // Another key: only it opens the file, and the rows are those there were.
    let done = rotate(&path, Some(&first), None, Some(&second), None, None).unwrap();
    assert_eq!(done, format!("{{\"bytes\":{}}}", std::fs::metadata(path.to_str().unwrap()).unwrap().len()));
    assert_eq!(all_rows(&path, Some(&second), None).unwrap(), stream);
    assert_eq!(all_rows(&path, Some(&first), None).unwrap_err().0, JAZMIN_KEY);
    // The new version has an id and a salt of its own.
    assert_ne!(std::fs::read(path.to_str().unwrap()).unwrap()[8..56], before[8..56]);

    // A password, made into its key in the rounds that are asked for; another password; and a key again.
    let fast = Some(c"{\"kdfIterations\": 1000}");
    rotate(&path, Some(&second), None, None, Some(c"correct horse"), fast).unwrap();
    assert_eq!(all_rows(&path, None, Some(c"correct horse")).unwrap(), stream);
    assert_eq!(all_rows(&path, Some(&second), None).unwrap_err().0, JAZMIN_KEY);
    assert_eq!(all_rows(&path, None, Some(c"wrong")).unwrap_err().0, JAZMIN_KEY);
    rotate(&path, None, Some(c"correct horse"), None, Some(c"battery staple"), fast).unwrap();
    assert_eq!(all_rows(&path, None, Some(c"battery staple")).unwrap(), stream);
    assert_eq!(all_rows(&path, None, Some(c"correct horse")).unwrap_err().0, JAZMIN_KEY);
    rotate(&path, None, Some(c"battery staple"), Some(&first), None, Some(c"{}")).unwrap();
    assert_eq!(all_rows(&path, Some(&first), None).unwrap(), stream);
    assert_eq!(folder.names(), ["secret.jzm"]);
}

#[test]
fn what_a_new_key_refuses_leaves_the_file_as_it_was_and_no_message_repeats_a_secret() {
    let folder = Folder::new("rotate-refused");
    let path = folder.file("secret.jzm");
    let (first, second) = (generated(c"key", None), generated(c"key", None));
    let access = generated(c"accessKey", Some(&second));
    seven_rows(&path, Some(&first), None);
    let before = std::fs::read(path.to_str().unwrap()).unwrap();
    let said = |message: &str| (JAZMIN_VALIDATION, message.to_owned());
    type Case<'a> = (Option<&'a CStr>, Option<&'a CStr>, Option<&'a CStr>, Option<&'a CStr>, Option<&'a CStr>);
    let one = "Give the new key or the new password: one of the two";
    let cases: [(Case, Result<&str, jazmin_status>); 9] = [
        ((Some(&second), None, Some(&second), None, None), Err(JAZMIN_KEY)), // not the file's key
        ((None, None, Some(&second), None, None), Err(JAZMIN_KEY)),          // no key at all
        ((Some(&first), None, None, None, None), Ok(one)),
        ((Some(&first), None, Some(&second), Some(c"words"), None), Ok(one)),
        (
            (Some(&first), None, Some(&access), None, None),
            Ok("The new key must be a file's key (jzk1-...)"),
        ),
        (
            (Some(&first), None, None, Some(c"words"), Some(c"{\"kdfIterations\": 10}")),
            Ok("kdfIterations must be from 1000 to 10000000"),
        ),
        (
            (Some(&first), None, None, Some(c"words"), Some(c"{\"newKey\": \"jzk1-oops\"}")),
            Ok("options_json has no option 'newKey': the options are kdfIterations"),
        ),
        ((Some(&first), None, Some(&second), None, Some(c"[1]")), Ok("options_json is not a JSON object")),
        (
            (Some(&first), None, Some(&second), None, Some(c"{\"kdfIterations\": \"jzk1-oops\"}")),
            Ok("options_json: kdfIterations is not a whole number from 1000 to 10000000"),
        ),
    ];
    for (n, ((key, password, new_key, new_password, options), wanted)) in cases.into_iter().enumerate() {
        let got = rotate(&path, key, password, new_key, new_password, options).unwrap_err();
        match wanted {
            Ok(message) => assert_eq!(got, said(message), "case {n}"),
            Err(status) => assert_eq!(got.0, status, "case {n}: {}", got.1),
        }
        let secrets = [first.to_str().unwrap(), second.to_str().unwrap(), access.to_str().unwrap(), "words", "oops"];
        assert!(!secrets.iter().any(|secret| got.1.contains(secret)), "case {n}: {}", got.1);
        assert_eq!(std::fs::read(path.to_str().unwrap()).unwrap(), before, "case {n}");
    }
    assert_eq!(folder.names(), ["secret.jzm"]);

    // A file with no key has none to change, and a shared file has an owner key.
    let plain = folder.file("plain.jzm");
    plain_file(&plain, 3);
    assert_eq!(
        rotate(&plain, None, None, Some(&second), None, None).unwrap_err(),
        said("The file is not encrypted: it has no key to change")
    );
    let shared = folder.file("shared.jzm");
    let pieces = pieces_of("js-plain.jzm", Some(c"{\"limit\":7}"));
    let options = columns_for(&pieces[0])
        .to_str()
        .unwrap()
        .replacen('{', "{\"access\":{\"partitionBy\":\"country\"},", 1);
    let writer = create_with(&shared, Some(&first), null(), &options).unwrap();
    ok(rows(writer, None, &pieces.concat()));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };
    assert_eq!(
        rotate(&shared, Some(&first), None, Some(&second), None, None).unwrap_err(),
        said("A file shared with access keys has an owner key: jazmin_rotate_owner_key gives it a new one")
    );
    // And the other way round: a file that is not shared has no owner key.
    let made = no_secrets();
    assert_eq!(
        rotate_owner(&path, Some(&first), None, made).unwrap_err(),
        said("The file is not shared with access keys: jazmin_rotate_key changes its key")
    );
    assert_eq!(rotate_owner(&plain, Some(&first), None, made).unwrap_err().0, JAZMIN_KEY); // a file with no key is not opened with one
    assert_eq!(secret(made, "ownerKey").unwrap_err().0, JAZMIN_VALIDATION, "nothing was put in the set");
    unsafe { jazmin_secrets_free(made) };

    // What is not given.
    let mut buffer = EMPTY;
    let (b, no) = (&raw mut buffer, null::<c_char>());
    unsafe {
        let refused = |got: (jazmin_status, String), argument: &str| assert_eq!(got, (JAZMIN_VALIDATION, format!("{argument} is NULL")));
        refused(outcome(|e| jazmin_rotate_key(no, first.as_ptr(), no, second.as_ptr(), no, no, b, e)), "path");
        refused(
            outcome(|e| jazmin_rotate_key(path.as_ptr(), first.as_ptr(), no, second.as_ptr(), no, no, null_mut(), e)),
            "out",
        );
    }
    assert_eq!(std::fs::read(path.to_str().unwrap()).unwrap(), before);
}

/// What a key sees of a file's first table: its rows as an Arrow stream, and its columns' names.
fn seen_by(path: &CStr, key: &CStr, token: Option<&CStr>) -> Result<(Vec<u8>, Vec<String>), (jazmin_status, String)> {
    let reader = opened(path, key, token)?;
    let got = (drain(query_of(reader, None, None).unwrap()), column_names(reader));
    unsafe { jazmin_reader_free(reader) };
    Ok(got)
}

/// The grants of a shared file as its owner is told them (jazmin_describe "access").
fn grants_of(path: &CStr, owner: &CStr) -> Vec<Json> {
    let reader = opened(path, owner, None).unwrap();
    let access = Json::parse(&describe_text(reader, c"access").unwrap()).unwrap();
    unsafe { jazmin_reader_free(reader) };
    access.get("grants").and_then(Json::as_array).unwrap().to_vec()
}

#[test]
fn a_shared_file_gets_a_new_owner_key_and_new_access_keys() {
    let folder = Folder::new("rotate-owner");
    let path = folder.file("staff.jzm");
    let stream = pieces_of("js-plain.jzm", None).concat();
    let owner = generated(c"key", None);
    let [alice, bob, carol] = [(); 3].map(|_| generated(c"accessKey", Some(&owner)));
    let carol_token = generated(c"unlockToken", None);
    let secrets = secrets_of(&[
        ("alice", &alice),
        ("bob", &bob),
        ("carol", &carol),
        ("carol's token", &carol_token),
        ("names password", c"three blind mice"),
    ]);
    let options = format!(
        r#"{{{STAFF}, "regroup": true,
        "access": {{"partitionBy": "country", "columnGroups": {{"pay": ["balance", "score"]}}, "grants": [
            {{"key": "alice", "rows": ["ZA"], "columns": ["*"], "label": "Alice"}},
            {{"key": "bob", "rows": "*", "columns": ["*", "pay", "mask.name"], "files": ["staff"], "edit": {{"columns": ["score"], "delete": false}}}},
            {{"key": "carol", "rows": ["NA", "BW"], "columns": "*", "label": "Carol", "expires": 4102444800000, "unlockToken": "carol's token"}}]}},
        "locks": [{{"id": "names", "password": "names password", "iterations": 1000}}],
        "package": {{"entry": "index.html", "edit": {{"key": ["id"], "columns": ["score", "active"], "add": false}}}}}}"#
    );
    let writer = create_with(&path, Some(&owner), secrets, &options).unwrap();
    unsafe { jazmin_secrets_free(secrets) };
    ok(store(writer, r#"{"path": "index.html", "type": "text/html"}"#, b"<p>Staff</p>", None));
    ok(store(writer, r#"{"path": "pay.txt", "groups": ["staff"]}"#, b"The pay", None));
    ok(rows(writer, None, &stream));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };

    let old = [(&alice, None), (&bob, None), (&carol, Some(&*carol_token))];
    let saw: Vec<_> = old.iter().map(|(key, token)| seen_by(&path, key, *token).unwrap()).collect();
    let all = seen_by(&path, &owner, None).unwrap();
    let grants = grants_of(&path, &owner);
    let before = std::fs::read(path.to_str().unwrap()).unwrap();

    // What is refused leaves the file as it was, and puts nothing in the set.
    let made = no_secrets();
    let said = |message: &str| (JAZMIN_VALIDATION, message.to_owned());
    let full = secrets_of(&[("anything", c"at all")]);
    assert_eq!(
        rotate_owner(&path, Some(&owner), None, full).unwrap_err(),
        said("made is not empty: give a new set of secrets (jazmin_secrets_new) for the new keys")
    );
    assert_eq!(secret(full, "anything").unwrap().as_c_str(), c"at all");
    unsafe { jazmin_secrets_free(full) };
    assert_eq!(rotate_owner(&path, Some(&owner), None, null_mut()).unwrap_err(), said("made is NULL"));
    assert_eq!(rotate_owner(&path, None, None, made).unwrap_err(), said("owner_key is NULL"));
    assert_eq!(
        rotate_owner(&path, Some(&owner), Some(&alice), made).unwrap_err(),
        said("The new key must be an owner key (jzk1-...)")
    );
    for not_the_owner in [&alice, &generated(c"key", None)] {
        let got = rotate_owner(&path, Some(not_the_owner), None, made).unwrap_err();
        assert_eq!(got.0, JAZMIN_KEY, "{}", got.1);
        assert!(!got.1.contains("jza1-") && !got.1.contains("jzk1-"), "{}", got.1);
    }
    unsafe {
        let refused = |got: (jazmin_status, String), argument: &str| assert_eq!(got, (JAZMIN_VALIDATION, format!("{argument} is NULL")));
        let (no, mut buffer) = (null::<c_char>(), EMPTY);
        refused(outcome(|e| jazmin_rotate_owner_key(no, owner.as_ptr(), no, made, &raw mut buffer, e)), "path");
        refused(
            outcome(|e| jazmin_rotate_owner_key(path.as_ptr(), owner.as_ptr(), no, made, null_mut(), e)),
            "out",
        );
    }
    assert_eq!(std::fs::read(path.to_str().unwrap()).unwrap(), before);
    assert_eq!(secret(made, "ownerKey").unwrap_err().0, JAZMIN_VALIDATION);

    // A new owner key, and a new access key for each grant: the answer names them, and the set holds them.
    let done = rotate_owner(&path, Some(&owner), None, made).unwrap();
    for secret in ["jzk1-", "jza1-", "jzu1-"] {
        assert!(!done.contains(secret), "no key and no token is in the answer: {done}");
    }
    let done = Json::parse(&done).unwrap();
    assert_eq!(done.get("ownerKey").and_then(Json::as_str), Some("ownerKey"));
    let new_owner = secret(made, "ownerKey").unwrap();
    assert!(new_owner.to_str().unwrap().starts_with("jzk1-") && new_owner != owner);
    let keys = done.get("accessKeys").and_then(Json::as_array).unwrap();
    assert_eq!(keys.len(), 3);
    let text = |of: &Json, member: &str| of.get(member).and_then(Json::as_str).map(str::to_owned);
    let mut new = Vec::new();
    for (n, (key, grant)) in keys.iter().zip(&grants).enumerate() {
        assert_eq!(text(key, "previous"), text(grant, "keyId"), "the id of the key the grant had");
        assert_eq!(text(key, "key"), Some(format!("accessKey.{n}")));
        assert_eq!(text(key, "label"), text(grant, "label"));
        assert_eq!(key.get("expires"), grant.get("expires"));
        assert_eq!(text(key, "mode").as_deref(), Some(if n == 2 { "online" } else { "offline" }));
        assert_eq!(key.get("mode"), grant.get("mode"));
        assert_eq!(text(key, "unlockToken"), (n == 2).then(|| "unlockToken.2".to_owned()));
        let access_key = secret(made, &format!("accessKey.{n}")).unwrap();
        assert!(access_key.to_str().unwrap().starts_with("jza1-") && ![&alice, &bob, &carol].contains(&&access_key));
        new.push(access_key);
    }
    assert_eq!(
        keys[0].to_string().matches(':').count(),
        5,
        "a member with nothing to say is left out: {}",
        keys[0]
    );
    let new_token = secret(made, "unlockToken.2").unwrap();
    assert!(new_token.to_str().unwrap().starts_with("jzu1-") && new_token != carol_token);
    assert_eq!(secret(made, "unlockToken.0").unwrap_err().0, JAZMIN_VALIDATION);
    assert_eq!(secret(made, "accessKey.3").unwrap_err().0, JAZMIN_VALIDATION);

    // The old keys and the old token open nothing of it.
    assert_eq!(seen_by(&path, &owner, None).unwrap_err().0, JAZMIN_KEY);
    for (key, token) in old {
        assert_ne!(seen_by(&path, key, token).unwrap_err().0, JAZMIN_OK);
    }
    assert_ne!(seen_by(&path, &new[2], Some(&carol_token)).unwrap_err().0, JAZMIN_OK);
    assert_eq!(seen_by(&path, &new[2], None).unwrap_err().0, JAZMIN_UNLOCK_REQUIRED);
    // The new ones open what the old ones did.
    assert_eq!(seen_by(&path, &new_owner, None).unwrap(), all);
    for (n, token) in [None, None, Some(&*new_token)].into_iter().enumerate() {
        assert_eq!(seen_by(&path, &new[n], token).unwrap(), saw[n], "key {n}");
    }
    // The owner's list has each grant as it was, under its new key's id: rows, columns, files, label, time and limit.
    let after = grants_of(&path, &new_owner);
    assert_eq!(after.len(), 3);
    for ((grant, was), key) in after.iter().zip(&grants).zip(keys) {
        let (id, previous) = (text(key, "keyId").unwrap(), text(key, "previous").unwrap());
        assert!(id.len() == 16 && id != previous);
        assert_eq!(grant.to_string(), was.to_string().replace(&previous, &id));
    }
    assert!(after[1].to_string().contains(r#""edit":{"columns":["score"],"delete":false}"#), "{}", after[1]);
    unsafe { jazmin_secrets_free(made) };

    // A key of the caller's own choosing; every grant gets a new key again.
    let chosen = generated(c"key", None);
    let again = no_secrets();
    let done = Json::parse(&rotate_owner(&path, Some(&new_owner), Some(&chosen), again).unwrap()).unwrap();
    assert_eq!(secret(again, "ownerKey").unwrap(), chosen);
    assert_eq!(seen_by(&path, &chosen, None).unwrap(), all);
    assert_eq!(seen_by(&path, &new_owner, None).unwrap_err().0, JAZMIN_KEY);
    let keys_again = done.get("accessKeys").and_then(Json::as_array).unwrap();
    assert_eq!(text(&keys_again[0], "previous"), text(&keys[0], "keyId"));
    assert_eq!(seen_by(&path, &secret(again, "accessKey.0").unwrap(), None).unwrap(), saw[0]);
    assert_ne!(seen_by(&path, &new[0], None).unwrap_err().0, JAZMIN_OK);
    unsafe { jazmin_secrets_free(again) };
    assert_eq!(folder.names(), ["staff.jzm"]);
}

#[test]
fn a_secret_is_read_back_by_its_name_which_no_message_repeats() {
    let key = generated(c"key", None);
    let secrets = secrets_of(&[("doctor", &key), ("empty", c"")]);
    assert_eq!(secret(secrets, "doctor").unwrap(), key);
    assert_eq!(secret(secrets, "empty").unwrap().as_c_str(), c"");
    // A name that is not there may be a secret given the wrong way round: it is not in the message.
    let missing = secret(secrets, "jza1-oops").unwrap_err();
    assert_eq!(missing, (JAZMIN_VALIDATION, "The secrets have no secret of that name".to_owned()));
    unsafe {
        let refused = |got: (jazmin_status, String), argument: &str| assert_eq!(got, (JAZMIN_VALIDATION, format!("{argument} is NULL")));
        let mut buffer = EMPTY;
        let b = &raw mut buffer;
        refused(outcome(|e| jazmin_secrets_get(null(), c"doctor".as_ptr(), b, e)), "secrets");
        refused(outcome(|e| jazmin_secrets_get(secrets, null(), b, e)), "name");
        refused(outcome(|e| jazmin_secrets_get(secrets, c"doctor".as_ptr(), null_mut(), e)), "out");
        jazmin_secrets_free(secrets);
    }
}

/// What `jazmin_versions` gives, as a string.
fn versions_text(reader: *const jazmin_reader) -> Result<String, (jazmin_status, String)> {
    bytes_of(|out, error| unsafe { jazmin_versions(reader, out, error) }).map(|b| String::from_utf8(b).unwrap())
}

#[test]
fn versions_enumerate_newest_first_and_open_as_of() {
    // The cross-library fixtures carry three versions (spec 11.3): v0 "first write" {1,2,3}, +"added east africa"
    // {4,5}, +"added NA, dropped 1" ({6}, drop 1). Live row counts 5, 5, 3.
    for name in ["js-versioned.jzm", "dotnet-versioned.jzm"] {
        let reader = open_with(name, None, None).unwrap();
        let json = versions_text(reader).unwrap();
        assert!(json.contains(r#""note":"first write""#), "{json}");
        assert!(json.contains(r#""note":"added east africa""#));
        assert!(json.contains(r#""note":"added NA, dropped 1""#));
        // Newest first: version 2 precedes version 0; and the oldest version reports its three live rows.
        let (v2, v0) = (json.find(r#""version":2,"#).unwrap(), json.find(r#""version":0,"#).unwrap());
        assert!(v2 < v0, "newest first: {json}");
        assert!(json[v0..].contains(r#""rows":3}]"#), "oldest version has three live rows: {json}");
        unsafe { jazmin_reader_free(reader) };

        // Opening as of version 0 shows that version's three rows.
        let as_of = CString::new(r#"{"asOf": 0}"#).unwrap();
        let reader = open_with(name, None, Some(&as_of)).unwrap();
        let mut count = 0u64;
        let (status, _) = outcome(|e| unsafe { jazmin_count(reader, null(), null(), &mut count, e) });
        assert_eq!((status, count), (JAZMIN_OK, 3));
        unsafe { jazmin_reader_free(reader) };

        // A version past the newest is refused, and no reader is opened.
        let past = CString::new(r#"{"asOf": 9}"#).unwrap();
        assert_eq!(open_with(name, None, Some(&past)).unwrap_err().0, JAZMIN_VALIDATION);
    }
}

#[test]
fn a_compaction_takes_its_own_version_note() {
    // The core writes a compaction's note as the new version 0 (spec 11.3); jazmin_compact now carries that option, so
    // a compaction's note works through the C interface, and the collapsed history leaves only that one version.
    let folder = Folder::new("compact-note");
    let path = folder.file("out.jzm");
    let options = CString::new(r#"{"columns": [{"name": "id", "type": "int", "nullable": false}], "note": "first"}"#).unwrap();
    let writer = create(&path, None, None, &options).unwrap();
    let insert = b"[{\"id\":1},{\"id\":2}]";
    ok(outcome(|e| unsafe {
        jazmin_writer_json(writer, null(), c"insert".as_ptr(), null(), insert.as_ptr(), insert.len(), e)
    }));
    finish(writer).unwrap();
    unsafe { jazmin_writer_free(writer) };

    let compacted = CString::new(r#"{"note": "compacted"}"#).unwrap();
    let done = bytes_of(|out, error| unsafe { jazmin_compact(path.as_ptr(), null(), null(), compacted.as_ptr(), out, error) });
    assert!(done.is_ok(), "{done:?}");

    let mut reader = null_mut();
    let (status, _) = outcome(|e| unsafe { jazmin_open_path(path.as_ptr(), null(), null(), null(), null(), &mut reader, e) });
    assert_eq!(status, JAZMIN_OK);
    let json = versions_text(reader).unwrap();
    assert!(
        json.contains(r#""version":0,"#) && json.contains(r#""note":"compacted""#),
        "compaction's note: {json}"
    );
    assert!(!json.contains(r#""version":1,"#), "history collapsed to one version: {json}");
    unsafe { jazmin_reader_free(reader) };
}
