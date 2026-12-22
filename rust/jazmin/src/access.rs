//! Access-controlled files (spec 7.6): the owner's signature, the key slots, and what a key's slot holds; read, and
//! made for a file that is written.
//!
//! What makes and seals key slots and signs a file here needs a second reviewer, as `crypto.rs` does
//! (docs/CONTRIBUTING.md).

use std::path::{Path, PathBuf};

use crate::bytes::{u32_at, u64_at};
use crate::catalog::SectionRef;
use crate::crypto::{self, Derivation, Secret, KEY_SIZE, PUBLIC_KEY_SIZE, SIGNATURE_SIZE};
use crate::error::{bad, Error, Result};
use crate::filter::parse_datetime;
use crate::json::Json;
use crate::keys::{base64, AnyKey};

const SLOT_ID_SIZE: usize = 8;
/// A slot in a page's table: its id, then where its sealed bundle is and how long.
const SLOT_ENTRY_SIZE: usize = SLOT_ID_SIZE + 8;
/// A page in the key-slot list: its first slot id, its offset and length, and its digest.
const PAGE_ENTRY_SIZE: usize = SLOT_ID_SIZE + 8 + 4 + 32;
/// The high bit of a slot's length: opening the slot also needs an unlock token (spec 7.7).
const ONLINE_SLOT: u32 = 0x8000_0000;
/// About how many raw bytes a key-slot page holds when a file is written (spec 7.6.4): a key holder reads the page
/// list and one page.
pub(crate) const KEY_SLOT_PAGE_BYTES: usize = 16 * 1024;
/// How far the clock may be behind the time the file was written before a key that expires is refused (spec 7.7).
const CLOCK_TOLERANCE_MS: i64 = 5 * 60 * 1000;

/// The id of the slot that a key's secret opens: `SHA-256("JAZMIN/1/slot-id" || secret)[0..7]`.
pub(crate) fn slot_id(secret: &Secret) -> [u8; SLOT_ID_SIZE] {
    let mut id = [0u8; SLOT_ID_SIZE];
    id.copy_from_slice(&crypto::sha256(&[b"JAZMIN/1/slot-id", secret.bytes()])[..SLOT_ID_SIZE]);
    id
}

/// What the owner signs (spec 7.6.4): the file's id, the key-slot list section and the header section, each whole
/// section by its SHA-256.
pub(crate) fn signed_message(file_id: &[u8; 16], key_slot_list: &[u8], header: &[u8]) -> Vec<u8> {
    signed_message_of(file_id, &crypto::sha256(&[key_slot_list]), &crypto::sha256(&[header]))
}

/// [`signed_message`], from the SHA-256 of each of the two sections.
pub(crate) fn signed_message_of(file_id: &[u8; 16], key_slot_list: &[u8; 32], header: &[u8; 32]) -> Vec<u8> {
    [&b"JAZMIN/1/signature"[..], file_id, key_slot_list, header].concat()
}

/// The payload of the signature section (spec 7.6.4): the owner's public key (65 bytes), then the owner's ECDSA
/// P-256 / SHA-256 signature of `message` (64 bytes, r || s), made by the cryptography library.
pub(crate) fn signature(owner: &Secret, message: &[u8]) -> Result<Vec<u8>> {
    let (public, signed) = crypto::owner_sign(owner, message).ok_or_else(|| Error::Key("This owner key cannot sign a file".into()))?;
    Ok([&public[..], &signed[..]].concat())
}

/// The submission key of an access key (spec 7.8), which its slot carries: the key of what its holder sends back
/// to the owner. `HKDF(owner key, no salt, "JAZMIN/1/submission/" || the key's slot id in hexadecimal)`.
pub(crate) fn submission_key(owner: &Secret, id: &[u8; SLOT_ID_SIZE]) -> Secret {
    Derivation::new(owner.bytes(), &[]).key(format!("JAZMIN/1/submission/{}", crate::files::hex(id)).as_bytes())
}

/// A key slot, sealed: the id that finds it, and the bundle only its key opens.
pub(crate) struct Slot {
    pub id: [u8; SLOT_ID_SIZE],
    pub sealed: Vec<u8>,
    /// Sealed under the key and a share together (spec 7.7): the page marks it, so that a reader asks for the token.
    pub online: bool,
}

fn member(out: &mut String, name: &str, secret: &Secret) {
    crate::export::json_string(out, name);
    out.push_str(":\"");
    crate::export::base64(out, secret.bytes());
    out.push('"');
}

/// The owner's bundle (spec 7.6.4): `{ "header": H, "owner": O }`, each as base64.
pub(crate) fn owner_bundle(header: &Secret, owner: &Secret) -> String {
    let mut out = String::from("{");
    member(&mut out, "header", header);
    out.push(',');
    member(&mut out, "owner", owner);
    out.push('}');
    out
}

