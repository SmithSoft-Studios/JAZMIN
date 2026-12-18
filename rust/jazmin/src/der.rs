//! A small, strict DER reader (spec 6.9.4: certificates are read with our own parser, no general X.509 processing):
//! definite, minimal lengths only, single-byte tags, no BER. The same rules as the JavaScript library's `der.js`.
//!
//! An object identifier is given as its contents, checked to be minimal: two identifiers are the same when their bytes
//! are, so no arc needs to be read as a number.

pub(crate) const BOOLEAN: u8 = 0x01;
pub(crate) const INTEGER: u8 = 0x02;
pub(crate) const BIT_STRING: u8 = 0x03;
pub(crate) const OCTET_STRING: u8 = 0x04;
pub(crate) const NULL: u8 = 0x05;
pub(crate) const OID: u8 = 0x06;
pub(crate) const UTF8: u8 = 0x0c;
pub(crate) const PRINTABLE: u8 = 0x13;
pub(crate) const IA5: u8 = 0x16;
pub(crate) const UTC_TIME: u8 = 0x17;
pub(crate) const GENERALIZED_TIME: u8 = 0x18;
pub(crate) const SEQUENCE: u8 = 0x30;
pub(crate) const SET: u8 = 0x31;

/// Bytes that are not the DER this reader takes. What was wrong does not matter to a caller: the value is refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DerError;

pub(crate) type Der<T> = Result<T, DerError>;

/// One element: its tag, the whole element and its contents.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Element<'a> {
    pub tag: u8,
    pub raw: &'a [u8],
    pub contents: &'a [u8],
}

/// The element that starts `buf`.
fn element(buf: &[u8]) -> Der<Element<'_>> {
    let (&tag, rest) = buf.split_first().ok_or(DerError)?;
    if tag & 0x1f == 0x1f {
        return Err(DerError); // a tag of more than one byte
    }
    let (&first, rest) = rest.split_first().ok_or(DerError)?;
    let (length, header) = if first & 0x80 == 0 {
        (usize::from(first), 2)
    } else {
        let n = usize::from(first & 0x7f);
        // Indefinite (0) or longer than 4 bytes; and a length that is not minimal.
        if n == 0 || n > 4 || rest.len() < n || rest[0] == 0 {
            return Err(DerError);
        }
        let length = rest[..n].iter().fold(0usize, |l, b| l << 8 | usize::from(*b));
        if length < 0x80 {
            return Err(DerError);
        }
        (length, 2 + n)
    };
    let end = header.checked_add(length).filter(|end| *end <= buf.len()).ok_or(DerError)?;
    Ok(Element {
        tag,
        raw: &buf[..end],
        contents: &buf[header..end],
    })
}

/// Reads the elements of a constructed value, or of a whole buffer, in order.
pub(crate) struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(buf: &'a [u8]) -> Reader<'a> {
        Reader { buf }
    }

    /// The reader over an element's contents, whatever its tag.
    pub(crate) fn of(element: Element<'a>) -> Reader<'a> {
        Reader { buf: element.contents }
    }

    pub(crate) fn more(&self) -> bool {
        !self.buf.is_empty()
    }

    /// The tag of the next element, if there is one.
    pub(crate) fn peek(&self) -> Option<u8> {
        self.buf.first().copied()
    }

    /// The next element, whatever its tag.
    pub(crate) fn any(&mut self) -> Der<Element<'a>> {
        let found = element(self.buf)?;
        self.buf = &self.buf[found.raw.len()..];
        Ok(found)
    }

    /// The next element, which must have this tag.
    pub(crate) fn next(&mut self, tag: u8) -> Der<Element<'a>> {
        let found = element(self.buf)?;
        if found.tag != tag {
            return Err(DerError);
        }
        self.buf = &self.buf[found.raw.len()..];
        Ok(found)
    }

    /// The next element when it has this tag, else `None`.
    pub(crate) fn optional(&mut self, tag: u8) -> Der<Option<Element<'a>>> {
        if self.peek() == Some(tag) {
            self.next(tag).map(Some)
        } else {
            Ok(None)
        }
    }

    /// The reader over the next element's contents, which must be a SEQUENCE.
    pub(crate) fn sequence(&mut self) -> Der<Reader<'a>> {
        self.next(SEQUENCE).map(Reader::of)
    }

    /// The reader over the next element's contents, which must have this tag.
    pub(crate) fn inside(&mut self, tag: u8) -> Der<Reader<'a>> {
        self.next(tag).map(Reader::of)
    }

    /// Nothing may follow.
    pub(crate) fn done(&self) -> Der<()> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(DerError)
        }
    }
}

