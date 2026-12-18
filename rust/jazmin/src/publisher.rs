//! Publisher signatures (spec 6.9): verifying the block before the header (6.9.1), its signatures, certificates,
//! timestamps and log receipts, the revocation status, and the signed facts (6.9.8). Reads only the parts of the file it
//! needs: the trailer, the block, the header and signature sections, and bytes `[0, B)` through a hash, 1 MiB at a time.
//!
//! The same steps, in the same order and with the same results, as the JavaScript library's `publisher.js` and the
//! .NET library's `Publisher.cs`; the conformance suite's level `signed` is the proof. Certificates are read with the
//! strict DER reader of `der.rs`; every signature is checked by `crypto.rs`.
//!
//! A change to this file needs a second reviewer, as `crypto.rs` does (docs/CONTRIBUTING.md).

use std::cell::RefCell;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::access;
use crate::bytes::{crc32, u16_at, u32_at, u64_at};
use crate::crypto::{self, Curve, Derivation, Hash, Secret};
use crate::der::{self, Der, DerError, Element, Reader};
use crate::error::{bad, Error, Result};
use crate::json::Json;
use crate::keys::{self, AnyKey};
use crate::proto::{read_message, Field};
use crate::section::{decode_section, Seal};
use crate::source::{FileSource, Source};

const PREAMBLE_SIZE: u64 = 64;
const TRAILER_SIZE: u64 = 44;
const MAGIC: &[u8; 4] = b"JZM1";
const FOOTER_SIZE: u64 = 16;
const BLOCK_MAGIC: &[u8; 4] = b"JZPS";
const CHUNK: u64 = 1 << 20;
const FLAG_ENCRYPTED: u16 = 1;
const FLAG_PASSWORD: u16 = 2;
const FLAG_ACCESS: u16 = 4;
/// The password iterations a reader accepts (spec 7.2).
const KDF_ITERATIONS: std::ops::RangeInclusive<u32> = 1000..=10_000_000;
const FILE_LABEL: &[u8] = b"JAZMIN/1/publisher-file";
const SIGNED_LABEL: &[u8] = b"JAZMIN/1/publisher";
const LOG_LABEL: &[u8] = b"JAZMIN/1/log";
const FACTS_AAD: &[u8] = b"publisher/facts";
const STATUSES: [&str; 4] = ["valid", "revoked", "withdrawn", "superseded"];
/// The largest time a result gives, either side of 1970: what a JavaScript `Date` holds.
const MAX_TIME: i64 = 8_640_000_000_000_000;

// Object identifiers, as their DER contents.
const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01]; // 1.2.840.10045.2.1
const P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]; // 1.2.840.10045.3.1.7
const P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22]; // 1.3.132.0.34
const ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02]; // 1.2.840.10045.4.3.2
const ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03]; // 1.2.840.10045.4.3.3
const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01]; // 2.16.840.1.101.3.4.2.1
const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13]; // 2.5.29.19
const KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f]; // 2.5.29.15
const EXT_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x25]; // 2.5.29.37
const POLICIES: &[u8] = &[0x55, 0x1d, 0x20]; // 2.5.29.32
const SUBJECT_KEY_ID: &[u8] = &[0x55, 0x1d, 0x0e]; // 2.5.29.14
const AUTHORITY_KEY_ID: &[u8] = &[0x55, 0x1d, 0x23]; // 2.5.29.35
const SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1d, 0x11]; // 2.5.29.17
const TIME_STAMPING: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x08]; // 1.3.6.1.5.5.7.3.8
const SIGNED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02]; // 1.2.840.113549.1.7.2
const TST_INFO: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x10, 0x01, 0x04]; // 1.2.840.113549.1.9.16.1.4
const CONTENT_TYPE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x03]; // 1.2.840.113549.1.9.3
const MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x04]; // 1.2.840.113549.1.9.4
const SIGNING_CERTIFICATE_V2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x10, 0x02, 0x2f]; // 1.2.840.113549.1.9.16.2.47
const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03]; // 2.5.4.3
const COUNTRY: &[u8] = &[0x55, 0x04, 0x06]; // 2.5.4.6
const ORGANIZATION: &[u8] = &[0x55, 0x04, 0x0a]; // 2.5.4.10
const ORGANIZATION_IDENTIFIER: &[u8] = &[0x55, 0x04, 0x61]; // 2.5.4.97

/// What a reader concludes about a file's publisher (spec 6.9.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublisherStatus {
    /// Signed by a publisher whose certificate chains to a trusted root, with every check passed.
    Certified,
    /// Certified, and its publisher has since withdrawn the document.
    Withdrawn,
    /// Certified, and replaced by a newer document.
    Superseded,
    /// Signed by a key that doesn't chain to a trusted root: who signed it isn't verified.
    Signed,
    /// No publisher signature: `none` in the spec.
    Unsigned,
    /// A signature, chain, timestamp, log receipt or the facts did not verify, or the certificate was revoked.
    Invalid,
    /// The file was changed after it was signed.
    Changed,
    /// Not a valid file, so not verified.
    NotVerified,
}

impl PublisherStatus {
    /// The status as the spec and the other libraries name it: `certified`, `withdrawn`, `superseded`, `signed`,
    /// `none`, `invalid`, `changed` or `not-verified`.
    pub fn name(self) -> &'static str {
        match self {
            PublisherStatus::Certified => "certified",
            PublisherStatus::Withdrawn => "withdrawn",
            PublisherStatus::Superseded => "superseded",
            PublisherStatus::Signed => "signed",
            PublisherStatus::Unsigned => "none",
            PublisherStatus::Invalid => "invalid",
            PublisherStatus::Changed => "changed",
            PublisherStatus::NotVerified => "not-verified",
        }
    }
}

/// Who signed: from a certified chain's certificate only (spec 6.9.4). Each is `None` when the certificate doesn't
/// say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PublisherIdentity {
    pub name: Option<String>,
    pub organization: Option<String>,
    /// The organization's registration (organizationIdentifier).
    pub registration: Option<String>,
    pub country: Option<String>,
    /// The publisher's domain (the certificate's first DNS name).
    pub domain: Option<String>,
    /// `company` or `individual`.
    pub kind: Option<String>,
}

/// The status answer stored in the block (spec 6.9.5): what it says, and from when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredStatus {
    /// `valid`, `revoked`, `withdrawn` or `superseded`.
    pub status: String,
    /// Milliseconds since 1970; `None` for `valid`.
    pub from: Option<i64>,
}

/// The result of [`verify_publisher`] (spec 6.9.8). Only a certified result (`Certified`, `Withdrawn`,
/// `Superseded`) gives who signed, the code, the facts and the times; every other result gives them as `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublisherResult {
    pub status: PublisherStatus,
    /// Why a result is `Invalid`, `Changed` or `NotVerified`: `block`, `coverage`, `digest`, `algorithms`,
    /// `signature`, `chain`, `timestamp`, `log`, `revoked`, `facts` or `not-a-valid-file`.
    pub reason: Option<&'static str>,
    pub publisher: PublisherIdentity,
    /// The document code (spec 6.9.3).
    pub code: Option<String>,
    /// The kind of document, such as `payslip`.
    pub document_kind: Option<String>,
    pub credential: Option<String>,
    /// When the publisher says it signed, in milliseconds since 1970.
    pub signed_at: Option<i64>,
    /// The time its timestamp proves, in milliseconds since 1970.
    pub timestamp: Option<i64>,
    pub cosigners: Vec<PublisherIdentity>,
    /// The signed facts, in the order of the file. `None` without them, or when the file is encrypted and no key or
    /// password that reads its header was given.
    pub facts: Option<Vec<(String, String)>>,
    /// Whether the facts need the file's key or password: the file is encrypted.
    pub facts_need_key: bool,
    pub status_answer: Option<StoredStatus>,
    /// The time of the newest revocation statement used, in milliseconds since 1970.
    pub checked_at: Option<i64>,
}

/// An online status answer an app fetched for its own nonce (spec 6.9.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusAnswer {
    /// The answer, a compact JWS.
    pub answer: String,
    /// The nonce the app sent with its question (base64url, at least 16 bytes).
    pub nonce: String,
}

/// What [`verify_publisher`] is given besides the file. Each is optional.
#[derive(Clone, Default)]
pub struct PublisherOptions {
    /// The file's key (`jzk1-...`), or an access key (`jza1-...`) of a shared file: it only reads the facts of an
    /// encrypted file. A key that doesn't open the file leaves the facts unread, and is no error.
    pub key: Option<String>,
    /// The file's password: it only reads the facts.
    pub password: Option<String>,
    /// A revocation list the app holds, a compact JWS.
    pub revocation_list: Option<String>,
    pub status_answer: Option<StatusAnswer>,
}

impl std::fmt::Debug for PublisherOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PublisherOptions")
            .field("key", &self.key.as_ref().map(|_| ".."))
            .field("password", &self.password.as_ref().map(|_| ".."))
            .field("revocation_list", &self.revocation_list)
            .field("status_answer", &self.status_answer)
            .finish()
    }
}