/// An access key's bundle (spec 7.6.4): `H`, the secret and the name of each partition it was granted (by id), the
/// secret of each column group it was granted (by name), and its submission key. Each id and each group once. Then
/// `files`, when the key sees a file group (spec 6.8): the secret of each one's directory, by the group's id. Then
/// `masks`, the masked column groups it was granted (spec 7.6.8), as their JSON. Then what limits the key (spec 7.7):
/// when it expires, as a date in UTC with milliseconds, and that it is an online key. Then `edit`, its limit on what it
/// sends back (spec 7.9.1), as JSON, in a file whose grants have limits. One argument for each member, in the order they
/// are written.
#[allow(clippy::too_many_arguments)]
pub(crate) fn access_bundle(
    header: &Secret,
    partitions: &[(&str, &str, &Secret)],
    columns: &[(&str, Secret)],
    submission: &Secret,
    files: &[(&str, Secret)],
    masks: Option<&str>,
    expires: Option<i64>,
    online: bool,
    edit: Option<&str>,
) -> String {
    let mut out = String::from("{");
    member(&mut out, "header", header);
    out.push_str(",\"partitions\":{");
    for (n, (id, _, secret)) in partitions.iter().enumerate() {
        out.push_str(if n > 0 { "," } else { "" });
        member(&mut out, id, secret);
    }
    out.push_str("},\"partitionNames\":{");
    for (n, (id, name, _)) in partitions.iter().enumerate() {
        out.push_str(if n > 0 { "," } else { "" });
        crate::export::json_string(&mut out, id);
        out.push(':');
        crate::export::json_string(&mut out, name);
    }
    out.push_str("},\"columns\":{");
    for (n, (name, secret)) in columns.iter().enumerate() {
        out.push_str(if n > 0 { "," } else { "" });
        member(&mut out, name, secret);
    }
    out.push_str("},");
    member(&mut out, "submission", submission);
    if !files.is_empty() {
        out.push_str(",\"files\":{");
        for (n, (id, secret)) in files.iter().enumerate() {
            out.push_str(if n > 0 { "," } else { "" });
            member(&mut out, id, secret);
        }
        out.push('}');
    }
    // The masked column groups the key was granted, each sealed under its lock (spec 7.6.8).
    if let Some(masks) = masks {
        out.push_str(",\"masks\":");
        out.push_str(masks);
    }
    if let Some(expires) = expires {
        out.push_str(",\"expires\":");
        crate::export::json_string(&mut out, &crate::value::datetime_text(expires));
    }
    if online {
        out.push_str(",\"online\":true");
    }
    if let Some(edit) = edit {
        out.push_str(",\"edit\":");
        out.push_str(edit);
    }
    out.push('}');
    out
}

/// The key that seals a slot (spec 7.6.4, 7.7): `HKDF(secret, salt, "JAZMIN/1/slot")`, or for an online slot
/// `HKDF(secret || share, salt, "JAZMIN/1/slot")`, where the share is what an unlock token carries.
fn slot_key(secret: &Secret, share: Option<&Secret>, salt: &[u8; 32]) -> Secret {
    match share {
        Some(share) => {
            let mut both = [0u8; 2 * KEY_SIZE];
            both[..KEY_SIZE].copy_from_slice(secret.bytes());
            both[KEY_SIZE..].copy_from_slice(share.bytes());
            let key = Derivation::new(&both, salt).key(b"JAZMIN/1/slot");
            // Cleared as a `Secret` is when dropped.
            both.fill(0);
            std::hint::black_box(&both);
            key
        }
        None => Derivation::new(secret.bytes(), salt).key(b"JAZMIN/1/slot"),
    }
}

/// Seals a bundle for the holder of `secret`, an owner key or an access key's secret (spec 7.6.4): AES-256-GCM
/// under `HKDF(secret, salt, "JAZMIN/1/slot")`, with the file's id and the slot's id as associated data. The salt
/// is new for each file, so the key seals this one slot, and seals it again in an append that changes the key slots
/// (spec 11.2), each time under a new random nonce. With a `share` the slot is an online one (spec 7.7),
/// sealed under the secret and the share together. What [`unseal`] opens. The bundle's text is cleared.
pub(crate) fn seal_slot(secret: &Secret, share: Option<&Secret>, salt: &[u8; 32], file_id: &[u8; 16], bundle: String) -> Result<Slot> {
    let id = slot_id(secret);
    let key = slot_key(secret, share, salt);
    let associated = [&file_id[..], &id[..]].concat();
    let mut plain = bundle.into_bytes();
    let sealed = crypto::seal(&key, &plain, &associated);
    plain.fill(0);
    std::hint::black_box(&plain);
    let sealed = sealed?;
    if sealed.len() >= ONLINE_SLOT as usize {
        return Err(Error::Validation("A key was granted more partitions than its key slot can hold".into()));
    }
    Ok(Slot {
        id,
        sealed,
        online: share.is_some(),
    })
}

/// The slots in key-slot pages of about `page_bytes` raw bytes (spec 7.6.4): sorted by slot id and split into
/// consecutive pages, each given with its first slot id. A page is its slot count, a table of each slot's id and
/// where its sealed bundle is (from the first bundle) and how long, then the bundles. A page holds a slot at least.
pub(crate) fn paged_slots(mut slots: Vec<Slot>, page_bytes: usize) -> Result<Vec<([u8; SLOT_ID_SIZE], Vec<u8>)>> {
    slots.sort_by_key(|slot| slot.id);
    if slots.windows(2).any(|pair| pair[0].id == pair[1].id) {
        return Err(Error::Validation("Two keys share a slot id".into()));
    }
    let page = |slots: &[Slot]| {
        let mut raw = (slots.len() as u32).to_le_bytes().to_vec();
        let mut offset = 0u32;
        for slot in slots {
            raw.extend_from_slice(&slot.id);
            raw.extend_from_slice(&offset.to_le_bytes());
            raw.extend_from_slice(&(slot.sealed.len() as u32 | if slot.online { ONLINE_SLOT } else { 0 }).to_le_bytes());
            offset += slot.sealed.len() as u32;
        }
        for slot in slots {
            raw.extend_from_slice(&slot.sealed);
        }
        (slots[0].id, raw)
    };
    let mut pages = Vec::new();
    let (mut first, mut size) = (0, 4);
    for (n, slot) in slots.iter().enumerate() {
        let bytes = SLOT_ENTRY_SIZE + slot.sealed.len();
        if n > first && size + bytes > page_bytes {
            pages.push(page(&slots[first..n]));
            (first, size) = (n, 4);
        }
        size += bytes;
    }
    if first < slots.len() {
        pages.push(page(&slots[first..]));
    }
    Ok(pages)
}

