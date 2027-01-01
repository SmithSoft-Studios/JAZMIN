//! Updating a file (spec 11.1): its rows and metadata changed, written as a complete new version to a file beside it,
//! which then takes its place. Readers see the old version or the new one, never a mix. A table's changes are made as
//! the JavaScript and .NET libraries make them, so the three give the same rows in the same order.

use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use crate::access;
use crate::append::{grown_columns, missing, AddFile, WriterLock};
use crate::changes::{edit_of, read_limit};
use crate::crypto::{Secret, KEY_SIZE};
use crate::error::{Error, Result};
use crate::files::KeptFiles;
use crate::filter::Filter;
use crate::json::Json;
use crate::keys::{self, AnyKey};
use crate::links::{read_links, Link, LINKS_KEY};
use crate::mask_plan::{replaces, MaskPlan, Regrouping};
use crate::masks::Mask;
use crate::order::{Comparison, SortKey};
use crate::reader::{Index, OpenOptions, Query, Reader, Table};
use crate::replace::Beside;
use crate::shape::{ordered, KeyPart};
use crate::sort_rows::RowSorter;
use crate::source::FileSource;
use crate::table_plan::TablePlan;
use crate::value::{Column, Type, Value};
use crate::writer::{
    kept_locks, order_of, package_json, Access, Carried, Codec, ColumnGroup, EditLimit, EditSettings, FileLock, Grant, Granted, OnProgress, Package, Progress,
    SaveShape, WriteOptions, WriteTable, Writer,
};

/// The rows of a sorted table whose sort columns `set` changes are held while the table is copied, to be written at
/// their new place: at most this many (the JavaScript library's sort budget). With more, the whole table is sorted.
const MOVED_ROWS: u64 = 25_000;

/// The writer features the core keeps when it rewrites a file (spec 12): the reader features it writes itself.
const KEPT_FEATURES: [&str; 2] = ["index-deltas", "nested-columns"];

/// One table's changes. Rows are lists of values in the order of the table's columns.
#[derive(Debug, Clone, Default)]
pub struct TableChanges {
    /// Rows added after the table's rows, or in a sorted table at their place in its order.
    pub insert: Vec<Vec<Value>>,
    /// Rows that replace the row with the same values in `key_columns`, at that row's place (in a sorted table, at
    /// their place in its order), or are added when there is none. Of several with one key, the last is kept;
    /// rows of the file with a key already replaced are deleted.
    pub upsert: Vec<Vec<Value>>,
    /// The columns whose values identify a row for `upsert`.
    pub key_columns: Vec<String>,
    /// The rows to delete: a filter (spec 9).
    pub delete: Option<Json>,
    /// Columns set to a value in the rows `set_where` matches.
    pub set: Vec<(String, Value)>,
    /// The rows `set` changes: a filter (spec 9); an empty object for every row. Given with `set`.
    pub set_where: Option<Json>,
    /// The indexes a column has afterwards (spec 8): its name and `sorted`, `trigram`, both, or none. Columns not named
    /// keep theirs. The first column of the sort order has no sorted index: the order finds its values (spec 6.7).
    pub indexes: Vec<(String, Vec<String>)>,
    /// A new order for the table (spec 6.7), which every row is put in; an empty one for none, and `None` to keep the
    /// table's. Rows equal in it keep the order they have. Up to 25,000 rows (fewer, when they are large) are sorted in
    /// memory; more go through temporary files in the system's folder for them, each encrypted with a key made for it and
    /// never kept. The first column of the old order gets a sorted index, as the order no longer finds its values, unless
    /// `indexes` names it.
    pub sorted_by: Option<Vec<SortKey>>,
    /// Lists and objects of the table given new fields (spec 5.4): the whole definition of each, as it is and with the
    /// new fields at the end of its objects, which must allow null. The rows given, and the values `set`, have them; the
    /// rows of the file get null in them. No other change to the columns is made.
    pub columns: Vec<Column>,
    /// In a file shared with access keys: columns masked from now on (spec 7.6.8), or masked anew in place of the mask they
    /// have, each under a lock of the file or of [`Update::locks`]. Every grant that had the column gets it masked. The rows
    /// given have the table's columns as the file has them; filters and the other changes name the columns without
    /// those made from a mask that goes (`<column>_shown`, `<column>_unmasked`).
    pub masks: Vec<Mask>,
    /// Columns whose mask is taken away: the keys that had them masked read them.
    pub unmask: Vec<String>,
}

/// Gives the rows of the table of [`Update::add_tables`] at a place in that list, each with a call of the function it is
/// given.
pub type RowsOf<'a> = dyn FnMut(usize, &mut AddRow) -> Result<()> + 'a;

/// Takes the next row of a table being added.
pub type AddRow<'a> = dyn FnMut(Vec<Value>) -> Result<()> + Send + 'a;

/// A file's update: each table's changes, its metadata, and how the new version is written.
#[derive(Clone, Default)]
pub struct Update {
    /// The changes of each table, by its name (`""` for the single unnamed table of a file), as the file has it now.
    /// Tables not named are copied as they are.
    pub tables: Vec<(String, TableChanges)>,
    /// New tables, after the file's. [`update_with`] and [`Updating::apply_with`] write rows to them; they are empty
    /// otherwise. Rows of a table with an order may come in any: they are sorted, as for [`TableChanges::sorted_by`].
    /// In a file shared with access keys, a table partitioned by the same names as another is open to the same keys. A
    /// column with a mask is given to the keys whose grants name its group, and to those granted every column.
    pub add_tables: Vec<WriteTable>,
    /// Tables to leave out. One that a saved shape, a link or the document's edits read stays until they go too.
    pub remove_tables: Vec<String>,
    /// New names, each after the name the file has now. Saved shapes, links and the document's settings follow. The
    /// single unnamed table of a file is renamed from `""`, before others can join it.
    pub rename_tables: Vec<(String, String)>,
    /// The links between the tables (spec 6.6), in place of the file's: an empty list for none, and `None` to keep
    /// them. They name tables as they are afterwards.
    pub links: Option<Vec<Link>>,
    /// Members that replace the metadata's, or are added to it; a member set to null stays, as null.
    pub metadata: Option<Json>,
    /// An optional note for the version this writes (spec 11.3). A `compact` or `update` writes the file again in
    /// full, so this is the new version 0's note. `None`: no note.
    pub note: Option<String>,
    /// Files to store (spec 6.8). One whose path is stored already takes its place, with its own groups, actions and
    /// lock: nothing of the old one is kept.
    pub add_files: Vec<AddFile>,
    /// The paths of stored files to leave out. Settings that name one must be given anew (`package`).
    pub remove_files: Vec<String>,
    /// The document's settings, in place of the file's: all of them, so that one left out is gone. `None` keeps the
    /// file's as they are.
    pub package: Option<Package>,
    /// Export shapes to save by name (spec 6.8). One whose name is there already takes its place.
    pub add_shapes: Vec<SaveShape>,
    /// The names of saved shapes to leave out.
    pub remove_shapes: Vec<String>,
    /// In a file shared with access keys: keys granted access (spec 7.6). A grant of a key the file has already
    /// replaces that key's grant whole, but for what the key may send back: a grant whose `edit` is `None` keeps the
    /// limit the key has, and one with an empty [`EditLimit`] takes it away. Grants not named stay as they are.
    pub grants: Vec<Grant>,
    /// In a file shared with access keys: the access keys (`jza1-...`) whose grants are taken away. They open nothing
    /// of the new version; a copy of the old one opens as before. A key the file has no grant for changes nothing.
    pub revoke: Vec<String>,
    /// The file's key, or its password: the new version is encrypted with it again (a password with the file's
    /// rounds and a new salt). A file shared with access keys is updated with its owner key.
    pub key: Option<String>,
    pub password: Option<String>,
    /// How the new version is compressed and cut into chunks: as for a new file when not given. Stored files stay
    /// compressed as they are unless `codec` or `level` is given.
    pub codec: Option<Codec>,
    pub level: Option<u8>,
    pub chunk_rows: Option<usize>,
    pub chunk_bytes: Option<usize>,
    /// In a file shared with access keys, locks to add, or to change: one with the id of a lock the file has takes its
    /// place, with a new key, so that its old password no longer opens the new version. What it locks stays locked.
    /// An online lock goes on with its token when [`FileLock::online`] is set. The file's other locks stay as they are.
    pub locks: Vec<FileLock>,
    /// The ids of locks to remove. Their files stay, unlocked. One that a masked column is under afterwards cannot be
    /// removed.
    pub remove_locks: Vec<String>,
    /// Whether the sorted indexes are compact ([`WriteOptions::compact_indexes`]): as the file's when not given.
    pub compact_indexes: Option<bool>,
    /// Whether to regroup the rows ([`WriteOptions::regroup`]): a file shared with access keys, one partition's rows at a
    /// time, in their file order, so that appends from many keys (each a chunk of its own) are merged into as few chunks
    /// per partition as the rows need. `false` keeps the rows in the order they are. It needs a file partitioned by a
    /// column, with no sort order or one that starts with that column (then the rows are already grouped).
    pub regroup: bool,
}

/// Keys, passwords and unlock tokens are not printed.
impl std::fmt::Debug for Update {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hidden = |secret: &Option<String>| secret.as_ref().map(|_| "(not shown)");
        f.debug_struct("Update")
            .field("tables", &self.tables)
            .field("add_tables", &self.add_tables)
            .field("remove_tables", &self.remove_tables)
            .field("rename_tables", &self.rename_tables)
            .field("links", &self.links)
            .field("metadata", &self.metadata)
            .field("add_files", &self.add_files)
            .field("remove_files", &self.remove_files)
            .field("package", &self.package)
            .field("add_shapes", &self.add_shapes)
            .field("remove_shapes", &self.remove_shapes)
            .field("grants", &self.grants)
            .field("revoke", &format_args!("{} keys (not shown)", self.revoke.len()))
            .field("key", &hidden(&self.key))
            .field("password", &hidden(&self.password))
            .field("codec", &self.codec)
            .field("level", &self.level)
            .field("chunk_rows", &self.chunk_rows)
            .field("chunk_bytes", &self.chunk_bytes)
            .field("locks", &self.locks)
            .field("remove_locks", &self.remove_locks)
            .field("compact_indexes", &self.compact_indexes)
            .field("regroup", &self.regroup)
            .finish()
    }
}

/// What an update did to a table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Updated {
    /// The rows of the table afterwards.
    pub row_count: u64,
    /// Rows added: inserted, and upserted with a key the table did not have.
    pub inserted: u64,
    /// Rows replaced by an upserted row, and rows `set` changed.
    pub updated: u64,
    /// Rows deleted, and rows with a key already replaced by an upsert.
    pub deleted: u64,
}

/// What an update did to each table, by the table's name.
type Tables = Vec<(String, Updated)>;

/// What [`grant_access`] gives a key: each member that is given takes the place of what the key's grant has, and
/// what is `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrantChange {
    /// The partitions the key reads.
    pub rows: Option<Granted>,
    /// The column groups the key reads.
    pub columns: Option<Granted>,
    pub label: Option<String>,
    /// The limit on what the key may send back (spec 7.9.1); an empty one for none.
    pub edit: Option<EditLimit>,
}

/// Gives `access_key` access to a file shared with access keys, or changes what it has: an update by the file's
/// owner (see [`update`]), with the grant [`Updating::grant_for`] makes. A key that has a grant keeps what `change`
/// does not give: its partitions, column groups, label, the time it expires, that it is an online key and its
/// unlock token, its file groups and its limit, so that granting a key again never widens it by accident. A key
/// with no grant, or one whose time has passed, gets every partition and column group unless `change` says. To
/// put a whole grant in the place of the one a key has, give it to [`Update::grants`].
pub fn grant_access(path: impl AsRef<Path>, owner_key: &str, access_key: &str, change: &GrantChange) -> Result<Vec<(String, Updated)>> {
    let opened = Updating::open(path, Some(owner_key), None)?;
    let grant = opened.grant_for(access_key, change)?;
    opened.apply(&Update {
        grants: vec![grant],
        ..Update::default()
    })
}

