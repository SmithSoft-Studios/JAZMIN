//! Chunk parts (spec 5.3, 5.4): one stream per column, decoded into one list of values per column.

use crate::bytes::ByteReader;
use crate::catalog::ColumnDef;
use crate::decimal::read_decimal;
use crate::error::{bad, Result};
use crate::json::Json;
use crate::value::{Type, Value, MAX_DATE_MS, MIN_DATE_MS};

const HAS_NULLS: u8 = 0x10;
const PLAIN: u8 = 0;
const DELTA: u8 = 1;
const DICTIONARY: u8 = 2;
const BITMAP: u8 = 3;
const SCALED: u8 = 4;
const NESTED: u8 = 5;
/// The items of one chunk's lists, at most (spec 5.4).
const MAX_ITEMS: u64 = (1 << 31) - 1;
/// |m| of a scaled float, at most (spec 5.3).
const MAX_SCALED: u64 = 1 << 53;

fn allowed(column_type: Type, encoding: u8) -> bool {
    match column_type {
        Type::Bool => matches!(encoding, PLAIN | BITMAP),
        Type::Int | Type::DateTime => matches!(encoding, PLAIN | DELTA),
        Type::Float => matches!(encoding, PLAIN | SCALED),
        Type::Decimal | Type::String => matches!(encoding, PLAIN | DICTIONARY),
        Type::Binary | Type::Json => encoding == PLAIN,
        Type::List | Type::Object => encoding == NESTED,
    }
}

fn is_null(nulls: Option<&[u8]>, at: usize) -> bool {
    nulls.is_some_and(|bits| bits[at >> 3] & (1 << (at & 7)) != 0)
}

fn datetime(ms: i64) -> Result<Value> {
    if !(MIN_DATE_MS..=MAX_DATE_MS).contains(&ms) {
        return Err(bad("A datetime value is out of range"));
    }
    Ok(Value::DateTime(ms))
}

fn read_plain(r: &mut ByteReader, column_type: Type) -> Result<Value> {
    Ok(match column_type {
        Type::Bool => Value::Bool(r.byte()? != 0),
        Type::Int => Value::Int(r.var_int()?),
        Type::DateTime => datetime(r.var_int()?)?,
        Type::Float => Value::Float(r.f64()?),
        Type::Binary => Value::Binary(r.blob()?.to_vec()),
        Type::Json => Value::Json(Json::parse(r.string()?).ok_or_else(|| bad("A json value is not valid JSON"))?),
        Type::Decimal => Value::Decimal(read_decimal(r)?),
        Type::String => Value::String(r.string()?.to_owned()),
        Type::List | Type::Object => return Err(bad("A list or object has no plain encoding")),
    })
}

/// Passes over one plain value without building it: no text is checked or copied, no JSON is parsed.
fn skip_plain(r: &mut ByteReader, column_type: Type) -> Result<()> {
    match column_type {
        Type::Bool => drop(r.byte()?),
        Type::Int | Type::DateTime => drop(r.var_int()?),
        Type::Float => drop(r.bytes(8)?),
        Type::Binary | Type::Json | Type::String => drop(r.blob()?),
        Type::Decimal => {
            r.var_uint()?; // the scale, then a varint of any size
            while r.byte()? & 0x80 != 0 {}
        }
        Type::List | Type::Object => return Err(bad("A list or object has no plain encoding")),
    }
    Ok(())
}

/// Decodes a chunk part: `columns` are the columns of its column group in position order, and `wanted[j]` says
/// whether column j is decoded (the others are passed over). Gives one list of `row_count` values per wanted column,
/// and `None` for the others. With `keep`, one entry per row, only the rows it marks are needed: the value of any
/// other row may come back as null, and is passed over where that saves work.
pub(crate) fn decode_columnar(
    raw: &[u8],
    columns: &[&ColumnDef],
    row_count: usize,
    ordinal: u64,
    wanted: &[bool],
    keep: Option<&[bool]>,
) -> Result<Vec<Option<Vec<Value>>>> {
    // Every column stream holds at least one bit per row (a null bitmap or values): a larger row count is damage,
    // caught before anything is allocated for it.
    if row_count > 0 && row_count as u64 > raw.len() as u64 * 8 {
        return Err(bad(format!("Chunk {ordinal}: row count does not match its size")));
    }
    let mut r = ByteReader::new(raw);
    let mut out = Vec::with_capacity(columns.len());
    for (j, column) in columns.iter().enumerate() {
        let end = part_end(&mut r, raw.len(), ordinal)?;
        out.push(if wanted[j] {
            Some(decode_stream(raw, r.pos(), end, column, row_count, ordinal, keep)?)
        } else {
            None
        });
        r.set_pos(end);
    }
    if !r.eof() {
        return Err(bad(format!("Chunk {ordinal} has trailing bytes")));
    }
    Ok(out)
}

