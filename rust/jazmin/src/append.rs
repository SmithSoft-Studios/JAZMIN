//! Appending to a file (spec 11.2): rows added after the file's last trailer, rows deleted by listing their ids, and
//! rows upserted by key (the old rows deleted, the new ones added), without changing a byte of the file before it
//! but the preamble's flags. A reader that opened the file earlier keeps reading the version it opened. The rows are
//! chosen as the JavaScript and .NET libraries choose them, so the three leave the same rows.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{Error, Result};
use crate::json::Json;
use crate::order::Comparison;
use crate::reader::{OpenOptions, Query, Reader, Table};
use crate::shape::KeyPart;
use crate::update::{merged_metadata, named_groups, not_kept};
use crate::value::{Column, Type, Value};
use crate::writer::{check, AppendDone, AppendEnd, Codec, Continued, Grant, OnProgress, Progress, StoreFile, WriteOptions, WriteTable, Writer};

/// The preamble's flags (spec 4.1): where they are, and the one an append sets before it writes anything else.
const FLAGS_OFFSET: u64 = 4;
const FLAG_APPENDED: u16 = 8;

/// What to append to one table of a file.
#[derive(Debug, Clone, Default)]
pub struct Append {
    /// The table: its name, or the first table when `None`.
    pub table: Option<String>,
    /// Rows added after the table's rows: lists of values in the order of its columns. In a sorted table they are
    /// put in its order, and must come at or after its last row.
    pub insert: Vec<Vec<Value>>,
    /// Rows that replace the rows with the same values in `key_columns`, which are deleted, or are added when there
    /// are none. Of several with one key, the last is kept. They are added after `insert`'s rows.
    pub upsert: Vec<Vec<Value>>,
    /// The columns whose values identify a row for `upsert`.
    pub key_columns: Vec<String>,
    /// The rows to delete: a filter (spec 9).
    pub delete: Option<Json>,
    /// Lists and objects of the table given new fields (spec 5.4): the whole definition of each, as it is and with the
    /// new fields at the end of its objects, which must allow null. `insert` and `upsert` have them; the rows written
    /// before have null in them. No other change to the columns is made by an append.
    pub columns: Vec<Column>,
    /// Files to store (spec 6.8). One whose path is stored already takes its place. Bytes that the file already stores
    /// are not stored again.
    pub add_files: Vec<AddFile>,
    /// The paths of stored files that the new version does not have. Their bytes stay in the file until it is written
    /// again whole ([`crate::update`]).
    pub remove_files: Vec<String>,
    /// In a file shared with access keys: keys granted access (spec 11.2), and grants that open more than they did, each
    /// whole, in place of the key's old one. The key keeps the limit it had ([`Grant::edit`]) unless one is given,
    /// and an online key its unlock token ([`Grant::unlock_token`]): it stays an online key. A grant that opens less,
    /// expires earlier or has another unlock token is refused, as the key could still read the file with what it has; so
    /// there is no revoking here, of keys or of tokens: [`crate::update`] does that, and makes an online key an offline one.
    pub grants: Vec<Grant>,
    /// Members that replace the metadata's, or are added to it.
    pub metadata: Option<Json>,
    /// An optional note for this version (spec 11.3), for example what an agent changed. `None`: no note. It belongs
    /// to this version only; it is not carried to the next.
    pub note: Option<String>,
    /// The file's key, or its password: the new sections are encrypted with the file's keys.
    pub key: Option<String>,
    pub password: Option<String>,
    /// When the append happened, in milliseconds since 1970-01-01T00:00Z, used for the version's `modified` time and
    /// as the moment grants are measured against for expiry (spec 7.9.1). `None`: now. Set it to write a reproducible
    /// file (two appends of the same rows at the same `now` write the same bytes), as the JavaScript and .NET
    /// libraries' `now` option does.
    pub now: Option<i64>,
    /// How the new chunks are compressed and cut: as for a new file when not given.
    pub codec: Option<Codec>,
    pub level: Option<u8>,
    pub chunk_rows: Option<usize>,
    pub chunk_bytes: Option<usize>,
}

/// One call in a batch written as a single append ([`Appending::apply_calls`]): the rows it inserts, the rows it
/// upserts (by the batch's [`Append::key_columns`]), and the filter it deletes by. A plain [`append`] is one call.
/// The options that apply to the whole append — the key, key columns, metadata, grants, codec, files and the rest —
/// stay in the [`Append`] passed alongside the calls; `AppendCall` carries only what differs call to call.
#[derive(Debug, Clone, Default)]
pub struct AppendCall {
    /// Rows added after the table's rows, in the order of its columns.
    pub insert: Vec<Vec<Value>>,
    /// Rows that replace the rows with the same [`Append::key_columns`], or are added when there are none. Of several
    /// with one key in one call, the last is kept.
    pub upsert: Vec<Vec<Value>>,
    /// The rows to delete: a filter (spec 9).
    pub delete: Option<Json>,
}

/// What [`Appending::apply_calls`] does when a call in a batch would see a row an earlier call adds (a clash: a
/// delete matching an added row, an upsert whose key an earlier call added, rows sorting before added rows, or —
/// in a table with masked columns — any delete after a call that adds rows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClashMode {
    /// A clash aborts the whole batch and writes nothing (for transactions).
    Throw,
    /// A clash stops the batch before the clashing call: the calls before it are written, and the returned `taken`
    /// count says how many (for a group writer, which writes the rest as a new append).
    Split,
}

/// A file to store, and where its bytes are.
#[derive(Debug, Clone, Default)]
pub struct AddFile {
    pub file: StoreFile,
    pub content: FileContent,
}

impl AddFile {
    /// Stores the file in a file being written, from memory or a block at a time from the disk.
    pub(crate) fn store<W: std::io::Write>(&self, writer: &mut Writer<W>) -> Result<()> {
        match &self.content {
            FileContent::Bytes(bytes) => writer.add_file(&self.file, bytes),
            FileContent::Path(path) => writer.add_file_from(&self.file, &mut File::open(path)?),
        }
    }
}

/// The bytes of a file to store.
#[derive(Clone)]
pub enum FileContent {
    Bytes(Vec<u8>),
    /// A file on disk, read a block at a time: whatever its size, one block of it is in memory.
    Path(PathBuf),
}

impl Default for FileContent {
    fn default() -> FileContent {
        FileContent::Bytes(Vec::new())
    }
}

/// Without the bytes, which may be many, or not for a log.
impl std::fmt::Debug for FileContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FileContent::Bytes(bytes) => write!(f, "Bytes({} bytes)", bytes.len()),
            FileContent::Path(path) => write!(f, "Path({})", path.display()),
        }
    }
}

/// What an append did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Appended {
    /// The table's rows afterwards, deleted rows left out.
    pub row_count: u64,
    /// Rows added: inserted, and upserted with a key the table did not have.
    pub inserted: u64,
    /// Keys whose rows an upserted row replaced.
    pub updated: u64,
    /// Rows the delete filter deleted.
    pub deleted: u64,
    /// The file's appends since it was last written whole, this one included.
    pub append_count: u64,
    /// The table's deleted rows, which stay in the file until it is written again whole.
    pub deleted_row_count: u64,
    /// In a shared file, the grants that had expired, which are left out: the new version has no key slot for their keys.
    /// The file keeps its secrets: to lock out whoever kept those, write it again whole ([`crate::update`]).
    pub expired_grants_removed: u64,
}

/// Appends to the file at `path` (spec 11.2) and gives what was done. One writer at a time: the file `<path>.lock` is
/// held while it works, and an append finds it there if another writer is at work. If anything fails, the file is as
/// it was.
///
/// A file shared with access keys is appended to with its owner key: the new rows are sealed with the file's own
/// secrets, and the owner signs the new version (spec 7.6.4). Its key slots and owner directory stay as they are, unless
/// rows go into a partition the file did not have, whose secret the keys that are granted it get, grants are given, or
/// one has expired: it is left out. Rows added to a table with masked columns are masked by the masks' own rules (spec 7.6.8).
///
/// Files with writer features the core does not keep (spec 12) are refused ([`Error::Unsupported`]).
pub fn append(path: impl AsRef<Path>, append: &Append) -> Result<Appended> {
    Appending::open(path, append.key.as_deref(), append.password.as_deref())?.apply(append)
}

