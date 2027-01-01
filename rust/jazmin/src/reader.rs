//! Opening a file and reading its tables (spec 4, 6, 11).

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::access::{self, AccessState, LastSeen};
use crate::bytes::{crc32, u16_at, u32_at, u64_at};
use crate::catalog::{
    decode_chunk_directory, decode_chunk_map, decode_column_definitions, decode_delta, decode_header, decode_index_directory, decode_owner_catalog,
    decode_partition_table, decode_statistics, ChunkMap, ColumnDef, Digest, Header, IndexRef, SectionRef, StatisticsBlock, TableDef,
};
use crate::columnar::decode_columnar;
use crate::crypto;
use crate::error::{bad, Error, Result};
use crate::files::{self, Block, Content, EmbeddedFile, FileIndex, SavedShape};
use crate::filter::{bound, Bounds, Filter, Key, Narrow};
use crate::index::{decode_postings, intersect, search_trigrams, SortedIndex};
use crate::json::Json;
use crate::keys::{self, AccessKeys, FileKeys, Group, Keys, Scope};
use crate::locks::{self, LockInfo, MaskedColumn, MaskedGroup, Masks, OwnerDirectory};
use crate::section::{check_quick, decode_section, open_section, payload_length, Seal, ENVELOPE_SIZE};
use crate::shape::ShapeOptions;
use crate::source::{FileSource, Source};
use crate::value::{Column, Type, Value};

const PREAMBLE_SIZE: u64 = 64;
const TRAILER_SIZE: u64 = 44;
const MAGIC: &[u8; 4] = b"JZM1";
const DRAFT_MAGIC: &[u8; 4] = b"JZMN";
const FLAG_ENCRYPTED: u16 = 1;
const FLAG_PASSWORD: u16 = 2;
const FLAG_ACCESS: u16 = 4;
const FLAG_APPENDED: u16 = 8;
const KNOWN_FLAGS: u16 = 0x000f;
/// The password iterations a reader accepts (spec 7.2): a file asking for more would hold the reader for minutes.
const KDF_ITERATIONS: std::ops::RangeInclusive<u32> = 1000..=10_000_000;
/// The reader features (spec 12) this library reads.
const READER_FEATURES: [&str; 2] = ["index-deltas", "nested-columns"];
const PUBLISHER_FOOTER_SIZE: u64 = 16;
const PUBLISHER_MAGIC: &[u8; 4] = b"JZPS";

#[derive(Clone)]
struct Trailer {
    header: SectionRef,
    /// The key-slot list and the signature of an access-controlled file (spec 7.6.4); of length 0 otherwise.
    key_slots: SectionRef,
    signature: SectionRef,
}

/// Reads a trailer's fields when it is valid for a file version that ends at `at + 44` (spec 4.2).
fn valid_trailer(t: &[u8], at: u64) -> Option<Trailer> {
    if &t[40..44] != MAGIC || crc32(&t[..36]) != u32_at(t, 36) {
        return None;
    }
    let section = |offset: usize| SectionRef::at(u64_at(t, offset), u32_at(t, offset + 8));
    let (header, key_slots, signature) = (section(0), section(12), section(24));
    let end = |r: &SectionRef| r.offset.checked_add(u64::from(r.length));
    let inside = |r: &SectionRef| r.offset >= PREAMBLE_SIZE && end(r).is_some_and(|e| e <= at);
    // A real header is never empty (it holds the catalog); a zero-length header section marks a degenerate 44-byte
    // "trailer" that would otherwise validate and let a crafted file stand in for a version chain (spec 11.2/11.3).
    if header.length == 0 || !inside(&header) || (key_slots.length != 0 && !inside(&key_slots)) || (signature.length != 0 && !inside(&signature)) {
        return None;
    }
    let last = if signature.length != 0 {
        end(&header)?.max(end(&signature)?)
    } else {
        end(&header)?
    };
    (last == at).then_some(Trailer { header, key_slots, signature })
}

/// The header section a new reader would use for the file now in `source`, found by the same trailer search as open
/// (spec 4.2, 11.2): from the end down to `floor` (never below the preamble). `None` when no valid trailer ends at or
/// above `floor` — the bytes there are an unfinished append. Only the header reference is read; keys are not needed.
fn find_header_ref(source: &dyn Source, size: u64, flags: u16, floor: u64) -> Result<Option<SectionRef>> {
    if size < PREAMBLE_SIZE + TRAILER_SIZE {
        return Ok(None);
    }
    let read = |offset: u64, length: u64| -> Result<Vec<u8>> {
        let mut buf = vec![0u8; length as usize];
        source.read_at(offset, &mut buf)?;
        Ok(buf)
    };
    let last = read(size - TRAILER_SIZE, TRAILER_SIZE)?;
    if let Some(trailer) = valid_trailer(&last, size - TRAILER_SIZE) {
        return Ok(Some(trailer.header));
    }
    if flags & FLAG_APPENDED == 0 {
        return Ok(None);
    }
    const BLOCK: u64 = 1 << 20;
    let low = floor.max(PREAMBLE_SIZE);
    let mut end = size;
    while end > low + TRAILER_SIZE {
        let start = end.saturating_sub(BLOCK).max(low);
        let block = read(start, end - start)?;
        let mut i = block.len();
        while i >= 4 {
            i -= 1;
            // `i` is the last byte of a candidate magic.
            if &block[i - 3..=i] != MAGIC {
                continue;
            }
            let Some(at) = (start + (i as u64 - 3)).checked_sub(40) else { continue };
            if at < low || at + TRAILER_SIZE > size {
                continue;
            }
            let candidate = read(at, TRAILER_SIZE)?;
            if let Some(trailer) = valid_trailer(&candidate, at) {
                return Ok(Some(trailer.header));
            }
        }
        if start == low {
            break;
        }
        end = start + TRAILER_SIZE; // blocks overlap, so a trailer across their edge is seen whole
    }
    Ok(None)
}

/// The valid trailer at `at` (spec 4.2), when the 44 bytes there are one for a version ending at `at + 44`. Used to
/// follow a header's `previous` to the prior version (spec 11.3).
fn trailer_at(source: &dyn Source, at: u64, size: u64) -> Result<Option<Trailer>> {
    // `at` comes from a header's `previous` (untrusted): a crafted value near u64::MAX must not overflow the bounds
    // check (a panic in overflow-checked builds, a wrap past the guard otherwise).
    let Some(end) = at.checked_add(TRAILER_SIZE) else {
        return Ok(None);
    };
    if at < PREAMBLE_SIZE || end > size {
        return Ok(None);
    }
    let mut buf = vec![0u8; TRAILER_SIZE as usize];
    source.read_at(at, &mut buf)?;
    Ok(valid_trailer(&buf, at))
}

/// The most recent valid trailer whose version ends at or before `ceiling`, by the backward scan of spec 11.2. Used
/// to reach an earlier version when a header has no `previous` (spec 11.3), and to enumerate every version. Gives the
/// trailer and where its version ends (`at + 44`); `None` when there is none down to the preamble.
fn scan_trailer_below(source: &dyn Source, size: u64, ceiling: u64) -> Result<Option<(Trailer, u64)>> {
    let read = |offset: u64, length: u64| -> Result<Vec<u8>> {
        let mut buf = vec![0u8; length as usize];
        source.read_at(offset, &mut buf)?;
        Ok(buf)
    };
    const BLOCK: u64 = 1 << 20;
    let low = PREAMBLE_SIZE;
    let mut end = ceiling.min(size);
    while end > low + TRAILER_SIZE {
        let start = end.saturating_sub(BLOCK).max(low);
        let block = read(start, end - start)?;
        let mut i = block.len();
        while i >= 4 {
            i -= 1;
            // `i` is the last byte of a candidate magic.
            if &block[i - 3..=i] != MAGIC {
                continue;
            }
            let Some(at) = (start + (i as u64 - 3)).checked_sub(40) else { continue };
            if at < low || at + TRAILER_SIZE > ceiling {
                continue;
            }
            let candidate = read(at, TRAILER_SIZE)?;
            if let Some(trailer) = valid_trailer(&candidate, at) {
                return Ok(Some((trailer, at + TRAILER_SIZE)));
            }
        }
        if start == low {
            break;
        }
        end = start + TRAILER_SIZE; // blocks overlap, so a trailer across their edge is seen whole
    }
    Ok(None)
}

/// Opens the file at `path`, waiting briefly for one that is missing: on Windows `update`/`compact` replace a file by
/// renaming another over it, so it can be absent for a moment. `None` when it stays gone or cannot be opened.
fn open_waiting(path: &Path) -> Option<File> {
    for attempt in 0..=10 {
        match File::open(path) {
            Ok(file) => return Some(file),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && attempt < 10 => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
    None
}

/// What the last `changed()` saw of the file, so the next call searches only the bytes added since (spec 11.2).
struct Checked {
    size: u64,
    tail: [u8; TRAILER_SIZE as usize],
}

struct Inner {
    source: Box<dyn Source>,
    /// The path the file was opened from, for `changed()` and `refresh()`; `None` when opened from bytes.
    path: Option<PathBuf>,
    /// The options the file was opened with, so `refresh()` opens the new version the same way.
    open_options: OpenOptions,
    /// The first bytes of the header section (its envelope): a new version's differs, even at the same place.
    header_envelope: Vec<u8>,
    /// The file's size and last 44 bytes as `changed()` last saw them.
    checked: Mutex<Checked>,
    size: u64,
    flags: u16,
    file_id: [u8; 16],
    /// The PBKDF2 rounds of a file encrypted with a password; 0 for any other file.
    kdf_iterations: u32,
    /// The keys of the file's sections; `None` for a file with no key.
    keys: Option<Keys>,
    /// What an access-controlled file was opened with (spec 7.6); `None` for any other file.
    shared: Option<Shared>,
    header: Header,
    header_ref: SectionRef,
    /// Where the version that was opened ends: the end of the file, unless an append did not finish.
    valid_end: u64,
    recovered: bool,
    metadata: Json,
    /// The embedded files the key sees, once they were asked for.
    files: OnceLock<FileIndex>,
    /// The saved shapes the key can use, once they were asked for. Opening a lock of masked columns changes the
    /// columns the key sees, and so the shapes it can use: there is a list for each count of such locks opened.
    shapes: Vec<OnceLock<Vec<SavedShape>>>,
    /// The owner directory's locks and masked columns, once they were asked for: none unless the key is the owner's.
    owner: OnceLock<OwnerDirectory>,
    /// The owner directory's partitions and grants (spec 7.6.5), once they were asked for, each grant by its key's
    /// id: the keys themselves are not kept.
    grants: OnceLock<(Vec<String>, Vec<crate::access_info::GrantInfo>)>,
    /// The keys of the locks that `unlock` has opened, by lock id (spec 6.8.1). They last while the file is open.
    unlocked: Mutex<BTreeMap<String, crypto::Secret>>,
    /// How many of them opened a masked column (spec 7.6.8).
    unmasked: AtomicUsize,
}

/// An open access-controlled file: who signed it, and where its key slots and signature are.
struct Shared {
    owner_public: [u8; crypto::PUBLIC_KEY_SIZE],
    key_slots: SectionRef,
    signature: SectionRef,
    /// The masked columns the key was granted, with their locks (spec 7.6.8). The owner key has none: it reads
    /// every column.
    masks: Masks,
    /// What an access key sends back with (spec 7.8, 7.9.1); `None` for the owner key.
    sender: Option<Sender>,
    /// What an access key is told of itself (spec 7.6.4, 7.7): the names of its partitions, when it expires, and
    /// whether it is an online key. No secret.
    partition_names: Vec<String>,
    expires: Option<i64>,
    online: bool,
}

/// What an append by the owner of a shared file keeps and needs (spec 11.2).
pub(crate) struct OwnerAppend {
    pub(crate) salt: [u8; 32],
    /// `H` and `O`: the new sections are sealed with the file's own secrets.
    pub(crate) header: crypto::Secret,
    pub(crate) owner: crypto::Secret,
    /// The key-slot list, kept as it is, and its SHA-256, which the new signature covers.
    pub(crate) key_slots: SectionRef,
    pub(crate) key_slots_digest: [u8; 32],
    /// The owner catalog's message, decrypted.
    pub(crate) catalog: Option<Vec<u8>>,
    /// The owner directory (spec 7.6.5).
    pub(crate) directory: Option<Json>,
}

/// An access key as the sender of change files: its slot id, its submission key and its limit, as its slot has them.
pub(crate) struct Sender {
    pub(crate) key_id: [u8; 8],
    pub(crate) submission: Option<crypto::Secret>,
    pub(crate) edit: Option<Json>,
}

/// The payload of a section that must be stored as it is: the key-slot list, a key-slot page, the signature
/// (spec 7.6.4).
fn plain(section: &[u8], id: &str) -> Result<Vec<u8>> {
    if section[0] != 0 || section[1] & 1 != 0 {
        return Err(bad(format!("Section '{id}' must be stored as it is: it is compressed or marked as encrypted")));
    }
    decode_section(section, id, None)
}

/// The time now, in milliseconds since 1970.
pub(crate) fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl Inner {
    /// The keys of an access-controlled file.
    fn access_keys(&self) -> Option<&AccessKeys> {
        self.keys.as_ref().and_then(Keys::access)
    }

    /// Whether every partition and column group can be read: any file but one opened with an access key.
    fn sees_everything(&self) -> bool {
        self.access_keys().is_none_or(AccessKeys::is_owner)
    }

    /// In an access-controlled file, every section the catalog names is checked against the digest kept with its
    /// reference, and a reference without one is refused (spec 7.6.5).
    fn check_digest(&self, section: &[u8], r: SectionRef, id: &str) -> Result<()> {
        let digest = r
            .digest
            .ok_or_else(|| bad(format!("Section '{id}' has no digest in an access-controlled file")))?;
        if !crypto::same(&crypto::sha256(&[section]), &digest) {
            return Err(bad(format!("Section '{id}' does not match its digest - the file was modified")));
        }
        Ok(())
    }

    fn read(&self, offset: u64, length: u64) -> Result<Vec<u8>> {
        if offset.checked_add(length).is_none_or(|end| end > self.size) {
            return Err(bad("Unexpected end of file"));
        }
        let length = usize::try_from(length).map_err(|_| bad("Unexpected end of file"))?;
        let mut buf = vec![0u8; length];
        self.source.read_at(offset, &mut buf)?;
        Ok(buf)
    }

    /// A section's bytes as stored, envelope included, checked against the length its reference gives.
    fn stored(&self, r: SectionRef, id: &str) -> Result<Vec<u8>> {
        if (r.length as usize) < ENVELOPE_SIZE {
            return Err(bad(format!("Section '{id}' is truncated")));
        }
        let section = self.read(r.offset, u64::from(r.length))?;
        if u64::from(payload_length(&section)) + ENVELOPE_SIZE as u64 != u64::from(r.length) {
            return Err(bad(format!("Section '{id}' length mismatch")));
        }
        Ok(section)
    }

    /// A section's raw payload. `scope` is the kind of section, which says what keys it in an encrypted file.
    fn section(&self, r: SectionRef, id: &str, scope: Scope) -> Result<Vec<u8>> {
        let key = self.keys.as_ref().map(|keys| keys.section_key(scope, id)).transpose()?;
        let section = self.stored(r, id)?;
        if self.shared.is_some() {
            self.check_digest(&section, r, id)?;
        }
        let seal = key.as_ref().map(|key| Seal { key, file_id: &self.file_id });
        decode_section(&section, id, seal)
    }

    /// `/<s>` at the end of the id of a file directory that append `s` wrote (spec 6.8).
    fn directory_suffix(&self) -> String {
        match self.header.files.as_ref().map_or(0, |files| files.segment) {
            0 => String::new(),
            segment => format!("/{segment}"),
        }
    }

    /// The section id of the file directory of `group`.
    fn directory_id(&self, group: &str) -> String {
        match self.shared {
            None => format!("files/dir{}", self.directory_suffix()),
            Some(_) => format!("files/dir/{group}{}", self.directory_suffix()),
        }
    }

    /// The embedded files the key sees (spec 6.8): every directory the key opens, joined by path. Read once.
    fn file_index(&self) -> Result<&FileIndex> {
        if let Some(index) = self.files.get() {
            return Ok(index);
        }
        let mut index = FileIndex::default();
        if let Some(files) = &self.header.files {
            // A shared file is access-controlled: its files have a page only there, and its owner names the groups.
            let access = self.shared.is_some();
            let owner_names = self.file_group_names()?;
            for (group, r) in &files.directories {
                // A file group this key was not given stays closed: its files are, to this key, not there.
                if self.access_keys().is_some_and(|keys| !keys.has_file_group(group)) {
                    continue;
                }
                let id = self.directory_id(group);
                let name = owner_names.as_ref().and_then(|names| names.get(group.as_str()).map(String::as_str));
                index.add(files::decode_directory(&self.section(*r, &id, Scope::Files(group))?)?, name, access);
            }
            index.check()?;
        }
        Ok(self.files.get_or_init(|| index))
    }

    /// For the owner of a shared file: a map from each file group's directory id to its real name (spec 6.8), from
    /// the owner directory's `fileGroups`. The owner alone knows the names behind the opaque ids, so it alone
    /// surfaces a file's groups and each group's actions. `None` for any other key and for a file that is not shared.
    fn file_group_names(&self) -> Result<Option<std::collections::HashMap<String, String>>> {
        let owner = self.access_keys().is_some_and(AccessKeys::is_owner);
        let Some(r) = self.header.access.as_ref().and_then(|access| access.owner_directory).filter(|_| owner) else {
            return Ok(None);
        };
        let text = self.section(r, "owner", Scope::Owner)?;
        let directory = std::str::from_utf8(&text)
            .ok()
            .and_then(Json::parse_unique)
            .ok_or_else(|| bad("The owner directory is not valid JSON, or repeats a name in one object"))?;
        let keys = self.access_keys().expect("the owner has access keys");
        let mut names = std::collections::HashMap::new();
        for name in directory.get("fileGroups").and_then(Json::as_array).unwrap_or_default() {
            let name = name.as_str().ok_or_else(|| bad("The owner directory's file groups are malformed"))?;
            if let Some(id) = keys.partition_id(name) {
                names.insert(keys::base64_text(&id), name.to_owned());
            }
        }
        Ok(Some(names))
    }

    /// The owner directory's partitions and grants (spec 7.6.5), for the owner key: each grant with its key's id in
    /// place of its key. Read once, when first asked for.
    fn owner_grants(&self, limits_file: bool) -> Result<&(Vec<String>, Vec<crate::access_info::GrantInfo>)> {
        if let Some(known) = self.grants.get() {
            return Ok(known);
        }
        let directory = self.header.access.as_ref().and_then(|access| access.owner_directory);
        let r = directory.ok_or_else(|| bad("The file has no owner directory: its grants are not known"))?;
        let text = self.section(r, "owner", Scope::Owner)?;
        let directory = std::str::from_utf8(&text)
            .ok()
            .and_then(Json::parse_unique)
            .ok_or_else(|| bad("The owner directory is not valid JSON, or repeats a name in one object"))?;
        let names = |value: Option<&Json>| -> Vec<String> {
            let list = value.and_then(Json::as_array).unwrap_or_default();
            list.iter().filter_map(Json::as_str).map(str::to_owned).collect()
        };
        let mut grants = Vec::new();
        for grant in directory.get("grants").and_then(Json::as_array).unwrap_or_default() {
            let key = grant
                .get("key")
                .and_then(Json::as_str)
                .ok_or_else(|| bad("A grant of the owner directory has no key"))?;
            let id = files::hex(&access::slot_id(keys::parse_any_key(key)?.secret()));
            grants.push(crate::access_info::grant_info(grant, id, limits_file)?);
        }
        Ok(self.grants.get_or_init(|| (names(directory.get("partitions")), grants)))
    }

    /// What the owner directory keeps (spec 7.6.5) of locks and masked columns: the owner holds every lock's key.
    /// Empty for any other key.
    fn owner_directory(&self) -> Result<&OwnerDirectory> {
        if let Some(known) = self.owner.get() {
            return Ok(known);
        }
        let owner = self.access_keys().is_some_and(AccessKeys::is_owner);
        let directory = self.header.access.as_ref().and_then(|access| access.owner_directory).filter(|_| owner);
        let found = match directory {
            Some(r) => locks::owner_directory(&self.section(r, "owner", Scope::Owner)?)?,
            None => OwnerDirectory::default(),
        };
        Ok(self.owner.get_or_init(|| found))
    }

    /// The masked columns the key was granted (spec 7.6.8), each with its group's name.
    fn masked_groups(&self) -> Result<&[(String, MaskedGroup)]> {
        if self.access_keys().is_some_and(AccessKeys::is_owner) {
            return Ok(&self.owner_directory()?.masks);
        }
        Ok(self.shared.as_ref().map_or(&[], |shared| &shared.masks.groups))
    }

    /// Does `with` with the key of a lock: the owner's, or the one `unlock` found. `None` while the lock is closed.
    fn with_lock_key<T>(&self, id: &str, with: impl FnOnce(&crypto::Secret) -> T) -> Result<Option<T>> {
        if let Some(lock) = self.owner_directory()?.locks.get(id) {
            return Ok(Some(with(&lock.key)));
        }
        let unlocked = self.unlocked.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(unlocked.get(id).map(with))
    }

    /// The content of a path and its key `K`, for reading: a path the key does not see is a path that is not
    /// there, and a file behind a lock that is closed is [`Error::FileLocked`].
    fn file_content(&self, path: &str) -> Result<(&Content, Option<Vec<u8>>)> {
        let index = self.file_index()?;
        let entry = index
            .entries
            .get(path)
            .ok_or_else(|| Error::Validation(format!("No file '{path}' is visible with this key")))?;
        let content = &index.contents[&entry.content];
        let Some(id) = &content.lock else { return Ok((content, content.key.clone())) };
        // A library from before locks that appended to the file wrote its directories without them.
        let lock = index.locks.get(id).ok_or_else(|| {
            bad(format!(
                "File '{path}' names lock '{id}', which the file no longer has: its key is lost (a JAZMIN library older than 1.7 may have appended to the file)"
            ))
        })?;
        let Some(key) = self.with_lock_key(id, |key| lock.content_key(key, content.id))? else {
            return Err(Error::FileLocked(format!(
                "File '{path}' is locked (lock '{id}'): unlock it with {}",
                lock.kind.needs()
            )));
        };
        match key {
            Some(key) => Ok((content, Some(key))),
            None if lock.sealed.contains_key(&content.id) => Err(Error::Key(format!("Lock '{id}' does not open file '{path}'"))),
            None => Err(bad(format!("Embedded content {} has no key for lock '{id}'", content.id))),
        }
    }

    /// Block `b` of a content: the section `file/<id>/<b>`, opened with the content's key and, in an
    /// access-controlled file, checked against the digest its directory gives.
    fn file_block(&self, content: &Content, content_key: Option<&[u8]>, b: usize) -> Result<Block> {
        let r = content.blocks[b];
        let id = format!("file/{}/{b}", content.id);
        let section = self.stored(r, &id)?;
        if self.shared.is_some() {
            self.check_digest(&section, r, &id)?;
        }
        let key = match (&self.keys, content_key) {
            (None, _) => None,
            (Some(keys), Some(content_key)) => Some(keys.content_key(content_key, &id)),
            (Some(_), None) => return Err(bad(format!("Embedded content {} has no key in an encrypted file", content.id))),
        };
        let seal = key.as_ref().map(|key| Seal { key, file_id: &self.file_id });
        let opened = open_section(&section, &id, seal)?;
        let unpacked = opened.unpacked(&id)?;
        let block = Block {
            codec: opened.codec,
            stored: opened.body.into_owned(),
            unpacked,
        };
        let expected = content.block_size.min(content.size - b as u64 * content.block_size);
        if block.bytes().len() as u64 != expected {
            return Err(bad(format!("Section '{id}' has the wrong length for its embedded file")));
        }
        Ok(block)
    }
}

/// An open JAZMIN file. Opening reads the trailer and the header only; everything else is read when it is asked for.
///
/// This version reads files with no key. A file that needs a key or a password is refused with [`Error::Key`].
#[derive(Clone)]
pub struct Reader {
    inner: Arc<Inner>,
}

/// A single embedded file streamed block by block (see [`Reader::open_file`]). It is an iterator whose items are
/// the file's blocks, in order; each [`Iterator::next`] decodes and returns the next block's bytes, so peak memory
/// is about one block rather than the whole file. The running SHA-256 is checked once the last block has been
/// yielded: if it does not match, the final item is [`Err`] and iteration then ends.
pub struct FileBlocks {
    reader: Reader,
    path: String,
    /// The SHA-256 the directory gives (lower-case hex), checked after the last block.
    sha256: String,
    blocks: usize,
    block: usize,
    hash: crypto::Sha256,
    /// Set once the stream has ended or failed, so nothing is yielded after that.
    done: bool,
}

impl Iterator for FileBlocks {
    type Item = Result<Vec<u8>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        if self.block >= self.blocks {
            self.done = true;
            let digest = std::mem::replace(&mut self.hash, crypto::Sha256::new()).finish();
            if files::hex(&digest) != self.sha256 {
                return Some(Err(bad(format!("File '{}' does not match its SHA-256", self.path))));
            }
            return None;
        }
        // The content and its key are looked up again for each block (a cheap directory lookup); the bytes of only
        // the one block are held, and decoded by the same code read_file uses.
        let bytes = match self.reader.inner.file_content(&self.path) {
            Ok((content, key)) => self.reader.inner.file_block(content, key.as_deref(), self.block).map(files::Block::into_bytes),
            Err(e) => Err(e),
        };
        match bytes {
            Ok(bytes) => {
                self.hash.update(&bytes);
                self.block += 1;
                Some(Ok(bytes))
            }
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}

/// How [`Reader::verify`] checked the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckedBy {
    /// Each section's CRC-32: accidental damage is found. A file with no key has no stronger check.
    Checksum,
    /// Each section opened with its key (AES-256-GCM): any change to the file is found.
    Encryption,
    /// The owner's signature, and each section's SHA-256 against the digest the signed catalog keeps: any change
    /// to an access-controlled file is found.
    Signature,
}

impl CheckedBy {
    pub fn name(self) -> &'static str {
        match self {
            CheckedBy::Checksum => "checksum",
            CheckedBy::Encryption => "encryption",
            CheckedBy::Signature => "signature",
        }
    }
}

/// What opens a file. The default, nothing, opens a file with no key.
#[derive(Clone, Default)]
pub struct OpenOptions {
    /// The file's key as text: `jzk1-...` (spec 7.2), or for an access-controlled file its owner key or an access
    /// key `jza1-...` (spec 7.6.1).
    pub key: Option<String>,
    /// The file's password.
    pub password: Option<String>,
    /// For an online access key (spec 7.7): its unlock token for this file, `jzu1-...`, from the owner's key
    /// service. Without it such a key is refused with [`Error::UnlockRequired`].
    pub unlock_token: Option<String>,
    /// The time a key that expires is checked against (spec 7.7), in milliseconds since 1970 UTC. The default is
    /// the system clock: give a time to check a file as at that time, for example in tests.
    pub now: Option<i64>,
    /// Where the record of the last use of a key that expires is kept (spec 7.7): by default a folder of the
    /// user's own, which the JavaScript and .NET libraries share.
    pub access_state: AccessState,
    /// Open the file **as of** an earlier version (spec 11.3): the version whose number is this value (0 is the full
    /// write, *k* after *k* appends). Only the sections that version named are read; nothing appended later is seen.
    /// `None` opens the newest version. A value past the newest version is [`Error::Validation`].
    pub as_of: Option<u64>,
}

/// One version a file holds (spec 11.3), as [`Reader::versions`] gives it, newest first.
#[derive(Debug, Clone)]
pub struct Version {
    /// The version number: 0 is the full write, *k* the file after *k* appends.
    pub version: u64,
    /// When this version was written, in milliseconds since 1970-01-01T00:00Z.
    pub written_at: i64,
    /// The note given for this version (spec 11.3), if any.
    pub note: Option<String>,
    /// Each table's live row count at this version (deleted rows excluded), in the file's table order.
    pub rows: Vec<(String, u64)>,
}

impl OpenOptions {
    pub fn key(text: impl Into<String>) -> OpenOptions {
        OpenOptions {
            key: Some(text.into()),
            ..OpenOptions::default()
        }
    }

    pub fn password(text: impl Into<String>) -> OpenOptions {
        OpenOptions {
            password: Some(text.into()),
            ..OpenOptions::default()
        }
    }
}

/// Says which secrets are set, never what they are.
impl std::fmt::Debug for OpenOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let set = |secret: &Option<String>| if secret.is_some() { "set" } else { "none" };
        write!(
            f,
            "OpenOptions {{ key: {}, password: {}, unlock_token: {}, now: {:?}, access_state: {:?} }}",
            set(&self.key),
            set(&self.password),
            set(&self.unlock_token),
            self.now,
            self.access_state
        )
    }
}

