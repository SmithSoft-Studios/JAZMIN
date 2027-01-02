//! Writing a file (spec 4, 5.3, 6.1 to 6.4, 11.1): rows in, one chunk of them in memory at a time.
//!
//! Values are kept by column until a chunk is full, then
//! encoded the way the specification allows that takes the fewest bytes (differences for numbers that run, scaled
//! integers for floats with few digits, a dictionary for text that repeats), with the chunk's statistics, so that
//! readers skip chunks a filter rules out. A list or an object keeps its parts in columns of their own (spec 5.4),
//! with the statistics of each part. The table's indexes (spec 8) are built as the rows come and written when the
//! file is finished, and a table may declare the order of its rows (spec 6.7). A file is written with no key, with a
//! key or a password (spec 7.2 to 7.5), or shared with access keys (spec 7.6): then each chunk holds rows of one
//! partition, in a part for each column group, and the file ends with its key slots and its owner's signature.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::access;
use crate::bytes::crc32;
use crate::catalog::SectionRef;
use crate::crypto::{self, Secret};
use crate::decimal::{compare_text, is_decimal_text};
use crate::error::{Error, Result};
use crate::json::Json;
use crate::keys::{self, AccessKeys, AnyKey, FileKeys, Group, Keys, Scope};
use crate::order::{describe, Comparison, SortKey};
use crate::reader::{Index, Reader};
use crate::section::ENVELOPE_SIZE;
use crate::value::{Column, Type, Value, MAX_DATE_MS, MIN_DATE_MS};
use crate::write_index::{Postings, SortedBuilder, TrigramBuilder, PAGE_BYTES};

const MAGIC: &[u8; 4] = b"JZM1";
const PREAMBLE_SIZE: usize = 64;
const TRAILER_SIZE: usize = 44;
/// Stream flags and encodings (spec 5.3).
const HAS_NULLS: u8 = 0x10;
const PLAIN: u8 = 0;
const DELTA: u8 = 1;
const DICTIONARY: u8 = 2;
const BITMAP: u8 = 3;
const SCALED: u8 = 4;
const NESTED: u8 = 5;
/// How many levels of lists and objects a column may hold below it (spec 5.1).
const MAX_NESTING_DEPTH: usize = 64;
/// The reader feature of a file with a list or an object column (spec 12).
const NESTED_COLUMNS: &str = "nested-columns";
/// The reader feature of a file with compact sorted indexes (spec 8.1, encoding 1).
pub(crate) const INDEX_DELTAS: &str = "index-deltas";
/// The most digits after the point a float is written with as a scaled integer; and the largest such integer.
const MAX_WRITE_SCALE: usize = 15;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
/// A text bound of statistics is at most this many UTF-16 code units (spec 6.4).
const MAX_TEXT_BOUND: usize = 64;
/// Catalog sections with fewer raw bytes than this are stored as they are: compressing them saves nothing.
const TINY_SECTION: usize = 256;
/// The default column group, and the partition of a table that has no partition column (spec 6.2, 6.3).
const DEFAULT_GROUP: &str = "*";
const WHOLE_TABLE: &str = "*";
/// A table lists this many partitions in the header; more are listed in a section of their own (spec 6.3).
const INLINE_PARTITIONS: usize = 64;
/// A column group's name is this long at most (spec 7.6.2).
const MAX_GROUP_NAME: usize = 64;

/// How sections are compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// Stored as they are.
    None,
    /// DEFLATE (RFC 1951). A section that it does not make smaller is stored as it is.
    Deflate,
}

/// How a file is written.
#[derive(Clone)]
pub struct WriteOptions {
    /// The most rows of a chunk. A filter reads whole chunks, and a reader holds one in memory.
    pub chunk_rows: usize,
    /// A chunk is also ended when its values are about this many bytes, text counted by its UTF-16 units and the rest
    /// by about what it takes, as the JavaScript and .NET writers count them, so that the three end chunks at the same
    /// rows.
    pub chunk_bytes: usize,
    pub codec: Codec,
    /// The effort of compression, 0 to 10.
    pub level: u8,
    /// The file's metadata, a JSON object. `None`: an empty object.
    pub metadata: Option<Json>,
    /// Links between the file's tables (spec 6.6), kept in its metadata as `jazmin.links`: checked against the tables
    /// (each table and column there, and the columns it pairs of the same type). `None`: the metadata as given.
    pub links: Option<Vec<crate::links::Link>>,
    /// When the file was made, in milliseconds since 1970-01-01T00:00Z. `None`: now.
    pub created: Option<i64>,
    /// An optional note for this version (spec 11.3), for example what produced the file. `None`: no note. On a full
    /// write it is version 0's note; an append gives its own note through [`Append::note`].
    pub note: Option<String>,
    /// The settings of the document the file's embedded files make (spec 6.8). `None`: none.
    pub package: Option<Package>,
    /// Export shapes the file keeps by name (spec 6.8), for viewers and tools to offer. Each is checked against
    /// the tables when the writer is made.
    pub shapes: Vec<SaveShape>,
    /// Locks on stored files (spec 6.8.1), in a file shared with access keys: a file names its lock with
    /// [`StoreFile::lock`], and a key that sees it reads it only once the lock is opened. The owner key opens every
    /// lock.
    pub locks: Vec<FileLock>,
    /// The key the file is encrypted with (spec 7), as text: `jzk1-...`, from [`generate_key`](crate::generate_key)
    /// or the other libraries. Whoever has it reads the file; without it nothing of the file is read.
    pub key: Option<String>,
    /// A password to encrypt the file with, in place of a key.
    pub password: Option<String>,
    /// How many rounds make the key from the password (PBKDF2, spec 7.2): 1,000 to 10,000,000, and 600,000 when
    /// not given. More rounds make each guess at the password slower, and opening the file too.
    pub kdf_iterations: u32,
    /// The table's indexes (spec 8): `sorted` on a column that has an order (bool, int, float, decimal, string,
    /// datetime), `trigram` on a string column, for filters that look for text inside it.
    pub indexes: Vec<Index>,
    /// Sorted indexes with their keys as differences from the key before (spec 8.1, encoding 1): much smaller on whole
    /// numbers and dates. Readers from JAZMIN 1.2 on read them; older ones refuse the file, which names the reader
    /// feature `index-deltas`.
    pub compact_indexes: bool,
    /// The columns the rows come sorted by (spec 6.7), nulls first: a row that breaks the order is refused. A
    /// reader finds the first column's values from the chunks' statistics, so a sorted index on it is not written.
    pub sorted_by: Vec<String>,
    /// The order, in place of `sorted_by`, when it compares text in other ways (spec 6.7): string columns ignoring
    /// case and accents, with the numbers inside them by value, or both ([`SortKey`](crate::SortKey)). A row that
    /// breaks it is refused. The file keeps the keys before the first that is not plain as its `sorted_by` as well,
    /// for readers that don't know these orders.
    pub sort: Vec<crate::SortKey>,
    /// Makes the file access-controlled (spec 7.6): `key` is then its owner key, and each access key that is
    /// granted here opens the partitions and the column groups of its grant, and nothing else. `None`: a file that
    /// whoever has its key or password reads whole.
    pub access: Option<Access>,
    /// In a shared file whose rows come with their partitions mixed: the rows are stored grouped by partition, so
    /// that chunks stay full instead of ending at nearly every row (a chunk holds one partition's rows). The file then
    /// keeps them in another order than they came in, the order the JavaScript and .NET libraries' `regroup` keeps:
    /// rows are held back by partition, and a partition's are written once they fill a chunk; when 65,536 rows, or
    /// about 16 MiB, are held, the partitions holding the most are written until half of that is held; the rest at
    /// the end of the table, the partition held first first. A table with a sort order must have none, or one that
    /// starts with its partition column (its rows are grouped already).
    pub regroup: bool,
}

/// A file to store in the file (spec 6.8), for [`Writer::add_file`]: where it is in the file, and what it is.
#[derive(Clone, Debug, Default)]
pub struct StoreFile {
    /// Its path in the file: relative, with `/` between its parts, 1 to 1024 characters, with no empty part and no
    /// `.`, `..` or backslash. A path is stored once.
    pub path: String,
    /// Its media type, such as `text/html`. `None`: from the path's extension, `application/octet-stream` for one
    /// that is not known.
    pub media_type: Option<String>,
    /// The groups that may see the file (spec 6.8): names of 1 to 256 characters. Empty, or with `*` among them:
    /// everyone who opens the file.
    pub groups: Vec<String>,
    /// What viewers may do with the file: `open`, `save`, `print`, `pdf`, `image` and `list`, each allowed or not.
    /// One that is not named is allowed. These steer viewers: whoever opens the file can read what it stores.
    pub actions: Vec<(String, bool)>,
    /// The page settings for PDFs made of this file. They are stored as its `pdf` action, which is then allowed:
    /// `actions` must not name `pdf` as well.
    pub pdf: Option<PdfSettings>,
    /// Shared files (access-controlled) only: actions for some of the file's groups, in place of `actions` for
    /// those groups (spec 6.8). Each entry is a group name (one of `groups`) with that group's actions in the same
    /// shape as the pair (`actions`, `pdf`). A key that sees the file through several groups may do what any of
    /// them allows; the owner reads each group's actions back. A group not named here keeps the file's `actions`.
    /// Empty: none. Giving this (or `page`) for a file that is not shared is refused.
    pub group_actions: Vec<(String, GroupFileActions)>,
    /// Shared files (access-controlled) only: the file is a page of the document that only its groups' keys know
    /// of (spec 6.8), shown as a tab after [`Package::pages`], by [`GroupPage::order`]. The page is the file
    /// itself. A page every key may know of goes in [`Package::pages`] instead. `None`: the file is not a page.
    pub page: Option<GroupPage>,
    /// The id of the lock (one of [`WriteOptions::locks`]) that must be opened before the file is read (spec
    /// 6.8.1). `None`: none. The same bytes under another lock, or none, are stored again.
    pub lock: Option<String>,
}

/// A lock on stored files (spec 6.8.1): what opens it is a password, an unlock token from the owner's key
/// service, or both. One lock may lock several files: one password or token opens them all.
#[derive(Clone)]
pub struct FileLock {
    /// Its id: 1 to 64 characters, once among the file's locks. Viewers show it.
    pub id: String,
    /// The password that opens it. Whoever has the file and a key that sees a locked file can try passwords
    /// against it as fast as PBKDF2 allows: give a long one.
    pub password: Option<String>,
    /// The unlock token (`jzf1-...`, from [`generate_file_unlock_token`](crate::generate_file_unlock_token)) that
    /// opens it: the lock is then an online one, whose secret is not in the file. Keep it: a file written again
    /// with the same token is opened by the tokens already given out.
    pub unlock_token: Option<String>,
    /// An unlock token opens it. Given with `unlock_token` by itself; in an update, set it without one to go on with
    /// the token the lock has, so that those already given out still open it.
    pub online: bool,
    /// The PBKDF2 rounds for the password: 1000 to 10,000,000.
    pub iterations: u32,
    /// The key service where viewers get the unlock token (spec 6.8.2), when it is not the file's
    /// ([`Package::key_service`]): an https address. Only for a lock that takes an unlock token. In an update a lock
    /// given again keeps the one it had when this is `None`; empty text takes it away.
    pub key_service: Option<String>,
}

impl FileLock {
    /// A lock with this id, and nothing yet to open it: give it a password, an unlock token or both.
    pub fn new(id: &str) -> FileLock {
        FileLock {
            id: id.to_owned(),
            password: None,
            unlock_token: None,
            online: false,
            iterations: 600_000,
            key_service: None,
        }
    }
}

/// The password and the token are not printed.
impl std::fmt::Debug for FileLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hidden = |secret: &Option<String>| secret.as_ref().map(|_| "(not shown)");
        f.debug_struct("FileLock")
            .field("id", &self.id)
            .field("password", &hidden(&self.password))
            .field("unlock_token", &hidden(&self.unlock_token))
            .field("online", &self.online)
            .field("iterations", &self.iterations)
            .field("key_service", &self.key_service)
            .finish()
    }
}

/// A lock as the writer keeps it: its key `L`, and for an online lock its secret `S`, which only the owner
/// directory holds (spec 6.8.1).
pub(crate) struct WriterLock {
    id: String,
    kind: crate::locks::LockKind,
    salt: [u8; 16],
    iterations: Option<u32>,
    key: Secret,
    secret: Option<Secret>,
    key_service: Option<String>,
}

impl WriterLock {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
}

/// The locks the owner directory of a file written again lists (spec 6.8.1), each as it is: its salt, its key and, for
/// an online one, its secret, so that the passwords and the unlock tokens given out open the new version.
pub(crate) fn kept_locks(directory: &Json) -> Result<Vec<WriterLock>> {
    let Some(listed) = directory.get("locks") else { return Ok(Vec::new()) };
    let secret = |value: &Json| -> Option<Secret> {
        let mut raw = keys::base64(value.as_str()?)?;
        let secret = <[u8; 32]>::try_from(raw.as_slice()).ok().map(Secret::new);
        raw.fill(0);
        secret
    };
    let kept = |lock: &Json| -> Option<WriterLock> {
        let kind = crate::locks::LockKind::parse(lock.get("kind")?.as_str()?)?;
        let iterations = match lock.get("iterations") {
            Some(rounds) => Some(rounds.as_count().and_then(|rounds| u32::try_from(rounds).ok())?),
            None => None,
        };
        Some(WriterLock {
            id: lock.get("id")?.as_str()?.to_owned(),
            kind,
            salt: keys::base64(lock.get("salt")?.as_str()?)?.try_into().ok()?,
            iterations: if kind.needs_password() { Some(iterations?) } else { None },
            key: secret(lock.get("key")?)?,
            secret: if kind.needs_token() { Some(secret(lock.get("secret")?)?) } else { None },
            key_service: crate::locks::key_service_address(lock.get("keyService")),
        })
    };
    let malformed = || Error::Format("The owner directory's locks are malformed".into());
    let mut locks: Vec<WriterLock> = Vec::new();
    for lock in listed.as_array().ok_or_else(malformed)? {
        let lock = kept(lock).ok_or_else(malformed)?;
        if locks.iter().any(|known| known.id == lock.id) {
            return Err(malformed());
        }
        locks.push(lock);
    }
    Ok(locks)
}

/// What a file shared with access keys keeps of its old version when it is written again (spec 11.1), that a new
/// file has none of.
#[derive(Default)]
pub(crate) struct Carried {
    /// The ids of the keys whose limit is the one the file had: it was checked when it was given, and the keys keep it
    /// as it is (spec 7.9.1), also when their grant or the settings have changed since.
    pub limits: HashSet<[u8; 8]>,
    /// Its locks, without those the update removes.
    pub locks: Vec<WriterLock>,
    /// The ids of the locks the update removes: what they locked is stored again without one.
    pub unlocked: HashSet<String>,
    /// The masked columns, as the owner directory lists them.
    pub masks: Vec<Json>,
    /// How many of the tables are the file's: the first ones. Those after them are new.
    pub tables: usize,
}

/// An address a viewer may contact for unlock tokens (spec 6.8.2): https, or http on a loopback host.
fn key_service(text: &str, place: &str) -> Result<String> {
    crate::locks::key_service_address(Some(&Json::String(text.to_owned()))).ok_or_else(|| {
        invalid(format!(
            "{place} must be an https address without a user name, password or #fragment, such as https://keys.example.com/unlock"
        ))
    })
}

/// Checks the locks given, and makes each one's key with a new salt. One with the id of a lock the file has (`kept`)
/// takes its place; it goes on with its secret and its key service when it says so. Gives all, in the order of their ids.
fn writer_locks(given: &[FileLock], shared: bool, mut kept: Vec<WriterLock>) -> Result<Vec<WriterLock>> {
    use crate::locks::LockKind;
    if given.is_empty() {
        return Ok(kept);
    }
    if !shared {
        return Err(invalid(
            "Locks need a file shared with access keys (spec 6.8.1): with one key or password, that key would open every lock",
        ));
    }
    let mut locks: Vec<WriterLock> = Vec::with_capacity(given.len());
    for lock in given {
        let id = &lock.id;
        let units = id.encode_utf16().count();
        if units == 0 || units > 64 {
            return Err(invalid("A lock id is 1 to 64 characters"));
        }
        if locks.iter().any(|other| other.id == *id) {
            return Err(invalid(format!("Lock '{id}' is given twice")));
        }
        let place = format!("Lock '{id}'");
        let mut had = kept.iter().position(|known| known.id == *id).map(|at| kept.swap_remove(at));
        let had_secret = had.as_mut().and_then(|had| had.secret.take());
        if lock.online && lock.unlock_token.is_none() && had_secret.is_none() {
            return Err(invalid(format!(
                "{place}: it has no unlock token to go on with: give one (generate_file_unlock_token)"
            )));
        }
        let takes_token = lock.online || lock.unlock_token.is_some();
        let kind = match (&lock.password, takes_token) {
            (Some(password), _) if password.is_empty() => return Err(invalid(format!("{place}: the password is empty"))),
            (Some(_), false) => LockKind::Password,
            (None, true) => LockKind::Online,
            (Some(_), true) => LockKind::Both,
            (None, false) => return Err(invalid(format!("{place}: give a password, an unlock token, or both"))),
        };
        let iterations = match &lock.password {
            Some(_) if !KDF_ITERATIONS.contains(&lock.iterations) => {
                return Err(invalid(format!(
                    "{place}: iterations must be from {} to {}",
                    KDF_ITERATIONS.start(),
                    KDF_ITERATIONS.end()
                )))
            }
            Some(_) => Some(lock.iterations),
            None => None,
        };
        let secret = match &lock.unlock_token {
            Some(token) => {
                let mut raw = crate::locks::token_secret(token).map_err(|error| match error {
                    Error::Key(message) => Error::Key(format!("{place}: {message}")),
                    other => other,
                })?;
                let secret: [u8; 32] = raw.as_slice().try_into().expect("a lock's secret is 32 bytes");
                raw.fill(0);
                Some(Secret::new(secret))
            }
            None if lock.online => had_secret,
            None => None,
        };
        let key_service = match &lock.key_service {
            Some(none) if none.is_empty() && had.is_some() => None,
            None if secret.is_some() => had.and_then(|had| had.key_service),
            Some(_) if secret.is_none() => return Err(invalid(format!("{place}: keyService is for locks that take an unlock token"))),
            Some(address) => Some(key_service(address, &format!("{place}: keyService"))?),
            None => None,
        };
        let salt = crypto::random_bytes::<16>()?;
        let from_password = match (&lock.password, iterations) {
            (Some(password), Some(n)) => Some(crypto::password_key(password, &salt, std::num::NonZeroU32::new(n).expect("checked above"))),
            _ => None,
        };
        let key = crate::locks::lock_key(id, &salt, from_password, secret.as_ref().map(Secret::bytes));
        locks.push(WriterLock {
            id: id.clone(),
            kind,
            salt,
            iterations,
            key,
            secret,
            key_service,
        });
    }
    locks.append(&mut kept);
    locks.sort_by(|a, b| crate::files::text_order(&a.id, &b.id));
    Ok(locks)
}

/// An export shape for a file to keep by name (spec 6.8, 10.4), for [`WriteOptions::shapes`].
#[derive(Clone, Debug)]
pub struct SaveShape {
    /// Its name, 1 to 200 characters and not only spaces: no other shape of the file has it.
    pub name: String,
    /// The export shape, a JSON object. It must fit the table it reads and every table it links to.
    pub shape: Json,
    /// What it is for, in at most 2000 characters.
    pub description: Option<String>,
    /// Whether it is the one to offer first: at most one for each of `groups`.
    pub default: bool,
    /// The table the shape reads. `None`: the file's first table.
    pub table: Option<String>,
    /// The file groups whose keys see the shape (spec 6.8), as for a stored file. Empty, or with `*` among them:
    /// everyone who opens the file.
    pub groups: Vec<String>,
}

impl SaveShape {
    /// A shape with its name, for everyone, that reads the first table.
    pub fn new(name: &str, shape: Json) -> SaveShape {
        SaveShape {
            name: name.to_owned(),
            shape,
            description: None,
            default: false,
            table: None,
            groups: Vec::new(),
        }
    }
}

/// The most saved shapes a file keeps.
const MAX_SHAPES: usize = 1000;

/// Checks the shapes to keep against the file's tables (spec 6.8), and gives them as they are stored: in the order
/// of their names, the first table not named, the groups in their standard form.
fn saved_shapes(shapes: &[SaveShape], tables: &[WriteTable]) -> Result<Vec<SaveShape>> {
    if shapes.len() > MAX_SHAPES {
        return Err(invalid(format!("A file keeps at most {MAX_SHAPES} saved shapes")));
    }
    let columns_of = |name: &str| tables.iter().find(|table| table.name == name).map(|table| table.columns.as_slice());
    let mut kept: Vec<SaveShape> = Vec::new();
    let mut defaults: Vec<(String, String)> = Vec::new();
    for (n, shape) in shapes.iter().enumerate() {
        let name = &shape.name;
        if name.trim().is_empty() || name.encode_utf16().count() > 200 {
            return Err(invalid(format!("shapes[{n}]: name must be text of 1 to 200 characters")));
        }
        let place = format!("Saved shape '{name}'");
        if shape.shape.as_object().is_none() {
            return Err(invalid(format!("{place}: the shape must be an object")));
        }
        if shape.description.as_ref().is_some_and(|text| text.encode_utf16().count() > 2000) {
            return Err(invalid(format!("{place}: description must be text of at most 2000 characters")));
        }
        let table = match &shape.table {
            Some(table) if table.is_empty() => return Err(invalid(format!("{place}: table must name a table"))),
            Some(table) if columns_of(table).is_none() => return Err(invalid(format!("{place}: unknown table '{table}'"))),
            Some(table) => table.as_str(),
            None => tables[0].name.as_str(),
        };
        let mut groups: Vec<String> = Vec::new();
        for group in &shape.groups {
            let units = group.encode_utf16().count();
            if units == 0 || units > 256 {
                return Err(invalid(format!("{place}: invalid group name '{group}'")));
            }
            if !groups.contains(group) {
                groups.push(group.clone());
            }
        }
        if groups.is_empty() || groups.iter().any(|group| group == "*") {
            groups = vec!["*".to_owned()];
        }
        groups.sort_by(|a, b| crate::files::text_order(a, b));
        if kept.iter().any(|other| other.name == *name) {
            return Err(invalid(format!("Saved shape '{name}' is given twice")));
        }
        if shape.default {
            for group in &groups {
                if let Some((_, other)) = defaults.iter().find(|(of, _)| of == group) {
                    let whom = if group == "*" { "everyone".to_owned() } else { format!("group '{group}'") };
                    return Err(invalid(format!("Saved shapes '{other}' and '{name}' are both the default for {whom}")));
                }
                defaults.push((group.clone(), name.clone()));
            }
        }
        // It fits the table it reads, and every table it links to (spec 10.4).
        let columns = columns_of(table).unwrap_or_default();
        if let Err(error) = crate::shape::check(columns, &shape.shape, &columns_of) {
            return Err(invalid(format!("{place}: {error}")));
        }
        kept.push(SaveShape {
            name: name.clone(),
            shape: shape.shape.clone(),
            description: shape.description.clone().filter(|text| !text.is_empty()),
            default: shape.default,
            table: Some(table.to_owned()).filter(|table| *table != tables[0].name),
            groups,
        });
    }
    kept.sort_by(|a, b| crate::files::text_order(&a.name, &b.name));
    Ok(kept)
}

/// Whether a document, or one of its pages, needs the network (spec 6.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Online {
    /// It cannot be shown without the network.
    Required,
    /// It uses the network when there is one.
    Optional,
}

/// The margins of a PDF's pages, each a length: `0`, or a number with `px`, `in`, `cm` or `mm`, such as `12mm`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PdfMargin {
    pub top: Option<String>,
    pub right: Option<String>,
    pub bottom: Option<String>,
    pub left: Option<String>,
}

/// Page settings for the PDFs a viewer makes (spec 6.8). What is `None` is left to the viewer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfSettings {
    /// The paper: `A0` to `A6`, `Letter`, `Legal`, `Tabloid` or `Ledger`.
    pub format: Option<String>,
    pub landscape: Option<bool>,
    pub margin: Option<PdfMargin>,
    /// From 0.1 to 2.
    pub scale: Option<f64>,
    pub print_background: Option<bool>,
    /// The page size of the document's own CSS comes before `format`.
    pub prefer_css_page_size: Option<bool>,
}

/// One of a document's pages, which viewers show as tabs (spec 6.8).
#[derive(Clone, Debug, Default)]
pub struct Page {
    /// The stored file that is the page.
    pub path: String,
    /// The text of its tab. It must not be empty.
    pub title: String,
    /// Whether the page needs the network: only in a document with `allowed_origins`.
    pub online: Option<Online>,
    /// The table the page is about: one of the file's tables.
    pub table: Option<String>,
    /// Page settings for PDFs of this page, in place of the document's.
    pub pdf: Option<PdfSettings>,
    /// What viewers may do with the page: `print`, `pdf` and `image`, each allowed or not.
    pub actions: Vec<(String, bool)>,
}

/// A file group's actions for a stored file (spec 6.8), for [`StoreFile::group_actions`]: the same shape as
/// [`StoreFile::actions`] and [`StoreFile::pdf`] together. The flags (`open`, `save`, `print`, `image`, `list`) are
/// each allowed or not, and `pdf` is given as page settings, which must not also be named in `actions`. Empty
/// allows everything for the group.
#[derive(Clone, Debug, Default)]
pub struct GroupFileActions {
    /// The flags the group's actions name, each allowed or not: `open`, `save`, `print`, `image`, `list`. One that
    /// is not named is allowed. `pdf` may be named here (allowed or not) or given as `pdf` below, not both.
    pub actions: Vec<(String, bool)>,
    /// The page settings for PDFs made of this file for the group, stored as its `pdf` action (then allowed).
    pub pdf: Option<PdfSettings>,
}

/// A page of the document in a file group's directory (spec 6.8), for [`StoreFile::page`]: a tab viewers show after
/// [`Package::pages`], by [`GroupPage::order`] (those without one last, then by path). It mirrors [`Page`] but has
/// no `path` of its own — the page is the file [`StoreFile::page`] is set on.
#[derive(Clone, Debug, Default)]
pub struct GroupPage {
    /// The text of its tab. It must not be empty.
    pub title: String,
    /// Whether the page needs the network: only in a document with `allowed_origins`.
    pub online: Option<Online>,
    /// The table the page is about: one of the file's tables.
    pub table: Option<String>,
    /// Page settings for PDFs of this page, in place of the document's.
    pub pdf: Option<PdfSettings>,
    /// What viewers may do with the page: `print`, `pdf` and `image`, each allowed or not.
    pub actions: Vec<(String, bool)>,
    /// Its place among the tabs, after the document's pages. `None`: last (then ordered by path).
    pub order: Option<u32>,
}

/// The settings of the document that a file's embedded files make (spec 6.8), which viewers read.
#[derive(Clone, Debug, Default)]
pub struct Package {
    /// The path of the page that opens first: one of the stored files.
    pub entry: Option<String>,
    /// The document's title.
    pub title: Option<String>,
    /// The origins the document may load from and send to, each as `https://host` or `https://host:port`: a host
    /// name in lower case or an IPv4 address, with nothing after it. Empty: the document reaches nothing outside
    /// the file.
    pub allowed_origins: Vec<String>,
    /// Whether the document may run WebAssembly.
    pub allow_wasm: Option<bool>,
    /// Page settings for the PDFs viewers make of the document.
    pub pdf: Option<PdfSettings>,
    /// Whether the document needs the network: only with `allowed_origins`.
    pub online: Option<Online>,
    /// The document's pages, in the order of their tabs. With pages, `entry` is one of them: the first when it
    /// is not given.
    pub pages: Vec<Page>,
    /// The document's own files, which viewers keep out of their lists of files: stored paths, and folders as a
    /// path that ends in `/`.
    pub files: Vec<String>,
    /// The owner's key service, where viewers get the unlock tokens of the file's online locks (spec 6.8.2):
    /// an https address with no user name, password or `#` part (or http on `localhost`, for tests).
    pub key_service: Option<String>,
    /// What the document may change in the rows of one table (spec 7.9): changes come back as change files.
    pub edit: Option<EditSettings>,
    /// How viewers show the revealed values of masked columns (spec 7.6.8), by column name.
    pub masks: Vec<(String, MaskSettings)>,
}

/// What a document may change in the rows of one table (spec 7.9), stored as the package's `edit`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditSettings {
    /// The table: the first when `None`.
    pub table: Option<String>,
    /// The columns that identify a row: string, int, decimal, datetime or bool columns.
    pub key: Vec<String>,
    /// The columns a change may set, not the key's.
    pub columns: Vec<String>,
    /// Whether rows may be added: every column that can't be empty is then a key column, an editable column or the
    /// partition column.
    pub add: Option<bool>,
    /// Whether rows may be deleted.
    pub delete: Option<bool>,
}

/// How viewers show a masked column's revealed values (spec 7.6.8). Members left out are the viewers' defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MaskSettings {
    /// Where a revealed value shows: in place of the masked value, or in a column of its own.
    pub reveal: Option<Reveal>,
    /// For how long a value shows once revealed: 0 to 86,400 seconds, 0 for no limit.
    pub seconds: Option<u32>,
    /// Whether a revealed value is hidden again when the page is hidden.
    pub when_hidden: Option<bool>,
    /// After how many idle seconds revealed values are hidden again: 0 to 86,400, 0 for never.
    pub idle_seconds: Option<u32>,
    /// Whether exports may give revealed values.
    pub export: Option<bool>,
}

/// Where a masked column's revealed value shows (spec 7.6.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reveal {
    /// In place of the masked value.
    Value,
    /// In a column of its own, beside the masked one.
    Column,
}

/// The types of columns that identify a row in a document's changes (spec 7.9).
const KEY_TYPES: [Type; 5] = [Type::String, Type::Int, Type::Decimal, Type::DateTime, Type::Bool];

/// The edit settings as they are stored, checked on their own: names given once and not empty, a key, columns that
/// are not the key's, and something allowed.
fn edit_json(edit: &EditSettings) -> Result<Json> {
    let names = |list: &[String], what: &str| -> Result<Json> {
        for (n, name) in list.iter().enumerate() {
            if name.is_empty() {
                return Err(invalid(format!("package.edit.{what} must be a list of column names")));
            }
            if list[..n].contains(name) {
                return Err(invalid(format!("package.edit.{what} names a column twice")));
            }
        }
        Ok(Json::Array(list.iter().map(|name| text_json(name)).collect()))
    };
    let mut out = Vec::new();
    if let Some(table) = &edit.table {
        out.push(("table".to_owned(), text_json(table)));
    }
    if edit.key.is_empty() {
        return Err(invalid("package.edit.key: give the column (or columns) that identify a row"));
    }
    out.push(("key".to_owned(), names(&edit.key, "key")?));
    out.push(("columns".to_owned(), names(&edit.columns, "columns")?));
    if let Some(column) = edit.columns.iter().find(|column| edit.key.contains(column)) {
        return Err(invalid(format!("package.edit.columns: '{column}' is a key column, which changes can't alter")));
    }
    for (name, flag) in [("add", edit.add), ("delete", edit.delete)] {
        if let Some(flag) = flag {
            out.push((name.to_owned(), Json::Bool(flag)));
        }
    }
    if edit.columns.is_empty() && edit.add != Some(true) && edit.delete != Some(true) {
        return Err(invalid("package.edit allows nothing: give columns, add or delete"));
    }
    Ok(Json::Object(out))
}

/// The edit settings against the file's tables (spec 7.9): the table and columns exist, the key's columns are of a
/// type that identifies a row, and added rows can set every column that can't be empty.
fn check_edit(edit: &EditSettings, tables: &[WriteTable]) -> Result<()> {
    let table = match &edit.table {
        None => tables.first(),
        Some(name) => tables.iter().find(|table| table.name == *name),
    }
    .ok_or_else(|| {
        invalid(format!(
            "package.edit.table: the file has no table '{}'",
            edit.table.as_deref().unwrap_or_default()
        ))
    })?;
    let column = |name: &str| table.columns.iter().find(|column| column.name == name);
    for key in &edit.key {
        let found = column(key).ok_or_else(|| invalid(format!("package.edit.key: no column '{key}'")))?;
        if !KEY_TYPES.contains(&found.column_type) {
            return Err(invalid(format!(
                "package.edit.key: '{key}' is a {} column; keys are string, int, decimal, datetime or bool columns",
                found.column_type.name()
            )));
        }
    }
    if let Some(name) = edit.columns.iter().find(|name| column(name).is_none()) {
        return Err(invalid(format!("package.edit.columns: no column '{name}'")));
    }
    if edit.add == Some(true) {
        let set = |name: &String| edit.key.contains(name) || edit.columns.contains(name) || table.partition_by.as_ref() == Some(name);
        if let Some(column) = table.columns.iter().find(|column| !column.nullable && !set(&column.name)) {
            return Err(invalid(format!(
                "package.edit.add: column '{}' can't be empty, so added rows must set it: list it in columns",
                column.name
            )));
        }
    }
    Ok(())
}

/// How viewers show masked columns' revealed values, as stored: by column, each setting in its range.
fn masks_json(masks: &[(String, MaskSettings)]) -> Result<Json> {
    let mut out = Vec::new();
    for (n, (column, settings)) in masks.iter().enumerate() {
        if masks[..n].iter().any(|(other, _)| other == column) {
            return Err(invalid(format!("package.masks: '{column}' is there twice")));
        }
        let place = format!("package.masks.{column}");
        let mut members = Vec::new();
        if let Some(reveal) = settings.reveal {
            members.push(("reveal".to_owned(), text_json(if reveal == Reveal::Value { "value" } else { "column" })));
        }
        let seconds = |name: &str, seconds: Option<u32>| -> Result<Option<(String, Json)>> {
            match seconds {
                Some(seconds) if seconds > 86_400 => Err(invalid(format!("{place}.{name}: a whole number of seconds from 0 to 86400"))),
                Some(seconds) => Ok(Some((name.to_owned(), Json::Number(seconds.to_string())))),
                None => Ok(None),
            }
        };
        let flag = |name: &str, flag: Option<bool>| flag.map(|flag| (name.to_owned(), Json::Bool(flag)));
        // In the order the other libraries document them.
        members.extend(seconds("seconds", settings.seconds)?);
        members.extend(flag("whenHidden", settings.when_hidden));
        members.extend(seconds("idleSeconds", settings.idle_seconds)?);
        members.extend(flag("export", settings.export));
        out.push((column.clone(), Json::Object(members)));
    }
    Ok(Json::Object(out))
}

const PDF_FORMATS: [&str; 11] = ["A0", "A1", "A2", "A3", "A4", "A5", "A6", "Letter", "Legal", "Tabloid", "Ledger"];

/// A length of CSS that page settings take: `0`, or digits, with a fraction when wanted, and `px`, `in`, `cm` or `mm`.
fn css_length(text: &str) -> bool {
    if text == "0" {
        return true;
    }
    let Some(number) = ["px", "in", "cm", "mm"].iter().find_map(|unit| text.strip_suffix(unit)) else {
        return false;
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    match number.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(number),
    }
}

/// Whether `text` is an https origin in the one form it is written in: `https://`, a host, and a port when it is
/// not 443. The host is a name of labels of `a-z`, `0-9` and `-` with dots between them, or an IPv4 address as
/// four numbers. This is narrower than what a browser takes as an origin (no IPv6 address, no name that ends in a
/// dot, no `_`): what passes here is an origin for the other libraries too.
fn https_origin(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://") else { return false };
    let (host, port) = match rest.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (rest, None),
    };
    if let Some(port) = port {
        let plain = !port.is_empty() && port.len() <= 5 && !port.starts_with('0') && port.bytes().all(|b| b.is_ascii_digit());
        if !plain || port == "443" || port.parse::<u32>().map_or(true, |port| port > 65535) {
            return false;
        }
    }
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let label = |label: &&str| !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !labels.iter().all(label) {
        return false;
    }
    // A host whose last label is a number is an IPv4 address, which has one form: four numbers of 0 to 255.
    let last = labels[labels.len() - 1];
    let hex = last.strip_prefix("0x").is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()));
    if last.bytes().all(|b| b.is_ascii_digit()) || hex {
        let part = |part: &&str| part.len() <= 3 && (*part == "0" || !part.starts_with('0')) && part.parse::<u8>().is_ok();
        return labels.len() == 4 && labels.iter().all(part);
    }
    true
}

