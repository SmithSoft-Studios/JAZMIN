//! All of the library's cryptography (spec 7.1), and the only module that names the cryptography library
//! (aws-lc-rs: docs/design/core-cryptography.md). Nothing here is an algorithm of our own: each function hands its
//! input to the library.
//!
//! A change to this file needs a second reviewer, as `keys.js` and `Crypto.cs` do (docs/CONTRIBUTING.md).

use std::num::NonZeroU32;

use aws_lc_rs::{aead, constant_time, digest, hkdf, pbkdf2};

pub(crate) const KEY_SIZE: usize = 32;
const NONCE_SIZE: usize = 12;
const TAG_SIZE: usize = 16;

/// 32 secret bytes: a master key, or a key derived from one. Never printed; cleared when dropped (as far as the
/// compiler allows: the bytes are overwritten, which it is told not to remove).
pub(crate) struct Secret([u8; KEY_SIZE]);

impl Secret {
    pub(crate) fn new(bytes: [u8; KEY_SIZE]) -> Secret {
        Secret(bytes)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&self.0);
    }
}

/// SHA-256 of the parts, one after the other.
pub(crate) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut context = digest::Context::new(&digest::SHA256);
    for part in parts {
        context.update(part);
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(context.finish().as_ref());
    out
}

/// Whether two byte strings are equal, in a time that does not depend on where they differ.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    constant_time::verify_slices_are_equal(a, b).is_ok()
}

struct KeyLength;

impl hkdf::KeyType for KeyLength {
    fn len(&self) -> usize {
        KEY_SIZE
    }
}

/// HKDF-SHA256 (RFC 5869) from one secret and salt: the extract step is done once, and each key is one expand step.
pub(crate) struct Derivation(hkdf::Prk);

impl Derivation {
    pub(crate) fn new(secret: &[u8], salt: &[u8]) -> Derivation {
        Derivation(hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(secret))
    }

    /// The 32-byte key for `info`.
    pub(crate) fn key(&self, info: &[u8]) -> Secret {
        let mut out = [0u8; KEY_SIZE];
        let info = [info];
        self.0
            .expand(&info, KeyLength)
            .and_then(|okm| okm.fill(&mut out))
            .expect("HKDF-SHA256 gives 32 bytes");
        Secret(out)
    }
}

impl std::fmt::Debug for Derivation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Derivation(..)")
    }
}

/// A master key from a password: PBKDF2-HMAC-SHA256 (spec 7.2). The caller has checked `iterations` against the
/// limits readers accept.
pub(crate) fn password_key(password: &str, salt: &[u8], iterations: NonZeroU32) -> Secret {
    let mut out = [0u8; KEY_SIZE];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, iterations, salt, password.as_bytes(), &mut out);
    Secret(out)
}

/// Opens an AES-256-GCM payload, `nonce (12) || ciphertext || tag (16)`, with its associated data. `None` when the
/// key is not the one it was sealed with, or the payload or the associated data was changed.
pub(crate) fn open(key: &Secret, payload: &[u8], associated: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < NONCE_SIZE + TAG_SIZE {
        return None;
    }
    let (nonce, sealed) = payload.split_at(NONCE_SIZE);
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, key.bytes()).ok()?);
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce).ok()?;
    let mut buffer = sealed.to_vec();
    let length = key.open_in_place(nonce, aead::Aad::from(associated), &mut buffer).ok()?.len();
    buffer.truncate(length);
    Some(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn sha256_of_abc() {
        // FIPS 180-4, appendix B.1.
        assert_eq!(
            sha256(&[b"a", b"bc"]).to_vec(),
            hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[test]
    fn hkdf_of_rfc_5869() {
        // Test case 1: the first 32 bytes of its 42-byte output (the first block of the expand step).
        let derivation = Derivation::new(&[0x0b; 22], &hex("000102030405060708090a0b0c"));
        assert_eq!(
            derivation.key(&hex("f0f1f2f3f4f5f6f7f8f9")).bytes(),
            hex("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf")
        );
        // Test case 3: no salt, no info.
        let derivation = Derivation::new(&[0x0b; 22], &[]);
        assert_eq!(
            derivation.key(&[]).bytes(),
            hex("8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d")
        );
    }

    #[test]
    fn pbkdf2_of_rfc_7914() {
        // Section 11: the first 32 bytes of its 64-byte output.
        let key = password_key("passwd", b"salt", NonZeroU32::new(1).unwrap());
        assert_eq!(key.bytes(), hex("55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc"));
    }

    #[test]
    fn aes_256_gcm_opens_what_the_specification_seals() {
        // McGrew and Viega's test case 16 (256-bit key, with associated data), as nonce, ciphertext, tag.
        let key = Secret::new(hex("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308").try_into().unwrap());
        let associated = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let plain = hex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
        let payload = hex(concat!(
            "cafebabefacedbaddecaf888",
            "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662",
            "76fc6ece0f4e1768cddf8853bb2d551b"
        ));
        assert_eq!(open(&key, &payload, &associated), Some(plain));
        // One bit of the ciphertext, of the tag or of the associated data changed, another key, a payload cut short.
        let mut changed = payload.clone();
        changed[20] ^= 1;
        assert_eq!(open(&key, &changed, &associated), None);
        let mut changed = payload.clone();
        *changed.last_mut().unwrap() ^= 0x80;
        assert_eq!(open(&key, &changed, &associated), None);
        assert_eq!(open(&key, &payload, &associated[1..]), None);
        assert_eq!(open(&Secret::new([7; 32]), &payload, &associated), None);
        assert_eq!(open(&key, &payload[..27], &associated), None);
    }

    #[test]
    fn secrets_are_compared_whole_and_never_printed() {
        assert!(same(b"abcd", b"abcd") && !same(b"abcd", b"abce") && !same(b"abcd", b"abc"));
        assert_eq!(format!("{:?}", Secret::new([0x41; 32])), "Secret(..)");
    }
}
