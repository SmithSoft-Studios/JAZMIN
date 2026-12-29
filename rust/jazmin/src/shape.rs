//! Export shapes (spec 10.4): a template that turns a table's rows into nested JSON. A shape is checked against
//! the columns a key sees before any row is read, and then run. A reader also uses the check to list the saved
//! shapes its key can use (spec 6.8). A link to another table (`$from`) reads that table once, with the same key.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Write;
use std::rc::Rc;

use crate::decimal;
use crate::error::{Error, Result};
use crate::export::{js_number, json_string, json_text, value_json, value_xml, xml_attribute, xml_escape};
use crate::files::{text_order, SavedShape};
use crate::filter::Filter;
use crate::json::Json;
use crate::reader::{Query, Table};
use crate::value::{Column, Type, Value};

const LIST_KEYS: [&str; 6] = ["$rows", "$filter", "$groupBy", "$sort", "$limit", "$xmlItem"];
const ONE_KEYS: [&str; 4] = ["$from", "$on", "$one", "$filter"];

/// The types with an order (spec 5.2): what a list groups and sorts by, what links pair, what `$min` and `$max` take.
pub(crate) fn ordered(column_type: Type) -> bool {
    matches!(
        column_type,
        Type::Bool | Type::Int | Type::Float | Type::String | Type::DateTime | Type::Decimal
    )
}

fn summable(column_type: Type) -> bool {
    matches!(column_type, Type::Int | Type::Float | Type::Decimal)
}

fn fail(path: &str, message: impl AsRef<str>) -> Error {
    let at = if path.is_empty() { String::new() } else { format!(" at {path}") };
    Error::Validation(format!("Shape{at}: {}", message.as_ref()))
}

fn child(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}.{name}")
    }
}

/// The place of a list's items: `clients[]`, or `shape[]` for the template itself.
fn items(path: &str) -> String {
    format!("{}[]", if path.is_empty() { "shape" } else { path })
}

/// An XML element name as `$xmlItem` takes one.
fn xml_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_') && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Count,
    Sum,
    Min,
    Max,
}

/// A list: `{ "$rows": item, ... }`.
struct List {
    /// `$filter`, as written (for a query) and compiled (for rows held in memory).
    filter: Option<(Json, Filter)>,
    /// The positions of the `$groupBy` columns; `None` for one item per row.
    group_by: Option<Vec<usize>>,
    /// The `$sort` columns, each with whether it is descending.
    sort: Vec<(usize, bool)>,
    limit: Option<u64>,
    /// `$xmlItem`: the name of each item's element in XML.
    item_name: Rc<Name>,
    item: Node,
}

/// A member's or an item's name, in the forms it is written in. It is written for every row, so they are made once.
struct Name {
    /// The name as it was given: a member's key in a shape's JSON Schema (see [`schema`]).
    name: String,
    /// As JSON text, with its quotes.
    json: String,
    /// As an XML element, its start and end tags. A name that is not an XML name, or that starts with `xml`, is
    /// written as `<field name="...">` (spec 10.3).
    open: String,
    close: String,
    /// The name has a character XML 1.0 cannot hold: writing it as XML is an error.
    not_xml: bool,
}

impl Name {
    fn new(name: &str) -> Rc<Name> {
        let mut json = String::new();
        json_string(&mut json, name);
        let reserved = name.get(..3).is_some_and(|start| start.eq_ignore_ascii_case("xml"));
        let (open, close, not_xml) = if xml_name(name) && !reserved {
            (format!("<{name}>"), format!("</{name}>"), false)
        } else {
            let mut open = String::from("<field name=\"");
            let fits = xml_attribute(&mut open, name);
            open.push_str("\">");
            (open, String::from("</field>"), !fits)
        };
        Rc::new(Name {
            name: name.to_owned(),
            json,
            open,
            close,
            not_xml,
        })
    }

    /// The name of a list's items: `$xmlItem`, which was checked, or `item`.
    fn of_items(list: &Json) -> Rc<Name> {
        Name::new(list.get("$xmlItem").and_then(Json::as_str).unwrap_or("item"))
    }
}

/// A checked template. Columns are positions in the columns of the table the shape reads.
enum Node {
    Column(usize),
    Literal(Json),
    Meta(String),
    /// The members in the shape's order.
    Object(Vec<(Rc<Name>, Node)>),
    Aggregate(Op, Option<usize>),
    List(Box<List>),
    Link(Box<Link>),
}

/// A link to another table: `{ "$from": table, "$on": { theirs: ours }, "$rows" or "$one": item, ... }`.
struct Link {
    /// The link's number in the shape: where a run keeps the linked table's rows.
    id: usize,
    table: String,
    /// The pairs of `$on`: a column of the linked table, and the column of the row or set the link is written for.
    on: Vec<(usize, usize)>,
    /// `$filter`, as written: it narrows the linked rows as they are read.
    filter: Option<Json>,
    /// `$one`: the linked rows are one set, and the node is null when there are none.
    one: bool,
    /// The item and, with `$rows`, the list's options. Its columns are the linked table's.
    list: List,
}

/// A table's columns: the table the shape reads, or one a link names. Names inside a link are the linked table's.
struct Scope<'a> {
    table: Option<&'a str>,
    columns: &'a [Column],
}

/// The check of one shape. `columns_of` gives the columns the key sees of a table, or `None` for no such table.
struct Check<'a> {
    columns_of: &'a dyn Fn(&str) -> Option<&'a [Column]>,
    /// How many links were found so far.
    links: Cell<usize>,
}

/// Checks a shape against the columns a key sees, as spec 10.4 says: the first mistake is an
/// [`Error::Validation`] that names its place. `columns` are those of the table the shape reads.
pub(crate) fn check<'a>(columns: &'a [Column], shape: &Json, columns_of: &'a dyn Fn(&str) -> Option<&'a [Column]>) -> Result<()> {
    compile(columns, shape, columns_of).map(|_| ())
}

fn compile<'a>(columns: &'a [Column], shape: &Json, columns_of: &'a dyn Fn(&str) -> Option<&'a [Column]>) -> Result<Node> {
    if shape.as_object().is_none() {
        return Err(fail("", "must be an object"));
    }
    let check = Check {
        columns_of,
        links: Cell::new(0),
    };
    check.node(&Scope { table: None, columns }, shape, "", false)
}

/// The saved shapes a key can use (spec 6.8), in the order of their names as text: those that fit the columns the
/// key sees, in the table each reads and in every table it links to. `tables`: the file's tables in order, each
/// with the columns the key sees.
pub(crate) fn usable<'s>(saved: impl Iterator<Item = &'s SavedShape>, tables: &[(&str, Vec<Column>)]) -> Vec<SavedShape> {
    let columns_of = |name: &str| tables.iter().find(|(table, _)| *table == name).map(|(_, columns)| columns.as_slice());
    let fits = |shape: &&SavedShape| {
        let columns = match &shape.table {
            Some(table) => columns_of(table),
            None => tables.first().map(|(_, columns)| columns.as_slice()),
        };
        columns.is_some_and(|columns| check(columns, &shape.shape, &columns_of).is_ok())
    };
    let mut shapes: Vec<SavedShape> = saved.filter(fits).cloned().collect();
    shapes.sort_by(|a, b| text_order(&a.name, &b.name));
    shapes
}

/// What a list's options give: `$groupBy`, `$sort` and `$limit`.
type ListOptions = (Option<Vec<usize>>, Vec<(usize, bool)>, Option<u64>);

