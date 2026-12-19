//! Keys as text (spec 7.2, 7.6.1), and the keys of a file's sections: of a file encrypted with a key or a password
//! (spec 7.3, 7.4), and of an access-controlled file (spec 7.6.3).
//!
//! A change to this file needs a second reviewer, as `crypto.rs` does (docs/CONTRIBUTING.md).

use std::sync::{PoisonError, RwLock};

use crate::crypto::{self, Derivation, Secret, KEY_SIZE};
use crate::error::{Error, Result};

const KEY_PREFIX: &str = "jzk1-";
const ACCESS_PREFIX: &str = "jza1-";
const UNLOCK_PREFIX: &str = "jzu1-";
const CHECKSUM_SIZE: usize = 4;
pub(crate) const FINGERPRINT_SIZE: usize = 8;
/// A partition's id is this many bytes (spec 7.6.3), 16 letters as text.
pub(crate) const PARTITION_ID_SIZE: usize = 12;

fn key_error(message: &str) -> Error {
    Error::Key(message.into())
}

/// Decodes base64: the URL alphabet (`-`, `_`) or the standard one (`+`, `/`), with or without `=` at the end.
/// `None` for anything else.
pub(crate) fn base64(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut held) = (0u32, 0u32);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        held = (held << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    // The bits left over are padding, and are zero in text that an encoder wrote.
    (held == 0).then_some(out)
}

/// Bytes as base64 in the URL alphabet, with no `=` at the end.
pub(crate) fn base64_text(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
        for k in 0..=chunk.len() {
            text.push(ALPHABET[(n >> (18 - 6 * k)) as usize & 63] as char);
        }
    }
    text
}

/// A new master key as text (spec 7.2): 32 random bytes and the checksum that shows a mistyped key, `jzk1-...`.
/// Whoever has this text reads the files written with it: keep it as a password is kept.
pub fn generate_key() -> Result<String> {
    Ok(key_text(&Secret::new(crypto::random_bytes::<KEY_SIZE>()?)))
}

/// A master key as text, `jzk1-...`: the key and its checksum.
pub(crate) fn key_text(key: &Secret) -> String {
    let mut raw = [0u8; KEY_SIZE + CHECKSUM_SIZE];
    raw[..KEY_SIZE].copy_from_slice(key.bytes());
    raw[KEY_SIZE..].copy_from_slice(&crypto::sha256(&[key.bytes()])[..CHECKSUM_SIZE]);
    let text = format!("{KEY_PREFIX}{}", base64_text(&raw));
    raw.fill(0);
    text
}

/// A new unlock token as text (spec 7.7): 32 random bytes, the share of an online grant, and the checksum that
/// shows a mistyped token, `jzu1-...`. The owner gives it to a grant when the file is written, keeps it, and
/// gives it out to whoever may open the file with that grant's key: the key opens nothing without it.
pub fn generate_unlock_token() -> Result<String> {
    Ok(unlock_token_text(&Secret::new(crypto::random_bytes::<KEY_SIZE>()?)))
}

/// The unlock token that carries `share`, as text. What [`parse_unlock_token`] reads.
pub(crate) fn unlock_token_text(share: &Secret) -> String {
    let mut raw = [0u8; KEY_SIZE + CHECKSUM_SIZE];
    raw[..KEY_SIZE].copy_from_slice(share.bytes());
    raw[KEY_SIZE..].copy_from_slice(&crypto::sha256(&[share.bytes()])[..CHECKSUM_SIZE]);
    let text = format!("{UNLOCK_PREFIX}{}", base64_text(&raw));
    raw.fill(0);
    text
}

/// A new access key of an owner key, as text (spec 7.6.1): 32 random bytes, the fingerprint of the key its owner
/// signs with, and the checksum that shows a mistyped key, `jza1-...`. `owner_key` is the owner's master key,
/// `jzk1-...`. On its own the key opens nothing: a file gives it rows and columns with a grant
/// ([`Grant`](crate::Grant)), and only files written with this owner key can.
pub fn generate_access_key(owner_key: &str) -> Result<String> {
    if owner_key.starts_with(ACCESS_PREFIX) {
        return Err(key_error(
            "An access key is made with the owner's master key (jzk1-...), not with an access key",
        ));
    }
    let owner = parse_key(owner_key)?;
    let fingerprint = owner_fingerprint(&owner)?;
    let secret = Secret::new(crypto::random_bytes::<KEY_SIZE>()?);
    Ok(access_key_text(&secret, &fingerprint))
}