/// Takes `access_key`'s access to a file away: an update by the file's owner with [`Update::revoke`]. The new
/// version has secrets of its own, so the key opens nothing of it; copies of the old version stay readable to it.
pub fn revoke_access(path: impl AsRef<Path>, owner_key: &str, access_key: &str) -> Result<Vec<(String, Updated)>> {
    let revoke = Update {
        revoke: vec![access_key.to_owned()],
        ..Update::default()
    };
    Updating::open(path, Some(owner_key), None)?.apply(&revoke)
}

/// The key the new version is written with, when it is not the file's.
enum Rekey {
    /// A file that is not shared: its new key or its new password, and the rounds the password is made into a key with.
    File {
        key: Option<String>,
        password: Option<String>,
        rounds: Option<u32>,
    },
    /// A shared file: its new owner key, with every grant made again for a new access key of it, and the ids of the
    /// new keys whose limit is the one the old key had.
    Owner {
        key: String,
        grants: Vec<Grant>,
        limits: HashSet<[u8; 8]>,
    },
}

/// Writes the file at `path` again under another key, or a password (spec 11.1): only the new one opens the result.
/// `key` or `password` is what opens the file now; `new_key` (`jzk1-...`) or `new_password` is what will, one of
/// the two, a password made into its key in `kdf_iterations` rounds (600,000 when not given). It is an [`update`]
/// with no changes, so nothing of the file's earlier versions is left under the old key, and the new version has
/// an id and a salt of its own. Gives the new file's size in bytes. A file with no key has none to change, and a
/// file shared with access keys has an owner key: see [`rotate_owner_key`]. Copies of the old version stay readable
/// with the old key.
pub fn rotate_key(
    path: impl AsRef<Path>,
    key: Option<&str>,
    password: Option<&str>,
    new_key: Option<&str>,
    new_password: Option<&str>,
    kdf_iterations: Option<u32>,
) -> Result<u64> {
    match (new_key, new_password) {
        (Some(_), None) | (None, Some(_)) => {}
        _ => return Err(invalid("Give the new key or the new password: one of the two")),
    }
    if let Some(new_key) = new_key {
        if !matches!(keys::parse_any_key(new_key)?, AnyKey::Master(_)) {
            return Err(invalid("The new key must be a file's key (jzk1-...)"));
        }
    }
    let mut opened = Updating::open(path.as_ref(), key, password)?;
    if opened.directory.is_some() {
        return Err(invalid("A file shared with access keys has an owner key: rotate_owner_key gives it a new one"));
    }
    if !opened.reader.is_encrypted() {
        return Err(invalid("The file is not encrypted: it has no key to change"));
    }
    opened.rekey = Some(Rekey::File {
        key: new_key.map(str::to_owned),
        password: new_password.map(str::to_owned),
        rounds: kdf_iterations,
    });
    // The lock is held until the new version's size is read.
    let (_, _, _lock) = opened.apply_holding(&Update::default(), &mut |_, _| Ok(()))?;
    Ok(fs::metadata(path.as_ref())?.len())
}

/// A new access key, for the one a grant had: what [`rotate_owner_key`] gives of each grant.
#[derive(Clone)]
pub struct RotatedAccessKey {
    /// The id of the key the grant had, as hexadecimal text: what tells whose key this is.
    pub previous: String,
    /// The new access key, `jza1-...`, to hand to whoever had the old one.
    pub key: String,
    pub label: Option<String>,
    /// Whether it is an online key: it then opens the file only with `unlock_token`.
    pub online: bool,
    /// When the grant ends, in milliseconds since 1970, as it did before.
    pub expires: Option<i64>,
    /// The new unlock token of an online key, `jzu1-...`: the old one opens nothing of the new version.
    pub unlock_token: Option<String>,
}

/// What [`rotate_owner_key`] did: the new owner key, and a new access key for each grant, in the file's order of
/// grants.
#[derive(Clone)]
pub struct RotatedOwner {
    pub owner_key: String,
    pub access_keys: Vec<RotatedAccessKey>,
}

impl std::fmt::Debug for RotatedAccessKey {
    /// Without the keys and the token.
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RotatedAccessKey")
            .field("previous", &self.previous)
            .field("label", &self.label)
            .field("online", &self.online)
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for RotatedOwner {
    /// Without the keys.
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RotatedOwner").field("access_keys", &self.access_keys).finish_non_exhaustive()
    }
}

/// Gives a file shared with access keys a new owner key, for when the old one may be known to someone else. `key` is
/// the owner key now, and `new_key` the new one (`jzk1-...`; made when not given). Every access key is replaced
/// too, since each says which owner it is of (spec 7.6.6): a grant keeps its partitions, column groups, file groups,
/// label, the time it expires and its limit, under a new access key, and an online grant gets a new unlock token. A
/// grant whose time has passed is left out. The file is written again with secrets of its own, as [`update`] writes
/// it, so the old owner key, the old access keys and the old unlock tokens open nothing of it; copies of the old
/// version stay readable with them. Hand each person their new key: what is given here is the only record of them.
pub fn rotate_owner_key(path: impl AsRef<Path>, key: &str, new_key: Option<&str>) -> Result<RotatedOwner> {
    rotate_owner_key_at(path, key, new_key, crate::reader::now_ms())
}

/// [`rotate_owner_key`] with the instant it checks the grants against, and writes the new version as of, given: one
/// value for both, so a grant is reissued a new key exactly when it keeps a key slot (spec 7.7). The public entry pins
/// it to the clock; a test gives a fixed instant. The JavaScript and .NET libraries take the same `now`.
fn rotate_owner_key_at(path: impl AsRef<Path>, key: &str, new_key: Option<&str>, now: i64) -> Result<RotatedOwner> {
    let owner_key = match new_key {
        Some(new_key) if matches!(keys::parse_any_key(new_key)?, AnyKey::Master(_)) => new_key.to_owned(),
        Some(_) => return Err(invalid("The new key must be an owner key (jzk1-...)")),
        None => keys::generate_key()?,
    };
    let mut opened = Updating::open(path, Some(key), None)?;
    // Written as of the same instant the grants are checked against, so the writer drops exactly the grants left out
    // here; otherwise a grant expiring in between would be reissued a key that opens nothing.
    opened.created = Some(now);
    let Some(directory) = &opened.directory else {
        return Err(invalid("The file is not shared with access keys: rotate_key changes its key"));
    };
    let limits = opened.reader.has_edit_limits()?;
    let (mut grants, mut carried, mut access_keys) = (Vec::new(), HashSet::new(), Vec::new());
    for old in directory.get("grants").and_then(Json::as_array).ok_or_else(malformed_grant)? {
        let old_key = old.get("key").and_then(Json::as_str).ok_or_else(malformed_grant)?;
        let id = access_key_id(old_key)?.ok_or_else(malformed_grant)?;
        let kept = kept_grant(old, old_key)?;
        if kept.expires.is_some_and(|expires| expires <= now) {
            continue; // as an update leaves it out
        }
        let key = keys::generate_access_key(&owner_key)?;
        // What the key may send back stays as it was (spec 7.9.1): the limit is the file's, not one given anew.
        let edit = kept_limit(old.get("edit"), limits, &id)?;
        if edit.is_some() {
            carried.insert(access_key_id(&key)?.ok_or_else(malformed_grant)?);
        }
        // An online grant's share is new too: the tokens given out for the old key open nothing.
        let unlock_token = match kept.unlock_token {
            Some(_) => Some(keys::generate_unlock_token()?),
            None => None,
        };
        access_keys.push(RotatedAccessKey {
            previous: crate::files::hex(&id),
            key: key.clone(),
            label: kept.label.clone(),
            online: unlock_token.is_some(),
            expires: kept.expires,
            unlock_token: unlock_token.clone(),
        });
        grants.push(Grant {
            key,
            unlock_token,
            edit,
            ..kept
        });
    }
    opened.rekey = Some(Rekey::Owner {
        key: owner_key.clone(),
        grants,
        limits: carried,
    });
    opened.apply(&Update::default())?;
    Ok(RotatedOwner { owner_key, access_keys })
}

/// What [`compact`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compacted {
    /// Each table afterwards, in the file's order of tables, as [`update`] gives them.
    pub tables: Vec<(String, Updated)>,
    /// The size of the file before, in bytes, and after: read while the file is held, so that they are of the
    /// version that was read and of the one written, whatever other writers are waiting to do.
    pub bytes_before: u64,
    pub bytes_after: u64,
    /// In a file shared with access keys, how many grants had expired and were left out (spec 7.7): the new version has
    /// no key slot for their keys. The file gets fresh secrets, so those keys open nothing of it. 0 in a file that is
    /// not shared. As [`crate::Appended::expired_grants_removed`] reports for an append.
    pub expired_grants_removed: u64,
}

/// Writes the file at `path` again in full (spec 11.1): the rows that appends deleted or replaced are left out, the
/// versions before the last are gone, and each index is one piece again. It is [`update`] with no changes, and takes
/// what an update takes (its key or password; a codec, a level, indexes or a sort order to write it with), with the
/// size of the file before and after. A file shared with access keys gets new secrets, as with any update.
pub fn compact(path: impl AsRef<Path>, update: &Update) -> Result<Compacted> {
    Updating::open(path, update.key.as_deref(), update.password.as_deref())?.compact(update)
}

/// Updates the file at `path` (spec 11.1) and gives what was done to each table, in the file's order of tables.
/// The new version is written beside the file and takes its place only when it is complete; if anything fails,
/// the file is left as it was. Indexes, the sort order, column descriptions and metadata carry over.
///
/// A file shared with access keys is updated with its owner key. The new version has secrets of its own (spec 7.6.7),
/// and each grant is made again with them: a key keeps the partitions, column groups, expiry and limits it had, an
/// online key the unlock token it had, unless `update.grants` or `update.revoke` say otherwise. A grant that has
/// expired is left out.
///
/// Stored files, the document's settings and saved shapes stay as they are, for the keys that saw them, but for those
/// the update adds, removes or gives anew. Files are copied a block at a time. Locks stay too, opened by the passwords
/// and the unlock tokens that opened them, but for those the update changes or removes. So do masked columns (spec
/// 7.6.8), but for those the update gives another mask or none ([`TableChanges::masks`]): a row added or changed is
/// masked, or not, by the mask's own rule.
///
/// One writer at a time, as for [`append`](crate::append()): the file `<path>.lock` is held while it works, and an update
/// finds it there if another writer is at work.
///
/// Files with writer features the core does not keep (spec 12) are refused ([`Error::Unsupported`]), not rewritten
/// without what the core cannot write.
pub fn update(path: impl AsRef<Path>, update: &Update) -> Result<Vec<(String, Updated)>> {
    Updating::open(path, update.key.as_deref(), update.password.as_deref())?.apply(update)
}

/// As [`update`], with the rows of the tables it adds: `rows` is asked for those of each of [`Update::add_tables`] in
/// turn, as the table is written, so that they need not all be in memory. An error it gives leaves the file as it was.
///
/// ```no_run
/// use jazmin::{update_with, Column, Type, Update, Value, WriteTable};
/// # let id = jazmin::Reader::open_path("people.jzm")?.table(None)?.columns()[0].clone();
/// let years = WriteTable { name: "years".into(), columns: vec![id], ..WriteTable::default() };
/// let changes = Update { add_tables: vec![years], ..Update::default() };
/// update_with("people.jzm", &changes, &mut |_table, add| (2000..2030).try_for_each(|year| add(vec![Value::Int(year)])))?;
/// # Ok::<(), jazmin::Error>(())
/// ```
pub fn update_with(path: impl AsRef<Path>, update: &Update, rows: &mut RowsOf) -> Result<Vec<(String, Updated)>> {
    Updating::open(path, update.key.as_deref(), update.password.as_deref())?.apply_with(update, rows)
}

