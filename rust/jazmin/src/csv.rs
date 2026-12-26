//! CSV (spec 10.2, RFC 4180): the first record is the header, an unquoted empty field is null and a quoted empty
//! field (`""`) is the empty text. Read a block at a time, so a file of any size is never held; a table's rows are
//! written as they are read from the file.
//!
//! The answers are those of the JavaScript and .NET libraries, held to them by `spec/conformance/csv.json`.

use std::io::{Read, Write};

use crate::error::{Error, Result};
use crate::export::{base64, js_number, value_json};
use crate::json::Json;
use crate::masked_view::{MaskedView, RevealMasked};
use crate::reader::{Cursor, Query, Table};
use crate::value::{datetime_text, Column, Type, Value};

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

const QUOTE: u8 = b'"';
/// A block of the input. A field longer than this is still read: it is gathered in the record.
const BLOCK: usize = 1 << 16;

/// One record: its fields' bytes one after another, and where each ends. A field that is not there (an unquoted empty
/// one) is null.
#[derive(Debug, Default)]
pub struct CsvRecord {
    bytes: Vec<u8>,
    /// Where each field ends in `bytes`, and whether it is there.
    ends: Vec<(usize, bool)>,
    /// A quote closed a field inside a character. The quote is not in `bytes`, where the bytes on its two sides
    /// stand together and may make a character that the text has not: the text is not UTF-8.
    cut: bool,
}

impl CsvRecord {
    /// How many fields the record has.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// The bytes of a field; `None` for one that is null, and for one the record has not.
    fn bytes(&self, at: usize) -> Option<&[u8]> {
        let (end, there) = *self.ends.get(at)?;
        let start = if at == 0 { 0 } else { self.ends[at - 1].0 };
        there.then(|| &self.bytes[start..end])
    }

    /// Whether every field is UTF-8 text. The fields' bytes are one after another, so they are looked at once: all of
    /// them are text when the whole is and no field ends inside a character.
    fn is_text(&self) -> bool {
        if self.cut {
            return false;
        }
        self.bytes.is_ascii() || std::str::from_utf8(&self.bytes).is_ok_and(|text| self.ends.iter().all(|(end, _)| text.is_char_boundary(*end)))
    }

    /// A field as text; `None` for one that is null, and for one the record has not.
    pub fn field(&self, at: usize) -> Result<Option<&str>> {
        if self.cut {
            return Err(invalid("CSV is not UTF-8 text"));
        }
        match self.bytes(at) {
            Some(bytes) => std::str::from_utf8(bytes).map(Some).map_err(|_| invalid("CSV is not UTF-8 text")),
            None => Ok(None),
        }
    }
}

/// Whether the bytes end inside a character: with the first byte of a character of two to four bytes, and fewer bytes
/// after it than it says.
fn ends_inside_character(bytes: &[u8]) -> bool {
    for (after, byte) in bytes.iter().rev().take(3).enumerate() {
        let length = match *byte {
            0..0x80 => return false,
            0x80..0xc0 => continue, // a byte inside a character
            0xc0..0xe0 => 2,
            0xe0..0xf0 => 3,
            _ => 4,
        };
        return after + 1 < length;
    }
    false
}

/// Whether an error says that the input has no more for now, and not that it failed or ended.
fn waits(error: &Error) -> bool {
    matches!(error, Error::Io(error) if error.kind() == std::io::ErrorKind::WouldBlock)
}

/// CSV text that is given a piece at a time, by a caller that is handed it so: what is read is what was given, and
/// when that is used up before the text has ended, the reader is told to wait ([`CsvRows::pieces`]).
#[derive(Debug, Default)]
pub struct CsvPieces {
    held: Vec<u8>,
    at: usize,
    ended: bool,
    /// The text gave an error: what is left of it is not read as if it began there.
    failed: bool,
}

impl CsvPieces {
    fn give(&mut self, piece: &[u8]) {
        if self.at == self.held.len() {
            self.held.clear();
            self.at = 0;
        }
        self.held.extend_from_slice(piece);
    }
}

impl Read for CsvPieces {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let rest = &self.held[self.at..];
        if rest.is_empty() {
            return if self.ended { Ok(0) } else { Err(std::io::ErrorKind::WouldBlock.into()) };
        }
        let take = rest.len().min(out.len());
        out[..take].copy_from_slice(&rest[..take]);
        self.at += take;
        Ok(take)
    }
}

