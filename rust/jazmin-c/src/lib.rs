//! The C interface of JAZMIN (docs/design/c-header.md): the Rust core behind `include/jazmin.h`, which cbindgen makes
//! from this file. The comments on what is exported are the header's.
//!
//! This crate reads the text and the bytes a caller points to, hands out and takes back readers, streams, writers and
//! buffers, and calls the core. It decodes and encodes no file and has no cryptography: the core does, with no
//! `unsafe` code. Writing is docs/design/c-header-writing.md.

#![deny(unsafe_op_in_unsafe_fn)]
// The names are C's. What each pointer has to be is the same for every function: the header says it once, at its top.
#![allow(non_camel_case_types, clippy::missing_safety_doc)]

mod appending;
mod changing;
mod create;
mod describe;
mod names;
mod request;
mod rotation;
mod shared;
mod transacting;
mod updating;
mod values;
mod write;

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, PoisonError};

use jazmin::{datetime_text, ArrowCursor, CsvCursor, Error, FileBlocks, JazminReaderCache, Json, Lease, Progress, Reader, Stage, Table};

/// What a function gives: JAZMIN_OK, or the kind of error.
pub type jazmin_status = i32;

/// All went well.
pub const JAZMIN_OK: jazmin_status = 0;
/// The file is damaged, or is not a JAZMIN file.
pub const JAZMIN_FORMAT: jazmin_status = 1;
/// No key, the wrong key, or a row the key cannot see.
pub const JAZMIN_KEY: jazmin_status = 2;
/// The key is an online key, and needs an unlock token.
pub const JAZMIN_UNLOCK_REQUIRED: jazmin_status = 3;
/// The key has expired.
pub const JAZMIN_ACCESS_EXPIRED: jazmin_status = 4;
/// The stored file is behind a lock that is not open: see jazmin_unlock.
pub const JAZMIN_FILE_LOCKED: jazmin_status = 5;
/// The request is wrong: an unknown column or table, a bad filter, text that is not UTF-8, a NULL where none may be.
pub const JAZMIN_VALIDATION: jazmin_status = 6;
/// The file has something this version does not read yet.
pub const JAZMIN_UNSUPPORTED: jazmin_status = 7;
/// The file could not be read from where it is stored.
pub const JAZMIN_IO: jazmin_status = 8;
/// A fault in the library itself.
pub const JAZMIN_INTERNAL: jazmin_status = 99;

/// The version of this interface. It is raised when a program made for the one before would no longer work.
pub const JAZMIN_ABI_VERSION: u32 = 1;

/// An open file.
pub struct jazmin_reader {
    reader: Reader,
    /// The tables asked for so far, by name: a table keeps what it read of itself.
    tables: Mutex<HashMap<String, Arc<Table>>>,
}

/// A cache of open readers (the Rust core's `JazminReaderCache`): one file per tenant, kept open across requests.
pub struct jazmin_reader_cache {
    cache: JazminReaderCache,
}

/// A reader leased from a jazmin_reader_cache. Its reader is got with jazmin_reader_cache_lease_reader; freeing it with
/// jazmin_reader_cache_lease_free returns the reader to the cache for the next request.
pub struct jazmin_reader_lease {
    /// A handle over the leased reader, for the read functions. Dropped before `lease`, which then releases.
    reader: jazmin_reader,
    /// Held for its lifetime only: dropping it (when the lease is freed) returns the reader to the cache.
    #[allow(dead_code)]
    lease: Lease,
}

/// The rows of a query, as an Arrow IPC stream or as CSV text.
pub struct jazmin_stream {
    table: Arc<Table>,
    rows: Rows,
}

enum Rows {
    Arrow(ArrowCursor),
    Csv(CsvCursor),
}

/// A single embedded file streamed block by block (the core's `FileBlocks`): read it with jazmin_file_next.
pub struct jazmin_file_stream {
    blocks: FileBlocks,
}

/// Keys, passwords and tokens for writing, each under a name: the JSON of a writing function gives the name, never
/// the secret.
pub struct jazmin_secrets {
    values: HashMap<String, String>,
}

/// A file being made, or one being added to.
pub struct jazmin_writer {
    to: Target,
}

/// A transaction: calls collected in memory and written by jazmin_transaction_commit as one append, all of them or
/// none. No lock is held and no file is opened until commit.
pub struct jazmin_transaction {
    inner: transacting::Transacting,
}

enum Target {
    New(Box<write::NewFile>),
    Append(Box<appending::Appender>),
    Update(Box<updating::Updater>),
}

/// Called as a long write goes (jazmin_writer_on_progress): `stage` is "sort", "write" or "indexes"; `done` is the rows
/// done, or the table's indexes done; `total` points to the rows, or the table's indexes, that the stage will reach, or
/// is NULL when that is not known (a new file, and an append, do not know how many rows are to come). Returning non-zero
/// stops the write, which leaves nothing of a new file and the file being appended to or updated as it was; returning 0
/// goes on. The pointers are the library's and last only for the call: copy what is to be kept.
#[allow(non_camel_case_types)]
pub type jazmin_progress = Option<unsafe extern "C" fn(ctx: *mut c_void, stage: *const c_char, done: u64, total: *const u64) -> i32>;

/// A C progress callback and its context, as the core's `on_progress` wants it: a closure that calls the callback and
/// turns a non-zero return into the error that stops the write (as the core's own callbacks do with `Err`).
#[derive(Clone, Copy)]
pub(crate) struct ProgressCb {
    callback: unsafe extern "C" fn(ctx: *mut c_void, stage: *const c_char, done: u64, total: *const u64) -> i32,
    ctx: *mut c_void,
}

// A writer, and so the callback set on it, is used by one thread at a time (see the `sent` check above): the core calls
// it on the thread that drives the write, never from another.
unsafe impl Send for ProgressCb {}

impl ProgressCb {
    /// Reports one step to the C callback; a non-zero return is the error that stops the write.
    fn report(&self, progress: Progress) -> Result<(), Error> {
        let stage: &CStr = match progress.stage {
            Stage::Sort => c"sort",
            Stage::Write => c"write",
            Stage::Indexes => c"indexes",
        };
        let total = progress.total;
        let total_ptr = total.as_ref().map_or(std::ptr::null(), |total| total as *const u64);
        // SAFETY: the callback is the one the caller gave for this writer; the pointers last for the call.
        let stop = unsafe { (self.callback)(self.ctx, stage.as_ptr(), progress.done, total_ptr) };
        if stop != 0 {
            Err(Error::Validation("The write was stopped by its progress callback".to_owned()))
        } else {
            Ok(())
        }
    }

    /// The closure the core's `on_progress` takes.
    pub(crate) fn into_fn(self) -> impl FnMut(Progress) -> Result<(), Error> + Send + 'static {
        move |progress| self.report(progress)
    }
}

/// What went wrong.
pub struct jazmin_error {
    message: CString,
}

/// Bytes the library gives. Text is UTF-8. A zero byte follows the bytes, which len does not count.
#[repr(C)]
pub struct jazmin_buffer {
    pub data: *const u8,
    pub len: usize,
    /// For the library: what jazmin_buffer_free frees.
    pub owner: *mut c_void,
}

const EMPTY: jazmin_buffer = jazmin_buffer {
    data: std::ptr::null(),
    len: 0,
    owner: std::ptr::null_mut(),
};

// A reader is used from several threads, and a stream may go from one to another: this fails to compile if the core's
// types ever stop allowing it.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    const fn sent<T: Send>() {}
    shared::<jazmin_reader>();
    shared::<jazmin_reader_cache>();
    sent::<jazmin_reader_lease>();
    sent::<jazmin_stream>();
    sent::<jazmin_file_stream>();
    sent::<jazmin_secrets>();
    sent::<jazmin_writer>();
    sent::<jazmin_transaction>();
    sent::<jazmin_error>();
};

