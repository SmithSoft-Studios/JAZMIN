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

/// A plain file's quick whole-file check of one section (spec 4.3): its CRC-32 and envelope, without
/// decompressing it. The codec must be known and, when the payload is stored as it is, its stored length must
/// match the length the envelope gives; a compressed section's decompressed length is not in its CRC-32, so a
/// change to it is left to the query that reads the section. Several times faster than [`decode_section`].
pub(crate) fn check_quick(section: &[u8], id: &str) -> Result<()> {
    let opened = open_section(section, id, None)?; // checks the CRC-32; does not decompress
    match opened.codec {
        0 if opened.raw_length != opened.body.len() => Err(bad(format!("Section '{id}' has the wrong decompressed length"))),
        0..=2 => Ok(()),
        other => Err(bad(format!("Section '{id}': unsupported codec id {other}"))),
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

/// The most bytes DEFLATE gives for each byte of its stream: 258 for a match of two bits (RFC 1951).
const DEFLATE_MOST: usize = 1032;

/// The longest payload that memory is set aside for before it is unpacked. A chunk of a table is about 1 MiB as a
/// writer makes it, unless it is told otherwise.
const ONE_BUFFER_MOST: usize = 16 << 20;

/// Whether memory for a payload of `raw_length`, as the envelope says, is set aside before its stream is unpacked.
/// Not when a DEFLATE stream of that length is too short to give that many bytes, and not for a very long payload:
/// memory is then taken as the payload is unpacked, as it was before, so a file never has more set aside on the
/// word of its envelope than `ONE_BUFFER_MOST`, nor more than `DEFLATE_MOST` times the bytes it holds.
fn one_buffer(raw_length: usize, stream: usize) -> bool {
    raw_length <= ONE_BUFFER_MOST && raw_length <= stream.saturating_mul(DEFLATE_MOST)
}

/// `length`: the bytes of memory that are about to be set aside for a payload. Tests note the most asked for.
fn set_aside(length: usize) -> usize {
    #[cfg(test)]
    tests::MOST_SET_ASIDE.with(|most| most.set(most.get().max(length)));
    length
}

impl Opened<'_> {
    /// The raw payload, its length checked; `None` when it is `body` itself, which is not compressed.
    pub(crate) fn unpacked(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let failed = || bad(format!("Section '{id}' could not be decompressed"));
        let raw = match self.codec {
            0 => None,
            // The length is known, so the payload is inflated into one buffer of that length, in one pass: a vector
            // that grows is filled, copied to one twice as long and filled again, several times over.
            1 if one_buffer(self.raw_length, self.body.len()) => {
                let mut raw = vec![0u8; set_aside(self.raw_length)];
                let written =
                    miniz_oxide::inflate::decompress_slice_iter_to_slice(&mut raw, std::iter::once(&self.body[..]), false, false).map_err(|_| failed())?;
                raw.truncate(written);
                Some(raw)
            }
            1 => Some(miniz_oxide::inflate::decompress_to_vec_with_limit(&self.body, self.raw_length).map_err(|_| failed())?),
            2 => {
                // Room for the payload by the same rule: a vector that grows is copied each time it does.
                let room = one_buffer(self.raw_length, self.body.len());
                let mut out = Vec::with_capacity(set_aside(if room { self.raw_length + 1 } else { 0 }));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A section with no key: the envelope (spec 4.3), then `body`.
    fn section(codec: u8, raw_length: usize, body: &[u8]) -> Vec<u8> {
        let mut section = vec![codec, 0, 0, 0];
        section.extend((raw_length as u32).to_le_bytes());
        section.extend((body.len() as u32).to_le_bytes());
        section.extend(crc32(body).to_le_bytes());
        section.extend(body);
        section
    }

    fn deflated(raw: &[u8]) -> Vec<u8> {
        miniz_oxide::deflate::compress_to_vec(raw, 6)
    }

    fn said(result: Result<Vec<u8>>) -> String {
        match result {
            Err(Error::Format(message)) => message,
            other => panic!("not a format error: {:?}", other.map(|raw| raw.len())),
        }
    }

    fn said_quick(result: Result<()>) -> String {
        match result {
            Err(Error::Format(message)) => message,
            other => panic!("not a format error: {other:?}"),
        }
    }

    #[test]
    fn the_quick_check_skips_decompression() {
        // A good section, compressed or not: the quick check and the full decode both accept it.
        for raw in payloads() {
            let what = format!("{} bytes", raw.len());
            assert!(check_quick(&section(1, raw.len(), &deflated(&raw)), "s").is_ok(), "{what}, deflate");
            let plain = section(0, raw.len(), &raw);
            assert!(check_quick(&plain, "s").is_ok() && decode_section(&plain, "s", None).is_ok(), "{what}, stored");
        }
        let raw = b"id,name\r\n1,Ann\r\n".repeat(5000);
        let body = deflated(&raw);
        // Caught by both the quick check and the full decode: a changed payload byte (its CRC-32)...
        let mut crc = section(1, raw.len(), &body);
        crc[ENVELOPE_SIZE + 20] ^= 1;
        assert_eq!(said_quick(check_quick(&crc, "s")), "Section 's' failed its CRC-32 check");
        assert_eq!(said(decode_section(&crc, "s", None)), "Section 's' failed its CRC-32 check");
        // ...and an unknown codec (the codec byte is not in the CRC-32, so the payload still matches it).
        let codec = section(7, raw.len(), &body);
        assert_eq!(said_quick(check_quick(&codec, "s")), "Section 's': unsupported codec id 7");
        assert_eq!(said(decode_section(&codec, "s", None)), "Section 's': unsupported codec id 7");
        // Caught only by the full decode: a changed decompressed length in a compressed section's envelope, which no
        // CRC-32 covers. The quick check leaves it to the query that reads the section.
        let wrong = section(1, raw.len() + 1, &body);
        assert!(check_quick(&wrong, "s").is_ok(), "quick leaves a compressed section's decompressed length");
        assert_eq!(said(decode_section(&wrong, "s", None)), "Section 's' has the wrong decompressed length");
        // An uncompressed section whose stored length is not its decompressed length: caught by both.
        let plain_wrong = section(0, 6, b"plain");
        assert_eq!(said_quick(check_quick(&plain_wrong, "s")), "Section 's' has the wrong decompressed length");
        assert_eq!(said(decode_section(&plain_wrong, "s", None)), "Section 's' has the wrong decompressed length");
    }

    /// Payloads of many shapes: none, one byte, text, bytes that do not compress, and long runs, which compress to
    /// about a thousandth.
    fn payloads() -> Vec<Vec<u8>> {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut noise = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        };
        vec![
            Vec::new(),
            vec![7],
            b"id,name\r\n1,Ann\r\n".repeat(5000),
            (0..70_000).map(|_| noise()).collect(),
            vec![0u8; 1 << 20],
            vec![0u8; 3_000_001],
            (0..400_000u32).flat_map(|n| (n / 7).to_le_bytes()).collect(),
        ]
    }

    #[test]
    fn a_compressed_section_gives_its_payload() {
        for raw in payloads() {
            let body = deflated(&raw);
            let what = format!("{} bytes from {}", raw.len(), body.len());
            assert_eq!(decode_section(&section(1, raw.len(), &body), "s", None).unwrap(), raw, "{what}");
            // Bytes after the end of the stream are passed over, as before.
            let mut longer = body.clone();
            longer.extend(b"more");
            assert_eq!(
                decode_section(&section(1, raw.len(), &longer), "s", None).unwrap(),
                raw,
                "{what}, bytes after it"
            );
        }
        // Not compressed: the payload is the body.
        assert_eq!(decode_section(&section(0, 5, b"plain"), "s", None).unwrap(), b"plain");
    }

    #[test]
    fn a_payload_that_is_not_as_long_as_its_envelope_says_is_refused() {
        for raw in payloads().into_iter().filter(|raw| !raw.is_empty()) {
            let body = deflated(&raw);
            let n = raw.len();
            // Longer than the length given: refused when the length is reached, however long the payload is.
            for given in [0, 1, n / 2, n - 1].into_iter().filter(|given| *given < n) {
                let gave = said(decode_section(&section(1, given, &body), "s", None));
                assert_eq!(gave, "Section 's' could not be decompressed", "{n} bytes, {given} given");
            }
            // Shorter: also where the length given is more than a stream of these bytes could give.
            for given in [n + 1, n + 70_000, n * 3, body.len() * 1032 + 1, body.len() * 5000, u32::MAX as usize] {
                if given == n || given > u32::MAX as usize {
                    continue;
                }
                let gave = said(decode_section(&section(1, given, &body), "s", None));
                assert_eq!(gave, "Section 's' has the wrong decompressed length", "{n} bytes, {given} given");
            }
        }
        assert_eq!(
            said(decode_section(&section(0, 6, b"plain"), "s", None)),
            "Section 's' has the wrong decompressed length"
        );
    }

    #[test]
    fn a_stream_that_is_damaged_or_cut_short_is_refused() {
        for raw in payloads().into_iter().filter(|raw| raw.len() > 1) {
            let body = deflated(&raw);
            for cut in [1, 2, body.len() / 2, body.len() - 1].into_iter().filter(|cut| *cut < body.len()) {
                let gave = said(decode_section(&section(1, raw.len(), &body[..cut]), "s", None));
                assert_eq!(gave, "Section 's' could not be decompressed", "{} bytes, cut to {cut}", raw.len());
            }
        }
        // A block type that is none (the three bits 1, 1, 1).
        assert_eq!(
            said(decode_section(&section(1, 100, &[0x07, 0, 0, 0]), "s", None)),
            "Section 's' could not be decompressed"
        );
        assert_eq!(said(decode_section(&section(1, 100, &[]), "s", None)), "Section 's' could not be decompressed");
        assert_eq!(said(decode_section(&section(9, 5, b"plain"), "s", None)), "Section 's': unsupported codec id 9");
    }

    /// Brotli streams (codec 2), made by Node's zlib: each payload and its stream.
    fn brotli() -> Vec<(Vec<u8>, Vec<u8>)> {
        let hex = |text: &str| -> Vec<u8> {
            (0..text.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
                .collect()
        };
        vec![
            (
                b"id,name\r\n1,Ann\r\n".repeat(200),
                hex("1b7f0cf81d078edbb0af5e02b1d558b55b4c5ad0540823eb0696b236f1600ca00a01c057871c00"),
            ),
            // 300,000 bytes from 14: more than DEFLATE gives, so no room is set aside for it.
            (vec![0u8; 300_000], hex("5bdf93847f02201e0b0432170900")),
            (vec![7], hex("0b00800703")),
        ]
    }

    #[test]
    fn a_brotli_section_gives_its_payload_and_is_refused_as_before() {
        for (raw, body) in brotli() {
            let n = raw.len();
            assert_eq!(decode_section(&section(2, n, &body), "s", None).unwrap(), raw, "{n} bytes");
            // A payload that is longer or shorter than the length given.
            for given in [0, n / 2, n - 1, n + 1, n * 3, body.len() * 1032 + 1, u32::MAX as usize] {
                if given == n {
                    continue;
                }
                let gave = said(decode_section(&section(2, given, &body), "s", None));
                assert_eq!(gave, "Section 's' has the wrong decompressed length", "{n} bytes, {given} given");
            }
            // A stream that is cut short.
            for cut in [0, 1, body.len() - 1] {
                let gave = said(decode_section(&section(2, n, &body[..cut]), "s", None));
                assert_eq!(gave, "Section 's' could not be decompressed", "{n} bytes, cut to {cut}");
            }
        }
    }

    thread_local! {
        /// The most memory `unpacked` set aside for a payload before unpacking it, in this test's thread.
        pub(super) static MOST_SET_ASIDE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The most memory set aside for a payload while `run` runs.
    fn most_set_aside(run: impl FnOnce()) -> usize {
        MOST_SET_ASIDE.with(|most| most.set(0));
        run();
        MOST_SET_ASIDE.with(std::cell::Cell::get)
    }

    #[test]
    fn a_section_has_no_more_memory_set_aside_than_its_stream_can_fill() {
        let text = b"id,name\r\n1,Ann\r\n".repeat(5000);
        let body = deflated(&text);
        // A payload its stream can give: one buffer of its length.
        assert_eq!(
            most_set_aside(|| drop(decode_section(&section(1, text.len(), &body), "s", None).unwrap())),
            text.len()
        );
        // A length the stream cannot give, whatever the envelope says: nothing is set aside on its word.
        for given in [body.len() * 1032 + 1, 200 << 20, u32::MAX as usize] {
            let most = most_set_aside(|| assert!(decode_section(&section(1, given, &body), "s", None).is_err()));
            assert_eq!(most, 0, "{given} given for a stream of {}", body.len());
        }
        // A very long payload: read as before, with memory taken as it is unpacked.
        let long = vec![0u8; (16 << 20) + 1];
        let stream = deflated(&long);
        assert!(long.len() <= stream.len() * DEFLATE_MOST, "a stream of {} could give it", stream.len());
        let mut read = Vec::new();
        assert_eq!(
            most_set_aside(|| read = decode_section(&section(1, long.len(), &stream), "s", None).unwrap()),
            0
        );
        assert!(read == long, "the payload of 16 MiB and a byte");
        // At 16 MiB: one buffer.
        let most = most_set_aside(|| read = decode_section(&section(1, 16 << 20, &deflated(&long[1..])), "s", None).unwrap());
        assert_eq!((most, read.len()), (16 << 20, 16 << 20));

        // Brotli by the same rule, with room for the one byte more that shows a payload is too long.
        let (text, body) = brotli().remove(0);
        assert_eq!(
            most_set_aside(|| drop(decode_section(&section(2, text.len(), &body), "s", None).unwrap())),
            text.len() + 1
        );
        let (runs, body) = brotli().remove(1);
        assert_eq!(most_set_aside(|| drop(decode_section(&section(2, runs.len(), &body), "s", None).unwrap())), 0);
        for given in [body.len() * 1032 + 1, u32::MAX as usize] {
            assert_eq!(
                most_set_aside(|| assert!(decode_section(&section(2, given, &body), "s", None).is_err())),
                0,
                "{given} given"
            );
        }
    }

    #[test]
    fn memory_is_set_aside_only_for_a_length_the_stream_can_give() {
        // One buffer for a payload its stream can give, up to 16 MiB.
        assert!(one_buffer(0, 0));
        assert!(one_buffer(200_000, 48_000));
        assert!(one_buffer(1032, 1));
        assert!(one_buffer(16 << 20, 1 << 20));
        // Not for more than DEFLATE gives for these bytes, nor for more than 16 MiB.
        assert!(!one_buffer(1, 0));
        assert!(!one_buffer(1033, 1));
        assert!(!one_buffer(u32::MAX as usize, 20));
        assert!(!one_buffer((16 << 20) + 1, 1 << 20));
        assert!(!one_buffer(u32::MAX as usize, usize::MAX));
        // The payloads of the tests above take both ways: long runs, which compress to about a thousandth, among them.
        let ways: Vec<bool> = payloads().iter().map(|raw| one_buffer(raw.len(), deflated(raw).len())).collect();
        assert!(ways.iter().filter(|one| **one).count() >= 5, "{ways:?}");
        // The most DEFLATE gives: no stream of these lengths gave more than 1,032 times its length.
        for raw in payloads().into_iter().filter(|raw| !raw.is_empty()) {
            assert!(raw.len() <= deflated(&raw).len() * DEFLATE_MOST, "{} from {}", raw.len(), deflated(&raw).len());
        }
    }
}