/// Verifies a file's publisher signature (spec 6.9.8), trusting only the built-in roots. There are none yet: they are
/// added when SmithSoft's certification service launches, so until then a signed file is `Signed`, never
/// `Certified`. An error only for a key whose text is not a key, and when the file can't be read.
pub fn verify_publisher(path: impl AsRef<Path>, options: &PublisherOptions) -> Result<PublisherResult> {
    let source = FileSource::new(std::fs::File::open(path)?)?;
    verify_publisher_source(&source, options)
}

/// [`verify_publisher`] of bytes from any [`Source`].
pub fn verify_publisher_source(source: &dyn Source, options: &PublisherOptions) -> Result<PublisherResult> {
    verify(source, options, &[], None, crate::reader::now_ms())
}

/// For this repository's tests only, which use the test PKI of `spec/fixtures/publisher`: [`verify_publisher_source`]
/// trusting `roots` (DER certificates), with the identifiers under `arc` (such as `2.999.1`), at `at` (milliseconds
/// since 1970). An app that passes roots of its own makes its own trust decision, which this library can't vouch for.
#[doc(hidden)]
pub fn verify_publisher_trusting(source: &dyn Source, options: &PublisherOptions, roots: &[Vec<u8>], arc: &str, at: i64) -> Result<PublisherResult> {
    verify(source, options, roots, Some(arc), at)
}

/// The identifiers under the certifier's arc (spec 6.9.4).
struct Ids {
    policy: Vec<u8>,
    signing: Vec<u8>,
    status: Vec<u8>,
    kind: Vec<u8>,
    log: Vec<u8>,
}

/// An object identifier in dotted form as its DER contents; `None` when it isn't one.
fn oid_of(dotted: &str) -> Option<Vec<u8>> {
    let arcs: Vec<u64> = dotted
        .split('.')
        .map(|a| der::digits(a.as_bytes()).and_then(|n| u64::try_from(n).ok()))
        .collect::<Option<_>>()?;
    if arcs.len() < 2 || arcs[0] > 2 || (arcs[0] < 2 && arcs[1] >= 40) {
        return None;
    }
    let mut out = Vec::new();
    for arc in std::iter::once(arcs[0] * 40 + arcs[1]).chain(arcs[2..].iter().copied()) {
        let mut groups = vec![(arc & 0x7f) as u8];
        let mut rest = arc >> 7;
        while rest > 0 {
            groups.push((rest & 0x7f) as u8 | 0x80);
            rest >>= 7;
        }
        out.extend(groups.iter().rev());
    }
    Some(out)
}

struct Context {
    ids: Option<Ids>,
    roots: Vec<Rc<Certificate>>,
    /// The time of verifying, in milliseconds since 1970.
    at: i64,
    /// Whether one certificate issued another, by their ids: each signature is checked once.
    issued: RefCell<HashMap<(u64, u64), bool>>,
}

/// What the caller gave, checked.
struct Given<'a> {
    key: Option<AnyKey>,
    password: Option<&'a str>,
    revocation_list: Option<&'a str>,
    status_answer: Option<(&'a str, &'a str)>,
}

fn verify(src: &dyn Source, options: &PublisherOptions, roots: &[Vec<u8>], arc: Option<&str>, at: i64) -> Result<PublisherResult> {
    // A key's text is checked first: a key that is not a key is the caller's mistake, whatever the file.
    let key = options.key.as_deref().map(keys::parse_any_key).transpose()?;
    let ids = arc.and_then(|arc| {
        let id = |n: u8| oid_of(&format!("{arc}.{n}"));
        Some(Ids {
            policy: id(1)?,
            signing: id(2)?,
            status: id(3)?,
            kind: id(5)?,
            log: id(6)?,
        })
    });
    let roots = roots
        .iter()
        .map(|root| certificate(root).map(Rc::new))
        .collect::<Der<Vec<_>>>()
        .map_err(|_| Error::Validation("A trusted root is not a valid certificate".into()))?;
    let ctx = Context {
        ids,
        roots,
        at,
        issued: RefCell::new(HashMap::new()),
    };
    let given = Given {
        key,
        password: options.password.as_deref(),
        revocation_list: options.revocation_list.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        status_answer: options.status_answer.as_ref().map(|s| (s.answer.trim(), s.nonce.as_str())),
    };
    verify_from(src, &given, &ctx)
}

/// Certificates, in order: a signature's chain, or the pool of every certificate the block holds.
type Chained = Vec<Rc<Certificate>>;

fn empty(status: PublisherStatus, reason: Option<&'static str>) -> PublisherResult {
    PublisherResult {
        status,
        reason,
        publisher: PublisherIdentity::default(),
        code: None,
        document_kind: None,
        credential: None,
        signed_at: None,
        timestamp: None,
        cosigners: Vec::new(),
        facts: None,
        facts_need_key: false,
        status_answer: None,
        checked_at: None,
    }
}

fn invalid(reason: &'static str) -> Result<PublisherResult> {
    Ok(empty(PublisherStatus::Invalid, Some(reason)))
}

/// A time as a result gives it: `None` beyond what every library holds.
fn time_of(ms: i64) -> Option<i64> {
    (-MAX_TIME..=MAX_TIME).contains(&ms).then_some(ms)
}