/// The kind of one of the core's errors.
fn status_of(error: &Error) -> jazmin_status {
    match error {
        Error::Format(_) => JAZMIN_FORMAT,
        Error::Key(_) => JAZMIN_KEY,
        Error::UnlockRequired(_) => JAZMIN_UNLOCK_REQUIRED,
        Error::AccessExpired(_) => JAZMIN_ACCESS_EXPIRED,
        Error::FileLocked(_) => JAZMIN_FILE_LOCKED,
        Error::Validation(_) => JAZMIN_VALIDATION,
        Error::Unsupported(_) => JAZMIN_UNSUPPORTED,
        Error::Io(_) => JAZMIN_IO,
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

/// Runs a call: its error, when it has one, goes to `error` (unless that is NULL) and its kind is given back. A panic
/// stops here as JAZMIN_INTERNAL: it must not run on into the caller's code.
///
/// Safety: `error` is NULL or a place for a pointer.
unsafe fn call(error: *mut *mut jazmin_error, run: impl FnOnce() -> Result<(), Error>) -> jazmin_status {
    let (status, message) = match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => (JAZMIN_OK, None),
        // What is wrong with what was asked names an option, and names it as this interface has it.
        Ok(Err(Error::Validation(message))) => (JAZMIN_VALIDATION, Some(names::as_given(message))),
        Ok(Err(failed)) => (status_of(&failed), Some(failed.to_string())),
        Err(_) => (JAZMIN_INTERNAL, Some("A fault in the JAZMIN library: please report it".to_owned())),
    };
    if !error.is_null() {
        let given = message.map_or(std::ptr::null_mut(), |message| {
            // A zero byte would end the message early for C.
            let message = CString::new(message.replace('\0', "\u{fffd}")).unwrap_or_default();
            Box::into_raw(Box::new(jazmin_error { message }))
        });
        // SAFETY: the caller gives a place for a pointer.
        unsafe { error.write(given) };
    }
    status
}

/// The text an argument points to; `None` for NULL.
///
/// Safety: `text` is NULL or points to bytes that end with a zero byte, which stay as they are during the call.
unsafe fn text_or_none<'a>(name: &str, text: *const c_char) -> Result<Option<&'a str>, Error> {
    if text.is_null() {
        return Ok(None);
    }
    // SAFETY: as above.
    let text = unsafe { CStr::from_ptr(text) };
    // The argument's name only: the text may be a key or a password.
    text.to_str().map(Some).map_err(|_| invalid(format!("{name} is not UTF-8 text")))
}

/// The text an argument points to, which may not be NULL. Safety: as `text_or_none`.
unsafe fn text<'a>(name: &str, given: *const c_char) -> Result<&'a str, Error> {
    // SAFETY: as this function's own.
    unsafe { text_or_none(name, given) }?.ok_or_else(|| invalid(format!("{name} is NULL")))
}

/// The bytes an argument points to; none for NULL with a length of 0.
///
/// Safety: `data` is NULL or points to `len` bytes, which stay as they are during the call.
unsafe fn bytes_of<'a>(name: &str, data: *const u8, len: usize) -> Result<&'a [u8], Error> {
    if data.is_null() {
        return if len == 0 { Ok(&[]) } else { Err(invalid(format!("{name} is NULL"))) };
    }
    if len > isize::MAX as usize {
        return Err(invalid("len is more than memory can hold"));
    }
    // SAFETY: as above.
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

/// A JSON or XML source for a transaction call: the caller's bytes, copied, or a file on disk read at commit. Giving
/// both is refused, as jazmin_writer_json and jazmin_writer_xml refuse it.
///
/// Safety: `from_path` and `data`/`len` are as `text_or_none` and `bytes_of` ask.
unsafe fn text_source(what: &str, from_path: *const c_char, data: *const u8, len: usize) -> Result<transacting::Source, Error> {
    // SAFETY: as above.
    let from = unsafe { text_or_none("from_path", from_path) }?;
    if from.is_some() && len > 0 {
        return Err(invalid(format!("Give the {what} (data and len) or from_path, not both")));
    }
    match from {
        Some(from) => Ok(transacting::Source::Path(from.to_owned())),
        // SAFETY: as above.
        None => Ok(transacting::Source::Bytes(unsafe { bytes_of("data", data, len) }?.to_vec())),
    }
}

/// The reader an argument points to. Safety: NULL, or a reader the library gave that was not freed.
unsafe fn open<'a>(reader: *const jazmin_reader) -> Result<&'a jazmin_reader, Error> {
    // SAFETY: as above.
    unsafe { reader.as_ref() }.ok_or_else(|| invalid("reader is NULL"))
}

/// The place for a result, with `empty` put in it first, so that it holds nothing to free when the call fails.
///
/// Safety: `out` is NULL or a place for a `T`, the caller's for the whole call.
unsafe fn place<T>(out: *mut T, empty: T) -> Result<impl FnOnce(T), Error> {
    if out.is_null() {
        return Err(invalid("out is NULL"));
    }
    // SAFETY: as above. `write` reads nothing that was there.
    unsafe { out.write(empty) };
    // SAFETY: as above.
    Ok(move |value| unsafe { out.write(value) })
}

/// Bytes for the caller, with a zero byte after them.
fn buffer(mut bytes: Vec<u8>) -> jazmin_buffer {
    let len = bytes.len();
    bytes.reserve_exact(1);
    bytes.push(0);
    let data = bytes.as_ptr(); // on the heap: the bytes stay where they are when the Vec is moved
    jazmin_buffer {
        data,
        len,
        owner: Box::into_raw(Box::new(bytes)).cast(),
    }
}

impl jazmin_reader {
    fn new(reader: Reader) -> *mut jazmin_reader {
        Box::into_raw(Box::new(jazmin_reader::of(reader)))
    }

    fn of(reader: Reader) -> jazmin_reader {
        jazmin_reader {
            reader,
            tables: Mutex::default(),
        }
    }

    /// A table by name, or the first. It is kept for the next call, until a lock is opened.
    fn table(&self, name: Option<&str>) -> Result<Arc<Table>, Error> {
        let name = name.map_or_else(|| self.reader.tables().first().map(|n| (*n).to_owned()).unwrap_or_default(), str::to_owned);
        // Held while the table is opened, so that a table opened before an unlock is never kept after it.
        let mut tables = self.tables.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(table) = tables.get(&name) {
            return Ok(Arc::clone(table));
        }
        let table = Arc::new(self.reader.table(Some(&name))?);
        tables.insert(name, Arc::clone(&table));
        Ok(table)
    }
}

/// The library's version, such as "0.1.0". Not to be freed.
#[no_mangle]
pub extern "C" fn jazmin_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// The JAZMIN_ABI_VERSION of the library that runs, which may not be the one the program was compiled with.
#[no_mangle]
pub extern "C" fn jazmin_abi_version() -> u32 {
    JAZMIN_ABI_VERSION
}

/// The message of an error, for people to read. It lives as long as the error. NULL gives an empty text.
#[no_mangle]
pub unsafe extern "C" fn jazmin_error_message(error: *const jazmin_error) -> *const c_char {
    // SAFETY: NULL, or an error the library gave that was not freed.
    unsafe { error.as_ref() }.map_or(c"".as_ptr(), |error| error.message.as_ptr())
}

/// Frees an error.
#[no_mangle]
pub unsafe extern "C" fn jazmin_error_free(error: *mut jazmin_error) {
    if !error.is_null() {
        // SAFETY: an error the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(error) });
    }
}

/// Frees a buffer's bytes and empties it. The struct itself is the caller's. Freeing it again does nothing.
#[no_mangle]
pub unsafe extern "C" fn jazmin_buffer_free(buffer: *mut jazmin_buffer) {
    // SAFETY: NULL, or a buffer the library filled in or emptied.
    let Some(buffer) = (unsafe { buffer.as_mut() }) else { return };
    let owner = std::mem::replace(buffer, EMPTY).owner;
    if !owner.is_null() {
        // SAFETY: `owner` is the Vec<u8> that `buffer()` boxed, and this struct no longer names it.
        drop(unsafe { Box::from_raw(owner.cast::<Vec<u8>>()) });
    }
}

// In every function below the `unsafe` block rests on what the header asks of the caller: each pointer is NULL or what
// its type says, and stays so during the call.

/// Opens a file. key, password, unlock_token and options_json may each be NULL: give what the file was written with.
/// The key is the file's key ("jzk1-...") or an access key ("jza1-...").
///
/// options_json: {"now": 1766232000000, "accessState": "folder"}, each optional. now is the time a key that expires is
/// checked against, in milliseconds since 1970 (the clock, without it). accessState is the folder for the record of a
/// key's last use (one of the user's own, without it), or false to keep none. Never put a key or a password in it.
///
/// Rows that are added to the file later are seen by opening it again.
#[no_mangle]
pub unsafe extern "C" fn jazmin_open_path(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    unlock_token: *const c_char,
    options_json: *const c_char,
    out: *mut *mut jazmin_reader,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let path = text("path", path)?;
            let options = request::open_options(
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                text_or_none("unlock_token", unlock_token)?,
                text_or_none("options_json", options_json)?,
            )?;
            give(jazmin_reader::new(Reader::open_path_with(path, &options)?));
            Ok(())
        })
    }
}

/// Opens a file from its bytes, which are copied. See jazmin_open_path for the rest.
#[no_mangle]
pub unsafe extern "C" fn jazmin_open_memory(
    data: *const u8,
    len: usize,
    key: *const c_char,
    password: *const c_char,
    unlock_token: *const c_char,
    options_json: *const c_char,
    out: *mut *mut jazmin_reader,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let options = request::open_options(
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                text_or_none("unlock_token", unlock_token)?,
                text_or_none("options_json", options_json)?,
            )?;
            if data.is_null() {
                return Err(invalid("data is NULL"));
            }
            if len > isize::MAX as usize {
                return Err(invalid("len is more than memory can hold"));
            }
            let bytes = std::slice::from_raw_parts(data, len).to_vec();
            give(jazmin_reader::new(Reader::open_with(bytes, &options)?));
            Ok(())
        })
    }
}

/// Closes a file. Streams of its rows still work, and are freed on their own.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_free(reader: *mut jazmin_reader) {
    if !reader.is_null() {
        // SAFETY: a reader the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(reader) });
    }
}

/// Whether the file at this reader's path is no longer the version it opened (spec 11.2): an append added a version,
/// or update, compaction or a key rotation replaced it, or a copy with another version was put in its place. A file
/// that is gone counts as changed; an unfinished append does not. The check is cheap (the file's id, size, last 44
/// bytes and header are compared). *out is set to 1 when the file changed and 0 when it did not. A reader opened from
/// bytes has no path and gives JAZMIN_VALIDATION.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_changed(reader: *const jazmin_reader, out: *mut u8, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, 0u8)?;
            give(u8::from(open(reader)?.reader.changed()?));
            Ok(())
        })
    }
}

/// Opens the new version of the file, if there is one (see jazmin_reader_changed). When nothing changed, *out is set
/// to NULL and this reader goes on reading its version; otherwise *out is a new reader of the new version, opened from
/// the same path with the same options, which the caller frees with jazmin_reader_free, and this reader still reads
/// its own version until it is freed. A new version that cannot be opened (a revoked or expired key, a damaged file)
/// gives what jazmin_open_path would, and this reader is untouched. A reader opened from bytes gives JAZMIN_VALIDATION.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_refresh(reader: *const jazmin_reader, out: *mut *mut jazmin_reader, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let reader = open(reader)?;
            if reader.reader.changed()? {
                give(jazmin_reader::new(reader.reader.refresh()?));
            }
            Ok(())
        })
    }
}

/// Makes a cache of open readers (the Rust core's JazminReaderCache): a server that keeps one file per tenant keeps
/// the readers open across requests instead of opening a file each time. *out is a new cache, freed with
/// jazmin_reader_cache_free. max is the most readers kept open (a common default is 100); 0 is refused.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_cache_new(max: usize, out: *mut *mut jazmin_reader_cache, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            give(Box::into_raw(Box::new(jazmin_reader_cache {
                cache: JazminReaderCache::new(max)?,
            })));
            Ok(())
        })
    }
}

/// Leases a reader of the file at path, opened as jazmin_open_path opens it (key, password, unlock_token and
/// options_json are the same). On a cache hit the reader is checked and refreshed if its file changed; on a miss the
/// file is opened and cached. A key that cannot open the file is refused as jazmin_open_path would. *out is a lease,
/// whose reader is read with jazmin_reader_cache_lease_reader and which is freed with jazmin_reader_cache_lease_free.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_cache_open(
    cache: *const jazmin_reader_cache,
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    unlock_token: *const c_char,
    options_json: *const c_char,
    out: *mut *mut jazmin_reader_lease,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let cache = cache.as_ref().ok_or_else(|| invalid("cache is NULL"))?;
            let path = text("path", path)?;
            let options = request::open_options(
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                text_or_none("unlock_token", unlock_token)?,
                text_or_none("options_json", options_json)?,
            )?;
            let lease = cache.cache.open(path, &options)?;
            let reader = jazmin_reader::of(lease.reader().clone());
            give(Box::into_raw(Box::new(jazmin_reader_lease { reader, lease })));
            Ok(())
        })
    }
}

/// The lease's reader, for the read functions (jazmin_describe, jazmin_query, jazmin_count and the rest). It is valid
/// until the lease is freed; do not free it with jazmin_reader_free. NULL for a NULL lease.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_cache_lease_reader(lease: *const jazmin_reader_lease) -> *const jazmin_reader {
    match unsafe { lease.as_ref() } {
        Some(lease) => &lease.reader,
        None => std::ptr::null(),
    }
}

/// Frees a lease and returns its reader to the cache for the next request. A reader whose lock was opened is not
/// kept. Freeing NULL does nothing.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_cache_lease_free(lease: *mut jazmin_reader_lease) {
    if !lease.is_null() {
        // SAFETY: a lease the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(lease) });
    }
}

/// Drops every reader the cache holds; one a lease still holds is dropped when its lease is freed. The cache stays
/// usable. Does nothing for a NULL cache.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_cache_clear(cache: *const jazmin_reader_cache) {
    if let Some(cache) = unsafe { cache.as_ref() } {
        cache.cache.clear();
    }
}

/// Frees a cache and drops the readers it holds; a lease still open goes on working and is freed on its own. Freeing
/// NULL does nothing.
#[no_mangle]
pub unsafe extern "C" fn jazmin_reader_cache_free(cache: *mut jazmin_reader_cache) {
    if !cache.is_null() {
        // SAFETY: a cache the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(cache) });
    }
}