/// What [`Reader::verify`] found in a file that passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub checked_by: CheckedBy,
    /// The sections of the file's current version: each was read and checked.
    pub sections: usize,
    /// Their bytes.
    pub bytes: u64,
    /// Bytes the current version does not use: appends leave the headers and lists they replaced.
    pub unused_bytes: u64,
    /// The bytes of a publisher signature block, or 0. It is checked to be whole, not who signed it.
    pub publisher_bytes: u64,
}

/// A file's package settings, read (spec 6.8): a JSON object in which no object repeats a name. Anything else is
/// damage: the file's rows still read, and asking for the settings or checking the whole file says so.
pub(crate) fn package_settings(text: &str) -> Result<Vec<(String, Json)>> {
    match Json::parse_unique(text) {
        Some(Json::Object(settings)) => Ok(settings),
        Some(_) => Err(bad("Package settings are not a JSON object")),
        None => Err(bad("Package settings are not valid JSON, or repeat a name in one object")),
    }
}

impl Reader {
    /// Opens the file at `path`, which has no key.
    pub fn open_path(path: impl AsRef<Path>) -> Result<Reader> {
        Reader::open_path_with(path, &OpenOptions::default())
    }

    /// Opens the file at `path` with its key or password.
    pub fn open_path_with(path: impl AsRef<Path>, options: &OpenOptions) -> Result<Reader> {
        let path = path.as_ref();
        let source = FileSource::new(File::open(path)?)?;
        Reader::open_at(source, options, options.now.unwrap_or_else(now_ms), Some(path.to_path_buf()))
    }

    /// Opens a file with no key from its bytes, wherever they are: [`FileSource`], a `Vec<u8>`, or a [`Source`] of
    /// your own.
    pub fn open(source: impl Source + 'static) -> Result<Reader> {
        Reader::open_with(source, &OpenOptions::default())
    }

    /// Opens a file from its bytes with its key or password. The wrong one, none for a file that needs one, or one
    /// for a file that has none, is [`Error::Key`] (spec 7.5).
    pub fn open_with(source: impl Source + 'static, options: &OpenOptions) -> Result<Reader> {
        Reader::open_at(source, options, options.now.unwrap_or_else(now_ms), None)
    }

    /// Opens a file at the time `now`, in milliseconds since 1970: a key that expires is checked against it. `path`
    /// is the file's path when opened from one (for `changed()` and `refresh()`), or `None` when opened from bytes.
    fn open_at(source: impl Source + 'static, options: &OpenOptions, now: i64, path: Option<PathBuf>) -> Result<Reader> {
        if options.key.is_some() && options.password.is_some() {
            return Err(Error::Validation("Give a key or a password, not both".into()));
        }
        let size = source.len();
        let mut inner = Inner {
            source: Box::new(source),
            path,
            open_options: options.clone(),
            header_envelope: Vec::new(),
            checked: Mutex::new(Checked {
                size,
                tail: [0; TRAILER_SIZE as usize],
            }),
            size,
            flags: 0,
            kdf_iterations: 0,
            file_id: [0; 16],
            keys: None,
            shared: None,
            header: Header::default(),
            header_ref: SectionRef::at(0, 0),
            valid_end: size,
            recovered: false,
            metadata: Json::Object(Vec::new()),
            files: OnceLock::new(),
            shapes: vec![OnceLock::new()],
            owner: OnceLock::new(),
            grants: OnceLock::new(),
            unlocked: Mutex::new(BTreeMap::new()),
            unmasked: AtomicUsize::new(0),
        };
        if size < PREAMBLE_SIZE + TRAILER_SIZE {
            return Err(bad("File is too small to be JAZMIN"));
        }
        let preamble = inner.read(0, PREAMBLE_SIZE)?;
        if &preamble[..4] == DRAFT_MAGIC {
            return Err(bad("This file uses a pre-release JAZMIN draft format. Write it again from its source data."));
        }
        if &preamble[..4] != MAGIC {
            return Err(bad("Not a JAZMIN file (bad magic)"));
        }
        inner.flags = u16_at(&preamble, 4);
        if inner.flags & !KNOWN_FLAGS != 0 {
            return Err(bad(format!("Unsupported file features (flags 0x{:x})", inner.flags)));
        }
        let mut trailer = locate_trailer(&mut inner)?;
        // The newest version's header section, kept when `as_of` opens an earlier one: the expiring-key clock-rollback
        // guard (spec 7.7) must judge against the newest write time, not the opened version's.
        let mut newest_header_ref = None;
        // Open as of an earlier version (spec 11.3): walk the version trailers newest-first by scanning (no header
        // decode, so it works for every key), then use version k's trailer as the file's.
        if let Some(k) = options.as_of {
            let mut chain = vec![(trailer.clone(), inner.valid_end)];
            loop {
                let ceiling = chain.last().expect("chain is non-empty").0.header.offset;
                match scan_trailer_below(inner.source.as_ref(), inner.size, ceiling)? {
                    Some(step) => chain.push(step),
                    None => break,
                }
            }
            let newest = chain.len() as u64 - 1;
            if k > newest {
                return Err(Error::Validation(format!("No version {k}: the newest version is {newest}")));
            }
            newest_header_ref = Some(chain[0].0.header);
            let (chosen, end) = chain[(newest - k) as usize].clone();
            trailer = chosen;
            inner.valid_end = end;
        }
        inner.header_ref = trailer.header;
        inner.file_id.copy_from_slice(&preamble[8..24]);
        // What changed() compares a later version against: the header's envelope, and the file's size and last bytes.
        inner.header_envelope = inner.read(inner.header_ref.offset, ENVELOPE_SIZE as u64)?;
        let tail = inner.read(size - TRAILER_SIZE, TRAILER_SIZE)?;
        inner.checked.get_mut().unwrap_or_else(PoisonError::into_inner).tail.copy_from_slice(&tail);
        let given = options.key.is_some() || options.password.is_some();
        let mut expires = None;
        let shared_header = if inner.flags & FLAG_ACCESS != 0 {
            let (header, when) = open_shared(&mut inner, &preamble, &trailer, options)?;
            expires = when;
            Some(header)
        } else {
            None
        };
        // A key's text is checked before anything is tried with it, whatever the file is.
        let key = match shared_header {
            Some(_) => None,
            None => options.key.as_deref().map(keys::parse_key).transpose()?,
        };
        if shared_header.is_some() {
            // Opened above.
        } else if inner.flags & FLAG_ENCRYPTED != 0 {
            let master = match (key, &options.password) {
                (Some(key), _) => key,
                (None, Some(password)) => {
                    if inner.flags & FLAG_PASSWORD == 0 {
                        return Err(Error::Key("This file was encrypted with a key, not a password".into()));
                    }
                    // Checked before the key is derived: a hostile file could otherwise hold the reader for hours.
                    let iterations = u32_at(&preamble, 56);
                    let accepted = std::num::NonZeroU32::new(iterations).filter(|_| KDF_ITERATIONS.contains(&iterations));
                    let iterations = accepted.ok_or_else(|| {
                        bad(format!(
                            "The file asks for {iterations} password iterations; readers accept {} to {}",
                            KDF_ITERATIONS.start(),
                            KDF_ITERATIONS.end()
                        ))
                    })?;
                    inner.kdf_iterations = iterations.get();
                    crypto::password_key(password, &preamble[24..56], iterations)
                }
                (None, None) => return Err(Error::Key("This file is encrypted - supply a key or password".into())),
            };
            let mut salt = [0u8; 32];
            salt.copy_from_slice(&preamble[24..56]);
            inner.keys = Some(Keys::File(FileKeys::new(master, salt)));
        } else if given {
            // Refused, not read: the caller believes the file is protected, and it is not (spec 7.5).
            return Err(Error::Key("A key was supplied but the file is not encrypted".into()));
        }
        // The trailer was checked to lie inside the file; the header's own length is checked as for any section.
        let header = match shared_header {
            Some(header) => header,
            None => {
                let key = inner.keys.as_ref().map(Keys::header_key);
                let seal = key.as_ref().map(|key| Seal { key, file_id: &inner.file_id });
                decode_section(&inner.stored(inner.header_ref, "header")?, "header", seal)?
            }
        };
        inner.header = decode_header(&header)?;
        if let Some(keys) = inner.keys.as_mut().and_then(Keys::file_mut) {
            let keyring = &inner.header.keyring;
            keys.set_keyring(&keyring.data, &keyring.index, &keyring.files);
        }
        if let Some((expires, last_seen)) = expires {
            // The clock-rollback guard (spec 7.7) judges against the newest version's write time. When `as_of` opened
            // an earlier version, decode the newest header (the file-wide header key reads every version) so an
            // expiring key cannot read an old version by winding the clock back past its own expiry.
            let newest_header = match newest_header_ref {
                Some(href) if href.offset != inner.header_ref.offset => {
                    let hkey = inner.keys.as_ref().map(Keys::header_key);
                    let seal = hkey.as_ref().map(|key| Seal { key, file_id: &inner.file_id });
                    Some(decode_header(&decode_section(&inner.stored(href, "header")?, "header", seal)?)?)
                }
                _ => None,
            };
            let header = newest_header.as_ref().unwrap_or(&inner.header);
            let written = if header.modified != 0 { header.modified } else { header.created };
            access::check_expiry(expires, written, now)?;
            last_seen.check(&options.access_state, now)?;
        }
        for feature in &inner.header.reader_features {
            if !READER_FEATURES.contains(&feature.as_str()) {
                return Err(bad(format!(
                    "This file needs the '{feature}' feature, which this JAZMIN reader does not support"
                )));
            }
        }
        if !inner.header.metadata.is_empty() {
            inner.metadata = Json::parse_unique(&inner.header.metadata).ok_or_else(|| bad("Metadata is not valid JSON, or repeats a name in one object"))?;
        }
        Ok(Reader { inner: Arc::new(inner) })
    }

    /// The path this reader was opened from, or [`Error::Validation`] for a reader opened from bytes.
    fn require_path(&self, what: &str) -> Result<&Path> {
        self.inner
            .path
            .as_deref()
            .ok_or_else(|| Error::Validation(format!("{what} needs a reader opened from a file path, not from bytes")))
    }

    /// Whether the file at this reader's path is no longer the version it opened (spec 11.2): an append added a
    /// version, or `update`/`compact`/a key rotation replaced the file (a new file id), or a copy of the file with
    /// another version was put in its place. Cheap: the file's id, size, last 44 bytes and header envelope are
    /// compared, and only a file that grew has its trailer looked for; bytes left by an unfinished append are not a
    /// change, and a file that is gone counts as changed. Only a reader opened from a path answers; a reader opened
    /// from bytes is [`Error::Validation`].
    pub fn changed(&self) -> Result<bool> {
        // A reader opened as of an earlier version (spec 11.3) is a fixed snapshot: that version's bytes do not change
        // in an append-only file, so it never reports changed, and refresh() hands the same reader back.
        if self.inner.open_options.as_of.is_some() {
            return Ok(false);
        }
        let path = self.require_path("changed()")?;
        match open_waiting(path) {
            Some(file) => self.changed_in(&FileSource::new(file)?),
            None => Ok(true), // gone, or could not be opened (on Windows after a short wait for a replace)
        }
    }

    /// Compares the file now in `source` against the version this reader opened; see [`Reader::changed`].
    fn changed_in(&self, source: &FileSource) -> Result<bool> {
        let size = source.len();
        if size < PREAMBLE_SIZE + TRAILER_SIZE {
            return Ok(true);
        }
        let mut id = [0u8; 16];
        source.read_at(8, &mut id)?;
        if id != self.inner.file_id {
            return Ok(true);
        }
        let mut tail = [0u8; TRAILER_SIZE as usize];
        source.read_at(size - TRAILER_SIZE, &mut tail)?;
        let mut checked = self.inner.checked.lock().unwrap_or_else(PoisonError::into_inner);
        if size != checked.size || tail != checked.tail {
            let mut head = [0u8; 6];
            source.read_at(0, &mut head)?;
            let flags = u16_at(&head, 4);
            // When the old bytes are still there, their last 44 included, only the bytes added since can hold a newer
            // trailer: the search need not look below them on every call.
            let grown = size > checked.size && checked.size >= PREAMBLE_SIZE + TRAILER_SIZE && {
                let mut old = [0u8; TRAILER_SIZE as usize];
                source.read_at(checked.size - TRAILER_SIZE, &mut old)?;
                old == checked.tail
            };
            let floor = if grown { checked.size } else { 0 };
            let header = find_header_ref(source, size, flags, floor)?.unwrap_or(self.inner.header_ref);
            if header.offset != self.inner.header_ref.offset || header.length != self.inner.header_ref.length {
                return Ok(true);
            }
        }
        // The same file id, size and trailer can still be another version: a copy appended to alike, put in its
        // place. Its header section differs, and so does the envelope (encrypted: a random nonce; plain: the CRC-32).
        if self.inner.header_ref.offset + ENVELOPE_SIZE as u64 > size {
            return Ok(true);
        }
        let mut envelope = vec![0u8; ENVELOPE_SIZE];
        source.read_at(self.inner.header_ref.offset, &mut envelope)?;
        if envelope != self.inner.header_envelope {
            return Ok(true);
        }
        checked.size = size;
        checked.tail = tail;
        Ok(false)
    }

    /// This reader when the file is unchanged (see [`Reader::changed`]); otherwise a new reader of the new version,
    /// opened from the same path with the same options. This reader keeps reading its version until it is dropped. A
    /// refresh that cannot open the new version (a revoked or expired key, a damaged file) fails as
    /// [`Reader::open_path_with`] would and leaves this reader working. Only a reader opened from a path answers; a
    /// reader opened from bytes is [`Error::Validation`].
    pub fn refresh(&self) -> Result<Reader> {
        let path = self.require_path("refresh()")?;
        if !self.changed()? {
            return Ok(self.clone());
        }
        Reader::open_path_with(path, &self.inner.open_options)
    }

    /// Whether two readers share the one open file (the same `Arc<Inner>`): true when [`Reader::refresh`] gave this
    /// reader back because nothing had changed. For the reader cache.
    pub(crate) fn same_file(&self, other: &Reader) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Whether a lock has been opened on this reader with [`Reader::unlock`] (spec 6.8.1). A lock stays open in every
    /// copy of the reader (they share one open file), so the reader cache keeps such a reader for its holder only and
    /// never hands it to another request.
    pub(crate) fn locks_opened(&self) -> bool {
        !self.inner.unlocked.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }

    /// For a key that expires (spec 7.7), the time it expires, in milliseconds since 1970 UTC; `None` for a key that
    /// does not. The reader cache drops a cached reader whose key has expired and opens the file again.
    pub(crate) fn access_expires(&self) -> Option<i64> {
        self.inner.shared.as_ref().and_then(|shared| shared.expires)
    }

    /// The names of the file's tables, in order. A file with one unnamed table gives `[""]`.
    pub fn tables(&self) -> Vec<&str> {
        self.inner.header.tables.iter().map(|t| t.name.as_str()).collect()
    }

    /// Opens a table by name, or the first table with `None` (spec 6.2).
    pub fn table(&self, name: Option<&str>) -> Result<Table> {
        let tables = &self.inner.header.tables;
        let index = match name {
            None => 0,
            Some(name) => tables.iter().position(|t| t.name == name).ok_or_else(|| {
                let names: Vec<String> = tables.iter().map(|t| format!("'{}'", t.name)).collect();
                Error::Validation(format!("This file has no table '{name}' (tables: {})", names.join(", ")))
            })?,
        };
        Table::open(Arc::clone(&self.inner), index)
    }

    /// The file's metadata (spec 6.6): a JSON object for application data; `{}` when the file has none.
    pub fn metadata(&self) -> &Json {
        &self.inner.metadata
    }

    /// The reader features the file uses (spec 12), as the header lists them.
    pub fn reader_features(&self) -> &[String] {
        &self.inner.header.reader_features
    }

    /// Whether its sorted indexes may be compact (spec 8.1).
    pub(crate) fn has_compact_indexes(&self) -> bool {
        self.reader_features().iter().any(|feature| feature == crate::writer::INDEX_DELTAS)
    }

    /// The writer features the file uses (spec 12), as the header lists them.
    pub fn writer_features(&self) -> &[String] {
        &self.inner.header.writer_features
    }

    /// Whether the file needs a key or a password. Always `false`: this version opens no such file.
    pub fn is_encrypted(&self) -> bool {
        self.inner.flags & FLAG_ENCRYPTED != 0
    }

    /// The PBKDF2 rounds of a file encrypted with a password (spec 7.2); `None` for any other file.
    pub fn password_iterations(&self) -> Option<u32> {
        (self.inner.kdf_iterations > 0).then_some(self.inner.kdf_iterations)
    }

    /// The file is shared with access keys (spec 7.6).
    pub(crate) fn is_shared(&self) -> bool {
        self.inner.shared.is_some()
    }

