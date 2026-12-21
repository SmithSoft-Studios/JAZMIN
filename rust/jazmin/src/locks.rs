//! Locked embedded files (spec 6.8.1): a content's key `K` sealed under a lock key `L`, which comes from a
//! password, from a secret the owner's key service hands out as an unlock token, or from both. Masked columns
//! (spec 7.6.8) use the same locks: a column group's secret `C(g)` sealed under `L`.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use crate::crypto::{self, Derivation, Secret, KEY_SIZE};
use crate::error::{bad, Error, Result};
use crate::json::Json;
use crate::keys;

const TOKEN_PREFIX: &str = "jzf1-";
const CHECKSUM_SIZE: usize = 4;
/// The PBKDF2 iteration counts a reader accepts (spec 7.2).
const ITERATIONS: std::ops::RangeInclusive<u64> = 1000..=10_000_000;

/// What opens a lock (spec 6.8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockKind {
    /// A password.
    Password,
    /// An unlock token from the file owner's key service.
    Online,
    /// A password and an unlock token.
    Both,
}

impl LockKind {
    /// The kind as files name it: `password`, `online` or `both`.
    pub fn name(self) -> &'static str {
        match self {
            LockKind::Password => "password",
            LockKind::Online => "online",
            LockKind::Both => "both",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<LockKind> {
        match name {
            "password" => Some(LockKind::Password),
            "online" => Some(LockKind::Online),
            "both" => Some(LockKind::Both),
            _ => None,
        }
    }

    pub(crate) fn needs_password(self) -> bool {
        self != LockKind::Online
    }

    pub(crate) fn needs_token(self) -> bool {
        self != LockKind::Password
    }

    /// What the lock needs to open, in words.
    pub(crate) fn needs(self) -> &'static str {
        match self {
            LockKind::Password => "its password",
            LockKind::Online => "an unlock token from the file owner's key service",
            LockKind::Both => "its password and an unlock token from the file owner's key service",
        }
    }
}

/// A lock of embedded files or of masked columns, as a reader lists it (spec 6.8.1, 7.6.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockInfo {
    pub id: String,
    pub kind: LockKind,
    /// Whether this reader has opened the lock. Always so with the owner key.
    pub unlocked: bool,
    /// For a lock that needs an unlock token: where a viewer gets it (spec 6.8.2), the lock's own key service or
    /// else the file's. `None` when the file names none.
    pub key_service: Option<String>,
}

/// A masked column of a table (spec 7.6.8), as [`crate::Table::masked`] lists it: a key that was granted it is
/// told it is there, and reads it only once its lock is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedColumn {
    /// The column's name.
    pub column: String,
    /// Its type as text (spec 5.1), such as `string` or `list<int>`.
    pub type_name: String,
    /// The column group it is kept in.
    pub group: String,
    /// The lock that opens it.
    pub lock: LockInfo,
    /// The column that holds what its values show, when it has one.
    pub shown: Option<String>,
    /// The column that holds its values in the rows that are not masked, when only some rows are.
    pub unmasked: Option<String>,
    /// Where the column is, or will be once its lock is opened, among the table's columns.
    pub at: usize,
}

/// A masked column group as a key slot or the owner directory lists it (spec 7.6.8).
#[derive(Debug)]
pub(crate) struct MaskedGroup {
    pub lock: String,
    /// The group's secret `C(g)`, sealed under the lock key. Empty in the owner directory: the owner derives it.
    pub sealed: Vec<u8>,
    /// The table's place in the header.
    pub table: u64,
    /// The column's position in the file.
    pub position: u64,
    pub column: String,
    pub type_name: String,
    pub shown: Option<String>,
    /// Whether the writer makes the shown values by a rule, as the owner directory says. Not known from a key slot.
    pub made: bool,
    pub unmasked: Option<String>,
}

/// The masked columns of a key slot (spec 7.6.8): their locks by id, and the groups by name in the slot's order.
#[derive(Debug, Default)]
pub(crate) struct Masks {
    pub locks: BTreeMap<String, Lock>,
    pub groups: Vec<(String, MaskedGroup)>,
}

