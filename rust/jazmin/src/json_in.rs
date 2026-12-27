//! JSON read into a table (spec 10.1): a file is an array of objects (`[{...},{...}]`) or JSON Lines (an object on
//! each line) or a single object. The columns are worked out from the objects, as the JavaScript and .NET libraries
//! work them out (`js/src/schema.js`), or given; each object's values are read as the columns say. The answers are
//! held to the shared vectors, `spec/conformance/json.json` (`reads`).
//!
//! The objects are read one at a time, a block of input at a time: the buffer holds no more than one block and the
//! one object being read, so the peak memory does not grow with the file (as the JavaScript and .NET streaming
//! readers do, and as the XML reader does). A file read at once is refused ahead of any other error when its bytes
//! are not UTF-8 (spec 10.1); read a block at a time, that refusal is kept by holding every byte consumed before a
//! refusal to UTF-8 as it is consumed, and the rest to UTF-8 when a refusal is met.

use std::collections::{HashMap, HashSet};
use std::io::Read;

use crate::error::{Error, Result};
use crate::json::Json;
use crate::value::{Column, Type, Value};

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

fn column(name: String, column_type: Type, nullable: bool) -> Column {
    Column {
        name,
        column_type,
        nullable,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    }
}

/// A block of the input, read and fed to the parser at a time: the buffer holds at most a block and the object being
/// read, so peak memory does not grow with the file.
const BLOCK: usize = 64 * 1024;

/// How many bytes the UTF-8 character that begins with `lead` has (1 for an ASCII byte or a byte that begins no
/// character).
fn utf8_len(lead: u8) -> usize {
    if lead < 0x80 {
        1
    } else if lead >> 5 == 0b110 {
        2
    } else if lead >> 4 == 0b1110 {
        3
    } else if lead >> 3 == 0b11110 {
        4
    } else {
        1
    }
}

/// Whether `bytes` at `at` starts with `prefix`: 1 it does, 0 it does not, -1 they end before that is known.
fn starts_with(bytes: &[u8], at: usize, prefix: &[u8]) -> i8 {
    for (k, want) in prefix.iter().enumerate() {
        match bytes.get(at + k) {
            None => return -1,
            Some(b) if b != want => return 0,
            _ => {}
        }
    }
    1
}

/// Reads up to `block.len()` bytes, retrying a read a signal cut short; gives how many were read (0 at the end).
fn read_block<R: Read>(input: &mut R, block: &mut [u8]) -> Result<usize> {
    loop {
        match input.read(block) {
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(Error::Io(error)),
        }
    }
}

