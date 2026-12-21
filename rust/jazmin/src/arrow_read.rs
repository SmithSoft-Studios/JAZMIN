//! Rows from Arrow record batches, the other way round from [`crate::arrow`]: the messages of an Arrow IPC stream
//! (metadata version 5) as rows for a [`crate::Writer`], an update or an append.
//!
//! | Arrow | JAZMIN, when the columns are taken from the schema |
//! |---|---|
//! | `Bool` | `bool` |
//! | `Int`, 8 to 64 bits, signed or not | `int` |
//! | `FloatingPoint`, single or double | `float` |
//! | `Utf8`, `LargeUtf8` | `string`; `json` as the extension type `arrow.json`; `decimal` with the field metadata `jazmin:type` |
//! | `Binary`, `LargeBinary` | `binary` |
//! | `Timestamp` with a time zone, any unit | `datetime`: what is less than a millisecond is cut off |
//! | `Decimal`, 128 bits | `decimal`, with the digits after the point that the type has |
//! | `List`, `LargeList` | `list` |
//! | `Struct` | `object` |
//!
//! Every other type is refused by name, as are dictionaries and compressed buffers: an Arrow library changes them to
//! these. Nothing in a message is trusted: each place in it is checked before it is read.

use crate::error::{bad, Error, Result};
use crate::json::Json;
use crate::value::{Column, Type, Value};

/// Lists and structs nested deeper than this are refused: more than a JAZMIN column can be.
const MAX_DEPTH: usize = 66;

fn broken() -> Error {
    bad("The Arrow data is damaged")
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

/// `N` bytes at a place.
fn array<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N]> {
    at.checked_add(N)
        .and_then(|end| bytes.get(at..end))
        .and_then(|part| part.try_into().ok())
        .ok_or_else(broken)
}

/// A table of a FlatBuffers buffer: its fields are found by its vtable, and one that is left out has its default.
#[derive(Clone, Copy)]
struct Flat<'a> {
    bytes: &'a [u8],
    at: usize,
    vtable: usize,
    size: usize,
}

impl<'a> Flat<'a> {
    fn at(bytes: &'a [u8], at: usize) -> Result<Flat<'a>> {
        let back = i64::from(i32::from_le_bytes(array(bytes, at)?));
        let vtable = usize::try_from(at as i64 - back).map_err(|_| broken())?;
        let size = usize::from(u16::from_le_bytes(array(bytes, vtable)?));
        Ok(Flat { bytes, at, vtable, size })
    }

    /// Where a field is, if it is there.
    fn place(&self, field: usize) -> Result<Option<usize>> {
        let slot = 4 + 2 * field;
        if slot + 2 > self.size {
            return Ok(None);
        }
        let distance = usize::from(u16::from_le_bytes(array(self.bytes, self.vtable + slot)?));
        Ok((distance != 0).then_some(self.at + distance))
    }

    fn byte(&self, field: usize) -> Result<u8> {
        self.place(field)?.map_or(Ok(0), |at| Ok(array::<1>(self.bytes, at)?[0]))
    }

    fn short(&self, field: usize) -> Result<i16> {
        self.place(field)?.map_or(Ok(0), |at| Ok(i16::from_le_bytes(array(self.bytes, at)?)))
    }

    fn int(&self, field: usize, default: i32) -> Result<i32> {
        self.place(field)?.map_or(Ok(default), |at| Ok(i32::from_le_bytes(array(self.bytes, at)?)))
    }

    fn long(&self, field: usize) -> Result<i64> {
        self.place(field)?.map_or(Ok(0), |at| Ok(i64::from_le_bytes(array(self.bytes, at)?)))
    }

    /// Where the object is that an offset at `at` leads to.
    fn follow(&self, at: usize) -> Result<usize> {
        let distance = u32::from_le_bytes(array(self.bytes, at)?) as usize;
        at.checked_add(distance).ok_or_else(broken)
    }

    fn table(&self, field: usize) -> Result<Option<Flat<'a>>> {
        self.place(field)?.map(|at| Flat::at(self.bytes, self.follow(at)?)).transpose()
    }

    /// A vector: where its first item is, and how many there are of `size` bytes each, all inside the buffer.
    fn vector(&self, field: usize, size: usize) -> Result<(usize, usize)> {
        let Some(at) = self.place(field)? else {
            return Ok((0, 0));
        };
        let start = self.follow(at)?;
        let count = u32::from_le_bytes(array(self.bytes, start)?) as usize;
        let first = start + 4;
        let end = count.checked_mul(size).and_then(|length| first.checked_add(length));
        if end.is_none_or(|end| end > self.bytes.len()) {
            return Err(broken());
        }
        Ok((first, count))
    }

    fn text(&self, field: usize) -> Result<Option<&'a str>> {
        if self.place(field)?.is_none() {
            return Ok(None);
        }
        let (first, count) = self.vector(field, 1)?;
        std::str::from_utf8(&self.bytes[first..first + count]).map(Some).map_err(|_| broken())
    }

    fn tables(&self, field: usize) -> Result<Vec<Flat<'a>>> {
        let (first, count) = self.vector(field, 4)?;
        (0..count).map(|i| Flat::at(self.bytes, self.follow(first + 4 * i)?)).collect()
    }

    /// A vector of structs of two 64-bit numbers each (`FieldNode`, `Buffer`), none negative.
    fn pairs(&self, field: usize) -> Result<Vec<[usize; 2]>> {
        let (first, count) = self.vector(field, 16)?;
        let number = |at| usize::try_from(i64::from_le_bytes(array(self.bytes, at)?)).map_err(|_| broken());
        (0..count).map(|i| Ok([number(first + 16 * i)?, number(first + 16 * i + 8)?])).collect()
    }
}