/// The key-slot list (spec 7.6.4), which the owner signs: the page count, then for each page its first slot id,
/// where its section is and how long, and the SHA-256 of that section. In the order of the pages.
pub(crate) fn key_slot_list(pages: &[([u8; SLOT_ID_SIZE], SectionRef)]) -> Vec<u8> {
    let mut raw = (pages.len() as u32).to_le_bytes().to_vec();
    for (first, page) in pages {
        raw.extend_from_slice(first);
        raw.extend_from_slice(&page.offset.to_le_bytes());
        raw.extend_from_slice(&page.length.to_le_bytes());
        raw.extend_from_slice(&page.digest.unwrap_or([0; 32]));
    }
    raw
}

/// Checks that the file was signed by the owner who issued `key`, and that the signature is right (spec 7.6.6,
/// steps 1 and 2). Gives the owner's public key.
pub(crate) fn check_signature(raw: &[u8], message: &[u8], key: &AnyKey) -> Result<[u8; PUBLIC_KEY_SIZE]> {
    if raw.len() != PUBLIC_KEY_SIZE + SIGNATURE_SIZE {
        return Err(bad("Signature section has the wrong length"));
    }
    let public = &raw[..PUBLIC_KEY_SIZE];
    let of_this_key = match key {
        AnyKey::Master(owner) => crypto::owner_public_key(owner).is_some_and(|expected| crypto::same(&expected, public)),
        AnyKey::Access { owner, .. } => crypto::same(&crypto::sha256(&[public])[..owner.len()], owner),
    };
    if !of_this_key {
        return Err(Error::Key("This file was not signed by the owner of this key".into()));
    }
    check_signed_by(raw, message, public)
}

/// Checks the signature again, by the owner public key the file had when it was opened.
pub(crate) fn check_signed_by(raw: &[u8], message: &[u8], owner: &[u8]) -> Result<[u8; PUBLIC_KEY_SIZE]> {
    let signed = raw.len() == PUBLIC_KEY_SIZE + SIGNATURE_SIZE
        && crypto::same(&raw[..PUBLIC_KEY_SIZE], owner)
        && crypto::signed_by(&raw[..PUBLIC_KEY_SIZE], message, &raw[PUBLIC_KEY_SIZE..]);
    if !signed {
        return Err(bad("The file's owner signature is invalid - the file was modified"));
    }
    Ok(raw[..PUBLIC_KEY_SIZE].try_into().expect("the length was checked"))
}

fn pages_of(list: &[u8]) -> Result<usize> {
    if list.len() < 4 {
        return Err(bad("Key-slot list is truncated"));
    }
    let count = u32_at(list, 0) as usize;
    if count.checked_mul(PAGE_ENTRY_SIZE).and_then(|bytes| bytes.checked_add(4)) != Some(list.len()) {
        return Err(bad("Key-slot list has the wrong length"));
    }
    Ok(count)
}

fn page_at(list: &[u8], n: usize) -> SectionRef {
    let at = 4 + n * PAGE_ENTRY_SIZE;
    let mut digest = [0u8; 32];
    digest.copy_from_slice(&list[at + SLOT_ID_SIZE + 12..at + PAGE_ENTRY_SIZE]);
    SectionRef {
        offset: u64_at(list, at + SLOT_ID_SIZE),
        length: u32_at(list, at + SLOT_ID_SIZE + 8),
        digest: Some(digest),
    }
}

/// Every page a key-slot list names, in order.
pub(crate) fn key_slot_pages(list: &[u8]) -> Result<Vec<SectionRef>> {
    Ok((0..pages_of(list)?).map(|n| page_at(list, n)).collect())
}

/// The page that can hold the slot `id`: the last one whose first slot id is not greater (spec 7.6.4). `None` when
/// the id is below the first page's.
pub(crate) fn key_slot_page(list: &[u8], id: &[u8; SLOT_ID_SIZE]) -> Result<Option<(usize, SectionRef)>> {
    let count = pages_of(list)?;
    let (mut lo, mut hi) = (0, count);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let at = 4 + mid * PAGE_ENTRY_SIZE;
        if list[at..at + SLOT_ID_SIZE] <= id[..] {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    Ok(lo.checked_sub(1).map(|n| (n, page_at(list, n))))
}

/// A slot of a key-slot page: its sealed bundle, and whether it is an online slot. `None` when the page has no slot
/// with this id.
pub(crate) fn key_slot<'a>(page: &'a [u8], id: &[u8; SLOT_ID_SIZE]) -> Result<Option<(&'a [u8], bool)>> {
    let truncated = || bad("Key-slot page is truncated");
    if page.len() < 4 {
        return Err(truncated());
    }
    let count = u32_at(page, 0) as usize;
    let sealed_at = count
        .checked_mul(SLOT_ENTRY_SIZE)
        .and_then(|bytes| bytes.checked_add(4))
        .filter(|at| *at <= page.len())
        .ok_or_else(truncated)?;
    let (mut lo, mut hi) = (0, count);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let at = 4 + mid * SLOT_ENTRY_SIZE;
        match page[at..at + SLOT_ID_SIZE].cmp(&id[..]) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let length = u32_at(page, at + SLOT_ID_SIZE + 4);
                let start = sealed_at as u64 + u64::from(u32_at(page, at + SLOT_ID_SIZE));
                let end = start + u64::from(length & !ONLINE_SLOT);
                if end > page.len() as u64 {
                    return Err(bad("Key slot points outside its page"));
                }
                return Ok(Some((&page[start as usize..end as usize], length & ONLINE_SLOT != 0)));
            }
        }
    }
    Ok(None)
}