fn text_json(text: &str) -> Json {
    Json::String(text.to_owned())
}

/// Page settings as they are stored, checked. `place` names them in an error.
fn pdf_json(pdf: &PdfSettings, place: &str) -> Result<Json> {
    let mut out = Vec::new();
    if let Some(format) = &pdf.format {
        if !PDF_FORMATS.contains(&format.as_str()) {
            return Err(invalid(format!("{place}.format: '{format}' is not one of {}", PDF_FORMATS.join(", "))));
        }
        out.push(("format".to_owned(), text_json(format)));
    }
    if let Some(landscape) = pdf.landscape {
        out.push(("landscape".to_owned(), Json::Bool(landscape)));
    }
    if let Some(margin) = &pdf.margin {
        let mut sides = Vec::new();
        for (side, length) in [
            ("top", &margin.top),
            ("right", &margin.right),
            ("bottom", &margin.bottom),
            ("left", &margin.left),
        ] {
            let Some(length) = length else { continue };
            if !css_length(length) {
                return Err(invalid(format!(
                    "{place}.margin.{side}: '{length}' must be a length such as 12mm, 1cm, 0.5in or 20px"
                )));
            }
            sides.push((side.to_owned(), text_json(length)));
        }
        out.push(("margin".to_owned(), Json::Object(sides)));
    }
    if let Some(scale) = pdf.scale {
        if !(0.1..=2.0).contains(&scale) {
            return Err(invalid(format!("{place}.scale must be a number from 0.1 to 2")));
        }
        out.push(("scale".to_owned(), Json::Number(scale.to_string())));
    }
    if let Some(background) = pdf.print_background {
        out.push(("printBackground".to_owned(), Json::Bool(background)));
    }
    if let Some(prefer) = pdf.prefer_css_page_size {
        out.push(("preferCSSPageSize".to_owned(), Json::Bool(prefer)));
    }
    Ok(Json::Object(out))
}

fn online_json(online: Online) -> Json {
    text_json(match online {
        Online::Required => "required",
        Online::Optional => "optional",
    })
}

/// The settings of a document as they are stored (spec 6.8), checked. `stored` is the paths of the stored files,
/// and `tables` the names of the file's tables: with `None`, before any file is stored, what needs them is not
/// checked yet.
/// `by_key`: the grants limit what their keys send back (spec 7.9.1), so `edit` is stored as `editByKey`.
pub(crate) fn package_json(package: &Package, stored: Option<&[&str]>, tables: &[&str], by_key: bool) -> Result<Json> {
    let is_stored = |path: &str| stored.is_none_or(|paths| paths.contains(&path));
    let mut out = Vec::new();
    if let Some(entry) = &package.entry {
        if !is_stored(entry) {
            return Err(invalid(format!("package.entry '{entry}' is not one of the stored files")));
        }
    }
    for origin in &package.allowed_origins {
        if !https_origin(origin) {
            return Err(invalid(format!(
                "package.allowedOrigins: '{origin}' must be an https origin such as https://api.example.com"
            )));
        }
    }
    let origins = !package.allowed_origins.is_empty();
    if package.online.is_some() && !origins {
        return Err(invalid("package.online needs allowedOrigins: the https origins the document loads from"));
    }
    let mut pages = Vec::new();
    for (n, page) in package.pages.iter().enumerate() {
        let place = format!("package.pages[{n}]");
        if page.path.is_empty() {
            return Err(invalid(format!("{place}.path is required")));
        }
        if !is_stored(&page.path) {
            return Err(invalid(format!("{place}.path '{}' is not one of the stored files", page.path)));
        }
        if package.pages[..n].iter().any(|other| other.path == page.path) {
            return Err(invalid(format!("package.pages: '{}' is listed twice", page.path)));
        }
        if page.title.is_empty() {
            return Err(invalid(format!("{place}.title is required")));
        }
        let mut members = vec![("path".to_owned(), text_json(&page.path)), ("title".to_owned(), text_json(&page.title))];
        if let Some(online) = page.online {
            if !origins {
                return Err(invalid(format!("{place}.online needs allowedOrigins")));
            }
            members.push(("online".to_owned(), online_json(online)));
        }
        if let Some(table) = &page.table {
            if table.is_empty() {
                return Err(invalid(format!("{place}.table must be a table name")));
            }
            if !tables.contains(&table.as_str()) {
                return Err(invalid(format!("{place}.table '{table}' is not a table of the file")));
            }
            members.push(("table".to_owned(), text_json(table)));
        }
        if let Some(pdf) = &page.pdf {
            members.push(("pdf".to_owned(), pdf_json(pdf, &format!("{place}.pdf"))?));
        }
        if !page.actions.is_empty() {
            let mut actions = Vec::new();
            for (name, allowed) in &page.actions {
                if !["print", "pdf", "image"].contains(&name.as_str()) {
                    return Err(invalid(format!("{place}.actions: unknown action '{name}' (print, pdf, image)")));
                }
                if actions.iter().any(|(other, _)| other == name) {
                    return Err(invalid(format!("{place}.actions: '{name}' is there twice")));
                }
                actions.push((name.clone(), Json::Bool(*allowed)));
            }
            members.push(("actions".to_owned(), Json::Object(actions)));
        }
        pages.push(Json::Object(members));
    }
    // With pages the entry is one of them: the first when none is given.
    let entry = match (&package.entry, package.pages.first()) {
        (Some(entry), Some(_)) if !package.pages.iter().any(|page| page.path == *entry) => {
            return Err(invalid(format!("package.entry '{entry}' is not one of package.pages")));
        }
        (Some(entry), _) => Some(entry),
        (None, first) => first.map(|page| &page.path),
    };
    if let Some(entry) = entry {
        out.push(("entry".to_owned(), text_json(entry)));
    }
    if let Some(title) = &package.title {
        out.push(("title".to_owned(), text_json(title)));
    }
    if origins {
        out.push((
            "allowedOrigins".to_owned(),
            Json::Array(package.allowed_origins.iter().map(|origin| text_json(origin)).collect()),
        ));
    }
    if let Some(wasm) = package.allow_wasm {
        out.push(("allowWasm".to_owned(), Json::Bool(wasm)));
    }
    if let Some(pdf) = &package.pdf {
        out.push(("pdf".to_owned(), pdf_json(pdf, "package.pdf")?));
    }
    if let Some(edit) = &package.edit {
        out.push((if by_key { "editByKey" } else { "edit" }.to_owned(), edit_json(edit)?));
    }
    if let Some(address) = &package.key_service {
        out.push(("keyService".to_owned(), text_json(&key_service(address, "package.keyService")?)));
    }
    if !package.masks.is_empty() {
        out.push(("masks".to_owned(), masks_json(&package.masks)?));
    }
    if let Some(online) = package.online {
        out.push(("online".to_owned(), online_json(online)));
    }
    if !pages.is_empty() {
        out.push(("pages".to_owned(), Json::Array(pages)));
    }
    for (n, own) in package.files.iter().enumerate() {
        if own.is_empty() {
            return Err(invalid("package.files must be stored paths or folders (ending in /)"));
        }
        if package.files[..n].contains(own) {
            return Err(invalid(format!("package.files: '{own}' is listed twice")));
        }
        let Some(paths) = stored else { continue };
        if own.ends_with('/') {
            if !paths.iter().any(|path| path.starts_with(own.as_str())) {
                return Err(invalid(format!("package.files: no stored file is in the folder '{own}'")));
            }
        } else if !paths.contains(&own.as_str()) {
            return Err(invalid(format!("package.files: '{own}' is not one of the stored files")));
        }
    }
    if !package.files.is_empty() {
        out.push(("files".to_owned(), Json::Array(package.files.iter().map(|own| text_json(own)).collect())));
    }
    Ok(Json::Object(out))
}

/// The media type of a path, from its extension (as the other libraries name them).
fn media_type_of(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = match name.rfind('.') {
        Some(at) if at > 0 => name[at + 1..].to_lowercase(),
        _ => String::new(),
    };
    match extension.as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// The bytes of a block of a stored file (spec 6.8).
const FILE_BLOCK_SIZE: usize = 256 * 1024;

/// What a content is stored once for: its bytes and its lock.
fn content_slot(sha256: &str, lock: Option<&str>) -> String {
    match lock {
        Some(lock) => format!("{sha256}/{lock}"),
        None => sha256.to_owned(),
    }
}

/// Gives `store` the whole blocks of `held` and `block` after it, and holds the rest: a file written again may have
/// blocks of another size than the core's (spec 6.8).
fn reblock(held: &mut Vec<u8>, block: Vec<u8>, mut store: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    if held.is_empty() {
        *held = block;
    } else {
        held.extend_from_slice(&block);
    }
    let whole = held.len() / FILE_BLOCK_SIZE * FILE_BLOCK_SIZE;
    for block in held[..whole].chunks(FILE_BLOCK_SIZE) {
        store(block)?;
    }
    held.drain(..whole);
    Ok(())
}

/// What a viewer may be told of a file (spec 6.8).
const FILE_ACTIONS: [&str; 6] = ["open", "save", "print", "pdf", "image", "list"];

/// A file as it was checked: its type, the groups that see it in their order, and its actions.
struct FileEntry {
    path: String,
    media_type: String,
    groups: Vec<String>,
    /// As they are stored: each `true` or `false`, and `pdf` may be page settings.
    actions: Vec<(String, Json)>,
    /// A freshly-authored file's per-group actions (spec 6.8): each a group name (one of `groups`) with its actions
    /// as they are stored, in place of `actions` for that group's directory. Empty: none. Only in shared files.
    authored_group_actions: Vec<(String, Vec<(String, Json)>)>,
    /// A freshly-authored file's page (spec 6.8): the file is a page of the document, shown in every group's
    /// directory. `None`: not a page. Only in shared files; turned into `in_groups` at finish, when it is checked.
    authored_page: Option<GroupPage>,
    /// What each group's directory says of it, in a shared file written again: `actions` is then not used.
    in_groups: Vec<crate::files::InGroup>,
    /// Its content's place in [`Stored::contents`].
    content: usize,
}

/// A content that was stored: the bytes of one path or of several.
struct StoredContent {
    /// Its id: the sections of its blocks are named after it.
    id: u64,
    size: u64,
    /// The size of its blocks: the core's, but in an append for a content that another writer stored.
    block_size: u64,
    sha256: String,
    /// Its key `K`, in a file with a key or a password.
    key: Option<Secret>,
    /// The lock its key is sealed under (spec 6.8.1).
    lock: Option<String>,
    blocks: Vec<SectionRef>,
}

/// The embedded files of the file being written: the paths, and each content once, by its SHA-256.
#[derive(Default)]
struct Stored {
    entries: Vec<FileEntry>,
    /// The contents, in the order of their ids.
    contents: Vec<StoredContent>,
    /// Each content's place in `contents`, by its bytes and its lock.
    by_hash: HashMap<String, usize>,
    /// The next content's id: ids are never used twice (spec 6.8), also by appends.
    next: u64,
}

impl Stored {
    /// Adds a content that was stored under the id `next` and gives its place.
    fn add(&mut self, slot: String, content: StoredContent) -> usize {
        self.next = content.id + 1;
        self.contents.push(content);
        let at = self.contents.len() - 1;
        self.by_hash.insert(slot, at);
        at
    }
}

/// The stored files of a file that an append adds files to or removes them from (spec 6.8, 11.2): the number of the
/// append, which the sections of the new directories are named after, and the document's settings, kept as they are.
struct AppendedFiles {
    segment: u64,
    settings: String,
    /// The header gets a new keyring: the file had no secret for file directories (spec 7.3).
    new_keyring: bool,
}

/// A file's (or a group's) actions as they are stored (spec 6.8): each flag `true` or `false` in the order given,
/// then `pdf` as page settings when it is given apart. `where_actions` names the field in errors. Refuses an unknown
/// action, one named twice, and `pdf` given both as a flag and as page settings.
fn actions_json(actions: &[(String, bool)], pdf: &Option<PdfSettings>, where_actions: &str) -> Result<Vec<(String, Json)>> {
    for (n, (name, _)) in actions.iter().enumerate() {
        if !FILE_ACTIONS.contains(&name.as_str()) {
            return Err(invalid(format!(
                "{where_actions}: unknown action '{name}' (open, save, print, pdf, image, list)"
            )));
        }
        if actions[..n].iter().any(|(other, _)| other == name) {
            return Err(invalid(format!("{where_actions}: '{name}' is there twice")));
        }
    }
    let mut out: Vec<(String, Json)> = actions.iter().map(|(name, allowed)| (name.clone(), Json::Bool(*allowed))).collect();
    if let Some(pdf) = pdf {
        if out.iter().any(|(name, _)| name == "pdf") {
            return Err(invalid(format!(
                "{where_actions}: pdf is given as allowed or not, or as page settings (pdf), not both"
            )));
        }
        out.push(("pdf".to_owned(), pdf_json(pdf, &format!("{where_actions}.pdf"))?));
    }
    Ok(out)
}

/// A freshly-authored page's structural checks (spec 6.8), and the page as it is stored, in the member order the
/// other libraries write: `title`, `online`, `table`, `pdf`, `actions` (`print`, `pdf`, `image`), `order`. The
/// checks that need the whole file (the table exists, `online` needs origins, not also a package page) are at finish.
fn group_page_json(page: &GroupPage, path: &str) -> Result<Json> {
    let where_page = format!("File '{path}': page");
    if page.title.is_empty() {
        return Err(invalid(format!("{where_page}.title is required")));
    }
    let mut out = vec![("title".to_owned(), text_json(&page.title))];
    if let Some(online) = page.online {
        out.push(("online".to_owned(), online_json(online)));
    }
    if let Some(table) = &page.table {
        if table.is_empty() {
            return Err(invalid(format!("{where_page}.table must be a table name")));
        }
        out.push(("table".to_owned(), text_json(table)));
    }
    if let Some(pdf) = &page.pdf {
        out.push(("pdf".to_owned(), pdf_json(pdf, &format!("{where_page}.pdf"))?));
    }
    if !page.actions.is_empty() {
        let mut actions = Vec::new();
        for (name, allowed) in &page.actions {
            if !["print", "pdf", "image"].contains(&name.as_str()) {
                return Err(invalid(format!("{where_page}.actions: unknown action '{name}' (print, pdf, image)")));
            }
            if actions.iter().any(|(other, _)| other == name) {
                return Err(invalid(format!("{where_page}.actions: '{name}' is there twice")));
            }
            actions.push((name.clone(), Json::Bool(*allowed)));
        }
        out.push(("actions".to_owned(), Json::Object(actions)));
    }
    if let Some(order) = page.order {
        out.push(("order".to_owned(), Json::Number(order.to_string())));
    }
    Ok(Json::Object(out))
}

/// Checks what was said of a file to store (spec 6.8), and gives it in its standard form.
fn file_entry(file: &StoreFile) -> Result<FileEntry> {
    let path = &file.path;
    let units = path.encode_utf16().count();
    if units == 0 || units > 1024 {
        return Err(invalid("A file path must be a string of 1 to 1024 characters"));
    }
    if path.contains('\\') || path.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return Err(invalid(format!(
            "Invalid file path '{path}': use relative paths with '/' and no empty, '.' or '..' segments"
        )));
    }
    let media_type = match &file.media_type {
        Some(given) if given.is_empty() => return Err(invalid(format!("File '{path}': type must not be empty"))),
        Some(given) => given.clone(),
        None => media_type_of(path).to_owned(),
    };
    let mut groups: Vec<String> = Vec::new();
    for group in &file.groups {
        let units = group.encode_utf16().count();
        if units == 0 || units > 256 {
            return Err(invalid(format!("File '{path}': invalid group name '{group}'")));
        }
        if !groups.contains(group) {
            groups.push(group.clone());
        }
    }
    if groups.is_empty() || groups.iter().any(|group| group == "*") {
        groups = vec!["*".to_owned()];
    }
    groups.sort_by(|a, b| crate::files::text_order(a, b));
    let actions = actions_json(&file.actions, &file.pdf, &format!("File '{path}': actions"))?;
    // Per-group actions (spec 6.8): each group must be one the file is in; its actions are stored in place of the
    // file's for that group's directory. Whether the file may have them (it must be shared) is checked at add time.
    let mut authored_group_actions = Vec::with_capacity(file.group_actions.len());
    for (group, group_actions) in &file.group_actions {
        if !groups.contains(group) {
            return Err(invalid(format!(
                "File '{path}': group_actions: '{group}' is not one of the file's groups ({})",
                groups.join(", ")
            )));
        }
        if authored_group_actions.iter().any(|(other, _)| other == group) {
            return Err(invalid(format!("File '{path}': group_actions: '{group}' is there twice")));
        }
        let stored = actions_json(&group_actions.actions, &group_actions.pdf, &format!("File '{path}': group_actions['{group}']"))?;
        authored_group_actions.push((group.clone(), stored));
    }
    // The page's own shape is checked here; the rest (an access-controlled file, its table, online origins, that it
    // is not also a package page) is checked at finish, where the tables and the document's settings are known.
    if let Some(page) = &file.page {
        group_page_json(page, path)?;
    }
    Ok(FileEntry {
        path: path.clone(),
        media_type,
        groups,
        actions,
        authored_group_actions,
        authored_page: file.page.clone(),
        in_groups: Vec::new(),
        content: 0,
    })
}

/// Fills `buffer` from `source`, as far as the source goes: how many bytes were read.
fn fill(source: &mut impl std::io::Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match source.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// What makes a file access-controlled (spec 7.6): how its rows and columns are divided, and which access key
/// opens which part. The owner key ([`WriteOptions::key`]) reads everything, and only it can write the file.
///
/// A file of one table takes `partition_by` and `column_groups` here; a file of several tables takes them in each
/// table ([`WriteTable`]), and the grants here. A grant's partition and column group names are of every table.
#[derive(Debug, Clone, Default)]
pub struct Access {
    /// The column whose value says which partition a row is in: a `string` or an `int` column. A partition is
    /// named by the value as text (digits for an `int`, the empty text for null). `None`: one partition, named `*`.
    /// Rows should come a partition at a time: a chunk holds rows of one partition, so each change of partition
    /// starts a chunk.
    pub partition_by: Option<String>,
    /// The columns that only some keys read, in groups with a name. A column in no group is in the default group,
    /// `*`. The partition column and the `sorted_by` columns stay in the default group.
    pub column_groups: Vec<ColumnGroup>,
    /// The access keys that open the file, and what each opens.
    pub grants: Vec<Grant>,
    /// Columns shown masked until a lock opens them (spec 7.6.8). Each goes into a column group of its own,
    /// `mask.<column>`, that a grant names to give it, masked, to its key; the columns the masks add go into a
    /// group given with it.
    pub masks: Vec<crate::Mask>,
}

/// A named group of columns that a grant gives or withholds as one (spec 7.6.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnGroup {
    /// 1 to 64 of the letters `A-Z a-z 0-9 _ . -`. Not `*`, the default group.
    pub name: String,
    /// The names of its columns: at least one, and none that another group has.
    pub columns: Vec<String>,
}

/// What a grant opens of the partitions, or of the column groups.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Granted {
    /// Every partition the file has when it is written; every column group.
    #[default]
    All,
    /// Those with these names. A partition the file has not is no error: the key then opens nothing of it. The
    /// default column group is named `*`.
    Named(Vec<String>),
}

/// What one access key opens of a file (spec 7.6.4).
#[derive(Clone, Default)]
pub struct Grant {
    /// The access key as text, `jza1-...`, from [`generate_access_key`](crate::generate_access_key) with the file's
    /// owner key, or from the other libraries. A key of another owner is refused.
    pub key: String,
    /// The partitions whose rows the key reads.
    pub rows: Granted,
    /// The column groups whose columns the key reads.
    pub columns: Granted,
    /// A name for the grant, which only the owner reads.
    pub label: Option<String>,
    /// When the key stops opening the file (spec 7.7), in milliseconds since 1970 UTC. `None`: it does not expire.
    /// A grant whose time is not after the time the file is written ([`WriteOptions::created`], or the clock) is
    /// left out of the file: its key then opens nothing, as a key that was never granted. The readers enforce the
    /// time, so it holds for whoever reads with software that does.
    pub expires: Option<i64>,
    /// Makes the grant an online one (spec 7.7): the key opens the file only together with this unlock token,
    /// `jzu1-...`, from [`generate_unlock_token`](crate::generate_unlock_token). Keep the token: it is given out
    /// to whoever may open the file, each time or once, and a file written again with the same token is opened by
    /// the tokens already given out. `None`: the key opens the file on its own.
    pub unlock_token: Option<String>,
    /// The file groups whose embedded files and saved shapes the key sees (spec 6.8), besides those it sees
    /// anyway: everyone's, and the groups named as the partitions it was granted (with every partition, those the
    /// file has). [`Granted::All`]: every file group. `None`: no others.
    pub files: Option<Granted>,
    /// What the key may send back (spec 7.9.1): a limit that narrows the document's [`Package::edit`]. `None`: what
    /// the document allows.
    pub edit: Option<EditLimit>,
}

/// A grant's limit on what its key may send back (spec 7.9.1). Each member narrows the document's
/// [`EditSettings`]; one left out narrows nothing. A limit may only narrow: it is refused when it names a column the
/// document doesn't let change, or one outside the grant's column groups, or allows adding or deleting rows where the
/// document doesn't.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditLimit {
    /// The columns the key may set. `None`: every column the document lets change.
    pub columns: Option<Vec<String>>,
    /// Whether the key may add rows. `None`: as the document allows.
    pub add: Option<bool>,
    /// Whether the key may delete rows. `None`: as the document allows.
    pub delete: Option<bool>,
}

impl EditLimit {
    /// The limit as JSON text (spec 7.9.1): `columns`, `add` and `delete`, those given, in that order.
    fn json_text(&self) -> String {
        let mut out = String::from("{");
        if let Some(columns) = &self.columns {
            out.push_str("\"columns\":[");
            for (n, column) in columns.iter().enumerate() {
                out.push_str(if n > 0 { "," } else { "" });
                crate::export::json_string(&mut out, column);
            }
            out.push(']');
        }
        for (name, flag) in [("add", self.add), ("delete", self.delete)] {
            if let Some(flag) = flag {
                out.push_str(if out.len() > 1 { "," } else { "" });
                out.push_str(&format!("\"{name}\":{flag}"));
            }
        }
        out.push('}');
        out
    }

    /// Whether it can narrow what a document allows (spec 7.9.1), whatever this one allows now: a limit that narrows
    /// nothing for now is kept, so that it holds when the document allows more.
    fn can_narrow(&self) -> bool {
        self.columns.is_some() || self.add == Some(false) || self.delete == Some(false)
    }
}

/// The key and the unlock token are not printed.
impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("key", &"(not shown)")
            .field("rows", &self.rows)
            .field("columns", &self.columns)
            .field("label", &self.label)
            .field("expires", &self.expires)
            .field("unlock_token", &self.unlock_token.as_ref().map(|_| "(not shown)"))
            .field("files", &self.files)
            .field("edit", &self.edit)
            .finish()
    }
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions {
            chunk_rows: 4096,
            chunk_bytes: 1024 * 1024,
            codec: Codec::Deflate,
            level: 6,
            metadata: None,
            links: None,
            created: None,
            note: None,
            package: None,
            shapes: Vec::new(),
            locks: Vec::new(),
            key: None,
            password: None,
            kdf_iterations: 600_000,
            indexes: Vec::new(),
            compact_indexes: false,
            sorted_by: Vec::new(),
            sort: Vec::new(),
            access: None,
            regroup: false,
        }
    }
}

/// A key and a password are not printed.
impl std::fmt::Debug for WriteOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hidden = |secret: &Option<String>| secret.as_ref().map(|_| "(not shown)");
        f.debug_struct("WriteOptions")
            .field("chunk_rows", &self.chunk_rows)
            .field("chunk_bytes", &self.chunk_bytes)
            .field("codec", &self.codec)
            .field("level", &self.level)
            .field("metadata", &self.metadata)
            .field("links", &self.links)
            .field("created", &self.created)
            .field("package", &self.package)
            .field("shapes", &self.shapes)
            .field("locks", &self.locks)
            .field("key", &hidden(&self.key))
            .field("password", &hidden(&self.password))
            .field("kdf_iterations", &self.kdf_iterations)
            .field("indexes", &self.indexes)
            .field("compact_indexes", &self.compact_indexes)
            .field("sorted_by", &self.sorted_by)
            .field("sort", &self.sort)
            .field("access", &self.access)
            .field("regroup", &self.regroup)
            .finish()
    }
}

/// The password rounds a writer takes: those a reader accepts (spec 7.2).
const KDF_ITERATIONS: std::ops::RangeInclusive<u32> = 1000..=10_000_000;

/// What encrypts the sections of a file with a key or a password (spec 7.3, 7.4).
struct Sealing {
    keys: FileKeys,
    file_id: [u8; 16],
    /// The keyring the header carries: the secrets of the groups `data` and `index`, and that of `files` once the
    /// file has embedded files or settings for them (spec 7.3).
    data: Secret,
    index: Secret,
    files: Option<Secret>,
}

impl Sealing {
    /// The keyring as the header carries it (spec 7.3).
    fn keyring(&self) -> Message {
        let mut keyring = Message::default();
        keyring.bytes(1, self.data.bytes());
        keyring.bytes(2, self.index.bytes());
        if let Some(files) = &self.files {
            keyring.bytes(3, files.bytes());
        }
        keyring
    }
}

/// What a section is, which says which key it is encrypted with: the header's; that of its kind (a keyring group in a
/// file with a key or a password, spec 7.3; one of the file's secrets in a shared file, spec 7.6.3); or none, for the
/// key slots and the signature of a shared file, which are read before any key is known (spec 7.6.4).
#[derive(Clone, Copy)]
enum Keyed<'a> {
    Header,
    Section(Scope<'a>),
    /// The directory of the embedded files (spec 6.8): the keyring group `files`.
    Files,
    /// A block of an embedded file: the key made from its content's own key.
    Content(&'a Secret),
    Open,
}

/// The chunk parts and statistics of a file that is not shared: its one partition and its one column group.
const DATA: Keyed<'static> = Keyed::Section(Scope::Part(WHOLE_TABLE, DEFAULT_GROUP));

/// A grant as it was checked: the access key's secret, and its text in its standard form.
struct Granting {
    secret: Secret,
    text: String,
    rows: Granted,
    columns: Granted,
    label: Option<String>,
    expires: Option<i64>,
    /// The share of an online grant: what its unlock token carries (spec 7.7).
    share: Option<Secret>,
    /// The file groups it sees besides everyone's and its partitions' (spec 6.8).
    files: Option<Granted>,
    /// What its key may send back (spec 7.9.1).
    edit: Option<EditLimit>,
}

/// A partition of a shared file: its name, and its id as text and as bytes (spec 7.6.3).
struct Partition {
    name: String,
    id: String,
    bytes: [u8; keys::PARTITION_ID_SIZE],
}

/// The masked columns of the file's tables, as its owner directory and key slots tell of them.
fn owner_masks(masking: &[crate::masks::Masking]) -> Vec<OwnerMask> {
    let of_table = |(table, masking): (usize, &crate::masks::Masking)| -> Vec<OwnerMask> {
        let masks = masking.masks.iter().map(|mask| OwnerMask {
            group: mask.group.clone(),
            lock: mask.lock.clone(),
            table,
            position: mask.at,
            column: mask.column.clone(),
            type_name: mask.type_name,
            shown: mask.shown.as_ref().map(|(name, _)| name.clone()),
            unmasked: mask.unmasked.as_ref().map(|(name, _)| name.clone()),
            show: mask.show.clone(),
            rows: mask.rows.as_ref().map(|(filter, _)| filter.clone()),
        });
        masks.collect()
    };
    masking.iter().enumerate().flat_map(of_table).collect()
}

/// A masked column's shown and unmasked columns go with it (spec 7.6.8): a grant of its group gets theirs too.
fn grant_open_groups(grants: &mut [Granting], masking: &[crate::masks::Masking], groups: &[String]) {
    for grant in grants {
        let Granted::Named(names) = &mut grant.columns else { continue };
        for mask in masking.iter().flat_map(|table| &table.masks) {
            let open = crate::masks::open_group_name(&mask.group);
            if names.contains(&mask.group) && groups.contains(&open) && !names.contains(&open) {
                names.push(open);
            }
        }
    }
}

/// The grants an append writes key slots from, and what of the file they need: see [`Writer::regrant`].
struct GrantsAgain {
    grants: Vec<Granting>,
    /// The file's tables, for the saved shapes their keys run.
    tables: Vec<WriteTable>,
    groups: Vec<String>,
    masks: Vec<OwnerMask>,
    locks: Vec<WriterLock>,
    /// The grants limit what keys send back (spec 7.9.1).
    limits: bool,
}

/// Grants by the ids of their keys.
type GrantsById = HashMap<[u8; 8], Grant>;

/// The grants the file has of the keys `given` ones name, by the keys' ids; and those given, where an online key that is
/// given no unlock token keeps the one it has (spec 7.7, 11.2).
fn with_tokens_kept(directory: &Json, given: &[Grant]) -> Result<(GrantsById, Vec<Grant>)> {
    let mut ids = Vec::with_capacity(given.len());
    for grant in given {
        ids.push(match keys::parse_any_key(&grant.key)? {
            AnyKey::Access { secret, .. } => Some(access::slot_id(&secret)),
            _ => None, // refused with the other grants
        });
    }
    let before = crate::update::grants_before(directory, &ids.iter().flatten().copied().collect())?;
    let mut given = given.to_vec();
    for (grant, id) in given.iter_mut().zip(&ids) {
        if grant.unlock_token.is_none() {
            let old = id.as_ref().and_then(|id| before.get(id));
            grant.unlock_token = old.and_then(|old| old.unlock_token.clone());
        }
    }
    Ok((before, given))
}

/// An append keeps the file's secrets, so a key goes on reading whatever it could: a grant given again must open all
/// it did, for as long and with the token it had (spec 11.2). `before` are the file's grants of the keys given new
/// ones, `grants` those of the new version, checked.
fn check_not_narrower(before: &GrantsById, grants: &[Granting]) -> Result<()> {
    let covers = |wider: &Granted, narrower: &Granted| match (wider, narrower) {
        (Granted::All, _) => true,
        (Granted::Named(_), Granted::All) => false,
        (Granted::Named(wider), Granted::Named(narrower)) => {
            let wider: HashSet<&String> = wider.iter().collect();
            narrower.iter().all(|name| wider.contains(name))
        }
    };
    let none = Granted::Named(Vec::new());
    for grant in grants {
        let id = access::slot_id(&grant.secret);
        let Some(old) = before.get(&id) else { continue };
        let as_long = match (grant.expires, old.expires) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(new), Some(old)) => new >= old,
        };
        let wide = covers(&grant.rows, &old.rows)
            && covers(&grant.columns, &old.columns)
            && covers(grant.files.as_ref().unwrap_or(&none), old.files.as_ref().unwrap_or(&none));
        let made_online = grant.share.is_some() && old.unlock_token.is_none();
        if !wide || !as_long || made_online {
            return Err(invalid(format!(
                "The grant for {} is narrower than before. An append keeps the file's secrets, so that key could still read new data: use update, which writes the file again with new ones",
                crate::files::hex(&id)
            )));
        }
        if let (Some(share), Some(token)) = (&grant.share, &old.unlock_token) {
            if !crypto::same(share.bytes(), keys::parse_unlock_token(token)?.bytes()) {
                return Err(invalid(format!(
                    "The grant for {} has another unlock token. An append keeps the file's secrets, so the old token could still lead to new data: use update, which writes the file again with new ones",
                    crate::files::hex(&id)
                )));
            }
        }
    }
    Ok(())
}

/// The header's member for the stored files with the document's edit settings under the name the grants' limits ask
/// for (spec 7.9.1): `editByKey` with limits, `edit` with none. The rest of it is as it was.
fn with_edit_named(member: &[u8], by_key: bool) -> Result<Message> {
    let mut named = Message::default();
    for field in crate::proto::raw_fields(member)? {
        let text = field.payload.filter(|text| field.number == 3 && !text.is_empty());
        let Some(text) = text else {
            named.0.extend_from_slice(field.stored);
            continue;
        };
        let text = std::str::from_utf8(text).map_err(|_| Error::Format("Package settings are not valid UTF-8".into()))?;
        let mut settings = crate::reader::package_settings(text)?;
        // With both, readers take `edit`.
        if settings.iter().any(|(name, _)| name == "edit") {
            settings.retain(|(name, _)| name != "editByKey");
        }
        for (name, _) in &mut settings {
            if name == "edit" || name == "editByKey" {
                *name = if by_key { "editByKey" } else { "edit" }.to_owned();
            }
        }
        let mut text = String::new();
        crate::export::json_text(&mut text, &Json::Object(settings));
        named.bytes(3, text.as_bytes());
    }
    Ok(named)
}

/// The number of the table a mask of the owner directory is in (spec 7.6.5).
pub(crate) fn mask_table(mask: &Json) -> Option<usize> {
    mask.get("table").and_then(Json::as_count).and_then(|at| usize::try_from(at).ok())
}

fn no_directory() -> Error {
    Error::Format("The file has no owner directory: its grants are not known".into())
}

/// What makes a file shared (spec 7.6): the owner key, the two secrets of this file, and what is gathered for its
/// end: the partitions written, each table's indexes, the grants.
struct Shared {
    /// The owner's keys of the file's sections, from `H` and `O`.
    keys: Keys,
    file_id: [u8; 16],
    salt: [u8; 32],
    /// The owner key: it opens the owner's slot, and signs the file.
    master: Secret,
    /// `H` and `O`, new for this file: every other secret of the file is derived from them.
    header: Secret,
    owner: Secret,
    grants: Vec<Granting>,
    /// The partitions of every table, in the order they were first written, and each one's place by its name.
    partitions: Vec<Partition>,
    known: HashMap<String, u32>,
    /// The column groups of every table, each once: a grant of all columns gets them all.
    groups: Vec<String>,
    /// Each table's indexes, for the owner catalog (spec 7.6.5).
    indexes: Vec<Vec<Vec<u8>>>,
    /// The names of the file groups that have a directory (spec 6.8), once the directories are written.
    file_groups: Vec<String>,
    /// The locks of stored files (spec 6.8.1), in the order of their ids.
    locks: Vec<WriterLock>,
    /// The masked columns of every table (spec 7.6.8), in the order of the tables and of their columns.
    masks: Vec<OwnerMask>,
    /// Whether a grant limits what its key sends back (spec 7.9.1): the document's settings are then `editByKey`,
    /// every grant has its limit (`{}` for none), and the file names the writer feature `edit-limits`.
    edit_limits: bool,
}

/// A masked column as the owner directory and the key slots tell of it (spec 7.6.8).
struct OwnerMask {
    group: String,
    lock: String,
    table: usize,
    position: usize,
    column: String,
    type_name: &'static str,
    shown: Option<String>,
    unmasked: Option<String>,
    show: crate::MaskShow,
    rows: Option<Json>,
}

impl Shared {
    fn access(&self) -> &AccessKeys {
        self.keys.access().expect("a shared file has the owner's keys")
    }

    /// The place of the partition `name` in the file's list: a new partition gets its id.
    fn partition(&mut self, name: &str) -> Result<u32> {
        if let Some(at) = self.known.get(name) {
            return Ok(*at);
        }
        let bytes = self
            .access()
            .partition_id(name)
            .ok_or_else(|| invalid("Only the owner key writes a shared file"))?;
        let at = u32::try_from(self.partitions.len()).map_err(|_| invalid("A file holds at most 4,294,967,295 partitions"))?;
        self.partitions.push(Partition {
            name: name.to_owned(),
            id: keys::base64_text(&bytes),
            bytes,
        });
        self.known.insert(name.to_owned(), at);
        Ok(at)
    }
}