/// An encapsulated message: its header, which must be of the kind wanted, and its body.
fn message(bytes: &[u8], kind: u8) -> Result<(Flat<'_>, &[u8])> {
    if array::<4>(bytes, 0)? != [0xff; 4] {
        return Err(broken());
    }
    let size = usize::try_from(i32::from_le_bytes(array(bytes, 4)?)).map_err(|_| broken())?;
    let metadata = bytes.get(8..8 + size).ok_or_else(broken)?;
    let root = Flat::at(metadata, u32::from_le_bytes(array(metadata, 0)?) as usize)?;
    // Message: version, the header's kind, the header, bodyLength.
    if root.byte(1)? != kind {
        return Err(broken());
    }
    let length = usize::try_from(root.long(3)?).map_err(|_| broken())?;
    let body = bytes[8 + size..].get(..length).ok_or_else(broken)?;
    Ok((root.table(2)?.ok_or_else(broken)?, body))
}

/// What is at the front of the bytes of an Arrow IPC stream (see [`arrow_piece`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowPiece {
    /// The schema's message, whole, of this many bytes: for [`ArrowSchema::read`].
    Schema(usize),
    /// A record batch's message, whole, of this many bytes: for [`ArrowSchema::rows`].
    Batch(usize),
    /// The mark that ends the stream, of this many bytes.
    End(usize),
    /// The start of a message, or nothing: more bytes are needed to say.
    More,
}

/// What the bytes of an Arrow IPC stream start with, so that a stream that comes in pieces cut anywhere can be given
/// to [`ArrowSchema`] a message at a time. A message that is neither a schema nor a record batch is refused: a
/// dictionary as [`Error::Unsupported`], anything else as damaged.
pub fn arrow_piece(bytes: &[u8]) -> Result<ArrowPiece> {
    let Some(mark) = bytes.get(..4) else {
        return Ok(ArrowPiece::More);
    };
    // Streams written before Arrow 0.15 have no mark: they are not read.
    if mark != [0xff; 4] {
        return Err(broken());
    }
    let Some(size) = bytes.get(4..8) else {
        return Ok(ArrowPiece::More);
    };
    let size = usize::try_from(i32::from_le_bytes([size[0], size[1], size[2], size[3]])).map_err(|_| broken())?;
    if size == 0 {
        return Ok(ArrowPiece::End(8));
    }
    let Some(metadata) = bytes.get(8..8 + size) else {
        return Ok(ArrowPiece::More);
    };
    let root = Flat::at(metadata, u32::from_le_bytes(array(metadata, 0)?) as usize)?;
    // Message: version, the header's kind, the header, bodyLength.
    let kind = root.byte(1)?;
    let body = usize::try_from(root.long(3)?).map_err(|_| broken())?;
    let whole = (8 + size).checked_add(body).ok_or_else(broken)?;
    match kind {
        2 => Err(Error::Unsupported(
            "The Arrow data has dictionaries, which this version does not read: an Arrow library writes them as plain columns".into(),
        )),
        1 | 3 if bytes.len() < whole => Ok(ArrowPiece::More),
        1 => Ok(ArrowPiece::Schema(whole)),
        3 => Ok(ArrowPiece::Batch(whole)),
        _ => Err(broken()),
    }
}

/// The Arrow types that are read.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// A column with no values: every one is null.
    Null,
    Bool,
    /// Bytes to a value, and whether it has a sign.
    Int(usize, bool),
    Single,
    Double,
    /// Whether the offsets are of 64 bits.
    Text(bool),
    Binary(bool),
    /// Values to a second, and whether the type has a time zone.
    Timestamp(i64, bool),
    /// The digits after the point.
    Decimal(i32),
    List(bool),
    Struct,
}

/// A column of a schema, the items of a list or a field of a struct.
#[derive(Debug, Clone)]
struct Field {
    name: String,
    nullable: bool,
    kind: Kind,
    /// What the field's metadata says its text is: `jazmin:type`, or the extension type `arrow.json`.
    marked: Option<Type>,
    children: Vec<Field>,
}