/// A file opened to be updated, in two steps: [`Updating::open`], then [`Updating::apply`]. Between them its
/// tables and their columns are known, which a binding needs to turn its own values into rows; the file is opened,
/// and a password's key derived, once. [`update`] does both.
pub struct Updating {
    path: PathBuf,
    /// The open file that is read: its new version is given what protects this file (spec 11), whatever is at the
    /// path by then.
    file: File,
    reader: Reader,
    tables: Vec<Table>,
    /// The owner directory of a file shared with access keys (spec 7.6.5): its grants.
    directory: Option<Json>,
    key: Option<String>,
    password: Option<String>,
    on_progress: Option<OnProgress>,
    /// The new version's key, when it is to be another.
    rekey: Option<Rekey>,
    /// The instant the new version is written as of (spec 7.7), pinned by the caller so that the grant filters and the
    /// writer agree on which grants have expired. `None`: the writer reads the clock when it writes. Set by
    /// [`rotate_owner_key`], where the grants are checked against the clock before the file is written again.
    created: Option<i64>,
    /// `None`: the caller holds it.
    lock: Option<WriterLock>,
}

impl Updating {
    /// Takes `<path>.lock`, opens the file with its key or its password (or neither), and refuses it if the core cannot
    /// write it again (see [`update`]). Dropped without being applied, it gives the lock back and changes nothing.
    pub fn open(path: impl AsRef<Path>, key: Option<&str>, password: Option<&str>) -> Result<Updating> {
        // Before the file is read: what another writer adds after that would not be in the new version.
        let lock = WriterLock::take(path.as_ref())?;
        Updating::open_holding(path.as_ref(), key, password, Some(lock))
    }

    /// As [`Updating::open`], with the lock taken already: given here, or held by the caller (`None`).
    pub(crate) fn open_holding(path: &Path, key: Option<&str>, password: Option<&str>, lock: Option<WriterLock>) -> Result<Updating> {
        let options = match (key, password) {
            (Some(_), Some(_)) => return Err(invalid("Give the file's key or its password, not both")),
            (Some(key), None) => OpenOptions::key(key),
            (None, Some(password)) => OpenOptions::password(password),
            (None, None) => OpenOptions::default(),
        };
        let path = path.to_path_buf();
        // On Windows to be written as well, and held so that it is not moved meanwhile (replace.rs).
        let file = crate::replace::open_to_update(&path)?;
        let reader = Reader::open_with(FileSource::new(file.try_clone()?)?, &options)?;
        let directory = owner_directory(&reader)?;
        refuse_what_is_not_kept(&reader)?;
        let names: Vec<String> = reader.tables().into_iter().map(str::to_owned).collect();
        let tables = names.iter().map(|name| reader.table(Some(name))).collect::<Result<Vec<Table>>>()?;
        Ok(Updating {
            path,
            file,
            reader,
            tables,
            directory,
            key: key.map(str::to_owned),
            password: password.map(str::to_owned),
            on_progress: None,
            rekey: None,
            created: None,
            lock,
        })
    }

    /// Calls `each` as the update goes: while rows are sorted, after each chunk of rows, and after each index. An error
    /// it gives stops the update and is what [`Updating::apply`] gives: the file is left as it was.
    ///
    /// ```no_run
    /// use jazmin::{Update, Updating};
    /// let people = Updating::open("people.jzm", None, None)?.on_progress(|progress| {
    ///     eprintln!("{}: {} of {:?}", progress.stage.name(), progress.done, progress.total);
    ///     Ok(())
    /// });
    /// people.apply(&Update::default())?;
    /// # Ok::<(), jazmin::Error>(())
    /// ```
    pub fn on_progress(mut self, each: impl FnMut(Progress) -> Result<()> + Send + 'static) -> Updating {
        self.on_progress = Some(Box::new(each));
        self
    }

    /// The file's tables, in its order: each gives its name (`""` for the single table of a file whose table has
    /// none) and its columns.
    pub fn tables(&self) -> &[Table] {
        &self.tables
    }

    /// The grant `access_key` has after [`grant_access`] with `change`: the one the file's owner directory lists for
    /// it, with what `change` gives in its place; or, for a key with no grant or one whose time has passed, every
    /// partition and column group but for what `change` gives. Its `edit` is `change`'s: with none, an update keeps
    /// the limit the key has. The file must be one shared with access keys, opened with its owner key.
    pub fn grant_for(&self, access_key: &str, change: &GrantChange) -> Result<Grant> {
        let directory = self
            .directory
            .as_ref()
            .ok_or_else(|| invalid("grants and revoke apply only to files shared with access keys"))?;
        let id = access_key_id(access_key)?.ok_or_else(|| invalid("grant_access takes an access key (jza1-...)"))?;
        let mut held = None;
        for grant in directory.get("grants").and_then(Json::as_array).ok_or_else(malformed_grant)? {
            let key = grant.get("key").and_then(Json::as_str).ok_or_else(malformed_grant)?;
            if access_key_id(key)? == Some(id) {
                held = Some(kept_grant(grant, access_key)?);
            }
        }
        let now = crate::reader::now_ms();
        let mut grant = held.filter(|held| held.expires.is_none_or(|expires| expires > now)).unwrap_or_else(|| Grant {
            key: access_key.to_owned(),
            ..Grant::default()
        });
        if let Some(rows) = &change.rows {
            grant.rows = rows.clone();
        }
        if let Some(columns) = &change.columns {
            grant.columns = columns.clone();
        }
        if let Some(label) = &change.label {
            grant.label = Some(label.clone());
        }
        grant.edit = change.edit.clone();
        Ok(grant)
    }

    /// Makes the changes and puts the new version in the file's place, as [`update`] does. It is written with the
    /// key or the password the file was opened with: `update.key` and `update.password` are not read here.
    pub fn apply(self, update: &Update) -> Result<Vec<(String, Updated)>> {
        self.apply_with(update, &mut |_, _| Ok(()))
    }

    /// As [`Updating::apply`], with the rows of the tables it adds, as [`update_with`] takes them.
    pub fn apply_with(self, update: &Update, rows: &mut RowsOf) -> Result<Vec<(String, Updated)>> {
        Ok(self.apply_holding(update, rows)?.0)
    }

    /// As [`Updating::apply`], with the size of the file before and after, as [`compact`] gives them.
    pub fn compact(self, update: &Update) -> Result<Compacted> {
        self.compact_with(update, &mut |_, _| Ok(()))
    }

    /// As [`Updating::compact`], with the rows of the tables it adds, as [`update_with`] takes them.
    pub fn compact_with(self, update: &Update, rows: &mut RowsOf) -> Result<Compacted> {
        let path = self.path.clone();
        let bytes_before = fs::metadata(&path)?.len();
        // The lock is held until the new version's size is read.
        let (tables, expired_grants_removed, _lock) = self.apply_holding(update, rows)?;
        Ok(Compacted {
            tables,
            bytes_before,
            bytes_after: fs::metadata(&path)?.len(),
            expired_grants_removed,
        })
    }

    /// Makes the changes, and gives back the lock and the number of expired grants dropped with the result: the caller
    /// holds the lock for as long as it needs.
    fn apply_holding(self, update: &Update, rows: &mut RowsOf) -> Result<(Tables, u64, Option<WriterLock>)> {
        let Updating {
            path,
            file,
            reader,
            tables,
            directory,
            key,
            password,
            on_progress,
            rekey,
            created,
            // Held until the new version is in the file's place.
            lock,
        } = self;
        // The key the new version is written with, and for a new owner key the grants made again for its access keys.
        let (key, password, rounds, regranted) = match rekey {
            None => (key, password, None, None),
            Some(Rekey::File { key, password, rounds }) => (key, password, rounds, None),
            Some(Rekey::Owner { key, grants, limits }) => (Some(key), None, None, Some((grants, limits))),
        };
        let path = path.as_path();
        let names: Vec<String> = tables.iter().map(|table| table.name().to_owned()).collect();
        let mut kept = reader.kept_files(directory.as_ref())?;
        let plan = TablePlan::new(&names, &update.add_tables, &update.remove_tables, &update.rename_tables)?;
        let after: Vec<String> = (0..names.len())
            .filter_map(|at| plan.after(at).map(str::to_owned))
            .chain(update.add_tables.iter().map(|table| table.name.clone()))
            .collect();
        let mut settings = reader.package()?;
        let mut package = update.package.clone();
        match (&mut package, &mut settings) {
            (Some(package), _) => plan.follow_package(package)?,
            (None, Some(settings)) => plan.follow_settings(settings)?,
            (None, None) => {}
        }
        change_document(&mut kept, settings.as_ref(), &after, &plan, package.as_ref(), update)?;
        let (locks, masks) = match &directory {
            Some(directory) => {
                let mut masks = listed_masks(directory, reader.writer_features())?;
                masks.retain(|mask| !is_replaced(mask, &names, update));
                (kept_locks(directory)?, plan.masks(masks))
            }
            None => (Vec::new(), Vec::new()),
        };
        let grants = match &directory {
            Some(_) if regranted.is_some() => regranted,
            Some(directory) => Some(grants_after(directory, reader.has_edit_limits()?, update)?),
            None if update.grants.is_empty() && update.revoke.is_empty() => None,
            None => return Err(invalid("grants and revoke apply only to files shared with access keys")),
        };
        let (grants, limits) = match grants {
            Some((grants, limits)) => (Some(grants), limits),
            None => (None, HashSet::new()),
        };
        // The grants of a shared file the writer leaves out because their time has passed (spec 7.7): counted here, from
        // the same rule the writer drops them by (a grant is kept while its time is after the moment it is written). When
        // the caller pinned that moment (`created`), count against it so the count matches what the writer drops.
        let now = created.unwrap_or_else(crate::reader::now_ms);
        let expired_grants_removed = grants.as_ref().map_or(0, |grants| {
            grants.iter().filter(|grant| grant.expires.is_some_and(|expires| expires <= now)).count() as u64
        });
        let mut carried = Carried {
            limits,
            locks,
            unlocked: HashSet::new(),
            masks,
            tables: (0..tables.len()).filter(|at| plan.after(*at).is_some()).count(),
        };
        remove_locks(&mut carried, update)?;
        let document = Document { settings, package };
        let done = apply(
            path,
            file,
            reader,
            tables,
            &names,
            &plan,
            document,
            grants,
            carried,
            kept,
            key,
            password,
            rounds,
            update,
            rows,
            on_progress,
            created,
        )?;
        Ok((done, expired_grants_removed, lock))
    }
}

/// The document's settings afterwards: the file's, or in their place those given.
struct Document {
    settings: Option<Json>,
    package: Option<Package>,
}