/// A table's column groups and partition column, checked (spec 7.6.2). A file that is not shared has the default
/// group, with every column.
struct Layout {
    partition: Option<usize>,
    /// Each group's name and the places of its columns, in the table's order: the default group first, when it has
    /// a column.
    groups: Vec<(String, Vec<usize>)>,
}

/// Checks how a table is divided: its partition column and its column groups. `sort_columns` are the columns of its
/// sort order.
fn layout(table: &WriteTable, shared: bool, sort_columns: &[(usize, Comparison)]) -> Result<Layout> {
    let columns = &table.columns;
    if !shared {
        if table.partition_by.is_some() || !table.column_groups.is_empty() {
            return Err(invalid("partition_by and column_groups need an access-controlled file (the access option)"));
        }
        return Ok(Layout {
            partition: None,
            groups: vec![(DEFAULT_GROUP.to_owned(), (0..columns.len()).collect())],
        });
    }
    let partition = match &table.partition_by {
        None => None,
        Some(name) => {
            let at = columns
                .iter()
                .position(|column| column.name == *name)
                .ok_or_else(|| invalid(format!("partition_by: unknown column '{name}'")))?;
            if !matches!(columns[at].column_type, Type::String | Type::Int) {
                return Err(invalid("partition_by must be a string or int column"));
            }
            Some(at)
        }
    };
    let mut group_of: Vec<Option<usize>> = vec![None; columns.len()];
    let mut named: Vec<(String, Vec<usize>)> = Vec::new();
    for group in &table.column_groups {
        let name = &group.name;
        let letters = name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'));
        if name.is_empty() || name.len() > MAX_GROUP_NAME || !letters {
            return Err(invalid(format!("Invalid column group name '{name}'")));
        }
        if named.iter().any(|(other, _)| other == name) {
            return Err(invalid(format!("Column group '{name}' is there twice")));
        }
        if group.columns.is_empty() {
            return Err(invalid(format!("Column group '{name}' needs at least one column")));
        }
        let mut places = Vec::with_capacity(group.columns.len());
        for member in &group.columns {
            let at = columns
                .iter()
                .position(|column| column.name == *member)
                .ok_or_else(|| invalid(format!("Column group '{name}': unknown column '{member}'")))?;
            if group_of[at].is_some() {
                return Err(invalid(format!("Column '{member}' is in two column groups")));
            }
            group_of[at] = Some(named.len());
            places.push(at);
        }
        places.sort_unstable();
        named.push((name.clone(), places));
    }
    if let Some(at) = partition.filter(|at| group_of[*at].is_some()) {
        return Err(invalid(format!(
            "The partition column '{}' must stay in the default column group",
            columns[at].name
        )));
    }
    if let Some((at, _)) = sort_columns.iter().find(|(at, _)| group_of[*at].is_some()) {
        return Err(invalid(format!(
            "The sorted_by column '{}' must stay in the default column group",
            columns[*at].name
        )));
    }
    let rest: Vec<usize> = (0..columns.len()).filter(|at| group_of[*at].is_none()).collect();
    let mut groups = Vec::with_capacity(named.len() + 1);
    if !rest.is_empty() {
        groups.push((DEFAULT_GROUP.to_owned(), rest));
    }
    groups.extend(named);
    Ok(Layout { partition, groups })
}

/// Checks the grants of a shared file (spec 7.6.4, 7.6.7): each key an access key that this owner issued, granted
/// once, and each column group one that a table has.
/// Whether a grant's key sees the file group `name` (spec 6.8): everyone's, one it was granted by name or with
/// every file group, and one named as a partition it was granted - with every partition, one the file has.
fn sees_file_group(grant: &Granting, name: &str, partitions: &HashMap<String, u32>) -> bool {
    let named = |granted: &Granted| matches!(granted, Granted::Named(names) if names.iter().any(|known| known == name));
    name == "*"
        || grant.files.as_ref().is_some_and(|files| *files == Granted::All || named(files))
        || match &grant.rows {
            Granted::All => partitions.contains_key(name),
            rows => named(rows),
        }
}

/// Every key that sees a saved shape must see every column the shape uses, for the shape's text names them and a
/// key that cannot run a shape should not be shown it (spec 10.4): the first shape that does not fit a key that
/// sees it is refused, naming the key by its id and its label. `partitions` are those the file has, by name: with
/// none, what is certain before any row is written. Keys that see the same column groups are checked once.
fn shapes_fit_keys(shapes: &[SaveShape], tables: &[WriteTable], grants: &[&Granting], partitions: &HashMap<String, u32>) -> Result<()> {
    if shapes.is_empty() || grants.is_empty() {
        return Ok(());
    }
    /// The columns that keys with these column groups see of each table, and whether each shape fits them.
    struct View<'a> {
        groups: Option<Vec<&'a str>>,
        tables: Vec<Vec<Column>>,
        mistakes: Vec<Option<Option<String>>>,
    }
    let mut views: Vec<View> = Vec::new();
    let mut view_of = Vec::with_capacity(grants.len());
    for grant in grants {
        let groups = match &grant.columns {
            Granted::All => None,
            Granted::Named(names) => {
                let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
                names.sort_unstable();
                names.dedup();
                Some(names)
            }
        };
        let at = views.iter().position(|view| view.groups == groups).unwrap_or_else(|| {
            let seen = |table: &WriteTable, column: &Column| {
                let group = table.column_groups.iter().find(|group| group.columns.contains(&column.name));
                let group = group.map_or(DEFAULT_GROUP, |group| group.name.as_str());
                groups.as_ref().is_none_or(|names| names.contains(&group))
            };
            let tables = tables
                .iter()
                .map(|table| table.columns.iter().filter(|column| seen(table, column)).cloned().collect())
                .collect();
            views.push(View {
                groups: groups.clone(),
                tables,
                mistakes: vec![None; shapes.len()],
            });
            views.len() - 1
        });
        view_of.push(at);
    }
    for (n, shape) in shapes.iter().enumerate() {
        for (grant, at) in grants.iter().zip(&view_of) {
            let Some(group) = shape.groups.iter().find(|group| sees_file_group(grant, group, partitions)) else {
                continue;
            };
            if views[*at].mistakes[n].is_none() {
                let view = &views[*at];
                let columns_of = |name: &str| tables.iter().position(|table| table.name == name).map(|at| view.tables[at].as_slice());
                let reads = shape.table.as_deref().and_then(columns_of).unwrap_or(&view.tables[0]);
                let mistake = crate::shape::check(reads, &shape.shape, &columns_of).err().map(|error| error.to_string());
                views[*at].mistakes[n] = Some(mistake);
            }
            if let Some(Some(mistake)) = &views[*at].mistakes[n] {
                let label = grant.label.as_ref().map_or_else(String::new, |label| format!(" ({label})"));
                let how = if group == "*" {
                    "a shape for everyone".to_owned()
                } else {
                    format!("file group '{group}'")
                };
                return Err(invalid(format!(
                    "Saved shape '{}' doesn't fit access key {}{label}, which sees it ({how}): {mistake}",
                    shape.name,
                    crate::files::hex(&access::slot_id(&grant.secret))
                )));
            }
        }
    }
    Ok(())
}

/// Whether the grants limit what their keys send back (spec 7.9.1): a limit that can narrow the document's
/// settings, whatever they are now. A limit may only narrow: checked here against the document's settings and the columns
/// of its table each grant sees.
///
/// `carried`: see [`Carried::limits`].
fn edit_limits(grants: &[Granting], edit: Option<&EditSettings>, tables: &[WriteTable], carried: &HashSet<[u8; 8]>) -> Result<bool> {
    if let Some(edit) = edit {
        let table = match &edit.table {
            None => tables.first(),
            Some(name) => tables.iter().find(|table| table.name == *name),
        };
        for (n, grant) in grants.iter().enumerate() {
            let Some(limit) = &grant.edit else { continue };
            if !carried.is_empty() && carried.contains(&access::slot_id(&grant.secret)) {
                continue;
            }
            for column in limit.columns.iter().flatten() {
                if !edit.columns.contains(column) {
                    return Err(invalid(format!(
                        "grant {n}: edit can only narrow the document's: '{column}' isn't an editable column"
                    )));
                }
                // The column's group, or the columns in no group ("*"), must be one the grant sees.
                let group = table
                    .and_then(|table| table.column_groups.iter().find(|group| group.columns.contains(column)))
                    .map_or(DEFAULT_GROUP, |group| group.name.as_str());
                if let Granted::Named(names) = &grant.columns {
                    if !names.iter().any(|name| name == group) {
                        return Err(invalid(format!("grant {n}: edit.columns: '{column}' isn't in a column group this key sees")));
                    }
                }
            }
            if limit.add == Some(true) && edit.add != Some(true) {
                return Err(invalid(format!(
                    "grant {n}: edit can only narrow the document's: the document doesn't allow adding rows"
                )));
            }
            if limit.delete == Some(true) && edit.delete != Some(true) {
                return Err(invalid(format!(
                    "grant {n}: edit can only narrow the document's: the document doesn't allow deleting rows"
                )));
            }
        }
    }
    Ok(grants.iter().any(|grant| grant.edit.as_ref().is_some_and(|limit| limit.can_narrow())))
}

fn grantings(grants: &[Grant], groups: &[String], owner: &Secret) -> Result<Vec<Granting>> {
    let mut checked: Vec<(Granting, [u8; keys::FINGERPRINT_SIZE])> = Vec::with_capacity(grants.len());
    for (n, grant) in grants.iter().enumerate() {
        let key = keys::parse_any_key(&grant.key).map_err(|error| match error {
            Error::Key(message) => Error::Key(format!("grant {n}: {message}")),
            other => other,
        })?;
        let AnyKey::Access { secret, owner: issued_by } = key else {
            return Err(invalid(format!("grant {n}: key must be an access key (jza1-...)")));
        };
        if let Granted::Named(names) = &grant.columns {
            if let Some(unknown) = names.iter().find(|name| !groups.contains(name)) {
                return Err(invalid(format!("grant {n}: unknown column group '{unknown}'")));
            }
        }
        // A time the readers could not read back would make a key that expires one that cannot open (spec 7.7).
        if let Some(expires) = grant.expires {
            if crate::filter::parse_datetime(&crate::value::datetime_text(expires)) != Some(expires) {
                return Err(invalid(format!("grant {n}: expires is not a date and time ({expires} milliseconds)")));
            }
        }
        let share = match &grant.unlock_token {
            Some(token) => Some(keys::parse_unlock_token(token).map_err(|error| match error {
                Error::Key(message) => Error::Key(format!("grant {n}: {message}")),
                other => other,
            })?),
            None => None,
        };
        if let Some(columns) = grant.edit.as_ref().and_then(|limit| limit.columns.as_ref()) {
            for (at, column) in columns.iter().enumerate() {
                if column.is_empty() {
                    return Err(invalid(format!("grant {n}: edit.columns must be a list of column names")));
                }
                if columns[..at].contains(column) {
                    return Err(invalid(format!("grant {n}: edit.columns names a column twice")));
                }
            }
        }
        let text = keys::access_key_text(&secret, &issued_by);
        let granting = Granting {
            secret,
            text,
            rows: grant.rows.clone(),
            columns: grant.columns.clone(),
            label: grant.label.clone(),
            expires: grant.expires,
            share,
            files: grant.files.clone(),
            edit: grant.edit.clone(),
        };
        checked.push((granting, issued_by));
    }
    let mut seen: HashMap<[u8; 8], ()> = HashMap::with_capacity(checked.len());
    for (granting, _) in &checked {
        let id = access::slot_id(&granting.secret);
        if seen.insert(id, ()).is_some() {
            return Err(invalid(format!("The same access key is granted twice ({})", crate::files::hex(&id))));
        }
    }
    // Readers accept a file only from the owner whose fingerprint their key carries (spec 7.6.6): a key of another
    // owner would open nothing, and is refused here.
    let fingerprint = keys::owner_fingerprint(owner)?;
    for (granting, issued_by) in &checked {
        if !crypto::same(issued_by, &fingerprint) {
            return Err(invalid(format!(
                "Access key {} was issued by a different owner key",
                crate::files::hex(&access::slot_id(&granting.secret))
            )));
        }
    }
    Ok(checked.into_iter().map(|(granting, _)| granting).collect())
}

/// A table of a file of several tables ([`Writer::with_tables`]).
#[derive(Debug, Clone, Default)]
pub struct WriteTable {
    /// Its name: not empty, and not another table's.
    pub name: String,
    pub columns: Vec<Column>,
    /// Its indexes, as [`WriteOptions::indexes`].
    pub indexes: Vec<Index>,
    /// The columns its rows come sorted by, as [`WriteOptions::sorted_by`].
    pub sorted_by: Vec<String>,
    /// Its order when it compares text in other ways, as [`WriteOptions::sort`].
    pub sort: Vec<crate::SortKey>,
    /// In an access-controlled file, the column that says which partition a row is in, as [`Access::partition_by`].
    pub partition_by: Option<String>,
    /// In an access-controlled file, its column groups, as [`Access::column_groups`].
    pub column_groups: Vec<ColumnGroup>,
    /// In an access-controlled file, its masked columns, as [`Access::masks`].
    pub masks: Vec<crate::Mask>,
}

/// An index being built.
enum IndexBuilder {
    Sorted(SortedBuilder),
    Trigram(TrigramBuilder),
}

/// The values of one column of the chunk being gathered, or of the items of a list or a field of an object.
enum Values {
    Bool(Vec<bool>),
    /// `int` and `datetime`.
    Int(Vec<i64>),
    Float(Vec<f64>),
    /// `string`, `decimal` (its canonical text) and `json` (its text).
    Text(Vec<String>),
    Binary(Vec<Vec<u8>>),
    /// The number of items of each list that is not null, and the items of them all, one after the other.
    List {
        lengths: Vec<i64>,
        items: Box<Buffer>,
    },
    /// A buffer for each field, with an entry for each object that is not null.
    Object(Vec<Buffer>),
}

/// The least and the greatest value of a column in a chunk (spec 6.4).
enum Bounds {
    /// Nothing yet, or a type that has no order (`binary`, `json`).
    None,
    Bool(bool, bool),
    Int(i64, i64),
    Float(f64, f64),
    Text(String, String),
    Decimal(String, String),
}

struct Buffer {
    column_type: Type,
    values: Values,
    /// The entries so far, null or not: the chunk's rows for a column, the items of its lists for a list's items,
    /// the objects that are not null for a field.
    entries: usize,
    /// One bit per entry, set for a null; and how many are set.
    nulls: Vec<u8>,
    null_count: u64,
    bounds: Bounds,
}

/// A column's statistics for the chunks written so far: per chunk, its nulls and its bounds in key form (empty for
/// none). For a list or an object, also those of its leaves (spec 6.4).
#[derive(Default)]
struct ColumnLog {
    nulls: Vec<u64>,
    min: Vec<Vec<u8>>,
    max: Vec<Vec<u8>>,
    leaves: Vec<LeafLog>,
}

/// The statistics of a leaf of a nested column: a field or an item that is not a list or an object itself. `path`
/// is the field positions that lead to it (a list's item adds none); `counts` its entries in each chunk.
#[derive(Default)]
struct LeafLog {
    path: Vec<u64>,
    counts: Vec<u64>,
    nulls: Vec<u64>,
    min: Vec<Vec<u8>>,
    max: Vec<Vec<u8>>,
}

struct ChunkEntry {
    row_start: u64,
    row_count: u64,
    /// In a shared file, the place of its partition in the file's list.
    partition: u32,
}

/// Writes a JAZMIN file: [`Writer::new`], [`Writer::write_row`] for each row, then [`Writer::finish`]. A file that
/// was not finished is not a JAZMIN file. One chunk of rows is in memory at a time.
pub struct Writer<W: Write> {
    out: W,
    position: u64,
    /// The tables as they were declared, the one rows go to, and the table message (spec 6.2) of each that is done.
    tables: Vec<WriteTable>,
    current: usize,
    written: Vec<Option<Vec<u8>>>,
    /// The columns of the table rows go to, and what follows is that table's too.
    columns: Vec<Column>,
    options: WriteOptions,
    buffers: Vec<Buffer>,
    chunk_rows: usize,
    chunk_bytes: usize,
    rows: u64,
    chunks: Vec<ChunkEntry>,
    /// Where each chunk's parts are: one for each column group, chunk by chunk.
    parts: Vec<SectionRef>,
    /// The table's column groups: each one's name and the places of its columns.
    groups: Vec<(String, Vec<usize>)>,
    /// In a shared file: the place of the partition column, and its value in the rows of the chunk being gathered.
    partition_column: Option<usize>,
    chunk_partition: Value,
    log: Vec<ColumnLog>,
    /// The indexes: each one's column (its place) and kind.
    indexes: Vec<(usize, &'static str, IndexBuilder)>,
    /// The columns of the sort order, each with how it compares, and their values in the last row written (empty
    /// before one).
    sort_columns: Vec<(usize, Comparison)>,
    last_sorted: Vec<Value>,
    /// The keys of a file with a key or a password; `None` for a file with no key.
    sealing: Option<Sealing>,
    /// What makes the file shared with access keys; `None` for any other file.
    shared: Option<Shared>,
    /// The embedded files stored so far (spec 6.8).
    stored: Stored,
    /// The saved shapes the file keeps, as they are stored.
    shapes: Vec<SaveShape>,
    /// The document's settings of a file written again, stored as they are: see [`Writer::rewriting`].
    settings: Option<Json>,
    /// In an append that changes the stored files: what it keeps of them.
    files: Option<AppendedFiles>,
    /// In an append that gives grants: those of the new version.
    regranted: Option<GrantsAgain>,
    /// Each table's masked columns (spec 7.6.8): what a row of it needs before it is stored.
    masking: Vec<crate::masks::Masking>,
    /// Set when writing failed: what was written is of no use, and nothing more is.
    failed: bool,
    /// An append (spec 11.2): the file it continues; `None` for a new file.
    continued: Option<Continued>,
    /// What an append's table wrote: its new directory segment, if it has new rows, and its new index entries.
    appended: Option<(Option<SectionRef>, Vec<Vec<u8>>)>,
    /// What an append to a shared file wrote of each partition: its id and its new directory segment.
    appended_partitions: Vec<([u8; keys::PARTITION_ID_SIZE], SectionRef)>,
    /// `WriteOptions::regroup`: the rows held back, in a table whose rows are regrouped; `None` in any other.
    held: Option<Held>,
    /// `WriteOptions::regroup`: the most rows and estimated bytes held back before partitions are written out.
    regroup_limits: (usize, usize),
    /// A page of an index was written compact: the header names the feature.
    compact_pages: bool,
    /// Who hears how far the writing is, and may stop it: see [`Writer::report_to`].
    reports: Option<Reports>,
}

/// How far an update is ([`crate::Updating::on_progress`]), or a writer ([`Writer::on_progress`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    /// The rows sorted or written so far, of all tables; or the indexes built of the table being written.
    pub done: u64,
    /// The rows the file's tables have before the update, which is not known when it adds tables; or the table's
    /// indexes.
    pub total: Option<u64>,
}

/// What an update is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Putting rows in a new sort order, when the order changes.
    Sort,
    /// Writing rows into the new version: reported for each chunk.
    Write,
    /// Building a table's indexes, after its rows.
    Indexes,
}

impl Stage {
    /// Its name in every library: `sort`, `write` or `indexes`.
    pub fn name(self) -> &'static str {
        match self {
            Stage::Sort => "sort",
            Stage::Write => "write",
            Stage::Indexes => "indexes",
        }
    }
}

/// Hears each report; an error stops the update.
pub(crate) type OnProgress = Box<dyn FnMut(Progress) -> Result<()> + Send>;

struct Reports {
    each: OnProgress,
    total: Option<u64>,
    sorted: u64,
    written: u64,
}

/// The rows sorted between two reports.
const SORT_REPORT_ROWS: u64 = 25_000;

/// `WriteOptions::regroup`: the most rows, and estimated bytes (as `estimate` counts them), held back before the
/// partitions holding the most are written out: the JavaScript and .NET libraries' limits, so that all three keep the
/// same order (js/src/writer.js gives how they were chosen).
const REGROUP_ROWS: usize = 65_536;
const REGROUP_BYTES: usize = 16 * 1024 * 1024;

/// The rows a regrouped table holds back, by partition, in the order each partition was first held. A partition
/// written out leaves an empty place, which is taken out when the places are mostly empty.
#[derive(Default)]
struct Held {
    partitions: Vec<Option<HeldPartition>>,
    /// Where each partition held is in `partitions`, by its name.
    places: HashMap<String, usize>,
    rows: usize,
    bytes: usize,
}

struct HeldPartition {
    name: String,
    rows: Vec<Vec<Value>>,
    bytes: usize,
}

/// The name of a partition (spec 7.6.2): the text, an int as its digits, the empty text for null.
fn partition_name(value: &Value) -> String {
    match value {
        Value::String(name) => name.clone(),
        Value::Int(number) => number.to_string(),
        _ => String::new(),
    }
}

/// The length of text in UTF-16 units, as the JavaScript and .NET writers count it for `chunk_bytes` and `regroup`
/// (their strings are of UTF-16 units), so that the three end chunks at the same rows: its bytes when it is ASCII.
fn utf16_units(text: &str) -> usize {
    // A character is one unit, and one of four UTF-8 bytes two: the characters (the standard library counts them many
    // bytes at a time), and once more each lead byte of four (0xF0 and above, which ASCII text never has).
    if text.is_ascii() {
        return text.len();
    }
    text.chars().count() + text.bytes().filter(|byte| *byte >= 0xf0).count()
}

/// About the bytes a value takes, as `Buffer::add` counts them for `chunk_bytes`, and the JavaScript and .NET writers
/// for `regroup`.
fn estimate(value: &Value) -> usize {
    match value {
        Value::Null => 0,
        Value::List(items) => 1 + items.iter().map(estimate).sum::<usize>(),
        Value::Object(values) => values.iter().map(estimate).sum(),
        Value::Bool(_) => 1,
        Value::Int(_) | Value::DateTime(_) => 5,
        Value::Float(_) => 8,
        Value::String(text) | Value::Decimal(text) => utf16_units(text) + 1,
        Value::Json(json) => utf16_units(&json.to_string()) + 1,
        Value::Binary(bytes) => bytes.len() + 2,
    }
}

/// The file an append continues (spec 11.2), and where in it the new sections go on from: the reader that opened it
/// holds its keys, and its table's rows, chunks, directory segments and appends so far number what is added.
pub(crate) struct Continued {
    pub(crate) reader: Reader,
    /// The table rows go to: its number in the file.
    pub(crate) table: usize,
    /// Rows written to the table so far, deleted ones included: new rows' ids go on from here.
    pub(crate) rows: u64,
    /// Chunks the table has: new chunks' ordinals go on from here.
    pub(crate) chunks: u64,
    /// The directory segments of its partition: the new one's number (`<k>`, spec 4.4).
    pub(crate) segments: usize,
    /// The number of this append (`<s>`): the file's appends so far, and one.
    pub(crate) append: u64,
    /// The table's last row, deleted or not: in a sorted table new rows come at or after it.
    pub(crate) last_row: Option<Vec<Value>>,
    /// In a shared file (spec 11.2): what the owner's append keeps and needs, the owner key, which signs the new
    /// version, and the directory segments each partition of the table has, by its id as text.
    pub(crate) owner: Option<(crate::reader::OwnerAppend, Secret)>,
    pub(crate) partition_segments: HashMap<String, usize>,
    /// The owner's chunk map, when the file has one that covers the table (spec 7.6.5): the chunks appended since
    /// its full write, which the append's section of the map goes on from.
    pub(crate) chunk_map: Option<crate::catalog::ChunkMap>,
    /// The lists and objects given new fields (spec 5.4), by name: their definitions are written again.
    pub(crate) grown: HashSet<String>,
}

/// What a finished append gives: what was written to, the trailer, which is not written yet, and how many expired grants
/// it left out of the key slots.
pub(crate) struct AppendDone<W> {
    pub(crate) out: W,
    pub(crate) trailer: [u8; TRAILER_SIZE],
    pub(crate) expired_grants: usize,
}

/// What an append writes after its rows (spec 11.2), besides its table's new segment and index entries.
pub(crate) struct AppendEnd {
    /// The header's message as the file has it: every field the append does not change is kept as it is.
    pub(crate) header: Vec<u8>,
    /// The table's deleted rows afterwards, in order, when the append deleted rows.
    pub(crate) deleted: Option<Vec<u64>>,
    /// The metadata afterwards, as text, when it changed.
    pub(crate) metadata: Option<String>,
    /// The time of the append, in milliseconds since 1970.
    pub(crate) modified: i64,
    /// This version's note (spec 11.3), when one was given; not carried from the previous version.
    pub(crate) note: Option<String>,
    /// The offset of the version being appended to - its trailer - for the new header's `previous` (spec 11.3).
    pub(crate) previous: u64,
}

/// The preamble's flags (spec 4.1) and a section's (4.3).
const FLAG_ENCRYPTED: u8 = 1;
const FLAG_PASSWORD: u8 = 2;
const FLAG_ACCESS: u8 = 4;
const SECTION_ENCRYPTED: u8 = 1;

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

pub(crate) fn put_var_uint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

pub(crate) fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

pub(crate) fn put_var_int(out: &mut Vec<u8>, v: i64) {
    put_var_uint(out, zigzag(v));
}

