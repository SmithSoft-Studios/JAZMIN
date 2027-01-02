//! Filters (spec 9): the whole language. A filter is checked against the table's columns once (an unknown column, an
//! unknown operator or an operator that does not fit the column's type is a validation error), then against each row.
//!
//! A chunk's statistics (spec 6.4) can show that none of its rows matches, or that every row does (spec 9.4): the
//! reader then passes over the chunk, or counts it, without reading it. Every row that is read is still checked
//! against the whole filter. A filter also says what a column's sorted index could be asked to narrow the rows
//! (`Filter::narrow`), and what a trigram index could for a search inside text. This version does not use the
//! statistics of the fields inside lists and objects.

use std::cmp::Ordering;

use crate::bytes::ByteReader;
use crate::decimal;
use crate::error::{Error, Result};
use crate::index::{trigrams, Lookup};
use crate::json::Json;
use crate::value::{Column, Type, Value, MAX_DATE_MS, MIN_DATE_MS};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
}

/// A filter's value, converted to the column's type (spec 9.2).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Key {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    /// Decimal text: `-12.50`.
    Decimal(String),
    DateTime(i64),
}

#[derive(Debug)]
enum Test {
    IsNull(bool),
    Compare(Op, Key),
    /// The values, and a long list's values in order.
    In(Vec<Key>, Members),
    Contains(String),
    /// The text to find, simple case-folded (spec 9.2); and whether the text as given was ASCII, which is when a
    /// trigram index can narrow the search (spec 8.2), since the trigram index folds ASCII only.
    ContainsAnyCase(String, bool),
    StartsWith(String),
}

/// A long `in` list's values in order, so that a chunk's statistics are not compared with each of them; none for a
/// short list, and for one with a NaN, which has no order.
#[derive(Debug, Default)]
struct Members {
    sorted: Option<Vec<Key>>,
}

/// Lists this long and longer are kept in order: shorter ones are compared faster.
const SORT_FROM: usize = 16;

impl Members {
    fn of(keys: &[Key]) -> Members {
        let sorted = (keys.len() >= SORT_FROM && !keys.iter().any(|key| matches!(key, Key::Float(v) if v.is_nan()))).then(|| {
            let mut sorted = keys.to_vec();
            sorted.sort_by(|a, b| compare(a, b).unwrap_or(Ordering::Equal));
            sorted
        });
        Members { sorted }
    }