/// What the file says, as JSON text. what is one of:
///
/// "file": {"tables": [{"name", "columns", "rowCount", "sortedBy", "sort", "indexes"}], "metadata", "links",
/// "encrypted", "kdfIterations" (a password file only), "readerFeatures", "writerFeatures", "created", "writtenAt"}, with what this key can see. A file's only
/// table may have no name: its name is then "". "writtenAt" is when the file was last appended to or, if it never was,
/// when it was created; an update writes the file again, and so gives it a new "created".
///
/// "files": the stored files, [{"path", "type", "size", "sha256", "lock", "actions", "groups", "groupActions",
/// "page"}]. "groups" is the file's file groups (the owner and single-key files only; "*" for everyone);
/// "groupActions" is each group's actions by name, for the owner of a shared file when they differ; "page" is the
/// file's page in the document (shared files, format 1.7). Each is left out when there is nothing to say, like "lock".
///
/// "locks": [{"id", "kind", "unlocked", "keyService"}].
///
/// "masked": the masked columns, [{"table", "column", "type", "group", "lock", "shown", "unmasked", "at"}].
///
/// "package": the settings for viewers, an object, or null.
///
/// "access": how the file is shared with access keys, or null for a file that is not. {"isOwner",
/// "visiblePartitions", "tables": [{"table", "partitionBy", "columnGroups", "visibleColumnGroups"}]}; with an access
/// key also "keyId" (the key's id, 16 hexadecimal digits), "online", "expires", "edit" (its limit on what it sends
/// back: {"columns", "add", "delete"}, those it has) and "editLost"; with the owner key also "grants": [{"keyId",
/// "rows", "columns", "label", "mode" ("offline" or "online"), "expires", "files", "edit", "editLost",
/// "editUnreadable"}], where "rows", "columns" and "files" are "*" or a list of names, and for each table
/// "groupColumns": {group: [column names]}. A grant is named by its key's id: no key is ever given.
///
/// "shapes": the saved export shapes, [{"name", "description", "default", "table", "shape"}].
///
/// A member that has nothing to say is left out. Programs must allow members they do not know.
#[no_mangle]
pub unsafe extern "C" fn jazmin_describe(
    reader: *const jazmin_reader,
    what: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let described = describe::describe(open(reader)?, text("what", what)?)?;
            give(buffer(described.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The file's versions, newest first (spec 11.3), as a JSON array in *out (its own jazmin_buffer, freed with
/// jazmin_buffer_free): each {"version" (0 is the full write, k the file after k appends), "writtenAt" (ISO 8601),
/// "note" (null when none), "rows": [{"table", "rows"}] (each table's live row count)}. Open an earlier version by
/// passing {"asOf": k} as the options_json of jazmin_open_path / jazmin_open_memory. For an access-controlled file
/// this needs the owner key. The same JSON the command-line tool's versions prints.
#[no_mangle]
pub unsafe extern "C" fn jazmin_versions(reader: *const jazmin_reader, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let versions = describe::versions(open(reader)?)?;
            give(buffer(versions.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The rows a query selects, as an Arrow IPC stream: read it with jazmin_stream_next. table may be NULL for the first.
///
/// query_json: {"filter": {"country": "ZA"}, "select": ["id", "name"], "offset": 0, "limit": 10, "reverse": false},
/// each optional; NULL for every row and column. The filter is JAZMIN's filter language, as in every other library.
/// reverse gives the last row first, and then offset and limit count from the end.
///
/// Masked columns come as the file stores them: for each, the columns that hold what it shows and what is not masked,
/// and the column itself once its lock is open. With "masked": "merge" in query_json each is one column, as viewers
/// show it and jazmin_export_csv writes it: a row's value when it is not masked there, or when the column's lock is
/// open, and else what its mask shows. "reveal" (with "merge") says which unlocked columns give their values: true
/// (when not given), false, or a list of column names. A column that may hold what a mask shows is text. select then
/// names columns of that view; the filter names the columns as the file stores them, as always. "masked": "raw" is
/// the same as not giving it.
#[no_mangle]
pub unsafe extern "C" fn jazmin_query(
    reader: *const jazmin_reader,
    table: *const c_char,
    query_json: *const c_char,
    out: *mut *mut jazmin_stream,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let table = open(reader)?.table(text_or_none("table", table)?)?;
            let (query, reveal) = request::query(text_or_none("query_json", query_json)?, true)?;
            let rows = Rows::Arrow(match &reveal {
                Some(reveal) => table.arrow_cursor_merged(&query, reveal)?,
                None => table.arrow_cursor(&query)?,
            });
            give(Box::into_raw(Box::new(jazmin_stream { table, rows })));
            Ok(())
        })
    }
}

/// The next piece of the stream: first the schema, then a batch of rows each time, then the mark that ends the stream.
/// After that mark len is 0. The pieces one after another are a whole Arrow IPC stream, which Arrow's libraries read.
/// Free each piece.
///
/// int is a 64-bit integer, float a double, datetime a timestamp in milliseconds (UTC), list a list and object a
/// struct. A decimal is its text ("12.50"), and a json value its JSON text.
///
/// The stream of jazmin_export_csv gives CSV text: the header and the first records, then more records each time,
/// until len is 0. A piece is whole records, and never ends inside one.
///
/// A stream that gave an error gives only errors after it: it is not whole.
#[no_mangle]
pub unsafe extern "C" fn jazmin_stream_next(stream: *mut jazmin_stream, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let stream = stream.as_mut().ok_or_else(|| invalid("stream is NULL"))?;
            let piece = match &mut stream.rows {
                Rows::Arrow(cursor) => stream.table.next_arrow(cursor)?,
                Rows::Csv(cursor) => stream.table.next_csv(cursor)?,
            };
            give(piece.map_or(EMPTY, buffer));
            Ok(())
        })
    }
}

/// Frees a stream, at its end or before.
#[no_mangle]
pub unsafe extern "C" fn jazmin_stream_free(stream: *mut jazmin_stream) {
    if !stream.is_null() {
        // SAFETY: a stream the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(stream) });
    }
}

/// The rows a query selects as CSV text (RFC 4180): read it with jazmin_stream_next, a piece at a time, so that a table
/// of any size is never held. table may be NULL for the first; query_json is as for jazmin_query, without "masked"
/// and "reveal": here they are options.
///
/// The first record is the header, the columns' names. A null is an empty field, and text that is empty is "". A field
/// is in quotes when it is empty, has a quote, a line end or the delimiter, or begins or ends with white space. A
/// datetime is ISO 8601 in UTC, binary is Base64, and a json, list or object value is its JSON text.
///
/// options_json: {"delimiter": ",", "newline": "\r\n", "masked": "merge", "reveal": true}, each optional, or NULL.
/// delimiter is one character; newline is "\r\n", "\n" or "\r". A masked column is written as one column, as viewers
/// show it: with its values when its lock is open (jazmin_unlock), else with what its mask shows. "reveal": false
/// writes what the mask shows also when the lock is open, and a list of column names reveals those only. "masked":
/// "raw" writes the columns as the file stores them, as jazmin_query gives them when it is not asked otherwise.
#[no_mangle]
pub unsafe extern "C" fn jazmin_export_csv(
    reader: *const jazmin_reader,
    table: *const c_char,
    query_json: *const c_char,
    options_json: *const c_char,
    out: *mut *mut jazmin_stream,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let table = open(reader)?.table(text_or_none("table", table)?)?;
            let (query, _) = request::query(text_or_none("query_json", query_json)?, false)?;
            let (delimiter, newline, reveal) = request::csv_out(text_or_none("options_json", options_json)?)?;
            let rows = Rows::Csv(table.csv_cursor(&query, &delimiter, &newline, reveal.as_ref())?);
            give(Box::into_raw(Box::new(jazmin_stream { table, rows })));
            Ok(())
        })
    }
}

/// How many rows a filter selects; every row with NULL. table may be NULL for the first.
#[no_mangle]
pub unsafe extern "C" fn jazmin_count(
    reader: *const jazmin_reader,
    table: *const c_char,
    filter_json: *const c_char,
    out: *mut u64,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, 0)?;
            let table = open(reader)?.table(text_or_none("table", table)?)?;
            let filter = text_or_none("filter_json", filter_json)?;
            let filter = filter.map(|text| request::json("filter_json", text)).transpose()?;
            give(table.count(filter.as_ref())?);
            Ok(())
        })
    }
}

/// One row by its number, from 0, as a whole Arrow IPC stream of one row. table may be NULL for the first.
#[no_mangle]
pub unsafe extern "C" fn jazmin_get_row(
    reader: *const jazmin_reader,
    table: *const c_char,
    row: u64,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let table = open(reader)?.table(text_or_none("table", table)?)?;
            give(buffer(table.arrow_row(row)?));
            Ok(())
        })
    }
}

/// A window of up to count LIVE rows starting at the start-th live row (from 0), as a whole Arrow IPC stream: a
/// convenience for reading a page of rows by its position, the same as jazmin_query with {"offset": start, "limit":
/// count} and the same bytes. These are logical positions: deleted rows are not counted and not given, as a query's
/// offset and limit are. This differs from jazmin_get_row, which takes a STORED row number and fails on a deleted
/// row; the two are not interchangeable. A start at or past the live row count gives a valid empty stream (the
/// schema, no rows); count is clamped to the live rows from start on, so it never fails on an overrun, and count 0
/// gives an empty stream. table may be NULL for the first.
#[no_mangle]
pub unsafe extern "C" fn jazmin_get_rows(
    reader: *const jazmin_reader,
    table: *const c_char,
    start: u64,
    count: u64,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let table = open(reader)?.table(text_or_none("table", table)?)?;
            give(buffer(table.arrow_rows(start, count)?));
            Ok(())
        })
    }
}

/// Runs an export shape over a table's rows, and gives its JSON or XML as text. table may be NULL for the first.
/// shape_json is the shape, an object; or the name of a saved shape as a JSON string ("\"invoice\""), which reads the
/// table it was saved for: table is then NULL.
///
/// options_json: {"filter": {...}, "format": "json" or "xml", "pretty": false, "root": "export"}, each optional, or
/// NULL. pretty is for JSON; root is the name of the outermost XML element.
#[no_mangle]
pub unsafe extern "C" fn jazmin_export(
    reader: *const jazmin_reader,
    table: *const c_char,
    shape_json: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let file = open(reader)?;
            let table = text_or_none("table", table)?;
            let shape = request::json("shape_json", text("shape_json", shape_json)?)?;
            let (options, root) = request::export_options(text_or_none("options_json", options_json)?)?;
            let exported = match (&shape, root) {
                (Json::String(_), _) if table.is_some() => {
                    return Err(invalid("A saved shape reads the table it was saved for: give no table with it"));
                }
                (Json::String(name), Some(root)) => file.reader.saved_shape_xml(name, &options, &root)?,
                (Json::String(name), None) => file.reader.saved_shape_json(name, &options)?,
                (shape, Some(root)) => file.table(table)?.shape_xml(shape, &options, &root)?,
                (shape, None) => file.table(table)?.shape_json(shape, &options)?,
            };
            give(buffer(exported.into_bytes()));
            Ok(())
        })
    }
}

/// A JSON Schema (draft 2020-12) describing the JSON that jazmin_export gives for a shape over the first table's rows
/// (spec 5.4, 10.4), as JSON text. shape_json is the shape, an object. No row is read: the shape is checked as
/// jazmin_export checks it (the first mistake is JAZMIN_VALIDATION naming its place), then its output is described.
/// Objects list every member as required and allow no others; a column's value has the column's JSON type, plus null
/// when the column is nullable, when it is a float (a value that is not finite is null), or when it is read from a set
/// that may be empty (the root). A link ($from) is described from the linked table, read with the same key. It is the
/// same schema in every JAZMIN library. Freed by jazmin_buffer_free.
#[no_mangle]
pub unsafe extern "C" fn jazmin_shape_schema(
    reader: *const jazmin_reader,
    shape_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let file = open(reader)?;
            let shape = request::json("shape_json", text("shape_json", shape_json)?)?;
            let schema = file.table(None)?.shape_schema(&shape)?;
            give(buffer(schema.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// A JSON Schema (draft 2020-12) describing one row of a table from its columns (spec 5.4), as JSON text. table may be
/// NULL for the first table. A property per column, nested lists and objects walked, every non-nullable column in
/// "required", and a nullable column (or a float, which is null when not finite) with null added to its type. Derived
/// from the columns the key sees: no row is read and no shape is checked, so it cannot fail for the schema itself. It
/// is the same schema in every JAZMIN library. Freed by jazmin_buffer_free.
#[no_mangle]
pub unsafe extern "C" fn jazmin_json_schema(
    reader: *const jazmin_reader,
    table: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let schema = open(reader)?.table(text_or_none("table", table)?)?.json_schema();
            give(buffer(schema.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The JSON Schema (draft 2020-12) of a shape saved in the file, by its name (spec 6.8): see jazmin_shape_schema. The
/// shape reads the table it was saved for. A name that is not among the shapes this key can see (jazmin_describe's
/// "shapes") is JAZMIN_VALIDATION. Freed by jazmin_buffer_free.
#[no_mangle]
pub unsafe extern "C" fn jazmin_saved_shape_schema(
    reader: *const jazmin_reader,
    name: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let schema = open(reader)?.reader.saved_shape_schema(text("name", name)?)?;
            give(buffer(schema.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The bytes of a stored file from start up to, not including, end; UINT64_MAX is its end. A whole file (start 0, end
/// UINT64_MAX) is checked against its SHA-256. A path this key does not see is JAZMIN_VALIDATION.
#[no_mangle]
pub unsafe extern "C" fn jazmin_read_file(
    reader: *const jazmin_reader,
    path: *const c_char,
    start: u64,
    end: u64,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let reader = &open(reader)?.reader;
            let path = text("path", path)?;
            give(buffer(match (start, end) {
                (0, u64::MAX) => reader.read_file(path)?,
                (start, end) => reader.read_file_range(path, start, (end != u64::MAX).then_some(end))?,
            }));
            Ok(())
        })
    }
}

/// Opens a stored file to stream block by block, holding about one block in memory rather than the whole file (which
/// jazmin_read_file holds). *out is a jazmin_file_stream, read with jazmin_file_next and freed with jazmin_file_free.
/// A path this key does not see (JAZMIN_VALIDATION) or a file behind a lock that is not open (JAZMIN_FILE_LOCKED) is
/// refused here, before any block is read, as jazmin_read_file would be. One file stream is for one thread at a time;
/// it goes on working after its reader is freed.
#[no_mangle]
pub unsafe extern "C" fn jazmin_open_file(
    reader: *const jazmin_reader,
    path: *const c_char,
    out: *mut *mut jazmin_file_stream,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let reader = &open(reader)?.reader;
            let path = text("path", path)?;
            let blocks = reader.open_file(path)?;
            give(Box::into_raw(Box::new(jazmin_file_stream { blocks })));
            Ok(())
        })
    }
}

/// The next block of a file stream, in out (its own jazmin_buffer, freed with jazmin_buffer_free): the blocks one
/// after another are the whole stored file, the same bytes jazmin_read_file gives. At the end out is an empty buffer
/// (len 0, data NULL) and the status is JAZMIN_OK, exactly as jazmin_stream_next ends. The file's SHA-256 is checked
/// once the last block has been read: a file that does not match it gives JAZMIN_FORMAT here, on the final step. A
/// stream that gave an error gives only the empty end after it.
#[no_mangle]
pub unsafe extern "C" fn jazmin_file_next(stream: *mut jazmin_file_stream, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let stream = stream.as_mut().ok_or_else(|| invalid("stream is NULL"))?;
            let block = stream.blocks.next().transpose()?;
            give(block.map_or(EMPTY, buffer));
            Ok(())
        })
    }
}

/// Frees a file stream, at its end or before.
#[no_mangle]
pub unsafe extern "C" fn jazmin_file_free(stream: *mut jazmin_file_stream) {
    if !stream.is_null() {
        // SAFETY: a file stream the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(stream) });
    }
}

/// Opens a lock, for as long as the reader is open: with a password, an unlock token ("jzf1-..."), or both, as its kind
/// in jazmin_describe's "locks" asks. The stored files behind it can then be read, and its masked columns are columns
/// of their tables. Streams that were open keep the columns they started with.
#[no_mangle]
pub unsafe extern "C" fn jazmin_unlock(
    reader: *const jazmin_reader,
    lock: *const c_char,
    password: *const c_char,
    unlock_token: *const c_char,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let file = open(reader)?;
            let lock = text("lock", lock)?;
            let (password, token) = (text_or_none("password", password)?, text_or_none("unlock_token", unlock_token)?);
            file.reader.unlock(lock, password, token)?;
            // The tables are opened again when they are next asked for, with the columns that were masked.
            file.tables.lock().unwrap_or_else(PoisonError::into_inner).clear();
            Ok(())
        })
    }
}