/// An append in two steps: [`Appending::open`] takes the lock and opens the file, so its tables and their columns
/// are known (a binding turns its own values into rows with them); [`Appending::apply`] appends. The file is opened,
/// and a password's key derived, once; no other writer changes the file between the two. Dropped without
/// `apply`, it gives the lock back and changes nothing.
pub struct Appending {
    path: PathBuf,
    reader: Reader,
    /// The owner key of a shared file: it signs the new version.
    master: Option<crate::crypto::Secret>,
    /// Called as the append writes, when set: see [`Appending::on_progress`].
    on_progress: Option<OnProgress>,
    /// `None`: the caller holds it.
    _lock: Option<WriterLock>,
}

impl Appending {
    /// Takes `<path>.lock` and opens the file with its key or its password (a shared file with its owner key).
    /// Refuses files with writer features the core does not keep.
    pub fn open(path: impl AsRef<Path>, key: Option<&str>, password: Option<&str>) -> Result<Appending> {
        let lock = WriterLock::take(path.as_ref())?;
        Appending::open_holding(path.as_ref(), key, password, Some(lock))
    }

    /// As [`Appending::open`], with the lock taken already: given here, or held by the caller (`None`).
    pub(crate) fn open_holding(path: &Path, key: Option<&str>, password: Option<&str>, lock: Option<WriterLock>) -> Result<Appending> {
        let reader = opened(path, key, password)?;
        let master = match key.filter(|_| reader.is_shared()) {
            Some(key) => Some(crate::keys::parse_key(key)?),
            None => None,
        };
        Ok(Appending {
            path: path.to_owned(),
            reader,
            master,
            on_progress: None,
            _lock: lock,
        })
    }

    /// The file being appended to: its tables, columns and metadata. `append.table` names one of its tables.
    pub fn reader(&self) -> &Reader {
        &self.reader
    }

    /// Calls `each` as the append writes: after each chunk of rows ([`Stage::Write`](crate::Stage::Write)) and after
    /// each index ([`Stage::Indexes`](crate::Stage::Indexes)). An error it gives stops the append and is what
    /// [`Appending::apply`] gives; the file is left as it was (spec 11.2). Append does not sort, so there is no
    /// `Stage::Sort`, as there is for [`Updating::on_progress`](crate::Updating::on_progress).
    ///
    /// ```no_run
    /// use jazmin::{Append, Appending};
    /// let people = Appending::open("people.jzm", None, None)?.on_progress(|progress| {
    ///     eprintln!("{}: {}", progress.stage.name(), progress.done);
    ///     Ok(())
    /// });
    /// people.apply(&Append::default())?;
    /// # Ok::<(), jazmin::Error>(())
    /// ```
    pub fn on_progress(mut self, each: impl FnMut(Progress) -> Result<()> + Send + 'static) -> Appending {
        self.on_progress = Some(Box::new(each));
        self
    }

    /// Appends (the key and password of `append` are not used: the file is open), and gives the lock back. The
    /// append's `insert`, `upsert` and `delete` are written as one call, so a plain append is the one-call batch
    /// [`Appending::apply_calls`] writes: its bytes are unchanged by the batch engine.
    pub fn apply(self, append: &Append) -> Result<Appended> {
        let call = AppendCall {
            insert: append.insert.clone(),
            upsert: append.upsert.clone(),
            delete: append.delete.clone(),
        };
        let (done, _) = self.apply_calls(append, std::slice::from_ref(&call), ClashMode::Throw)?;
        Ok(done)
    }

    /// Writes several calls as one append (one pair of flushes to disk): their rows go in call order, and each call's
    /// delete and upsert see the file as the earlier calls leave it, so the file ends as running the calls one at a
    /// time — each its own [`append`] — would. A committed batch is byte-for-byte the file one `append` with the
    /// merged rows writes (no new kind of file: transactions and group commit are a runtime layer, spec unchanged).
    ///
    /// A call that would need to see a row an earlier call adds is a clash: with [`ClashMode::Throw`] the whole batch
    /// is refused and nothing is written (for a transaction); with [`ClashMode::Split`] the calls before the clash
    /// are written and the returned count says how many were `taken` (for a group writer). The `insert`, `upsert`
    /// and `delete` of `append` are ignored — the rows come from `calls` — while its other members (key columns,
    /// metadata, grants, codec, files, …) apply to the whole append.
    pub fn apply_calls(self, append: &Append, calls: &[AppendCall], mode: ClashMode) -> Result<(Appended, usize)> {
        appended(&self.path, &self.reader, self.master.as_ref(), append, calls, mode, self.on_progress)
    }
}

fn opened(path: &Path, key: Option<&str>, password: Option<&str>) -> Result<Reader> {
    let options = match (key, password) {
        (Some(_), Some(_)) => return Err(Error::Validation("Give the file's key or its password, not both".into())),
        (Some(key), None) => OpenOptions::key(key),
        (None, Some(password)) => OpenOptions::password(password),
        (None, None) => OpenOptions::default(),
    };
    let reader = Reader::open_path_with(path, &options)?;
    // A shared file: its owner appends, and keeps every grant's limit (spec 7.9.1), the locks and the masked columns,
    // whether its owner directory and key slots stay as they are or are written again.
    let mut features: Vec<String> = reader.writer_features().to_vec();
    if reader.is_shared() {
        if reader.owner_append()?.is_none() {
            return Err(Error::Key("Only the file owner's master key can modify this file".into()));
        }
        features.retain(|feature| !["edit-limits", "file-locks", "masked-columns"].contains(&feature.as_str()));
    }
    if let Some(feature) = not_kept(&features) {
        return Err(Error::Unsupported(format!(
            "The file has the writer feature '{feature}' (spec 12), which the core does not keep when it appends"
        )));
    }
    Ok(reader)
}