fn lock_of(id: &str, l: &Json, sealed: BTreeMap<u64, Vec<u8>>) -> Option<Lock> {
    Some(Lock {
        id: id.to_owned(),
        kind: LockKind::parse(l.get("kind")?.as_str()?)?,
        salt: keys::base64(l.get("salt")?.as_str()?)?,
        iterations: l.get("iterations").and_then(Json::as_count),
        key_service: key_service_address(l.get("keyService")),
        sealed,
    })
}

/// A member that names a column, when it is there.
fn column_name(value: Option<&Json>) -> Option<String> {
    value.and_then(Json::as_str).filter(|name| !name.is_empty()).map(str::to_owned)
}

/// The `masks` of an opened key slot. A slot with none has no masked columns; a member that is not well formed
/// is refused.
pub(crate) fn slot_masks(value: Option<&Json>) -> Result<Masks> {
    let Some(value) = value else { return Ok(Masks::default()) };
    let read = || -> Option<Masks> {
        let mut masks = Masks::default();
        for (id, l) in value.get("locks")?.as_object()? {
            masks.locks.insert(id.clone(), lock_of(id, l, BTreeMap::new())?);
        }
        for (group, g) in value.get("groups")?.as_object()? {
            let lock = g.get("lock")?.as_str()?;
            let c = g.get("column")?;
            let masked = MaskedGroup {
                lock: masks.locks.contains_key(lock).then(|| lock.to_owned())?,
                sealed: keys::base64(g.get("sealed")?.as_str()?)?,
                table: c.get("table")?.as_count()?,
                position: c.get("position")?.as_count()?,
                column: c.get("name")?.as_str()?.to_owned(),
                type_name: c.get("type")?.as_str()?.to_owned(),
                shown: column_name(c.get("shown")),
                made: false,
                unmasked: column_name(c.get("unmasked")),
            };
            masks.groups.push((group.clone(), masked));
        }
        Some(masks)
    };
    read().ok_or_else(|| bad("The key slot's masked columns are malformed"))
}

/// A lock as the file directories list it: the keys of its contents, each sealed under the lock key. A lock of a
/// key slot's masked columns has no contents.
#[derive(Debug, Clone)]
pub(crate) struct Lock {
    pub id: String,
    pub kind: LockKind,
    pub salt: Vec<u8>,
    pub iterations: Option<u64>,
    pub key_service: Option<String>,
    /// By content id.
    pub sealed: BTreeMap<u64, Vec<u8>>,
}

/// A lock as the owner directory keeps it: with its key.
pub(crate) struct OwnerLock {
    pub kind: LockKind,
    pub key: Secret,
    pub key_service: Option<String>,
}

/// What a reader uses of the owner directory (spec 7.6.5): the locks, and the masked columns in its order.
#[derive(Default)]
pub(crate) struct OwnerDirectory {
    pub locks: BTreeMap<String, OwnerLock>,
    pub masks: Vec<(String, MaskedGroup)>,
}

/// A key service's address (spec 6.8.2), when it is one a reader may use: https, or http on a loopback host,
/// with no user name, password or fragment. Anything else is ignored.
pub(crate) fn key_service_address(value: Option<&Json>) -> Option<String> {
    let text = value?.as_str()?;
    let (rest, loopback_only) = match (text.strip_prefix("https://"), text.strip_prefix("http://")) {
        (Some(rest), _) => (rest, false),
        (None, Some(rest)) => (rest, true),
        (None, None) => return None,
    };
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = match authority.strip_prefix('[') {
        Some(v6) => &authority[..v6.find(']')? + 2],
        None => authority.split(':').next()?,
    };
    let plain = !text.contains('#') && !authority.contains('@') && !host.is_empty() && text.chars().all(|c| !c.is_whitespace() && !c.is_control());
    let allowed = !loopback_only || matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    (plain && allowed).then(|| text.to_owned())
}