/// `grants` are those of the new version, for a file shared with access keys, and `carried` what it keeps of the old
/// one's; `kept` its stored files and saved shapes.
#[allow(clippy::too_many_arguments)]
fn apply(
    path: &Path,
    file: File,
    reader: Reader,
    tables: Vec<Table>,
    names: &[String],
    plan: &TablePlan,
    document: Document,
    mut grants: Option<Vec<Grant>>,
    carried: Carried,
    kept: KeptFiles,
    key: Option<String>,
    password: Option<String>,
    rounds: Option<u32>,
    update: &Update,
    rows: &mut RowsOf,
    on_progress: Option<OnProgress>,
    created: Option<i64>,
) -> Result<Vec<(String, Updated)>> {
    let shared = grants.is_some();
    let mut plans: Vec<Option<Plan>> = (0..tables.len()).map(|_| None).collect();
    for (name, changes) in &update.tables {
        let at = names
            .iter()
            .position(|known| known == name)
            .ok_or_else(|| invalid(format!("The file has no table '{name}'")))?;
        if plan.after(at).is_none() {
            return Err(invalid(format!("{} is being removed: its rows can't change too", table_place(name))));
        }
        if plans[at].is_some() {
            return Err(invalid(format!("{}: its changes are given twice", table_place(name))));
        }
        if !(shared || changes.masks.is_empty() && changes.unmask.is_empty()) {
            return Err(invalid(format!(
                "{}: masks need a file shared with access keys (spec 7.6.8)",
                table_place(name)
            )));
        }
        plans[at] = Some(Plan::new(&tables[at], changes)?);
    }

    // Settings not given are kept as the file has them; the writer needs to know of what the document may change, for limits.
    let (settings, package) = match document.package {
        Some(package) => (None, Some(package)),
        None => {
            let mut edit = edit_settings(&reader)?.map(|edit| Package {
                edit: Some(edit),
                ..Package::default()
            });
            edit.iter_mut().try_for_each(|edit| plan.follow_package(edit))?;
            (document.settings, edit)
        }
    };
    // Links given in the metadata itself are the metadata's: they replace the file's as they are.
    let in_metadata = update.metadata.as_ref().is_some_and(|given| given.get(LINKS_KEY).is_some());
    let links = match &update.links {
        Some(links) => Some(links.clone()),
        None if in_metadata => None,
        None => plan.links(read_links(reader.metadata()))?,
    };
    let definitions = definitions(&tables, &plans, plan, grants.as_deref_mut(), update)?;
    let mut write = WriteOptions {
        package,
        links,
        shapes: kept.shapes,
        locks: update.locks.clone(),
        metadata: merged_metadata(reader.metadata(), update.metadata.as_ref())?,
        note: update.note.clone().filter(|note| !note.is_empty()),
        key,
        password,
        kdf_iterations: rounds.or(reader.password_iterations()).unwrap_or(600_000),
        compact_indexes: update.compact_indexes.unwrap_or_else(|| reader.has_compact_indexes()),
        access: grants.map(|grants| Access { grants, ..Access::default() }),
        // Rows kept one partition at a time (the writer holds them back), as compact({ regroup: true }) in the other
        // libraries. The writer refuses it for a file that is not partitioned, or whose order does not start with the
        // partition column.
        regroup: update.regroup,
        ..WriteOptions::default()
    };
    if let Some(codec) = update.codec {
        write.codec = codec;
    }
    if let Some(level) = update.level {
        write.level = level;
    }
    if let Some(rows) = update.chunk_rows {
        write.chunk_rows = rows;
    }
    if let Some(bytes) = update.chunk_bytes {
        write.chunk_bytes = bytes;
    }
    // When the caller pinned the instant (rotate_owner_key), the new version is written as of it, so the writer drops
    // exactly the grants the reissue counted as expired. Otherwise the writer reads the clock as it writes.
    if created.is_some() {
        write.created = created;
    }
    // Beside the file, and its writer's alone while it is written (spec 11). What protects the open file that is read
    // is given to the new version when it is whole.
    let (beside, made) = Beside::create(path, Some(&file))?;
    drop(file); // on Windows an open file is not replaced
    let done = (|| -> Result<Vec<(String, Updated)>> {
        let out = BufWriter::new(made);
        let unlocked = carried.unlocked.clone();
        let mut writer = Writer::rewriting(out, definitions, &write, settings, carried)?;
        if let Some(each) = on_progress {
            let kept = tables.iter().enumerate().filter(|(at, _)| plan.after(*at).is_some());
            let total = update.add_tables.is_empty().then(|| kept.map(|(_, table)| table.row_count()).sum());
            writer.report_to(each, total);
        }
        writer.keep_files(&reader, kept.files, update.codec.is_none() && update.level.is_none(), &unlocked)?;
        for added in &update.add_files {
            added.store(&mut writer)?;
        }
        let mut done = Vec::with_capacity(tables.len() + update.add_tables.len());
        for (n, table) in tables.iter().enumerate() {
            let Some(name) = plan.after(n) else { continue };
            if !done.is_empty() {
                writer.start_table(name)?;
            }
            let updated = match &plans[n] {
                Some(plan) => plan.write(table, &mut writer)?,
                None => {
                    let mut copied = Updated::default();
                    each_row(table, &Query::default(), |row| {
                        writer.write_row(row)?;
                        copied.row_count += 1;
                        Ok(())
                    })?;
                    copied
                }
            };
            done.push((name.to_owned(), updated));
        }
        for (n, table) in update.add_tables.iter().enumerate() {
            if !done.is_empty() {
                writer.start_table(&table.name)?;
            }
            let row_count = write_added(table, &mut writer, |add| rows(n, add))?;
            let updated = Updated {
                row_count,
                inserted: row_count,
                ..Updated::default()
            };
            done.push((table.name.clone(), updated));
        }
        let out = writer.finish()?;
        out.into_inner().map_err(|error| Error::Io(error.into_error()))?.sync_all()?;
        Ok(done)
    })();
    // The reader's tables are let go before the file is replaced: on Windows an open file is not replaced.
    drop(tables);
    drop(reader);
    // After an error the file beside is removed, when it is dropped.
    let done = done?;
    beside.put_in_place()?;
    Ok(done)
}

/// The tables of the new version: those the file keeps, with their changes, then those added. The `grants` of a shared
/// file follow the groups of columns whose masks change.
fn definitions(tables: &[Table], plans: &[Option<Plan>], plan: &TablePlan, grants: Option<&mut [Grant]>, update: &Update) -> Result<Vec<WriteTable>> {
    let shared = grants.is_some();
    let mut regrouping = Regrouping::default();
    let mut definitions = Vec::with_capacity(tables.len() + update.add_tables.len());
    for (at, (table, changes)) in tables.iter().zip(plans).enumerate() {
        let Some(name) = plan.after(at) else { continue };
        let (columns, indexes, order) = match changes {
            Some(plan) => (plan.columns.clone(), plan.indexes.clone(), plan.order.clone()),
            None => (table.columns().to_vec(), table.indexes(), table.order()),
        };
        let (sorted_by, sort) = match order.iter().all(SortKey::is_plain) {
            true => (order.into_iter().map(|key| key.column).collect(), Vec::new()),
            false => (Vec::new(), order),
        };
        // A shared file's table: its partition column and column groups as the file has them (spec 7.6.2), but for those
        // of columns whose masks change.
        let mut column_groups = if shared { named_groups(table) } else { Vec::new() };
        let mut masks = Vec::new();
        if let Some(plan) = changes.as_ref().filter(|plan| plan.changes_masks()) {
            regrouping.table(&mut column_groups, &columns, &plan.changes.masks, &plan.masks);
            masks.clone_from(&plan.changes.masks);
        }
        definitions.push(WriteTable {
            name: name.to_owned(),
            columns,
            indexes,
            sorted_by,
            sort,
            partition_by: table.definition().partition_by.clone().filter(|_| shared),
            column_groups,
            masks,
        });
    }
    definitions.extend(update.add_tables.iter().cloned());
    if let Some(grants) = grants {
        regrouping.grants(grants, &definitions);
    }
    Ok(definitions)
}

/// Writes the rows of a table the update adds, in its order when it has one, and gives how many there are.
fn write_added<W: std::io::Write + Send>(table: &WriteTable, writer: &mut Writer<W>, rows: impl FnOnce(&mut AddRow) -> Result<()>) -> Result<u64> {
    let in_table = |error| invalid(format!("add_tables: '{}': {}", table.name, message(error)));
    let order = order_of(table);
    let mut count = 0;
    if order.is_empty() {
        rows(&mut |row| {
            count += 1;
            writer.write_row(row)
        })?;
        return Ok(count);
    }
    let columns = &table.columns;
    let place = |name: &str| columns.iter().position(|column| column.name == name).expect("the writer has checked the order");
    let mut sorter = RowSorter::new(columns, order.iter().map(|key| (place(&key.column), key.comparison())).collect());
    rows(&mut |row| {
        if row.len() != columns.len() {
            return Err(in_table(invalid(format!(
                "a row has {} values and the table {} columns",
                row.len(),
                columns.len()
            ))));
        }
        let mut values = columns.iter().zip(&row);
        values.try_for_each(|(column, value)| crate::writer::check(column, value)).map_err(in_table)?;
        count += 1;
        sorter.add(row)?;
        writer.row_sorted()
    })?;
    writer.all_sorted()?;
    sorter.finish(|row| writer.write_row(row))?;
    Ok(count)
}

/// The stored files and saved shapes of the new version: `kept` without those removed or given anew, and the shapes
/// added. The settings it will have, the file's (`settings`) or those given, must name only files that it stores: that is
/// checked here, before any of the new version is written.
fn change_document(
    kept: &mut KeptFiles,
    settings: Option<&Json>,
    tables: &[String],
    plan: &TablePlan,
    package: Option<&Package>,
    update: &Update,
) -> Result<()> {
    let known: HashSet<&str> = kept.files.iter().map(|file| file.path.as_str()).collect();
    if let Some(path) = update.remove_files.iter().find(|path| !known.contains(path.as_str())) {
        return Err(invalid(format!("remove_files: no file '{path}'")));
    }
    let added = update.add_files.iter().map(|added| added.file.path.as_str());
    let gone: HashSet<&str> = update.remove_files.iter().map(String::as_str).chain(added.clone()).collect();
    kept.files.retain(|file| !gone.contains(file.path.as_str()));
    let stored: HashSet<&str> = kept.files.iter().map(|file| file.path.as_str()).chain(added).collect();
    match (package, settings) {
        (Some(package), _) => {
            let stored: Vec<&str> = stored.into_iter().collect();
            let tables: Vec<&str> = tables.iter().map(String::as_str).collect();
            package_json(package, Some(&stored), &tables, false)?;
            // A page that only a file group's directory tells of (spec 6.8) must fit the settings too.
            for file in &kept.files {
                for page in file.groups.iter().filter_map(|group| group.page.as_ref()) {
                    if package.pages.iter().any(|listed| listed.path == file.path) {
                        return Err(invalid(format!("File '{}': its page is also in package.pages", file.path)));
                    }
                    if page.get("online").is_some() && package.allowed_origins.is_empty() {
                        return Err(invalid(format!("File '{}': page.online needs allowedOrigins", file.path)));
                    }
                }
            }
        }
        (None, Some(settings)) if !update.remove_files.is_empty() => {
            if let Some(path) = missing(settings, &stored) {
                return Err(invalid(format!(
                    "remove_files: the document's settings (package) name '{path}': give settings that do not"
                )));
            }
        }
        _ => {}
    }

    if let Some(name) = update.remove_shapes.iter().find(|name| !kept.shapes.iter().any(|shape| shape.name == **name)) {
        return Err(invalid(format!("remove_shapes: no saved shape '{name}'")));
    }
    let gone: HashSet<&str> = update
        .remove_shapes
        .iter()
        .chain(update.add_shapes.iter().map(|shape| &shape.name))
        .map(String::as_str)
        .collect();
    kept.shapes.retain(|shape| !gone.contains(shape.name.as_str()));
    plan.follow(kept)?;
    kept.shapes.extend(update.add_shapes.iter().cloned());
    Ok(())
}

/// Whether the update gives the column of a mask of the owner directory another mask, or none. `names`: the file's
/// tables.
fn is_replaced(mask: &Json, names: &[String], update: &Update) -> bool {
    let Some(table) = crate::writer::mask_table(mask).and_then(|at| names.get(at)) else {
        return false;
    };
    let Some(column) = mask.get("column").and_then(Json::as_str) else {
        return false;
    };
    let mut changes = update.tables.iter().filter(|(name, _)| name == table);
    changes.any(|(_, changes)| replaces(&changes.masks, &changes.unmask, column))
}

/// Takes the locks the update removes out of those the file keeps. One a masked column is under stays: without it the
/// column would be open to every key that was given it masked.
fn remove_locks(carried: &mut Carried, update: &Update) -> Result<()> {
    for id in &update.remove_locks {
        if update.locks.iter().any(|lock| lock.id == *id) {
            return Err(invalid(format!("remove_locks: lock '{id}' is also in locks")));
        }
        let text = |mask: &Json, name: &str| mask.get(name).and_then(Json::as_str).map(str::to_owned);
        if let Some(mask) = carried.masks.iter().find(|mask| text(mask, "lock").as_ref() == Some(id)) {
            let column = text(mask, "column").unwrap_or_default();
            return Err(invalid(format!("remove_locks: column '{column}' is masked under lock '{id}'")));
        }
        let at = carried.locks.iter().position(|lock| lock.id() == id);
        let at = at.ok_or_else(|| invalid(format!("remove_locks: no lock '{id}' to remove")))?;
        carried.locks.remove(at);
        carried.unlocked.insert(id.clone());
    }
    Ok(())
}