fn verify_from(src: &dyn Source, given: &Given, ctx: &Context) -> Result<PublisherResult> {
    // A file whose last bytes are not a valid trailer is not a valid file, and isn't verified (6.9.1).
    let Some(t) = read_trailer(src)? else {
        return Ok(empty(PublisherStatus::NotVerified, Some("not-a-valid-file")));
    };
    // 1. the block, its CRC, version and coverage
    let block = match find_block(src, &t)? {
        Found::Nothing => return Ok(empty(PublisherStatus::Unsigned, None)),
        Found::Problem => return invalid("block"),
        Found::Block(block) => block,
    };
    let Ok(doc) = signed_document(&block.signed) else { return invalid("block") };
    if doc.version != 1 {
        return invalid("block");
    }
    let trailer_start = src.len() - TRAILER_SIZE;
    let header_end = t.header.0 + t.header.1;
    let sections = if t.signature.1 > 0 {
        header_end == t.signature.0 && t.signature.0 + t.signature.1 == trailer_start
    } else {
        header_end == trailer_start
    };
    // Every section the trailer points to lies in a covered range (6.9.1): the key slots before the block.
    if !sections || (t.key_slots.1 > 0 && t.key_slots.0.saturating_add(t.key_slots.1) > block.b) {
        return Ok(empty(PublisherStatus::Changed, Some("coverage")));
    }

    // 2. D and the file id
    let preamble = read(src, 0, PREAMBLE_SIZE)?;
    let file_id: [u8; 16] = preamble[8..24].try_into().expect("16 bytes");
    // One buffer for every part read from the file.
    let mut scratch = vec![0u8; CHUNK.min(block.b.max(t.header.1).max(t.signature.1).max(1)) as usize];
    let d = crypto::sha256(&[
        FILE_LABEL,
        &file_id,
        &hash_range(src, 0, block.b, &mut scratch)?,
        &hash_range(src, t.header.0, t.header.1, &mut scratch)?,
        &hash_range(src, t.signature.0, t.signature.1, &mut scratch)?,
    ]);
    drop(scratch);
    if doc.file_id != file_id || doc.file_digest != d {
        return Ok(empty(PublisherStatus::Changed, Some("digest")));
    }

    // 3. algorithms entry for entry, the publisher first, and each signature this reader knows
    let sigs = &block.signatures;
    if sigs.is_empty() || sigs.len() != doc.algorithms.len() || sigs.iter().zip(&doc.algorithms).any(|(s, a)| s.algorithm != *a) {
        return invalid("algorithms");
    }
    if sigs[0].role != "publisher" || sigs[1..].iter().any(|s| s.role != "cosigner") || sigs[0].algorithm != "ES256" {
        return invalid("algorithms");
    }
    let parsed = || -> Der<(Vec<Chained>, Chained)> {
        let certs = sigs
            .iter()
            .map(|s| s.certificates.iter().map(|c| certificate(c).map(Rc::new)).collect::<Der<Vec<_>>>())
            .collect::<Der<Vec<_>>>()?;
        let mut pool: Vec<Rc<Certificate>> = certs.iter().flatten().cloned().collect();
        for c in &block.certificates {
            pool.push(Rc::new(certificate(c)?));
        }
        Ok((certs, pool))
    };
    let Ok((certs, pool)) = parsed() else { return invalid("chain") };
    let message = [SIGNED_LABEL, &block.signed].concat();
    let mut checked: Vec<(&Signature, Chain)> = Vec::new();
    for (sig, chain) in sigs.iter().zip(&certs) {
        if sig.algorithm != "ES256" {
            continue; // reserved algorithms (ML-DSA-65) aren't known yet
        }
        let Some(leaf) = chain.first() else { return invalid("chain") };
        if !leaf
            .key()
            .is_some_and(|(curve, point)| crypto::ecdsa_fixed_verifies(curve, point, &message, &sig.value))
        {
            return invalid("signature");
        }
        let signing = ctx.ids.as_ref().map(|ids| &ids.signing[..]);
        checked.push((sig, check_chain(ctx, chain, signing)));
    }
    // "signed": the publisher's certificate doesn't chain to a trusted root. No name, facts or code.
    if !checked[0].1.trusted {
        return Ok(empty(PublisherStatus::Signed, None));
    }

    // 4. each chain, timestamp (inside the chain's validity) and log receipt
    let mut times = Vec::new();
    for (sig, chain) in &checked {
        if !chain.trusted || chain.problem {
            return invalid("chain");
        }
        let Some(at) = timestamp(ctx, &sig.timestamp, &sig.value, &pool).filter(|at| chain.valid_at(*at)) else {
            return invalid("timestamp");
        };
        let entry = [LOG_LABEL, &crypto::sha256(&[&block.signed]), &crypto::sha256(&[&sig.value])].concat();
        if !receipt(ctx, &sig.log_receipt, &entry, &pool, at) {
            return invalid("log");
        }
        times.push(at);
    }

    // 5. revocation: per certificate, the most recent statement held (6.9.5). Status answers are about the publisher's.
    let publisher = &checked[0].1;
    let expect = Expected {
        d: keys::base64_text(&d),
        code: &doc.code,
        certificate: certificate_name(publisher),
    };
    let stored = (!block.status.is_empty())
        .then(|| status_answer(ctx, &block.status, &pool, &expect, &expect.d))
        .flatten();
    let online = given
        .status_answer
        .and_then(|(answer, nonce)| status_answer(ctx, answer, &pool, &expect, nonce));
    let list = given.revocation_list.and_then(|text| revocation_list(ctx, text));
    let mut checked_at = None;
    for (i, (_, chain)) in checked.iter().enumerate() {
        // (time, revoked from)
        let mut statements: Vec<(i64, Option<i64>)> = Vec::new();
        if let (0, Some(s)) = (i, &stored) {
            statements.push((s.time, s.revoked_from));
        }
        if let Some(list) = &list {
            statements.push((list.issued, list.revoked.get(&certificate_name(chain)).copied()));
        }
        if let (0, Some(s)) = (i, &online) {
            statements.push((s.time, s.revoked_from));
        }
        // The newest; of two at the same time, the first.
        let Some(newest) = statements.iter().copied().reduce(|a, b| if b.0 > a.0 { b } else { a }) else {
            continue;
        };
        if i == 0 {
            checked_at = Some(newest.0);
        }
        if newest.1.is_some_and(|from| from <= times[i]) {
            return invalid("revoked");
        }
    }

    // 6. the facts, with a key that reads the header (or in a file that isn't encrypted)
    let flags = u16_at(&preamble, 4);
    let encrypted = flags & FLAG_ENCRYPTED != 0;
    let mut facts = None;
    if !doc.facts_digest.is_empty() {
        let mut plain = (!encrypted).then(|| block.facts.clone());
        if encrypted && (given.key.is_some() || given.password.is_some()) {
            match open_facts(src, &t, &preamble, &file_id, given, &block.facts) {
                Opened::Bad => return invalid("facts"),
                Opened::NotRead => {}
                Opened::Plain(bytes) => plain = Some(bytes),
            }
        }
        if let Some(plain) = plain {
            // 16 bytes of padding, then the facts' JSON (6.9.3).
            let parsed = parse_facts(plain.get(16..).unwrap_or_default());
            if crypto::sha256(&[&plain]) != doc.facts_digest[..] || parsed.is_none() {
                return invalid("facts");
            }
            facts = parsed;
        }
    }

    // Withdrawn or superseded: only status answers say so, the most recent of them.
    let mut status = PublisherStatus::Certified;
    let answers = [&stored, &online];
    if let Some(newest) = answers.into_iter().flatten().reduce(|a, b| if b.time > a.time { b } else { a }) {
        if newest.from.is_some_and(|from| from <= ctx.at) {
            status = match newest.status.as_str() {
                "withdrawn" => PublisherStatus::Withdrawn,
                "superseded" => PublisherStatus::Superseded,
                _ => status,
            };
        }
    }
    Ok(PublisherResult {
        status,
        reason: None,
        publisher: identity(publisher.leaf(), ctx.ids.as_ref()),
        code: Some(doc.code),
        document_kind: Some(doc.kind),
        credential: Some(doc.credential),
        signed_at: time_of(doc.signed_at),
        timestamp: time_of(times[0]),
        cosigners: checked[1..].iter().map(|(_, chain)| identity(chain.leaf(), ctx.ids.as_ref())).collect(),
        facts,
        facts_need_key: encrypted,
        status_answer: stored.as_ref().map(|s| StoredStatus {
            status: s.status.clone(),
            from: s.from,
        }),
        checked_at,
    })
}

// -----------------------------------------------------------------------------------------------------------------
// The file: trailer, block, messages

fn read(src: &dyn Source, offset: u64, length: u64) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; usize::try_from(length).map_err(|_| bad("A part of the file is too large to read"))?];
    src.read_at(offset, &mut buf)?;
    Ok(buf)
}

/// Where the trailer says the sections are: (offset, length) each.
struct Trailer {
    header: (u64, u64),
    key_slots: (u64, u64),
    signature: (u64, u64),
}

/// A valid trailer at the file's end (4.2), or `None`.
fn read_trailer(src: &dyn Source) -> Result<Option<Trailer>> {
    let size = src.len();
    if size < PREAMBLE_SIZE + TRAILER_SIZE || read(src, 0, 4)? != MAGIC {
        return Ok(None);
    }
    let t = read(src, size - TRAILER_SIZE, TRAILER_SIZE)?;
    if &t[40..44] != MAGIC || crc32(&t[..36]) != u32_at(&t, 36) {
        return Ok(None);
    }
    let part = |at: usize| (u64_at(&t, at), u64::from(u32_at(&t, at + 8)));
    let (header, key_slots, signature) = (part(0), part(12), part(24));
    let end = |(offset, length): (u64, u64)| offset.checked_add(length);
    let (Some(header_end), Some(signature_end)) = (end(header), end(signature)) else {
        return Ok(None);
    };
    let valid = header.0 >= PREAMBLE_SIZE && header_end.max(signature_end) == size - TRAILER_SIZE;
    Ok(valid.then_some(Trailer { header, key_slots, signature }))
}

struct Signature {
    algorithm: String,
    value: Vec<u8>,
    certificates: Vec<Vec<u8>>,
    role: String,
    timestamp: Vec<u8>,
    log_receipt: String,
}

struct Block {
    signed: Vec<u8>,
    signatures: Vec<Signature>,
    facts: Vec<u8>,
    status: String,
    certificates: Vec<Vec<u8>>,
    /// Where the block's payload starts: the bytes `[0, b)` are covered.
    b: u64,
}

enum Found {
    Nothing,
    /// The magic is there, but the block is damaged.
    Problem,
    Block(Block),
}

/// Step 1: the block before the header.
fn find_block(src: &dyn Source, t: &Trailer) -> Result<Found> {
    let h = t.header.0;
    if h < PREAMBLE_SIZE + FOOTER_SIZE {
        return Ok(Found::Nothing);
    }
    let footer = read(src, h - FOOTER_SIZE, FOOTER_SIZE)?;
    if &footer[12..16] != BLOCK_MAGIC {
        return Ok(Found::Nothing);
    }
    let length = u64::from(u32_at(&footer, 0));
    // The payload would start inside the preamble; an unknown version; a reserved field that isn't zero.
    let Some(b) = (h - FOOTER_SIZE).checked_sub(length).filter(|b| *b >= PREAMBLE_SIZE) else {
        return Ok(Found::Problem);
    };
    if u16_at(&footer, 8) != 1 || u16_at(&footer, 10) != 0 {
        return Ok(Found::Problem);
    }
    let payload = read(src, b, length)?;
    if crc32(&payload) != u32_at(&footer, 4) {
        return Ok(Found::Problem);
    }
    Ok(match publisher_signatures(&payload, b) {
        Ok(block) => Found::Block(block),
        Err(_) => Found::Problem,
    })
}

fn bytes_of(field: Field<'_>) -> Result<&[u8]> {
    match field {
        Field::Bytes(bytes) => Ok(bytes),
        Field::Varint(_) => Err(bad("Catalog: a field has the wrong wire type")),
    }
}

fn text_of(field: Field<'_>) -> Result<String> {
    Ok(String::from_utf8_lossy(bytes_of(field)?).into_owned())
}

fn number_of(field: Field<'_>) -> Result<u64> {
    match field {
        Field::Varint(n) => Ok(n),
        Field::Bytes(_) => Err(bad("Catalog: a field has the wrong wire type")),
    }
}

