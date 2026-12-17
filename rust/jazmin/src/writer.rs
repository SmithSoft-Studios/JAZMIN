//! Writing a file (spec 4, 5.3, 6.1 to 6.4, 11.1): rows in, one chunk of them in memory at a time.
//!
//! This writer makes a file with no key, of one table. Values are kept by column until a chunk is full, then
//! encoded the way the specification allows that takes the fewest bytes (differences for numbers that run, scaled
//! integers for floats with few digits, a dictionary for text that repeats), with the chunk's statistics, so that
//! readers skip chunks a filter rules out. A list or an object keeps its parts in columns of their own (spec 5.4),
//! with the statistics of each part. The table's indexes (spec 8) are built as the rows come and written when the
//! file is finished, and a table may declare the order of its rows (spec 6.7).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::bytes::crc32;
use crate::crypto::{self, Secret};
use crate::decimal::{compare_text, is_decimal_text};
use crate::error::{Error, Result};
use crate::json::Json;
use crate::keys::{self, FileKeys, Group};
use crate::reader::Index;
use crate::section::ENVELOPE_SIZE;
use crate::value::{Column, Type, Value, MAX_DATE_MS};
use crate::write_index::{sort_order, SortedBuilder, TrigramBuilder, PAGE_BYTES};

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
const NESTED: u8 = 5;
/// How many levels of lists and objects a column may hold below it (spec 5.1).
const MAX_NESTING_DEPTH: usize = 64;
/// The reader feature of a file with a list or an object column (spec 12).
const NESTED_COLUMNS: &str = "nested-columns";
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
#[derive(Clone)]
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
    /// The key the file is encrypted with (spec 7), as text: `jzk1-...`, from [`generate_key`](crate::generate_key)
    /// or the other libraries. Whoever has it reads the file; without it nothing of the file is read.
    pub key: Option<String>,
    /// A password to encrypt the file with, in place of a key.
    pub password: Option<String>,
    /// How many rounds make the key from the password (PBKDF2, spec 7.2): 1,000 to 10,000,000, and 600,000 when
    /// not given. More rounds make each guess at the password slower, and opening the file too.
    pub kdf_iterations: u32,
    /// The table's indexes (spec 8): `sorted` on a column that has an order (bool, int, float, decimal, string,
    /// datetime), `trigram` on a string column, for filters that look for text inside it.
    pub indexes: Vec<Index>,
    /// The columns the rows come sorted by (spec 6.7), nulls first: a row that breaks the order is refused. A
    /// reader finds the first column's values from the chunks' statistics, so a sorted index on it is not written.
    pub sorted_by: Vec<String>,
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
            key: None,
            password: None,
            kdf_iterations: 600_000,
            indexes: Vec::new(),
            sorted_by: Vec::new(),
        }
    }
}

/// A key and a password are not printed.
impl std::fmt::Debug for WriteOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hidden = |secret: &Option<String>| secret.as_ref().map(|_| "(not shown)");
        f.debug_struct("WriteOptions")
            .field("chunk_rows", &self.chunk_rows)
            .field("chunk_bytes", &self.chunk_bytes)
            .field("codec", &self.codec)
            .field("level", &self.level)
            .field("metadata", &self.metadata)
            .field("created", &self.created)
            .field("key", &hidden(&self.key))
            .field("password", &hidden(&self.password))
            .field("kdf_iterations", &self.kdf_iterations)
            .field("indexes", &self.indexes)
            .field("sorted_by", &self.sorted_by)
            .finish()
    }
}

/// The password rounds a writer takes: those a reader accepts (spec 7.2).
const KDF_ITERATIONS: std::ops::RangeInclusive<u32> = 1000..=10_000_000;

/// What encrypts the sections of a file with a key or a password (spec 7.3, 7.4).
struct Sealing {
    keys: FileKeys,
    file_id: [u8; 16],
    /// The keyring the header carries: the secrets of the groups `data` and `index`.
    data: Secret,
    index: Secret,
}

/// Which key a section is encrypted with: the header's, or one of a keyring group (spec 7.3).
#[derive(Clone, Copy)]
enum Keyed {
    Header,
    Data,
    Index,
}

/// A table of a file of several tables ([`Writer::with_tables`]).
#[derive(Debug, Clone, Default)]
pub struct WriteTable {
    /// Its name: not empty, and not another table's.
    pub name: String,
    pub columns: Vec<Column>,
    /// Its indexes, as [`WriteOptions::indexes`].
    pub indexes: Vec<Index>,
    /// The columns its rows come sorted by, as [`WriteOptions::sorted_by`].
    pub sorted_by: Vec<String>,
}

/// An index being built.
enum IndexBuilder {
    Sorted(SortedBuilder),
    Trigram(TrigramBuilder),
}