/// The owner directory of a file shared with access keys (spec 7.6.5), which only its owner key reads; `None` for a
/// file that is not shared. Without its grants a rewrite would lock every key out, so a file that has none is refused.
fn owner_directory(reader: &Reader) -> Result<Option<Json>> {
    if !reader.is_shared() {
        return Ok(None);
    }
    let owner = reader
        .owner_append()?
        .ok_or_else(|| Error::Key("Only the file owner's master key can modify this file".into()))?;
    owner
        .directory
        .map(Some)
        .ok_or_else(|| Error::Format("The file has no owner directory: its grants are not known".into()))
}

/// A table's column groups but the default one (spec 7.6.2), as a writer takes them.
pub(crate) fn named_groups(table: &Table) -> Vec<ColumnGroup> {
    let columns = table.columns();
    table
        .column_groups()
        .into_iter()
        .filter(|(name, _)| name != "*")
        .map(|(name, places)| ColumnGroup {
            name,
            columns: places.iter().map(|at| columns[*at].name.clone()).collect(),
        })
        .collect()
}

/// The id of an access key given as text (spec 7.6.4). `None` for an owner key.
fn access_key_id(text: &str) -> Result<Option<[u8; 8]>> {
    Ok(match keys::parse_any_key(text)? {
        AnyKey::Access { secret, .. } => Some(access::slot_id(&secret)),
        AnyKey::Master(_) => None,
    })
}

/// The grants of the new version: the file's, without the keys revoked, each key granted again with its new grant at
/// the old one's place, then the keys that are new; and the ids of the keys that keep the limit they had. `limits`: the
/// file's grants have limits (spec 7.9.1).
pub(crate) fn grants_after(directory: &Json, limits: bool, update: &Update) -> Result<(Vec<Grant>, HashSet<[u8; 8]>)> {
    let mut revoked: HashSet<[u8; 8]> = HashSet::with_capacity(update.revoke.len());
    for key in &update.revoke {
        revoked.insert(access_key_id(key)?.ok_or_else(|| invalid("revoke takes access keys (jza1-...)"))?);
    }
    let mut given: HashMap<[u8; 8], &Grant> = HashMap::with_capacity(update.grants.len());
    for (n, grant) in update.grants.iter().enumerate() {
        let id = access_key_id(&grant.key)?.ok_or_else(|| invalid(format!("grant {n}: key must be an access key (jza1-...)")))?;
        let key = || crate::files::hex(&id);
        if revoked.contains(&id) {
            return Err(invalid(format!("Access key {} is both granted and revoked", key())));
        }
        if given.insert(id, grant).is_some() {
            return Err(invalid(format!("The same access key is granted twice ({})", key())));
        }
    }
    let listed = directory.get("grants").and_then(Json::as_array).ok_or_else(malformed_grant)?;
    let mut grants = Vec::with_capacity(listed.len() + given.len());
    let mut known = HashSet::new();
    let mut carried = HashSet::new();
    for old in listed {
        let key = old.get("key").and_then(Json::as_str).ok_or_else(malformed_grant)?;
        let id = access_key_id(key)?.ok_or_else(malformed_grant)?;
        if revoked.contains(&id) {
            continue;
        }
        let new = given.get(&id);
        known.insert(id);
        // A limit given is the key's from now on; otherwise it keeps the one it had.
        let edit = match new.and_then(|new| new.edit.clone()) {
            Some(edit) => Some(edit),
            None => {
                let limit = kept_limit(old.get("edit"), limits, &id)?;
                if limit.is_some() {
                    carried.insert(id);
                }
                limit
            }
        };
        grants.push(Grant {
            edit,
            ..match new {
                Some(new) => (*new).clone(),
                None => kept_grant(old, key)?,
            }
        });
    }
    for grant in &update.grants {
        if access_key_id(&grant.key)?.is_some_and(|id| !known.contains(&id)) {
            grants.push(grant.clone());
        }
    }
    Ok((grants, carried))
}

/// The grants the file has of the keys given, by their ids, but for their limits: what an append compares the new ones
/// with (spec 11.2).
pub(crate) fn grants_before(directory: &Json, ids: &HashSet<[u8; 8]>) -> Result<HashMap<[u8; 8], Grant>> {
    let mut grants = HashMap::with_capacity(ids.len());
    for old in directory.get("grants").and_then(Json::as_array).ok_or_else(malformed_grant)? {
        let key = old.get("key").and_then(Json::as_str).ok_or_else(malformed_grant)?;
        let id = access_key_id(key)?.ok_or_else(malformed_grant)?;
        if ids.contains(&id) {
            grants.insert(id, kept_grant(old, key)?);
        }
    }
    Ok(grants)
}

/// What the file's document may change (its package's `edit`), as a writer takes it.
pub(crate) fn edit_settings(reader: &Reader) -> Result<Option<EditSettings>> {
    Ok(edit_of(reader)?.map(|edit| EditSettings {
        table: edit.table,
        key: edit.key,
        columns: edit.columns,
        add: Some(edit.add),
        delete: Some(edit.delete),
    }))
}

fn malformed_grant() -> Error {
    Error::Format("The owner directory's grants are malformed".into())
}

/// The masks the owner directory lists (spec 7.6.8). One of a file that says it has masked columns (`features`)
/// and lists none, or has a grant of a masked group it does not list, is refused: written again without its mask, the
/// column would be open to the keys that were given it masked.
pub(crate) fn listed_masks(directory: &Json, features: &[String]) -> Result<Vec<Json>> {
    let malformed = || Error::Format("The owner directory's masked columns are malformed, or not all there".into());
    let masks = match directory.get("masks") {
        None => Vec::new(),
        Some(Json::Array(masks)) => masks.clone(),
        Some(_) => return Err(malformed()),
    };
    if masks.is_empty() && features.iter().any(|feature| feature == "masked-columns") {
        return Err(malformed());
    }
    let groups: HashSet<&str> = masks.iter().filter_map(|mask| mask.get("group").and_then(Json::as_str)).collect();
    let grants = directory.get("grants").and_then(Json::as_array).into_iter().flatten();
    for granted in grants.filter_map(|grant| grant.get("maskedColumns").and_then(Json::as_array)).flatten() {
        if granted.as_str().is_none_or(|group| !groups.contains(group)) {
            return Err(malformed());
        }
    }
    Ok(masks)
}

/// A grant as the owner directory has it (spec 7.6.5), but for its limit. What cannot be read is refused: a grant made
/// again without it could open more than it did.
fn kept_grant(grant: &Json, key: &str) -> Result<Grant> {
    let granted = |value: &Json| match value {
        Json::String(all) if all == "*" => Some(Granted::All),
        Json::Array(names) => names
            .iter()
            .map(|name| name.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .map(Granted::Named),
        _ => None,
    };
    let member = |name: &str| grant.get(name).and_then(granted).ok_or_else(malformed_grant);
    // A grant in a file with masked columns names their groups apart, and says when it has every group (spec 7.6.8).
    let columns = match (member("columns")?, grant.get("maskedColumns"), grant.get("allColumns")) {
        (_, _, Some(Json::Bool(true))) => Granted::All,
        (_, _, Some(all)) if all.as_bool().is_none() => return Err(malformed_grant()),
        (columns, None, _) => columns,
        (Granted::Named(mut names), Some(masked), _) => {
            let Some(Granted::Named(masked)) = granted(masked) else {
                return Err(malformed_grant());
            };
            names.extend(masked);
            Granted::Named(names)
        }
        (Granted::All, Some(_), _) => return Err(malformed_grant()),
    };
    let expires = match grant.get("expires") {
        None => None,
        Some(when) => Some(when.as_str().and_then(crate::filter::parse_datetime).ok_or_else(malformed_grant)?),
    };
    // An online key keeps its share: the tokens given out for it open the new version too (spec 7.7).
    let unlock_token = match grant.get("mode").map(Json::as_str) {
        None | Some(Some("offline")) => None,
        Some(Some("online")) => {
            let share = grant.get("share").and_then(Json::as_str).and_then(keys::base64);
            let share: [u8; KEY_SIZE] = share.and_then(|share| share.try_into().ok()).ok_or_else(malformed_grant)?;
            Some(keys::unlock_token_text(&Secret::new(share)))
        }
        Some(_) => return Err(malformed_grant()),
    };
    Ok(Grant {
        key: key.to_owned(),
        rows: member("rows")?,
        columns,
        label: grant.get("label").and_then(Json::as_str).map(str::to_owned),
        expires,
        unlock_token,
        files: grant.get("files").map(|files| granted(files).ok_or_else(malformed_grant)).transpose()?,
        edit: None,
    })
}

/// The limit a key has (spec 7.9.1). One that was lost (a writer that does not know limits left it out) or cannot be
/// read lets the key send nothing back; made again as no limit it would let it send everything, so it is refused.
fn kept_limit(value: Option<&Json>, limits: bool, id: &[u8; 8]) -> Result<Option<EditLimit>> {
    match read_limit(value, limits) {
        Ok(limit) => Ok(limit.map(|(columns, add, delete)| EditLimit { columns, add, delete })),
        Err(()) => Err(unsupported(format!(
            "The limit on what access key {} may send back is lost or cannot be read: grant the key again with a limit (an empty one for none), or revoke it",
            crate::files::hex(id)
        ))),
    }
}

/// Refuses a file with what this version cannot write again: its rewrite would leave it out.
fn refuse_what_is_not_kept(reader: &Reader) -> Result<()> {
    let mut features: Vec<String> = reader.writer_features().to_vec();
    if reader.is_shared() {
        // Kept with each grant, and as the owner directory lists them.
        features.retain(|feature| !["edit-limits", "file-locks", "masked-columns"].contains(&feature.as_str()));
    }
    if let Some(feature) = not_kept(&features) {
        return Err(unsupported(format!(
            "The file has the writer feature '{feature}' (spec 12), which the core does not keep when it rewrites a file"
        )));
    }
    Ok(())
}

/// Key columns name no column masked in some rows only (spec 7.6.8): rows would be missed, as their value may be in the
/// other one. `replaced`: whether a column's mask goes, so that its values are in one again.
pub(crate) fn keys_are_in_one_column(table: &Table, key_columns: &[String], replaced: impl Fn(&str) -> bool) -> Result<()> {
    for mask in table.mask_groups()?.filter(|mask| !replaced(&mask.column)) {
        let (masked, Some(open)) = (&mask.column, &mask.unmasked) else { continue };
        if let Some(key) = key_columns.iter().find(|key| *key == masked || *key == open) {
            return Err(invalid(format!(
                "key_columns: '{key}' does not identify a row: '{masked}' is masked in some rows only, and its values are in two columns"
            )));
        }
    }
    Ok(())
}

/// The first of a file's writer features that the core does not keep (spec 12: it must not modify such a file).
pub(crate) fn not_kept(features: &[String]) -> Option<&str> {
    features.iter().map(String::as_str).find(|feature| !KEPT_FEATURES.contains(feature))
}

/// The metadata afterwards: the file's, with the members given replacing or added to its own.
pub(crate) fn merged_metadata(file: &Json, given: Option<&Json>) -> Result<Option<Json>> {
    let Some(given) = given else {
        return Ok(match file {
            Json::Object(members) if members.is_empty() => None,
            other => Some(other.clone()),
        });
    };
    let Json::Object(more) = given else {
        return Err(invalid("metadata is an object of members, merged into the file's"));
    };
    let mut members = match file {
        Json::Object(members) => members.clone(),
        _ => Vec::new(),
    };
    for (name, value) in more {
        match members.iter_mut().find(|(known, _)| known == name) {
            Some((_, old)) => *old = value.clone(),
            None => members.push((name.clone(), value.clone())),
        }
    }
    Ok(Some(Json::Object(members)))
}

/// One table's changes, checked against its columns before anything is read.
struct Plan<'a> {
    changes: &'a TableChanges,
    /// The columns and the indexes afterwards.
    columns: Vec<Column>,
    indexes: Vec<Index>,
    /// The columns given new fields: the file's rows get null in them.
    grown: Vec<usize>,
    keys: Vec<usize>,
    set: Vec<(usize, Value)>,
    matches: Option<Filter>,
    deletes: Option<Filter>,
    /// The columns of the file's sort order, each with how it compares.
    sort: Vec<(usize, Comparison)>,
    /// The order afterwards, and its columns in the same way; `sorts` when it is not the file's.
    order: Vec<SortKey>,
    target: Vec<(usize, Comparison)>,
    sorts: bool,
    /// `set` changes a sort column: the rows it changes move to their new place.
    moves: bool,
    /// The file's masks that go: its rows are read without the columns made from them.
    masks: MaskPlan,
    /// Columns `set` empties: those with the values that are not masked of the masked columns it sets.
    emptied: Vec<usize>,
}

