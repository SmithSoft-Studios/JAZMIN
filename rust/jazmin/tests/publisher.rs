//! `verify_publisher` as an app calls it (spec 6.9.8): trusting only the built-in roots, of which there are none yet,
//! so no file is certified. The conformance suite (`tests/conformance.rs`, level `signed`) checks every result with the
//! test roots of `spec/fixtures/publisher`.

use std::path::{Path, PathBuf};

use jazmin::{verify_publisher, verify_publisher_source, PublisherIdentity, PublisherOptions, PublisherStatus, StatusAnswer};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/publisher").join(name)
}

#[test]
fn no_file_is_certified_until_the_roots_are_built_in() {
    for name in ["signed-plain.jzm", "signed-cosigned.jzm", "cross-certified.jzm", "withdrawn.jzm"] {
        let r = verify_publisher(fixture(name), &PublisherOptions::default()).unwrap();
        assert_eq!((r.status, r.reason), (PublisherStatus::Signed, None), "{name}");
        // A signed result says nothing of who signed or what: none of it is verified.
        assert_eq!(r.publisher, PublisherIdentity::default(), "{name}");
        assert_eq!((r.code, r.facts, r.signed_at, r.checked_at), (None, None, None, None), "{name}");
        assert!(r.cosigners.is_empty());
    }
}

#[test]
fn what_comes_before_the_chain_needs_no_root() {
    for (name, status, reason) in [
        ("unsigned.jzm", PublisherStatus::Unsigned, None),
        ("changed-byte.jzm", PublisherStatus::Changed, Some("digest")),
        ("changed-gap.jzm", PublisherStatus::Changed, Some("coverage")),
        ("changed-trailing-byte.jzm", PublisherStatus::NotVerified, Some("not-a-valid-file")),
        ("invalid-block-crc.jzm", PublisherStatus::Invalid, Some("block")),
        ("stripped-algorithm.jzm", PublisherStatus::Invalid, Some("algorithms")),
    ] {
        let r = verify_publisher(fixture(name), &PublisherOptions::default()).unwrap();
        assert_eq!((r.status, r.reason), (status, reason), "{name}");
    }
    assert_eq!(PublisherStatus::Unsigned.name(), "none");
    assert_eq!(PublisherStatus::NotVerified.name(), "not-verified");
}

