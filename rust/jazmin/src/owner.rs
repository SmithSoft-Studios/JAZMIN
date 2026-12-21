//! The owner's side of online keys and online locks (spec 7.7 and 6.8.1): what a key service asks of a file with
//! the owner key, and what anyone reads of a file with no key.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::access::AccessState;
use crate::crypto::{Secret, KEY_SIZE};
use crate::error::{Error, Result};
use crate::json::Json;
use crate::keys::{self, AnyKey};
use crate::locks::{self, LockKind};
use crate::reader::{OpenOptions, Reader};

const PREAMBLE_SIZE: usize = 64;
const TOKENS: &str = "Unlock tokens exist only for access-controlled files, and need the owner key";
const KEYS: &str = "Access keys are listed only in access-controlled files, and only for the owner key";
const FILE_TOKENS: &str = "File unlock tokens exist only for access-controlled files, and need the owner key";

/// What a file says of itself with no key: [`inspect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// The file's id, as hexadecimal text: with an access key's id, what a program sends to a key service.
    pub file_id: String,
    /// The format's version, `1.0`.
    pub version: &'static str,
    pub encrypted: bool,
    /// Opened with a password, not a key.
    pub password_protected: bool,
    /// Shared with access keys.
    pub access_controlled: bool,
    /// Rows were appended since it was last written whole.
    pub appended: bool,
}

/// Reads what a file says of itself with no key (its first 64 bytes, spec 5.1): its id and what it uses.
pub fn inspect(path: impl AsRef<Path>) -> Result<FileInfo> {
    let mut preamble = Vec::with_capacity(PREAMBLE_SIZE);
    File::open(path)?.take(PREAMBLE_SIZE as u64).read_to_end(&mut preamble)?;
    let complete = preamble.len() == PREAMBLE_SIZE;
    if complete && &preamble[..4] == b"JZMN" {
        return Err(Error::Format(
            "This file uses a pre-release JAZMIN draft format. Write it again from its source data.".into(),
        ));
    }
    if !complete || &preamble[..4] != b"JZM1" {
        return Err(Error::Format("Not a JAZMIN file (bad magic)".into()));
    }
    let flags = u16::from_le_bytes([preamble[4], preamble[5]]);
    Ok(FileInfo {
        file_id: crate::files::hex(&preamble[8..24]),
        version: "1.0",
        encrypted: flags & 1 != 0,
        password_protected: flags & 2 != 0,
        access_controlled: flags & 4 != 0,
        appended: flags & 8 != 0,
    })
}

/// The id of an access key (`jza1-...`), as hexadecimal text: what names the key where the key itself is not
/// given, as in a request to a key service.
pub fn access_key_id(access_key: &str) -> Result<String> {
    match keys::parse_any_key(access_key)? {
        AnyKey::Access { secret, .. } => Ok(crate::files::hex(&crate::access::slot_id(&secret))),
        AnyKey::Master(_) => Err(invalid("Give an access key (jza1-...) or its id")),
    }
}

/// The unlock token of an online key: one of [`list_unlock_tokens`].
#[derive(Clone)]
pub struct UnlockTokenInfo {
    /// The id of the access key, as hexadecimal text.
    pub key_id: String,
    pub label: Option<String>,
    /// When the grant ends, in milliseconds since 1970.
    pub expires: Option<i64>,
    /// `jzu1-...`: with it the key opens the file.
    pub token: String,
}