fn appended(
    path: &Path,
    reader: &Reader,
    master: Option<&crate::crypto::Secret>,
    append: &Append,
    calls: &[AppendCall],
    mode: ClashMode,
    on_progress: Option<OnProgress>,
) -> Result<(Appended, usize)> {
    let table = reader.table(append.table.as_deref())?;
    let columns = grown_columns(table.columns(), &append.columns).map_err(|error| match error {
        Error::Validation(message) => Error::Validation(format!("{}: {message}", place(&table))),
        other => other,
    })?;
    let plan = Plan::new(&table, &columns, append, calls)?;
    let metadata = match &append.metadata {
        Some(_) => Some(merged_metadata(reader.metadata(), append.metadata.as_ref())?.map_or_else(|| "{}".to_owned(), |json| json.to_string())),
        None => None,
    };

    check_files(reader, append)?;

    // The calls' rows in call order (each call's rows put in the table's order); how many calls a clash lets through.
    let (incoming, taken) = plan.ordered_rows(&columns, mode)?;
    let calls = &plan.calls[..taken];

    // Which rows go: the deletes' matches — each to the first call that deletes it — and those an upsert replaces.
    let mut removed: HashSet<u64> = HashSet::new();
    let mut deleted_at: HashMap<u64, usize> = HashMap::new();
    let deletes: Vec<(usize, &Json)> = calls.iter().enumerate().filter_map(|(i, c)| c.delete.as_ref().map(|f| (i, f))).collect();
    if deletes.len() == 1 {
        let (at, filter) = deletes[0];
        let query = Query {
            filter: Some(filter.clone()),
            select: Some(vec![columns[0].name.clone()]),
            ..Query::default()
        };
        table.for_each_row_with_id(&query, |id, _| {
            deleted_at.insert(id, at);
        })?;
    } else if deletes.len() > 1 {
        // One scan for all the deletes; each row it finds goes to the first call whose filter matches it.
        let compiled: Vec<(usize, crate::filter::Filter)> = deletes
            .iter()
            .map(|(at, filter)| Ok((*at, crate::filter::Filter::compile(filter, &columns)?)))
            .collect::<Result<_>>()?;
        let any = Json::Object(vec![("or".to_owned(), Json::Array(deletes.iter().map(|(_, f)| (*f).clone()).collect()))]);
        let query = Query {
            filter: Some(any),
            ..Query::default()
        };
        table.for_each_row_with_id(&query, |id, row| {
            if let Some((at, _)) = compiled.iter().find(|(_, filter)| filter.matches(|c| &row[c])) {
                deleted_at.insert(id, *at);
            }
        })?;
    }
    removed.extend(deleted_at.keys().copied());

    let mut updated = 0;
    let upsert_calls: Vec<(usize, &CallPlan)> = calls.iter().enumerate().filter(|(_, c)| !c.upsert.is_empty()).collect();
    if !upsert_calls.is_empty() {
        // Each key goes to the first call that upserts it (a later call with the same key would have been a clash).
        let mut pending: HashMap<&Vec<KeyPart>, usize> = HashMap::new();
        for (at, call) in &upsert_calls {
            for key in &call.upsert_keys {
                pending.entry(key).or_insert(*at);
            }
        }
        let all_upsert: Vec<Vec<Value>> = upsert_calls.iter().flat_map(|(_, c)| c.upsert.iter().cloned()).collect();
        // The rows the filter finds are checked by their whole key; without a filter every row's key is.
        let query = Query {
            select: Some(plan.key_names.clone()),
            filter: candidates(&columns, &plan.keys, &all_upsert),
            ..Query::default()
        };
        let mut matched: HashSet<Vec<KeyPart>> = HashSet::new();
        table.for_each_row_with_id(&query, |id, row| {
            let key: Vec<KeyPart> = row.iter().map(KeyPart::of).collect();
            if let Some(&at) = pending.get(&key) {
                // An earlier call deleted it: this upsert adds its row anew (an insert), so it is not an update here.
                if deleted_at.get(&id).is_none_or(|deleted| *deleted >= at) {
                    removed.insert(id);
                    matched.insert(key);
                }
            }
        })?;
        updated = matched.len() as u64;
    }
    let deleted_now = removed.len() as u64 - updated;
    let deleted = if removed.is_empty() {
        None
    } else {
        let mut all: Vec<u64> = table.deleted_ids().to_vec();
        all.extend(removed.iter().copied());
        all.sort_unstable();
        all.dedup();
        Some(all)
    };
    let mut done = Appended {
        row_count: table.row_count() - removed.len() as u64 + incoming.len() as u64,
        inserted: incoming.len() as u64 - updated,
        updated,
        deleted: deleted_now,
        append_count: reader.header().append_count + 1,
        deleted_row_count: deleted.as_ref().map_or(table.deleted_ids().len(), Vec::len) as u64,
        expired_grants_removed: 0,
    };

    let mut write = WriteOptions::default();
    if let Some(codec) = append.codec {
        write.codec = codec;
    }
    if let Some(level) = append.level {
        write.level = level;
    }
    if let Some(rows) = append.chunk_rows {
        write.chunk_rows = rows;
    }
    if let Some(bytes) = append.chunk_bytes {
        write.chunk_bytes = bytes;
    }
    let (sorted_by, sort) = table.declared_order();
    // A shared file's table: its partition column and column groups as the file has them (spec 7.6.2).
    let owner = match (reader.owner_append()?, master) {
        (Some(owner), Some(master)) => {
            let mut bytes = [0u8; crate::crypto::KEY_SIZE];
            bytes.copy_from_slice(master.bytes());
            Some((owner, crate::crypto::Secret::new(bytes)))
        }
        _ => None,
    };
    let definition = WriteTable {
        name: table.name().to_owned(),
        columns,
        indexes: table.indexes(),
        sorted_by,
        sort,
        partition_by: table.definition().partition_by.clone().filter(|_| owner.is_some()),
        column_groups: if owner.is_some() { named_groups(&table) } else { Vec::new() },
        ..WriteTable::default()
    };
    let partition_segments = table.partition_segments().iter().map(|(id, segments)| (id.clone(), segments.len())).collect();
    let continued = Continued {
        table: table.number(),
        rows: table.definition().row_count,
        chunks: table.definition().chunk_count,
        segments: table.segment_count(),
        append: done.append_count,
        last_row: if table.order().is_empty() { None } else { table.last_written_row()? },
        reader: reader.clone(),
        chunk_map: if owner.is_some() { table.appended_chunk_map()? } else { None },
        owner,
        partition_segments,
        // Names, each once: a column may be given twice, and the last definition holds.
        grown: append.columns.iter().map(|column| column.name.clone()).collect(),
    };
    let end = AppendEnd {
        header: reader.header_message()?,
        deleted,
        metadata,
        modified: append
            .now
            .unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)),
        note: append.note.clone().filter(|note| !note.is_empty()),
        // The current trailer (44 bytes, spec 4.2) ends where this version does; its offset is the new `previous`.
        previous: reader.valid_end().saturating_sub(44),
    };

    // The file is changed from here: the flag first, then the new sections after its version, then the trailer.
    // Whatever fails, it is cut back to that version and its flags.
    let (valid_end, flags) = (reader.valid_end(), reader.flags());
    let mut file = fs::OpenOptions::new().read(true).write(true).open(path)?;
    let written = (|| -> Result<usize> {
        // An append that did not finish left bytes after the version: they go (spec 11.2).
        file.set_len(valid_end)?;
        write_flags(&mut file, flags | FLAG_APPENDED)?;
        file.seek(SeekFrom::Start(valid_end))?;
        let mut writer = Writer::continuing(BufWriter::new(&mut file), definition, &write, continued)?;
        if let Some(each) = on_progress {
            writer.report_to(each, None); // append writes deltas: no row total known ahead
        }
        if !append.grants.is_empty() {
            writer.regrant(&append.grants)?;
        }
        if !append.add_files.is_empty() || !append.remove_files.is_empty() {
            let added = append.add_files.iter().map(|added| &added.file.path);
            writer.continue_files(&added.chain(&append.remove_files).map(String::as_str).collect())?;
            for added in &append.add_files {
                added.store(&mut writer)?;
            }
        }
        for row in incoming {
            writer.write_row(row).map_err(|error| match error {
                Error::Validation(message) if message.contains("out of order") => Error::Validation(format!(
                    "{message}. Appended rows must sort at or after the table's last row; update the file to put them in the middle"
                )),
                other => other,
            })?;
        }
        let AppendDone { out, trailer, expired_grants } = writer.finish_append(end)?;
        out.into_inner().map_err(|error| Error::Io(error.into_error()))?;
        // The sections reach the disk before the trailer that names them, and the trailer after (spec 11.2).
        file.sync_data()?;
        file.write_all(&trailer)?;
        file.sync_data()?;
        Ok(expired_grants)
    })();
    match written {
        Ok(expired) => done.expired_grants_removed = expired as u64,
        Err(error) => {
            let _ = file
                .set_len(valid_end)
                .and_then(|()| write_flags(&mut file, flags).map_err(std::io::Error::other));
            let _ = file.sync_data();
            return Err(error);
        }
    }
    Ok((done, taken))
}

fn write_flags(file: &mut File, flags: u16) -> Result<()> {
    file.seek(SeekFrom::Start(FLAGS_OFFSET))?;
    file.write_all(&flags.to_le_bytes())?;
    Ok(())
}

fn place(table: &Table) -> String {
    if table.name().is_empty() {
        "The table".to_owned()
    } else {
        format!("Table '{}'", table.name())
    }
}

