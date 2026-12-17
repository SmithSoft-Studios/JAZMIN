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

/// A field of a message as it is stored: its number, its bytes (tag included), and the payload of a length-delimited
/// field. A message is rewritten from these (an append's header, spec 11.2), with the fields it keeps as they were,
/// those a reader does not know included.
pub(crate) struct RawField<'a> {
    pub(crate) number: u64,
    pub(crate) stored: &'a [u8],
    pub(crate) payload: Option<&'a [u8]>,
}

/// Each field of a message, in order, as it is stored.
pub(crate) fn raw_fields(buf: &[u8]) -> Result<Vec<RawField<'_>>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let start = pos;
        let tag = varint(buf, &mut pos)?;
        let number = tag >> 3;
        if tag > MAX_SAFE || number == 0 {
            return Err(bad("Catalog message has an invalid field"));
        }
        let mut payload = None;
        match tag & 7 {
            0 => {
                varint(buf, &mut pos)?;
            }
            2 => {
                let n = varint(buf, &mut pos)?;
                if n > (buf.len() - pos) as u64 {
                    return Err(bad("Catalog message is truncated"));
                }
                payload = Some(&buf[pos..pos + n as usize]);
                pos += n as usize;
            }
            1 => pos += 8,
            5 => pos += 4,
            wire => return Err(bad(format!("Catalog message uses an unsupported wire type {wire}"))),
        }
        if pos > buf.len() {
            return Err(bad("Catalog message is truncated"));
        }
        out.push(RawField {
            number,
            stored: &buf[start..pos],
            payload,
        });
    }
    Ok(out)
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
    fn raw_fields_are_the_message_as_it_is_stored() {
        // 1: varint 150; 2: "hi"; 9: fixed64; 3: fixed32; 4: an empty string.
        let message = [0x08, 0x96, 0x01, 0x12, 2, b'h', b'i', 0x49, 1, 2, 3, 4, 5, 6, 7, 8, 0x1d, 9, 9, 9, 9, 0x22, 0];
        let fields = raw_fields(&message).unwrap();
        let numbers: Vec<u64> = fields.iter().map(|field| field.number).collect();
        assert_eq!(numbers, [1, 2, 9, 3, 4]);
        assert_eq!(fields.iter().flat_map(|field| field.stored.iter().copied()).collect::<Vec<u8>>(), message);
        assert_eq!(fields[1].payload, Some(&b"hi"[..]));
        assert_eq!(fields[4].payload, Some(&[][..]));
        assert!(fields[0].payload.is_none() && fields[2].payload.is_none());
        assert!(raw_fields(&[0x12, 5, 1]).is_err());
        assert!(raw_fields(&[0x00]).is_err());
        assert!(raw_fields(&[0x49, 1]).is_err());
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