/// The `locks` of a file directory. `None` when they are malformed.
pub(crate) fn directory_locks(directory: &Json) -> Option<Vec<Lock>> {
    let Some(list) = directory.get("locks") else { return Some(Vec::new()) };
    let mut locks = Vec::new();
    for l in list.as_array()? {
        let mut sealed = BTreeMap::new();
        for (content, key) in l.get("keys")?.as_object()? {
            let key = keys::base64(key.as_str()?)?;
            // A name that is not a content id is the key of no content.
            if let Ok(content) = content.parse::<u64>() {
                sealed.insert(content, key);
            }
        }
        locks.push(lock_of(l.get("id")?.as_str()?, l, sealed)?);
    }
    Some(locks)
}

/// The owner directory (spec 7.6.5): the owner holds every lock's key, and knows every masked column.
pub(crate) fn owner_directory(raw: &[u8]) -> Result<OwnerDirectory> {
    let directory = std::str::from_utf8(raw)
        .ok()
        .and_then(Json::parse_unique)
        .ok_or_else(|| bad("The owner directory is not valid JSON, or repeats a name in one object"))?;
    let masks = || -> Option<Vec<(String, MaskedGroup)>> {
        let mut masks = Vec::new();
        let Some(list) = directory.get("masks") else { return Some(masks) };
        for m in list.as_array()? {
            let masked = MaskedGroup {
                lock: m.get("lock")?.as_str()?.to_owned(),
                sealed: Vec::new(),
                table: m.get("table")?.as_count()?,
                position: m.get("position")?.as_count()?,
                column: m.get("column")?.as_str()?.to_owned(),
                type_name: m.get("type")?.as_str()?.to_owned(),
                shown: column_name(m.get("shown")),
                made: m.get("show").is_some_and(|show| show.get("column").is_none()),
                unmasked: column_name(m.get("unmasked")),
            };
            masks.push((m.get("group")?.as_str()?.to_owned(), masked));
        }
        Some(masks)
    };
    let read = || -> Option<BTreeMap<String, OwnerLock>> {
        let mut locks = BTreeMap::new();
        let Some(list) = directory.get("locks") else { return Some(locks) };
        for l in list.as_array()? {
            let kind = LockKind::parse(l.get("kind")?.as_str()?)?;
            l.get("salt")?.as_str()?;
            if kind.needs_token() {
                l.get("secret")?.as_str()?;
            }
            let key: [u8; KEY_SIZE] = keys::base64(l.get("key")?.as_str()?)?.try_into().ok()?;
            let lock = OwnerLock {
                kind,
                key: Secret::new(key),
                key_service: key_service_address(l.get("keyService")),
            };
            locks.insert(l.get("id")?.as_str()?.to_owned(), lock);
        }
        Some(locks)
    };
    Ok(OwnerDirectory {
        locks: read().ok_or_else(|| bad("The owner directory's locks are malformed"))?,
        masks: masks().ok_or_else(|| bad("The owner directory's masked columns are malformed"))?,
    })
}

/// A new unlock token of an online lock of stored files (spec 6.8.1), as text: 32 random bytes, the lock's secret
/// `S`, and the checksum that shows a mistyped token, `jzf1-...`. Give it to a [`FileLock`](crate::FileLock) when
/// the file is written, keep it, and give it out (from your key service, spec 6.8.2) to whoever may open what the
/// lock holds: a file written again with the same token is opened by the tokens already given out.
pub fn generate_file_unlock_token() -> Result<String> {
    Ok(file_unlock_token_text(&Secret::new(crypto::random_bytes::<KEY_SIZE>()?)))
}

/// The file unlock token that carries `secret`, as text. What [`parse_file_unlock_token`] reads.
pub(crate) fn file_unlock_token_text(secret: &Secret) -> String {
    let mut raw = [0u8; KEY_SIZE + CHECKSUM_SIZE];
    raw[..KEY_SIZE].copy_from_slice(secret.bytes());
    raw[KEY_SIZE..].copy_from_slice(&crypto::sha256(&[secret.bytes()])[..CHECKSUM_SIZE]);
    let text = format!("{TOKEN_PREFIX}{}", keys::base64_text(&raw));
    raw.fill(0);
    text
}

