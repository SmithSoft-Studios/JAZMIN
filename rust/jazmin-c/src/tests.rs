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