impl Field {
    /// `left` is how many more fields the schema may have: damaged data can lead to one field from many places.
    fn read(table: Flat<'_>, depth: usize, left: &mut usize) -> Result<Field> {
        *left = left.checked_sub(1).ok_or_else(broken)?;
        if depth > MAX_DEPTH {
            return Err(invalid("Lists and structs of the Arrow data are nested too deep"));
        }
        // Field: name, nullable, the type's kind, the type, dictionary, children, custom_metadata.
        let name = table.text(0)?.unwrap_or_default().to_owned();
        let refuse = |what: &str| {
            Err(invalid(format!(
                "Column '{name}' is an Arrow {what}, which has no column type: cast it to another type first"
            )))
        };
        if table.table(4)?.is_some() {
            return refuse("dictionary");
        }
        let of = table.table(3)?;
        let short = |field| of.as_ref().map_or(Ok(0), |of| of.short(field));
        let int = |field, default| of.as_ref().map_or(Ok(default), |of| of.int(field, default));
        let kind = match table.byte(2)? {
            1 => Kind::Null,
            2 => {
                let signed = of.as_ref().map_or(Ok(0), |of| of.byte(1))? != 0;
                match int(0, 0)? {
                    bits @ (8 | 16 | 32 | 64) => Kind::Int(bits as usize / 8, signed),
                    _ => return Err(broken()),
                }
            }
            3 => match short(0)? {
                1 => Kind::Single,
                2 => Kind::Double,
                _ => return refuse("half-precision float"),
            },
            4 => Kind::Binary(false),
            5 => Kind::Text(false),
            6 => Kind::Bool,
            7 => match int(2, 128)? {
                128 => Kind::Decimal(int(1, 0)?),
                _ => return refuse("decimal of another size than 128 bits"),
            },
            8 => return refuse("date"),
            9 => return refuse("time"),
            10 => {
                let unit = match short(0)? {
                    0 => 1,
                    1 => 1_000,
                    2 => 1_000_000,
                    3 => 1_000_000_000,
                    _ => return Err(broken()),
                };
                let zone = of.as_ref().map_or(Ok(None), |of| of.text(1))?;
                Kind::Timestamp(unit, zone.is_some_and(|zone| !zone.is_empty()))
            }
            11 => return refuse("interval"),
            12 => Kind::List(false),
            13 => Kind::Struct,
            14 => return refuse("union"),
            15 => return refuse("fixed-size binary"),
            16 => return refuse("fixed-size list"),
            17 => return refuse("map"),
            18 => return refuse("duration"),
            19 => Kind::Binary(true),
            20 => Kind::Text(true),
            21 => Kind::List(true),
            _ => return refuse("type that this version does not read"),
        };
        let children = table
            .tables(5)?
            .into_iter()
            .map(|child| Field::read(child, depth + 1, left))
            .collect::<Result<Vec<_>>>()?;
        if matches!(kind, Kind::List(_)) && children.len() != 1 {
            return Err(broken());
        }
        let mut marked = None;
        for pair in table.tables(6)? {
            match (pair.text(0)?, pair.text(1)?) {
                (Some("jazmin:type"), Some("decimal")) => marked = Some(Type::Decimal),
                (Some("ARROW:extension:name"), Some("arrow.json")) => marked = Some(Type::Json),
                _ => {}
            }
        }
        Ok(Field {
            nullable: table.byte(1)? != 0,
            kind,
            marked: marked.filter(|_| matches!(kind, Kind::Text(_))),
            children,
            name,
        })
    }

    /// The JAZMIN column for this field.
    fn column(&self, name: &str) -> Result<Column> {
        let column_type = match self.kind {
            Kind::Null => return Err(invalid(format!("Column '{}' has no values to take its type from: give the columns", self.name))),
            Kind::Bool => Type::Bool,
            Kind::Int(..) => Type::Int,
            Kind::Single | Kind::Double => Type::Float,
            Kind::Text(_) => self.marked.unwrap_or(Type::String),
            Kind::Binary(_) => Type::Binary,
            Kind::Timestamp(..) => Type::DateTime,
            Kind::Decimal(_) => Type::Decimal,
            Kind::List(_) => Type::List,
            Kind::Struct => Type::Object,
        };
        Ok(Column {
            name: name.to_owned(),
            column_type,
            nullable: self.nullable,
            description: None,
            attributes: None,
            item: match column_type {
                Type::List => Some(Box::new(self.children[0].column("item")?)),
                _ => None,
            },
            fields: match column_type {
                Type::Object => self.children.iter().map(|child| child.column(&child.name)).collect::<Result<_>>()?,
                _ => Vec::new(),
            },
        })
    }
}

/// The buffers of one column of a batch.
struct Cells<'a> {
    field: &'a Field,
    length: usize,
    /// A bit for each value, set when it is not null. Absent when none is.
    valid: Option<&'a [u8]>,
    offsets: &'a [u8],
    data: &'a [u8],
    children: Vec<Cells<'a>>,
}

/// The buffers of a batch, taken in the order its columns have them.
struct Taking<'a> {
    nodes: std::vec::IntoIter<[usize; 2]>,
    buffers: std::vec::IntoIter<[usize; 2]>,
    body: &'a [u8],
}