/// What a key's slot holds (spec 7.6.4): the file's secrets that the key was given.
pub(crate) struct Bundle {
    /// `H`: opens the header and the lists every key holder reads.
    pub header: Secret,
    /// `O`, in the owner's slot only: every other secret is derived from it.
    pub owner: Option<Secret>,
    /// An access key's partitions, by id (base64url), each with its secret `P(id)`.
    pub partitions: Vec<(String, Secret)>,
    /// An access key's column groups, by name, each with its secret `C(g)`.
    pub columns: Vec<(String, Secret)>,
    /// An access key's file groups, by id, each with its secret `F(id)` (spec 6.8).
    pub files: Vec<(String, Secret)>,
    /// The masked columns the key was granted, with their locks (spec 7.6.8).
    pub masks: crate::locks::Masks,
    /// When the key expires, in milliseconds since 1970 (spec 7.7).
    pub expires: Option<i64>,
    /// An access key's submission key (spec 7.8): the key of the change files it sends back. Files written before
    /// submission keys have none; a value that is not 32 bytes is taken as none.
    pub submission: Option<Secret>,
    /// An access key's limit on what it sends back (spec 7.9.1), as the slot holds it: read when it is used.
    pub edit: Option<Json>,
    /// The names of an access key's partitions, in the slot's order: what the key is told it opens. No secret.
    pub partition_names: Vec<String>,
}

fn secret_of(value: &Json) -> Result<Secret> {
    let bytes: [u8; KEY_SIZE] = value
        .as_str()
        .and_then(base64)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| bad("A key slot holds a secret that is not 32 bytes"))?;
    Ok(Secret::new(bytes))
}

fn secrets_of(bundle: &Json, name: &str) -> Result<Vec<(String, Secret)>> {
    let Some(members) = bundle.get(name) else { return Ok(Vec::new()) };
    let members = members.as_object().ok_or_else(|| bad("A key slot is malformed"))?;
    members.iter().map(|(name, value)| Ok((name.clone(), secret_of(value)?))).collect()
}

/// Opens a sealed slot with the key it belongs to: AES-256-GCM under `HKDF(secret, salt, "JAZMIN/1/slot")`, with
/// the file's id and the slot's id as associated data. An online slot is sealed under the key and its `share`
/// together, `HKDF(secret || share, ...)` (spec 7.7): the share comes from an unlock token. Members the reader does
/// not know are ignored.
pub(crate) fn unseal(sealed: &[u8], secret: &Secret, share: Option<&Secret>, salt: &[u8; 32], file_id: &[u8; 16], id: &[u8; SLOT_ID_SIZE]) -> Result<Bundle> {
    let key = slot_key(secret, share, salt);
    let associated = [&file_id[..], &id[..]].concat();
    let refused = || match share {
        Some(_) => Error::Key("The unlock token is not valid for this key and file".into()),
        None => Error::Key("Decryption failed - wrong key, or the file was changed".into()),
    };
    let opened = crypto::open(&key, sealed, &associated).ok_or_else(refused)?;
    let malformed = || bad("A key slot is not valid JSON, or repeats a name in one object");
    let bundle = std::str::from_utf8(&opened).ok().and_then(Json::parse_unique).ok_or_else(malformed)?;
    let expires = match bundle.get("expires") {
        None => None,
        // Refused when it cannot be read: a key that expires must not open as one that does not.
        Some(when) => Some(
            when.as_str()
                .and_then(parse_datetime)
                .ok_or_else(|| bad("This key's expiry date is not valid"))?,
        ),
    };
    Ok(Bundle {
        header: secret_of(bundle.get("header").ok_or_else(|| bad("A key slot is malformed"))?)?,
        owner: bundle.get("owner").map(secret_of).transpose()?,
        partitions: secrets_of(&bundle, "partitions")?,
        columns: secrets_of(&bundle, "columns")?,
        files: secrets_of(&bundle, "files")?,
        masks: crate::locks::slot_masks(bundle.get("masks"))?,
        expires,
        submission: bundle.get("submission").and_then(|value| secret_of(value).ok()),
        edit: bundle.get("edit").cloned(),
        partition_names: bundle
            .get("partitionNames")
            .and_then(Json::as_object)
            .map(|names| names.iter().filter_map(|(_, name)| name.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
    })
}

/// Where the record of a key's last use is kept (spec 7.7, check 3): one small file for each file and key that
/// expires, in a folder of the user's own. A key that does not expire keeps none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AccessState {
    /// The folder the JavaScript and .NET libraries use, so that all three share the records:
    /// `%LOCALAPPDATA%\Jazmin\access-state` on Windows, `~/.jazmin/access-state` elsewhere.
    #[default]
    Default,
    /// A folder of your choice. It is made when the first record is written.
    Directory(PathBuf),
    /// No record: a clock set back after the key was last used is not noticed. For software that reads files
    /// only to check them, as the conformance suite does.
    Off,
}

impl AccessState {
    fn directory(&self) -> Result<Option<PathBuf>> {
        Ok(match self {
            AccessState::Off => None,
            AccessState::Directory(folder) => Some(folder.clone()),
            AccessState::Default => {
                let home = || std::env::home_dir().filter(|home| !home.as_os_str().is_empty());
                let local = std::env::var_os("LOCALAPPDATA").filter(|folder| !folder.is_empty()).map(PathBuf::from);
                let folder = if cfg!(windows) {
                    local.or_else(home).map(|base| base.join("Jazmin").join("access-state"))
                } else {
                    home().map(|base| base.join(".jazmin").join("access-state"))
                };
                Some(folder.ok_or_else(|| {
                    Error::Io(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "this user has no home folder for the record of this key's last use - give a folder for it",
                    ))
                })?)
            }
        })
    }
}

/// What names and seals the record of a key's last use of a file: `<file id hex>.<key id hex>.json`, and the key
/// of its MAC, `HKDF(access secret, salt = file id, "JAZMIN/1/last-seen")`.
pub(crate) struct LastSeen {
    name: String,
    key: Secret,
}

impl LastSeen {
    pub(crate) fn new(secret: &Secret, file_id: &[u8; 16], id: &[u8; SLOT_ID_SIZE]) -> LastSeen {
        LastSeen {
            name: format!("{}.{}.json", crate::files::hex(file_id), crate::files::hex(id)),
            key: Derivation::new(secret.bytes(), file_id).key(b"JAZMIN/1/last-seen"),
        }
    }

    fn mac(&self, when: i64) -> String {
        crate::files::hex(&crypto::hmac_sha256(&self.key, when.to_string().as_bytes()))
    }