/// Reads and checks every part of the file: JAZMIN_FORMAT when any of it was changed or damaged. Gives JSON text:
/// {"checkedBy": "checksum", "encryption" or "signature", "sections", "bytes", "unusedBytes", "publisherBytes"}.
#[no_mangle]
pub unsafe extern "C" fn jazmin_verify(reader: *const jazmin_reader, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let verified = open(reader)?.reader.verify()?;
            give(buffer(describe::verified(&verified).to_string().into_bytes()));
            Ok(())
        })
    }
}

/// Like jazmin_verify, but a quick whole-file check: each section's CRC-32, envelope and codec without decompressing it.
/// The same JSON shape as jazmin_verify. A plain file is checked this way; an encrypted or signed file is checked the
/// same way either way.
#[no_mangle]
pub unsafe extern "C" fn jazmin_verify_quick(reader: *const jazmin_reader, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let verified = open(reader)?.reader.verify_quick()?;
            give(buffer(describe::verified(&verified).to_string().into_bytes()));
            Ok(())
        })
    }
}

/// Checks the links between the file's tables against the rows this key sees. Gives JSON text: [{"name", "from", "to",
/// "rows", "empty", "missing", "examples", "duplicateTargets", "duplicateExamples", "method"}], with at most limit
/// examples of each kind.
#[no_mangle]
pub unsafe extern "C" fn jazmin_check_links(reader: *const jazmin_reader, limit: u64, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let checked = describe::links_checked(open(reader)?, limit)?;
            give(buffer(checked.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// Checks who published a file. An unsigned file, a bad signature and a damaged file are answers, not errors. key and
/// password may be NULL: they are only used to read the signed facts of an encrypted file.
///
/// options_json: {"revocationList": "...", "statusAnswer": {"answer": "...", "nonce": "..."}}, each optional, or NULL.
///
/// Gives JSON text: {"status": "certified", "withdrawn", "superseded", "signed", "none", "invalid", "changed" or
/// "not-verified", "reason", "publisher", "code", "documentKind", "credential", "signedAt", "timestamp", "cosigners",
/// "facts", "factsNeedKey", "statusAnswer", "checkedAt"}. Who signed is given for a certified result only.
#[no_mangle]
pub unsafe extern "C" fn jazmin_verify_publisher(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let path = text("path", path)?;
            let options = request::publisher_options(
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                text_or_none("options_json", options_json)?,
            )?;
            let result = jazmin::verify_publisher(path, &options)?;
            give(buffer(describe::publisher(&result).to_string().into_bytes()));
            Ok(())
        })
    }
}

/// For this repository's tests only, in no header and in no library that is given out (the feature `test-roots` is off):
/// jazmin_verify_publisher trusting the certificates in `roots` (the test PKI of spec/fixtures/publisher), with the
/// identifiers under `arc`, at `at` in milliseconds since 1970.
#[cfg(feature = "test-roots")]
#[no_mangle]
pub unsafe extern "C" fn jazmin_test_verify_publisher(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    options_json: *const c_char,
    roots: *const jazmin_buffer,
    roots_len: usize,
    arc: *const c_char,
    at: i64,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let options = request::publisher_options(
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                text_or_none("options_json", options_json)?,
            )?;
            let roots = std::slice::from_raw_parts(roots, roots_len).iter();
            let roots: Vec<Vec<u8>> = roots.map(|root| std::slice::from_raw_parts(root.data, root.len).to_vec()).collect();
            let source = std::fs::read(text("path", path)?)?;
            let result = jazmin::verify_publisher_trusting(&source, &options, &roots, text("arc", arc)?, at)?;
            give(buffer(describe::publisher(&result).to_string().into_bytes()));
            Ok(())
        })
    }
}

/// A new secret, as text. what: "key" (a file's key, "jzk1-..."), "accessKey" ("jza1-...", of the owner key given),
/// "unlockToken" ("jzu1-...", for an online grant) or "fileUnlockToken" ("jzf1-...", for a lock). owner_key is the
/// file's key for "accessKey", and NULL for the others.
#[no_mangle]
pub unsafe extern "C" fn jazmin_generate(
    what: *const c_char,
    owner_key: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let made = match (text("what", what)?, text_or_none("owner_key", owner_key)?) {
                ("accessKey", Some(owner)) => jazmin::generate_access_key(owner)?,
                ("accessKey", None) => return Err(invalid("An access key is made with the file's key: owner_key is NULL")),
                (_, Some(_)) => return Err(invalid("owner_key is for \"accessKey\" only")),
                ("key", None) => jazmin::generate_key()?,
                ("unlockToken", None) => jazmin::generate_unlock_token()?,
                ("fileUnlockToken", None) => jazmin::generate_file_unlock_token()?,
                _ => return Err(invalid("what is \"key\", \"accessKey\", \"unlockToken\" or \"fileUnlockToken\"")),
            };
            give(buffer(made.into_bytes()));
            Ok(())
        })
    }
}

/// What a file says of itself with no key (spec 5.1): its id and what it uses. Reads the first 64 bytes and needs no
/// key, so a key service can see what a file is before it is asked for anything. out is JSON:
/// {"fileId", "version", "encrypted", "passwordProtected", "accessControlled", "appended"}, where fileId is 32
/// hexadecimal digits. Freed with jazmin_buffer_free. Safe from any thread.
#[no_mangle]
pub unsafe extern "C" fn jazmin_inspect(path: *const c_char, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let info = jazmin::inspect(text("path", path)?)?;
            let json = Json::Object(vec![
                ("fileId".to_owned(), Json::String(info.file_id)),
                ("version".to_owned(), Json::String(info.version.to_owned())),
                ("encrypted".to_owned(), Json::Bool(info.encrypted)),
                ("passwordProtected".to_owned(), Json::Bool(info.password_protected)),
                ("accessControlled".to_owned(), Json::Bool(info.access_controlled)),
                ("appended".to_owned(), Json::Bool(info.appended)),
            ]);
            give(buffer(json.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The id of an access key (jza1-...), as 16 hexadecimal digits: what names the key in a request to a key service,
/// where the key itself is not given. An id is not a secret. access_key is the key. out is the id as text, freed with
/// jazmin_buffer_free. Safe from any thread.
#[no_mangle]
pub unsafe extern "C" fn jazmin_access_key_id(access_key: *const c_char, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let id = jazmin::access_key_id(text("access_key", access_key)?)?;
            give(buffer(id.into_bytes()));
            Ok(())
        })
    }
}

/// The "now" of an options_json for jazmin_issue_unlock_token: milliseconds since 1970, or None for the clock.
fn issue_now(options: Option<&str>) -> Result<Option<i64>, Error> {
    const NAME: &str = "options_json";
    let mut now = None;
    for (member, value) in request::members(NAME, options, &["now"])? {
        match (member.as_str(), value) {
            ("now", Json::Number(text)) => {
                now = Some(
                    text.parse::<i64>()
                        .map_err(|_| request::wrong(NAME, "now", "a whole number of milliseconds since 1970"))?,
                );
            }
            _ => return Err(request::wrong(NAME, "now", "a whole number of milliseconds since 1970")),
        }
    }
    Ok(now)
}

/// The unlock token of an online key, for a key service to hand to the person who holds the key (spec 7.7), when the
/// file grants the key and the grant's time has not passed. owner_key is the file's key; access_key is the key
/// (jza1-...) or its id. options_json is NULL or {"now": <milliseconds since 1970>}, the time to check the grant's
/// expiry at. out is the token as text (jzu1-...) and nothing else, freed with jazmin_buffer_free. An offline key, or
/// one with no grant here, is JAZMIN_VALIDATION; a grant whose time has passed is JAZMIN_ACCESS_EXPIRED.
#[no_mangle]
pub unsafe extern "C" fn jazmin_issue_unlock_token(
    path: *const c_char,
    owner_key: *const c_char,
    access_key: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let now = issue_now(text_or_none("options_json", options_json)?)?;
            let token = jazmin::issue_unlock_token(text("path", path)?, text("owner_key", owner_key)?, text("access_key", access_key)?, now)?;
            give(buffer(token.into_bytes()));
            Ok(())
        })
    }
}

/// The unlock tokens of a file's online keys, for a key service to store (spec 7.7), in the file's order of grants.
/// owner_key is the file's key. The tokens (secrets) are put in `made` under the names "unlockToken.0",
/// "unlockToken.1", ... (get each with jazmin_secrets_get); out is JSON [{"keyId", "label", "expires", "token"},
/// ...], where "token" is the name in `made` and "expires" is a datetime as jazmin_describe gives, or null. Freed
/// with jazmin_buffer_free. Safe from any thread.
#[no_mangle]
pub unsafe extern "C" fn jazmin_list_unlock_tokens(
    path: *const c_char,
    owner_key: *const c_char,
    made: *mut jazmin_secrets,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let made = made.as_mut().ok_or_else(|| invalid("made is NULL"))?;
            let tokens = jazmin::list_unlock_tokens(text("path", path)?, text("owner_key", owner_key)?)?;
            let mut list = Vec::with_capacity(tokens.len());
            for (i, info) in tokens.into_iter().enumerate() {
                let name = format!("unlockToken.{i}");
                made.values.insert(name.clone(), info.token);
                list.push(Json::Object(vec![
                    ("keyId".to_owned(), Json::String(info.key_id)),
                    ("label".to_owned(), info.label.map_or(Json::Null, Json::String)),
                    ("expires".to_owned(), info.expires.map_or(Json::Null, |ms| Json::String(datetime_text(ms)))),
                    ("token".to_owned(), Json::String(name)),
                ]));
            }
            give(buffer(Json::Array(list).to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The access key a shared file grants, found by the key's id (or the key itself) among the owner directory's grants
/// (spec 7.8): for example to see whose grant sent a change file back. owner_key is the file's key; access_key is the
/// key (jza1-...) or its id. out is the access key as text (jza1-...) and nothing else, freed with jazmin_buffer_free.
#[no_mangle]
pub unsafe extern "C" fn jazmin_access_key_of(
    path: *const c_char,
    owner_key: *const c_char,
    access_key: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let key = jazmin::access_key_of(text("path", path)?, text("owner_key", owner_key)?, text("access_key", access_key)?)?;
            give(buffer(key.into_bytes()));
            Ok(())
        })
    }
}

