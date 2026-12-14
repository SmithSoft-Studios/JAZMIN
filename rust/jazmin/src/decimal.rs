//! Decimal values (spec 5.1): a scale and a "big zigzag varint" of any size, read as canonical text.

use std::cmp::Ordering;

use crate::bytes::ByteReader;
use crate::error::{bad, Result};

const MAX_SCALE: u64 = 255;
const MAX_VARINT_BYTES: usize = 132; // 256 digits need at most 851 bits, plus one for the sign: 122 bytes

/// Reads a decimal as its canonical text: `12.50` for m = 1250, scale 2.
pub(crate) fn read_decimal(r: &mut ByteReader) -> Result<String> {
    let scale = r.var_uint()?;
    if scale > MAX_SCALE {
        return Err(bad("Decimal scale is invalid"));
    }
    // The zigzag value z, little-endian in 32-bit limbs.
    let mut limbs: Vec<u32> = vec![0];
    let mut done = false;
    for n in 0..MAX_VARINT_BYTES {
        let b = r.byte()?;
        let v = u32::from(b & 0x7f);
        let bit = 7 * n;
        let (limb, off) = (bit / 32, bit % 32);
        if limb + 1 >= limbs.len() {
            limbs.resize(limb + 2, 0);
        }
        limbs[limb] |= v << off;
        if off > 25 {
            limbs[limb + 1] |= v >> (32 - off);
        }
        if b & 0x80 == 0 {
            done = true;
            break;
        }
    }
    if !done {
        return Err(bad("Decimal value is too long"));
    }
    // m = z odd ? -((z + 1) >> 1) : z >> 1, so |m| = (z >> 1) + (z & 1).
    let negative = limbs[0] & 1 == 1;
    let mut carry = 0u32;
    for limb in limbs.iter_mut().rev() {
        let next = *limb & 1;
        *limb = (*limb >> 1) | (carry << 31);
        carry = next;
    }
    if negative {
        for limb in limbs.iter_mut() {
            let (sum, overflow) = limb.overflowing_add(1);
            *limb = sum;
            if !overflow {
                break;
            }
        }
    }
    Ok(format_decimal(negative, &to_digits(limbs), scale as usize))
}

/// The decimal digits of a magnitude, most significant first ("0" for zero).
fn to_digits(mut limbs: Vec<u32>) -> String {
    let mut groups: Vec<u32> = Vec::new(); // base 10^9, least significant first
    loop {
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
        if limbs.is_empty() {
            break;
        }
        let mut rem: u64 = 0;
        for limb in limbs.iter_mut().rev() {
            let cur = (rem << 32) | u64::from(*limb);
            *limb = (cur / 1_000_000_000) as u32;
            rem = cur % 1_000_000_000;
        }
        groups.push(rem as u32);
    }
    let mut out = String::new();
    for (i, g) in groups.iter().rev().enumerate() {
        if i == 0 {
            out.push_str(&g.to_string());
        } else {
            out.push_str(&format!("{g:09}"));
        }
    }
    if out.is_empty() {
        out.push('0');
    }
    out
}

fn format_decimal(negative: bool, digits: &str, scale: usize) -> String {
    let mut text = String::with_capacity(digits.len() + scale + 2);
    if negative {
        text.push('-');
    }
    if scale == 0 {
        text.push_str(digits);
        return text;
    }
    let padded;
    let digits = if digits.len() <= scale {
        padded = format!("{}{}", "0".repeat(scale + 1 - digits.len()), digits);
        padded.as_str()
    } else {
        digits
    };
    let split = digits.len() - scale;
    text.push_str(&digits[..split]);
    text.push('.');
    text.push_str(&digits[split..]);
    text
}

/// Whether text is a decimal a filter may give (spec 5.1): `-12.50`, with at most 255 digits after the point and 256
/// significant digits.
pub(crate) fn is_decimal_text(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let significant = whole.trim_start_matches('0').len() + if digits.contains('.') { fraction.len() } else { 0 };
    all_digits(whole) && all_digits(fraction) && fraction.len() <= 255 && significant <= 256
}