fn publisher_signatures(buf: &[u8], b: u64) -> Result<Block> {
    let mut m = Block {
        signed: Vec::new(),
        signatures: Vec::new(),
        facts: Vec::new(),
        status: String::new(),
        certificates: Vec::new(),
        b,
    };
    read_message(buf, |field, v| {
        match field {
            1 => m.signed = bytes_of(v)?.to_vec(),
            2 => m.signatures.push(publisher_signature(bytes_of(v)?)?),
            3 => m.facts = bytes_of(v)?.to_vec(),
            4 => m.status = text_of(v)?,
            5 => m.certificates.push(bytes_of(v)?.to_vec()),
            _ => {}
        }
        Ok(())
    })?;
    Ok(m)
}

fn publisher_signature(buf: &[u8]) -> Result<Signature> {
    let mut s = Signature {
        algorithm: String::new(),
        value: Vec::new(),
        certificates: Vec::new(),
        role: String::new(),
        timestamp: Vec::new(),
        log_receipt: String::new(),
    };
    read_message(buf, |field, v| {
        match field {
            1 => s.algorithm = text_of(v)?,
            2 => s.value = bytes_of(v)?.to_vec(),
            3 => s.certificates.push(bytes_of(v)?.to_vec()),
            4 => s.role = text_of(v)?,
            5 => s.timestamp = bytes_of(v)?.to_vec(),
            6 => s.log_receipt = text_of(v)?,
            _ => {}
        }
        Ok(())
    })?;
    Ok(s)
}

struct Document {
    version: u64,
    file_id: Vec<u8>,
    file_digest: Vec<u8>,
    code: String,
    kind: String,
    facts_digest: Vec<u8>,
    algorithms: Vec<String>,
    credential: String,
    signed_at: i64,
}

fn signed_document(buf: &[u8]) -> Result<Document> {
    let mut d = Document {
        version: 0,
        file_id: Vec::new(),
        file_digest: Vec::new(),
        code: String::new(),
        kind: String::new(),
        facts_digest: Vec::new(),
        algorithms: Vec::new(),
        credential: String::new(),
        signed_at: 0,
    };
    read_message(buf, |field, v| {
        match field {
            1 => d.version = number_of(v)?,
            2 => d.file_id = bytes_of(v)?.to_vec(),
            3 => d.file_digest = bytes_of(v)?.to_vec(),
            4 => d.code = text_of(v)?,
            5 => d.kind = text_of(v)?,
            6 => d.facts_digest = bytes_of(v)?.to_vec(),
            7 => d.algorithms.push(text_of(v)?),
            8 => d.credential = text_of(v)?,
            9 => d.signed_at = number_of(v)? as i64, // an int64: two's complement
            _ => {}
        }
        Ok(())
    })?;
    Ok(d)
}

/// SHA-256 of `length` bytes from `offset`, read into `scratch` a part at a time.
fn hash_range(src: &dyn Source, offset: u64, length: u64, scratch: &mut [u8]) -> Result<[u8; 32]> {
    let mut hash = crypto::Sha256::new();
    let mut at = 0;
    while at < length {
        let n = (length - at).min(scratch.len() as u64);
        let part = &mut scratch[..n as usize];
        src.read_at(offset + at, part)?;
        hash.update(part);
        at += n;
    }
    Ok(hash.finish())
}

// -----------------------------------------------------------------------------------------------------------------
// Facts (6.9.3)

enum Opened {
    /// The key doesn't read the header: a wrong key or password, or a key without a slot.
    NotRead,
    /// The key reads the header but not the facts.
    Bad,
    Plain(Vec<u8>),
}

/// A section stored as it is (the key slots are never encrypted or compressed).
fn plain_section(section: &[u8], id: &str) -> Option<Vec<u8>> {
    if section.len() < 16 || section[0] != 0 || section[1] != 0 {
        return None;
    }
    decode_section(section, id, None).ok()
}

/// The facts of an encrypted file.
fn open_facts(src: &dyn Source, t: &Trailer, preamble: &[u8], file_id: &[u8; 16], given: &Given, stored: &[u8]) -> Opened {
    let flags = u16_at(preamble, 4);
    let salt: [u8; 32] = preamble[24..56].try_into().expect("32 bytes");
    // For files with a key or a password: whether the key reads the header, asked only when the facts fail.
    let mut check_header = false;
    let ikm: Secret = if flags & FLAG_ACCESS != 0 {
        let Some(key) = &given.key else { return Opened::NotRead };
        if given.password.is_some() || t.key_slots.1 == 0 {
            return Opened::NotRead;
        }
        let secret = key.secret();
        let opened = || -> Option<Secret> {
            let list = plain_section(&read(src, t.key_slots.0, t.key_slots.1).ok()?, "keyslots")?;
            let id = access::slot_id(secret);
            let (n, page) = access::key_slot_page(&list, &id).ok()??;
            let section = read(src, page.offset, u64::from(page.length)).ok()?;
            if !page.digest.is_some_and(|digest| crypto::same(&crypto::sha256(&[&section]), &digest)) {
                return None;
            }
            let page = plain_section(&section, &format!("keyslots/{n}"))?;
            // An online slot needs its unlock token, which a reader verifying a publisher isn't given.
            let (sealed, online) = access::key_slot(&page, &id).ok()??;
            if online {
                return None;
            }
            Some(access::unseal(sealed, secret, None, &salt, file_id, &id).ok()?.header)
        };
        match opened() {
            Some(header) => header, // H: the slot opened, so this key reads the header
            None => return Opened::NotRead,
        }
    } else {
        check_header = true;
        match (&given.key, given.password) {
            (Some(AnyKey::Access { .. }), _) => return Opened::NotRead,
            (_, Some(password)) => {
                let iterations = u32_at(preamble, 56);
                let accepted = NonZeroU32::new(iterations).filter(|_| KDF_ITERATIONS.contains(&iterations));
                match accepted {
                    Some(iterations) if flags & FLAG_PASSWORD != 0 => crypto::password_key(password, &salt, iterations),
                    _ => return Opened::NotRead,
                }
            }
            (Some(AnyKey::Master(secret)), None) => Secret::new(secret.bytes().try_into().expect("32 bytes")),
            (None, None) => return Opened::NotRead,
        }
    };
    let derivation = Derivation::new(ikm.bytes(), &salt);
    // The envelope of a section with codec 0, ENCRYPTED (7.4), and the length of what it seals.
    let mut envelope = [0u8; 8];
    envelope[1] = 0x01;
    envelope[4..8].copy_from_slice(&(stored.len().saturating_sub(28) as u32).to_le_bytes());
    let associated = [&file_id[..], &envelope, FACTS_AAD].concat();
    if let Some(plain) = crypto::open(&derivation.key(b"JAZMIN/1/publisher/facts"), stored, &associated) {
        return Opened::Plain(plain);
    }
    if !check_header {
        return Opened::Bad;
    }
    let header_key = derivation.key(b"JAZMIN/1/header");
    let seal = Seal { key: &header_key, file_id };
    match read(src, t.header.0, t.header.1) {
        Ok(header) if decode_section(&header, "header", Some(seal)).is_ok() => Opened::Bad,
        // The key doesn't read the header either: not this file's key.
        _ => Opened::NotRead,
    }
}

/// Facts: a JSON object of text values (6.9.3), or `None`.
fn parse_facts(buf: &[u8]) -> Option<Vec<(String, String)>> {
    let value = Json::parse_unique(&String::from_utf8_lossy(buf))?;
    value
        .as_object()?
        .iter()
        .map(|(name, v)| Some((name.clone(), v.as_str()?.to_owned())))
        .collect()
}

// -----------------------------------------------------------------------------------------------------------------
// Certificates (6.9.4)

