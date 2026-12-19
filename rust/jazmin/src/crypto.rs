//! All of the library's cryptography (spec 7.1), and the only module that names the cryptography library
//! (aws-lc-rs: docs/design/core-cryptography.md). Nothing here is an algorithm of our own: each function hands its
//! input to the library.
//!
//! A change to this file needs a second reviewer, as `keys.js` and `Crypto.cs` do (docs/CONTRIBUTING.md).

use std::num::NonZeroU32;

use aws_lc_rs::{aead, agreement, constant_time, digest, hkdf, hmac, pbkdf2, signature};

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

/// Random bytes from the library's generator, which the system seeds: the id of a new file (spec 4.1).
pub(crate) fn random_bytes<const N: usize>() -> crate::error::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    aws_lc_rs::rand::fill(&mut bytes).map_err(|_| crate::error::Error::Io(std::io::Error::other("No random bytes could be made")))?;
    Ok(bytes)
}

/// HMAC-SHA256 of `message` under `key`.
pub(crate) fn hmac_sha256(key: &Secret, message: &[u8]) -> [u8; 32] {
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key.bytes()), message);
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

/// SHA-256 of bytes that come a part at a time: of a file too large to hold whole.
pub(crate) struct Sha256(digest::Context);

impl Sha256 {
    pub(crate) fn new() -> Sha256 {
        Sha256(digest::Context::new(&digest::SHA256))
    }

    pub(crate) fn update(&mut self, part: &[u8]) {
        self.0.update(part);
    }