/// The order of two decimals given as text, by value: `12.5` equals `12.50`, and `-0` equals `0`.
pub(crate) fn compare_text(a: &str, b: &str) -> Ordering {
    /// Whether it is below zero, its whole digits without leading zeros, its fraction without trailing zeros.
    fn parts(text: &str) -> (bool, &str, &str) {
        let digits = text.strip_prefix('-').unwrap_or(text);
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let (whole, fraction) = (whole.trim_start_matches('0'), fraction.trim_end_matches('0'));
        (text.starts_with('-') && !(whole.is_empty() && fraction.is_empty()), whole, fraction)
    }
    let (a_negative, a_whole, a_fraction) = parts(a);
    let (b_negative, b_whole, b_fraction) = parts(b);
    if a_negative != b_negative {
        return if a_negative { Ordering::Less } else { Ordering::Greater };
    }
    // More whole digits is larger; with as many, digit by digit, and so for the fractions.
    let size = a_whole
        .len()
        .cmp(&b_whole.len())
        .then_with(|| a_whole.cmp(b_whole))
        .then_with(|| a_fraction.cmp(b_fraction));
    if a_negative {
        size.reverse()
    } else {
        size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8]) -> Result<String> {
        let mut r = ByteReader::new(bytes);
        let text = read_decimal(&mut r)?;
        assert!(r.eof());
        Ok(text)
    }

    #[test]
    fn small_values() {
        assert_eq!(read(&[2, 0xc4, 0x13]).unwrap(), "12.50"); // m = 1250: zigzag 2500
        assert_eq!(read(&[0, 0x00]).unwrap(), "0");
        assert_eq!(read(&[1, 0x00]).unwrap(), "0.0");
        assert_eq!(read(&[3, 0x09]).unwrap(), "-0.005"); // m = -5: zigzag 9
        assert_eq!(read(&[0, 0x01]).unwrap(), "-1");
        assert_eq!(read(&[2, 0x02]).unwrap(), "0.01");
    }

    #[test]
    fn values_larger_than_64_bits() {
        // m = 10^30: zigzag 2 * 10^30, as a varint.
        let mut z: u128 = 2 * 10u128.pow(30);
        let mut bytes = vec![4u8];
        loop {
            let b = (z & 0x7f) as u8;
            z >>= 7;
            if z == 0 {
                bytes.push(b);
                break;
            }
            bytes.push(b | 0x80);
        }
        assert_eq!(read(&bytes).unwrap(), format!("1{}.0000", "0".repeat(26)));
        // m = -(2^64): zigzag 2^65 - 1.
        let mut bytes = vec![0u8];
        bytes.extend_from_slice(&[0xff; 9]);
        bytes.push(0x03);
        assert_eq!(read(&bytes).unwrap(), "-18446744073709551616");
    }

    #[test]
    fn refuses_damage() {
        assert!(read(&[0xff, 0x03, 0x00]).is_err()); // a scale above 255
        assert!(read(&[0, 0x80]).is_err()); // cut short
        assert!(read(&[&[0u8][..], &[0x80u8; 132][..], &[0x00][..]].concat()).is_err());
        // too long
    }

    #[test]
    fn order_of_decimal_texts() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        for (a, b, order) in [
            ("12.5", "12.50", Equal),
            ("0", "-0.00", Equal),
            ("012", "12", Equal),
            ("12.5", "12.49", Greater),
            ("12.5", "12.51", Less),
            ("9", "10", Less),
            ("-9", "-10", Greater),
            ("-0.5", "0.5", Less),
            ("0.5", "-0.5", Greater),
            ("-1.25", "-1.3", Greater),
            ("100", "99.999", Greater),
            ("0.05", "0.5", Less),
            ("250.50", "250.5", Equal),
            ("123456789012345678901234567890.1", "123456789012345678901234567890.09", Greater),
        ] {
            assert_eq!(compare_text(a, b), order, "{a} and {b}");
            assert_eq!(compare_text(b, a), order.reverse(), "{b} and {a}");
        }
    }

    #[test]
    fn what_is_decimal_text() {
        for text in ["0", "-12.50", "007", "1.0", &"9".repeat(256), &format!("0.{}", "1".repeat(255))] {
            assert!(is_decimal_text(text), "{text}");
        }
        for text in [
            "",
            "-",
            "1.",
            ".5",
            "1e3",
            "+1",
            "1,5",
            " 1",
            "--1",
            "1.2.3",
            &"9".repeat(257),
            &format!("0.{}", "1".repeat(256)),
        ] {
            assert!(!is_decimal_text(text), "{text}");
        }
    }
}