    /// The record as it is kept: `{"lastSeen":<ms>,"mac":"<hex>"}`.
    fn record(&self, when: i64) -> String {
        format!("{{\"lastSeen\":{when},\"mac\":\"{}\"}}", self.mac(when))
    }

    /// The time in a record, when its MAC is this key's for that time.
    fn read(&self, text: &str) -> Option<i64> {
        let record = Json::parse(text)?;
        let Json::Number(when) = record.get("lastSeen")? else { return None };
        let when = when.parse::<i64>().ok()?;
        let mac = record.get("mac")?.as_str()?;
        crypto::same(mac.as_bytes(), self.mac(when).as_bytes()).then_some(when)
    }

    /// Spec 7.7, check 3: refuses when the clock is more than five minutes behind the last time this key opened
    /// this file here, or when the record was changed; then writes the time down if it is later.
    pub(crate) fn check(&self, state: &AccessState, now: i64) -> Result<()> {
        let Some(folder) = state.directory()? else { return Ok(()) };
        let path = folder.join(&self.name);
        let last = match std::fs::read_to_string(&path) {
            Ok(text) => self
                .read(&text)
                .ok_or_else(|| Error::AccessExpired("The access record for this file was modified - access refused".into()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            // A record that is not text is a changed record.
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                return Err(Error::AccessExpired("The access record for this file was modified - access refused".into()));
            }
            Err(error) => return Err(Error::Io(error)),
        };
        if now < last.saturating_sub(CLOCK_TOLERANCE_MS) {
            return Err(Error::AccessExpired(format!(
                "Clock rollback detected: the system clock ({}) is earlier than this key's last access ({})",
                crate::value::datetime_text(now),
                crate::value::datetime_text(last)
            )));
        }
        if now > last {
            write_record(&folder, &path, &self.record(now))?;
        }
        Ok(())
    }
}

/// Written beside the record and then renamed over it, so that a record is never half written.
fn write_record(folder: &Path, path: &Path, text: &str) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        Error::Io(error)
    })
}

