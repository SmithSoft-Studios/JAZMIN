//! Rows as an Arrow IPC stream (the Apache Arrow columnar format, version 1, metadata version 5): a schema, then
//! one record batch for each chunk of the table that has rows to give, then the end-of-stream mark. Any Arrow
//! library reads it: pyarrow, pandas and polars through it, Arrow for Java, C++ and JavaScript.
//!
//! The crate writes the format itself: the messages are small FlatBuffers tables (`Message.fbs`, `Schema.fbs`),
//! and the columns are plain buffers.
//!
//! | JAZMIN | Arrow |
//! |---|---|
//! | `bool` | `Bool` |
//! | `int` | `Int` (64 bits, signed) |
//! | `float` | `FloatingPoint` (double) |
//! | `string` | `Utf8` |
//! | `binary` | `Binary` |
//! | `datetime` | `Timestamp` (milliseconds, `UTC`) |
//! | `decimal` | `Utf8`, the canonical text (`12.50`), with the field metadata `jazmin:type` = `decimal` |
//! | `json` | `Utf8`, the JSON text, as the extension type `arrow.json` |
//! | `list` | `List` of its item type |
//! | `object` | `Struct` of its fields |
//!
//! A decimal is text because each JAZMIN value has its own number of digits after the point, up to 255, and an
//! Arrow decimal column has one scale and at most 76 digits: text loses nothing.

use crate::error::{bad, Error, Result};
use crate::export::json_text;
use crate::value::{Column, Type, Value};

/// A FlatBuffers buffer, built from its end to its start: an object is written before what points to it, and a
/// place is its distance from the end of the buffer. The bytes are kept in reverse until [`Flat::finish`].
struct Flat {
    reversed: Vec<u8>,
}

/// A field of a FlatBuffers table.
#[derive(Clone, Copy)]
enum Slot {
    /// Left out: a reader takes the default.
    Absent,
    Byte(u8),
    Short(i16),
    Int(i32),
    Long(i64),
    /// A string, a vector or a table written earlier, by its place.
    Offset(usize),
}

impl Flat {
    fn new() -> Flat {
        Flat { reversed: Vec::new() }
    }

    fn at(&self) -> usize {
        self.reversed.len()
    }

    /// Zero bytes, so that after `more` further bytes the place is a multiple of `alignment`.
    fn pad(&mut self, alignment: usize, more: usize) {
        while !(self.reversed.len() + more).is_multiple_of(alignment) {
            self.reversed.push(0);
        }
    }

    fn put(&mut self, bytes: &[u8]) {
        self.reversed.extend(bytes.iter().rev());
    }

    /// A 32-bit offset from where it is written to an object written earlier.
    fn offset(&mut self, target: usize) {
        let from = self.at() + 4;
        self.put(&((from - target) as u32).to_le_bytes());
    }

    fn string(&mut self, text: &str) -> usize {
        self.pad(4, text.len() + 1);
        self.reversed.push(0);
        self.put(text.as_bytes());
        self.put(&(text.len() as u32).to_le_bytes());
        self.at()
    }

    /// A vector of offsets to objects written earlier.
    fn offsets(&mut self, targets: &[usize]) -> usize {
        self.pad(4, 0);
        for target in targets.iter().rev() {
            self.offset(*target);
        }
        self.put(&(targets.len() as u32).to_le_bytes());
        self.at()
    }

    /// A vector of structs of two 64-bit numbers each (`FieldNode`, `Buffer`).
    fn pairs(&mut self, items: &[[i64; 2]]) -> usize {
        self.pad(8, 0);
        for [first, second] in items.iter().rev() {
            self.put(&second.to_le_bytes());
            self.put(&first.to_le_bytes());
        }
        self.put(&(items.len() as u32).to_le_bytes());
        self.at()
    }