/// The one element, with this tag, that fills `buf` exactly.
pub(crate) fn parse_one(buf: &[u8], tag: u8) -> Der<Element<'_>> {
    let mut reader = Reader::new(buf);
    let found = reader.next(tag)?;
    reader.done()?;
    Ok(found)
}

/// An object identifier's contents, checked: not empty, every arc minimal, the last one complete.
pub(crate) fn oid(element: Element<'_>) -> Der<&[u8]> {
    let b = element.contents;
    if element.tag != OID || b.is_empty() || b[b.len() - 1] & 0x80 != 0 {
        return Err(DerError);
    }
    // An arc may not start with 0x80: that byte adds nothing to its value.
    let mut starts = true;
    for &byte in b {
        if starts && byte == 0x80 {
            return Err(DerError);
        }
        starts = byte & 0x80 == 0;
    }
    Ok(b)
}

/// An INTEGER's contents: two's complement, minimal.
pub(crate) fn integer_bytes(element: Element<'_>) -> Der<&[u8]> {
    let b = element.contents;
    if element.tag != INTEGER || b.is_empty() || (b.len() > 1 && ((b[0] == 0 && b[1] < 0x80) || (b[0] == 0xff && b[1] >= 0x80))) {
        return Err(DerError);
    }
    Ok(b)
}

/// A small INTEGER that is not negative, as a number.
pub(crate) fn small_integer(element: Element<'_>) -> Der<u64> {
    let b = integer_bytes(element)?;
    if b[0] & 0x80 != 0 || b.len() > 6 {
        return Err(DerError);
    }
    Ok(b.iter().fold(0u64, |n, x| n << 8 | u64::from(*x)))
}

pub(crate) fn boolean(element: Element<'_>) -> Der<bool> {
    match (element.tag, element.contents) {
        (BOOLEAN, [0]) => Ok(false),
        (BOOLEAN, [0xff]) => Ok(true),
        _ => Err(DerError),
    }
}

/// A BIT STRING: its bytes, and the number of bits of the last one that are not used (which must be 0).
pub(crate) fn bit_string(element: Element<'_>) -> Der<(u8, &[u8])> {
    let b = element.contents;
    if element.tag != BIT_STRING || b.is_empty() || b[0] > 7 || (b.len() == 1 && b[0] != 0) {
        return Err(DerError);
    }
    let (unused, bytes) = (b[0], &b[1..]);
    if unused != 0 && bytes[bytes.len() - 1] & ((1u8 << unused) - 1) != 0 {
        return Err(DerError);
    }
    Ok((unused, bytes))
}

pub(crate) fn octets(element: Element<'_>) -> Der<&[u8]> {
    if element.tag != OCTET_STRING {
        return Err(DerError);
    }
    Ok(element.contents)
}

/// A UTF8String, PrintableString or IA5String as text: UTF-8 (a byte that is not is read as U+FFFD), or one character
/// for each byte.
pub(crate) fn string(element: Element<'_>) -> Der<String> {
    match element.tag {
        UTF8 => Ok(String::from_utf8_lossy(element.contents).into_owned()),
        PRINTABLE | IA5 => Ok(element.contents.iter().map(|b| char::from(*b)).collect()),
        _ => Err(DerError),
    }
}

/// Days from 1970-01-01 of a date in the civil calendar (Howard Hinnant's days_from_civil). The date is checked.
fn days(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let in_month = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&month) || !(1..=in_month[(month - 1) as usize]).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    Some(era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468)
}

