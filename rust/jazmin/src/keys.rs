//! Keys as text (spec 7.2), and the keys of a file encrypted with a key or a password (spec 7.3, 7.4).

use crate::crypto::{self, Derivation, Secret, KEY_SIZE};
use crate::error::{Error, Result};

const KEY_PREFIX: &str = "jzk1-";
const ACCESS_PREFIX: &str = "jza1-";
const CHECKSUM_SIZE: usize = 4;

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

/// The keyring group that keys a section (spec 7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Data,
    Index,
    Files,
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
    }
}