impl<'a> Taking<'a> {
    /// The next buffer, which holds at least `needed` bytes (`None`: more than there can be).
    fn buffer(&mut self, needed: Option<usize>) -> Result<&'a [u8]> {
        let [start, length] = self.buffers.next().ok_or_else(broken)?;
        let buffer = start.checked_add(length).and_then(|end| self.body.get(start..end)).ok_or_else(broken)?;
        if needed.is_none_or(|needed| buffer.len() < needed) {
            return Err(broken());
        }
        Ok(buffer)
    }

    fn cells(&mut self, field: &'a Field) -> Result<Cells<'a>> {
        let [length, nulls] = self.nodes.next().ok_or_else(broken)?;
        let mut cells = Cells {
            field,
            length,
            valid: None,
            offsets: &[],
            data: &[],
            children: Vec::new(),
        };
        if field.kind == Kind::Null {
            return Ok(cells);
        }
        let valid = self.buffer(Some(0))?;
        if nulls > 0 {
            cells.valid = Some(valid.get(..length.div_ceil(8)).ok_or_else(broken)?);
        }
        match field.kind {
            Kind::Null | Kind::Struct => {}
            Kind::Bool => cells.data = self.buffer(Some(length.div_ceil(8)))?,
            Kind::Int(size, _) => cells.data = self.buffer(length.checked_mul(size))?,
            Kind::Single => cells.data = self.buffer(length.checked_mul(4))?,
            Kind::Double | Kind::Timestamp(..) => cells.data = self.buffer(length.checked_mul(8))?,
            Kind::Decimal(_) => cells.data = self.buffer(length.checked_mul(16))?,
            Kind::Text(large) | Kind::Binary(large) | Kind::List(large) => {
                // A column of no values may leave even the first offset out.
                let size = if large { 8 } else { 4 };
                cells.offsets = self.buffer(if length == 0 {
                    Some(0)
                } else {
                    length.checked_add(1).and_then(|count| count.checked_mul(size))
                })?;
                if !matches!(field.kind, Kind::List(_)) {
                    cells.data = self.buffer(Some(0))?;
                }
            }
        }
        for child in &field.children {
            let child = self.cells(child)?;
            if field.kind == Kind::Struct && child.length < length {
                return Err(broken());
            }
            cells.children.push(child);
        }
        Ok(cells)
    }
}

/// Why a value cannot be made: it is refused, with where it is in its column (`[]` for a list's item, `.name` for an
/// object's field) and why, or the data is damaged.
enum Failed {
    Refused { place: String, why: String },
    Broken(Error),
}

impl From<Error> for Failed {
    fn from(error: Error) -> Failed {
        Failed::Broken(error)
    }
}

impl Failed {
    fn within(self, part: &str) -> Failed {
        match self {
            Failed::Refused { place, why } => Failed::Refused {
                place: format!("{part}{place}"),
                why,
            },
            broken => broken,
        }
    }

    fn of(self, column: &str) -> Error {
        match self {
            Failed::Refused { place, why } => invalid(format!("Column '{column}{place}' {why}")),
            Failed::Broken(error) => error,
        }
    }
}

fn refused<T>(why: impl Into<String>) -> std::result::Result<T, Failed> {
    Err(Failed::Refused {
        place: String::new(),
        why: why.into(),
    })
}

/// A whole number of 128 bits, divided by ten to the power of `scale`, as text: every digit the type has.
fn decimal_text(unscaled: i128, scale: i32) -> String {
    let digits = match i64::try_from(unscaled) {
        Ok(small) => small.unsigned_abs().to_string(),
        Err(_) => unscaled.unsigned_abs().to_string(),
    };
    let sign = if unscaled < 0 { "-" } else { "" };
    let places = scale.unsigned_abs() as usize;
    if scale < 0 && unscaled != 0 {
        format!("{sign}{digits}{}", "0".repeat(places))
    } else if scale <= 0 {
        format!("{sign}{digits}")
    } else if digits.len() > places {
        let (whole, part) = digits.split_at(digits.len() - places);
        format!("{sign}{whole}.{part}")
    } else {
        format!("{sign}0.{digits:0>places$}")
    }
}

