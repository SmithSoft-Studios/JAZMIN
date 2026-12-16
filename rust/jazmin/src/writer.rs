//! Writing a file (spec 4, 5.3, 6.1 to 6.4, 11.1): rows in, one chunk of them in memory at a time.
//!
//! This first writer makes a file with no key, of one table whose columns are scalars. Values are kept by column
//! until a chunk is full, then encoded the way the specification allows that takes the fewest bytes (differences
//! for numbers that run, scaled integers for floats with few digits, a dictionary for text that repeats), with the
//! chunk's statistics, so that readers skip chunks a filter rules out.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::bytes::crc32;
use crate::crypto;
use crate::decimal::{compare_text, is_decimal_text};
use crate::error::{Error, Result};
use crate::json::Json;
use crate::section::ENVELOPE_SIZE;
use crate::value::{Column, Type, Value, MAX_DATE_MS};

const MAGIC: &[u8; 4] = b"JZM1";
const PREAMBLE_SIZE: usize = 64;
const TRAILER_SIZE: usize = 44;
/// Stream flags and encodings (spec 5.3).
const HAS_NULLS: u8 = 0x10;
const PLAIN: u8 = 0;
const DELTA: u8 = 1;
const DICTIONARY: u8 = 2;
const BITMAP: u8 = 3;
const SCALED: u8 = 4;
/// The most digits after the point a float is written with as a scaled integer; and the largest such integer.
const MAX_WRITE_SCALE: usize = 15;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
/// A text bound of statistics is at most this many UTF-16 code units (spec 6.4).
const MAX_TEXT_BOUND: usize = 64;
/// Catalog sections with fewer raw bytes than this are stored as they are: compressing them saves nothing.
const TINY_SECTION: usize = 256;

/// How sections are compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// Stored as they are.
    None,
    /// DEFLATE (RFC 1951). A section that it does not make smaller is stored as it is.
    Deflate,
}

/// How a file is written.
#[derive(Debug, Clone)]
pub struct WriteOptions {
    /// The most rows of a chunk. A filter reads whole chunks, and a reader holds one in memory.
    pub chunk_rows: usize,
    /// A chunk is also ended when its values are about this many bytes.
    pub chunk_bytes: usize,
    pub codec: Codec,
    /// The effort of compression, 0 to 10.
    pub level: u8,
    /// The file's metadata, a JSON object. `None`: an empty object.
    pub metadata: Option<Json>,
    /// When the file was made, in milliseconds since 1970-01-01T00:00Z. `None`: now.
    pub created: Option<i64>,
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions {
            chunk_rows: 4096,
            chunk_bytes: 1024 * 1024,
            codec: Codec::Deflate,
            level: 6,
            metadata: None,
            created: None,
        }
    }
}

/// The values of one column of the chunk being gathered.
enum Values {
    Bool(Vec<bool>),
    /// `int` and `datetime`.
    Int(Vec<i64>),
    Float(Vec<f64>),
    /// `string`, `decimal` (its canonical text) and `json` (its text).
    Text(Vec<String>),
    Binary(Vec<Vec<u8>>),
}

/// The least and the greatest value of a column in a chunk (spec 6.4).
enum Bounds {
    /// Nothing yet, or a type that has no order (`binary`, `json`).
    None,
    Bool(bool, bool),
    Int(i64, i64),
    Float(f64, f64),
    Text(String, String),
    Decimal(String, String),
}

struct Buffer {
    column_type: Type,
    values: Values,
    /// One bit per row of the chunk, set for a null; and how many are set.
    nulls: Vec<u8>,
    null_count: u64,
    bounds: Bounds,
}

/// A column's statistics for the chunks written so far: per chunk, its nulls and its bounds in key form (empty for
/// none).
#[derive(Default)]
struct ColumnLog {
    nulls: Vec<u64>,
    min: Vec<Vec<u8>>,
    max: Vec<Vec<u8>>,
}