/// The lock key `L` (spec 6.8.1): from the password's PBKDF2 output alone; `HKDF(S, salt, "JAZMIN/1/lock/" || id)`
/// from the secret alone; `HKDF(P || S, salt, ...)` from both.
pub(crate) fn lock_key(id: &str, salt: &[u8], from_password: Option<Secret>, secret: Option<&[u8]>) -> Secret {
    let info = format!("JAZMIN/1/lock/{id}");
    match (from_password, secret) {
        (Some(from_password), None) => from_password,
        (None, Some(secret)) => Derivation::new(secret, salt).key(info.as_bytes()),
        (Some(from_password), Some(secret)) => {
            let mut both = [from_password.bytes(), secret].concat();
            let key = Derivation::new(&both, salt).key(info.as_bytes());
            both.fill(0);
            key
        }
        (None, None) => unreachable!("a lock needs a password, a token or both"),
    }
}

/// A content's key `K` sealed under a lock key, as a file directory keeps it (spec 6.8.1): `nonce || AES-256-GCM(K)
/// || tag`, with `"JAZMIN/1/lock/" || id || "/" || content id` as additional data.
pub(crate) fn seal_content_key(key: &Secret, id: &str, content: u64, content_key: &[u8]) -> Result<Vec<u8>> {
    crypto::seal(key, content_key, format!("JAZMIN/1/lock/{id}/{content}").as_bytes())
}

/// A masked column group's secret `C(g)` sealed under a lock key, as an access bundle's `masks` keeps it (spec
/// 7.6.8): `nonce || AES-256-GCM(C(g)) || tag`, with `"JAZMIN/1/lock/" || id || "/column-group/" || g` as additional
/// data.
pub(crate) fn seal_group_secret(key: &Secret, id: &str, group: &str, secret: &[u8]) -> Result<Vec<u8>> {
    crypto::seal(key, secret, format!("JAZMIN/1/lock/{id}/column-group/{group}").as_bytes())
}

/// The secret `S` of an online lock from its unlock token, `"jzf1-" || base64url(S || SHA-256(S)[0..3])`.
pub(crate) fn token_secret(text: &str) -> Result<Vec<u8>> {
    let body = text
        .strip_prefix(TOKEN_PREFIX)
        .ok_or_else(|| Error::Key(format!("A file unlock token starts with '{TOKEN_PREFIX}'")))?;
    let raw = keys::base64(body).filter(|raw| raw.len() == KEY_SIZE + CHECKSUM_SIZE);
    let raw = raw.ok_or_else(|| Error::Key("Unlock token has the wrong length".into()))?;
    let (secret, checksum) = raw.split_at(KEY_SIZE);
    if !crypto::same(&crypto::sha256(&[secret])[..CHECKSUM_SIZE], checksum) {
        return Err(Error::Key("Unlock token checksum mismatch - the token is mistyped or corrupted".into()));
    }
    Ok(secret.to_vec())
}

impl Lock {
    /// The lock key `L` from what the caller gives: the password, the unlock token, or both, as the kind needs.
    /// It is checked by opening what the lock seals, a content's key and the secret of each of `masked`, the
    /// masked column groups of this lock in the key's slot: a wrong password or token is [`Error::Key`]. Gives
    /// the lock key, and each of those groups with its secret `C(g)`.
    pub(crate) fn open(&self, password: Option<&str>, unlock_token: Option<&str>, masked: &[(&str, &MaskedGroup)]) -> Result<(Secret, Vec<(String, Secret)>)> {
        let id = &self.id;
        let password = password.filter(|_| self.kind.needs_password());
        let unlock_token = unlock_token.filter(|_| self.kind.needs_token());
        if password.is_some() != self.kind.needs_password() || unlock_token.is_some() != self.kind.needs_token() {
            return Err(Error::Validation(format!("Lock '{id}' needs {}", self.kind.needs())));
        }
        let from_password = match password {
            None => None,
            Some(password) => {
                let iterations = self.iterations.filter(|n| ITERATIONS.contains(n)).and_then(|n| NonZeroU32::new(n as u32));
                let iterations = iterations.ok_or_else(|| {
                    bad(format!(
                        "Lock '{id}' has an iteration count outside {} to {}",
                        ITERATIONS.start(),
                        ITERATIONS.end()
                    ))
                })?;
                Some(crypto::password_key(password, &self.salt, iterations))
            }
        };
        let secret = unlock_token.map(token_secret).transpose()?;
        let key = lock_key(id, &self.salt, from_password, secret.as_deref());
        let content = self.sealed.keys().next();
        if content.is_none() && masked.is_empty() {
            return Err(bad(format!("Lock '{id}' has no sealed keys")));
        }
        let wrong = || {
            let what = match self.kind {
                LockKind::Password => "password",
                LockKind::Online => "unlock token",
                LockKind::Both => "password or unlock token",
            };
            Error::Key(format!("Wrong {what} for lock '{id}'"))
        };
        if content.is_some_and(|content| self.content_key(&key, *content).is_none()) {
            return Err(wrong());
        }
        let mut groups = Vec::with_capacity(masked.len());
        for (group, masked) in masked {
            let associated = format!("JAZMIN/1/lock/{id}/column-group/{group}");
            let secret = crypto::open(&key, &masked.sealed, associated.as_bytes()).ok_or_else(wrong)?;
            let secret: [u8; KEY_SIZE] = secret
                .try_into()
                .map_err(|_| bad(format!("Masked column group '{group}' holds a secret that is not 32 bytes")))?;
            groups.push(((*group).to_owned(), Secret::new(secret)));
        }
        Ok((key, groups))
    }

