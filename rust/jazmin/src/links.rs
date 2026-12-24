//! Links between a file's tables (spec 6.6, `docs/design/table-links.md`): declared once, in the file's metadata as
//! `jazmin.links` (names, tables and columns only, never values), so every tool knows them; and checked against the
//! rows. No format change: readers that don't know the member ignore it. As the JavaScript and .NET libraries do.

use std::cmp::Ordering;
use std::collections::HashSet;

use crate::error::{Error, Result};
use crate::json::Json;
use crate::reader::{Query, Reader, Table};
use crate::shape::KeyPart;
use crate::value::{Column, Value};
use crate::write_index::sort_order;

/// The metadata member that holds a file's links.
pub(crate) const LINKS_KEY: &str = "jazmin.links";

/// A link: each row of `from` refers to the row of `to` whose columns hold equal values, column by column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Its name: not empty, and no other link's.
    pub name: String,
    pub from: LinkSide,
    pub to: LinkSide,
}

/// One side of a link: a table (`""` for a file's single unnamed table) and its columns, as many on each side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSide {
    pub table: String,
    pub columns: Vec<String>,
}

/// How [`Reader::check_links`] walked a link's tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkMethod {
    /// Both tables are sorted by the link's columns: read side by side, holding almost nothing.
    Merge,
    /// The target table's keys are held, and the rows that link looked up.
    Hash,
}

impl LinkMethod {
    /// `"merge"` or `"hash"`, as the other libraries name it.
    pub fn name(self) -> &'static str {
        match self {
            LinkMethod::Merge => "merge",
            LinkMethod::Hash => "hash",
        }
    }
}

/// A link checked against the rows a reader sees.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkCheck {
    pub link: Link,
    /// The rows of `from`.
    pub rows: u64,
    /// Rows with an empty value in a link column: they link to nothing, and are not missing.
    pub empty: u64,
    /// Rows whose link finds no row.
    pub missing: u64,
    /// The link values of the first missing rows, at most the limit asked for.
    pub examples: Vec<Vec<Value>>,
    /// Target keys that more than one row of `to` has: a link should find one row.
    pub duplicate_targets: u64,
    /// The first such keys, at most the limit asked for.
    pub duplicate_examples: Vec<Vec<Value>>,
    pub method: LinkMethod,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

impl Link {
    /// Links as the metadata's `jazmin.links` holds them, and as the other libraries take them:
    /// `[{"name", "from": {"table", "columns"}, "to": {"table", "columns"}}]`, `table` `""` when not given. Checked for
    /// their shape (names given and not repeated, as many columns on each side), not against a file's tables.
    pub fn list_from_json(json: &Json) -> Result<Vec<Link>> {
        links_from_json(json)
    }

    /// Links as the metadata's `jazmin.links` holds them.
    pub fn list_json(links: &[Link]) -> Json {
        links_json(links)
    }
}