impl Check<'_> {
    /// A column by name: its position in the scope's columns, and its type.
    fn column(&self, scope: &Scope<'_>, name: &Json, path: &str, allowed: Option<fn(Type) -> bool>, what: &str) -> Result<(usize, Type)> {
        let name = name.as_str().ok_or_else(|| fail(path, format!("{what} must name a column")))?;
        let Some(position) = scope.columns.iter().position(|c| c.name == name) else {
            let table = scope.table.map(|t| format!(" in table '{t}'")).unwrap_or_default();
            return Err(fail(path, format!("unknown or hidden column '{name}'{table}")));
        };
        let column_type = scope.columns[position].column_type;
        if allowed.is_some_and(|allowed| !allowed(column_type)) {
            return Err(fail(path, format!("{what} is not supported on {} column '{name}'", column_type.name())));
        }
        Ok((position, column_type))
    }

    fn filter(&self, scope: &Scope<'_>, filter: Option<&Json>, path: &str) -> Result<Option<(Json, Filter)>> {
        match filter {
            None | Some(Json::Null) => Ok(None),
            Some(filter) => Filter::compile(filter, scope.columns)
                .map(|compiled| Some((filter.clone(), compiled)))
                .map_err(|error| fail(path, error.to_string())),
        }
    }

    /// A list's `$groupBy`, `$sort`, `$limit` and `$xmlItem`.
    fn list_options(&self, scope: &Scope<'_>, value: &Json, path: &str) -> Result<ListOptions> {
        let group_by = match value.get("$groupBy") {
            None => None,
            Some(by) => {
                let names = by.as_array().unwrap_or(std::slice::from_ref(by));
                if names.is_empty() {
                    return Err(fail(path, "$groupBy needs at least one column"));
                }
                let mut positions = Vec::new();
                for (i, name) in names.iter().enumerate() {
                    positions.push(self.column(scope, name, &child(path, &format!("$groupBy[{i}]")), Some(ordered), "grouping")?.0);
                }
                Some(positions)
            }
        };
        let mut sort_by = Vec::new();
        if let Some(sort) = value.get("$sort") {
            let entries = sort.as_array().ok_or_else(|| fail(&child(path, "$sort"), "must be an array of column names"))?;
            for (i, entry) in entries.iter().enumerate() {
                let descending = entry.as_str().and_then(|text| text.strip_prefix('-'));
                let name = match descending {
                    Some(name) => Json::String(name.to_owned()),
                    None => entry.clone(),
                };
                let (position, _) = self.column(scope, &name, &child(path, &format!("$sort[{i}]")), Some(ordered), "sorting")?;
                sort_by.push((position, descending.is_some()));
            }
        }
        let mut limit = None;
        if let Some(given) = value.get("$limit") {
            // A whole number however it is written (5, 5.0, 1e2); one too large to count is no limit.
            let whole = match given {
                Json::Number(_) => given.as_f64().filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0),
                _ => None,
            };
            let whole = whole.ok_or_else(|| fail(&child(path, "$limit"), "must be a non-negative integer"))?;
            limit = (whole < 18_446_744_073_709_551_615.0).then_some(whole as u64);
        }
        match value.get("$xmlItem") {
            None | Some(Json::Null) => {}
            Some(name) if name.as_str().is_some_and(xml_name) => {}
            Some(_) => return Err(fail(&child(path, "$xmlItem"), "must be a valid XML element name")),
        }
        Ok((group_by, sort_by, limit))
    }

    /// A link to another table: a list of the linked rows (`$rows`), or the linked rows as one set (`$one`).
    fn link(&self, scope: &Scope<'_>, value: &Json, members: &[(String, Json)], path: &str) -> Result<Node> {
        let one = value.get("$one");
        let rows = value.get("$rows");
        if one.is_some() == rows.is_some() {
            return Err(fail(path, "a link needs one of $rows or $one"));
        }
        for (name, _) in members {
            let known = if one.is_some() {
                ONE_KEYS.contains(&name.as_str())
            } else {
                name == "$from" || name == "$on" || LIST_KEYS.contains(&name.as_str())
            };
            if !known {
                let place = if one.is_some() { "with $one" } else { "in a linked list" };
                return Err(fail(path, format!("unknown option '{name}' {place}")));
            }
        }
        let from = child(path, "$from");
        let table = value
            .get("$from")
            .and_then(Json::as_str)
            .ok_or_else(|| fail(&from, "$from must name a table"))?;
        let columns = (self.columns_of)(table).ok_or_else(|| fail(&from, format!("unknown table '{table}'")))?;
        let linked = Scope { table: Some(table), columns };
        let pairs = value.get("$on").and_then(Json::as_object).filter(|pairs| !pairs.is_empty());
        let pairs = pairs.ok_or_else(|| fail(&child(path, "$on"), "$on needs at least one column pair, such as { \"customer_id\": \"id\" }"))?;
        let mut on = Vec::with_capacity(pairs.len());
        for (theirs, ours) in pairs {
            let place = child(path, &format!("$on.{theirs}"));
            let (their_position, a) = self.column(&linked, &Json::String(theirs.clone()), &place, Some(ordered), "a link")?;
            let (our_position, b) = self.column(scope, ours, &place, Some(ordered), "a link")?;
            on.push((their_position, our_position));
            if a != b {
                let ours = ours.as_str().unwrap_or_default();
                let message = format!("$on links {} column '{theirs}' to {} column '{ours}': the types must match", a.name(), b.name());
                return Err(fail(&place, message));
            }
        }
        let filter = self.filter(&linked, value.get("$filter"), &child(path, "$filter"))?.map(|(written, _)| written);
        let list = match (one, rows) {
            (Some(one), _) => List {
                filter: None,
                group_by: None,
                sort: Vec::new(),
                limit: None,
                item_name: Name::new("item"),
                item: self.node(&linked, one, &child(if path.is_empty() { "shape" } else { path }, "$one"), false)?,
            },
            (None, Some(rows)) => {
                let (group_by, sort, limit) = self.list_options(&linked, value, path)?;
                let item = self.node(&linked, rows, &items(path), group_by.is_none())?;
                List {
                    filter: None,
                    group_by,
                    sort,
                    limit,
                    item_name: Name::of_items(value),
                    item,
                }
            }
            (None, None) => unreachable!("a link has one of $rows and $one"),
        };
        let id = self.links.get();
        self.links.set(id + 1);
        Ok(Node::Link(Box::new(Link {
            id,
            table: table.to_owned(),
            on,
            filter,
            one: one.is_some(),
            list,
        })))
    }

    /// One node of the template. `in_row`: it is evaluated for one row, not for a set of rows.
    fn node(&self, scope: &Scope<'_>, value: &Json, path: &str, in_row: bool) -> Result<Node> {
        let members = match value {
            Json::String(_) => return Ok(Node::Column(self.column(scope, value, path, None, "a value")?.0)),
            Json::Null | Json::Number(_) | Json::Bool(_) => return Ok(Node::Literal(value.clone())),
            Json::Array(_) => return Err(fail(path, "arrays are not templates; use { \"$rows\": ... } for a list")),
            Json::Object(members) => members,
        };
        let special = members.iter().filter(|(name, _)| name.starts_with('$')).count();
        if special == 0 {
            let mut compiled = Vec::with_capacity(members.len());
            for (name, member) in members {
                compiled.push((Name::new(name), self.node(scope, member, &child(path, name), in_row)?));
            }
            return Ok(Node::Object(compiled));
        }
        let names = || members.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
        if special != members.len() {
            return Err(fail(path, format!("'$' members cannot be mixed with other members ({})", names())));
        }
        if value.get("$from").is_some() {
            return self.link(scope, value, members, path); // allowed in a row: how a row's details nest
        }
        if let Some(rows) = value.get("$rows") {
            if in_row {
                return Err(fail(path, "a list inside a row list needs $groupBy on the outer list"));
            }
            if let Some((name, _)) = members.iter().find(|(name, _)| !LIST_KEYS.contains(&name.as_str())) {
                return Err(fail(path, format!("unknown list option '{name}'")));
            }
            let (group_by, sort, limit) = self.list_options(scope, value, path)?;
            let filter = self.filter(scope, value.get("$filter"), &child(path, "$filter"))?;
            let item = self.node(scope, rows, &items(path), group_by.is_none())?;
            return Ok(Node::List(Box::new(List {
                filter,
                group_by,
                sort,
                limit,
                item_name: Name::of_items(value),
                item,
            })));
        }
        let [(name, argument)] = members.as_slice() else {
            return Err(fail(path, format!("expected one '$' member, found {}", names())));
        };
        let aggregate = || match in_row {
            true => Err(fail(path, "aggregates need a set of rows (use $groupBy on the list)")),
            false => Ok(()),
        };
        match name.as_str() {
            "$value" => Ok(Node::Literal(argument.clone())),
            "$meta" => match argument.as_str() {
                Some(member) => Ok(Node::Meta(member.to_owned())),
                None => Err(fail(path, "$meta must name a metadata member")),
            },
            "$count" => {
                aggregate()?;
                match argument {
                    Json::Bool(true) => Ok(Node::Aggregate(Op::Count, None)),
                    _ => Err(fail(path, "$count takes true")),
                }
            }
            "$sum" | "$min" | "$max" => {
                aggregate()?;
                let (op, allowed): (Op, fn(Type) -> bool) = match name.as_str() {
                    "$sum" => (Op::Sum, summable),
                    "$min" => (Op::Min, ordered),
                    _ => (Op::Max, ordered),
                };
                let (position, _) = self.column(scope, argument, &child(path, name), Some(allowed), name)?;
                Ok(Node::Aggregate(op, Some(position)))
            }
            _ => Err(fail(path, format!("unknown operator '{name}'"))),
        }
    }
}

// ---- running a shape ---------------------------------------------------------------------------------------

/// How a shape is run.
#[derive(Debug, Clone, Default)]
pub struct ShapeOptions {
    /// A filter (spec 9) that narrows the rows the shape is given. `None`: every row.
    pub filter: Option<Json>,
    /// Indented by two spaces, with a line break at the end. Without it the text has no whitespace.
    pub pretty: bool,
}

/// The order of two values of one ordered type that are not null (spec 5.2): decimals by value, text by UTF-16
/// code units. A float that is not a number comes before every number, so that the order is total.
fn order(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Int(a), Value::Int(b)) | (Value::DateTime(a), Value::DateTime(b)) => a.cmp(b),
        (Value::Float(a), Value::Float(b)) => match (a.is_nan(), b.is_nan()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        },
        (Value::Decimal(a), Value::Decimal(b)) => decimal::compare_text(a, b),
        (Value::String(a), Value::String(b)) => text_order(a, b),
        _ => Ordering::Equal,
    }
}

/// The order `$sort` gives two rows: nulls first, a descending column the other way round.
fn sort_order(sort: &[(usize, bool)], a: &Row<'_>, b: &Row<'_>) -> Ordering {
    for (position, descending) in sort {
        let ordering = match (a.get(*position), b.get(*position)) {
            (Value::Null, Value::Null) => Ordering::Equal,
            (Value::Null, _) => Ordering::Less,
            (_, Value::Null) => Ordering::Greater,
            (x, y) => order(x, y),
        };
        if ordering != Ordering::Equal {
            return if *descending { ordering.reverse() } else { ordering };
        }
    }
    Ordering::Equal
}

/// One part of a group's key. Values are equal as in filters: decimals by value, −0 as 0. Null is a key of its
/// own, and so is a float that is not a number.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum KeyPart {
    Null,
    Bool(bool),
    Int(i64),
    Float(u64),
    NotANumber,
    Decimal(String),
    Text(String),
}

impl KeyPart {
    pub(crate) fn of(value: &Value) -> KeyPart {
        match value {
            Value::Bool(b) => KeyPart::Bool(*b),
            Value::Int(n) | Value::DateTime(n) => KeyPart::Int(*n),
            Value::Float(f) if f.is_nan() => KeyPart::NotANumber,
            Value::Float(f) => KeyPart::Float(if *f == 0.0 { 0 } else { f.to_bits() }),
            Value::Decimal(text) => KeyPart::Decimal(decimal_key(text)),
            Value::String(text) => KeyPart::Text(text.clone()),
            _ => KeyPart::Null,
        }
    }
}

/// A decimal's key form as text (spec 5.2): no zeros at the end of the fraction, and zero without a sign.
fn decimal_key(text: &str) -> String {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let digits = if digits.contains('.') {
        digits.trim_end_matches('0').trim_end_matches('.')
    } else {
        digits
    };
    let digits = digits.trim_start_matches('0');
    let digits = if digits.is_empty() || digits.starts_with('.') {
        format!("0{digits}")
    } else {
        digits.to_owned()
    };
    if negative && digits != "0" {
        format!("-{digits}")
    } else {
        digits
    }
}

/// The exact sum of decimals: a whole number of units of 10^−scale, as decimal digits, lowest first.
#[derive(Debug, Default)]
struct DecimalSum {
    negative: bool,
    digits: Vec<u8>,
    scale: usize,
}