    /// In a shared file opened with the owner key, what an append needs of it (spec 11.2): the file's secrets, the
    /// key-slot list it keeps and that list's digest, the owner catalog and the owner directory. `None` with any
    /// other key and in a file that is not shared.
    pub(crate) fn owner_append(&self) -> Result<Option<OwnerAppend>> {
        let (Some(shared), Some(keys)) = (&self.inner.shared, self.inner.access_keys()) else {
            return Ok(None);
        };
        let Some((salt, header, owner)) = keys.owner_secrets() else { return Ok(None) };
        let list = self.inner.stored(shared.key_slots, "keyslots")?;
        let access = self.inner.header.access.as_ref();
        let catalog = match access.and_then(|access| access.owner_catalog) {
            Some(r) => Some(self.inner.section(r, "owner/catalog", Scope::Owner)?),
            None => None,
        };
        let directory = match access.and_then(|access| access.owner_directory) {
            Some(r) => {
                let text = self.inner.section(r, "owner", Scope::Owner)?;
                Some(
                    std::str::from_utf8(&text)
                        .ok()
                        .and_then(Json::parse)
                        .ok_or_else(|| bad("The owner directory is not valid JSON"))?,
                )
            }
            None => None,
        };
        Ok(Some(OwnerAppend {
            salt,
            header,
            owner,
            key_slots: shared.key_slots,
            key_slots_digest: crypto::sha256(&[&list]),
            catalog,
            directory,
        }))
    }

    /// The stored files and saved shapes as a rewrite keeps them (spec 11.1): of a file that is not shared, or of a
    /// shared one opened with its owner key, whose owner directory (`owner`) names the file groups.
    pub(crate) fn kept_files(&self, owner: Option<&Json>) -> Result<files::KeptFiles> {
        let inner = &self.inner;
        let mut kept = files::KeptFiles::default();
        let Some(member) = &inner.header.files else { return Ok(kept) };
        // Every directory read and checked, and every path with its content.
        inner.file_index()?;
        // A shared file's directories are listed by their groups' ids, which the owner makes from the names again.
        let mut names = std::collections::HashMap::new();
        if let (Some(owner), Some(keys)) = (owner, inner.access_keys()) {
            for name in owner.get("fileGroups").and_then(Json::as_array).unwrap_or_default() {
                let name = name.as_str().ok_or_else(|| bad("The owner directory's file groups are malformed"))?;
                if let Some(id) = keys.partition_id(name) {
                    names.insert(keys::base64_text(&id), name);
                }
            }
        }
        for (group, r) in &member.directories {
            // Without its name a group's files could not be given to the same keys again.
            let name = match inner.shared {
                None => None,
                Some(_) => Some(
                    *names
                        .get(group)
                        .ok_or_else(|| bad("The owner directory does not name a file group of the file"))?,
                ),
            };
            let mut directory = inner.section(*r, &inner.directory_id(group), Scope::Files(group))?;
            let added = kept.add(&directory, name);
            // It holds the contents' keys.
            directory.fill(0);
            std::hint::black_box(&directory);
            added?;
        }
        Ok(kept)
    }

    /// Gives the bytes of a stored file to `each`, a block at a time, and checks them against its SHA-256. One behind a
    /// lock is read with the owner key, which opens every lock.
    pub(crate) fn each_file_block(&self, path: &str, mut each: impl FnMut(files::Block) -> Result<()>) -> Result<()> {
        let (content, key) = self.inner.file_content(path)?;
        let mut hash = crypto::Sha256::new();
        for b in 0..content.blocks.len() {
            let block = self.inner.file_block(content, key.as_deref(), b)?;
            hash.update(block.bytes());
            each(block)?;
        }
        if files::hex(&hash.finish()) != content.sha256 {
            return Err(bad(format!("File '{path}' does not match its SHA-256")));
        }
        Ok(())
    }

    /// The content of a stored file and its key: an append refers to it where it is. One behind a lock is opened with
    /// the owner key, which opens every lock.
    pub(crate) fn stored_content(&self, path: &str) -> Result<(&files::Content, Option<Vec<u8>>)> {
        self.inner.file_content(path)
    }

    /// What the directory says of the content of a stored file.
    pub(crate) fn file_content_facts(&self, path: &str) -> Result<files::ContentFacts<'_>> {
        let (content, _) = self.inner.file_content(path)?;
        Ok(files::ContentFacts {
            size: content.size,
            sha256: &content.sha256,
            block_size: content.block_size,
            lock: content.lock.as_deref(),
        })
    }

    /// In a shared file opened with an access key, what it sends back with (spec 7.8, 7.9.1); `None` with the
    /// owner key and in a file that is not shared.
    pub(crate) fn sender(&self) -> Option<&Sender> {
        self.inner.shared.as_ref().and_then(|shared| shared.sender.as_ref())
    }

    /// Whether the file's grants limit what keys send back (spec 7.9.1): its writer feature `edit-limits`, or its
    /// package's `editByKey`.
    pub(crate) fn has_edit_limits(&self) -> Result<bool> {
        if self.writer_features().iter().any(|feature| feature == "edit-limits") {
            return Ok(true);
        }
        let Some(files) = &self.inner.header.files else { return Ok(false) };
        Ok(!files.package.is_empty() && package_settings(&files.package)?.iter().any(|(name, _)| name == "editByKey"))
    }

    /// The keys of a file encrypted with a key or a password: an append seals its sections with them (spec 11.2).
    pub(crate) fn file_keys(&self) -> Option<&FileKeys> {
        self.inner.keys.as_ref().and_then(Keys::file)
    }

    /// The preamble's file id (spec 4.1), which an append keeps.
    pub(crate) fn file_id(&self) -> [u8; 16] {
        self.inner.file_id
    }

    /// The preamble's flags (spec 4.1).
    pub(crate) fn flags(&self) -> u16 {
        self.inner.flags
    }

    /// Where the version that was opened ends: the end of the file, or of its last valid trailer when an append did
    /// not finish (spec 11.2).
    pub(crate) fn valid_end(&self) -> u64 {
        self.inner.valid_end
    }

    /// The header as it was decoded (spec 6.1).
    pub(crate) fn header(&self) -> &Header {
        &self.inner.header
    }

    /// The header's message as it is stored, decrypted: an append keeps every field of it that it does not change,
    /// those this reader does not know included. In a shared file, for its owner only (`H` seals the header).
    pub(crate) fn header_message(&self) -> Result<Vec<u8>> {
        let inner = &self.inner;
        if inner.shared.is_some() && !inner.sees_everything() {
            return Err(Error::Unsupported("The header of a shared file is opened with its key slots".into()));
        }
        let key = inner.keys.as_ref().map(Keys::header_key);
        let seal = key.as_ref().map(|key| Seal { key, file_id: &inner.file_id });
        decode_section(&inner.stored(inner.header_ref, "header")?, "header", seal)
    }

    /// Decodes the header of the version whose header section is `href`, with the file's header key (the key, salt
    /// and `H` are the same across versions, spec 11.2).
    fn version_header(&self, href: SectionRef) -> Result<Header> {
        let inner = &self.inner;
        let key = inner.keys.as_ref().map(Keys::header_key);
        let seal = key.as_ref().map(|key| Seal { key, file_id: &inner.file_id });
        let bytes = decode_section(&inner.stored(href, "header")?, "header", seal)?;
        crate::catalog::decode_header(&bytes)
    }

    /// The versions this file holds (spec 11.3), newest first. Version 0 is the full write; version *k* is the file
    /// after *k* appends. The walk follows each header's `previous`, falling back to the backward trailer scan for a
    /// version written without it, so every file — including those from formats 1.0 to 1.7.x — enumerates. For an
    /// access-controlled file this needs the owner key, because each version's header is the owner's (spec 7.6).
    pub fn versions(&self) -> Result<Vec<Version>> {
        let inner = &self.inner;
        if inner.shared.is_some() && !inner.sees_everything() {
            return Err(Error::Unsupported("Listing versions needs the owner key for an access-controlled file".into()));
        }
        let mut out = Vec::new();
        let mut header_ref = inner.header_ref;
        let mut header = self.version_header(header_ref)?;
        loop {
            let version = header.append_count;
            let written_at = if version == 0 { header.created } else { header.modified };
            let note = (!header.note.is_empty()).then(|| header.note.clone());
            let rows = header
                .tables
                .iter()
                .map(|table| (table.name.clone(), table.row_count.saturating_sub(table.deleted_count)))
                .collect();
            out.push(Version {
                version,
                written_at,
                note,
                rows,
            });
            if version == 0 {
                break; // version 0 is the full write: the chain ends here
            }
            // Find version k-1. Follow `previous` only when it points to an earlier valid trailer whose header really
            // is version k-1: a writer that preserves unknown header fields copies `previous` (and `note`) across an
            // append (spec 11.3), so a stale pointer would skip a version and mis-attribute its note. When `previous`
            // is absent or does not check out, fall back to the backward scan, which always reaches the adjacent
            // version (and is how files written before versions, formats 1.0 to 1.7.x, enumerate). The candidate
            // header decoded for the check is reused as the next step's, so each version's header is decoded once.
            let want = version - 1;
            let via_previous = if header.previous != 0 {
                trailer_at(inner.source.as_ref(), header.previous, inner.size)?
                    .filter(|trailer| trailer.header.offset < header_ref.offset)
                    .and_then(|trailer| match self.version_header(trailer.header) {
                        Ok(h) if h.append_count == want => Some((trailer.header, h)),
                        _ => None,
                    })
            } else {
                None
            };
            (header_ref, header) = match via_previous {
                Some(pair) => pair,
                None => {
                    let trailer = scan_trailer_below(inner.source.as_ref(), inner.size, header_ref.offset)?
                        .map(|(trailer, _)| trailer.header)
                        .ok_or_else(|| bad("Version chain: the version before an appended version could not be found"))?;
                    (trailer, self.version_header(trailer)?)
                }
            };
        }
        Ok(out)
    }

    /// The embedded files the key sees (spec 6.8), in the order of their paths as text. A file with none gives an
    /// empty list. With an access key: the files with no group, and those of the groups the key was granted.
    pub fn files(&self) -> Result<Vec<EmbeddedFile>> {
        Ok(self.inner.file_index()?.list())
    }

    /// The locks the key sees (spec 6.8.1, 7.6.8), in the order of their ids as text: those of the embedded
    /// files it sees, and those of the masked columns it was granted. What is behind a lock is read only once
    /// the lock is opened, with [`Reader::unlock`]. The owner key opens every lock, and lists every lock of the
    /// file. A file with no locks gives an empty list.
    pub fn locks(&self) -> Result<Vec<LockInfo>> {
        let inner = &self.inner;
        let of_masks = inner.shared.as_ref().map(|shared| &shared.masks.locks);
        let of_files = inner.file_index()?.locks.keys();
        let mut ids: Vec<&String> = of_files
            .chain(of_masks.into_iter().flatten().map(|(id, _)| id))
            .chain(inner.owner_directory()?.locks.keys())
            .collect();
        ids.sort_by(|a, b| files::text_order(a, b));
        ids.dedup();
        let mut list = Vec::with_capacity(ids.len());
        for id in ids {
            list.extend(self.lock_info(id)?);
        }
        Ok(list)
    }

    /// A lock as the file directories list it, or else as the key's slot does for its masked columns.
    fn lock(&self, id: &str) -> Result<Option<&locks::Lock>> {
        let of_masks = || self.inner.shared.as_ref().and_then(|shared| shared.masks.locks.get(id));
        Ok(self.inner.file_index()?.locks.get(id).or_else(of_masks))
    }

    /// A lock as a reader lists it; `None` for a lock the key does not see.
    fn lock_info(&self, id: &str) -> Result<Option<LockInfo>> {
        let (kind, own_service) = match (self.lock(id)?, self.inner.owner_directory()?.locks.get(id)) {
            (Some(lock), _) => (lock.kind, &lock.key_service),
            (None, Some(lock)) => (lock.kind, &lock.key_service),
            (None, None) => return Ok(None),
        };
        // The key service of a lock that names none of its own (spec 6.8.2): the file's.
        let key_service = match own_service {
            _ if !kind.needs_token() => None,
            Some(own) => Some(own.clone()),
            None => self.package()?.and_then(|settings| locks::key_service_address(settings.get("keyService"))),
        };
        Ok(Some(LockInfo {
            id: id.to_owned(),
            kind,
            unlocked: self.inner.with_lock_key(id, |_| ())?.is_some(),
            key_service,
        }))
    }

    /// Opens a lock (spec 6.8.1) for as long as the file is open, in every copy of this reader: with the
    /// password of a password lock, the unlock token (`jzf1-...`, from the file owner's key service) of an
    /// online one, and both for a lock of both kinds. What the lock does not need is not looked at. A lock the
    /// key does not see, or that is given less than it needs, is [`Error::Validation`]; a wrong password or
    /// token is [`Error::Key`]. Opening a lock that is open does nothing.
    ///
    /// A lock of masked columns (spec 7.6.8) adds them to the columns the key reads: take the table again with
    /// [`Reader::table`] to read them. A [`Table`] taken before keeps the columns it had.
    pub fn unlock(&self, id: &str, password: Option<&str>, unlock_token: Option<&str>) -> Result<()> {
        let inner = &self.inner;
        let lock = self.lock(id)?;
        // The owner key sees every lock of the file, also one that only masked columns use: all are open to it.
        let kind = match (lock, inner.owner_directory()?.locks.get(id)) {
            (Some(lock), _) => lock.kind,
            (None, Some(owned)) => owned.kind,
            (None, None) => return Err(Error::Validation(format!("No lock '{id}' is visible with this key"))),
        };
        if password.is_none() && kind.needs_password() || unlock_token.is_none() && kind.needs_token() {
            return Err(Error::Validation(format!("Lock '{id}' needs {}", kind.needs())));
        }
        if inner.with_lock_key(id, |_| ())?.is_some() {
            return Ok(());
        }
        // A lock that is not open is one of the key's own lists: the owner's are all open.
        let Some(lock) = lock else { return Ok(()) };
        let groups = inner.shared.as_ref().map_or(&[][..], |shared| &shared.masks.groups);
        let masked: Vec<(&str, &MaskedGroup)> = groups.iter().filter(|(_, g)| g.lock == id).map(|(group, g)| (group.as_str(), g)).collect();
        let (key, groups) = lock.open(password, unlock_token, &masked)?;
        // One at a time: a lock that another copy of the reader opened meanwhile is not opened twice.
        let mut unlocked = inner.unlocked.lock().unwrap_or_else(PoisonError::into_inner);
        if unlocked.contains_key(id) {
            return Ok(());
        }
        unlocked.insert(id.to_owned(), key);
        if let (false, Some(keys)) = (groups.is_empty(), inner.access_keys()) {
            // The groups first, then the count: a list of shapes made for the new count has the new columns.
            keys.unmask(groups);
            inner.unmasked.fetch_add(1, Ordering::Release);
        }
        Ok(())
    }

    /// The saved export shapes the key can use (spec 6.8), in the order of their names as text. A file with none
    /// gives an empty list. With an access key: the shapes of the file groups the key sees, less any that uses a
    /// column, in any table it reads, that the key cannot see (checked as spec 10.4 checks a shape).
    pub fn shapes(&self) -> Result<&[SavedShape]> {
        let opened = self.inner.unmasked.load(Ordering::Acquire);
        let list = &self.inner.shapes[opened.min(self.inner.shapes.len() - 1)];
        if let Some(shapes) = list.get() {
            return Ok(shapes);
        }
        let saved = &self.inner.file_index()?.shapes;
        let mut shapes = Vec::new();
        if !saved.is_empty() {
            // The columns the key sees of every table: a shape reads one table and may link to others.
            let mut tables = Vec::new();
            for name in self.tables() {
                tables.push((name, self.table(Some(name))?.columns().to_vec()));
            }
            shapes = crate::shape::usable(saved.values(), &tables);
        }
        Ok(list.get_or_init(|| shapes))
    }

    /// Runs a saved export shape by name (spec 6.8, 10.4) and gives its JSON. The shape reads the table it was saved
    /// for, or the first table. A name that is not in [`Reader::shapes`] is [`Error::Validation`].
    pub fn saved_shape_json(&self, name: &str, options: &ShapeOptions) -> Result<String> {
        let saved = self.shapes()?.iter().find(|shape| shape.name == name);
        let saved = saved.ok_or_else(|| Error::Validation(format!("No saved shape '{name}' is visible with this key")))?;
        self.table(saved.table.as_deref())?.shape_json(&saved.shape, options)
    }

    /// Runs a saved export shape by name and gives its XML under a root element named `root`: see
    /// [`Reader::saved_shape_json`] and [`Table::write_shape_xml`].
    pub fn saved_shape_xml(&self, name: &str, options: &ShapeOptions, root: &str) -> Result<String> {
        let saved = self.shapes()?.iter().find(|shape| shape.name == name);
        let saved = saved.ok_or_else(|| Error::Validation(format!("No saved shape '{name}' is visible with this key")))?;
        self.table(saved.table.as_deref())?.shape_xml(&saved.shape, options, root)
    }

    /// A JSON Schema (draft 2020-12) describing the JSON a saved export shape gives, by its name: see
    /// [`Reader::saved_shape_json`] and [`Table::shape_schema`]. A name that is not in [`Reader::shapes`] is
    /// [`Error::Validation`].
    pub fn saved_shape_schema(&self, name: &str) -> Result<Json> {
        let saved = self.shapes()?.iter().find(|shape| shape.name == name);
        let saved = saved.ok_or_else(|| Error::Validation(format!("No saved shape '{name}' is visible with this key")))?;
        self.table(saved.table.as_deref())?.shape_schema(&saved.shape)
    }

    /// The file's package settings (spec 6.8), a JSON object as the file holds it: what a viewer shows and how
    /// (`entry`, `title`, `pages`, page settings for PDFs and more). `None` for a file with none. They are in the
    /// header, so every key reads them. A file whose grants limit what keys send back keeps its edit settings as
    /// `editByKey` (spec 7.9.1): they are given here as `edit`, as in a file without limits.
    pub fn package(&self) -> Result<Option<Json>> {
        let Some(files) = &self.inner.header.files else { return Ok(None) };
        if files.package.is_empty() {
            return Ok(None);
        }
        let mut settings = package_settings(&files.package)?;
        if let Some(at) = settings.iter().position(|(name, _)| name == "editByKey") {
            let (_, by_key) = settings.remove(at);
            if !settings.iter().any(|(name, _)| name == "edit") {
                settings.push(("edit".into(), by_key));
            }
        }
        Ok(Some(Json::Object(settings)))
    }

    /// A whole embedded file, checked against its SHA-256. A path the key does not see is [`Error::Validation`],
    /// as a path the file does not have. The file is held in memory whole: for a part of a large file use
    /// [`Reader::read_file_range`].
    pub fn read_file(&self, path: &str) -> Result<Vec<u8>> {
        let (content, key) = self.inner.file_content(path)?;
        let mut bytes = Vec::new();
        for b in 0..content.blocks.len() {
            bytes.extend_from_slice(self.inner.file_block(content, key.as_deref(), b)?.bytes());
        }
        if files::hex(&crypto::sha256(&[&bytes])) != content.sha256 {
            return Err(bad(format!("File '{path}' does not match its SHA-256")));
        }
        Ok(bytes)
    }

    /// Bytes `start` up to, not including, `end` of an embedded file (`None`: to its end). Only the blocks that
    /// hold them are read. An `end` past the end of the file means its end; a `start` past it is
    /// [`Error::Validation`].
    pub fn read_file_range(&self, path: &str, start: u64, end: Option<u64>) -> Result<Vec<u8>> {
        let (content, key) = self.inner.file_content(path)?;
        let stop = end.unwrap_or(content.size).min(content.size);
        if start > stop {
            return Err(Error::Validation("Invalid file range".into()));
        }
        let size = content.block_size;
        let mut bytes = Vec::new();
        let mut b = start / size;
        while b.saturating_mul(size) < stop {
            let block = self.inner.file_block(content, key.as_deref(), b as usize)?;
            let from = start.saturating_sub(b * size) as usize;
            let to = (stop - b * size).min(block.bytes().len() as u64) as usize;
            bytes.extend_from_slice(&block.bytes()[from..to]);
            b += 1;
        }
        Ok(bytes)
    }

    /// Streams a single embedded file block by block, holding only about one block in memory at a time rather than
    /// the whole file (which [`Reader::read_file`] does). The returned [`FileBlocks`] is an iterator that yields
    /// each block's bytes in order, decoded the same way as [`Reader::read_file`]; after the last block the running
    /// SHA-256 is checked, and a file that does not match it ends the stream with [`Error::Format`]. A path the key
    /// does not see, or a file behind a closed lock, fails here, before any block is read. This mirrors the
    /// reference libraries' `openFile`.
    pub fn open_file(&self, path: &str) -> Result<FileBlocks> {
        // Resolving the content now reports a missing path or a closed lock up front, as read_file does.
        let (content, _) = self.inner.file_content(path)?;
        Ok(FileBlocks {
            reader: self.clone(),
            path: path.to_owned(),
            sha256: content.sha256.clone(),
            blocks: content.blocks.len(),
            block: 0,
            hash: crypto::Sha256::new(),
            done: false,
        })
    }

    /// When the file was written, in milliseconds since 1970-01-01T00:00Z.
    pub fn created(&self) -> i64 {
        self.inner.header.created
    }

    /// When rows were last appended, in milliseconds since 1970-01-01T00:00Z; 0 when never.
    pub fn modified(&self) -> i64 {
        self.inner.header.modified
    }

    /// Checks every section of the file's current version, not only those a query reads: each CRC-32, each
    /// envelope, each compressed section by decompressing it, one section at a time. Also the preamble and trailer
    /// values no checksum covers, the package settings and file directories (that they can be read), and that a
    /// publisher signature block is whole. A file that fails gives [`Error::Format`], naming the first section.
    pub fn verify(&self) -> Result<Verified> {
        self.verify_with(false)
    }

    /// The quick whole-file check of a plain file: each section's CRC-32 and envelope, without decompressing it,
    /// several times faster. Everything else [`Reader::verify`] checks is checked the same. The decompressed length
    /// a compressed section's envelope gives is not in its CRC-32, so a change to it is left to the query that reads
    /// the section. A file with a key or password, and a shared file, are checked the same either way.
    pub fn verify_quick(&self) -> Result<Verified> {
        self.verify_with(true)
    }

    fn verify_with(&self, quick: bool) -> Result<Verified> {
        let inner = &self.inner;
        if inner.shared.is_some() && !inner.sees_everything() {
            return Err(Error::Validation("Only the owner key can check the whole of an access-controlled file".into()));
        }
        if inner.recovered {
            return Err(bad(
                "The file ends in an append that did not finish, or whose end was changed: this reader opened the version before it",
            ));
        }
        if let Some(shared) = &inner.shared {
            return self.verify_shared(shared);
        }
        let preamble = inner.read(0, PREAMBLE_SIZE)?;
        let trailer = inner.read(inner.valid_end - TRAILER_SIZE, TRAILER_SIZE)?;
        // Fields no checksum or tag covers, checked for the values the format allows (4.1, 4.2, 11.2): reserved bytes;
        // no salt in a file with no key; PASSWORD only on an encrypted file, with an iteration count readers accept,
        // and iterations only then.
        let encrypted = inner.keys.is_some();
        let iterations = u32_at(&preamble, 56);
        let fixed = u16_at(&preamble, 6) == 0
            && u32_at(&preamble, 60) == 0
            && (encrypted || preamble[24..56].iter().all(|b| *b == 0))
            && if inner.flags & FLAG_PASSWORD != 0 {
                encrypted && KDF_ITERATIONS.contains(&iterations)
            } else {
                iterations == 0
            }
            && (inner.header.append_count == 0 || inner.flags & FLAG_APPENDED != 0)
            && trailer[12..36].iter().all(|b| *b == 0);
        if !fixed {
            return Err(bad("The preamble or trailer has values the format does not allow - the file was modified"));
        }

        let end = inner.valid_end - TRAILER_SIZE; // sections lie between the preamble and the trailer
                                                  // Each section once, however often it is named, with what keys it in an encrypted file.
        let mut sections: BTreeMap<u64, (SectionRef, String, KeyedBy)> = BTreeMap::new();
        let mut add = |r: SectionRef, id: String, keyed_by: KeyedBy| -> Result<()> {
            if r.length == 0 || sections.contains_key(&r.offset) {
                return Ok(());
            }
            if r.offset < PREAMBLE_SIZE || r.offset + u64::from(r.length) > end {
                return Err(bad(format!("Section '{id}' lies outside the file")));
            }
            sections.insert(r.offset, (r, id, keyed_by));
            Ok(())
        };
        add(inner.header_ref, "header".into(), KeyedBy::Header)?;
        for (i, r) in inner.header.deltas.iter().enumerate() {
            add(*r, format!("delta/{i}"), KeyedBy::Group(Group::Data))?;
        }
        let file_keys = inner.keys.as_ref().and_then(Keys::file);
        if let Some(files) = &inner.header.files {
            for (group, r) in &files.directories {
                add(*r, inner.directory_id(group), KeyedBy::Group(Group::Files))?;
            }
            for content in inner.file_index()?.contents.values() {
                for (b, block) in content.blocks.iter().enumerate() {
                    add(*block, format!("file/{}/{b}", content.id), KeyedBy::Content(content.key.clone()))?;
                }
            }
            if !files.package.is_empty() {
                package_settings(&files.package)?;
            }
        }
        for t in 0..inner.header.tables.len() {
            let table = Table::open(Arc::clone(inner), t)?;
            let def = table.def();
            if let Some(r) = def.partition_table {
                add(r, format!("{t}/partitions"), KeyedBy::Group(Group::Data))?;
            }
            if let Some(r) = def.deletes {
                add(r, format!("{t}/deletes/{}", def.deleted_count), KeyedBy::Group(Group::Data))?;
            }
            let chunks = table.chunks()?;
            for segment in &chunks.segments {
                add(
                    segment.section,
                    format!("{t}/dir/{}{}", segment.partition, segment.suffix),
                    KeyedBy::Group(Group::Data),
                )?;
                for (b, r) in segment.statistics.iter().map(|block| &block.section).enumerate() {
                    add(
                        *r,
                        format!("{t}/stats/{}/{b}{}", segment.partition, segment.suffix),
                        KeyedBy::Group(Group::Data),
                    )?;
                }
            }
            for o in 0..chunks.row_count.len() {
                for (g, group) in def.column_groups.iter().enumerate() {
                    add(chunks.part(o, g), format!("{t}/chunk/{o}/{}", group.name), KeyedBy::Group(Group::Data))?;
                }
            }
            for ix in &table.indexes {
                let base = if ix.segment == 0 {
                    format!("{t}/index/{}/{}", ix.column, ix.kind)
                } else {
                    format!("{t}/index/{}/{}/{}", ix.column, ix.kind, ix.segment)
                };
                add(ix.section, base.clone(), KeyedBy::Group(Group::Index))?;
                if ix.kind != "sorted" {
                    continue;
                }
                let directory = decode_index_directory(&inner.section(ix.section, &base, Scope::Index)?)?;
                for (n, page) in directory.pages.iter().enumerate() {
                    add(*page, format!("{base}/page/{n}"), KeyedBy::Group(Group::Index))?;
                }
                if let Some(r) = directory.nulls {
                    add(r, format!("{base}/nulls"), KeyedBy::Group(Group::Index))?;
                }
            }
        }

        let mut bytes = 0u64;
        for (r, id, keyed_by) in sections.values() {
            let section = inner.stored(*r, id)?;
            match file_keys {
                None => {
                    // The CRC-32 covers the payload, not the envelope: its fixed bytes are checked here, and its
                    // codec and lengths by decoding the section (quick: its codec and, stored as it is, its length;
                    // the decompressed length is left to the query that reads the section).
                    if section[1] != 0 || section[2] != 0 || section[3] != 0 {
                        return Err(bad(format!("Section '{id}' has an invalid envelope")));
                    }
                    if quick {
                        check_quick(&section, id)?;
                    } else {
                        decode_section(&section, id, None)?;
                    }
                }
                Some(keys) => {
                    // Opened with its key: the tag covers the payload and, as associated data, the envelope.
                    let changed = || bad(format!("Section '{id}' failed its authentication check - the file was modified"));
                    let derived;
                    let key = match keyed_by {
                        KeyedBy::Header => keys.header_key(),
                        KeyedBy::Group(group) => {
                            derived = keys.section_key(*group, id)?;
                            &derived
                        }
                        KeyedBy::Content(Some(content_key)) => {
                            derived = keys.content_key(content_key, id);
                            &derived
                        }
                        // A file behind a lock: its key is not in the file, so this reader cannot check its blocks.
                        KeyedBy::Content(None) => return Err(changed()),
                    };
                    match decode_section(&section, id, Some(Seal { key, file_id: &inner.file_id })) {
                        Err(Error::Key(_)) => return Err(changed()),
                        other => other?,
                    };
                }
            }
            bytes += u64::from(r.length);
        }
        let publisher_bytes = self.publisher_block_bytes()?;
        let used = bytes + publisher_bytes;
        let all = end - PREAMBLE_SIZE;
        // Only appends leave bytes behind: in a file never appended to, every byte is a section, the trailer or the block.
        if used != all && (used > all || inner.header.append_count == 0) {
            return Err(bad(
                "Some bytes are not part of the file, which was never appended to, or sections overlap - the file was modified",
            ));
        }
        Ok(Verified {
            checked_by: if file_keys.is_some() { CheckedBy::Encryption } else { CheckedBy::Checksum },
            sections: sections.len(),
            bytes,
            unused_bytes: all - used,
            publisher_bytes,
        })
    }

    /// The whole-file check of an access-controlled file, by its owner: the signature over the header and the
    /// key-slot list, then every section the signed catalog names, by its digest (spec 7.6.4, 7.6.5).
    fn verify_shared(&self, shared: &Shared) -> Result<Verified> {
        let inner = &self.inner;
        let preamble = inner.read(0, PREAMBLE_SIZE)?;
        // Fields no signature covers, checked for the values the format allows (4.1, 7.6): reserved bytes, no
        // password and no iterations.
        let fixed = u16_at(&preamble, 6) == 0
            && u32_at(&preamble, 60) == 0
            && u32_at(&preamble, 56) == 0
            && inner.flags & FLAG_PASSWORD == 0
            && (inner.header.append_count == 0 || inner.flags & FLAG_APPENDED != 0);
        if !fixed {
            return Err(bad("The preamble or trailer has values the format does not allow - the file was modified"));
        }
        let end = inner.valid_end - TRAILER_SIZE;
        let header_section = inner.stored(inner.header_ref, "header")?;
        let list_section = inner.stored(shared.key_slots, "keyslots")?;
        let signature_section = inner.stored(shared.signature, "signature")?;
        // Its envelope's reserved bytes are in neither its CRC-32 nor the signed message.
        if signature_section[2] != 0 || signature_section[3] != 0 {
            return Err(bad("Section 'signature' has an invalid envelope"));
        }
        let message = access::signed_message(&inner.file_id, &list_section, &header_section);
        access::check_signed_by(&plain(&signature_section, "signature")?, &message, &shared.owner_public)?;

        // Each section once, however often it is named. The three above are covered by the signature itself.
        let mut sections: BTreeMap<u64, (SectionRef, String, bool)> = BTreeMap::new();
        for (r, id) in [(inner.header_ref, "header"), (shared.key_slots, "keyslots"), (shared.signature, "signature")] {
            sections.insert(r.offset, (r, id.to_owned(), false));
        }
        let mut add = |r: SectionRef, id: String| -> Result<()> {
            if r.length == 0 || sections.contains_key(&r.offset) {
                return Ok(());
            }
            if r.offset < PREAMBLE_SIZE || r.offset + u64::from(r.length) > end {
                return Err(bad(format!("Section '{id}' lies outside the file")));
            }
            sections.insert(r.offset, (r, id, true));
            Ok(())
        };
        for (n, page) in access::key_slot_pages(&plain(&list_section, "keyslots")?)?.into_iter().enumerate() {
            add(page, format!("keyslots/{n}"))?;
        }
        let mut owner_tables = Vec::new();
        if let Some(info) = &inner.header.access {
            if let Some(r) = info.owner_directory {
                add(r, "owner".into())?;
            }
            if let Some(r) = info.owner_catalog {
                add(r, "owner/catalog".into())?;
                owner_tables = decode_owner_catalog(&inner.section(r, "owner/catalog", Scope::Owner)?)?;
            }
        }
        for (i, r) in inner.header.deltas.iter().enumerate() {
            add(*r, format!("delta/{i}"))?;
        }
        // The owner opens every file group's directory, so every embedded file's blocks are checked.
        if let Some(files) = &inner.header.files {
            for (group, r) in &files.directories {
                add(*r, inner.directory_id(group))?;
            }
            for content in inner.file_index()?.contents.values() {
                for (b, block) in content.blocks.iter().enumerate() {
                    add(*block, format!("file/{}/{b}", content.id))?;
                }
            }
            if !files.package.is_empty() {
                package_settings(&files.package)?;
            }
        }
        for t in 0..inner.header.tables.len() {
            let table = Table::open(Arc::clone(inner), t)?;
            let def = table.def();
            if let Some(r) = def.partition_table {
                add(r, format!("{t}/partitions"))?;
            }
            if let Some(r) = def.deletes {
                add(r, format!("{t}/deletes/{}", def.deleted_count))?;
            }
            for group in &def.column_groups {
                if let Some(r) = group.definitions {
                    add(r, format!("{t}/columns/{}", group.name))?;
                }
            }
            let chunks = table.chunks()?;
            for segment in &chunks.segments {
                add(segment.section, format!("{t}/dir/{}{}", segment.partition, segment.suffix))?;
                for (b, block) in segment.statistics.iter().enumerate() {
                    add(block.section, format!("{t}/stats/{}/{b}{}", segment.partition, segment.suffix))?;
                }
            }
            for o in 0..chunks.row_count.len() {
                for (g, group) in def.column_groups.iter().enumerate() {
                    add(chunks.part(o, g), format!("{t}/chunk/{}/{}", chunks.ordinal[o], group.name))?;
                }
            }
            for ix in &table.indexes {
                let base = if ix.segment == 0 {
                    format!("{t}/index/{}/{}", ix.column, ix.kind)
                } else {
                    format!("{t}/index/{}/{}/{}", ix.column, ix.kind, ix.segment)
                };
                add(ix.section, base.clone())?;
                if ix.kind != "sorted" {
                    continue;
                }
                let directory = decode_index_directory(&inner.section(ix.section, &base, Scope::Index)?)?;
                for (n, page) in directory.pages.iter().enumerate() {
                    add(*page, format!("{base}/page/{n}"))?;
                }
                if let Some(r) = directory.nulls {
                    add(r, format!("{base}/nulls"))?;
                }
            }
            if let Some(entry) = owner_tables.iter().find(|entry| entry.table == t as u64) {
                if let Some(r) = entry.chunk_map {
                    add(r, format!("{t}/chunkmap"))?;
                }
                if let Some(r) = entry.chunk_map_appended {
                    add(r, format!("{t}/chunkmap/{}", entry.chunk_map_segment))?;
                }
            }
        }

        let mut bytes = 0u64;
        for (r, id, by_digest) in sections.values() {
            if *by_digest {
                inner.check_digest(&inner.stored(*r, id)?, *r, id)?;
            }
            bytes += u64::from(r.length);
        }
        let publisher_bytes = self.publisher_block_bytes()?;
        let used = bytes + publisher_bytes;
        let all = end - PREAMBLE_SIZE;
        if used != all && (used > all || inner.header.append_count == 0) {
            return Err(bad(
                "Some bytes are not part of the file, which was never appended to, or sections overlap - the file was modified",
            ));
        }
        Ok(Verified {
            checked_by: CheckedBy::Signature,
            sections: sections.len(),
            bytes,
            unused_bytes: all - used,
            publisher_bytes,
        })
    }

    /// The length of the publisher signature block just before the header (spec 6.9.1), or 0 without one.
    fn publisher_block_bytes(&self) -> Result<u64> {
        let inner = &self.inner;
        let end = inner.header_ref.offset;
        if end < PREAMBLE_SIZE + PUBLISHER_FOOTER_SIZE {
            return Ok(0);
        }
        let footer = inner.read(end - PUBLISHER_FOOTER_SIZE, PUBLISHER_FOOTER_SIZE)?;
        if &footer[12..16] != PUBLISHER_MAGIC {
            return Ok(0);
        }
        let length = u64::from(u32_at(&footer, 0));
        let damaged = || bad("The publisher signature block before the header is damaged - the file was modified");
        let start = (end - PUBLISHER_FOOTER_SIZE)
            .checked_sub(length)
            .filter(|s| *s >= PREAMBLE_SIZE)
            .ok_or_else(damaged)?;
        if u16_at(&footer, 8) != 1 || u16_at(&footer, 10) != 0 || crc32(&inner.read(start, length)?) != u32_at(&footer, 4) {
            return Err(damaged());
        }
        Ok(PUBLISHER_FOOTER_SIZE + length)
    }
}