/// An access key as text in its standard form, from its secret and its owner's fingerprint.
pub(crate) fn access_key_text(secret: &Secret, fingerprint: &[u8; FINGERPRINT_SIZE]) -> String {
    let mut raw = [0u8; KEY_SIZE + FINGERPRINT_SIZE + CHECKSUM_SIZE];
    raw[..KEY_SIZE].copy_from_slice(secret.bytes());
    raw[KEY_SIZE..KEY_SIZE + FINGERPRINT_SIZE].copy_from_slice(fingerprint);
    let checksum = crypto::sha256(&[&raw[..KEY_SIZE + FINGERPRINT_SIZE]]);
    raw[KEY_SIZE + FINGERPRINT_SIZE..].copy_from_slice(&checksum[..CHECKSUM_SIZE]);
    let text = format!("{ACCESS_PREFIX}{}", base64_text(&raw));
    raw.fill(0);
    text
}

/// The fingerprint of the key an owner key signs with: `SHA-256(Q)[0..7]` (spec 7.6.1). Every access key the owner
/// issues carries it.
pub(crate) fn owner_fingerprint(owner: &Secret) -> Result<[u8; FINGERPRINT_SIZE]> {
    let public = crypto::owner_public_key(owner).ok_or_else(|| key_error("This owner key cannot sign"))?;
    let mut fingerprint = [0u8; FINGERPRINT_SIZE];
    fingerprint.copy_from_slice(&crypto::sha256(&[&public])[..FINGERPRINT_SIZE]);
    Ok(fingerprint)
}

/// A master key from its text, `jzk1-...`: the checksum is checked before anything is tried with the key.
pub(crate) fn parse_key(text: &str) -> Result<Secret> {
    if text.starts_with(ACCESS_PREFIX) {
        return Err(key_error("This file is not access-controlled - use its master key"));
    }
    let body = text.strip_prefix(KEY_PREFIX).ok_or_else(|| key_error("Key text must start with 'jzk1-'"))?;
    let raw = base64(body)
        .filter(|raw| raw.len() == KEY_SIZE + CHECKSUM_SIZE)
        .ok_or_else(|| key_error("Key text has the wrong length"))?;
    let (key, checksum) = raw.split_at(KEY_SIZE);
    if !crypto::same(&crypto::sha256(&[key])[..CHECKSUM_SIZE], checksum) {
        return Err(key_error("Key checksum mismatch - the key text is mistyped or corrupted"));
    }
    let mut bytes = [0u8; KEY_SIZE];
    bytes.copy_from_slice(key);
    Ok(Secret::new(bytes))
}

/// An unlock token from its text, `jzu1-...` (spec 7.7): the share that opens an online key's slot together with
/// the key. Its checksum is checked before anything is tried with it.
pub(crate) fn parse_unlock_token(text: &str) -> Result<Secret> {
    let body = text
        .strip_prefix(UNLOCK_PREFIX)
        .ok_or_else(|| key_error("Unlock token must start with 'jzu1-'"))?;
    let raw = base64(body)
        .filter(|raw| raw.len() == KEY_SIZE + CHECKSUM_SIZE)
        .ok_or_else(|| key_error("Unlock token has the wrong length"))?;
    let (share, checksum) = raw.split_at(KEY_SIZE);
    if !crypto::same(&crypto::sha256(&[share])[..CHECKSUM_SIZE], checksum) {
        return Err(key_error("Unlock token checksum mismatch - the token is mistyped or corrupted"));
    }
    let mut bytes = [0u8; KEY_SIZE];
    bytes.copy_from_slice(share);
    Ok(Secret::new(bytes))
}

/// A key of an access-controlled file, from its text: the owner key (a master key), or an access key with the
/// fingerprint of the key its owner signs with (spec 7.6.1).
pub(crate) enum AnyKey {
    Master(Secret),
    Access { secret: Secret, owner: [u8; FINGERPRINT_SIZE] },
}

