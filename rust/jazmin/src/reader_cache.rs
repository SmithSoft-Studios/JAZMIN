//! A cache of open readers, kept for the next request (issue #275): one encrypted file per tenant, dashboards,
//! published views. A server that keeps each customer's data in a file of its own would otherwise open the file on
//! every request; the cache keeps readers open and leases one to each request, following each file to its new versions
//! with [`Reader::changed`] / [`Reader::refresh`], and bounds how many it holds.
//!
//! It mirrors the JavaScript and .NET `JazminReaderCache`:
//!
//! - An idle cached reader is checked with `changed()` on each [`JazminReaderCache::open`]; when its file changed it is
//!   replaced by `refresh()` and the old version dropped. A reader in use is never replaced under its holder.
//! - A reader whose lease opened a lock ([`Reader::unlock`]) is dropped when the lease is released, not kept: a lock
//!   stays open as long as its reader (every copy shares one open file), and the next request may not know the
//!   password or token. While such a reader is in use, another request for the same file gets a reader of its own.
//! - An expired or revoked key is refused exactly as [`Reader::open_path_with`] refuses it, never served from the
//!   cache: each open checks whether a cached reader's key has expired, and drops it if so.
//! - Entries are keyed by the file's path and an HMAC-SHA256 of the key, password and unlock token under a random
//!   secret made for this cache: no key or password is ever a map key.
//! - At most `max` readers are kept; beyond that the least recently used idle reader is dropped first.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::crypto::{self, Secret};
use crate::error::{Error, Result};
use crate::keys::{parse_any_key, AnyKey};
use crate::reader::{OpenOptions, Reader};

/// Open readers kept for the next request. Several threads may share one cache. Clone it freely: every clone is the
/// same cache (it holds an [`Arc`]).
#[derive(Clone)]
pub struct JazminReaderCache {
    inner: Arc<CacheInner>,
}

struct CacheInner {
    max: usize,
    secret: Secret,
    state: Mutex<State>,
}

struct State {
    /// Every reader the cache is responsible for, by a serial that never repeats: the ones it currently caches, and
    /// the ones it has let go of but that a lease still holds. An entry leaves here when its last lease is released.
    slots: HashMap<u64, Slot>,
    /// The serial currently cached for an id. Only cached (not retired) entries are here.
    by_id: HashMap<String, u64>,
    /// Cached serials, least recently used first.
    order: VecDeque<u64>,
    next: u64,
    closed: bool,
}

struct Slot {
    id: String,
    reader: Reader,
    leases: usize,
    /// Out of the cache (evicted, cleared, or its lock opened): kept only until its last lease is released.
    retired: bool,
}

/// A reader leased from a [`JazminReaderCache`]. Use it through [`Lease::reader`] (or its [`Deref`] to [`Reader`]) for
/// the one request, and release it — by [`Lease::release`] or by dropping it — when the request is done. Do not keep a
/// reference to the reader past the lease. The reader stays open in the cache for the next request.
///
/// [`Deref`]: std::ops::Deref
pub struct Lease {
    cache: Arc<CacheInner>,
    serial: Option<u64>,
    reader: Reader,
    released: bool,
}

impl JazminReaderCache {
    /// A cache that keeps at most `max` readers open (a common default is 100). `max` must be at least 1.
    pub fn new(max: usize) -> Result<JazminReaderCache> {
        if max < 1 {
            return Err(Error::Validation("A reader cache keeps at least one reader (max must be 1 or more)".into()));
        }
        Ok(JazminReaderCache {
            inner: Arc::new(CacheInner {
                max,
                secret: Secret::new(crypto::random_bytes()?),
                state: Mutex::new(State {
                    slots: HashMap::new(),
                    by_id: HashMap::new(),
                    order: VecDeque::new(),
                    next: 0,
                    closed: false,
                }),
            }),
        })
    }

    /// The most readers the cache keeps open.
    pub fn max(&self) -> usize {
        self.inner.max
    }