/// A time of day and a date as milliseconds since 1970, each part checked.
pub(crate) fn instant(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64, ms: i64) -> Option<i64> {
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(((days(year, month, day)? * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + ms)
}

/// The digits of `text` as a number; `None` unless every byte is a digit.
pub(crate) fn digits(text: &[u8]) -> Option<i64> {
    if text.is_empty() || !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(text.iter().fold(0i64, |n, d| n * 10 + i64::from(d - b'0')))
}

/// UTCTime (`YYMMDDHHMMSSZ`, years 1950 to 2049) or GeneralizedTime (`YYYYMMDDHHMMSS[.fff]Z`, a fraction without
/// trailing zeros, cut to the millisecond), as milliseconds since 1970.
pub(crate) fn time(element: Element<'_>) -> Der<i64> {
    let s = element.contents;
    let (year, rest) = match element.tag {
        UTC_TIME if s.len() == 13 => {
            let yy = digits(&s[..2]).ok_or(DerError)?;
            (if yy < 50 { 2000 + yy } else { 1900 + yy }, &s[2..])
        }
        GENERALIZED_TIME if s.len() >= 15 => (digits(&s[..4]).ok_or(DerError)?, &s[4..]),
        _ => return Err(DerError),
    };
    let (clock, fraction) = (&rest[..10], &rest[10..]);
    let part = |at: usize| digits(&clock[at..at + 2]).ok_or(DerError);
    let ms = match fraction {
        [b'Z'] => 0,
        [b'.', fraction @ .., b'Z'] if element.tag == GENERALIZED_TIME => {
            if fraction.last().is_none_or(|d| *d == b'0') || digits(fraction).is_none() {
                return Err(DerError);
            }
            // The first three digits, as many as there are.
            fraction.iter().chain(b"00").take(3).fold(0i64, |n, d| n * 10 + i64::from(d - b'0'))
        }
        _ => return Err(DerError),
    };
    instant(year, part(0)?, part(2)?, part(4)?, part(6)?, part(8)?, ms).ok_or(DerError)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(buf: &[u8]) -> Element<'_> {
        parse_one(buf, buf[0]).unwrap()
    }

    #[test]
    fn lengths_must_be_definite_and_minimal() {
        assert_eq!(parse_one(&[0x04, 0x01, 0xaa], OCTET_STRING).unwrap().contents, &[0xaa]);
        let mut long = vec![0x04, 0x81, 0x80];
        long.extend([7; 0x80]);
        assert_eq!(parse_one(&long, OCTET_STRING).unwrap().contents.len(), 0x80);
        for bad in [
            &[0x04, 0x81, 0x01, 0xaa][..], // a long form for a short length
            &[0x04, 0x82, 0x00, 0x81],     // a leading zero
            &[0x04, 0x80, 0x00, 0x00],     // indefinite
            &[0x04, 0x02, 0xaa],           // truncated
            &[0x1f, 0x01, 0x00],           // a tag of more than one byte
            &[0x04, 0x00, 0x00],           // something after it
            &[0x04],
        ] {
            assert!(parse_one(bad, bad[0]).is_err(), "{bad:?}");
        }
        assert!(parse_one(&[0x04, 0x00], INTEGER).is_err());
    }

    #[test]
    fn object_identifiers_integers_and_bits() {
        assert_eq!(oid(at(&[0x06, 0x03, 0x55, 0x1d, 0x13])).unwrap(), &[0x55, 0x1d, 0x13]);
        for bad in [
            &[0x06, 0x00][..],
            &[0x06, 0x02, 0x80, 0x01],
            &[0x06, 0x02, 0x55, 0x81],
            &[0x06, 0x03, 0x55, 0x80, 0x01],
        ] {
            assert!(oid(at(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(small_integer(at(&[0x02, 0x01, 0x02])).unwrap(), 2);
        assert_eq!(small_integer(at(&[0x02, 0x02, 0x00, 0x80])).unwrap(), 128);
        assert!(integer_bytes(at(&[0x02, 0x02, 0x00, 0x7f])).is_err());
        assert!(integer_bytes(at(&[0x02, 0x02, 0xff, 0x80])).is_err());
        assert!(small_integer(at(&[0x02, 0x01, 0x80])).is_err());
        assert_eq!(bit_string(at(&[0x03, 0x02, 0x01, 0x86])).unwrap(), (1, &[0x86][..]));
        assert!(bit_string(at(&[0x03, 0x02, 0x01, 0x87])).is_err());
        assert!(bit_string(at(&[0x03, 0x01, 0x01])).is_err());
        assert!(boolean(at(&[0x01, 0x01, 0xff])).unwrap());
        assert!(boolean(at(&[0x01, 0x01, 0x01])).is_err());
    }

    #[test]
    fn times_are_checked_and_keep_their_milliseconds() {
        let t = |tag: u8, s: &str| {
            let mut b = vec![tag, s.len() as u8];
            b.extend(s.as_bytes());
            time(parse_one(&b, tag).unwrap())
        };
        assert_eq!(t(UTC_TIME, "261001090002Z"), Ok(1_790_845_202_000));
        assert_eq!(t(UTC_TIME, "500101000000Z"), Ok(-631_152_000_000));
        assert_eq!(t(GENERALIZED_TIME, "20261001090002Z"), Ok(1_790_845_202_000));
        assert_eq!(t(GENERALIZED_TIME, "20261001090002.25Z"), Ok(1_790_845_202_250));
        assert_eq!(t(GENERALIZED_TIME, "20261001090002.2509999Z"), Ok(1_790_845_202_250));
        for (tag, bad) in [
            (GENERALIZED_TIME, "20261001090002.250Z"), // a trailing zero
            (GENERALIZED_TIME, "20261001090002.Z"),
            (GENERALIZED_TIME, "20260230090002Z"), // 30 February
            (GENERALIZED_TIME, "20261001240000Z"),
            (GENERALIZED_TIME, "20261001090002"),
            (UTC_TIME, "261001090002.5Z"),
            (UTC_TIME, "2610010900Z"),
        ] {
            assert!(t(tag, bad).is_err(), "{bad}");
        }
    }
}