impl AnyKey {
    /// The secret that finds and opens the key's slot.
    pub(crate) fn secret(&self) -> &Secret {
        match self {
            AnyKey::Master(secret) | AnyKey::Access { secret, .. } => secret,
        }
    }
}

/// A master key `jzk1-...` or an access key `jza1-...`, its checksum checked.
pub(crate) fn parse_any_key(text: &str) -> Result<AnyKey> {
    let Some(body) = text.strip_prefix(ACCESS_PREFIX) else {
        return parse_key(text).map(AnyKey::Master);
    };
    let raw = base64(body)
        .filter(|raw| raw.len() == KEY_SIZE + FINGERPRINT_SIZE + CHECKSUM_SIZE)
        .ok_or_else(|| key_error("Key text has the wrong length"))?;
    let (key, checksum) = raw.split_at(KEY_SIZE + FINGERPRINT_SIZE);
    if !crypto::same(&crypto::sha256(&[key])[..CHECKSUM_SIZE], checksum) {
        return Err(key_error("Key checksum mismatch - the key text is mistyped or corrupted"));
    }
    let mut secret = [0u8; KEY_SIZE];
    secret.copy_from_slice(&key[..KEY_SIZE]);
    let mut owner = [0u8; FINGERPRINT_SIZE];
    owner.copy_from_slice(&key[KEY_SIZE..]);
    Ok(AnyKey::Access {
        secret: Secret::new(secret),
        owner,
    })
}

/// The keyring group that keys a section (spec 7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Data,
    Index,
    Files,
}