pub(crate) fn var_uint_size(mut v: u64) -> usize {
    let mut n = 1;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

pub(crate) fn put_blob(out: &mut Vec<u8>, bytes: &[u8]) {
    put_var_uint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// A decimal's canonical text as the digits of its integer, without leading zeros (empty for zero), its scale, and
/// whether it is below zero.
fn decimal_parts(text: &str) -> (bool, String, usize) {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let all = format!("{whole}{fraction}");
    let magnitude = all.trim_start_matches('0').to_string();
    (text.starts_with('-') && !magnitude.is_empty(), magnitude, fraction.len())
}

/// Writes a decimal (spec 5.1): its scale, then its integer as a zigzag varint of any size.
fn put_decimal_parts(out: &mut Vec<u8>, negative: bool, magnitude: &str, scale: usize) {
    put_var_uint(out, scale as u64);
    if magnitude.len() <= 18 {
        let m: u64 = magnitude.parse().unwrap_or(0);
        put_var_uint(out, if negative { m * 2 - 1 } else { m * 2 });
        return;
    }
    // |m| in 32-bit limbs, the least first; then z = 2|m|, less one below zero.
    let mut limbs: Vec<u32> = vec![0];
    for digit in magnitude.bytes() {
        let mut carry = u64::from(digit - b'0');
        for limb in limbs.iter_mut() {
            let v = u64::from(*limb) * 10 + carry;
            *limb = v as u32;
            carry = v >> 32;
        }
        if carry > 0 {
            limbs.push(carry as u32);
        }
    }
    let mut carry = 0u32;
    for limb in limbs.iter_mut() {
        let next = *limb >> 31;
        *limb = (*limb << 1) | carry;
        carry = next;
    }
    if carry > 0 {
        limbs.push(carry);
    }
    if negative {
        for limb in limbs.iter_mut() {
            let (v, borrow) = limb.overflowing_sub(1);
            *limb = v;
            if !borrow {
                break;
            }
        }
    }
    while limbs.len() > 1 && limbs.last() == Some(&0) {
        limbs.pop();
    }
    // Seven bits at a time, the least first.
    let bits = limbs.len() * 32 - limbs[limbs.len() - 1].leading_zeros() as usize;
    let groups = bits.div_ceil(7).max(1);
    for g in 0..groups {
        let bit = g * 7;
        let (limb, off) = (bit / 32, bit % 32);
        let mut v = limbs[limb] >> off;
        if off > 25 && limb + 1 < limbs.len() {
            v |= limbs[limb + 1] << (32 - off);
        }
        out.push((v as u8 & 0x7f) | if g + 1 < groups { 0x80 } else { 0 });
    }
}

fn put_decimal(out: &mut Vec<u8>, text: &str) {
    let (negative, magnitude, scale) = decimal_parts(text);
    put_decimal_parts(out, negative, &magnitude, scale);
}

/// A decimal in key form (spec 5.2): without the zeros that end its fraction, so that equal values have one form.
pub(crate) fn put_decimal_key(out: &mut Vec<u8>, text: &str) {
    let (negative, magnitude, scale) = decimal_parts(text);
    let mut digits = magnitude.as_str();
    let mut scale = scale;
    while scale > 0 && digits.ends_with('0') {
        digits = &digits[..digits.len() - 1];
        scale -= 1;
    }
    if digits.is_empty() {
        scale = 0;
    }
    put_decimal_parts(out, negative, digits, scale);
}

/// The scale (0 to 15) at which `m / 10^s` gives the float back exactly, with `m`; `None` for a float that is
/// written whole: one with more digits, negative zero, and what is not a number.
fn scaled(v: f64) -> Option<(u8, i64)> {
    if v == 0.0 && v.is_sign_negative() {
        return None; // a varint has no negative zero
    }
    let mut power = 1f64;
    for s in 0..=MAX_WRITE_SCALE {
        let m = (v * power + 0.5).floor();
        if m.is_nan() || m.abs() > MAX_SAFE_INTEGER {
            return None;
        }
        if m / power == v {
            return Some((s as u8, m as i64));
        }
        power *= 10.0;
    }
    None
}

/// The order of text in statistics and filters: by UTF-16 code unit (spec 5.2).
pub(crate) fn text_order(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.cmp(b)
    } else {
        a.encode_utf16().cmp(b.encode_utf16())
    }
}

/// Writes an int stream's values the way that takes the fewest bytes (spec 5.3) and gives the encoding: differences,
/// when they take fewer bytes and none overflows.
fn put_ints(values: &[i64], body: &mut Vec<u8>) -> u8 {
    let plain: usize = values.iter().map(|v| var_uint_size(zigzag(*v))).sum();
    let mut delta = values.first().map_or(0, |v| var_uint_size(zigzag(*v)));
    let mut fits = values.len() > 1;
    for pair in values.windows(2) {
        match pair[1].checked_sub(pair[0]) {
            Some(d) => delta += var_uint_size(zigzag(d)),
            None => {
                fits = false;
                break;
            }
        }
    }
    if fits && delta < plain {
        let mut previous = 0i64;
        for v in values {
            put_var_int(body, v - previous);
            previous = *v;
        }
        DELTA
    } else {
        for v in values {
            put_var_int(body, *v);
        }
        PLAIN
    }
}

impl Buffer {
    fn new(column: &Column) -> Buffer {
        Buffer {
            column_type: column.column_type,
            values: match column.column_type {
                Type::Bool => Values::Bool(Vec::new()),
                Type::Int | Type::DateTime => Values::Int(Vec::new()),
                Type::Float => Values::Float(Vec::new()),
                Type::Binary => Values::Binary(Vec::new()),
                Type::List => Values::List {
                    lengths: Vec::new(),
                    // `Writer::new` lets no list through without its item.
                    items: Box::new(column.item.as_deref().map_or_else(|| Buffer::new(column), Buffer::new)),
                },
                Type::Object => Values::Object(column.fields.iter().map(Buffer::new).collect()),
                _ => Values::Text(Vec::new()),
            },
            entries: 0,
            nulls: Vec::new(),
            null_count: 0,
            bounds: Bounds::None,
        }
    }

    /// The statistics of the leaves inside a list or an object, depth first (spec 6.4): the entries of each, its
    /// nulls and its bounds. In the order of [`leaf_paths`].
    fn leaves(&self, into: &mut Vec<(u64, u64, Vec<u8>, Vec<u8>)>) {
        let mut one = |part: &Buffer| match part.values {
            Values::List { .. } | Values::Object(_) => part.leaves(into),
            _ => {
                let (min, max) = part.bounds();
                into.push((part.entries as u64, part.null_count, min, max));
            }
        };
        match &self.values {
            Values::List { items, .. } => one(items),
            Values::Object(fields) => fields.iter().for_each(one),
            _ => {}
        }
    }

    /// Adds the next entry, which [`check`] passed. Gives about the bytes it will take.
    fn add(&mut self, value: Value) -> usize {
        let entry = self.entries;
        self.entries += 1;
        if entry.is_multiple_of(8) {
            self.nulls.push(0);
        }
        match (value, &mut self.values) {
            (Value::Null, _) => {
                self.nulls[entry / 8] |= 1 << (entry % 8);
                self.null_count += 1;
                0
            }
            (Value::List(list), Values::List { lengths, items }) => {
                lengths.push(list.len() as i64);
                1 + list.into_iter().map(|item| items.add(item)).sum::<usize>()
            }
            (Value::Object(values), Values::Object(fields)) => fields.iter_mut().zip(values).map(|(field, value)| field.add(value)).sum(),
            (Value::Bool(v), Values::Bool(values)) => {
                self.bounds = match self.bounds {
                    Bounds::Bool(min, max) => Bounds::Bool(min & v, max | v),
                    _ => Bounds::Bool(v, v),
                };
                values.push(v);
                1
            }
            (Value::Int(v) | Value::DateTime(v), Values::Int(values)) => {
                self.bounds = match self.bounds {
                    Bounds::Int(min, max) => Bounds::Int(min.min(v), max.max(v)),
                    _ => Bounds::Int(v, v),
                };
                values.push(v);
                5
            }
            (Value::Float(v), Values::Float(values)) => {
                // What is not a number has no place in an order; negative zero is zero.
                if !v.is_nan() {
                    let key = if v == 0.0 { 0.0 } else { v };
                    self.bounds = match self.bounds {
                        Bounds::Float(min, max) => Bounds::Float(min.min(key), max.max(key)),
                        _ => Bounds::Float(key, key),
                    };
                }
                values.push(v);
                8
            }
            (Value::String(v), Values::Text(values)) => {
                match &mut self.bounds {
                    Bounds::Text(min, max) => {
                        if text_order(&v, min) == Ordering::Less {
                            min.clone_from(&v);
                        } else if text_order(&v, max) == Ordering::Greater {
                            max.clone_from(&v);
                        }
                    }
                    bounds => *bounds = Bounds::Text(v.clone(), v.clone()),
                }
                let size = utf16_units(&v) + 1;
                values.push(v);
                size
            }
            (Value::Decimal(v), Values::Text(values)) => {
                match &mut self.bounds {
                    Bounds::Decimal(min, max) => {
                        if compare_text(&v, min) == Ordering::Less {
                            min.clone_from(&v);
                        } else if compare_text(&v, max) == Ordering::Greater {
                            max.clone_from(&v);
                        }
                    }
                    bounds => *bounds = Bounds::Decimal(v.clone(), v.clone()),
                }
                let size = v.len() + 1;
                values.push(v);
                size
            }
            (Value::Json(v), Values::Text(values)) => {
                let text = v.to_string();
                let size = utf16_units(&text) + 1;
                values.push(text);
                size
            }
            (Value::Binary(v), Values::Binary(values)) => {
                let size = v.len() + 2;
                values.push(v);
                size
            }
            // `check` lets no other pair through.
            _ => 0,
        }
    }

    /// The chunk's bounds in key form (spec 6.4, 6.5): empty for none.
    fn bounds(&self) -> (Vec<u8>, Vec<u8>) {
        let (mut min, mut max) = (Vec::new(), Vec::new());
        match &self.bounds {
            Bounds::None => {}
            Bounds::Bool(a, b) => {
                min.push(u8::from(*a));
                max.push(u8::from(*b));
            }
            Bounds::Int(a, b) => {
                put_var_int(&mut min, *a);
                put_var_int(&mut max, *b);
            }
            Bounds::Float(a, b) => {
                // An infinity is no bound.
                if a.is_finite() && b.is_finite() {
                    min.extend_from_slice(&a.to_le_bytes());
                    max.extend_from_slice(&b.to_le_bytes());
                }
            }
            Bounds::Text(a, b) => {
                // The start of the least text is still a lower bound; the start of the greatest is no upper bound.
                let mut units = 0;
                let end = a
                    .char_indices()
                    .find(|(_, c)| {
                        units += c.len_utf16();
                        units > MAX_TEXT_BOUND
                    })
                    .map_or(a.len(), |(at, _)| at);
                min.extend_from_slice(&a.as_bytes()[..end]);
                if b.encode_utf16().count() <= MAX_TEXT_BOUND {
                    max.extend_from_slice(b.as_bytes());
                }
            }
            Bounds::Decimal(a, b) => {
                put_decimal_key(&mut min, a);
                put_decimal_key(&mut max, b);
            }
        }
        (min, max)
    }

    /// Writes the stream of the entries (spec 5.3): its length, flags, the null bitmap when an entry is null, then
    /// the values that are not null, in the encoding that takes the fewest bytes. A list's or an object's values
    /// are the streams of its parts (spec 5.4). The buffer is emptied. `body` is room to work in.
    fn encode(&mut self, out: &mut Vec<u8>, body: &mut Vec<u8>) {
        let rows = self.entries;
        // The streams of a list's or an object's parts: `body` is theirs to work in.
        let mut parts = Vec::new();
        body.clear();
        match &mut self.values {
            Values::List { lengths, items } => {
                let encoding = put_ints(lengths, body);
                put_var_uint(&mut parts, (1 + body.len()) as u64);
                parts.push(encoding);
                parts.extend_from_slice(body);
                items.encode(&mut parts, body);
                lengths.clear();
            }
            Values::Object(fields) => {
                for field in fields {
                    field.encode(&mut parts, body);
                }
            }
            _ => {}
        }
        let encoding = match &self.values {
            Values::List { .. } | Values::Object(_) => NESTED,
            Values::Bool(values) => {
                body.resize(values.len().div_ceil(8), 0);
                for (i, v) in values.iter().enumerate() {
                    if *v {
                        body[i / 8] |= 1 << (i % 8);
                    }
                }
                BITMAP
            }
            Values::Int(values) => put_ints(values, body),
            Values::Float(values) => {
                let scaled: Vec<Option<(u8, i64)>> = values.iter().map(|v| scaled(*v)).collect();
                let size: usize = scaled.iter().map(|p| p.map_or(9, |(_, m)| 1 + var_uint_size(zigzag(m)))).sum();
                if size < values.len() * 8 {
                    for (v, part) in values.iter().zip(&scaled) {
                        match part {
                            Some((s, m)) => {
                                body.push(*s);
                                put_var_int(body, *m);
                            }
                            None => {
                                body.push(255);
                                body.extend_from_slice(&v.to_le_bytes());
                            }
                        }
                    }
                    SCALED
                } else {
                    for v in values {
                        body.extend_from_slice(&v.to_le_bytes());
                    }
                    PLAIN
                }
            }
            Values::Text(values) => {
                let decimal = self.column_type == Type::Decimal;
                let put = |body: &mut Vec<u8>, v: &str| {
                    if decimal {
                        put_decimal(body, v);
                    } else {
                        put_blob(body, v.as_bytes());
                    }
                };
                // A dictionary, when each value is there twice on average. JSON is never one (spec 5.3).
                let mut ids: HashMap<&str, u64> = HashMap::new();
                let mut order: Vec<&str> = Vec::new();
                let mut worth = self.column_type != Type::Json && !values.is_empty();
                if worth {
                    for v in values {
                        if !ids.contains_key(v.as_str()) {
                            if (order.len() + 1) * 2 > values.len() {
                                worth = false;
                                break;
                            }
                            ids.insert(v, order.len() as u64);
                            order.push(v);
                        }
                    }
                }
                if worth {
                    put_var_uint(body, order.len() as u64);
                    for v in &order {
                        put(body, v);
                    }
                    for v in values {
                        put_var_uint(body, ids[v.as_str()]);
                    }
                    DICTIONARY
                } else {
                    for v in values {
                        put(body, v);
                    }
                    PLAIN
                }
            }
            Values::Binary(values) => {
                for v in values {
                    put_blob(body, v);
                }
                PLAIN
            }
        };
        let body: &[u8] = if encoding == NESTED { &parts } else { body };
        let null_bytes = if self.null_count > 0 { rows.div_ceil(8) } else { 0 };
        put_var_uint(out, (1 + null_bytes + body.len()) as u64);
        out.push(encoding | if null_bytes > 0 { HAS_NULLS } else { 0 });
        out.extend_from_slice(&self.nulls[..null_bytes]);
        out.extend_from_slice(body);
        match &mut self.values {
            Values::Bool(values) => values.clear(),
            Values::Int(values) => values.clear(),
            Values::Float(values) => values.clear(),
            Values::Text(values) => values.clear(),
            Values::Binary(values) => values.clear(),
            // Emptied as their streams were written.
            Values::List { .. } | Values::Object(_) => {}
        }
        self.entries = 0;
        self.nulls.clear();
        self.null_count = 0;
        self.bounds = Bounds::None;
    }
}

/// Whether a column, a list's item or an object's field is one this writer writes (spec 5.4, 6.2): a list with its
/// item and an object with its fields, 64 levels below the column at most. `path` names it: `staff[].name`.
pub(crate) fn check_definition(column: &Column, path: &str, depth: usize) -> Result<()> {
    let wrong = |what: &str| Err(invalid(format!("Column '{path}': {what}")));
    if depth > MAX_NESTING_DEPTH {
        return wrong(&format!("lists and objects are nested more than {MAX_NESTING_DEPTH} levels deep"));
    }
    if column.attributes.as_ref().is_some_and(|attributes| attributes.as_object().is_none()) {
        return wrong("attributes must be a JSON object");
    }
    match (column.column_type, &column.item, column.fields.is_empty()) {
        (Type::List, Some(item), true) => check_definition(item, &format!("{path}[]"), depth + 1),
        (Type::List, None, _) => wrong("a list needs its item"),
        (Type::List, _, false) => wrong("a list has no fields"),
        (Type::Object, None, false) => {
            for (i, field) in column.fields.iter().enumerate() {
                if field.name.is_empty() {
                    return wrong("every field needs a non-empty name");
                }
                let path = format!("{path}.{}", field.name);
                if column.fields[..i].iter().any(|other| other.name == field.name) {
                    return Err(invalid(format!("Column '{path}': the field is there twice")));
                }
                check_definition(field, &path, depth + 1)?;
            }
            Ok(())
        }
        (Type::Object, Some(_), _) => wrong("an object has no item"),
        (Type::Object, None, true) => wrong("an object needs at least one field"),
        (_, Some(_), _) => wrong("only a list has an item"),
        (_, None, false) => wrong("only an object has fields"),
        (_, None, true) => Ok(()),
    }
}

/// The paths of the leaves inside a list or an object, depth first (spec 6.4): the field positions that lead to
/// each. In the order of [`Buffer::leaves`].
fn leaf_paths(column: &Column, path: &mut Vec<u64>, into: &mut Vec<Vec<u64>>) {
    let mut one = |part: &Column, path: &mut Vec<u64>| match part.column_type {
        Type::List | Type::Object => leaf_paths(part, path, into),
        _ => into.push(path.clone()),
    };
    if let Some(item) = &column.item {
        one(item, path);
    }
    for (position, field) in column.fields.iter().enumerate() {
        path.push(position as u64);
        one(field, path);
        path.pop();
    }
}

/// Whether a value may be written in a column: an error that names the column otherwise, and the item or field
/// inside it (`staff[].name`).
pub(crate) fn check(column: &Column, value: &Value) -> Result<()> {
    check_part(column, value).map_err(|(mut path, what)| {
        path.reverse();
        invalid(format!("Column '{}{}': {what}", column.name, path.concat()))
    })
}

/// [`check`] for a column, an item or a field. What is wrong comes with the steps to it from here, innermost first.
fn check_part(column: &Column, value: &Value) -> std::result::Result<(), (Vec<String>, String)> {
    let wrong = |what: &str| Err((Vec::new(), what.to_string()));
    match (column.column_type, value) {
        (_, Value::Null) if column.nullable => return Ok(()),
        (_, Value::Null) => return wrong("null in a column that cannot be null"),
        (Type::List, Value::List(items)) => {
            let Some(item) = &column.item else {
                return wrong("a list needs its item");
            };
            for value in items {
                check_part(item, value).map_err(|(mut path, what)| {
                    path.push("[]".into());
                    (path, what)
                })?;
            }
            return Ok(());
        }
        (Type::Object, Value::Object(values)) => {
            if values.len() != column.fields.len() {
                return wrong(&format!("an object of {} fields has {} values", column.fields.len(), values.len()));
            }
            for (field, value) in column.fields.iter().zip(values) {
                check_part(field, value).map_err(|(mut path, what)| {
                    path.push(format!(".{}", field.name));
                    (path, what)
                })?;
            }
            return Ok(());
        }
        _ => {}
    }
    match (column.column_type, value) {
        (Type::Bool, Value::Bool(_)) | (Type::Int, Value::Int(_)) | (Type::Float, Value::Float(_)) => Ok(()),
        (Type::String, Value::String(_)) | (Type::Binary, Value::Binary(_)) => Ok(()),
        // The JSON literal null is a null cell (spec 5.1), never a stored `json` value.
        (Type::Json, Value::Json(Json::Null)) => wrong("the JSON literal null is a null cell, not a json value"),
        (Type::Json, Value::Json(_)) => Ok(()),
        (Type::DateTime, Value::DateTime(ms)) if (MIN_DATE_MS..=MAX_DATE_MS).contains(ms) => Ok(()),
        (Type::DateTime, Value::DateTime(_)) => wrong("the datetime is out of range"),
        (Type::Decimal, Value::Decimal(text)) if is_decimal_text(text) => Ok(()),
        (Type::Decimal, Value::Decimal(text)) => wrong(&format!("'{text}' is not a decimal")),
        (column_type @ (Type::Int | Type::Object), _) => wrong(&format!("the value is not an {}", column_type.name())),
        (column_type, _) => wrong(&format!("the value is not a {}", column_type.name())),
    }
}

/// A Protocol Buffers message being written, as the catalog's messages are (spec 6): a field with no value is left
/// out.
#[derive(Default)]
struct Message(Vec<u8>);

impl Message {
    fn tag(&mut self, field: u64, wire: u64) {
        put_var_uint(&mut self.0, field * 8 + wire);
    }

    fn uint(&mut self, field: u64, value: u64) {
        if value != 0 {
            self.tag(field, 0);
            put_var_uint(&mut self.0, value);
        }
    }

    /// A field of bytes, also when it is empty.
    fn always(&mut self, field: u64, bytes: &[u8]) {
        self.tag(field, 2);
        put_blob(&mut self.0, bytes);
    }

    fn bytes(&mut self, field: u64, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.always(field, bytes);
        }
    }

    fn packed(&mut self, field: u64, values: impl Iterator<Item = u64>) {
        let mut inner = Vec::new();
        for v in values {
            put_var_uint(&mut inner, v);
        }
        self.bytes(field, &inner);
    }

    /// A reference to a section: where it starts, its length and, in a shared file, its digest (spec 7.6.5).
    fn section(&mut self, field: u64, section: SectionRef) {
        let mut inner = Message::default();
        inner.uint(1, section.offset);
        inner.uint(2, u64::from(section.length));
        if let Some(digest) = &section.digest {
            inner.bytes(3, digest);
        }
        self.always(field, &inner.0);
    }
}

/// Each value less the one before it (the first as it is): how ascending lists are kept.
fn differences(values: impl Iterator<Item = u64>) -> impl Iterator<Item = u64> {
    let mut previous = 0;
    values.map(move |v| {
        let d = v - previous;
        previous = v;
        d
    })
}

/// A table's order: its `sort`, or its `sorted_by` as plain keys.
pub(crate) fn order_of(table: &WriteTable) -> Vec<SortKey> {
    if table.sort.is_empty() {
        table.sorted_by.iter().map(SortKey::new).collect()
    } else {
        table.sort.clone()
    }
}

