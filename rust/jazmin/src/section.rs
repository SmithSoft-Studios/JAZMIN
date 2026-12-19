//! The section envelope (spec 4.3): every section is 16 bytes, then a payload that may be compressed.

use std::io::Read;

use crate::bytes::{crc32, u32_at};
use crate::crypto::{self, Secret};
use crate::error::{bad, Error, Result};

pub(crate) const ENVELOPE_SIZE: usize = 16;

/// The payload length an envelope gives.
pub(crate) fn payload_length(section: &[u8]) -> u32 {
    u32_at(section, 8)
}

/// What opens a section of an encrypted file: its key, and the file's id for the associated data.
pub(crate) struct Seal<'a> {
    pub key: &'a Secret,
    pub file_id: &'a [u8; 16],
}

/// The raw payload of a section: its CRC-32 checked, opened with `seal` in an encrypted file, decompressed, and its
/// length checked. Memory is bounded by the length the envelope gives: a compressed payload that would grow past it
/// is refused.
///
/// A section that its key does not open is a key error: the wrong key or password, or a file that was changed.
pub(crate) fn decode_section(section: &[u8], id: &str, seal: Option<Seal>) -> Result<Vec<u8>> {
    let opened = open_section(section, id, seal)?;
    match opened.unpacked(id)? {
        Some(raw) => Ok(raw),
        None => Ok(opened.body.into_owned()),
    }
}

/// A section's payload, opened but still compressed as it was stored.
pub(crate) struct Opened<'a> {
    /// The envelope's codec: 0 for a payload that is not compressed.
    pub codec: u8,
    pub body: std::borrow::Cow<'a, [u8]>,
    raw_length: usize,
}

/// A section with its CRC-32 checked, opened with `seal` in an encrypted file: see [`decode_section`].
pub(crate) fn open_section<'a>(section: &'a [u8], id: &str, seal: Option<Seal>) -> Result<Opened<'a>> {
    if section.len() < ENVELOPE_SIZE {
        return Err(bad(format!("Section '{id}' is truncated")));
    }
    let codec = section[0];
    let encrypted = section[1] & 1 != 0;
    let raw_length = u32_at(section, 4) as usize;
    let payload = u32_at(section, 8) as usize;
    let body = &section[ENVELOPE_SIZE..];
    if body.len() < payload {
        return Err(bad(format!("Section '{id}' is truncated")));
    }
    let body = &body[..payload];
    if crc32(body) != u32_at(section, 12) {
        return Err(bad(format!("Section '{id}' failed its CRC-32 check")));
    }
    let body = match seal {
        Some(seal) => {
            if !encrypted {
                // Refused, or a section of an encrypted file could be swapped for one anybody can write (spec 7.5).
                return Err(bad(format!("Section '{id}' is not encrypted but the file is")));
            }
            // Spec 7.4: the file, the envelope's codec, flags and raw length, and the section's name.
            let associated = [&seal.file_id[..], &section[..8], id.as_bytes()].concat();
            crypto::open(seal.key, body, &associated)
                .ok_or_else(|| Error::Key("Decryption failed - wrong key or password, or the file was changed".into()))?
                .into()
        }
        // All the sections of a file with no key are stored as they are: the flag is damage.
        None if encrypted => return Err(bad(format!("Section '{id}' is marked as encrypted but the file is not"))),
        None => body.into(),
    };
    Ok(Opened { codec, body, raw_length })
}

impl Opened<'_> {
    /// The raw payload, its length checked; `None` when it is `body` itself, which is not compressed.
    pub(crate) fn unpacked(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let failed = || bad(format!("Section '{id}' could not be decompressed"));
        let raw = match self.codec {
            0 => None,
            1 => Some(miniz_oxide::inflate::decompress_to_vec_with_limit(&self.body, self.raw_length).map_err(|_| failed())?),
            2 => {
                let mut out = Vec::new();
                // One byte more than expected is enough to know that the payload is too long.
                brotli_decompressor::Decompressor::new(&self.body[..], 4096)
                    .take(self.raw_length as u64 + 1)
                    .read_to_end(&mut out)
                    .map_err(|_| failed())?;
                Some(out)
            }
            other => return Err(bad(format!("Section '{id}': unsupported codec id {other}"))),
        };
        if raw.as_ref().map_or(self.body.len(), Vec::len) != self.raw_length {
            return Err(bad(format!("Section '{id}' has the wrong decompressed length")));
        }
        Ok(raw)
    }
}