    /// A table: its fields, then the list of where each is (the vtable).
    fn table(&mut self, slots: &[Slot]) -> usize {
        let start = self.at();
        let mut places = vec![0usize; slots.len()];
        for (slot, place) in slots.iter().zip(&mut places) {
            match *slot {
                Slot::Absent => continue,
                Slot::Byte(v) => self.put(&[v]),
                Slot::Short(v) => {
                    self.pad(2, 0);
                    self.put(&v.to_le_bytes());
                }
                Slot::Int(v) => {
                    self.pad(4, 0);
                    self.put(&v.to_le_bytes());
                }
                Slot::Long(v) => {
                    self.pad(8, 0);
                    self.put(&v.to_le_bytes());
                }
                Slot::Offset(target) => {
                    self.pad(4, 0);
                    self.offset(target);
                }
            }
            *place = self.at();
        }
        // The table starts with the distance back to its vtable, filled in once the vtable is written.
        self.pad(4, 0);
        self.put(&[0; 4]);
        let table = self.at();
        for place in places.iter().rev() {
            let distance = if *place == 0 { 0 } else { table - place };
            self.put(&(distance as u16).to_le_bytes());
        }
        self.put(&((table - start) as u16).to_le_bytes());
        self.put(&((slots.len() as u16 + 2) * 2).to_le_bytes());
        let distance = ((self.at() - table) as i32).to_le_bytes();
        for (i, byte) in distance.iter().enumerate() {
            self.reversed[table - 1 - i] = *byte;
        }
        table
    }

    /// The finished buffer, which starts with the offset to its root table. Its length is a multiple of 8.
    fn finish(mut self, root: usize) -> Vec<u8> {
        self.pad(8, 4);
        self.offset(root);
        self.reversed.reverse();
        self.reversed
    }
}

// Message.fbs and Schema.fbs: the numbers of the union members and enum values used here.
const METADATA_V5: i16 = 4;
const HEADER_SCHEMA: u8 = 1;
const HEADER_RECORD_BATCH: u8 = 3;
const TYPE_INT: u8 = 2;
const TYPE_FLOATING_POINT: u8 = 3;
const TYPE_BINARY: u8 = 4;
const TYPE_UTF8: u8 = 5;
const TYPE_BOOL: u8 = 6;
const TYPE_TIMESTAMP: u8 = 10;
const TYPE_LIST: u8 = 12;
const TYPE_STRUCT: u8 = 13;
const PRECISION_DOUBLE: i16 = 2;
const UNIT_MILLISECOND: i16 = 1;

/// An encapsulated message (the continuation mark, the length of the metadata, the metadata) with its body.
fn message(header_type: u8, header: impl FnOnce(&mut Flat) -> usize, body: &[u8], out: &mut dyn std::io::Write) -> Result<()> {
    let mut flat = Flat::new();
    let header = header(&mut flat);
    // Message: version, header (its kind, then the table), bodyLength.
    let root = flat.table(&[
        Slot::Short(METADATA_V5),
        Slot::Byte(header_type),
        Slot::Offset(header),
        Slot::Long(body.len() as i64),
    ]);
    let metadata = flat.finish(root);
    out.write_all(&[0xff; 4])?;
    out.write_all(&(metadata.len() as i32).to_le_bytes())?;
    out.write_all(&metadata)?;
    out.write_all(body)?;
    Ok(())
}

fn key_values(flat: &mut Flat, pairs: &[(&str, &str)]) -> usize {
    let mut tables = Vec::with_capacity(pairs.len());
    for (key, value) in pairs {
        let (key, value) = (flat.string(key), flat.string(value));
        tables.push(flat.table(&[Slot::Offset(key), Slot::Offset(value)]));
    }
    flat.offsets(&tables)
}