struct ChunkEntry {
    row_start: u64,
    row_count: u64,
    offset: u64,
    length: u64,
}

/// Writes a JAZMIN file: [`Writer::new`], [`Writer::write_row`] for each row, then [`Writer::finish`]. A file that
/// was not finished is not a JAZMIN file. One chunk of rows is in memory at a time.
pub struct Writer<W: Write> {
    out: W,
    position: u64,
    columns: Vec<Column>,
    options: WriteOptions,
    buffers: Vec<Buffer>,
    chunk_rows: usize,
    chunk_bytes: usize,
    rows: u64,
    chunks: Vec<ChunkEntry>,
    log: Vec<ColumnLog>,
    /// Set when writing failed: what was written is of no use, and nothing more is.
    failed: bool,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

fn put_var_uint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn put_var_int(out: &mut Vec<u8>, v: i64) {
    put_var_uint(out, zigzag(v));
}

fn var_uint_size(mut v: u64) -> usize {
    let mut n = 1;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

fn put_blob(out: &mut Vec<u8>, bytes: &[u8]) {
    put_var_uint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// A decimal's canonical text as the digits of its integer, without leading zeros (empty for zero), its scale, and
/// whether it is below zero.
fn decimal_parts(text: &str) -> (bool, String, usize) {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let all = format!("{whole}{fraction}");
    let magnitude = all.trim_start_matches('0').to_string();
    (text.starts_with('-') && !magnitude.is_empty(), magnitude, fraction.len())
}

/// Writes a decimal (spec 5.1): its scale, then its integer as a zigzag varint of any size.
fn put_decimal_parts(out: &mut Vec<u8>, negative: bool, magnitude: &str, scale: usize) {
    put_var_uint(out, scale as u64);
    if magnitude.len() <= 18 {
        let m: u64 = magnitude.parse().unwrap_or(0);
        put_var_uint(out, if negative { m * 2 - 1 } else { m * 2 });
        return;
    }
    // |m| in 32-bit limbs, the least first; then z = 2|m|, less one below zero.
    let mut limbs: Vec<u32> = vec![0];
    for digit in magnitude.bytes() {
        let mut carry = u64::from(digit - b'0');
        for limb in limbs.iter_mut() {
            let v = u64::from(*limb) * 10 + carry;
            *limb = v as u32;
            carry = v >> 32;
        }
        if carry > 0 {
            limbs.push(carry as u32);
        }
    }
    let mut carry = 0u32;
    for limb in limbs.iter_mut() {
        let next = *limb >> 31;
        *limb = (*limb << 1) | carry;
        carry = next;
    }
    if carry > 0 {
        limbs.push(carry);
    }
    if negative {
        for limb in limbs.iter_mut() {
            let (v, borrow) = limb.overflowing_sub(1);
            *limb = v;
            if !borrow {
                break;
            }
        }
    }
    while limbs.len() > 1 && limbs.last() == Some(&0) {
        limbs.pop();
    }
    // Seven bits at a time, the least first.
    let bits = limbs.len() * 32 - limbs[limbs.len() - 1].leading_zeros() as usize;
    let groups = bits.div_ceil(7).max(1);
    for g in 0..groups {
        let bit = g * 7;
        let (limb, off) = (bit / 32, bit % 32);
        let mut v = limbs[limb] >> off;
        if off > 25 && limb + 1 < limbs.len() {
            v |= limbs[limb + 1] << (32 - off);
        }
        out.push((v as u8 & 0x7f) | if g + 1 < groups { 0x80 } else { 0 });
    }
}

fn put_decimal(out: &mut Vec<u8>, text: &str) {
    let (negative, magnitude, scale) = decimal_parts(text);
    put_decimal_parts(out, negative, &magnitude, scale);
}

/// A decimal in key form (spec 5.2): without the zeros that end its fraction, so that equal values have one form.
fn put_decimal_key(out: &mut Vec<u8>, text: &str) {
    let (negative, magnitude, scale) = decimal_parts(text);
    let mut digits = magnitude.as_str();
    let mut scale = scale;
    while scale > 0 && digits.ends_with('0') {
        digits = &digits[..digits.len() - 1];
        scale -= 1;
    }
    if digits.is_empty() {
        scale = 0;
    }
    put_decimal_parts(out, negative, digits, scale);
}

/// The scale (0 to 15) at which `m / 10^s` gives the float back exactly, with `m`; `None` for a float that is
/// written whole: one with more digits, negative zero, and what is not a number.
fn scaled(v: f64) -> Option<(u8, i64)> {
    if v == 0.0 && v.is_sign_negative() {
        return None; // a varint has no negative zero
    }
    let mut power = 1f64;
    for s in 0..=MAX_WRITE_SCALE {
        let m = (v * power + 0.5).floor();
        if m.is_nan() || m.abs() > MAX_SAFE_INTEGER {
            return None;
        }
        if m / power == v {
            return Some((s as u8, m as i64));
        }
        power *= 10.0;
    }
    None
}

/// The order of text in statistics and filters: by UTF-16 code unit (spec 5.2).
fn text_order(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.cmp(b)
    } else {
        a.encode_utf16().cmp(b.encode_utf16())
    }
}

impl Buffer {
    fn new(column_type: Type) -> Buffer {
        Buffer {
            column_type,
            values: match column_type {
                Type::Bool => Values::Bool(Vec::new()),
                Type::Int | Type::DateTime => Values::Int(Vec::new()),
                Type::Float => Values::Float(Vec::new()),
                Type::Binary => Values::Binary(Vec::new()),
                _ => Values::Text(Vec::new()),
            },
            nulls: Vec::new(),
            null_count: 0,
            bounds: Bounds::None,
        }
    }

    /// Adds the value of row `row` of the chunk, which [`check`] passed. Gives about the bytes it will take.
    fn add(&mut self, row: usize, value: Value) -> usize {
        if row.is_multiple_of(8) {
            self.nulls.push(0);
        }
        match (value, &mut self.values) {
            (Value::Null, _) => {
                self.nulls[row / 8] |= 1 << (row % 8);
                self.null_count += 1;
                0
            }
            (Value::Bool(v), Values::Bool(values)) => {
                self.bounds = match self.bounds {
                    Bounds::Bool(min, max) => Bounds::Bool(min & v, max | v),
                    _ => Bounds::Bool(v, v),
                };
                values.push(v);
                1
            }
            (Value::Int(v) | Value::DateTime(v), Values::Int(values)) => {
                self.bounds = match self.bounds {
                    Bounds::Int(min, max) => Bounds::Int(min.min(v), max.max(v)),
                    _ => Bounds::Int(v, v),
                };
                values.push(v);
                5
            }
            (Value::Float(v), Values::Float(values)) => {
                // What is not a number has no place in an order; negative zero is zero.
                if !v.is_nan() {
                    let key = if v == 0.0 { 0.0 } else { v };
                    self.bounds = match self.bounds {
                        Bounds::Float(min, max) => Bounds::Float(min.min(key), max.max(key)),
                        _ => Bounds::Float(key, key),
                    };
                }
                values.push(v);
                8
            }
            (Value::String(v), Values::Text(values)) => {
                match &mut self.bounds {
                    Bounds::Text(min, max) => {
                        if text_order(&v, min) == Ordering::Less {
                            min.clone_from(&v);
                        } else if text_order(&v, max) == Ordering::Greater {
                            max.clone_from(&v);
                        }
                    }
                    bounds => *bounds = Bounds::Text(v.clone(), v.clone()),
                }
                let size = v.len() + 1;
                values.push(v);
                size
            }
            (Value::Decimal(v), Values::Text(values)) => {
                match &mut self.bounds {
                    Bounds::Decimal(min, max) => {
                        if compare_text(&v, min) == Ordering::Less {
                            min.clone_from(&v);
                        } else if compare_text(&v, max) == Ordering::Greater {
                            max.clone_from(&v);
                        }
                    }
                    bounds => *bounds = Bounds::Decimal(v.clone(), v.clone()),
                }
                let size = v.len() + 1;
                values.push(v);
                size
            }
            (Value::Json(v), Values::Text(values)) => {
                let text = v.to_string();
                let size = text.len() + 1;
                values.push(text);
                size
            }
            (Value::Binary(v), Values::Binary(values)) => {
                let size = v.len() + 2;
                values.push(v);
                size
            }
            // `check` lets no other pair through.
            _ => 0,
        }
    }

    /// The chunk's bounds in key form (spec 6.4, 6.5): empty for none.
    fn bounds(&self) -> (Vec<u8>, Vec<u8>) {
        let (mut min, mut max) = (Vec::new(), Vec::new());
        match &self.bounds {
            Bounds::None => {}
            Bounds::Bool(a, b) => {
                min.push(u8::from(*a));
                max.push(u8::from(*b));
            }
            Bounds::Int(a, b) => {
                put_var_int(&mut min, *a);
                put_var_int(&mut max, *b);
            }
            Bounds::Float(a, b) => {
                // An infinity is no bound.
                if a.is_finite() && b.is_finite() {
                    min.extend_from_slice(&a.to_le_bytes());
                    max.extend_from_slice(&b.to_le_bytes());
                }
            }
            Bounds::Text(a, b) => {
                // The start of the least text is still a lower bound; the start of the greatest is no upper bound.
                let mut units = 0;
                let end = a
                    .char_indices()
                    .find(|(_, c)| {
                        units += c.len_utf16();
                        units > MAX_TEXT_BOUND
                    })
                    .map_or(a.len(), |(at, _)| at);
                min.extend_from_slice(&a.as_bytes()[..end]);
                if b.encode_utf16().count() <= MAX_TEXT_BOUND {
                    max.extend_from_slice(b.as_bytes());
                }
            }
            Bounds::Decimal(a, b) => {
                put_decimal_key(&mut min, a);
                put_decimal_key(&mut max, b);
            }
        }
        (min, max)
    }

    /// Writes the column's stream for `rows` rows (spec 5.3): its length, flags, the null bitmap when a row is
    /// null, then the values that are not null, in the encoding that takes the fewest bytes. The buffer is emptied.
    fn encode(&mut self, rows: usize, out: &mut Vec<u8>, body: &mut Vec<u8>) {
        body.clear();
        let encoding = match &self.values {
            Values::Bool(values) => {
                body.resize(values.len().div_ceil(8), 0);
                for (i, v) in values.iter().enumerate() {
                    if *v {
                        body[i / 8] |= 1 << (i % 8);
                    }
                }
                BITMAP
            }
            Values::Int(values) => {
                // Differences, when they take fewer bytes and none overflows.
                let plain: usize = values.iter().map(|v| var_uint_size(zigzag(*v))).sum();
                let mut delta = values.first().map_or(0, |v| var_uint_size(zigzag(*v)));
                let mut fits = values.len() > 1;
                for pair in values.windows(2) {
                    match pair[1].checked_sub(pair[0]) {
                        Some(d) => delta += var_uint_size(zigzag(d)),
                        None => {
                            fits = false;
                            break;
                        }
                    }
                }
                if fits && delta < plain {
                    let mut previous = 0i64;
                    for v in values {
                        put_var_int(body, v - previous);
                        previous = *v;
                    }
                    DELTA
                } else {
                    for v in values {
                        put_var_int(body, *v);
                    }
                    PLAIN
                }
            }
            Values::Float(values) => {
                let parts: Vec<Option<(u8, i64)>> = values.iter().map(|v| scaled(*v)).collect();
                let size: usize = parts.iter().map(|p| p.map_or(9, |(_, m)| 1 + var_uint_size(zigzag(m)))).sum();
                if size < values.len() * 8 {
                    for (v, part) in values.iter().zip(&parts) {
                        match part {
                            Some((s, m)) => {
                                body.push(*s);
                                put_var_int(body, *m);
                            }
                            None => {
                                body.push(255);
                                body.extend_from_slice(&v.to_le_bytes());
                            }
                        }
                    }
                    SCALED
                } else {
                    for v in values {
                        body.extend_from_slice(&v.to_le_bytes());
                    }
                    PLAIN
                }
            }
            Values::Text(values) => {
                let decimal = self.column_type == Type::Decimal;
                let put = |body: &mut Vec<u8>, v: &str| {
                    if decimal {
                        put_decimal(body, v);
                    } else {
                        put_blob(body, v.as_bytes());
                    }
                };
                // A dictionary, when each value is there twice on average. JSON is never one (spec 5.3).
                let mut ids: HashMap<&str, u64> = HashMap::new();
                let mut order: Vec<&str> = Vec::new();
                let mut worth = self.column_type != Type::Json && !values.is_empty();
                if worth {
                    for v in values {
                        if !ids.contains_key(v.as_str()) {
                            if (order.len() + 1) * 2 > values.len() {
                                worth = false;
                                break;
                            }
                            ids.insert(v, order.len() as u64);
                            order.push(v);
                        }
                    }
                }
                if worth {
                    put_var_uint(body, order.len() as u64);
                    for v in &order {
                        put(body, v);
                    }
                    for v in values {
                        put_var_uint(body, ids[v.as_str()]);
                    }
                    DICTIONARY
                } else {
                    for v in values {
                        put(body, v);
                    }
                    PLAIN
                }
            }
            Values::Binary(values) => {
                for v in values {
                    put_blob(body, v);
                }
                PLAIN
            }
        };
        let null_bytes = if self.null_count > 0 { rows.div_ceil(8) } else { 0 };
        put_var_uint(out, (1 + null_bytes + body.len()) as u64);
        out.push(encoding | if null_bytes > 0 { HAS_NULLS } else { 0 });
        out.extend_from_slice(&self.nulls[..null_bytes]);
        out.extend_from_slice(body);
        match &mut self.values {
            Values::Bool(values) => values.clear(),
            Values::Int(values) => values.clear(),
            Values::Float(values) => values.clear(),
            Values::Text(values) => values.clear(),
            Values::Binary(values) => values.clear(),
        }
        self.nulls.clear();
        self.null_count = 0;
        self.bounds = Bounds::None;
    }
}

/// Whether a value may be written in a column: an error that names the column otherwise.
fn check(column: &Column, value: &Value) -> Result<()> {
    let wrong = |what: &str| invalid(format!("Column '{}': {what}", column.name));
    match (column.column_type, value) {
        (_, Value::Null) if column.nullable => Ok(()),
        (_, Value::Null) => Err(wrong("null in a column that cannot be null")),
        (Type::Bool, Value::Bool(_)) | (Type::Int, Value::Int(_)) | (Type::Float, Value::Float(_)) => Ok(()),
        (Type::String, Value::String(_)) | (Type::Binary, Value::Binary(_)) | (Type::Json, Value::Json(_)) => Ok(()),
        (Type::DateTime, Value::DateTime(ms)) if (-MAX_DATE_MS..=MAX_DATE_MS).contains(ms) => Ok(()),
        (Type::DateTime, Value::DateTime(_)) => Err(wrong("the datetime is out of range")),
        (Type::Decimal, Value::Decimal(text)) if is_decimal_text(text) => Ok(()),
        (Type::Decimal, Value::Decimal(text)) => Err(wrong(&format!("'{text}' is not a decimal"))),
        (column_type, _) => Err(wrong(&format!("the value is not a {}", column_type.name()))),
    }
}

/// A Protocol Buffers message being written, as the catalog's messages are (spec 6): a field with no value is left
/// out.
#[derive(Default)]
struct Message(Vec<u8>);

impl Message {
    fn tag(&mut self, field: u64, wire: u64) {
        put_var_uint(&mut self.0, field * 8 + wire);
    }

    fn uint(&mut self, field: u64, value: u64) {
        if value != 0 {
            self.tag(field, 0);
            put_var_uint(&mut self.0, value);
        }
    }

    /// A field of bytes, also when it is empty.
    fn always(&mut self, field: u64, bytes: &[u8]) {
        self.tag(field, 2);
        put_blob(&mut self.0, bytes);
    }

    fn bytes(&mut self, field: u64, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.always(field, bytes);
        }
    }

    fn packed(&mut self, field: u64, values: impl Iterator<Item = u64>) {
        let mut inner = Vec::new();
        for v in values {
            put_var_uint(&mut inner, v);
        }
        self.bytes(field, &inner);
    }

    /// A reference to a section: where it starts and its length.
    fn section(&mut self, field: u64, (offset, length): (u64, u64)) {
        let mut inner = Message::default();
        inner.uint(1, offset);
        inner.uint(2, length);
        self.always(field, &inner.0);
    }
}

/// Each value less the one before it (the first as it is): how ascending lists are kept.
fn differences(values: impl Iterator<Item = u64>) -> impl Iterator<Item = u64> {
    let mut previous = 0;
    values.map(move |v| {
        let d = v - previous;
        previous = v;
        d
    })
}

impl<W: Write> Writer<W> {
    /// Starts a file of one table with these columns. A column is a scalar: lists and objects are
    /// [`Error::Unsupported`] in this version. A column's name is not empty and not another column's.
    pub fn new(out: W, columns: Vec<Column>, options: &WriteOptions) -> Result<Writer<W>> {
        if columns.is_empty() {
            return Err(invalid("At least one column is required"));
        }
        for (i, column) in columns.iter().enumerate() {
            if column.name.is_empty() {
                return Err(invalid("Every column needs a non-empty name"));
            }
            if columns[..i].iter().any(|other| other.name == column.name) {
                return Err(invalid(format!("Duplicate column '{}'", column.name)));
            }
            if matches!(column.column_type, Type::List | Type::Object) {
                return Err(Error::Unsupported(format!(
                    "Column '{}': this version writes no list or object columns",
                    column.name
                )));
            }
            if column.attributes.as_ref().is_some_and(|attributes| attributes.as_object().is_none()) {
                return Err(invalid(format!("Column '{}': attributes must be a JSON object", column.name)));
            }
        }
        if options.chunk_rows < 1 || options.chunk_rows > u32::MAX as usize {
            return Err(invalid("chunk_rows must be a positive integer"));
        }
        if options.level > 10 {
            return Err(invalid("level must be 0 to 10"));
        }
        if options.metadata.as_ref().is_some_and(|metadata| metadata.as_object().is_none()) {
            return Err(invalid("metadata must be a JSON object"));
        }
        let mut writer = Writer {
            out,
            position: 0,
            buffers: columns.iter().map(|column| Buffer::new(column.column_type)).collect(),
            log: columns.iter().map(|_| ColumnLog::default()).collect(),
            columns,
            options: options.clone(),
            chunk_rows: 0,
            chunk_bytes: 0,
            rows: 0,
            chunks: Vec::new(),
            failed: false,
        };
        // The preamble (spec 4.1): no flags, the file's id, and no salt or iterations in a file with no key.
        let mut preamble = [0u8; PREAMBLE_SIZE];
        preamble[..4].copy_from_slice(MAGIC);
        preamble[8..24].copy_from_slice(&crypto::random_bytes::<16>()?);
        writer.put(&preamble)?;
        Ok(writer)
    }