/// Gives each certificate read an id of its own, for the cache of who issued whom.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// A certificate read with the strict DER reader: what the profile and the chains need.
struct Certificate {
    id: u64,
    raw: Vec<u8>,
    tbs: Vec<u8>,
    signature_algorithm: Vec<u8>,
    signature: Vec<u8>,
    version: u64,
    serial_hex: String,
    issuer: Vec<u8>,
    subject: Vec<u8>,
    not_before: i64,
    not_after: i64,
    spki: Vec<u8>,
    key_algorithm: Vec<u8>,
    curve: Vec<u8>,
    /// The public key's BIT STRING: its unused bits, and its bytes (the point).
    point: (u8, Vec<u8>),
    /// (identifier, critical, value), in order.
    extensions: Vec<(Vec<u8>, bool, Vec<u8>)>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn certificate(der: &[u8]) -> Der<Certificate> {
    let mut outer = Reader::new(der);
    let cert = outer.next(der::SEQUENCE)?;
    outer.done()?;
    let mut c = Reader::of(cert);
    let tbs = c.next(der::SEQUENCE)?;
    let mut algorithm = c.sequence()?;
    let signature_algorithm = der::oid(algorithm.next(der::OID)?)?;
    algorithm.done()?;
    let (unused, signature) = der::bit_string(c.next(der::BIT_STRING)?)?;
    if unused != 0 {
        return Err(DerError);
    }
    c.done()?;
    let mut t = Reader::of(tbs);
    let mut version = 1;
    if let Some(v) = t.optional(0xa0)? {
        let mut v = Reader::of(v);
        version = der::small_integer(v.next(der::INTEGER)?)? + 1;
        v.done()?;
    }
    let serial = der::integer_bytes(t.next(der::INTEGER)?)?;
    let mut inner = t.sequence()?;
    if der::oid(inner.next(der::OID)?)? != signature_algorithm {
        return Err(DerError); // the two algorithms differ
    }
    inner.done()?;
    let issuer = t.next(der::SEQUENCE)?.raw;
    let mut validity = t.sequence()?;
    let not_before = der::time(validity.any()?)?;
    let not_after = der::time(validity.any()?)?;
    validity.done()?;
    let subject = t.next(der::SEQUENCE)?.raw;
    let spki = t.next(der::SEQUENCE)?;
    let mut key = Reader::of(spki);
    let mut key_algorithm = key.sequence()?;
    let key_oid = der::oid(key_algorithm.next(der::OID)?)?;
    let curve = if key_algorithm.peek() == Some(der::OID) {
        der::oid(key_algorithm.next(der::OID)?)?
    } else {
        &[]
    };
    key_algorithm.done()?;
    let (point_unused, point) = der::bit_string(key.next(der::BIT_STRING)?)?;
    key.done()?;
    let mut extensions: Vec<(Vec<u8>, bool, Vec<u8>)> = Vec::new();
    if let Some(wrapper) = t.optional(0xa3)? {
        let mut wrapper = Reader::of(wrapper);
        let mut list = wrapper.sequence()?;
        wrapper.done()?;
        while list.more() {
            let mut e = list.sequence()?;
            let id = der::oid(e.next(der::OID)?)?;
            let mut critical = false;
            if e.peek() == Some(der::BOOLEAN) {
                critical = der::boolean(e.next(der::BOOLEAN)?)?;
                if !critical {
                    return Err(DerError); // a default value is encoded
                }
            }
            let value = der::octets(e.next(der::OCTET_STRING)?)?;
            e.done()?;
            if extensions.iter().any(|(known, ..)| known == id) {
                return Err(DerError); // an extension twice
            }
            extensions.push((id.to_vec(), critical, value.to_vec()));
        }
    }
    t.done()?;
    Ok(Certificate {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        raw: cert.raw.to_vec(),
        tbs: tbs.raw.to_vec(),
        signature_algorithm: signature_algorithm.to_vec(),
        signature: signature.to_vec(),
        version,
        serial_hex: hex(serial),
        issuer: issuer.to_vec(),
        subject: subject.to_vec(),
        not_before,
        not_after,
        spki: spki.raw.to_vec(),
        key_algorithm: key_oid.to_vec(),
        curve: curve.to_vec(),
        point: (point_unused, point.to_vec()),
        extensions,
    })
}

impl Certificate {
    /// The public key, when it is one a signature can be checked with: an EC key of P-256 or P-384.
    fn key(&self) -> Option<(Curve, &[u8])> {
        if self.key_algorithm != EC_PUBLIC_KEY || self.point.0 != 0 {
            return None;
        }
        let curve = match &self.curve[..] {
            P256 => Curve::P256,
            P384 => Curve::P384,
            _ => return None,
        };
        Some((curve, &self.point.1))
    }

    /// An extension's value, and whether it is critical.
    fn extension(&self, id: &[u8]) -> Option<(bool, &[u8])> {
        self.extensions
            .iter()
            .find(|(known, ..)| known == id)
            .map(|(_, critical, value)| (*critical, &value[..]))
    }

    fn subject_key_id(&self) -> Der<Option<&[u8]>> {
        let Some((_, value)) = self.extension(SUBJECT_KEY_ID) else { return Ok(None) };
        der::octets(der::parse_one(value, der::OCTET_STRING)?).map(Some)
    }

    fn authority_key_id(&self) -> Der<Option<&[u8]>> {
        let Some((_, value)) = self.extension(AUTHORITY_KEY_ID) else {
            return Ok(None);
        };
        let mut seq = Reader::of(der::parse_one(value, der::SEQUENCE)?);
        Ok(seq.optional(0x80)?.map(|id| id.contents))
    }

    /// The certificate's one extended key usage, or `None`.
    fn extended_key_usage(&self) -> Der<Option<Vec<u8>>> {
        let Some((_, value)) = self.extension(EXT_KEY_USAGE) else { return Ok(None) };
        let list = oid_list(value, false)?;
        Ok(if list.len() == 1 { list.into_iter().next() } else { None })
    }