/// The unlock tokens of the online locks on a file's stored files (spec 6.8.1), for a key service to store, by lock
/// id. owner_key is the file's key. The tokens (secrets) are put in `made` under the names "fileUnlockToken.0",
/// "fileUnlockToken.1", ... (get each with jazmin_secrets_get); out is JSON [{"lockId", "kind", "keyService",
/// "token"}, ...], where "kind" is "online" or "both", "keyService" is the address the lock names or null, and
/// "token" is the name in `made`. A password lock has none. Freed with jazmin_buffer_free. Safe from any thread.
#[no_mangle]
pub unsafe extern "C" fn jazmin_list_file_unlock_tokens(
    path: *const c_char,
    owner_key: *const c_char,
    made: *mut jazmin_secrets,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let made = made.as_mut().ok_or_else(|| invalid("made is NULL"))?;
            let tokens = jazmin::list_file_unlock_tokens(text("path", path)?, text("owner_key", owner_key)?)?;
            let mut list = Vec::with_capacity(tokens.len());
            for (i, info) in tokens.into_iter().enumerate() {
                let name = format!("fileUnlockToken.{i}");
                made.values.insert(name.clone(), info.token);
                list.push(Json::Object(vec![
                    ("lockId".to_owned(), Json::String(info.lock_id)),
                    ("kind".to_owned(), Json::String(info.kind.name().to_owned())),
                    ("keyService".to_owned(), info.key_service.map_or(Json::Null, Json::String)),
                    ("token".to_owned(), Json::String(name)),
                ]));
            }
            give(buffer(Json::Array(list).to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The unlock token (jzf1-...) of one online lock, which a key service hands to a person who passed its checks;
/// jazmin_unlock opens the lock with it. owner_key is the file's key. out is the token as text and nothing else,
/// freed with jazmin_buffer_free. A password lock, or a lock that is not there, is JAZMIN_VALIDATION.
#[no_mangle]
pub unsafe extern "C" fn jazmin_issue_file_unlock_token(
    path: *const c_char,
    owner_key: *const c_char,
    lock_id: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let token = jazmin::issue_file_unlock_token(text("path", path)?, text("owner_key", owner_key)?, text("lock_id", lock_id)?)?;
            give(buffer(token.into_bytes()));
            Ok(())
        })
    }
}

/// An empty set of secrets. One set is for one thread at a time.
#[no_mangle]
pub unsafe extern "C" fn jazmin_secrets_new(out: *mut *mut jazmin_secrets, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            give(Box::into_raw(Box::new(jazmin_secrets { values: HashMap::new() })));
            Ok(())
        })
    }
}

/// Puts a secret in the set under a name of the caller's choice. Both texts are copied. A name that is there already
/// is refused, as is an empty one.
#[no_mangle]
pub unsafe extern "C" fn jazmin_secrets_set(
    secrets: *mut jazmin_secrets,
    name: *const c_char,
    value: *const c_char,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let secrets = secrets.as_mut().ok_or_else(|| invalid("secrets is NULL"))?;
            let (name, value) = (text("name", name)?, text("value", value)?);
            // Neither text is in a message: a caller may have given them the wrong way round.
            if name.is_empty() {
                return Err(invalid("A secret's name is not empty"));
            }
            if secrets.values.contains_key(name) {
                return Err(invalid("The secrets have that name already"));
            }
            secrets.values.insert(name.to_owned(), value.to_owned());
            Ok(())
        })
    }
}

/// A secret of the set, as text, by its name: for the secrets that a function put there
/// (jazmin_rotate_owner_key). A name the set has not is refused, and the message does not repeat it.
#[no_mangle]
pub unsafe extern "C" fn jazmin_secrets_get(
    secrets: *const jazmin_secrets,
    name: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let secrets = secrets.as_ref().ok_or_else(|| invalid("secrets is NULL"))?;
            // The name is not in the message: it may be a secret that was given in its place.
            let value = secrets
                .values
                .get(text("name", name)?)
                .ok_or_else(|| invalid("The secrets have no secret of that name"))?;
            give(buffer(value.clone().into_bytes()));
            Ok(())
        })
    }
}

/// Frees a set of secrets. A writer that was made with it goes on working: it copied what it needs.
#[no_mangle]
pub unsafe extern "C" fn jazmin_secrets_free(secrets: *mut jazmin_secrets) {
    if !secrets.is_null() {
        // SAFETY: a set the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(secrets) });
    }
}

