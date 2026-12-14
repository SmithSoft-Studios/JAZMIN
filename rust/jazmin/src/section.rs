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
    let opened;
    let body = match seal {
        Some(seal) => {
            if !encrypted {
                // Refused, or a section of an encrypted file could be swapped for one anybody can write (spec 7.5).
                return Err(bad(format!("Section '{id}' is not encrypted but the file is")));
            }
            // Spec 7.4: the file, the envelope's codec, flags and raw length, and the section's name.
            let associated = [&seal.file_id[..], &section[..8], id.as_bytes()].concat();
            opened = crypto::open(seal.key, body, &associated)
                .ok_or_else(|| Error::Key("Decryption failed - wrong key or password, or the file was changed".into()))?;
            &opened[..]
        }
        // All the sections of a file with no key are stored as they are: the flag is damage.
        None if encrypted => return Err(bad(format!("Section '{id}' is marked as encrypted but the file is not"))),
        None => body,
    };
    let failed = || bad(format!("Section '{id}' could not be decompressed"));
    let raw = match codec {
        0 => body.to_vec(),
        1 => miniz_oxide::inflate::decompress_to_vec_with_limit(body, raw_length).map_err(|_| failed())?,
        2 => {
            let mut out = Vec::new();
            // One byte more than expected is enough to know that the payload is too long.
            brotli_decompressor::Decompressor::new(body, 4096)
                .take(raw_length as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|_| failed())?;
            out
        }
        other => return Err(bad(format!("Section '{id}': unsupported codec id {other}"))),
    };
    if raw.len() != raw_length {
        return Err(bad(format!("Section '{id}' has the wrong decompressed length")));
    }
    Ok(raw)
}