    /// The table's columns.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The rows written so far.
    pub fn row_count(&self) -> u64 {
        self.rows
    }

    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        if let Err(error) = self.out.write_all(bytes) {
            self.failed = true;
            return Err(error.into());
        }
        self.position += bytes.len() as u64;
        Ok(())
    }

    /// Writes a section (spec 4.3) and gives where it is: its offset and its length.
    fn section(&mut self, raw: &[u8], codec: Codec) -> Result<(u64, u64)> {
        if raw.len() > u32::MAX as usize {
            return Err(invalid("A section exceeds 4 GiB: write smaller chunks"));
        }
        let compressed = match codec {
            Codec::None => None,
            Codec::Deflate => Some(miniz_oxide::deflate::compress_to_vec(raw, self.options.level)).filter(|body| body.len() < raw.len()),
        };
        let body = compressed.as_deref().unwrap_or(raw);
        let mut envelope = [0u8; ENVELOPE_SIZE];
        envelope[0] = u8::from(compressed.is_some());
        envelope[4..8].copy_from_slice(&(raw.len() as u32).to_le_bytes());
        envelope[8..12].copy_from_slice(&(body.len() as u32).to_le_bytes());
        envelope[12..16].copy_from_slice(&crc32(body).to_le_bytes());
        let at = self.position;
        self.put(&envelope)?;
        self.put(body)?;
        Ok((at, (ENVELOPE_SIZE + body.len()) as u64))
    }