impl Cells<'_> {
    fn is_null(&self, at: usize) -> bool {
        self.field.kind == Kind::Null || self.valid.is_some_and(|valid| valid[at / 8] >> (at % 8) & 1 == 0)
    }

    /// Where a value of a column of variable length starts and ends.
    fn range(&self, at: usize, large: bool) -> Result<std::ops::Range<usize>> {
        let offset = |at: usize| -> Result<usize> {
            if large {
                usize::try_from(i64::from_le_bytes(array(self.offsets, 8 * at)?)).map_err(|_| broken())
            } else {
                usize::try_from(i32::from_le_bytes(array(self.offsets, 4 * at)?)).map_err(|_| broken())
            }
        };
        let range = offset(at)?..offset(at + 1)?;
        if range.start > range.end {
            return Err(broken());
        }
        Ok(range)
    }

    fn bytes(&self, at: usize, large: bool) -> Result<&[u8]> {
        self.data.get(self.range(at, large)?).ok_or_else(broken)
    }

    fn text(&self, at: usize, large: bool) -> Result<&str> {
        std::str::from_utf8(self.bytes(at, large)?).map_err(|_| broken())
    }

    fn int(&self, at: usize, size: usize, signed: bool) -> Result<i128> {
        Ok(match (size, signed) {
            (1, true) => i128::from(i8::from_le_bytes(array(self.data, at)?)),
            (1, false) => i128::from(u8::from_le_bytes(array(self.data, at)?)),
            (2, true) => i128::from(i16::from_le_bytes(array(self.data, 2 * at)?)),
            (2, false) => i128::from(u16::from_le_bytes(array(self.data, 2 * at)?)),
            (4, true) => i128::from(i32::from_le_bytes(array(self.data, 4 * at)?)),
            (4, false) => i128::from(u32::from_le_bytes(array(self.data, 4 * at)?)),
            (_, true) => i128::from(i64::from_le_bytes(array(self.data, 8 * at)?)),
            (_, false) => i128::from(u64::from_le_bytes(array(self.data, 8 * at)?)),
        })
    }

    fn float(&self, at: usize) -> Result<f64> {
        Ok(match self.field.kind {
            Kind::Single => f64::from(f32::from_le_bytes(array(self.data, 4 * at)?)),
            _ => f64::from_le_bytes(array(self.data, 8 * at)?),
        })
    }

    /// A value as the value of a column: of its type, or of another that loses nothing. `at` is less than `length`.
    fn value(&self, at: usize, column: &Column) -> std::result::Result<Value, Failed> {
        if self.is_null(at) {
            return Ok(Value::Null);
        }
        Ok(match (column.column_type, self.field.kind) {
            (Type::Bool, Kind::Bool) => Value::Bool(self.data[at / 8] >> (at % 8) & 1 == 1),
            (Type::Int, Kind::Int(size, signed)) => {
                let n = self.int(at, size, signed)?;
                match i64::try_from(n) {
                    Ok(n) => Value::Int(n),
                    Err(_) => return refused(format!("is int: {n} does not fit in 64 bits")),
                }
            }
            // pandas holds whole numbers as floats where some are missing.
            (Type::Int, Kind::Single | Kind::Double) => {
                let n = self.float(at)?;
                if n.fract() != 0.0 || n.abs() > 9_007_199_254_740_992.0 {
                    return refused(format!("is int: the float {n} is not a whole number it can hold exactly"));
                }
                Value::Int(n as i64)
            }
            (Type::Float, Kind::Single | Kind::Double) => Value::Float(self.float(at)?),
            (Type::Float, Kind::Int(size, signed)) => Value::Float(self.int(at, size, signed)? as f64),
            (Type::Decimal, Kind::Decimal(scale)) => {
                // More digits than a decimal column takes are the writer's to refuse; here, not to make their text.
                if scale.unsigned_abs() > 1_000 {
                    return refused(format!("is decimal: a scale of {scale} is more than it can hold"));
                }
                Value::Decimal(decimal_text(i128::from_le_bytes(array(self.data, 16 * at)?), scale))
            }
            (Type::Decimal, Kind::Int(size, signed)) => Value::Decimal(self.int(at, size, signed)?.to_string()),
            (Type::Decimal, Kind::Text(large)) => Value::Decimal(self.text(at, large)?.to_owned()),
            (Type::String, Kind::Text(large)) if self.field.marked.is_none() => Value::String(self.text(at, large)?.to_owned()),
            (Type::Json, Kind::Text(large)) => match Json::parse(self.text(at, large)?) {
                Some(json) => Value::Json(json),
                None => return refused("is json: a text is not valid JSON"),
            },
            (Type::DateTime, Kind::Timestamp(_, false)) => {
                return refused("is datetime: a timestamp must have a time zone (for example UTC)");
            }
            (Type::DateTime, Kind::Timestamp(unit, true)) => {
                let n = i64::from_le_bytes(array(self.data, 8 * at)?);
                if unit > 1 {
                    Value::DateTime(n.div_euclid(unit / 1_000))
                } else if let Some(ms) = n.checked_mul(1_000) {
                    Value::DateTime(ms)
                } else {
                    return refused(format!("is datetime: {n} seconds since 1970 is out of range"));
                }
            }
            (Type::Binary, Kind::Binary(large)) => Value::Binary(self.bytes(at, large)?.to_vec()),
            (Type::List, Kind::List(large)) => {
                let (Some(item), [items]) = (column.item.as_deref(), &self.children[..]) else {
                    return Err(broken().into());
                };
                let range = self.range(at, large)?;
                if range.end > items.length {
                    return Err(broken().into());
                }
                let mut values = Vec::with_capacity(range.len());
                for at in range {
                    values.push(items.value(at, item).map_err(|failed| failed.within("[]"))?);
                }
                Value::List(values)
            }
            (Type::Object, Kind::Struct) => {
                let mut values = Vec::with_capacity(column.fields.len());
                let mut found = 0;
                for field in &column.fields {
                    values.push(match self.children.iter().find(|child| child.field.name == field.name) {
                        Some(child) => {
                            found += 1;
                            child.value(at, field).map_err(|failed| failed.within(&format!(".{}", field.name)))?
                        }
                        None => Value::Null,
                    });
                }
                if found != self.children.len() {
                    let names = self.children.iter().map(|child| child.field.name.as_str());
                    return refused(match unknown(names, &column.fields) {
                        Some(name) => format!("has no field '{name}'"),
                        None => "has a field more than once in the Arrow data".to_owned(),
                    });
                }
                Value::Object(values)
            }
            (column_type, kind) => {
                let given = match kind {
                    Kind::Null => "null",
                    Kind::Bool => "bool",
                    Kind::Int(..) => "int",
                    Kind::Single | Kind::Double => "float",
                    Kind::Text(_) if self.field.marked == Some(Type::Json) => "JSON",
                    Kind::Text(_) if self.field.marked == Some(Type::Decimal) => "decimal",
                    Kind::Text(_) => "string",
                    Kind::Binary(_) => "binary",
                    Kind::Timestamp(..) => "timestamp",
                    Kind::Decimal(_) => "decimal",
                    Kind::List(_) => "list",
                    Kind::Struct => "struct",
                };
                return refused(format!("is {}: an Arrow {given} cannot be written to it", column_type.name()));
            }
        })
    }
}

/// The first name that is not one of the columns'.
fn unknown<'a>(mut names: impl Iterator<Item = &'a str>, columns: &[Column]) -> Option<&'a str> {
    names.find(|name| !columns.iter().any(|column| column.name == *name))
}