/// Whether the input from where it was refused to its end is not UTF-8: `remaining` (the bytes read but not yet held
/// to UTF-8) and then what is still to be read. The bytes consumed before this were read through [`JsonParser::slice`]
/// or are ASCII white space, a comma or a byte order mark, so they are UTF-8; this tells whether the input as a whole
/// is UTF-8, which a file read at once checks up front and which is refused ahead of any other error (spec 10.1).
/// Checked a block at a time, so no more than a block is held even here.
fn rest_is_not_utf8<R: Read>(input: &mut R, remaining: &[u8]) -> bool {
    let mut tail = remaining.to_vec();
    let mut block = [0u8; BLOCK];
    loop {
        match std::str::from_utf8(&tail) {
            Ok(_) => tail.clear(),
            Err(error) if error.error_len().is_some() => return true,
            // The tail ends inside a character that the next block may complete: keep only that unfinished part.
            Err(error) => {
                let valid = error.valid_up_to();
                tail.drain(..valid);
            }
        }
        match input.read(&mut block) {
            Ok(0) => break,
            Ok(read) => tail.extend_from_slice(&block[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    // A character left unfinished at the very end is not UTF-8.
    !tail.is_empty()
}

/// What a step of the parser gives: an object (its top-level `}` has closed), that more input is needed, or that the
/// input has ended and the whole document is read.
enum Step {
    Object(Json),
    NeedMore,
    Done,
}

/// Reads the objects of a JSON document one piece of input at a time, so a file of any size is never held. Bytes are
/// fed with [`JsonParser::feed`] (and [`JsonParser::finish`] after the last), and [`JsonParser::step`] gives each
/// object as its top-level close brace or bracket closes. The boundaries are found by the same brace-, bracket- and
/// string-aware scan the whole-document reader used; only the one object between them is parsed at a time.
struct JsonParser {
    /// The bytes fed and not read yet; `at` is how far into them the reader has gone.
    buf: Vec<u8>,
    at: usize,
    /// Where in `buf` the object being read begins (meaningful only while `depth > 0`).
    start: usize,
    /// The nesting depth inside the object being read; 0 between objects.
    depth: usize,
    in_string: bool,
    escaped: bool,
    /// The outer array `[ ... ]` was opened, and closed.
    array_opened: bool,
    array_closed: bool,
    /// The byte order mark at the very start was looked for (and passed over) once there were bytes enough to tell.
    bom_checked: bool,
    /// No more bytes will be fed.
    ended: bool,
    /// The input's end was reached and its well-formedness checked: [`JsonParser::step`] gives `Done` from now on.
    finished: bool,
    /// How many objects have been given (the count a message names).
    objects_done: u64,
}

impl JsonParser {
    fn new() -> JsonParser {
        JsonParser {
            buf: Vec::new(),
            at: 0,
            start: 0,
            depth: 0,
            in_string: false,
            escaped: false,
            array_opened: false,
            array_closed: false,
            bom_checked: false,
            ended: false,
            finished: false,
            objects_done: 0,
        }
    }

    /// Adds bytes to be read.
    fn feed(&mut self, more: &[u8]) {
        self.buf.extend_from_slice(more);
    }

    /// Says no more bytes will be fed: what is left is read as the end of the input.
    fn finish(&mut self) {
        self.ended = true;
    }

    /// Where the bytes not yet held to UTF-8 begin: the object being read (from `start`), or, between objects, the
    /// byte the reader is at. Everything before was consumed through [`JsonParser::slice`] or is ASCII white space, a
    /// comma or a byte order mark, so it is UTF-8 already.
    fn unvalidated_from(&self) -> usize {
        if self.depth > 0 {
            self.start
        } else {
            self.at
        }
    }

    /// Drops the bytes already read and held to UTF-8, so only what may still be needed (at most a block and the
    /// object being read) is held.
    fn compact(&mut self) {
        let keep = self.unvalidated_from();
        if keep > 0 {
            self.buf.drain(..keep);
            self.at -= keep;
            if self.depth > 0 {
                self.start -= keep;
            } else {
                self.start = 0;
            }
        }
    }

    /// The bytes `from..to` as text. The whole-input UTF-8 check of a file read at once, made here byte region by byte
    /// region as they are consumed (every object, and every unexpected character, passes through this): a file that
    /// is not UTF-8 is still refused, with the same message, wherever the byte that is not stands.
    fn slice(&self, from: usize, to: usize) -> Result<&str> {
        std::str::from_utf8(&self.buf[from..to]).map_err(|_| invalid("JSON is not UTF-8 text"))
    }

    /// The character at `at`: `None` when it is not whole in the buffer yet and more may still be fed.
    fn char_at(&self, at: usize) -> Result<Option<char>> {
        let need = utf8_len(self.buf[at]);
        if at + need > self.buf.len() {
            if !self.ended {
                return Ok(None);
            }
            // The input has ended inside a character: it is not UTF-8.
            return self.slice(at, self.buf.len()).map(|_| None);
        }
        Ok(self.slice(at, at + need)?.chars().next())
    }

    /// Reads from the buffer until a top-level object closes (it is given), the buffer is used up (more is needed, or,
    /// once the input has ended, the document is finished and its well-formedness checked), or the text is refused.
    fn step(&mut self) -> Result<Step> {
        // A byte order mark at the very start is passed over, once there are bytes enough to tell it from text.
        if !self.bom_checked {
            if self.buf.len() < 3 && !self.ended {
                return Ok(Step::NeedMore);
            }
            if self.buf.starts_with(&[0xef, 0xbb, 0xbf]) {
                self.at = 3;
            }
            self.bom_checked = true;
        }
        loop {
            if self.at >= self.buf.len() {
                if !self.ended {
                    self.compact();
                    return Ok(Step::NeedMore);
                }
                if self.finished {
                    return Ok(Step::Done);
                }
                self.finished = true;
                if self.depth > 0 {
                    return Err(invalid(format!("JSON ends inside object {}", self.objects_done)));
                }
                if self.array_opened && !self.array_closed {
                    return Err(invalid("JSON array is not closed"));
                }
                return Ok(Step::Done);
            }
            let b = self.buf[self.at];
            if self.depth > 0 {
                if self.in_string {
                    if self.escaped {
                        self.escaped = false;
                    } else if b == b'\\' {
                        self.escaped = true;
                    } else if b == b'"' {
                        self.in_string = false;
                    }
                } else if b == b'"' {
                    self.in_string = true;
                } else if b == b'{' || b == b'[' {
                    self.depth += 1;
                } else if b == b'}' || b == b']' {
                    self.depth -= 1;
                    if self.depth == 0 {
                        let object = Json::parse(self.slice(self.start, self.at + 1)?)
                            .ok_or_else(|| invalid(format!("JSON object {} is invalid", self.objects_done)))?;
                        self.objects_done += 1;
                        self.at += 1;
                        return Ok(Step::Object(object));
                    }
                }
                self.at += 1;
                continue;
            }
            // Between objects. White space, commas and a byte order mark are passed over.
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b',') {
                self.at += 1;
                continue;
            }
            match starts_with(&self.buf, self.at, &[0xef, 0xbb, 0xbf]) {
                -1 if !self.ended => {
                    self.compact();
                    return Ok(Step::NeedMore);
                }
                1 => {
                    self.at += 3;
                    continue;
                }
                _ => {}
            }
            if self.array_closed {
                return match self.char_at(self.at)? {
                    None => {
                        self.compact();
                        Ok(Step::NeedMore)
                    }
                    Some(ch) => Err(invalid(format!("Unexpected '{ch}' after JSON object {}", self.objects_done))),
                };
            }
            if b == b'{' {
                self.depth = 1;
                self.start = self.at;
                self.in_string = false;
                self.escaped = false;
                self.at += 1;
            } else if b == b'[' && !self.array_opened && self.objects_done == 0 {
                self.array_opened = true;
                self.at += 1;
            } else if b == b']' && self.array_opened {
                self.array_closed = true;
                self.at += 1;
            } else {
                return match self.char_at(self.at)? {
                    None => {
                        self.compact();
                        Ok(Step::NeedMore)
                    }
                    Some(ch) => Err(invalid(format!("Unexpected '{ch}' after JSON object {}", self.objects_done))),
                };
            }
        }
    }
}

/// The objects of a JSON file, in order: an array of objects, or one object a line (JSON Lines), or a single object.
/// White space, commas and a byte order mark between objects are passed over; anything else between objects is
/// refused. The whole document is held (every object), for a caller that wants them all; [`json_columns`] and
/// [`JsonRows`] read one at a time instead.
pub fn read_json_objects(input: &str) -> Result<Vec<Json>> {
    let mut parser = JsonParser::new();
    parser.feed(input.as_bytes());
    parser.finish();
    let mut objects = Vec::new();
    loop {
        match parser.step()? {
            Step::Object(object) => objects.push(object),
            // The input has all been fed and the end marked, so more is never asked for.
            Step::NeedMore => return Err(invalid("JSON could not be read")),
            Step::Done => return Ok(objects),
        }
    }
}

/// A string that is an ISO 8601 date, as `js/src/schema.js` tests one (`ISO_DATE`, and a date the calendar has).
fn is_iso_date(text: &str) -> bool {
    let b = text.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    // YYYY-MM-DD
    if b.len() < 10 || !(digit(0) && digit(1) && digit(2) && digit(3)) || b[4] != b'-' || !(digit(5) && digit(6)) || b[7] != b'-' || !(digit(8) && digit(9)) {
        return false;
    }
    if b.len() == 10 {
        return crate::filter::parse_datetime(text).is_some();
    }
    // The full pattern is checked by the parser; schema.js also requires the string to be a date the calendar has.
    crate::filter::parse_datetime(text).is_some()
}

fn type_of(value: &Json, detect_dates: bool) -> Type {
    match value {
        Json::Bool(_) => Type::Bool,
        // A number is an int when it is a whole number as a binary64 value (`Number.isInteger`), else a float.
        Json::Number(n) => match n.parse::<f64>() {
            Ok(v) if v.is_finite() && v.fract() == 0.0 => Type::Int,
            _ => Type::Float,
        },
        Json::String(s) => {
            if detect_dates && is_iso_date(s) {
                Type::DateTime
            } else {
                Type::String
            }
        }
        Json::Array(_) | Json::Object(_) | Json::Null => Type::Json,
    }
}

/// Merges two types seen in one column, as `js/src/schema.js` does: int and float make float, datetime and string
/// make string, and anything else mixed is kept as json.
fn merge(a: Option<Type>, b: Type) -> Type {
    match a {
        None => b,
        Some(x) if x == b => x,
        Some(Type::Int) if b == Type::Float => Type::Float,
        Some(Type::Float) if b == Type::Int => Type::Float,
        Some(Type::DateTime) if b == Type::String => Type::String,
        Some(Type::String) if b == Type::DateTime => Type::String,
        _ => Type::Json,
    }
}

struct Info {
    column_type: Option<Type>,
    present: u64,
    nullable: bool,
}

/// Works the columns of one object into the running tally, in first-seen order; a column is nullable when a row
/// leaves it out or holds null, or is first seen after the first row. The same rules as `js/src/schema.js`.
fn columns_of_object(
    object: &Json,
    count: u64,
    detect_dates: bool,
    order: &mut Vec<String>,
    index: &mut HashMap<String, usize>,
    infos: &mut Vec<Info>,
) -> Result<()> {
    let Json::Object(members) = object else {
        return Err(invalid(format!("JSON item {} is not an object", count - 1)));
    };
    // A name repeated in one object is one column, of its last value (as a reader keeps the last).
    let mut seen: HashSet<&str> = HashSet::new();
    for (name, _) in members {
        if !seen.insert(name.as_str()) {
            continue;
        }
        let value = object.get(name).unwrap();
        let at = *index.entry(name.clone()).or_insert_with(|| {
            order.push(name.clone());
            infos.push(Info {
                column_type: None,
                present: 0,
                nullable: count > 1,
            });
            infos.len() - 1
        });
        let info = &mut infos[at];
        if matches!(value, Json::Null) {
            info.nullable = true;
            continue;
        }
        info.present += 1;
        info.column_type = Some(merge(info.column_type, type_of(value, detect_dates)));
    }
    Ok(())
}

/// The columns of a JSON file (spec 10.1), worked out from its objects, read a block at a time. `detect_dates`: read
/// an ISO 8601 string as a datetime, as `js/src/schema.js` does with that option.
pub fn json_columns<R: Read>(mut input: R, detect_dates: bool) -> Result<Vec<Column>> {
    let mut parser = JsonParser::new();
    let mut block = vec![0u8; BLOCK];
    let mut order: Vec<String> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut infos: Vec<Info> = Vec::new();
    let mut count: u64 = 0;
    loop {
        match parser.step() {
            Ok(Step::Object(object)) => {
                count += 1;
                columns_of_object(&object, count, detect_dates, &mut order, &mut index, &mut infos)?;
            }
            Ok(Step::NeedMore) => {
                let read = read_block(&mut input, &mut block)?;
                if read == 0 {
                    parser.finish();
                } else {
                    parser.feed(&block[..read]);
                }
            }
            Ok(Step::Done) => break,
            Err(error) => {
                return Err(if rest_is_not_utf8(&mut input, &parser.buf[parser.unvalidated_from()..]) {
                    invalid("JSON is not UTF-8 text")
                } else {
                    error
                })
            }
        }
    }
    if order.is_empty() {
        return Err(invalid("At least one column is required"));
    }
    Ok(order
        .into_iter()
        .zip(infos)
        .map(|(name, info)| column(name, info.column_type.unwrap_or(Type::String), info.nullable || info.present < count))
        .collect())
}

/// The columns of a JSON file given as bytes: [`json_columns`] over the bytes, read a block at a time. A file whose
/// bytes are not UTF-8 is refused.
pub fn json_columns_bytes(bytes: &[u8], detect_dates: bool) -> Result<Vec<Column>> {
    json_columns(bytes, detect_dates)
}

/// A JSON value as a value of its column (spec 10.1): the forms the column's type is read from, and no others. Text
/// that is not of the type is refused, and never made into another value.
fn value(column: &Column, json: &Json, row: usize) -> Result<Value> {
    let wrong = |wanted: &str| invalid(format!("Row {row}, column '{}': expected {wanted}", column.name));
    Ok(match column.column_type {
        Type::String => match json {
            Json::String(s) => Value::String(s.clone()),
            _ => return Err(wrong("a string")),
        },
        Type::Int => match json {
            Json::Number(n) => Value::Int(n.parse().map_err(|_| wrong("a whole number that an int holds"))?),
            _ => return Err(wrong("a whole number")),
        },
        Type::Float => match json {
            Json::Number(n) => Value::Float(n.parse().map_err(|_| wrong("a number"))?),
            _ => return Err(wrong("a number")),
        },
        Type::Bool => match json {
            Json::Bool(b) => Value::Bool(*b),
            _ => return Err(wrong("true or false")),
        },
        Type::DateTime => match json {
            Json::String(s) => Value::DateTime(crate::value::datetime_from_text(s).ok_or_else(|| wrong("a date and time"))?),
            _ => return Err(wrong("a date and time")),
        },
        Type::Decimal => match json {
            Json::Number(n) if crate::decimal::is_decimal_text(n) => Value::Decimal(n.clone()),
            _ => return Err(wrong("a decimal")),
        },
        // A json column keeps the value as it stands (null was handled before this; a json column has no other null).
        Type::Json => Value::Json(json.clone()),
        Type::Binary => return Err(wrong("bytes, which JSON has no form for")),
        Type::List | Type::Object => {
            return Err(invalid(format!(
                "JSON column '{}': a list or an object column is not read from JSON",
                column.name
            )))
        }
    })
}

/// The rows of a JSON file, each as the values of `columns` in their order, read a block at a time. A field a row
/// leaves out, or that is null, is null; a field that is no column is left out.
pub struct JsonRows<R> {
    parser: JsonParser,
    input: R,
    block: Vec<u8>,
    columns: Vec<Column>,
    n: usize,
}

impl<R: Read> JsonRows<R> {
    pub fn new(input: R, columns: Vec<Column>) -> Result<JsonRows<R>> {
        Ok(JsonRows {
            parser: JsonParser::new(),
            input,
            block: vec![0u8; BLOCK],
            columns,
            n: 0,
        })
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Refuses as not UTF-8 ahead of `error` when what is left of the input (spec 10.1), the object read last aside,
    /// is not UTF-8: a file read at once would have been refused so before it was read as rows at all.
    fn or_not_utf8(&mut self, error: Error) -> Error {
        if rest_is_not_utf8(&mut self.input, &self.parser.buf[self.parser.unvalidated_from()..]) {
            invalid("JSON is not UTF-8 text")
        } else {
            error
        }
    }

    /// The next row; `None` when there are no more.
    pub fn next_row(&mut self) -> Result<Option<Vec<Value>>> {
        let object = loop {
            match self.parser.step() {
                Ok(Step::Object(object)) => break object,
                Ok(Step::Done) => return Ok(None),
                Ok(Step::NeedMore) => {
                    let read = read_block(&mut self.input, &mut self.block)?;
                    if read == 0 {
                        self.parser.finish();
                    } else {
                        self.parser.feed(&self.block[..read]);
                    }
                }
                Err(error) => return Err(self.or_not_utf8(error)),
            }
        };
        let n = self.n;
        self.n += 1;
        if !matches!(object, Json::Object(_)) {
            return Err(invalid(format!("JSON item {n} is not an object")));
        }
        let mut out = Vec::with_capacity(self.columns.len());
        for column in &self.columns {
            out.push(match object.get(&column.name) {
                None | Some(Json::Null) => Value::Null,
                Some(json) => value(column, json, n)?,
            });
        }
        Ok(Some(out))
    }
}

impl<'a> JsonRows<&'a [u8]> {
    /// The rows of a JSON file given as bytes, read a block at a time from the bytes: [`JsonRows::new`] over them.
    pub fn from_bytes(bytes: &'a [u8], columns: Vec<Column>) -> Result<JsonRows<&'a [u8]>> {
        JsonRows::new(bytes, columns)
    }
}