/// Links as JSON gives them, checked for their shape: names given and not repeated, column lists given and as long on
/// each side. The messages are the JavaScript library's.
pub(crate) fn links_from_json(json: &Json) -> Result<Vec<Link>> {
    let Some(list) = json.as_array() else {
        return Err(invalid("links must be an array of { name, from: { table, columns }, to: { table, columns } }"));
    };
    let links = list
        .iter()
        .enumerate()
        .map(|(i, link)| {
            if link.as_object().is_none() {
                return Err(invalid(format!("links[{i}] must be an object")));
            }
            let name = link.get("name").and_then(Json::as_str).filter(|name| !name.is_empty());
            let name = name.ok_or_else(|| invalid(format!("links[{i}] needs a name")))?.to_owned();
            let side = |what: &str| -> Result<LinkSide> {
                let side = link.get(what).filter(|side| side.as_object().is_some());
                let table = side.map(|side| side.get("table").unwrap_or(&Json::Null));
                let table = match table {
                    Some(Json::Null) => String::new(),
                    Some(Json::String(table)) => table.clone(),
                    _ => return Err(invalid(format!("Link '{name}': {what} needs {{ table, columns }}"))),
                };
                let columns = side.and_then(|side| side.get("columns")).and_then(Json::as_array);
                let columns = columns
                    .map(|columns| {
                        columns
                            .iter()
                            .map(|column| column.as_str().filter(|c| !c.is_empty()).map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or(None)
                    .unwrap_or_default();
                Ok(LinkSide { table, columns })
            };
            Ok(Link {
                from: side("from")?,
                to: side("to")?,
                name,
            })
        })
        .collect::<Result<Vec<Link>>>()?;
    check_shape(&links)?;
    Ok(links)
}

/// Each link has a name no other has, and column lists that are not empty and as long on each side.
pub(crate) fn check_shape(links: &[Link]) -> Result<()> {
    for (i, link) in links.iter().enumerate() {
        if link.name.is_empty() {
            return Err(invalid(format!("links[{i}] needs a name")));
        }
        if links[..i].iter().any(|other| other.name == link.name) {
            return Err(invalid(format!("Link '{}' is declared twice", link.name)));
        }
        for (what, side) in [("from", &link.from), ("to", &link.to)] {
            if side.columns.is_empty() || side.columns.iter().any(String::is_empty) {
                return Err(invalid(format!("Link '{}': {what}.columns: a non-empty list of column names", link.name)));
            }
        }
        if link.from.columns.len() != link.to.columns.len() {
            return Err(invalid(format!("Link '{}': from and to need as many columns", link.name)));
        }
    }
    Ok(())
}

/// Each link's tables and columns are in the file, and the columns it pairs have the same type.
pub(crate) fn check_definitions(links: &[Link], tables: &[(&str, &[Column])]) -> Result<()> {
    check_shape(links)?;
    let columns_of = |table: &str| tables.iter().find(|(name, _)| *name == table).map(|(_, columns)| *columns);
    for link in links {
        for (what, side) in [("from", &link.from), ("to", &link.to)] {
            let columns = columns_of(&side.table).ok_or_else(|| invalid(format!("Link '{}': {what} table '{}' isn't in the file", link.name, side.table)))?;
            if let Some(missing) = side.columns.iter().find(|name| !columns.iter().any(|column| column.name == **name)) {
                return Err(invalid(format!("Link '{}': table '{}' has no column '{missing}'", link.name, side.table)));
            }
        }
        let column = |side: &LinkSide, name: &str| {
            columns_of(&side.table)
                .and_then(|columns| columns.iter().find(|column| column.name == name))
                .expect("checked above")
        };
        for (a, b) in link.from.columns.iter().zip(&link.to.columns) {
            let (a, b) = (column(&link.from, a), column(&link.to, b));
            if a.column_type != b.column_type {
                return Err(invalid(format!(
                    "Link '{}': {}.{} is {} but {}.{} is {}",
                    link.name,
                    link.from.table,
                    a.name,
                    a.column_type.name(),
                    link.to.table,
                    b.name,
                    b.column_type.name()
                )));
            }
        }
    }
    Ok(())
}

/// Links as the metadata holds them.
pub(crate) fn links_json(links: &[Link]) -> Json {
    let text = |text: &str| Json::String(text.to_owned());
    let side = |side: &LinkSide| {
        Json::Object(vec![
            ("table".into(), text(&side.table)),
            ("columns".into(), Json::Array(side.columns.iter().map(|column| text(column)).collect())),
        ])
    };
    Json::Array(
        links
            .iter()
            .map(|link| {
                Json::Object(vec![
                    ("name".into(), text(&link.name)),
                    ("from".into(), side(&link.from)),
                    ("to".into(), side(&link.to)),
                ])
            })
            .collect(),
    )
}

/// The metadata with `links` in it: given, they replace the file's (none removes them); `None` leaves it as it is.
pub(crate) fn metadata_with(metadata: Option<&Json>, links: &[Link]) -> Json {
    let mut members: Vec<(String, Json)> = metadata
        .and_then(Json::as_object)
        .map(|members| members.iter().filter(|(name, _)| name != LINKS_KEY).cloned().collect())
        .unwrap_or_default();
    if !links.is_empty() {
        members.push((LINKS_KEY.into(), links_json(links)));
    }
    Json::Object(members)
}

/// The links a file declares: its metadata's `jazmin.links`. A list that is not well formed reads as none.
pub(crate) fn read_links(metadata: &Json) -> Vec<Link> {
    metadata
        .get(LINKS_KEY)
        .map_or_else(Vec::new, |links| links_from_json(links).unwrap_or_default())
}

impl Reader {
    /// The links the file declares between its tables (spec 6.6, the metadata's `jazmin.links`). A list that is not
    /// well formed reads as none.
    pub fn links(&self) -> Vec<Link> {
        read_links(self.metadata())
    }

    /// Each declared link checked against the rows this reader sees (a key, its own rows): the rows whose link finds
    /// nothing, with the first `limit` of them, and the target keys that repeat. Only the link columns are read, a
    /// chunk at a time: tables sorted by their link columns side by side, others with the target's keys held.
    pub fn check_links(&self, limit: usize) -> Result<Vec<LinkCheck>> {
        check_links(self, &self.links(), limit)
    }
}

/// Two keys in the order a sorted table has them (nulls first, text by its UTF-16 code units), column by column.
fn compare_keys(a: &[Value], b: &[Value]) -> Ordering {
    a.iter()
        .zip(b)
        .map(|(a, b)| sort_order(a, b))
        .find(|order| *order != Ordering::Equal)
        .unwrap_or(Ordering::Equal)
}

/// Each link checked against the rows `reader` sees: only the link columns are read. Tables sorted by their link
/// columns, in the plain text order, are read side by side; otherwise the target's keys are held.
pub(crate) fn check_links(reader: &Reader, links: &[Link], limit: usize) -> Result<Vec<LinkCheck>> {
    links.iter().map(|link| check_link(reader, link, limit)).collect()
}

fn check_link(reader: &Reader, link: &Link, limit: usize) -> Result<LinkCheck> {
    let from = reader.table(Some(&link.from.table))?;
    let to = reader.table(Some(&link.to.table))?;
    let mut result = LinkCheck {
        link: link.clone(),
        rows: 0,
        empty: 0,
        missing: 0,
        examples: Vec::new(),
        duplicate_targets: 0,
        duplicate_examples: Vec::new(),
        method: LinkMethod::Hash,
    };
    // A side may name a column twice, where a caller's select may not (spec 9.5): its rows are read with
    // `Table::start` and `Table::scan`, which give a column for each time it is named.
    let select = |side: &LinkSide| Query {
        select: Some(side.columns.clone()),
        ..Query::default()
    };
    // A shared file's table is read a partition at a time, so its rows are in order only within each.
    let shared = reader.is_shared();
    let in_link_order = |table: &Table, side: &LinkSide| !shared && table.sorted_by().starts_with(&side.columns) && !table.has_text_order();
    let note_missing = |result: &mut LinkCheck, key: Vec<Value>| {
        result.missing += 1;
        if result.examples.len() < limit {
            result.examples.push(key);
        }
    };
    let note_duplicate = |result: &mut LinkCheck, key: &[Value]| {
        result.duplicate_targets += 1;
        if result.duplicate_examples.len() < limit {
            result.duplicate_examples.push(key.to_vec());
        }
    };
    if in_link_order(&from, &link.from) && in_link_order(&to, &link.to) {
        // Both in link order: one pass over each, side by side, a chunk of each in memory.
        result.method = LinkMethod::Merge;
        let mut targets = Targets::new(&to, select(&link.to))?;
        // The last target key counted as repeating.
        let mut repeated: Option<Vec<Value>> = None;
        let mut advance = |targets: &mut Targets, result: &mut LinkCheck| -> Result<()> {
            let before = targets.current.take();
            targets.next()?;
            if let (Some(now), Some(before)) = (&targets.current, &before) {
                if compare_keys(now, before) == Ordering::Equal && repeated.as_ref().is_none_or(|seen| compare_keys(seen, now) != Ordering::Equal) {
                    note_duplicate(result, now);
                    repeated = Some(now.clone());
                }
            }
            Ok(())
        };
        let mut cursor = from.start(&select(&link.from), false)?;
        while let Some(rows) = from.next_rows(&mut cursor)? {
            for key in rows {
                result.rows += 1;
                if key.contains(&Value::Null) {
                    result.empty += 1;
                    continue;
                }
                while targets.current.as_ref().is_some_and(|target| compare_keys(target, &key) == Ordering::Less) {
                    advance(&mut targets, &mut result)?;
                }
                if targets.current.as_ref().is_none_or(|target| compare_keys(target, &key) != Ordering::Equal) {
                    note_missing(&mut result, key);
                }
            }
        }
        // The rest of the targets, for repeats.
        while targets.current.is_some() {
            advance(&mut targets, &mut result)?;
        }
    } else {
        let mut keys: HashSet<Vec<KeyPart>> = HashSet::new();
        let mut repeated: HashSet<Vec<KeyPart>> = HashSet::new();
        to.scan(&select(&link.to), false, |key| {
            let part: Vec<KeyPart> = key.iter().map(KeyPart::of).collect();
            if keys.contains(&part) {
                if repeated.insert(part) {
                    note_duplicate(&mut result, &key);
                }
            } else {
                keys.insert(part);
            }
        })?;
        from.scan(&select(&link.from), false, |key| {
            result.rows += 1;
            if key.contains(&Value::Null) {
                result.empty += 1;
            } else if !keys.contains(&key.iter().map(KeyPart::of).collect::<Vec<KeyPart>>()) {
                note_missing(&mut result, key);
            }
        })?;
    }
    Ok(result)
}

/// The target table's keys, one at a time, a chunk in memory.
struct Targets<'t> {
    table: &'t Table,
    cursor: crate::reader::Cursor,
    rows: std::vec::IntoIter<Vec<Value>>,
    current: Option<Vec<Value>>,
}

impl<'t> Targets<'t> {
    fn new(table: &'t Table, query: Query) -> Result<Targets<'t>> {
        let cursor = table.start(&query, false)?;
        let mut targets = Targets {
            table,
            cursor,
            rows: Vec::new().into_iter(),
            current: None,
        };
        targets.next()?;
        Ok(targets)
    }

    /// Moves to the next key: `current` is `None` after the last.
    fn next(&mut self) -> Result<()> {
        loop {
            if let Some(row) = self.rows.next() {
                self.current = Some(row);
                return Ok(());
            }
            match self.table.next_rows(&mut self.cursor)? {
                Some(rows) => self.rows = rows.into_iter(),
                None => {
                    self.current = None;
                    return Ok(());
                }
            }
        }
    }
}
