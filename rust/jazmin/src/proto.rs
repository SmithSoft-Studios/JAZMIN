//! The Protocol Buffers wire format, as far as the catalog uses it (spec 6): varints and length-delimited fields.
//! Fields of other wire types are passed over, and so are fields a message does not know.

use crate::bytes::MAX_SAFE;
use crate::error::{bad, Result};

pub(crate) enum Field<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

fn varint(buf: &[u8], pos: &mut usize) -> Result<u64> {
    let mut result: u64 = 0;
    for n in 0..10 {
        let b = *buf.get(*pos).ok_or_else(|| bad("Catalog message is truncated"))?;
        *pos += 1;
        let bits = u64::from(b & 0x7f);
        if n == 9 && bits > 1 {
            return Err(bad("Catalog varint is invalid"));
        }
        result |= bits << (7 * n);
        if b & 0x80 == 0 {
            return Ok(result);
        }
    }
    Err(bad("Catalog varint is too long"))
}

/// Calls `on_field` with each varint and length-delimited field of a message, in order.
pub(crate) fn read_message<'a>(buf: &'a [u8], mut on_field: impl FnMut(u64, Field<'a>) -> Result<()>) -> Result<()> {
    let mut pos = 0;
    while pos < buf.len() {
        let tag = varint(buf, &mut pos)?;
        let field = tag >> 3;
        if tag > MAX_SAFE || field == 0 {
            return Err(bad("Catalog message has an invalid field"));
        }
        match tag & 7 {
            0 => {
                let v = varint(buf, &mut pos)?;
                on_field(field, Field::Varint(v))?;
            }
            2 => {
                let n = varint(buf, &mut pos)?;
                if n > (buf.len() - pos) as u64 {
                    return Err(bad("Catalog message is truncated"));
                }
                let n = n as usize;
                on_field(field, Field::Bytes(&buf[pos..pos + n]))?;
                pos += n;
            }
            1 => pos += 8,
            5 => pos += 4,
            wire => return Err(bad(format!("Catalog message uses an unsupported wire type {wire}"))),
        }
        if pos > buf.len() {
            return Err(bad("Catalog message is truncated"));
        }
    }
    Ok(())
}

impl<'a> Field<'a> {
    /// A count, offset, length or number: at most 2^53 - 1.
    pub(crate) fn num(&self) -> Result<u64> {
        match self {
            Field::Varint(v) if *v <= MAX_SAFE => Ok(*v),
            _ => Err(bad("Catalog: value out of range")),
        }
    }

    pub(crate) fn num32(&self) -> Result<u32> {
        u32::try_from(self.num()?).map_err(|_| bad("Catalog: value out of range"))
    }

    /// A signed 64-bit integer (protobuf int64).
    pub(crate) fn int64(&self) -> Result<i64> {
        match self {
            Field::Varint(v) => Ok(*v as i64),
            Field::Bytes(_) => Err(bad("Catalog: a field has the wrong wire type")),
        }
    }

    pub(crate) fn bytes(&self) -> Result<&'a [u8]> {
        match self {
            Field::Bytes(b) => Ok(b),
            Field::Varint(_) => Err(bad("Catalog: a field has the wrong wire type")),
        }
    }

    pub(crate) fn text(&self) -> Result<String> {
        std::str::from_utf8(self.bytes()?)
            .map(str::to_owned)
            .map_err(|_| bad("Catalog: text is not valid UTF-8"))
    }

    /// A repeated numeric field: packed (the usual form), or one value on its own.
    pub(crate) fn packed(&self, out: &mut Vec<u64>) -> Result<()> {
        match self {
            Field::Varint(v) => out.push(*v),
            Field::Bytes(b) => {
                let mut pos = 0;
                while pos < b.len() {
                    out.push(varint(b, &mut pos)?);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_known_fields_and_skips_the_rest() {
        // 1: varint 150; 2: bytes "hi"; 3: fixed64; 4: fixed32; 5: packed 1, 2, 300.
        let msg = [
            0x08, 0x96, 0x01, 0x12, 0x02, b'h', b'i', 0x19, 0, 0, 0, 0, 0, 0, 0, 0, 0x25, 0, 0, 0, 0, 0x2a, 0x04, 1, 2, 0xac, 0x02,
        ];
        let mut seen = Vec::new();
        read_message(&msg, |f, v| {
            match f {
                1 => seen.push(format!("1={}", v.num()?)),
                2 => seen.push(format!("2={}", v.text()?)),
                5 => {
                    let mut out = Vec::new();
                    v.packed(&mut out)?;
                    seen.push(format!("5={out:?}"));
                }
                _ => seen.push(format!("{f}?")),
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, ["1=150", "2=hi", "5=[1, 2, 300]"]);
    }

    #[test]
    fn refuses_damage() {
        let none = |_: u64, _: Field| Ok(());
        assert!(read_message(&[0x00, 0x01], none).is_err()); // field 0
        assert!(read_message(&[0x12, 0x05, b'h'], none).is_err()); // a length past the end
        assert!(read_message(&[0x0b], none).is_err()); // wire type 3
        assert!(read_message(&[0x19, 0, 0], none).is_err()); // a fixed64 cut short
    }
}