    /// How many readers are cached now. Readers of leases opened on their own (an in-use file asked for again, or a key
    /// that cannot be read) are not counted.
    pub fn len(&self) -> usize {
        let state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.by_id.len()
    }

    /// Whether no reader is cached.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Leases a reader of the file at `path`, opened with `options` as [`Reader::open_path_with`] takes them. On a
    /// cache hit the reader is checked with `changed()` and refreshed if its file changed; on a miss the file is
    /// opened and the reader cached. A key that cannot open the file is refused exactly as `open_path_with` refuses it,
    /// and nothing is cached.
    pub fn open(&self, path: impl AsRef<Path>, options: &OpenOptions) -> Result<Lease> {
        let where_ = absolute(path.as_ref());
        let Some(id) = self.id(&where_, options) else {
            // A key that cannot be parsed: open it on its own, which fails as open_path_with fails, and cache nothing.
            return self.one_off(&where_, options);
        };
        match self.decide(&id, options)? {
            Decision::OneOff => self.one_off(&where_, options),
            Decision::Miss => self.insert(id, &where_, options),
            Decision::Reserved { serial, current } => self.refreshed(serial, current),
        }
    }

    /// Drops every cached reader; one a lease still holds is dropped when its lease is released. The cache stays usable.
    pub fn clear(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.clear_cached();
    }

    /// [`JazminReaderCache::clear`], and [`JazminReaderCache::open`] is refused from now on.
    pub fn close(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        state.clear_cached();
    }

    /// Decides, under the lock, what a hit needs: nothing to do here (a miss, or a reader of its own), or an idle entry
    /// reserved for this lease and to be refreshed outside the lock.
    fn decide(&self, id: &str, options: &OpenOptions) -> Result<Decision> {
        let mut state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.closed {
            return Err(Error::Validation("This reader cache is closed".into()));
        }
        let Some(&serial) = state.by_id.get(id) else {
            return Ok(Decision::Miss);
        };
        let now = options.now.unwrap_or_else(now_ms);
        let slot = state.slots.get(&serial).expect("a cached id names a slot");
        if slot.reader.access_expires().is_some_and(|expires| now > expires) {
            state.detach(serial); // opened again as a miss: refused as open refuses an expired key
            return Ok(Decision::Miss);
        }
        state.touch(serial); // most recently used
        let slot = state.slots.get_mut(&serial).expect("a cached id names a slot");
        if slot.leases > 0 {
            return Ok(Decision::OneOff); // in use: a reader of its own, so an unlocked reader is never shared
        }
        slot.leases = 1; // reserved for this lease; checked and refreshed outside the lock
        Ok(Decision::Reserved {
            serial,
            current: slot.reader.clone(),
        })
    }

    /// A reserved idle entry: refresh it outside the lock, then put the new version in its place and lease it.
    fn refreshed(&self, serial: u64, current: Reader) -> Result<Lease> {
        let fresh = match current.refresh() {
            Ok(fresh) => fresh,
            Err(error) => {
                let mut state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.detach(serial);
                state.release(serial);
                return Err(error);
            }
        };
        let mut state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        match state.slots.get_mut(&serial) {
            Some(slot) if !slot.retired => {
                if !current.same_file(&fresh) {
                    slot.reader = fresh; // the new version; the old clone is dropped
                }
                let reader = slot.reader.clone();
                Ok(self.lease(Some(serial), reader))
            }
            // Evicted or cleared while refreshing: give this lease the reader on its own and let the slot go.
            _ => {
                state.release(serial);
                Ok(self.lease(None, fresh))
            }
        }
    }