/// The values of one column of the chunk being gathered, or of the items of a list or a field of an object.
enum Values {
    Bool(Vec<bool>),
    /// `int` and `datetime`.
    Int(Vec<i64>),
    Float(Vec<f64>),
    /// `string`, `decimal` (its canonical text) and `json` (its text).
    Text(Vec<String>),
    Binary(Vec<Vec<u8>>),
    /// The number of items of each list that is not null, and the items of them all, one after the other.
    List {
        lengths: Vec<i64>,
        items: Box<Buffer>,
    },
    /// A buffer for each field, with an entry for each object that is not null.
    Object(Vec<Buffer>),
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
    /// The entries so far, null or not: the chunk's rows for a column, the items of its lists for a list's items,
    /// the objects that are not null for a field.
    entries: usize,
    /// One bit per entry, set for a null; and how many are set.
    nulls: Vec<u8>,
    null_count: u64,
    bounds: Bounds,
}

/// A column's statistics for the chunks written so far: per chunk, its nulls and its bounds in key form (empty for
/// none). For a list or an object, also those of its leaves (spec 6.4).
#[derive(Default)]
struct ColumnLog {
    nulls: Vec<u64>,
    min: Vec<Vec<u8>>,
    max: Vec<Vec<u8>>,
    leaves: Vec<LeafLog>,
}