/// What a section is, which says what keys it: a keyring group in a file with a key or a password (spec 7.3), and
/// one of the file's secrets in an access-controlled file (spec 7.6.3).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Scope<'a> {
    /// The lists every key holder reads: the partition table, append deltas, deleted rows.
    Catalog,
    /// A chunk directory segment of this partition (its id as text).
    Directory(&'a str),
    /// A chunk part or a statistics block of this partition and this column group.
    Part(&'a str, &'a str),
    /// The column definitions of this column group.
    Definitions(&'a str),
    /// An index, or one of its pages.
    Index,
    /// An embedded-file directory, of this file group (its id as text; `*` when the file is not access-controlled).
    Files(&'a str),
    /// What only the owner reads: the owner catalog and the chunk maps.
    Owner,
}

/// The secrets of an open access-controlled file that the key was given (spec 7.6.3).
#[derive(Debug)]
pub(crate) struct AccessKeys {
    salt: [u8; 32],
    header: Secret,
    /// `O`: the owner derives every partition's and column group's secret from it.
    owner: Option<Secret>,
    /// An access key's partitions (ids as text) and column groups, each with its secret.
    partitions: Vec<(String, Secret)>,
    /// The places of `partitions` in the order of their ids. A key may hold thousands, and each partition of a
    /// table is looked up: a partition is found by halving this list, not by a search of that one. The secrets
    /// stay where they are.
    partition_order: Vec<usize>,
    columns: Vec<(String, Secret)>,
    /// An access key's file groups (ids as text), each with its secret `F(id)` (spec 6.8).
    files: Vec<(String, Secret)>,
    /// The column groups of masked columns whose locks were opened since the file was (spec 7.6.8), each with
    /// its secret.
    unmasked: RwLock<Vec<(String, Secret)>>,
}

impl AccessKeys {
    pub(crate) fn new(
        salt: [u8; 32],
        header: Secret,
        owner: Option<Secret>,
        partitions: Vec<(String, Secret)>,
        columns: Vec<(String, Secret)>,
        files: Vec<(String, Secret)>,
    ) -> AccessKeys {
        let mut partition_order: Vec<usize> = (0..partitions.len()).collect();
        partition_order.sort_unstable_by(|a, b| partitions[*a].0.cmp(&partitions[*b].0).then(a.cmp(b)));
        AccessKeys {
            salt,
            header,
            owner,
            partitions,
            partition_order,
            columns,
            files,
            unmasked: RwLock::new(Vec::new()),
        }
    }

    /// Adds the column groups of masked columns whose lock was opened: the key reads them from now on.
    pub(crate) fn unmask(&self, groups: Vec<(String, Secret)>) {
        self.unmasked.write().unwrap_or_else(PoisonError::into_inner).extend(groups);
    }

    /// The secret of a column group the key holds: from its slot, or of a masked column whose lock was opened.
    fn held_group(&self, name: &str) -> Option<Secret> {
        let copy = |secret: &Secret| Secret::new(secret.bytes().try_into().expect("a secret is 32 bytes"));
        if let Some((_, secret)) = self.columns.iter().find(|(known, _)| known == name) {
            return Some(copy(secret));
        }
        let unmasked = self.unmasked.read().unwrap_or_else(PoisonError::into_inner);
        unmasked.iter().find(|(known, _)| known == name).map(|(_, secret)| copy(secret))
    }

    /// Whether the key opens this file group's directory (its id as text).
    pub(crate) fn has_file_group(&self, id: &str) -> bool {
        self.is_owner() || self.files.iter().any(|(known, _)| known == id)
    }

    /// `F(id)`: from the key's slot, or derived by the owner.
    pub(crate) fn file_group(&self, id: &str) -> Result<Secret> {
        if let Some(secret) = self.derived(format!("JAZMIN/1/file-group/{id}")) {
            return Ok(secret);
        }
        let held = self.files.iter().find(|(known, _)| known == id);
        held.map(|(_, secret)| Secret::new(secret.bytes().try_into().expect("a secret is 32 bytes")))
            .ok_or_else(|| AccessKeys::not_granted("file group", id))
    }

    pub(crate) fn is_owner(&self) -> bool {
        self.owner.is_some()
    }

    /// The file's salt and the owner's `H` and `O`, as copies: an append by the owner seals its sections with the
    /// file's own secrets (spec 11.2). `None` for an access key.
    pub(crate) fn owner_secrets(&self) -> Option<([u8; 32], Secret, Secret)> {
        let owner = self.owner.as_ref()?;
        let copy = |secret: &Secret| {
            let mut bytes = [0u8; crate::crypto::KEY_SIZE];
            bytes.copy_from_slice(secret.bytes());
            Secret::new(bytes)
        };
        Some((self.salt, copy(&self.header), copy(owner)))
    }

    /// Whether the key opens this partition (its id as text).
    pub(crate) fn has_partition(&self, id: &str) -> bool {
        self.is_owner() || self.held_partition(id).is_some()
    }

    /// The secret of a partition the key holds (its id as text), from its slot.
    fn held_partition(&self, id: &str) -> Option<&Secret> {
        let held = |place: &usize| self.partitions[*place].0.as_str();
        let at = self.partition_order.binary_search_by(|place| held(place).cmp(id)).ok()?;
        Some(&self.partitions[self.partition_order[at]].1)
    }

    /// Whether the key opens this column group.
    pub(crate) fn has_group(&self, name: &str) -> bool {
        self.is_owner() || self.held_group(name).is_some()
    }

    fn derived(&self, info: String) -> Option<Secret> {
        self.owner.as_ref().map(|owner| Derivation::new(owner.bytes(), &self.salt).key(info.as_bytes()))
    }

    fn not_granted(what: &str, name: &str) -> Error {
        Error::Key(format!("This key was not granted {what} '{name}'"))
    }

    /// The id of the partition `name`, for the owner (spec 7.6.3):
    /// `HMAC-SHA256(HKDF(O, salt, "JAZMIN/1/partition-id"), name)[0..11]`. Keyed by `O`, so that an id says nothing
    /// of its name. `None` for an access key, which is given the ids of its partitions and makes none.
    pub(crate) fn partition_id(&self, name: &str) -> Option<[u8; PARTITION_ID_SIZE]> {
        let key = self.derived("JAZMIN/1/partition-id".into())?;
        let mut id = [0u8; PARTITION_ID_SIZE];
        id.copy_from_slice(&crypto::hmac_sha256(&key, name.as_bytes())[..PARTITION_ID_SIZE]);
        Some(id)
    }

    /// `P(id)`: from the key's slot, or derived by the owner.
    pub(crate) fn partition(&self, id: &str) -> Result<Secret> {
        if let Some(secret) = self.derived(format!("JAZMIN/1/partition/{id}")) {
            return Ok(secret);
        }
        let held = self.held_partition(id);
        held.map(|secret| Secret::new(secret.bytes().try_into().expect("a secret is 32 bytes")))
            .ok_or_else(|| AccessKeys::not_granted("partition", id))
    }

    /// `C(g)`: from the key's slot, or derived by the owner.
    pub(crate) fn column_group(&self, name: &str) -> Result<Secret> {
        if let Some(secret) = self.derived(format!("JAZMIN/1/column-group/{name}")) {
            return Ok(secret);
        }
        self.held_group(name).ok_or_else(|| AccessKeys::not_granted("column group", name))
    }

    fn section_key(&self, scope: Scope, id: &str) -> Result<Secret> {
        let info = format!("JAZMIN/1/{id}");
        let from = |secret: &[u8]| Derivation::new(secret, &self.salt).key(info.as_bytes());
        Ok(match scope {
            Scope::Catalog => from(self.header.bytes()),
            Scope::Directory(partition) => from(self.partition(partition)?.bytes()),
            Scope::Part(partition, group) => {
                let (partition, group) = (self.partition(partition)?, self.column_group(group)?);
                let mut both = [0u8; 2 * KEY_SIZE];
                both[..KEY_SIZE].copy_from_slice(partition.bytes());
                both[KEY_SIZE..].copy_from_slice(group.bytes());
                let key = from(&both);
                both.fill(0);
                std::hint::black_box(&both);
                key
            }
            Scope::Definitions(group) => from(self.column_group(group)?.bytes()),
            Scope::Index | Scope::Owner => match &self.owner {
                Some(owner) => from(owner.bytes()),
                None => return Err(Error::Key("Only the owner key opens this part of the file".into())),
            },
            Scope::Files(group) => from(self.file_group(group)?.bytes()),
        })
    }
}

/// The keys of an open file's sections.
#[derive(Debug)]
pub(crate) enum Keys {
    File(FileKeys),
    Access(AccessKeys),
}

impl Keys {
    /// The key of the header section.
    pub(crate) fn header_key(&self) -> Secret {
        match self {
            Keys::File(keys) => Secret::new(keys.header_key().bytes().try_into().expect("a secret is 32 bytes")),
            Keys::Access(keys) => Derivation::new(keys.header.bytes(), &keys.salt).key(b"JAZMIN/1/header"),
        }
    }

    /// The key of the section `id`, which is of the kind `scope`.
    pub(crate) fn section_key(&self, scope: Scope, id: &str) -> Result<Secret> {
        match self {
            Keys::File(keys) => keys.section_key(
                match scope {
                    Scope::Index => Group::Index,
                    Scope::Files(_) => Group::Files,
                    Scope::Owner => return Err(key_error("This file is not access-controlled")),
                    Scope::Catalog | Scope::Directory(_) | Scope::Part(..) | Scope::Definitions(_) => Group::Data,
                },
                id,
            ),
            Keys::Access(keys) => keys.section_key(scope, id),
        }
    }

    /// The key of an embedded file's block: `HKDF-SHA256(content key, preamble.salt, "JAZMIN/1/" || section id)`.
    pub(crate) fn content_key(&self, content_key: &[u8], id: &str) -> Secret {
        match self {
            Keys::File(keys) => keys.content_key(content_key, id),
            Keys::Access(keys) => Derivation::new(content_key, &keys.salt).key(format!("JAZMIN/1/{id}").as_bytes()),
        }
    }

    pub(crate) fn file(&self) -> Option<&FileKeys> {
        match self {
            Keys::File(keys) => Some(keys),
            Keys::Access(_) => None,
        }
    }

    pub(crate) fn file_mut(&mut self) -> Option<&mut FileKeys> {
        match self {
            Keys::File(keys) => Some(keys),
            Keys::Access(_) => None,
        }
    }

    pub(crate) fn access(&self) -> Option<&AccessKeys> {
        match self {
            Keys::File(_) => None,
            Keys::Access(keys) => Some(keys),
        }
    }
}

/// The keys of an open file that was encrypted with a key or a password.
#[derive(Debug)]
pub(crate) struct FileKeys {
    master: Secret,
    header: Secret,
    /// The preamble's salt.
    salt: [u8; 32],
    /// One derivation per keyring group, once the header was read: data, index, files.
    groups: [Option<Derivation>; 3],
}

impl FileKeys {
    pub(crate) fn new(master: Secret, salt: [u8; 32]) -> FileKeys {
        let header = Derivation::new(master.bytes(), &salt).key(b"JAZMIN/1/header");
        FileKeys {
            master,
            header,
            salt,
            groups: [None, None, None],
        }
    }

    /// The same file's keys, with no keyring yet: an append that gives the keyring a secret has its own.
    pub(crate) fn again(&self) -> FileKeys {
        let mut master = [0u8; KEY_SIZE];
        master.copy_from_slice(self.master.bytes());
        FileKeys::new(Secret::new(master), self.salt)
    }

    pub(crate) fn header_key(&self) -> &Secret {
        &self.header
    }

    /// Takes the header's keyring: a secret per group, empty when the file has none for it.
    pub(crate) fn set_keyring(&mut self, data: &[u8], index: &[u8], files: &[u8]) {
        let derive = |secret: &[u8]| (!secret.is_empty()).then(|| Derivation::new(self.master.bytes(), secret));
        self.groups = [derive(data), derive(index), derive(files)];
    }

    /// `HKDF-SHA256(master, keyring[group], "JAZMIN/1/" || section id)`.
    pub(crate) fn section_key(&self, group: Group, id: &str) -> Result<Secret> {
        let (derivation, name) = match group {
            Group::Data => (&self.groups[0], "data"),
            Group::Index => (&self.groups[1], "index"),
            Group::Files => (&self.groups[2], "files"),
        };
        let derivation = derivation
            .as_ref()
            .ok_or_else(|| Error::Key(format!("Keyring has no secret for group '{name}'")))?;
        Ok(derivation.key(format!("JAZMIN/1/{id}").as_bytes()))
    }

    /// The key of an embedded file's block: `HKDF-SHA256(content key, preamble.salt, "JAZMIN/1/" || section id)`.
    pub(crate) fn content_key(&self, content_key: &[u8], id: &str) -> Secret {
        Derivation::new(content_key, &self.salt).key(format!("JAZMIN/1/{id}").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_in_both_alphabets() {
        assert_eq!(base64("").unwrap(), b"");
        assert_eq!(base64("Zg").unwrap(), b"f");
        assert_eq!(base64("Zm8=").unwrap(), b"fo");
        assert_eq!(base64("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(base64("-_-_").unwrap(), base64("+/+/").unwrap());
        assert_eq!(base64("-_-_").unwrap(), [0xfb, 0xff, 0xbf]);
        for wrong in ["Z", "Zm9v!", "Zh", "Zm 8"] {
            assert_eq!(base64(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_new_key_is_text_that_is_read_as_a_key() {
        let (one, other) = (generate_key().unwrap(), generate_key().unwrap());
        assert_ne!(one, other);
        for text in [&one, &other] {
            // "jzk1-" and 36 bytes as 48 letters.
            assert_eq!(text.len(), 53, "{text}");
            assert!(text.starts_with("jzk1-") && !text.contains('='));
            let key = parse_key(text).unwrap();
            assert_ne!(key.bytes(), [0u8; 32]);
        }
        // One letter changed is not a key: the checksum shows it.
        let mut wrong = one.into_bytes();
        wrong[20] = if wrong[20] == b'A' { b'B' } else { b'A' };
        assert!(parse_key(std::str::from_utf8(&wrong).unwrap()).is_err());
        // As base64 is written (RFC 4648, its test vectors, in the URL alphabet with no padding), and read back.
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg"),
            (b"fo", "Zm8"),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg"),
            (b"fooba", "Zm9vYmE"),
            (b"foobar", "Zm9vYmFy"),
            (&[0xfb, 0xff, 0xfe], "-__-"),
        ] {
            assert_eq!(base64_text(bytes), text);
            assert_eq!(base64(text).as_deref(), Some(bytes));
        }
    }

    /// An access key is read as one, carries its owner's fingerprint, and is new each time (spec 7.6.1).
    #[test]
    fn a_new_access_key_is_of_its_owner() {
        let (owner, other) = (generate_key().unwrap(), generate_key().unwrap());
        let fingerprint = owner_fingerprint(&parse_key(&owner).unwrap()).unwrap();
        assert_ne!(fingerprint, owner_fingerprint(&parse_key(&other).unwrap()).unwrap());
        let (one, two) = (generate_access_key(&owner).unwrap(), generate_access_key(&owner).unwrap());
        assert_ne!(one, two);
        let mut secrets = Vec::new();
        for text in [&one, &two] {
            // "jza1-" and 44 bytes as 59 letters.
            assert_eq!(text.len(), 64, "{text}");
            assert!(text.starts_with("jza1-") && !text.contains('='));
            let AnyKey::Access { secret, owner } = parse_any_key(text).unwrap() else {
                panic!("an access key")
            };
            assert_eq!(owner, fingerprint);
            assert_ne!(secret.bytes(), [0u8; 32]);
            secrets.push(secret.bytes().to_vec());
            // One letter changed is not a key.
            let mut wrong = text.clone().into_bytes();
            wrong[30] = if wrong[30] == b'A' { b'B' } else { b'A' };
            assert!(matches!(parse_any_key(std::str::from_utf8(&wrong).unwrap()), Err(Error::Key(_))));
        }
        assert_ne!(secrets[0], secrets[1]);
        // Its secret is not the owner's, and it is not made from an access key or from text that is no key.
        assert_ne!(secrets[0], parse_key(&owner).unwrap().bytes());
        for wrong in [one.as_str(), "jzk1-", "secret", ""] {
            assert!(matches!(generate_access_key(wrong), Err(Error::Key(_))), "{wrong}");
        }
        // The fingerprint is that of the published test keys (spec/fixtures/keys.json), which another library made.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/keys.json");
        let keys = crate::json::Json::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        let text = |name: &str| keys.get(name).and_then(crate::json::Json::as_str).unwrap().to_owned();
        let AnyKey::Access { owner: issued_by, .. } = parse_any_key(&text("bob")).unwrap() else {
            panic!("an access key")
        };
        assert_eq!(owner_fingerprint(&parse_key(&text("key")).unwrap()).unwrap(), issued_by);
    }

    /// A partition's id is the specification's (7.6.3), worked out here step by step with the library's HKDF and
    /// HMAC: the owner makes it, an access key cannot.
    #[test]
    fn a_partition_id_is_keyed_by_the_owner_secret() {
        let (salt, o) = ([7u8; 32], [2u8; KEY_SIZE]);
        let owner = AccessKeys::new(salt, Secret::new([1; KEY_SIZE]), Some(Secret::new(o)), Vec::new(), Vec::new(), Vec::new());
        let id_key = Derivation::new(&o, &salt).key(b"JAZMIN/1/partition-id");
        for name in ["", "*", "ZA", "Côte d’Ivoire", "42"] {
            let id = owner.partition_id(name).unwrap();
            assert_eq!(id[..], crypto::hmac_sha256(&id_key, name.as_bytes())[..12], "{name}");
        }
        assert_ne!(owner.partition_id("ZA"), owner.partition_id("za"));
        // Another file's owner secret, or another salt, gives other ids.
        let other = AccessKeys::new(
            salt,
            Secret::new([1; KEY_SIZE]),
            Some(Secret::new([3; KEY_SIZE])),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        assert_ne!(owner.partition_id("ZA"), other.partition_id("ZA"));
        let other = AccessKeys::new([8; 32], Secret::new([1; KEY_SIZE]), Some(Secret::new(o)), Vec::new(), Vec::new(), Vec::new());
        assert_ne!(owner.partition_id("ZA"), other.partition_id("ZA"));
        let access = AccessKeys::new(salt, Secret::new([1; KEY_SIZE]), None, Vec::new(), Vec::new(), Vec::new());
        assert_eq!(access.partition_id("ZA"), None);
        // The secrets the owner derives for a partition and a column group (spec 7.6.3).
        let derived = |info: &str| Derivation::new(&o, &salt).key(info.as_bytes()).bytes().to_vec();
        assert_eq!(owner.partition("abc").unwrap().bytes(), derived("JAZMIN/1/partition/abc"));
        assert_eq!(owner.column_group("pii").unwrap().bytes(), derived("JAZMIN/1/column-group/pii"));
    }

    #[test]
    fn key_text() {
        // 32 bytes of 0x01 and the first four bytes of their SHA-256, written here by this module's own functions:
        // that the text of a real key is read is proved by the fixtures (tests/conformance.rs).
        let key = [1u8; 32];
        let checksum = crypto::sha256(&[&key]);
        let encode = |bytes: &[u8]| {
            const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut text = String::new();
            for chunk in bytes.chunks(3) {
                let n = chunk.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
                for k in 0..=chunk.len() {
                    text.push(ALPHABET[((n >> (18 - 6 * k)) & 63) as usize] as char);
                }
            }
            text
        };
        let text = format!("jzk1-{}", encode(&[&key[..], &checksum[..4]].concat()));
        assert_eq!(text.len(), 5 + 48);
        assert_eq!(parse_key(&text).unwrap().bytes(), key);
        let kind = |text: &str| parse_key(text).map(|_| ()).unwrap_err().to_string();
        let mut mistyped = text.clone().into_bytes();
        mistyped[10] = if mistyped[10] == b'A' { b'B' } else { b'A' };
        assert!(kind(std::str::from_utf8(&mistyped).unwrap()).contains("checksum"));
        assert!(kind(&text[..text.len() - 2]).contains("length"));
        assert!(kind("jzk1-").contains("length"));
        assert!(kind(&text[5..]).contains("jzk1-"));
        assert!(kind(&text.replace("jzk1-", "jza1-")).contains("master key"));
        assert!(matches!(parse_key("secret"), Err(Error::Key(_))));
        // An unlock token is written the same way with its own prefix (spec 7.7), and is not a key.
        let token = text.replace("jzk1-", "jzu1-");
        assert_eq!(parse_unlock_token(&token).unwrap().bytes(), key);
        let kind = |text: &str| parse_unlock_token(text).map(|_| ()).unwrap_err().to_string();
        assert!(kind(&token[..token.len() - 2]).contains("length"));
        assert!(kind(&format!("{}A", &token[..token.len() - 1])).contains("checksum"));
        assert!(kind(&text).contains("jzu1-"));
        assert!(matches!(parse_unlock_token("jzu1-"), Err(Error::Key(_))));
    }

    /// An access key opens the partitions of its slot, each with its own secret, however many it holds and in
    /// whatever order the slot lists them; and no other (spec 7.6.3).
    #[test]
    fn an_access_key_opens_its_partitions_and_no_other() {
        let salt = [7u8; 32];
        let secret = |n: usize| {
            let mut bytes = [0u8; KEY_SIZE];
            bytes[..8].copy_from_slice(&(n as u64 + 1).to_le_bytes());
            bytes
        };
        for count in [0usize, 1, 2, 3, 10, 1000] {
            // Not in the order of the ids, and ids that begin with another id.
            let ids: Vec<String> = (0..count).map(|i| format!("P{}", (i * 7 + 3) % count.max(11))).collect();
            let held = ids.iter().enumerate().map(|(n, id)| (id.clone(), Secret::new(secret(n)))).collect();
            let keys = AccessKeys::new(salt, Secret::new([1; KEY_SIZE]), None, held, Vec::new(), Vec::new());
            for (n, id) in ids.iter().enumerate() {
                assert!(keys.has_partition(id), "{count}: {id}");
                let key = keys.section_key(Scope::Directory(id), "0/dir/x").unwrap();
                let expected = Derivation::new(&secret(n), &salt).key(b"JAZMIN/1/0/dir/x");
                assert_eq!(key.bytes(), expected.bytes(), "{count}: {id}");
            }
            for id in ["", "P", "*", "P-1", "P99999", "p3", "P3 ", "Q3"] {
                assert!(!keys.has_partition(id), "{count}: '{id}'");
                assert!(
                    matches!(keys.section_key(Scope::Directory(id), "0/dir/x"), Err(Error::Key(_))),
                    "{count}: '{id}'"
                );
            }
        }
        // The owner key holds none and opens every one, with a secret derived for each.
        let owner = AccessKeys::new(
            salt,
            Secret::new([1; KEY_SIZE]),
            Some(Secret::new([2; KEY_SIZE])),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        assert!(owner.has_partition("P3") && owner.section_key(Scope::Directory("P3"), "0/dir/x").is_ok());
    }
}