/// Reads the records of CSV text from `input`, a block at a time. A byte order mark at the start is passed over.
pub struct CsvReader<R> {
    input: R,
    block: Vec<u8>,
    at: usize,
    len: usize,
    ended: bool,
    started: bool,
    /// A record is partly read: the input had no more for now ([`CsvPieces`]), and `next` goes on with it.
    partial: bool,
    /// Of that record's field: it began with a quote, it is inside its quotes, and where it starts in the record.
    quoted: bool,
    in_quotes: bool,
    start: usize,
    /// The delimiter's bytes in UTF-8, and how many they are.
    delimiter: [u8; 4],
    delimiter_len: usize,
    /// The bytes CSV gives a meaning to, outside quotes: the others of a field are taken a run at a time.
    special: [bool; 256],
}

impl<R: Read> CsvReader<R> {
    pub fn new(input: R, delimiter: char) -> Result<CsvReader<R>> {
        if matches!(delimiter, '"' | '\r' | '\n') {
            return Err(invalid("The CSV delimiter can't be a quote or a line end"));
        }
        let mut bytes = [0u8; 4];
        let delimiter_len = delimiter.encode_utf8(&mut bytes).len();
        let mut special = [false; 256];
        for byte in [QUOTE, b'\r', b'\n', bytes[0]] {
            special[usize::from(byte)] = true;
        }
        Ok(CsvReader {
            input,
            block: vec![0; BLOCK],
            at: 0,
            len: 0,
            ended: false,
            started: false,
            partial: false,
            quoted: false,
            in_quotes: false,
            start: 0,
            delimiter: bytes,
            delimiter_len,
            special,
        })
    }

    /// Makes the next 4 bytes of the input ready at `at`, or all that is left of it: what is looked at ahead (the
    /// second of two quotes, the LF of a CRLF, the rest of a delimiter) is then never across two blocks.
    fn ahead(&mut self) -> Result<()> {
        if self.len - self.at >= 4 || self.ended {
            return Ok(());
        }
        self.block.copy_within(self.at..self.len, 0);
        self.len -= self.at;
        self.at = 0;
        while self.len < 4 && !self.ended {
            match self.input.read(&mut self.block[self.len..]) {
                Ok(0) => self.ended = true,
                Ok(read) => self.len += read,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(Error::Io(error)),
            }
        }
        Ok(())
    }

    /// Reads the next record into `record`: false when there are no more.
    ///
    /// Input that has no more for now (it says `WouldBlock`, as [`CsvPieces`] does between its pieces) leaves the
    /// record as far as it was read: called again with the same `record`, this goes on with it.
    pub fn next(&mut self, record: &mut CsvRecord) -> Result<bool> {
        if !self.partial {
            record.bytes.clear();
            record.ends.clear();
            record.cut = false;
            (self.quoted, self.in_quotes, self.start) = (false, false, 0);
            self.partial = true;
        }
        let more = self.record(record);
        if !matches!(&more, Err(error) if waits(error)) {
            self.partial = false;
        }
        more
    }