/// Where the stream that starts at the reader's place (its length first) ends. The reader is moved to its start.
fn part_end(r: &mut ByteReader, end: usize, ordinal: u64) -> Result<usize> {
    let length = r.var_uint()?;
    if length < 1 || length > (end - r.pos().min(end)) as u64 {
        return Err(bad(format!("Chunk {ordinal}: invalid stream length")));
    }
    Ok(r.pos() + length as usize)
}

/// One stream, `raw[start..end]`, of `entries` entries: rows for a column, or the entries of a part of a nested column.
/// `keep`: see [`decode_columnar`].
fn decode_stream(raw: &[u8], start: usize, end: usize, column: &ColumnDef, entries: usize, ordinal: u64, keep: Option<&[bool]>) -> Result<Vec<Value>> {
    // Every entry takes at least one bit.
    if entries as u64 > (end - start) as u64 * 8 + 8 {
        return Err(bad(format!(
            "Chunk {ordinal}: column part '{}': entry count does not match its size",
            column.name
        )));
    }
    let mut r = ByteReader::at(&raw[..end], start);
    let flags = r.byte()?;
    let encoding = flags & 0x0f;
    let column_type = column.column_type;
    if flags & 0xe0 != 0 {
        return Err(bad(format!("Chunk {ordinal}: reserved stream flags are set")));
    }
    if !allowed(column_type, encoding) {
        return Err(bad(format!(
            "Chunk {ordinal}: encoding {encoding} is not valid for a {} column",
            column_type.name()
        )));
    }
    let nulls = if flags & HAS_NULLS != 0 { Some(r.bytes((entries + 7) >> 3)?) } else { None };
    let count = match nulls {
        Some(_) => (0..entries).filter(|&e| !is_null(nulls, e)).count(),
        None => entries,
    };
    // Which of the entries that are not null are needed.
    let needed: Option<Vec<bool>> = keep.map(|keep| {
        (0..entries)
            .filter(|&e| !is_null(nulls, e))
            .map(|e| keep.get(e).copied().unwrap_or(true))
            .collect()
    });
    let is_needed = |i: usize| needed.as_ref().is_none_or(|needed| needed[i]);
    let mut values: Vec<Value> = Vec::with_capacity(count);
    match encoding {
        NESTED => values = decode_nested(raw, &mut r, end, column, count, ordinal)?,
        PLAIN => {
            for i in 0..count {
                if is_needed(i) {
                    values.push(read_plain(&mut r, column_type)?);
                } else {
                    skip_plain(&mut r, column_type)?;
                    values.push(Value::Null);
                }
            }
        }
        DELTA => {
            let mut previous: i64 = 0;
            for i in 0..count {
                let d = r.var_int()?;
                let v = if i == 0 {
                    d
                } else {
                    previous
                        .checked_add(d)
                        .ok_or_else(|| bad(format!("Chunk {ordinal}: a value is out of range")))?
                };
                values.push(if column_type == Type::DateTime { datetime(v)? } else { Value::Int(v) });
                previous = v;
            }
        }
        DICTIONARY => {
            let k = r.var_uint()?;
            // Each entry takes at least one byte.
            if k < 1 || k > r.remaining() as u64 {
                return Err(bad(format!("Chunk {ordinal}: invalid dictionary size")));
            }
            let mut dictionary = Vec::with_capacity(k as usize);
            for _ in 0..k {
                dictionary.push(read_plain(&mut r, column_type)?);
            }
            for i in 0..count {
                let id = r.var_uint()?;
                let entry = dictionary.get(usize::try_from(id).unwrap_or(usize::MAX));
                let entry = entry.ok_or_else(|| bad(format!("Chunk {ordinal}: dictionary index out of range")))?;
                values.push(if is_needed(i) { entry.clone() } else { Value::Null });
            }
        }
        BITMAP => {
            let bits = r.bytes((count + 7) >> 3)?;
            for i in 0..count {
                values.push(Value::Bool(bits[i >> 3] & (1 << (i & 7)) != 0));
            }
        }
        SCALED => {
            for _ in 0..count {
                let s = r.byte()?;
                values.push(Value::Float(match s {
                    255 => r.f64()?,
                    0..=22 => {
                        let m = r.var_int()?;
                        if m.unsigned_abs() > MAX_SCALED {
                            return Err(bad(format!("Chunk {ordinal}: scaled value out of range")));
                        }
                        // 10^s is exact in binary64 up to s = 22, and the division rounds once (spec 5.3).
                        m as f64 / 10f64.powi(i32::from(s))
                    }
                    _ => return Err(bad(format!("Chunk {ordinal}: invalid scale {s}"))),
                }));
            }
        }
        _ => return Err(bad(format!("Chunk {ordinal}: unknown encoding {encoding}"))),
    }
    if r.pos() != end {
        return Err(bad(format!("Chunk {ordinal}: stream length does not match its contents")));
    }
    if nulls.is_none() {
        return Ok(values);
    }
    let mut present = values.into_iter();
    Ok((0..entries)
        .map(|e| {
            if is_null(nulls, e) {
                Value::Null
            } else {
                present.next().unwrap_or(Value::Null)
            }
        })
        .collect())
}