    /// A catalog section: a tiny one is stored as it is.
    fn catalog_section(&mut self, raw: &[u8]) -> Result<(u64, u64)> {
        let codec = if raw.len() < TINY_SECTION { Codec::None } else { self.options.codec };
        self.section(raw, codec)
    }

    /// Appends a row: one value for each column, in the columns' order. A value that is not of its column's type,
    /// or a null where the column allows none, is [`Error::Validation`], and the row is not written.
    pub fn write_row(&mut self, row: Vec<Value>) -> Result<()> {
        if self.failed {
            return Err(invalid("Writing failed earlier: this file cannot be finished"));
        }
        if row.len() != self.columns.len() {
            return Err(invalid(format!("A row has {} values and the table {} columns", row.len(), self.columns.len())));
        }
        for (column, value) in self.columns.iter().zip(&row) {
            check(column, value)?;
        }
        for (buffer, value) in self.buffers.iter_mut().zip(row) {
            self.chunk_bytes += buffer.add(self.chunk_rows, value);
        }
        self.chunk_rows += 1;
        self.rows += 1;
        if self.chunk_rows >= self.options.chunk_rows || self.chunk_bytes >= self.options.chunk_bytes {
            self.end_chunk()?;
        }
        Ok(())
    }

    fn end_chunk(&mut self) -> Result<()> {
        if self.chunk_rows == 0 {
            return Ok(());
        }
        let rows = self.chunk_rows;
        let (mut raw, mut body) = (Vec::with_capacity(self.chunk_bytes), Vec::new());
        for (buffer, log) in self.buffers.iter_mut().zip(&mut self.log) {
            let (min, max) = buffer.bounds();
            log.nulls.push(buffer.null_count);
            log.min.push(min);
            log.max.push(max);
            buffer.encode(rows, &mut raw, &mut body);
        }
        let (offset, length) = self.section(&raw, self.options.codec)?;
        self.chunks.push(ChunkEntry {
            row_start: self.rows - rows as u64,
            row_count: rows as u64,
            offset,
            length,
        });
        self.chunk_rows = 0;
        self.chunk_bytes = 0;
        Ok(())
    }