impl DecimalSum {
    fn add(&mut self, text: &str) {
        let (negative, unsigned) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        if fraction.len() > self.scale {
            // The sum takes the largest scale of its values.
            let more = fraction.len() - self.scale;
            self.digits.splice(0..0, std::iter::repeat_n(0, more));
            self.scale = fraction.len();
        }
        let mut other = vec![0u8; self.scale - fraction.len()];
        other.extend(fraction.bytes().rev().map(|b| b - b'0'));
        other.extend(whole.bytes().rev().map(|b| b - b'0'));
        if negative == self.negative {
            let mut carry = 0;
            for i in 0..other.len().max(self.digits.len()) {
                if i == self.digits.len() {
                    self.digits.push(0);
                }
                let sum = self.digits[i] + other.get(i).copied().unwrap_or(0) + carry;
                self.digits[i] = sum % 10;
                carry = sum / 10;
            }
            if carry > 0 {
                self.digits.push(carry);
            }
            return;
        }
        // Opposite signs: the smaller size is taken from the larger, whose sign the sum keeps.
        let size = |digits: &[u8]| digits.iter().rposition(|d| *d != 0).map_or(0, |last| last + 1);
        let (mine, theirs) = (size(&self.digits), size(&other));
        let larger = mine
            .cmp(&theirs)
            .then_with(|| self.digits[..mine].iter().rev().cmp(other[..theirs].iter().rev()));
        let (mut high, low) = match larger {
            Ordering::Less => (other, std::mem::take(&mut self.digits)),
            _ => (std::mem::take(&mut self.digits), other),
        };
        let mut borrow = 0;
        for (i, digit) in high.iter_mut().enumerate() {
            let take = low.get(i).copied().unwrap_or(0) + borrow;
            borrow = u8::from(*digit < take);
            *digit = *digit + 10 * borrow - take;
        }
        if larger == Ordering::Less {
            self.negative = negative;
        }
        self.digits = high;
    }

    fn text(&self) -> String {
        let last = self.digits.iter().rposition(|d| *d != 0);
        let mut digits: String = match last {
            Some(last) => self.digits[..=last].iter().rev().map(|d| (b'0' + d) as char).collect(),
            None => String::new(),
        };
        while digits.len() < self.scale + 1 {
            digits.insert(0, '0');
        }
        if self.scale > 0 {
            digits.insert(digits.len() - self.scale, '.');
        }
        if self.negative && last.is_some() {
            digits.insert(0, '-');
        }
        digits
    }
}

/// A running aggregate of one column (`$sum`, `$min`, `$max`) or of rows (`$count`).
#[derive(Debug)]
enum Aggregate {
    Count(u64),
    SumInt(Option<i128>),
    SumFloat(Option<f64>),
    SumDecimal(Option<DecimalSum>),
    /// `$min` and `$max`: the value so far, and whether the largest is kept.
    Extreme(Option<Value>, bool),
}

impl Aggregate {
    fn new(op: Op, column_type: Option<Type>) -> Aggregate {
        match (op, column_type) {
            (Op::Count, _) => Aggregate::Count(0),
            (Op::Sum, Some(Type::Int)) => Aggregate::SumInt(None),
            (Op::Sum, Some(Type::Float)) => Aggregate::SumFloat(None),
            (Op::Sum, _) => Aggregate::SumDecimal(None),
            (Op::Min, _) => Aggregate::Extreme(None, false),
            (Op::Max, _) => Aggregate::Extreme(None, true),
        }
    }

    /// Nulls are skipped, and floats that are not numbers.
    fn add(&mut self, value: &Value) {
        if let Aggregate::Count(count) = self {
            *count += 1;
            return;
        }
        if matches!(value, Value::Null) || matches!(value, Value::Float(f) if f.is_nan()) {
            return;
        }
        match (self, value) {
            (Aggregate::SumInt(sum), Value::Int(n)) => *sum = Some(sum.unwrap_or(0) + i128::from(*n)),
            (Aggregate::SumFloat(sum), Value::Float(f)) => *sum = Some(sum.unwrap_or(0.0) + f),
            (Aggregate::SumDecimal(sum), Value::Decimal(text)) => sum.get_or_insert_with(DecimalSum::default).add(text),
            (Aggregate::Extreme(kept, largest), value) => {
                let wanted = if *largest { Ordering::Greater } else { Ordering::Less };
                if kept.as_ref().is_none_or(|kept| order(value, kept) == wanted) {
                    *kept = Some(value.clone());
                }
            }
            _ => {}
        }
    }

    fn json(&self, out: &mut String, column: Option<&Column>) {
        match self {
            Aggregate::Count(count) => out.push_str(&count.to_string()),
            Aggregate::SumInt(Some(sum)) => out.push_str(&sum.to_string()),
            Aggregate::SumFloat(Some(sum)) if sum.is_finite() => out.push_str(&js_number(*sum)),
            Aggregate::SumDecimal(Some(sum)) => out.push_str(&sum.text()),
            Aggregate::Extreme(Some(value), _) => match column {
                Some(column) => value_json(out, column, value),
                None => out.push_str("null"),
            },
            _ => out.push_str("null"),
        }
    }
}

/// Where each column of the table is in a row that holds some of them.
struct Layout {
    /// By position: the column's place in the row, `usize::MAX` for one not held.
    slots: Vec<usize>,
    /// The positions held, in the order of the row.
    held: Vec<usize>,
}

impl Layout {
    fn new(columns: usize, mut held: Vec<usize>) -> Layout {
        held.sort_unstable();
        held.dedup();
        let mut slots = vec![usize::MAX; columns];
        for (slot, position) in held.iter().enumerate() {
            slots[*position] = slot;
        }
        Layout { slots, held }
    }
}

static NULL: Value = Value::Null;

/// A row with some of the table's columns.
#[derive(Clone, Copy)]
struct Row<'r> {
    layout: &'r Layout,
    values: &'r [Value],
}

impl<'r> Row<'r> {
    fn get(&self, position: usize) -> &'r Value {
        self.values.get(self.layout.slots[position]).unwrap_or(&NULL)
    }
}

/// A set of rows a template is evaluated in: rows of the table that a filter selects, or rows held in memory (a
/// group's).
enum Set<'r> {
    Table(Option<Json>),
    Held(&'r Layout, &'r [Vec<Value>]),
}

/// One group of a grouped list.
struct Group {
    /// The group's first row, when none of its rows are kept.
    first: Vec<Value>,
    aggregates: Vec<Aggregate>,
    /// The rows of the group that the lists of its item read: every row, or its first ones when that is all they take.
    rows: Vec<Vec<Value>>,
}

/// One object or list that is open.
struct Frame {
    /// Whether anything was written in it. In JSON a comma comes before the next value.
    wrote: bool,
    /// JSON: the bracket that ends it.
    bracket: char,
    /// XML: the element that is open.
    element: Option<Rc<Name>>,
    /// XML: for a list, the name of each item's element.
    item: Option<Rc<Name>>,
}

/// A shape's output as it is written. JSON: commas, names and, when pretty, line breaks and indents are added
/// here. XML (spec 10.4): an object's members are child elements, a list is an element whose items are child
/// elements, other values are text, and a value that is null is left out; each element is on a line of its own,
/// indented by two spaces for each element that is open.
struct Sink<'w> {
    out: &'w mut dyn Write,
    buffer: String,
    pretty: bool,
    /// XML, with the name of the root element; `None` for JSON.
    root: Option<Rc<Name>>,
    open: Vec<Frame>,
    /// The name of the member that comes next.
    name: Option<Rc<Name>>,
    /// The first thing that went wrong: the output could not be written, or a value cannot be written as XML.
    failed: Option<Error>,
    /// XML: the text of one value, before it is escaped.
    text: String,
}

const FLUSH: usize = 64 * 1024;

impl Sink<'_> {
    /// JSON: what comes before a value: a comma, a line break and indent, a member's name.
    fn before(&mut self) {
        if self.buffer.len() >= FLUSH {
            self.flush();
        }
        if let Some(frame) = self.open.last_mut() {
            if frame.wrote {
                self.buffer.push(',');
            }
            frame.wrote = true;
            if self.pretty {
                self.buffer.push('\n');
                self.buffer.push_str(&"  ".repeat(self.open.len()));
            }
        }
        if let Some(name) = self.name.take() {
            self.buffer.push_str(&name.json);
            self.buffer.push_str(if self.pretty { ": " } else { ":" });
        }
    }

    /// XML: the indent and start tag of the element that comes next. It is the root, a member by its name, or an
    /// item of the list that is open.
    fn start_tag(&mut self) -> Rc<Name> {
        let member = self.name.take();
        let name = match self.open.last() {
            None => self.root.clone(),
            Some(frame) => member.or_else(|| frame.item.clone()),
        };
        let name = name.unwrap_or_else(|| Name::new("item"));
        if name.not_xml {
            self.fail_xml();
        }
        if self.buffer.len() >= FLUSH {
            self.flush();
        }
        self.buffer.push_str(&"  ".repeat(self.open.len()));
        self.buffer.push_str(&name.open);
        name
    }

    fn start(&mut self, opens: char, bracket: char, item: Option<&Rc<Name>>) {
        let element = if self.root.is_some() {
            let name = self.start_tag();
            self.buffer.push('\n');
            Some(name)
        } else {
            self.before();
            self.buffer.push(opens);
            None
        };
        self.open.push(Frame {
            wrote: false,
            bracket,
            element,
            item: item.cloned(),
        });
    }

    fn start_object(&mut self) {
        self.start('{', '}', None);
    }

    /// A list, whose items are named `item` in XML.
    fn start_list(&mut self, item: &Rc<Name>) {
        self.start('[', ']', Some(item));
    }

    /// Ends the object or list that was started last.
    fn end(&mut self) {
        let Some(frame) = self.open.pop() else { return };
        match &frame.element {
            Some(name) => {
                self.buffer.push_str(&"  ".repeat(self.open.len()));
                self.buffer.push_str(&name.close);
                self.buffer.push('\n');
            }
            None => {
                if frame.wrote && self.pretty {
                    self.buffer.push('\n');
                    self.buffer.push_str(&"  ".repeat(self.open.len()));
                }
                self.buffer.push(frame.bracket);
            }
        }
        if self.buffer.len() >= FLUSH {
            self.flush();
        }
    }

    /// JSON: the text buffer, ready for a value to be written to it.
    fn value(&mut self) -> &mut String {
        self.before();
        &mut self.buffer
    }

    /// XML: the value whose text is in `text`, as an element.
    fn element(&mut self) {
        let text = std::mem::take(&mut self.text);
        let name = self.start_tag();
        if !xml_escape(&mut self.buffer, &text) {
            self.fail_xml();
        }
        self.buffer.push_str(&name.close);
        self.buffer.push('\n');
        self.text = text;
    }

    /// A null: `null` in JSON, and nothing in XML.
    fn null(&mut self) {
        if self.root.is_some() {
            self.name = None;
        } else {
            self.value().push_str("null");
        }
    }

    /// A column's value (spec 10.1, 10.3).
    fn column(&mut self, column: &Column, value: &Value) {
        if self.root.is_none() {
            value_json(self.value(), column, value);
            return;
        }
        self.text.clear();
        if value_xml(&mut self.text, column, value) {
            self.element();
        } else {
            self.name = None;
        }
    }

    /// A value the shape or the file's metadata gives. In XML a string is its text, and any other value its JSON.
    fn constant(&mut self, value: &Json) {
        if self.root.is_none() {
            json_text(self.value(), value);
            return;
        }
        self.text.clear();
        match value {
            Json::Null => {
                self.name = None;
                return;
            }
            Json::String(text) => self.text.push_str(text),
            other => json_text(&mut self.text, other),
        }
        self.element();
    }

    /// A count, a sum, or a lowest or highest value of `column`.
    fn aggregate(&mut self, aggregate: &Aggregate, column: Option<&Column>) {
        if self.root.is_none() {
            aggregate.json(self.value(), column);
            return;
        }
        if let (Aggregate::Extreme(Some(value), _), Some(column)) = (aggregate, column) {
            self.column(column, value);
            return;
        }
        self.text.clear();
        aggregate.json(&mut self.text, column);
        if self.text == "null" {
            self.name = None;
        } else {
            self.element();
        }
    }

    fn fail_xml(&mut self) {
        if self.failed.is_none() {
            self.failed = Some(Error::Validation("Value contains characters that XML 1.0 cannot represent".into()));
        }
    }

    fn flush(&mut self) {
        if self.failed.is_none() {
            if let Err(error) = self.out.write_all(self.buffer.as_bytes()) {
                self.failed = Some(Error::Io(error));
            }
        }
        self.buffer.clear();
    }
}