/// The columns of a table made for Arrow data, as the JSON that jazmin_create takes for "columns", from the start of
/// an Arrow IPC stream: its schema, and more may follow. The caller may change them before giving them: a description,
/// an index.
///
/// Int of 8 to 64 bits becomes int, a floating point number float, Utf8 string, Binary binary, a Timestamp with a time
/// zone datetime, Decimal of 128 bits decimal, a List list and a Struct object. A type that has none is
/// JAZMIN_VALIDATION, by its name.
#[no_mangle]
pub unsafe extern "C" fn jazmin_arrow_columns(data: *const u8, len: usize, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let columns = write::arrow_columns(bytes_of("data", data, len)?)?;
            let columns = Json::Array(columns.iter().map(describe::column).collect());
            give(buffer(columns.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The columns of a table made for CSV text, as the JSON that jazmin_create takes for "columns": [{"name", "type",
/// "nullable"}]. The text is data and len; or, when from_path is not NULL, that of the file on disk, which is read a
/// block at a time (data is then NULL and len 0). All of the text is read: a column's type is that of every value in it.
///
/// The first record is the header, the names of the columns; a name left out is column1, column2 and so on, by its
/// place. A column is an int, a float or a bool when every value in it is one (whole numbers among other numbers make
/// a float; true and false in any case make a bool), and else a string. It is nullable when a record has no value in
/// it: an unquoted empty field is null, and "" is the empty text. The text is UTF-8; a byte order mark is passed over.
///
/// options_json: {"delimiter": ",", "inferTypes": true}, each optional, or NULL. delimiter is one character. With
/// "inferTypes": false every column is a string, which keeps a value such as 0042 as it is. The caller may change the
/// columns before giving them: a decimal, a datetime, a description, an index.
#[no_mangle]
pub unsafe extern "C" fn jazmin_csv_columns(
    data: *const u8,
    len: usize,
    from_path: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let (delimiter, infer) = request::csv_in(text_or_none("options_json", options_json)?, true)?;
            let columns = match text_or_none("from_path", from_path)? {
                Some(_) if len > 0 => return Err(invalid("Give the CSV text (data and len) or from_path, not both")),
                Some(from) => jazmin::csv_columns(std::fs::File::open(from)?, delimiter, infer)?,
                None => jazmin::csv_columns(bytes_of("data", data, len)?, delimiter, infer)?,
            };
            let columns = Json::Array(columns.iter().map(describe::column).collect());
            give(buffer(columns.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The columns of a table made for JSON text, as the JSON that jazmin_create takes for "columns": [{"name", "type",
/// "nullable"}]. The text is data and len; or, when from_path is not NULL, that of the file on disk (data is then NULL
/// and len 0). All of it is read: a JSON file is read whole. The JSON is an array of objects, JSON Lines, or a single
/// object.
///
/// A column's type is worked out from the objects: int, float, bool or string, a nested array or object as json, and a
/// mix that no scalar type holds as json. The columns are in the order the objects first show them, and one is nullable
/// when an object leaves it out or gives it null. The text is UTF-8; one whose bytes are not is refused.
///
/// options_json: {"detectDates": true}, optional, or NULL. With it an ISO 8601 string is read as a datetime. The caller
/// may change the columns before giving them: a decimal, a description, an index.
#[no_mangle]
pub unsafe extern "C" fn jazmin_json_columns(
    data: *const u8,
    len: usize,
    from_path: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let detect_dates = request::json_in(text_or_none("options_json", options_json)?)?;
            let columns = match text_or_none("from_path", from_path)? {
                Some(_) if len > 0 => return Err(invalid("Give the JSON text (data and len) or from_path, not both")),
                // Streamed a block at a time, so a file of any size is never held.
                Some(from) => jazmin::json_columns(std::fs::File::open(from)?, detect_dates)?,
                None => jazmin::json_columns(bytes_of("data", data, len)?, detect_dates)?,
            };
            let columns = Json::Array(columns.iter().map(describe::column).collect());
            give(buffer(columns.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// The columns of a table made for XML text (spec 10.3), as the JSON that jazmin_create takes for "columns": [{"name",
/// "type", "nullable"}]. The text is data and len; or, when from_path is not NULL, that of the file on disk (data is
/// then NULL and len 0). All of it is read, a block at a time: a column's type is that of every value in it. The file
/// is never held in memory, so a file of any size is read.
///
/// The text has the canonical tabular shape: a root element with one element for each row (<jazmin><row>...</row>...),
/// and in a row one element for each value, the element's name its column's name (<name>Ann</name>). The columns are in
/// the order the rows first show them, and one is nullable when a row leaves it out or it is first seen after the first
/// row. A column is an int, a float or a bool when every value in it is one (whole numbers among other numbers make a
/// float), and else a string. The text is UTF-8; one whose bytes are not is refused, as is a DOCTYPE and text that is
/// not well-formed XML.
///
/// options_json: {"inferTypes": true}, optional, or NULL. With "inferTypes": false every column is a string, which
/// keeps a value such as 0042 as it is. The caller may change the columns before giving them: a decimal, a datetime, a
/// description, an index.
#[no_mangle]
pub unsafe extern "C" fn jazmin_xml_columns(
    data: *const u8,
    len: usize,
    from_path: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let infer = request::xml_in(text_or_none("options_json", options_json)?)?;
            let columns = match text_or_none("from_path", from_path)? {
                Some(_) if len > 0 => return Err(invalid("Give the XML text (data and len) or from_path, not both")),
                Some(from) => jazmin::xml_columns(std::fs::File::open(from)?, infer)?,
                None => jazmin::xml_columns(bytes_of("data", data, len)?, infer)?,
            };
            let columns = Json::Array(columns.iter().map(describe::column).collect());
            give(buffer(columns.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// Starts a new file at path. key and password may be NULL: give one of them to encrypt the file. secrets may be NULL.
///
/// Nothing is at path until jazmin_writer_finish: the file is written beside it, under another name, and takes its
/// place when it is whole. A file that was at path is there, as it was, until then, and if the writer is given up.
///
/// options_json: {"columns": [...]} for one table with no name, or {"tables": [{"name", "columns", "sortedBy"}]}; and
/// "sortedBy" (with "columns"), "metadata", "links", "codec" ("deflate" or "none"), "level" (0 to 10), "chunkRows",
/// "chunkBytes", "kdfIterations", "compactIndexes". A column is {"name", "type", "nullable", "description",
/// "attributes", "item", "fields", "index"}, as jazmin_describe gives it; "index" is a list of "sorted" and "trigram".
/// "sortedBy" is a list of column names, or of {"column", "nocase", "natural"}.
///
/// A file shared with access keys: key is then its owner key, and options_json has "access": {"partitionBy",
/// "columnGroups": {"pay": ["salary"]}, "grants": [{"key", "rows", "columns", "files", "label", "expires",
/// "unlockToken", "edit": {"columns", "add", "delete"}}]}. "rows", "columns" and "files" are "*" or a list of names;
/// "expires" is in milliseconds since 1970. With "tables", each table has its own "partitionBy" and "columnGroups".
/// "regroup": true stores rows that come with their partitions mixed grouped by partition.
///
/// "locks": [{"id", "password", "unlockToken", "iterations", "keyService"}] are the locks of stored files and masked
/// columns. A column's "mask": {"lock", "show", "rows"} masks it until its lock is opened; "show" is "none",
/// {"last": 4}, {"first": 1, "last": 2}, {"keepFormat": true, "last": 4} or {"column": "name"}, and "rows" a filter.
///
/// "package" is the document's settings and "shapes" its saved shapes ([{"name", "shape", "description", "default",
/// "table", "groups"}]), both as jazmin_describe gives them.
///
/// Never put a key, a password or a token in options_json. A grant's "key" and "unlockToken", and a lock's "password"
/// and "unlockToken", each hold the name the secret was given under in secrets (jazmin_secrets_set). The writer copies
/// what it needs: the secrets may be freed once it is made.
///
/// One writer is for one thread at a time.
#[no_mangle]
pub unsafe extern "C" fn jazmin_create(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    secrets: *const jazmin_secrets,
    options_json: *const c_char,
    out: *mut *mut jazmin_writer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let path = text("path", path)?;
            let options = create::create_options(
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                secrets.as_ref().map(|secrets| &secrets.values),
                text("options_json", options_json)?,
            )?;
            let file = write::NewFile::create(path, options)?;
            give(Box::into_raw(Box::new(jazmin_writer {
                to: Target::New(Box::new(file)),
            })));
            Ok(())
        })
    }
}

/// Starts an append: rows added to the file at path, after its last version, without writing it again. key or password
/// is the file's, or both NULL; a file shared with access keys takes its owner key. secrets may be NULL.
///
/// The file's lock (the file <path>.lock) is taken here and held until jazmin_writer_finish, or until the writer is
/// freed: another append or update of the file fails meanwhile. The rows and files that are given are held in memory
/// until jazmin_writer_finish, which appends them. Until then, and if the writer is given up, the file is as it was.
///
/// options_json, or NULL: {"table", "keyColumns", "delete", "metadata", "removeFiles", "grants", "columns", "codec",
/// "level", "chunkRows", "chunkBytes", "now"}, each optional. "table" is the table added to, the first when left out.
/// "keyColumns" are the columns that identify a row for the rows given as "upsert". "delete" is a filter: the rows to
/// delete. "metadata" has members that replace the metadata's, or are added to it. "removeFiles" are the paths of
/// stored files to leave out. "grants", in a shared file, are keys granted access, or more of it, each as in
/// jazmin_create's "access", with its key by its name in secrets. "columns" are the whole definitions of list and
/// object columns that are given new fields. "now" is the append's time in milliseconds since 1970 (the clock when
/// left out), used for the version's modified time and to measure grant expiry: set it to write a reproducible file,
/// as the JavaScript and .NET libraries' "now" option does.
#[no_mangle]
pub unsafe extern "C" fn jazmin_append(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    secrets: *const jazmin_secrets,
    options_json: *const c_char,
    out: *mut *mut jazmin_writer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let append = appending::Appender::open(
                text("path", path)?,
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                secrets.as_ref().map(|secrets| &secrets.values),
                text_or_none("options_json", options_json)?,
            )?;
            give(Box::into_raw(Box::new(jazmin_writer {
                to: Target::Append(Box::new(append)),
            })));
            Ok(())
        })
    }
}

/// Starts an update: the file at path written again, with changes. key or password is the file's, or both NULL; a
/// file shared with access keys takes its owner key. secrets may be NULL.
///
/// The file's lock is taken and held as for jazmin_append. The rows and files that are given are held in memory until
/// jazmin_writer_finish, which writes the new version beside the file and puts it in its place. Until then, and if
/// the writer is given up or the update fails, the file is as it was.
///
/// options_json, or NULL to write the file again as it is: {"tables": {"people": {...}}, "addTables", "removeTables",
/// "renameTables": {"people": "staff"}, "links", "metadata", "removeFiles", "package", "addShapes", "removeShapes",
/// "grants", "revoke", "locks", "removeLocks", "codec", "level", "chunkRows", "chunkBytes", "compactIndexes"}.
///
/// "tables" has each table's changes by the name it has now ("" for a table with no name): {"delete": a filter,
/// "set": {"status": "closed"}, "where": a filter for the rows that are set ({} for every row), "keyColumns" for the
/// rows given as "upsert", "sortedBy", "indexes": {"name": ["sorted", "trigram"]}, "columns" (lists and objects given
/// new fields), "masks": {"card": {"lock", "show", "rows"}, "iban": null} (null takes a mask away, as "unmask":
/// ["iban"] does)}. A value in "set" is as filters have it: a decimal as text, an int as a number or as text, a
/// datetime as ISO 8601 text, binary as Base64.
///
/// "addTables" are tables as in jazmin_create's "tables"; "package", "locks" and a grant as in jazmin_create, a lock
/// also with "online": true to go on with the unlock token it has. "revoke" is a list of access keys, and like a
/// grant's "key" each is the name it was given under in secrets.
#[no_mangle]
pub unsafe extern "C" fn jazmin_update(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    secrets: *const jazmin_secrets,
    options_json: *const c_char,
    out: *mut *mut jazmin_writer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let update = updating::Updater::open(
                text("path", path)?,
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                secrets.as_ref().map(|secrets| &secrets.values),
                text_or_none("options_json", options_json)?,
            )?;
            give(Box::into_raw(Box::new(jazmin_writer {
                to: Target::Update(Box::new(update)),
            })));
            Ok(())
        })
    }
}

/// Sets a progress callback on a writer, for a long write: see jazmin_progress for what it hears and how it stops the
/// write. Set it after jazmin_create (before the first rows, so the whole write is reported), jazmin_append or
/// jazmin_update, and before jazmin_writer_finish. callback may be NULL to report nothing (for an append or an update;
/// a new file keeps the callback it was last given). ctx is passed back to the callback unchanged, or may be NULL. A
/// write stopped by the callback gives JAZMIN_VALIDATION from the call that was writing, and leaves the file as it was.
#[no_mangle]
pub unsafe extern "C" fn jazmin_writer_on_progress(
    writer: *mut jazmin_writer,
    callback: jazmin_progress,
    ctx: *mut c_void,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let writer = writer.as_mut().ok_or_else(|| invalid("writer is NULL"))?;
            let progress = callback.map(|callback| ProgressCb { callback, ctx });
            match &mut writer.to {
                Target::New(file) => file.on_progress(progress)?,
                Target::Append(append) => append.on_progress(progress),
                Target::Update(update) => update.on_progress(progress),
            }
            Ok(())
        })
    }
}

/// A piece of an Arrow IPC stream with rows for a table; table may be NULL for the first, or the only one. The pieces
/// may be cut anywhere, a message need not be whole in one call, and the mark that ends the stream may be left out.
/// Another stream for the same table may follow one that has ended.
///
/// how is "insert"; in an append or an update also "upsert": the row replaces the rows with the same values in the
/// "keyColumns" of the options (in an update, of the table's changes), or is added when there are none. The rows to insert and those to upsert are two streams: pieces of
/// the one may come between pieces of the other.
///
/// In a new file, rows go to one table after another, in any order: once rows are given for another table, the one
/// before takes no more. A table that is given no rows is written with none. An append is to one table: table is NULL
/// or its name. An update takes rows for any table of the file, by the name it has now or the one the update gives
/// it, and rows to insert for the tables it adds, in any order. An Arrow column is written to the column of its name, and a column the Arrow data has not is null; a
/// value of another type is taken when nothing is lost.
///
/// After an error the writer takes nothing more: free it. Nothing is left of a new file, and a file that was being
/// appended to is as it was.
#[no_mangle]
pub unsafe extern "C" fn jazmin_writer_rows(
    writer: *mut jazmin_writer,
    table: *const c_char,
    how: *const c_char,
    data: *const u8,
    len: usize,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let writer = writer.as_mut().ok_or_else(|| invalid("writer is NULL"))?;
            let (table, how) = (text_or_none("table", table)?, text("how", how)?);
            let data = write::Piece::Arrow(bytes_of("data", data, len)?);
            match &mut writer.to {
                Target::New(file) => file.rows(table, how, data),
                Target::Append(append) => append.rows(table, how, data),
                Target::Update(update) => update.rows(table, how, data),
            }
        })
    }
}

/// A piece of CSV text (RFC 4180, UTF-8) with rows for a table: what jazmin_writer_rows is for Arrow data, and table
/// and how are as there. The text may be cut anywhere: a record, a quoted field or a character need not be whole in
/// one call. The rows of the records that are whole are taken with each call, so text of any size is never held.
///
/// CSV has no mark for its end: after the last piece, a call with data NULL (and len 0) ends the text, and its last
/// record need not end with a line end. Text that is not ended is refused by jazmin_writer_finish, by rows for another
/// table of a new file, and by jazmin_writer_rows for the same rows. Another text may follow one that has ended. A
/// piece of no bytes (len 0, data not NULL) is nothing; text that is ended with nothing in it has no header, and is
/// refused as such.
///
/// The first record of each text is its header: it names the table's columns its fields are of, in any order, and a
/// column it leaves out is null. An unquoted empty field is null, and "" is the empty text. A record may have fewer
/// fields than the header, not more. A value is read as its column's type: an int, a float, true or false in any
/// case, a decimal as its digits, a datetime as ISO 8601 with Z or an offset, binary as Base64, json as JSON text. A
/// value that is not of its column's type is JAZMIN_VALIDATION, with its line and its column. List and object columns
/// are not read from CSV.
///
/// options_json: {"delimiter": ","}, or NULL for a comma: one character, the same with every piece of a text.
///
/// After an error from the text the writer takes nothing more: free it. An error in the call itself (an option, how,
/// a table that is not there) changes nothing, and the writer goes on.
#[no_mangle]
pub unsafe extern "C" fn jazmin_writer_csv(
    writer: *mut jazmin_writer,
    table: *const c_char,
    how: *const c_char,
    data: *const u8,
    len: usize,
    options_json: *const c_char,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let writer = writer.as_mut().ok_or_else(|| invalid("writer is NULL"))?;
            let (table, how) = (text_or_none("table", table)?, text("how", how)?);
            let (delimiter, _) = request::csv_in(text_or_none("options_json", options_json)?, false)?;
            let data = match (data.is_null(), len) {
                (true, 0) => None,
                (true, _) => return Err(invalid("data is NULL, which ends the text: len is then 0")),
                (false, _) => Some(bytes_of("data", data, len)?),
            };
            let data = write::Piece::Csv(data, delimiter);
            match &mut writer.to {
                Target::New(file) => file.rows(table, how, data),
                Target::Append(append) => append.rows(table, how, data),
                Target::Update(update) => update.rows(table, how, data),
            }
        })
    }
}

/// JSON (spec 10.1, UTF-8) with rows for a table: what jazmin_writer_csv is for CSV, but, like jazmin_writer_xml, the
/// JSON may be streamed from a file. Give it whole in one call as bytes (data and len, from_path NULL), or stream it
/// from from_path a block at a time (data NULL, len 0), so that a file of any size is never held. table and how are as
/// for jazmin_writer_csv. Giving both the bytes and from_path is refused. The JSON is an array of objects, JSON Lines,
/// or a single object.
///
/// Each object is a row; a member is a column by its name, read as the column's type; a member that is no column is
/// left out, and a column an object leaves out is null. A value that is not of its column's type is JAZMIN_VALIDATION,
/// with its row and its column. A document whose bytes are not UTF-8 is refused. No options are read when the rows are
/// written (detectDates is for jazmin_json_columns).
///
/// After an error from the JSON the writer takes nothing more: free it. An error in the call itself (a table that is
/// not there, a from_path that can't be opened) changes nothing, and the writer goes on.
#[no_mangle]
pub unsafe extern "C" fn jazmin_writer_json(
    writer: *mut jazmin_writer,
    table: *const c_char,
    how: *const c_char,
    from_path: *const c_char,
    data: *const u8,
    len: usize,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let writer = writer.as_mut().ok_or_else(|| invalid("writer is NULL"))?;
            let (table, how) = (text_or_none("table", table)?, text("how", how)?);
            let from = text_or_none("from_path", from_path)?;
            if from.is_some() && len > 0 {
                return Err(invalid("Give the JSON (data and len) or from_path, not both"));
            }
            let source = match from {
                Some(from) => write::Input::File(std::fs::File::open(from)?),
                None => write::Input::Bytes(bytes_of("data", data, len)?),
            };
            let data = write::Piece::Json(source);
            match &mut writer.to {
                Target::New(file) => file.rows(table, how, data),
                Target::Append(append) => append.rows(table, how, data),
                Target::Update(update) => update.rows(table, how, data),
            }
        })
    }
}