    /// The subject's attributes, by object identifier, in order.
    fn attributes(&self) -> Der<Vec<(Vec<u8>, String)>> {
        let mut out = Vec::new();
        let mut name = Reader::of(der::parse_one(&self.subject, der::SEQUENCE)?);
        while name.more() {
            let mut set = name.inside(der::SET)?;
            while set.more() {
                let mut pair = set.sequence()?;
                let id = der::oid(pair.next(der::OID)?)?.to_vec();
                let value = der::string(pair.any()?)?;
                pair.done()?;
                out.push((id, value));
            }
        }
        Ok(out)
    }
}

/// An attribute's value; the last, where one is given twice.
fn attribute(attributes: &[(Vec<u8>, String)], id: &[u8]) -> Option<String> {
    attributes.iter().rev().find(|(known, _)| known == id).map(|(_, value)| value.clone())
}

fn oid_list(value: &[u8], policies: bool) -> Der<Vec<Vec<u8>>> {
    let mut list = Vec::new();
    let mut seq = Reader::of(der::parse_one(value, der::SEQUENCE)?);
    while seq.more() {
        let id = if policies {
            der::oid(seq.sequence()?.next(der::OID)?)?
        } else {
            der::oid(seq.next(der::OID)?)?
        };
        list.push(id.to_vec());
    }
    Ok(list)
}

/// The bits a keyUsage sets, by number.
fn key_usage_bits(value: &[u8]) -> Der<Vec<usize>> {
    let (unused, bytes) = der::bit_string(der::parse_one(value, der::BIT_STRING)?)?;
    Ok((0..bytes.len() * 8 - usize::from(unused))
        .filter(|i| bytes[i >> 3] & (0x80 >> (i & 7)) != 0)
        .collect())
}

fn kind_of(value: &[u8]) -> Der<String> {
    der::string(der::parse_one(value, der::UTF8)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Root,
    Cross,
    Issuing,
    Leaf,
}

/// The profile's rows (6.9.4): a root and a cross-certificate P-384 signed with ecdsa-with-SHA384, path length 2; an
/// issuing certificate P-256 signed with ecdsa-with-SHA384, path length 0; leaves P-256 signed with ecdsa-with-SHA256
/// and one extended key usage. Only the listed extensions, with their criticality. Whether it is outside the profile.
fn outside_profile(c: &Certificate, role: Role, eku: Option<&[u8]>, ids: &Ids) -> bool {
    let check = || -> Der<bool> {
        if c.version != 3 {
            return Ok(true);
        }
        let big = matches!(role, Role::Root | Role::Cross);
        if c.key_algorithm != EC_PUBLIC_KEY || c.curve != if big { P384 } else { P256 } {
            return Ok(true);
        }
        if c.signature_algorithm != if role == Role::Leaf { ECDSA_SHA256 } else { ECDSA_SHA384 } {
            return Ok(true);
        }
        let publisher = role == Role::Leaf && eku == Some(&ids.signing[..]);
        for (id, critical, value) in &c.extensions {
            let critical = *critical;
            let allowed = match &id[..] {
                BASIC_CONSTRAINTS | KEY_USAGE => critical,
                EXT_KEY_USAGE => role == Role::Leaf && critical == (eku == Some(TIME_STAMPING)),
                POLICIES | SUBJECT_KEY_ID | AUTHORITY_KEY_ID => !critical,
                SUBJECT_ALT_NAME => publisher && !critical,
                id if id == ids.kind => publisher && !critical && matches!(kind_of(value)?.as_str(), "company" | "individual"),
                _ => false,
            };
            if !allowed {
                return Ok(true);
            }
        }
        let (mut ca, mut path_length) = (false, None);
        if let Some((_, value)) = c.extension(BASIC_CONSTRAINTS) {
            let mut seq = Reader::of(der::parse_one(value, der::SEQUENCE)?);
            if seq.peek() == Some(der::BOOLEAN) {
                ca = der::boolean(seq.next(der::BOOLEAN)?)?;
            }
            if seq.more() {
                path_length = Some(der::small_integer(seq.next(der::INTEGER)?)?);
            }
            seq.done()?;
        }
        let bits = c.extension(KEY_USAGE).map(|(_, value)| key_usage_bits(value)).transpose()?;
        if role == Role::Leaf {
            if ca || bits.as_deref() != Some(&[0][..]) || c.extended_key_usage()?.as_deref() != eku {
                return Ok(true);
            }
        } else if !ca || path_length != Some(if role == Role::Issuing { 0 } else { 2 }) || bits.as_deref() != Some(&[5, 6][..]) || c.subject_key_id()?.is_none()
        {
            return Ok(true);
        }
        if role != Role::Root && c.authority_key_id()?.is_none() {
            return Ok(true);
        }
        let Some((_, policies)) = c.extension(POLICIES) else { return Ok(true) };
        if !oid_list(policies, true)?.contains(&ids.policy) {
            return Ok(true);
        }
        c.attributes()?;
        Ok(false)
    };
    check().unwrap_or(true)
}

/// Whether `issuer` issued `child`: its name, its key identifier when the child names one, and its signature.
fn issued(ctx: &Context, issuer: &Certificate, child: &Certificate) -> bool {
    if let Some(known) = ctx.issued.borrow().get(&(child.id, issuer.id)) {
        return *known;
    }
    let check = || -> Der<bool> {
        let (aki, ski) = (child.authority_key_id()?, issuer.subject_key_id()?);
        let hash = match &child.signature_algorithm[..] {
            ECDSA_SHA256 => Hash::Sha256,
            ECDSA_SHA384 => Hash::Sha384,
            _ => return Ok(false),
        };
        Ok(child.issuer == issuer.subject
            && aki.is_none_or(|aki| ski == Some(aki))
            && issuer
                .key()
                .is_some_and(|(curve, point)| crypto::ecdsa_verifies(curve, hash, point, &child.tbs, &child.signature)))
    };
    let result = check().unwrap_or(false);
    ctx.issued.borrow_mut().insert((child.id, issuer.id), result);
    result
}

/// A chain as a signature lists it, or as it was built from the block's certificates.
struct Chain {
    /// It reaches a trusted root.
    trusted: bool,
    /// It is trusted, and a certificate is outside the profile.
    problem: bool,
    /// The leaf first; a trusted chain ends with its root. Empty when no certificate was listed.
    certificates: Vec<Rc<Certificate>>,
}

impl Chain {
    fn leaf(&self) -> &Certificate {
        &self.certificates[0]
    }

    fn valid_at(&self, t: i64) -> bool {
        self.certificates.iter().all(|c| t >= c.not_before && t <= c.not_after)
    }
}

/// A chain as a signature lists it (6.9.4): the leaf, its issuing certificate, optionally a cross-certificate. Trusted
/// when it reaches a trusted root.
fn check_chain(ctx: &Context, listed: &[Rc<Certificate>], eku: Option<&[u8]>) -> Chain {
    let untrusted = || Chain {
        trusted: false,
        problem: false,
        certificates: listed.iter().take(1).cloned().collect(),
    };
    // A self-signed certificate alone, or no chain the profile has.
    let (Some(ids), Some(eku)) = (&ctx.ids, eku) else { return untrusted() };
    if listed.len() < 2 || listed.len() > 3 {
        return untrusted();
    }
    let (leaf, issuing, cross) = (&listed[0], &listed[1], listed.get(2));
    if !issued(ctx, issuing, leaf) {
        return untrusted();
    }
    let root = match cross {
        Some(cross) if issued(ctx, cross, issuing) => ctx.roots.iter().find(|r| issued(ctx, r, cross)),
        Some(_) => None,
        None => ctx.roots.iter().find(|r| issued(ctx, r, issuing)),
    };
    let Some(root) = root else { return untrusted() };
    let problem = outside_profile(leaf, Role::Leaf, Some(eku), ids)
        || outside_profile(issuing, Role::Issuing, None, ids)
        || cross.is_some_and(|cross| outside_profile(cross, Role::Cross, None, ids))
        || outside_profile(root, Role::Root, None, ids);
    let mut certificates = vec![leaf.clone(), issuing.clone()];
    certificates.extend(cross.cloned());
    certificates.push(root.clone());
    Chain {
        trusted: true,
        problem,
        certificates,
    }
}

/// The chain of a certificate the block shares (6.9.6): its issuing certificate and any cross-certificate, found by
/// issuer name and authorityKeyIdentifier among the signatures' chains and the block's certificates (6.9.4).
fn build_chain(ctx: &Context, leaf: &Rc<Certificate>, pool: &[Rc<Certificate>], eku: Option<&[u8]>) -> Chain {
    let Some(issuing) = pool.iter().find(|c| issued(ctx, c, leaf)) else {
        return check_chain(ctx, std::slice::from_ref(leaf), eku);
    };
    if ctx.roots.iter().any(|r| issued(ctx, r, issuing)) {
        return check_chain(ctx, &[leaf.clone(), issuing.clone()], eku);
    }
    match pool.iter().find(|c| issued(ctx, c, issuing)) {
        Some(cross) => check_chain(ctx, &[leaf.clone(), issuing.clone(), cross.clone()], eku),
        None => check_chain(ctx, &[leaf.clone(), issuing.clone()], eku),
    }
}

/// A certificate's name in status answers and revocation lists (6.9.5): the issuing certificate's key, and the serial.
fn certificate_name(chain: &Chain) -> String {
    format!(
        "{}/{}",
        keys::base64_text(&crypto::sha256(&[&chain.certificates[1].spki])),
        chain.certificates[0].serial_hex
    )
}

fn identity(c: &Certificate, ids: Option<&Ids>) -> PublisherIdentity {
    let attributes = c.attributes().unwrap_or_default();
    // The first dNSName of the subjectAltName.
    let domain = c.extension(SUBJECT_ALT_NAME).and_then(|(_, value)| {
        let mut names = Reader::of(der::parse_one(value, der::SEQUENCE).ok()?);
        while names.more() {
            let name = names.any().ok()?;
            if name.tag == 0x82 {
                return Some(name.contents.iter().map(|b| char::from(*b)).collect());
            }
        }
        None
    });
    let kind = ids.and_then(|ids| c.extension(&ids.kind)).and_then(|(_, value)| kind_of(value).ok());
    PublisherIdentity {
        name: attribute(&attributes, COMMON_NAME),
        organization: attribute(&attributes, ORGANIZATION),
        registration: attribute(&attributes, ORGANIZATION_IDENTIFIER),
        country: attribute(&attributes, COUNTRY),
        domain,
        kind,
    }
}

// -----------------------------------------------------------------------------------------------------------------
// Time, the log and status (6.9.5)

fn sha256_algorithm(r: &mut Reader<'_>) -> Der<bool> {
    if der::oid(r.next(der::OID)?)? != SHA256 {
        return Ok(false);
    }
    r.optional(der::NULL)?;
    r.done()?;
    Ok(true)
}

/// An RFC 3161 token over SHA-256(value) by a time-stamping certificate whose chain is trusted, with id-jazmin-policy:
/// the time it proves, or `None`. CMS SignedData with one signer, read with the strict DER reader.
fn timestamp(ctx: &Context, token: &[u8], value: &[u8], pool: &[Rc<Certificate>]) -> Option<i64> {
    let ids = ctx.ids.as_ref()?;
    let mut top = Reader::new(token);
    let mut info = top.sequence().ok()?;
    top.done().ok()?;
    if der::oid(info.next(der::OID).ok()?).ok()? != SIGNED_DATA {
        return None;
    }
    let mut explicit = info.inside(0xa0).ok()?;
    info.done().ok()?;
    let mut sd = explicit.sequence().ok()?;
    explicit.done().ok()?;
    sd.next(der::INTEGER).ok()?; // version
    sd.next(der::SET).ok()?; // digestAlgorithms
    let mut encap = sd.sequence().ok()?;
    if der::oid(encap.next(der::OID).ok()?).ok()? != TST_INFO {
        return None;
    }
    let mut wrapped = encap.inside(0xa0).ok()?;
    encap.done().ok()?;
    let e_content = der::octets(wrapped.next(der::OCTET_STRING).ok()?).ok()?;
    wrapped.done().ok()?;
    let mut candidates: Vec<Rc<Certificate>> = pool.to_vec();
    if let Some(own) = sd.optional(0xa0).ok()? {
        let mut r = Reader::of(own);
        while r.more() {
            candidates.push(Rc::new(certificate(r.next(der::SEQUENCE).ok()?.raw).ok()?));
        }
    }
    sd.optional(0xa1).ok()?; // revocation information: not used
    let mut signers = sd.inside(der::SET).ok()?;
    sd.done().ok()?;
    let mut si = signers.sequence().ok()?;
    if signers.more() {
        return None; // one signer
    }
    si.next(der::INTEGER).ok()?; // version
    enum SignerId<'a> {
        IssuerSerial(&'a [u8], String),
        KeyId(&'a [u8]),
    }
    let signer_id = if si.peek() == Some(der::SEQUENCE) {
        let mut ias = si.sequence().ok()?;
        let issuer = ias.next(der::SEQUENCE).ok()?.raw;
        let serial = hex(der::integer_bytes(ias.next(der::INTEGER).ok()?).ok()?);
        ias.done().ok()?;
        SignerId::IssuerSerial(issuer, serial)
    } else {
        SignerId::KeyId(si.next(0x80).ok()?.contents)
    };
    if !sha256_algorithm(&mut si.sequence().ok()?).ok()? {
        return None;
    }
    let attributes = si.next(0xa0).ok()?;
    let mut signature_algorithm = si.sequence().ok()?;
    if der::oid(signature_algorithm.next(der::OID).ok()?).ok()? != ECDSA_SHA256 {
        return None;
    }
    signature_algorithm.done().ok()?;
    let signature = der::octets(si.next(der::OCTET_STRING).ok()?).ok()?;
    si.optional(0xa1).ok()?; // unsigned attributes
    si.done().ok()?;

    let mut attrs: Vec<(&[u8], Element<'_>)> = Vec::new();
    let mut r = Reader::of(attributes);
    while r.more() {
        let mut a = r.sequence().ok()?;
        let kind = der::oid(a.next(der::OID).ok()?).ok()?;
        let mut values = a.inside(der::SET).ok()?;
        a.done().ok()?;
        let v = values.any().ok()?;
        if values.more() || attrs.iter().any(|(known, _)| *known == kind) {
            return None;
        }
        attrs.push((kind, v));
    }
    let attr = |id: &[u8]| attrs.iter().find(|(known, _)| *known == id).map(|(_, v)| *v);
    if der::oid(attr(CONTENT_TYPE)?).ok()? != TST_INFO {
        return None;
    }
    if der::octets(attr(MESSAGE_DIGEST)?).ok()? != crypto::sha256(&[e_content]) {
        return None;
    }
    // signingCertificateV2: the first ESSCertIDv2 names the signer's certificate by its SHA-256
    let mut ess_ids = Reader::of(attr(SIGNING_CERTIFICATE_V2)?).sequence().ok()?;
    let mut first = ess_ids.sequence().ok()?;
    if first.peek() == Some(der::SEQUENCE) && !sha256_algorithm(&mut first.sequence().ok()?).ok()? {
        return None;
    }
    let cert_hash = der::octets(first.next(der::OCTET_STRING).ok()?).ok()?;
    let mut signer = None;
    for c in &candidates {
        let named = match &signer_id {
            SignerId::IssuerSerial(issuer, serial) => c.issuer == *issuer && c.serial_hex == *serial,
            SignerId::KeyId(id) => c.subject_key_id().ok()? == Some(*id),
        };
        if named && crypto::sha256(&[&c.raw]) == cert_hash {
            signer = Some(c);
            break;
        }
    }
    let signer = signer?;
    // Signed as a SET OF, stored as [0] IMPLICIT.
    let mut signed_attributes = attributes.raw.to_vec();
    signed_attributes[0] = der::SET;
    let (curve, point) = signer.key()?;
    if !crypto::ecdsa_verifies(curve, Hash::Sha256, point, &signed_attributes, signature) {
        return None;
    }

    let mut tr = Reader::new(e_content);
    let mut tst = tr.sequence().ok()?;
    tr.done().ok()?;
    if der::small_integer(tst.next(der::INTEGER).ok()?).ok()? != 1 || der::oid(tst.next(der::OID).ok()?).ok()? != ids.policy {
        return None;
    }
    let mut imprint = tst.sequence().ok()?;
    if !sha256_algorithm(&mut imprint.sequence().ok()?).ok()? {
        return None;
    }
    if der::octets(imprint.next(der::OCTET_STRING).ok()?).ok()? != crypto::sha256(&[value]) {
        return None;
    }
    imprint.done().ok()?;
    der::integer_bytes(tst.next(der::INTEGER).ok()?).ok()?; // serial number
    let at = der::time(tst.next(der::GENERALIZED_TIME).ok()?).ok()?;
    let chain = build_chain(ctx, signer, &candidates, Some(TIME_STAMPING));
    (chain.trusted && !chain.problem && chain.valid_at(at)).then_some(at)
}

/// Base64 as Node decodes it: either alphabet, other characters passed over, up to the first `=`; bits that do not
/// make a whole byte are dropped.
fn decode64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut held) = (0u32, 0u32);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        bits = bits << 6 | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    out
}

/// Standard base64 with padding, strictly: bytes, or `None`.
fn base64_strict(text: &str) -> Option<Vec<u8>> {
    let b = text.as_bytes();
    let body = b.iter().position(|c| *c == b'=').unwrap_or(b.len());
    let valid = b.len().is_multiple_of(4)
        && b.len() - body <= 2
        && b[body..].iter().all(|c| *c == b'=')
        && b[..body].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'+' || *c == b'/');
    valid.then(|| decode64(text))
}

/// A C2SP checkpoint signed (type 0x02: DER ECDSA over SHA-256 of the note's text) by a trusted log certificate's key,
/// valid at `at`, whose commonName is the origin and the key name: (size, root). `Err` where the JavaScript library
/// gives up on the whole receipt.
fn checkpoint(ctx: &Context, ids: &Ids, note: &str, pool: &[Rc<Certificate>], at: i64) -> std::result::Result<Option<(u128, Vec<u8>)>, ()> {
    let Some(split) = note.find("\n\n") else { return Ok(None) };
    let body = &note[..=split];
    let lines: Vec<&str> = body[..body.len() - 1].split('\n').collect();
    if lines.len() < 3 || lines[1].is_empty() || !lines[1].bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let mut verified = false;
    for log in pool {
        if verified || log.extended_key_usage().map_err(|_| ())?.as_deref() != Some(&ids.log[..]) {
            continue;
        }
        let chain = build_chain(ctx, log, pool, Some(&ids.log));
        if !chain.trusted || chain.problem || !chain.valid_at(at) {
            continue;
        }
        let name = attribute(&log.attributes().map_err(|_| ())?, COMMON_NAME);
        if name.as_deref() != Some(lines[0]) {
            continue;
        }
        let id = &crypto::sha256(&[&log.spki])[..4];
        for line in note[split + 2..].split('\n') {
            let fields: Vec<&str> = line.split(' ').collect();
            if fields.len() != 3 || fields[0] != "\u{2014}" || Some(fields[1]) != name.as_deref() {
                continue;
            }
            if let Some(sig) = base64_strict(fields[2]) {
                if sig.len() > 4 && sig[..4] == *id {
                    // A key that is not usable ends the receipt, as in the other libraries.
                    let (curve, point) = log.key().ok_or(())?;
                    verified |= crypto::ecdsa_verifies(curve, Hash::Sha256, point, body.as_bytes(), &sig[4..]);
                }
            }
        }
    }
    if !verified {
        return Ok(None);
    }
    let root = base64_strict(lines[2]).filter(|root| root.len() == 32);
    Ok(lines[1].parse::<u128>().ok().zip(root))
}

/// Whether a receipt (C2SP tlog-proof@v1) proves this entry.
fn receipt(ctx: &Context, text: &str, entry: &[u8], pool: &[Rc<Certificate>], at: i64) -> bool {
    let Some(ids) = &ctx.ids else { return false };
    let mut lines = text.split_inclusive('\n');
    // The next line, which must end with a line feed.
    let mut line = || lines.next().and_then(|l| l.strip_suffix('\n'));
    let Some("c2sp.org/tlog-proof@v1") = line() else { return false };
    let Some(mut l) = line() else { return false };
    if l.starts_with("extra ") {
        let Some(next) = line() else { return false };
        l = next;
    }
    let Some(index) = l.strip_prefix("index ").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) else {
        return false;
    };
    let Ok(index) = index.parse::<u128>() else { return false };
    let mut proof = Vec::new();
    loop {
        let Some(l) = line() else { return false };
        if l.is_empty() {
            break;
        }
        let Some(hash) = base64_strict(l) else { return false };
        proof.push(hash);
    }
    let rest: String = lines.collect();
    match checkpoint(ctx, ids, &rest, pool, at) {
        Ok(Some((size, root))) => inclusion(index, size, crypto::sha256(&[&[0], entry]), &proof, &root),
        _ => false,
    }
}