impl<'a> Plan<'a> {
    fn new(table: &Table, changes: &'a TableChanges) -> Result<Plan<'a>> {
        let place = table_place(table.name());
        let given = grown_columns(table.columns(), &changes.columns).map_err(|error| invalid(format!("{place}: {}", message(error))))?;
        let masks = MaskPlan::new(table, &changes.masks, &changes.unmask).map_err(|error| in_place(&place, error))?;
        let given = masks.columns(given);
        let columns = given.as_slice();
        let grown = (0..columns.len())
            .filter(|at| changes.columns.iter().any(|column| column.name == columns[*at].name))
            .collect();
        let mut indexes = indexes_after(table, &changes.indexes).map_err(|error| invalid(format!("{place}: {}", message(error))))?;
        // The indexes of the columns that go, go with them.
        let there = |name: &str| columns.iter().any(|column| column.name == name);
        if let Some((name, _)) = changes.indexes.iter().find(|(name, _)| !there(name)) {
            return Err(invalid(format!("{place}: indexes: column '{name}' goes with its mask")));
        }
        indexes.retain(|index| there(&index.column));
        let at = |name: &str, what: &str| {
            columns
                .iter()
                .position(|column| column.name == name)
                .ok_or_else(|| invalid(format!("{place}: {what}: unknown column '{name}'")))
        };
        if !changes.upsert.is_empty() && changes.key_columns.is_empty() {
            return Err(invalid(format!("{place}: upsert needs key_columns, the columns that identify a row")));
        }
        let mut keys = Vec::with_capacity(changes.key_columns.len());
        for name in &changes.key_columns {
            let key = at(name, "key_columns")?;
            if matches!(columns[key].column_type, Type::Binary | Type::Json | Type::List | Type::Object) {
                return Err(invalid(format!(
                    "{place}: key_columns: a {} column does not identify a row in the core",
                    columns[key].column_type.name()
                )));
            }
            keys.push(key);
        }
        if changes.set.is_empty() != changes.set_where.is_none() {
            return Err(invalid(format!(
                "{place}: set and set_where go together: the columns set, and a filter of the rows they are set in (an empty object for every row)"
            )));
        }
        let mut set = Vec::with_capacity(changes.set.len());
        for (name, value) in &changes.set {
            let column = at(name, "set")?;
            crate::writer::check(&columns[column], value).map_err(|error| invalid(format!("{place}: set: {}", message(error))))?;
            set.push((column, value.clone()));
        }
        // In a shared file the rows would leave the partitions keys are granted.
        if let Some(partition) = &table.definition().partition_by {
            if changes.set.iter().any(|(name, _)| name == partition) {
                return Err(invalid(format!(
                    "{place}: set changes the partition column '{partition}': the rows would leave the partitions keys are granted"
                )));
            }
        }
        for row in changes.insert.iter().chain(&changes.upsert) {
            if row.len() != table.columns().len() {
                return Err(invalid(format!(
                    "{place}: a row has {} values and the table {} columns",
                    row.len(),
                    table.columns().len()
                )));
            }
        }
        let matches = changes.set_where.as_ref().map(|filter| Filter::compile(filter, columns)).transpose()?;
        let deletes = changes.delete.as_ref().map(|filter| Filter::compile(filter, columns)).transpose()?;
        let sort = table.order_columns()?.into_iter();
        let sort = sort.filter_map(|(at, comparison)| Some((masks.after(at)?, comparison))).collect();
        let order = changes.sorted_by.clone().unwrap_or_else(|| table.order());
        let target = order
            .iter()
            .map(|key| Ok((at(&key.column, "sorted_by")?, key.comparison())))
            .collect::<Result<Vec<_>>>()?;
        let sorts = order != table.order();
        // The old first column's values were found by the order, with no index of their own: they are by one now.
        if let Some(first) = table
            .sorted_by()
            .first()
            .filter(|first| sorts && order.first().is_none_or(|key| key.column != **first))
        {
            let named = changes.indexes.iter().any(|(name, _)| name == first);
            let indexed = indexes.iter().any(|index| index.column == *first && index.kind == "sorted");
            // A file of another library may be in the order of a column whose type has none (spec 5), and no such index.
            if !named && !indexed && columns.iter().any(|column| column.name == *first && ordered(column.column_type)) {
                indexes.push(Index {
                    column: first.clone(),
                    kind: "sorted".into(),
                });
                indexes.sort_by_key(|index| columns.iter().position(|column| column.name == index.column));
            }
        }
        let replaced = |column: &str| replaces(&changes.masks, &changes.unmask, column);
        keys_are_in_one_column(table, &changes.key_columns, replaced).map_err(|error| invalid(format!("{place}: {}", message(error))))?;
        let mut emptied = Vec::new();
        for mask in table.mask_groups()?.filter(|mask| !replaced(&mask.column)) {
            let (masked, open) = (&mask.column, mask.unmasked.as_ref());
            for made in mask.shown.iter().filter(|_| mask.made).chain(open) {
                if changes.set.iter().any(|(name, _)| name == made) {
                    return Err(invalid(format!(
                        "{place}: set: the values of '{made}' are made from the masked column '{masked}': set '{masked}'"
                    )));
                }
            }
            let Some(open) = open else { continue };
            if changes.set.iter().any(|(name, _)| name == masked) {
                emptied.push(at(open, "masks")?);
            }
        }
        let moves = set.iter().any(|(column, _)| target.iter().any(|(at, _)| at == column));
        Ok(Plan {
            changes,
            indexes,
            grown,
            keys,
            set,
            masks,
            emptied,
            matches,
            deletes,
            sort,
            order,
            target,
            sorts,
            moves,
            columns: given,
        })
    }

    fn changes_masks(&self) -> bool {
        !(self.changes.masks.is_empty() && self.changes.unmask.is_empty())
    }

    /// A row given, which has the columns as the file has them.
    fn given(&self, row: &[Value]) -> Vec<Value> {
        let mut row = row.to_vec();
        self.masks.fold(&mut row);
        row
    }

    /// Gives each row a query selects to `each`, without the columns that go, and with null in the fields its columns
    /// are given.
    fn each_row(&self, table: &Table, query: &Query, mut each: impl FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
        each_row(table, query, |mut row| {
            self.masks.fold(&mut row);
            for at in &self.grown {
                widen(&mut row[*at], &self.columns[*at]);
            }
            each(row)
        })
    }

    fn key_of(&self, row: &[Value]) -> Vec<KeyPart> {
        self.keys.iter().map(|at| KeyPart::of(&row[*at])).collect()
    }

    fn compare(&self, a: &[Value], b: &[Value]) -> Ordering {
        self.sort
            .iter()
            .map(|(at, comparison)| comparison.compare(&a[*at], &b[*at]))
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    }

    fn changed(&self, mut row: Vec<Value>, updated: &mut u64) -> Vec<Value> {
        if self.matches.as_ref().is_some_and(|filter| filter.matches(|i| &row[i])) {
            *updated += 1;
            self.set_in(&mut row);
        }
        row
    }

    /// Sets the columns in a row. A value set in a column masked in some rows only replaces the row's value in either
    /// of its columns; the writer then masks it, or not.
    fn set_in(&self, row: &mut [Value]) {
        for unmasked in &self.emptied {
            row[*unmasked] = Value::Null;
        }
        for (column, value) in &self.set {
            row[*column] = value.clone();
        }
    }

    /// The filter of the rows `set` moves; `None` for every row.
    fn moving_filter(&self) -> Option<&Json> {
        let filter = self.changes.set_where.as_ref();
        filter.filter(|filter| !matches!(filter, Json::Object(members) if members.is_empty()))
    }

    /// Whether every row is sorted: for a new order, or when `set` moves more rows than are held. The table as it is does
    /// not know the fields it is given, which the filter may name, nor the values a mask that goes kept in another column,
    /// so it cannot count them then.
    fn sorts_all(&self, table: &Table) -> Result<bool> {
        let unknown = !self.grown.is_empty() || self.masks.joins_values();
        Ok(self.sorts || (self.moves && (unknown || table.count(self.moving_filter())? > MOVED_ROWS)))
    }

    /// Writes the table's rows with the changes made, as the JavaScript library writes them.
    fn write<W: std::io::Write>(&self, table: &Table, writer: &mut Writer<W>) -> Result<Updated> {
        let mut done = Updated::default();
        // The upserted rows by key: the last of each key is kept, in the order the keys first came.
        let mut pending: Vec<(Vec<Value>, bool)> = Vec::new();
        let mut by_key: HashMap<Vec<KeyPart>, usize> = HashMap::new();
        for row in &self.changes.upsert {
            let row = self.given(row);
            match by_key.entry(self.key_of(&row)) {
                Entry::Occupied(at) => pending[*at.get()].0 = row,
                Entry::Vacant(new) => {
                    new.insert(pending.len());
                    pending.push((row, false));
                }
            }
        }
        let deleted = |row: &[Value]| self.deletes.as_ref().is_some_and(|filter| filter.matches(|i| &row[i]));
        let written = writer.row_count();
        let sorts_all = self.sorts_all(table)?;
        if self.sort.is_empty() || sorts_all {
            let mut sorter = (sorts_all && !self.target.is_empty()).then(|| RowSorter::new(&self.columns, self.target.clone()));
            let mut emit = |row| match &mut sorter {
                Some(sorter) => {
                    sorter.add(row)?;
                    writer.row_sorted()
                }
                None => writer.write_row(row),
            };
            self.each_row(table, &Query::default(), |row| {
                let hit = if by_key.is_empty() { None } else { by_key.get(&self.key_of(&row)).copied() };
                match hit {
                    Some(at) if !pending[at].1 => {
                        pending[at].1 = true;
                        done.updated += 1;
                        emit(pending[at].0.clone())
                    }
                    Some(_) => {
                        done.deleted += 1;
                        Ok(())
                    }
                    None if deleted(&row) => {
                        done.deleted += 1;
                        Ok(())
                    }
                    None => emit(self.changed(row, &mut done.updated)),
                }
            })?;
            for row in &self.changes.insert {
                emit(self.given(row))?;
            }
            for (row, matched) in &pending {
                if !matched {
                    emit(row.clone())?;
                }
            }
            if let Some(sorter) = sorter {
                writer.all_sorted()?;
                sorter.finish(|row| writer.write_row(row))?;
            }
        } else {
            // A sorted table: rows given, and rows whose sort columns are set, are merged in at their place in the
            // order, after the rows of the file equal to them.
            let mut moved: Vec<Vec<Value>> = Vec::new();
            let matches = self.matches.as_ref();
            if self.moves {
                let filter = self.moving_filter();
                let query = Query {
                    filter: filter.cloned(),
                    ..Query::default()
                };
                self.each_row(table, &query, |row| {
                    let upserted = !by_key.is_empty() && by_key.contains_key(&self.key_of(&row));
                    if !upserted && !deleted(&row) {
                        let mut row = row;
                        self.set_in(&mut row);
                        moved.push(row);
                    }
                    Ok(())
                })?;
            }
            let mut incoming: Vec<Vec<Value>> = self.changes.insert.iter().map(|row| self.given(row)).collect();
            incoming.extend(pending.iter().map(|(row, _)| row.clone()));
            incoming.append(&mut moved);
            let moving = incoming.len() - self.changes.insert.len() - pending.len();
            // A stable sort: rows equal in the order keep the order they were given in.
            incoming.sort_by(|a, b| self.compare(a, b));
            let mut incoming = incoming.into_iter().peekable();
            let mut taken_out = 0;
            self.each_row(table, &Query::default(), |row| {
                while let Some(next) = incoming.next_if(|next| self.compare(next, &row) == Ordering::Less) {
                    writer.write_row(next)?;
                }
                let hit = if by_key.is_empty() { None } else { by_key.get(&self.key_of(&row)).copied() };
                if let Some(at) = hit {
                    if pending[at].1 {
                        done.deleted += 1; // rows of one key collapse into the single upserted row
                    } else {
                        done.updated += 1;
                    }
                    pending[at].1 = true;
                    Ok(())
                } else if deleted(&row) {
                    done.deleted += 1;
                    Ok(())
                } else if self.moves && matches.is_some_and(|filter| filter.matches(|i| &row[i])) {
                    done.updated += 1; // written at its new place, with the rows given
                    taken_out += 1;
                    Ok(())
                } else {
                    writer.write_row(self.changed(row, &mut done.updated))
                }
            })?;
            for row in incoming {
                writer.write_row(row)?;
            }
            // Every row taken out was one gathered, or a row would be lost or written twice.
            if taken_out != moving {
                return Err(Error::Format(format!(
                    "{}: {moving} rows to move were found, and {taken_out} taken out: the file was left as it was",
                    table_place(table.name())
                )));
            }
        }
        done.inserted = self.changes.insert.len() as u64 + pending.iter().filter(|(_, matched)| !matched).count() as u64;
        done.row_count = writer.row_count() - written;
        Ok(done)
    }
}

/// The table's indexes with those `given` in place of their columns' own, in the order of the columns. Whether a kind
/// fits its column the writer checks.
fn indexes_after(table: &Table, given: &[(String, Vec<String>)]) -> Result<Vec<Index>> {
    let mut indexes = table.indexes();
    if given.is_empty() {
        return Ok(indexes);
    }
    let columns = table.columns();
    let place = |name: &str| columns.iter().position(|column| column.name == name);
    for (n, (name, _)) in given.iter().enumerate() {
        if place(name).is_none() {
            return Err(invalid(format!("indexes: unknown column '{name}'")));
        }
        if given[..n].iter().any(|(other, _)| other == name) {
            return Err(invalid(format!("indexes: column '{name}' is there twice")));
        }
    }
    indexes.retain(|index| !given.iter().any(|(name, _)| *name == index.column));
    for (name, kinds) in given {
        indexes.extend(kinds.iter().map(|kind| Index {
            column: name.clone(),
            kind: kind.clone(),
        }));
    }
    indexes.sort_by_key(|index| place(&index.column));
    Ok(indexes)
}

/// Puts null in the fields that the objects of a value have not, because `column` was given them after it was written.
fn widen(value: &mut Value, column: &Column) {
    match value {
        Value::Object(values) => {
            for (value, field) in values.iter_mut().zip(&column.fields) {
                widen(value, field);
            }
            values.resize(column.fields.len(), Value::Null);
        }
        Value::List(items) => {
            if let Some(item) = &column.item {
                for value in items {
                    widen(value, item);
                }
            }
        }
        _ => {}
    }
}

/// Gives each row a query selects, a chunk at a time, to `each`, which may stop the rows with an error.
fn each_row(table: &Table, query: &Query, mut each: impl FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
    let mut cursor = table.cursor(query)?;
    while let Some(rows) = table.next_rows(&mut cursor)? {
        for row in rows {
            each(row)?;
        }
    }
    Ok(())
}

fn table_place(name: &str) -> String {
    if name.is_empty() {
        "The table".to_owned()
    } else {
        format!("Table '{name}'")
    }
}

/// The error, with the table it is in when it is of what was given.
fn in_place(place: &str, error: Error) -> Error {
    match error {
        Error::Validation(message) => invalid(format!("{place}: {message}")),
        other => other,
    }
}

fn message(error: Error) -> String {
    match error {
        Error::Validation(text) | Error::Format(text) | Error::Unsupported(text) | Error::Key(text) => text,
        other => other.to_string(),
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::Unsupported(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that only a file group's directory tells of says the document is online: the settings need an origin.
    #[test]
    fn an_online_page_of_a_file_group_needs_an_origin() {
        let change = |origins: &[&str]| {
            let mut kept = KeptFiles {
                files: vec![crate::files::KeptFile {
                    path: "board.html".into(),
                    media_type: "text/html".into(),
                    groups: vec![crate::files::InGroup {
                        group: "A".into(),
                        actions: Vec::new(),
                        page: Json::parse(r#"{"title":"Board","online":"required"}"#),
                    }],
                }],
                shapes: Vec::new(),
            };
            let package = Package {
                allowed_origins: origins.iter().map(|origin| (*origin).to_owned()).collect(),
                ..Package::default()
            };
            let update = Update {
                package: Some(package),
                ..Update::default()
            };
            {
                let names = [String::new()];
                let plan = TablePlan::new(&names, &[], &[], &[]).unwrap();
                change_document(&mut kept, None, &names, &plan, update.package.as_ref(), &update)
            }
        };
        assert!(matches!(change(&[]), Err(Error::Validation(message)) if message.contains("page.online needs allowedOrigins")));
        change(&["https://api.example.com"]).unwrap();
    }
    use crate::value::Column;

    /// The reader features the core writes are kept; every other writer feature makes it refuse the file.
    #[test]
    fn writer_features_the_core_does_not_keep() {
        let features = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<String>>();
        assert_eq!(not_kept(&features(&[])), None);
        assert_eq!(not_kept(&features(&["index-deltas", "nested-columns"])), None);
        assert_eq!(not_kept(&features(&["nested-columns", "edit-limits"])), Some("edit-limits"));
        assert_eq!(not_kept(&features(&["file-locks"])), Some("file-locks"));
        assert_eq!(not_kept(&features(&["masked-columns", "index-deltas"])), Some("masked-columns"));
        assert_eq!(not_kept(&features(&["zstd"])), Some("zstd"));
    }

    const OWNER: &str = "jzk1-VXPWyw_by-nd5ZetTtzL4CmAjurRr_JU2M1CHKFSLPsbAVr5";

    fn limit(columns: &[&str]) -> EditLimit {
        EditLimit {
            columns: Some(columns.iter().map(|name| (*name).to_owned()).collect()),
            add: Some(false),
            delete: None,
        }
    }

    /// What a key may send back (spec 7.9.1) stays as it was, also when its grant is given again without a limit; an
    /// empty limit takes it away, and a file whose last limit went no longer names the feature.
    #[test]
    fn a_keys_limit_is_kept() {
        let keys: Vec<String> = (0..2).map(|_| crate::generate_access_key(OWNER).unwrap()).collect();
        let grant = |n: usize, edit: Option<EditLimit>| Grant {
            key: keys[n].clone(),
            edit,
            ..Grant::default()
        };
        let column = Column {
            name: "note".into(),
            column_type: Type::String,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let options = WriteOptions {
            key: Some(OWNER.into()),
            access: Some(Access {
                grants: vec![grant(0, Some(limit(&["note"]))), grant(1, None)],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let path = std::env::temp_dir().join(format!("jazmin-kept-limit-{}.jzm", std::process::id()));
        fs::write(&path, Writer::new(Vec::new(), vec![column], &options).unwrap().finish().unwrap()).unwrap();
        let features = || Reader::open_path_with(&path, &OpenOptions::key(OWNER)).unwrap().writer_features().to_vec();
        let sent = |n: usize| {
            let reader = Reader::open_path_with(&path, &OpenOptions::key(&keys[n])).unwrap();
            read_limit(reader.sender().unwrap().edit.as_ref(), reader.has_edit_limits().unwrap()).unwrap()
        };
        let before = Some((Some(vec!["note".to_owned()]), Some(false), None));
        assert_eq!((sent(0), sent(1)), (before.clone(), None));
        let updated = |grants: Vec<Grant>| {
            let given = Update {
                key: Some(OWNER.into()),
                grants,
                ..Update::default()
            };
            update(&path, &given).unwrap();
        };
        updated(Vec::new());
        assert_eq!((sent(0), sent(1), features()), (before.clone(), None, vec!["edit-limits".to_owned()]));
        updated(vec![grant(0, None)]);
        assert_eq!((sent(0), features()), (before, vec!["edit-limits".to_owned()]));
        updated(vec![grant(0, Some(EditLimit::default()))]);
        assert_eq!((sent(0), features()), (None, Vec::new()));
        fs::remove_file(&path).unwrap();
    }

    /// A limit that was lost or cannot be read is not made into none, and a grant with a member that cannot be read is
    /// not made again without it.
    #[test]
    fn what_cannot_be_read_of_a_grant_is_not_widened() {
        let key = crate::generate_access_key(OWNER).unwrap();
        let directory = |rest: &str| Json::parse(&format!(r#"{{"grants":[{{"key":"{key}",{rest}}}]}}"#)).unwrap();
        let whole = r#""rows":["A"],"columns":"*""#;
        let none = Update::default();
        for (rest, limits) in [("", true), (r#","edit":{"cols":[]}"#, true), (r#","edit":[]"#, false)] {
            let found = directory(&format!("{whole}{rest}"));
            assert!(matches!(grants_after(&found, limits, &none), Err(Error::Unsupported(text)) if text.contains("grant the key again")));
            // Granted again with a limit, or revoked, it is settled.
            let again = Update {
                grants: vec![Grant {
                    key: key.clone(),
                    edit: Some(limit(&[])),
                    ..Grant::default()
                }],
                ..Update::default()
            };
            assert_eq!(grants_after(&found, limits, &again).unwrap().0[0].edit, Some(limit(&[])));
            let gone = Update {
                revoke: vec![key.clone()],
                ..Update::default()
            };
            assert!(grants_after(&found, limits, &gone).unwrap().0.is_empty());
        }
        for rest in [
            r#""columns":"*""#,
            r#""rows":["A"]"#,
            r#""rows":"all","columns":"*""#,
            r#""rows":["A",1],"columns":"*""#,
            r#""rows":["A"],"columns":"*","files":7"#,
            r#""rows":["A"],"columns":"*","expires":"soon""#,
            r#""rows":["A"],"columns":"*","expires":7"#,
            r#""rows":["A"],"columns":"*","mode":"online""#,
            r#""rows":["A"],"columns":"*","mode":"online","share":"AAAA""#,
            r#""rows":["A"],"columns":"*","mode":"other""#,
            r#""rows":["A"],"columns":"*","mode":1"#,
        ] {
            assert!(matches!(grants_after(&directory(rest), false, &none), Err(Error::Format(_))), "{rest}");
        }
        assert!(matches!(grants_after(&Json::parse("{}").unwrap(), false, &none), Err(Error::Format(_))));
        let kept = grants_after(&directory(r#""rows":["A"],"columns":["*"],"files":"*","label":"Ann""#), false, &none)
            .unwrap()
            .0;
        let expected = Grant {
            key: key.clone(),
            rows: Granted::Named(vec!["A".into()]),
            columns: Granted::Named(vec!["*".into()]),
            files: Some(Granted::All),
            label: Some("Ann".into()),
            ..Grant::default()
        };
        assert_eq!(format!("{kept:?}"), format!("{:?}", [expected]));
        assert_eq!(kept[0].key, key);
    }

    /// The metadata given is merged into the file's: members replaced in their place, new ones added at the end.
    #[test]
    fn metadata_is_merged() {
        let json = |text: &str| Json::parse(text).unwrap();
        let merged = |file: &str, given: Option<&str>| format!("{:?}", merged_metadata(&json(file), given.map(json).as_ref()).unwrap());
        assert_eq!(merged("{}", None), "None");
        assert_eq!(
            merged(r#"{"a":1,"b":2}"#, Some(r#"{"b":null,"c":3}"#)),
            format!("{:?}", Some(json(r#"{"a":1,"b":null,"c":3}"#)))
        );
        assert_eq!(merged(r#"{"a":1}"#, None), format!("{:?}", Some(json(r#"{"a":1}"#))));
        assert!(matches!(merged_metadata(&json("{}"), Some(&json("[1]"))), Err(Error::Validation(_))));
    }

    /// An owner directory's locks that cannot be read are refused, not written again without a part of them.
    #[test]
    fn damaged_locks_are_refused() {
        let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let good = format!(r#"{{"id":"a","kind":"both","salt":"AAAAAAAAAAAAAAAAAAAAAA==","iterations":1000,"key":"{key}","secret":"{key}"}}"#);
        let kept = |locks: &str| kept_locks(&Json::parse(&format!(r#"{{"locks":{locks}}}"#)).unwrap());
        assert_eq!(kept(&format!("[{good}]")).unwrap().len(), 1);
        assert!(kept_locks(&Json::parse("{}").unwrap()).unwrap().is_empty());
        let without = |part: &str, instead: &str| {
            assert!(good.contains(part), "{part}");
            format!("[{}]", good.replace(part, instead))
        };
        for damaged in [
            "{}".to_owned(),
            "[7]".to_owned(),
            format!("[{good},{good}]"),
            without(r#""id":"a","#, ""),
            without("both", "voice"),
            without("AAAAAAAAAAAAAAAAAAAAAA==", "AAAA"),
            without(r#""iterations":1000,"#, ""),
            without("1000", "\"many\""),
            without(&format!(r#""key":"{key}","#), ""),
            without(&format!(r#","secret":"{key}""#), ""),
            without(&format!(r#""secret":"{key}""#), r#""secret":"AAAA""#),
        ] {
            assert!(matches!(kept(&damaged), Err(Error::Format(_))), "{damaged}");
        }
    }

    /// A mask that is lost is not left out: the column would be open to the keys that were given it masked.
    #[test]
    fn lost_masks_are_refused() {
        let features = ["file-locks".to_owned(), "masked-columns".to_owned()];
        let listed = |masks: &str, granted: &str, masked: bool| {
            let directory = format!(r#"{{{masks}"grants":[{{"columns":["*"]}},{{"columns":["*"]{granted}}}]}}"#);
            listed_masks(&Json::parse(&directory).unwrap(), if masked { &features } else { &[] }).map(|masks| masks.len())
        };
        let mask = r#""masks":[{"group":"mask.a"}],"#;
        assert_eq!(listed("", "", false).unwrap(), 0);
        assert_eq!(listed(mask, r#","maskedColumns":["mask.a"]"#, true).unwrap(), 1);
        for (masks, granted, masked) in [
            ("", "", true),
            (r#""masks":[],"#, "", true),
            (r#""masks":{},"#, "", false),
            ("", r#","maskedColumns":["mask.a"]"#, false),
            (mask, r#","maskedColumns":["mask.a","mask.b"]"#, true),
            (mask, r#","maskedColumns":[7]"#, true),
        ] {
            assert!(matches!(listed(masks, granted, masked), Err(Error::Format(_))), "{masks} {granted}");
        }
    }

    /// A grant of a file with masked columns names their groups apart (spec 7.6.8).
    #[test]
    fn a_grants_masked_columns_are_kept() {
        let columns = |members: &str| {
            let grant = Json::parse(&format!(r#"{{"rows":"*",{members}}}"#)).unwrap();
            kept_grant(&grant, "a key").map(|grant| grant.columns)
        };
        let named = |names: &[&str]| Granted::Named(names.iter().map(|name| (*name).to_owned()).collect());
        assert_eq!(columns(r#""columns":["*"]"#).unwrap(), named(&["*"]));
        assert_eq!(columns(r#""columns":["*"],"maskedColumns":["mask.a"]"#).unwrap(), named(&["*", "mask.a"]));
        assert_eq!(
            columns(r#""columns":["*"],"maskedColumns":["mask.a"],"allColumns":true"#).unwrap(),
            Granted::All
        );
        assert_eq!(columns(r#""columns":["*"],"allColumns":false"#).unwrap(), named(&["*"]));
        for damaged in [
            r#""maskedColumns":["mask.a"]"#,
            r#""columns":["*"],"maskedColumns":"*""#,
            r#""columns":["*"],"maskedColumns":[7]"#,
            r#""columns":"*","maskedColumns":["mask.a"]"#,
            r#""columns":["*"],"allColumns":"yes""#,
        ] {
            assert!(columns(damaged).is_err(), "{damaged}");
        }
    }

    fn scalar(name: &str, column_type: Type) -> Column {
        Column {
            name: name.into(),
            column_type,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }
    }

    /// compact with `regroup` writes each partition's rows together: in a file shared with access keys every append
    /// starts a chunk per partition, so small syncs leave each partition in many chunks (USER-GUIDE 17.4); a plain
    /// compact keeps them, and regroup merges each partition into as few chunks as its rows need, as the JavaScript and
    /// .NET libraries do with `compact({ regroup: true })`.
    #[test]
    fn compact_regroups_a_partitions_rows() {
        let owner = crate::generate_key().unwrap();
        let grant = |rows: &str| Grant {
            key: crate::generate_access_key(&owner).unwrap(),
            rows: Granted::Named(vec![rows.to_owned()]),
            columns: Granted::All,
            ..Grant::default()
        };
        let options = WriteOptions {
            key: Some(owner.clone()),
            access: Some(Access {
                partition_by: Some("person".into()),
                grants: vec![grant("ann"), grant("ben")],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let path = std::env::temp_dir().join(format!("jazmin-regroup-{}.jzm", std::process::id()));
        let row = |person: &str, visit: i64| vec![Value::String(person.into()), Value::Int(visit)];
        let mut writer = Writer::new(Vec::new(), vec![scalar("person", Type::String), scalar("visit", Type::Int)], &options).unwrap();
        writer.write_row(row("ann", 0)).unwrap();
        writer.write_row(row("ben", 0)).unwrap();
        fs::write(&path, writer.finish().unwrap()).unwrap();
        for day in 1..=5 {
            let given = crate::append::Append {
                insert: vec![row("ann", day), row("ben", day)],
                key: Some(owner.clone()),
                ..crate::append::Append::default()
            };
            crate::append::append(&path, &given).unwrap();
        }
        let read = || Reader::open_path_with(&path, &OpenOptions::key(&owner)).unwrap();
        let chunks = || read().table(None).unwrap().definition().chunk_count;
        let persons = || {
            let reader = read();
            let table = reader.table(None).unwrap();
            let mut out = Vec::new();
            each_row(&table, &Query::default(), |row| {
                out.push(row[0].clone());
                Ok(())
            })
            .unwrap();
            out
        };
        assert_eq!(chunks(), 12, "two partitions, a chunk each in the write and in each of five appends");
        let before = persons();
        // A plain compact rewrites the rows as they are: still a chunk per partition per sync, the rows interleaved.
        compact(
            &path,
            &Update {
                key: Some(owner.clone()),
                ..Update::default()
            },
        )
        .unwrap();
        assert_eq!(chunks(), 12, "a plain compact does not regroup");
        assert_eq!(persons(), before, "a plain compact keeps the rows in the order they are");
        // Regroup writes each partition's rows together: one chunk for ann, one for ben, ann's rows then ben's.
        let done = compact(
            &path,
            &Update {
                key: Some(owner.clone()),
                regroup: true,
                ..Update::default()
            },
        )
        .unwrap();
        assert_eq!(chunks(), 2, "each partition's rows gathered into a chunk of its own");
        assert_eq!(done.tables[0].1.row_count, 12);
        let grouped = persons();
        let ann = vec![Value::String("ann".into()); 6];
        let ben = vec![Value::String("ben".into()); 6];
        assert_eq!(grouped, [ann, ben].concat(), "each partition's rows together");
        fs::remove_file(&path).unwrap();
    }

    /// A grant whose time has passed is left out when a file shared with access keys is rewritten (spec 7.7), and the
    /// count is reported, as the JavaScript and .NET libraries report `expiredGrantsRemoved`.
    #[test]
    fn compact_reports_the_grants_it_drops_for_expiry() {
        let owner = crate::generate_key().unwrap();
        let grant = |expires: Option<i64>| Grant {
            key: crate::generate_access_key(&owner).unwrap(),
            rows: Granted::All,
            columns: Granted::All,
            expires,
            ..Grant::default()
        };
        let options = WriteOptions {
            key: Some(owner.clone()),
            // Written as of 2001, so the two grants that end in 2008 and 2014 are kept now (their time was still to come
            // then); by the time it is compacted their time has passed, and they are dropped.
            created: Some(1_000_000_000_000),
            access: Some(Access {
                grants: vec![grant(None), grant(Some(1_200_000_000_000)), grant(Some(1_400_000_000_000))],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let path = std::env::temp_dir().join(format!("jazmin-expired-{}.jzm", std::process::id()));
        let mut writer = Writer::new(Vec::new(), vec![scalar("id", Type::Int)], &options).unwrap();
        writer.write_row(vec![Value::Int(1)]).unwrap();
        fs::write(&path, writer.finish().unwrap()).unwrap();
        let done = compact(
            &path,
            &Update {
                key: Some(owner.clone()),
                ..Update::default()
            },
        )
        .unwrap();
        assert_eq!(done.expired_grants_removed, 2, "the two grants whose time had passed");
        // A file that is not shared has no grants: none are dropped.
        let plain = std::env::temp_dir().join(format!("jazmin-expired-plain-{}.jzm", std::process::id()));
        let mut writer = Writer::new(
            Vec::new(),
            vec![scalar("id", Type::Int)],
            &WriteOptions {
                key: Some(owner.clone()),
                ..WriteOptions::default()
            },
        )
        .unwrap();
        writer.write_row(vec![Value::Int(1)]).unwrap();
        fs::write(&plain, writer.finish().unwrap()).unwrap();
        let done = compact(
            &plain,
            &Update {
                key: Some(owner.clone()),
                ..Update::default()
            },
        )
        .unwrap();
        assert_eq!(done.expired_grants_removed, 0, "a file that is not shared drops no grants");
        fs::remove_file(&path).unwrap();
        fs::remove_file(&plain).unwrap();
    }

    /// rotate_owner_key writes the new version as of the same instant it checks the grants against (spec 7.7), so a
    /// grant keeps a key slot exactly when it is reissued a new key. Were the reissue and the write to read the clock
    /// apart, a grant expiring in between would be handed a key that opens nothing. (Parity with the JavaScript and
    /// .NET libraries, which pin `now` for both; review UC-F2.)
    #[test]
    fn rotate_owner_key_reissues_exactly_the_grants_it_keeps() {
        let owner = crate::generate_key().unwrap();
        let day = 86_400_000_i64;
        let t0 = 1_600_000_000_000_i64; // a fixed instant (2020), long before the real clock
        let grant = |expires: Option<i64>| Grant {
            key: crate::generate_access_key(&owner).unwrap(),
            rows: Granted::All,
            columns: Granted::All,
            expires,
            ..Grant::default()
        };
        let options = WriteOptions {
            key: Some(owner.clone()),
            created: Some(t0 - day),
            access: Some(Access {
                grants: vec![grant(None), grant(Some(t0 + day)), grant(Some(t0 - 1))],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let path = std::env::temp_dir().join(format!("jazmin-rotate-pin-{}.jzm", std::process::id()));
        let mut writer = Writer::new(Vec::new(), vec![scalar("id", Type::Int)], &options).unwrap();
        writer.write_row(vec![Value::Int(1)]).unwrap();
        fs::write(&path, writer.finish().unwrap()).unwrap();

        // Rotate as of t0: the never-ending grant and the one ending a day later are kept; the one that ended a moment
        // ago is dropped. The write happens as of t0 too, so every key handed back opens the file, read as of t0.
        let done = rotate_owner_key_at(&path, &owner, None, t0).unwrap();
        assert_eq!(done.access_keys.len(), 2, "the grant whose time had passed is not reissued");
        for reissued in &done.access_keys {
            let mut options = OpenOptions::key(&reissued.key);
            options.access_state = crate::access::AccessState::Off;
            options.now = Some(t0);
            assert!(
                Reader::open_path_with(&path, &options).is_ok(),
                "a reissued key must open the rotated file - it would not, were the reissue and the write to read the clock apart",
            );
        }
        fs::remove_file(&path).unwrap();
    }
}
