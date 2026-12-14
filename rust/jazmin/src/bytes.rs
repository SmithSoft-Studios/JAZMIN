//! Reading the format's basic encodings (spec 2): varints, zigzag varints, lengths and CRC-32.

use crate::error::{bad, Result};

/// The largest integer JavaScript holds exactly. Counts, offsets and row ids in a file never exceed it: the reference
/// libraries refuse a larger one as damage, and so does this one.
pub(crate) const MAX_SAFE: u64 = (1 << 53) - 1;

pub(crate) struct ByteReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> ByteReader<'a> {
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        ByteReader { buf, pos: 0 }
    }

    pub(crate) fn at(buf: &'a [u8], pos: usize) -> Self {
        ByteReader { buf, pos }
    }

    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    pub(crate) fn set_pos(&mut self, pos: usize) {
        self.pos = pos;
    }

    pub(crate) fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    pub(crate) fn eof(&self) -> bool {
        self.pos >= self.buf.len()
    }

    pub(crate) fn byte(&mut self) -> Result<u8> {
        let b = *self.buf.get(self.pos).ok_or_else(|| bad("Unexpected end of data"))?;
        self.pos += 1;
        Ok(b)
    }

    pub(crate) fn bytes(&mut self, count: usize) -> Result<&'a [u8]> {
        if count > self.remaining() {
            return Err(bad("Unexpected end of data"));
        }
        let out = &self.buf[self.pos..self.pos + count];
        self.pos += count;
        Ok(out)
    }

    pub(crate) fn f64(&mut self) -> Result<f64> {
        let b = self.bytes(8)?;
        Ok(f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    /// An unsigned LEB128 integer of at most 64 bits.
    pub(crate) fn var_uint(&mut self) -> Result<u64> {
        let mut result: u64 = 0;
        for n in 0..10 {
            let b = self.byte()?;
            let bits = u64::from(b & 0x7f);
            if n == 9 && bits > 1 {
                return Err(bad("Varint too long"));
            }
            result |= bits << (7 * n);
            if b & 0x80 == 0 {
                return Ok(result);
            }
        }
        Err(bad("Varint too long"))
    }

    /// A length or count: a varint that must fit what is left to read.
    pub(crate) fn var_len(&mut self) -> Result<usize> {
        let n = self.var_uint()?;
        if n > self.remaining() as u64 {
            return Err(bad("Unexpected end of data"));
        }
        Ok(n as usize)
    }

    /// A zigzag varint: a signed 64-bit integer.
    pub(crate) fn var_int(&mut self) -> Result<i64> {
        let z = self.var_uint()?;
        Ok(((z >> 1) as i64) ^ -((z & 1) as i64))
    }

    pub(crate) fn blob(&mut self) -> Result<&'a [u8]> {
        let n = self.var_len()?;
        self.bytes(n)
    }

    pub(crate) fn string(&mut self) -> Result<&'a str> {
        std::str::from_utf8(self.blob()?).map_err(|_| bad("Text is not valid UTF-8"))
    }
}

/// Eight tables: `CRC_TABLES[0]` is the usual one (a byte at a time); table k is the same byte followed by k zero
/// bytes, so that eight bytes are taken in one step ("slicing by 8").
const CRC_TABLES: [[u32; 256]; 8] = {
    let mut tables = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        tables[0][i] = c;
        i += 1;
    }
    let mut t = 1;
    while t < 8 {
        let mut i = 0;
        while i < 256 {
            let previous = tables[t - 1][i];
            tables[t][i] = tables[0][(previous & 0xff) as usize] ^ (previous >> 8);
            i += 1;
        }
        t += 1;
    }
    tables
};

/// CRC-32 (IEEE 802.3), as in the section envelope and the trailer (spec 4.2, 4.3).
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let t = &CRC_TABLES;
    let mut c = 0xFFFF_FFFFu32;
    let (blocks, rest) = data.as_chunks::<8>();
    for b in blocks {
        let low = c ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        c = t[7][(low & 0xff) as usize]
            ^ t[6][((low >> 8) & 0xff) as usize]
            ^ t[5][((low >> 16) & 0xff) as usize]
            ^ t[4][(low >> 24) as usize]
            ^ t[3][b[4] as usize]
            ^ t[2][b[5] as usize]
            ^ t[1][b[6] as usize]
            ^ t[0][b[7] as usize];
    }
    for &b in rest {
        c = t[0][((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

pub(crate) fn u16_at(buf: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([buf[at], buf[at + 1]])
}

pub(crate) fn u32_at(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

pub(crate) fn u64_at(buf: &[u8], at: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&buf[at..at + 8]);
    u64::from_le_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_of_the_check_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    /// Eight bytes at a time gives what a byte at a time gives, for every length around the block size.
    #[test]
    fn crc32_in_blocks_is_crc32_byte_by_byte() {
        let data: Vec<u8> = (0..300u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for length in 0..data.len() {
            let mut c = 0xFFFF_FFFFu32;
            for &b in &data[..length] {
                c = CRC_TABLES[0][((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
            }
            assert_eq!(crc32(&data[..length]), !c, "{length} bytes");
        }
    }

    #[test]
    fn varints() {
        let mut r = ByteReader::new(&[0x00, 0x7f, 0x80, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]);
        assert_eq!(r.var_uint().unwrap(), 0);
        assert_eq!(r.var_uint().unwrap(), 127);
        assert_eq!(r.var_uint().unwrap(), 128);
        assert_eq!(r.var_uint().unwrap(), u64::MAX);
        assert!(r.eof());
        // Ten bytes that need more than 64 bits, and a varint that never ends.
        assert!(ByteReader::new(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02])
            .var_uint()
            .is_err());
        assert!(ByteReader::new(&[0x80, 0x80]).var_uint().is_err());
    }

    #[test]
    fn zigzag() {
        let ints = |b: &[u8]| ByteReader::new(b).var_int().unwrap();
        assert_eq!(ints(&[0x00]), 0);
        assert_eq!(ints(&[0x01]), -1);
        assert_eq!(ints(&[0x02]), 1);
        assert_eq!(ints(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]), i64::MIN);
        assert_eq!(ints(&[0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]), i64::MAX);
    }
}