/// A `Field`: name, nullable, type (its kind, then the table), dictionary, children, custom_metadata. `nullable`
/// is the column's own, or true for a field of an object that can itself be null.
fn field(flat: &mut Flat, column: &Column, name: &str, nullable: bool) -> Result<usize> {
    let mut children = Vec::new();
    match column.column_type {
        Type::List => {
            let item = column.item.as_deref().ok_or_else(|| bad(format!("List column '{name}' has no item type")))?;
            children.push(field(flat, item, "item", item.nullable)?);
        }
        Type::Object => {
            for child in &column.fields {
                children.push(field(flat, child, &child.name, child.nullable || nullable)?);
            }
        }
        _ => {}
    }
    let children = flat.offsets(&children);
    let (kind, table) = match column.column_type {
        Type::Bool => (TYPE_BOOL, flat.table(&[])),
        Type::Int => (TYPE_INT, flat.table(&[Slot::Int(64), Slot::Byte(1)])),
        Type::Float => (TYPE_FLOATING_POINT, flat.table(&[Slot::Short(PRECISION_DOUBLE)])),
        Type::Decimal | Type::String | Type::Json => (TYPE_UTF8, flat.table(&[])),
        Type::Binary => (TYPE_BINARY, flat.table(&[])),
        Type::DateTime => {
            let zone = flat.string("UTC");
            (TYPE_TIMESTAMP, flat.table(&[Slot::Short(UNIT_MILLISECOND), Slot::Offset(zone)]))
        }
        Type::List => (TYPE_LIST, flat.table(&[])),
        Type::Object => (TYPE_STRUCT, flat.table(&[])),
    };
    let metadata = match column.column_type {
        Type::Decimal => Slot::Offset(key_values(flat, &[("jazmin:type", "decimal")])),
        Type::Json => Slot::Offset(key_values(flat, &[("ARROW:extension:name", "arrow.json"), ("ARROW:extension:metadata", "")])),
        _ => Slot::Absent,
    };
    let name = flat.string(name);
    Ok(flat.table(&[
        Slot::Offset(name),
        Slot::Byte(nullable as u8),
        Slot::Byte(kind),
        Slot::Offset(table),
        Slot::Absent,
        Slot::Offset(children),
        metadata,
    ]))
}

/// The start of a stream: the schema of the columns.
pub(crate) fn write_schema(columns: &[Column], out: &mut dyn std::io::Write) -> Result<()> {
    let mut failed = None;
    message(
        HEADER_SCHEMA,
        |flat| {
            let mut fields = Vec::with_capacity(columns.len());
            for column in columns {
                match field(flat, column, &column.name, column.nullable) {
                    Ok(place) => fields.push(place),
                    Err(error) => failed = Some(error),
                }
            }
            let fields = flat.offsets(&fields);
            // Schema: endianness (little), fields.
            flat.table(&[Slot::Short(0), Slot::Offset(fields)])
        },
        &[],
        out,
    )?;
    failed.map_or(Ok(()), Err)
}

/// The end of a stream.
pub(crate) fn write_end(out: &mut dyn std::io::Write) -> Result<()> {
    out.write_all(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0])?;
    Ok(())
}

/// The body of a record batch as it is made: the buffers, each padded to 8 bytes, with where each is and each
/// column's length and count of nulls, in the order Arrow reads them (a column, then its children).
#[derive(Default)]
struct Body {
    bytes: Vec<u8>,
    buffers: Vec<[i64; 2]>,
    nodes: Vec<[i64; 2]>,
}

impl Body {
    fn buffer(&mut self, write: impl FnOnce(&mut Vec<u8>)) {
        let start = self.bytes.len();
        write(&mut self.bytes);
        self.buffers.push([start as i64, (self.bytes.len() - start) as i64]);
        while !self.bytes.len().is_multiple_of(8) {
            self.bytes.push(0);
        }
    }

    /// A bit for each value, the first in the lowest bit of the first byte.
    fn bits(&mut self, count: usize, set: impl Fn(usize) -> bool) {
        self.buffer(|bytes| {
            let start = bytes.len();
            bytes.resize(start + count.div_ceil(8), 0);
            for i in (0..count).filter(|i| set(*i)) {
                bytes[start + i / 8] |= 1 << (i % 8);
            }
        });
    }

    /// The offsets of variable-length values: where each starts in the data, and where the last ends.
    fn ends(&mut self, name: &str, lengths: impl Iterator<Item = usize>) -> Result<()> {
        let mut end = 0usize;
        let mut too_long = false;
        self.buffer(|bytes| {
            bytes.extend_from_slice(&0i32.to_le_bytes());
            for length in lengths {
                end += length;
                too_long |= end > i32::MAX as usize;
                bytes.extend_from_slice(&(end as i32).to_le_bytes());
            }
        });
        if too_long {
            return Err(Error::Unsupported(format!(
                "Column '{name}' holds more than 2 GB in one chunk of the table, which an Arrow column of this kind cannot"
            )));
        }
        Ok(())
    }
}