/// The rows a sorted list keeps while a set is read, before the first ones are chosen: twice the limit, and no fewer
/// than this.
const FIRST_ROWS_HELD: usize = 1024;

/// The first rows of a sorted list with a limit, without holding every row of the set: rows are added as they are
/// read, and when twice the limit are held they are sorted and the ones past the limit are let go. Rows that are
/// equal in the sort stay in the order they were read, as a sort of all of them would leave them: a row that is kept
/// was read before every row added after it.
struct First<'a> {
    sort: &'a [(usize, bool)],
    layout: &'a Layout,
    limit: usize,
    hold: usize,
    rows: Vec<Vec<Value>>,
}

impl<'a> First<'a> {
    fn new(sort: &'a [(usize, bool)], layout: &'a Layout, limit: usize, least: usize) -> First<'a> {
        First {
            sort,
            layout,
            limit,
            hold: limit.saturating_mul(2).max(least),
            rows: Vec::new(),
        }
    }

    fn add(&mut self, values: Vec<Value>) {
        if self.limit == 0 {
            return;
        }
        self.rows.push(values);
        if self.rows.len() >= self.hold {
            self.settle();
        }
    }

    fn settle(&mut self) {
        let (sort, layout) = (self.sort, self.layout);
        self.rows
            .sort_by(|a, b| sort_order(sort, &Row { layout, values: a }, &Row { layout, values: b }));
        self.rows.truncate(self.limit);
    }

    fn rows(mut self) -> Vec<Vec<Value>> {
        self.settle();
        self.rows
    }
}

/// How many rows of a set a template's lists read, when that is known before the set is read: each list takes the
/// first rows up to a limit, in file order, with no filter, groups or sort. `None` when a list may need any row.
fn rows_read(node: &Node) -> Option<usize> {
    match node {
        Node::List(list) if list.group_by.is_none() && list.sort.is_empty() && list.filter.is_none() => list.limit.map(|limit| at_most(Some(limit))),
        Node::List(_) => None,
        Node::Object(members) => members.iter().try_fold(0, |most, (_, member)| Some(most.max(rows_read(member)?))),
        _ => Some(0),
    }
}

/// Does a template hold a list, at any depth?
fn has_list(node: &Node) -> bool {
    match node {
        Node::List(_) => true,
        Node::Object(members) => members.iter().any(|(_, member)| has_list(member)),
        _ => false,
    }
}

/// The columns and aggregates a template uses in its own set, not inside its lists.
fn set_needs(node: &Node, columns: &mut Vec<usize>, aggregates: &mut Vec<(Op, Option<usize>)>) {
    match node {
        Node::Column(position) => columns.push(*position),
        Node::Aggregate(op, column) => aggregates.push((*op, *column)),
        Node::Object(members) => members.iter().for_each(|(_, member)| set_needs(member, columns, aggregates)),
        // A link in a set is made on the set's first values.
        Node::Link(link) => columns.extend(link.on.iter().map(|(_, ours)| *ours)),
        Node::Literal(_) | Node::Meta(_) | Node::List(_) => {}
    }
}

/// Every column a template reads, its lists and their filters included.
fn deep_columns(node: &Node, columns: &mut Vec<usize>) {
    match node {
        Node::Column(position) | Node::Aggregate(_, Some(position)) => columns.push(*position),
        Node::Object(members) => members.iter().for_each(|(_, member)| deep_columns(member, columns)),
        Node::List(list) => {
            columns.extend(list.group_by.iter().flatten());
            columns.extend(list.sort.iter().map(|(position, _)| *position));
            if let Some((_, filter)) = &list.filter {
                columns.extend(filter.columns());
            }
            deep_columns(&list.item, columns);
        }
        // The columns inside a link are the linked table's: only the ones it is linked on are of these rows.
        Node::Link(link) => columns.extend(link.on.iter().map(|(_, ours)| *ours)),
        Node::Aggregate(_, None) | Node::Literal(_) | Node::Meta(_) => {}
    }
}

/// What a shape's link keeps of its table, by the values the rows are linked on: the table is read once, whatever
/// the number of rows that link to it.
struct Linked {
    layout: Layout,
    /// A `$one` without lists: each key keeps its first row and its totals, and no other row.
    summed: bool,
    /// For each key, the rows a list can still write (all of them, unless the list has a limit and no groups), or
    /// the first row and the totals.
    keys: HashMap<Vec<KeyPart>, Group>,
}

/// The key a row links by: the values of the paired columns, or `None` when one is null or a float that is not a
/// number, which link no row (spec 10.4). Values are equal as in filters: decimals by value.
fn link_key<'r>(values: impl Iterator<Item = &'r Value>) -> Option<Vec<KeyPart>> {
    values
        .map(|value| match KeyPart::of(value) {
            KeyPart::Null | KeyPart::NotANumber => None,
            part => Some(part),
        })
        .collect()
}

fn both(a: Option<&Json>, b: Option<&Json>) -> Option<Json> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Json::Object(vec![("and".to_owned(), Json::Array(vec![a.clone(), b.clone()]))])),
        (one, other) => one.or(other).cloned(),
    }
}

fn at_most(limit: Option<u64>) -> usize {
    limit.map_or(usize::MAX, |limit| usize::try_from(limit).unwrap_or(usize::MAX))
}

/// What running a shape reads from: the table, the columns the key sees of it, and the file's metadata.
#[derive(Clone, Copy)]
struct Run<'a> {
    table: &'a Table,
    columns: &'a [Column],
    metadata: &'a Json,
    /// The file's tables by name, when the shape has links.
    tables: &'a [(String, Table)],
    /// The rows of each link's table, by the link's number: read before the first row is written.
    links: &'a RefCell<HashMap<usize, Rc<Linked>>>,
}