    /// The key `K` of a content of this lock, opened with the lock key: `None` when the lock seals no key for the
    /// content, or the lock key is not the one that sealed it.
    pub(crate) fn content_key(&self, key: &Secret, content: u64) -> Option<Vec<u8>> {
        let associated = format!("JAZMIN/1/lock/{}/{content}", self.id);
        crypto::open(key, self.sealed.get(&content)?, associated.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_service_address_a_reader_may_use() {
        let address = |text: &str| key_service_address(Some(&Json::String(text.into())));
        for good in [
            "https://keys.example/unlock",
            "https://keys.example:8443/a?b=c",
            "http://localhost:5000/keys",
            "http://127.0.0.1/",
            "http://[::1]:8080/x",
        ] {
            assert_eq!(address(good).as_deref(), Some(good));
        }
        for bad in [
            "http://keys.example/unlock",
            "https://user@keys.example/",
            "https://user:pass@keys.example/",
            "https://keys.example/#part",
            "ftp://keys.example/",
            "keys.example",
            "https://",
            "https://keys.example/a b",
            "http://localhost.example/",
            "",
        ] {
            assert_eq!(address(bad), None, "{bad}");
        }
        assert_eq!(key_service_address(Some(&Json::Bool(true))), None);
        assert_eq!(key_service_address(None), None);
    }

    /// A content key sealed under a lock key made by the writer is opened by the reader's `Lock::open` with the same
    /// password and token, of each kind; a token from `generate_file_unlock_token` reads back as its secret.
    #[test]
    fn what_a_writer_seals_a_reader_opens() {
        let token = generate_file_unlock_token().unwrap();
        assert!(token.starts_with("jzf1-"));
        let secret = token_secret(&token).unwrap();
        assert_ne!(token_secret(&generate_file_unlock_token().unwrap()).unwrap(), secret);
        let salt = [5u8; 16];
        let content_key = [9u8; KEY_SIZE];
        let rounds = NonZeroU32::new(1000).unwrap();
        for (kind, password, unlock_token) in [
            (LockKind::Password, Some("pw"), None),
            (LockKind::Online, None, Some(token.as_str())),
            (LockKind::Both, Some("pw"), Some(token.as_str())),
        ] {
            let from_password = password.map(|password| crypto::password_key(password, &salt, rounds));
            let key = lock_key("a", &salt, from_password, unlock_token.map(|_| secret.as_slice()));
            let sealed = seal_content_key(&key, "a", 7, &content_key).unwrap();
            assert_eq!(sealed.len(), 12 + KEY_SIZE + 16);
            let lock = Lock {
                id: "a".into(),
                kind,
                salt: salt.to_vec(),
                iterations: password.map(|_| 1000),
                key_service: None,
                sealed: BTreeMap::from([(7, sealed)]),
            };
            let (opened, _) = lock.open(password, unlock_token, &[]).unwrap();
            assert_eq!(lock.content_key(&opened, 7).unwrap(), content_key, "{kind:?}");
            // Sealed for another content, or under another lock id, it does not open.
            assert!(lock.content_key(&opened, 8).is_none());
            let other = Lock {
                id: "b".into(),
                ..lock.clone()
            };
            assert!(other.open(password, unlock_token, &[]).is_err(), "{kind:?}");
            if password.is_some() {
                assert!(matches!(lock.open(Some("other"), unlock_token, &[]), Err(Error::Key(_))), "{kind:?}");
            }
        }
    }

    #[test]
    fn an_unlock_token_is_checked() {
        let secret = [7u8; KEY_SIZE];
        let mut raw = secret.to_vec();
        raw.extend_from_slice(&crypto::sha256(&[&secret])[..CHECKSUM_SIZE]);
        let mut text = String::new();
        crate::export::base64(&mut text, &raw);
        let token = format!("jzf1-{}", text.replace('+', "-").replace('/', "_").trim_end_matches('='));
        assert_eq!(token_secret(&token).unwrap(), secret);
        let message = |text: &str| match token_secret(text) {
            Err(Error::Key(message)) => message,
            other => panic!("{other:?}"),
        };
        assert_eq!(message("jzu1-AAAA"), "A file unlock token starts with 'jzf1-'");
        assert_eq!(message("jzf1-AAAA"), "Unlock token has the wrong length");
        assert_eq!(message("jzf1-not base64"), "Unlock token has the wrong length");
        // One character changed: the checksum no longer fits.
        let other = if token.ends_with('A') { "B" } else { "A" };
        let changed = format!("{}{other}", &token[..token.len() - 1]);
        assert_eq!(message(&changed), "Unlock token checksum mismatch - the token is mistyped or corrupted");
    }

    #[test]
    fn masked_columns_of_a_key_slot() {
        let parse = |text: &str| slot_masks(Some(&Json::parse(text).unwrap()));
        assert!(slot_masks(None).unwrap().groups.is_empty());
        let masks = parse(
            r#"{"locks":{"pay":{"kind":"both","salt":"AAAA","iterations":1000,"keyService":"https://k.example/"},"x":{"kind":"online","salt":""}},
                "groups":{"mask.b":{"lock":"pay","sealed":"AQID","column":{"table":1,"position":4,"name":"b","type":"decimal","shown":"b_shown","unmasked":"b_unmasked"}},
                          "mask.a":{"lock":"x","sealed":"","column":{"table":0,"position":2,"name":"a","type":"list<int>","shown":""}}}}"#,
        )
        .unwrap();
        let pay = &masks.locks["pay"];
        assert_eq!((pay.id.as_str(), pay.kind, pay.iterations), ("pay", LockKind::Both, Some(1000)));
        assert_eq!((pay.key_service.as_deref(), pay.sealed.len()), (Some("https://k.example/"), 0));
        // The groups keep the slot's order.
        let (name, b) = &masks.groups[0];
        assert_eq!((name.as_str(), b.lock.as_str(), b.sealed.as_slice()), ("mask.b", "pay", &[1u8, 2, 3][..]));
        assert_eq!((b.table, b.position, b.column.as_str(), b.type_name.as_str()), (1, 4, "b", "decimal"));
        assert_eq!((b.shown.as_deref(), b.unmasked.as_deref()), (Some("b_shown"), Some("b_unmasked")));
        let (name, a) = &masks.groups[1];
        assert_eq!(
            (name.as_str(), a.type_name.as_str(), a.shown.as_deref(), a.unmasked.as_deref()),
            ("mask.a", "list<int>", None, None)
        );
        let lock = r#""locks":{"p":{"kind":"password","salt":""}}"#;
        let column = r#""column":{"table":0,"position":1,"name":"a","type":"int"}"#;
        for malformed in [
            "null".to_owned(),
            "{}".to_owned(),
            format!("{{{lock}}}"),
            r#"{"locks":{"p":{"kind":"pin","salt":""}},"groups":{}}"#.to_owned(),
            r#"{"locks":{"p":{"kind":"password"}},"groups":{}}"#.to_owned(),
            // A group that names a lock the slot does not have, or has no sealed secret, or no column.
            format!(r#"{{{lock},"groups":{{"g":{{"lock":"q","sealed":"",{column}}}}}}}"#),
            format!(r#"{{{lock},"groups":{{"g":{{"lock":"p",{column}}}}}}}"#),
            format!(r#"{{{lock},"groups":{{"g":{{"lock":"p","sealed":""}}}}}}"#),
            format!(r#"{{{lock},"groups":{{"g":{{"lock":"p","sealed":"","column":{{"table":0,"position":-1,"name":"a","type":"int"}}}}}}}}"#),
            format!(r#"{{{lock},"groups":{{"g":{{"lock":"p","sealed":"","column":{{"table":0,"position":1,"name":"a"}}}}}}}}"#),
        ] {
            let refused = parse(&malformed).unwrap_err();
            assert_eq!(
                (refused.kind(), refused.to_string()),
                ("format", "The key slot's masked columns are malformed".to_owned()),
                "{malformed}"
            );
        }
    }

    #[test]
    fn masked_columns_of_the_owner_directory() {
        let key = "A".repeat(43);
        let locks = format!(r#""locks":[{{"id":"p","kind":"password","salt":"","key":"{key}"}}]"#);
        let directory = owner_directory(
            format!(r#"{{{locks},"masks":[{{"group":"mask.a","lock":"p","table":0,"position":3,"column":"a","type":"string","shown":"a_shown","show":{{"last":2}}}}]}}"#).as_bytes(),
        )
        .unwrap();
        assert_eq!(directory.locks["p"].kind, LockKind::Password);
        let (group, a) = &directory.masks[0];
        assert_eq!((group.as_str(), a.lock.as_str(), a.position, a.column.as_str()), ("mask.a", "p", 3, "a"));
        assert_eq!((a.shown.as_deref(), a.unmasked.as_deref(), a.sealed.len()), (Some("a_shown"), None, 0));
        // A directory with no masked columns, as every file before them has.
        assert!(owner_directory(format!("{{{locks}}}").as_bytes()).unwrap().masks.is_empty());
        assert!(owner_directory(b"{}").unwrap().locks.is_empty());
        for malformed in [
            r#"{"masks":{}}"#,
            r#"{"masks":[{"group":"g","lock":"p","table":0,"position":3,"type":"string"}]}"#,
        ] {
            let refused = owner_directory(malformed.as_bytes()).err().unwrap();
            assert_eq!(refused.to_string(), "The owner directory's masked columns are malformed", "{malformed}");
        }
    }

    #[test]
    fn locks_of_a_directory() {
        let parse = |text: &str| directory_locks(&Json::parse(text).unwrap());
        assert!(parse("{}").unwrap().is_empty());
        let locks = parse(
            r#"{"locks":[{"id":"a","kind":"both","salt":"AAAA","iterations":1000,"keys":{"3":"AQID","x":"AA"},"keyService":"https://k.example/"},{"id":"b","kind":"online","salt":"","keys":{},"keyService":"http://k.example/"}]}"#,
        )
        .unwrap();
        assert_eq!((locks[0].id.as_str(), locks[0].kind, locks[0].iterations), ("a", LockKind::Both, Some(1000)));
        assert_eq!(locks[0].sealed.get(&3).map(Vec::as_slice), Some(&[1u8, 2, 3][..]));
        assert_eq!(locks[0].sealed.len(), 1);
        assert_eq!(locks[0].key_service.as_deref(), Some("https://k.example/"));
        assert_eq!(
            (locks[1].kind, locks[1].iterations, locks[1].key_service.as_deref()),
            (LockKind::Online, None, None)
        );
        for malformed in [
            r#"{"locks":{}}"#,
            r#"{"locks":[{"kind":"password","salt":"","keys":{}}]}"#,
            r#"{"locks":[{"id":"a","kind":"pin","salt":"","keys":{}}]}"#,
            r#"{"locks":[{"id":"a","kind":"password","keys":{}}]}"#,
            r#"{"locks":[{"id":"a","kind":"password","salt":""}]}"#,
            r#"{"locks":[{"id":"a","kind":"password","salt":"","keys":{"1":2}}]}"#,
        ] {
            assert!(parse(malformed).is_none(), "{malformed}");
        }
    }
}