    pub(crate) fn finish(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out.copy_from_slice(self.0.finish().as_ref());
        out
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

struct Length(usize);

impl hkdf::KeyType for Length {
    fn len(&self) -> usize {
        self.0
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
        self.fill(info, &mut out);
        Secret(out)
    }

    /// Output of any length up to 255 hashes for `info`.
    fn fill(&self, info: &[u8], out: &mut [u8]) {
        let info = [info];
        self.0
            .expand(&info, Length(out.len()))
            .and_then(|okm| okm.fill(out))
            .expect("HKDF-SHA256 gives up to 8160 bytes");
    }
}

/// The order of the P-256 group less one, most significant limb last.
const P256_ORDER_LESS_ONE: [u64; 4] = [0xf3b9_cac2_fc63_2550, 0xbce6_faad_a717_9e84, 0xffff_ffff_ffff_ffff, 0xffff_ffff_0000_0000];

/// `(value mod (n - 1)) + 1`, where `value` is a big-endian number and `n` the order of P-256: a private key in
/// `1..n` from uniform bytes (spec 7.6.1). This is whole-number arithmetic, not a cipher: one bit of the value is
/// shifted in at a time and the modulus taken off when the remainder reaches it, chosen with a mask and not a branch
/// so that the steps do not depend on the value.
fn p256_scalar(value: &[u8]) -> Secret {
    let m = P256_ORDER_LESS_ONE;
    // The remainder, with a fifth limb for the bit shifted out of the fourth.
    let mut r = [0u64; 5];
    for byte in value {
        for bit in (0..8).rev() {
            let mut carry = u64::from(byte >> bit & 1);
            for limb in r.iter_mut() {
                let next = *limb >> 63;
                *limb = *limb << 1 | carry;
                carry = next;
            }
            // r - m, kept when it does not borrow.
            let mut less = [0u64; 5];
            let mut borrow = 0u64;
            for i in 0..5 {
                let (d, b1) = r[i].overflowing_sub(if i < 4 { m[i] } else { 0 });
                let (d, b2) = d.overflowing_sub(borrow);
                less[i] = d;
                borrow = u64::from(b1 | b2);
            }
            let keep = borrow.wrapping_sub(1); // all ones when r >= m
            for i in 0..5 {
                r[i] = less[i] & keep | r[i] & !keep;
            }
        }
    }
    // r < n - 1, so r + 1 < n: no carry leaves the fourth limb.
    let mut carry = 1u64;
    for limb in r.iter_mut().take(4) {
        let (sum, over) = limb.overflowing_add(carry);
        *limb = sum;
        carry = u64::from(over);
    }
    let mut out = [0u8; KEY_SIZE];
    for i in 0..4 {
        out[i * 8..i * 8 + 8].copy_from_slice(&r[3 - i].to_be_bytes());
    }
    r.fill(0);
    std::hint::black_box(&r);
    Secret(out)
}

pub(crate) const PUBLIC_KEY_SIZE: usize = 65;
pub(crate) const SIGNATURE_SIZE: usize = 64;

/// The P-256 public key of a private key, as `0x04 || X || Y`. The library multiplies the base point.
fn p256_public(private: &Secret) -> Option<[u8; PUBLIC_KEY_SIZE]> {
    let key = agreement::PrivateKey::from_private_key(&agreement::ECDH_P256, private.bytes()).ok()?;
    key.compute_public_key().ok()?.as_ref().try_into().ok()
}

/// The public key an owner key signs its files with (spec 7.6.1): the private key is derived from the owner key with
/// HKDF-SHA256 (no salt, 48 bytes), so the owner needs no second key. `None` only if the library refuses the key.
pub(crate) fn owner_public_key(owner: &Secret) -> Option<[u8; PUBLIC_KEY_SIZE]> {
    p256_public(&owner_private_key(owner))
}

/// The private key an owner key signs its files with (spec 7.6.1).
fn owner_private_key(owner: &Secret) -> Secret {
    let mut okm = [0u8; 48];
    Derivation::new(owner.bytes(), &[]).fill(b"JAZMIN/1/owner-signing", &mut okm);
    let private = p256_scalar(&okm);
    okm.fill(0);
    std::hint::black_box(&okm);
    private
}

/// Signs `message` as the owner of a file does (spec 7.6.4): ECDSA P-256 / SHA-256 by the library, under the
/// private key of [`owner_public_key`]. Gives that public key (65 bytes) and the signature (64 bytes, r || s), what
/// [`signed_by`] takes. `None` only if the library refuses the key or cannot sign.
pub(crate) fn owner_sign(owner: &Secret, message: &[u8]) -> Option<([u8; PUBLIC_KEY_SIZE], [u8; SIGNATURE_SIZE])> {
    let private = owner_private_key(owner);
    let public = p256_public(&private)?;
    let pair = signature::EcdsaKeyPair::from_private_key_and_public_key(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, private.bytes(), &public).ok()?;
    let signed = pair.sign(&aws_lc_rs::rand::SystemRandom::new(), message).ok()?;
    Some((public, signed.as_ref().try_into().ok()?))
}

/// Whether `signed` (64 bytes, r || s) is the ECDSA P-256 / SHA-256 signature of `message` by `public` (65 bytes).
/// A key that is not a point of the curve gives `false`.
pub(crate) fn signed_by(public: &[u8], message: &[u8], signed: &[u8]) -> bool {
    signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, public)
        .verify(message, signed)
        .is_ok()
}

/// The curves of the publisher certificates' keys (spec 6.9.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Curve {
    P256,
    P384,
}

/// The hashes a publisher certificate's signature uses (spec 6.9.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hash {
    Sha256,
    Sha384,
}

/// Whether `signed`, an ECDSA signature in DER (X9.62), is the signature of `message` with `hash` by `point`, a
/// public key of `curve` as a certificate holds it. A point not on the curve, or a signature that is not DER, gives
/// `false`.
pub(crate) fn ecdsa_verifies(curve: Curve, hash: Hash, point: &[u8], message: &[u8], signed: &[u8]) -> bool {
    let algorithm = match (curve, hash) {
        (Curve::P256, Hash::Sha256) => &signature::ECDSA_P256_SHA256_ASN1,
        (Curve::P256, Hash::Sha384) => &signature::ECDSA_P256_SHA384_ASN1,
        (Curve::P384, Hash::Sha256) => &signature::ECDSA_P384_SHA256_ASN1,
        (Curve::P384, Hash::Sha384) => &signature::ECDSA_P384_SHA384_ASN1,
    };
    signature::UnparsedPublicKey::new(algorithm, point).verify(message, signed).is_ok()
}

