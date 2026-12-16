//! Locked embedded files (spec 6.8.1): a content's key `K` sealed under a lock key `L`, which comes from a
//! password, from a secret the owner's key service hands out as an unlock token, or from both.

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

    fn parse(name: &str) -> Option<LockKind> {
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

/// A lock of embedded files, as a reader lists it (spec 6.8.1).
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

/// A lock as the file directories list it: the keys of its contents, each sealed under the lock key.
#[derive(Debug)]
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
        locks.push(Lock {
            id: l.get("id")?.as_str()?.to_owned(),
            kind: LockKind::parse(l.get("kind")?.as_str()?)?,
            salt: keys::base64(l.get("salt")?.as_str()?)?,
            iterations: l.get("iterations").and_then(Json::as_count),
            key_service: key_service_address(l.get("keyService")),
            sealed,
        });
    }
    Some(locks)
}

/// The locks of the owner directory (spec 7.6.5), by id: the owner holds every lock's key.
pub(crate) fn owner_locks(raw: &[u8]) -> Result<BTreeMap<String, OwnerLock>> {
    let directory = std::str::from_utf8(raw)
        .ok()
        .and_then(Json::parse_unique)
        .ok_or_else(|| bad("The owner directory is not valid JSON, or repeats a name in one object"))?;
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
    read().ok_or_else(|| bad("The owner directory's locks are malformed"))
}

/// The secret `S` of an online lock from its unlock token, `"jzf1-" || base64url(S || SHA-256(S)[0..3])`.
fn token_secret(text: &str) -> Result<Vec<u8>> {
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
    /// It is checked by opening a key the lock seals: a wrong password or token is [`Error::Key`].
    pub(crate) fn open(&self, password: Option<&str>, unlock_token: Option<&str>) -> Result<Secret> {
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
        let info = format!("JAZMIN/1/lock/{id}");
        let key = match (from_password, secret) {
            (Some(from_password), None) => from_password,
            (None, Some(secret)) => Derivation::new(&secret, &self.salt).key(info.as_bytes()),
            (Some(from_password), Some(secret)) => Derivation::new(&[from_password.bytes(), &secret].concat(), &self.salt).key(info.as_bytes()),
            (None, None) => unreachable!("a lock needs a password, a token or both"),
        };
        let Some((content, _)) = self.sealed.iter().next() else {
            return Err(bad(format!("Lock '{id}' has no sealed keys")));
        };
        if self.content_key(&key, *content).is_none() {
            let what = match self.kind {
                LockKind::Password => "password",
                LockKind::Online => "unlock token",
                LockKind::Both => "password or unlock token",
            };
            return Err(Error::Key(format!("Wrong {what} for lock '{id}'")));
        }
        Ok(key)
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
