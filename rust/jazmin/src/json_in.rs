//! JSON read into a table (spec 10.1): a file is an array of objects (`[{...},{...}]`) or JSON Lines (an object on
//! each line). The columns are worked out from the objects, as the JavaScript and .NET libraries work them out
//! (`js/src/schema.js`), or given; each object's values are read as the columns say. The answers are held to the
//! shared vectors, `spec/conformance/json.json` (`reads`).
//!
//! A file is UTF-8 text; the binding checks the bytes before the text reaches here (spec 10.1).

use std::collections::{HashMap, HashSet};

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

/// The objects of a JSON file, in order: an array of objects, or one object a line (JSON Lines), or a single object.
/// White space, commas and a byte order mark between objects are passed over, as the JavaScript reader passes them
/// over; the objects it yields are parsed here. Anything else between objects is refused in that reader's words.
pub fn read_json_objects(input: &str) -> Result<Vec<Json>> {
    let mut objects: Vec<Json> = Vec::new();
    let mut array_opened = false;
    let mut array_closed = false;
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escaped = false;
    let mut start = 0; // byte offset of the object being read
    for (at, ch) in input.char_indices() {
        if depth > 0 {
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
            } else if ch == '"' {
                in_string = true;
            } else if ch == '{' || ch == '[' {
                depth += 1;
            } else if ch == '}' || ch == ']' {
                depth -= 1;
                if depth == 0 {
                    let text = &input[start..at + ch.len_utf8()];
                    objects.push(Json::parse(text).ok_or_else(|| invalid(format!("JSON object {} is invalid", objects.len())))?);
                }
            }
            continue;
        }
        // Between objects.
        if matches!(ch, ' ' | '\t' | '\n' | '\r' | ',' | '\u{feff}') {
            continue;
        }
        if array_closed {
            return Err(invalid(format!("Unexpected '{ch}' after JSON object {}", objects.len())));
        }
        if ch == '{' {
            depth = 1;
            start = at;
        } else if ch == '[' && !array_opened && objects.is_empty() {
            array_opened = true;
        } else if ch == ']' && array_opened {
            array_closed = true;
        } else {
            return Err(invalid(format!("Unexpected '{ch}' after JSON object {}", objects.len())));
        }
    }
    if depth > 0 {
        return Err(invalid(format!("JSON ends inside object {}", objects.len())));
    }
    if array_opened && !array_closed {
        return Err(invalid("JSON array is not closed"));
    }
    Ok(objects)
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

/// Works the columns out from the objects, in first-seen order; a column is nullable when a row leaves it out or holds
/// null. The same rules as `js/src/schema.js`.
fn columns_of(rows: &[Json], detect_dates: bool) -> Result<Vec<Column>> {
    let mut order: Vec<String> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut infos: Vec<Info> = Vec::new();
    let mut count: u64 = 0;
    for row in rows {
        count += 1;
        let Json::Object(members) = row else {
            return Err(invalid(format!("JSON item {} is not an object", count - 1)));
        };
        // A name repeated in one object is one column, of its last value (as a reader keeps the last).
        let mut seen: HashSet<&str> = HashSet::new();
        for (name, _) in members {
            if !seen.insert(name.as_str()) {
                continue;
            }
            let value = row.get(name).unwrap();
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

/// The columns of a JSON file (spec 10.1), worked out from its objects. `detect_dates`: read an ISO 8601 string as a
/// datetime, as `js/src/schema.js` does with that option.
pub fn json_columns(input: &str, detect_dates: bool) -> Result<Vec<Column>> {
    columns_of(&read_json_objects(input)?, detect_dates)
}

/// The bytes of a JSON file as text: a file is UTF-8 (spec 10.1), and one whose bytes are not is refused. The one
/// place the bindings (Python, C, Java) share this rule.
fn as_text(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| invalid("JSON is not UTF-8 text"))
}

/// The columns of a JSON file given as bytes: [`json_columns`] after the file's bytes are held to UTF-8.
pub fn json_columns_bytes(bytes: &[u8], detect_dates: bool) -> Result<Vec<Column>> {
    json_columns(as_text(bytes)?, detect_dates)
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

/// The rows of a JSON file, each as the values of `columns` in their order. A field a row leaves out, or that is null,
/// is null; a field that is no column is left out.
pub struct JsonRows {
    rows: Vec<Json>,
    columns: Vec<Column>,
    at: usize,
}

impl JsonRows {
    pub fn new(input: &str, columns: Vec<Column>) -> Result<JsonRows> {
        Ok(JsonRows {
            rows: read_json_objects(input)?,
            columns,
            at: 0,
        })
    }

    /// The rows of a JSON file given as bytes: [`JsonRows::new`] after the file's bytes are held to UTF-8.
    pub fn from_bytes(bytes: &[u8], columns: Vec<Column>) -> Result<JsonRows> {
        JsonRows::new(as_text(bytes)?, columns)
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The next row; `None` when there are no more.
    pub fn next_row(&mut self) -> Result<Option<Vec<Value>>> {
        let Some(row) = self.rows.get(self.at) else {
            return Ok(None);
        };
        let n = self.at;
        self.at += 1;
        if !matches!(row, Json::Object(_)) {
            return Err(invalid(format!("JSON item {n} is not an object")));
        }
        let mut out = Vec::with_capacity(self.columns.len());
        for column in &self.columns {
            out.push(match row.get(&column.name) {
                None | Some(Json::Null) => Value::Null,
                Some(json) => value(column, json, n)?,
            });
        }
        Ok(Some(out))
    }
}