impl Run<'_> {
    fn layout(&self, held: Vec<usize>) -> Layout {
        Layout::new(self.columns.len(), held)
    }

    /// Calls `each` with the rows of a set that a list's filter selects, each with the columns of `layout`, at most
    /// `limit` of them. One chunk of the table is in memory at a time.
    fn scan(&self, set: &Set<'_>, filter: Option<&(Json, Filter)>, layout: &Layout, limit: Option<u64>, mut each: impl FnMut(Vec<Value>)) -> Result<()> {
        match set {
            Set::Table(of_set) => {
                // A row needs a column to be a row: the first one, when the template uses none.
                let names: Vec<String> = match layout.held.as_slice() {
                    [] => self.columns.first().map(|c| c.name.clone()).into_iter().collect(),
                    held => held.iter().map(|p| self.columns[*p].name.clone()).collect(),
                };
                let query = Query {
                    select: Some(names),
                    filter: both(of_set.as_ref(), filter.map(|(json, _)| json)),
                    limit,
                    ..Query::default()
                };
                self.table.for_each_row(&query, each)
            }
            Set::Held(of_rows, rows) => {
                let mut left = limit.unwrap_or(u64::MAX);
                for values in rows.iter() {
                    if left == 0 {
                        break;
                    }
                    let row = Row { layout: of_rows, values };
                    if filter.is_none_or(|(_, compiled)| compiled.matches(|position| row.get(position))) {
                        each(layout.held.iter().map(|p| row.get(*p).clone()).collect());
                        left -= 1;
                    }
                }
                Ok(())
            }
        }
    }

    /// The same run, reading a link's table: inside a link, columns are the linked table's.
    fn of_link(&self, link: &Link) -> Result<Run<'_>> {
        let found = self.tables.iter().find(|(name, _)| *name == link.table);
        let (_, table) = found.ok_or_else(|| Error::Validation(format!("Shape: unknown table '{}'", link.table)))?;
        Ok(Run {
            table,
            columns: table.columns(),
            metadata: self.metadata,
            tables: self.tables,
            links: self.links,
        })
    }

    /// Reads the table of every link in a template, and of the links inside them, once each: the columns the link
    /// uses, of the rows its filter selects, kept by the values they are linked on.
    fn read_links(&self, node: &Node) -> Result<()> {
        match node {
            Node::Object(members) => members.iter().try_for_each(|(_, member)| self.read_links(member)),
            Node::List(list) => self.read_links(&list.item),
            Node::Link(link) => {
                let linked = self.of_link(link)?;
                let list = &link.list;
                let summed = link.one && !has_list(&list.item);
                let mut columns: Vec<usize> = link.on.iter().map(|(theirs, _)| *theirs).collect();
                let mut wanted = Vec::new();
                if summed {
                    set_needs(&list.item, &mut columns, &mut wanted);
                    columns.extend(wanted.iter().filter_map(|(_, column)| *column));
                } else {
                    columns.extend(list.group_by.iter().flatten());
                    columns.extend(list.sort.iter().map(|(position, _)| *position));
                    deep_columns(&list.item, &mut columns);
                }
                let layout = linked.layout(columns);
                let types: Vec<Option<Type>> = wanted.iter().map(|(_, column)| column.map(|p| linked.columns[p].column_type)).collect();
                // The rows of a key that its list can still write: with a limit and no groups, the first ones.
                let keep = match (&list.group_by, list.limit) {
                    (None, Some(limit)) if !link.one => at_most(Some(limit)),
                    _ => usize::MAX,
                };
                let mut keys: HashMap<Vec<KeyPart>, Group> = HashMap::new();
                linked.scan(&Set::Table(link.filter.clone()), None, &layout, None, |values| {
                    let row = Row {
                        layout: &layout,
                        values: &values,
                    };
                    let Some(key) = link_key(link.on.iter().map(|(theirs, _)| row.get(*theirs))) else {
                        return;
                    };
                    let group = keys.entry(key).or_insert_with(|| Group {
                        first: Vec::new(),
                        aggregates: wanted
                            .iter()
                            .zip(&types)
                            .map(|((op, _), column_type)| Aggregate::new(*op, *column_type))
                            .collect(),
                        rows: Vec::new(),
                    });
                    if summed {
                        for (aggregate, (_, column)) in group.aggregates.iter_mut().zip(&wanted) {
                            aggregate.add(column.map_or(&NULL, |position| row.get(position)));
                        }
                        if group.first.is_empty() {
                            group.first = values;
                        }
                    } else if list.sort.is_empty() {
                        if group.rows.len() < keep {
                            group.rows.push(values);
                        }
                    } else if keep == usize::MAX {
                        group.rows.push(values);
                    } else {
                        // Sorted, with a limit: the key's rows are kept in the list's order, and no more of them
                        // than the limit. A row goes after the rows it is equal to, which were read before it, so
                        // the ones kept are the ones a sort of every row would put first.
                        let after = group
                            .rows
                            .partition_point(|held| sort_order(&list.sort, &Row { layout: &layout, values: held }, &row) != Ordering::Greater);
                        if after < keep {
                            group.rows.truncate(keep - 1);
                            group.rows.insert(after, values);
                        }
                    }
                })?;
                self.links.borrow_mut().insert(link.id, Rc::new(Linked { layout, summed, keys }));
                linked.read_links(&list.item)
            }
            _ => Ok(()),
        }
    }

    /// A link, written for a row or for a set's first row: the list of the rows linked to it, or (`$one`) its
    /// template in the set of those rows, null when there are none.
    fn link(&self, sink: &mut Sink<'_>, link: &Link, row: Option<&Row<'_>>) -> Result<()> {
        let Some(linked) = self.links.borrow().get(&link.id).cloned() else {
            return Err(Error::Validation(format!("Shape: the table '{}' of a link was not read", link.table)));
        };
        let key = row.and_then(|row| link_key(link.on.iter().map(|(_, ours)| row.get(*ours))));
        let group = key.and_then(|key| linked.keys.get(&key));
        let rows: &[Vec<Value>] = group.map_or(&[], |group| group.rows.as_slice());
        let of_link = self.of_link(link)?;
        let set = Set::Held(&linked.layout, rows);
        match group {
            _ if !link.one => of_link.list(sink, &link.list, &set),
            Some(group) if linked.summed => {
                let first = Row {
                    layout: &linked.layout,
                    values: &group.first,
                };
                of_link.set_item(sink, &link.list.item, Some(&first), &mut group.aggregates.iter(), &set)
            }
            Some(_) => of_link.set(sink, &link.list.item, &set),
            None => {
                sink.null();
                Ok(())
            }
        }
    }

    /// A literal or a metadata member; anything else here is null.
    fn constant(&self, sink: &mut Sink<'_>, node: &Node) {
        match node {
            Node::Literal(value) => sink.constant(value),
            Node::Meta(member) => match self.metadata.get(member) {
                Some(value) => sink.constant(value),
                None => sink.null(),
            },
            _ => sink.null(),
        }
    }

    /// A template evaluated for one row: an item of a list without groups.
    fn row_item(&self, sink: &mut Sink<'_>, node: &Node, row: &Row<'_>) -> Result<()> {
        match node {
            Node::Column(position) => sink.column(&self.columns[*position], row.get(*position)),
            Node::Object(members) => {
                sink.start_object();
                for (name, member) in members {
                    sink.name = Some(name.clone());
                    self.row_item(sink, member, row)?;
                }
                sink.end();
            }
            Node::Link(link) => self.link(sink, link, Some(row))?,
            other => self.constant(sink, other),
        }
        Ok(())
    }

    /// A template evaluated in a set of rows, given the set's first row and its aggregates, in the order
    /// [`set_needs`] finds them.
    fn set_item(
        &self,
        sink: &mut Sink<'_>,
        node: &Node,
        first: Option<&Row<'_>>,
        aggregates: &mut std::slice::Iter<'_, Aggregate>,
        set: &Set<'_>,
    ) -> Result<()> {
        match node {
            Node::Column(position) => {
                let value = first.map_or(&NULL, |row| row.get(*position));
                sink.column(&self.columns[*position], value);
            }
            Node::Aggregate(_, column) => {
                let column = column.map(|position| &self.columns[position]);
                match aggregates.next() {
                    Some(aggregate) => sink.aggregate(aggregate, column),
                    None => sink.null(),
                }
            }
            Node::Object(members) => {
                sink.start_object();
                for (name, member) in members {
                    sink.name = Some(name.clone());
                    self.set_item(sink, member, first, aggregates, set)?;
                }
                sink.end();
            }
            Node::List(list) => self.list(sink, list, set)?,
            Node::Link(link) => self.link(sink, link, first)?,
            other => self.constant(sink, other),
        }
        Ok(())
    }

    /// A template evaluated in a set whose first row and aggregates are still to be read: one pass over the set,
    /// or none when the template uses neither.
    fn set(&self, sink: &mut Sink<'_>, node: &Node, set: &Set<'_>) -> Result<()> {
        let (mut columns, mut wanted) = (Vec::new(), Vec::new());
        set_needs(node, &mut columns, &mut wanted);
        if columns.is_empty() && wanted.is_empty() {
            return self.set_item(sink, node, None, &mut [].iter(), set);
        }
        let mut aggregates: Vec<Aggregate> = wanted
            .iter()
            .map(|(op, column)| Aggregate::new(*op, column.map(|p| self.columns[p].column_type)))
            .collect();
        columns.extend(wanted.iter().filter_map(|(_, column)| *column));
        let layout = self.layout(columns);
        let mut first: Option<Vec<Value>> = None;
        // Without aggregates the first row is all that is read.
        let limit = wanted.is_empty().then_some(1);
        self.scan(set, None, &layout, limit, |values| {
            let row = Row {
                layout: &layout,
                values: &values,
            };
            for (aggregate, (_, column)) in aggregates.iter_mut().zip(&wanted) {
                aggregate.add(column.map_or(&NULL, |position| row.get(position)));
            }
            if first.is_none() {
                first = Some(values);
            }
        })?;
        let first = first.as_deref().map(|values| Row { layout: &layout, values });
        self.set_item(sink, node, first.as_ref(), &mut aggregates.iter(), set)
    }

    fn list(&self, sink: &mut Sink<'_>, list: &List, set: &Set<'_>) -> Result<()> {
        sink.start_list(&list.item_name);
        match &list.group_by {
            None => self.rows(sink, list, set)?,
            Some(group_by) => self.groups(sink, list, group_by, set)?,
        }
        sink.end();
        Ok(())
    }

    /// A list without groups: one item per row.
    fn rows(&self, sink: &mut Sink<'_>, list: &List, set: &Set<'_>) -> Result<()> {
        let mut columns: Vec<usize> = list.sort.iter().map(|(position, _)| *position).collect();
        set_needs(&list.item, &mut columns, &mut Vec::new());
        let layout = self.layout(columns);
        if let (Set::Held(of_rows, held), None, true) = (set, &list.filter, list.sort.is_empty()) {
            // Rows held in memory, in their order: written from where they are.
            for values in held.iter().take(at_most(list.limit)) {
                self.row_item(sink, &list.item, &Row { layout: of_rows, values })?;
            }
            return Ok(());
        }
        if list.sort.is_empty() {
            // In file order: each row is written as it is read, and none is kept.
            let mut failed = None;
            self.scan(set, list.filter.as_ref(), &layout, list.limit, |values| {
                let row = Row {
                    layout: &layout,
                    values: &values,
                };
                if failed.is_none() {
                    failed = self.row_item(sink, &list.item, &row).err();
                }
            })?;
            return failed.map_or(Ok(()), Err);
        }
        // Sorted: with a limit, only the rows that can still be among the first ones are kept.
        let mut first = First::new(&list.sort, &layout, at_most(list.limit), FIRST_ROWS_HELD);
        self.scan(set, list.filter.as_ref(), &layout, None, |values| first.add(values))?;
        let rows = first.rows();
        for values in &rows {
            self.row_item(sink, &list.item, &Row { layout: &layout, values })?;
        }
        Ok(())
    }

    /// A list with groups: one item per distinct key, in the order keys first appear.
    fn groups(&self, sink: &mut Sink<'_>, list: &List, group_by: &[usize], set: &Set<'_>) -> Result<()> {
        let nested = has_list(&list.item);
        // The rows of a group that are kept for the lists of its item: all of them, unless every such list takes
        // only the group's first rows.
        let keep = if nested { rows_read(&list.item).unwrap_or(usize::MAX) } else { 0 };
        let (mut columns, mut wanted) = (group_by.to_vec(), Vec::new());
        columns.extend(list.sort.iter().map(|(position, _)| *position));
        set_needs(&list.item, &mut columns, &mut wanted);
        columns.extend(wanted.iter().filter_map(|(_, column)| *column));
        if nested {
            deep_columns(&list.item, &mut columns);
        }
        let layout = self.layout(columns);
        let types: Vec<Option<Type>> = wanted.iter().map(|(_, column)| column.map(|p| self.columns[p].column_type)).collect();
        let mut found: HashMap<Vec<KeyPart>, usize> = HashMap::new();
        let mut groups: Vec<Group> = Vec::new();
        self.scan(set, list.filter.as_ref(), &layout, None, |values| {
            let row = Row {
                layout: &layout,
                values: &values,
            };
            let key: Vec<KeyPart> = group_by.iter().map(|position| KeyPart::of(row.get(*position))).collect();
            let index = *found.entry(key).or_insert_with(|| {
                groups.push(Group {
                    first: Vec::new(),
                    aggregates: wanted
                        .iter()
                        .zip(&types)
                        .map(|((op, _), column_type)| Aggregate::new(*op, *column_type))
                        .collect(),
                    rows: Vec::new(),
                });
                groups.len() - 1
            });
            let group = &mut groups[index];
            for (aggregate, (_, column)) in group.aggregates.iter_mut().zip(&wanted) {
                aggregate.add(column.map_or(&NULL, |position| row.get(position)));
            }
            if group.rows.len() < keep {
                group.rows.push(values);
            } else if group.rows.is_empty() && group.first.is_empty() {
                group.first = values;
            }
        })?;
        drop(found);
        fn first_of<'r>(group: &'r Group, layout: &'r Layout) -> Row<'r> {
            let values = group.rows.first().unwrap_or(&group.first);
            Row { layout, values }
        }
        let mut order: Vec<usize> = (0..groups.len()).collect();
        if !list.sort.is_empty() {
            // Groups are ordered by their first values.
            order.sort_by(|a, b| sort_order(&list.sort, &first_of(&groups[*a], &layout), &first_of(&groups[*b], &layout)));
        }
        order.truncate(at_most(list.limit));
        for index in order {
            let group = &groups[index];
            self.set_item(
                sink,
                &list.item,
                Some(&first_of(group, &layout)),
                &mut group.aggregates.iter(),
                &Set::Held(&layout, &group.rows),
            )?;
        }
        Ok(())
    }
}

