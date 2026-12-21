//! CSV (spec 10.2, RFC 4180): the first record is the header, an unquoted empty field is null and a quoted empty
//! field (`""`) is the empty text. Read a block at a time, so a file of any size is never held; a table's rows are
//! written as they are read from the file.
//!
//! The answers are those of the JavaScript and .NET libraries, held to them by `spec/conformance/csv.json`.

use std::io::{Read, Write};

use crate::error::{Error, Result};
use crate::export::{base64, js_number, value_json};
use crate::json::Json;
use crate::masked_view::RevealMasked;
use crate::reader::{Query, Table};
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

    /// A field as text; `None` for one that is null, and for one the record has not.
    pub fn field(&self, at: usize) -> Result<Option<&str>> {
        match self.bytes(at) {
            Some(bytes) => std::str::from_utf8(bytes).map(Some).map_err(|_| invalid("CSV is not UTF-8 text")),
            None => Ok(None),
        }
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
    pub fn next(&mut self, record: &mut CsvRecord) -> Result<bool> {
        record.bytes.clear();
        record.ends.clear();
        if !self.started {
            self.started = true;
            self.ahead()?;
            if self.block[..self.len].starts_with(&[0xef, 0xbb, 0xbf]) {
                self.at = 3;
            }
        }
        // The field began with a quote: it is there even when it is empty. In quotes: up to the quote that ends them.
        let (mut quoted, mut in_quotes) = (false, false);
        let mut start = 0;
        loop {
            self.ahead()?;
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
fn text_type(bytes: &[u8]) -> Type {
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

/// A field's text as a value of its column. `place` names the record and the column in an error.
fn value(column: &Column, text: &str, place: &dyn Fn() -> String) -> Result<Value> {
    let wrong = |wanted: &str| invalid(format!("{}: not {wanted}", place()));
    Ok(match column.column_type {
        Type::String => Value::String(text.to_owned()),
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
        // Whether the text is a decimal is for the writer to say.
        Type::Decimal => Value::Decimal(text.to_owned()),
        Type::DateTime => Value::DateTime(crate::filter::parse_datetime(text).ok_or_else(|| wrong("a date and time, such as 2026-03-14T22:00:00.000Z"))?),
        Type::Binary => Value::Binary(crate::keys::base64(text).ok_or_else(|| wrong("bytes as Base64 text"))?),
        Type::Json => Value::Json(Json::parse(text).ok_or_else(|| wrong("JSON text"))?),
        Type::List | Type::Object => {
            return Err(invalid(format!(
                "CSV column '{}': a list or an object column is not read from CSV",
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
}

impl<R: Read> CsvRows<R> {
    /// `by_name`: the header names its columns, each one of `columns`, in any order; a column the header leaves out
    /// is null in every row. Otherwise the fields are the columns in their order, as [`csv_columns`] gave them.
    pub fn new(input: R, delimiter: char, columns: Vec<Column>, by_name: bool) -> Result<CsvRows<R>> {
        let mut reader = CsvReader::new(input, delimiter)?;
        let mut record = CsvRecord::default();
        if !reader.next(&mut record)? {
            return Err(invalid("CSV has no header row"));
        }
        let names = header_names(&record)?;
        let order = if by_name {
            let place = |name: &String| columns.iter().position(|column| column.name == *name);
            let found = names
                .iter()
                .map(|name| place(name).ok_or_else(|| invalid(format!("CSV column '{name}' is not one of the columns given"))));
            found.collect::<Result<Vec<usize>>>()?
        } else {
            (0..names.len().min(columns.len())).collect()
        };
        Ok(CsvRows {
            reader,
            record,
            columns,
            order,
            names: names.len(),
            n: 0,
        })
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The next row; `None` when there are no more.
    pub fn next_row(&mut self) -> Result<Option<Vec<Value>>> {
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
                row[*to] = value(column, text, &|| format!("CSV line {}, column '{}'", n + 2, column.name))?;
            }
        }
        Ok(Some(row))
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

/// Writes the rows a query selects as CSV: a header of the columns' names, then a record for each row, a null as an
/// empty field. Rows are written as they are read, a chunk at a time. `reveal`: each masked column (spec 7.6.8) is
/// written as one column, as viewers show it ([`Table::masked_view`]), an unlocked one with its values or with what
/// they show; `None`: the columns as the file stores them. Gives the number of rows.
pub fn write_csv<W: Write>(table: &Table, query: &Query, delimiter: &str, newline: &str, reveal: Option<&RevealMasked>, out: &mut W) -> Result<u64> {
    if delimiter.is_empty() {
        return Err(invalid("The CSV delimiter is empty"));
    }
    let view = match reveal {
        Some(reveal) => table.masked_view(query.select.as_deref(), reveal)?,
        None => None,
    };
    let mut cursor = match &view {
        Some(view) => table.cursor(&view.query(query))?,
        None => table.cursor(query)?,
    };
    let columns = match &view {
        Some(view) => view.columns().to_vec(),
        None => cursor.columns().to_vec(),
    };
    let mut line = String::new();
    let mut cell = String::new();
    for (at, column) in columns.iter().enumerate() {
        if at > 0 {
            line.push_str(delimiter);
        }
        field(&mut line, &column.name, delimiter);
    }
    line.push_str(newline);
    let mut rows = 0;
    while let Some(batch) = table.next_rows(&mut cursor)? {
        rows += batch.len() as u64;
        for row in batch {
            let row = match &view {
                Some(view) => view.row(row),
                None => row,
            };
            for (at, (column, value)) in columns.iter().zip(&row).enumerate() {
                if at > 0 {
                    line.push_str(delimiter);
                }
                if *value != Value::Null {
                    cell.clear();
                    text(&mut cell, column, value);
                    field(&mut line, &cell, delimiter);
                }
            }
            line.push_str(newline);
            if line.len() >= BLOCK {
                out.write_all(line.as_bytes())?;
                line.clear();
            }
        }
    }
    out.write_all(line.as_bytes())?;
    Ok(rows)
}