/// The statistics of a leaf of a nested column: a field or an item that is not a list or an object itself. `path`
/// is the field positions that lead to it (a list's item adds none); `counts` its entries in each chunk.
#[derive(Default)]
struct LeafLog {
    path: Vec<u64>,
    counts: Vec<u64>,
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
    /// The tables as they were declared, the one rows go to, and the table message (spec 6.2) of each that is done.
    tables: Vec<WriteTable>,
    current: usize,
    written: Vec<Option<Vec<u8>>>,
    /// The columns of the table rows go to, and what follows is that table's too.
    columns: Vec<Column>,
    options: WriteOptions,
    buffers: Vec<Buffer>,
    chunk_rows: usize,
    chunk_bytes: usize,
    rows: u64,
    chunks: Vec<ChunkEntry>,
    log: Vec<ColumnLog>,
    /// The indexes: each one's column (its place) and kind.
    indexes: Vec<(usize, &'static str, IndexBuilder)>,
    /// The places of the columns of the sort order, and their values in the last row written (empty before one).
    sort_columns: Vec<usize>,
    last_sorted: Vec<Value>,
    /// The keys of a file with a key or a password; `None` for a file with no key.
    sealing: Option<Sealing>,
    /// Set when writing failed: what was written is of no use, and nothing more is.
    failed: bool,
}

/// The preamble's flags (spec 4.1) and a section's (4.3).
const FLAG_ENCRYPTED: u8 = 1;
const FLAG_PASSWORD: u8 = 2;
const SECTION_ENCRYPTED: u8 = 1;

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

pub(crate) fn put_var_uint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

pub(crate) fn put_var_int(out: &mut Vec<u8>, v: i64) {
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

pub(crate) fn put_blob(out: &mut Vec<u8>, bytes: &[u8]) {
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
pub(crate) fn put_decimal_key(out: &mut Vec<u8>, text: &str) {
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
pub(crate) fn text_order(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.cmp(b)
    } else {
        a.encode_utf16().cmp(b.encode_utf16())
    }
}

/// Writes an int stream's values the way that takes the fewest bytes (spec 5.3) and gives the encoding: differences,
/// when they take fewer bytes and none overflows.
fn put_ints(values: &[i64], body: &mut Vec<u8>) -> u8 {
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

impl Buffer {
    fn new(column: &Column) -> Buffer {
        Buffer {
            column_type: column.column_type,
            values: match column.column_type {
                Type::Bool => Values::Bool(Vec::new()),
                Type::Int | Type::DateTime => Values::Int(Vec::new()),
                Type::Float => Values::Float(Vec::new()),
                Type::Binary => Values::Binary(Vec::new()),
                Type::List => Values::List {
                    lengths: Vec::new(),
                    // `Writer::new` lets no list through without its item.
                    items: Box::new(column.item.as_deref().map_or_else(|| Buffer::new(column), Buffer::new)),
                },
                Type::Object => Values::Object(column.fields.iter().map(Buffer::new).collect()),
                _ => Values::Text(Vec::new()),
            },
            entries: 0,
            nulls: Vec::new(),
            null_count: 0,
            bounds: Bounds::None,
        }
    }

    /// The statistics of the leaves inside a list or an object, depth first (spec 6.4): the entries of each, its
    /// nulls and its bounds. In the order of [`leaf_paths`].
    fn leaves(&self, into: &mut Vec<(u64, u64, Vec<u8>, Vec<u8>)>) {
        let mut one = |part: &Buffer| match part.values {
            Values::List { .. } | Values::Object(_) => part.leaves(into),
            _ => {
                let (min, max) = part.bounds();
                into.push((part.entries as u64, part.null_count, min, max));
            }
        };
        match &self.values {
            Values::List { items, .. } => one(items),
            Values::Object(fields) => fields.iter().for_each(one),
            _ => {}
        }
    }

    /// Adds the next entry, which [`check`] passed. Gives about the bytes it will take.
    fn add(&mut self, value: Value) -> usize {
        let entry = self.entries;
        self.entries += 1;
        if entry.is_multiple_of(8) {
            self.nulls.push(0);
        }
        match (value, &mut self.values) {
            (Value::Null, _) => {
                self.nulls[entry / 8] |= 1 << (entry % 8);
                self.null_count += 1;
                0
            }
            (Value::List(list), Values::List { lengths, items }) => {
                lengths.push(list.len() as i64);
                1 + list.into_iter().map(|item| items.add(item)).sum::<usize>()
            }
            (Value::Object(values), Values::Object(fields)) => fields.iter_mut().zip(values).map(|(field, value)| field.add(value)).sum(),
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

    /// Writes the stream of the entries (spec 5.3): its length, flags, the null bitmap when an entry is null, then
    /// the values that are not null, in the encoding that takes the fewest bytes. A list's or an object's values
    /// are the streams of its parts (spec 5.4). The buffer is emptied. `body` is room to work in.
    fn encode(&mut self, out: &mut Vec<u8>, body: &mut Vec<u8>) {
        let rows = self.entries;
        // The streams of a list's or an object's parts: `body` is theirs to work in.
        let mut parts = Vec::new();
        body.clear();
        match &mut self.values {
            Values::List { lengths, items } => {
                let encoding = put_ints(lengths, body);
                put_var_uint(&mut parts, (1 + body.len()) as u64);
                parts.push(encoding);
                parts.extend_from_slice(body);
                items.encode(&mut parts, body);
                lengths.clear();
            }
            Values::Object(fields) => {
                for field in fields {
                    field.encode(&mut parts, body);
                }
            }
            _ => {}
        }
        let encoding = match &self.values {
            Values::List { .. } | Values::Object(_) => NESTED,
            Values::Bool(values) => {
                body.resize(values.len().div_ceil(8), 0);
                for (i, v) in values.iter().enumerate() {
                    if *v {
                        body[i / 8] |= 1 << (i % 8);
                    }
                }
                BITMAP
            }
            Values::Int(values) => put_ints(values, body),
            Values::Float(values) => {
                let scaled: Vec<Option<(u8, i64)>> = values.iter().map(|v| scaled(*v)).collect();
                let size: usize = scaled.iter().map(|p| p.map_or(9, |(_, m)| 1 + var_uint_size(zigzag(m)))).sum();
                if size < values.len() * 8 {
                    for (v, part) in values.iter().zip(&scaled) {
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
        let body: &[u8] = if encoding == NESTED { &parts } else { body };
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
            // Emptied as their streams were written.
            Values::List { .. } | Values::Object(_) => {}
        }
        self.entries = 0;
        self.nulls.clear();
        self.null_count = 0;
        self.bounds = Bounds::None;
    }
}

/// Whether a column, a list's item or an object's field is one this writer writes (spec 5.4, 6.2): a list with its
/// item and an object with its fields, 64 levels below the column at most. `path` names it: `staff[].name`.
fn check_definition(column: &Column, path: &str, depth: usize) -> Result<()> {
    let wrong = |what: &str| Err(invalid(format!("Column '{path}': {what}")));
    if depth > MAX_NESTING_DEPTH {
        return wrong(&format!("lists and objects are nested more than {MAX_NESTING_DEPTH} levels deep"));
    }
    if column.attributes.as_ref().is_some_and(|attributes| attributes.as_object().is_none()) {
        return wrong("attributes must be a JSON object");
    }
    match (column.column_type, &column.item, column.fields.is_empty()) {
        (Type::List, Some(item), true) => check_definition(item, &format!("{path}[]"), depth + 1),
        (Type::List, None, _) => wrong("a list needs its item"),
        (Type::List, _, false) => wrong("a list has no fields"),
        (Type::Object, None, false) => {
            for (i, field) in column.fields.iter().enumerate() {
                if field.name.is_empty() {
                    return wrong("every field needs a non-empty name");
                }
                let path = format!("{path}.{}", field.name);
                if column.fields[..i].iter().any(|other| other.name == field.name) {
                    return Err(invalid(format!("Column '{path}': the field is there twice")));
                }
                check_definition(field, &path, depth + 1)?;
            }
            Ok(())
        }
        (Type::Object, Some(_), _) => wrong("an object has no item"),
        (Type::Object, None, true) => wrong("an object needs at least one field"),
        (_, Some(_), _) => wrong("only a list has an item"),
        (_, None, false) => wrong("only an object has fields"),
        (_, None, true) => Ok(()),
    }
}

/// The paths of the leaves inside a list or an object, depth first (spec 6.4): the field positions that lead to
/// each. In the order of [`Buffer::leaves`].
fn leaf_paths(column: &Column, path: &mut Vec<u64>, into: &mut Vec<Vec<u64>>) {
    let mut one = |part: &Column, path: &mut Vec<u64>| match part.column_type {
        Type::List | Type::Object => leaf_paths(part, path, into),
        _ => into.push(path.clone()),
    };
    if let Some(item) = &column.item {
        one(item, path);
    }
    for (position, field) in column.fields.iter().enumerate() {
        path.push(position as u64);
        one(field, path);
        path.pop();
    }
}

/// Whether a value may be written in a column: an error that names the column otherwise, and the item or field
/// inside it (`staff[].name`).
fn check(column: &Column, value: &Value) -> Result<()> {
    check_part(column, value).map_err(|(mut path, what)| {
        path.reverse();
        invalid(format!("Column '{}{}': {what}", column.name, path.concat()))
    })
}

/// [`check`] for a column, an item or a field. What is wrong comes with the steps to it from here, innermost first.
fn check_part(column: &Column, value: &Value) -> std::result::Result<(), (Vec<String>, String)> {
    let wrong = |what: &str| Err((Vec::new(), what.to_string()));
    match (column.column_type, value) {
        (_, Value::Null) if column.nullable => return Ok(()),
        (_, Value::Null) => return wrong("null in a column that cannot be null"),
        (Type::List, Value::List(items)) => {
            let Some(item) = &column.item else {
                return wrong("a list needs its item");
            };
            for value in items {
                check_part(item, value).map_err(|(mut path, what)| {
                    path.push("[]".into());
                    (path, what)
                })?;
            }
            return Ok(());
        }
        (Type::Object, Value::Object(values)) => {
            if values.len() != column.fields.len() {
                return wrong(&format!("an object of {} fields has {} values", column.fields.len(), values.len()));
            }
            for (field, value) in column.fields.iter().zip(values) {
                check_part(field, value).map_err(|(mut path, what)| {
                    path.push(format!(".{}", field.name));
                    (path, what)
                })?;
            }
            return Ok(());
        }
        _ => {}
    }
    match (column.column_type, value) {
        (Type::Bool, Value::Bool(_)) | (Type::Int, Value::Int(_)) | (Type::Float, Value::Float(_)) => Ok(()),
        (Type::String, Value::String(_)) | (Type::Binary, Value::Binary(_)) | (Type::Json, Value::Json(_)) => Ok(()),
        (Type::DateTime, Value::DateTime(ms)) if (-MAX_DATE_MS..=MAX_DATE_MS).contains(ms) => Ok(()),
        (Type::DateTime, Value::DateTime(_)) => wrong("the datetime is out of range"),
        (Type::Decimal, Value::Decimal(text)) if is_decimal_text(text) => Ok(()),
        (Type::Decimal, Value::Decimal(text)) => wrong(&format!("'{text}' is not a decimal")),
        (column_type @ (Type::Int | Type::Object), _) => wrong(&format!("the value is not an {}", column_type.name())),
        (column_type, _) => wrong(&format!("the value is not a {}", column_type.name())),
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

/// Checks a table as it was declared, and gives the places of the columns of its sort order and its indexes, ready
/// to be built.
#[allow(clippy::type_complexity)]
fn prepare(table: &WriteTable) -> Result<(Vec<usize>, Vec<(usize, &'static str, IndexBuilder)>)> {
    let columns = &table.columns;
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
        check_definition(column, &column.name, 0)?;
    }
    let ordered = |column: &Column| {
        matches!(
            column.column_type,
            Type::Bool | Type::Int | Type::Float | Type::Decimal | Type::String | Type::DateTime
        )
    };
    let mut sort_columns = Vec::with_capacity(table.sorted_by.len());
    for name in &table.sorted_by {
        let at = columns
            .iter()
            .position(|column| column.name == *name)
            .ok_or_else(|| invalid(format!("sorted_by: unknown column '{name}'")))?;
        if !ordered(&columns[at]) {
            return Err(invalid(format!(
                "sorted_by: a {} column cannot be sorted ('{name}')",
                columns[at].column_type.name()
            )));
        }
        if sort_columns.contains(&at) {
            return Err(invalid(format!("sorted_by: column '{name}' is there twice")));
        }
        sort_columns.push(at);
    }
    let mut indexes: Vec<(usize, &'static str, IndexBuilder)> = Vec::new();
    for index in &table.indexes {
        let name = &index.column;
        let at = columns
            .iter()
            .position(|column| column.name == *name)
            .ok_or_else(|| invalid(format!("An index is on a column the table has not: '{name}'")))?;
        let column_type = columns[at].column_type;
        let (kind, builder) = match index.kind.as_str() {
            "sorted" if ordered(&columns[at]) => ("sorted", IndexBuilder::Sorted(SortedBuilder::new(column_type))),
            "trigram" if column_type == Type::String => ("trigram", IndexBuilder::Trigram(TrigramBuilder::default())),
            kind @ ("sorted" | "trigram") => return Err(invalid(format!("Column '{name}': a {kind} index is not supported on {}", column_type.name()))),
            kind => return Err(invalid(format!("Column '{name}': unknown index kind '{kind}'"))),
        };
        // An index named twice is one index. A reader finds the first column of the sort order from the
        // chunks' statistics and does not use a sorted index on it (spec 6.7): it is not written.
        let twice = indexes.iter().any(|(other, other_kind, _)| *other == at && *other_kind == kind);
        if !twice && !(kind == "sorted" && sort_columns.first() == Some(&at)) {
            indexes.push((at, kind, builder));
        }
    }
    Ok((sort_columns, indexes))
}

impl<W: Write> Writer<W> {
    /// Starts a file of one table with these columns. A column's name is not empty and not another column's; a
    /// list has its item and an object its fields, at most 64 levels below the column.
    pub fn new(out: W, columns: Vec<Column>, options: &WriteOptions) -> Result<Writer<W>> {
        let table = WriteTable {
            name: String::new(),
            columns,
            indexes: options.indexes.clone(),
            sorted_by: options.sorted_by.clone(),
        };
        Writer::begin(out, vec![table], options)
    }

    /// Starts a file of several tables (spec 6.2), each with a name, its columns, and its own indexes and sort
    /// order (those of `options` are for a file of one table, and are refused here). Rows go to the first table
    /// until [`Writer::start_table`] starts another. The file lists the tables in this order.
    pub fn with_tables(out: W, tables: Vec<WriteTable>, options: &WriteOptions) -> Result<Writer<W>> {
        if tables.is_empty() {
            return Err(invalid("At least one table is required"));
        }
        if !options.indexes.is_empty() || !options.sorted_by.is_empty() {
            return Err(invalid("With tables, give indexes and sorted_by in each table"));
        }
        for (i, table) in tables.iter().enumerate() {
            if table.name.is_empty() {
                return Err(invalid("Each table needs a name"));
            }
            if tables[..i].iter().any(|other| other.name == table.name) {
                return Err(invalid(format!("Table '{}' is declared twice", table.name)));
            }
        }
        Writer::begin(out, tables, options)
    }

    fn begin(out: W, tables: Vec<WriteTable>, options: &WriteOptions) -> Result<Writer<W>> {
        if options.chunk_rows < 1 || options.chunk_rows > u32::MAX as usize {
            return Err(invalid("chunk_rows must be a positive integer"));
        }
        if options.level > 10 {
            return Err(invalid("level must be 0 to 10"));
        }
        if options.metadata.as_ref().is_some_and(|metadata| metadata.as_object().is_none()) {
            return Err(invalid("metadata must be a JSON object"));
        }
        // Every table is checked before anything is written; what is wrong in a table with a name says which.
        for table in &tables {
            prepare(table).map_err(|error| match error {
                Error::Validation(message) if !table.name.is_empty() => invalid(format!("Table '{}': {message}", table.name)),
                other => other,
            })?;
        }
        // The preamble (spec 4.1): the file's id, new for each file; in a file with no key, no flags, salt or rounds.
        let file_id = crypto::random_bytes::<16>()?;
        let mut preamble = [0u8; PREAMBLE_SIZE];
        preamble[..4].copy_from_slice(MAGIC);
        preamble[8..24].copy_from_slice(&file_id);
        // With a key or a password (spec 7.2, 7.3): a new salt, and a keyring of new secrets for the header to carry.
        let sealing = if options.key.is_some() || options.password.is_some() {
            let salt = crypto::random_bytes::<32>()?;
            let master = match (&options.key, &options.password) {
                (Some(_), Some(_)) => return Err(invalid("Give a key or a password, not both")),
                (Some(key), None) => keys::parse_key(key)?,
                (None, Some(password)) => {
                    if password.is_empty() {
                        return Err(invalid("The password is empty"));
                    }
                    let rounds = std::num::NonZeroU32::new(options.kdf_iterations).filter(|_| KDF_ITERATIONS.contains(&options.kdf_iterations));
                    let rounds =
                        rounds.ok_or_else(|| invalid(format!("kdf_iterations must be from {} to {}", KDF_ITERATIONS.start(), KDF_ITERATIONS.end())))?;
                    preamble[4] |= FLAG_PASSWORD;
                    preamble[56..60].copy_from_slice(&rounds.get().to_le_bytes());
                    crypto::password_key(password, &salt, rounds)
                }
                (None, None) => return Err(invalid("Give a key or a password")),
            };
            preamble[4] |= FLAG_ENCRYPTED;
            preamble[24..56].copy_from_slice(&salt);
            let (data, index) = (Secret::new(crypto::random_bytes::<32>()?), Secret::new(crypto::random_bytes::<32>()?));
            let mut keys = FileKeys::new(master, salt);
            keys.set_keyring(data.bytes(), index.bytes(), &[]);
            Some(Sealing { keys, file_id, data, index })
        } else {
            None
        };
        let mut writer = Writer {
            out,
            position: 0,
            written: tables.iter().map(|_| None).collect(),
            tables,
            current: 0,
            columns: Vec::new(),
            options: options.clone(),
            buffers: Vec::new(),
            chunk_rows: 0,
            chunk_bytes: 0,
            rows: 0,
            chunks: Vec::new(),
            log: Vec::new(),
            indexes: Vec::new(),
            sort_columns: Vec::new(),
            last_sorted: Vec::new(),
            sealing,
            failed: false,
        };
        writer.begin_table(0)?;
        writer.put(&preamble)?;
        Ok(writer)
    }

    /// Makes a declared table the one rows go to, with nothing of the table before it left.
    fn begin_table(&mut self, index: usize) -> Result<()> {
        let (sort_columns, indexes) = prepare(&self.tables[index])?;
        let columns = self.tables[index].columns.clone();
        self.buffers = columns.iter().map(Buffer::new).collect();
        self.log = columns
            .iter()
            .map(|column| {
                let mut paths = Vec::new();
                leaf_paths(column, &mut Vec::new(), &mut paths);
                ColumnLog {
                    leaves: paths.into_iter().map(|path| LeafLog { path, ..LeafLog::default() }).collect(),
                    ..ColumnLog::default()
                }
            })
            .collect();
        self.columns = columns;
        self.indexes = indexes;
        self.sort_columns = sort_columns;
        self.last_sorted.clear();
        self.chunks.clear();
        self.chunk_rows = 0;
        self.chunk_bytes = 0;
        self.rows = 0;
        self.current = index;
        Ok(())
    }

    /// The name of the table rows go to: empty in a file of one table.
    pub fn table(&self) -> &str {
        &self.tables[self.current].name
    }

    /// Starts another of the tables that were declared: rows written from now on go to it. Tables are written in
    /// any order, each once; the table rows went to until now is done, and one that is never started is written
    /// with no rows.
    pub fn start_table(&mut self, name: &str) -> Result<()> {
        if self.failed {
            return Err(invalid("Writing failed earlier: this file cannot be finished"));
        }
        let declared = self.tables.iter().position(|table| table.name == name);
        let index = declared.ok_or_else(|| invalid(format!("start_table: no table '{name}' was declared")))?;
        if index == self.current || self.written[index].is_some() {
            return Err(invalid(format!("Table '{name}' has already been written")));
        }
        self.end_table()?;
        self.begin_table(index)
    }

    /// The columns of the table rows go to.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The rows written so far to the table rows go to.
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
    fn section(&mut self, raw: &[u8], codec: Codec, id: &str, keyed: Keyed) -> Result<(u64, u64)> {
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
        // In a file with a key every section is encrypted (spec 7.5), after it is compressed, with a key of its own
        // from its name; the file's id, the start of its envelope and its name are bound to it (spec 7.4).
        let sealed = match &self.sealing {
            None => None,
            Some(sealing) => {
                envelope[1] = SECTION_ENCRYPTED;
                let derived;
                let key = match keyed {
                    Keyed::Header => sealing.keys.header_key(),
                    Keyed::Data => {
                        derived = sealing.keys.section_key(Group::Data, id)?;
                        &derived
                    }
                    Keyed::Index => {
                        derived = sealing.keys.section_key(Group::Index, id)?;
                        &derived
                    }
                };
                let associated = [&sealing.file_id[..], &envelope[..8], id.as_bytes()].concat();
                Some(crypto::seal(key, body, &associated)?)
            }
        };
        let stored = sealed.as_deref().unwrap_or(body);
        if stored.len() > u32::MAX as usize {
            return Err(invalid("A section exceeds 4 GiB: write smaller chunks"));
        }
        envelope[8..12].copy_from_slice(&(stored.len() as u32).to_le_bytes());
        envelope[12..16].copy_from_slice(&crc32(stored).to_le_bytes());
        let at = self.position;
        self.put(&envelope)?;
        self.put(stored)?;
        Ok((at, (ENVELOPE_SIZE + stored.len()) as u64))
    }

    /// A catalog section: a tiny one is stored as it is.
    fn catalog_section(&mut self, raw: &[u8], id: &str, keyed: Keyed) -> Result<(u64, u64)> {
        let codec = if raw.len() < TINY_SECTION { Codec::None } else { self.options.codec };
        self.section(raw, codec, id, keyed)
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
        if !self.sort_columns.is_empty() {
            // Rows may be equal in the order, never before the row before them.
            let order = self
                .last_sorted
                .iter()
                .zip(&self.sort_columns)
                .map(|(last, at)| sort_order(last, &row[*at]))
                .find(|order| order.is_ne());
            if order == Some(Ordering::Greater) {
                return Err(invalid(format!(
                    "Row {} is out of order for sorted_by [{}]",
                    self.rows,
                    self.tables[self.current].sorted_by.join(", ")
                )));
            }
            self.last_sorted.clear();
            self.last_sorted.extend(self.sort_columns.iter().map(|at| row[*at].clone()));
        }
        for (at, _, builder) in &mut self.indexes {
            match builder {
                IndexBuilder::Sorted(builder) => builder.add(self.rows, &row[*at]),
                IndexBuilder::Trigram(builder) => builder.add(self.rows, &row[*at]),
            }
        }
        for (buffer, value) in self.buffers.iter_mut().zip(row) {
            self.chunk_bytes += buffer.add(value);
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
        let mut leaves = Vec::new();
        for (buffer, log) in self.buffers.iter_mut().zip(&mut self.log) {
            let (min, max) = buffer.bounds();
            log.nulls.push(buffer.null_count);
            log.min.push(min);
            log.max.push(max);
            if !log.leaves.is_empty() {
                buffer.leaves(&mut leaves);
                for (leaf, (count, nulls, min, max)) in log.leaves.iter_mut().zip(leaves.drain(..)) {
                    leaf.counts.push(count);
                    leaf.nulls.push(nulls);
                    leaf.min.push(min);
                    leaf.max.push(max);
                }
            }
            buffer.encode(&mut raw, &mut body);
        }
        let id = format!("{}/chunk/{}/*", self.current, self.chunks.len());
        let (offset, length) = self.section(&raw, self.options.codec, &id, Keyed::Data)?;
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

    /// Ends the table rows go to: its last chunk, its indexes, its chunks' statistics and directory. What the
    /// header says of it is kept for when the file is finished.
    fn end_table(&mut self) -> Result<()> {
        self.end_chunk()?;

        // The indexes (spec 8). A sorted index: its pages, the rows of its null cells, then its directory, which
        // says where they are. A table with no rows lists its indexes too.
        let codec = self.options.codec;
        let mut index_refs = Vec::with_capacity(self.indexes.len());
        for (at, kind, builder) in std::mem::take(&mut self.indexes) {
            // The names of an index's sections (spec 8): they key them in a file with a key.
            let base = format!("{}/index/{}/{kind}", self.current, self.columns[at].name);
            let section = match builder {
                IndexBuilder::Trigram(builder) => self.section(&builder.section(), codec, &base, Keyed::Index)?,
                IndexBuilder::Sorted(mut builder) => {
                    let nulls = std::mem::take(&mut builder.nulls);
                    let mut pages = Vec::new();
                    builder.pages(PAGE_BYTES, |page| {
                        let (offset, length) = self.section(&page.raw, codec, &format!("{base}/page/{}", pages.len()), Keyed::Index)?;
                        pages.push((page.first, page.count, offset, length));
                        Ok::<(), Error>(())
                    })?;
                    let nulls = if nulls.is_empty() {
                        None
                    } else {
                        Some(self.section(&nulls.section(), codec, &format!("{base}/nulls"), Keyed::Index)?)
                    };
                    let mut directory = Message::default();
                    for (first, ..) in &pages {
                        directory.always(1, first);
                    }
                    directory.packed(2, pages.iter().map(|page| page.1));
                    directory.packed(3, differences(pages.iter().map(|page| page.2)));
                    directory.packed(4, pages.iter().map(|page| page.3));
                    if let Some(nulls) = nulls {
                        directory.section(6, nulls);
                    }
                    self.catalog_section(&directory.0, &base, Keyed::Index)?
                }
            };
            let mut index = Message::default();
            index.bytes(1, self.columns[at].name.as_bytes());
            index.bytes(2, kind.as_bytes());
            index.section(3, section);
            index_refs.push(index.0);
        }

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
                for leaf in &log.leaves {
                    let mut message = Message::default();
                    message.packed(1, leaf.path.iter().copied());
                    message.packed(2, leaf.counts.iter().copied());
                    message.packed(3, leaf.nulls.iter().copied());
                    for bound in &leaf.min {
                        message.always(4, bound);
                    }
                    for bound in &leaf.max {
                        message.always(5, bound);
                    }
                    column.always(4, &message.0);
                }
                let mut statistics = Message::default();
                statistics.always(1, &column.0);
                let id = format!("{}/stats/*/{}", self.current, blocks.len());
                blocks.push(self.catalog_section(&statistics.0, &id, Keyed::Data)?);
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
            directory = Some(self.catalog_section(&message.0, &format!("{}/dir/*", self.current), Keyed::Data)?);
        }

        // The table (spec 6.2): its name, its columns in the default column group, and its one partition.
        let mut group = Message::default();
        group.bytes(1, b"*");
        for (position, column) in self.columns.iter().enumerate() {
            group.always(2, &definition(column, position).0);
        }
        let mut table = Message::default();
        table.bytes(1, self.tables[self.current].name.as_bytes());
        table.uint(2, self.columns.len() as u64);
        table.always(3, &group.0);
        for name in &self.tables[self.current].sorted_by {
            table.bytes(4, name.as_bytes());
        }
        table.uint(6, self.rows);
        table.uint(8, self.chunks.len() as u64);
        if let Some(directory) = directory {
            let mut partition = Message::default();
            partition.section(2, directory);
            table.always(9, &partition.0);
        }
        for index in &index_refs {
            table.always(11, index);
        }
        self.written[self.current] = Some(table.0);
        Ok(())
    }

    /// Ends the file: the last chunk, the chunks' statistics and directory, the header and the trailer. Gives back
    /// what was written to.
    pub fn finish(mut self) -> Result<W> {
        if self.failed {
            return Err(invalid("Writing failed earlier: this file cannot be finished"));
        }
        self.end_table()?;
        // A table that was declared and never started is written with no rows.
        for index in 0..self.tables.len() {
            if self.written[index].is_none() {
                self.begin_table(index)?;
                self.end_table()?;
            }
        }

        // The header (spec 6.1): the tables in the order they were declared.
        let created = match self.options.created {
            Some(ms) => ms,
            None => SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64),
        };
        let metadata = self.options.metadata.as_ref().map_or_else(|| "{}".to_string(), Json::to_string);
        let mut header = Message::default();
        let nested = |column: &Column| matches!(column.column_type, Type::List | Type::Object);
        if self.tables.iter().any(|table| table.columns.iter().any(nested)) {
            header.bytes(1, NESTED_COLUMNS.as_bytes());
        }
        header.uint(3, created as u64);
        header.bytes(6, metadata.as_bytes());
        for table in self.written.iter().flatten() {
            header.always(7, table);
        }
        if let Some(sealing) = &self.sealing {
            let mut keyring = Message::default();
            keyring.bytes(1, sealing.data.bytes());
            keyring.bytes(2, sealing.index.bytes());
            header.always(8, &keyring.0);
        }
        let (offset, length) = self.section(&header.0, self.options.codec, "header", Keyed::Header)?;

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

/// A column's definition (spec 6.2), or that of a list's item or an object's field, with those inside it.
fn definition(column: &Column, position: usize) -> Message {
    let mut definition = Message::default();
    definition.uint(1, position as u64);
    definition.bytes(2, column.name.as_bytes());
    definition.uint(3, type_id(column.column_type));
    definition.uint(4, u64::from(!column.nullable));
    definition.bytes(5, column.description.as_deref().unwrap_or("").as_bytes());
    if let Some(attributes) = &column.attributes {
        definition.bytes(6, attributes.to_string().as_bytes());
    }
    for (position, field) in column.fields.iter().enumerate() {
        definition.always(8, &self::definition(field, position).0);
    }
    if let Some(item) = &column.item {
        definition.always(9, &self::definition(item, 0).0);
    }
    definition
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Each file has its own id and its own keyring (spec 7.3, 7.5): a section's key is made from the master key and
    /// a keyring secret, so with secrets of its own no file shares a section key with another file of the same key.
    #[test]
    fn each_file_has_an_id_and_keyring_secrets_of_its_own() {
        let columns = vec![Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }];
        let options = WriteOptions {
            key: Some(keys::generate_key().unwrap()),
            ..WriteOptions::default()
        };
        let one = Writer::new(Vec::new(), columns.clone(), &options).unwrap();
        let two = Writer::new(Vec::new(), columns.clone(), &options).unwrap();
        let (one, two) = (one.sealing.as_ref().unwrap(), two.sealing.as_ref().unwrap());
        let secrets = [one.data.bytes(), one.index.bytes(), two.data.bytes(), two.index.bytes()];
        for (i, a) in secrets.iter().enumerate() {
            assert_ne!(*a, [0u8; 32]);
            for b in &secrets[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_ne!(one.file_id, two.file_id);
        // The key of a section is of its file, of its group and of its name.
        let key = |sealing: &Sealing, group, id: &str| sealing.keys.section_key(group, id).unwrap().bytes().to_vec();
        assert_ne!(key(one, Group::Data, "0/chunk/0/*"), key(two, Group::Data, "0/chunk/0/*"));
        assert_ne!(key(one, Group::Data, "0/chunk/0/*"), key(one, Group::Index, "0/chunk/0/*"));
        assert_ne!(key(one, Group::Data, "0/chunk/0/*"), key(one, Group::Data, "0/chunk/1/*"));
        assert_ne!(one.keys.header_key().bytes(), two.keys.header_key().bytes());
        // A file with no key has none of it.
        assert!(Writer::new(Vec::new(), columns, &WriteOptions::default()).unwrap().sealing.is_none());
    }
}