/// Runs a shape on a table and writes its JSON, or with `root` its XML under a root element of that name (spec
/// 10.4). `columns` are the columns the key sees of the table, and `tables` the file's tables by name, opened with
/// the same key, for links (empty for a shape without one).
#[allow(clippy::too_many_arguments)]
pub(crate) fn write(
    table: &Table,
    columns: &[Column],
    metadata: &Json,
    shape: &Json,
    options: &ShapeOptions,
    tables: &[(String, Table)],
    root: Option<&str>,
    out: &mut dyn Write,
) -> Result<()> {
    let root = match root {
        Some(name) if !xml_name(name) => return Err(Error::Validation(format!("'{name}' is not a valid XML element name"))),
        Some(name) => Some(Name::new(name)),
        None => None,
    };
    let columns_of = |name: &str| tables.iter().find(|(table, _)| table == name).map(|(_, table)| table.columns());
    let node = compile(columns, shape, &columns_of)?;
    // The export's filter is checked before any row is read, as the shape is.
    if let Some(filter) = &options.filter {
        Filter::compile(filter, columns)?;
    }
    let xml = root.is_some();
    let mut sink = Sink {
        out,
        buffer: String::from(if xml { "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n" } else { "" }),
        pretty: options.pretty && !xml,
        root,
        open: Vec::new(),
        name: None,
        failed: None,
        text: String::new(),
    };
    let links = RefCell::new(HashMap::new());
    let run = Run {
        table,
        columns,
        metadata,
        tables,
        links: &links,
    };
    run.read_links(&node)?;
    run.set(&mut sink, &node, &Set::Table(options.filter.clone()))?;
    if sink.pretty {
        sink.buffer.push('\n');
    }
    sink.flush();
    sink.failed.take().map_or(Ok(()), Err)
}

/// Whether a shape has a link to another table, anywhere in it.
pub(crate) fn has_link(shape: &Json) -> bool {
    match shape {
        Json::Object(members) => members.iter().any(|(name, member)| name == "$from" || has_link(member)),
        Json::Array(items) => items.iter().any(has_link),
        _ => false,
    }
}

// ---- JSON Schema -------------------------------------------------------------------------------------------

/// The JSON Schema (draft 2020-12) of a column type's values (spec 5.4). A `json` value, and a list's or an object's
/// nested parts, keep the empty schema that allows any JSON.
fn json_type(column_type: Type) -> Json {
    let text = |value: &str| Json::String(value.to_owned());
    let members = match column_type {
        Type::Bool => vec![("type".to_owned(), text("boolean"))],
        Type::Int => vec![("type".to_owned(), text("integer"))],
        Type::Float | Type::Decimal => vec![("type".to_owned(), text("number"))],
        Type::String => vec![("type".to_owned(), text("string"))],
        Type::DateTime => vec![("type".to_owned(), text("string")), ("format".to_owned(), text("date-time"))],
        Type::Binary => vec![("type".to_owned(), text("string")), ("contentEncoding".to_owned(), text("base64"))],
        Type::Json | Type::List | Type::Object => vec![],
    };
    Json::Object(members)
}

/// The JSON Schema of a column's values, a list's items and an object's fields included (spec 5.4). A nested part
/// also allows null when it is nullable, or a float (a value that is not finite is null).
fn column_schema(column: &Column) -> Json {
    fn part(column: &Column) -> Json {
        let schema = column_schema(column);
        if column.nullable || column.column_type == Type::Float {
            nullable_schema(schema)
        } else {
            schema
        }
    }
    match column.column_type {
        Type::List => {
            let items = column.item.as_deref().map_or_else(|| Json::Object(Vec::new()), part);
            Json::Object(vec![("type".to_owned(), Json::String("array".to_owned())), ("items".to_owned(), items)])
        }
        Type::Object => {
            let properties = column.fields.iter().map(|field| (field.name.clone(), part(field))).collect();
            let required = column.fields.iter().map(|field| Json::String(field.name.clone())).collect();
            Json::Object(vec![
                ("type".to_owned(), Json::String("object".to_owned())),
                ("properties".to_owned(), Json::Object(properties)),
                ("required".to_owned(), Json::Array(required)),
                ("additionalProperties".to_owned(), Json::Bool(false)),
            ])
        }
        other => json_type(other),
    }
}

/// The same schema, with null allowed: the `type` becomes `[type, "null"]`. A schema with no `type` (any JSON value,
/// a literal's `const`) already allows null and is left as it is.
fn nullable_schema(schema: Json) -> Json {
    match schema {
        Json::Object(mut members) => {
            if let Some((_, value)) = members.iter_mut().find(|(name, _)| name == "type") {
                let current = std::mem::replace(value, Json::Null);
                *value = Json::Array(vec![current, Json::String("null".to_owned())]);
            }
            Json::Object(members)
        }
        other => other,
    }
}

/// A JSON Schema (draft 2020-12) describing one row of a table from its columns (spec 5.4): a property per column,
/// nested lists and objects walked, non-nullable columns in `required`. A nullable column (and a float, which is null
/// when not finite) has null added to its type, exactly as [`column_schema`]'s inner `part` does for a list's items
/// and an object's fields. The same wrapper [`schema`] emits for a shape, so the library stays self-consistent, and
/// the JavaScript and .NET libraries (`rowSchema`, `JazminReader.JsonSchema`) give the same text byte-for-byte.
pub(crate) fn row_schema(columns: &[Column]) -> Json {
    fn part(column: &Column) -> Json {
        let schema = column_schema(column);
        if column.nullable || column.column_type == Type::Float {
            nullable_schema(schema)
        } else {
            schema
        }
    }
    let properties = columns.iter().map(|column| (column.name.clone(), part(column))).collect();
    let required = columns
        .iter()
        .filter(|column| !column.nullable)
        .map(|column| Json::String(column.name.clone()))
        .collect();
    Json::Object(vec![
        ("$schema".to_owned(), Json::String("https://json-schema.org/draft/2020-12/schema".to_owned())),
        ("type".to_owned(), Json::String("object".to_owned())),
        ("properties".to_owned(), Json::Object(properties)),
        ("required".to_owned(), Json::Array(required)),
        ("additionalProperties".to_owned(), Json::Bool(false)),
    ])
}

/// The schema of one node. `columns` are the columns of the table the node reads (a link's item reads the linked
/// table's). `may_be_empty`: the node's set may have no rows (the root, or an object nested in one), so a column's
/// value may be null even when the column is not nullable.
fn node_schema<'a>(node: &Node, columns: &'a [Column], columns_of: &'a dyn Fn(&str) -> Option<&'a [Column]>, may_be_empty: bool) -> Result<Json> {
    Ok(match node {
        Node::Column(position) => {
            let column = &columns[*position];
            let schema = column_schema(column);
            if column.nullable || may_be_empty || column.column_type == Type::Float {
                nullable_schema(schema)
            } else {
                schema
            }
        }
        Node::Literal(value) => Json::Object(vec![("const".to_owned(), value.clone())]),
        Node::Meta(_) => Json::Object(Vec::new()),
        Node::Aggregate(Op::Count, _) => Json::Object(vec![
            ("type".to_owned(), Json::String("integer".to_owned())),
            ("minimum".to_owned(), Json::Number("0".to_owned())),
        ]),
        Node::Aggregate(_, column) => {
            let column_type = column.map_or(Type::Json, |position| columns[position].column_type);
            nullable_schema(json_type(column_type))
        }
        Node::Object(members) => {
            let mut properties = Vec::with_capacity(members.len());
            let mut required = Vec::with_capacity(members.len());
            for (name, member) in members {
                properties.push((name.name.clone(), node_schema(member, columns, columns_of, may_be_empty)?));
                required.push(Json::String(name.name.clone()));
            }
            Json::Object(vec![
                ("type".to_owned(), Json::String("object".to_owned())),
                ("properties".to_owned(), Json::Object(properties)),
                ("required".to_owned(), Json::Array(required)),
                ("additionalProperties".to_owned(), Json::Bool(false)),
            ])
        }
        Node::List(list) => Json::Object(vec![
            ("type".to_owned(), Json::String("array".to_owned())),
            ("items".to_owned(), node_schema(&list.item, columns, columns_of, false)?),
        ]),
        Node::Link(link) => {
            let linked = columns_of(&link.table).ok_or_else(|| Error::Validation(format!("Shape: unknown table '{}'", link.table)))?;
            let item = node_schema(&link.list.item, linked, columns_of, false)?;
            if link.one {
                // A `$one` link is the linked set's value, or null when no row links to the parent.
                nullable_schema(item)
            } else {
                Json::Object(vec![("type".to_owned(), Json::String("array".to_owned())), ("items".to_owned(), item)])
            }
        }
    })
}

