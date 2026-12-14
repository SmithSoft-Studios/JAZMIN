//! Decimal values (spec 5.1): a scale and a "big zigzag varint" of any size, read as canonical text.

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
}