    /// A miss: open the file (outside the lock) and cache the reader, unless another request cached one meanwhile.
    fn insert(&self, id: String, where_: &Path, options: &OpenOptions) -> Result<Lease> {
        let reader = Reader::open_path_with(where_, options)?;
        let mut state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.closed {
            return Err(Error::Validation("This reader cache is closed".into()));
        }
        if state.by_id.contains_key(&id) {
            return Ok(self.lease(None, reader)); // another request got there first: this one is this lease's own
        }
        let serial = state.next;
        state.next += 1;
        state.slots.insert(
            serial,
            Slot {
                id: id.clone(),
                reader: reader.clone(),
                leases: 1,
                retired: false,
            },
        );
        state.by_id.insert(id, serial);
        state.order.push_back(serial);
        while state.order.len() > self.inner.max {
            if let Some(oldest) = state.order.front().copied() {
                state.detach(oldest);
            } else {
                break;
            }
        }
        Ok(self.lease(Some(serial), reader))
    }

    /// A reader opened on its own, not cached: for an in-use file asked for again, or a key that cannot be read.
    fn one_off(&self, where_: &Path, options: &OpenOptions) -> Result<Lease> {
        let reader = Reader::open_path_with(where_, options)?;
        Ok(self.lease(None, reader))
    }

    fn lease(&self, serial: Option<u64>, reader: Reader) -> Lease {
        Lease {
            cache: Arc::clone(&self.inner),
            serial,
            reader,
            released: false,
        }
    }

    /// The entry's id: the path and an HMAC-SHA256 of the key, password and unlock token, under this cache's secret.
    /// `None` for a key that cannot be parsed (it is not cached; opening it reports the real error).
    fn id(&self, where_: &Path, options: &OpenOptions) -> Option<String> {
        let mut message = Vec::new();
        match options.key.as_deref() {
            None => field(&mut message, None),
            Some(text) => {
                let any = parse_any_key(text).ok()?;
                let mut material = any.secret().bytes().to_vec();
                if let AnyKey::Access { owner, .. } = &any {
                    material.extend_from_slice(owner);
                }
                field(&mut message, Some(&material));
            }
        }
        field(&mut message, options.password.as_deref().map(str::as_bytes));
        field(&mut message, options.unlock_token.as_deref().map(str::as_bytes));
        // The version a reader opened as of (spec 11.3) is part of its identity: an as-of reader and a newest-version
        // reader of the same file with the same key must never share a cache entry.
        let as_of = options.as_of.map(u64::to_le_bytes);
        field(&mut message, as_of.as_ref().map(<[u8; 8]>::as_slice));
        let tag = crypto::hmac_sha256(&self.inner.secret, &message);
        let mut id = where_.to_string_lossy().into_owned();
        id.push('\n');
        for byte in tag {
            id.push_str(&format!("{byte:02x}"));
        }
        Some(id)
    }
}

/// What [`JazminReaderCache::decide`] found a hit needs.
enum Decision {
    OneOff,
    Miss,
    Reserved { serial: u64, current: Reader },
}

impl State {
    /// Moves a cached serial to the most-recently-used end.
    fn touch(&mut self, serial: u64) {
        if let Some(at) = self.order.iter().position(|&s| s == serial) {
            self.order.remove(at);
        }
        self.order.push_back(serial);
    }

    /// Takes a serial out of the cache (as eviction, clear or a lock opened does): dropped now if no lease holds it,
    /// else kept, retired, until its last lease is released.
    fn detach(&mut self, serial: u64) {
        let Some(slot) = self.slots.get_mut(&serial) else {
            return;
        };
        slot.retired = true;
        if self.by_id.get(&slot.id) == Some(&serial) {
            self.by_id.remove(&slot.id);
        }
        if let Some(at) = self.order.iter().position(|&s| s == serial) {
            self.order.remove(at);
        }
        if slot.leases == 0 {
            self.slots.remove(&serial);
        }
    }

    /// Releases one lease on a serial, and acts when it was the last: a retired reader is dropped, a reader whose lock
    /// was opened leaves the cache, and an idle reader is kept for the next request.
    fn release(&mut self, serial: u64) {
        let Some(slot) = self.slots.get_mut(&serial) else {
            return;
        };
        slot.leases -= 1;
        if slot.leases != 0 {
            return;
        }
        if slot.retired {
            self.slots.remove(&serial);
        } else if slot.reader.locks_opened() {
            self.detach(serial); // leases is 0, so detach drops it
        }
        // else idle: kept open for the next request (the core keeps no per-reader query state to trim).
    }