    /// The rest of the record that is being read.
    fn record(&mut self, record: &mut CsvRecord) -> Result<bool> {
        if !self.started {
            self.ahead()?;
            self.started = true;
            if self.block[..self.len].starts_with(&[0xef, 0xbb, 0xbf]) {
                self.at = 3;
            }
        }
        // The field began with a quote: it is there even when it is empty. In quotes: up to the quote that ends them.
        let (mut quoted, mut in_quotes) = (self.quoted, self.in_quotes);
        let mut start = self.start;
        loop {
            if let Err(error) = self.ahead() {
                // Kept for when there is more of the input.
                (self.quoted, self.in_quotes, self.start) = (quoted, in_quotes, start);
                return Err(error);
            }
            if self.at == self.len {
                if in_quotes {
                    return Err(invalid("CSV ends inside a quoted field"));
                }
                if record.bytes.len() > start || quoted || !record.ends.is_empty() {
                    record.ends.push((record.bytes.len(), quoted || record.bytes.len() > start));
                    return Ok(true);
                }
                return Ok(false);
            }
            let rest = &self.block[self.at..self.len];
            if in_quotes {
                let run = rest.iter().position(|byte| *byte == QUOTE).unwrap_or(rest.len());
                record.bytes.extend_from_slice(&rest[..run]);
                self.at += run;
                if run < rest.len() {
                    if rest.len() - run < 2 && !self.ended {
                        continue; // the byte after the quote is in the next block
                    }
                    if rest.get(run + 1) == Some(&QUOTE) {
                        record.bytes.push(QUOTE);
                        self.at += 2;
                    } else {
                        in_quotes = false;
                        self.at += 1;
                        record.cut |= ends_inside_character(&record.bytes[start..]);
                    }
                }
                continue;
            }
            let byte = rest[0];
            if !self.special[usize::from(byte)] {
                let run = rest.iter().position(|byte| self.special[usize::from(*byte)]).unwrap_or(rest.len());
                record.bytes.extend_from_slice(&rest[..run]);
                self.at += run;
            } else if byte == QUOTE && record.bytes.len() == start && !quoted {
                (quoted, in_quotes) = (true, true);
                self.at += 1;
            } else if rest.starts_with(&self.delimiter[..self.delimiter_len]) {
                record.ends.push((record.bytes.len(), quoted || record.bytes.len() > start));
                start = record.bytes.len();
                quoted = false;
                self.at += self.delimiter_len;
            } else if byte == b'\r' || byte == b'\n' {
                record.ends.push((record.bytes.len(), quoted || record.bytes.len() > start));
                self.at += if byte == b'\r' && rest.get(1) == Some(&b'\n') { 2 } else { 1 };
                return Ok(true);
            } else {
                // A quote after the field's start, or the first byte of a delimiter of several that is not one.
                record.bytes.push(byte);
                self.at += 1;
            }
        }
    }
}

/// The type a field's text is read as when types are worked out: a whole number is an int, another number a float,
/// `true` and `false` in any case a bool, and all else text.
pub(crate) fn text_type(bytes: &[u8]) -> Type {
    let digits = |from: usize| from + bytes[from..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let first = usize::from(bytes.first() == Some(&b'-'));
    let whole = digits(first);
    if whole > first && whole == bytes.len() {
        return Type::Int;
    }
    // A float: -?(digits .? digits* | . digits)(e [+-]? digits)?
    let mut at = first;
    let mut float = true;
    if whole > first {
        at = whole;
        if bytes.get(at) == Some(&b'.') {
            at = digits(at + 1);
        }
    } else if bytes.get(at) == Some(&b'.') && digits(at + 1) > at + 1 {
        at = digits(at + 1);
    } else {
        float = false;
    }
    if float && matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let exponent = digits(at);
        float = exponent > at;
        at = exponent;
    }
    if float && at == bytes.len() {
        return Type::Float;
    }
    if bytes.eq_ignore_ascii_case(b"true") || bytes.eq_ignore_ascii_case(b"false") {
        return Type::Bool;
    }
    Type::String
}

/// The names of the columns a header gives: one left out is `column1`, `column2` and so on, by its place.
fn header_names(header: &CsvRecord) -> Result<Vec<String>> {
    (0..header.len())
        .map(|at| Ok(header.field(at)?.map_or_else(|| format!("column{}", at + 1), str::to_owned)))
        .collect()
}