/// The schema of Arrow data: what each record batch that follows it holds.
///
/// A `message` here is an encapsulated message of an Arrow IPC stream, whole: the mark `FF FF FF FF`, the length of
/// the metadata, the metadata and the body.
#[derive(Debug, Clone)]
pub struct ArrowSchema {
    fields: Vec<Field>,
}

impl ArrowSchema {
    /// Reads the schema's message. A type that has no JAZMIN column type is [`Error::Validation`].
    pub fn read(message: &[u8]) -> Result<ArrowSchema> {
        let (schema, _) = self::message(message, 1)?;
        // Schema: endianness, fields.
        if schema.short(0)? != 0 {
            return Err(Error::Unsupported("The Arrow data is big-endian, which this version does not read".into()));
        }
        // A field takes far more than one byte, so a schema as it should be never comes near this.
        let mut left = message.len();
        Ok(ArrowSchema {
            fields: schema
                .tables(1)?
                .into_iter()
                .map(|field| Field::read(field, 1, &mut left))
                .collect::<Result<_>>()?,
        })
    }

    /// The columns of a table that holds this data: each field's name, whether it may be null, and the type its
    /// Arrow type becomes (`Int` an `int`, `Utf8` a `string`, `Struct` an `object` and so on).
    pub fn columns(&self) -> Result<Vec<Column>> {
        self.fields.iter().map(|field| field.column(&field.name)).collect()
    }

    /// The rows of a record batch, one at a time, each with a value for each of `columns`: those of the Arrow
    /// column of the same name, or null where there is none. An Arrow column that is not among `columns` is refused,
    /// as is a value that does not fit its column; a value of another type is taken when nothing is lost (an
    /// integer in a float column, a text of digits in a decimal one, JSON text in a json one, a float that is a whole
    /// number in an int one).
    pub fn rows<'a>(&'a self, message: &'a [u8], columns: &'a [Column]) -> Result<ArrowRows<'a>> {
        let (batch, body) = self::message(message, 3)?;
        // RecordBatch: length, nodes, buffers, compression.
        if batch.table(3)?.is_some() {
            return Err(Error::Unsupported("The Arrow data is compressed, which this version does not read".into()));
        }
        let length = usize::try_from(batch.long(0)?).map_err(|_| broken())?;
        let mut taking = Taking {
            nodes: batch.pairs(1)?.into_iter(),
            buffers: batch.pairs(2)?.into_iter(),
            body,
        };
        let mut arrow: Vec<Option<Cells<'a>>> = Vec::with_capacity(self.fields.len());
        for field in &self.fields {
            let cells = taking.cells(field)?;
            if cells.length != length {
                return Err(broken());
            }
            arrow.push(Some(cells));
        }
        if let Some(name) = unknown(self.fields.iter().map(|field| field.name.as_str()), columns) {
            return Err(invalid(format!("The table has no column '{name}'")));
        }
        let cells = columns
            .iter()
            .map(|column| {
                let at = self.fields.iter().position(|field| field.name == column.name);
                (column, at.and_then(|at| arrow[at].take()))
            })
            .collect();
        if let Some(twice) = arrow.iter().flatten().next() {
            return Err(invalid(format!("The Arrow data has column '{}' more than once", twice.field.name)));
        }
        Ok(ArrowRows { cells, next: 0, length })
    }
}

/// The rows of a record batch (see [`ArrowSchema::rows`]).
pub struct ArrowRows<'a> {
    cells: Vec<(&'a Column, Option<Cells<'a>>)>,
    next: usize,
    length: usize,
}