    /// Whether statistics leave it possible that one of the values is between the bounds; `None` when the list is
    /// not kept in order.
    fn may_hold(&self, bounds: &Bounds) -> Option<bool> {
        let sorted = self.sorted.as_ref()?;
        // The first value not below the lower bound: no value after it is below it either.
        let first = sorted.partition_point(|key| bounds.min.is_some_and(|min| compare(key, min) == Some(Ordering::Less)));
        Some(
            sorted
                .get(first)
                .is_some_and(|key| bounds.max.is_none_or(|max| compare(key, max) != Some(Ordering::Greater))),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum NestedOp {
    Any,
    All,
    Match,
}

#[derive(Debug)]
enum Node {
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    /// A condition on the column (or the object's field) at this position.
    Leaf(usize, Test),
    /// `any`, `all` or `match` on the list or object at this position. `inner` is about an object's fields by
    /// position (`objects`), or about a list's item itself, at position 0.
    Nested {
        position: usize,
        op: NestedOp,
        inner: Box<Node>,
        objects: bool,
    },
}

/// A filter made ready for a table.
#[derive(Debug)]
pub(crate) struct Filter {
    root: Node,
}

static NULL: Value = Value::Null;

fn invalid(message: impl AsRef<str>) -> Error {
    Error::Validation(format!("Invalid filter: {}", message.as_ref()))
}

impl Filter {
    /// Reads a filter for a table with these columns.
    pub(crate) fn compile(filter: &Json, columns: &[Column]) -> Result<Filter> {
        Ok(Filter { root: node(filter, columns)? })
    }

    /// The positions of the columns the filter reads.
    pub(crate) fn columns(&self) -> Vec<usize> {
        fn walk(node: &Node, found: &mut Vec<usize>) {
            match node {
                Node::And(items) | Node::Or(items) => items.iter().for_each(|item| walk(item, found)),
                Node::Not(item) => walk(item, found),
                Node::Leaf(position, _) | Node::Nested { position, .. } => found.push(*position),
            }
        }
        let mut found = Vec::new();
        walk(&self.root, &mut found);
        found
    }

    /// Whether a chunk of `rows` rows may hold a row that matches: `false` only when its statistics prove that none
    /// does. `bounds_of` gives a column's statistics in the chunk, by position, or `None` when the file keeps none.
    pub(crate) fn may_match<'b>(&self, rows: u64, bounds_of: impl Fn(usize) -> Option<Bounds<'b>>) -> bool {
        may_match(&self.root, rows, &bounds_of)
    }

    /// Whether a chunk's statistics prove that every one of its rows matches.
    pub(crate) fn must_match<'b>(&self, rows: u64, bounds_of: impl Fn(usize) -> Option<Bounds<'b>>) -> bool {
        must_match(&self.root, rows, &bounds_of)
    }

    /// What sorted indexes could be asked to narrow the rows to read (spec 9.4).
    pub(crate) fn narrow(&self) -> Narrow {
        narrow(&self.root)
    }

    /// Whether the rows sorted indexes give for this filter are exactly its rows, so that they can be counted
    /// without being read: one condition, or ranges on one column, that an index answers with the comparison rows
    /// are checked with. A value that is not a number (NaN) compares unlike other values, and is left to the rows.
    pub(crate) fn answered_exactly(&self) -> bool {
        let leaves: Vec<(usize, &Test)> = match &self.root {
            Node::Leaf(position, test) => vec![(*position, test)],
            Node::And(items) => items
                .iter()
                .map(|item| {
                    if let Node::Leaf(position, test) = item {
                        Some((*position, test))
                    } else {
                        None
                    }
                })
                .collect::<Option<_>>()
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let number = |key: &Key| !matches!(key, Key::Float(v) if v.is_nan());
        let exact = |test: &Test| match test {
            Test::IsNull(_) => true,
            Test::Compare(op, key) => *op != Op::Ne && number(key),
            Test::In(keys, _) => keys.iter().all(number),
            _ => false,
        };
        let range = |test: &Test| matches!(test, Test::Compare(Op::Gt | Op::Gte | Op::Lt | Op::Lte, _));
        match leaves.as_slice() {
            [] => false,
            [(_, test)] => exact(test),
            [(first, _), ..] => leaves.iter().all(|(position, test)| position == first && range(test) && exact(test)),
        }
    }

    /// Whether a row matches: `value_of` gives the row's value in a column, by position.
    pub(crate) fn matches<'v>(&self, value_of: impl Fn(usize) -> &'v Value) -> bool {
        evaluate(&self.root, &value_of)
    }
}

/// One filter object: its members are combined with AND (spec 9.1).
fn node(filter: &Json, columns: &[Column]) -> Result<Node> {
    let members = filter.as_object().ok_or_else(|| invalid("expected an object"))?;
    let mut items = Vec::new();
    for (key, value) in members {
        match key.as_str() {
            "and" | "or" => {
                let filters = value.as_array().ok_or_else(|| invalid(format!("'{key}' must be an array")))?;
                let nodes = filters.iter().map(|f| node(f, columns)).collect::<Result<Vec<_>>>()?;
                items.push(if key == "and" { Node::And(nodes) } else { Node::Or(nodes) });
            }
            "not" => items.push(Node::Not(Box::new(node(value, columns)?))),
            name => {
                let position = columns
                    .iter()
                    .position(|c| c.name == name)
                    .ok_or_else(|| invalid(format!("unknown column '{name}'")))?;
                conditions(position, &columns[position], value, &mut items)?;
            }
        }
    }
    Ok(one_or_all(items))
}

fn one_or_all(mut items: Vec<Node>) -> Node {
    if items.len() == 1 {
        items.remove(0)
    } else {
        Node::And(items)
    }
}

/// What a filter says of one column: an object of operators, or a value as shorthand for `eq`.
fn conditions(position: usize, column: &Column, condition: &Json, items: &mut Vec<Node>) -> Result<()> {
    match condition {
        Json::Object(operators) => {
            if operators.is_empty() {
                return Err(invalid(format!("empty condition for '{}'", column.name)));
            }
            for (operator, value) in operators {
                items.push(leaf(position, column, operator, value)?);
            }
        }
        value => items.push(leaf(position, column, "eq", value)?),
    }
    Ok(())
}

fn leaf(position: usize, column: &Column, operator: &str, value: &Json) -> Result<Node> {
    let kind = column.column_type;
    let test = match operator {
        "any" | "all" | "match" => return nested(position, column, operator, value),
        "isNull" => Test::IsNull(value.as_bool().ok_or_else(|| invalid("'isNull' needs true or false"))?),
        // { "col": null } means isNull, for every type (spec 9.1).
        "eq" | "ne" if *value == Json::Null => Test::IsNull(operator == "eq"),
        "contains" | "icontains" | "startsWith" => {
            if kind != Type::String {
                return Err(invalid(format!("'{operator}' only applies to string columns")));
            }
            let text = value.as_str().ok_or_else(|| invalid(format!("'{operator}' needs a string")))?;
            match operator {
                "contains" => Test::Contains(text.to_owned()),
                "icontains" => Test::ContainsAnyCase(crate::case_fold::fold_str(text), text.is_ascii()),
                _ => Test::StartsWith(text.to_owned()),
            }
        }
        "eq" | "ne" | "in" | "gt" | "gte" | "lt" | "lte" => {
            if matches!(kind, Type::Binary | Type::Json | Type::List | Type::Object) {
                return Err(invalid(format!("'{operator}' is not supported on {} column '{}'", kind.name(), column.name)));
            }
            if operator == "in" {
                let values = value.as_array().ok_or_else(|| invalid("'in' needs an array"))?;
                // A null in the list equals nothing.
                let keys = values
                    .iter()
                    .filter(|v| **v != Json::Null)
                    .map(|v| key(column, v))
                    .collect::<Result<Vec<_>>>()?;
                let members = Members::of(&keys);
                Test::In(keys, members)
            } else {
                if *value == Json::Null {
                    return Err(invalid(format!("'{operator}' cannot compare with null")));
                }
                let op = match operator {
                    "eq" => Op::Eq,
                    "ne" => Op::Ne,
                    "gt" => Op::Gt,
                    "gte" => Op::Gte,
                    "lt" => Op::Lt,
                    _ => Op::Lte,
                };
                Test::Compare(op, key(column, value)?)
            }
        }
        _ => return Err(invalid(format!("unknown operator '{operator}'"))),
    };
    Ok(Node::Leaf(position, test))
}

/// `any` and `all` on a list, `match` on an object (spec 9.2): the operand is a filter of the fields, or a condition
/// on the item itself for a list whose items are not objects.
fn nested(position: usize, column: &Column, operator: &str, value: &Json) -> Result<Node> {
    let (op, wanted) = match operator {
        "any" => (NestedOp::Any, Type::List),
        "all" => (NestedOp::All, Type::List),
        _ => (NestedOp::Match, Type::Object),
    };
    if column.column_type != wanted {
        return Err(invalid(format!(
            "'{operator}' only applies to {} columns, and '{}' is a {}",
            wanted.name(),
            column.name,
            column.column_type.name()
        )));
    }
    let part = if op == NestedOp::Match { Some(column) } else { column.item.as_deref() };
    let part = part.ok_or_else(|| invalid(format!("the list '{}' has no item type", column.name)))?;
    let objects = part.column_type == Type::Object;
    let inner = if objects {
        if *value == Json::Null {
            return Err(invalid(format!("'{operator}' needs a filter")));
        }
        node(value, &part.fields)?
    } else {
        let mut items = Vec::new();
        conditions(0, part, value, &mut items)?;
        one_or_all(items)
    };
    Ok(Node::Nested {
        position,
        op,
        inner: Box::new(inner),
        objects,
    })
}

/// A filter's value as the column's type (spec 9.2): `"42"` for an int column, text for a datetime and so on.
fn key(column: &Column, value: &Json) -> Result<Key> {
    let wrong = |expected: &str| invalid(format!("column '{}': expected {expected}, got {value}", column.name));
    match column.column_type {
        Type::Bool => match value {
            Json::Bool(b) => Ok(Key::Bool(*b)),
            Json::String(s) if s == "true" || s == "false" => Ok(Key::Bool(s == "true")),
            _ => Err(wrong("true or false")),
        },
        Type::Int => {
            let wrong = || wrong("a whole number of at most 64 bits");
            match value {
                Json::String(s) => {
                    let digits = s.strip_prefix('-').unwrap_or(s);
                    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(wrong());
                    }
                    s.parse().map(Key::Int).map_err(|_| wrong())
                }
                Json::Number(n) => {
                    if let Ok(v) = n.parse::<i64>() {
                        return Ok(Key::Int(v));
                    }
                    // A whole number written another way: 1e3, 5.0.
                    match value.as_f64() {
                        Some(v) if v.fract() == 0.0 && (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&v) => Ok(Key::Int(v as i64)),
                        _ => Err(wrong()),
                    }
                }
                _ => Err(wrong()),
            }
        }
        Type::Float => match value {
            Json::Number(_) => value.as_f64().map(Key::Float).ok_or_else(|| wrong("a number")),
            Json::String(s) => number_text(s.trim()).map(Key::Float).ok_or_else(|| wrong("a number")),
            _ => Err(wrong("a number")),
        },
        Type::String => match value {
            Json::String(s) => Ok(Key::Text(s.clone())),
            Json::Number(_) => value.as_f64().map(|v| Key::Text(number_as_text(v))).ok_or_else(|| wrong("text")),
            _ => Err(wrong("text")),
        },
        Type::Decimal => {
            let text = match value {
                Json::String(s) => s.clone(),
                // A number written as a decimal is taken as written; one written with an exponent, as its value.
                Json::Number(n) if decimal::is_decimal_text(n) => n.clone(),
                Json::Number(_) => value.as_f64().map(number_as_text).unwrap_or_default(),
                _ => String::new(),
            };
            if decimal::is_decimal_text(&text) {
                Ok(Key::Decimal(text))
            } else {
                Err(wrong("a decimal like '-12.50'"))
            }
        }
        Type::DateTime => {
            let ms = match value {
                Json::String(s) => parse_datetime(s).ok_or_else(|| wrong("a date and time in ISO 8601 with Z or an offset (or a date alone)"))?,
                Json::Number(_) => match value.as_f64() {
                    Some(v) if v.fract() == 0.0 && (MIN_DATE_MS as f64..=MAX_DATE_MS as f64).contains(&v) => v as i64,
                    _ => return Err(wrong("a whole number of milliseconds")),
                },
                _ => return Err(wrong("a date and time as text, or milliseconds")),
            };
            Ok(Key::DateTime(ms))
        }
        Type::Binary | Type::Json | Type::List | Type::Object => Err(wrong("a column that can be compared")),
    }
}