/// A JSON Schema (draft 2020-12) describing the JSON an export shape gives for a table (spec 10.4). No row is read:
/// the shape is checked against the columns the key sees, as [`check`] checks it, then its output is described.
/// `columns` are the columns the key sees of the table the shape reads, and `columns_of` gives those of a table a
/// link names (as it does for [`check`]).
pub(crate) fn schema<'a>(columns: &'a [Column], shape: &Json, columns_of: &'a dyn Fn(&str) -> Option<&'a [Column]>) -> Result<Json> {
    let node = compile(columns, shape, columns_of)?;
    let mut members = vec![("$schema".to_owned(), Json::String("https://json-schema.org/draft/2020-12/schema".to_owned()))];
    // The top of a shape is checked to be an object, so its node describes an object (or a list or value with `$`
    // members); its schema's members follow `$schema`, as the JavaScript and .NET libraries write them.
    if let Json::Object(body) = node_schema(&node, columns, columns_of, true)? {
        members.extend(body);
    }
    Ok(Json::Object(members))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, column_type: Type) -> Column {
        Column {
            name: name.to_owned(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }
    }

    /// Spec 10.4, with the vectors every library runs (spec/conformance/shape-check.json): the same shapes are
    /// accepted, the first mistake of the others is at the same place, and the message is the JavaScript library's.
    #[test]
    fn a_shape_is_checked_before_any_row_is_read() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/conformance/shape-check.json");
        let vectors = Json::parse(&std::fs::read_to_string(path).expect("the vectors are in the repository")).expect("the vectors are JSON");
        let text = |value: &Json, name: &str| value.get(name).and_then(Json::as_str).map(str::to_owned);
        let types = [
            Type::Bool,
            Type::Int,
            Type::Float,
            Type::Decimal,
            Type::String,
            Type::DateTime,
            Type::Binary,
            Type::Json,
            Type::List,
            Type::Object,
        ];
        let tables: Vec<(String, Vec<Column>)> = vectors
            .get("tables")
            .and_then(Json::as_object)
            .expect("tables")
            .iter()
            .map(|(table, columns)| {
                let columns = columns.as_array().expect("columns").iter().map(|c| {
                    let name = text(c, "type").expect("a type");
                    column(
                        &text(c, "name").expect("a name"),
                        *types.iter().find(|t| t.name() == name).expect("a known type"),
                    )
                });
                (table.clone(), columns.collect())
            })
            .collect();
        let columns_of = |name: &str| tables.iter().find(|(table, _)| table == name).map(|(_, columns)| columns.as_slice());
        let reads = columns_of(&text(&vectors, "reads").expect("reads")).expect("the table the shapes read");
        let shapes = vectors.get("shapes").and_then(Json::as_array).expect("shapes");
        assert!(shapes.len() >= 72, "the vectors were read");
        for entry in shapes {
            let shape = text(entry, "shape").expect("a shape");
            let found = match check(reads, &Json::parse(&shape).expect("the shape is JSON"), &columns_of) {
                Ok(()) => None,
                Err(Error::Validation(message)) => Some(message),
                Err(other) => panic!("{shape}: {other:?}"),
            };
            if entry.get("ok").is_some() {
                assert_eq!(found, None, "{shape}");
                continue;
            }
            let found = found.unwrap_or_else(|| panic!("{shape}: accepted"));
            let at = text(entry, "at").expect("a place");
            let start = if at.is_empty() { "Shape: ".to_owned() } else { format!("Shape at {at}: ") };
            assert!(found.starts_with(&start), "{shape}: {found}");
            if let Some(message) = text(entry, "message") {
                assert_eq!(found, message, "{shape}");
            }
        }
    }

    /// Spec 6.8: a reader lists the shapes that use only columns its key sees, in every table they read.
    #[test]
    fn the_shapes_a_key_can_use() {
        let saved = |name: &str, table: Option<&str>, shape: &str| SavedShape {
            name: name.to_owned(),
            description: None,
            default: false,
            table: table.map(str::to_owned),
            shape: Json::parse(shape).unwrap(),
        };
        let link = r#"{"$rows":{"n":{"$from":"countries","$on":{"country":"country"},"$one":"people"}}}"#;
        let shapes = [
            saved("z ids", None, r#"{"$rows":"id"}"#),
            saved("balances", None, r#"{"$rows":"balance"}"#),
            saved("countries", Some("countries"), r#"{"$rows":"people"}"#),
            saved("linked", None, link),
            saved("towns", Some("towns"), r#"{"$rows":"id"}"#),
            saved("\u{1F600}", None, "{}"),
            saved("\u{FF5E}", None, "{}"),
        ];
        let names = |tables: &[(&str, Vec<Column>)]| usable(shapes.iter(), tables).into_iter().map(|s| s.name).collect::<Vec<_>>();
        let people = |with_balance: bool| {
            let mut columns = vec![column("id", Type::Int), column("country", Type::String)];
            if with_balance {
                columns.push(column("balance", Type::Decimal));
            }
            columns
        };
        let countries = |with_people: bool| {
            let mut columns = vec![column("country", Type::String)];
            if with_people {
                columns.push(column("people", Type::Int));
            }
            columns
        };
        // Every column: all but the shape of a table the file does not have, in the order of their names.
        let all = [("people", people(true)), ("countries", countries(true))];
        assert_eq!(names(&all), ["balances", "countries", "linked", "z ids", "\u{1F600}", "\u{FF5E}"]);
        // A key that does not see a column the shape's own table uses.
        assert_eq!(
            names(&[("people", people(false)), ("countries", countries(true))]),
            ["countries", "linked", "z ids", "\u{1F600}", "\u{FF5E}"]
        );
        // A key that does not see a column of the second table: not the shape that reads it, nor the one that links to it.
        assert_eq!(
            names(&[("people", people(true)), ("countries", countries(false))]),
            ["balances", "z ids", "\u{1F600}", "\u{FF5E}"]
        );
        // A shape with no table reads the first table, whatever its name: here the one with no id or balance.
        assert_eq!(
            names(&[("countries", countries(true)), ("people", people(true))]),
            ["countries", "linked", "\u{1F600}", "\u{FF5E}"]
        );
        assert!(names(&[]).is_empty());
    }

    #[test]
    fn xml_names_are_checked() {
        for name in ["item", "_a", "a.b-c_1", "A"] {
            assert!(xml_name(name), "{name}");
        }
        for name in ["", "1a", "-a", ".a", "a b", "é", "a:b"] {
            assert!(!xml_name(name), "{name}");
        }
    }

    /// Each sum is what the JavaScript library gives for the same values: exact, with the largest scale.
    #[test]
    fn decimals_are_summed_exactly() {
        let sums: [(&[&str], &str); 14] = [
            (&["1.0", "1.00", "1"], "3.00"),
            (&["-0.5", "0.50"], "0.00"),
            (&["-0.50", "0.5", "-100"], "-100.00"),
            (&["99.9", "0.1"], "100.0"),
            (&["-1", "1"], "0"),
            (&["0.001", "-1"], "-0.999"),
            (&["5", "-7.25", "2.25"], "0.00"),
            (&["99999999999999999999999999999.9", "0.1"], "100000000000000000000000000000.0"),
            (&["-0.0"], "0.0"),
            (&["0.05", "0.95"], "1.00"),
            (&["-3", "-4.5"], "-7.5"),
            (&["1000", "-999.99"], "0.01"),
            (&["-1000", "999.99"], "-0.01"),
            (&["0.000", "7"], "7.000"),
        ];
        for (values, expected) in sums {
            let mut sum = DecimalSum::default();
            values.iter().for_each(|value| sum.add(value));
            assert_eq!(sum.text(), expected, "{values:?}");
        }
    }

    #[test]
    fn aggregates_skip_nulls_and_floats_that_are_not_numbers() {
        let json = |aggregate: &Aggregate, column_type: Type| {
            let mut out = String::new();
            aggregate.json(&mut out, Some(&column("c", column_type)));
            out
        };
        let run = |op: Op, column_type: Type, values: &[Value]| {
            let mut aggregate = Aggregate::new(op, Some(column_type));
            values.iter().for_each(|value| aggregate.add(value));
            json(&aggregate, column_type)
        };
        let floats = [
            Value::Float(f64::NAN),
            Value::Null,
            Value::Float(1.5),
            Value::Float(-0.0),
            Value::Float(f64::NAN),
            Value::Float(0.0),
        ];
        assert_eq!(run(Op::Count, Type::Float, &floats), "6");
        assert_eq!(run(Op::Sum, Type::Float, &floats), "1.5");
        assert_eq!(run(Op::Min, Type::Float, &floats), "0"); // −0 came first, and 0 is not below it
        assert_eq!(run(Op::Max, Type::Float, &floats), "1.5");
        assert_eq!(run(Op::Sum, Type::Float, &[Value::Null, Value::Float(f64::NAN)]), "null");
        assert_eq!(run(Op::Sum, Type::Float, &[Value::Float(f64::INFINITY), Value::Float(1.0)]), "null");
        assert_eq!(run(Op::Max, Type::Float, &[Value::Float(f64::INFINITY), Value::Float(1.0)]), "null");
        assert_eq!(
            run(Op::Sum, Type::Int, &[Value::Int(i64::MAX), Value::Int(i64::MAX), Value::Null]),
            "18446744073709551614"
        );
        assert_eq!(run(Op::Sum, Type::Int, &[Value::Int(i64::MIN), Value::Int(i64::MIN)]), "-18446744073709551616");
        assert_eq!(run(Op::Sum, Type::Int, &[]), "null");
        assert_eq!(run(Op::Count, Type::Int, &[]), "0");
        // The first of equal values is kept: decimals are equal by value, and are written as they were stored.
        let decimals = ["1.50", "1.5", "-2.0", "-2"].map(|text| Value::Decimal(text.to_owned()));
        assert_eq!(run(Op::Min, Type::Decimal, &decimals), "-2.0");
        assert_eq!(run(Op::Max, Type::Decimal, &decimals), "1.50");
        let texts = ["b", "\u{1F600}", "\u{FF5E}", "a"].map(|text| Value::String(text.to_owned()));
        assert_eq!(run(Op::Min, Type::String, &texts), "\"a\"");
        assert_eq!(run(Op::Max, Type::String, &texts), "\"\u{FF5E}\""); // UTF-16 order: the emoji's surrogates come first
        assert_eq!(run(Op::Max, Type::Bool, &[Value::Bool(false), Value::Null, Value::Bool(true)]), "true");
        assert_eq!(
            run(Op::Min, Type::DateTime, &[Value::DateTime(86_400_000), Value::DateTime(0)]),
            "\"1970-01-01T00:00:00.000Z\""
        );
    }

    /// Spec 10.4: key parts are equal as in filters. Null is a key of its own.
    #[test]
    fn group_keys() {
        let key = |text: &str| KeyPart::of(&Value::Decimal(text.to_owned()));
        for (a, b) in [
            ("1.0", "1"),
            ("1.00", "1"),
            ("-0.50", "-0.5"),
            ("0", "-0"),
            ("-0.0", "0"),
            ("0.50", "0.5"),
            ("10.0", "10"),
            ("100", "100"),
        ] {
            assert_eq!(key(a), key(b), "{a} and {b}");
        }
        for (a, b) in [("1", "10"), ("0.5", "-0.5"), ("0.05", "0.5"), ("100", "1")] {
            assert_ne!(key(a), key(b), "{a} and {b}");
        }
        assert_eq!(KeyPart::of(&Value::Float(-0.0)), KeyPart::of(&Value::Float(0.0)));
        assert_eq!(KeyPart::of(&Value::Float(f64::NAN)), KeyPart::of(&Value::Float(-f64::NAN)));
        assert_ne!(KeyPart::of(&Value::Float(f64::NAN)), KeyPart::Null);
        assert_ne!(KeyPart::of(&Value::Float(1.0)), KeyPart::of(&Value::Float(1.5)));
        assert_eq!(KeyPart::of(&Value::Null), KeyPart::Null);
        assert_ne!(KeyPart::of(&Value::Bool(false)), KeyPart::Null);
        assert_ne!(KeyPart::of(&Value::String(String::new())), KeyPart::Null);
    }

    /// `$sort`: nulls first, then a float that is not a number, then values in their order; descending is the
    /// other way round.
    #[test]
    fn the_order_of_a_sort() {
        let layout = Layout::new(1, vec![0]);
        let sorted = |mut values: Vec<Value>, descending: bool| {
            values.sort_by(|a, b| {
                let (a, b) = (std::slice::from_ref(a), std::slice::from_ref(b));
                sort_order(&[(0, descending)], &Row { layout: &layout, values: a }, &Row { layout: &layout, values: b })
            });
            values
        };
        let floats = vec![
            Value::Float(2.0),
            Value::Null,
            Value::Float(f64::NAN),
            Value::Float(-1.0),
            Value::Float(f64::INFINITY),
        ];
        let text = |values: &[Value]| format!("{values:?}");
        assert_eq!(text(&sorted(floats.clone(), false)), "[Null, Float(NaN), Float(-1.0), Float(2.0), Float(inf)]");
        assert_eq!(text(&sorted(floats, true)), "[Float(inf), Float(2.0), Float(-1.0), Float(NaN), Null]");
        let decimals = ["10", "9.5", "-1", "9.50"].map(|text| Value::Decimal(text.to_owned())).to_vec();
        assert_eq!(
            text(&sorted(decimals, false)),
            r#"[Decimal("-1"), Decimal("9.5"), Decimal("9.50"), Decimal("10")]"#
        );
    }

    /// The first rows of a sorted list are the ones a sort of every row gives, in the same order, however few rows
    /// are held at a time.
    #[test]
    fn the_first_rows_of_a_sort_are_kept_without_holding_every_row() {
        let layout = Layout::new(2, vec![0, 1]);
        // Many rows that are equal in the sort, so that the order they were read in is what tells them apart.
        let rows: Vec<Vec<Value>> = (0..500i64)
            .map(|i| vec![if i % 11 == 0 { Value::Null } else { Value::Int((i * 7919) % 13) }, Value::Int(i)])
            .collect();
        for sort in [vec![(0, false)], vec![(0, true)], vec![(0, true), (1, true)]] {
            let mut all = rows.clone();
            all.sort_by(|a, b| sort_order(&sort, &Row { layout: &layout, values: a }, &Row { layout: &layout, values: b }));
            for limit in [0, 1, 3, 64, 499, 500, 501, usize::MAX] {
                for least in [1, 2, 7, 1024] {
                    let mut first = First::new(&sort, &layout, limit, least);
                    let mut most = 0;
                    for row in &rows {
                        first.add(row.clone());
                        most = most.max(first.rows.len());
                    }
                    assert!(most <= limit.saturating_mul(2).max(least), "{most} rows held for a limit of {limit}");
                    let expected: Vec<_> = all.iter().take(limit).collect();
                    assert_eq!(
                        format!("{:?}", first.rows()),
                        format!("{expected:?}"),
                        "sort {sort:?}, limit {limit}, hold {least}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_rows_a_groups_lists_read() {
        let columns = [column("id", Type::Int), column("country", Type::String)];
        let none = |_: &str| None;
        let read = |text: &str| rows_read(&compile(&columns, &Json::parse(text).unwrap(), &none).unwrap());
        assert_eq!(read(r#"{"country":"country","n":{"$count":true}}"#), Some(0));
        assert_eq!(
            read(r#"{"a":{"$rows":"id","$limit":3},"b":{"c":{"$rows":"id","$limit":5}},"d":{"$rows":"id","$limit":0}}"#),
            Some(5)
        );
        assert_eq!(read(r#"{"a":{"$rows":"id","$limit":3},"b":{"$rows":"id"}}"#), None);
        assert_eq!(read(r#"{"a":{"$rows":"id","$limit":3,"$sort":["id"]}}"#), None);
        assert_eq!(read(r#"{"a":{"$rows":"id","$limit":3,"$filter":{"id":{"gt":1}}}}"#), None);
        assert_eq!(read(r#"{"a":{"$rows":"id","$limit":3,"$groupBy":"country"}}"#), None);
    }

    #[test]
    fn a_limit_is_a_whole_number_however_it_is_written() {
        let columns = [column("id", Type::Int)];
        let none = |_: &str| None;
        let limit = |text: &str| match compile(&columns, &Json::parse(&format!(r#"{{"$rows":"id","$limit":{text}}}"#)).unwrap(), &none) {
            Ok(Node::List(list)) => list.limit,
            _ => panic!("{text}"),
        };
        assert_eq!(limit("5"), Some(5));
        assert_eq!(limit("5.0"), Some(5));
        assert_eq!(limit("0.5e1"), Some(5));
        assert_eq!(limit("0"), Some(0));
        assert_eq!(limit("1e30"), None); // too large to count: no limit
        assert_eq!(limit("18446744073709551615"), None);
    }

    /// Spec 5.4, 10.4: the JSON Schema (draft 2020-12) of a shape's output is the one the JavaScript library gives
    /// (`test/shape.test.js`, "JSON Schema of a shape") — the same keys, in the same order, and the same types.
    #[test]
    fn the_json_schema_of_a_shape() {
        let strict = |name: &str, column_type: Type| Column {
            nullable: false,
            ..column(name, column_type)
        };
        let columns = [
            column("client", Type::String),
            column("clientName", Type::String),
            column("date", Type::DateTime),
            column("amount", Type::Float),
            column("fee", Type::Decimal),
            column("units", Type::Int),
        ];
        let none = |_: &str| None;
        let shape = r#"{
            "statement": {"$meta": "title"},
            "clients": {"$rows": {"id": "client", "name": "clientName", "balance": {"$sum": "amount"}, "fees": {"$sum": "fee"},
                "transactions": {"$rows": {"date": "date", "amount": "amount"}, "$sort": ["date"]}}, "$groupBy": "client"},
            "total": {"$sum": "amount"}, "count": {"$count": true}, "units": {"$sum": "units"},
            "latest": {"$max": "date"}, "firstName": "clientName", "label": {"$value": "v1"}, "version": 2
        }"#;
        let result = schema(&columns, &Json::parse(shape).unwrap(), &none).unwrap();
        assert_eq!(
            result.get("$schema").and_then(Json::as_str),
            Some("https://json-schema.org/draft/2020-12/schema")
        );
        assert_eq!(result.get("additionalProperties"), Some(&Json::Bool(false)));
        // Every member is required, in the shape's order.
        let required: Vec<&str> = result
            .get("required")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert_eq!(
            required,
            ["statement", "clients", "total", "count", "units", "latest", "firstName", "label", "version"]
        );
        let properties = result.get("properties").unwrap();
        let at = |node: &Json, name: &str| node.get("properties").unwrap().get(name).unwrap().to_string();
        let client = properties.get("clients").unwrap().get("items").unwrap();
        assert_eq!(at(client, "id"), r#"{"type":["string","null"]}"#);
        assert_eq!(at(client, "balance"), r#"{"type":["number","null"]}"#);
        let transactions = client.get("properties").unwrap().get("transactions").unwrap().get("items").unwrap();
        assert_eq!(at(transactions, "date"), r#"{"type":["string","null"],"format":"date-time"}"#);
        assert_eq!(properties.get("count").unwrap().to_string(), r#"{"type":"integer","minimum":0}"#);
        assert_eq!(properties.get("units").unwrap().to_string(), r#"{"type":["integer","null"]}"#);
        assert_eq!(
            properties.get("latest").unwrap().to_string(),
            r#"{"type":["string","null"],"format":"date-time"}"#
        );
        assert_eq!(properties.get("firstName").unwrap().to_string(), r#"{"type":["string","null"]}"#);
        assert_eq!(properties.get("label").unwrap().to_string(), r#"{"const":"v1"}"#);
        assert_eq!(properties.get("version").unwrap().to_string(), r#"{"const":2}"#);
        assert_eq!(properties.get("statement").unwrap().to_string(), "{}"); // $meta allows any JSON

        // A column that is not nullable keeps its type inside a list; the root set may be empty, so there it is null.
        let strict_columns = [strict("id", Type::Int)];
        let root = schema(&strict_columns, &Json::parse(r#"{"ids": {"$rows": "id"}, "first": "id"}"#).unwrap(), &none).unwrap();
        assert_eq!(
            root.get("properties").unwrap().to_string(),
            r#"{"ids":{"type":"array","items":{"type":"integer"}},"first":{"type":["integer","null"]}}"#
        );
    }

    /// Spec 5.4: a list or object column is described in full — its items, and an object's fields with their own
    /// nullability — as the JavaScript library gives it.
    #[test]
    fn the_schema_of_a_list_and_object_column() {
        let field = |name: &str, column_type: Type, nullable: bool| Column {
            nullable,
            ..column(name, column_type)
        };
        let columns = [
            Column {
                item: Some(Box::new(field("", Type::String, false))),
                nullable: false,
                ..column("tags", Type::List)
            },
            Column {
                fields: vec![field("x", Type::Int, false), field("y", Type::Float, true)],
                nullable: true,
                ..column("point", Type::Object)
            },
        ];
        let none = |_: &str| None;
        // Inside a list, so a column's own nullability is all that wraps it.
        let result = schema(
            &columns,
            &Json::parse(r#"{"rows": {"$rows": {"tags": "tags", "point": "point"}}}"#).unwrap(),
            &none,
        )
        .unwrap();
        let item = result.get("properties").unwrap().get("rows").unwrap().get("items").unwrap();
        assert_eq!(
            item.get("properties").unwrap().get("tags").unwrap().to_string(),
            r#"{"type":"array","items":{"type":"string"}}"#
        );
        assert_eq!(
            item.get("properties").unwrap().get("point").unwrap().to_string(),
            r#"{"type":["object","null"],"properties":{"x":{"type":"integer"},"y":{"type":["number","null"]}},"required":["x","y"],"additionalProperties":false}"#
        );
    }
}