#[test]
fn a_path_and_the_bytes_give_the_same() {
    let path = fixture("signed-password.jzm");
    let from_path = verify_publisher(&path, &PublisherOptions::default()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(verify_publisher_source(&bytes, &PublisherOptions::default()).unwrap(), from_path);
    // Signed, not certified: a signed result says nothing of the facts, not even that they need a key.
    assert_eq!((from_path.status, from_path.facts_need_key), (PublisherStatus::Signed, false));
}

#[test]
fn a_key_that_is_not_a_key_is_an_error_and_secrets_are_never_printed() {
    let options = PublisherOptions {
        key: Some("jzk1-mistyped".into()),
        ..PublisherOptions::default()
    };
    let error = verify_publisher(fixture("signed-plain.jzm"), &options).unwrap_err();
    assert_eq!(error.kind(), "key");
    assert_eq!(
        verify_publisher(fixture("no-such-file.jzm"), &PublisherOptions::default()).unwrap_err().kind(),
        "io"
    );
    let options = PublisherOptions {
        key: Some("jzk1-a-secret-key".into()),
        password: Some("a secret password".into()),
        revocation_list: None,
        status_answer: Some(StatusAnswer {
            answer: "a.b.c".into(),
            nonce: "n".into(),
        }),
    };
    let printed = format!("{options:?}");
    assert!(!printed.contains("secret") && printed.contains("a.b.c"), "{printed}");
}

// -----------------------------------------------------------------------------------------------------------------
// What the suite's vectors don't show. Each expected result is what the JavaScript library gives for the same copy or
// time (worked out with its `verifyPublisher` when these tests were written). The block's receipts, facts and roles,
// and the trailer, are covered by a CRC, not by the publisher's signature: a copy with one of them changed, its CRC put
// right, is what an attacker can make without any key.

const ARC: &str = "2.999.1";

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { crc >> 1 ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Milliseconds since 1970 of `YYYY-MM-DDTHH:MM:SS.mmmZ`, from the days of the civil calendar.
fn at(text: &str) -> i64 {
    let n = |r: std::ops::Range<usize>| text[r].parse::<i64>().unwrap();
    let (year, month, day) = (n(0..4), n(5..7), n(8..10));
    let y = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (y.div_euclid(400), y.rem_euclid(400));
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    ((days * 24 + n(11..13)) * 60 + n(14..16)) * 60_000 + n(17..19) * 1000 + n(20..23)
}

/// Verified as the suite does: the test root, its arc, the revocation list.
fn verify_at(bytes: &[u8], when: &str) -> jazmin::PublisherResult {
    let root = std::fs::read(fixture("pki/test-root.der")).unwrap();
    let list = std::fs::read_to_string(fixture("status/revocation-list.jws")).unwrap();
    let options = PublisherOptions {
        revocation_list: Some(list.trim().to_owned()),
        ..PublisherOptions::default()
    };
    let bytes = bytes.to_vec();
    jazmin::verify_publisher_trusting(&bytes, &options, &[root], ARC, at(when)).unwrap()
}

fn verify(bytes: &[u8]) -> jazmin::PublisherResult {
    verify_at(bytes, "2026-10-17T12:00:00.000Z")
}

/// Where the block's payload is, and its footer.
fn block(file: &[u8]) -> (usize, usize) {
    let h = u64::from_le_bytes(file[file.len() - 44..file.len() - 36].try_into().unwrap()) as usize;
    let length = u32::from_le_bytes(file[h - 16..h - 12].try_into().unwrap()) as usize;
    (h - 16 - length, h - 16)
}

/// A vector with `from` replaced by `to` (as long) in its block, once, and the block's CRC put right.
fn changed_in_block(name: &str, from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut file = std::fs::read(fixture(name)).unwrap();
    let (start, footer) = block(&file);
    let payload = &mut file[start..footer];
    let found: Vec<usize> = payload
        .windows(from.len())
        .enumerate()
        .filter(|(_, w)| *w == from.as_bytes())
        .map(|(i, _)| i)
        .collect();
    assert_eq!(found.len(), 1, "{name}: '{from}'");
    payload[found[0]..found[0] + to.len()].copy_from_slice(to.as_bytes());
    let crc = crc32(payload);
    file[footer + 4..footer + 8].copy_from_slice(&crc.to_le_bytes());
    file
}

#[test]
fn the_vectors_verify_before_they_are_changed() {
    for name in ["signed-plain.jzm", "signed-cosigned.jzm", "signed-shared.jzm"] {
        assert_eq!(verify(&std::fs::read(fixture(name)).unwrap()).status, PublisherStatus::Certified, "{name}");
    }
}

#[test]
fn what_an_attacker_can_change_without_a_key_is_refused() {
    let invalid = |file: Vec<u8>, reason: &str| {
        let r = verify(&file);
        assert_eq!((r.status, r.reason), (PublisherStatus::Invalid, Some(reason)));
    };
    // A log receipt for another entry: its proof doesn't place this signature in the log.
    invalid(changed_in_block("signed-plain.jzm", "\nindex 3\n", "\nindex 4\n"), "log");
    // A fact that is not the one signed (the facts are signed through their digest).
    invalid(changed_in_block("signed-plain.jzm", r#""gross":"18450.00""#, r#""gross":"98450.00""#), "facts");
    // Every signature after the first is a co-signer's.
    invalid(changed_in_block("signed-cosigned.jzm", "cosigner", "cosignex"), "algorithms");
}

#[test]
fn key_slots_must_lie_before_the_block() {
    let mut file = std::fs::read(fixture("signed-shared.jzm")).unwrap();
    let (start, _) = block(&file);
    let t = file.len() - 44;
    let slots = |file: &[u8]| {
        let offset = u64::from_le_bytes(file[t + 12..t + 20].try_into().unwrap()) as usize;
        offset + u32::from_le_bytes(file[t + 20..t + 24].try_into().unwrap()) as usize
    };
    // As written, they end where the block starts: covered.
    assert_eq!(slots(&file), start);
    file[t + 12..t + 20].copy_from_slice(&(start as u64).to_le_bytes());
    let crc = crc32(&file[t..t + 36]);
    file[t + 36..t + 40].copy_from_slice(&crc.to_le_bytes());
    let r = verify(&file);
    assert_eq!((r.status, r.reason), (PublisherStatus::Changed, Some("coverage")));
}

#[test]
fn a_statement_dated_after_the_clock_is_not_used() {
    let withdrawn = std::fs::read(fixture("withdrawn.jzm")).unwrap();
    // Its stored answer is timed 2026-10-12T09:00:00Z: a millisecond before, it isn't used, and nothing was checked.
    let before = verify_at(&withdrawn, "2026-10-12T08:59:59.999Z");
    assert_eq!(
        (before.status, &before.status_answer, before.checked_at),
        (PublisherStatus::Certified, &None, None)
    );
    let then = verify_at(&withdrawn, "2026-10-12T09:00:00.000Z");
    assert_eq!(then.status, PublisherStatus::Withdrawn);
    assert_eq!(then.checked_at, Some(at("2026-10-12T09:00:00.000Z")));
    assert_eq!(
        then.status_answer.map(|s| (s.status, s.from)),
        Some(("withdrawn".to_owned(), Some(at("2026-10-11T00:00:00.000Z"))))
    );
    // The revocation list is issued 2026-10-16T00:00:00Z: before then, the certificate it revokes isn't revoked yet.
    let revoked = std::fs::read(fixture("revoked.jzm")).unwrap();
    let before = verify_at(&revoked, "2026-10-15T23:59:59.999Z");
    assert_eq!(
        (before.status, before.checked_at),
        (PublisherStatus::Certified, Some(at("2026-10-05T08:00:05.000Z")))
    );
    let then = verify_at(&revoked, "2026-10-16T00:00:00.000Z");
    assert_eq!((then.status, then.reason), (PublisherStatus::Invalid, Some("revoked")));
}