/// A number written in the usual way: digits, a point, an exponent. (`str::parse` also takes "inf" and "nan".)
fn number_text(text: &str) -> Option<f64> {
    let plain = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'));
    if plain {
        text.parse().ok()
    } else {
        None
    }
}

/// A number as text, the way JavaScript writes it: the shortest digits that give the same number back, with an
/// exponent only for very large and very small numbers. A filter `{ "code": 5 }` on a string column looks for "5".
fn number_as_text(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if !v.is_finite() {
        return if v.is_nan() {
            "NaN".into()
        } else if v > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if (1e-6..1e21).contains(&v.abs()) {
        return format!("{v}");
    }
    let text = format!("{v:e}");
    match text.split_once('e') {
        Some((digits, exponent)) if !exponent.starts_with('-') => format!("{digits}e+{exponent}"),
        _ => text,
    }
}

/// A date and time in ISO 8601, as milliseconds since 1970: `2015-03-14T22:00:00.000Z`, `2015-03-14T22:00+02:00`,
/// or a date alone (`2015-03-14`, `2015-03`, `2015`), which is midnight UTC. A date and time with no `Z` and no
/// offset is not accepted: what it means depends on the computer's time zone.
pub(crate) fn parse_datetime(text: &str) -> Option<i64> {
    fn number(s: &str, digits: usize) -> Option<i64> {
        (s.len() == digits && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
    }
    let (date, time) = match text.split_once('T') {
        Some((date, time)) => (date, Some(time)),
        None => (text, None),
    };
    let mut parts = date.split('-');
    let year = number(parts.next()?, 4)?;
    let month = parts.next().map_or(Some(1), |m| number(m, 2))?;
    let day = parts.next().map_or(Some(1), |d| number(d, 2))?;
    if parts.next().is_some() || !(1..=12).contains(&month) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(month - 1) as usize];
    if !(1..=days_in_month).contains(&day) {
        return None;
    }
    // Days since 1970-01-01 (the civil-from-days arithmetic, with March as the first month of the year).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468;
    let mut ms = days * 86_400_000;
    if let Some(time) = time {
        let (clock, offset_minutes) = if let Some(clock) = time.strip_suffix('Z') {
            (clock, 0)
        } else {
            let at = time.rfind(['+', '-'])?;
            let (hours, minutes) = time[at + 1..].split_once(':')?;
            let (hours, minutes) = (number(hours, 2)?, number(minutes, 2)?);
            if hours > 23 || minutes > 59 {
                return None;
            }
            (
                &time[..at],
                if time.as_bytes()[at] == b'-' {
                    -(hours * 60 + minutes)
                } else {
                    hours * 60 + minutes
                },
            )
        };
        let (clock, fraction) = match clock.split_once('.') {
            Some((clock, fraction)) => (clock, Some(fraction)),
            None => (clock, None),
        };
        let mut fields = clock.split(':');
        let hour = number(fields.next()?, 2)?;
        let minute = number(fields.next()?, 2)?;
        let second = fields.next().map_or(Some(0), |s| number(s, 2))?;
        if fields.next().is_some() || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let millis = match fraction {
            // Digits after the third are dropped: a value in a file has whole milliseconds.
            Some(f) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => format!("{f:0<3}")[..3].parse().ok()?,
            Some(_) => return None,
            None => 0,
        };
        ms += ((hour * 60 + minute - offset_minutes) * 60 + second) * 1000 + millis;
    }
    (MIN_DATE_MS..=MAX_DATE_MS).contains(&ms).then_some(ms)
}

/// How sorted indexes could narrow a filter's rows (spec 9.4, step 1).
#[derive(Debug)]
pub(crate) enum Narrow {
    /// Nothing an index can be asked: every row may match.
    Unknown,
    /// The rows this lookup gives, on the column at this position.
    Lookup(usize, Lookup),
    /// The rows whose text, in the column at this position, holds every one of these runs of three characters
    /// (`index::trigrams`, never empty): a trigram index's to answer.
    Search(usize, Vec<u64>),
    /// Rows that are in every part's answer. Any part may be left out: the rows are then narrowed less.
    Both(Vec<Narrow>),
    /// Rows that are in some part's answer: every part is needed.
    Either(Vec<Narrow>),
}

fn narrow(node: &Node) -> Narrow {
    let is_nan = |key: &Key| matches!(key, Key::Float(v) if v.is_nan());
    match node {
        Node::And(items) => {
            let mut parts = Vec::new();
            // The ranges on one column become one lookup between the tightest bounds.
            type End = Option<(Key, bool)>;
            let mut ranges: Vec<(usize, End, End)> = Vec::new();
            for item in items {
                match item {
                    Node::Leaf(position, Test::Compare(op @ (Op::Gt | Op::Gte | Op::Lt | Op::Lte), key)) if !is_nan(key) => {
                        let k = ranges.iter().position(|(p, ..)| p == position).unwrap_or_else(|| {
                            ranges.push((*position, None, None));
                            ranges.len() - 1
                        });
                        let (_, low, high) = &mut ranges[k];
                        let inclusive = matches!(op, Op::Gte | Op::Lte);
                        if matches!(op, Op::Gt | Op::Gte) {
                            let tighter = low.as_ref().is_none_or(|(held, held_inclusive)| match compare(key, held) {
                                Some(Ordering::Greater) => true,
                                Some(Ordering::Equal) => *held_inclusive && !inclusive,
                                _ => false,
                            });
                            if tighter {
                                *low = Some((key.clone(), inclusive));
                            }
                        } else {
                            let tighter = high.as_ref().is_none_or(|(held, held_inclusive)| match compare(key, held) {
                                Some(Ordering::Less) => true,
                                Some(Ordering::Equal) => *held_inclusive && !inclusive,
                                _ => false,
                            });
                            if tighter {
                                *high = Some((key.clone(), inclusive));
                            }
                        }
                    }
                    item => match narrow(item) {
                        Narrow::Unknown => {}
                        part => parts.push(part),
                    },
                }
            }
            parts.extend(
                ranges
                    .into_iter()
                    .map(|(position, low, high)| Narrow::Lookup(position, Lookup::Range { low, high })),
            );
            if parts.is_empty() {
                Narrow::Unknown
            } else {
                Narrow::Both(parts)
            }
        }
        Node::Or(items) => {
            let parts: Vec<Narrow> = items.iter().map(narrow).collect();
            if parts.iter().any(|part| matches!(part, Narrow::Unknown)) {
                Narrow::Unknown // a branch no index narrows: every row may match
            } else {
                Narrow::Either(parts)
            }
        }
        Node::Not(_) | Node::Nested { .. } => Narrow::Unknown,
        Node::Leaf(position, test) => {
            let lookup = match test {
                Test::IsNull(true) => Lookup::Nulls,
                Test::Compare(Op::Ne, _) | Test::IsNull(false) => return Narrow::Unknown,
                Test::Compare(_, key) if is_nan(key) => Lookup::Nothing,
                Test::Compare(Op::Eq, key) => Lookup::Eq(key.clone()),
                Test::Compare(Op::Gt | Op::Gte, key) => Lookup::Range {
                    low: Some((key.clone(), !matches!(test, Test::Compare(Op::Gt, _)))),
                    high: None,
                },
                Test::Compare(_, key) => Lookup::Range {
                    low: None,
                    high: Some((key.clone(), !matches!(test, Test::Compare(Op::Lt, _)))),
                },
                Test::In(keys, _) => {
                    let mut values: Vec<Key> = keys.iter().filter(|key| !is_nan(key)).cloned().collect();
                    values.sort_by(|a, b| compare(a, b).unwrap_or(Ordering::Equal));
                    Lookup::In(values)
                }
                Test::StartsWith(text) => Lookup::Prefix(text.clone()),
                // A search inside text is a trigram index's to answer (spec 8.2): not for text of fewer than three
                // characters, and not without regard to case when the text has characters outside ASCII, which
                // the index does not fold.
                Test::Contains(text) | Test::ContainsAnyCase(text, true) => {
                    let grams = trigrams(text);
                    return if grams.is_empty() {
                        Narrow::Unknown
                    } else {
                        Narrow::Search(*position, grams)
                    };
                }
                Test::ContainsAnyCase(_, false) => return Narrow::Unknown,
            };
            Narrow::Lookup(*position, lookup)
        }
    }
}

/// A column's statistics in one chunk (spec 6.4).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds<'b> {
    /// How many of the chunk's cells are null.
    pub nulls: u64,
    /// The bounds of the cells that are not null; `None` when the file gives none. A text's lower bound may be the
    /// start of the lowest text only, which is still a lower bound.
    pub min: Option<&'b Key>,
    pub max: Option<&'b Key>,
    /// Whether every cell that is not null lies within the bounds: not so for a float column, whose statistics leave
    /// out the values that are not numbers (NaN).
    pub complete: bool,
}