/// For a key that expires: when, and the record of its last use.
type Expiring = Option<(i64, LastSeen)>;

/// Opens an access-controlled file with its owner key or an access key (spec 7.6.6): checks who signed it and the
/// signature, finds and opens the key's slot, and opens the header. Gives the header's payload and when the key
/// expires.
fn open_shared(inner: &mut Inner, preamble: &[u8], trailer: &Trailer, options: &OpenOptions) -> Result<(Vec<u8>, Expiring)> {
    let text = match (&options.key, &options.password) {
        (Some(key), None) => key,
        _ => return Err(Error::Key("This file is access-controlled - supply its owner key or an access key".into())),
    };
    let key = keys::parse_any_key(text)?;
    if inner.flags & FLAG_ENCRYPTED == 0 || inner.flags & FLAG_PASSWORD != 0 || u32_at(preamble, 56) != 0 {
        return Err(bad("An access-controlled file is encrypted, and never with a password"));
    }
    if trailer.key_slots.length == 0 || trailer.signature.length == 0 {
        return Err(bad("Key-slot or signature section is missing"));
    }
    let header_section = inner.stored(trailer.header, "header")?;
    let list_section = inner.stored(trailer.key_slots, "keyslots")?;
    let signature = plain(&inner.stored(trailer.signature, "signature")?, "signature")?;
    let message = access::signed_message(&inner.file_id, &list_section, &header_section);
    let owner_public = access::check_signature(&signature, &message, &key)?;

    // The signed list gives each page's digest: only the page that can hold this key's slot is read and checked.
    let id = access::slot_id(key.secret());
    let not_granted = || Error::Key("This key has not been granted access to this file".into());
    let (n, page) = access::key_slot_page(&plain(&list_section, "keyslots")?, &id)?.ok_or_else(not_granted)?;
    let page_id = format!("keyslots/{n}");
    let page_section = inner.stored(page, &page_id)?;
    if !page.digest.is_some_and(|digest| crypto::same(&crypto::sha256(&[&page_section]), &digest)) {
        return Err(bad("Key-slot page does not match the owner's signature"));
    }
    let page_raw = plain(&page_section, &page_id)?;
    let (sealed, online) = access::key_slot(&page_raw, &id)?.ok_or_else(not_granted)?;
    // The share of an online slot. A token that is not one is refused whichever key it came with; one given with
    // a key that needs none is not used.
    let share = options.unlock_token.as_deref().map(keys::parse_unlock_token).transpose()?;
    if online && share.is_none() {
        return Err(Error::UnlockRequired("This key needs an unlock token from the file owner's key service".into()));
    }
    let mut salt = [0u8; 32];
    salt.copy_from_slice(&preamble[24..56]);
    let bundle = access::unseal(sealed, key.secret(), share.as_ref().filter(|_| online), &salt, &inner.file_id, &id)?;
    let sender = bundle.owner.is_none().then(|| Sender {
        key_id: id,
        submission: bundle.submission,
        edit: bundle.edit,
    });
    let keys = Keys::Access(AccessKeys::new(
        salt,
        bundle.header,
        bundle.owner,
        bundle.partitions,
        bundle.columns,
        bundle.files,
    ));
    let header = decode_section(
        &header_section,
        "header",
        Some(Seal {
            key: &keys.header_key(),
            file_id: &inner.file_id,
        }),
    )?;
    inner.keys = Some(keys);
    // Each lock of masked columns that is opened changes the columns the key sees: a list of shapes for each.
    inner.shapes = (0..=bundle.masks.locks.len()).map(|_| OnceLock::new()).collect();
    inner.shared = Some(Shared {
        owner_public,
        key_slots: trailer.key_slots,
        signature: trailer.signature,
        masks: bundle.masks,
        sender,
        partition_names: bundle.partition_names,
        expires: bundle.expires,
        online,
    });
    let expires = bundle.expires.map(|expires| (expires, LastSeen::new(key.secret(), &inner.file_id, &id)));
    Ok((header, expires))
}

/// Which of `keys` opens the file `bytes`, a file encrypted with a key (spec 7.3): each key's header key is tried on
/// the header alone, which is far cheaper than opening the file with each. `None` when none does, and for bytes that
/// are not such a file. A change file is found this way among the submission keys of a shared file's grants (7.8).
pub(crate) fn find_key(bytes: &[u8], keys: &[crypto::Secret]) -> Option<usize> {
    let size = bytes.len() as u64;
    if size < PREAMBLE_SIZE + TRAILER_SIZE || &bytes[..4] != MAGIC {
        return None;
    }
    let flags = u16_at(bytes, 4);
    if flags & FLAG_ENCRYPTED == 0 || flags & (FLAG_PASSWORD | FLAG_ACCESS) != 0 {
        return None;
    }
    let trailer = valid_trailer(&bytes[(size - TRAILER_SIZE) as usize..], size - TRAILER_SIZE)?;
    let start = usize::try_from(trailer.header.offset).ok()?;
    let header = bytes.get(start..start.checked_add(trailer.header.length as usize)?)?;
    let mut file_id = [0u8; 16];
    file_id.copy_from_slice(&bytes[8..24]);
    let salt = &bytes[24..56];
    keys.iter().position(|key| {
        let header_key = crypto::Derivation::new(key.bytes(), salt).key(b"JAZMIN/1/header");
        let seal = Seal {
            key: &header_key,
            file_id: &file_id,
        };
        decode_section(header, "header", Some(seal)).is_ok()
    })
}

/// Finds the trailer of the latest complete version: normally the last 44 bytes. In a file that was appended to, an
/// append that did not finish leaves bytes at the end; the version before it is found by looking back for a valid
/// trailer (spec 4.2, 11.2).
fn locate_trailer(inner: &mut Inner) -> Result<Trailer> {
    let size = inner.size;
    let last = inner.read(size - TRAILER_SIZE, TRAILER_SIZE)?;
    if let Some(trailer) = valid_trailer(&last, size - TRAILER_SIZE) {
        return Ok(trailer);
    }
    if inner.flags & FLAG_APPENDED == 0 {
        return Err(bad(if &last[40..44] != MAGIC {
            "Missing trailer - file is truncated or incomplete"
        } else if crc32(&last[..36]) != u32_at(&last, 36) {
            "Trailer failed its CRC-32 check"
        } else {
            "Trailer points outside the file"
        }));
    }
    const BLOCK: u64 = 1 << 20;
    let low = PREAMBLE_SIZE;
    let mut end = size;
    while end > low + TRAILER_SIZE {
        let start = end.saturating_sub(BLOCK).max(low);
        let block = inner.read(start, end - start)?;
        let mut i = block.len();
        while i >= 4 {
            i -= 1;
            // `i` is the last byte of a candidate magic.
            if &block[i - 3..=i] != MAGIC {
                continue;
            }
            let Some(at) = (start + (i as u64 - 3)).checked_sub(40) else { continue };
            if at < PREAMBLE_SIZE || at + TRAILER_SIZE > size {
                continue;
            }
            let candidate = inner.read(at, TRAILER_SIZE)?;
            if let Some(trailer) = valid_trailer(&candidate, at) {
                inner.valid_end = at + TRAILER_SIZE;
                inner.recovered = true;
                return Ok(trailer);
            }
        }
        if start == low {
            break;
        }
        end = start + TRAILER_SIZE; // blocks overlap, so a trailer across their edge is seen whole
    }
    Err(bad("Missing trailer - file is truncated or incomplete"))
}

/// Checks an embedded-file directory (spec 6.8), a JSON section, and gives each content's id and blocks.
/// What keys a section of an encrypted file, for the whole-file check.
enum KeyedBy {
    Header,
    Group(Group),
    /// An embedded file's block: the file's content key from its directory, or `None` for a file behind a lock.
    Content(Option<Vec<u8>>),
}

/// One segment of a partition's chunk directory, as the whole-file check needs it.
#[derive(Debug)]
struct Segment {
    /// The partition's id as text.
    partition: String,
    /// `/<k>` for the segments an append wrote; empty for the first.
    suffix: String,
    section: SectionRef,
    /// The segment's chunks, in its order: each one's place in [`Chunks`].
    ordinals: Vec<usize>,
    statistics: Vec<StatisticsBlock>,
}

/// A column's statistics by chunk ordinal (spec 6.4), for the chunks whose segment keeps them (`known`).
#[derive(Debug)]
struct ColumnStats {
    known: Vec<bool>,
    nulls: Vec<u64>,
    min: Vec<Option<Key>>,
    max: Vec<Option<Key>>,
    /// Whether the bounds cover every value that is not null: see [`Bounds::complete`].
    complete: bool,
}

/// Where the table's chunks are that the key can read, in ordinal order. With a key that sees everything that is
/// every chunk, and a chunk's place here is its ordinal; but for an owner's lookup through the chunk map, which
/// holds the chunks of some partitions only (see [`Table::chunks_holding`]).
#[derive(Debug)]
struct Chunks {
    groups: usize,
    /// Each chunk's ordinal in the table, and its partition's place in the table's list.
    ordinal: Vec<usize>,
    partition: Vec<usize>,
    row_start: Vec<u64>,
    row_count: Vec<u32>,
    /// One part per column group per chunk.
    part_offset: Vec<u64>,
    part_length: Vec<u32>,
    /// Each part's digest, in an access-controlled file; empty otherwise.
    part_digest: Vec<Digest>,
    segments: Vec<Segment>,
}