impl Iterator for ArrowRows<'_> {
    type Item = Result<Vec<Value>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == self.length {
            return None;
        }
        let at = self.next;
        self.next += 1;
        let mut row = Vec::with_capacity(self.cells.len());
        for (column, cells) in &self.cells {
            row.push(match cells {
                Some(cells) => match cells.value(at, column) {
                    Ok(value) => value,
                    Err(failed) => return Some(Err(failed.of(&column.name))),
                },
                None => Value::Null,
            });
        }
        Some(Ok(row))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.length - self.next, Some(self.length - self.next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrow::{write_batch, write_schema};

    fn column(name: &str, column_type: Type) -> Column {
        Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }
    }

    /// Every column type, with the rows of a batch: values at the ends of their ranges, and nulls.
    fn sample() -> (Vec<Column>, Vec<Vec<Value>>) {
        let mut tags = column("tags", Type::List);
        tags.item = Some(Box::new(column("item", Type::Decimal)));
        let mut head = column("head", Type::Object);
        head.fields = vec![column("name", Type::String), column("at", Type::DateTime)];
        let columns = vec![
            column("ok", Type::Bool),
            column("id", Type::Int),
            column("score", Type::Float),
            column("price", Type::Decimal),
            column("name", Type::String),
            column("at", Type::DateTime),
            column("raw", Type::Binary),
            column("extra", Type::Json),
            tags,
            head,
        ];
        let mut rows = Vec::new();
        for i in 0..20i64 {
            let tag = |n: i64| if n == 1 { Value::Null } else { Value::Decimal(format!("{n}.0")) };
            rows.push(vec![
                Value::Bool(i % 3 == 0),
                Value::Int(if i == 1 { i64::MIN } else { i64::MAX - i }),
                Value::Float(i as f64 / 4.0),
                Value::Decimal(format!("-{i}.50")),
                Value::String(format!("Zoë 👋 {i}")),
                Value::DateTime(-1 - i),
                Value::Binary(vec![0; i as usize]),
                Value::Json(Json::parse(&format!("{{\"i\":{i},\"a\":[null,\"x\"]}}")).unwrap()),
                Value::List((0..i % 4).map(tag).collect()),
                Value::Object(vec![Value::String("in".into()), Value::Null]),
            ]);
        }
        for (i, row) in rows.iter_mut().enumerate().skip(10) {
            row[i - 10] = Value::Null;
        }
        rows.push(vec![Value::Null; columns.len()]);
        (columns, rows)
    }

    fn messages(columns: &[Column], rows: &[Vec<Value>]) -> (Vec<u8>, Vec<u8>) {
        let (mut schema, mut batch) = (Vec::new(), Vec::new());
        write_schema(columns, &mut schema).unwrap();
        write_batch(columns, rows, &mut batch).unwrap();
        (schema, batch)
    }

    #[test]
    fn what_the_core_writes_is_read_back() {
        let (columns, rows) = sample();
        let (schema, batch) = messages(&columns, &rows);
        let schema = ArrowSchema::read(&schema).unwrap();
        assert_eq!(schema.columns().unwrap(), columns);
        let read: Vec<_> = schema.rows(&batch, &columns).unwrap().collect::<Result<_>>().unwrap();
        assert_eq!(read, rows);
        // The table's columns in another order, with one the data has not: null.
        let mut other = vec![columns[4].clone(), column("new", Type::Int), columns[1].clone()];
        assert!(matches!(schema.rows(&batch, &other), Err(Error::Validation(m)) if m.contains("'ok'")));
        other.extend(columns.iter().filter(|c| c.name != "name" && c.name != "id").cloned());
        let first = schema.rows(&batch, &other).unwrap().next().unwrap().unwrap();
        assert_eq!(first[..3], [rows[0][4].clone(), Value::Null, rows[0][1].clone()]);
    }

    #[test]
    fn a_stream_is_split_into_its_messages_wherever_it_is_cut() {
        let (columns, rows) = sample();
        let (schema, batch) = messages(&columns, &rows);
        let mut stream = [schema.as_slice(), batch.as_slice(), batch.as_slice()].concat();
        crate::arrow::write_end(&mut stream).unwrap();
        // Message by message, from the front.
        let mut at = 0;
        for (wanted, message) in [(ArrowPiece::Schema(schema.len()), &schema), (ArrowPiece::Batch(batch.len()), &batch)] {
            assert_eq!(arrow_piece(&stream[at..]).unwrap(), wanted);
            // Every part of it that is not all of it needs more, and never reads past what it was given.
            for cut in 0..message.len() {
                assert_eq!(arrow_piece(&stream[at..at + cut]).unwrap(), ArrowPiece::More, "cut at {cut}");
            }
            at += message.len();
        }
        at += batch.len();
        assert_eq!(arrow_piece(&stream[at..]).unwrap(), ArrowPiece::End(8));
        assert_eq!(arrow_piece(&stream[at..at + 7]).unwrap(), ArrowPiece::More);
        assert_eq!(arrow_piece(&stream[at + 8..]).unwrap(), ArrowPiece::More);

        // What is not a stream of this kind: no mark at its start, a length below zero, a message of another kind.
        assert_eq!(arrow_piece(b"ARROW1\0\0").unwrap_err().kind(), "format");
        assert_eq!(arrow_piece(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).unwrap_err().kind(), "format");
        let kind_at = (0..schema.len()).find(|&at| {
            let mut changed = schema.clone();
            changed[at] = 2;
            matches!(arrow_piece(&changed), Err(Error::Unsupported(_)))
        });
        assert!(kind_at.is_some(), "a dictionary is refused as one");
        // Damaged anywhere, it gives an answer or an error, and never reads outside the bytes.
        for at in 0..schema.len() {
            for value in [0x00, 0x7f, 0x80, 0xff] {
                let mut changed = schema.clone();
                changed[at] = value;
                let _ = arrow_piece(&changed);
                let _ = arrow_piece(&changed[..at]);
            }
        }
    }

    #[test]
    fn no_rows() {
        let (columns, _) = sample();
        let (schema, batch) = messages(&columns, &[]);
        assert_eq!(ArrowSchema::read(&schema).unwrap().rows(&batch, &columns).unwrap().count(), 0);
    }

    #[test]
    fn a_name_that_comes_twice_is_refused() {
        let twice = [column("a", Type::Int), column("a", Type::Int)];
        let (schema, batch) = messages(&twice, &[vec![Value::Int(1), Value::Int(2)]]);
        let schema = ArrowSchema::read(&schema).unwrap();
        assert!(matches!(schema.rows(&batch, &twice[..1]), Err(Error::Validation(m)) if m.contains("more than once")));
    }

    /// One value of one column written to a column of another type.
    fn into_column(from: Type, value: Value, to: Type) -> Result<Value> {
        let (schema, batch) = messages(&[column("v", from)], &[vec![value]]);
        let columns = [column("v", to)];
        let schema = ArrowSchema::read(&schema)?;
        let row = schema.rows(&batch, &columns)?.next().unwrap();
        row.map(|mut row| row.remove(0))
    }

    #[test]
    fn values_of_another_type() {
        let json = |text: &str| Json::parse(text).unwrap();
        for (from, value, to, expected) in [
            (Type::Int, Value::Int(3), Type::Float, Value::Float(3.0)),
            (Type::Int, Value::Int(-3), Type::Decimal, Value::Decimal("-3".into())),
            (Type::Float, Value::Float(-4.0), Type::Int, Value::Int(-4)),
            (Type::String, Value::String("1.50".into()), Type::Decimal, Value::Decimal("1.50".into())),
            (Type::String, Value::String("[1]".into()), Type::Json, Value::Json(json("[1]"))),
        ] {
            assert_eq!(into_column(from, value, to).unwrap(), expected);
        }
        for (from, value, to) in [
            (Type::Float, Value::Float(1.5), Type::Int),
            (Type::Float, Value::Float(f64::NAN), Type::Int),
            (Type::Float, Value::Float(f64::INFINITY), Type::Int),
            (Type::Float, Value::Float(1e17), Type::Int),
            (Type::Float, Value::Float(1.5), Type::Decimal),
            (Type::String, Value::String("{".into()), Type::Json),
            (Type::String, Value::String("1".into()), Type::Int),
            (Type::Decimal, Value::Decimal("1".into()), Type::String),
            (Type::Bool, Value::Bool(true), Type::Int),
            (Type::DateTime, Value::DateTime(1), Type::Int),
        ] {
            let error = into_column(from, value, to).unwrap_err();
            assert!(
                matches!(&error, Error::Validation(m) if m.starts_with("Column 'v' is ")),
                "{from:?} to {to:?}: {error:?}"
            );
        }
    }

    #[test]
    fn decimals_as_text() {
        for (unscaled, scale, text) in [
            (1250, 2, "12.50"),
            (-5, 2, "-0.05"),
            (0, 3, "0.000"),
            (7, 0, "7"),
            (-7, -2, "-700"),
            (0, -2, "0"),
            (i128::MIN, 38, "-1.70141183460469231731687303715884105728"),
            (i128::from(i64::MIN), 1, "-922337203685477580.8"),
        ] {
            assert_eq!(decimal_text(unscaled, scale), text);
        }
    }

    /// Forty structs, each with two fields that are the same one, told twice: a few bytes, and a million million fields.
    #[test]
    fn fields_that_many_places_lead_to_are_refused() {
        let mut metadata: Vec<u8> = Vec::new();
        let short = |bytes: &mut Vec<u8>, values: &[u16]| values.iter().for_each(|v| bytes.extend_from_slice(&v.to_le_bytes()));
        let long = |bytes: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|v| bytes.extend_from_slice(&v.to_le_bytes()));
        long(&mut metadata, &[40]);
        short(&mut metadata, &[10, 12, 0, 4, 8, 0]); // at 4: where a message's kind and header are
        short(&mut metadata, &[8, 8, 0, 4]); // at 16: where a schema's fields are
        short(&mut metadata, &[16, 12, 0, 0, 4, 0, 0, 8]); // at 24: where a field's type and children are
        long(&mut metadata, &[40 - 4, 1, 4]); // at 40: the message, a schema
        long(&mut metadata, &[52 - 16, 4]); // at 52: the schema
        long(&mut metadata, &[1, 4]);
        for _ in 0..40 {
            let at = metadata.len() as u32;
            long(&mut metadata, &[at - 24, 13, 4, 2, 8, 4]); // a struct, its two children the field after it
        }
        let at = metadata.len() as u32;
        long(&mut metadata, &[at - 24, 6, 4, 0]); // a bool
        let mut message = vec![0xff; 4];
        long(&mut message, &[metadata.len() as u32]);
        message.extend_from_slice(&metadata);
        assert!(matches!(ArrowSchema::read(&message), Err(Error::Format(_))));
    }

    /// Data that is cut short, or with any one byte changed, is read or refused: nothing panics.
    #[test]
    fn damaged_data_is_refused_or_read() {
        let (columns, rows) = sample();
        let (schema_bytes, batch_bytes) = messages(&columns, &rows);
        let schema = ArrowSchema::read(&schema_bytes).unwrap();
        // A changed length may claim any number of rows of nothing but nulls: a few are enough.
        let read = |schema: &ArrowSchema, batch: &[u8]| schema.rows(batch, &columns).map_or(0, |rows| rows.take(100).filter(|row| row.is_ok()).count());
        for end in 0..schema_bytes.len() {
            assert!(ArrowSchema::read(&schema_bytes[..end]).is_err(), "{end}");
        }
        for end in 0..batch_bytes.len() {
            assert_eq!(read(&schema, &batch_bytes[..end]), 0, "{end}");
        }
        for flip in [0x01, 0x10, 0x80, 0xff] {
            for at in 0..schema_bytes.len() {
                let mut changed = schema_bytes.clone();
                changed[at] ^= flip;
                if let Ok(schema) = ArrowSchema::read(&changed) {
                    let _ = schema.columns();
                    read(&schema, &batch_bytes);
                }
            }
            for at in 0..batch_bytes.len() {
                let mut changed = batch_bytes.clone();
                changed[at] ^= flip;
                read(&schema, &changed);
            }
        }
    }
}