/// A bound of a column's statistics, from its key-form bytes (spec 6.5). `None` for no bound, and for a type that
/// has no order.
pub(crate) fn bound(column_type: Type, bytes: &[u8]) -> Result<Option<Key>> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let mut r = ByteReader::new(bytes);
    Ok(Some(match column_type {
        Type::Bool => Key::Bool(r.byte()? != 0),
        Type::Int => Key::Int(r.var_int()?),
        Type::DateTime => Key::DateTime(r.var_int()?),
        Type::Float => Key::Float(r.f64()?),
        Type::Decimal => Key::Decimal(decimal::read_decimal(&mut r)?),
        Type::String => Key::Text(
            std::str::from_utf8(bytes)
                .map_err(|_| Error::Format("Statistics hold text that is not UTF-8".into()))?
                .to_string(),
        ),
        Type::Binary | Type::Json | Type::List | Type::Object => return Ok(None),
    }))
}

/// The order of two values of one type (spec 5.2): `None` for values with no order between them (a NaN), and for
/// values of different types.
pub(crate) fn compare(a: &Key, b: &Key) -> Option<Ordering> {
    match (a, b) {
        (Key::Bool(a), Key::Bool(b)) => Some(a.cmp(b)),
        (Key::Int(a), Key::Int(b)) | (Key::DateTime(a), Key::DateTime(b)) => Some(a.cmp(b)),
        (Key::Float(a), Key::Float(b)) => a.partial_cmp(b),
        (Key::Text(a), Key::Text(b)) => Some(if a == b { Ordering::Equal } else { a.encode_utf16().cmp(b.encode_utf16()) }),
        (Key::Decimal(a), Key::Decimal(b)) => Some(decimal::compare_text(a, b)),
        _ => None,
    }
}

/// Whether statistics leave it possible that `value` is at or above the lower bound and at or below the upper one.
fn may_hold(value: &Key, bounds: &Bounds) -> bool {
    bounds.min.is_none_or(|min| compare(value, min) != Some(Ordering::Less)) && bounds.max.is_none_or(|max| compare(value, max) != Some(Ordering::Greater))
}

fn may_match<'b>(node: &Node, rows: u64, bounds_of: &dyn Fn(usize) -> Option<Bounds<'b>>) -> bool {
    match node {
        Node::And(items) => items.iter().all(|item| may_match(item, rows, bounds_of)),
        Node::Or(items) => items.iter().any(|item| may_match(item, rows, bounds_of)),
        // Statistics cannot prove that every row matches a condition's opposite this way; `must_match` asks that.
        Node::Not(_) => true,
        // A list or object that is null matches no `any`, `all` or `match`.
        Node::Nested { position, .. } => bounds_of(*position).is_none_or(|bounds| bounds.nulls < rows),
        Node::Leaf(position, test) => {
            let Some(bounds) = bounds_of(*position) else { return true };
            if let Test::IsNull(wanted) = test {
                return if *wanted { bounds.nulls > 0 } else { bounds.nulls < rows };
            }
            if bounds.nulls >= rows {
                return false; // every cell is null, and a null matches no other operator
            }
            // A comparison that has no answer (a NaN) proves nothing: the chunk is read.
            match test {
                Test::Compare(Op::Eq, key) => may_hold(key, &bounds),
                Test::In(keys, members) => members.may_hold(&bounds).unwrap_or_else(|| keys.iter().any(|key| may_hold(key, &bounds))),
                Test::Compare(Op::Gt, key) => bounds
                    .max
                    .is_none_or(|max| !matches!(compare(max, key), Some(Ordering::Less | Ordering::Equal))),
                Test::Compare(Op::Gte, key) => bounds.max.is_none_or(|max| compare(max, key) != Some(Ordering::Less)),
                Test::Compare(Op::Lt, key) => bounds
                    .min
                    .is_none_or(|min| !matches!(compare(min, key), Some(Ordering::Greater | Ordering::Equal))),
                Test::Compare(Op::Lte, key) => bounds.min.is_none_or(|min| compare(min, key) != Some(Ordering::Greater)),
                // Not equal, and the searches in text: bounds do not show that no cell matches.
                _ => true,
            }
        }
    }
}