    /// Drops every cached entry; one a lease still holds is kept, retired, until released.
    fn clear_cached(&mut self) {
        for serial in std::mem::take(&mut self.order) {
            if let Some(slot) = self.slots.get_mut(&serial) {
                slot.retired = true;
                if slot.leases == 0 {
                    self.slots.remove(&serial);
                }
            }
        }
        self.by_id.clear();
    }
}

impl Lease {
    /// The leased reader. Do not keep a reference to it past the lease.
    pub fn reader(&self) -> &Reader {
        &self.reader
    }

    /// Releases the lease (releasing twice is harmless): the reader stays open in the cache for the next request.
    pub fn release(mut self) {
        self.give_back();
    }

    fn give_back(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        if let Some(serial) = self.serial {
            let mut state = self.cache.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.release(serial);
        }
        // A reader of a lease's own (serial None) is closed when its last clone drops, which this lease held.
    }
}

impl std::ops::Deref for Lease {
    type Target = Reader;

    fn deref(&self) -> &Reader {
        &self.reader
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.give_back();
    }
}

/// The path, made absolute without touching the file system (so a file that is not there yet still keys the same).
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Milliseconds since 1970 UTC, for an expiry check when the caller gave no `now`.
fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|since| since.as_millis() as i64).unwrap_or(0)
}