/// RFC 9162 section 2.1.3.2: whether `proof` places the leaf at `index` in a tree of `size` with this root.
fn inclusion(index: u128, size: u128, leaf: [u8; 32], proof: &[Vec<u8>], root: &[u8]) -> bool {
    if index >= size {
        return false;
    }
    let (mut fn_, mut sn, mut r) = (index, size - 1, leaf);
    for p in proof {
        if p.len() != 32 || sn == 0 {
            return false;
        }
        if fn_ & 1 == 1 || fn_ == sn {
            r = crypto::sha256(&[&[1], p, &r]);
            while fn_ & 1 == 0 && fn_ != 0 {
                fn_ >>= 1;
                sn >>= 1;
            }
        } else {
            r = crypto::sha256(&[&[1], &r, p]);
        }
        fn_ >>= 1;
        sn >>= 1;
    }
    sn == 0 && r[..] == *root
}

/// A time as statements give it (6.9.5): RFC 3339 in UTC, `YYYY-MM-DDTHH:MM:SS`, optional fractional seconds cut to
/// the millisecond, and `Z`. The date and time must be ones the calendar has.
fn rfc3339(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() < 20 || b[b.len() - 1] != b'Z' || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let fraction = &b[19..b.len() - 1];
    let ms = match fraction {
        [] => 0,
        [b'.', digits @ ..] if !digits.is_empty() && digits.iter().all(u8::is_ascii_digit) => {
            digits.iter().chain(b"00").take(3).fold(0i64, |n, d| n * 10 + i64::from(d - b'0'))
        }
        _ => return None,
    };
    let n = |at: usize, len: usize| der::digits(&b[at..at + len]);
    der::instant(n(0, 4)?, n(5, 2)?, n(8, 2)?, n(11, 2)?, n(14, 2)?, n(17, 2)?, ms)
}