fn mismatch(name: &str) -> Error {
    bad(format!("Column '{name}' holds a value that is not of its type"))
}

/// One column of a batch: its node, its buffers, then its children.
fn column(body: &mut Body, column_def: &Column, values: &[&Value]) -> Result<()> {
    let name = &column_def.name;
    let nulls = values.iter().filter(|v| matches!(v, Value::Null)).count();
    body.nodes.push([values.len() as i64, nulls as i64]);
    // Validity: left empty when no value is null.
    if nulls == 0 {
        body.buffer(|_| {});
    } else {
        body.bits(values.len(), |i| !matches!(values[i], Value::Null));
    }
    let wrong = |v: &Value| !matches!(v, Value::Null) && !fits(column_def.column_type, v);
    if values.iter().any(|v| wrong(v)) {
        return Err(mismatch(name));
    }
    match column_def.column_type {
        Type::Bool => body.bits(values.len(), |i| matches!(values[i], Value::Bool(true))),
        Type::Int | Type::DateTime => body.buffer(|bytes| {
            for v in values {
                let n = match v {
                    Value::Int(n) | Value::DateTime(n) => *n,
                    _ => 0,
                };
                bytes.extend_from_slice(&n.to_le_bytes());
            }
        }),
        Type::Float => body.buffer(|bytes| {
            for v in values {
                let n = if let Value::Float(n) = v { *n } else { 0.0 };
                bytes.extend_from_slice(&n.to_le_bytes());
            }
        }),
        Type::String | Type::Decimal | Type::Binary => {
            let bytes_of = |v: &'_ Value| -> usize {
                match v {
                    Value::String(s) | Value::Decimal(s) => s.len(),
                    Value::Binary(b) => b.len(),
                    _ => 0,
                }
            };
            body.ends(name, values.iter().map(|v| bytes_of(v)))?;
            body.buffer(|bytes| {
                for v in values {
                    match v {
                        Value::String(s) | Value::Decimal(s) => bytes.extend_from_slice(s.as_bytes()),
                        Value::Binary(b) => bytes.extend_from_slice(b),
                        _ => {}
                    }
                }
            });
        }
        Type::Json => {
            let mut text = String::new();
            let mut lengths = Vec::with_capacity(values.len());
            for v in values {
                let before = text.len();
                if let Value::Json(json) = v {
                    json_text(&mut text, json);
                }
                lengths.push(text.len() - before);
            }
            body.ends(name, lengths.into_iter())?;
            body.buffer(|bytes| bytes.extend_from_slice(text.as_bytes()));
        }
        Type::List => {
            let item = column_def
                .item
                .as_deref()
                .ok_or_else(|| bad(format!("List column '{name}' has no item type")))?;
            let items_of = |v: &'_ Value| -> usize {
                match v {
                    Value::List(items) => items.len(),
                    _ => 0,
                }
            };
            body.ends(name, values.iter().map(|v| items_of(v)))?;
            let mut items: Vec<&Value> = Vec::new();
            for v in values {
                if let Value::List(list) = v {
                    items.extend(list.iter());
                }
            }
            column(body, item, &items)?;
        }
        Type::Object => {
            for (at, child) in column_def.fields.iter().enumerate() {
                let mut of_field: Vec<&Value> = Vec::with_capacity(values.len());
                for v in values {
                    of_field.push(match v {
                        Value::Object(fields) => fields.get(at).ok_or_else(|| mismatch(name))?,
                        // An object that is null has no fields: each is null here.
                        _ => &Value::Null,
                    });
                }
                column(body, child, &of_field)?;
            }
        }
    }
    Ok(())
}

fn fits(column_type: Type, value: &Value) -> bool {
    matches!(
        (column_type, value),
        (Type::Bool, Value::Bool(_))
            | (Type::Int, Value::Int(_))
            | (Type::Float, Value::Float(_))
            | (Type::Decimal, Value::Decimal(_))
            | (Type::String, Value::String(_))
            | (Type::DateTime, Value::DateTime(_))
            | (Type::Binary, Value::Binary(_))
            | (Type::Json, Value::Json(_))
            | (Type::List, Value::List(_))
            | (Type::Object, Value::Object(_))
    )
}