/// Refuses a key that expires when its time has passed, or when the clock is more than five minutes behind the
/// time the file was written (spec 7.7, checks 1 and 2).
pub(crate) fn check_expiry(expires: i64, written: i64, now: i64) -> Result<()> {
    if now > expires {
        return Err(Error::AccessExpired(format!(
            "Access for this key expired at {}",
            crate::value::datetime_text(expires)
        )));
    }
    if now < written.saturating_sub(CLOCK_TOLERANCE_MS) {
        return Err(Error::AccessExpired(format!(
            "The system clock ({}) is earlier than when this file was written ({}) - check the clock",
            crate::value::datetime_text(now),
            crate::value::datetime_text(written)
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test vector of spec 7.7 for the record of a key's last use.
    #[test]
    fn the_record_of_a_last_use_is_the_one_in_the_spec() {
        let secret: [u8; 32] = std::array::from_fn(|i| i as u8);
        let file_id: [u8; 16] = std::array::from_fn(|i| i as u8);
        let last_seen = LastSeen::new(&Secret::new(secret), &file_id, &[0xa0, 1, 2, 3, 4, 5, 6, 0xff]);
        assert_eq!(last_seen.name, "000102030405060708090a0b0c0d0e0f.a0010203040506ff.json");
        assert_eq!(
            crate::files::hex(last_seen.key.bytes()),
            "9285b4328a6d948d6e103c9710f9baa78a7e92501556a820daf347273e78224b"
        );
        let record = r#"{"lastSeen":1700000000000,"mac":"4b4888f5f036acce8f1b3b2e521f627eb0eca08407ff280a51d2fff5fbe544e9"}"#;
        assert_eq!(last_seen.record(1_700_000_000_000), record);
        assert_eq!(last_seen.read(record), Some(1_700_000_000_000));
        // Read as the reference libraries write it, with or without spaces; and not when a digit is changed.
        assert_eq!(last_seen.read(&record.replace(",", ", ")), Some(1_700_000_000_000));
        assert_eq!(last_seen.read(&record.replace("1700000000000", "1700000000001")), None);
        assert_eq!(last_seen.read(&record.replace("4b48", "4B48")), None);
    }

    /// The test vector of spec 7.8.
    #[test]
    fn the_submission_key_is_the_one_in_the_spec() {
        let owner: [u8; 32] = std::array::from_fn(|i| i as u8);
        let key = submission_key(&Secret::new(owner), &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(
            crate::files::hex(key.bytes()),
            "457ac056dd344efb467cdc8a574b1469c328daafd2f09fe14782cd2818ecf29e"
        );
        assert_ne!(submission_key(&Secret::new(owner), &[0, 1, 2, 3, 4, 5, 6, 8]).bytes(), key.bytes());
    }

    fn secret(n: u32) -> Secret {
        let mut bytes = [0u8; KEY_SIZE];
        bytes[..4].copy_from_slice(&n.to_le_bytes());
        bytes[31] = 0x5a;
        Secret::new(bytes)
    }

    /// Key slots as they are written (spec 7.6.4), read as a reader reads them: each key finds its page in the
    /// list and its slot in the page, and opens it; no key opens another's, and none opens its own in another file.
    #[test]
    fn each_key_opens_the_slot_that_was_sealed_for_it() {
        let (salt, file_id) = ([9u8; 32], [3u8; 16]);
        let (h, o) = (secret(1_000_000), secret(2_000_000));
        let expires = |n: u32| (n % 3 == 1).then_some(4_000_000_000_000 + i64::from(n % 10));
        let share = |n: u32| (n % 5 == 3).then(|| secret(n * 10 + 6));
        for (count, page_bytes) in [
            (1usize, KEY_SLOT_PAGE_BYTES),
            (2, 300),
            (40, 300),
            (40, 1000),
            (500, KEY_SLOT_PAGE_BYTES),
            (3, 1),
        ] {
            let mut slots = vec![seal_slot(&secret(0), None, &salt, &file_id, owner_bundle(&h, &o)).unwrap()];
            for n in 1..count as u32 {
                // Key `n` is given `n % 4` partitions and one or two column groups.
                let ids: Vec<String> = (0..n % 4).map(|p| format!("id{p}-of-{n}")).collect();
                let names: Vec<String> = (0..n % 4).map(|p| format!("name \"{p}\"\n")).collect();
                let secrets: Vec<Secret> = (0..n % 4).map(|p| secret(n * 10 + p)).collect();
                let partitions: Vec<(&str, &str, &Secret)> = (0..(n % 4) as usize).map(|p| (ids[p].as_str(), names[p].as_str(), &secrets[p])).collect();
                let mut columns = vec![("*", secret(n * 10 + 7))];
                if n % 2 == 0 {
                    columns.push(("pii", secret(n * 10 + 8)));
                }
                // Every third key expires, and every fifth is an online key, sealed with a share as well.
                // Every seventh sees two file groups (spec 6.8); a key that sees none has no member for them.
                let files = if n % 7 == 2 {
                    vec![("group-a", secret(n * 10 + 4)), ("group \"b\"", secret(n * 10 + 3))]
                } else {
                    Vec::new()
                };
                // Every eleventh has a masked column group (spec 7.6.8).
                let masks = (n % 11 == 4).then_some("{\"locks\":{\"a\":{\"kind\":\"password\",\"salt\":\"AA==\",\"iterations\":1000}},\"groups\":{}}");
                let bundle = access_bundle(
                    &h,
                    &partitions,
                    &columns,
                    &secret(n * 10 + 9),
                    &files,
                    masks,
                    expires(n),
                    share(n).is_some(),
                    None,
                );
                assert!(Json::parse_unique(&bundle).is_some(), "{bundle}");
                assert_eq!(bundle.contains("\"masks\":{\"locks\""), n % 11 == 4, "{bundle}");
                assert_eq!(bundle.contains("\"files\":"), n % 7 == 2, "{bundle}");
                assert_eq!(bundle.contains("\"expires\":\"2096-10-02T07:06:40.0"), n % 3 == 1, "{bundle}");
                assert_eq!(bundle.ends_with(",\"online\":true}"), n % 5 == 3, "{bundle}");
                slots.push(seal_slot(&secret(n), share(n).as_ref(), &salt, &file_id, bundle).unwrap());
            }
            assert_eq!(slots[0].id, slot_id(&secret(0)));
            let pages = paged_slots(slots, page_bytes).unwrap();
            // Pages in the order of their first ids; none longer than asked, unless it holds one slot.
            assert!(pages.windows(2).all(|pair| pair[0].0 < pair[1].0));
            let mut held = 0;
            for (first, raw) in &pages {
                let slots = u32_at(raw, 0) as usize;
                assert!(
                    slots >= 1 && (raw.len() <= page_bytes || slots == 1),
                    "{count} {page_bytes}: {} bytes",
                    raw.len()
                );
                assert_eq!(raw[4..12], first[..]);
                let ids: Vec<&[u8]> = (0..slots).map(|n| &raw[4 + n * SLOT_ENTRY_SIZE..12 + n * SLOT_ENTRY_SIZE]).collect();
                assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
                held += slots;
            }
            assert_eq!(held, count);
            assert_eq!(
                pages.len() > 1,
                count > 1 && (page_bytes < KEY_SLOT_PAGE_BYTES || count == 500),
                "{count} {page_bytes}"
            );
            let refs: Vec<([u8; 8], SectionRef)> = pages
                .iter()
                .enumerate()
                .map(|(n, (first, raw))| {
                    let digest = Some(crypto::sha256(&[raw]));
                    let page = SectionRef {
                        offset: 100 * n as u64,
                        length: raw.len() as u32,
                        digest,
                    };
                    (*first, page)
                })
                .collect();
            let list = key_slot_list(&refs);
            assert_eq!(key_slot_pages(&list).unwrap(), refs.iter().map(|(_, page)| *page).collect::<Vec<_>>());
            for n in 0..count as u32 {
                let key = secret(n);
                let id = slot_id(&key);
                let (at, page) = key_slot_page(&list, &id).unwrap().unwrap();
                assert_eq!(page, refs[at].1);
                let (sealed, online) = key_slot(&pages[at].1, &id).unwrap().unwrap();
                let share = if n == 0 { None } else { share(n) };
                let share = share.as_ref();
                assert_eq!(online, share.is_some(), "{n}");
                let bundle = unseal(sealed, &key, share, &salt, &file_id, &id).unwrap();
                assert_eq!(bundle.header.bytes(), h.bytes());
                let files: Vec<(&str, &[u8])> = bundle.files.iter().map(|(id, secret)| (id.as_str(), secret.bytes())).collect();
                if n % 7 == 2 {
                    assert_eq!(
                        files,
                        [("group-a", secret(n * 10 + 4).bytes()), ("group \"b\"", secret(n * 10 + 3).bytes())],
                        "{n}"
                    );
                } else {
                    assert!(files.is_empty(), "{n}");
                }
                assert_eq!(bundle.expires, if n == 0 { None } else { expires(n) }, "{n}");
                // An online slot is not opened by the key alone, nor with another share; nor is another with one.
                let another = secret(n * 10 + 5);
                assert!(matches!(unseal(sealed, &key, Some(&another), &salt, &file_id, &id), Err(Error::Key(_))));
                if online {
                    assert!(matches!(unseal(sealed, &key, None, &salt, &file_id, &id), Err(Error::Key(_))));
                }
                if n == 0 {
                    assert_eq!(bundle.owner.unwrap().bytes(), o.bytes());
                    assert!(bundle.partitions.is_empty() && bundle.columns.is_empty());
                } else {
                    assert!(bundle.owner.is_none());
                    let partitions: Vec<(String, Vec<u8>)> = bundle.partitions.iter().map(|(id, secret)| (id.clone(), secret.bytes().to_vec())).collect();
                    let expected: Vec<(String, Vec<u8>)> = (0..n % 4).map(|p| (format!("id{p}-of-{n}"), secret(n * 10 + p).bytes().to_vec())).collect();
                    assert_eq!(partitions, expected);
                    assert_eq!(bundle.columns.len(), if n % 2 == 0 { 2 } else { 1 });
                    assert_eq!(bundle.columns[0].1.bytes(), secret(n * 10 + 7).bytes());
                }
                // Not with another key, another file's id or salt, or as another slot.
                let other = secret(n + 1);
                assert!(matches!(unseal(sealed, &other, share, &salt, &file_id, &id), Err(Error::Key(_))));
                assert!(matches!(unseal(sealed, &key, share, &salt, &[4; 16], &id), Err(Error::Key(_))));
                assert!(matches!(unseal(sealed, &key, share, &[8; 32], &file_id, &id), Err(Error::Key(_))));
                assert!(matches!(unseal(sealed, &key, share, &salt, &file_id, &slot_id(&other)), Err(Error::Key(_))));
            }
            // A key that was given no slot finds none.
            let stranger = slot_id(&secret(count as u32 + 5));
            let found = key_slot_page(&list, &stranger)
                .unwrap()
                .and_then(|(at, _)| key_slot(&pages[at].1, &stranger).unwrap());
            assert!(found.is_none());
        }
        // The same key twice is one slot id twice: refused.
        let twice = (0..2)
            .map(|_| seal_slot(&secret(1), None, &salt, &file_id, owner_bundle(&h, &o)).unwrap())
            .collect();
        assert!(matches!(paged_slots(twice, 300), Err(Error::Validation(_))));
        assert!(paged_slots(Vec::new(), 300).unwrap().is_empty());
    }

    /// The owner's signature as it is written, checked as a reader checks it (spec 7.6.6, steps 1 and 2).
    #[test]
    fn what_the_owner_signs_is_accepted_for_its_keys_only() {
        let owner = secret(77);
        let file_id = [5u8; 16];
        let message = signed_message_of(&file_id, &[1; 32], &[2; 32]);
        assert_eq!(message.len(), 18 + 16 + 64);
        assert_eq!(
            message,
            signed_message(&file_id, b"list", b"header")
                .iter()
                .copied()
                .take(34)
                .chain([1; 32])
                .chain([2; 32])
                .collect::<Vec<u8>>()
        );
        assert_eq!(signed_message(&file_id, b"list", b"header")[34..66], crypto::sha256(&[b"list"]));
        assert_eq!(signed_message(&file_id, b"list", b"header")[66..], crypto::sha256(&[b"header"]));
        let raw = signature(&owner, &message).unwrap();
        assert_eq!(raw.len(), PUBLIC_KEY_SIZE + SIGNATURE_SIZE);
        let public = check_signature(&raw, &message, &AnyKey::Master(secret(77))).unwrap();
        // An access key of this owner carries the fingerprint of that public key.
        let fingerprint: [u8; 8] = crypto::sha256(&[&public])[..8].try_into().unwrap();
        assert_eq!(fingerprint, crate::keys::owner_fingerprint(&owner).unwrap());
        let access = |owner: [u8; 8]| AnyKey::Access { secret: secret(5), owner };
        assert!(check_signature(&raw, &message, &access(fingerprint)).is_ok());
        let mut foreign = fingerprint;
        foreign[7] ^= 1;
        assert!(matches!(check_signature(&raw, &message, &access(foreign)), Err(Error::Key(_))));
        assert!(matches!(check_signature(&raw, &message, &AnyKey::Master(secret(78))), Err(Error::Key(_))));
        // Another file's id, another key-slot list or another header: not what was signed.
        for other in [
            signed_message_of(&[6; 16], &[1; 32], &[2; 32]),
            signed_message_of(&file_id, &[3; 32], &[2; 32]),
            signed_message_of(&file_id, &[1; 32], &[3; 32]),
            signed_message_of(&file_id, &[2; 32], &[1; 32]),
        ] {
            assert!(matches!(check_signature(&raw, &other, &AnyKey::Master(secret(77))), Err(Error::Format(_))));
        }
    }

    fn list(firsts: &[u8]) -> Vec<u8> {
        let mut out = (firsts.len() as u32).to_le_bytes().to_vec();
        for (n, first) in firsts.iter().enumerate() {
            out.extend([*first; SLOT_ID_SIZE]);
            out.extend((1000 * (n as u64 + 1)).to_le_bytes());
            out.extend((50 + n as u32).to_le_bytes());
            out.extend([n as u8; 32]);
        }
        out
    }

    #[test]
    fn the_page_that_can_hold_a_slot() {
        let pages = list(&[0x10, 0x40, 0x90]);
        let find = |id: u8| key_slot_page(&pages, &[id; SLOT_ID_SIZE]).unwrap().map(|(n, r)| (n, r.offset, r.length));
        assert_eq!(find(0x05), None); // below the first page
        assert_eq!(find(0x10), Some((0, 1000, 50)));
        assert_eq!(find(0x3f), Some((0, 1000, 50)));
        assert_eq!(find(0x40), Some((1, 2000, 51)));
        assert_eq!(find(0xff), Some((2, 3000, 52)));
        assert_eq!(key_slot_page(&pages, &[0x40; 8]).unwrap().unwrap().1.digest, Some([1; 32]));
        assert_eq!(key_slot_pages(&pages).unwrap().len(), 3);
        assert_eq!(key_slot_page(&list(&[]), &[1; 8]).unwrap(), None);
        // Cut short at any byte, or with a byte too many.
        for cut in 0..pages.len() {
            assert!(key_slot_page(&pages[..cut], &[0x40; 8]).is_err(), "{cut}");
        }
        assert!(key_slot_pages(&[&pages[..], &[0]].concat()).is_err());
    }

    fn page(slots: &[(u8, &[u8], bool)]) -> Vec<u8> {
        let mut out = (slots.len() as u32).to_le_bytes().to_vec();
        let mut offset = 0u32;
        for (id, sealed, online) in slots {
            out.extend([*id; SLOT_ID_SIZE]);
            out.extend(offset.to_le_bytes());
            out.extend((sealed.len() as u32 | if *online { ONLINE_SLOT } else { 0 }).to_le_bytes());
            offset += sealed.len() as u32;
        }
        for (_, sealed, _) in slots {
            out.extend(*sealed);
        }
        out
    }

    #[test]
    fn a_slot_of_a_page() {
        let slots = page(&[(0x10, b"first", false), (0x20, b"second!", true), (0x30, b"", false)]);
        let find = |id: u8| key_slot(&slots, &[id; SLOT_ID_SIZE]).unwrap();
        assert_eq!(find(0x10), Some((&b"first"[..], false)));
        assert_eq!(find(0x20), Some((&b"second!"[..], true)));
        assert_eq!(find(0x30), Some((&b""[..], false)));
        assert_eq!(find(0x15), None);
        assert_eq!(find(0x05), None);
        assert_eq!(find(0x99), None);
        // A slot that points past the end of its page, and a table longer than the page.
        assert!(key_slot(&slots[..slots.len() - 1], &[0x20; 8]).is_err());
        assert!(key_slot(&slots[..20], &[0x10; 8]).is_err());
        assert!(key_slot(&[], &[0x10; 8]).is_err());
    }

    /// A fixture's signature section and what it signs, taken from the file by its trailer (spec 4.2).
    fn signed_fixture(name: &str) -> (Vec<u8>, Vec<u8>) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name);
        let file = std::fs::read(path).unwrap();
        let trailer = &file[file.len() - 44..];
        let section = |at: usize| {
            let (offset, length) = (u64_at(trailer, at) as usize, u32_at(trailer, at + 8) as usize);
            &file[offset..offset + length]
        };
        let mut file_id = [0u8; 16];
        file_id.copy_from_slice(&file[8..24]);
        (section(24)[16..].to_vec(), signed_message(&file_id, section(12), section(0)))
    }

    fn test_key(name: &str) -> AnyKey {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/keys.json");
        let keys = Json::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        crate::keys::parse_any_key(keys.get(name).and_then(Json::as_str).unwrap()).unwrap()
    }

    /// Spec 7.6.6, steps 1 and 2: a file is accepted only when the key that signed it is the owner's of the key it
    /// is opened with, and the signature is right. Without the first, a key holder could write a file of their
    /// own, sign it with a key of their own, and have the owner read it as the owner's.
    #[test]
    fn the_file_is_signed_by_the_owner_of_the_key() {
        for file in ["js-access.jzm", "dotnet-access.jzm"] {
            let (signature, message) = signed_fixture(file);
            for name in ["key", "bob", "sally", "carol", "erin"] {
                assert!(check_signature(&signature, &message, &test_key(name)).is_ok(), "{file} {name}");
            }
            // Another owner key, and an access key issued by another owner: not this file's.
            let other = AnyKey::Master(Secret::new([7; 32]));
            assert!(matches!(check_signature(&signature, &message, &other), Err(Error::Key(_))), "{file}");
            let AnyKey::Access { secret, mut owner } = test_key("bob") else {
                panic!("an access key")
            };
            owner[0] ^= 1;
            let foreign = AnyKey::Access { secret, owner };
            assert!(matches!(check_signature(&signature, &message, &foreign), Err(Error::Key(_))), "{file}");
            // The right owner, and a message or a signature that was changed.
            let mut changed = message.clone();
            *changed.last_mut().unwrap() ^= 1;
            assert!(
                matches!(check_signature(&signature, &changed, &test_key("key")), Err(Error::Format(_))),
                "{file}"
            );
            let mut changed = signature.clone();
            *changed.last_mut().unwrap() ^= 1;
            assert!(matches!(check_signature(&changed, &message, &test_key("bob")), Err(Error::Format(_))), "{file}");
            assert!(
                matches!(check_signature(&signature[1..], &message, &test_key("key")), Err(Error::Format(_))),
                "{file}"
            );
            // A file signed with another key, however well: the base point of P-256 is a public key too.
            let mut forged = signature.clone();
            forged[..PUBLIC_KEY_SIZE].copy_from_slice(&[
                0x04, 0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4, 0x40, 0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33,
                0xa0, 0xf4, 0xa1, 0x39, 0x45, 0xd8, 0x98, 0xc2, 0x96, 0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a, 0x7c, 0x0f, 0x9e,
                0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6, 0x40, 0x68, 0x37, 0xbf, 0x51, 0xf5,
            ]);
            for name in ["key", "bob"] {
                assert!(
                    matches!(check_signature(&forged, &message, &test_key(name)), Err(Error::Key(_))),
                    "{file} {name}"
                );
            }
            // The check `verify()` makes again, by the key the file was opened with.
            assert!(check_signed_by(&signature, &message, &signature[..PUBLIC_KEY_SIZE]).is_ok());
            assert!(check_signed_by(&forged, &message, &signature[..PUBLIC_KEY_SIZE]).is_err());
        }
    }

    #[test]
    fn a_key_that_expires() {
        let (written, expires) = (1_000_000_000_000, 2_000_000_000_000);
        assert!(check_expiry(expires, written, 1_500_000_000_000).is_ok());
        assert!(check_expiry(expires, written, expires).is_ok());
        assert!(matches!(check_expiry(expires, written, expires + 1), Err(Error::AccessExpired(_))));
        // The clock may be five minutes behind the time of writing, and no more.
        assert!(check_expiry(expires, written, written - CLOCK_TOLERANCE_MS).is_ok());
        assert!(matches!(
            check_expiry(expires, written, written - CLOCK_TOLERANCE_MS - 1),
            Err(Error::AccessExpired(_))
        ));
    }
}