fn must_match<'b>(node: &Node, rows: u64, bounds_of: &dyn Fn(usize) -> Option<Bounds<'b>>) -> bool {
    match node {
        Node::And(items) => items.iter().all(|item| must_match(item, rows, bounds_of)),
        Node::Or(items) => items.iter().any(|item| must_match(item, rows, bounds_of)),
        Node::Not(item) => !may_match(item, rows, bounds_of),
        // Statistics bound values, not whether every list has an item that matches.
        Node::Nested { .. } => false,
        Node::Leaf(position, test) => {
            let Some(bounds) = bounds_of(*position).filter(|bounds| bounds.complete) else {
                return false;
            };
            if let Test::IsNull(wanted) = test {
                return if *wanted { bounds.nulls == rows } else { bounds.nulls == 0 };
            }
            let (Some(min), Some(max)) = (bounds.min, bounds.max) else { return false };
            if bounds.nulls != 0 {
                return false;
            }
            let (less, equal, greater) = (Some(Ordering::Less), Some(Ordering::Equal), Some(Ordering::Greater));
            match test {
                Test::Compare(Op::Eq, key) => compare(min, key) == equal && compare(max, key) == equal,
                Test::Compare(Op::Ne, key) => compare(max, key) == less || compare(min, key) == greater,
                Test::In(keys, _) => compare(min, max) == equal && keys.iter().any(|key| compare(min, key) == equal),
                Test::Compare(Op::Gt, key) => compare(min, key) == greater,
                Test::Compare(Op::Gte, key) => matches!(compare(min, key), Some(Ordering::Greater | Ordering::Equal)),
                Test::Compare(Op::Lt, key) => compare(max, key) == less,
                Test::Compare(Op::Lte, key) => matches!(compare(max, key), Some(Ordering::Less | Ordering::Equal)),
                _ => false, // the searches in text: statistics cannot prove a match
            }
        }
    }
}

fn evaluate<'v>(node: &Node, value_of: &dyn Fn(usize) -> &'v Value) -> bool {
    match node {
        Node::And(items) => items.iter().all(|item| evaluate(item, value_of)),
        Node::Or(items) => items.iter().any(|item| evaluate(item, value_of)),
        Node::Not(item) => !evaluate(item, value_of),
        Node::Leaf(position, test) => holds(test, value_of(*position)),
        Node::Nested { position, op, inner, objects } => evaluate_nested(*op, inner, *objects, value_of(*position)),
    }
}

/// A list's or object's condition (spec 9.2). A null list or object matches nothing; an empty list fails `any` and
/// passes `all`; an item that is a null object matches no filter of its fields.
fn evaluate_nested(op: NestedOp, inner: &Node, objects: bool, value: &Value) -> bool {
    let part_matches = |part: &Value| match part {
        Value::Object(fields) if objects => evaluate(inner, &|position| fields.get(position).unwrap_or(&NULL)),
        _ if objects => false,
        item => evaluate(inner, &|_| item),
    };
    match (op, value) {
        (NestedOp::Match, object @ Value::Object(_)) => part_matches(object),
        (NestedOp::Any, Value::List(items)) => items.iter().any(part_matches),
        (NestedOp::All, Value::List(items)) => items.iter().all(part_matches),
        _ => false,
    }
}

fn holds(test: &Test, value: &Value) -> bool {
    if let Test::IsNull(wanted) = test {
        return (*value == Value::Null) == *wanted;
    }
    // As in SQL, a null cell matches no other operator (spec 9.3).
    match (test, value) {
        (_, Value::Null) => false,
        (Test::Compare(op, key), value) => match (op, order(value, key)) {
            (_, None) => false, // a value of another type: the decoder never gives one
            (Op::Eq, Some(order)) => order == Some(Ordering::Equal),
            // Not equal, and so true of a NaN, which equals nothing.
            (Op::Ne, Some(order)) => order != Some(Ordering::Equal),
            (Op::Gt, Some(order)) => order == Some(Ordering::Greater),
            (Op::Gte, Some(order)) => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
            (Op::Lt, Some(order)) => order == Some(Ordering::Less),
            (Op::Lte, Some(order)) => matches!(order, Some(Ordering::Less | Ordering::Equal)),
        },
        // A long list is in order: the value is looked for by halving, not compared with each. A cell with no order (a
        // NaN) is in no list.
        (Test::In(_, Members { sorted: Some(sorted) }), value) => {
            let mut ordered = true;
            let found = sorted.binary_search_by(|key| match order(value, key) {
                Some(Some(found)) => found.reverse(),
                _ => {
                    ordered = false;
                    Ordering::Equal
                }
            });
            ordered && found.is_ok()
        }
        (Test::In(keys, _), value) => keys.iter().any(|key| order(value, key) == Some(Some(Ordering::Equal))),
        (Test::Contains(text), Value::String(s)) => s.contains(text.as_str()),
        (Test::ContainsAnyCase(folded, _), Value::String(s)) => crate::case_fold::fold_str(s).contains(folded.as_str()),
        (Test::StartsWith(text), Value::String(s)) => s.starts_with(text.as_str()),
        _ => false,
    }
}