/// A record batch: these rows, each with a value for each of the columns.
pub(crate) fn write_batch(columns: &[Column], rows: &[Vec<Value>], out: &mut dyn std::io::Write) -> Result<()> {
    let mut body = Body::default();
    let mut values: Vec<&Value> = Vec::with_capacity(rows.len());
    for (at, column_def) in columns.iter().enumerate() {
        values.clear();
        for row in rows {
            values.push(row.get(at).ok_or_else(|| mismatch(&column_def.name))?);
        }
        column(&mut body, column_def, &values)?;
    }
    message(
        HEADER_RECORD_BATCH,
        |flat| {
            let buffers = flat.pairs(&body.buffers);
            let nodes = flat.pairs(&body.nodes);
            // RecordBatch: length, nodes, buffers.
            flat.table(&[Slot::Long(rows.len() as i64), Slot::Offset(nodes), Slot::Offset(buffers)])
        },
        &body.bytes,
        out,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(bytes: &[u8], at: usize) -> usize {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
    }

    fn u16_at(bytes: &[u8], at: usize) -> usize {
        u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()) as usize
    }

    /// Where field `slot` of the table at `table` is, as a FlatBuffers reader finds it; `None` when left out.
    fn field_at(bytes: &[u8], table: usize, slot: usize) -> Option<usize> {
        let vtable = table - i32::from_le_bytes(bytes[table..table + 4].try_into().unwrap()) as usize;
        let entry = 4 + 2 * slot;
        let distance = if entry < u16_at(bytes, vtable) { u16_at(bytes, vtable + entry) } else { 0 };
        (distance != 0).then(|| table + distance)
    }

    #[test]
    fn a_flatbuffers_table_is_read_back_as_it_was_written() {
        let mut flat = Flat::new();
        let text = flat.string("héllo");
        let pairs = flat.pairs(&[[1, 2], [3, 4]]);
        let inner = flat.table(&[]);
        let list = flat.offsets(&[inner, inner]);
        let root = flat.table(&[
            Slot::Short(-7),
            Slot::Absent,
            Slot::Byte(9),
            Slot::Offset(text),
            Slot::Long(1 << 40),
            Slot::Int(-5),
            Slot::Offset(pairs),
            Slot::Offset(list),
        ]);
        let bytes = flat.finish(root);
        assert_eq!(bytes.len() % 8, 0);
        let table = u32_at(&bytes, 0);
        let at = |slot| field_at(&bytes, table, slot);
        assert_eq!(i16::from_le_bytes(bytes[at(0).unwrap()..][..2].try_into().unwrap()), -7);
        assert_eq!(at(1), None);
        assert_eq!(bytes[at(2).unwrap()], 9);
        // Every number sits at a multiple of its own size.
        assert_eq!((at(0).unwrap() % 2, at(4).unwrap() % 8, at(5).unwrap() % 4), (0, 0, 0));
        assert_eq!(i64::from_le_bytes(bytes[at(4).unwrap()..][..8].try_into().unwrap()), 1 << 40);
        assert_eq!(i32::from_le_bytes(bytes[at(5).unwrap()..][..4].try_into().unwrap()), -5);
        let string = at(3).unwrap() + u32_at(&bytes, at(3).unwrap());
        assert_eq!((string % 4, u32_at(&bytes, string)), (0, 6));
        assert_eq!(&bytes[string + 4..string + 11], "héllo\0".as_bytes());
        let vector = at(6).unwrap() + u32_at(&bytes, at(6).unwrap());
        assert_eq!((u32_at(&bytes, vector), (vector + 4) % 8), (2, 0));
        let numbers: Vec<i64> = (0..4)
            .map(|i| i64::from_le_bytes(bytes[vector + 4 + 8 * i..][..8].try_into().unwrap()))
            .collect();
        assert_eq!(numbers, [1, 2, 3, 4]);
        let tables = at(7).unwrap() + u32_at(&bytes, at(7).unwrap());
        assert_eq!(u32_at(&bytes, tables), 2);
        let first = tables + 4 + u32_at(&bytes, tables + 4);
        let second = tables + 8 + u32_at(&bytes, tables + 8);
        assert_eq!(first, second);
        assert_eq!(field_at(&bytes, first, 0), None);
    }

    fn plain(name: &str, column_type: Type, nullable: bool) -> Column {
        Column {
            name: name.into(),
            column_type,
            nullable,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }
    }

    #[test]
    fn a_batch_has_a_node_and_its_buffers_for_each_column() {
        let columns = [
            plain("n", Type::Int, false),
            plain("s", Type::String, true),
            plain("b", Type::Bool, true),
            Column {
                item: Some(Box::new(plain("item", Type::Float, true))),
                ..plain("l", Type::List, true)
            },
        ];
        let rows = [
            vec![
                Value::Int(1),
                Value::String("ab".into()),
                Value::Bool(true),
                Value::List(vec![Value::Float(1.5), Value::Null]),
            ],
            vec![Value::Int(-2), Value::Null, Value::Bool(false), Value::Null],
            vec![Value::Int(3), Value::String("ç".into()), Value::Null, Value::List(Vec::new())],
        ];
        let mut body = Body::default();
        for (at, column_def) in columns.iter().enumerate() {
            let values: Vec<&Value> = rows.iter().map(|row| &row[at]).collect();
            column(&mut body, column_def, &values).unwrap();
        }
        // n, s, b, l, and the items of l.
        assert_eq!(body.nodes, [[3, 0], [3, 1], [3, 1], [3, 1], [2, 1]]);
        let lengths: Vec<i64> = body.buffers.iter().map(|b| b[1]).collect();
        // n: no validity, 3 numbers. s: validity, 4 offsets, 4 bytes. b: validity, bits. l: validity, 4 offsets.
        // items: validity, 2 numbers.
        assert_eq!(lengths, [0, 24, 1, 16, 4, 1, 1, 1, 16, 1, 16]);
        assert!(body.buffers.iter().all(|b| b[0] % 8 == 0));
        let buffer = |i: usize| &body.bytes[body.buffers[i][0] as usize..][..body.buffers[i][1] as usize];
        assert_eq!(buffer(2), [0b101]);
        assert_eq!(buffer(3), [0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0]);
        assert_eq!(buffer(4), "abç".as_bytes());
        assert_eq!((buffer(5), buffer(6)), (&[0b011u8][..], &[0b001u8][..]));
        assert_eq!(buffer(8), [0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0]);
        // A value that is not of its column's type is refused, not written.
        let wrong = column(&mut Body::default(), &columns[0], &[&Value::Bool(true)]).unwrap_err();
        assert_eq!(wrong.kind(), "format");
    }

    #[test]
    fn a_stream_is_messages_of_whole_eight_bytes() {
        let columns = [plain("when", Type::DateTime, true), plain("amount", Type::Decimal, true)];
        let mut out = Vec::new();
        write_schema(&columns, &mut out).unwrap();
        let schema = out.len();
        write_batch(&columns, &[vec![Value::DateTime(1000), Value::Decimal("1.50".into())]], &mut out).unwrap();
        write_end(&mut out).unwrap();
        assert_eq!((&out[..4], schema % 8, out.len() % 8), (&[0xffu8; 4][..], 0, 0));
        assert_eq!(u32_at(&out, 4), schema - 8);
        // The schema message: version 5, a schema, no body.
        let message = 8 + u32_at(&out, 8);
        assert_eq!(u16_at(&out, field_at(&out, message, 0).unwrap()), METADATA_V5 as usize);
        assert_eq!(out[field_at(&out, message, 1).unwrap()], HEADER_SCHEMA);
        assert_eq!(i64::from_le_bytes(out[field_at(&out, message, 3).unwrap()..][..8].try_into().unwrap()), 0);
        // The batch: its body follows its metadata, and holds what the message says.
        let metadata = u32_at(&out, schema + 4);
        let message = schema + 8 + u32_at(&out, schema + 8);
        assert_eq!(out[field_at(&out, message, 1).unwrap()], HEADER_RECORD_BATCH);
        let body = i64::from_le_bytes(out[field_at(&out, message, 3).unwrap()..][..8].try_into().unwrap()) as usize;
        assert_eq!(schema + 8 + metadata + body + 8, out.len());
        assert_eq!(&out[out.len() - 8..], [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
        assert!(out.windows(4).any(|w| w == b"1.50"));
    }
}