/// Appends one field to an HMAC message: a present-or-absent byte, then, when present, its length and bytes, so that
/// no two different sets of options give the same message.
fn field(message: &mut Vec<u8>, value: Option<&[u8]>) {
    match value {
        None => message.push(0),
        Some(bytes) => {
            message.push(1);
            message.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            message.extend_from_slice(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::{
        append, generate_access_key, generate_key, Access, AccessState, Append, Column, FileLock, Grant, Granted, Mask, Type, Value, WriteOptions, Writer,
    };

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    /// A folder of its own for each test, removed afterwards.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Folder {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!("jazmin-cache-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&path).unwrap();
            Folder(path)
        }

        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn column(name: &str, column_type: Type) -> Column {
        Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }
    }

    fn columns() -> Vec<Column> {
        vec![column("id", Type::Int), column("note", Type::String)]
    }

    fn row(id: i64) -> Vec<Value> {
        vec![Value::Int(id), Value::String(format!("note {id}"))]
    }

    /// Writes a plain file of `rows` rows to `path`.
    fn write_plain(path: &Path, rows: i64) {
        let mut writer = Writer::new(std::fs::File::create(path).unwrap(), columns(), &WriteOptions::default()).unwrap();
        for id in 0..rows {
            writer.write_row(row(id)).unwrap();
        }
        writer.finish().unwrap();
    }

    fn plain_options() -> OpenOptions {
        OpenOptions {
            access_state: AccessState::Off,
            ..OpenOptions::default()
        }
    }

    fn key_options(key: &str) -> OpenOptions {
        OpenOptions {
            access_state: AccessState::Off,
            ..OpenOptions::key(key)
        }
    }

    fn count(reader: &Reader) -> u64 {
        reader.table(None).unwrap().row_count()
    }

    /// An access-controlled file written to `path`: the owner key, and one access key (`bob`) that may read every
    /// column, optionally with an expiry. Gives (owner key, bob key).
    fn write_access(path: &Path, bob_expires: Option<i64>) -> (String, String) {
        let owner = generate_key().unwrap();
        let bob = generate_access_key(&owner).unwrap();
        let options = WriteOptions {
            key: Some(owner.clone()),
            access: Some(Access {
                grants: vec![Grant {
                    key: bob.clone(),
                    expires: bob_expires,
                    ..Grant::default()
                }],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(Vec::new(), columns(), &options).unwrap();
        for id in 0..3 {
            writer.write_row(row(id)).unwrap();
        }
        std::fs::write(path, writer.finish().unwrap()).unwrap();
        (owner, bob)
    }

    #[test]
    fn a_reused_file_is_cached_once() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        write_plain(&path, 3);
        let cache = JazminReaderCache::new(10).unwrap();
        {
            let first = cache.open(&path, &plain_options()).unwrap();
            assert_eq!(count(first.reader()), 3);
        }
        assert_eq!(cache.len(), 1);
        {
            let again = cache.open(&path, &plain_options()).unwrap();
            assert_eq!(count(again.reader()), 3);
        }
        assert_eq!(cache.len(), 1); // still the one reader
    }

    #[test]
    fn a_change_is_seen_on_the_next_open() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        write_plain(&path, 3);
        let cache = JazminReaderCache::new(10).unwrap();
        drop(cache.open(&path, &plain_options()).unwrap()); // cached at 3 rows
        append(
            &path,
            &Append {
                insert: (3..6).map(row).collect(),
                ..Append::default()
            },
        )
        .unwrap();
        let fresh = cache.open(&path, &plain_options()).unwrap();
        assert_eq!(count(fresh.reader()), 6);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn an_as_of_open_is_a_separate_entry_from_the_newest() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        write_plain(&path, 3);
        append(
            &path,
            &Append {
                insert: (3..6).map(row).collect(),
                ..Append::default()
            },
        )
        .unwrap(); // version 0 had 3 rows; version 1 has 6
        let cache = JazminReaderCache::new(10).unwrap();
        // Cache the newest version.
        assert_eq!(count(cache.open(&path, &plain_options()).unwrap().reader()), 6);
        assert_eq!(cache.len(), 1);
        // Opening as of version 0 must not be served the cached newest reader: it is its own entry, at 3 rows.
        let as_of_0 = OpenOptions {
            as_of: Some(0),
            ..plain_options()
        };
        assert_eq!(count(cache.open(&path, &as_of_0).unwrap().reader()), 3);
        assert_eq!(cache.len(), 2);
        // The newest open still gets the newest, and the as-of entry is still there.
        assert_eq!(count(cache.open(&path, &plain_options()).unwrap().reader()), 6);
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn a_reader_in_use_is_not_disturbed_and_the_next_request_gets_its_own() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        write_plain(&path, 3);
        let cache = JazminReaderCache::new(10).unwrap();
        let held = cache.open(&path, &plain_options()).unwrap(); // version at 3 rows, leased
        append(
            &path,
            &Append {
                insert: (3..6).map(row).collect(),
                ..Append::default()
            },
        )
        .unwrap();
        let other = cache.open(&path, &plain_options()).unwrap(); // held is in use: a reader of its own
        assert_eq!(count(other.reader()), 6); // the new version
        assert_eq!(count(held.reader()), 3); // the held reader is untouched
        drop(other);
        drop(held);
        let later = cache.open(&path, &plain_options()).unwrap(); // the cached reader is now refreshed
        assert_eq!(count(later.reader()), 6);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn the_least_recently_used_leaves_beyond_max() {
        let folder = Folder::new();
        let cache = JazminReaderCache::new(2).unwrap();
        for name in ["a.jzm", "b.jzm", "c.jzm"] {
            let path = folder.join(name);
            write_plain(&path, 2);
            drop(cache.open(&path, &plain_options()).unwrap());
        }
        assert_eq!(cache.len(), 2); // a.jzm, the least recently used, has left
                                    // Opening it again works (and now b.jzm is the one dropped).
        let reopened = cache.open(folder.join("a.jzm"), &plain_options()).unwrap();
        assert_eq!(count(reopened.reader()), 2);
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn two_keys_to_one_file_are_two_entries() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        let (owner, bob) = write_access(&path, None);
        let cache = JazminReaderCache::new(10).unwrap();
        let by_owner = cache.open(&path, &key_options(&owner)).unwrap();
        let by_bob = cache.open(&path, &key_options(&bob)).unwrap();
        assert_eq!(count(by_owner.reader()), 3);
        assert_eq!(count(by_bob.reader()), 3);
        assert_eq!(cache.len(), 2); // one entry per key, not per path
    }

    #[test]
    fn an_expired_key_is_refused_not_served() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        let expires = now_ms() + 10_000;
        let (_owner, bob) = write_access(&path, Some(expires));
        let cache = JazminReaderCache::new(10).unwrap();
        // Before it expires: cached.
        let before = OpenOptions {
            now: Some(expires - 1_000),
            ..key_options(&bob)
        };
        drop(cache.open(&path, &before).unwrap());
        assert_eq!(cache.len(), 1);
        // After it expires: the cached reader is dropped, and opening again is refused as open() refuses it.
        let after = OpenOptions {
            now: Some(expires + 1_000),
            ..key_options(&bob)
        };
        assert!(cache.open(&path, &after).is_err());
        assert_eq!(cache.len(), 0); // nothing expired is kept
    }

    #[test]
    fn a_wrong_password_is_refused_and_nothing_is_cached() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        let options = WriteOptions {
            password: Some("the secret".into()),
            kdf_iterations: 1000,
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns(), &options).unwrap();
        writer.write_row(row(0)).unwrap();
        writer.finish().unwrap();
        let cache = JazminReaderCache::new(10).unwrap();
        let wrong = OpenOptions {
            access_state: AccessState::Off,
            ..OpenOptions::password("not the secret")
        };
        assert!(cache.open(&path, &wrong).is_err());
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn a_reader_whose_lock_was_opened_is_not_shared() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        // An access key must open the lock to read the masked column (the owner key sees every lock already).
        let owner = generate_key().unwrap();
        let bob = generate_access_key(&owner).unwrap();
        let options = WriteOptions {
            key: Some(owner),
            locks: vec![FileLock {
                password: Some("open it".into()),
                iterations: 1000,
                ..FileLock::new("s")
            }],
            access: Some(Access {
                grants: vec![Grant {
                    key: bob.clone(),
                    columns: Granted::Named(names(&["*", "mask.note"])),
                    ..Grant::default()
                }],
                masks: vec![Mask::new("note", "s")],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(Vec::new(), columns(), &options).unwrap();
        for id in 0..3 {
            writer.write_row(row(id)).unwrap();
        }
        std::fs::write(&path, writer.finish().unwrap()).unwrap();

        let cache = JazminReaderCache::new(10).unwrap();
        {
            let lease = cache.open(&path, &key_options(&bob)).unwrap();
            lease.reader().unlock("s", Some("open it"), None).unwrap();
            assert!(lease.reader().locks_opened());
            assert_eq!(cache.len(), 1);
        } // released: a reader whose lock was opened leaves the cache
        assert_eq!(cache.len(), 0);
        // The next request opens a fresh reader, with the lock closed.
        let fresh = cache.open(&path, &key_options(&bob)).unwrap();
        assert!(!fresh.reader().locks_opened());
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn clear_keeps_the_cache_usable() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        write_plain(&path, 3);
        let cache = JazminReaderCache::new(10).unwrap();
        drop(cache.open(&path, &plain_options()).unwrap());
        assert_eq!(cache.len(), 1);
        cache.clear();
        assert!(cache.is_empty());
        let after = cache.open(&path, &plain_options()).unwrap(); // still usable
        assert_eq!(count(after.reader()), 3);
    }

    #[test]
    fn close_refuses_further_opens() {
        let folder = Folder::new();
        let path = folder.join("f.jzm");
        write_plain(&path, 3);
        let cache = JazminReaderCache::new(10).unwrap();
        let held = cache.open(&path, &plain_options()).unwrap(); // a lease taken before close
        cache.close();
        assert!(matches!(cache.open(&path, &plain_options()), Err(Error::Validation(_))));
        assert_eq!(count(held.reader()), 3); // the lease taken before close still reads
    }

    #[test]
    fn max_must_be_at_least_one() {
        assert!(matches!(JazminReaderCache::new(0), Err(Error::Validation(_))));
    }
}