/// A compact JWS (ES256) from a trusted certificate with this extended key usage, valid at the payload's time, which is
/// not after the time of verifying. x5t#S256 names the certificate, which is in x5c or among the block's certificates.
fn jws(ctx: &Context, text: &str, eku: &[u8], time_field: &str, pool: &[Rc<Certificate>]) -> Option<Json> {
    let parts: Vec<&str> = text.split('.').collect();
    let base64url = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if parts.len() != 3 || !parts.iter().all(base64url) {
        return None;
    }
    let header = Json::parse_unique(&String::from_utf8_lossy(&decode64(parts[0])))?;
    let thumbprint = header.get("x5t#S256")?.as_str()?;
    if header.get("alg")?.as_str()? != "ES256" {
        return None;
    }
    let chains: Vec<Chain> = match header.get("x5c") {
        Some(Json::Array(items)) => {
            let listed = items
                .iter()
                .map(|c| certificate(&c.as_str().and_then(base64_strict).unwrap_or_default()).map(Rc::new))
                .collect::<Der<Vec<_>>>()
                .ok()?;
            vec![check_chain(ctx, &listed, Some(eku))]
        }
        _ => pool
            .iter()
            .filter(|c| keys::base64_text(&crypto::sha256(&[&c.raw])) == thumbprint)
            .map(|c| build_chain(ctx, c, pool, Some(eku)))
            .collect(),
    };
    let input = format!("{}.{}", parts[0], parts[1]);
    let signature = decode64(parts[2]);
    for chain in chains {
        if !chain.trusted || chain.problem || keys::base64_text(&crypto::sha256(&[&chain.leaf().raw])) != thumbprint {
            continue;
        }
        let (curve, point) = chain.leaf().key()?;
        if !crypto::ecdsa_fixed_verifies(curve, point, input.as_bytes(), &signature) {
            continue;
        }
        let payload = Json::parse_unique(&String::from_utf8_lossy(&decode64(parts[1])))?;
        let t = payload.get(time_field).and_then(Json::as_str).and_then(rfc3339);
        return t.is_some_and(|t| chain.valid_at(t) && t <= ctx.at).then_some(payload);
    }
    None
}

/// What a status answer must be about.
struct Expected<'a> {
    /// D, base64url: the nonce of the answer stored in the block.
    d: String,
    code: &'a str,
    certificate: String,
}

/// A status statement used.
struct Statement {
    status: String,
    from: Option<i64>,
    time: i64,
    revoked_from: Option<i64>,
}

fn name_of(c: Option<&Json>) -> Option<String> {
    let c = c?;
    Some(format!("{}/{}", c.get("issuer")?.as_str()?, c.get("serial")?.as_str()?))
}

/// A status answer (6.9.5) about this document and the publisher's certificate, for this nonce; `None` when it doesn't
/// verify or lacks a required field (it is then ignored).
fn status_answer(ctx: &Context, text: &str, pool: &[Rc<Certificate>], expect: &Expected, nonce: &str) -> Option<Statement> {
    let ids = ctx.ids.as_ref()?;
    let p = jws(ctx, text, &ids.status, "time", pool)?;
    let field = |name: &str| p.get(name).and_then(Json::as_str);
    let status = field("status").filter(|s| STATUSES.contains(s))?;
    if field("digest") != Some(&expect.d) || field("code") != Some(expect.code) || field("nonce") != Some(nonce) {
        return None;
    }
    if decode64(nonce).len() < 16 || name_of(p.get("certificate"))? != expect.certificate {
        return None;
    }
    let given = !matches!(p.get("from"), None | Some(Json::Null));
    let from = if given { field("from").and_then(rfc3339) } else { None };
    // from is REQUIRED with revoked, withdrawn and superseded
    if from.is_none() && (status != "valid" || given) {
        return None;
    }
    Some(Statement {
        status: status.to_owned(),
        from,
        time: field("time").and_then(rfc3339)?,
        revoked_from: if status == "revoked" { from } else { None },
    })
}

struct RevocationList {
    issued: i64,
    /// From when each certificate is revoked, by name.
    revoked: HashMap<String, i64>,
}

/// A revocation list (6.9.5), or `None` when it doesn't verify. It names its certificate in x5c.
fn revocation_list(ctx: &Context, text: &str) -> Option<RevocationList> {
    let ids = ctx.ids.as_ref()?;
    let p = jws(ctx, text, &ids.status, "issued", &[])?;
    let mut revoked: HashMap<String, i64> = HashMap::new();
    for entry in p.get("revoked")?.as_array()? {
        let name = name_of(entry.get("certificate"))?;
        let from = entry.get("from").and_then(Json::as_str).and_then(rfc3339)?;
        let earliest = revoked.get(&name).map_or(from, |known| from.min(*known));
        revoked.insert(name, earliest);
    }
    Some(RevocationList {
        issued: p.get("issued").and_then(Json::as_str).and_then(rfc3339)?,
        revoked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_times_are_checked_and_keep_their_milliseconds() {
        assert_eq!(rfc3339("2026-10-16T00:00:00Z"), Some(1_792_108_800_000));
        assert_eq!(rfc3339("2026-10-16T00:00:00.25Z"), Some(1_792_108_800_250));
        assert_eq!(rfc3339("2026-10-16T00:00:00.2509999Z"), Some(1_792_108_800_250));
        for bad in [
            "2026-10-16T00:00:00",
            "2026-10-16T00:00:00.Z",
            "2026-10-16T00:00:00+02:00",
            "2026-02-30T00:00:00Z", // the calendar has no 30 February
            "2026-10-16T24:00:00Z",
            "2026-10-16 00:00:00Z",
            "26-10-16T00:00:00Z",
        ] {
            assert_eq!(rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn object_identifiers_from_dotted_text() {
        assert_eq!(oid_of("2.999.1.2"), Some(vec![0x88, 0x37, 0x01, 0x02]));
        assert_eq!(oid_of("1.3.6.1.4.1.67330.1").unwrap(), [0x2b, 0x06, 0x01, 0x04, 0x01, 0x84, 0x8e, 0x02, 0x01]);
        assert_eq!(oid_of("2.5.29.19").as_deref(), Some(BASIC_CONSTRAINTS));
        for bad in ["", "1", "3.1", "1.40", "1..2", "1.2.x"] {
            assert_eq!(oid_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn base64_as_node_reads_it() {
        assert_eq!(decode64("QUJD"), b"ABC");
        assert_eq!(decode64("QUJDR"), b"ABC");
        assert_eq!(decode64("-_-_"), decode64("+/+/"));
        assert_eq!(base64_strict("QUI="), Some(b"AB".to_vec()));
        for bad in ["QUI", "QU=I", "QUI_", "Q==="] {
            assert_eq!(base64_strict(bad), None, "{bad}");
        }
    }

    /// RFC 9162's inclusion proof, on a tree of three leaves: the third leaf, with the hash of the first two.
    #[test]
    fn an_inclusion_proof() {
        let leaf = |n: u8| crypto::sha256(&[&[0], &[n]]);
        let node = |a: &[u8; 32], b: &[u8; 32]| crypto::sha256(&[&[1], a, b]);
        let left = node(&leaf(0), &leaf(1));
        let root = node(&left, &leaf(2));
        assert!(inclusion(2, 3, leaf(2), &[left.to_vec()], &root));
        assert!(inclusion(0, 3, leaf(0), &[leaf(1).to_vec(), leaf(2).to_vec()], &root));
        assert!(!inclusion(1, 3, leaf(2), &[left.to_vec()], &root));
        assert!(!inclusion(3, 3, leaf(2), &[left.to_vec()], &root));
        assert!(!inclusion(2, 3, leaf(2), &[], &root));
    }
}