impl Chunks {
    fn part(&self, ordinal: usize, group: usize) -> SectionRef {
        let k = ordinal * self.groups + group;
        SectionRef {
            offset: self.part_offset[k],
            length: self.part_length[k],
            digest: self.part_digest.get(k).copied(),
        }
    }

    /// The chunk a cursor reads next for its candidate rows, with the candidates that chunk holds: the first of
    /// `rest` (rising, not empty) and those after it, or the last and those before it when reading backwards.
    /// Candidates are kept only when a chunk holds them, and an owner's come with the chunks the chunk map names
    /// for them, checked against it (spec 7.6.5): one that is in no chunk here is a format error, so that a
    /// mistake in those checks cannot read a wrong row or never end.
    fn run<'a>(&self, rest: &'a [u64], reverse: bool) -> Result<(usize, &'a [u64])> {
        let id = if reverse { rest[rest.len() - 1] } else { rest[0] };
        // Chunks are in row order (spec 6.3): the last one that starts at or before the row.
        let o = self
            .row_start
            .partition_point(|start| *start <= id)
            .checked_sub(1)
            .filter(|o| id - self.row_start[*o] < u64::from(self.row_count[*o]))
            .ok_or_else(|| bad(format!("Row {id} is in no chunk")))?;
        let (from, end) = (self.row_start[o], self.row_start[o] + u64::from(self.row_count[o]));
        let run = if reverse {
            &rest[rest.partition_point(|id| *id < from)..]
        } else {
            &rest[..rest.partition_point(|id| *id < end)]
        };
        Ok((o, run))
    }
}

/// Where the owner's chunk map says each chunk of a table is (spec 7.6.5), by ordinal, once it was found to cover
/// the table.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    row_start: Vec<u64>,
    row_count: Vec<u64>,
    /// Each chunk's partition: its place in the table's list.
    partition: Vec<usize>,
}

impl Placed {
    /// A chunk map as the places of a table's chunks. `None` for a map to ignore: one that does not cover the
    /// table's chunks and rows exactly (spec 7.6.5), or that names a partition the table does not have.
    fn of(map: &ChunkMap, chunk_count: u64, row_count: u64, partitions: &[(String, Vec<SectionRef>)]) -> Option<Placed> {
        let n = usize::try_from(chunk_count).ok()?;
        if map.row_counts.len() != n || map.partition_of.len() != n {
            return None;
        }
        // A partition of the map that no chunk is in need not be one of the table's.
        let known: BTreeMap<&str, usize> = partitions.iter().enumerate().map(|(place, (id, _))| (id.as_str(), place)).collect();
        let places: Vec<Option<usize>> = map.partitions.iter().map(|id| known.get(id_text(id).as_str()).copied()).collect();
        let mut placed = Placed {
            row_start: Vec::with_capacity(n),
            row_count: Vec::with_capacity(n),
            partition: Vec::with_capacity(n),
        };
        let mut rows = 0u64;
        for (count, p) in map.row_counts.iter().zip(&map.partition_of) {
            placed.partition.push((*places.get(usize::try_from(*p).ok()?)?)?);
            placed.row_start.push(rows);
            placed.row_count.push(*count);
            rows = rows.checked_add(*count)?;
        }
        (rows == row_count).then_some(placed)
    }

    /// The chunk that holds a row.
    fn chunk_of(&self, row: u64) -> Option<usize> {
        let o = self.row_start.partition_point(|start| *start <= row).checked_sub(1)?;
        (row - self.row_start[o] < self.row_count[o]).then_some(o)
    }

    /// Whether the chunk directories read for some partitions say what the map says of those partitions' chunks:
    /// the same chunks, each with the same rows.
    fn agrees(&self, chunks: &Chunks, read: &[bool]) -> bool {
        chunks.ordinal.len() == self.partition.iter().filter(|p| read[**p]).count()
            && (0..chunks.ordinal.len()).all(|k| {
                let o = chunks.ordinal[k];
                self.partition[o] == chunks.partition[k] && self.row_start[o] == chunks.row_start[k] && self.row_count[o] == u64::from(chunks.row_count[k])
            })
    }
}

/// What an owner's lookups through the chunk map have read of a table so far.
#[derive(Debug, Default)]
struct Partial {
    /// The chunks of the partitions read, and which those are (by their place in the table's list).
    chunks: Option<Arc<Chunks>>,
    read: Vec<bool>,
    /// The chunk directories read this way, counting one again each time it was read. Once this is half the
    /// table's partitions, every partition is read, once, and kept: reading a part at a time never costs more
    /// than half as much again as reading everything at first.
    spent: usize,
}

/// An index of a table (spec 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub column: String,
    /// `sorted` or `trigram`.
    pub kind: String,
}

/// Which rows to read, and what of them.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// The columns to return, by name, in this order, each named once. `None`: every column, in the table's order.
    /// A name that is not a column, and a column named twice, are validation errors.
    pub select: Option<Vec<String>>,
    /// A filter (spec 9), such as `{"country":"ZA","age":{"gte":18}}`. `None`: every row. A filter that does not
    /// fit the table is a validation error.
    pub filter: Option<Json>,
    /// How many matching rows to pass over first.
    pub offset: u64,
    /// The most rows to return. `None`: all of them.
    pub limit: Option<u64>,
    /// The last row first; `offset` and `limit` then count from the end.
    pub reverse: bool,
}

/// A `select` names a column once (spec 9.5): one that names a column twice is refused. A row would hold the
/// column twice, and the Arrow stream two columns of one name, which no reader of it takes.
pub(crate) fn select_once(names: &[String]) -> Result<()> {
    let mut seen = std::collections::HashSet::with_capacity(names.len());
    match names.iter().find(|name| !seen.insert(name.as_str())) {
        Some(name) => Err(Error::Validation(format!("Column '{name}' is in select more than once"))),
        None => Ok(()),
    }
}

/// Rows of a table: the columns asked for, and each row's values in that order.
#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
}

/// A place in the rows a query selects: see [`Table::cursor`].
#[derive(Debug)]
pub struct Cursor {
    /// The table that made it: its positions are that table's (`Table::id`).
    table: u64,
    columns: Vec<Column>,
    /// The positions of the columns of a row, in the order asked for.
    selected: Vec<usize>,
    filter: Option<Filter>,
    for_filter: Vec<bool>,
    for_rows: Vec<bool>,
    wanted: Vec<bool>,
    /// Every column of a row: what is read of a chunk whose rows all match, so that the filter is not asked.
    for_all: Vec<bool>,
    /// The ids of the rows that may match, in order, when indexes narrowed the filter: only these rows are checked.
    candidates: Option<Vec<u64>>,
    /// The chunks of the partitions that hold the candidates, when the owner's chunk map named them (spec 7.6.5):
    /// the cursor then reads these, and not every partition's.
    chunks: Option<Arc<Chunks>>,
    reverse: bool,
    /// The chunks passed (the candidates passed, with candidates), the matching rows still to pass over, and the
    /// rows still to give.
    step: usize,
    skip: u64,
    left: u64,
}

impl Cursor {
    /// The columns of each row, in order.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }
}

/// A place in an Arrow IPC stream of the rows a query selects: see [`Table::arrow_cursor`].
#[derive(Debug)]
pub struct ArrowCursor {
    cursor: Cursor,
    /// Each masked column as one column, when that was asked for and the table has any ([`Table::arrow_cursor_merged`]).
    view: Option<crate::masked_view::MaskedView>,
    next: ArrowPiece,
    /// The rows given so far.
    written: u64,
}

impl ArrowCursor {
    /// The stream of a cursor's rows from its start; with a view, of the rows as the view gives them.
    pub(crate) fn of(cursor: Cursor, view: Option<crate::masked_view::MaskedView>) -> ArrowCursor {
        ArrowCursor {
            cursor,
            view,
            next: ArrowPiece::Schema,
            written: 0,
        }
    }

    /// The columns of the stream.
    fn columns(&self) -> &[Column] {
        match &self.view {
            Some(view) => view.columns(),
            None => self.cursor.columns(),
        }
    }
}

/// What an Arrow stream gives next.
#[derive(Debug)]
enum ArrowPiece {
    Schema,
    /// A batch of rows, or the mark that ends the stream when there are no more.
    Rows,
    /// Nothing: it is whole.
    None,
    /// Nothing: it gave an error, so it is not whole.
    Failed,
}

/// One table of an open file.
pub struct Table {
    /// This table's own number, given to its cursors: another table, even of the same name taken again (perhaps
    /// before an unlock), has other columns in other places, and refuses them.
    id: u64,
    inner: Arc<Inner>,
    index: usize,
    /// The columns the key can read, in the table's order, as the catalog holds them and as callers see them. A
    /// column's place in these lists is what the rest of the reader calls its position.
    defs: Vec<ColumnDef>,
    columns: Vec<Column>,
    /// The columns of each column group, in order; none for a group the key cannot read.
    groups: Vec<Vec<usize>>,
    /// By a column's position in the file: the column group it is in, when the key can read it.
    group_of: Vec<Option<usize>>,
    /// The table's indexes: from the header, or for the owner of an access-controlled file from the owner catalog.
    indexes: Vec<IndexRef>,
    /// The rows an access key can read, deleted rows left out; `None` for a key that sees every row.
    visible_rows: Option<u64>,
    /// The ids of deleted rows, in order.
    deleted: Vec<u64>,
    /// Each partition's id as text and its directory segments, oldest first.
    partitions: Vec<(String, Vec<SectionRef>)>,
    chunks: OnceLock<Chunks>,
    /// The owner's chunk map (spec 7.6.5): where its section is, and the section of the chunks appended since with
    /// the number of the append that wrote it; then the map itself, read when a lookup first asks (`None` when the
    /// file has none, or it does not cover the table); and what lookups have read through it.
    map_sections: Option<(SectionRef, Option<(SectionRef, u64)>)>,
    map: OnceLock<Option<Placed>>,
    partial: Mutex<Partial>,
    /// Each column's statistics, read the first time a filter names the column.
    stats: Vec<OnceLock<ColumnStats>>,
    /// Each column's sorted index (`None` where an index would not help), found the first time a filter could use it.
    sorted: Vec<OnceLock<Option<SortedIndex>>>,
}