/// A filter that finds every row whose key is one of these rows' keys, and perhaps a few more: each key column in the
/// values it has among them (spec 9.2, `in`). A filter compares these types by value as a key does (a decimal by its
/// value, text exactly), so the rows it finds are those to check. `None` when a key has a null, which a filter's
/// value cannot be, a column of another type (a float, whose NaN no filter finds), or a column named as a filter's
/// `and`, `or` or `not`, which the filter would take as that.
fn candidates(columns: &[crate::value::Column], keys: &[usize], rows: &[Vec<Value>]) -> Option<Json> {
    if rows.is_empty() {
        return None;
    }
    let mut members = Vec::with_capacity(keys.len());
    for at in keys {
        let column = &columns[*at];
        if !matches!(column.column_type, Type::Int | Type::DateTime | Type::String | Type::Decimal | Type::Bool)
            || matches!(column.name.as_str(), "and" | "or" | "not")
        {
            return None;
        }
        let mut seen = HashSet::new();
        let mut values = Vec::new();
        for row in rows {
            let value = match &row[*at] {
                Value::Int(n) => Json::Number(n.to_string()),
                // As milliseconds, which a filter takes up to the last time a value may have.
                Value::DateTime(ms) if (crate::value::MIN_DATE_MS..=crate::value::MAX_DATE_MS).contains(ms) => Json::Number(ms.to_string()),
                Value::String(text) | Value::Decimal(text) => Json::String(text.clone()),
                Value::Bool(b) => Json::Bool(*b),
                _ => return None,
            };
            if seen.insert(KeyPart::of(&row[*at])) {
                values.push(value);
            }
        }
        members.push((column.name.clone(), Json::Object(vec![("in".to_owned(), Json::Array(values))])));
    }
    Some(Json::Object(members))
}

/// The columns of a table with those `given` in their place: lists and objects with new fields at the end of their
/// objects (spec 5.4), the only change an append makes to the columns. What else differs is refused. The rows of an
/// append that gives columns ([`Append::columns`]) have the values of the columns this gives.
pub fn grown_columns(columns: &[Column], given: &[Column]) -> Result<Vec<Column>> {
    let mut grown = columns.to_vec();
    for definition in given {
        let name = &definition.name;
        let refused = |why: String| Err(Error::Validation(format!("columns: {why}")));
        let Some(column) = grown.iter_mut().find(|column| column.name == *name) else {
            return refused(format!("unknown column '{name}'"));
        };
        if !matches!(column.column_type, Type::List | Type::Object) {
            return refused(format!("'{name}' is not a list or object column; only those can be given fields"));
        }
        crate::writer::check_definition(definition, name, 0)?;
        if let Some(why) = not_grown(column, definition, name) {
            return refused(why);
        }
        *column = definition.clone();
    }
    Ok(grown)
}

/// Why `grown` is not `column` with fields that may be null added at the end of its objects; `None` when it is.
fn not_grown(column: &Column, grown: &Column, path: &str) -> Option<String> {
    let (was, is) = (column.column_type, grown.column_type);
    if was != is {
        return Some(format!("'{path}': a {} cannot become a {}", was.name(), is.name()));
    }
    if column.nullable != grown.nullable {
        return Some(format!("'{path}': whether it may be null cannot change"));
    }
    if let (Some(item), Some(grown)) = (&column.item, &grown.item) {
        return not_grown(item, grown, &format!("{path}[]"));
    }
    if grown.fields.len() < column.fields.len() {
        return Some(format!("'{path}': fields cannot be removed (write the file again to change its fields)"));
    }
    let (kept, added) = grown.fields.split_at(column.fields.len());
    for (field, grown) in column.fields.iter().zip(kept) {
        if field.name != grown.name {
            return Some(format!("'{path}': fields cannot be renamed or reordered; new fields go at the end"));
        }
        if let Some(why) = not_grown(field, grown, &format!("{path}.{}", field.name)) {
            return Some(why);
        }
    }
    let required = added.iter().find(|field| !field.nullable)?;
    Some(format!(
        "'{path}.{}': a field added later must allow null (rows written before have none)",
        required.name
    ))
}

/// The files removed are stored, and the document's settings name none that goes (spec 6.8): its first page, its other
/// pages and the files it uses itself must stay, or be given anew.
fn check_files(reader: &Reader, append: &Append) -> Result<()> {
    if append.remove_files.is_empty() {
        return Ok(());
    }
    let stored = reader.files()?;
    let is_stored = |path: &str| stored.iter().any(|file| file.path == path);
    if let Some(path) = append.remove_files.iter().find(|path| !is_stored(path)) {
        return Err(Error::Validation(format!("remove_files: no file '{path}'")));
    }
    let Some(settings) = reader.package()? else { return Ok(()) };
    let added = append.add_files.iter().map(|added| added.file.path.as_str());
    let kept = stored
        .iter()
        .map(|file| file.path.as_str())
        .filter(|path| !append.remove_files.iter().any(|gone| gone == path));
    let after: HashSet<&str> = kept.chain(added).collect();
    match missing(&settings, &after) {
        Some(path) => Err(Error::Validation(format!("remove_files: the document's settings (package) name '{path}'"))),
        None => Ok(()),
    }
}

/// The first path or folder that a document's settings name and that `stored` has not.
pub(crate) fn missing<'a>(settings: &'a Json, stored: &HashSet<&str>) -> Option<&'a str> {
    let list = |name: &str| settings.get(name).and_then(Json::as_array).unwrap_or_default();
    let entry = settings.get("entry").and_then(Json::as_str);
    let pages = list("pages").iter().filter_map(|page| page.get("path").and_then(Json::as_str));
    let files = list("files").iter().filter_map(Json::as_str);
    entry.into_iter().chain(pages).chain(files).find(|path| match path.ends_with('/') {
        true => !stored.iter().any(|file| file.starts_with(path)),
        false => !stored.contains(path),
    })
}

/// One call's rows to add, checked and deduped before the file is touched.
struct CallPlan {
    insert: Vec<Vec<Value>>,
    /// The upserted rows kept (the last of each key in this call), in the order of those last rows.
    upsert: Vec<Vec<Value>>,
    /// Their keys, in step with `upsert`.
    upsert_keys: Vec<Vec<KeyPart>>,
    delete: Option<Json>,
}

/// The kind of a call, for a clash message: a call made through a transaction or group writer is one of the three.
fn kind_of(call: &CallPlan) -> &'static str {
    if call.delete.is_some() {
        "delete"
    } else if !call.upsert.is_empty() {
        "upsert"
    } else {
        "insert"
    }
}

/// The batch to add, checked before the file is touched: every call's rows validated and its upsert deduped.
struct Plan {
    calls: Vec<CallPlan>,
    /// The positions of the key columns, in `key_names` order.
    keys: Vec<usize>,
    key_names: Vec<String>,
    /// The columns of the sort order, each with how it compares.
    sort: Vec<(usize, Comparison)>,
    /// The table has masked columns (spec 7.6.8): the writer changes rows as it stores them, so any delete after a
    /// call that adds rows is a clash.
    masked: bool,
}