    /// Ends the file: the last chunk, the chunks' statistics and directory, the header and the trailer. Gives back
    /// what was written to.
    pub fn finish(mut self) -> Result<W> {
        if self.failed {
            return Err(invalid("Writing failed earlier: this file cannot be finished"));
        }
        self.end_chunk()?;

        // Statistics (spec 6.4), a section for each column so that a filter reads its own columns' only; then the
        // chunk directory of the table's one partition (spec 6.3). A table with no rows has neither.
        let mut directory = None;
        if !self.chunks.is_empty() {
            let mut blocks = Vec::with_capacity(self.columns.len());
            for log in std::mem::take(&mut self.log) {
                let mut column = Message::default();
                column.packed(1, log.nulls.iter().copied());
                for bound in &log.min {
                    column.always(2, bound);
                }
                for bound in &log.max {
                    column.always(3, bound);
                }
                let mut statistics = Message::default();
                statistics.always(1, &column.0);
                blocks.push(self.catalog_section(&statistics.0)?);
            }
            let chunks = &self.chunks;
            let mut message = Message::default();
            message.packed(1, differences(0..chunks.len() as u64));
            message.packed(2, differences(chunks.iter().map(|c| c.row_start)));
            message.packed(3, chunks.iter().map(|c| c.row_count));
            message.packed(4, differences(chunks.iter().map(|c| c.offset)));
            message.packed(5, chunks.iter().map(|c| c.length));
            for (position, block) in blocks.into_iter().enumerate() {
                let mut statistics = Message::default();
                statistics.packed(1, std::iter::once(position as u64));
                statistics.section(2, block);
                message.always(7, &statistics.0);
            }
            directory = Some(self.catalog_section(&message.0)?);
        }

        // The header (spec 6.1, 6.2): the table, its columns in the default column group, and its one partition.
        let mut group = Message::default();
        group.bytes(1, b"*");
        for (position, column) in self.columns.iter().enumerate() {
            let mut definition = Message::default();
            definition.uint(1, position as u64);
            definition.bytes(2, column.name.as_bytes());
            definition.uint(3, type_id(column.column_type));
            definition.uint(4, u64::from(!column.nullable));
            definition.bytes(5, column.description.as_deref().unwrap_or("").as_bytes());
            if let Some(attributes) = &column.attributes {
                definition.bytes(6, attributes.to_string().as_bytes());
            }
            group.always(2, &definition.0);
        }
        let mut table = Message::default();
        table.uint(2, self.columns.len() as u64);
        table.always(3, &group.0);
        table.uint(6, self.rows);
        table.uint(8, self.chunks.len() as u64);
        if let Some(directory) = directory {
            let mut partition = Message::default();
            partition.section(2, directory);
            table.always(9, &partition.0);
        }
        let created = match self.options.created {
            Some(ms) => ms,
            None => SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64),
        };
        let metadata = self.options.metadata.as_ref().map_or_else(|| "{}".to_string(), Json::to_string);
        let mut header = Message::default();
        header.uint(3, created as u64);
        header.bytes(6, metadata.as_bytes());
        header.always(7, &table.0);
        let (offset, length) = self.section(&header.0, self.options.codec)?;

        // The trailer (spec 4.2): where the header is, nothing for key slots and a signature, a CRC-32, the magic.
        let mut trailer = [0u8; TRAILER_SIZE];
        trailer[..8].copy_from_slice(&offset.to_le_bytes());
        trailer[8..12].copy_from_slice(&(length as u32).to_le_bytes());
        let crc = crc32(&trailer[..36]);
        trailer[36..40].copy_from_slice(&crc.to_le_bytes());
        trailer[40..].copy_from_slice(MAGIC);
        self.put(&trailer)?;
        if let Err(error) = self.out.flush() {
            return Err(error.into());
        }
        Ok(self.out)
    }
}

fn type_id(column_type: Type) -> u64 {
    match column_type {
        Type::Bool => 1,
        Type::Int => 2,
        Type::Float => 3,
        Type::Decimal => 4,
        Type::String => 5,
        Type::DateTime => 6,
        Type::Binary => 7,
        Type::Json => 8,
        Type::List => 9,
        Type::Object => 10,
    }
}