/// Whether `signed`, an ECDSA signature as `r || s` (IEEE P1363: JWS `ES256`, and the signatures of a publisher
/// block), is the SHA-256 signature of `message` by `point`. Each half is as long as the curve's field; the pair is
/// handed to the library in DER, which it takes for every curve.
pub(crate) fn ecdsa_fixed_verifies(curve: Curve, point: &[u8], message: &[u8], signed: &[u8]) -> bool {
    let size = match curve {
        Curve::P256 => 32,
        Curve::P384 => 48,
    };
    if signed.len() != 2 * size {
        return false;
    }
    // Each half as a DER INTEGER: no leading zeros, and a zero byte before a high bit (the number is not negative).
    let integer = |half: &[u8]| {
        let start = half.iter().position(|b| *b != 0).unwrap_or(half.len() - 1);
        let digits = &half[start..];
        let mut out = vec![0x02];
        let pad = usize::from(digits[0] & 0x80 != 0);
        out.push((digits.len() + pad) as u8);
        out.extend(std::iter::repeat_n(0, pad));
        out.extend_from_slice(digits);
        out
    };
    let (r, s) = (integer(&signed[..size]), integer(&signed[size..]));
    let length = r.len() + s.len();
    let mut der = vec![0x30];
    if length >= 0x80 {
        der.push(0x81);
    }
    der.push(length as u8);
    der.extend(r);
    der.extend(s);
    ecdsa_verifies(curve, Hash::Sha256, point, message, &der)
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

/// Seals with AES-256-GCM (spec 7.1) under a nonce of 12 new random bytes, with associated data: gives
/// `nonce (12) || ciphertext || tag (16)`, what [`open`] takes. A key seals one section, and a few of them
/// once more in each append, so a random nonce is not used twice with it (spec 7.5).
pub(crate) fn seal(key: &Secret, plain: &[u8], associated: &[u8]) -> crate::error::Result<Vec<u8>> {
    let failed = || crate::error::Error::Io(std::io::Error::other("A section could not be encrypted"));
    let nonce = random_bytes::<NONCE_SIZE>()?;
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, key.bytes()).map_err(|_| failed())?);
    let mut out = Vec::with_capacity(NONCE_SIZE + plain.len() + TAG_SIZE);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(plain);
    let tag = key
        .seal_in_place_separate_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::from(associated), &mut out[NONCE_SIZE..])
        .map_err(|_| failed())?;
    out.extend_from_slice(tag.as_ref());
    Ok(out)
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

    #[test]
    fn what_is_sealed_opens_with_its_key_and_associated_data_only() {
        let (key, other) = (Secret::new([7; KEY_SIZE]), Secret::new([8; KEY_SIZE]));
        for plain in [&b""[..], b"a", &[0x5a; 1000]] {
            let sealed = seal(&key, plain, b"about").unwrap();
            assert_eq!(sealed.len(), NONCE_SIZE + plain.len() + TAG_SIZE);
            assert_eq!(open(&key, &sealed, b"about").as_deref(), Some(plain));
            assert_eq!(open(&other, &sealed, b"about"), None);
            assert_eq!(open(&key, &sealed, b"About"), None);
            assert_eq!(open(&key, &sealed, b""), None);
            // Any byte changed, in the nonce, the ciphertext or the tag, and it does not open.
            for at in [0, NONCE_SIZE - 1, NONCE_SIZE, sealed.len() - TAG_SIZE, sealed.len() - 1] {
                let mut changed = sealed.clone();
                changed[at.min(sealed.len() - 1)] ^= 1;
                assert_eq!(open(&key, &changed, b"about"), None, "{at}");
            }
            assert_eq!(open(&key, &sealed[..sealed.len() - 1], b"about"), None);
            // A new nonce each time: the same bytes sealed twice are not the same bytes, and the plain text is not in them.
            let again = seal(&key, plain, b"about").unwrap();
            assert_ne!(again[..NONCE_SIZE], sealed[..NONCE_SIZE]);
            assert_ne!(again, sealed);
            if plain.len() > 16 {
                assert!(!sealed.windows(16).any(|window| window == &plain[..16]));
            }
        }
    }

    /// AES-256-GCM as its standard has it (NIST SP 800-38D; test case 14 of the GCM specification: a key and a nonce
    /// of zeros, one block of zeros): what [`open`] takes is what another implementation sealed.
    #[test]
    fn open_takes_what_the_standard_seals() {
        let key = Secret::new([0; KEY_SIZE]);
        let hex = |text: &str| {
            (0..text.len() / 2)
                .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
                .collect::<Vec<u8>>()
        };
        let mut payload = vec![0u8; NONCE_SIZE];
        payload.extend(hex("cea7403d4d606b6e074ec5d3baf39d18"));
        payload.extend(hex("d0d1c8a799996bf0265b98b5d48ab919"));
        assert_eq!(open(&key, &payload, b"").as_deref(), Some(&[0u8; 16][..]));
    }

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
    fn a_private_key_from_uniform_bytes() {
        // (value mod (n - 1)) + 1, each worked out with another library's whole numbers (Node's BigInt).
        let n_less_one = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632550";
        let n_less_two = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc63254f";
        for (value, scalar) in [
            ("ff".repeat(48), "431905529c0166ce652e96b7ccca0a9a679b73e29ad16947f01cf012fc632550".to_owned()),
            (format!("{}05", "00".repeat(47)), format!("{}06", "00".repeat(31))),
            ("00".repeat(48), format!("{}01", "00".repeat(31))),
            // The modulus itself is 0, so 1; one less is the largest remainder, so the largest key, n - 1.
            (format!("{}{n_less_one}", "00".repeat(16)), format!("{}01", "00".repeat(31))),
            (format!("{}{n_less_two}", "00".repeat(16)), n_less_one.to_owned()),
            (
                "0123456789abcdef".repeat(6),
                "004c57a1ee7d296a73796de86a6ee7b829b0e4e16c7f88a2753db730c7cae840".to_owned(),
            ),
        ] {
            assert_eq!(p256_scalar(&hex(&value)).bytes(), hex(&scalar), "{value}");
        }
    }

    #[test]
    fn the_public_key_of_a_private_key() {
        // 1 gives the base point of P-256 (FIPS 186-5, SP 800-186).
        let mut one = [0u8; 32];
        one[31] = 1;
        assert_eq!(
            p256_public(&Secret::new(one)).unwrap().to_vec(),
            hex(concat!(
                "04",
                "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
                "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"
            ))
        );
        // Another key, with the point Node's createECDH gives for it.
        let private = Secret::new(hex("004c57a1ee7d296a73796de86a6ee7b829b0e4e16c7f88a2753db730c7cae840").try_into().unwrap());
        assert_eq!(
            p256_public(&private).unwrap().to_vec(),
            hex(concat!(
                "04",
                "7514de116e3608940aac007bcb3fa9013cefd9bb509396ea487aff845c348652",
                "b6ebc53f8eea4fd72e2491e0bb9458a9d3e1cb64c85b90388e5cb14654b7fd18"
            ))
        );
        // Zero is not a private key.
        assert!(p256_public(&Secret::new([0; 32])).is_none());
    }

    #[test]
    fn ecdsa_p256_of_rfc_6979() {
        // RFC 6979, appendix A.2.5: the key's public point, and its signature of "sample" with SHA-256.
        let public = hex(concat!(
            "04",
            "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6",
            "7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299"
        ));
        let signed = hex(concat!(
            "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716",
            "f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"
        ));
        assert!(signed_by(&public, b"sample", &signed));
        assert!(!signed_by(&public, b"simple", &signed));
        let mut changed = signed.clone();
        changed[40] ^= 1;
        assert!(!signed_by(&public, b"sample", &changed));
        assert!(!signed_by(&public, b"sample", &signed[..63]));
        // Not a point of the curve, and not a key at all.
        let mut off = public.clone();
        off[64] ^= 1;
        assert!(!signed_by(&off, b"sample", &signed));
        assert!(!signed_by(&[], b"sample", &signed));
        // The same signature through the publisher's path: r || s turned into DER (both halves have their high bit set,
        // so each takes a zero byte first), and the DER itself.
        assert!(ecdsa_fixed_verifies(Curve::P256, &public, b"sample", &signed));
        assert!(!ecdsa_fixed_verifies(Curve::P256, &public, b"simple", &signed));
        assert!(!ecdsa_fixed_verifies(Curve::P256, &public, b"sample", &changed));
        assert!(!ecdsa_fixed_verifies(Curve::P256, &public, b"sample", &signed[..63]));
        assert!(!ecdsa_fixed_verifies(Curve::P384, &public, b"sample", &signed));
        let mut der = vec![0x30, 0x46, 0x02, 0x21, 0x00];
        der.extend(&signed[..32]);
        der.extend([0x02, 0x21, 0x00]);
        der.extend(&signed[32..]);
        assert!(ecdsa_verifies(Curve::P256, Hash::Sha256, &public, b"sample", &der));
        assert!(!ecdsa_verifies(Curve::P256, Hash::Sha384, &public, b"sample", &der));
        assert!(!ecdsa_verifies(Curve::P256, Hash::Sha256, &public, b"sample", &signed));
    }

    /// What an owner key signs is accepted under its public key, and under no other key and for no other message.
    #[test]
    fn what_an_owner_signs_is_signed_by_its_public_key() {
        let (owner, other) = (Secret::new([3; KEY_SIZE]), Secret::new([4; KEY_SIZE]));
        let (public, signed) = owner_sign(&owner, b"JAZMIN/1/signature and the rest").unwrap();
        assert_eq!(Some(public), owner_public_key(&owner));
        assert_eq!((public.len(), signed.len(), public[0]), (PUBLIC_KEY_SIZE, SIGNATURE_SIZE, 4));
        assert!(signed_by(&public, b"JAZMIN/1/signature and the rest", &signed));
        assert!(!signed_by(&public, b"JAZMIN/1/signature and the rest.", &signed));
        assert!(!signed_by(&public, b"", &signed));
        assert!(!signed_by(&owner_public_key(&other).unwrap(), b"JAZMIN/1/signature and the rest", &signed));
        let mut changed = signed;
        changed[SIGNATURE_SIZE - 1] ^= 1;
        assert!(!signed_by(&public, b"JAZMIN/1/signature and the rest", &changed));
        // Another owner signs with another key; the same owner with the same key each time.
        let (other_public, other_signed) = owner_sign(&other, b"JAZMIN/1/signature and the rest").unwrap();
        assert_ne!(other_public, public);
        assert!(!signed_by(&public, b"JAZMIN/1/signature and the rest", &other_signed));
        let (again, signed_again) = owner_sign(&owner, b"another message").unwrap();
        assert_eq!(again, public);
        assert!(signed_by(&public, b"another message", &signed_again));
        assert!(!signed_by(&public, b"JAZMIN/1/signature and the rest", &signed_again));
    }

    #[test]
    fn secrets_are_compared_whole_and_never_printed() {
        assert!(same(b"abcd", b"abcd") && !same(b"abcd", b"abce") && !same(b"abcd", b"abc"));
        assert_eq!(format!("{:?}", Secret::new([0x41; 32])), "Secret(..)");
    }
}