impl std::fmt::Debug for UnlockTokenInfo {
    /// Without the token.
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("UnlockTokenInfo")
            .field("key_id", &self.key_id)
            .field("label", &self.label)
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

/// The unlock tokens of a file's online keys, in the file's order of grants, for a key service that stores them
/// (spec 7.7). `owner_key` is the owner key. A token is the same after an update or an append of the file, and
/// new after [`rotate_owner_key`](crate::rotate_owner_key). Those of grants whose time has passed are listed too:
/// [`issue_unlock_token`] refuses them.
pub fn list_unlock_tokens(path: impl AsRef<Path>, owner_key: &str) -> Result<Vec<UnlockTokenInfo>> {
    let directory = owner_directory(path.as_ref(), owner_key, TOKENS)?;
    let mut tokens = Vec::new();
    for grant in grants(&directory)? {
        if grant.get("mode").and_then(Json::as_str) != Some("online") || grant.get("share").is_none() {
            continue;
        }
        let expires = match grant.get("expires") {
            Some(when) => Some(when.as_str().and_then(crate::filter::parse_datetime).ok_or_else(malformed)?),
            None => None,
        };
        tokens.push(UnlockTokenInfo {
            key_id: id_of(grant)?,
            label: grant.get("label").and_then(Json::as_str).map(str::to_owned),
            expires,
            token: share_token(grant)?,
        });
    }
    Ok(tokens)
}

/// What a key service calls before it hands a person their token: the unlock token of an online key, when the
/// file grants the key and the grant's time has not passed at `now` (milliseconds since 1970; the clock when not
/// given). `access_key` is the key (`jza1-...`) or its id. A key with no grant here and an offline key are
/// [`Error::Validation`], a grant whose time has passed [`Error::AccessExpired`].
pub fn issue_unlock_token(path: impl AsRef<Path>, owner_key: &str, access_key: &str, now: Option<i64>) -> Result<String> {
    let id = given_id(access_key)?;
    let directory = owner_directory(path.as_ref(), owner_key, TOKENS)?;
    let grant = grant_of(&directory, &id)?;
    if grant.get("mode").and_then(Json::as_str) != Some("online") {
        return Err(invalid(format!("Key {id} is an offline grant - it needs no unlock token")));
    }
    if let Some(expires) = grant.get("expires") {
        // A time that cannot be read counts as passed.
        let text = expires.as_str().unwrap_or_default();
        let live = crate::filter::parse_datetime(text).is_some_and(|expires| now.unwrap_or_else(crate::reader::now_ms) <= expires);
        if !live {
            return Err(Error::AccessExpired(format!("Access for key {id} expired at {text}")));
        }
    }
    share_token(grant)
}

/// The access key a shared file grants, found among its grants by the key's id (or by the key itself): for example
/// to see whose grant sent a change file back (spec 7.8). `owner_key` is the owner key.
pub fn access_key_of(path: impl AsRef<Path>, owner_key: &str, access_key: &str) -> Result<String> {
    let id = given_id(access_key)?;
    let directory = owner_directory(path.as_ref(), owner_key, KEYS)?;
    let key = grant_of(&directory, &id)?.get("key").and_then(Json::as_str).ok_or_else(malformed)?;
    Ok(key.to_owned())
}

/// The unlock token of an online lock: one of [`list_file_unlock_tokens`].
#[derive(Clone)]
pub struct FileUnlockTokenInfo {
    pub lock_id: String,
    /// [`LockKind::Online`], or [`LockKind::Both`] for a lock that takes a password too.
    pub kind: LockKind,
    /// The key service the lock itself names (spec 6.8.2).
    pub key_service: Option<String>,
    /// `jzf1-...`: what [`Reader::unlock`] takes.
    pub token: String,
}

impl std::fmt::Debug for FileUnlockTokenInfo {
    /// Without the token.
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("FileUnlockTokenInfo")
            .field("lock_id", &self.lock_id)
            .field("kind", &self.kind)
            .field("key_service", &self.key_service)
            .finish_non_exhaustive()
    }
}

/// The unlock tokens of the online locks on a file's stored files (spec 6.8.1), by lock id, for a key service that
/// stores them. `owner_key` is the owner key. A password lock has none.
pub fn list_file_unlock_tokens(path: impl AsRef<Path>, owner_key: &str) -> Result<Vec<FileUnlockTokenInfo>> {
    let directory = owner_directory(path.as_ref(), owner_key, FILE_TOKENS)?;
    let mut tokens = Vec::new();
    for lock in locks_of(&directory)? {
        let (id, kind) = lock_named(lock)?;
        if kind.needs_token() {
            tokens.push(FileUnlockTokenInfo {
                lock_id: id.to_owned(),
                kind,
                key_service: locks::key_service_address(lock.get("keyService")),
                token: lock_token(lock)?,
            });
        }
    }
    tokens.sort_by(|a, b| a.lock_id.cmp(&b.lock_id));
    Ok(tokens)
}