/// A list's lengths (spec 5.4): one per list that is not null, plain or as differences, never null.
fn decode_lengths(raw: &[u8], start: usize, end: usize, count: usize, ordinal: u64) -> Result<Vec<usize>> {
    let invalid = || bad(format!("Chunk {ordinal}: list lengths are not valid"));
    let mut r = ByteReader::at(&raw[..end], start);
    let flags = r.byte()?;
    let encoding = flags & 0x0f;
    if flags & 0xf0 != 0 || (encoding != PLAIN && encoding != DELTA) || count > r.remaining() {
        return Err(invalid()); // a length takes at least one byte
    }
    let mut lengths = Vec::with_capacity(count);
    let mut previous: i64 = 0;
    for k in 0..count {
        let mut v = r.var_int()?;
        if encoding == DELTA && k > 0 {
            v = v.checked_add(previous).ok_or_else(invalid)?;
        }
        if v < 0 || v as u64 > MAX_ITEMS {
            return Err(invalid());
        }
        lengths.push(v as usize);
        previous = v;
    }
    if r.pos() != end {
        return Err(bad(format!("Chunk {ordinal}: stream length does not match its contents")));
    }
    Ok(lengths)
}

/// The values of a list or object column's entries that are not null (`present` of them), from its body at the
/// reader's place: each list as its items, each object with every field.
fn decode_nested(raw: &[u8], r: &mut ByteReader, end: usize, column: &ColumnDef, present: usize, ordinal: u64) -> Result<Vec<Value>> {
    let mut out = Vec::with_capacity(present);
    if column.column_type == Type::List {
        let item = column.item.as_deref().ok_or_else(|| bad("Catalog: a list without an item"))?;
        let lengths_end = part_end(r, end, ordinal)?;
        let lengths = decode_lengths(raw, r.pos(), lengths_end, present, ordinal)?;
        r.set_pos(lengths_end);
        let total: u64 = lengths.iter().map(|&n| n as u64).sum();
        if total > MAX_ITEMS {
            return Err(bad(format!("Chunk {ordinal}: too many list items")));
        }
        let items_end = part_end(r, end, ordinal)?;
        let mut items = decode_stream(raw, r.pos(), items_end, item, total as usize, ordinal, None)?.into_iter();
        r.set_pos(items_end);
        for n in lengths {
            out.push(Value::List(items.by_ref().take(n).collect()));
        }
    } else {
        let mut parts = Vec::with_capacity(column.fields.len());
        for field in &column.fields {
            if r.pos() == end {
                // A field added after this chunk was written (spec 5.4): null for each object.
                if field.required {
                    return Err(bad(format!("Chunk {ordinal}: field '{}' may not be null but has no stream", field.name)));
                }
                parts.push(None);
                continue;
            }
            let part_end_at = part_end(r, end, ordinal)?;
            parts.push(Some(decode_stream(raw, r.pos(), part_end_at, field, present, ordinal, None)?.into_iter()));
            r.set_pos(part_end_at);
        }
        for _ in 0..present {
            out.push(Value::Object(
                parts
                    .iter_mut()
                    .map(|part| part.as_mut().and_then(Iterator::next).unwrap_or(Value::Null))
                    .collect(),
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, column_type: Type) -> ColumnDef {
        ColumnDef {
            position: 0,
            name: name.into(),
            column_type,
            required: false,
            description: String::new(),
            attributes: String::new(),
            fields: Vec::new(),
            item: None,
        }
    }

    /// The worked example of spec 5.4: a list of objects { name: string, tags: list of string }, three rows.
    #[test]
    fn the_nested_example_of_the_specification() {
        let mut tags = column("tags", Type::List);
        tags.item = Some(Box::new(column("item", Type::String)));
        let mut object = column("item", Type::Object);
        object.fields = vec![column("name", Type::String), tags];
        let mut staff = column("staff", Type::List);
        staff.item = Some(Box::new(object));
        let raw = [
            0x17, 0x15, 0x02, 0x03, 0x00, 0x04, 0x00, 0x10, 0x05, 0x04, 0x10, 0x02, 0x01, 0x41, 0x09, 0x05, 0x03, 0x00, 0x02, 0x00, 0x03, 0x00, 0x01, 0x78,
        ];
        let decoded = decode_columnar(&raw, &[&staff], 3, 0, &[true], None).unwrap();
        let text = |s: &str| Value::String(s.into());
        assert_eq!(
            decoded[0].as_ref().unwrap(),
            &vec![
                Value::List(vec![
                    Value::Object(vec![text("A"), Value::List(vec![text("x")])]),
                    Value::Object(vec![Value::Null, Value::List(vec![])]),
                ]),
                Value::Null,
                Value::List(vec![]),
            ]
        );
        // The same bytes with one more, with one fewer, and with a row count they cannot hold.
        assert!(decode_columnar(&[&raw[..], &[0]].concat(), &[&staff], 3, 0, &[true], None).is_err());
        assert!(decode_columnar(&raw[..raw.len() - 1], &[&staff], 3, 0, &[true], None).is_err());
        assert!(decode_columnar(&raw, &[&staff], 1_000_000, 0, &[true], None).is_err());
    }

    /// With `keep`, the rows it marks are what a full decode gives, and the others are passed over: here the value of
    /// row 0 is not valid UTF-8, which only a decode of that row notices.
    #[test]
    fn only_the_rows_wanted_are_built() {
        let text = column("s", Type::String);
        // Plain, with nulls (row 1): \xff, null, "bc", "d".
        let raw = [0x09, 0x10, 0b0010, 0x01, 0xff, 0x02, b'b', b'c', 0x01, b'd'];
        assert!(decode_columnar(&raw, &[&text], 4, 0, &[true], None).is_err());
        let kept = decode_columnar(&raw, &[&text], 4, 0, &[true], Some(&[false, true, true, false])).unwrap();
        assert_eq!(
            kept[0].as_ref().unwrap(),
            &vec![Value::Null, Value::Null, Value::String("bc".into()), Value::Null]
        );
        // A stream that ends early is still refused.
        assert!(decode_columnar(
            &[&[0x08u8][..], &raw[1..9]].concat(),
            &[&text],
            4,
            0,
            &[true],
            Some(&[false, false, false, false])
        )
        .is_err());
        // A dictionary: "x", "yy"; rows 1, 0, 1.
        let raw = [0x0a, 0x02, 0x02, 0x01, b'x', 0x02, b'y', b'y', 0x01, 0x00, 0x01];
        let all = decode_columnar(&raw[..], &[&text], 3, 0, &[true], None);
        let kept = decode_columnar(&raw[..], &[&text], 3, 0, &[true], Some(&[true, false, true]));
        let (all, kept) = (all.unwrap().remove(0).unwrap(), kept.unwrap().remove(0).unwrap());
        assert_eq!((&kept[0], &kept[2]), (&all[0], &all[2]));
        assert_eq!(all[1], Value::String("x".into()));
        // A decimal of several bytes, an int and a float are passed over by their own lengths.
        let decimal = column("d", Type::Decimal);
        let raw = [0x07, 0x00, 0x02, 0x80, 0x80, 0x01, 0x00, 0x02];
        let kept = decode_columnar(&raw, &[&decimal], 2, 0, &[true], Some(&[false, true])).unwrap();
        assert_eq!(
            kept[0].as_ref().unwrap()[1],
            decode_columnar(&raw, &[&decimal], 2, 0, &[true], None).unwrap()[0].as_ref().unwrap()[1]
        );
    }

    /// A datetime stored in a file is refused on read when it falls outside years 1 to 9999 (spec 5.1), so a file
    /// another implementation could once write is not read as a different or an impossible instant. This is the read
    /// gate that the C, Python, Java, Go, Swift and C++ bindings share through the core.
    #[test]
    fn a_datetime_out_of_range_is_refused_on_read() {
        let col = column("t", Type::DateTime);
        // A single-row plain stream (encoding byte 0x00, no nulls) holding one zigzag-varint instant.
        let encode = |ms: i64| {
            let mut body = vec![0x00u8];
            crate::writer::put_var_int(&mut body, ms);
            let mut raw = vec![body.len() as u8];
            raw.extend(body);
            raw
        };
        let read = |ms: i64| decode_columnar(&encode(ms), &[&col], 1, 0, &[true], None);
        // The boundaries and an instant between them decode to their values.
        for ms in [MIN_DATE_MS, -1, 0, 1, MAX_DATE_MS] {
            assert_eq!(read(ms).unwrap()[0].as_ref().unwrap(), &vec![Value::DateTime(ms)]);
        }
        // One millisecond past 9999-12-31T23:59:59.999Z (year 10000) and one before 0001-01-01T00:00:00Z (year 0).
        assert!(read(MAX_DATE_MS + 1).is_err());
        assert!(read(MIN_DATE_MS - 1).is_err());
    }

    #[test]
    fn scalar_encodings() {
        let int = column("n", Type::Int);
        // delta: 5, 7, 4 as zigzag 10, 4, 5; with a null in the middle row of four.
        let raw = [0x05, 0x11, 0b0100, 0x0a, 0x04, 0x05];
        assert_eq!(
            decode_columnar(&raw, &[&int], 4, 0, &[true], None).unwrap()[0].as_ref().unwrap(),
            &vec![Value::Int(5), Value::Int(7), Value::Null, Value::Int(4)]
        );
        let float = column("f", Type::Float);
        // scaled: 12.5 as s = 1, m = 125 (zigzag 250); then -0 stored whole.
        let mut raw = vec![0x0d, 0x04, 0x01, 0xfa, 0x01, 0xff];
        raw.extend_from_slice(&(-0.0f64).to_le_bytes());
        let values = decode_columnar(&raw, &[&float], 2, 0, &[true], None).unwrap().remove(0).unwrap();
        assert_eq!(values[0], Value::Float(12.5));
        assert!(matches!(values[1], Value::Float(v) if v == 0.0 && v.is_sign_negative()));
        let text = column("s", Type::String);
        // dictionary of 2: "a", "bc"; values 1, 0, 1. Then an index out of range.
        let raw = [0x0a, 0x02, 0x02, 0x01, b'a', 0x02, b'b', b'c', 0x01, 0x00, 0x01];
        let values = decode_columnar(&raw, &[&text], 3, 0, &[true], None).unwrap().remove(0).unwrap();
        assert_eq!(values, vec![Value::String("bc".into()), Value::String("a".into()), Value::String("bc".into())]);
        assert!(decode_columnar(
            &[0x0a, 0x02, 0x02, 0x01, b'a', 0x02, b'b', b'c', 0x01, 0x00, 0x02],
            &[&text],
            3,
            0,
            &[true],
            None
        )
        .is_err());
        // An encoding that is not a string's, a reserved flag, and a column that is passed over.
        assert!(decode_columnar(&[0x02, 0x03, 0x00], &[&text], 1, 0, &[true], None).is_err());
        assert!(decode_columnar(&[0x03, 0x20, 0x01, b'a'], &[&text], 1, 0, &[true], None).is_err());
        assert!(decode_columnar(&[0x03, 0x00, 0x01, b'a'], &[&text], 1, 0, &[false], None).unwrap()[0].is_none());
    }
}