impl Plan {
    /// `columns`: the table's, with the fields the append gives them. The rows come from `calls`; `append` carries
    /// the options (key columns and the rest) that apply to the whole batch.
    fn new(table: &Table, columns: &[Column], append: &Append, calls: &[AppendCall]) -> Result<Plan> {
        let place = place(table);
        let invalid = |message: String| Error::Validation(format!("{place}: {message}"));
        if calls.iter().any(|call| !call.upsert.is_empty()) && append.key_columns.is_empty() {
            return Err(invalid("upsert needs key_columns, the columns that identify a row".into()));
        }
        let mut keys = Vec::with_capacity(append.key_columns.len());
        for name in &append.key_columns {
            let at = columns
                .iter()
                .position(|column| column.name == *name)
                .ok_or_else(|| invalid(format!("key_columns: unknown column '{name}'")))?;
            if matches!(columns[at].column_type, Type::Binary | Type::Json | Type::List | Type::Object) {
                return Err(invalid(format!(
                    "key_columns: a {} column does not identify a row in the core",
                    columns[at].column_type.name()
                )));
            }
            keys.push(at);
        }
        crate::update::keys_are_in_one_column(table, &append.key_columns, |_| false).map_err(|error| match error {
            Error::Validation(message) => invalid(message),
            other => other,
        })?;
        for call in calls {
            for row in call.insert.iter().chain(&call.upsert) {
                if row.len() != columns.len() {
                    return Err(invalid(format!("a row has {} values and the table {} columns", row.len(), columns.len())));
                }
                for (column, value) in columns.iter().zip(row) {
                    check(column, value).map_err(|error| match error {
                        Error::Validation(message) => invalid(message),
                        other => other,
                    })?;
                }
            }
        }
        let key_of = |row: &[Value]| keys.iter().map(|at| KeyPart::of(&row[*at])).collect::<Vec<KeyPart>>();
        // Of several upserted rows with one key in one call, the last is kept, at the place of that last row.
        let plans = calls
            .iter()
            .map(|call| {
                let (upsert, upsert_keys) = last_row_per_key(&call.upsert, &key_of);
                CallPlan {
                    insert: call.insert.clone(),
                    upsert,
                    upsert_keys,
                    delete: call.delete.clone(),
                }
            })
            .collect();
        Ok(Plan {
            calls: plans,
            keys,
            key_names: append.key_columns.clone(),
            sort: table.order_columns()?,
            masked: !table.masked()?.is_empty(),
        })
    }

    fn key_of(&self, row: &[Value]) -> Vec<KeyPart> {
        self.keys.iter().map(|at| KeyPart::of(&row[*at])).collect()
    }

    /// The order of two rows in the table's sort (nulls first), used to put a call's rows in order and to find a call
    /// whose rows sort before an earlier call's.
    fn compare_rows(&self, a: &[Value], b: &[Value]) -> Ordering {
        self.sort
            .iter()
            .map(|(at, comparison)| comparison.compare(&a[*at], &b[*at]))
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    }

    /// The calls' rows in the order they are written: call order, each call's rows put in the table's order when it
    /// has one (a stable sort, as a single [`append`] does). One append then leaves the file as the calls run one
    /// after another would, unless a call would see a row an earlier call adds — a clash (see [`ClashMode`]). Returns
    /// the rows and how many calls were taken (all of them unless `Split` stopped at a clash).
    fn ordered_rows(&self, columns: &[Column], mode: ClashMode) -> Result<(Vec<Vec<Value>>, usize)> {
        let last_delete = self.calls.iter().rposition(|call| call.delete.is_some());
        let last_upsert = self.calls.iter().rposition(|call| !call.upsert.is_empty());
        // The key of a row an earlier call adds -> that call (kept only while a later call upserts).
        let mut added_keys: HashMap<Vec<KeyPart>, usize> = HashMap::new();
        // The rows earlier calls add, with their call (kept only while a later call deletes).
        let mut added_values: Vec<(Vec<Value>, usize)> = Vec::new();
        // In a sorted table, the largest-ordered row so far, and its call.
        let mut last: Option<(Vec<Value>, usize)> = None;
        let mut rows: Vec<Vec<Value>> = Vec::new();
        for (i, call) in self.calls.iter().enumerate() {
            if let Some(delete) = &call.delete {
                if !added_values.is_empty() {
                    // In a table with masked columns the writer changes rows as it stores them (spec 7.6.8): a delete
                    // may match a stored row where it does not match the row the call gave, so any added row may match.
                    if self.masked {
                        return self.clash(mode, rows, i, added_values[0].1, "may match a row that");
                    }
                    let filter = crate::filter::Filter::compile(delete, columns)?;
                    if let Some(hit) = added_values.iter().find(|(values, _)| filter.matches(|c| &values[c])) {
                        return self.clash(mode, rows, i, hit.1, "matches a row that");
                    }
                }
            }
            // An upsert with the key of a row an earlier call adds, by insert or by upsert (an empty key included).
            if !call.upsert.is_empty() && !added_keys.is_empty() {
                for key in &call.upsert_keys {
                    if let Some(&earlier) = added_keys.get(key) {
                        return self.clash(mode, rows, i, earlier, "has the key of a row that");
                    }
                }
            }
            let mut added: Vec<Vec<Value>> = call.insert.iter().chain(&call.upsert).cloned().collect();
            if !self.sort.is_empty() && !added.is_empty() {
                added.sort_by(|a, b| self.compare_rows(a, b));
                if let Some((row, at)) = &last {
                    if self.compare_rows(&added[0], row) == Ordering::Less {
                        return self.clash(mode, rows, i, *at, "has rows that sort before those");
                    }
                }
                last = Some((added.last().unwrap().clone(), i));
            }
            rows.extend(added.iter().cloned());
            if last_upsert.is_some_and(|lu| i < lu) {
                for row in &added {
                    added_keys.insert(self.key_of(row), i);
                }
            }
            if last_delete.is_some_and(|ld| i < ld) {
                for row in added {
                    added_values.push((row, i));
                }
            }
        }
        Ok((rows, self.calls.len()))
    }

    /// A clash at call `at`, which would see a row call `earlier` adds: refused with [`ClashMode::Throw`], or the
    /// calls taken so far (before `at`) with [`ClashMode::Split`].
    fn clash(&self, mode: ClashMode, rows: Vec<Vec<Value>>, at: usize, earlier: usize, what: &str) -> Result<(Vec<Vec<Value>>, usize)> {
        match mode {
            ClashMode::Split => Ok((rows, at)),
            ClashMode::Throw => Err(Error::Validation(format!(
                "In this transaction, call {} ({}) {what} call {} ({}) adds: one append would not see those rows \
                 as the calls run one after another do. Commit the calls separately",
                at + 1,
                kind_of(&self.calls[at]),
                earlier + 1,
                kind_of(&self.calls[earlier]),
            ))),
        }
    }
}

/// In one call the last row for a key wins, as if the rows were upserted one after another: a key's earlier rows are
/// left out, and the rows kept are in the order of their last rows. Returns the rows kept and their keys, each key
/// worked out once.
fn last_row_per_key(rows: &[Vec<Value>], key_of: &impl Fn(&[Value]) -> Vec<KeyPart>) -> (Vec<Vec<Value>>, Vec<Vec<KeyPart>>) {
    let keys: Vec<Vec<KeyPart>> = rows.iter().map(|row| key_of(row)).collect();
    let mut last: HashMap<&Vec<KeyPart>, usize> = HashMap::with_capacity(keys.len());
    for (i, key) in keys.iter().enumerate() {
        last.insert(key, i);
    }
    if last.len() == rows.len() {
        return (rows.to_vec(), keys);
    }
    let mut kept_rows = Vec::with_capacity(last.len());
    let mut kept_keys = Vec::with_capacity(last.len());
    for (i, key) in keys.iter().enumerate() {
        if last.get(key) == Some(&i) {
            kept_rows.push(rows[i].clone());
            kept_keys.push(key.clone());
        }
    }
    (kept_rows, kept_keys)
}

/// The file `<path>.lock`, held while one writer changes the file (spec 11.2): another finds it there and stops.
/// Removed when dropped.
pub(crate) struct WriterLock {
    path: PathBuf,
}