/// XML (spec 10.3) with rows for a table: what jazmin_writer_json is for JSON, but the XML may be streamed from a file.
/// Give it whole in one call as bytes (data and len, from_path NULL), or stream it from from_path a block at a time
/// (data NULL, len 0), so that a file of any size is never held. table and how are as for jazmin_writer_json. Giving
/// both the bytes and from_path is refused.
///
/// The XML has the canonical tabular shape: a root element with one element for each row, and in a row one element for
/// each value, the element's name the column it is of (<jazmin><row><name>Ann</name>...</row></jazmin>). An element that
/// is no column is left out, and a column no row has is null. A value that is not of its column's type is
/// JAZMIN_VALIDATION, with its row and its column; list and object columns are not read from XML. A DOCTYPE, text that
/// is not well-formed XML, and text whose bytes are not UTF-8 are refused. No options are read when the rows are
/// written (inferTypes is for jazmin_xml_columns).
///
/// After an error from the XML the writer takes nothing more: free it. An error in the call itself (a table that is
/// not there, a from_path that can't be opened) changes nothing, and the writer goes on.
#[no_mangle]
pub unsafe extern "C" fn jazmin_writer_xml(
    writer: *mut jazmin_writer,
    table: *const c_char,
    how: *const c_char,
    from_path: *const c_char,
    data: *const u8,
    len: usize,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let writer = writer.as_mut().ok_or_else(|| invalid("writer is NULL"))?;
            let (table, how) = (text_or_none("table", table)?, text("how", how)?);
            let from = text_or_none("from_path", from_path)?;
            if from.is_some() && len > 0 {
                return Err(invalid("Give the XML (data and len) or from_path, not both"));
            }
            let source = match from {
                Some(from) => write::Input::File(std::fs::File::open(from)?),
                None => write::Input::Bytes(bytes_of("data", data, len)?),
            };
            let data = write::Piece::Xml(source);
            match &mut writer.to {
                Target::New(file) => file.rows(table, how, data),
                Target::Append(append) => append.rows(table, how, data),
                Target::Update(update) => update.rows(table, how, data),
            }
        })
    }
}

/// Stores a file in the file. file_json: {"path", "type", "groups", "actions", "pdf", "lock", "groupActions", "page"}:
/// its path in the file, and when wanted its media type, the file groups that see it ("*" or a list), what viewers may
/// do with it ({"save": false}), the page settings for its PDFs, and the id of the lock (one of the options' "locks")
/// that must be opened before it is read. A shared (access-controlled) file may also give "groupActions", each file
/// group's actions by name in place of "actions" for that group ({"ZA": {"print": false}}), and "page", that the file
/// is a page of the document ({"title", "online", "table", "pdf", "actions", "order"}); both are refused on a file
/// that is not shared (format 1.7, spec 6.8).
///
/// Its bytes are data and len; or, when from_path is not NULL, those of that file on disk, which is read a block at a
/// time (data is then NULL and len 0). It may be called at any time before jazmin_writer_finish, between rows too.
///
/// In a new file: a file that is refused as not fit to store (JAZMIN_VALIDATION), or whose from_path can't be opened
/// (JAZMIN_IO), is not stored, and the writer goes on. After any other error the writer takes nothing more: free it.
///
/// In an append or an update the file is kept until jazmin_writer_finish, which is where one that can't be stored is
/// refused, and nothing is changed then. A file whose path is stored already takes its place.
#[no_mangle]
pub unsafe extern "C" fn jazmin_writer_file(
    writer: *mut jazmin_writer,
    file_json: *const c_char,
    data: *const u8,
    len: usize,
    from_path: *const c_char,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let writer = writer.as_mut().ok_or_else(|| invalid("writer is NULL"))?;
            let file = shared::store_file(text("file_json", file_json)?)?;
            let from = text_or_none("from_path", from_path)?;
            if from.is_some() && len > 0 {
                return Err(invalid("Give the file's bytes (data and len) or from_path, not both"));
            }
            let data = if from.is_some() { &[][..] } else { bytes_of("data", data, len)? };
            match &mut writer.to {
                Target::New(to) => to.file(&file, data, from),
                Target::Append(append) => append.file(file, data, from),
                Target::Update(update) => update.file(file, data, from),
            }
        })
    }
}

/// Does the work. A new file is ended, flushed to storage and put at its path; an append is added to its file, an
/// update writes its file again, and the file's lock is given back. Gives what was done as JSON text: [{"table", "rowCount", "inserted", "updated",
/// "deleted"}], a table with no name as ""; for an append also "appendCount" (the file's appends since it was last
/// written whole), "deletedRowCount" (the table's deleted rows, which stay in the file until then) and
/// "expiredGrantsRemoved"; for an update every table of the file as it is afterwards. The writer takes nothing more, also after an error, and is still to be freed.
#[no_mangle]
pub unsafe extern "C" fn jazmin_writer_finish(writer: *mut jazmin_writer, out: *mut jazmin_buffer, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let writer = writer.as_mut().ok_or_else(|| invalid("writer is NULL"))?;
            let done = match &mut writer.to {
                Target::New(file) => file.finish(),
                Target::Append(append) => append.finish(),
                Target::Update(update) => update.finish(),
            }?;
            give(buffer(done.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// Writes the file at path again in full (spec 11.1): the rows that appends deleted or replaced are left out, the
/// versions before the last are gone, and each index is one piece again. It is an update with no changes, with the
/// size of the file before and after, read while the file's lock is held so that they are of the version read and the
/// version written. key or password is what opens the file (both NULL for a file with neither; a shared file takes its
/// owner key as key). options_json is NULL or the file-wide options to write with: {"codec", "level", "chunkRows",
/// "chunkBytes", "compactIndexes", "regroup"}. "regroup": true stores each partition's rows together (a file shared
/// with access keys, with no sort order or sorted by its partition column first), merging the many small chunks that
/// appends from different keys leave behind. out is JSON {"tables": [...], "bytesBefore", "bytesAfter"}, where tables is
/// as jazmin_writer_finish gives it for an update. Freed with jazmin_buffer_free. One writer at a time: another at work
/// is JAZMIN_FILE_LOCKED.
#[no_mangle]
pub unsafe extern "C" fn jazmin_compact(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let update = updating::compact_options(
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                text_or_none("options_json", options_json)?,
            )?;
            let done = jazmin::compact(text("path", path)?, &update)?;
            let json = Json::Object(vec![
                ("tables".to_owned(), updating::updated_json(done.tables)),
                ("bytesBefore".to_owned(), Json::Number(done.bytes_before.to_string())),
                ("bytesAfter".to_owned(), Json::Number(done.bytes_after.to_string())),
            ]);
            give(buffer(json.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// Frees a writer. One that was not finished is given up: nothing is left of what it wrote, a file that was at its
/// path is as it was, and the lock of a file that was being appended to or updated is given back.
#[no_mangle]
pub unsafe extern "C" fn jazmin_writer_free(writer: *mut jazmin_writer) {
    if !writer.is_null() {
        // SAFETY: a writer the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(writer) });
    }
}

/// Starts a transaction: several calls written by jazmin_transaction_commit as one append (docs/design/transactions.md),
/// all of them or none. key or password is the file's, or both NULL; a file shared with access keys takes its owner
/// key. secrets may be NULL. *out is a jazmin_transaction, freed with jazmin_transaction_free.
///
/// Unlike jazmin_append, this opens no file and takes no lock here: the file is opened and its lock taken only by
/// jazmin_transaction_commit, which writes the batch and gives the lock back. Until then another writer may work on
/// the file, and the calls are kept in memory.
///
/// A committed batch is byte-for-byte the file a single jazmin_append of the merged rows writes: it is parity, not a
/// change to the format (spec unchanged). The calls are written in the order they are added, and each call's delete
/// and upsert see the file as the earlier calls leave it. A call that would see a row an earlier call adds is a clash
/// (a delete matching it, an upsert with its key, or rows sorting before it in a sorted file): the whole batch is then
/// refused at commit with JAZMIN_VALIDATION, naming the two calls, and nothing is written.
///
/// options_json, or NULL: {"table", "keyColumns", "metadata", "removeFiles", "grants", "columns", "codec", "level",
/// "chunkRows", "chunkBytes", "now"}, as jazmin_append takes them and applying to the whole append. Give no rows here:
/// the rows to insert, upsert and delete come through the transaction's calls, not as options. "table" is the one
/// table the transaction is to, the first when left out; "keyColumns" are the columns that identify a row for upsert;
/// "now" fixes the append's time (milliseconds since 1970) for a reproducible file.
#[no_mangle]
pub unsafe extern "C" fn jazmin_begin_append(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    secrets: *const jazmin_secrets,
    options_json: *const c_char,
    out: *mut *mut jazmin_transaction,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, std::ptr::null_mut())?;
            let inner = transacting::Transacting::open(
                text("path", path)?,
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                secrets.as_ref().map(|secrets| &secrets.values),
                text_or_none("options_json", options_json)?,
            )?;
            give(Box::into_raw(Box::new(jazmin_transaction { inner })));
            Ok(())
        })
    }
}

/// Adds one call to the transaction that inserts rows, or upserts them by the options' keyColumns: a whole Arrow IPC
/// stream (its schema and batches, ended). table is NULL for the transaction's table, or its name as begin_append's
/// options gave it. how is "insert" or "upsert". The calls are written in the order they are added. The bytes must be
/// whole in the one call (unlike jazmin_writer_rows, which may be cut across calls): a transaction's call is one unit,
/// and its rows are read at commit.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_rows(
    txn: *mut jazmin_transaction,
    table: *const c_char,
    how: *const c_char,
    data: *const u8,
    len: usize,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let txn = txn.as_mut().ok_or_else(|| invalid("txn is NULL"))?;
            let (table, how) = (text_or_none("table", table)?, text("how", how)?);
            let data = transacting::RowData::Arrow(bytes_of("data", data, len)?.to_vec());
            txn.inner.rows(table, how, data)
        })
    }
}

/// Adds one call to the transaction with rows as CSV text (as jazmin_writer_csv reads it): the whole text in one call,
/// its header first. table and how are as for jazmin_transaction_rows. options_json: {"delimiter": ","}, or NULL for a
/// comma. The rows are read at commit.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_csv(
    txn: *mut jazmin_transaction,
    table: *const c_char,
    how: *const c_char,
    data: *const u8,
    len: usize,
    options_json: *const c_char,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let txn = txn.as_mut().ok_or_else(|| invalid("txn is NULL"))?;
            let (table, how) = (text_or_none("table", table)?, text("how", how)?);
            let (delimiter, _) = request::csv_in(text_or_none("options_json", options_json)?, false)?;
            let data = transacting::RowData::Csv(bytes_of("data", data, len)?.to_vec(), delimiter);
            txn.inner.rows(table, how, data)
        })
    }
}

/// Adds one call to the transaction with rows as JSON (spec 10.1, as jazmin_writer_json reads it): an array of objects,
/// JSON Lines, or one object. Give the bytes whole in one call (data and len, from_path NULL), or a file on disk to
/// read at commit (from_path, data NULL and len 0); giving both is refused. table and how are as for
/// jazmin_transaction_rows.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_json(
    txn: *mut jazmin_transaction,
    table: *const c_char,
    how: *const c_char,
    from_path: *const c_char,
    data: *const u8,
    len: usize,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let txn = txn.as_mut().ok_or_else(|| invalid("txn is NULL"))?;
            let (table, how) = (text_or_none("table", table)?, text("how", how)?);
            let data = transacting::RowData::Json(text_source("JSON", from_path, data, len)?);
            txn.inner.rows(table, how, data)
        })
    }
}