/// Checks a table as it was declared, and gives the columns of its sort order, each with how it compares, and its
/// indexes, ready to be built.
#[allow(clippy::type_complexity)]
fn prepare(table: &WriteTable) -> Result<(Vec<(usize, Comparison)>, Vec<(usize, &'static str, IndexBuilder)>)> {
    let columns = &table.columns;
    if columns.is_empty() {
        return Err(invalid("At least one column is required"));
    }
    for (i, column) in columns.iter().enumerate() {
        if column.name.is_empty() {
            return Err(invalid("Every column needs a non-empty name"));
        }
        if columns[..i].iter().any(|other| other.name == column.name) {
            return Err(invalid(format!("Duplicate column '{}'", column.name)));
        }
        check_definition(column, &column.name, 0)?;
    }
    let ordered = |column: &Column| {
        matches!(
            column.column_type,
            Type::Bool | Type::Int | Type::Float | Type::Decimal | Type::String | Type::DateTime
        )
    };
    if !table.sort.is_empty() && !table.sorted_by.is_empty() {
        return Err(invalid("Give sorted_by or sort, not both"));
    }
    let place = if table.sort.is_empty() { "sorted_by" } else { "sort" };
    let order = order_of(table);
    let mut sort_columns: Vec<(usize, Comparison)> = Vec::with_capacity(order.len());
    for key in &order {
        let name = &key.column;
        let at = columns
            .iter()
            .position(|column| column.name == *name)
            .ok_or_else(|| invalid(format!("{place}: unknown column '{name}'")))?;
        if !ordered(&columns[at]) {
            return Err(invalid(format!(
                "{place}: a {} column cannot be sorted ('{name}')",
                columns[at].column_type.name()
            )));
        }
        if !key.is_plain() && columns[at].column_type != Type::String {
            return Err(invalid(format!(
                "{place}: nocase and natural are for string columns ('{name}' is {})",
                columns[at].column_type.name()
            )));
        }
        if sort_columns.iter().any(|(other, _)| *other == at) {
            return Err(invalid(format!("{place}: column '{name}' is there twice")));
        }
        sort_columns.push((at, key.comparison()));
    }
    let mut indexes: Vec<(usize, &'static str, IndexBuilder)> = Vec::new();
    for index in &table.indexes {
        let name = &index.column;
        let at = columns
            .iter()
            .position(|column| column.name == *name)
            .ok_or_else(|| invalid(format!("An index is on a column the table has not: '{name}'")))?;
        let column_type = columns[at].column_type;
        let (kind, builder) = match index.kind.as_str() {
            "sorted" if ordered(&columns[at]) => ("sorted", IndexBuilder::Sorted(SortedBuilder::new(column_type))),
            "trigram" if column_type == Type::String => ("trigram", IndexBuilder::Trigram(TrigramBuilder::default())),
            kind @ ("sorted" | "trigram") => return Err(invalid(format!("Column '{name}': a {kind} index is not supported on {}", column_type.name()))),
            kind => return Err(invalid(format!("Column '{name}': unknown index kind '{kind}'"))),
        };
        // An index named twice is one index. A reader finds the first column of the sort order from the
        // chunks' statistics and does not use a sorted index on it (spec 6.7): it is not written. A first key that
        // compares text in another way is not searched so: its index is written.
        let twice = indexes.iter().any(|(other, other_kind, _)| *other == at && *other_kind == kind);
        let searched = sort_columns.first().is_some_and(|(first, comparison)| *first == at && comparison.is_plain());
        if !twice && !(kind == "sorted" && searched) {
            indexes.push((at, kind, builder));
        }
    }
    Ok((sort_columns, indexes))
}

impl<W: Write> Writer<W> {
    /// Starts a file of one table with these columns. A column's name is not empty and not another column's; a
    /// list has its item and an object its fields, at most 64 levels below the column.
    pub fn new(out: W, columns: Vec<Column>, options: &WriteOptions) -> Result<Writer<W>> {
        let table = WriteTable {
            name: String::new(),
            columns,
            indexes: options.indexes.clone(),
            sorted_by: options.sorted_by.clone(),
            sort: options.sort.clone(),
            partition_by: options.access.as_ref().and_then(|access| access.partition_by.clone()),
            column_groups: options.access.as_ref().map_or_else(Vec::new, |access| access.column_groups.clone()),
            masks: options.access.as_ref().map_or_else(Vec::new, |access| access.masks.clone()),
        };
        Writer::begin(out, vec![table], options)
    }

    /// Starts a file of several tables (spec 6.2), each with a name, its columns, and its own indexes and sort
    /// order (those of `options` are for a file of one table, and are refused here). Rows go to the first table
    /// until [`Writer::start_table`] starts another. The file lists the tables in this order.
    pub fn with_tables(out: W, tables: Vec<WriteTable>, options: &WriteOptions) -> Result<Writer<W>> {
        if tables.is_empty() {
            return Err(invalid("At least one table is required"));
        }
        if !options.indexes.is_empty() || !options.sorted_by.is_empty() || !options.sort.is_empty() {
            return Err(invalid("With tables, give indexes and sorted_by in each table"));
        }
        if options
            .access
            .as_ref()
            .is_some_and(|access| access.partition_by.is_some() || !access.column_groups.is_empty())
        {
            return Err(invalid("With tables, give partition_by and column_groups in each table"));
        }
        if options.access.as_ref().is_some_and(|access| !access.masks.is_empty()) {
            return Err(invalid("With tables, give masks in each table"));
        }
        for (i, table) in tables.iter().enumerate() {
            if table.name.is_empty() {
                return Err(invalid("Each table needs a name"));
            }
            if tables[..i].iter().any(|other| other.name == table.name) {
                return Err(invalid(format!("Table '{}' is declared twice", table.name)));
            }
        }
        Writer::begin(out, tables, options)
    }

    fn begin(out: W, tables: Vec<WriteTable>, options: &WriteOptions) -> Result<Writer<W>> {
        Writer::rewriting(out, tables, options, None, Carried::default())
    }

    /// A file written again (spec 11.1): `settings` are the document's settings as the old version has them, stored
    /// as they are, so that none is lost that the core does not know; `options.package` then has only their `edit`.
    /// A single table may have no name.
    pub(crate) fn rewriting(out: W, tables: Vec<WriteTable>, options: &WriteOptions, settings: Option<Json>, carried: Carried) -> Result<Writer<W>> {
        let (mut writer, preamble) = Writer::prepared(out, tables, options, carried)?;
        writer.settings = settings;
        writer.put(&preamble)?;
        Ok(writer)
    }

    /// Calls `each` as the file is written: after each chunk of rows ([`Stage::Write`], with the rows written so
    /// far, of all tables, and no total: a writer does not know how many are to come) and after each of a table's
    /// indexes ([`Stage::Indexes`], with how many the table has). An error it gives stops the writing: it is what the
    /// call that was writing gives, and the file is not to be finished.
    pub fn on_progress(&mut self, each: impl FnMut(Progress) -> Result<()> + Send + 'static) {
        self.report_to(Box::new(each), None);
    }

    /// Reports how far the writing is to `each`; `total` is the rows expected, when known.
    pub(crate) fn report_to(&mut self, each: OnProgress, total: Option<u64>) {
        self.reports = Some(Reports {
            each,
            total,
            sorted: 0,
            written: 0,
        });
    }

    /// A row was given to a sorter.
    pub(crate) fn row_sorted(&mut self) -> Result<()> {
        let Some(reports) = &mut self.reports else { return Ok(()) };
        reports.sorted += 1;
        match reports.sorted % SORT_REPORT_ROWS {
            0 => self.report_sorted(),
            _ => Ok(()),
        }
    }

    /// A sorter has all its rows.
    pub(crate) fn all_sorted(&mut self) -> Result<()> {
        match &self.reports {
            Some(reports) if reports.sorted % SORT_REPORT_ROWS != 0 => self.report_sorted(),
            _ => Ok(()),
        }
    }

    fn report_sorted(&mut self) -> Result<()> {
        let Some(reports) = &mut self.reports else { return Ok(()) };
        (reports.each)(Progress {
            stage: Stage::Sort,
            done: reports.sorted,
            total: reports.total,
        })
    }

    /// Stores the files of the file being written again, each content once, with fresh keys. A block of the old
    /// version and one of the new are in memory, whatever the size of the files. `as_stored`: blocks stay compressed
    /// (or not) as they are, so that none is compressed again; every byte is checked all the same. What a lock in
    /// `unlocked` locked is stored without one.
    pub(crate) fn keep_files(&mut self, reader: &crate::Reader, files: Vec<crate::files::KeptFile>, as_stored: bool, unlocked: &HashSet<String>) -> Result<()> {
        for file in files {
            let mut content = reader.file_content_facts(&file.path)?;
            content.lock = content.lock.filter(|lock| !unlocked.contains(*lock));
            let as_stored = as_stored && content.block_size == FILE_BLOCK_SIZE as u64;
            let slot = content_slot(content.sha256, content.lock);
            if let Some(lock) = content.lock {
                // Its key is sealed under its lock's key: without the lock nobody could open it again.
                let locks = self.shared.as_ref().map_or(&[][..], |shared| &shared.locks);
                if !locks.iter().any(|known| known.id == lock) {
                    return Err(Error::Format(format!(
                        "File '{}' names lock '{lock}', which the owner directory does not have",
                        file.path
                    )));
                }
            }
            let content = match self.stored.by_hash.get(&slot) {
                Some(id) => *id,
                None => {
                    let id = self.stored.next;
                    let key = match self.sealing.is_some() || self.shared.is_some() {
                        true => Some(Secret::new(crypto::random_bytes::<32>()?)),
                        false => None,
                    };
                    let mut blocks = Vec::with_capacity(content.size.div_ceil(FILE_BLOCK_SIZE as u64) as usize);
                    let mut held: Vec<u8> = Vec::new();
                    // `packed`: the codec and the payload as they are stored; none to compress the block here.
                    let mut store = |writer: &mut Writer<W>, block: &[u8], packed: Option<(u8, &[u8])>| -> Result<()> {
                        let keyed = key.as_ref().map_or(DATA, Keyed::Content);
                        let name = format!("file/{id}/{}", blocks.len());
                        blocks.push(match packed {
                            Some((codec, body)) => writer.packed_section(block.len(), codec, body, &name, keyed)?,
                            None => writer.section(block, writer.options.codec, &name, keyed)?,
                        });
                        Ok(())
                    };
                    reader.each_file_block(&file.path, |block| {
                        // Not compressed, or with DEFLATE, which is what the core writes; Brotli blocks are written anew.
                        if as_stored && block.codec <= 1 {
                            return store(self, block.bytes(), Some((block.codec, &block.stored)));
                        }
                        reblock(&mut held, block.into_bytes(), |block| store(self, block, None))
                    })?;
                    if !held.is_empty() {
                        store(self, &held, None)?;
                    }
                    let stored = StoredContent {
                        id,
                        size: content.size,
                        block_size: FILE_BLOCK_SIZE as u64,
                        sha256: content.sha256.to_owned(),
                        key,
                        lock: content.lock.map(str::to_owned),
                        blocks,
                    };
                    self.stored.add(slot, stored)
                }
            };
            let mut groups: Vec<String> = file.groups.iter().map(|known| known.group.clone()).collect();
            groups.sort_by(|a, b| crate::files::text_order(a, b));
            self.stored.entries.push(FileEntry {
                path: file.path,
                media_type: file.media_type,
                groups,
                actions: file.groups.first().map_or_else(Vec::new, |known| known.actions.clone()),
                authored_group_actions: Vec::new(),
                authored_page: None,
                in_groups: if self.shared.is_some() { file.groups } else { Vec::new() },
                content,
            });
        }
        Ok(())
    }

    /// In an append that adds stored files or removes some (spec 6.8, 11.2): the files that stay, with their contents
    /// where they are, so that nothing of them is read or written but what the directories say. `gone`: the paths
    /// removed, and those that are added anew. Their contents are known too: the same bytes are not stored again.
    pub(crate) fn continue_files(&mut self, gone: &HashSet<&str>) -> Result<()> {
        let Some(continued) = &self.continued else {
            return Err(invalid("continue_files is for an append"));
        };
        let (reader, segment) = (continued.reader.clone(), continued.append);
        let mut kept = reader.kept_files(continued.owner.as_ref().and_then(|(owner, _)| owner.directory.as_ref()))?;
        let header = reader.header();
        if let (Some(keys), None) = (reader.file_keys(), &self.shared) {
            // The keyring as the file has it; one with no secret for file directories gets one (spec 7.3).
            let secret = |bytes: &[u8]| -> Result<Secret> {
                let bytes: [u8; crypto::KEY_SIZE] = bytes.try_into().map_err(|_| Error::Format("The file's keyring is malformed".into()))?;
                Ok(Secret::new(bytes))
            };
            let (data, index) = (secret(&header.keyring.data)?, secret(&header.keyring.index)?);
            let files = match header.keyring.files.is_empty() {
                true => Secret::new(crypto::random_bytes::<32>()?),
                false => secret(&header.keyring.files)?,
            };
            let mut keys = keys.again();
            keys.set_keyring(data.bytes(), index.bytes(), files.bytes());
            self.sealing = Some(Sealing {
                keys,
                file_id: reader.file_id(),
                data,
                index,
                files: Some(files),
            });
        }
        let mut contents = Vec::with_capacity(kept.files.len());
        for file in &kept.files {
            let (content, key) = reader.stored_content(&file.path)?;
            contents.push((content, key, file.path.as_str()));
        }
        contents.sort_by_key(|(content, _, _)| content.id);
        let mut places: HashMap<&str, usize> = HashMap::with_capacity(contents.len());
        for (content, key, path) in contents {
            if self.stored.contents.last().is_none_or(|last| last.id != content.id) {
                let key = key.map(|key| <[u8; 32]>::try_from(&key[..]).map(Secret::new));
                let key = key
                    .transpose()
                    .map_err(|_| Error::Format(format!("Embedded content {} has a malformed key", content.id)))?;
                let stored = StoredContent {
                    id: content.id,
                    size: content.size,
                    block_size: content.block_size,
                    sha256: content.sha256.clone(),
                    key,
                    lock: content.lock.clone(),
                    blocks: content.blocks.clone(),
                };
                self.stored.add(content_slot(&content.sha256, content.lock.as_deref()), stored);
            }
            places.insert(path, self.stored.contents.len() - 1);
        }
        let member = header.files.as_ref();
        self.stored.next = self.stored.next.max(member.map_or(0, |files| files.next_content));
        for file in kept.files.iter().filter(|file| !gone.contains(file.path.as_str())) {
            let mut groups: Vec<String> = file.groups.iter().map(|known| known.group.clone()).collect();
            groups.sort_by(|a, b| crate::files::text_order(a, b));
            self.stored.entries.push(FileEntry {
                path: file.path.clone(),
                media_type: file.media_type.clone(),
                groups,
                actions: file.groups.first().map_or_else(Vec::new, |known| known.actions.clone()),
                authored_group_actions: Vec::new(),
                authored_page: None,
                in_groups: if self.shared.is_some() { file.groups.clone() } else { Vec::new() },
                content: places[file.path.as_str()],
            });
        }
        kept.shapes.sort_by(|a, b| crate::files::text_order(&a.name, &b.name));
        self.shapes = kept.shapes;
        self.files = Some(AppendedFiles {
            segment,
            settings: member.map_or_else(String::new, |files| files.package.clone()),
            new_keyring: self.sealing.is_some() && header.keyring.files.is_empty(),
        });
        Ok(())
    }

    /// An append (spec 11.2): the rows written go to the table `continued` names, after its rows. `out` is where the
    /// file's version ends: nothing is written before the rows' sections. The file is not shared, and its keys, if it
    /// has any, are those its reader holds. End it with [`Writer::finish_append`].
    pub(crate) fn continuing(out: W, table: WriteTable, options: &WriteOptions, continued: Continued) -> Result<Writer<W>> {
        if continued.reader.is_shared() && continued.owner.is_none() {
            return Err(Error::Key("Only the file owner's master key can modify this file".into()));
        }
        // Only how the rows are written: the keys are the file's, and what else the file has stays as it is.
        let options = WriteOptions {
            key: None,
            password: None,
            access: None,
            metadata: None,
            links: None,
            package: None,
            shapes: Vec::new(),
            locks: Vec::new(),
            // As the file's are: the header keeps the features it names.
            compact_indexes: continued.reader.has_compact_indexes(),
            ..options.clone()
        };
        // A shared file's partition column and column groups are laid out once its secrets are the writer's.
        let plain = WriteTable {
            partition_by: None,
            column_groups: Vec::new(),
            ..table.clone()
        };
        let (mut writer, _) = Writer::prepared(out, vec![plain], &options, Carried::default())?;
        if let Some((owner, master)) = &continued.owner {
            let keys = AccessKeys::new(
                owner.salt,
                copied(&owner.header),
                Some(copied(&owner.owner)),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            );
            writer.shared = Some(Shared {
                keys: Keys::Access(keys),
                file_id: continued.reader.file_id(),
                salt: owner.salt,
                master: copied(master),
                header: copied(&owner.header),
                owner: copied(&owner.owner),
                grants: Vec::new(),
                partitions: Vec::new(),
                known: HashMap::new(),
                groups: Vec::new(),
                indexes: vec![Vec::new()],
                file_groups: Vec::new(),
                locks: Vec::new(),
                masks: Vec::new(),
                // An append keeps the grants, their limits and the key slots as they are (spec 7.9.1, 11.2).
                edit_limits: false,
            });
            writer.tables[0] = table;
            writer.begin_table(0)?;
        }
        // Rows added to a table with masked columns are masked by the masks' own rules (spec 7.6.8).
        if let Some((owner, _)) = &continued.owner {
            let directory = owner.directory.as_ref().ok_or_else(no_directory)?;
            let masks = crate::update::listed_masks(directory, continued.reader.writer_features())?;
            let kept: Vec<&Json> = masks.iter().filter(|mask| mask_table(mask) == Some(continued.table)).collect();
            // The locks: a file added may be behind one, and the keys of the contents behind them are sealed again.
            let locks = kept_locks(directory)?;
            if !kept.is_empty() {
                let ids: Vec<&str> = locks.iter().map(|lock| lock.id.as_str()).collect();
                let table = &writer.tables[0];
                writer.masking[0] = crate::masks::kept_masks(&table.columns, &table.column_groups, &kept, &ids)?;
            }
            if let Some(shared) = &mut writer.shared {
                shared.locks = locks;
            }
        }
        writer.position = continued.reader.valid_end();
        writer.rows = continued.rows;
        if let Some(last) = &continued.last_row {
            writer.last_sorted = writer.sort_columns.iter().map(|(at, _)| last[*at].clone()).collect();
        }
        writer.continued = Some(continued);
        Ok(writer)
    }

    /// The table's number in the file, as section ids name it (spec 4.4).
    fn table_number(&self) -> usize {
        self.continued.as_ref().map_or(self.current, |continued| continued.table)
    }

    /// The ordinal of the table's first new chunk: 0 in a new file.
    fn first_ordinal(&self) -> u64 {
        self.continued.as_ref().map_or(0, |continued| continued.chunks)
    }

    /// `/<k>` at the end of the ids of an appended directory segment and its statistics (spec 4.4): none for the
    /// first.
    fn segment_suffix(&self) -> String {
        match self.continued.as_ref().map_or(0, |continued| continued.segments) {
            0 => String::new(),
            k => format!("/{k}"),
        }
    }

    /// `/<s>` in the ids of an append's index sections (spec 4.4): none in a new file.
    fn index_suffix(&self) -> String {
        match self.continued.as_ref().map_or(0, |continued| continued.append) {
            0 => String::new(),
            s => format!("/{s}"),
        }
    }

    /// The writer and the preamble of a new file, which is not written yet.
    fn prepared(out: W, mut tables: Vec<WriteTable>, options: &WriteOptions, carried: Carried) -> Result<(Writer<W>, [u8; PREAMBLE_SIZE])> {
        if options.chunk_rows < 1 || options.chunk_rows > u32::MAX as usize {
            return Err(invalid("chunk_rows must be a positive integer"));
        }
        if options.level > 10 {
            return Err(invalid("level must be 0 to 10"));
        }
        if options.metadata.as_ref().is_some_and(|metadata| metadata.as_object().is_none()) {
            return Err(invalid("metadata must be a JSON object"));
        }
        // Masked columns (spec 7.6.8): each table gets the columns and the column groups its masks need.
        let in_table = |table: &WriteTable, error: Error| match error {
            Error::Validation(message) if !table.name.is_empty() => invalid(format!("Table '{}': {message}", table.name)),
            other => other,
        };
        let kept_ids: Vec<&str> = carried.locks.iter().map(|lock| lock.id.as_str()).collect();
        let given_ids = options.locks.iter().map(|lock| lock.id.as_str());
        let mut lock_ids: Vec<&str> = given_ids.collect();
        lock_ids.extend(kept_ids.iter().filter(|id| !options.locks.iter().any(|lock| lock.id == **id)));
        if carried.masks.iter().any(|mask| mask_table(mask).is_none_or(|at| at >= tables.len())) {
            return Err(Error::Format("The owner directory's masked columns are malformed".into()));
        }
        crate::mask_plan::check_groups(&tables, &carried.masks, carried.tables)?;
        let mut masking = Vec::with_capacity(tables.len());
        for (at, table) in tables.iter_mut().enumerate() {
            if let (Some(mask), None) = (table.masks.first(), &options.access) {
                return Err(invalid(format!(
                    "Column '{}': masked columns need an access-controlled file (spec 7.6.8): only its keys can be given a column masked",
                    mask.column
                )));
            }
            let kept: Vec<&Json> = carried.masks.iter().filter(|mask| mask_table(mask) == Some(at)).collect();
            // The masks the file had come first: the columns that those given add go after the others.
            let kept = match kept.is_empty() {
                true => Vec::new(),
                false => {
                    let kept = crate::masks::kept_masks(&table.columns, &table.column_groups, &kept, &kept_ids);
                    kept.map_err(|error| in_table(table, error))?.masks
                }
            };
            let given = std::mem::take(&mut table.masks);
            let checked = crate::masks::table_masks(&mut table.columns, &mut table.column_groups, &given, &lock_ids);
            table.masks = given;
            let mut checked = checked.map_err(|error| in_table(table, error))?;
            checked.masks.extend(kept);
            checked.masks.sort_by_key(|mask| mask.at);
            for mask in &checked.masks {
                if masking
                    .iter()
                    .any(|other: &crate::masks::Masking| other.masks.iter().any(|known| known.group == mask.group))
                {
                    return Err(invalid(format!(
                        "Column '{}': a masked column group is of one table ('{}' is in two)",
                        mask.column, mask.group
                    )));
                }
            }
            masking.push(checked);
        }
        // Every table is checked before anything is written; what is wrong in a table with a name says which.
        let mut groups: Vec<String> = Vec::new();
        for table in &tables {
            let checked = prepare(table).and_then(|(sort_columns, _)| layout(table, options.access.is_some(), &sort_columns));
            let layout = checked.map_err(|error| match error {
                Error::Validation(message) if !table.name.is_empty() => invalid(format!("Table '{}': {message}", table.name)),
                other => other,
            })?;
            for (name, _) in layout.groups {
                if !groups.contains(&name) {
                    groups.push(name);
                }
            }
        }
        // The preamble (spec 4.1): the file's id, new for each file; in a file with no key, no flags, salt or rounds.
        let file_id = crypto::random_bytes::<16>()?;
        let mut preamble = [0u8; PREAMBLE_SIZE];
        preamble[..4].copy_from_slice(MAGIC);
        preamble[8..24].copy_from_slice(&file_id);
        // With a key or a password (spec 7.2, 7.3): a new salt, and a keyring of new secrets for the header to carry.
        // Shared with access keys (spec 7.6): the owner key, never a password; a new salt, and the two secrets every
        // other secret of this file is derived from.
        let shapes = saved_shapes(&options.shapes, &tables)?;
        // Links between the tables: checked now, and kept in the metadata.
        let metadata = match &options.links {
            Some(links) => {
                let columns: Vec<(&str, &[Column])> = tables.iter().map(|table| (table.name.as_str(), table.columns.as_slice())).collect();
                crate::links::check_definitions(links, &columns)?;
                Some(crate::links::metadata_with(options.metadata.as_ref(), links))
            }
            None => options.metadata.clone(),
        };
        // What of the settings needs no stored file is checked now, before anything is written.
        if let Some(package) = &options.package {
            let names: Vec<&str> = tables.iter().map(|table| table.name.as_str()).collect();
            package_json(package, None, &names, false)?;
            if let Some(edit) = &package.edit {
                check_edit(edit, &tables)?;
            }
        }
        // Locks only in a shared file: with one key or password, that key would open every lock.
        if options.access.is_none() {
            writer_locks(&options.locks, false, Vec::new())?;
        }
        let shared = match &options.access {
            None => None,
            Some(access) => {
                let master = match (&options.key, &options.password) {
                    (Some(_), Some(_)) => return Err(invalid("Give a key or a password, not both")),
                    (Some(key), None) if !key.starts_with("jza1-") => keys::parse_key(key)?,
                    _ => return Err(invalid("An access-controlled file needs the owner's master key (jzk1-...) as `key`")),
                };
                let mut grants = grantings(&access.grants, &groups, &master)?;
                // A masked column's shown and unmasked columns go with it (spec 7.6.8): a grant of its group gets
                // theirs too.
                grant_open_groups(&mut grants, &masking, &groups);
                let edit_limits = edit_limits(
                    &grants,
                    options.package.as_ref().and_then(|package| package.edit.as_ref()),
                    &tables,
                    &carried.limits,
                )?;
                let locks = writer_locks(&options.locks, true, carried.locks)?;
                let masks = owner_masks(&masking);
                // A saved shape that a key certainly sees and cannot run is refused now; what depends on the
                // partitions the file comes to have, and on the time it is written, when it is finished.
                let certain = |grant: &&Granting| grant.expires.is_none_or(|expires| options.created.is_some_and(|created| expires > created));
                shapes_fit_keys(&shapes, &tables, &grants.iter().filter(certain).collect::<Vec<_>>(), &HashMap::new())?;
                let salt = crypto::random_bytes::<32>()?;
                let (mut header, mut owner) = (crypto::random_bytes::<32>()?, crypto::random_bytes::<32>()?);
                let keys = AccessKeys::new(salt, Secret::new(header), Some(Secret::new(owner)), Vec::new(), Vec::new(), Vec::new());
                let secrets = (Secret::new(header), Secret::new(owner));
                header.fill(0);
                owner.fill(0);
                std::hint::black_box((&header, &owner));
                preamble[4] |= FLAG_ENCRYPTED | FLAG_ACCESS;
                preamble[24..56].copy_from_slice(&salt);
                Some(Shared {
                    keys: Keys::Access(keys),
                    file_id,
                    salt,
                    master,
                    header: secrets.0,
                    owner: secrets.1,
                    grants,
                    partitions: Vec::new(),
                    known: HashMap::new(),
                    groups,
                    indexes: tables.iter().map(|_| Vec::new()).collect(),
                    file_groups: Vec::new(),
                    locks,
                    masks,
                    edit_limits,
                })
            }
        };
        let sealing = if shared.is_none() && (options.key.is_some() || options.password.is_some()) {
            let salt = crypto::random_bytes::<32>()?;
            let master = match (&options.key, &options.password) {
                (Some(_), Some(_)) => return Err(invalid("Give a key or a password, not both")),
                (Some(key), None) => keys::parse_key(key)?,
                (None, Some(password)) => {
                    if password.is_empty() {
                        return Err(invalid("The password is empty"));
                    }
                    let rounds = std::num::NonZeroU32::new(options.kdf_iterations).filter(|_| KDF_ITERATIONS.contains(&options.kdf_iterations));
                    let rounds =
                        rounds.ok_or_else(|| invalid(format!("kdf_iterations must be from {} to {}", KDF_ITERATIONS.start(), KDF_ITERATIONS.end())))?;
                    preamble[4] |= FLAG_PASSWORD;
                    preamble[56..60].copy_from_slice(&rounds.get().to_le_bytes());
                    crypto::password_key(password, &salt, rounds)
                }
                (None, None) => return Err(invalid("Give a key or a password")),
            };
            preamble[4] |= FLAG_ENCRYPTED;
            preamble[24..56].copy_from_slice(&salt);
            let (data, index) = (Secret::new(crypto::random_bytes::<32>()?), Secret::new(crypto::random_bytes::<32>()?));
            let mut keys = FileKeys::new(master, salt);
            keys.set_keyring(data.bytes(), index.bytes(), &[]);
            Some(Sealing {
                keys,
                file_id,
                data,
                index,
                files: None,
            })
        } else {
            None
        };
        if options.regroup {
            // Rows stored a partition at a time: a sort order must start with the partition column (rows already
            // grouped).
            if !tables.iter().any(|table| table.partition_by.is_some()) {
                return Err(invalid("regroup applies to access-controlled files with partition_by"));
            }
            for table in &tables {
                let (Some(partition), order) = (&table.partition_by, order_of(table)) else {
                    continue;
                };
                if order.first().is_some_and(|first| first.column != *partition) {
                    return Err(in_table(
                        table,
                        invalid(format!(
                            "regroup would break the sort order [{}]: it needs no sorted_by, or one that starts with the \
                             partition column '{partition}' (then rows are already grouped)",
                            describe(&order)
                        )),
                    ));
                }
            }
        }
        let mut writer = Writer {
            out,
            position: 0,
            written: tables.iter().map(|_| None).collect(),
            tables,
            current: 0,
            columns: Vec::new(),
            options: WriteOptions { metadata, ..options.clone() },
            buffers: Vec::new(),
            chunk_rows: 0,
            chunk_bytes: 0,
            rows: 0,
            chunks: Vec::new(),
            parts: Vec::new(),
            groups: Vec::new(),
            partition_column: None,
            chunk_partition: Value::Null,
            log: Vec::new(),
            indexes: Vec::new(),
            sort_columns: Vec::new(),
            last_sorted: Vec::new(),
            sealing,
            shared,
            stored: Stored::default(),
            settings: None,
            files: None,
            regranted: None,
            shapes,
            masking,
            failed: false,
            continued: None,
            appended: None,
            appended_partitions: Vec::new(),
            held: None,
            regroup_limits: (REGROUP_ROWS, REGROUP_BYTES),
            compact_pages: false,
            reports: None,
        };
        writer.begin_table(0)?;
        Ok((writer, preamble))
    }

    /// Makes a declared table the one rows go to, with nothing of the table before it left.
    fn begin_table(&mut self, index: usize) -> Result<()> {
        let (sort_columns, indexes) = prepare(&self.tables[index])?;
        let layout = layout(&self.tables[index], self.shared.is_some(), &sort_columns)?;
        self.groups = layout.groups;
        self.partition_column = layout.partition;
        // Rows are held back by partition unless they come sorted by the partition column (then already grouped).
        let regroup = self.options.regroup && layout.partition.is_some() && sort_columns.is_empty();
        self.held = regroup.then(Held::default);
        let columns = self.tables[index].columns.clone();
        self.buffers = columns.iter().map(Buffer::new).collect();
        self.log = columns
            .iter()
            .map(|column| {
                let mut paths = Vec::new();
                leaf_paths(column, &mut Vec::new(), &mut paths);
                ColumnLog {
                    leaves: paths.into_iter().map(|path| LeafLog { path, ..LeafLog::default() }).collect(),
                    ..ColumnLog::default()
                }
            })
            .collect();
        self.columns = columns;
        self.indexes = indexes;
        self.sort_columns = sort_columns;
        self.last_sorted.clear();
        self.chunks.clear();
        self.parts.clear();
        self.chunk_rows = 0;
        self.chunk_bytes = 0;
        self.rows = 0;
        self.current = index;
        Ok(())
    }

    /// The name of the table rows go to: empty in a file of one table.
    pub fn table(&self) -> &str {
        &self.tables[self.current].name
    }

    /// Starts another of the tables that were declared: rows written from now on go to it. Tables are written in
    /// any order, each once; the table rows went to until now is done, and one that is never started is written
    /// with no rows.
    pub fn start_table(&mut self, name: &str) -> Result<()> {
        if self.failed {
            return Err(invalid("Writing failed earlier: this file cannot be finished"));
        }
        let declared = self.tables.iter().position(|table| table.name == name);
        let index = declared.ok_or_else(|| invalid(format!("start_table: no table '{name}' was declared")))?;
        if index == self.current || self.written[index].is_some() {
            return Err(invalid(format!("Table '{name}' has already been written")));
        }
        self.end_table()?;
        self.begin_table(index)
    }

    /// The columns of the table rows go to.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The rows written so far to the table rows go to, with `regroup` the rows held back included.
    pub fn row_count(&self) -> u64 {
        self.rows + self.held.as_ref().map_or(0, |held| held.rows as u64)
    }

    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        if let Err(error) = self.out.write_all(bytes) {
            self.failed = true;
            return Err(error.into());
        }
        self.position += bytes.len() as u64;
        Ok(())
    }

    /// Writes a section (spec 4.3) and gives where it is: its offset and its length and, in a shared file, the
    /// SHA-256 of the whole section, which whatever names the section keeps with it (spec 7.6.5).
    fn section(&mut self, raw: &[u8], codec: Codec, id: &str, keyed: Keyed) -> Result<SectionRef> {
        if raw.len() > u32::MAX as usize {
            return Err(invalid("A section exceeds 4 GiB: write smaller chunks"));
        }
        let compressed = match codec {
            Codec::None => None,
            Codec::Deflate => Some(miniz_oxide::deflate::compress_to_vec(raw, self.options.level)).filter(|body| body.len() < raw.len()),
        };
        let body = compressed.as_deref().unwrap_or(raw);
        self.packed_section(raw.len(), u8::from(compressed.is_some()), body, id, keyed)
    }

    /// [`Writer::section`] of a payload that is compressed already: `body`, with the envelope's `codec`, of `raw_length`
    /// bytes before.
    fn packed_section(&mut self, raw_length: usize, codec: u8, body: &[u8], id: &str, keyed: Keyed) -> Result<SectionRef> {
        let mut envelope = [0u8; ENVELOPE_SIZE];
        envelope[0] = codec;
        envelope[4..8].copy_from_slice(&(raw_length as u32).to_le_bytes());
        // In a file with a key every section is encrypted (spec 7.5), after it is compressed, with a key of its own
        // from its name; the file's id, the start of its envelope and its name are bound to it (spec 7.4).
        // The keys of a file with a key or a password: this writer's, or in an append the file's own (spec 11.2).
        let continued_id;
        let file_keys = match (&self.sealing, &self.continued) {
            (Some(sealing), _) => Some((&sealing.keys, &sealing.file_id)),
            (None, Some(continued)) => {
                continued_id = continued.reader.file_id();
                continued.reader.file_keys().map(|keys| (keys, &continued_id))
            }
            (None, None) => None,
        };
        let sealed = match (file_keys, &self.shared, keyed) {
            (None, None, _) | (_, _, Keyed::Open) => None,
            (Some((keys, file_id)), _, _) => {
                envelope[1] = SECTION_ENCRYPTED;
                let derived;
                let key = match keyed {
                    Keyed::Section(Scope::Index) => {
                        derived = keys.section_key(Group::Index, id)?;
                        &derived
                    }
                    Keyed::Files => {
                        derived = keys.section_key(Group::Files, id)?;
                        &derived
                    }
                    Keyed::Content(content) => {
                        derived = keys.content_key(content.bytes(), id);
                        &derived
                    }
                    Keyed::Section(_) => {
                        derived = keys.section_key(Group::Data, id)?;
                        &derived
                    }
                    Keyed::Header | Keyed::Open => keys.header_key(),
                };
                let associated = [&file_id[..], &envelope[..8], id.as_bytes()].concat();
                Some(crypto::seal(key, body, &associated)?)
            }
            // In a shared file, the key is derived from the secret of the section's kind (spec 7.6.3) and its name:
            // no two sections of a file have one name, so no key seals twice.
            (None, Some(shared), _) => {
                envelope[1] = SECTION_ENCRYPTED;
                let key = match keyed {
                    Keyed::Section(scope) => shared.keys.section_key(scope, id)?,
                    Keyed::Header | Keyed::Open => shared.keys.header_key(),
                    // A stored file's block: the key made from its content's own key (spec 6.8).
                    Keyed::Content(content) => shared.keys.content_key(content.bytes(), id),
                    Keyed::Files => return Err(invalid("A file directory of a shared file is keyed by its file group")),
                };
                let associated = [&shared.file_id[..], &envelope[..8], id.as_bytes()].concat();
                Some(crypto::seal(&key, body, &associated)?)
            }
        };
        let stored = sealed.as_deref().unwrap_or(body);
        if stored.len() > u32::MAX as usize {
            return Err(invalid("A section exceeds 4 GiB: write smaller chunks"));
        }
        envelope[8..12].copy_from_slice(&(stored.len() as u32).to_le_bytes());
        envelope[12..16].copy_from_slice(&crc32(stored).to_le_bytes());
        let digest = self.shared.as_ref().map(|_| crypto::sha256(&[&envelope, stored]));
        let at = self.position;
        self.put(&envelope)?;
        self.put(stored)?;
        Ok(SectionRef {
            offset: at,
            length: (ENVELOPE_SIZE + stored.len()) as u32,
            digest,
        })
    }

    /// A catalog section: a tiny one is stored as it is.
    fn catalog_section(&mut self, raw: &[u8], id: &str, keyed: Keyed) -> Result<SectionRef> {
        let codec = if raw.len() < TINY_SECTION { Codec::None } else { self.options.codec };
        self.section(raw, codec, id, keyed)
    }

    /// Stores a file in the file (spec 6.8): `content` under the path, the type and the rest that `file` gives. It
    /// may be called at any time before [`Writer::finish`], between rows too. The same bytes under two paths are
    /// stored once. In a file with a key or a password each content is encrypted with a new key of its own.
    /// What cannot be stored is [`Error::Validation`], and nothing of it is written.
    pub fn add_file(&mut self, file: &StoreFile, content: &[u8]) -> Result<()> {
        self.add_file_from(file, &mut std::io::Cursor::new(content))
    }

    /// Stores a file that is read from `source`, from its start to its end: a file on disk, for one. It is read
    /// twice, first for its SHA-256 and then for its blocks, so that a file of any size is stored with one block
    /// of it (256 KiB) in memory. A source that does not give the same bytes both times is refused, and the file
    /// being written is then of no use.
    pub fn add_file_from<R: std::io::Read + std::io::Seek>(&mut self, file: &StoreFile, source: &mut R) -> Result<()> {
        if self.failed {
            return Err(invalid("Writing failed earlier: nothing more can be written"));
        }
        let mut entry = file_entry(file)?;
        // Per-group actions and a page belong to a shared (access-controlled) file: only its keys see files by group
        // (spec 6.8). A file that is not shared refuses them, as the other libraries do.
        if self.shared.is_none() {
            if !entry.authored_group_actions.is_empty() {
                return Err(invalid(format!(
                    "File '{}': group_actions need an access-controlled file (only its keys see files by group)",
                    entry.path
                )));
            }
            if entry.authored_page.is_some() {
                return Err(invalid(format!(
                    "File '{}': page needs an access-controlled file (use package.pages)",
                    entry.path
                )));
            }
        }
        if let Some(lock) = &file.lock {
            let locks = self.shared.as_ref().map_or(&[][..], |shared| &shared.locks);
            if !locks.iter().any(|known| known.id == *lock) {
                let known: Vec<&str> = locks.iter().map(|known| known.id.as_str()).collect();
                let known = if known.is_empty() { "the file has none".to_owned() } else { known.join(", ") };
                return Err(invalid(format!("File '{}': no lock '{lock}' ({known})", entry.path)));
            }
        }
        if self.stored.entries.iter().any(|other| other.path == entry.path) {
            return Err(invalid(format!("File '{}' is added twice", entry.path)));
        }
        // First the SHA-256 and the size: bytes that the file already stores are not stored again.
        let mut buffer = vec![0u8; FILE_BLOCK_SIZE];
        let mut hash = crypto::Sha256::new();
        let mut size = 0u64;
        source.seek(std::io::SeekFrom::Start(0))?;
        loop {
            let n = fill(source, &mut buffer)?;
            hash.update(&buffer[..n]);
            size += n as u64;
            if n < buffer.len() {
                break;
            }
        }
        let sha256 = crate::files::hex(&hash.finish());
        // A content is stored once for its bytes and its lock: the same bytes under another lock are another.
        let slot = content_slot(&sha256, file.lock.as_deref());
        if let Some(id) = self.stored.by_hash.get(&slot) {
            entry.content = *id;
            self.stored.entries.push(entry);
            return Ok(());
        }
        // Then the blocks: each a section of its own, `file/<id>/<b>`.
        let id = self.stored.next;
        let key = match self.sealing.is_some() || self.shared.is_some() {
            true => Some(Secret::new(crypto::random_bytes::<32>()?)),
            false => None,
        };
        let mut blocks = Vec::with_capacity(size.div_ceil(FILE_BLOCK_SIZE as u64) as usize);
        let mut hash = crypto::Sha256::new();
        let mut read = 0u64;
        let changed = |path: &str| invalid(format!("File '{path}' changed while it was being stored"));
        if let Err(error) = source.seek(std::io::SeekFrom::Start(0)) {
            return Err(error.into());
        }
        while read < size {
            let n = match fill(source, &mut buffer) {
                Ok(n) => n,
                Err(error) => {
                    self.failed = !blocks.is_empty();
                    return Err(error.into());
                }
            };
            if n == 0 || read + n as u64 > size {
                self.failed = true;
                return Err(changed(&entry.path));
            }
            hash.update(&buffer[..n]);
            read += n as u64;
            let keyed = key.as_ref().map_or(DATA, Keyed::Content);
            let block = self.section(&buffer[..n], self.options.codec, &format!("file/{id}/{}", blocks.len()), keyed)?;
            blocks.push(block);
        }
        // A source that still has bytes, or gave others, is not the file whose SHA-256 was taken.
        let more = fill(source, &mut buffer[..1]).unwrap_or(1);
        if more != 0 || crate::files::hex(&hash.finish()) != sha256 {
            self.failed = true;
            return Err(changed(&entry.path));
        }
        let stored = StoredContent {
            id,
            size,
            block_size: FILE_BLOCK_SIZE as u64,
            sha256,
            key,
            lock: file.lock.clone(),
            blocks,
        };
        entry.content = self.stored.add(slot, stored);
        self.stored.entries.push(entry);
        Ok(())
    }

    /// Turns a freshly-authored file's per-group actions and page (spec 6.8) into the per-group directory entries
    /// (`in_groups`) that [`Writer::directory_text`] writes, so the bytes are what the round-trip path produces.
    /// Runs at finish, where the tables and the document's settings are known: a page's table must be one of them,
    /// `online` needs allowed origins, and the page must not also be a package page. A file with neither is left as
    /// it is, so its bytes do not change. Only shared files reach here with authored fields (checked at add time).
    fn enrich_authored_files(&mut self) -> Result<()> {
        if self
            .stored
            .entries
            .iter()
            .all(|e| e.authored_group_actions.is_empty() && e.authored_page.is_none())
        {
            return Ok(());
        }
        let tables: Vec<String> = self.tables.iter().map(|table| table.name.clone()).collect();
        // An append keeps the document's settings and may not have the tables here: skip the table check then, as the
        // other libraries do for a partial write.
        let know_tables = !tables.is_empty();
        let package = self.options.package.clone();
        let has_origins = package.as_ref().is_some_and(|package| !package.allowed_origins.is_empty());
        let package_pages: Vec<&str> = package
            .as_ref()
            .map_or_else(Vec::new, |package| package.pages.iter().map(|page| page.path.as_str()).collect());
        for entry in &mut self.stored.entries {
            if entry.authored_group_actions.is_empty() && entry.authored_page.is_none() {
                continue;
            }
            let page = match &entry.authored_page {
                None => None,
                Some(page) => {
                    if package_pages.contains(&entry.path.as_str()) {
                        return Err(invalid(format!("File '{}': its page is also in package.pages", entry.path)));
                    }
                    if page.online.is_some() && !has_origins {
                        return Err(invalid(format!("File '{}': page.online needs allowedOrigins", entry.path)));
                    }
                    if let Some(table) = &page.table {
                        if know_tables && !tables.contains(table) {
                            return Err(invalid(format!("File '{}': page.table '{table}' is not a table of the file", entry.path)));
                        }
                    }
                    Some(group_page_json(page, &entry.path)?)
                }
            };
            // A directory entry for every group the file is in: the group's own actions, else the file's (so a group
            // with no override writes the same bytes), and the page, written once in every group's directory.
            entry.in_groups = entry
                .groups
                .iter()
                .map(|group| {
                    let actions = entry
                        .authored_group_actions
                        .iter()
                        .find(|(name, _)| name == group)
                        .map_or_else(|| entry.actions.clone(), |(_, actions)| actions.clone());
                    crate::files::InGroup {
                        group: group.clone(),
                        actions,
                        page: page.clone(),
                    }
                })
                .collect();
        }
        Ok(())
    }

    /// The header's member for the embedded files (spec 6.8): the directory, written here, of every path and
    /// content, the next content id, and the document's settings. `None` for a file with neither.
    fn files_member(&mut self) -> Result<Option<Message>> {
        let package = self.options.package.clone();
        if self.stored.entries.is_empty() && package.is_none() && self.settings.is_none() && self.shapes.is_empty() && self.files.is_none() {
            return Ok(None);
        }
        self.enrich_authored_files()?;
        // In an append the sections of the directories have its number in their ids (spec 4.4).
        let suffix = self.files.as_ref().map_or_else(String::new, |files| format!("/{}", files.segment));
        let mut settings = String::new();
        if let Some(files) = &self.files {
            settings.push_str(&files.settings);
        } else if let Some(kept) = &self.settings {
            // Under the name the grants' limits ask for (spec 7.9.1).
            let by_key = self.shared.as_ref().is_some_and(|shared| shared.edit_limits);
            let members = kept.as_object().unwrap_or_default().iter().map(|(name, value)| {
                let name = if by_key && name == "edit" { "editByKey" } else { name };
                (name.to_owned(), value.clone())
            });
            crate::export::json_text(&mut settings, &Json::Object(members.collect()));
        } else if let Some(package) = &package {
            let paths: Vec<&str> = self.stored.entries.iter().map(|file| file.path.as_str()).collect();
            let tables: Vec<&str> = self.tables.iter().map(|table| table.name.as_str()).collect();
            let by_key = self.shared.as_ref().is_some_and(|shared| shared.edit_limits);
            crate::export::json_text(&mut settings, &package_json(package, Some(&paths), &tables, by_key)?);
        }
        // Each locked content's key sealed under its lock's key, once for every directory that lists it.
        let mut sealed: Vec<Option<String>> = Vec::with_capacity(self.stored.contents.len());
        let locks = self.shared.as_ref().map_or(&[][..], |shared| &shared.locks);
        for content in &self.stored.contents {
            let Some(lock) = &content.lock else {
                sealed.push(None);
                continue;
            };
            let lock = locks.iter().find(|known| known.id == *lock).expect("a content's lock is one of the file's");
            let key = content.key.as_ref().expect("a content of a shared file has a key");
            let mut text = String::new();
            crate::export::base64(&mut text, &crate::locks::seal_content_key(&lock.key, &lock.id, content.id, key.bytes())?);
            sealed.push(Some(text));
        }
        let mut member = Message::default();
        if self.shared.is_some() {
            // In a shared file, a directory for each file group (spec 6.8), keyed by the group's secret: a key
            // opens those of the groups it sees. The groups in the order of their names.
            let of_files = self.stored.entries.iter().flat_map(|file| &file.groups);
            let mut names: Vec<String> = of_files.chain(self.shapes.iter().flat_map(|shape| &shape.groups)).cloned().collect();
            names.sort_by(|a, b| crate::files::text_order(a, b));
            names.dedup();
            for name in &names {
                let shared = self.shared.as_ref().expect("a shared file");
                let id = shared
                    .access()
                    .partition_id(name)
                    .ok_or_else(|| invalid("Only the owner key writes a shared file"))?;
                let id = keys::base64_text(&id);
                // It holds the contents' keys: its text is cleared once it is written.
                let mut directory = self.directory_text(Some(name), &sealed).into_bytes();
                let written = self.section(
                    &directory,
                    self.options.codec,
                    &format!("files/dir/{id}{suffix}"),
                    Keyed::Section(Scope::Files(&id)),
                );
                directory.fill(0);
                std::hint::black_box(&directory);
                let mut listed = Message::default();
                listed.bytes(1, id.as_bytes());
                listed.section(2, written?);
                member.always(1, &listed.0);
            }
            self.shared.as_mut().expect("a shared file").file_groups = names;
        } else {
            // The directory is encrypted with the keyring's secret for files, which a file has once it has any (spec 7.3).
            if let Some(sealing) = &mut self.sealing {
                if sealing.files.is_none() {
                    let files = Secret::new(crypto::random_bytes::<32>()?);
                    sealing.keys.set_keyring(sealing.data.bytes(), sealing.index.bytes(), files.bytes());
                    sealing.files = Some(files);
                }
            }
            // It holds the contents' keys: its text is cleared once it is written.
            let mut directory = self.directory_text(None, &sealed).into_bytes();
            let written = self.section(&directory, self.options.codec, &format!("files/dir{suffix}"), Keyed::Files);
            directory.fill(0);
            std::hint::black_box(&directory);
            let mut listed = Message::default();
            listed.bytes(1, b"*");
            listed.section(2, written?);
            member.always(1, &listed.0);
        }
        member.uint(2, self.stored.next);
        member.bytes(3, settings.as_bytes());
        if let Some(files) = &self.files {
            member.uint(4, files.segment);
        }
        Ok(Some(member))
    }

    /// The text of a file directory (spec 6.8). With no `group`, the one directory of a file that is not shared:
    /// every path with its groups, every content, every saved shape with its groups. With a `group`, that group's
    /// directory in a shared file: its paths, the contents they refer to and its shapes, and no group's name.
    fn directory_text(&self, group: Option<&str>, sealed: &[Option<String>]) -> String {
        let listed = |groups: &[String]| group.is_none_or(|name| groups.iter().any(|known| known == name));
        let mut referred = vec![false; self.stored.contents.len()];
        let mut directory = String::from("{\"files\":[");
        // In the order of their paths, as the other libraries list them.
        let mut files: Vec<&FileEntry> = self.stored.entries.iter().filter(|file| listed(&file.groups)).collect();
        files.sort_by(|a, b| crate::files::text_order(&a.path, &b.path));
        for (n, file) in files.into_iter().enumerate() {
            referred[file.content] = true;
            directory.push_str(if n > 0 { ",{\"path\":" } else { "{\"path\":" });
            crate::export::json_string(&mut directory, &file.path);
            directory.push_str(",\"type\":");
            crate::export::json_string(&mut directory, &file.media_type);
            directory.push_str(&format!(",\"content\":{}", self.stored.contents[file.content].id));
            if group.is_none() {
                directory.push_str(",\"groups\":[");
                for (n, group) in file.groups.iter().enumerate() {
                    directory.push_str(if n > 0 { "," } else { "" });
                    crate::export::json_string(&mut directory, group);
                }
                directory.push(']');
            }
            // In a shared file each group's directory has the file's actions, and its page, for that group.
            let own = group.and_then(|name| file.in_groups.iter().find(|known| known.group == name));
            let actions = own.map_or(&file.actions, |own| &own.actions);
            if !actions.is_empty() {
                directory.push_str(",\"actions\":{");
                for (n, (name, allowed)) in actions.iter().enumerate() {
                    directory.push_str(if n > 0 { "," } else { "" });
                    crate::export::json_string(&mut directory, name);
                    directory.push(':');
                    crate::export::json_text(&mut directory, allowed);
                }
                directory.push('}');
            }
            if let Some(page) = own.and_then(|own| own.page.as_ref()) {
                directory.push_str(",\"page\":");
                crate::export::json_text(&mut directory, page);
            }
            directory.push('}');
        }
        directory.push_str("],\"contents\":[");
        let contents = self.stored.contents.iter().enumerate().filter(|(id, _)| referred[*id]);
        for (n, (_, content)) in contents.enumerate() {
            directory.push_str(if n > 0 { "," } else { "" });
            directory.push_str(&format!(
                "{{\"id\":{},\"size\":{},\"sha256\":\"{}\",\"blockSize\":{}",
                content.id, content.size, content.sha256, content.block_size
            ));
            match (&content.lock, &content.key) {
                // A locked content's key is in `locks`, sealed under its lock's key (spec 6.8.1).
                (Some(lock), _) => {
                    directory.push_str(",\"lock\":");
                    crate::export::json_string(&mut directory, lock);
                }
                (None, Some(key)) => {
                    directory.push_str(",\"key\":\"");
                    crate::export::base64(&mut directory, key.bytes());
                    directory.push('"');
                }
                (None, None) => {}
            }
            directory.push_str(",\"blocks\":[");
            for (n, block) in content.blocks.iter().enumerate() {
                directory.push_str(&format!(
                    "{}{{\"offset\":{},\"length\":{}",
                    if n > 0 { "," } else { "" },
                    block.offset,
                    block.length
                ));
                // In a shared file, the SHA-256 of the block's whole section, which readers check (spec 6.8).
                if let Some(digest) = &block.digest {
                    directory.push_str(",\"digest\":\"");
                    crate::export::base64(&mut directory, digest);
                    directory.push('"');
                }
                directory.push('}');
            }
            directory.push_str("]}");
        }
        directory.push(']');
        // The locks of this directory's contents, each with the keys it seals of them.
        let locks = self.shared.as_ref().map_or(&[][..], |shared| &shared.locks);
        let mut first = true;
        for lock in locks {
            let of_lock = |id: &usize| referred[*id] && self.stored.contents[*id].lock.as_deref() == Some(lock.id.as_str());
            let mut contents = (0..self.stored.contents.len()).filter(of_lock).peekable();
            if contents.peek().is_none() {
                continue;
            }
            directory.push_str(if first { ",\"locks\":[{\"id\":" } else { ",{\"id\":" });
            first = false;
            crate::export::json_string(&mut directory, &lock.id);
            directory.push_str(&format!(",\"kind\":\"{}\",\"salt\":\"", lock.kind.name()));
            crate::export::base64(&mut directory, &lock.salt);
            directory.push('"');
            if let Some(iterations) = lock.iterations {
                directory.push_str(&format!(",\"iterations\":{iterations}"));
            }
            directory.push_str(",\"keys\":{");
            for (n, at) in contents.enumerate() {
                let id = self.stored.contents[at].id;
                let key = sealed.get(at).and_then(Option::as_deref).expect("a locked content's key is sealed");
                directory.push_str(&format!("{}\"{id}\":\"{key}\"", if n > 0 { "," } else { "" }));
            }
            directory.push('}');
            if let Some(address) = &lock.key_service {
                directory.push_str(",\"keyService\":");
                crate::export::json_string(&mut directory, address);
            }
            directory.push('}');
        }
        if !first {
            directory.push(']');
        }
        let mut shapes = self.shapes.iter().filter(|shape| listed(&shape.groups)).peekable();
        if shapes.peek().is_some() {
            directory.push_str(",\"shapes\":[");
            for (n, shape) in shapes.enumerate() {
                directory.push_str(if n > 0 { ",{\"name\":" } else { "{\"name\":" });
                crate::export::json_string(&mut directory, &shape.name);
                if let Some(description) = &shape.description {
                    directory.push_str(",\"description\":");
                    crate::export::json_string(&mut directory, description);
                }
                if shape.default {
                    directory.push_str(",\"default\":true");
                }
                if let Some(table) = &shape.table {
                    directory.push_str(",\"table\":");
                    crate::export::json_string(&mut directory, table);
                }
                if group.is_none() {
                    directory.push_str(",\"groups\":[");
                    for (n, group) in shape.groups.iter().enumerate() {
                        directory.push_str(if n > 0 { "," } else { "" });
                        crate::export::json_string(&mut directory, group);
                    }
                    directory.push(']');
                }
                directory.push_str(",\"shape\":");
                crate::export::json_text(&mut directory, &shape.shape);
                directory.push('}');
            }
            directory.push(']');
        }
        directory.push('}');
        directory
    }

    /// Appends a row: one value for each column, in the columns' order. A value that is not of its column's type,
    /// or a null where the column allows none, is [`Error::Validation`], and the row is not written.
    pub fn write_row(&mut self, mut row: Vec<Value>) -> Result<()> {
        if self.failed {
            return Err(invalid("Writing failed earlier: this file cannot be finished"));
        }
        // A table with masked columns (spec 7.6.8): the row comes with its columns, or with those the masks add as
        // well; what a masked value shows, and the values of the rows not masked, are made here.
        if let Some(masking) = self.masking.get(self.current).filter(|masking| !masking.masks.is_empty()) {
            masking.apply(&mut row);
        }
        if row.len() != self.columns.len() {
            return Err(invalid(format!("A row has {} values and the table {} columns", row.len(), self.columns.len())));
        }
        for (column, value) in self.columns.iter().zip(&row) {
            check(column, value)?;
        }
        if !self.sort_columns.is_empty() {
            // Rows may be equal in the order, never before the row before them.
            let order = self
                .last_sorted
                .iter()
                .zip(&self.sort_columns)
                .map(|(last, (at, comparison))| comparison.compare(last, &row[*at]))
                .find(|order| order.is_ne());
            if order == Some(Ordering::Greater) {
                return Err(invalid(format!(
                    "Row {} is out of order for sorted_by [{}]",
                    self.rows,
                    describe(&order_of(&self.tables[self.current]))
                )));
            }
            self.last_sorted.clear();
            self.last_sorted.extend(self.sort_columns.iter().map(|(at, _)| row[*at].clone()));
        }
        if self.held.is_some() {
            return self.hold(row);
        }
        self.add_row(row)
    }

    /// `WriteOptions::regroup`: holds a row with its partition's. A partition's rows are written once they fill a
    /// chunk; when the rows held reach a limit, the partitions holding the most are written until half of it is held.
    fn hold(&mut self, row: Vec<Value>) -> Result<()> {
        self.compact_held();
        let name = partition_name(self.partition_column.map_or(&Value::Null, |at| &row[at]));
        let bytes: usize = row.iter().map(estimate).sum();
        let held = self.held.as_mut().expect("a regrouped table");
        let place = match held.places.get(&name) {
            Some(place) => *place,
            None => {
                held.partitions.push(Some(HeldPartition {
                    name: name.clone(),
                    rows: Vec::new(),
                    bytes: 0,
                }));
                held.places.insert(name, held.partitions.len() - 1);
                held.partitions.len() - 1
            }
        };
        let partition = held.partitions[place].as_mut().expect("a partition held");
        partition.rows.push(row);
        partition.bytes += bytes;
        held.rows += 1;
        held.bytes += bytes;
        if partition.rows.len() >= self.options.chunk_rows || partition.bytes >= self.options.chunk_bytes {
            return self.write_held(place);
        }
        let (most_rows, most_bytes) = self.regroup_limits;
        if held.rows >= most_rows || held.bytes >= most_bytes {
            // The partitions holding the most first; of those holding as many, the first held first.
            let mut most: Vec<(usize, usize)> = held
                .partitions
                .iter()
                .enumerate()
                .filter_map(|(place, p)| p.as_ref().map(|p| (place, p.rows.len())))
                .collect();
            most.sort_by_key(|place| std::cmp::Reverse(place.1));
            for (place, _) in most {
                let held = self.held.as_ref().expect("a regrouped table");
                if held.rows <= most_rows / 2 && held.bytes <= most_bytes / 2 {
                    break;
                }
                self.write_held(place)?;
            }
        }
        Ok(())
    }

    /// Writes the rows a partition holds, and lets it go.
    fn write_held(&mut self, place: usize) -> Result<()> {
        let held = self.held.as_mut().expect("a regrouped table");
        let partition = held.partitions[place].take().expect("a partition held");
        held.places.remove(&partition.name);
        held.rows -= partition.rows.len();
        held.bytes -= partition.bytes;
        for row in partition.rows {
            self.add_row(row)?;
        }
        Ok(())
    }

    /// Takes the places of the partitions written out away, once they are most of them: before a row is held, so that
    /// there are never many more places than partitions held.
    fn compact_held(&mut self) {
        let Some(held) = self.held.as_mut() else { return };
        if held.partitions.len() < 64 || held.places.len() * 2 > held.partitions.len() {
            return;
        }
        held.partitions.retain(Option::is_some);
        for (place, partition) in held.partitions.iter().enumerate() {
            held.places.insert(partition.as_ref().expect("kept").name.clone(), place);
        }
    }

    /// Writes the rows of every partition held, the first held first: at the end of the table.
    fn write_all_held(&mut self) -> Result<()> {
        let Some(held) = self.held.as_mut() else { return Ok(()) };
        let partitions = std::mem::take(&mut held.partitions);
        held.places.clear();
        held.rows = 0;
        held.bytes = 0;
        for partition in partitions.into_iter().flatten() {
            for row in partition.rows {
                self.add_row(row)?;
            }
        }
        Ok(())
    }

    /// Adds a row that was checked to the chunk being gathered, and ends the chunk when it is full.
    fn add_row(&mut self, row: Vec<Value>) -> Result<()> {
        if self.shared.is_some() {
            // A chunk holds rows of one partition only (spec 7.6.2), so that a key is given whole chunks: a row of
            // another partition than the chunk's ends the chunk.
            let partition = self.partition_column.map_or(&Value::Null, |at| &row[at]);
            if self.chunk_rows > 0 && *partition != self.chunk_partition {
                self.end_chunk()?;
            }
            if self.chunk_rows == 0 {
                self.chunk_partition = partition.clone();
            }
        }
        for (at, _, builder) in &mut self.indexes {
            match builder {
                IndexBuilder::Sorted(builder) => builder.add(self.rows, &row[*at]),
                IndexBuilder::Trigram(builder) => builder.add(self.rows, &row[*at]),
            }
        }
        for (buffer, value) in self.buffers.iter_mut().zip(row) {
            self.chunk_bytes += buffer.add(value);
        }
        self.chunk_rows += 1;
        self.rows += 1;
        if self.chunk_rows >= self.options.chunk_rows || self.chunk_bytes >= self.options.chunk_bytes {
            self.end_chunk()?;
        }
        Ok(())
    }

    fn end_chunk(&mut self) -> Result<()> {
        if self.chunk_rows == 0 {
            return Ok(());
        }
        let rows = self.chunk_rows;
        if let Some(reports) = &mut self.reports {
            reports.written += rows as u64;
            (reports.each)(Progress {
                stage: Stage::Write,
                done: reports.written,
                total: reports.total,
            })?;
        }
        let (mut raw, mut body) = (Vec::with_capacity(self.chunk_bytes), Vec::new());
        let mut leaves = Vec::new();
        for (buffer, log) in self.buffers.iter_mut().zip(&mut self.log) {
            let (min, max) = buffer.bounds();
            log.nulls.push(buffer.null_count);
            log.min.push(min);
            log.max.push(max);
            if !log.leaves.is_empty() {
                buffer.leaves(&mut leaves);
                for (leaf, (count, nulls, min, max)) in log.leaves.iter_mut().zip(leaves.drain(..)) {
                    leaf.counts.push(count);
                    leaf.nulls.push(nulls);
                    leaf.min.push(min);
                    leaf.max.push(max);
                }
            }
        }
        // In a shared file the chunk is of the partition its rows name (spec 7.6.2): the value's text, digits for
        // an int, the empty text for null; `*` in a table with no partition column.
        let mut partition = (0, String::new());
        if let Some(shared) = &mut self.shared {
            let at = match (self.partition_column, &self.chunk_partition) {
                (None, _) => shared.partition(WHOLE_TABLE)?,
                (Some(_), Value::String(name)) => shared.partition(name)?,
                (Some(_), Value::Int(number)) => shared.partition(&number.to_string())?,
                (Some(_), _) => shared.partition("")?,
            };
            partition = (at, shared.partitions[at as usize].id.clone());
        }
        // A part for each column group (spec 6.3): in a file that is not shared, the one part of the default group.
        let ordinal = self.first_ordinal() + self.chunks.len() as u64;
        let table = self.table_number();
        for g in 0..self.groups.len() {
            raw.clear();
            for at in &self.groups[g].1 {
                self.buffers[*at].encode(&mut raw, &mut body);
            }
            let group = self.groups[g].0.clone();
            let id = format!("{table}/chunk/{ordinal}/{group}");
            let keyed = Keyed::Section(Scope::Part(&partition.1, &group));
            let part = self.section(&raw, self.options.codec, &id, keyed)?;
            self.parts.push(part);
        }
        self.chunks.push(ChunkEntry {
            row_start: self.rows - rows as u64,
            row_count: rows as u64,
            partition: partition.0,
        });
        self.chunk_rows = 0;
        self.chunk_bytes = 0;
        Ok(())
    }

    /// Ends the table rows go to: its last chunk, its indexes, its chunks' statistics and directory. What the
    /// header says of it is kept for when the file is finished.
    fn end_table(&mut self) -> Result<()> {
        self.write_all_held()?;
        self.held = None;
        self.end_chunk()?;

        // The indexes (spec 8). A sorted index: its pages, the rows of its null cells, then its directory, which
        // says where they are. A table with no rows lists its indexes too.
        let codec = self.options.codec;
        let mut index_refs = Vec::with_capacity(self.indexes.len());
        let count = self.indexes.len() as u64;
        for (at, kind, builder) in std::mem::take(&mut self.indexes) {
            // The names of an index's sections (spec 8): they key them in a file with a key.
            let base = format!("{}/index/{}/{kind}{}", self.table_number(), self.columns[at].name, self.index_suffix());
            let section = match builder {
                IndexBuilder::Trigram(builder) => self.section(&builder.section(), codec, &base, INDEX)?,
                IndexBuilder::Sorted(mut builder) => {
                    let nulls = std::mem::take(&mut builder.nulls);
                    let mut pages = Vec::new();
                    let compact = self.options.compact_indexes;
                    builder.pages(PAGE_BYTES, compact, |page| {
                        self.compact_pages |= compact;
                        let section = self.section(&page.raw, codec, &format!("{base}/page/{}", pages.len()), INDEX)?;
                        pages.push((page.first, page.count, section));
                        Ok::<(), Error>(())
                    })?;
                    let nulls = if nulls.is_empty() {
                        None
                    } else {
                        Some(self.section(&nulls.section(), codec, &format!("{base}/nulls"), INDEX)?)
                    };
                    let mut directory = Message::default();
                    for (first, ..) in &pages {
                        directory.always(1, first);
                    }
                    directory.packed(2, pages.iter().map(|page| page.1));
                    directory.packed(3, differences(pages.iter().map(|page| page.2.offset)));
                    directory.packed(4, pages.iter().map(|page| u64::from(page.2.length)));
                    // In a shared file each page's digest (spec 7.6.5): none in any other file.
                    directory.bytes(5, &pages.iter().filter_map(|page| page.2.digest).flatten().collect::<Vec<u8>>());
                    if let Some(nulls) = nulls {
                        directory.section(6, nulls);
                    }
                    self.catalog_section(&directory.0, &base, INDEX)?
                }
            };
            let mut index = Message::default();
            index.bytes(1, self.columns[at].name.as_bytes());
            index.bytes(2, kind.as_bytes());
            index.section(3, section);
            // An append's index covers its rows: the number of the append that wrote it (spec 8.3).
            index.uint(4, self.continued.as_ref().map_or(0, |continued| continued.append));
            index_refs.push(index.0);
            if let Some(reports) = &mut self.reports {
                (reports.each)(Progress {
                    stage: Stage::Indexes,
                    done: index_refs.len() as u64,
                    total: Some(count),
                })?;
            }
        }

        // Statistics (spec 6.4), a section for each column so that a filter reads its own columns' only; then the
        // chunk directory of the table's one partition (spec 6.3). A table with no rows has neither. A shared file
        // has them for each partition.
        let mut directory = None;
        let mut partitions: Vec<([u8; keys::PARTITION_ID_SIZE], SectionRef)> = Vec::new();
        if self.shared.is_some() {
            partitions = self.shared_directories()?;
        } else if !self.chunks.is_empty() {
            let mut blocks = Vec::with_capacity(self.columns.len());
            for log in std::mem::take(&mut self.log) {
                let mut statistics = Message::default();
                statistics.always(1, &column_statistics(&log, 0..self.chunks.len()).0);
                let id = format!("{}/stats/*/{}{}", self.table_number(), blocks.len(), self.segment_suffix());
                blocks.push(self.catalog_section(&statistics.0, &id, DATA)?);
            }
            let chunks = &self.chunks;
            let mut message = Message::default();
            let first = self.first_ordinal();
            message.packed(1, differences(first..first + chunks.len() as u64));
            message.packed(2, differences(chunks.iter().map(|c| c.row_start)));
            message.packed(3, chunks.iter().map(|c| c.row_count));
            message.packed(4, differences(self.parts.iter().map(|part| part.offset)));
            message.packed(5, self.parts.iter().map(|part| u64::from(part.length)));
            for (position, block) in blocks.into_iter().enumerate() {
                let mut statistics = Message::default();
                statistics.packed(1, std::iter::once(position as u64));
                statistics.section(2, block);
                message.always(7, &statistics.0);
            }
            let scope = Keyed::Section(Scope::Directory(WHOLE_TABLE));
            let id = format!("{}/dir/*{}", self.table_number(), self.segment_suffix());
            directory = Some(self.catalog_section(&message.0, &id, scope)?);
        }
        // An append: the header it ends with is made of the file's, with these added (`finish_append`).
        if self.continued.is_some() {
            self.appended = Some((directory, index_refs));
            self.appended_partitions = partitions;
            return Ok(());
        }

        // The table (spec 6.2): its name, its columns by column group, and its partitions. In a shared file a
        // restricted group's columns are in a section of the group's own (spec 7.6.5), so that a key that was not
        // given the group does not learn their names.
        let mut table = Message::default();
        table.bytes(1, self.tables[self.current].name.as_bytes());
        table.uint(2, self.columns.len() as u64);
        for g in 0..self.groups.len() {
            let name = self.groups[g].0.clone();
            let mut group = Message::default();
            group.bytes(1, name.as_bytes());
            if name == DEFAULT_GROUP {
                for position in &self.groups[g].1 {
                    group.always(2, &definition(&self.columns[*position], *position).0);
                }
            } else {
                let mut definitions = Message::default();
                for position in &self.groups[g].1 {
                    definitions.always(1, &definition(&self.columns[*position], *position).0);
                }
                let id = format!("{}/columns/{name}", self.current);
                let section = self.catalog_section(&definitions.0, &id, Keyed::Section(Scope::Definitions(&name)))?;
                group.uint(3, self.groups[g].1.len() as u64);
                group.section(4, section);
            }
            table.always(3, &group.0);
        }
        // The order: its plain leading keys, which every reader relies on; and all its keys when one of them compares
        // text in another way (spec 6.7).
        let order = order_of(&self.tables[self.current]);
        for key in order.iter().take_while(|key| key.is_plain()) {
            table.bytes(4, key.column.as_bytes());
        }
        if let Some(at) = self.partition_column {
            table.bytes(5, self.columns[at].name.as_bytes());
        }
        table.uint(6, self.rows);
        table.uint(8, self.chunks.len() as u64);
        if let Some(directory) = directory {
            let mut partition = Message::default();
            partition.section(2, directory);
            table.always(9, &partition.0);
        }
        // A shared file's partitions, in the order of their ids (spec 6.3): in the header, or above 64 of them in a
        // section of their own, where a key holder finds its own. Each with its id first.
        partitions.sort_unstable_by_key(|partition| partition.0);
        let listed = |into: &mut Message, field: u64| {
            for (id, directory) in &partitions {
                let mut partition = Message::default();
                partition.bytes(1, id);
                partition.section(2, *directory);
                into.always(field, &partition.0);
            }
        };
        if partitions.len() > INLINE_PARTITIONS {
            // Ids and digests do not compress, and a reader looks through the list for its own: stored as it is.
            let mut list = Message::default();
            listed(&mut list, 1);
            let id = format!("{}/partitions", self.current);
            let section = self.section(&list.0, Codec::None, &id, Keyed::Section(Scope::Catalog))?;
            table.section(10, section);
        } else {
            listed(&mut table, 9);
        }
        // The indexes: in the table, or in a shared file in the owner catalog (spec 7.6.5), which only the owner
        // reads: they describe every partition, and name columns of restricted groups.
        match &mut self.shared {
            Some(shared) => shared.indexes[self.current] = index_refs,
            None => {
                for index in &index_refs {
                    table.always(11, index);
                }
            }
        }
        if !order.iter().all(SortKey::is_plain) {
            for key in &order {
                let mut sort = Message::default();
                sort.bytes(1, key.column.as_bytes());
                sort.uint(2, u64::from(key.nocase));
                sort.uint(3, u64::from(key.natural));
                table.always(13, &sort.0);
            }
        }
        self.written[self.current] = Some(table.0);
        Ok(())
    }

    /// In a shared file, the statistics and the chunk directory of each partition of the table (spec 6.3, 6.4,
    /// 7.6.3): a statistics block for each column group, keyed as the group's chunk parts are, and a directory
    /// segment with each part's digest, keyed by the partition's secret. Gives each partition's id and directory.
    fn shared_directories(&mut self) -> Result<Vec<([u8; keys::PARTITION_ID_SIZE], SectionRef)>> {
        // The table's partitions in the order they were first written, each with its chunks.
        let mut order: Vec<(u32, Vec<usize>)> = Vec::new();
        let mut place: HashMap<u32, usize> = HashMap::new();
        for (ordinal, chunk) in self.chunks.iter().enumerate() {
            let at = *place.entry(chunk.partition).or_insert_with(|| {
                order.push((chunk.partition, Vec::new()));
                order.len() - 1
            });
            order[at].1.push(ordinal);
        }
        let g = self.groups.len();
        let (table, first) = (self.table_number(), self.first_ordinal());
        let mut written = Vec::with_capacity(order.len());
        for (partition, chunks) in order {
            let (id, bytes) = match &self.shared {
                Some(shared) => (shared.partitions[partition as usize].id.clone(), shared.partitions[partition as usize].bytes),
                None => return Err(invalid("Only a shared file has partitions")),
            };
            // An append's segment of a partition is numbered after the partition's own (`/<k>`, spec 4.4).
            let suffix = match self.continued.as_ref().and_then(|continued| continued.partition_segments.get(&id)) {
                Some(k) if *k > 0 => format!("/{k}"),
                _ => String::new(),
            };
            let mut blocks = Vec::with_capacity(g);
            for b in 0..g {
                let mut statistics = Message::default();
                for position in &self.groups[b].1 {
                    statistics.always(1, &column_statistics(&self.log[*position], chunks.iter().copied()).0);
                }
                let group = self.groups[b].0.clone();
                let section_id = format!("{table}/stats/{id}/{b}{suffix}");
                blocks.push(self.catalog_section(&statistics.0, &section_id, Keyed::Section(Scope::Part(&id, &group)))?);
            }
            let parts = || chunks.iter().flat_map(|ordinal| &self.parts[ordinal * g..(ordinal + 1) * g]);
            let mut message = Message::default();
            message.packed(1, differences(chunks.iter().map(|ordinal| first + *ordinal as u64)));
            message.packed(2, differences(chunks.iter().map(|ordinal| self.chunks[*ordinal].row_start)));
            message.packed(3, chunks.iter().map(|ordinal| self.chunks[*ordinal].row_count));
            message.packed(4, differences(parts().map(|part| part.offset)));
            message.packed(5, parts().map(|part| u64::from(part.length)));
            message.bytes(6, &parts().filter_map(|part| part.digest).flatten().collect::<Vec<u8>>());
            for (b, block) in blocks.into_iter().enumerate() {
                let mut statistics = Message::default();
                statistics.packed(1, self.groups[b].1.iter().map(|position| *position as u64));
                statistics.section(2, block);
                message.always(7, &statistics.0);
            }
            let section_id = format!("{table}/dir/{id}{suffix}");
            let directory = self.catalog_section(&message.0, &section_id, Keyed::Section(Scope::Directory(&id)))?;
            written.push((bytes, directory));
        }
        Ok(written)
    }

    /// The key slots of a shared file (spec 7.6.4): the owner's, with `H` and `O`, and one for each grant, with
    /// `H` and the secrets of the partitions and the column groups it was granted, and no other secret.
    fn key_slots(shared: &Shared, grants: &[&Granting]) -> Result<Vec<access::Slot>> {
        let keys = shared.access();
        let mut slots = Vec::with_capacity(1 + grants.len());
        let bundle = access::owner_bundle(&shared.header, &shared.owner);
        slots.push(access::seal_slot(&shared.master, None, &shared.salt, &shared.file_id, bundle)?);
        if grants.is_empty() {
            return Ok(slots);
        }
        // Each partition's secret, derived once: a grant may have them all.
        let secrets = shared
            .partitions
            .iter()
            .map(|partition| keys.partition(&partition.id))
            .collect::<Result<Vec<Secret>>>()?;
        // The id of each file group that has a directory (spec 6.8): made as a partition's id is.
        let file_groups = shared
            .file_groups
            .iter()
            .map(|name| {
                let id = keys.partition_id(name).ok_or_else(|| invalid("Only the owner key writes a shared file"))?;
                Ok((name.as_str(), keys::base64_text(&id)))
            })
            .collect::<Result<Vec<(&str, String)>>>()?;
        for grant in grants {
            // The partitions the file has, in the grant's order, each once; one that was granted and is not in the
            // file gives nothing.
            let mut places: Vec<u32> = Vec::new();
            match &grant.rows {
                Granted::All => places.extend(0..shared.partitions.len() as u32),
                Granted::Named(names) => {
                    for at in names.iter().filter_map(|name| shared.known.get(name).copied()) {
                        if !places.contains(&at) {
                            places.push(at);
                        }
                    }
                }
            }
            let partitions: Vec<(&str, &str, &Secret)> = places
                .iter()
                .map(|at| {
                    let partition = &shared.partitions[*at as usize];
                    (partition.id.as_str(), partition.name.as_str(), &secrets[*at as usize])
                })
                .collect();
            let mut groups: Vec<&str> = Vec::new();
            for name in match &grant.columns {
                Granted::All => &shared.groups,
                Granted::Named(names) => names,
            } {
                if !groups.contains(&name.as_str()) {
                    groups.push(name);
                }
            }
            let masked = |name: &str| shared.masks.iter().find(|mask| mask.group == name);
            let columns = groups
                .iter()
                .filter(|name| masked(name).is_none())
                .map(|name| Ok((*name, keys.column_group(name)?)))
                .collect::<Result<Vec<(&str, Secret)>>>()?;
            // A masked column group (spec 7.6.8): its secret sealed under its lock, with the column, under `masks`.
            let mut mask_locks = String::new();
            let mut mask_groups = String::new();
            let mut locks_seen: Vec<&str> = Vec::new();
            for mask in groups.iter().filter_map(|name| masked(name)) {
                let lock = shared
                    .locks
                    .iter()
                    .find(|lock| lock.id == mask.lock)
                    .expect("a mask's lock is one of the file's");
                if !locks_seen.contains(&lock.id.as_str()) {
                    mask_locks.push_str(if locks_seen.is_empty() { "" } else { "," });
                    locks_seen.push(&lock.id);
                    crate::export::json_string(&mut mask_locks, &lock.id);
                    mask_locks.push_str(&format!(":{{\"kind\":\"{}\",\"salt\":\"", lock.kind.name()));
                    crate::export::base64(&mut mask_locks, &lock.salt);
                    mask_locks.push('"');
                    if let Some(iterations) = lock.iterations {
                        mask_locks.push_str(&format!(",\"iterations\":{iterations}"));
                    }
                    if let Some(address) = &lock.key_service {
                        mask_locks.push_str(",\"keyService\":");
                        crate::export::json_string(&mut mask_locks, address);
                    }
                    mask_locks.push('}');
                }
                mask_groups.push_str(if mask_groups.is_empty() { "" } else { "," });
                crate::export::json_string(&mut mask_groups, &mask.group);
                mask_groups.push_str(":{\"lock\":");
                crate::export::json_string(&mut mask_groups, &lock.id);
                mask_groups.push_str(",\"sealed\":\"");
                let secret = keys.column_group(&mask.group)?;
                crate::export::base64(
                    &mut mask_groups,
                    &crate::locks::seal_group_secret(&lock.key, &lock.id, &mask.group, secret.bytes())?,
                );
                mask_groups.push_str(&format!("\",\"column\":{{\"table\":{},\"position\":{},\"name\":", mask.table, mask.position));
                crate::export::json_string(&mut mask_groups, &mask.column);
                mask_groups.push_str(&format!(",\"type\":\"{}\"", mask.type_name));
                for (name, column) in [("shown", &mask.shown), ("unmasked", &mask.unmasked)] {
                    if let Some(column) = column {
                        mask_groups.push_str(&format!(",\"{name}\":"));
                        crate::export::json_string(&mut mask_groups, column);
                    }
                }
                mask_groups.push_str("}}");
            }
            let masks = (!locks_seen.is_empty()).then(|| format!("{{\"locks\":{{{mask_locks}}},\"groups\":{{{mask_groups}}}}}"));
            let submission = access::submission_key(&shared.master, &access::slot_id(&grant.secret));
            // The secret of each file group the key sees: it opens that group's directory.
            let files = file_groups
                .iter()
                .filter(|(name, _)| sees_file_group(grant, name, &shared.known))
                .map(|(_, id)| Ok((id.as_str(), keys.file_group(id)?)))
                .collect::<Result<Vec<(&str, Secret)>>>()?;
            let bundle = access::access_bundle(
                &shared.header,
                &partitions,
                &columns,
                &submission,
                &files,
                masks.as_deref(),
                grant.expires,
                grant.share.is_some(),
                shared
                    .edit_limits
                    .then(|| grant.edit.as_ref().map_or_else(|| "{}".to_owned(), EditLimit::json_text))
                    .as_deref(),
            );
            slots.push(access::seal_slot(&grant.secret, grant.share.as_ref(), &shared.salt, &shared.file_id, bundle)?);
        }
        Ok(slots)
    }

    /// The owner directory (spec 7.6.5), as JSON: the partitions' names, the file groups' names and the grants, with
    /// their keys. Only the owner reads it.
    fn owner_directory_text(shared: &Shared, grants: &[&Granting]) -> String {
        let mut directory = String::from("{\"partitions\":[");
        for (n, partition) in shared.partitions.iter().enumerate() {
            directory.push_str(if n > 0 { "," } else { "" });
            crate::export::json_string(&mut directory, &partition.name);
        }
        directory.push(']');
        // The file groups that have a directory, by name: only the owner reads their names (spec 6.8).
        if !shared.file_groups.is_empty() {
            directory.push_str(",\"fileGroups\":[");
            for (n, name) in shared.file_groups.iter().enumerate() {
                directory.push_str(if n > 0 { "," } else { "" });
                crate::export::json_string(&mut directory, name);
            }
            directory.push(']');
        }
        directory.push_str(",\"grants\":[");
        let granted = |out: &mut String, granted: &Granted| match granted {
            Granted::All => out.push_str("\"*\""),
            Granted::Named(names) => {
                out.push('[');
                for (n, name) in names.iter().enumerate() {
                    out.push_str(if n > 0 { "," } else { "" });
                    crate::export::json_string(out, name);
                }
                out.push(']');
            }
        };
        for (n, grant) in grants.iter().enumerate() {
            directory.push_str(if n > 0 { ",{\"key\":" } else { "{\"key\":" });
            crate::export::json_string(&mut directory, &grant.text);
            directory.push_str(",\"rows\":");
            granted(&mut directory, &grant.rows);
            directory.push_str(",\"columns\":");
            if shared.masks.is_empty() {
                granted(&mut directory, &grant.columns);
            } else {
                // Masked groups in `maskedColumns`, and every group as those listed with `allColumns` (spec 7.6.8): a
                // writer that doesn't know masks then grants no one a masked group when it rewrites the file.
                let names = match &grant.columns {
                    Granted::All => &shared.groups,
                    Granted::Named(names) => names,
                };
                let is_masked = |name: &&String| shared.masks.iter().any(|mask| mask.group == **name);
                let plain: Vec<String> = names.iter().filter(|name| !is_masked(name)).cloned().collect();
                let masked: Vec<String> = names.iter().filter(is_masked).cloned().collect();
                granted(&mut directory, &Granted::Named(plain));
                if !masked.is_empty() {
                    directory.push_str(",\"maskedColumns\":");
                    granted(&mut directory, &Granted::Named(masked));
                }
                if grant.columns == Granted::All {
                    directory.push_str(",\"allColumns\":true");
                }
            }
            if let Some(label) = &grant.label {
                directory.push_str(",\"label\":");
                crate::export::json_string(&mut directory, label);
            }
            if let Some(files) = grant.files.as_ref().filter(|files| **files != Granted::Named(Vec::new())) {
                directory.push_str(",\"files\":");
                granted(&mut directory, files);
            }
            if let Some(expires) = grant.expires {
                directory.push_str(",\"expires\":");
                crate::export::json_string(&mut directory, &crate::value::datetime_text(expires));
            }
            match &grant.share {
                // The share is kept here, for the owner alone, and never in the key's slot (spec 7.7).
                Some(share) => {
                    directory.push_str(",\"mode\":\"online\",\"share\":\"");
                    crate::export::base64(&mut directory, share.bytes());
                    directory.push('"');
                }
                None => directory.push_str(",\"mode\":\"offline\""),
            }
            // What the key may send back (spec 7.9.1): with limits, on every grant, `{}` for none.
            if shared.edit_limits {
                directory.push_str(",\"edit\":");
                directory.push_str(&grant.edit.as_ref().map_or_else(|| "{}".to_owned(), EditLimit::json_text));
            }
            directory.push('}');
        }
        directory.push(']');
        // Every lock with its key and, for an online one, its secret: the owner opens every lock, and writers that
        // rewrite the file keep them (spec 6.8.1).
        for (n, lock) in shared.locks.iter().enumerate() {
            directory.push_str(if n > 0 { ",{\"id\":" } else { ",\"locks\":[{\"id\":" });
            crate::export::json_string(&mut directory, &lock.id);
            directory.push_str(&format!(",\"kind\":\"{}\",\"salt\":\"", lock.kind.name()));
            crate::export::base64(&mut directory, &lock.salt);
            directory.push('"');
            if let Some(iterations) = lock.iterations {
                directory.push_str(&format!(",\"iterations\":{iterations}"));
            }
            directory.push_str(",\"key\":\"");
            crate::export::base64(&mut directory, lock.key.bytes());
            directory.push('"');
            if let Some(secret) = &lock.secret {
                directory.push_str(",\"secret\":\"");
                crate::export::base64(&mut directory, secret.bytes());
                directory.push('"');
            }
            if let Some(address) = &lock.key_service {
                directory.push_str(",\"keyService\":");
                crate::export::json_string(&mut directory, address);
            }
            directory.push_str(if n + 1 == shared.locks.len() { "}]" } else { "}" });
        }
        // Every masked column, so rewrites and appends keep them and write each key slot again (spec 7.6.8).
        for (n, mask) in shared.masks.iter().enumerate() {
            directory.push_str(if n > 0 { ",{\"group\":" } else { ",\"masks\":[{\"group\":" });
            crate::export::json_string(&mut directory, &mask.group);
            directory.push_str(",\"lock\":");
            crate::export::json_string(&mut directory, &mask.lock);
            directory.push_str(&format!(",\"table\":{},\"position\":{},\"column\":", mask.table, mask.position));
            crate::export::json_string(&mut directory, &mask.column);
            directory.push_str(&format!(",\"type\":\"{}\"", mask.type_name));
            for (name, column) in [("shown", &mask.shown), ("unmasked", &mask.unmasked)] {
                if let Some(column) = column {
                    directory.push_str(&format!(",\"{name}\":"));
                    crate::export::json_string(&mut directory, column);
                }
            }
            directory.push_str(",\"show\":");
            match &mask.show {
                crate::MaskShow::None => directory.push_str("\"none\""),
                crate::MaskShow::Last(last) => directory.push_str(&format!("{{\"last\":{last}}}")),
                crate::MaskShow::FirstLast { first, last } => directory.push_str(&format!("{{\"first\":{first},\"last\":{last}}}")),
                crate::MaskShow::KeepFormat { last } => directory.push_str(&format!("{{\"keepFormat\":true,\"last\":{last}}}")),
                crate::MaskShow::Column(column) => {
                    directory.push_str("{\"column\":");
                    crate::export::json_string(&mut directory, column);
                    directory.push('}');
                }
            }
            if let Some(rows) = &mask.rows {
                directory.push_str(",\"rows\":");
                crate::export::json_text(&mut directory, rows);
            }
            directory.push_str(if n + 1 == shared.masks.len() { "}]" } else { "}" });
        }
        directory.push('}');
        directory
    }

    /// The end of a shared file before its header (spec 7.6.4, 7.6.5): the owner catalog and the owner directory,
    /// which the header then names, and the key slots in pages with the list of the pages. Gives the header's
    /// member that names the first two, and where the key-slot list is. A grant whose time is not after `created`,
    /// the time the file is written, is left out of both (spec 7.7).
    fn shared_end(&mut self, created: i64) -> Result<Option<(Message, SectionRef)>> {
        let Some(shared) = &self.shared else { return Ok(None) };
        let grants: Vec<&Granting> = shared
            .grants
            .iter()
            .filter(|grant| grant.expires.is_none_or(|expires| expires > created))
            .collect();
        // The owner catalog: each table's indexes.
        let mut catalog = Message::default();
        for (table, indexes) in shared.indexes.iter().enumerate() {
            let mut entry = Message::default();
            entry.uint(1, table as u64);
            for index in indexes {
                entry.always(2, index);
            }
            catalog.always(1, &entry.0);
        }
        let directory = Self::owner_directory_text(shared, &grants);
        let slots = Self::key_slots(shared, &grants)?;

        let catalog = self.catalog_section(&catalog.0, "owner/catalog", Keyed::Section(Scope::Owner))?;
        let (directory, list) = self.who_opens(directory, slots)?;
        let mut member = Message::default();
        member.section(1, directory);
        member.section(2, catalog);
        Ok(Some((member, list)))
    }

    /// Writes the owner directory and the key slots, and gives where the directory and the key-slot list are.
    fn who_opens(&mut self, directory: String, slots: Vec<access::Slot>) -> Result<(SectionRef, SectionRef)> {
        // Not compressed: its size must not hint at the keys and names it holds (spec 7.6.5, 13).
        let mut directory = directory.into_bytes();
        let written = self.section(&directory, Codec::None, "owner", Keyed::Section(Scope::Owner));
        directory.fill(0);
        std::hint::black_box(&directory);
        let directory = written?;

        // The key slots in pages, then the list of the pages, which the owner signs (spec 7.6.4). Not encrypted and
        // not compressed: a reader finds its slot before it has any key, and a sealed slot is random bytes.
        let mut pages = Vec::new();
        for (n, (first, raw)) in access::paged_slots(slots, access::KEY_SLOT_PAGE_BYTES)?.into_iter().enumerate() {
            pages.push((first, self.section(&raw, Codec::None, &format!("keyslots/{n}"), Keyed::Open)?));
        }
        let list = self.section(&access::key_slot_list(&pages), Codec::None, "keyslots", Keyed::Open)?;
        Ok((directory, list))
    }

    /// In an append that gives lists and objects new fields (spec 11.2): each column group of the table as the header
    /// has it, in its order, made again with the new definitions, or `None` for one that stays as it is. Those of a
    /// restricted group are in a new section of its own (spec 7.6.5).
    fn grown_groups(&mut self, table: &[crate::proto::RawField<'_>]) -> Result<Vec<Option<Message>>> {
        let Some(continued) = &self.continued else { return Ok(Vec::new()) };
        let (number, names) = (continued.table, continued.grown.clone());
        let mut groups = Vec::new();
        let mut written = 0;
        for field in table.iter().filter(|field| field.number == 3) {
            let fields = crate::proto::raw_fields(field.payload.unwrap_or_default())?;
            let name = fields.iter().find(|field| field.number == 1).and_then(|field| field.payload);
            let name = String::from_utf8_lossy(name.unwrap_or_default()).into_owned();
            let columns = self.groups.iter().find(|(known, _)| *known == name).map(|(_, columns)| columns.clone());
            let Some(columns) = columns.filter(|columns| columns.iter().any(|at| names.contains(&self.columns[*at].name))) else {
                groups.push(None);
                continue;
            };
            written += columns.iter().filter(|at| names.contains(&self.columns[**at].name)).count();
            let restricted = fields.iter().any(|field| field.number == 4);
            let mut definitions = Message::default();
            for at in &columns {
                definitions.always(if restricted { 1 } else { 2 }, &definition(&self.columns[*at], *at).0);
            }
            // What else the group has stays.
            let mut group = Message::default();
            for field in fields.iter().filter(|field| !matches!(field.number, 2 | 4)) {
                group.0.extend_from_slice(field.stored);
            }
            if restricted {
                let id = format!("{number}/columns/{name}");
                let section = self.catalog_section(&definitions.0, &id, Keyed::Section(Scope::Definitions(&name)))?;
                group.section(4, section);
            } else {
                group.0.extend_from_slice(&definitions.0);
            }
            groups.push(Some(group));
        }
        // Rows with fields that no definition names could not be read.
        if written != names.len() {
            return Err(Error::Unsupported(
                "The table's column groups are not laid out as the core writes them: its columns cannot be given fields".into(),
            ));
        }
        Ok(groups)
    }

    /// In an append to a shared file: the grants of the new version, the file's with those `given` in their place or
    /// after them (spec 11.2), and what their key slots are written from. Checked before any row is written.
    pub(crate) fn regrant(&mut self, given: &[Grant]) -> Result<()> {
        if self.continued.as_ref().is_none_or(|continued| continued.owner.is_none()) {
            return Err(invalid("grants apply only to files shared with access keys"));
        }
        self.regranted = Some(self.grants_again(given)?);
        Ok(())
    }

    fn grants_again(&self, given: &[Grant]) -> Result<GrantsAgain> {
        let (Some(shared), Some(continued)) = (&self.shared, &self.continued) else {
            return Err(no_directory());
        };
        let directory = continued
            .owner
            .as_ref()
            .and_then(|(owner, _)| owner.directory.as_ref())
            .ok_or_else(no_directory)?;
        // The file's tables, whose column groups the grants name; and its masks.
        let reader = &continued.reader;
        let locks = kept_locks(directory)?;
        let lock_ids: Vec<&str> = locks.iter().map(|lock| lock.id.as_str()).collect();
        let listed_masks = crate::update::listed_masks(directory, reader.writer_features())?;
        let mut tables = Vec::new();
        let mut groups: Vec<String> = Vec::new();
        let mut masking = Vec::new();
        for (at, name) in reader.tables().into_iter().enumerate() {
            let table = reader.table(Some(name))?;
            for (group, _) in table.column_groups() {
                if !groups.contains(&group) {
                    groups.push(group);
                }
            }
            let definition = WriteTable {
                name: name.to_owned(),
                columns: table.columns().to_vec(),
                column_groups: crate::update::named_groups(&table),
                ..WriteTable::default()
            };
            let kept: Vec<&Json> = listed_masks.iter().filter(|mask| mask_table(mask) == Some(at)).collect();
            masking.push(crate::masks::kept_masks(&definition.columns, &definition.column_groups, &kept, &lock_ids)?);
            tables.push(definition);
        }
        if listed_masks.iter().any(|mask| mask_table(mask).is_none_or(|at| at >= tables.len())) {
            return Err(Error::Format("The owner directory's masked columns are malformed".into()));
        }
        let mut limits = reader.has_edit_limits()?;
        let (before, given) = with_tokens_kept(directory, given)?;
        let regranted = !given.is_empty();
        let changes = crate::Update {
            grants: given,
            ..crate::Update::default()
        };
        let (grants, carried) = crate::update::grants_after(directory, limits, &changes)?;
        let mut grants = grantings(&grants, &groups, &shared.master)?;
        if regranted {
            grant_open_groups(&mut grants, &masking, &groups);
            check_not_narrower(&before, &grants)?;
            limits = edit_limits(&grants, crate::update::edit_settings(reader)?.as_ref(), &tables, &carried)?;
        }
        Ok(GrantsAgain {
            grants,
            tables,
            groups,
            masks: owner_masks(&masking),
            locks,
            limits,
        })
    }

    /// In an append to a shared file (spec 11.2): who opens the file, written again when a grant has expired, which is
    /// then left out, when rows went into a partition the file did not have, or when the file groups are not what they
    /// were: the keys granted a new one get its secret.
    /// Gives where the new owner directory and key-slot list are, `None` when those of the file stay, and the number
    /// of grants left out. Every grant, lock and mask is made again from the owner directory, with the file's own
    /// secrets: what cannot be read there is refused.
    fn slots_again(&mut self, now: i64) -> Result<(Option<(SectionRef, SectionRef)>, usize)> {
        let (Some(shared), Some(continued)) = (&self.shared, &self.continued) else {
            return Ok((None, 0));
        };
        let Some((owner, _)) = &continued.owner else { return Ok((None, 0)) };
        let directory = owner.directory.as_ref().ok_or_else(no_directory)?;
        let names = |member: &str| -> Result<Vec<String>> {
            let Some(listed) = directory.get(member) else { return Ok(Vec::new()) };
            let names = listed
                .as_array()
                .and_then(|names| names.iter().map(|name| name.as_str().map(str::to_owned)).collect());
            names.ok_or_else(|| Error::Format(format!("The owner directory's {member} are malformed")))
        };
        let partitions = names("partitions")?;
        let known: HashSet<&str> = partitions.iter().map(String::as_str).collect();
        let added: Vec<&str> = shared
            .partitions
            .iter()
            .map(|partition| partition.name.as_str())
            .filter(|name| !known.contains(name))
            .collect();
        let expired = |grant: &Json| {
            let when = grant.get("expires").map(|when| when.as_str().and_then(crate::filter::parse_datetime));
            when.is_some_and(|when| when.is_none_or(|when| when <= now))
        };
        let listed = directory.get("grants").and_then(Json::as_array).unwrap_or_default();
        // The file groups: a new one's secret goes to the keys that see it.
        let mut file_groups = names("fileGroups")?;
        let mut regrouped = false;
        if self.files.is_some() {
            let before: HashSet<&String> = file_groups.iter().collect();
            regrouped = before != shared.file_groups.iter().collect();
            if regrouped {
                file_groups = shared.file_groups.clone();
            }
        }
        let given = self.regranted.is_some();
        if added.is_empty() && !regrouped && !given && !listed.iter().any(expired) {
            return Ok((None, 0));
        }

        let GrantsAgain {
            mut grants,
            tables,
            groups,
            masks,
            locks,
            limits,
        } = match self.regranted.take() {
            Some(again) => again,
            None => self.grants_again(&[])?,
        };
        let (Some(shared), Some(continued)) = (&self.shared, &self.continued) else {
            return Err(no_directory());
        };
        let before = grants.len();
        grants.retain(|grant| grant.expires.is_none_or(|expires| expires > now));
        let dropped = before - grants.len();

        let mut again = Shared {
            keys: Keys::Access(AccessKeys::new(
                shared.salt,
                copied(&shared.header),
                Some(copied(&shared.owner)),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )),
            file_id: shared.file_id,
            salt: shared.salt,
            master: copied(&shared.master),
            header: copied(&shared.header),
            owner: copied(&shared.owner),
            grants,
            partitions: Vec::with_capacity(partitions.len() + added.len()),
            known: HashMap::with_capacity(partitions.len() + added.len()),
            groups,
            indexes: Vec::new(),
            file_groups,
            locks,
            masks,
            edit_limits: limits,
        };
        for name in partitions.iter().map(String::as_str).chain(added.iter().copied()) {
            again.partition(name)?;
        }
        let grants: Vec<&Granting> = again.grants.iter().collect();
        // A key may come to see saved shapes, by its new grant or by a new partition named as a file group is: it can run
        // them.
        if given || added.iter().any(|name| again.file_groups.iter().any(|group| group == name)) {
            shapes_fit_keys(&continued.reader.kept_files(Some(directory))?.shapes, &tables, &grants, &again.known)?;
        }
        let directory = Self::owner_directory_text(&again, &grants);
        let slots = Self::key_slots(&again, &grants)?;
        Ok((Some(self.who_opens(directory, slots)?), dropped))
    }

    /// Ends the file: the last chunk, the chunks' statistics and directory, the header and the trailer; in a shared
    /// file also the key slots and the owner's signature. Gives back what was written to.
    pub fn finish(mut self) -> Result<W> {
        if self.failed {
            return Err(invalid("Writing failed earlier: this file cannot be finished"));
        }
        self.end_table()?;
        // A table that was declared and never started is written with no rows.
        for index in 0..self.tables.len() {
            if self.written[index].is_none() {
                self.begin_table(index)?;
                self.end_table()?;
            }
        }

        // The header (spec 6.1): the tables in the order they were declared.
        let created = match self.options.created {
            Some(ms) => ms,
            None => SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64),
        };
        // Now the partitions the file has are known, and its time: every key that sees a saved shape can run it.
        if let Some(shared) = &self.shared {
            let grants: Vec<&Granting> = shared
                .grants
                .iter()
                .filter(|grant| grant.expires.is_none_or(|expires| expires > created))
                .collect();
            shapes_fit_keys(&self.shapes, &self.tables, &grants, &shared.known)?;
        }
        let metadata = self.options.metadata.as_ref().map_or_else(|| "{}".to_string(), Json::to_string);
        let mut header = Message::default();
        let nested = |column: &Column| matches!(column.column_type, Type::List | Type::Object);
        if self.tables.iter().any(|table| table.columns.iter().any(nested)) {
            header.bytes(1, NESTED_COLUMNS.as_bytes());
        }
        if self.compact_pages {
            header.bytes(1, INDEX_DELTAS.as_bytes());
        }
        // A file with locks: a writer that rewrote it without them would lose the locked contents' keys (spec 12).
        if self.shared.as_ref().is_some_and(|shared| !shared.locks.is_empty()) {
            header.bytes(2, b"file-locks");
        }
        // A file with masked columns: a writer that rewrote its key slots without them would leave keys without the
        // columns (spec 7.6.8).
        if self.shared.as_ref().is_some_and(|shared| !shared.masks.is_empty()) {
            header.bytes(2, b"masked-columns");
        }
        // Grants that limit what keys send back (spec 7.9.1): a writer that rewrote the key slots without the limits
        // would let those keys send more.
        if self.shared.as_ref().is_some_and(|shared| shared.edit_limits) {
            header.bytes(2, b"edit-limits");
        }
        header.uint(3, created as u64);
        header.bytes(6, metadata.as_bytes());
        if let Some(note) = self.options.note.as_ref().filter(|note| !note.is_empty()) {
            header.bytes(13, note.as_bytes());
        }
        for table in self.written.iter().flatten() {
            header.always(7, table);
        }
        let files = self.files_member()?;
        if let Some(sealing) = &self.sealing {
            header.always(8, &sealing.keyring().0);
        }
        if let Some(files) = &files {
            header.always(9, &files.0);
        }
        let shared_end = self.shared_end(created)?;
        if let Some((member, _)) = &shared_end {
            header.always(10, &member.0);
        }
        let written = self.section(&header.0, self.options.codec, "header", Keyed::Header)?;

        // The trailer (spec 4.2): where the header is, a CRC-32, the magic; nothing for key slots and a signature,
        // but in a shared file.
        let mut trailer = [0u8; TRAILER_SIZE];
        trailer[..8].copy_from_slice(&written.offset.to_le_bytes());
        trailer[8..12].copy_from_slice(&written.length.to_le_bytes());
        if let (Some(shared), Some((_, list))) = (&self.shared, &shared_end) {
            // The owner signs the file's id, the key-slot list and the header, each whole section by its SHA-256
            // (spec 7.6.4): the list has each page's digest and the header every other section's, or that of a
            // section that has it.
            let digests = list
                .digest
                .zip(written.digest)
                .ok_or_else(|| invalid("A section of a shared file has no digest"))?;
            let message = access::signed_message_of(&shared.file_id, &digests.0, &digests.1);
            let signature = access::signature(&shared.master, &message)?;
            let signature = self.section(&signature, Codec::None, "signature", Keyed::Open)?;
            trailer[12..20].copy_from_slice(&list.offset.to_le_bytes());
            trailer[20..24].copy_from_slice(&list.length.to_le_bytes());
            trailer[24..32].copy_from_slice(&signature.offset.to_le_bytes());
            trailer[32..36].copy_from_slice(&signature.length.to_le_bytes());
        }
        let crc = crc32(&trailer[..36]);
        trailer[36..40].copy_from_slice(&crc.to_le_bytes());
        trailer[40..].copy_from_slice(MAGIC);
        self.put(&trailer)?;
        if let Err(error) = self.out.flush() {
            return Err(error.into());
        }
        Ok(self.out)
    }

    /// Ends an append (spec 11.2): the table's last chunk, its new directory segment and index entries, its deleted
    /// rows, a delta when the file lists its segments that way, and a new header made of the file's. In
    /// a shared file also the key slots and the owner directory when they change. The trailer is not written: the
    /// caller flushes the sections to disk first.
    pub(crate) fn finish_append(mut self, end: AppendEnd) -> Result<AppendDone<W>> {
        if self.failed {
            return Err(invalid("Writing failed earlier: this append cannot be finished"));
        }
        self.end_table()?;
        let (directory, index_refs) = self.appended.take().unwrap_or_default();
        let Some(continued) = self.continued.as_ref() else {
            return Err(invalid("finish_append ends an append"));
        };
        let (table, append) = (continued.table, continued.append);
        let chunk_count = continued.chunks + self.chunks.len() as u64;
        let rows = self.rows;
        // A shared file: sections are keyed as its catalog is.
        let shared = continued
            .owner
            .as_ref()
            .map(|(owner, _)| (owner.key_slots, owner.key_slots_digest, owner.catalog.clone()));
        let chunk_map = continued.chunk_map.clone().filter(|_| shared.is_some());
        let keep_map = chunk_map.is_some();
        let catalog_scope = if shared.is_some() { Keyed::Section(Scope::Catalog) } else { DATA };
        let partitions = std::mem::take(&mut self.appended_partitions);

        // The deleted rows (spec 11.2): the whole sorted list, a section named by its length.
        let deletes = match &end.deleted {
            Some(ids) => {
                let mut postings = Postings::default();
                for id in ids {
                    postings.add(*id);
                }
                let id = format!("{table}/deletes/{}", ids.len());
                Some((ids.len() as u64, self.catalog_section(&postings.section(), &id, catalog_scope)?))
            }
            None => None,
        };

        let header = crate::proto::raw_fields(&end.header)?;
        let Some(old) = header.iter().filter(|field| field.number == 7).nth(table).and_then(|field| field.payload) else {
            return Err(invalid(format!("The file's header has no table {table}")));
        };
        let old_table = crate::proto::raw_fields(old)?;
        // The new segment goes in a delta when the file has deltas already, or its table lists its partitions in a
        // section; otherwise in the header, with the partition's other segments (spec 11.2).
        let deltas = header.iter().filter(|field| field.number == 11).count();
        // Nor does the header list more than 64 partitions.
        let partition_id = |partition: &[u8]| -> Result<Vec<u8>> {
            let fields = crate::proto::raw_fields(partition)?;
            let id = fields.iter().find(|field| field.number == 1).and_then(|field| field.payload);
            Ok(id.map(<[u8]>::to_vec).unwrap_or_default())
        };
        let mut inline: Vec<Vec<u8>> = Vec::new();
        if shared.is_some() {
            for partition in old_table.iter().filter(|field| field.number == 9).filter_map(|field| field.payload) {
                inline.push(partition_id(partition)?);
            }
        }
        let mut new_partitions: Vec<_> = partitions.iter().filter(|(id, _)| !inline.iter().any(|known| known[..] == id[..])).collect();
        new_partitions.sort_unstable_by_key(|(id, _)| *id);
        let in_delta = deltas > 0
            || old_table.iter().any(|field| field.number == 10)
            || (!new_partitions.is_empty() && inline.len() + new_partitions.len() > INLINE_PARTITIONS);
        let mut delta = None;
        if let (Some(directory), true) = (directory, in_delta) {
            let mut partition = Message::default();
            partition.section(2, directory);
            let mut changed = Message::default();
            changed.uint(1, table as u64);
            changed.always(2, &partition.0);
            let mut message = Message::default();
            message.always(1, &changed.0);
            delta = Some(self.catalog_section(&message.0, &format!("delta/{deltas}"), DATA)?);
        }
        // A shared file's partitions: each new segment with its partition's id, in a delta or after its segments.
        if !partitions.is_empty() && in_delta {
            let mut changed = Message::default();
            changed.uint(1, table as u64);
            for (id, segment) in &partitions {
                let mut partition = Message::default();
                partition.bytes(1, id);
                partition.section(2, *segment);
                changed.always(2, &partition.0);
            }
            let mut message = Message::default();
            message.always(1, &changed.0);
            delta = Some(self.catalog_section(&message.0, &format!("delta/{deltas}"), catalog_scope)?);
        }

        // The table: what the append does not change, as the file has it; then its new counts, segment, indexes and
        // deleted rows.
        let mut new_table = Message::default();
        let mut groups = self.grown_groups(&old_table)?.into_iter();
        let mut placed = in_delta || directory.is_none();
        for field in &old_table {
            match (field.number, field.payload) {
                (6 | 8, _) => {}
                (7 | 12, _) if deletes.is_some() => {}
                (3, Some(_)) => match groups.next().flatten() {
                    Some(group) => new_table.always(3, &group.0),
                    None => new_table.0.extend_from_slice(field.stored),
                },
                // A partition of a shared file that took rows: its segments, and its new one after them.
                (9, Some(partition)) if shared.is_some() && !in_delta => {
                    let id = partition_id(partition)?;
                    while new_partitions.first().is_some_and(|(new, _)| new[..] < id[..]) {
                        let (new, segment) = new_partitions.remove(0);
                        new_table.always(9, &listed_partition(new, *segment).0);
                    }
                    match partitions.iter().find(|(written, _)| written[..] == id[..]) {
                        Some((_, segment)) => {
                            let mut grown = Message(partition.to_vec());
                            grown.section(2, *segment);
                            new_table.always(9, &grown.0);
                        }
                        None => new_table.0.extend_from_slice(field.stored),
                    }
                }
                // The one partition of a file that is not shared: its segments, and the new one after them.
                (9, Some(partition)) if !placed => {
                    let mut grown = Message(partition.to_vec());
                    grown.section(2, directory.expect("a directory to place"));
                    new_table.always(9, &grown.0);
                    placed = true;
                }
                _ => new_table.0.extend_from_slice(field.stored),
            }
        }
        if !placed {
            // A table that had no rows has no partition yet.
            let mut partition = Message::default();
            partition.section(2, directory.expect("a directory to place"));
            new_table.always(9, &partition.0);
        }
        if shared.is_some() && !in_delta {
            for (new, segment) in new_partitions {
                new_table.always(9, &listed_partition(new, *segment).0);
            }
        }
        // The indexes: in the table, or in a shared file in the owner catalog (spec 7.6.5).
        if shared.is_none() {
            for index in &index_refs {
                new_table.always(11, index);
            }
        }
        new_table.uint(6, rows);
        new_table.uint(8, chunk_count);
        if let Some((count, section)) = deletes {
            new_table.uint(7, count);
            new_table.section(12, section);
        }

        // The owner's chunk map (spec 7.6.5): kept, with the chunks appended since its full write, those of earlier
        // appends and these, in a section of this append. A file with none, or with one that does not cover the
        // table, has none afterwards: the owner reads every partition's directory.
        let mut appended_map = None;
        if let (Some(mut map), false) = (chunk_map, self.chunks.is_empty()) {
            for chunk in &self.chunks {
                let id = match &self.shared {
                    Some(writing) => writing.partitions[chunk.partition as usize].bytes,
                    None => return Err(invalid("Only a shared file has partitions")),
                };
                let at = match map.partitions.iter().position(|known| known[..] == id[..]) {
                    Some(at) => at,
                    None => {
                        map.partitions.push(id.to_vec());
                        map.partitions.len() - 1
                    }
                };
                map.partition_of.push(at as u64);
                map.row_counts.push(chunk.row_count);
            }
            let mut message = Message::default();
            message.packed(1, map.row_counts.iter().copied());
            for id in &map.partitions {
                message.always(2, id);
            }
            message.packed(3, map.partition_of.iter().copied());
            let id = format!("{table}/chunkmap/{append}");
            appended_map = Some(self.catalog_section(&message.0, &id, Keyed::Section(Scope::Owner))?);
        }

        // A shared file's owner catalog: the table's indexes and the new ones, and its chunk map.
        let mut access = None;
        if let Some((_, _, catalog)) = &shared {
            let mut entries = Message::default();
            let mut found = false;
            for field in crate::proto::raw_fields(catalog.as_deref().unwrap_or_default())? {
                let Some(entry) = field.payload.filter(|_| field.number == 1) else {
                    entries.0.extend_from_slice(field.stored);
                    continue;
                };
                let fields = crate::proto::raw_fields(entry)?;
                // The entry's table number: field 1, a varint after its one-byte tag; left out for table 0.
                let number = fields.iter().find(|field| field.number == 1).map(|field| &field.stored[1..]);
                let is_table = number.map_or(table == 0, |number| number == varint_bytes(table as u64));
                if !is_table {
                    entries.0.extend_from_slice(field.stored);
                    continue;
                }
                found = true;
                let mut grown = Message::default();
                // The map's full section is kept when it covers the table; the appended one is this append's.
                for field in fields.iter().filter(|field| match field.number {
                    3 => keep_map,
                    4 | 5 => keep_map && appended_map.is_none(),
                    _ => true,
                }) {
                    grown.0.extend_from_slice(field.stored);
                }
                for index in &index_refs {
                    grown.always(2, index);
                }
                if let (true, Some(r)) = (keep_map, appended_map) {
                    grown.section(4, r);
                    grown.uint(5, append);
                }
                entries.always(1, &grown.0);
            }
            if !found {
                let mut entry = Message::default();
                entry.uint(1, table as u64);
                for index in &index_refs {
                    entry.always(2, index);
                }
                entries.always(1, &entry.0);
            }
            access = Some(self.catalog_section(&entries.0, "owner/catalog", Keyed::Section(Scope::Owner))?);
        }
        let files = match self.files.is_some() {
            true => self.files_member()?,
            false => None,
        };
        // With grants given, whether they limit what keys send back may have changed (spec 7.9.1): the header says so.
        let limits = self.regranted.as_ref().map(|again| again.limits);
        let files = match (files, limits) {
            (Some(files), Some(limits)) => Some(with_edit_named(&files.0, limits)?),
            (files, _) => files,
        };
        let (again, expired_grants) = self.slots_again(end.modified)?;

        // The header: the file's, with the table, the time, the count of appends, the metadata and the deltas.
        let mut new_header = Message::default();
        let mut tables = 0;
        let keyring = match (&self.files, &self.sealing) {
            (Some(files), Some(sealing)) if files.new_keyring => Some(sealing),
            _ => None,
        };
        for field in &header {
            match field.number {
                // 4 modified, 5 append_count, 12 previous, 13 note are this version's: never carried from the last.
                4 | 5 | 12 | 13 => {}
                6 if end.metadata.is_some() => {}
                8 if keyring.is_some() => {}
                9 if files.is_some() => {}
                2 if limits.is_some() && field.payload == Some(b"edit-limits") => {}
                9 if limits.is_some() => {
                    let member = with_edit_named(field.payload.unwrap_or_default(), limits == Some(true))?;
                    new_header.always(9, &member.0);
                }
                7 => {
                    if tables == table {
                        new_header.always(7, &new_table.0);
                    } else {
                        new_header.0.extend_from_slice(field.stored);
                    }
                    tables += 1;
                }
                // The owner's sections: the owner directory as it is or the new one, and the new owner catalog.
                10 if access.is_some() => {
                    let mut member = Message::default();
                    if let Some((directory, _)) = again {
                        member.section(1, directory);
                    }
                    for kept in crate::proto::raw_fields(field.payload.unwrap_or_default())? {
                        if kept.number != 2 && !(kept.number == 1 && again.is_some()) {
                            member.0.extend_from_slice(kept.stored);
                        }
                    }
                    member.section(2, access.expect("checked"));
                    new_header.always(10, &member.0);
                }
                _ => new_header.0.extend_from_slice(field.stored),
            }
        }
        if limits == Some(true) {
            new_header.bytes(2, b"edit-limits");
        }
        new_header.uint(4, end.modified as u64);
        new_header.uint(5, append);
        // This version's chain link (spec 11.3): the previous version's trailer offset, and this version's note.
        new_header.uint(12, end.previous);
        if let Some(note) = &end.note {
            new_header.bytes(13, note.as_bytes());
        }
        if let Some(metadata) = &end.metadata {
            new_header.bytes(6, metadata.as_bytes());
        }
        if let Some(delta) = delta {
            new_header.section(11, delta);
        }
        if let Some(sealing) = keyring {
            new_header.always(8, &sealing.keyring().0);
        }
        if let Some(files) = &files {
            new_header.always(9, &files.0);
        }
        let written = self.section(&new_header.0, self.options.codec, "header", Keyed::Header)?;
        if let Err(error) = self.out.flush() {
            self.failed = true;
            return Err(error.into());
        }
        let mut trailer = [0u8; TRAILER_SIZE];
        trailer[..8].copy_from_slice(&written.offset.to_le_bytes());
        trailer[8..12].copy_from_slice(&written.length.to_le_bytes());
        // A shared file: the owner signs the key slots, as they are or the new ones, with the new header (spec 7.6.4).
        if let Some((key_slots, digest, _)) = &shared {
            let (key_slots, digest) = match &again {
                Some((_, list)) => (list, &list.digest.ok_or_else(|| invalid("A section of a shared file has no digest"))?),
                None => (key_slots, digest),
            };
            let (file_id, master) = match (&self.shared, self.continued.as_ref().and_then(|continued| continued.owner.as_ref())) {
                (Some(writing), Some((_, master))) => (writing.file_id, copied(master)),
                _ => return Err(invalid("An append to a shared file has the owner's keys")),
            };
            let header_digest = written.digest.ok_or_else(|| invalid("A section of a shared file has no digest"))?;
            let message = access::signed_message_of(&file_id, digest, &header_digest);
            let signature = access::signature(&master, &message)?;
            let signature = self.section(&signature, Codec::None, "signature", Keyed::Open)?;
            trailer[12..20].copy_from_slice(&key_slots.offset.to_le_bytes());
            trailer[20..24].copy_from_slice(&key_slots.length.to_le_bytes());
            trailer[24..32].copy_from_slice(&signature.offset.to_le_bytes());
            trailer[32..36].copy_from_slice(&signature.length.to_le_bytes());
            if let Err(error) = self.out.flush() {
                self.failed = true;
                return Err(error.into());
            }
        }
        let crc = crc32(&trailer[..36]);
        trailer[36..40].copy_from_slice(&crc.to_le_bytes());
        trailer[40..].copy_from_slice(MAGIC);
        Ok(AppendDone {
            out: self.out,
            trailer,
            expired_grants,
        })
    }
}

/// A partition of a shared file as a table lists it: its id, then its directory.
fn listed_partition(id: &[u8], directory: SectionRef) -> Message {
    let mut partition = Message::default();
    partition.bytes(1, id);
    partition.section(2, directory);
    partition
}

/// A copy of a secret: the writer of an append keeps its own.
fn copied(secret: &Secret) -> Secret {
    let mut bytes = [0u8; crypto::KEY_SIZE];
    bytes.copy_from_slice(secret.bytes());
    Secret::new(bytes)
}

/// A number as a varint's bytes.
fn varint_bytes(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    put_var_uint(&mut out, value);
    out
}

/// An index's sections: its pages, its null postings and its directory, or a trigram index (spec 8).
const INDEX: Keyed<'static> = Keyed::Section(Scope::Index);

/// A column's entry in a statistics section (spec 6.4): its nulls and its bounds in each of `chunks` (their places
/// in the table), and those of its leaves when it is a list or an object.
fn column_statistics(log: &ColumnLog, chunks: impl Iterator<Item = usize> + Clone) -> Message {
    let mut column = Message::default();
    column.packed(1, chunks.clone().map(|c| log.nulls[c]));
    for c in chunks.clone() {
        column.always(2, &log.min[c]);
    }
    for c in chunks.clone() {
        column.always(3, &log.max[c]);
    }
    for leaf in &log.leaves {
        let mut message = Message::default();
        message.packed(1, leaf.path.iter().copied());
        message.packed(2, chunks.clone().map(|c| leaf.counts[c]));
        message.packed(3, chunks.clone().map(|c| leaf.nulls[c]));
        for c in chunks.clone() {
            message.always(4, &leaf.min[c]);
        }
        for c in chunks.clone() {
            message.always(5, &leaf.max[c]);
        }
        column.always(4, &message.0);
    }
    column
}

/// A column's definition (spec 6.2), or that of a list's item or an object's field, with those inside it.
fn definition(column: &Column, position: usize) -> Message {
    let mut definition = Message::default();
    definition.uint(1, position as u64);
    definition.bytes(2, column.name.as_bytes());
    definition.uint(3, type_id(column.column_type));
    definition.uint(4, u64::from(!column.nullable));
    definition.bytes(5, column.description.as_deref().unwrap_or("").as_bytes());
    if let Some(attributes) = &column.attributes {
        definition.bytes(6, attributes.to_string().as_bytes());
    }
    for (position, field) in column.fields.iter().enumerate() {
        definition.always(8, &self::definition(field, position).0);
    }
    if let Some(item) = &column.item {
        definition.always(9, &self::definition(item, 0).0);
    }
    definition
}

fn type_id(column_type: Type) -> u64 {
    match column_type {
        Type::Bool => 1,
        Type::Int => 2,
        Type::Float => 3,
        Type::Decimal => 4,
        Type::String => 5,
        Type::DateTime => 6,
        Type::Binary => 7,
        Type::Json => 8,
        Type::List => 9,
        Type::Object => 10,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blocks of any size become the core's, with nothing lost or out of place.
    #[test]
    fn blocks_of_another_size_become_the_cores() {
        for size in [1, 100_000, FILE_BLOCK_SIZE - 1, FILE_BLOCK_SIZE, FILE_BLOCK_SIZE + 1, 3 * FILE_BLOCK_SIZE + 7] {
            let bytes: Vec<u8> = (0..if size == 1 { 1000 } else { 900_000u32 }).map(|n| (n * 7 / 3) as u8).collect();
            let (mut held, mut stored) = (Vec::new(), Vec::new());
            for block in bytes.chunks(size) {
                let store = |block: &[u8]| {
                    assert_eq!(block.len(), FILE_BLOCK_SIZE);
                    stored.extend_from_slice(block);
                    Ok(())
                };
                reblock(&mut held, block.to_vec(), store).unwrap();
                assert!(held.len() < FILE_BLOCK_SIZE);
            }
            stored.extend_from_slice(&held);
            assert!(stored == bytes, "{size}");
        }
    }

    /// A file of one table with a stored file of two blocks: `before` may change the writer before it finishes.
    fn one_stored_file(path: &std::path::Path, settings: &str, before: impl FnOnce(&mut Writer<std::fs::File>)) {
        let table = WriteTable {
            columns: vec![Column {
                name: "id".into(),
                column_type: Type::Int,
                nullable: true,
                description: None,
                attributes: None,
                item: None,
                fields: Vec::new(),
            }],
            ..WriteTable::default()
        };
        let settings = Json::parse(settings);
        let out = std::fs::File::create(path).unwrap();
        let mut writer = Writer::rewriting(out, vec![table], &WriteOptions::default(), settings, Carried::default()).unwrap();
        let file = StoreFile {
            path: "big.bin".into(),
            ..StoreFile::default()
        };
        writer.add_file(&file, &vec![7; FILE_BLOCK_SIZE + 10]).unwrap();
        before(&mut writer);
        writer.finish().unwrap();
    }

    /// A content whose blocks are of another size than the core's keeps that size in an append, which does not write its
    /// blocks again (spec 6.8), and settings the core does not know stay as they are.
    #[test]
    fn an_append_keeps_the_size_of_the_blocks_and_unknown_settings() {
        let path = std::env::temp_dir().join(format!("jazmin-append-blocks-{}.jzm", std::process::id()));
        let settings = r#"{"title":"T","later":{"than":[1,2.50]}}"#;
        one_stored_file(&path, settings, |writer| {
            let blocks = [5usize, 5, 3].map(|n| writer.section(&vec![9; n], Codec::None, "file/1/0", DATA).unwrap());
            writer.stored.contents[0].block_size = 5;
            writer.stored.contents[0].size = 13;
            writer.stored.contents[0].sha256 = crate::files::hex(&crypto::sha256(&[&[9; 13][..]]));
            writer.stored.contents[0].blocks = blocks.to_vec();
        });
        let given = crate::Append {
            add_files: vec![crate::AddFile {
                file: StoreFile {
                    path: "new.txt".into(),
                    ..StoreFile::default()
                },
                content: crate::FileContent::Bytes(b"new".to_vec()),
            }],
            ..crate::Append::default()
        };
        crate::append(&path, &given).unwrap();
        let reader = crate::Reader::open_path(&path).unwrap();
        assert_eq!(reader.read_file("big.bin").unwrap(), [9; 13]);
        assert_eq!(reader.read_file_range("big.bin", 4, Some(11)).unwrap().len(), 7);
        assert_eq!(reader.file_content_facts("big.bin").unwrap().block_size, 5);
        assert_eq!(reader.header().files.as_ref().unwrap().package, settings);
        std::fs::remove_file(&path).unwrap();
    }

    /// Settings the core does not know are kept as they are, and a stored file whose bytes are not those its
    /// directory says is refused: a rewrite must not give it a new SHA-256 that fits.
    #[test]
    fn an_update_keeps_unknown_settings_and_refuses_a_damaged_file() {
        let path = std::env::temp_dir().join(format!("jazmin-kept-{}.jzm", std::process::id()));
        let settings = r#"{"title":"T","later":{"than":[1,2.50]}}"#;
        one_stored_file(&path, settings, |_| {});
        crate::update(&path, &crate::Update::default()).unwrap();
        let reader = crate::Reader::open_path(&path).unwrap();
        assert_eq!(reader.package().unwrap().unwrap().to_string(), settings);
        assert_eq!(reader.read_file("big.bin").unwrap(), vec![7; FILE_BLOCK_SIZE + 10]);
        drop(reader);

        // Its blocks stay compressed as they are, and are compressed anew when that is asked for.
        let length = || std::fs::metadata(&path).unwrap().len() as usize;
        assert!(length() < FILE_BLOCK_SIZE);
        let plain = crate::Update {
            codec: Some(Codec::None),
            ..crate::Update::default()
        };
        crate::update(&path, &plain).unwrap();
        assert!(length() > FILE_BLOCK_SIZE);
        crate::update(&path, &crate::Update::default()).unwrap();
        assert!(length() > FILE_BLOCK_SIZE);
        let packed = crate::Update {
            level: Some(6),
            ..crate::Update::default()
        };
        crate::update(&path, &packed).unwrap();
        assert!(length() < FILE_BLOCK_SIZE);
        assert_eq!(
            crate::Reader::open_path(&path).unwrap().read_file("big.bin").unwrap(),
            vec![7; FILE_BLOCK_SIZE + 10]
        );

        one_stored_file(&path, settings, |writer| writer.stored.contents[0].sha256 = "0".repeat(64));
        let bytes = std::fs::read(&path).unwrap();
        let error = crate::update(&path, &crate::Update::default()).expect_err("a damaged file was written again");
        assert!(matches!(&error, Error::Format(text) if text.contains("SHA-256")), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_file(&path).unwrap();
    }

    /// `chunk_bytes` counts text by its UTF-16 units, as the JavaScript and .NET writers count it, so that the three
    /// end chunks at the same rows: these 100 rows make 9 chunks in the JavaScript writer (`chunkBytes: 1000`), where
    /// counting UTF-8 bytes made more.
    #[test]
    fn chunk_bytes_counts_text_as_the_other_writers_do() {
        let column = |name: &str, column_type: Type| Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let columns = vec![column("id", Type::Int), column("text", Type::String), column("extra", Type::Json)];
        let options = WriteOptions {
            chunk_bytes: 1000,
            codec: Codec::None,
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(Vec::new(), columns, &options).unwrap();
        for i in 0..100 {
            let text = match i % 3 {
                0 => "é".repeat(100),
                1 => "漢".repeat(50) + "😀",
                _ => "plain text".to_owned(),
            };
            let extra = Json::parse(&format!(r#"{{"note":"{}"}}"#, "ü".repeat(20))).unwrap();
            writer.write_row(vec![Value::Int(i), Value::String(text), Value::Json(extra)]).unwrap();
        }
        let chunks = writer.chunks.len() + usize::from(writer.chunk_rows > 0);
        assert_eq!(chunks, 9);
        for text in ["", "plain", "é", "漢字", "😀", "a😀é漢\u{10ffff}\u{7f}\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}"] {
            assert_eq!(utf16_units(text), text.encode_utf16().count(), "{text}");
        }
    }

    /// `regroup`'s order, as js/src/writer.js makes it: rows held by partition, a partition written once it holds
    /// `chunk_rows` rows or `chunk_bytes`; at a limit, the partitions holding the most (the first held first of
    /// those holding as many) until half of it is held; the rest at the end, the first held first.
    fn regrouped_order(rows: &[(i64, String, usize)], chunk_rows: usize, chunk_bytes: usize, limits: (usize, usize)) -> Vec<i64> {
        let mut held: Vec<(String, Vec<i64>, usize)> = Vec::new();
        let (mut held_rows, mut held_bytes, mut out) = (0, 0, Vec::new());
        for (id, partition, bytes) in rows {
            let place = held.iter().position(|(name, ..)| name == partition).unwrap_or_else(|| {
                held.push((partition.clone(), Vec::new(), 0));
                held.len() - 1
            });
            held[place].1.push(*id);
            held[place].2 += bytes;
            held_rows += 1;
            held_bytes += bytes;
            if held[place].1.len() >= chunk_rows || held[place].2 >= chunk_bytes {
                let (_, ids, bytes) = held.remove(place);
                held_rows -= ids.len();
                held_bytes -= bytes;
                out.extend(ids);
            } else if held_rows >= limits.0 || held_bytes >= limits.1 {
                let mut most: Vec<String> = held.iter().map(|(name, ..)| name.clone()).collect();
                most.sort_by_key(|name| std::cmp::Reverse(held.iter().find(|(n, ..)| n == name).unwrap().1.len()));
                for name in most {
                    if held_rows <= limits.0 / 2 && held_bytes <= limits.1 / 2 {
                        break;
                    }
                    let place = held.iter().position(|(n, ..)| *n == name).unwrap();
                    let (_, ids, bytes) = held.remove(place);
                    held_rows -= ids.len();
                    held_bytes -= bytes;
                    out.extend(ids);
                }
            }
        }
        out.extend(held.into_iter().flat_map(|(_, ids, _)| ids));
        out
    }

    /// `regroup` with small limits: the rows held stay below them, every row is written, and in the order the
    /// JavaScript and .NET libraries keep (`regrouped_order`).
    #[test]
    fn regroup_holds_rows_within_its_limits_in_the_order_of_the_other_libraries() {
        let owner = crate::generate_key().unwrap();
        let holder = crate::generate_access_key(&owner).unwrap();
        let column = |name: &str, column_type: Type| Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let columns = vec![column("id", Type::Int), column("city", Type::String), column("note", Type::String)];
        // 3,000 rows of 12 cities in an order that is not grouped; every 7th row's note is long, of letters that take
        // two UTF-8 bytes and one UTF-16 unit each.
        let mut seed: u32 = 7;
        let rows: Vec<Vec<Value>> = (0..3000)
            .map(|i| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
                let note = if i % 7 == 0 { "é".repeat(300) } else { format!("note {i}") };
                vec![Value::Int(i), Value::String(format!("Città {}", (seed >> 16) % 12)), Value::String(note)]
            })
            .collect();
        let settings = [
            (64, 1 << 20, (100, usize::MAX)),
            (64, 1 << 20, (usize::MAX, 6_000)),
            (4096, 1 << 20, (REGROUP_ROWS, REGROUP_BYTES)),
            (5, 1 << 20, (40, 900)),
            (4096, 2_000, (REGROUP_ROWS, REGROUP_BYTES)), // partitions full by their bytes
        ];
        for (chunk_rows, chunk_bytes, limits) in settings {
            let options = WriteOptions {
                chunk_rows,
                chunk_bytes,
                key: Some(owner.clone()),
                regroup: true,
                access: Some(Access {
                    partition_by: Some("city".into()),
                    grants: vec![Grant {
                        key: holder.clone(),
                        ..Grant::default()
                    }],
                    ..Access::default()
                }),
                ..WriteOptions::default()
            };
            let mut writer = Writer::new(Vec::new(), columns.clone(), &options).unwrap();
            writer.regroup_limits = limits;
            for (given, row) in rows.iter().enumerate() {
                writer.write_row(row.clone()).unwrap();
                let held = writer.held.as_ref().unwrap();
                assert!(
                    held.rows < limits.0 && held.bytes < limits.1,
                    "{limits:?}: {} rows, {} bytes",
                    held.rows,
                    held.bytes
                );
                assert!(
                    held.partitions.len() <= 65.max(2 * held.places.len() + 1),
                    "{chunk_rows} {limits:?}: {} places, {} held",
                    held.partitions.len(),
                    held.places.len()
                );
                assert!(held.partitions.iter().flatten().all(|p| p.rows.len() < chunk_rows && p.bytes < chunk_bytes));
                assert_eq!(writer.row_count(), given as u64 + 1, "rows given, those held included");
            }
            let bytes = writer.finish().unwrap();
            let reader = crate::Reader::open_with(bytes, &crate::OpenOptions::key(owner.clone())).unwrap();
            let stored: Vec<i64> = reader
                .table(None)
                .unwrap()
                .rows(&crate::Query::default())
                .unwrap()
                .rows
                .iter()
                .map(|row| match row[0] {
                    Value::Int(id) => id,
                    _ => panic!("an id"),
                })
                .collect();
            let given: Vec<(i64, String, usize)> = rows
                .iter()
                .map(|row| match (&row[0], &row[1], &row[2]) {
                    // An int counts 5; text its UTF-16 units and 1, as js/src/writer.js estimateSize counts them.
                    (Value::Int(id), Value::String(city), Value::String(note)) => (*id, city.clone(), 5 + city.chars().count() + 1 + note.chars().count() + 1),
                    _ => panic!("a row"),
                })
                .collect();
            assert_eq!(stored, regrouped_order(&given, chunk_rows, chunk_bytes, limits), "{chunk_rows} {limits:?}");
        }
    }

    /// With limits per key the document's settings are stored as `editByKey`, else as `edit` (spec 7.9.1); a limit is
    /// JSON with the members it gives, in their order.
    #[test]
    fn limits_per_key_are_stored_as_the_spec_says() {
        let package = Package {
            edit: Some(EditSettings {
                key: vec!["id".into()],
                columns: vec!["note".into()],
                ..EditSettings::default()
            }),
            ..Package::default()
        };
        let names = |json: Json| match json {
            Json::Object(members) => members.into_iter().map(|(name, _)| name).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(names(package_json(&package, None, &[""], false).unwrap()), ["edit"]);
        assert_eq!(names(package_json(&package, None, &[""], true).unwrap()), ["editByKey"]);
        let limit = |columns: Option<&[&str]>, add, delete| EditLimit {
            columns: columns.map(|names| names.iter().map(|name| (*name).to_owned()).collect()),
            add,
            delete,
        };
        assert_eq!(limit(None, None, None).json_text(), "{}");
        assert_eq!(limit(None, None, Some(false)).json_text(), r#"{"delete":false}"#);
        assert_eq!(limit(None, Some(true), Some(false)).json_text(), r#"{"add":true,"delete":false}"#);
        assert_eq!(limit(Some(&[]), Some(false), None).json_text(), r#"{"columns":[],"add":false}"#);
        assert_eq!(limit(Some(&["a", "b\""]), None, None).json_text(), r#"{"columns":["a","b\""]}"#);
    }

    /// What a writer keeps of the files it stores (spec 6.8): each content once, with a random key of its own in a
    /// file with a key, and none in a file without; the next content id; a file's type and groups in their
    /// standard form.
    /// Saved shapes as they are stored: in the order of their names by UTF-16 unit, an empty description left
    /// out, the first table not named, groups once and in order. A reader puts them in order and drops an empty
    /// description itself, so only this test sees what is stored.
    /// In a shared file each file group's directory lists its files in the order of their paths, and the contents
    /// they refer to: no other content's key, and no group's name (spec 6.8). The owner directory names the groups.
    #[test]
    fn a_file_groups_directory_holds_its_own_files_only() {
        let owner = crate::generate_key().unwrap();
        let holder = crate::generate_access_key(&owner).unwrap();
        let id = Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let options = WriteOptions {
            key: Some(owner),
            shapes: vec![
                SaveShape {
                    groups: vec!["b".into()],
                    ..SaveShape::new("Of b", Json::parse(r#"{"$rows":"id"}"#).unwrap())
                },
                SaveShape::new("Everyone's", Json::parse(r#"{"$rows":"id"}"#).unwrap()),
            ],
            access: Some(Access {
                masks: Vec::new(),
                grants: vec![Grant {
                    key: holder,
                    files: Some(Granted::Named(vec!["a".into()])),
                    ..Grant::default()
                }],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(Vec::new(), vec![id], &options).unwrap();
        let file = |path: &str, groups: &[&str]| StoreFile {
            path: path.into(),
            groups: groups.iter().map(|group| (*group).to_owned()).collect(),
            ..StoreFile::default()
        };
        writer.add_file(&file("z.txt", &["a"]), b"one").unwrap();
        writer.add_file(&file("b.txt", &["b"]), b"two").unwrap();
        writer.add_file(&file("m.txt", &["a", "b"]), b"three").unwrap();
        writer.add_file(&file("c.txt", &["a"]), b"two").unwrap();
        let listed = |group: Option<&str>| {
            let directory = Json::parse(&writer.directory_text(group, &[])).unwrap();
            let names = |member: &str, name: &str| -> Vec<String> {
                let items = directory.get(member).and_then(Json::as_array).unwrap_or_default();
                items.iter().map(|item| item.get(name).unwrap().to_string()).collect()
            };
            let groups = ["files", "shapes"].iter().any(|member| {
                let items = directory.get(member).and_then(Json::as_array).unwrap_or_default();
                items.iter().any(|item| item.get("groups").is_some())
            });
            (
                names("files", "path").join(","),
                names("contents", "id").join(","),
                names("shapes", "name").join(","),
                groups,
            )
        };
        let text = |files: &str, contents: &str, shapes: &str, groups: bool| (files.to_owned(), contents.to_owned(), shapes.to_owned(), groups);
        assert_eq!(listed(Some("a")), text(r#""c.txt","m.txt","z.txt""#, "0,1,2", "", false));
        assert_eq!(listed(Some("b")), text(r#""b.txt","m.txt""#, "1,2", r#""Of b""#, false));
        assert_eq!(listed(Some("*")), text("", "", r#""Everyone's""#, false));
        assert_eq!(
            listed(None),
            text(r#""b.txt","c.txt","m.txt","z.txt""#, "0,1,2", r#""Everyone's","Of b""#, true)
        );
        // The blocks of a shared file carry their digests; the directory names each group once, the owner's all.
        assert!(writer.directory_text(Some("a"), &[]).contains("\"digest\":\""));
        writer.files_member().unwrap().unwrap();
        let shared = writer.shared.as_ref().unwrap();
        assert_eq!(shared.file_groups, ["*", "a", "b"]);
        let directory = Json::parse(&Writer::<Vec<u8>>::owner_directory_text(shared, &shared.grants.iter().collect::<Vec<_>>())).unwrap();
        assert_eq!(directory.get("fileGroups").unwrap().to_string(), r#"["*","a","b"]"#);
        let grant = &directory.get("grants").and_then(Json::as_array).unwrap()[0];
        assert_eq!(grant.get("files").unwrap().to_string(), r#"["a"]"#);
    }

    /// A shared writer with one file in the group `group`, for the directory-text tests below.
    fn one_file_writer(file: StoreFile) -> Writer<Vec<u8>> {
        let owner = crate::generate_key().unwrap();
        let holder = crate::generate_access_key(&owner).unwrap();
        let options = WriteOptions {
            key: Some(owner),
            access: Some(Access {
                masks: Vec::new(),
                grants: vec![Grant {
                    key: holder,
                    files: Some(Granted::All),
                    ..Grant::default()
                }],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let id = Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let mut writer = Writer::new(Vec::new(), vec![id], &options).unwrap();
        writer.add_file(&file, b"x").unwrap();
        writer.enrich_authored_files().unwrap();
        writer
    }

    /// The one file entry a group's directory lists, as its JSON text (the directory is deterministic: no file id,
    /// no time).
    fn file_entry_text(writer: &Writer<Vec<u8>>, group: &str) -> String {
        let directory = Json::parse(&writer.directory_text(Some(group), &[])).unwrap();
        directory.get("files").and_then(Json::as_array).unwrap()[0].to_string()
    }

    /// Back-compat: a file with no group_actions and no page writes exactly the directory entry it wrote before this
    /// change — the file's own actions, no page. Byte-for-byte, so a regression here would change what is stored.
    #[test]
    fn a_file_without_enrichment_writes_the_same_directory_entry() {
        let file = StoreFile {
            path: "a.txt".into(),
            groups: vec!["a".into()],
            actions: vec![("save".into(), false)],
            ..StoreFile::default()
        };
        let writer = one_file_writer(file);
        assert_eq!(
            file_entry_text(&writer, "a"),
            r#"{"path":"a.txt","type":"text/plain","content":0,"actions":{"save":false}}"#
        );
    }

    /// A freshly-authored file's per-group actions and page (spec 6.8) are written in each group's directory through
    /// the same encoding the round-trip path uses: the group's own actions (the file's where it has no override),
    /// and the page, byte-for-byte, in every group's directory.
    #[test]
    fn authored_group_actions_and_page_are_written_per_group() {
        let file = StoreFile {
            path: "r.txt".into(),
            groups: vec!["a".into(), "b".into(), "c".into()],
            actions: vec![("open".into(), false)],
            group_actions: vec![
                (
                    "a".into(),
                    GroupFileActions {
                        actions: vec![("print".into(), false), ("pdf".into(), false)],
                        pdf: None,
                    },
                ),
                (
                    "b".into(),
                    GroupFileActions {
                        actions: vec![("print".into(), true)],
                        pdf: None,
                    },
                ),
            ],
            page: Some(GroupPage {
                title: "R".into(),
                order: Some(1),
                ..GroupPage::default()
            }),
            ..StoreFile::default()
        };
        let writer = one_file_writer(file);
        // Group a: its own actions, and the page.
        assert_eq!(
            file_entry_text(&writer, "a"),
            r#"{"path":"r.txt","type":"text/plain","content":0,"actions":{"print":false,"pdf":false},"page":{"title":"R","order":1}}"#
        );
        // Group b: its own actions, and the same page.
        assert_eq!(
            file_entry_text(&writer, "b"),
            r#"{"path":"r.txt","type":"text/plain","content":0,"actions":{"print":true},"page":{"title":"R","order":1}}"#
        );
        // Group c has no override: the file's own actions, and the same page.
        assert_eq!(
            file_entry_text(&writer, "c"),
            r#"{"path":"r.txt","type":"text/plain","content":0,"actions":{"open":false},"page":{"title":"R","order":1}}"#
        );
    }

    #[test]
    fn saved_shapes_as_they_are_stored() {
        let table = |name: &str| WriteTable {
            masks: Vec::new(),
            name: name.into(),
            columns: vec![Column {
                name: "id".into(),
                column_type: Type::Int,
                nullable: false,
                description: None,
                attributes: None,
                item: None,
                fields: Vec::new(),
            }],
            ..WriteTable::default()
        };
        let shape = |name: &str| SaveShape::new(name, Json::parse(r#"{"$rows":"id"}"#).unwrap());
        let given = [
            SaveShape {
                description: Some(String::new()),
                table: Some("one".into()),
                groups: vec!["b".into(), "a".into(), "b".into()],
                ..shape("\u{ff5e}")
            },
            SaveShape {
                description: Some("d".into()),
                table: Some("two".into()),
                groups: vec!["x".into(), "*".into()],
                ..shape("\u{1f600}")
            },
            shape("B"),
            shape("a"),
        ];
        let kept = saved_shapes(&given, &[table("one"), table("two")]).unwrap();
        let stored: Vec<_> = kept
            .iter()
            .map(|shape| {
                (
                    shape.name.as_str(),
                    shape.description.as_deref(),
                    shape.table.as_deref(),
                    shape.groups.join(","),
                )
            })
            .collect();
        assert_eq!(
            stored,
            [
                ("B", None, None, "*".to_owned()),
                ("a", None, None, "*".to_owned()),
                ("\u{1f600}", Some("d"), Some("two"), "*".to_owned()),
                ("\u{ff5e}", None, None, "a,b".to_owned()),
            ]
        );
    }

    #[test]
    fn an_origin_is_https_and_in_its_one_form() {
        for origin in [
            "https://api.example.com",
            "https://example.com:8443",
            "https://a-b.example.co.za",
            "https://localhost",
            "https://xn--caf-dma.example",
            "https://1.2.3.4",
            "https://1.2.3.4:1",
            "https://example.com:65535",
            "https://255.255.255.255",
            "https://3com.example",
        ] {
            assert!(https_origin(origin), "{origin}");
        }
        for origin in [
            "",
            "https://",
            "http://example.com",
            "HTTPS://example.com",
            "https:example.com",
            "https://example.com/",
            "https://example.com/a",
            "https://example.com?a",
            "https://example.com#a",
            "https://Example.com",
            "https://example.com:443",
            "https://example.com:",
            "https://example.com:0080",
            "https://example.com:65536",
            "https://example.com:99999999999",
            "https://example.com:8443:1",
            "https://example.com:80a",
            "https://me@example.com",
            "https://me:word@example.com",
            "https://example..com",
            "https://.example.com",
            "https://example.com.",
            "https://exa mple.com",
            "https://exa_mple.com",
            "https://caf\u{e9}.example",
            "https://[::1]",
            "https://1.2.3",
            "https://1.2.3.256",
            "https://1.2.3.04",
            "https://1.2.3.4.5",
            "https://example.0x10",
            "https://example.123",
            "https://*.example.com",
            " https://example.com",
            "https://example.com ",
        ] {
            assert!(!https_origin(origin), "{origin}");
        }
        let long = format!("https://{}.example", "a".repeat(64));
        assert!(!https_origin(&long));
        assert!(https_origin(&format!("https://{}.example", "a".repeat(63))));
        for (length, fits) in [
            ("0", true),
            ("12mm", true),
            ("1cm", true),
            ("0.5in", true),
            ("20px", true),
            ("0mm", true),
            ("12", false),
            ("", false),
            ("mm", false),
            (".5in", false),
            ("5.in", false),
            ("1.2.3mm", false),
            ("-1mm", false),
            ("+1mm", false),
            ("1em", false),
            ("1 mm", false),
            ("12MM", false),
            ("1e2mm", false),
            ("00", false),
        ] {
            assert_eq!(css_length(length), fits, "{length}");
        }
    }

    #[test]
    fn what_is_kept_of_stored_files() {
        let columns = vec![Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }];
        let file = |path: &str| StoreFile {
            path: path.into(),
            ..StoreFile::default()
        };
        let options = WriteOptions {
            key: Some(keys::generate_key().unwrap()),
            ..WriteOptions::default()
        };
        let stored = |options: &WriteOptions| {
            let mut writer = Writer::new(Vec::new(), columns.clone(), options).unwrap();
            writer.add_file(&file("a.bin"), b"one").unwrap();
            writer.add_file(&file("b.bin"), b"two").unwrap();
            writer.add_file(&file("c.bin"), b"one").unwrap();
            writer
        };
        let (mut one, two) = (stored(&options), stored(&options));
        assert_eq!(one.stored.contents.len(), 2);
        assert_eq!(one.stored.entries.iter().map(|entry| entry.content).collect::<Vec<_>>(), [0, 1, 0]);
        let keys_of = |writer: &Writer<Vec<u8>>| -> Vec<Vec<u8>> {
            let key = |content: &StoredContent| content.key.as_ref().unwrap().bytes().to_vec();
            writer.stored.contents.iter().map(key).collect()
        };
        let all = [keys_of(&one), keys_of(&two)].concat();
        for (i, a) in all.iter().enumerate() {
            assert!(a.iter().any(|b| *b != a[0]), "a key of one byte");
            for b in &all[i + 1..] {
                assert_ne!(a, b);
            }
        }
        // No secret for the files until the directory is written; then one, and the next content id is 2.
        assert!(one.sealing.as_ref().unwrap().files.is_none());
        let member = one.files_member().unwrap().unwrap();
        assert!(member.0.ends_with(&[0x10, 2]), "{:?}", &member.0[member.0.len() - 4..]);
        let files = one.sealing.as_ref().unwrap().files.as_ref().unwrap().bytes().to_vec();
        assert!(files != one.sealing.as_ref().unwrap().data.bytes() && files != one.sealing.as_ref().unwrap().index.bytes());
        assert!(files.iter().any(|b| *b != files[0]));
        // With no key a content has no key.
        assert!(stored(&WriteOptions::default()).stored.contents.iter().all(|content| content.key.is_none()));

        // The type is from the last part's extension, whatever its case; a name that only starts with a dot has none.
        for (path, expected) in [
            ("a.HTML", "text/html"),
            ("a.b/c.Jpeg", "image/jpeg"),
            ("a.css/c", "application/octet-stream"),
            (".html", "application/octet-stream"),
            ("x/.css", "application/octet-stream"),
            ("x.", "application/octet-stream"),
            ("x.tar.zip", "application/zip"),
            ("x.unknown", "application/octet-stream"),
        ] {
            assert_eq!(media_type_of(path), expected, "{path}");
        }
        // Groups: each once, in order, and everyone when none is named or `*` is among them.
        let groups = |given: &[&str]| {
            let file = StoreFile {
                groups: given.iter().map(|group| (*group).to_owned()).collect(),
                ..file("x")
            };
            file_entry(&file).unwrap().groups
        };
        assert_eq!(groups(&[]), ["*"]);
        assert_eq!(groups(&["b", "a", "b"]), ["a", "b"]);
        assert_eq!(groups(&["team", "*", "a"]), ["*"]);
        assert_eq!(groups(&["Z", "a", "\u{e9}"]), ["Z", "a", "\u{e9}"]);
    }

    /// Each file has its own id and its own keyring (spec 7.3, 7.5): a section's key is made from the master key and
    /// a keyring secret, so with secrets of its own no file shares a section key with another file of the same key.
    #[test]
    fn each_file_has_an_id_and_keyring_secrets_of_its_own() {
        let columns = vec![Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }];
        let options = WriteOptions {
            key: Some(keys::generate_key().unwrap()),
            ..WriteOptions::default()
        };
        let one = Writer::new(Vec::new(), columns.clone(), &options).unwrap();
        let two = Writer::new(Vec::new(), columns.clone(), &options).unwrap();
        let (one, two) = (one.sealing.as_ref().unwrap(), two.sealing.as_ref().unwrap());
        let secrets = [one.data.bytes(), one.index.bytes(), two.data.bytes(), two.index.bytes()];
        for (i, a) in secrets.iter().enumerate() {
            assert_ne!(*a, [0u8; 32]);
            for b in &secrets[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_ne!(one.file_id, two.file_id);
        // The key of a section is of its file, of its group and of its name.
        let key = |sealing: &Sealing, group, id: &str| sealing.keys.section_key(group, id).unwrap().bytes().to_vec();
        assert_ne!(key(one, Group::Data, "0/chunk/0/*"), key(two, Group::Data, "0/chunk/0/*"));
        assert_ne!(key(one, Group::Data, "0/chunk/0/*"), key(one, Group::Index, "0/chunk/0/*"));
        assert_ne!(key(one, Group::Data, "0/chunk/0/*"), key(one, Group::Data, "0/chunk/1/*"));
        assert_ne!(one.keys.header_key().bytes(), two.keys.header_key().bytes());
        // A file with no key has none of it.
        assert!(Writer::new(Vec::new(), columns, &WriteOptions::default()).unwrap().sealing.is_none());
    }

    /// Each shared file has its own id, its own salt and its own two secrets (spec 7.6.3), so that no key, no
    /// partition id and no slot of one file is that of another file of the same owner; and it has no keyring.
    #[test]
    fn each_shared_file_has_secrets_of_its_own() {
        let columns = vec![Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }];
        let options = WriteOptions {
            key: Some(keys::generate_key().unwrap()),
            access: Some(Access::default()),
            ..WriteOptions::default()
        };
        let mut one = Writer::new(Vec::new(), columns.clone(), &options).unwrap();
        let mut two = Writer::new(Vec::new(), columns, &options).unwrap();
        assert!(one.sealing.is_none() && two.sealing.is_none());
        let ids = [
            one.shared.as_mut().unwrap().partition("ZA").unwrap(),
            two.shared.as_mut().unwrap().partition("ZA").unwrap(),
        ];
        assert_eq!(ids, [0, 0]);
        let (one, two) = (one.shared.as_ref().unwrap(), two.shared.as_ref().unwrap());
        let secrets = [
            one.header.bytes(),
            one.owner.bytes(),
            &one.salt[..],
            two.header.bytes(),
            two.owner.bytes(),
            &two.salt[..],
        ];
        for (i, a) in secrets.iter().enumerate() {
            assert_ne!(*a, [0u8; 32]);
            assert_ne!(*a, one.master.bytes());
            for b in &secrets[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_ne!(one.file_id, two.file_id);
        assert_eq!(one.master.bytes(), two.master.bytes());
        // The owner's keys are those of the file's two secrets.
        assert_ne!(one.keys.header_key().bytes(), two.keys.header_key().bytes());
        assert_ne!(one.partitions[0].bytes, two.partitions[0].bytes);
        assert_eq!(one.partitions[0].id, keys::base64_text(&one.partitions[0].bytes));
        fn key(shared: &Shared, scope: Scope, id: &str) -> Vec<u8> {
            shared.keys.section_key(scope, id).unwrap().bytes().to_vec()
        }
        fn part(shared: &Shared, group: &str) -> Vec<u8> {
            key(shared, Scope::Part(&shared.partitions[0].id, group), "0/chunk/0/*")
        }
        assert_ne!(part(one, "*"), part(two, "*"));
        assert_ne!(part(one, "*"), part(one, "pii"));
        assert_ne!(part(one, "*"), key(one, Scope::Part("other", "*"), "0/chunk/0/*"));
        assert_ne!(part(one, "*"), key(one, Scope::Directory(&one.partitions[0].id), "0/chunk/0/*"));
        assert_ne!(key(one, Scope::Owner, "owner"), key(one, Scope::Catalog, "owner"));
    }

    /// What a shared file holds, opened section by section with the keys the writer had (spec 6.2, 6.3, 7.6.4,
    /// 7.6.5): the header names no column of a restricted group and no index, and lists a table's partitions by
    /// their ids, in the header or above 64 in a section; the owner directory is what the grants were; and a key's
    /// slot holds the secrets it was granted and its submission key, and nothing of the owner's.
    #[test]
    fn what_a_shared_file_tells_each_key() {
        use crate::bytes::{u32_at, u64_at};
        use crate::section::{decode_section, Seal};

        let column = |name: &str, column_type| Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let table = |name: &str, partition_by: &str| WriteTable {
            masks: Vec::new(),
            name: name.into(),
            columns: vec![column("id", Type::Int), column("country", Type::String), column("balance", Type::Decimal)],
            indexes: vec![Index {
                column: "balance".into(),
                kind: "sorted".into(),
            }],
            partition_by: Some(partition_by.into()),
            column_groups: vec![ColumnGroup {
                name: "pii".into(),
                columns: vec!["balance".into()],
            }],
            ..WriteTable::default()
        };
        let owner = keys::generate_key().unwrap();
        let (bob, sally) = (keys::generate_access_key(&owner).unwrap(), keys::generate_access_key(&owner).unwrap());
        let token = keys::generate_unlock_token().unwrap();
        let share = keys::parse_unlock_token(&token).unwrap();
        let options = WriteOptions {
            key: Some(owner.clone()),
            created: Some(1_800_000_000_000),
            access: Some(Access {
                masks: Vec::new(),
                grants: vec![
                    Grant {
                        key: bob.clone(),
                        rows: Granted::Named(vec!["ZA".into(), "nowhere".into(), "ZA".into()]),
                        columns: Granted::Named(vec!["*".into()]),
                        label: Some("Bob \"B\"".into()),
                        ..Grant::default()
                    },
                    // Sally's key expires, and is an online key.
                    Grant {
                        key: sally.clone(),
                        rows: Granted::All,
                        columns: Granted::All,
                        expires: Some(4_070_908_800_000),
                        unlock_token: Some(token.clone()),
                        ..Grant::default()
                    },
                    // A grant that had expired is in the file nowhere.
                    Grant {
                        key: keys::generate_access_key(&owner).unwrap(),
                        expires: Some(1_799_999_999_999),
                        ..Grant::default()
                    },
                ],
                ..Access::default()
            }),
            ..WriteOptions::default()
        };
        let mut writer = Writer::with_tables(Vec::new(), vec![table("few", "country"), table("many", "id")], &options).unwrap();
        let row = |id: i64, country: Option<&str>| {
            vec![
                Value::Int(id),
                country.map_or(Value::Null, |c| Value::String(c.into())),
                Value::Decimal(format!("{id}.50")),
            ]
        };
        for (id, country) in [(1, Some("ZA")), (2, Some("ZA")), (3, Some("BW")), (4, None), (5, Some("NA"))] {
            writer.write_row(row(id, country)).unwrap();
        }
        writer.start_table("many").unwrap();
        for id in 0..70 {
            writer.write_row(row(id, Some("ZA"))).unwrap();
        }
        // The keys the writer has, and the file's secrets, before the file is finished.
        let shared = writer.shared.as_ref().unwrap();
        let (file_id, salt) = (shared.file_id, shared.salt);
        let secret = |secret: &Secret| Secret::new(secret.bytes().try_into().unwrap());
        let (header_key, master, owner_secret, header_secret) =
            (shared.keys.header_key(), secret(&shared.master), secret(&shared.owner), secret(&shared.header));
        let table_key = shared.keys.section_key(Scope::Catalog, "1/partitions").unwrap();
        let owner_key = shared.keys.section_key(Scope::Owner, "owner").unwrap();
        let za = shared.partitions.iter().find(|partition| partition.name == "ZA").unwrap();
        let (za_id, za_secret) = (za.id.clone(), shared.access().partition(&za.id).unwrap());
        let group_secrets = [shared.access().column_group("*").unwrap(), shared.access().column_group("pii").unwrap()];
        let bytes = writer.finish().unwrap();

        let trailer = &bytes[bytes.len() - TRAILER_SIZE..];
        let at = |section: &SectionRef| &bytes[section.offset as usize..section.offset as usize + section.length as usize];
        let open = |section: &SectionRef, id: &str, key: &Secret| decode_section(at(section), id, Some(Seal { key, file_id: &file_id })).unwrap();
        let raw_header = open(&SectionRef::at(u64_at(trailer, 0), u32_at(trailer, 8)), "header", &header_key);
        let holds = |raw: &[u8], text: &str| raw.windows(text.len()).any(|window| window == text.as_bytes());
        assert!(holds(&raw_header, "country") && !holds(&raw_header, "balance"));
        let header = crate::catalog::decode_header(&raw_header).unwrap();
        assert!(header.keyring.data.is_empty() && header.keyring.index.is_empty());
        let access = header.access.as_ref().unwrap();
        let sorted = |partitions: &[crate::catalog::Partition]| {
            partitions.windows(2).all(|pair| pair[0].id < pair[1].id)
                && partitions
                    .iter()
                    .all(|p| p.id.len() == keys::PARTITION_ID_SIZE && p.segments.len() == 1 && p.segments[0].digest.is_some())
        };
        for (t, table) in header.tables.iter().enumerate() {
            let groups: Vec<(&str, Vec<&str>, u64, bool)> = table
                .column_groups
                .iter()
                .map(|g| {
                    (
                        g.name.as_str(),
                        g.columns.iter().map(|c| c.name.as_str()).collect(),
                        g.column_count,
                        g.definitions.is_some(),
                    )
                })
                .collect();
            assert_eq!(groups, [("*", vec!["id", "country"], 0, false), ("pii", vec![], 1, true)], "{t}");
            assert!(table.indexes.is_empty(), "{t}");
        }
        // Four partitions in the header, in the order of their ids; 70 in a section, in that order too.
        let (few, many) = (&header.tables[0], &header.tables[1]);
        assert!(few.partitions.len() == 4 && few.partition_table.is_none() && sorted(&few.partitions));
        assert!(many.partitions.is_empty());
        let listed = crate::catalog::decode_partition_table(&open(many.partition_table.as_ref().unwrap(), "1/partitions", &table_key)).unwrap();
        assert!(listed.len() == 70 && sorted(&listed));
        // Each table names its partition column (field 5 of the table, which is field 7 of the header).
        let mut partition_by = Vec::new();
        crate::proto::read_message(&raw_header, |field, value| {
            if field == 7 {
                crate::proto::read_message(value.bytes()?, |field, value| {
                    if field == 5 {
                        partition_by.push(value.text()?);
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(partition_by, ["country", "id"]);

        let b64 = |secret: &Secret| {
            let mut text = String::new();
            crate::export::base64(&mut text, secret.bytes());
            text
        };
        // The owner directory: the partitions in the order they were written, and the grants that had not expired
        // as they were given; an online grant's share is here and nowhere else.
        let directory = String::from_utf8(open(access.owner_directory.as_ref().unwrap(), "owner", &owner_key)).unwrap();
        // The names are the file's: those of the countries of "few", then those of the ids of "many".
        let numbers: String = (0..70).map(|id| format!(",\"{id}\"")).collect();
        let expected = format!(
            "{{\"partitions\":[\"ZA\",\"BW\",\"\",\"NA\"{}],\"grants\":[{{\"key\":\"{bob}\",\"rows\":[\"ZA\",\"nowhere\",\"ZA\"],\"columns\":[\"*\"],\
             \"label\":\"Bob \\\"B\\\"\",\"mode\":\"offline\"}},{{\"key\":\"{sally}\",\"rows\":\"*\",\"columns\":\"*\",\
             \"expires\":\"2099-01-01T00:00:00.000Z\",\"mode\":\"online\",\"share\":\"{}\"}}]}}",
            numbers,
            b64(&share),
        );
        assert_eq!(directory, expected);

        // Bob's slot, found as a reader finds it and opened with Bob's key: the header secret, the one partition
        // of his that the file has, once, with its name, the default column group, and his submission key.
        let list = decode_section(at(&SectionRef::at(u64_at(trailer, 12), u32_at(trailer, 20))), "keyslots", None).unwrap();
        let bundle_of = |key: &str, share: Option<&Secret>| {
            let AnyKey::Access { secret, .. } = keys::parse_any_key(key).unwrap() else {
                panic!("not an access key")
            };
            let id = access::slot_id(&secret);
            let (n, page) = access::key_slot_page(&list, &id).unwrap().unwrap();
            let page = decode_section(at(&page), &format!("keyslots/{n}"), None).unwrap();
            let (sealed, online) = access::key_slot(&page, &id).unwrap().unwrap();
            assert_eq!(online, share.is_some());
            // An online slot is sealed under the key and the share, one after the other (spec 7.7).
            let both = [secret.bytes(), share.map_or(&[][..], |share| share.bytes())].concat();
            let key = crypto::Derivation::new(&both, &salt).key(b"JAZMIN/1/slot");
            let text = String::from_utf8(crypto::open(&key, sealed, &[&file_id[..], &id[..]].concat()).unwrap()).unwrap();
            (text, access::submission_key(&master, &id))
        };
        let (bundle, submission) = bundle_of(&bob, None);
        let expected = format!(
            "{{\"header\":\"{}\",\"partitions\":{{\"{za_id}\":\"{}\"}},\"partitionNames\":{{\"{za_id}\":\"ZA\"}},\"columns\":{{\"*\":\"{}\"}},\"submission\":\"{}\"}}",
            b64(&header_secret),
            b64(&za_secret),
            b64(&group_secrets[0]),
            b64(&submission)
        );
        assert_eq!(bundle, expected);
        // Sally's has every partition of the file and both column groups; neither has the owner's secret.
        let (bundle, submission) = bundle_of(&sally, Some(&share));
        assert!(bundle.ends_with(",\"expires\":\"2099-01-01T00:00:00.000Z\",\"online\":true}"), "{bundle}");
        assert!(!bundle.contains(&b64(&share)) && !bundle.contains("share"));
        let members = Json::parse_unique(&bundle).unwrap();
        for (name, count) in [("partitions", 74), ("partitionNames", 74), ("columns", 2)] {
            assert_eq!(
                members.get(name).and_then(|member| member.as_object()).map(|object| object.len()),
                Some(count),
                "{name}"
            );
        }
        assert!(bundle.contains(&b64(&group_secrets[1])) && bundle.contains(&b64(&submission)) && bundle.contains(&b64(&za_secret)));
        assert!(!bundle.contains(&b64(&owner_secret)) && !bundle.contains("owner"));
    }

    /// What the owner directory of a damaged file says wrongly is refused when the file is written again: a masked column
    /// of a table it does not have, and a stored file whose lock it does not list.
    #[test]
    fn what_is_carried_must_fit_the_file() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures");
        let keys = Json::parse(&std::fs::read_to_string(path.join("keys.json")).unwrap()).unwrap();
        let key = keys.get("key").and_then(Json::as_str).unwrap();
        let options = WriteOptions {
            key: Some(key.to_owned()),
            access: Some(Access::default()),
            ..WriteOptions::default()
        };
        let table = || WriteTable {
            columns: vec![Column {
                name: "id".into(),
                column_type: Type::Int,
                nullable: true,
                description: None,
                attributes: None,
                item: None,
                fields: Vec::new(),
            }],
            ..WriteTable::default()
        };
        for mask in ["{}", r#"{"table":1}"#, r#"{"table":-1}"#] {
            let carried = Carried {
                masks: vec![Json::parse(mask).unwrap()],
                ..Carried::default()
            };
            let refused = Writer::rewriting(Vec::new(), vec![table()], &options, None, carried);
            assert!(matches!(refused.map(|_| ()), Err(Error::Format(_))), "{mask}");
        }
        let reader = crate::Reader::open_path_with(path.join("js-locks-access.jzm"), &crate::OpenOptions::key(key)).unwrap();
        let files = vec![crate::files::KeptFile {
            path: "board/minutes.txt".into(),
            media_type: "text/plain".into(),
            groups: Vec::new(),
        }];
        let mut writer = Writer::rewriting(Vec::new(), vec![table()], &options, None, Carried::default()).unwrap();
        match writer.keep_files(&reader, files, true, &HashSet::new()) {
            Err(Error::Format(message)) => assert!(message.contains("lock 'board'"), "{message}"),
            other => panic!("{other:?}"),
        }
    }

    /// The JSON literal `null` is a null cell (spec 5.1), not a `json` value. The writer refuses it, so no file
    /// holds a `json` cell that reads back differently across implementations.
    #[test]
    fn a_json_column_refuses_the_literal_null() {
        let column = Column {
            name: "doc".into(),
            column_type: Type::Json,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        match check(&column, &Value::Json(Json::Null)) {
            Err(Error::Validation(message)) => assert!(message.contains("doc") && message.contains("null"), "{message}"),
            other => panic!("{other:?}"),
        }
        // A real JSON value, and a genuine null cell, are both fine.
        check(&column, &Value::Json(Json::Bool(true))).unwrap();
        check(&column, &Value::Null).unwrap();
    }
}