impl WriterLock {
    pub(crate) fn take(path: &Path) -> Result<WriterLock> {
        let mut name = path.as_os_str().to_os_string();
        name.push(".lock");
        let lock = PathBuf::from(name);
        match fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(_) => Ok(WriterLock { path: lock }),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!(
                    "Another writer is changing {} (lock file {} exists; delete it if no writer is running)",
                    path.display(),
                    lock.display()
                ),
            ))),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::raw_fields;

    fn test_column(name: &str, column_type: Type) -> Column {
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

    /// Builds a [`Plan`] from raw calls (no file), to test [`Plan::ordered_rows`] clash detection directly.
    fn plan_of(calls: Vec<CallPlan>, masked: bool) -> Plan {
        Plan {
            calls,
            keys: vec![0],
            key_names: vec!["id".into()],
            sort: Vec::new(),
            masked,
        }
    }

    fn insert_only(rows: Vec<Vec<Value>>) -> CallPlan {
        CallPlan {
            insert: rows,
            upsert: Vec::new(),
            upsert_keys: Vec::new(),
            delete: None,
        }
    }

    fn delete_only(filter: &str) -> CallPlan {
        CallPlan {
            insert: Vec::new(),
            upsert: Vec::new(),
            upsert_keys: Vec::new(),
            delete: Some(Json::parse(filter).unwrap()),
        }
    }

    /// In a table with masked columns the writer changes rows as it stores them (spec 7.6.8), so any delete after a
    /// call that adds rows is a clash — refused with [`ClashMode::Throw`], split (taken = 1) with [`ClashMode::Split`].
    /// This mirrors the JavaScript and .NET "masked columns" transaction test; it is a unit test because a masked
    /// file's positional rows carry the generated unmasked column.
    #[test]
    fn a_delete_after_an_adding_call_in_a_masked_table_is_a_clash() {
        let columns = vec![test_column("id", Type::Int), test_column("v", Type::String)];
        let calls = || vec![insert_only(vec![vec![Value::Int(10), Value::String("x".into())]]), delete_only(r#"{"id": 0}"#)];
        // Masked: a clash whatever the delete's filter (it may match a stored row it does not match as given).
        let throw = plan_of(calls(), true).ordered_rows(&columns, ClashMode::Throw);
        match throw {
            Err(Error::Validation(message)) => assert!(message.contains("call 2 (delete) may match a row that call 1 (insert) adds"), "got: {message}"),
            other => panic!("expected a masked clash, got {other:?}"),
        }
        let (rows, taken) = plan_of(calls(), true).ordered_rows(&columns, ClashMode::Split).unwrap();
        assert_eq!(taken, 1, "split stops before the delete");
        assert_eq!(rows, vec![vec![Value::Int(10), Value::String("x".into())]]);

        // Not masked: the same filter does not match the added row (id 10, not 0), so it is not a clash.
        let (_, taken) = plan_of(calls(), false).ordered_rows(&columns, ClashMode::Split).unwrap();
        assert_eq!(taken, 2, "a delete that matches no added row is not a clash");
        // Not masked, but the filter now matches the added row: a clash, reported as a match.
        let matching = vec![insert_only(vec![vec![Value::Int(10), Value::String("x".into())]]), delete_only(r#"{"id": 10}"#)];
        match plan_of(matching, false).ordered_rows(&columns, ClashMode::Throw) {
            Err(Error::Validation(message)) => assert!(message.contains("call 2 (delete) matches a row that call 1 (insert) adds"), "got: {message}"),
            other => panic!("expected a delete-match clash, got {other:?}"),
        }
    }

    /// The header lists the partitions an append adds, up to 64 of them and in the order of their ids; those that would
    /// go above that are in a delta, with the whole append's segments (spec 6.3, 11.2).
    #[test]
    fn added_partitions_are_in_the_header_up_to_64_and_then_in_a_delta() {
        let column = |name: &str| Column {
            name: name.into(),
            column_type: Type::Int,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let keys = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/keys.json")).unwrap();
        let keys = Json::parse(&keys).unwrap();
        let key = keys.get("key").and_then(Json::as_str).unwrap().to_owned();
        let options = WriteOptions {
            key: Some(key.clone()),
            access: Some(crate::Access {
                partition_by: Some("region".into()),
                ..crate::Access::default()
            }),
            ..WriteOptions::default()
        };
        let rows = |numbers: std::ops::RangeInclusive<i64>| numbers.map(|n| vec![Value::Int(n), Value::Int(n)]).collect::<Vec<_>>();
        let path = std::env::temp_dir().join(format!("jazmin-header-partitions-{}.jzm", std::process::id()));
        let mut writer = Writer::new(Vec::new(), vec![column("id"), column("region")], &options).unwrap();
        for row in rows(1..=50) {
            writer.write_row(row).unwrap();
        }
        fs::write(&path, writer.finish().unwrap()).unwrap();
        for (added, listed, deltas) in [(51..=63, 63, 0), (64..=64, 64, 0), (1..=3, 64, 0), (65..=65, 64, 1), (4..=4, 64, 2)] {
            let given = Append {
                insert: rows(added.clone()),
                key: Some(key.clone()),
                ..Append::default()
            };
            append(&path, &given).unwrap();
            let reader = Reader::open_path_with(&path, &crate::OpenOptions::key(key.clone())).unwrap();
            let header = reader.header();
            let ids: Vec<&Vec<u8>> = header.tables[0].partitions.iter().map(|partition| &partition.id).collect();
            assert_eq!((ids.len(), header.deltas.len()), (listed, deltas), "{added:?}");
            assert!(ids.is_sorted(), "{added:?}");
        }
        fs::remove_file(&path).unwrap();
    }

    /// `on_progress` follows an append (Stage::Write per chunk, `done` not going backwards), and an error it gives
    /// stops the append and leaves the file as it was (spec 11.2).
    #[test]
    fn on_progress_follows_an_append_and_can_stop_it() {
        let column = |name: &str| Column {
            name: name.into(),
            column_type: Type::Int,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let path = std::env::temp_dir().join(format!("jazmin-append-progress-{}.jzm", std::process::id()));
        let mut writer = Writer::new(Vec::new(), vec![column("id")], &WriteOptions::default()).unwrap();
        for n in 0..10 {
            writer.write_row(vec![Value::Int(n)]).unwrap();
        }
        fs::write(&path, writer.finish().unwrap()).unwrap();
        let count = |path: &Path| {
            Reader::open_path_with(path, &crate::OpenOptions::default())
                .unwrap()
                .table(None)
                .unwrap()
                .row_count()
        };

        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, u64)>::new()));
        let heard = seen.clone();
        let given = Append {
            insert: (10..200).map(|n| vec![Value::Int(n)]).collect(),
            chunk_rows: Some(16),
            ..Append::default()
        };
        Appending::open(&path, None, None)
            .unwrap()
            .on_progress(move |progress| {
                heard.lock().unwrap().push((progress.stage.name().to_owned(), progress.done));
                Ok(())
            })
            .apply(&given)
            .unwrap();
        let seen = seen.lock().unwrap();
        let writes: Vec<u64> = seen.iter().filter(|(stage, _)| stage == "write").map(|(_, done)| *done).collect();
        assert!(!writes.is_empty(), "a write stage was reported: {seen:?}");
        assert!(writes.windows(2).all(|pair| pair[1] >= pair[0]), "done does not go back: {writes:?}");
        assert_eq!(count(&path), 200);

        // An error from the callback stops the append; the file keeps its 200 rows.
        let more = Append {
            insert: (200..400).map(|n| vec![Value::Int(n)]).collect(),
            chunk_rows: Some(16),
            ..Append::default()
        };
        let stopped = Appending::open(&path, None, None)
            .unwrap()
            .on_progress(|_| Err(Error::Validation("stop".into())))
            .apply(&more);
        assert!(stopped.is_err());
        assert_eq!(count(&path), 200);
        fs::remove_file(&path).unwrap();
    }

    /// The settings' first page, pages, own files and own folders must all be there (spec 6.8).
    #[test]
    fn what_the_settings_name_must_stay() {
        let settings =
            Json::parse(r#"{"entry": "a.html", "pages": [{"path": "a.html", "title": "A"}, {"path": "b.html", "title": "B"}], "files": ["app.js", "img/"]}"#)
                .unwrap();
        let all = ["a.html", "b.html", "app.js", "img/1.png", "other.txt"];
        let without = |gone: &str| all.into_iter().filter(|path| *path != gone).collect::<HashSet<&str>>();
        for (gone, named) in [
            ("other.txt", None),
            ("a.html", Some("a.html")),
            ("b.html", Some("b.html")),
            ("app.js", Some("app.js")),
            ("img/1.png", Some("img/")),
        ] {
            assert_eq!(missing(&settings, &without(gone)), named, "{gone} goes");
        }
        assert_eq!(missing(&Json::parse("{}").unwrap(), &HashSet::new()), None);
    }

    /// What each file group's directory says of a file stays: its own actions, and the page only its keys know of. The
    /// header has one member for the files, and each directory each content once.
    #[test]
    fn each_group_is_told_of_the_files_what_it_was_told() {
        let keys = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/keys.json")).unwrap();
        let key = Json::parse(&keys).unwrap().get("key").and_then(Json::as_str).unwrap().to_owned();
        let path = std::env::temp_dir().join(format!("jazmin-append-groups-{}.jzm", std::process::id()));
        fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/updates/js-document-access.jzm"),
            &path,
        )
        .unwrap();
        let told = || {
            let reader = Reader::open_path_with(&path, &crate::OpenOptions::key(key.clone())).unwrap();
            let owner = reader.owner_append().unwrap().unwrap();
            let mut told = Vec::new();
            for file in reader.kept_files(owner.directory.as_ref()).unwrap().files {
                for group in file.groups {
                    let actions = Json::Object(group.actions).to_string();
                    told.push((file.path.clone(), group.group, actions, group.page.map(|page| page.to_string())));
                }
            }
            told.sort();
            told
        };
        let before = told();
        assert!(before.iter().any(|(path, _, _, page)| path == "board.html" && page.is_some()));
        let given = Append {
            add_files: vec![AddFile {
                file: StoreFile {
                    path: "zz.txt".into(),
                    ..StoreFile::default()
                },
                content: FileContent::Bytes(b"new".to_vec()),
            }],
            key: Some(key.clone()),
            ..Append::default()
        };
        append(&path, &given).unwrap();
        let mut after = told();
        assert_eq!(after.pop().map(|(path, ..)| path).as_deref(), Some("zz.txt"));
        assert_eq!(after, before);
        let reader = Reader::open_path_with(&path, &crate::OpenOptions::key(key.clone())).unwrap();
        let header = reader.header_message().unwrap();
        let numbers: Vec<u64> = raw_fields(&header).unwrap().iter().map(|field| field.number).collect();
        assert_eq!(numbers.iter().filter(|number| **number == 9).count(), 1);
        fs::remove_file(&path).unwrap();
    }

    /// Grants given may take the last limit away, or bring the first (spec 7.9.1): the writer feature and the name of the
    /// document's edit settings go with them, each once, also when the append writes the files' directories.
    #[test]
    fn the_header_says_whether_grants_have_limits() {
        let keys = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/keys.json")).unwrap();
        let keys = Json::parse(&keys).unwrap();
        let key = |name: &str| keys.get(name).and_then(Json::as_str).unwrap().to_owned();
        let path = std::env::temp_dir().join(format!("jazmin-append-limits-{}.jzm", std::process::id()));
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/edit-limits/js-edit-limits.jzm");
        fs::copy(source, &path).unwrap();
        let open = || Reader::open_path_with(&path, &crate::OpenOptions::key(key("key"))).unwrap();
        let before = open().package().unwrap();
        let none = || Some(crate::EditLimit::default());
        let read_only = || {
            Some(crate::EditLimit {
                columns: Some(Vec::new()),
                add: Some(false),
                delete: Some(false),
            })
        };
        let all = [("sally", none()), ("carol", none())];
        for (n, (limits, limited)) in [
            (&all[..], false),
            (&[("sally", read_only())], true),
            (&[("sally", none())], false),
            (&[("carol", read_only())], true),
        ]
        .into_iter()
        .enumerate()
        {
            let grants = limits.iter().map(|(name, edit)| Grant {
                key: key(name),
                edit: edit.clone(),
                ..Grant::default()
            });
            let added = AddFile {
                file: StoreFile {
                    path: format!("{n}.txt"),
                    ..StoreFile::default()
                },
                content: FileContent::Bytes(b"x".to_vec()),
            };
            let given = Append {
                grants: grants.collect(),
                add_files: if n >= 2 { vec![added] } else { Vec::new() },
                key: Some(key("key")),
                ..Append::default()
            };
            append(&path, &given).unwrap();
            let reader = open();
            reader.verify().unwrap();
            assert_eq!(reader.writer_features().len(), usize::from(limited), "{n}");
            assert_eq!(reader.has_edit_limits().unwrap(), limited, "{n}");
            assert_eq!(reader.package().unwrap(), before, "{n}");
            let text = &reader.header().files.as_ref().unwrap().package;
            assert_eq!((text.contains("\"editByKey\""), text.contains("\"edit\"")), (limited, !limited), "{n}: {text}");
            let header = reader.header_message().unwrap();
            let files = raw_fields(&header).unwrap().iter().filter(|field| field.number == 9).count();
            assert_eq!(files, 1, "{n}");
        }
        fs::remove_file(&path).unwrap();
    }

    /// A content's id is never used again (spec 6.8), also when its file was removed: the sections of its blocks, which
    /// the file still holds, are named after it.
    #[test]
    fn the_id_of_a_removed_content_is_not_used_again() {
        let keys = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/keys.json")).unwrap();
        let key = Json::parse(&keys).unwrap().get("key").and_then(Json::as_str).unwrap().to_owned();
        for name in ["js-files-key.jzm", "js-files-access.jzm"] {
            let path = std::env::temp_dir().join(format!("jazmin-content-ids-{}-{name}", std::process::id()));
            fs::copy(format!("{}/../../spec/fixtures/{name}", env!("CARGO_MANIFEST_DIR")), &path).unwrap();
            let open = || Reader::open_path_with(&path, &crate::OpenOptions::key(key.clone())).unwrap();
            let first = open().header().files.as_ref().unwrap().next_content;
            assert!(first > 0);
            for n in 0..3 {
                let added = AddFile {
                    file: StoreFile {
                        path: format!("{n}.txt"),
                        ..StoreFile::default()
                    },
                    content: FileContent::Bytes(format!("file {n}").into_bytes()),
                };
                // Removed by an append of its own: the next one finds no trace of it but the header's next id.
                if n > 0 {
                    let given = Append {
                        remove_files: vec![format!("{}.txt", n - 1)],
                        key: Some(key.clone()),
                        ..Append::default()
                    };
                    append(&path, &given).unwrap();
                }
                let given = Append {
                    add_files: vec![added],
                    key: Some(key.clone()),
                    ..Append::default()
                };
                append(&path, &given).unwrap();
                let reader = open();
                assert_eq!(reader.stored_content(&format!("{n}.txt")).unwrap().0.id, first + n, "{name}");
                assert_eq!(reader.header().files.as_ref().unwrap().next_content, first + n + 1, "{name}");
            }
            fs::remove_file(&path).unwrap();
        }
    }

    /// The new definitions of a restricted column group are in a section of its own (spec 7.6.5): the header, which every
    /// key opens, has their place and count and nothing of their names.
    #[test]
    fn the_header_does_not_name_the_new_fields_of_a_restricted_group() {
        let column = |name: &str, column_type: Type, fields: Vec<Column>| Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields,
        };
        let head = |names: &[&str]| column("head", Type::Object, names.iter().map(|name| column(name, Type::String, Vec::new())).collect());
        let keys = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/keys.json")).unwrap();
        let keys = Json::parse(&keys).unwrap();
        let key = keys.get("key").and_then(Json::as_str).unwrap().to_owned();
        let options = WriteOptions {
            key: Some(key.clone()),
            access: Some(crate::Access {
                column_groups: vec![crate::ColumnGroup {
                    name: "pii".into(),
                    columns: vec!["head".into()],
                }],
                ..crate::Access::default()
            }),
            ..WriteOptions::default()
        };
        let path = std::env::temp_dir().join(format!("jazmin-header-fields-{}.jzm", std::process::id()));
        let writer = Writer::new(Vec::new(), vec![column("id", Type::Int, Vec::new()), head(&["city"])], &options).unwrap();
        fs::write(&path, writer.finish().unwrap()).unwrap();
        let given = Append {
            columns: vec![head(&["city", "passport"])],
            key: Some(key.clone()),
            ..Append::default()
        };
        append(&path, &given).unwrap();
        let reader = Reader::open_path_with(&path, &crate::OpenOptions::key(key)).unwrap();
        assert_eq!(reader.table(None).unwrap().columns()[1].fields.len(), 2);
        let header = reader.header_message().unwrap();
        for name in ["head", "city", "passport"] {
            assert!(!header.windows(name.len()).any(|bytes| bytes == name.as_bytes()), "{name}");
        }
        let fields = raw_fields(&header).unwrap();
        let table = raw_fields(fields.iter().find(|field| field.number == 7).unwrap().payload.unwrap()).unwrap();
        let groups = table
            .iter()
            .filter(|field| field.number == 3)
            .map(|field| raw_fields(field.payload.unwrap()).unwrap());
        let numbers: Vec<Vec<u64>> = groups.map(|group| group.iter().map(|field| field.number).collect()).collect();
        assert_eq!(numbers, [vec![1, 2], vec![1, 3, 4]], "the old section is not named any more");
        fs::remove_file(&path).unwrap();
    }

    /// The filter that narrows an upsert's reading looks for each key column's values; a key it cannot write (a null,
    /// a float, a column named as a filter's operator) leaves it out, and every row is read.
    #[test]
    fn the_upsert_filter_names_each_key_value_once_or_is_left_out() {
        let column = |name: &str, column_type: Type| Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let columns = vec![
            column("id", Type::Int),
            column("or", Type::String),
            column("score", Type::Float),
            column("code", Type::String),
        ];
        let rows = vec![
            vec![Value::Int(1), Value::String("a".into()), Value::Float(1.0), Value::String("x".into())],
            vec![Value::Int(2), Value::String("b".into()), Value::Float(2.0), Value::String("x".into())],
        ];
        let filter = candidates(&columns, &[0, 3], &rows).unwrap();
        assert_eq!(filter.to_string(), r#"{"id":{"in":[1,2]},"code":{"in":["x"]}}"#);
        assert!(candidates(&columns, &[0, 1], &rows).is_none());
        assert!(candidates(&columns, &[2], &rows).is_none());
        let mut with_null = rows.clone();
        with_null[1][3] = Value::Null;
        assert!(candidates(&columns, &[3], &with_null).is_none());
        assert!(candidates(&columns, &[0], &[]).is_none());
    }

    /// The table's counts and deleted rows are replaced, not given twice: a reader takes the last of a field given
    /// twice, so only the header shows it.
    #[test]
    fn the_header_gives_each_count_once() {
        let path = std::env::temp_dir().join(format!("jazmin-append-unit-{}.jzm", std::process::id()));
        let columns = vec![Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }];
        let mut writer = Writer::new(File::create(&path).unwrap(), columns, &WriteOptions::default()).unwrap();
        for id in 0..10 {
            writer.write_row(vec![Value::Int(id)]).unwrap();
        }
        writer.finish().unwrap();
        for (first, last) in [(10, 12), (12, 14)] {
            let given = Append {
                insert: (first..last).map(|id| vec![Value::Int(id)]).collect(),
                delete: Json::parse(&format!(r#"{{"id": {}}}"#, first - 9)),
                ..Append::default()
            };
            append(&path, &given).unwrap();
        }
        let reader = Reader::open_path(&path).unwrap();
        let header = reader.header_message().unwrap();
        let fields = raw_fields(&header).unwrap();
        let count = |fields: &[crate::proto::RawField], number| fields.iter().filter(|field| field.number == number).count();
        assert_eq!([4, 5].map(|number| count(&fields, number)), [1, 1], "modified and append_count");
        let table = fields.iter().find(|field| field.number == 7).and_then(|field| field.payload).unwrap();
        let table = raw_fields(table).unwrap();
        assert_eq!(
            [6, 7, 8, 12].map(|number| count(&table, number)),
            [1, 1, 1, 1],
            "row, deleted and chunk counts, deleted rows"
        );
        assert_eq!(count(&table, 9), 1, "one partition");
        let ids: Vec<i64> = reader
            .table(None)
            .unwrap()
            .rows(&Query::default())
            .unwrap()
            .rows
            .iter()
            .map(|row| match row[0] {
                Value::Int(id) => id,
                _ => panic!(),
            })
            .collect();
        assert_eq!(ids, [0, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
        drop(reader);
        let _ = fs::remove_file(&path);
    }

    /// The owner's chunk map of a shared file (spec 7.6.5) covers the table after the core's appends, as it did
    /// before: the full section kept, the chunks appended since in a section of the last append.
    #[test]
    fn a_shared_files_chunk_map_goes_on_covering_the_table() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures");
        let keys = Json::parse(&fs::read_to_string(fixtures.join("keys.json")).unwrap()).unwrap();
        let key = keys.get("key").and_then(Json::as_str).unwrap().to_owned();
        for name in ["js-appended-access.jzm", "dotnet-appended-access.jzm", "js-access.jzm"] {
            let path = std::env::temp_dir().join(format!("jazmin-append-map-{}-{name}", std::process::id()));
            fs::copy(fixtures.join(name), &path).unwrap();
            let options = OpenOptions {
                access_state: crate::AccessState::Off,
                ..OpenOptions::key(key.clone())
            };
            let chunks = |path: &Path| {
                let reader = Reader::open_path_with(path, &options).unwrap();
                let table = reader.table(None).unwrap();
                let covered = table.chunk_map().unwrap().is_some();
                (
                    covered,
                    table.definition().chunk_count,
                    table.appended_chunk_map().unwrap().map(|map| map.row_counts.len()),
                )
            };
            let (covered, before, appended) = chunks(&path);
            assert!(covered, "{name}");
            // What an access key reads of the header: the indexes are the owner's, in the owner catalog.
            let bob = OpenOptions {
                access_state: crate::AccessState::Off,
                ..OpenOptions::key(keys.get("bob").and_then(Json::as_str).unwrap().to_owned())
            };
            let row = Reader::open_path_with(&path, &options).unwrap().table(None).unwrap().get(100).unwrap();
            for round in 1..=2 {
                append(
                    &path,
                    &Append {
                        insert: vec![row.clone(); 70],
                        chunk_rows: Some(64),
                        key: Some(key.clone()),
                        ..Append::default()
                    },
                )
                .unwrap();
                let (covered, after, now) = chunks(&path);
                assert!(covered, "{name} {round}");
                assert_eq!(after, before + 2 * round, "{name} {round}");
                assert_eq!(now, Some(appended.unwrap() + 2 * round as usize), "{name} {round}");
                // The table's entry in the new owner catalog gives each of its map's sections once.
                let owner = Reader::open_path_with(&path, &options).unwrap().owner_append().unwrap().unwrap();
                let entries = crate::proto::raw_fields(owner.catalog.as_deref().unwrap()).unwrap();
                let entry = entries.iter().find(|field| field.number == 1).and_then(|field| field.payload).unwrap();
                for number in [3, 4, 5] {
                    let count = crate::proto::raw_fields(entry).unwrap().iter().filter(|field| field.number == number).count();
                    assert_eq!(count, 1, "{name} {round}: field {number}");
                }
                let reader = Reader::open_path_with(&path, &bob).unwrap();
                assert!(reader.header().tables.iter().all(|table| table.indexes.is_empty()), "{name} {round}");
            }
            let _ = fs::remove_file(&path);
        }
    }
}