/// The order of a cell and a filter's value (spec 5.2): `None` when they are not of one type, `Some(None)` for values
/// with no order between them (a NaN).
fn order(value: &Value, key: &Key) -> Option<Option<Ordering>> {
    Some(match (value, key) {
        (Value::Bool(a), Key::Bool(b)) => Some(a.cmp(b)),
        (Value::Int(a), Key::Int(b)) => Some(a.cmp(b)),
        (Value::Float(a), Key::Float(b)) => a.partial_cmp(b),
        // Text is ordered by its UTF-16 code units, as the other libraries order it.
        (Value::String(a), Key::Text(b)) => Some(if a == b { Ordering::Equal } else { a.encode_utf16().cmp(b.encode_utf16()) }),
        (Value::Decimal(a), Key::Decimal(b)) => Some(decimal::compare_text(a, b)),
        (Value::DateTime(a), Key::DateTime(b)) => Some(a.cmp(b)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn list(name: &str, item: Column) -> Column {
        Column {
            item: Some(Box::new(item)),
            ..column(name, Type::List)
        }
    }

    fn object(name: &str, fields: Vec<Column>) -> Column {
        Column {
            fields,
            ..column(name, Type::Object)
        }
    }

    /// Whether one row matches a filter.
    fn matches(columns: &[Column], row: &[Value], filter: &str) -> bool {
        Filter::compile(&Json::parse(filter).unwrap(), columns)
            .unwrap_or_else(|e| panic!("{filter}: {e}"))
            .matches(|position| &row[position])
    }

    fn refused(columns: &[Column], filter: &str) -> bool {
        matches!(Filter::compile(&Json::parse(filter).unwrap(), columns), Err(Error::Validation(_)))
    }

    #[test]
    fn dates_and_times() {
        assert_eq!(parse_datetime("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_datetime("2015-03-14T22:00:00.000Z"), Some(1_426_370_400_000));
        assert_eq!(parse_datetime("2015-03-15T00:00+02:00"), Some(1_426_370_400_000));
        assert_eq!(parse_datetime("2015-03-14T17:00:00-05:00"), Some(1_426_370_400_000));
        assert_eq!(parse_datetime("2015-03-14"), Some(1_426_291_200_000));
        assert_eq!(parse_datetime("2015-03"), Some(1_425_168_000_000));
        assert_eq!(parse_datetime("2015"), Some(1_420_070_400_000));
        assert_eq!(parse_datetime("1969-12-31T23:59:59.999Z"), Some(-1));
        assert_eq!(parse_datetime("2024-02-29T12:30:15.5Z"), Some(1_709_209_815_500));
        assert_eq!(parse_datetime("2024-02-29T12:30:15.123456Z"), Some(1_709_209_815_123));
        assert_eq!(parse_datetime("0001-01-01T00:00:00Z"), Some(-62_135_596_800_000));
        for wrong in [
            "",
            "yesterday",
            "2015-3-14",
            "2015-13-01",
            "2015-02-29",
            "2015-03-14T22:00:00",
            "2015-03-14 22:00:00Z",
            "2015-03-14T25:00Z",
            "2015-03-14T22:00:00.Z",
            "2015-03-14T22:00+2",
            "15-03-14",
        ] {
            assert_eq!(parse_datetime(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn numbers_as_text() {
        for (v, text) in [
            (5.0, "5"),
            (-0.0, "0"),
            (1.5, "1.5"),
            (0.1, "0.1"),
            (1e21, "1e+21"),
            (1.5e-7, "1.5e-7"),
            (123456789012345680000.0, "123456789012345680000"),
            (0.000001, "0.000001"),
            (-2.5e22, "-2.5e+22"),
        ] {
            assert_eq!(number_as_text(v), text);
        }
    }

    #[test]
    fn values_are_converted_to_the_columns_type() {
        let columns = [
            column("n", Type::Int),
            column("f", Type::Float),
            column("d", Type::Decimal),
            column("t", Type::DateTime),
            column("s", Type::String),
            column("b", Type::Bool),
        ];
        let row = [
            Value::Int(42),
            Value::Float(2.5),
            Value::Decimal("12.50".into()),
            Value::DateTime(1_426_370_400_000),
            Value::String("5".into()),
            Value::Bool(true),
        ];
        for filter in [
            r#"{"n":"42"}"#,
            r#"{"n":42.0}"#,
            r#"{"n":4.2e1}"#,
            r#"{"n":{"in":[1,"42"]}}"#,
            r#"{"f":"2.5"}"#,
            r#"{"f":{"gt":2}}"#,
            r#"{"d":12.5}"#,
            r#"{"d":"12.500"}"#,
            r#"{"d":{"gt":"12.49","lt":13}}"#,
            r#"{"d":{"in":["1","012.5"]}}"#,
            r#"{"t":"2015-03-14T22:00:00.000Z"}"#,
            r#"{"t":1426370400000}"#,
            r#"{"t":{"gte":"2015-03-14","lt":"2015-03-15"}}"#,
            r#"{"s":5}"#,
            r#"{"b":"true"}"#,
            r#"{"b":{"gt":false}}"#,
            r#"{"n":{"ne":41},"f":{"ne":null}}"#,
            r#"{}"#,
        ] {
            assert!(matches(&columns, &row, filter), "{filter}");
        }
        for filter in [
            r#"{"n":"43"}"#,
            r#"{"d":"12.51"}"#,
            r#"{"n":{"in":[]}}"#,
            r#"{"n":{"in":[null]}}"#,
            r#"{"s":{"gt":"5"}}"#,
            r#"{"b":false}"#,
            r#"{"f":null}"#,
        ] {
            assert!(!matches(&columns, &row, filter), "{filter}");
        }
        for filter in [
            r#"{"n":"4 2"}"#,
            r#"{"n":4.5}"#,
            r#"{"n":true}"#,
            r#"{"n":"9223372036854775808"}"#,
            r#"{"n":{"gt":null}}"#,
            r#"{"f":"fast"}"#,
            r#"{"f":true}"#,
            r#"{"d":"1e3"}"#,
            r#"{"d":"12,5"}"#,
            r#"{"t":"soon"}"#,
            r#"{"t":"2015-03-14T22:00:00"}"#,
            r#"{"t":1.5}"#,
            r#"{"s":true}"#,
            r#"{"b":1}"#,
            r#"{"n":{}}"#,
            r#"{"n":{"isNull":1}}"#,
            r#"{"s":{"contains":1}}"#,
            r#"{"n":{"startsWith":"4"}}"#,
            r#"{"and":{"n":1}}"#,
            r#"{"or":"n"}"#,
            r#"{"not":[]}"#,
            r#"{"n":{"in":5}}"#,
            r#"{"n":{"any":1}}"#,
            r#"{"x":1}"#,
            r#"[]"#,
        ] {
            assert!(refused(&columns, filter), "{filter}");
        }
    }

    #[test]
    fn nulls_match_only_is_null() {
        let columns = [column("n", Type::Int), column("s", Type::String), column("j", Type::Json)];
        let row = [Value::Null, Value::Null, Value::Null];
        for filter in [
            r#"{"n":null}"#,
            r#"{"n":{"isNull":true}}"#,
            r#"{"j":null}"#,
            r#"{"j":{"eq":null}}"#,
            r#"{"not":{"n":1}}"#,
            r#"{"not":{"n":{"ne":1}}}"#,
        ] {
            assert!(matches(&columns, &row, filter), "{filter}");
        }
        for filter in [
            r#"{"n":{"ne":1}}"#,
            r#"{"n":{"lt":1}}"#,
            r#"{"n":{"in":[1]}}"#,
            r#"{"s":{"contains":""}}"#,
            r#"{"s":{"startsWith":""}}"#,
            r#"{"j":{"ne":null}}"#,
            r#"{"n":{"isNull":false}}"#,
        ] {
            assert!(!matches(&columns, &row, filter), "{filter}");
        }
        assert!(refused(&columns, r#"{"j":1}"#));
    }

    /// A long `in` list matches what a short one does, for each type: exact for int, datetime and text (and text by
    /// its characters, not its normal form), by value for decimal and float.
    #[test]
    fn a_long_in_list_matches_as_a_short_one_does() {
        let list = |first: &str, many: bool| {
            let mut items = vec![first.to_owned()];
            if many {
                items.extend((0..40).map(|n| format!("\"2000-01-01T00:00:{n:02}Z\"")));
            }
            format!("[{}]", items.join(","))
        };
        let numbers = |first: &str, many: bool| {
            let mut items = vec![first.to_owned()];
            if many {
                items.extend((1000..1040).map(|n| n.to_string()));
            }
            format!("[{}]", items.join(","))
        };
        let cases: [(Type, Value, &str, &str, bool); 13] = [
            (Type::Int, Value::Int(7), "7", "8", false),
            (
                Type::Int,
                Value::Int(-9_007_199_254_740_993),
                "\"-9007199254740993\"",
                "\"-9007199254740992\"",
                false,
            ),
            (
                Type::DateTime,
                Value::DateTime(86_400_000),
                "\"1970-01-02T00:00:00Z\"",
                "\"1970-01-02T00:00:00.001Z\"",
                true,
            ),
            (Type::String, Value::String("Zoë".into()), "\"Zoë\"", "\"Zoe\\u0308\"", true),
            (Type::String, Value::String(String::new()), "\"\"", "\" \"", true),
            (Type::String, Value::String("7".into()), "\"7\"", "\"07\"", true),
            (Type::Decimal, Value::Decimal("1.50".into()), "\"1.5\"", "\"1.51\"", false),
            (Type::Decimal, Value::Decimal("0".into()), "\"-0.00\"", "\"0.01\"", false),
            (Type::Float, Value::Float(-0.0), "0", "1e-300", false),
            (Type::Float, Value::Float(2.5), "2.5", "2.4", false),
            (Type::Float, Value::Float(f64::NAN), "1", "2", false),
            (Type::Bool, Value::Bool(true), "true", "false", false),
            (Type::Bool, Value::Bool(false), "false", "true", false),
        ];
        for (column_type, value, hit, miss, text) in cases {
            let columns = [column("c", column_type)];
            let row = [value.clone()];
            let wanted = !matches!(value, Value::Float(f) if f.is_nan());
            for many in [false, true] {
                let make = |first: &str| {
                    if text {
                        list(first, many)
                    } else if column_type == Type::Bool {
                        format!("[{first}]")
                    } else {
                        numbers(first, many)
                    }
                };
                let filter = |first: &str| format!(r#"{{"c":{{"in":{}}}}}"#, make(first));
                assert_eq!(matches(&columns, &row, &filter(hit)), wanted, "{column_type:?} {value:?} in {}", filter(hit));
                assert!(!matches(&columns, &row, &filter(miss)), "{column_type:?} {value:?} not in {}", filter(miss));
                assert!(!matches(&columns, &[Value::Null], &filter(hit)), "a null cell is in no list");
            }
        }
    }

    /// A long `in` list holds a cell exactly when comparing the cell with each of its values would say so.
    #[test]
    fn a_long_in_list_holds_the_cells_its_values_would() {
        let text = |s: &str| Value::String(s.into());
        let decimal = |s: &str| Value::Decimal(s.into());
        let key_of = |value: &Value| match value {
            Value::Bool(v) => Key::Bool(*v),
            Value::Int(v) => Key::Int(*v),
            Value::Float(v) => Key::Float(*v),
            Value::String(v) => Key::Text(v.clone()),
            Value::Decimal(v) => Key::Decimal(v.clone()),
            Value::DateTime(v) => Key::DateTime(*v),
            other => panic!("{other:?}"),
        };
        // Each list, and cells that are not in it: between its values, beyond them, and equal to one in another form.
        let lists: Vec<(Vec<Value>, Vec<Value>)> = vec![
            (
                (0..40).map(|n| Value::Int((n * 37) % 41 * 3)).collect(),
                [-1, 1, 2, 121, 500, i64::MIN, i64::MAX].map(Value::Int).to_vec(),
            ),
            (
                (0..40).rev().map(|n| Value::DateTime(n * 1000 - 7000)).collect(),
                [-7001, 1, 99_999].map(Value::DateTime).to_vec(),
            ),
            // Ordered by UTF-16 code units: U+FFFF sorts after U+1F44B.
            (
                (0..36).map(|n| text(&format!("k{n}"))).chain(["", "\u{ffff}", "👋", "Zoë"].map(text)).collect(),
                ["k", "k10a", "\u{fffe}", "zz", "K1", "👋👋"].map(text).to_vec(),
            ),
            (
                (0..36)
                    .map(|n| decimal(&format!("{n}.50")))
                    .chain(["-0.00", "1.5", "100", "-3"].map(decimal))
                    .collect(),
                ["0", "0.0", "1.50", "1.500001", "-5", "1000", "100.000", "-3.0"].map(decimal).to_vec(),
            ),
            (
                (0..36)
                    .map(|n| Value::Float(f64::from(n) / 4.0))
                    .chain([Value::Float(-1e300), Value::Float(1e300)])
                    .collect(),
                [0.1, -0.0, -1.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 8.75, 9.0]
                    .map(Value::Float)
                    .to_vec(),
            ),
            ((0..20).map(|n| Value::Bool(n % 2 == 0)).collect(), vec![Value::Bool(true), Value::Bool(false)]),
            ((0..20).map(|_| Value::Bool(true)).collect(), vec![Value::Bool(true), Value::Bool(false)]),
        ];
        let mut found = 0;
        for (list, others) in &lists {
            let keys: Vec<Key> = list.iter().map(key_of).collect();
            let test = Test::In(keys.clone(), Members::of(&keys));
            assert!(
                matches!(&test, Test::In(_, Members { sorted: Some(_) })),
                "the list is long enough to be kept in order"
            );
            for cell in list.iter().chain(others).chain(&[Value::Null, Value::Binary(vec![1])]) {
                let each = keys.iter().any(|key| order(cell, key) == Some(Some(Ordering::Equal)));
                assert_eq!(holds(&test, cell), each, "{cell:?} in a list with {:?}", list[0]);
                found += usize::from(each);
            }
        }
        // Every value of each list (238), and of the others: the decimals 0, 0.0, 1.50, 100.000 and -3.0, the floats
        // -0.0 and 8.75, and true and false.
        assert_eq!(found, 238 + 5 + 2 + 3);
    }

    /// A long `in` list passes over a chunk exactly when comparing each of its values with the chunk's bounds would.
    #[test]
    fn a_long_in_list_skips_the_chunks_its_values_would() {
        let text = |s: &str| Key::Text(s.into());
        let decimal = |s: &str| Key::Decimal(s.into());
        let lists: Vec<Vec<Key>> = vec![
            (0..40).map(|n| Key::Int(n * 3)).collect(),
            (0..40).rev().map(|n| Key::DateTime(n * 1000 - 7000)).collect(),
            // Ordered by UTF-16 code units, as the other libraries order text: U+FFFF sorts after U+1F44B.
            (0..36).map(|n| text(&format!("k{n}"))).chain(["", "\u{ffff}", "👋", "Zoë"].map(text)).collect(),
            (0..36)
                .map(|n| decimal(&format!("{n}.50")))
                .chain(["-0.00", "1.5", "100", "-3"].map(decimal))
                .collect(),
            (0..36)
                .map(|n| Key::Float(f64::from(n) / 4.0))
                .chain([Key::Float(-0.0), Key::Float(1e300)])
                .collect(),
        ];
        let bounds_of = |list: &[Key]| -> Vec<(Option<Key>, Option<Key>)> {
            let mut points: Vec<Option<Key>> = list.iter().cloned().map(Some).collect();
            points.push(None);
            points.extend(
                match &list[0] {
                    Key::Int(_) => vec![Key::Int(-1), Key::Int(1), Key::Int(200)],
                    Key::DateTime(_) => vec![Key::DateTime(-8000), Key::DateTime(1), Key::DateTime(99_999)],
                    Key::Text(_) => vec![text("k"), text("k10a"), text("\u{fffe}"), text("zz")],
                    Key::Decimal(_) => vec![decimal("0"), decimal("1.500001"), decimal("-5"), decimal("1000")],
                    _ => vec![Key::Float(0.0), Key::Float(0.1), Key::Float(-1.0), Key::Float(f64::INFINITY)],
                }
                .into_iter()
                .map(Some),
            );
            let mut pairs = Vec::new();
            for min in &points {
                for max in &points {
                    pairs.push((min.clone(), max.clone()));
                }
            }
            pairs
        };
        for list in &lists {
            let members = Members::of(list);
            for (min, max) in bounds_of(list) {
                let bounds = Bounds {
                    nulls: 0,
                    min: min.as_ref(),
                    max: max.as_ref(),
                    complete: true,
                };
                let each = list.iter().any(|key| may_hold(key, &bounds));
                assert_eq!(members.may_hold(&bounds), Some(each), "{:?} between {min:?} and {max:?}", list[0]);
            }
        }
        // A list with a NaN is not kept in order: its values are compared.
        let nan: Vec<Key> = (0..20).map(|n| Key::Float(f64::from(n))).chain([Key::Float(f64::NAN)]).collect();
        assert!(Members::of(&nan).sorted.is_none());
        assert!(Members::of(&nan[..3]).sorted.is_none(), "a short list is compared");
    }

    #[test]
    fn a_nan_equals_nothing() {
        let columns = [column("f", Type::Float)];
        let row = [Value::Float(f64::NAN)];
        assert!(!matches(&columns, &row, r#"{"f":1}"#));
        assert!(matches(&columns, &row, r#"{"f":{"ne":1}}"#));
        assert!(!matches(&columns, &row, r#"{"f":{"gt":1}}"#) && !matches(&columns, &row, r#"{"f":{"lte":1}}"#));
        assert!(matches(&columns, &[Value::Float(-0.0)], r#"{"f":0}"#));
    }

    #[test]
    fn text() {
        let columns = [column("s", Type::String)];
        let row = [Value::String("Zoë Ndlovu 👋".into())];
        for filter in [
            r#"{"s":{"contains":"ë N"}}"#,
            r#"{"s":{"icontains":"ZOË nd"}}"#,
            r#"{"s":{"startsWith":"Zo"}}"#,
            r#"{"s":{"contains":""}}"#,
            r#"{"s":{"contains":"👋"}}"#,
            r#"{"s":{"gt":"Zoe"}}"#,
            r#"{"s":{"lt":"a"}}"#,
        ] {
            assert!(matches(&columns, &row, filter), "{filter}");
        }
        assert!(!matches(&columns, &row, r#"{"s":{"contains":"zoë"}}"#));
        assert!(!matches(&columns, &row, r#"{"s":{"startsWith":"oë"}}"#));
        // UTF-16 order: a character outside the first plane (two code units, from D800) sorts before U+FF5E.
        assert!(matches(&columns, &[Value::String("👋".into())], r#"{"s":{"lt":"～"}}"#));
    }

    #[test]
    fn icontains_uses_simple_case_folding() {
        // The table is made with the nocase table, so both fold at one Unicode version.
        assert_eq!(crate::case_fold::VERSION, crate::unicode_tables::VERSION);
        // Simple folding maps one code point to one: İ (no C/S fold) keeps itself, ẞ -> ß, K (Kelvin) -> k,
        // Σ/ς/σ all fold to σ, fullwidth Ａ -> ａ (not ASCII a), and accents are kept (é stays é).
        assert_eq!(crate::case_fold::fold_str("İ ẞ \u{212A} Σς σ Ａ café"), "İ ß k σσ σ ａ café");

        let columns = [column("s", Type::String)];
        let matches_s = |value: &str, filter: &str| matches(&columns, &[Value::String(value.into())], filter);
        // Greek sigma: every form matches every form.
        for value in ["Σίσυφος", "σίσυφος", "ΟΔΥΣΣΕΥΣ"] {
            for needle in ["σ", "Σ", "ς"] {
                assert!(matches_s(value, &format!(r#"{{"s":{{"icontains":"{needle}"}}}}"#)), "{value} / {needle}");
            }
        }
        // Capital sharp s folds to ß, and the two match each other.
        assert!(matches_s("STRAẞE", r#"{"s":{"icontains":"ß"}}"#));
        assert!(matches_s("straße", r#"{"s":{"icontains":"ẞ"}}"#));
        // İ has no simple fold, so it is not the ASCII i; it matches only itself.
        assert!(!matches_s("İstanbul", r#"{"s":{"icontains":"i"}}"#));
        assert!(matches_s("İstanbul", r#"{"s":{"icontains":"İ"}}"#));
        // The Kelvin sign folds to k.
        assert!(matches_s("1 \u{212A}", r#"{"s":{"icontains":"k"}}"#));
        // A fullwidth capital folds to the fullwidth small letter, not to ASCII.
        assert!(!matches_s("Ａ", r#"{"s":{"icontains":"a"}}"#));
        assert!(matches_s("Ａ", r#"{"s":{"icontains":"ａ"}}"#));
        // A case fold only: accents are kept, so café does not match cafe.
        assert!(!matches_s("café", r#"{"s":{"icontains":"cafe"}}"#));
        assert!(matches_s("café", r#"{"s":{"icontains":"CAFÉ"}}"#));
    }

    #[test]
    fn lists_and_objects() {
        let line = object("", vec![column("sku", Type::String), column("qty", Type::Int)]);
        let columns = [
            list("lines", line),
            list("tags", column("", Type::String)),
            object("head", vec![column("city", Type::String), object("at", vec![column("lat", Type::Float)])]),
            list("grid", list("", column("", Type::Int))),
        ];
        let lines = Value::List(vec![
            Value::Object(vec![Value::String("A".into()), Value::Int(2)]),
            Value::Object(vec![Value::String("B".into()), Value::Int(9)]),
            Value::Null,
        ]);
        let tags = Value::List(vec![Value::String("vip".into()), Value::Null]);
        let head = Value::Object(vec![Value::String("Durban".into()), Value::Object(vec![Value::Float(-29.8)])]);
        let grid = Value::List(vec![Value::List(vec![Value::Int(1), Value::Int(2)]), Value::List(Vec::new())]);
        let row = [lines, tags, head, grid];
        for filter in [
            r#"{"lines":{"any":{"sku":"B","qty":{"gt":5}}}}"#,
            r#"{"tags":{"any":"vip"}}"#,
            r#"{"tags":{"any":null}}"#,
            r#"{"tags":{"any":{"startsWith":"v"}}}"#,
            r#"{"head":{"match":{"city":"Durban","at":{"match":{"lat":{"lt":0}}}}}}"#,
            r#"{"grid":{"any":{"any":{"gte":2}}}}"#,
            r#"{"grid":{"any":{"all":{"gte":100}}}}"#,
            r#"{"grid":{"all":{"all":{"lt":3}}}}"#,
            r#"{"lines":{"any":{"or":[{"sku":"Z"},{"qty":2}]}}}"#,
            r#"{"lines":{"any":{}}}"#,
            r#"{"lines":{"isNull":false}}"#,
        ] {
            assert!(matches(&columns, &row, filter), "{filter}");
        }
        for filter in [
            // The conditions of one filter are about the same item.
            r#"{"lines":{"any":{"sku":"A","qty":{"gt":5}}}}"#,
            // An item that is a null object matches no filter of its fields, so not every item does.
            r#"{"lines":{"all":{}}}"#,
            r#"{"tags":{"all":"vip"}}"#,
            r#"{"head":{"match":{"city":"Durban","at":{"match":{"lat":{"gt":0}}}}}}"#,
            r#"{"grid":{"all":{"any":{"gte":1}}}}"#,
        ] {
            assert!(!matches(&columns, &row, filter), "{filter}");
        }
        let nulls = [Value::Null, Value::List(Vec::new()), Value::Null, Value::Null];
        assert!(!matches(&columns, &nulls, r#"{"lines":{"all":{}}}"#) && !matches(&columns, &nulls, r#"{"head":{"match":{}}}"#));
        assert!(matches(&columns, &nulls, r#"{"tags":{"all":"x"}}"#) && !matches(&columns, &nulls, r#"{"tags":{"any":"x"}}"#));
        assert!(matches(&columns, &nulls, r#"{"head":null,"not":{"lines":{"any":{}}}}"#));
        for filter in [
            r#"{"lines":{"match":{}}}"#,
            r#"{"head":{"any":{}}}"#,
            r#"{"lines":{"any":null}}"#,
            r#"{"lines":{"any":{"nobody":1}}}"#,
            r#"{"lines":{"any":"A"}}"#,
            r#"{"grid":{"any":5}}"#,
            r#"{"lines":1}"#,
        ] {
            assert!(refused(&columns, filter), "{filter}");
        }
    }
}