/// A data record (`n`, from 0) may not have more fields than the header.
fn check_fields(record: &CsvRecord, names: usize, n: u64) -> Result<()> {
    if record.len() > names {
        return Err(invalid(format!("CSV line {} has more fields than the header", n + 2)));
    }
    Ok(())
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

/// The columns of CSV text, worked out from every record: a column is an int, a float or a bool only when every
/// value that is there is one (whole numbers among other numbers make a float), and else text. Without
/// `infer_types` every column is text. A column is nullable when a record has no value in it.
pub fn csv_columns<R: Read>(input: R, delimiter: char, infer_types: bool) -> Result<Vec<Column>> {
    let mut reader = CsvReader::new(input, delimiter)?;
    let mut record = CsvRecord::default();
    if !reader.next(&mut record)? {
        return Err(invalid("CSV has no header row"));
    }
    let names = header_names(&record)?;
    let mut types: Vec<Option<Type>> = vec![None; names.len()];
    let mut nullable = vec![false; names.len()];
    let mut n = 0;
    while reader.next(&mut record)? {
        check_fields(&record, names.len(), n)?;
        n += 1;
        // Said here, and not only when the rows are read: the columns are of this text or of none.
        if !record.is_text() {
            return Err(invalid("CSV is not UTF-8 text"));
        }
        for at in 0..names.len() {
            let Some(bytes) = record.bytes(at) else {
                nullable[at] = true;
                continue;
            };
            if types[at] == Some(Type::String) {
                continue; // a column of text stays one
            }
            let found = if infer_types { text_type(bytes) } else { Type::String };
            types[at] = Some(match (types[at], found) {
                (None, found) => found,
                (Some(before), found) if before == found => found,
                (Some(Type::Int), Type::Float) | (Some(Type::Float), Type::Int) => Type::Float,
                _ => Type::String,
            });
        }
    }
    let columns = names.into_iter().zip(types).zip(nullable);
    Ok(columns
        .map(|((name, found), nullable)| column(name, found.unwrap_or(Type::String), nullable))
        .collect())
}

/// Base64 text as a field has it (spec 10.2): either alphabet of RFC 4648, with its padding or with none. Padding
/// that is not the text's own is refused here; white space, a character of neither alphabet and a last character
/// with bits that no encoder leaves set are refused by the decoder.
fn base64_bytes(text: &str) -> Option<Vec<u8>> {
    let padding = text.len() - text.trim_end_matches('=').len();
    if padding > 2 || (padding > 0 && !text.len().is_multiple_of(4)) {
        return None;
    }
    crate::keys::base64(text)
}

/// A date and time as a field has it (spec 10.2), in milliseconds since 1970: what a filter takes, but for a fraction
/// with no seconds before it (`22:00.5Z`), which a filter reads as half a second and which is not a time here.
fn datetime_ms(text: &str) -> Option<i64> {
    let clock = text.split_once('T').and_then(|(_, time)| time.split_once('.')).map(|(clock, _)| clock);
    if clock.is_some_and(|clock| clock.len() != "22:00:00".len()) {
        return None;
    }
    crate::filter::parse_datetime(text)
}

/// A field's text as a value of its column (spec 10.2): the forms of the column's type and no others. Text that is
/// not of the type is refused, and never made into another value. `place` names the record and the column in an
/// error, and `format` what the text is of ('CSV', 'XML'): the same reading, shared with the XML import (spec 10.3).
pub(crate) fn value(column: &Column, text: &str, place: &dyn Fn() -> String, format: &str) -> Result<Value> {
    let wrong = |wanted: &str| invalid(format!("{}: not {wanted}", place()));
    Ok(match column.column_type {
        Type::String => Value::String(text.to_owned()),
        // A whole number is written with no `+`, in a column of ints as where the columns are worked out.
        Type::Int if text.starts_with('+') => return Err(wrong("a whole number that an int holds")),
        Type::Int => Value::Int(text.parse().map_err(|_| wrong("a whole number that an int holds"))?),
        Type::Float => match text {
            "NaN" => Value::Float(f64::NAN),
            "Infinity" => Value::Float(f64::INFINITY),
            "-Infinity" => Value::Float(f64::NEG_INFINITY),
            _ if matches!(text_type(text.as_bytes()), Type::Int | Type::Float) => Value::Float(text.parse().map_err(|_| wrong("a number"))?),
            _ => return Err(wrong("a number")),
        },
        Type::Bool if text.eq_ignore_ascii_case("true") => Value::Bool(true),
        Type::Bool if text.eq_ignore_ascii_case("false") => Value::Bool(false),
        Type::Bool => return Err(wrong("true or false")),
        Type::Decimal if crate::decimal::is_decimal_text(text) => Value::Decimal(text.to_owned()),
        Type::Decimal => return Err(wrong("a decimal, such as -12.50")),
        Type::DateTime => Value::DateTime(datetime_ms(text).ok_or_else(|| wrong("a date and time, such as 2026-03-14T22:00:00.000Z"))?),
        Type::Binary => Value::Binary(base64_bytes(text).ok_or_else(|| wrong("bytes as Base64 text"))?),
        Type::Json => match Json::parse(text).ok_or_else(|| wrong("JSON text"))? {
            // The text `null` is a null: a json column has no other null, in any library.
            Json::Null => Value::Null,
            json => Value::Json(json),
        },
        Type::List | Type::Object => {
            return Err(invalid(format!(
                "{format} column '{}': a list or an object column is not read from {format}",
                column.name
            )))
        }
    })
}

/// The rows of CSV text, each as the values of `columns` in their order.
pub struct CsvRows<R> {
    reader: CsvReader<R>,
    record: CsvRecord,
    columns: Vec<Column>,
    /// For each field of a record, by its place: the column it is of.
    order: Vec<usize>,
    names: usize,
    n: u64,
    by_name: bool,
    /// The header is still to be read: it is, before the first row.
    header: bool,
}

impl<R: Read> CsvRows<R> {
    /// `by_name`: the header names its columns, each one of `columns`, in any order; a column the header leaves out
    /// is null in every row. Otherwise the fields are the columns in their order, as [`csv_columns`] gave them.
    pub fn new(input: R, delimiter: char, columns: Vec<Column>, by_name: bool) -> Result<CsvRows<R>> {
        let mut rows = CsvRows::waiting(input, delimiter, columns, by_name)?;
        rows.read_header()?;
        Ok(rows)
    }

    /// Rows whose header is read with the first of them.
    fn waiting(input: R, delimiter: char, columns: Vec<Column>, by_name: bool) -> Result<CsvRows<R>> {
        Ok(CsvRows {
            reader: CsvReader::new(input, delimiter)?,
            record: CsvRecord::default(),
            columns,
            order: Vec::new(),
            names: 0,
            n: 0,
            by_name,
            header: true,
        })
    }

    fn read_header(&mut self) -> Result<()> {
        if !self.reader.next(&mut self.record)? {
            return Err(invalid("CSV has no header row"));
        }
        let names = header_names(&self.record)?;
        self.order = if self.by_name {
            let place = |name: &String| self.columns.iter().position(|column| column.name == *name);
            // A column has one value in a row: a header that names one twice is refused, as one that names none of
            // them is. The first thing wrong, from the left, is the one said.
            let mut named = vec![false; self.columns.len()];
            let mut order = Vec::with_capacity(names.len());
            for name in &names {
                let to = place(name).ok_or_else(|| invalid(format!("CSV column '{name}' is not one of the columns given")))?;
                if std::mem::replace(&mut named[to], true) {
                    return Err(invalid(format!("CSV column '{name}' is in the header more than once")));
                }
                order.push(to);
            }
            order
        } else {
            (0..names.len().min(self.columns.len())).collect()
        };
        self.names = names.len();
        self.header = false;
        Ok(())
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The next row; `None` when there are no more.
    pub fn next_row(&mut self) -> Result<Option<Vec<Value>>> {
        if self.header {
            self.read_header()?;
        }
        if !self.reader.next(&mut self.record)? {
            return Ok(None);
        }
        check_fields(&self.record, self.names, self.n)?;
        let n = self.n;
        self.n += 1;
        let mut row = vec![Value::Null; self.columns.len()];
        for (at, to) in self.order.iter().enumerate() {
            if let Some(text) = self.record.field(at)? {
                let column = &self.columns[*to];
                row[*to] = value(column, text, &|| format!("CSV line {}, column '{}'", n + 2, column.name), "CSV")?;
            }
        }
        Ok(Some(row))
    }
}

impl CsvRows<CsvPieces> {
    /// The rows of CSV text that is given a piece at a time ([`CsvRows::take`], and [`CsvRows::end`] after the
    /// last), cut anywhere. `by_name` is as for [`CsvRows::new`]; the header is read when it has come whole.
    pub fn pieces(delimiter: char, columns: Vec<Column>, by_name: bool) -> Result<CsvRows<CsvPieces>> {
        CsvRows::waiting(CsvPieces::default(), delimiter, columns, by_name)
    }

    /// Takes a piece of the text, and gives `row` each row that is whole now. What is left of the piece (a record
    /// without its end) is kept for the next. After an error it takes no more.
    pub fn take(&mut self, piece: &[u8], row: &mut dyn FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
        self.went_well()?;
        // A block at a time, so that what is kept is never more than a block and the record being read.
        for part in piece.chunks(BLOCK) {
            self.reader.input.give(part);
            self.whole(row)?;
        }
        Ok(())
    }

    /// The text has ended: gives `row` what was waiting for that, which is the last record when no line end
    /// follows it. Text that ends inside quotes, or that had no header, is refused here, and so is text that gave
    /// an error before: it is never taken for whole.
    pub fn end(mut self, row: &mut dyn FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
        self.went_well()?;
        self.reader.input.ended = true;
        self.whole(row)
    }

    fn went_well(&self) -> Result<()> {
        if self.reader.input.failed {
            return Err(invalid("This CSV text gave an error: it takes no more"));
        }
        Ok(())
    }

    /// Gives `row` the rows that can be read of what was given.
    fn whole(&mut self, row: &mut dyn FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
        loop {
            let given = match self.next_row() {
                Ok(Some(values)) => row(values),
                Ok(None) => return Ok(()),
                Err(error) if waits(&error) => return Ok(()),
                Err(error) => Err(error),
            };
            if given.is_err() {
                self.reader.input.failed = true;
                return given;
            }
        }
    }
}

/// Whether text has white space at an end, as JavaScript's `trim` knows it: such a field is quoted, so that a
/// program that trims fields reads it whole.
fn outer_space(text: &str) -> bool {
    let space = |c: char| {
        matches!(
            c,
            '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
                ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
        )
    };
    text.chars().next().is_some_and(space) || text.chars().next_back().is_some_and(space)
}

/// A field as CSV has it: in quotes when it is empty, or has a quote, a line end, the delimiter or white space at an
/// end.
fn field(out: &mut String, text: &str, delimiter: &str) {
    if text.is_empty() || text.contains(['"', '\r', '\n']) || text.contains(delimiter) || outer_space(text) {
        out.push('"');
        for c in text.chars() {
            if c == '"' {
                out.push('"');
            }
            out.push(c);
        }
        out.push('"');
    } else {
        out.push_str(text);
    }
}

/// A value's text (spec 10.2): the forms of JSON (10.1), text without its quotes, and a float that is no number as
/// JavaScript writes it.
pub(crate) fn text(out: &mut String, column: &Column, value: &Value) {
    match value {
        Value::String(text) | Value::Decimal(text) => out.push_str(text),
        Value::Float(float) if float.is_nan() => out.push_str("NaN"),
        Value::Float(float) if float.is_infinite() => out.push_str(if *float > 0.0 { "Infinity" } else { "-Infinity" }),
        Value::Float(float) => out.push_str(&js_number(*float)),
        Value::DateTime(ms) => out.push_str(&datetime_text(*ms)),
        Value::Binary(bytes) => base64(out, bytes),
        other => value_json(out, column, other),
    }
}

/// The rows a query selects as CSV, a piece at a time: made by [`Table::csv_cursor`], read with [`Table::next_csv`].
pub struct CsvCursor {
    cursor: Cursor,
    view: Option<MaskedView>,
    columns: Vec<Column>,
    delimiter: String,
    newline: String,
    /// The rows that were read and are not written yet.
    batch: std::vec::IntoIter<Vec<Value>>,
    next: CsvPiece,
    cell: String,
    rows: u64,
}

/// What a table's CSV gives next.
enum CsvPiece {
    Header,
    Rows,
    /// Nothing: it is whole.
    None,
    /// Nothing: it gave an error, so it is not whole.
    Failed,
}

impl CsvCursor {
    /// The rows written so far.
    pub fn rows(&self) -> u64 {
        self.rows
    }

    /// Adds to `out` the header, and then records until `out` holds a block or there are no more rows. False when
    /// it had come to its end before: nothing was added then, and nothing will be.
    fn fill(&mut self, table: &Table, out: &mut String) -> Result<bool> {
        match std::mem::replace(&mut self.next, CsvPiece::Failed) {
            CsvPiece::Header => {
                for (at, column) in self.columns.iter().enumerate() {
                    if at > 0 {
                        out.push_str(&self.delimiter);
                    }
                    field(out, &column.name, &self.delimiter);
                }
                out.push_str(&self.newline);
            }
            CsvPiece::Rows => {}
            CsvPiece::None => {
                self.next = CsvPiece::None;
                return Ok(false);
            }
            CsvPiece::Failed => return Err(invalid("This stream of rows gave an error: it has no more to give")),
        }
        while out.len() < BLOCK {
            let Some(row) = self.batch.next() else {
                match table.next_rows(&mut self.cursor)? {
                    Some(batch) => self.batch = batch.into_iter(),
                    None => {
                        self.next = CsvPiece::None;
                        return Ok(true);
                    }
                }
                continue;
            };
            let row = match &self.view {
                Some(view) => view.row(row),
                None => row,
            };
            for (at, (column, value)) in self.columns.iter().zip(&row).enumerate() {
                if at > 0 {
                    out.push_str(&self.delimiter);
                }
                if *value != Value::Null {
                    self.cell.clear();
                    text(&mut self.cell, column, value);
                    field(out, &self.cell, &self.delimiter);
                }
            }
            out.push_str(&self.newline);
            self.rows += 1;
        }
        self.next = CsvPiece::Rows;
        Ok(true)
    }
}

impl Table {
    /// Starts the rows a query selects as CSV, to be read a piece at a time with [`Table::next_csv`]: what
    /// [`write_csv`] writes, for a caller that asks for it as it goes. `reveal` is as for [`write_csv`].
    pub fn csv_cursor(&self, query: &Query, delimiter: &str, newline: &str, reveal: Option<&RevealMasked>) -> Result<CsvCursor> {
        // What a delimiter and a line end are (spec 10.2), as for reading: text written with another does not read
        // back as the rows it was written from. Refused here, before a row is read or a byte written.
        let mut characters = delimiter.chars();
        match (characters.next(), characters.next()) {
            (Some('"' | '\r' | '\n'), None) => return Err(invalid("The CSV delimiter can't be a quote or a line end")),
            (Some(_), None) => {}
            _ => return Err(invalid("The CSV delimiter is one character")),
        }
        if !matches!(newline, "\r\n" | "\n" | "\r") {
            return Err(invalid("The line end of CSV is \"\\r\\n\", \"\\n\" or \"\\r\""));
        }
        let view = match reveal {
            Some(reveal) => self.masked_view(query.select.as_deref(), reveal)?,
            None => None,
        };
        let cursor = match &view {
            Some(view) => self.cursor(&view.query(query))?,
            None => self.cursor(query)?,
        };
        let columns = match &view {
            Some(view) => view.columns().to_vec(),
            None => cursor.columns().to_vec(),
        };
        Ok(CsvCursor {
            cursor,
            view,
            columns,
            delimiter: delimiter.to_owned(),
            newline: newline.to_owned(),
            batch: Vec::new().into_iter(),
            next: CsvPiece::Header,
            cell: String::new(),
            rows: 0,
        })
    }

    /// The next piece of the CSV of a cursor made by this table's [`Table::csv_cursor`]: the header and the first
    /// records, then more records each time, about a block of them; `None` after the last. A piece is whole
    /// records, and the pieces one after another are the text [`write_csv`] writes. A cursor that gave an error
    /// gives no more rows: its text is never taken for whole.
    pub fn next_csv(&self, cursor: &mut CsvCursor) -> Result<Option<Vec<u8>>> {
        let mut piece = String::new();
        while cursor.fill(self, &mut piece)? {
            // The last rows may have filled the piece before exactly: what follows them is then nothing.
            if !piece.is_empty() {
                return Ok(Some(piece.into_bytes()));
            }
        }
        Ok(None)
    }
}

/// Writes the rows a query selects as CSV: a header of the columns' names, then a record for each row, a null as an
/// empty field. Rows are written as they are read, a chunk at a time. `reveal`: each masked column (spec 7.6.8) is
/// written as one column, as viewers show it ([`Table::masked_view`]), an unlocked one with its values or with what
/// they show; `None`: the columns as the file stores them. Gives the number of rows.
pub fn write_csv<W: Write>(table: &Table, query: &Query, delimiter: &str, newline: &str, reveal: Option<&RevealMasked>, out: &mut W) -> Result<u64> {
    let mut cursor = table.csv_cursor(query, delimiter, newline, reveal)?;
    let mut block = String::new();
    while cursor.fill(table, &mut block)? {
        out.write_all(block.as_bytes())?;
        block.clear();
    }
    Ok(cursor.rows)
}