/// The unlock token (`jzf1-...`) of one online lock, which a key service hands to a person who passed its checks;
/// [`Reader::unlock`] opens the lock with it. `owner_key` is the owner key. It is the same after an update or an
/// append, and when the lock's password changes.
pub fn issue_file_unlock_token(path: impl AsRef<Path>, owner_key: &str, lock_id: &str) -> Result<String> {
    let directory = owner_directory(path.as_ref(), owner_key, FILE_TOKENS)?;
    for lock in locks_of(&directory)? {
        let (id, kind) = lock_named(lock)?;
        if id == lock_id {
            return match kind.needs_token() {
                true => lock_token(lock),
                false => Err(invalid(format!("Lock '{lock_id}' is a password lock: it has no unlock token"))),
            };
        }
    }
    Err(invalid(format!("No lock '{lock_id}' in this file")))
}

/// The owner directory of a shared file (spec 7.6.5), opened with the owner key: `need` says what is asked, for a
/// file that is not shared and for another key.
fn owner_directory(path: &Path, owner_key: &str, need: &str) -> Result<Json> {
    let options = OpenOptions {
        // Nothing is kept of this opening: it is not a reader's.
        access_state: AccessState::Off,
        ..OpenOptions::key(owner_key)
    };
    let reader = Reader::open_path_with(path, &options)?;
    // None for a file that is not shared, and for a key that is not its owner's.
    let owner = reader.owner_append()?;
    owner.and_then(|owner| owner.directory).ok_or_else(|| invalid(need))
}

fn grants(directory: &Json) -> Result<&[Json]> {
    directory.get("grants").and_then(Json::as_array).ok_or_else(malformed)
}

/// The id of the key a grant is for.
fn id_of(grant: &Json) -> Result<String> {
    let key = grant.get("key").and_then(Json::as_str).ok_or_else(malformed)?;
    match keys::parse_any_key(key) {
        Ok(AnyKey::Access { secret, .. }) => Ok(crate::files::hex(&crate::access::slot_id(&secret))),
        _ => Err(malformed()),
    }
}

/// The id that names a key: given as it is (16 hexadecimal digits), or the id of the access key given.
fn given_id(access_key: &str) -> Result<String> {
    let is_id = access_key.len() == 16 && access_key.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    match is_id {
        true => Ok(access_key.to_owned()),
        false => access_key_id(access_key),
    }
}

fn grant_of<'a>(directory: &'a Json, id: &str) -> Result<&'a Json> {
    for grant in grants(directory)? {
        if id_of(grant)? == id {
            return Ok(grant);
        }
    }
    Err(invalid(format!("Key {id} has no grant in this file")))
}

/// 32 bytes the owner directory keeps as Base64 text.
fn secret(value: Option<&Json>) -> Option<Secret> {
    let mut raw = keys::base64(value?.as_str()?)?;
    let secret = <[u8; KEY_SIZE]>::try_from(raw.as_slice()).ok().map(Secret::new);
    raw.fill(0);
    secret
}

/// The unlock token that carries an online grant's share.
fn share_token(grant: &Json) -> Result<String> {
    secret(grant.get("share")).map(|share| keys::unlock_token_text(&share)).ok_or_else(malformed)
}

fn locks_of(directory: &Json) -> Result<&[Json]> {
    match directory.get("locks") {
        Some(listed) => listed.as_array().ok_or_else(malformed_locks),
        None => Ok(&[]),
    }
}

fn lock_named(lock: &Json) -> Result<(&str, LockKind)> {
    let id = lock.get("id").and_then(Json::as_str);
    let kind = lock.get("kind").and_then(Json::as_str).and_then(LockKind::parse);
    id.zip(kind).ok_or_else(malformed_locks)
}

fn lock_token(lock: &Json) -> Result<String> {
    secret(lock.get("secret"))
        .map(|secret| locks::file_unlock_token_text(&secret))
        .ok_or_else(malformed_locks)
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

fn malformed() -> Error {
    Error::Format("The owner directory's grants are malformed".into())
}

fn malformed_locks() -> Error {
    Error::Format("The owner directory's locks are malformed".into())
}