/// The index lookups chosen for a filter, each with the index that answers it.
enum Chosen<'a> {
    Lookup(&'a SortedIndex, &'a crate::index::Lookup),
    /// A search in the trigram index of the column at this position, for these runs of three characters.
    Search(usize, &'a [u64]),
    Both(Vec<Chosen<'a>>),
    Either(Vec<Chosen<'a>>),
}

/// The fewest rows of a record batch of [`Table::write_arrow`], but for the last: the rows of chunks are gathered
/// until there are this many.
const ARROW_BATCH_ROWS: usize = 4096;

/// Index lookups this small are always made: the bytes are few, and no row is decoded for them.
const SMALL_LOOKUP_BYTES: u64 = 8 * 1024;

fn public_column(c: &ColumnDef) -> Result<Column> {
    let attributes = if c.attributes.is_empty() {
        None
    } else {
        Some(
            Json::parse_unique(&c.attributes)
                .ok_or_else(|| bad(format!("Column '{}' attributes are not valid JSON, or repeat a name in one object", c.name)))?,
        )
    };
    Ok(Column {
        name: c.name.clone(),
        column_type: c.column_type,
        nullable: !c.required,
        description: (!c.description.is_empty()).then(|| c.description.clone()),
        attributes,
        item: c.item.as_deref().map(public_column).transpose()?.map(Box::new),
        fields: c.fields.iter().map(public_column).collect::<Result<_>>()?,
    })
}

/// A partition's id as section identifiers write it (spec 4.4): `*` for the single partition of a file like these.
fn id_text(id: &[u8]) -> String {
    if id.is_empty() {
        return "*".into();
    }
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in id.chunks(3) {
        let n = u32::from(chunk[0]) << 16 | u32::from(*chunk.get(1).unwrap_or(&0)) << 8 | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..=chunk.len() {
            out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// A table's partitions, one of each, from the list of them as they were named: a partition that is named again
/// (by an append, for one) has those segments after its own, at the place where it was first named (spec 6.3).
fn merged(mut named: Vec<(String, Vec<SectionRef>)>) -> Vec<(String, Vec<SectionRef>)> {
    // The places in the order of their ids, and for one id in the order named. A search of the list for each
    // partition cost the square of their number; a map from the ids would hold each id twice.
    let mut order: Vec<usize> = (0..named.len()).collect();
    order.sort_unstable_by(|a, b| named[*a].0.cmp(&named[*b].0).then(a.cmp(b)));
    let mut again = vec![false; named.len()];
    let mut first = 0;
    for k in 1..order.len() {
        if named[order[k]].0 == named[order[first]].0 {
            let more = std::mem::take(&mut named[order[k]].1);
            named[order[first]].1.extend(more);
            again[order[k]] = true;
        } else {
            first = k;
        }
    }
    let mut again = again.into_iter();
    named.retain(|_| !again.next().unwrap_or(false));
    named
}

impl Table {
    fn open(inner: Arc<Inner>, index: usize) -> Result<Table> {
        let def = &inner.header.tables[index];
        let shared = inner.shared.is_some();
        let access = inner.access_keys();
        // Every column is in exactly one group; a damaged count fails here instead of sizing the lists below.
        let total = usize::try_from(def.column_count)
            .ok()
            .filter(|total| *total as u64 <= inner.size)
            .ok_or_else(|| bad("Catalog: the column count does not match the column groups"))?;
        let mut by_position: Vec<Option<ColumnDef>> = vec![None; total];
        let mut group_of: Vec<Option<usize>> = vec![None; total];
        let mut counted = 0u64;
        for (g, group) in def.column_groups.iter().enumerate() {
            // A group the key was not granted stays closed: its columns are not known to this reader (spec 7.6.5).
            let open = access.is_none_or(|keys| keys.has_group(&group.name));
            let columns = match group.definitions {
                Some(_) if !shared => {
                    return Err(bad("Catalog: only access-controlled files keep column definitions in their own section"));
                }
                Some(r) => {
                    counted = counted.saturating_add(group.column_count);
                    if open {
                        let id = format!("{index}/columns/{}", group.name);
                        let columns = decode_column_definitions(&inner.section(r, &id, Scope::Definitions(&group.name))?)?;
                        if columns.len() as u64 != group.column_count {
                            return Err(bad("Catalog: the column count does not match the column groups"));
                        }
                        columns
                    } else {
                        Vec::new()
                    }
                }
                None => {
                    counted += group.columns.len() as u64;
                    if open {
                        group.columns.clone()
                    } else {
                        Vec::new()
                    }
                }
            };
            for c in columns {
                let p = usize::try_from(c.position)
                    .ok()
                    .filter(|p| by_position.get(*p).is_some_and(Option::is_none))
                    .ok_or_else(|| bad("Column positions are inconsistent"))?;
                group_of[p] = Some(g);
                by_position[p] = Some(c);
            }
        }
        if counted != def.column_count {
            return Err(bad("Catalog: the column count does not match the column groups"));
        }
        // The columns the key can read, in the table's order. A key that sees everything has every position.
        let mut groups: Vec<Vec<usize>> = vec![Vec::new(); def.column_groups.len()];
        let mut defs = Vec::new();
        for (p, c) in by_position.into_iter().enumerate() {
            match (c, group_of[p]) {
                (Some(c), Some(g)) => {
                    groups[g].push(defs.len());
                    defs.push(c);
                }
                _ if inner.sees_everything() => return Err(bad("Column positions are inconsistent")),
                _ => {}
            }
        }
        let columns = defs.iter().map(public_column).collect::<Result<Vec<_>>>()?;
        // Spec 6.2: column names are unique. A damaged catalog that repeats one would give one column's values as the
        // other's.
        let mut names = std::collections::HashSet::with_capacity(columns.len());
        if let Some(c) = columns.iter().find(|c| !names.insert(c.name.as_str())) {
            return Err(bad(format!("Catalog: two columns are named '{}'", c.name)));
        }
        // Each chunk is stored as sections of at least an envelope: a damaged count cannot size the chunk lists.
        if def.chunk_count.checked_mul(ENVELOPE_SIZE as u64).is_none_or(|bytes| bytes > inner.size) {
            return Err(bad("Catalog: the chunk count is larger than the file can hold"));
        }

        // Partitions (spec 6.3): those the header lists, those of the partition table, then what appends added. An
        // access key keeps only its own, and none when it can read no column.
        let readable = |id: &str| access.is_none_or(|keys| keys.has_partition(id) && !defs.is_empty());
        let mut named: Vec<(String, Vec<SectionRef>)> = Vec::new();
        let mut merge = |id: &[u8], segments: &[SectionRef]| {
            let text = id_text(id);
            if readable(&text) {
                named.push((text, segments.to_vec()));
            }
        };
        for p in &def.partitions {
            merge(&p.id, &p.segments);
        }
        if let Some(r) = def.partition_table {
            for p in decode_partition_table(&inner.section(r, &format!("{index}/partitions"), Scope::Catalog)?)? {
                merge(&p.id, &p.segments);
            }
        }
        for (i, r) in inner.header.deltas.iter().enumerate() {
            for (table, added) in decode_delta(&inner.section(*r, &format!("delta/{i}"), Scope::Catalog)?)? {
                if table == index as u64 {
                    for p in &added {
                        merge(&p.id, &p.segments);
                    }
                }
            }
        }
        let partitions = merged(named);
        let deleted = match def.deletes {
            Some(r) => decode_postings(
                &inner.section(r, &format!("{index}/deletes/{}", def.deleted_count), Scope::Catalog)?,
                "Deleted rows",
            )?,
            None => Vec::new(),
        };
        // Indexes describe every partition, so in an access-controlled file only the owner has them, in the owner
        // catalog (spec 7.6.5).
        let owned = match inner.header.access.as_ref().and_then(|info| info.owner_catalog) {
            Some(r) if shared && inner.sees_everything() => {
                let tables = decode_owner_catalog(&inner.section(r, "owner/catalog", Scope::Owner)?)?;
                tables.into_iter().find(|t| t.table == index as u64)
            }
            _ => None,
        };
        let map_sections = owned
            .as_ref()
            .and_then(|t| Some((t.chunk_map?, t.chunk_map_appended.map(|r| (r, t.chunk_map_segment)))));
        let indexes = match (shared, owned) {
            (false, _) => def.indexes.clone(),
            (true, owned) => owned.map(|t| t.indexes).unwrap_or_default(),
        };
        let sees_everything = inner.sees_everything();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut table = Table {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            inner,
            index,
            defs,
            groups,
            group_of,
            indexes,
            visible_rows: None,
            stats: columns.iter().map(|_| OnceLock::new()).collect(),
            sorted: columns.iter().map(|_| OnceLock::new()).collect(),
            columns,
            deleted,
            partitions,
            chunks: OnceLock::new(),
            map_sections,
            map: OnceLock::new(),
            partial: Mutex::new(Partial::default()),
        };
        if !sees_everything {
            // An access key reads its own chunk directories now: its row count is theirs.
            let chunks = table.chunks()?;
            let mut rows = 0u64;
            for (start, count) in chunks.row_start.iter().zip(&chunks.row_count) {
                let count = u64::from(*count);
                rows += count - (table.deleted_in(*start, start + count).len() as u64).min(count);
            }
            table.visible_rows = Some(rows);
        }
        Ok(table)
    }

    fn def(&self) -> &TableDef {
        &self.inner.header.tables[self.index]
    }

    /// The chunk directories of the partitions the key can read (spec 6.3), read the first time rows are asked for.
    fn chunks(&self) -> Result<&Chunks> {
        if let Some(chunks) = self.chunks.get() {
            return Ok(chunks);
        }
        let chunks = self.read_chunks(None)?;
        Ok(self.chunks.get_or_init(|| chunks))
    }

    /// For an append by the owner (spec 7.6.5): the chunks appended since the chunk map's full write, which the
    /// append's section of the map goes on from (none, when no append wrote one yet). `None` when the table has no
    /// map, or one that does not cover it: an append then writes none.
    pub(crate) fn appended_chunk_map(&self) -> Result<Option<ChunkMap>> {
        if self.chunk_map()?.is_none() {
            return Ok(None);
        }
        Ok(Some(match self.map_sections.and_then(|(_, appended)| appended) {
            Some((r, segment)) => decode_chunk_map(&self.inner.section(r, &format!("{}/chunkmap/{segment}", self.index), Scope::Owner)?)?,
            None => ChunkMap::default(),
        }))
    }

    /// The owner's chunk map (spec 7.6.5), read the first time it is asked for. `None` when the file has none, and
    /// when it does not cover the table: every partition's chunk directory is then read, as before there were maps.
    pub(crate) fn chunk_map(&self) -> Result<Option<&Placed>> {
        if let Some(map) = self.map.get() {
            return Ok(map.as_ref());
        }
        let placed = match self.map_sections {
            Some((whole, appended)) => {
                let read = |r: SectionRef, id: String| decode_chunk_map(&self.inner.section(r, &id, Scope::Owner)?);
                let map = read(whole, format!("{}/chunkmap", self.index))?;
                // The appended chunks' section is named after the append that wrote it.
                let map = match appended {
                    Some((r, segment)) => map.join(&read(r, format!("{}/chunkmap/{segment}", self.index))?),
                    None => Some(map),
                };
                map.and_then(|map| Placed::of(&map, self.def().chunk_count, self.def().row_count, &self.partitions))
            }
            None => None,
        };
        Ok(self.map.get_or_init(|| placed).as_ref())
    }

    /// Whether a lookup may still read some partitions' chunk directories and not all (spec 7.6.5): for the owner
    /// of an access-controlled file with several partitions, until every directory was read or reading parts has
    /// cost half as much.
    fn reads_a_part(&self) -> bool {
        self.map_sections.is_some()
            && self.partitions.len() > 1
            && self.chunks.get().is_none()
            && self.partial.lock().unwrap_or_else(PoisonError::into_inner).spent * 2 < self.partitions.len()
    }

    /// The chunks of the partitions that hold these rows, by the owner's chunk map, with the chunks of the
    /// partitions earlier lookups read: only those chunk directories are read, and they are checked against the
    /// map. `None` to read every partition's: without a map, for a row the map does not have, when the directories
    /// differ from the map (spec 7.6.5), and once reading a part at a time has cost enough.
    fn chunks_holding(&self, rows: &[u64]) -> Result<Option<Arc<Chunks>>> {
        if !self.reads_a_part() {
            return Ok(None);
        }
        let Some(map) = self.chunk_map()? else {
            return Ok(None);
        };
        let mut wanted = vec![false; self.partitions.len()];
        for row in rows {
            let Some(o) = map.chunk_of(*row) else {
                return Ok(None);
            };
            wanted[map.partition[o]] = true;
        }
        // One at a time: what a lookup reads, the next one finds.
        let mut partial = self.partial.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(chunks) = &partial.chunks {
            if wanted.iter().zip(&partial.read).all(|(wanted, read)| *read || !*wanted) {
                return Ok(Some(Arc::clone(chunks)));
            }
            for (wanted, read) in wanted.iter_mut().zip(&partial.read) {
                *wanted |= *read;
            }
        }
        let count = wanted.iter().filter(|wanted| **wanted).count();
        if (partial.spent + count) * 2 > self.partitions.len() {
            partial.spent = self.partitions.len();
            return Ok(None);
        }
        partial.spent += count;
        let chunks = self.read_chunks(Some(&wanted))?;
        if !map.agrees(&chunks, &wanted) {
            partial.spent = self.partitions.len();
            return Ok(None);
        }
        let chunks = Arc::new(chunks);
        partial.chunks = Some(Arc::clone(&chunks));
        partial.read = wanted;
        Ok(Some(chunks))
    }

    /// The rows an index gives for a filter and the chunks that hold them, for the owner of an access-controlled
    /// file whose chunk directories are not read yet (spec 7.6.5): the chunk map names the partitions of those
    /// rows, and only their directories are read. The alternative reads a directory, and the statistics of the
    /// filter's columns, for every partition, so a lookup may cost a small lookup for each partition. `None` when
    /// this is not such a table, no index narrows the filter for that, or the map cannot be used.
    fn owner_lookup(&self, filter: &Filter) -> Result<Option<(Arc<Chunks>, Vec<u64>)>> {
        if !self.reads_a_part() || self.chunk_map()?.is_none() {
            return Ok(None);
        }
        let narrow = filter.narrow();
        let budget = SMALL_LOOKUP_BYTES.saturating_mul(self.partitions.len() as u64);
        let Some((_, chosen)) = self.choose(&narrow, budget)? else {
            return Ok(None);
        };
        let Some(rows) = self.lookup_rows(&chosen, self.def().row_count)? else {
            return Ok(None);
        };
        Ok(self.chunks_holding(&rows)?.map(|chunks| (chunks, rows)))
    }

    /// Reads chunk directories: every partition's, or those of the partitions marked in `only` (by their place in
    /// the table's list).
    fn read_chunks(&self, only: Option<&[bool]>) -> Result<Chunks> {
        let n = self.def().chunk_count as usize;
        let g = self.groups.len();
        let shared = self.inner.shared.is_some();
        // Every chunk listed: its ordinal, and its directory and its place there.
        let mut listed: Vec<(usize, usize, usize)> = Vec::new();
        let mut directories = Vec::new();
        for (p, (partition, segments)) in self.partitions.iter().enumerate() {
            if only.is_some_and(|only| !only[p]) {
                continue;
            }
            for (k, section) in segments.iter().enumerate() {
                let suffix = if k == 0 { String::new() } else { format!("/{k}") };
                let id = format!("{}/dir/{partition}{suffix}", self.index);
                let d = decode_chunk_directory(&self.inner.section(*section, &id, Scope::Directory(partition))?, g)?;
                if shared && d.digests.len() != d.offsets.len() {
                    return Err(bad("Catalog: a chunk directory of an access-controlled file has no digests for its parts"));
                }
                for (i, ordinal) in d.ordinals.iter().enumerate() {
                    let o = usize::try_from(*ordinal)
                        .ok()
                        .filter(|o| *o < n)
                        .ok_or_else(|| bad("Chunk ordinals are inconsistent"))?;
                    listed.push((o, directories.len(), i));
                }
                directories.push((d, p, suffix, *section));
            }
        }
        listed.sort_unstable();
        if listed.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(bad("Chunk ordinals are inconsistent"));
        }
        // A key that sees everything has every chunk, so a chunk's place in these lists is its ordinal.
        if only.is_none() && self.inner.sees_everything() && listed.len() != n {
            let missing = (0..n).find(|o| listed.get(*o).is_none_or(|(listed, ..)| listed != o)).unwrap_or(n);
            return Err(bad(format!("Chunk {missing} is in no chunk directory")));
        }
        let count = listed.len();
        let mut chunks = Chunks {
            groups: g,
            ordinal: Vec::with_capacity(count),
            partition: Vec::with_capacity(count),
            row_start: Vec::with_capacity(count),
            row_count: Vec::with_capacity(count),
            part_offset: Vec::with_capacity(count * g),
            part_length: Vec::with_capacity(count * g),
            part_digest: Vec::with_capacity(if shared { count * g } else { 0 }),
            segments: Vec::new(),
        };
        let mut places: Vec<Vec<usize>> = directories.iter().map(|(d, ..)| vec![0; d.ordinals.len()]).collect();
        for (place, (o, directory, i)) in listed.into_iter().enumerate() {
            let (d, p, ..) = &directories[directory];
            places[directory][i] = place;
            chunks.ordinal.push(o);
            chunks.partition.push(*p);
            chunks.row_start.push(d.row_starts[i]);
            chunks.row_count.push(d.row_counts[i]);
            chunks.part_offset.extend_from_slice(&d.offsets[i * g..(i + 1) * g]);
            chunks.part_length.extend_from_slice(&d.lengths[i * g..(i + 1) * g]);
            if shared {
                chunks.part_digest.extend_from_slice(&d.digests[i * g..(i + 1) * g]);
            }
        }
        // Rows are found by their chunk's first row: chunks in ordinal order are in row order (spec 6.3).
        if chunks.row_start.windows(2).any(|pair| pair[0] > pair[1]) {
            return Err(bad("Chunk rows are not in ordinal order"));
        }
        for ((d, p, suffix, section), ordinals) in directories.into_iter().zip(places) {
            chunks.segments.push(Segment {
                partition: self.partitions[p].0.clone(),
                suffix,
                section,
                ordinals,
                statistics: d.statistics,
            });
        }
        Ok(chunks)
    }

    /// A column's statistics for every chunk (spec 6.4), read the first time they are asked for. A segment's block
    /// is read only when it covers the column, so a filter costs the statistics of its own columns.
    fn column_stats(&self, position: usize) -> Result<&ColumnStats> {
        if let Some(stats) = self.stats[position].get() {
            return Ok(stats);
        }
        let chunks = self.chunks()?;
        let n = chunks.row_count.len();
        let column_type = self.columns[position].column_type;
        let mut stats = ColumnStats {
            known: vec![false; n],
            nulls: vec![0; n],
            min: vec![None; n],
            max: vec![None; n],
            complete: column_type != Type::Float,
        };
        for segment in &chunks.segments {
            for (b, block) in segment.statistics.iter().enumerate() {
                // A block names its columns by their position in the file.
                let Some(k) = block.columns.iter().position(|c| *c == self.defs[position].position) else {
                    continue;
                };
                if block.columns.iter().any(|c| *c >= self.group_of.len() as u64) {
                    return Err(bad("Statistics block lists unknown columns"));
                }
                // A block covers columns of one column group, and is keyed as that group's chunk parts are.
                let Some(group) = self.group_of[block.columns[0] as usize] else {
                    continue;
                };
                let id = format!("{}/stats/{}/{b}{}", self.index, segment.partition, segment.suffix);
                let scope = Scope::Part(&segment.partition, &self.def().column_groups[group].name);
                let raw = self.inner.section(block.section, &id, scope)?;
                let entries = decode_statistics(&raw)?;
                if entries.len() != block.columns.len() {
                    return Err(bad("Statistics block does not match its columns"));
                }
                let entry = &entries[k];
                let count = segment.ordinals.len();
                if entry.null_counts.len() != count || entry.min.len() != count || entry.max.len() != count {
                    return Err(bad("Statistics do not match the chunk directory"));
                }
                for (i, o) in segment.ordinals.iter().enumerate() {
                    stats.known[*o] = true;
                    stats.nulls[*o] = entry.null_counts[i];
                    stats.min[*o] = bound(column_type, entry.min[i])?;
                    stats.max[*o] = bound(column_type, entry.max[i])?;
                }
            }
        }
        Ok(self.stats[position].get_or_init(|| stats))
    }

    /// A column's statistics in one chunk, when they were read and the chunk's segment keeps them.
    fn bounds(&self, position: usize, ordinal: usize) -> Option<Bounds<'_>> {
        let stats = self.stats[position].get().filter(|stats| stats.known[ordinal])?;
        Some(Bounds {
            nulls: stats.nulls[ordinal],
            min: stats.min[ordinal].as_ref(),
            max: stats.max[ordinal].as_ref(),
            complete: stats.complete,
        })
    }

    /// A column's sorted index (spec 8.1), every segment of it: only the directories are read here. `None` when the
    /// column has none, and for the column the table is sorted by, whose chunk statistics already find its rows.
    fn sorted_index(&self, position: usize) -> Result<Option<&SortedIndex>> {
        if let Some(index) = self.sorted[position].get() {
            return Ok(index.as_ref());
        }
        let column = &self.columns[position];
        let def = self.def();
        let mut index = None;
        if def.sorted_by.first() != Some(&column.name) {
            let mut segments: Vec<_> = self.indexes.iter().filter(|ix| ix.kind == "sorted" && ix.column == column.name).collect();
            segments.sort_by_key(|ix| ix.segment);
            for ix in segments {
                let id = match ix.segment {
                    0 => format!("{}/index/{}/sorted", self.index, ix.column),
                    segment => format!("{}/index/{}/sorted/{segment}", self.index, ix.column),
                };
                let directory = decode_index_directory(&self.inner.section(ix.section, &id, Scope::Index)?)?;
                let deltas = self.inner.header.reader_features.iter().any(|feature| feature == "index-deltas");
                index.get_or_insert_with(|| SortedIndex::new(column.column_type, deltas)).add(id, directory)?;
            }
        }
        Ok(self.sorted[position].get_or_init(|| index).as_ref())
    }

    /// The index lookups to make for a filter, and the bytes they read: those that cost no more than `budget`, the
    /// cheapest first (spec 9.4). `None` when indexes cannot narrow the filter within the budget.
    fn choose<'a>(&'a self, narrow: &'a Narrow, budget: u64) -> Result<Option<(u64, Chosen<'a>)>> {
        Ok(match narrow {
            Narrow::Unknown => None,
            Narrow::Lookup(position, lookup) => self
                .sorted_index(*position)?
                .map(|index| (index.cost(lookup), Chosen::Lookup(index, lookup)))
                .filter(|(cost, _)| *cost <= budget),
            Narrow::Search(position, grams) => {
                // The index is one section for each write: a search reads all of it.
                let cost: u64 = self.trigram_segments(*position).map(|(_, section)| u64::from(section.length)).sum();
                (cost > 0 && cost <= budget).then_some((cost, Chosen::Search(*position, grams)))
            }
            Narrow::Both(parts) => {
                let mut usable = Vec::new();
                for part in parts {
                    usable.extend(self.choose(part, budget)?);
                }
                usable.sort_by_key(|(cost, _)| *cost);
                let mut total = 0u64;
                let mut chosen = Vec::new();
                for (cost, part) in usable {
                    if total + cost > budget {
                        break;
                    }
                    total += cost;
                    chosen.push(part);
                }
                (!chosen.is_empty()).then_some((total, Chosen::Both(chosen)))
            }
            Narrow::Either(parts) => {
                let mut total = 0u64;
                let mut chosen = Vec::with_capacity(parts.len());
                for part in parts {
                    // A branch no index narrows: every row may match.
                    let Some((cost, part)) = self.choose(part, budget)? else { return Ok(None) };
                    total += cost;
                    chosen.push(part);
                }
                (total <= budget).then_some((total, Chosen::Either(chosen)))
            }
        })
    }

    /// The segments of a column's trigram index (spec 8.2, 8.3): each one's section id and where it is.
    fn trigram_segments(&self, position: usize) -> impl Iterator<Item = (String, SectionRef)> + '_ {
        let name = &self.columns[position].name;
        self.indexes.iter().filter(move |ix| ix.kind == "trigram" && ix.column == *name).map(|ix| {
            let id = match ix.segment {
                0 => format!("{}/index/{}/trigram", self.index, ix.column),
                segment => format!("{}/index/{}/trigram/{segment}", self.index, ix.column),
            };
            (id, ix.section)
        })
    }

    /// The ids of the rows the chosen lookups give, in order; `None` when they would not narrow a scan of
    /// `scan_rows` rows. That is so for text that is common: its rarest three characters are in over a quarter of
    /// those rows, spread over more than three quarters of them. Its rows are then in most chunks, and reading
    /// the chunks checks each row for less. Common text in rows that lie together still uses the index, which
    /// passes over the chunks around them.
    fn lookup_rows(&self, chosen: &Chosen, scan_rows: u64) -> Result<Option<Vec<u64>>> {
        Ok(match chosen {
            Chosen::Lookup(index, lookup) => Some(index.rows(lookup, &|id, section| self.inner.section(section, id, Scope::Index))?),
            Chosen::Search(position, grams) => {
                // One segment of the index in memory at a time.
                let (mut rows, mut rarest, mut span) = (Vec::new(), 0u64, 0u64);
                for (id, section) in self.trigram_segments(*position) {
                    let found = search_trigrams(&self.inner.section(section, &id, Scope::Index)?, grams)?;
                    rows.extend(found.rows);
                    rarest += found.rarest;
                    span += found.span;
                }
                if u128::from(rarest) * 4 > u128::from(scan_rows) && u128::from(span) * 4 > u128::from(scan_rows) * 3 {
                    return Ok(None);
                }
                rows.sort_unstable();
                rows.dedup();
                Some(rows)
            }
            Chosen::Both(parts) => {
                let mut rows: Option<Vec<u64>> = None;
                for part in parts {
                    if rows.as_ref().is_some_and(Vec::is_empty) {
                        break;
                    }
                    // A part that does not narrow is left out.
                    let Some(more) = self.lookup_rows(part, scan_rows)? else { continue };
                    rows = Some(match rows {
                        Some(rows) => intersect(&rows, &more),
                        None => more,
                    });
                }
                rows
            }
            Chosen::Either(parts) => {
                let mut rows = Vec::new();
                for part in parts {
                    // A branch that does not narrow: every row may match.
                    let Some(more) = self.lookup_rows(part, scan_rows)? else { return Ok(None) };
                    rows.extend(more);
                }
                rows.sort_unstable();
                rows.dedup();
                Some(rows)
            }
        })
    }

    /// The ids of the rows that may match a filter, in order, when its indexes can narrow them for less than reading
    /// the chunks would cost; `None` to read the chunks. Index lookups are weighed against what a scan would read:
    /// the chunks that statistics do not rule out. Small lookups are always made; costlier ones only while they read
    /// less than those chunks, less one (an index's answer still reads at least one chunk). Rows are kept only in
    /// the chunks a scan would read: nowhere else can a row match.
    fn candidates(&self, filter: &Filter) -> Result<Option<Vec<u64>>> {
        let narrow = filter.narrow();
        if matches!(narrow, Narrow::Unknown) {
            return Ok(None);
        }
        let chunks = self.chunks()?;
        let n = chunks.row_count.len();
        let mut in_scan = vec![false; n];
        let (mut scan_bytes, mut smallest, mut scan_rows) = (0u64, u64::MAX, 0u64);
        for (o, scanned) in in_scan.iter_mut().enumerate() {
            if filter.may_match(u64::from(chunks.row_count[o]), |position| self.bounds(position, o)) {
                *scanned = true;
                let bytes: u64 = (0..chunks.groups).map(|g| u64::from(chunks.part(o, g).length)).sum();
                scan_bytes += bytes;
                scan_rows += u64::from(chunks.row_count[o]);
                smallest = smallest.min(bytes);
            }
        }
        let budget = if smallest == u64::MAX { 0 } else { scan_bytes - smallest };
        let Some((_, chosen)) = self.choose(&narrow, budget.max(SMALL_LOOKUP_BYTES))? else {
            return Ok(None);
        };
        let Some(mut rows) = self.lookup_rows(&chosen, scan_rows)? else {
            return Ok(None);
        };
        rows.retain(|id| {
            chunks
                .row_start
                .partition_point(|start| start <= id)
                .checked_sub(1)
                .is_some_and(|o| in_scan[o] && id - chunks.row_start[o] < u64::from(chunks.row_count[o]))
        });
        Ok(Some(rows))
    }

    /// The table's name; `""` for the single unnamed table of a file.
    pub fn name(&self) -> &str {
        &self.def().name
    }

    /// The table's columns, in order.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The table's masked columns that the key was granted (spec 7.6.8), in the order of the table's columns. A
    /// masked column is not among [`Table::columns`], and rows do not have it, until its lock is opened with
    /// [`Reader::unlock`] and the table is taken again. `shown` names the column that holds what its values
    /// show, and `unmasked` the column that holds its values in the rows that are not masked: both are ordinary
    /// columns. The owner key reads every column, and lists every masked column of the table. A table with none
    /// gives an empty list.
    pub fn masked(&self) -> Result<Vec<MaskedColumn>> {
        let reader = Reader {
            inner: Arc::clone(&self.inner),
        };
        let mut here: Vec<&(String, MaskedGroup)> = self.inner.masked_groups()?.iter().filter(|(_, g)| g.table == self.index as u64).collect();
        here.sort_by_key(|(_, g)| g.position);
        let mut list = Vec::with_capacity(here.len());
        for (group, g) in here {
            let lock = reader
                .lock_info(&g.lock)?
                .ok_or_else(|| bad(format!("Masked column '{}' names lock '{}', which the file does not have", g.column, g.lock)))?;
            // Its place among the columns this table gives: the columns before it that the key reads.
            let before = usize::try_from(g.position).unwrap_or(usize::MAX).min(self.group_of.len());
            list.push(MaskedColumn {
                column: g.column.clone(),
                type_name: g.type_name.clone(),
                group: group.clone(),
                lock,
                shown: g.shown.clone(),
                unmasked: g.unmasked.clone(),
                at: self.group_of[..before].iter().filter(|group| group.is_some()).count(),
            });
        }
        Ok(list)
    }

    /// How the table is shared, as the key that opened the file is told (spec 7.6): `None` for a file that is not
    /// shared with access keys. With the owner key: every grant, by its key's id and never by its key, and the
    /// columns of each column group. With an access key: its own id, its partitions and column groups, whether it
    /// is an online key, when it expires and its limit on what it sends back (spec 7.9.1).
    pub fn access(&self) -> Result<Option<crate::AccessInfo>> {
        let inner = &self.inner;
        let Some(shared) = &inner.shared else { return Ok(None) };
        let definition = self.def();
        let column_groups: Vec<String> = definition.column_groups.iter().map(|group| group.name.clone()).collect();
        let reader = Reader { inner: Arc::clone(inner) };
        let limits_file = reader.has_edit_limits()?;
        let mut info = crate::AccessInfo {
            is_owner: shared.sender.is_none(),
            partition_by: definition.partition_by.clone(),
            visible_partitions: shared.partition_names.clone(),
            visible_column_groups: Vec::new(),
            column_groups,
            owner: None,
            key: None,
        };
        if let Some(sender) = &shared.sender {
            // The groups the key has the secret of: the others have no columns here.
            let visible = info.column_groups.iter().zip(&self.groups).filter(|(_, columns)| !columns.is_empty());
            info.visible_column_groups = visible.map(|(group, _)| group.clone()).collect();
            let (edit, lost, unreadable) = crate::access_info::limit_of(sender.edit.as_ref(), limits_file);
            info.key = Some(crate::KeyAccess {
                key_id: files::hex(&sender.key_id),
                online: shared.online,
                expires: shared.expires,
                edit,
                edit_lost: lost || unreadable,
            });
            return Ok(Some(info));
        }
        let (partitions, grants) = inner.owner_grants(limits_file)?;
        info.visible_partitions = partitions.clone();
        info.visible_column_groups = info.column_groups.clone();
        let named = |places: &Vec<usize>| places.iter().map(|at| self.columns[*at].name.clone()).collect();
        info.owner = Some(crate::OwnerAccess {
            grants: grants.clone(),
            group_columns: info.column_groups.iter().cloned().zip(self.groups.iter().map(named)).collect(),
        });
        Ok(Some(info))
    }

    /// The table's masked columns as its key is told of them (spec 7.6.8).
    pub(crate) fn mask_groups(&self) -> Result<impl Iterator<Item = &MaskedGroup>> {
        Ok(self.named_mask_groups()?.map(|(_, group)| group))
    }

    /// The table's masked columns, each with the name of its group.
    pub(crate) fn named_mask_groups(&self) -> Result<impl Iterator<Item = &(String, MaskedGroup)>> {
        let all = self.inner.masked_groups()?.iter();
        Ok(all.filter(|(_, group)| group.table == self.index as u64))
    }

    /// The table's order compares text in other ways (spec 6.7).
    pub(crate) fn has_text_order(&self) -> bool {
        !self.def().sort.is_empty()
    }

    /// The table's number in the file (0 for the first), as section ids name it (spec 4.4).
    pub(crate) fn number(&self) -> usize {
        self.index
    }

    /// The ids of the table's deleted rows, in order (spec 11.2).
    pub(crate) fn deleted_ids(&self) -> &[u64] {
        &self.deleted
    }

    /// The table as the header describes it.
    pub(crate) fn definition(&self) -> &TableDef {
        self.def()
    }

    /// Each partition's id as text and its directory segments, oldest first.
    pub(crate) fn partition_segments(&self) -> &[(String, Vec<SectionRef>)] {
        &self.partitions
    }

    /// The table's column groups by name, each with the places of its columns, in the header's order (spec 7.6.2).
    pub(crate) fn column_groups(&self) -> Vec<(String, Vec<usize>)> {
        self.def()
            .column_groups
            .iter()
            .zip(&self.groups)
            .map(|(group, places)| (group.name.clone(), places.clone()))
            .collect()
    }

    /// The directory segments of a table of a file that is not shared: those of its one partition, which a table with
    /// no rows does not have yet.
    pub(crate) fn segment_count(&self) -> usize {
        self.partitions.first().map_or(0, |(_, segments)| segments.len())
    }

    /// The last row written to the table, deleted or not: rows appended to a sorted table come at or after it
    /// (spec 11.2). `None` for a table with no rows. Every column, for a key that reads every column.
    pub(crate) fn last_written_row(&self) -> Result<Option<Vec<Value>>> {
        let chunks = self.chunks()?;
        let Some(o) = chunks.row_count.len().checked_sub(1) else {
            return Ok(None);
        };
        let rows = chunks.row_count[o] as usize;
        let Some(last) = rows.checked_sub(1) else {
            return Ok(None);
        };
        let all = vec![true; self.columns.len()];
        let parts = self.chunk_parts(chunks, o, &all)?;
        let mut keep = vec![false; rows];
        keep[last] = true;
        let mut columns: Vec<Option<Vec<Value>>> = vec![None; self.columns.len()];
        self.decode_parts(&parts, rows, chunks.ordinal[o], &all, Some(&keep), &mut columns)?;
        Ok(Some(
            columns
                .into_iter()
                .map(|values| values.map_or(Value::Null, |mut values| std::mem::replace(&mut values[last], Value::Null)))
                .collect(),
        ))
    }

    /// Calls `each` with the id and the values of each row a query selects, in file order: the rows an append deletes
    /// are named by their ids (spec 11.2). The query must select at least one column.
    pub(crate) fn for_each_row_with_id(&self, query: &Query, mut each: impl FnMut(u64, Vec<Value>)) -> Result<()> {
        if query.select.as_ref().is_some_and(Vec::is_empty) {
            return Err(Error::Validation("Rows with their ids need a column".into()));
        }
        let mut cursor = self.start(query, false)?;
        while self.step(&mut cursor, &mut each)? {}
        Ok(())
    }

    /// The table's indexes (spec 8), each once.
    pub fn indexes(&self) -> Vec<Index> {
        let mut out: Vec<Index> = Vec::new();
        for ix in &self.indexes {
            if !out.iter().any(|known| known.column == ix.column && known.kind == ix.kind) {
                out.push(Index {
                    column: ix.column.clone(),
                    kind: ix.kind.clone(),
                });
            }
        }
        out
    }

    /// The columns the table's rows are sorted by (spec 6.7); empty when it declares no order. With another text
    /// order, the keys before the first that compares text in another way: those every reader relies on.
    pub fn sorted_by(&self) -> &[String] {
        &self.def().sorted_by
    }

    /// The table's order: its `sort`, or its `sorted_by` as plain keys; empty when it declares none.
    pub(crate) fn order(&self) -> Vec<crate::SortKey> {
        if self.sort().is_empty() {
            self.sorted_by().iter().map(crate::SortKey::new).collect()
        } else {
            self.sort().to_vec()
        }
    }

    /// The columns of the table's order, each with how it compares.
    pub(crate) fn order_columns(&self) -> Result<Vec<(usize, crate::order::Comparison)>> {
        let columns = self.columns();
        self.order()
            .iter()
            .map(|key| {
                let at = columns
                    .iter()
                    .position(|column| column.name == key.column)
                    .ok_or_else(|| Error::Format(format!("The table's order names a column it has not: '{}'", key.column)))?;
                Ok((at, key.comparison()))
            })
            .collect()
    }

    /// The table's order as a writer declares it again: its `sorted_by` and its `sort`, one of them empty.
    pub(crate) fn declared_order(&self) -> (Vec<String>, Vec<crate::SortKey>) {
        if self.sort().is_empty() {
            (self.sorted_by().to_vec(), Vec::new())
        } else {
            (Vec::new(), self.sort().to_vec())
        }
    }

    /// The table's order when it compares text in other ways (spec 6.7): all its keys, `nocase` or `natural` or
    /// neither. Empty when the order is [`Table::sorted_by`]'s.
    pub fn sort(&self) -> &[crate::SortKey] {
        &self.def().sort
    }

    /// The table's rows that the key can read, deleted rows left out.
    pub fn row_count(&self) -> u64 {
        self.visible_rows
            .unwrap_or_else(|| self.def().row_count.saturating_sub(self.deleted.len() as u64))
    }

    fn position(&self, name: &str) -> Result<usize> {
        self.columns
            .iter()
            .position(|c| c.name == name)
            .ok_or_else(|| Error::Validation(format!("Unknown column '{name}'")))
    }

    /// A chunk's column groups as they are stored, decompressed: `None` for a group none of whose columns is wanted,
    /// which is not read at all.
    fn chunk_parts(&self, chunks: &Chunks, ordinal: usize, wanted: &[bool]) -> Result<Vec<Option<Vec<u8>>>> {
        let mut parts = Vec::with_capacity(self.groups.len());
        for (g, positions) in self.groups.iter().enumerate() {
            parts.push(if positions.iter().any(|p| wanted[*p]) {
                let group = &self.def().column_groups[g].name;
                let id = format!("{}/chunk/{}/{group}", self.index, chunks.ordinal[ordinal]);
                let scope = Scope::Part(&self.partitions[chunks.partition[ordinal]].0, group);
                Some(self.inner.section(chunks.part(ordinal, g), &id, scope)?)
            } else {
                None
            });
        }
        Ok(parts)
    }

    /// Decodes the `wanted` columns of a chunk from its parts into `columns`, by position. With `keep`, one entry
    /// per row of the chunk, only the rows it marks are needed (see `decode_columnar`).
    fn decode_parts(
        &self,
        parts: &[Option<Vec<u8>>],
        row_count: usize,
        ordinal: usize,
        wanted: &[bool],
        keep: Option<&[bool]>,
        columns: &mut [Option<Vec<Value>>],
    ) -> Result<()> {
        for (positions, part) in self.groups.iter().zip(parts) {
            let group_wanted: Vec<bool> = positions.iter().map(|p| wanted[*p]).collect();
            let Some(raw) = part.as_ref().filter(|_| group_wanted.contains(&true)) else {
                continue;
            };
            let defs: Vec<&ColumnDef> = positions.iter().map(|p| &self.defs[*p]).collect();
            let decoded = decode_columnar(raw, &defs, row_count, ordinal as u64, &group_wanted, keep)?;
            for (position, values) in positions.iter().zip(decoded) {
                if values.is_some() {
                    columns[*position] = values;
                }
            }
        }
        Ok(())
    }

    /// The deleted rows among the row ids `start..end`, as a range of `self.deleted`.
    fn deleted_in(&self, start: u64, end: u64) -> &[u64] {
        let lo = self.deleted.partition_point(|id| *id < start);
        let hi = self.deleted.partition_point(|id| *id < end);
        &self.deleted[lo..hi.max(lo)]
    }

    /// Writes the rows a query selects as an Arrow IPC stream (the Apache Arrow columnar format): the schema,
    /// then record batches (the rows of a chunk of the table, or of several chunks that give few rows), then the
    /// end of the stream. About one chunk of the table is in memory at a time. Gives the number of rows written.
    /// Any Arrow library reads the stream: pyarrow, and through it pandas and polars, Arrow for Java, C++ and
    /// JavaScript.
    ///
    /// `int` is a 64-bit integer, `float` a double, `datetime` a timestamp in milliseconds (UTC), `string` and
    /// `binary` themselves, `list` a list and `object` a struct. A `decimal` is its canonical text (`12.50`),
    /// because each value has its own number of digits after the point; its field has the metadata
    /// `jazmin:type` = `decimal`. A `json` value is its JSON text, as the extension type `arrow.json`.
    pub fn write_arrow(&self, query: &Query, out: &mut dyn std::io::Write) -> Result<u64> {
        let mut cursor = self.arrow_cursor(query)?;
        while self.arrow_piece(&mut cursor, out)? {}
        Ok(cursor.written)
    }

    /// A place in the rows a query selects, to read them as an Arrow IPC stream a piece at a time with
    /// [`Table::next_arrow`]: for a caller that pulls the stream where [`Table::write_arrow`] pushes it.
    pub fn arrow_cursor(&self, query: &Query) -> Result<ArrowCursor> {
        Ok(ArrowCursor::of(self.cursor(query)?, None))
    }

    /// The next piece of the stream of a cursor made by this table's [`Table::arrow_cursor`]: the schema, then a
    /// record batch each time, then the end-of-stream mark; `None` after it. The pieces one after another are the
    /// bytes [`Table::write_arrow`] writes. A stream that gave an error gives no more rows: it is never taken for whole.
    pub fn next_arrow(&self, cursor: &mut ArrowCursor) -> Result<Option<Vec<u8>>> {
        let mut piece = Vec::new();
        Ok(self.arrow_piece(cursor, &mut piece)?.then_some(piece))
    }

    /// Writes the next piece of a stream; `false` when there is none left.
    pub(crate) fn arrow_piece(&self, arrow: &mut ArrowCursor, out: &mut dyn std::io::Write) -> Result<bool> {
        match std::mem::replace(&mut arrow.next, ArrowPiece::Failed) {
            ArrowPiece::Schema => crate::arrow::write_schema(arrow.columns(), out)?,
            ArrowPiece::Rows => {
                // Chunks that give few rows (a filter, a file with many partitions) are gathered into one batch.
                let mut gathered: Vec<Vec<Value>> = Vec::new();
                while gathered.len() < ARROW_BATCH_ROWS {
                    match self.next_rows(&mut arrow.cursor)? {
                        Some(rows) if gathered.is_empty() => gathered = rows,
                        Some(mut rows) => gathered.append(&mut rows),
                        None => break,
                    }
                }
                if gathered.is_empty() {
                    crate::arrow::write_end(out)?;
                    arrow.next = ArrowPiece::None;
                    return Ok(true);
                }
                if let Some(view) = &arrow.view {
                    for row in &mut gathered {
                        *row = view.row(std::mem::take(row));
                    }
                }
                crate::arrow::write_batch(arrow.columns(), &gathered, out)?;
                arrow.written += gathered.len() as u64;
            }
            ArrowPiece::None => {
                arrow.next = ArrowPiece::None;
                return Ok(false);
            }
            ArrowPiece::Failed => return Err(Error::Validation("This stream of rows gave an error: it has no more to give".into())),
        }
        arrow.next = ArrowPiece::Rows;
        Ok(true)
    }

    /// One row by its number, as [`Table::get`] gives it, as a whole Arrow IPC stream of one row.
    pub fn arrow_row(&self, row: u64) -> Result<Vec<u8>> {
        let rows = [self.get(row)?];
        let mut out = Vec::new();
        crate::arrow::write_schema(&self.columns, &mut out)?;
        crate::arrow::write_batch(&self.columns, &rows, &mut out)?;
        crate::arrow::write_end(&mut out)?;
        Ok(out)
    }

    /// A window of up to `count` **live** rows starting at the `start`-th live row, as a whole Arrow IPC stream: a
    /// convenience for a data grid or other consumer that reads a page of rows by its position, without building a
    /// query. It is `self.arrow(&Query { offset: start, limit: Some(count), ..Default::default() })`, so it reads the
    /// same rows, in the same row order and with the same column semantics, and gives the same bytes; like any query
    /// an unfiltered read seeks past whole chunks to reach the offset (it does not read from the first row).
    ///
    /// These are *logical* (live-row) positions: deleted rows are not counted and not given, as a query's `offset`
    /// and `limit` are. This differs from [`Table::arrow_row`], which takes a *stored* row number and fails on a
    /// deleted row; the two are not interchangeable. A `start` at or past the live row count gives a valid empty
    /// stream (the schema, no rows); `count` is clamped to the live rows from `start` on, so it never fails on an
    /// overrun, and `count == 0` gives an empty stream.
    pub fn arrow_rows(&self, start: u64, count: u64) -> Result<Vec<u8>> {
        self.arrow(&Query {
            offset: start,
            limit: Some(count),
            ..Query::default()
        })
    }

    /// The rows a query selects as an Arrow IPC stream, in memory: see [`Table::write_arrow`].
    pub fn arrow(&self, query: &Query) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.write_arrow(query, &mut out)?;
        Ok(out)
    }

    /// A place in the rows a query selects, to read them a chunk at a time with [`Table::next_rows`]: for a caller
    /// that pulls rows (an iterator in another language) where [`Table::for_each_row`] pushes them.
    pub fn cursor(&self, query: &Query) -> Result<Cursor> {
        let cursor = self.start(query, false)?;
        if let Some(names) = &query.select {
            select_once(names)?;
        }
        Ok(cursor)
    }

    /// The cursor of a query, whose `select` may name a column twice: for the core's own reads, of a link's side or
    /// of an upsert's key columns, which may. A caller's query comes through [`Table::cursor`].
    pub(crate) fn start(&self, query: &Query, only_count: bool) -> Result<Cursor> {
        let selected: Vec<usize> = match &query.select {
            Some(names) if !only_count => names.iter().map(|name| self.position(name)).collect::<Result<_>>()?,
            Some(_) => Vec::new(),
            None if only_count => Vec::new(),
            None => (0..self.columns.len()).collect(),
        };
        let filter = query.filter.as_ref().map(|f| Filter::compile(f, &self.columns)).transpose()?;
        // The filter's columns are decoded for every row of a chunk; the others, only for the rows to give.
        let mut for_filter = vec![false; self.columns.len()];
        for position in filter.iter().flat_map(Filter::columns) {
            for_filter[position] = true;
        }
        let mut for_rows = vec![false; self.columns.len()];
        for position in &selected {
            for_rows[*position] = !for_filter[*position];
        }
        let wanted: Vec<bool> = for_filter.iter().zip(&for_rows).map(|(a, b)| *a || *b).collect();
        let mut for_all = vec![false; self.columns.len()];
        for position in &selected {
            for_all[*position] = true;
        }
        // The owner of an access-controlled file, with an index that narrows the filter: the chunk map names the
        // partitions to read (spec 7.6.5), and statistics, a section for each partition, would narrow no further.
        let found = match &filter {
            Some(filter) => self.owner_lookup(filter)?,
            None => None,
        };
        let (chunks, candidates) = match found {
            Some((chunks, rows)) => (Some(chunks), Some(rows)),
            None => {
                // The statistics of the filter's columns: they may show that a chunk need not be read (spec 9.4).
                for (position, named) in for_filter.iter().enumerate() {
                    if *named {
                        self.column_stats(position)?;
                    }
                }
                let candidates = match &filter {
                    Some(filter) => self.candidates(filter)?,
                    None => None,
                };
                (None, candidates)
            }
        };
        Ok(Cursor {
            table: self.id,
            columns: selected.iter().map(|p| self.columns[*p].clone()).collect(),
            selected,
            filter,
            for_filter,
            for_rows,
            wanted,
            for_all,
            candidates,
            chunks,
            reverse: query.reverse,
            step: 0,
            skip: query.offset,
            left: query.limit.unwrap_or(u64::MAX),
        })
    }

    /// The next rows of a cursor made by this table's [`Table::cursor`], in file order (the last first with
    /// `reverse`): the rows of one chunk, so one chunk of the table is in memory at a time. `None` after the last.
    /// A row holds the columns `select` names, in that order.
    pub fn next_rows(&self, cursor: &mut Cursor) -> Result<Option<Vec<Vec<Value>>>> {
        let mut rows = Vec::new();
        Ok(self.step(cursor, &mut |_, row| rows.push(row))?.then_some(rows))
    }

    /// Gives `each` the rows of the next chunk that has any to give, each with its id; a count, which selects no
    /// column, gives no ids. `false` after the last.
    fn step(&self, cursor: &mut Cursor, each: &mut impl FnMut(u64, Vec<Value>)) -> Result<bool> {
        if cursor.table != self.id {
            return Err(Error::Validation(
                "This cursor was made by another table (or this table taken again): give it to the table that made it".into(),
            ));
        }
        let Cursor {
            selected,
            filter,
            for_filter,
            for_rows,
            wanted,
            for_all,
            candidates,
            chunks,
            reverse,
            step,
            skip,
            left,
            ..
        } = cursor;
        let (selected, filter, for_filter, for_rows, wanted, for_all, candidates, reverse) =
            (&*selected, &*filter, &*for_filter, &*for_rows, &*wanted, &*for_all, &*candidates, *reverse);
        let chunks = match chunks {
            Some(chunks) => &**chunks,
            None => self.chunks()?,
        };
        let n = chunks.row_count.len();
        while *left > 0 {
            // The next chunk: the one that holds the next candidates, with those of them it holds; or the next in turn.
            let (o, among) = match candidates {
                Some(ids) => {
                    let rest = if reverse { &ids[..ids.len() - *step] } else { &ids[*step..] };
                    if rest.is_empty() {
                        break;
                    }
                    let (o, run) = chunks.run(rest, reverse)?;
                    let from = chunks.row_start[o];
                    *step += run.len();
                    let mut among = vec![false; chunks.row_count[o] as usize];
                    for id in run {
                        among[(id - from) as usize] = true;
                    }
                    (o, Some(among))
                }
                None if *step >= n => break,
                None => {
                    *step += 1;
                    (if reverse { n - *step } else { *step - 1 }, None)
                }
            };
            let start = chunks.row_start[o];
            let count = u64::from(chunks.row_count[o]);
            let deleted = self.deleted_in(start, start + count);
            // What the chunk's statistics prove (spec 9.4): that no row matches, so the chunk is passed over; or that
            // every row does, so the filter need not be asked. With candidates, only they are checked.
            let every_row = match filter {
                None => true,
                Some(_) if among.is_some() => false,
                Some(filter) => {
                    let bounds_of = |position| self.bounds(position, o);
                    if !filter.may_match(count, bounds_of) {
                        continue;
                    }
                    filter.must_match(count, bounds_of)
                }
            };
            if every_row {
                // Every row that was not deleted matches: a whole chunk is passed over, or counted, without reading
                // it.
                let live = count.saturating_sub(deleted.len() as u64);
                if *skip >= live {
                    *skip -= live;
                    continue;
                }
                if selected.is_empty() {
                    let given = (live - *skip).min(*left);
                    *left -= given;
                    *skip = 0;
                    for _ in 0..given {
                        each(u64::MAX, Vec::new());
                    }
                    return Ok(true);
                }
            }
            let rows = count as usize;
            let filter = filter.as_ref().filter(|_| !every_row);
            let parts = self.chunk_parts(chunks, o, if every_row { for_all } else { wanted })?;
            let mut columns: Vec<Option<Vec<Value>>> = vec![None; self.columns.len()];
            if filter.is_some() {
                self.decode_parts(&parts, rows, chunks.ordinal[o], for_filter, among.as_deref(), &mut columns)?;
            }
            // The rows of this chunk to give.
            let mut keep = vec![false; rows];
            let mut taken = 0u64;
            for i in 0..rows {
                let r = if reverse { rows - 1 - i } else { i };
                if among.as_ref().is_some_and(|among| !among[r]) || deleted.binary_search(&(start + r as u64)).is_ok() {
                    continue;
                }
                if let Some(filter) = filter {
                    if !filter.matches(|position| columns[position].as_ref().map_or(&Value::Null, |values| &values[r])) {
                        continue;
                    }
                }
                if *skip > 0 {
                    *skip -= 1;
                    continue;
                }
                keep[r] = true;
                taken += 1;
                if taken == *left {
                    break;
                }
            }
            if taken == 0 {
                continue;
            }
            *left -= taken;
            self.decode_parts(
                &parts,
                rows,
                chunks.ordinal[o],
                if every_row { for_all } else { for_rows },
                Some(&keep),
                &mut columns,
            )?;
            for i in 0..rows {
                let r = if reverse { rows - 1 - i } else { i };
                if !keep[r] {
                    continue;
                }
                // A row is read once, so its values are moved out of the chunk. A column selected twice is copied.
                let mut row = Vec::with_capacity(selected.len());
                for (k, position) in selected.iter().enumerate() {
                    let values = columns[*position].as_mut().expect("a selected column was decoded");
                    row.push(if selected[k + 1..].contains(position) {
                        values[r].clone()
                    } else {
                        std::mem::replace(&mut values[r], Value::Null)
                    });
                }
                each(start + r as u64, row);
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// Calls `each` with the rows a query selects, one chunk in memory at a time.
    pub(crate) fn scan(&self, query: &Query, only_count: bool, mut each: impl FnMut(Vec<Value>)) -> Result<()> {
        let mut cursor = self.start(query, only_count)?;
        while self.step(&mut cursor, &mut |_, row| each(row))? {}
        Ok(())
    }

    /// Calls `each` with every row a query selects, in file order, and keeps none of them: one chunk of the table is
    /// in memory at a time, however large the table is. A row holds the columns `select` names, in that order
    /// (every column, in the table's order, without `select`).
    pub fn for_each_row(&self, query: &Query, mut each: impl FnMut(Vec<Value>)) -> Result<()> {
        let mut cursor = self.cursor(query)?;
        while self.step(&mut cursor, &mut |_, row| each(row))? {}
        Ok(())
    }

    /// The rows a query selects, in file order, all in memory. See [`Query`], and [`Table::for_each_row`] for a
    /// large table.
    pub fn rows(&self, query: &Query) -> Result<Rows> {
        let columns: Vec<Column> = match &query.select {
            Some(names) => names
                .iter()
                .map(|name| self.position(name).map(|p| self.columns[p].clone()))
                .collect::<Result<_>>()?,
            None => self.columns.clone(),
        };
        let mut rows = Vec::new();
        self.for_each_row(query, |row| rows.push(row))?;
        Ok(Rows { columns, rows })
    }

    /// Runs an export shape on this table and writes its JSON to `out` (spec 10.4): a template that turns rows into
    /// nested JSON, with lists, groups, sorts, limits and totals. The shape is checked before any row is read: a
    /// mistake is [`Error::Validation`] and names its place. A list without `$groupBy` or `$sort` is written as its
    /// rows are read; a sorted list holds its rows, and a grouped list its groups (and their rows, when the groups
    /// have lists of their own). A link to another table of the file (`$from`) reads that table once, with the
    /// same key, before the first row is written.
    pub fn write_shape_json(&self, shape: &Json, options: &ShapeOptions, out: &mut dyn std::io::Write) -> Result<()> {
        self.write_shape(shape, options, None, out)
    }

    /// Runs an export shape on this table and writes its XML (spec 10.3, 10.4): after the XML declaration, an
    /// element named `root` (`export` is the name the other libraries use) holds the shape's value. An object's
    /// members are child elements, a list is an element whose items are child elements (`item`, or the list's
    /// `$xmlItem`), and other values are text. A null, a float that is not finite and a `$one` that links no row
    /// are left out. A name that is not an XML name is written as `<field name="...">`. A value with a character
    /// XML 1.0 cannot hold is [`Error::Validation`], and what was written before it is of no use. `pretty` has no
    /// meaning here: each element is on its own line, indented by two spaces.
    pub fn write_shape_xml(&self, shape: &Json, options: &ShapeOptions, root: &str, out: &mut dyn std::io::Write) -> Result<()> {
        self.write_shape(shape, options, Some(root), out)
    }

    /// The XML an export shape gives for this table, as text: see [`Table::write_shape_xml`].
    pub fn shape_xml(&self, shape: &Json, options: &ShapeOptions, root: &str) -> Result<String> {
        let mut out = Vec::new();
        self.write_shape_xml(shape, options, root, &mut out)?;
        String::from_utf8(out).map_err(|_| Error::Format("The shape's output is not UTF-8".into()))
    }

    /// A JSON Schema (draft 2020-12), as a [`Json`] object, describing the JSON an export shape gives for this table
    /// (spec 5.4, 10.4). No row is read: the shape is checked as [`Table::write_shape_json`] checks it (a mistake is
    /// [`Error::Validation`] that names its place), then its output is described. Objects list every member as
    /// required and allow no others; a column's value has the column's JSON type, plus null when the column is
    /// nullable, when it is a float (a value that is not finite is null), or when it is read from a set that may be
    /// empty (the root). A link (`$from`) is described from the linked table, read with the same key.
    pub fn shape_schema(&self, shape: &Json) -> Result<Json> {
        // Every table of the file, opened with the same key, for a shape with links: see `write_shape`.
        let mut tables: Vec<(String, Table)> = Vec::new();
        if crate::shape::has_link(shape) {
            for (index, table) in self.inner.header.tables.iter().enumerate() {
                tables.push((table.name.clone(), Table::open(Arc::clone(&self.inner), index)?));
            }
        }
        let columns_of = |name: &str| tables.iter().find(|(table, _)| table == name).map(|(_, table)| table.columns());
        crate::shape::schema(&self.columns, shape, &columns_of)
    }

    /// A JSON Schema (draft 2020-12), as a [`Json`] object, describing one row of this table from its columns (spec
    /// 5.4): a property per column, nested lists and objects walked, every non-nullable column in `required`, and a
    /// nullable column (or a float, which is null when not finite) with null added to its type. Derived from the
    /// columns the key sees, so no row is read and no shape is checked: it is infallible. Matches `reader.jsonSchema()`
    /// (JavaScript) and `JazminReader.JsonSchema()` (.NET) byte-for-byte.
    pub fn json_schema(&self) -> Json {
        crate::shape::row_schema(&self.columns)
    }

    fn write_shape(&self, shape: &Json, options: &ShapeOptions, root: Option<&str>, out: &mut dyn std::io::Write) -> Result<()> {
        // Every table of the file, opened with the same key, for a shape with links: the key's partitions and
        // column groups apply to the linked rows too.
        let mut tables: Vec<(String, Table)> = Vec::new();
        if crate::shape::has_link(shape) {
            for (index, table) in self.inner.header.tables.iter().enumerate() {
                tables.push((table.name.clone(), Table::open(Arc::clone(&self.inner), index)?));
            }
        }
        crate::shape::write(self, &self.columns, &self.inner.metadata, shape, options, &tables, root, out)
    }

    /// The JSON an export shape gives for this table, as text: see [`Table::write_shape_json`].
    pub fn shape_json(&self, shape: &Json, options: &ShapeOptions) -> Result<String> {
        let mut out = Vec::new();
        self.write_shape_json(shape, options, &mut out)?;
        String::from_utf8(out).map_err(|_| Error::Format("The shape's output is not UTF-8".into()))
    }

    /// How many rows a filter selects; every row that was not deleted with `None`.
    pub fn count(&self, filter: Option<&Json>) -> Result<u64> {
        let Some(filter) = filter else { return Ok(self.row_count()) };
        let query = Query {
            filter: Some(filter.clone()),
            ..Query::default()
        };
        let mut cursor = self.start(&query, true)?;
        // The rows an index gave are the filter's rows exactly: they are counted without being read.
        if let (Some(ids), Some(filter)) = (&cursor.candidates, &cursor.filter) {
            if filter.answered_exactly() {
                return Ok(ids.iter().filter(|id| self.deleted.binary_search(id).is_err()).count() as u64);
            }
        }
        let mut count = 0;
        while self.step(&mut cursor, &mut |_, _| count += 1)? {}
        Ok(count)
    }

    /// One row by its number, from 0, with every column in the table's order. Row numbers count every row ever
    /// written: a deleted row, or a number past the end, is [`Error::Validation`].
    pub fn get(&self, row: u64) -> Result<Vec<Value>> {
        if row >= self.def().row_count {
            return Err(Error::Validation(format!("Row {row} is out of range")));
        }
        // The owner's chunk map names the row's partition (spec 7.6.5): only its chunk directory is read.
        let held = self.chunks_holding(&[row])?;
        let chunks = match &held {
            Some(chunks) => &**chunks,
            None => self.chunks()?,
        };
        // Chunks are in row order (spec 6.3): the last one that starts at or before the row.
        let after = chunks.row_start.partition_point(|start| *start <= row);
        let o = after
            .checked_sub(1)
            .filter(|o| row - chunks.row_start[*o] < u64::from(chunks.row_count[*o]))
            .ok_or_else(|| {
                if self.inner.sees_everything() {
                    bad(format!("Row {row} is in no chunk"))
                } else {
                    Error::Key(format!("Row {row} is not visible with this key"))
                }
            })?;
        if self.deleted.binary_search(&row).is_ok() {
            return Err(Error::Validation(format!("Row {row} was deleted")));
        }
        let r = (row - chunks.row_start[o]) as usize;
        // Every column, built for this row only.
        let all = vec![true; self.columns.len()];
        let rows = chunks.row_count[o] as usize;
        let mut keep = vec![false; rows];
        keep[r] = true;
        let mut columns: Vec<Option<Vec<Value>>> = vec![None; self.columns.len()];
        self.decode_parts(&self.chunk_parts(chunks, o, &all)?, rows, chunks.ordinal[o], &all, Some(&keep), &mut columns)?;
        Ok(columns
            .into_iter()
            .map(|values| values.map_or(Value::Null, |mut values| values.swap_remove(r)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `previous` pointer near u64::MAX (a crafted or damaged header) is rejected as "no trailer", rather than
    /// overflowing the bounds check in `trailer_at` — a panic in overflow-checked builds, a wrap past the guard
    /// otherwise.
    #[test]
    fn trailer_at_rejects_an_out_of_range_previous_without_overflowing() {
        let data = vec![0u8; 100];
        assert!(trailer_at(&data, u64::MAX, data.len() as u64).unwrap().is_none());
        assert!(trailer_at(&data, u64::MAX - 10, data.len() as u64).unwrap().is_none());
    }

    /// A trailer whose header section has length 0 is degenerate (a real header holds the catalog): it is rejected,
    /// so a crafted file of back-to-back 44-byte trailers cannot masquerade as a long version chain (spec 11.2/11.3).
    #[test]
    fn valid_trailer_rejects_a_zero_length_header() {
        let make = |header_len: u32| {
            let mut t = [0u8; TRAILER_SIZE as usize];
            t[0..8].copy_from_slice(&PREAMBLE_SIZE.to_le_bytes()); // header.offset
            t[8..12].copy_from_slice(&header_len.to_le_bytes()); // header.length
            t[40..44].copy_from_slice(MAGIC);
            let crc = crc32(&t[..36]);
            t[36..40].copy_from_slice(&crc.to_le_bytes());
            t
        };
        // A header of length 4 ending at `at` is a structurally valid trailer (positive control for the byte layout).
        assert!(valid_trailer(&make(4), PREAMBLE_SIZE + 4).is_some());
        // The same trailer with a zero-length header is rejected.
        assert!(valid_trailer(&make(0), PREAMBLE_SIZE).is_none());
    }

    /// Opening as of an earlier version must not let an expiring access key slip past the clock-rollback guard
    /// (spec 7.7): the guard judges against the newest version's write time, not the opened version's, so winding
    /// the clock back to before the newest append — while still inside the key's validity — is refused (review F3).
    #[test]
    fn as_of_keeps_the_clock_rollback_guard_on_the_newest_version() {
        use crate::{append, generate_access_key, generate_key, Access, Append, Grant, WriteOptions, Writer};

        const DAY: i64 = 86_400_000;
        let base = 1_700_000_000_000; // a fixed moment, so the file is reproducible
        let v1_written = base + 10 * DAY;
        let expires = base + 20 * DAY;

        let dir = std::env::temp_dir().join(format!("jazmin-f3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("v.jzm");

        let owner = generate_key().unwrap();
        let bob = generate_access_key(&owner).unwrap();
        let cols = vec![Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }];
        // Version 0, written at `base`; Bob's grant is valid until `expires`, after version 1 is written.
        let options = WriteOptions {
            key: Some(owner.clone()),
            created: Some(base),
            access: Some(Access {
                grants: vec![Grant {
                    key: bob.clone(),
                    expires: Some(expires),
                    ..Grant::default()
                }],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        {
            let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), cols, &options).unwrap();
            writer.write_row(vec![Value::Int(1)]).unwrap();
            writer.finish().unwrap();
        }
        // Version 1, appended later.
        append(
            &path,
            &Append {
                key: Some(owner.clone()),
                insert: vec![vec![Value::Int(2)]],
                now: Some(v1_written),
                ..Append::default()
            },
        )
        .unwrap();

        let as_of_zero = |now: i64| {
            let options = OpenOptions {
                as_of: Some(0),
                now: Some(now),
                access_state: AccessState::Off,
                ..OpenOptions::key(&bob)
            };
            Reader::open_path_with(&path, &options)
        };

        // The clock is wound back to one day after version 0 — before version 1 (base + 10 days) but well inside
        // Bob's grant (base + 20 days). Opening as of version 0 is still refused: the guard uses version 1's time.
        match as_of_zero(base + DAY) {
            Err(Error::AccessExpired(_)) => {}
            Err(other) => panic!("expected the clock-rollback refusal, got a different error: {other:?}"),
            Ok(_) => panic!("a rolled-back clock must be refused even for an as-of open, but the file opened"),
        }
        // With an honest clock (after version 1, still inside the grant) the same as-of open is allowed.
        assert!(as_of_zero(v1_written + DAY).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An update writes each file directory again as it was: the same groups with the same files, actions, pages and
    /// shapes, the same bytes stored once, and the settings under the name the grants' limits ask for.
    #[test]
    fn an_update_writes_the_file_directories_as_they_were() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures");
        let keys = Json::parse(&std::fs::read_to_string(fixtures.join("keys.json")).unwrap()).unwrap();
        let key = keys.get("key").and_then(Json::as_str).unwrap();
        for (n, name) in [
            "updates/js-document-access.jzm",
            "js-shapes-access.jzm",
            "js-files-key.jzm",
            "js-shapes-key.jzm",
        ]
        .iter()
        .enumerate()
        {
            let path = std::env::temp_dir().join(format!("jazmin-directories-{}-{n}.jzm", std::process::id()));
            std::fs::copy(fixtures.join(name), &path).unwrap();
            let told = || {
                let reader = Reader::open_path_with(&path, &OpenOptions::key(key)).unwrap();
                let owner = reader.owner_append().unwrap().and_then(|owner| owner.directory);
                let mut kept = reader.kept_files(owner.as_ref()).unwrap();
                kept.files.sort_by(|a, b| a.path.cmp(&b.path));
                kept.shapes.sort_by(|a, b| a.name.cmp(&b.name));
                for file in &mut kept.files {
                    file.groups.sort_by(|a, b| a.group.cmp(&b.group));
                }
                for shape in &mut kept.shapes {
                    shape.groups.sort();
                }
                if reader.is_shared() && !kept.files.is_empty() {
                    let nameless = reader.kept_files(Some(&Json::Object(Vec::new())));
                    assert!(matches!(nameless, Err(Error::Format(text)) if text.contains("does not name a file group")));
                }
                let package = &reader.inner.header.files.as_ref().unwrap().package;
                let by_key = package.contains("\"editByKey\"");
                (format!("{kept:?}"), reader.inner.file_index().unwrap().contents.len(), by_key)
            };
            let before = told();
            if n == 0 {
                assert!(before.0.contains("Board pack") && before.2, "the fixture has a group's page and limits");
            }
            let update = crate::Update {
                key: Some(key.to_owned()),
                ..crate::Update::default()
            };
            crate::update(&path, &update).unwrap();
            assert_eq!(told(), before, "{name}");
            std::fs::remove_file(&path).unwrap();
        }
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
    }

    /// `open_file` streams a stored file that spans several blocks: the blocks join back to exactly what
    /// `read_file` returns, there is more than one of them, and none is larger than one block.
    #[test]
    fn open_file_streams_a_stored_file_block_by_block() {
        // The core writes files in 256 KiB blocks; several blocks and a short last one.
        const BLOCK: usize = 256 * 1024;
        let column = Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let mut writer = crate::Writer::new(Vec::new(), vec![column], &crate::WriteOptions::default()).unwrap();
        let bytes: Vec<u8> = (0..(3 * BLOCK + 7) as u32).map(|n| n.wrapping_mul(2_654_435_761) as u8).collect();
        let file = crate::StoreFile {
            path: "big.bin".into(),
            ..crate::StoreFile::default()
        };
        writer.add_file(&file, &bytes).unwrap();
        let reader = Reader::open(writer.finish().unwrap()).unwrap();

        assert_eq!(reader.read_file("big.bin").unwrap(), bytes);

        let mut streamed = Vec::new();
        let mut chunks = 0usize;
        let mut largest = 0usize;
        for block in reader.open_file("big.bin").unwrap() {
            let block = block.unwrap();
            largest = largest.max(block.len());
            chunks += 1;
            streamed.extend_from_slice(&block);
        }
        assert_eq!(streamed, bytes, "the stream joins back to the whole file");
        assert_eq!(chunks, 4, "three full blocks and a short last one");
        assert!(largest <= BLOCK, "no block is larger than one block");

        // A path the key does not see fails up front, as read_file does.
        assert!(matches!(reader.open_file("missing.bin"), Err(Error::Validation(_))));
    }

    /// A test key from `spec/fixtures/keys.json`: made up, and published on purpose.
    fn test_key(name: &str) -> OpenOptions {
        let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
        OpenOptions {
            access_state: AccessState::Off,
            ..OpenOptions::key(keys.get(name).and_then(Json::as_str).unwrap())
        }
    }

    /// Spec 7.7: Erin's key expires at the start of 2099. It opens the file until then, and not after; and not
    /// when the clock is more than five minutes behind the time the file was written.
    #[test]
    fn a_key_that_expires_is_checked_against_the_clock() {
        let expires = crate::filter::parse_datetime("2099-01-01T00:00:00.000Z").unwrap();
        for file in ["js-access.jzm", "dotnet-access.jzm"] {
            let open = |name: &str, now: i64| Reader::open_at(std::fs::read(fixture(file)).unwrap(), &test_key(name), now, None);
            let written = open("erin", expires).unwrap().created();
            assert!(written > 0 && written < expires);
            assert_eq!(open("erin", expires).unwrap().table(None).unwrap().row_count(), 500);
            assert!(matches!(open("erin", expires + 1), Err(Error::AccessExpired(_))), "{file}");
            assert!(open("erin", written - 5 * 60 * 1000).is_ok(), "{file}");
            assert!(matches!(open("erin", written - 5 * 60 * 1000 - 1), Err(Error::AccessExpired(_))), "{file}");
            // A key that does not expire, and the owner key, open the file whatever the clock says.
            for name in ["bob", "sally", "key"] {
                assert!(open(name, expires + 1).is_ok(), "{file} {name}");
                assert!(open(name, 0).is_ok(), "{file} {name}");
            }
            // An online key is refused before its expiry is looked at: it needs an unlock token. With its token
            // it opens the file until it expires, like any key that does.
            assert!(matches!(open("carol", written), Err(Error::UnlockRequired(_))), "{file}");
            // The suite has tokens for the files the JavaScript library wrote.
            let tokens = Json::parse(&std::fs::read_to_string(fixture("../conformance/unlock-tokens.json")).unwrap()).unwrap();
            let Some(token) = tokens.get(file).and_then(|of| of.get("carol")).and_then(Json::as_str) else {
                assert!(file.starts_with("dotnet-"), "{file}");
                continue;
            };
            let carol = |now: i64| {
                let options = OpenOptions {
                    unlock_token: Some(token.into()),
                    ..test_key("carol")
                };
                Reader::open_at(std::fs::read(fixture(file)).unwrap(), &options, now, None)
            };
            assert_eq!(carol(expires).unwrap().table(None).unwrap().row_count(), 500, "{file}");
            assert!(matches!(carol(expires + 1), Err(Error::AccessExpired(_))), "{file}");
            assert!(matches!(carol(written - 5 * 60 * 1000 - 1), Err(Error::AccessExpired(_))), "{file}");
        }
    }

    #[test]
    fn a_chunk_map_that_does_not_cover_the_table_is_ignored() {
        let section = SectionRef {
            offset: 0,
            length: 0,
            digest: None,
        };
        let partitions = vec![("*".to_string(), vec![section]), (id_text(&[1, 2, 3]), vec![section])];
        let map = ChunkMap {
            row_counts: vec![10, 5, 7],
            partitions: vec![vec![1, 2, 3], vec![], vec![9, 9, 9]],
            partition_of: vec![1, 0, 1],
        };
        // Partitions are known by their ids, in whatever order the map lists them; one that no chunk is in need
        // not be the table's.
        let placed = Placed::of(&map, 3, 22, &partitions).unwrap();
        assert_eq!(
            (&placed.row_start[..], &placed.row_count[..], &placed.partition[..]),
            (&[0, 10, 15][..], &[10, 5, 7][..], &[0, 1, 0][..])
        );
        let chunk_of: Vec<Option<usize>> = [0, 9, 10, 14, 15, 21, 22, u64::MAX].iter().map(|row| placed.chunk_of(*row)).collect();
        assert_eq!(chunk_of, [Some(0), Some(0), Some(1), Some(1), Some(2), Some(2), None, None]);

        // A map with other chunks or other rows than the table has, or that is not whole, is no map (spec 7.6.5).
        assert_eq!(Placed::of(&map, 4, 22, &partitions), None);
        assert_eq!(Placed::of(&map, 2, 22, &partitions), None);
        assert_eq!(Placed::of(&map, 3, 21, &partitions), None);
        assert_eq!(Placed::of(&map, 3, 23, &partitions), None);
        let with = |change: &dyn Fn(&mut ChunkMap)| {
            let mut changed = map.clone();
            change(&mut changed);
            Placed::of(&changed, 3, 22, &partitions)
        };
        assert_eq!(with(&|map| map.partition_of[1] = 3), None, "a partition past the map's list");
        assert_eq!(with(&|map| map.partition_of[1] = 2), None, "a partition the table does not have");
        assert_eq!(with(&|map| map.partition_of.truncate(2)), None);
        assert_eq!(with(&|map| map.row_counts = vec![u64::MAX, 5, 7]), None, "more rows than can be counted");
        assert!(Placed::of(&ChunkMap::default(), 0, 0, &partitions).is_some_and(|placed| placed.chunk_of(0).is_none()));

        // The chunk directories read for some partitions must say what the map says of them.
        let read = |ordinal: Vec<usize>, partition: Vec<usize>, row_start: Vec<u64>, row_count: Vec<u32>| Chunks {
            groups: 0,
            ordinal,
            partition,
            row_start,
            row_count,
            part_offset: Vec::new(),
            part_length: Vec::new(),
            part_digest: Vec::new(),
            segments: Vec::new(),
        };
        let first = [true, false];
        assert!(placed.agrees(&read(vec![0, 2], vec![0, 0], vec![0, 15], vec![10, 7]), &first));
        assert!(placed.agrees(&read(vec![1], vec![1], vec![10], vec![5]), &[false, true]));
        assert!(placed.agrees(&read(vec![0, 1, 2], vec![0, 1, 0], vec![0, 10, 15], vec![10, 5, 7]), &[true, true]));
        assert!(placed.agrees(&read(vec![], vec![], vec![], vec![]), &[false, false]));
        assert!(
            !placed.agrees(&read(vec![0], vec![0], vec![0], vec![10]), &first),
            "a chunk of the map is in no directory"
        );
        assert!(
            !placed.agrees(&read(vec![0, 1, 2], vec![0, 0, 0], vec![0, 10, 15], vec![10, 5, 7]), &first),
            "a chunk the map puts elsewhere"
        );
        assert!(
            !placed.agrees(&read(vec![0, 1], vec![0, 0], vec![0, 10], vec![10, 5]), &first),
            "another chunk than the map's"
        );
        assert!(
            !placed.agrees(&read(vec![0, 2], vec![0, 0], vec![0, 16], vec![10, 7]), &first),
            "another first row"
        );
        assert!(!placed.agrees(&read(vec![0, 2], vec![0, 0], vec![0, 15], vec![10, 6]), &first), "other rows");

        // The cursor's next chunk: the one holding the next candidate, with the candidates it holds.
        let held = read(vec![0, 2], vec![0, 0], vec![0, 15], vec![10, 7]);
        assert_eq!(held.run(&[3, 9, 15, 21], false).unwrap(), (0, &[3u64, 9][..]));
        assert_eq!(held.run(&[3, 9, 15, 21], true).unwrap(), (1, &[15u64, 21][..]));
        assert_eq!(held.run(&[21], false).unwrap(), (1, &[21u64][..]));
        // A candidate in none of the chunks is a format error, forwards and backwards: not a wrong index, and
        // not an empty run that would never end.
        for (rest, reverse) in [(&[12u64, 15][..], false), (&[9, 12][..], true), (&[22][..], false), (&[22][..], true)] {
            let error = held.run(rest, reverse).unwrap_err();
            assert_eq!(error.kind(), "format", "{rest:?} {reverse}");
        }
        let later = read(vec![2], vec![0], vec![15], vec![7]);
        assert_eq!(later.run(&[3], false).unwrap_err().kind(), "format", "before the first chunk");
        assert_eq!(later.run(&[3, 16], true).unwrap(), (0, &[16u64][..]));
        assert_eq!(read(vec![], vec![], vec![], vec![]).run(&[0], false).unwrap_err().kind(), "format", "no chunk");

        // The chunks appended since a full write follow its chunks, with one list of partitions.
        let appended = ChunkMap {
            row_counts: vec![4, 2],
            partitions: vec![vec![7], vec![]],
            partition_of: vec![0, 1],
        };
        let joined = map.clone().join(&appended).unwrap();
        assert_eq!(joined.row_counts, [10, 5, 7, 4, 2]);
        assert_eq!(joined.partitions, [vec![1, 2, 3], vec![], vec![9, 9, 9], vec![7]]);
        assert_eq!(joined.partition_of, [1, 0, 1, 3, 1]);
        let unlisted = ChunkMap {
            partition_of: vec![0, 2],
            ..appended
        };
        assert_eq!(map.clone().join(&unlisted), None);
    }

    /// Spec 6.3: the header, the partition table and each append name partitions, and one may be named again. It
    /// is then one partition, where it was first named, with its segments in the order they were named.
    #[test]
    fn a_partition_named_again_is_one_partition_with_every_segment() {
        let named = |list: &[(&str, &[u64])]| -> Vec<(String, Vec<SectionRef>)> {
            let segments = |at: &[u64]| at.iter().map(|at| SectionRef::at(*at, 1)).collect();
            list.iter().map(|(id, at)| (id.to_string(), segments(at))).collect()
        };
        assert_eq!(merged(Vec::new()), Vec::new());
        // Named once each: the list as it is, which is not in the order of the ids.
        let once = named(&[("m", &[1]), ("b", &[2, 3]), ("z", &[]), ("a", &[4])]);
        assert_eq!(merged(once.clone()), once);
        // Named again, next to the first time and far from it, and three times; one with no segments stays.
        let again = named(&[
            ("m", &[1]),
            ("m", &[2]),
            ("b", &[3]),
            ("z", &[]),
            ("a", &[4]),
            ("b", &[5, 6]),
            ("m", &[7]),
            ("z", &[8]),
            ("c", &[9]),
            ("b", &[]),
        ]);
        assert_eq!(
            merged(again),
            named(&[("m", &[1, 2, 7]), ("b", &[3, 5, 6]), ("z", &[8]), ("a", &[4]), ("c", &[9])])
        );
        // As many partitions as a large file has, each named again by an append: the same as a search for each.
        let ids: Vec<String> = (0..3000u32).map(|i| id_text(&(i.wrapping_mul(2_654_435_761)).to_le_bytes())).collect();
        let many: Vec<(String, Vec<SectionRef>)> = (0..2 * ids.len())
            .map(|k| (ids[(k * 7) % ids.len()].clone(), vec![SectionRef::at(k as u64, 1)]))
            .collect();
        let mut expected: Vec<(String, Vec<SectionRef>)> = Vec::new();
        for (id, segments) in &many {
            match expected.iter_mut().find(|(known, _)| known == id) {
                Some((_, known)) => known.extend_from_slice(segments),
                None => expected.push((id.clone(), segments.clone())),
            }
        }
        assert_eq!(expected.len(), ids.len());
        assert_eq!(merged(many), expected);
    }
}