/// Adds one call to the transaction with rows as XML (spec 10.3, as jazmin_writer_xml reads it). Give the bytes whole
/// in one call (data and len, from_path NULL), or a file on disk to read at commit (from_path, data NULL and len 0);
/// giving both is refused. table and how are as for jazmin_transaction_rows.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_xml(
    txn: *mut jazmin_transaction,
    table: *const c_char,
    how: *const c_char,
    from_path: *const c_char,
    data: *const u8,
    len: usize,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let txn = txn.as_mut().ok_or_else(|| invalid("txn is NULL"))?;
            let (table, how) = (text_or_none("table", table)?, text("how", how)?);
            let data = transacting::RowData::Xml(text_source("XML", from_path, data, len)?);
            txn.inner.rows(table, how, data)
        })
    }
}

/// Adds one call to the transaction that deletes the rows a filter matches (spec 9). table is NULL for the
/// transaction's table, or its name. filter_json is the filter, a JSON object. The calls are written in the order they
/// are added.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_delete(
    txn: *mut jazmin_transaction,
    table: *const c_char,
    filter_json: *const c_char,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let txn = txn.as_mut().ok_or_else(|| invalid("txn is NULL"))?;
            let table = text_or_none("table", table)?;
            txn.inner.delete(table, text("filter_json", filter_json)?)
        })
    }
}

/// Writes the transaction's calls as one append and gives what was done as JSON text, the same shape
/// jazmin_writer_finish gives for an append: [{"table", "rowCount", "inserted", "updated", "deleted", "appendCount",
/// "deletedRowCount", "expiredGrantsRemoved"}]. The file's lock is taken here and given back before this returns.
///
/// On a clash (a call that would see a row an earlier call adds) the whole batch is refused with JAZMIN_VALIDATION and
/// the file is left byte-for-byte as it was; a bad value or filter, or the file locked by another writer, likewise
/// leaves the file unchanged. Either way the transaction ends and refuses further calls: begin a new one. The handle
/// is still to be freed with jazmin_transaction_free.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_commit(
    txn: *mut jazmin_transaction,
    result_out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(result_out, EMPTY)?;
            let txn = txn.as_mut().ok_or_else(|| invalid("txn is NULL"))?;
            let done = txn.inner.commit()?;
            give(buffer(done.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// As jazmin_transaction_commit, but on a clash (a call that would see a row an earlier call adds) it writes the calls
/// before the first clashing call as one append instead of refusing the whole batch, and reports through *taken_out how
/// many of the collected calls were written — the "taken" prefix, always 1 or more (the first call cannot clash). The
/// rest are not written: begin a new transaction with them. This is the split-mode primitive the Java group writer
/// (Jazmin.openWriter) builds on; C itself exposes no group writer. It is otherwise jazmin_transaction_commit — the
/// file's lock is taken and given back here, result_out is the same JSON shape, a bad value or filter or the file
/// locked by another writer leaves the file unchanged, and either way the transaction ends and refuses further calls.
/// taken_out may be NULL; on failure it is left 0 and result_out holds nothing.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_commit_splitting(
    txn: *mut jazmin_transaction,
    taken_out: *mut usize,
    result_out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            if !taken_out.is_null() {
                taken_out.write(0);
            }
            let give = place(result_out, EMPTY)?;
            let txn = txn.as_mut().ok_or_else(|| invalid("txn is NULL"))?;
            let (done, taken) = txn.inner.commit_splitting()?;
            if !taken_out.is_null() {
                taken_out.write(taken);
            }
            give(buffer(done.to_string().into_bytes()));
            Ok(())
        })
    }
}

/// Discards the transaction's calls: nothing is written. The transaction ends and refuses further calls. The handle is
/// still to be freed with jazmin_transaction_free. A transaction that has already ended (committed, rolled back, or
/// failed to commit) is JAZMIN_VALIDATION.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_rollback(txn: *mut jazmin_transaction, error: *mut *mut jazmin_error) -> jazmin_status {
    unsafe {
        call(error, || {
            let txn = txn.as_mut().ok_or_else(|| invalid("txn is NULL"))?;
            txn.inner.rollback()
        })
    }
}

/// Frees a transaction. One that was not committed is given up, its calls discarded: nothing was written. Freeing NULL
/// does nothing.
#[no_mangle]
pub unsafe extern "C" fn jazmin_transaction_free(txn: *mut jazmin_transaction) {
    if !txn.is_null() {
        // SAFETY: a transaction the library gave, made by Box::into_raw, and not freed before.
        drop(unsafe { Box::from_raw(txn) });
    }
}

/// A change file (spec 7.9): what the holder of this reader's key wants changed in the file, for its owner to apply
/// with jazmin_apply_changes. The file's document must let rows change (its "package" has "edit", which names the
/// table, its key columns, the columns that may change, and whether rows may be added and deleted).
///
/// changes_json: {"update": [{"id": 7, "status": "closed"}], "add": [{"id": 9, "status": "new"}], "delete": [{"id":
/// 3}]}, each optional: a row to update has its key and the columns that change, a row to add its key and the columns
/// it sets, a row to delete its key alone. Values are as filters have them: a decimal as text, an int as a number or
/// as text, a datetime as ISO 8601 text, binary as Base64.
///
/// The changes are checked as far as the sender can: what the document and the key's limit allow, that the rows are
/// there (or, to add, are not), and the values' types. The values the sender saw are taken from the reader.
///
/// key or password: for a file with a key or a password, the one it was opened with, which the change file is sealed
/// with; both NULL for a file with neither. A file shared with access keys takes both NULL too: its reader was opened
/// with the sender's access key, and the change file is sealed with that key's submission key.
#[no_mangle]
pub unsafe extern "C" fn jazmin_write_changes(
    reader: *const jazmin_reader,
    changes_json: *const c_char,
    key: *const c_char,
    password: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let file = &open(reader)?.reader;
            let changes = changing::changes(file, text("changes_json", changes_json)?)?;
            let made = jazmin::write_changes(file, &changes, text_or_none("key", key)?, text_or_none("password", password)?)?;
            give(buffer(made));
            Ok(())
        })
    }
}

/// Applies a change file (its len bytes at change) to the file at path, as the file's document allows changes now.
/// key or password is the file's, or both NULL; a file shared with access keys takes its owner key, and the sender is
/// the grant whose submission key opens the change file.
///
/// Gives, as JSON text: {"sender": the sender's access key id, or null in a file that is not shared, "fileChanged":
/// whether the change file was made on another version of the file, "updated", "added", "deleted": rows, "conflicts":
/// [{"op", "key": {"id": 7}, "kind": "changed", "exists" or "missing", "columns": [{"name", "before", "wanted",
/// "now"}]}], "refused": [{"op", "key", "reason"}]}. A conflict is a change that was held, not applied: the row
/// changed since the sender's copy ("columns" says where, with values as an export to JSON gives them), an added
/// row's key is there already, or the row is gone. A refused change is one the document or the sender's grant does
/// not allow. The other changes are written.
///
/// options_json, or NULL: {"overwrite": true to apply the held changes too, "dryRun": true to work out what would be
/// done and write nothing, "keyId": the sender's access key id when it is known (16 hexadecimal digits), "receivedAt":
/// when the change file arrived, in milliseconds since 1970 (now when not given)}.
///
/// One writer at a time: the file's lock is held while the changes are applied, as for jazmin_append. A dry run takes
/// no lock.
#[no_mangle]
pub unsafe extern "C" fn jazmin_apply_changes(
    path: *const c_char,
    change: *const u8,
    len: usize,
    key: *const c_char,
    password: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let options = changing::apply_options(
                text_or_none("key", key)?,
                text_or_none("password", password)?,
                text_or_none("options_json", options_json)?,
            )?;
            let done = changing::apply(text("path", path)?, bytes_of("change", change, len)?, &options)?;
            give(buffer(done.into_bytes()));
            Ok(())
        })
    }
}

/// Writes the file at path again under another key, or a password (spec 11.1): only the new one opens the result.
/// key or password is what opens the file now. new_key ("jzk1-...", from jazmin_generate) or new_password is what
/// will: one of the two, and the other NULL. options_json, or NULL: {"kdfIterations": the rounds that make a new
/// password into its key (600,000 when not given; 1,000 to 10,000,000)}.
///
/// It is an update with no changes: nothing of the file's earlier versions is left under the old key, and the new
/// version has an id and a salt of its own. Copies of the old version stay readable with the old key. A file with no
/// key has none to change, and a file shared with access keys has an owner key: see jazmin_rotate_owner_key. One
/// writer at a time, as for jazmin_update; if anything fails, the file is as it was.
///
/// Gives, as JSON text: {"bytes": the new file's size}.
#[no_mangle]
pub unsafe extern "C" fn jazmin_rotate_key(
    path: *const c_char,
    key: *const c_char,
    password: *const c_char,
    new_key: *const c_char,
    new_password: *const c_char,
    options_json: *const c_char,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let path = text("path", path)?;
            let rounds = rotation::rounds(text_or_none("options_json", options_json)?)?;
            let (key, password) = (text_or_none("key", key)?, text_or_none("password", password)?);
            let (new_key, new_password) = (text_or_none("new_key", new_key)?, text_or_none("new_password", new_password)?);
            let bytes = jazmin::rotate_key(path, key, password, new_key, new_password, rounds)?;
            give(buffer(format!("{{\"bytes\":{bytes}}}").into_bytes()));
            Ok(())
        })
    }
}

/// Gives a file shared with access keys a new owner key, for when the old one may be known to someone else.
/// owner_key is the owner key now. new_owner_key is the new one ("jzk1-...", from jazmin_generate), or NULL for one
/// that is made here. Every access key is replaced too, since each says which owner it is of (spec 7.6.6): a grant
/// keeps its partitions, column groups, file groups, label, the time it expires and its limit, under a new access key,
/// and an online grant gets a new unlock token. A grant whose time has passed is left out. The old owner key, the old
/// access keys and the old unlock tokens open nothing of the new version; copies of the old version stay readable
/// with them. One writer at a time, as for jazmin_update; if anything fails, the file is as it was.
///
/// made is an empty set of secrets (jazmin_secrets_new): the new keys and tokens are put in it, and the answer has
/// their names, never the secrets. Read each with jazmin_secrets_get, and hand each person their new key: the set is
/// the only record of them. A set that holds anything is refused before the file is touched.
///
/// Gives, as JSON text: {"ownerKey": "ownerKey" (the new owner key's name in made), "accessKeys": [{"previous": the id
/// of the key the grant had (16 hexadecimal digits, as jazmin_describe gives it under "access"), "keyId": the new
/// key's id, "key": its name in made, "label", "mode" and "expires" (each as jazmin_describe gives a grant's),
/// "unlockToken": for an online key, its new token's name in made}]}. The grants are in the file's order, and the
/// names are "accessKey.0" and "unlockToken.0" for the first of the list, "accessKey.1" for the second, and so on. A
/// member that has nothing to say is left out.
#[no_mangle]
pub unsafe extern "C" fn jazmin_rotate_owner_key(
    path: *const c_char,
    owner_key: *const c_char,
    new_owner_key: *const c_char,
    made: *mut jazmin_secrets,
    out: *mut jazmin_buffer,
    error: *mut *mut jazmin_error,
) -> jazmin_status {
    unsafe {
        call(error, || {
            let give = place(out, EMPTY)?;
            let made = made.as_mut().ok_or_else(|| invalid("made is NULL"))?;
            if !made.values.is_empty() {
                return Err(invalid("made is not empty: give a new set of secrets (jazmin_secrets_new) for the new keys"));
            }
            let (path, owner) = (text("path", path)?, text("owner_key", owner_key)?);
            let done = jazmin::rotate_owner_key(path, owner, text_or_none("new_owner_key", new_owner_key)?)?;
            // The file is written: from here nothing fails before the new keys are in the set.
            give(buffer(rotation::answer(done, &mut made.values).into_bytes()));
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
