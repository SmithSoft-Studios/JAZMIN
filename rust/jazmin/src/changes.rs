//! Changes made through a document (spec 7.9): [`write_changes`] makes a change file from an open file, as its
//! document's viewer does; [`apply_changes`] writes one into the file, checking every change again and holding those
//! whose rows changed since the sender's copy. As the JavaScript and .NET libraries make and apply them, so a change
//! file one makes, another applies.
//!
//! In a file shared with access keys, an access key's holder makes change files sealed with its submission key, and
//! narrowed by its limit (spec 7.8, 7.9.1). Not yet in the core: applying them to a shared file.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::append::{append, Append};
use crate::error::{Error, Result};
use crate::json::Json;
use crate::reader::{OpenOptions, Query, Reader, Table};
use crate::shape::KeyPart;
use crate::update::{update, TableChanges, Update};
use crate::value::{datetime_text, Column, Type, Value};
use crate::writer::{WriteOptions, Writer};

const VERSION: u64 = 1;
const OP: &str = "jazmin.op";
const SET: &str = "jazmin.set";
const BEFORE: &str = "jazmin.before.";
const META: &str = "jazmin.changes";
/// Keys a query looks for at once when rows are found by key.
const FIND_BATCH: usize = 500;

/// The changes of one change file, each row a list of values by column name: `update` rows give the key and the
/// columns that change; `add` rows the key and the columns they set; `delete` rows the key alone.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    pub update: Vec<Vec<(String, Value)>>,
    pub add: Vec<Vec<(String, Value)>>,
    pub delete: Vec<Vec<(String, Value)>>,
}

/// How a change file is applied.
#[derive(Debug, Clone, Default)]
pub struct ApplyOptions {
    /// The file's key or its password: the change file is opened with it too.
    pub key: Option<String>,
    pub password: Option<String>,
    /// Apply the changes to rows that changed since the sender's copy, and added rows whose key exists, as well.
    pub overwrite: bool,
    /// Work out what would be done, and write nothing.
    pub dry_run: bool,
}

/// What applying a change file did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applied {
    /// The access key id of the sender: `None` in a file that is not shared.
    pub sender: Option<String>,
    /// Whether the change file was made on another file than this one (another file id): informative, as a rewrite
    /// gives a file a new id.
    pub file_changed: bool,
    pub updated: u64,
    pub added: u64,
    pub deleted: u64,
    /// Changes held, not applied: to rows that changed since the sender's copy, added keys that exist, and rows
    /// that are gone.
    pub conflicts: Vec<Conflict>,
    /// Changes the document does not allow.
    pub refused: Vec<Refusal>,
}

/// A change held, not applied.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// `update`, `add` or `delete`.
    pub op: String,
    /// The row's key, by column.
    pub key: Vec<(String, Value)>,
    pub kind: ConflictKind,
    /// With [`ConflictKind::Changed`]: the columns whose values differ from the sender's copy.
    pub columns: Vec<ChangedColumn>,
}

/// Why a change was held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    /// The row changed since the sender's copy.
    Changed,
    /// An added row's key is there already.
    Exists,
    /// The row is gone.
    Missing,
}

/// A column of a row that changed since the sender's copy.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangedColumn {
    pub name: String,
    /// The value the sender saw.
    pub before: Value,
    /// The value the sender wants: `None` for a row to delete.
    pub wanted: Option<Value>,
    /// The value in the file.
    pub now: Value,
}

/// A change the document does not allow.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub op: String,
    pub key: Vec<(String, Value)>,
    pub reason: String,
}

/// What a document may change (the package's `edit`), as the file has it.
struct Edit {
    table: Option<String>,
    key: Vec<String>,
    columns: Vec<String>,
    add: bool,
    delete: bool,
}

fn edit_of(reader: &Reader) -> Result<Option<Edit>> {
    let Some(package) = reader.package()? else {
        return Ok(None);
    };
    let Some(edit) = package.get("edit") else {
        return Ok(None);
    };
    let names = |member: &str| -> Vec<String> {
        edit.get(member)
            .and_then(Json::as_array)
            .map(|names| names.iter().filter_map(Json::as_str).map(str::to_owned).collect())
            .unwrap_or_default()
    };
    Ok(Some(Edit {
        table: edit.get("table").and_then(Json::as_str).map(str::to_owned),
        key: names("key"),
        columns: names("columns"),
        add: edit.get("add").and_then(Json::as_bool) == Some(true),
        delete: edit.get("delete").and_then(Json::as_bool) == Some(true),
    }))
}

/// What a key may send back (spec 7.9.1): the document's settings narrowed by the key's limit and the columns it sees.
struct Allowed {
    columns: Vec<String>,
    add: bool,
    delete: bool,
}

/// A key's limit (spec 7.9.1), read from what its slot holds: `Ok(None)` narrows nothing. A limit that is not well
/// formed, and in a file with limits a key without one, allow nothing: `Err(())`.
#[allow(clippy::type_complexity)]
fn read_limit(value: Option<&Json>, limits_file: bool) -> std::result::Result<Option<(Option<Vec<String>>, Option<bool>, Option<bool>)>, ()> {
    let Some(value) = value else {
        return if limits_file { Err(()) } else { Ok(None) };
    };
    let members = value.as_object().ok_or(())?;
    let (mut columns, mut add, mut delete) = (None, None, None);
    for (name, value) in members {
        match name.as_str() {
            "columns" => {
                let names = value.as_array().ok_or(())?;
                let mut list: Vec<String> = Vec::with_capacity(names.len());
                for name in names {
                    let name = name.as_str().filter(|name| !name.is_empty()).ok_or(())?;
                    if list.iter().any(|known| known == name) {
                        return Err(());
                    }
                    list.push(name.to_owned());
                }
                columns = Some(list);
            }
            "add" => add = Some(value.as_bool().ok_or(())?),
            "delete" => delete = Some(value.as_bool().ok_or(())?),
            _ => return Err(()),
        }
    }
    Ok((columns.is_some() || add.is_some() || delete.is_some()).then_some((columns, add, delete)))
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

/// A value as a message shows it.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) | Value::Decimal(text) => text.clone(),
        Value::DateTime(ms) => datetime_text(*ms),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_owned(),
        other => format!("{other:?}"),
    }
}

/// A key as a message shows it: `claim C-1, region A`.
fn show(key: &[(String, Value)]) -> String {
    key.iter().map(|(name, value)| format!("{name} {}", text(value))).collect::<Vec<_>>().join(", ")
}

fn key_of(values: &[Value]) -> Vec<KeyPart> {
    values.iter().map(KeyPart::of).collect()
}

/// A key's value as a filter takes it (spec 9): keys are string, int, decimal, datetime or bool columns.
fn literal(value: &Value) -> Result<Json> {
    Ok(match value {
        Value::String(text) | Value::Decimal(text) => Json::String(text.clone()),
        Value::Int(n) => Json::Number(n.to_string()),
        Value::DateTime(ms) => Json::Number(ms.to_string()),
        Value::Bool(b) => Json::Bool(*b),
        _ => return Err(invalid("A key is a string, int, decimal, datetime or bool value")),
    })
}

/// The filter of the rows with these keys.
fn keys_filter(names: &[String], keys: &[&Vec<Value>]) -> Result<Json> {
    if names.len() == 1 {
        let values = keys.iter().map(|key| literal(&key[0])).collect::<Result<Vec<_>>>()?;
        return Ok(Json::Object(vec![(
            names[0].clone(),
            Json::Object(vec![("in".to_owned(), Json::Array(values))]),
        )]));
    }
    let mut each = Vec::with_capacity(keys.len());
    for key in keys {
        let members = names
            .iter()
            .zip(key.iter())
            .map(|(name, value)| Ok((name.clone(), literal(value)?)))
            .collect::<Result<Vec<_>>>()?;
        each.push(Json::Object(members));
    }
    Ok(Json::Object(vec![("or".to_owned(), Json::Array(each))]))
}

/// The rows with these keys, by key, found with a filter a few hundred keys at a time (an index answers it when
/// the table has one).
fn find_by_keys(table: &Table, names: &[String], keys: &[Vec<Value>]) -> Result<HashMap<Vec<KeyPart>, Vec<Value>>> {
    let positions = names
        .iter()
        .map(|name| table.columns().iter().position(|column| column.name == *name))
        .collect::<Option<Vec<usize>>>()
        .ok_or_else(|| invalid("The file's table has not every key column of its document"))?;
    let mut seen = HashSet::new();
    let unique: Vec<&Vec<Value>> = keys.iter().filter(|key| seen.insert(key_of(key))).collect();
    let mut found = HashMap::new();
    for batch in unique.chunks(FIND_BATCH) {
        let query = Query {
            filter: Some(keys_filter(names, batch)?),
            ..Query::default()
        };
        for row in table.rows(&query)?.rows {
            let key: Vec<KeyPart> = positions.iter().map(|at| KeyPart::of(&row[*at])).collect();
            found.insert(key, row);
        }
    }
    Ok(found)
}

/// A column as a change file defines it: its name, type and whether it may be empty, at any depth.
fn definition(column: &Column, name: &str, nullable: bool) -> Column {
    Column {
        name: name.to_owned(),
        column_type: column.column_type,
        nullable,
        description: None,
        attributes: None,
        item: column.item.as_ref().map(|item| Box::new(definition(item, &item.name, item.nullable))),
        fields: column.fields.iter().map(|field| definition(field, &field.name, field.nullable)).collect(),
    }
}

/// Whether two columns hold the same type, at any depth (whether the column itself may be empty does not count).
fn same_type(a: &Column, b: &Column) -> bool {
    definition(a, "", true) == definition(b, "", true)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// One change of a call, checked: its operation, key and the values it sets.
struct Change {
    op: &'static str,
    key: Vec<(String, Value)>,
    values: Vec<(String, Value)>,
}

/// A call's changes, checked against what the document allows (`editable`: its columns this file has), in the order
/// they are made: added rows, then updates, then deletes.
fn change_list(changes: &Changes, edit: &Edit, editable: &[String], allowed: &Allowed) -> Result<Vec<Change>> {
    let mut out: Vec<Change> = Vec::new();
    let mut seen = HashSet::new();
    for (op, list) in [("add", &changes.add), ("update", &changes.update), ("delete", &changes.delete)] {
        if !list.is_empty() && op == "add" && !edit.add {
            return Err(invalid("This document doesn't allow adding rows"));
        }
        if !list.is_empty() && op == "delete" && !edit.delete {
            return Err(invalid("This document doesn't allow deleting rows"));
        }
        if !list.is_empty() && op == "add" && !allowed.add {
            return Err(invalid("This key can't add rows"));
        }
        if !list.is_empty() && op == "delete" && !allowed.delete {
            return Err(invalid("This key can't delete rows"));
        }
        for row in list {
            let mut key = Vec::with_capacity(edit.key.len());
            for name in &edit.key {
                match row.iter().rev().find(|(given, _)| given == name) {
                    Some((_, value)) if *value != Value::Null => key.push((name.clone(), value.clone())),
                    _ => return Err(invalid(format!("Changes: a row to {op} without its key column '{name}'"))),
                }
            }
            let mut values: Vec<(String, Value)> = Vec::new();
            for (name, value) in row {
                if edit.key.contains(name) {
                    continue;
                }
                if op == "delete" {
                    return Err(invalid(format!(
                        "Changes: give the rows to delete by their key only ('{name}' isn't a key column)"
                    )));
                }
                if !editable.contains(name) {
                    return Err(invalid(format!("Column '{name}' can't be changed through this document")));
                }
                if !allowed.columns.contains(name) {
                    return Err(invalid(format!("Column '{name}' can't be changed with this key")));
                }
                match values.iter_mut().find(|(given, _)| given == name) {
                    Some(given) => given.1 = value.clone(),
                    None => values.push((name.clone(), value.clone())),
                }
            }
            if op == "update" && values.is_empty() {
                return Err(invalid(format!("Changes: the update of {} changes nothing", show(&key))));
            }
            let values_of_key: Vec<Value> = key.iter().map(|(_, value)| value.clone()).collect();
            if !seen.insert(key_of(&values_of_key)) {
                return Err(invalid(format!("Changes: {} appears twice: one change per row", show(&key))));
            }
            out.push(Change { op, key, values });
        }
    }
    if out.is_empty() {
        return Err(invalid("No changes to save"));
    }
    Ok(out)
}

/// A change file (its bytes) for changes to `source`, an open file whose document allows them (the package's
/// `edit`). They are checked as far as the sender can: what the document allows, rows that are there (or, to add,
/// are not), the values' types; the values the sender saw are taken from `source`. A file with a key or a password
/// gives it, and the change file is sealed with it. In a file shared with access keys, `source` is opened with the
/// sender's access key: the change file is sealed with its submission key (spec 7.8), and holds only what its limit
/// lets it send (spec 7.9.1).
pub fn write_changes(source: &Reader, changes: &Changes, key: Option<&str>, password: Option<&str>) -> Result<Vec<u8>> {
    let edit = edit_of(source)?.ok_or_else(|| invalid("This file's document doesn't allow changes (it has no package.edit)"))?;
    // A shared file's change file is sealed with the sender's submission key, and its key may be limited.
    let (seal, sender, limit) = if source.is_shared() {
        let sender = source
            .sender()
            .ok_or_else(|| invalid("A shared file's owner changes it directly (update, append), not with a change file"))?;
        let submission = sender
            .submission
            .as_ref()
            .ok_or_else(|| invalid("This shared file has no submission keys yet (written before they existed): its owner adds them with any rewrite"))?;
        let limit = read_limit(sender.edit.as_ref(), source.has_edit_limits()?)
            .map_err(|_| invalid("This key's limits were lost: ask the file's owner to grant it again"))?;
        ((Some(crate::keys::key_text(submission)), None), Json::String(hex(&sender.key_id)), limit)
    } else {
        if source.is_encrypted() && key.is_none() && password.is_none() {
            return Err(invalid("Give the key or password the file opens with, to seal its changes with"));
        }
        ((key.map(str::to_owned), password.map(str::to_owned)), Json::Null, None)
    };
    let table = source.table(edit.table.as_deref())?;
    let columns = table.columns();
    let column = |name: &str| columns.iter().find(|column| column.name == name);
    for name in &edit.key {
        if column(name).is_none() {
            return Err(invalid(format!("The key column '{name}' isn't visible with this key")));
        }
    }
    let visible: Vec<String> = edit.columns.iter().filter(|name| column(name).is_some()).cloned().collect();
    let allowed = match &limit {
        None => Allowed {
            columns: visible.clone(),
            add: edit.add,
            delete: edit.delete,
        },
        Some((columns, add, delete)) => Allowed {
            columns: visible
                .iter()
                .filter(|name| columns.as_ref().is_none_or(|columns| columns.contains(name)))
                .cloned()
                .collect(),
            add: edit.add && *add != Some(false),
            delete: edit.delete && *delete != Some(false),
        },
    };
    if limit.is_some() && allowed.columns.is_empty() && !allowed.add && !allowed.delete {
        return Err(invalid("This key can't send changes to this document"));
    }
    let list = change_list(changes, &edit, &visible, &allowed)?;
    // The change file lists the columns this key may change.
    let editable = allowed.columns;
    let keys: Vec<Vec<Value>> = list.iter().map(|change| change.key.iter().map(|(_, value)| value.clone()).collect()).collect();
    let current = find_by_keys(&table, &edit.key, &keys)?;
    let at = |name: &str| columns.iter().position(|column| column.name == name).unwrap_or_default();

    let mut definitions = vec![
        Column {
            name: OP.into(),
            column_type: Type::String,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        },
        Column {
            name: SET.into(),
            column_type: Type::Json,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        },
    ];
    for name in &edit.key {
        let found = column(name).expect("checked above");
        definitions.push(definition(found, name, found.nullable));
    }
    for name in &editable {
        definitions.push(definition(column(name).expect("editable"), name, true));
    }
    for name in &editable {
        definitions.push(definition(column(name).expect("editable"), &format!("{BEFORE}{name}"), true));
    }
    let modified = if source.modified() != 0 { source.modified() } else { source.created() };
    let names = |list: &[String]| Json::Array(list.iter().map(|name| Json::String(name.clone())).collect());
    let meta = Json::Object(vec![
        ("version".into(), Json::Number(VERSION.to_string())),
        ("file".into(), Json::String(hex(&source.file_id()))),
        ("table".into(), Json::String(table.name().to_owned())),
        ("key".into(), names(&edit.key)),
        ("columns".into(), names(&editable)),
        ("sender".into(), sender),
        (
            "based".into(),
            Json::Object(vec![
                ("writtenAt".into(), Json::String(datetime_text(modified))),
                ("appendCount".into(), Json::Number(source.header().append_count.to_string())),
            ]),
        ),
    ]);
    let options = WriteOptions {
        metadata: Some(Json::Object(vec![(META.into(), meta)])),
        key: seal.0,
        password: seal.1,
        ..WriteOptions::default()
    };
    let mut writer = Writer::new(Vec::new(), definitions, &options)?;
    for (change, key) in list.iter().zip(&keys) {
        let now = current.get(&key_of(key));
        match (change.op, now) {
            ("add", Some(_)) => return Err(invalid(format!("A row with {} is already there: change it instead", show(&change.key)))),
            ("update" | "delete", None) => return Err(invalid(format!("No row with {} is visible with this key", show(&change.key)))),
            _ => {}
        }
        let mut row = vec![Value::String(change.op.to_owned())];
        row.push(if change.op == "delete" {
            Value::Null
        } else {
            Value::Json(names(&change.values.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>()))
        });
        row.extend(key.iter().cloned());
        let given = |name: &str| change.values.iter().find(|(given, _)| given == name).map(|(_, value)| value);
        for name in &editable {
            row.push(given(name).cloned().unwrap_or(Value::Null));
        }
        for name in &editable {
            let saw = change.op == "delete" || (change.op == "update" && given(name).is_some());
            row.push(match (saw, now) {
                (true, Some(now)) => now[at(name)].clone(),
                _ => Value::Null,
            });
        }
        writer.write_row(row)?;
    }
    writer.finish()
}

/// Applies a change file (its bytes) to the file at `path`, as its document allows changes now (the package's
/// `edit`). Rows changed since the sender's copy are held as conflicts, and so are added keys that exist and rows
/// that are gone; `overwrite` applies them too. Changes the document does not allow are refused. The rest is
/// appended to the file (spec 11.2), or, in a sorted table whose changed rows do not sort at its end, written by
/// rewriting the file (spec 11.1), which the core does not do yet for a file with stored files.
pub fn apply_changes(path: impl AsRef<Path>, change: &[u8], options: &ApplyOptions) -> Result<Applied> {
    let path = path.as_ref();
    let open = match (&options.key, &options.password) {
        (Some(_), Some(_)) => return Err(invalid("Give the file's key or its password, not both")),
        (Some(key), None) => OpenOptions::key(key.as_str()),
        (None, Some(password)) => OpenOptions::password(password.as_str()),
        (None, None) => OpenOptions::default(),
    };
    let (plan, edit, table_name, several) = {
        let target = Reader::open_path_with(path, &open)?;
        if target.is_shared() {
            return Err(Error::Unsupported(
                "The file is shared with access keys: applying its change files (with each key's submission key and grant) is not in the core yet".into(),
            ));
        }
        let edit = edit_of(&target)?.ok_or_else(|| invalid("The file doesn't take changes: its document has no package.edit"))?;
        let table = target.table(edit.table.as_deref())?;
        let changes = match Reader::open_with(change.to_vec(), &open) {
            Ok(changes) => changes,
            Err(Error::Key(_)) => return Err(invalid("The change file doesn't open with this file's key: it was made for another file")),
            Err(error) => return Err(error),
        };
        let plan = plan_changes(&target, &table, &changes, &edit, options.overwrite)?;
        (plan, edit, table.name().to_owned(), target.tables().len() > 1)
    };
    let Plan { upsert, remove, result } = plan;
    if options.dry_run || (upsert.is_empty() && remove.is_empty()) {
        return Ok(result);
    }
    let delete = if remove.is_empty() {
        None
    } else {
        let keys: Vec<&Vec<Value>> = remove.iter().collect();
        Some(keys_filter(&edit.key, &keys)?)
    };
    let appended = Append {
        table: several.then(|| table_name.clone()),
        upsert: upsert.clone(),
        key_columns: edit.key.clone(),
        delete: delete.clone(),
        key: options.key.clone(),
        password: options.password.clone(),
        ..Append::default()
    };
    match append(path, &appended) {
        Ok(_) => {}
        // A sorted table takes appended rows only at its end, and the refused append wrote nothing: the file is
        // written again with the rows in their place.
        Err(Error::Validation(message)) if message.contains("must sort at or after") => {
            let changes = TableChanges {
                upsert,
                key_columns: edit.key.clone(),
                delete,
                ..TableChanges::default()
            };
            let rewritten = update(
                path,
                &Update {
                    tables: vec![(table_name, changes)],
                    key: options.key.clone(),
                    password: options.password.clone(),
                    ..Update::default()
                },
            );
            if let Err(Error::Unsupported(why)) = rewritten {
                return Err(Error::Unsupported(format!(
                    "The changes put rows in the middle of the sorted table, which takes writing the file again: {why} (TASKS H-48). Nothing was written"
                )));
            }
            rewritten?;
        }
        Err(error) => return Err(error),
    }
    Ok(result)
}

/// What applying a change file does: the rows to write (whole) and the keys of the rows to delete, and the result.
struct Plan {
    upsert: Vec<Vec<Value>>,
    remove: Vec<Vec<Value>>,
    result: Applied,
}

fn plan_changes(target: &Reader, table: &Table, changes: &Reader, edit: &Edit, overwrite: bool) -> Result<Plan> {
    let meta = changes.metadata().get(META);
    if meta.and_then(|meta| meta.get("version")).and_then(Json::as_f64) != Some(VERSION as f64) {
        return Err(invalid("This is not a change file (version 1)"));
    }
    let meta = meta.expect("checked above");
    let key_json = |names: &[String]| Json::Array(names.iter().map(|name| Json::String(name.clone())).collect());
    let their_table = meta.get("table").and_then(Json::as_str).unwrap_or_default();
    let their_key = meta.get("key").cloned().unwrap_or(Json::Null);
    if their_table != table.name() || their_key != key_json(&edit.key) {
        return Err(invalid(format!(
            "The change file is for table '{their_table}' by {their_key}; this file's document changes '{}' by {}",
            table.name(),
            key_json(&edit.key)
        )));
    }
    let columns = table.columns();
    let change_table = changes.table(None)?;
    let change_columns = change_table.columns().to_vec();
    for column in &change_columns {
        if column.name == OP || column.name == SET {
            continue;
        }
        let base = column.name.strip_prefix(BEFORE).unwrap_or(&column.name);
        let mine = columns
            .iter()
            .find(|mine| mine.name == base)
            .ok_or_else(|| invalid(format!("The change file has a column '{base}' this file doesn't have")))?;
        if !same_type(mine, column) {
            return Err(invalid(format!(
                "Column '{base}' is {} in the change file, {} in this file",
                column.column_type.name(),
                mine.column_type.name()
            )));
        }
    }
    let in_change = |name: &str| change_columns.iter().position(|column| column.name == name);
    let in_table = |name: &str| columns.iter().position(|column| column.name == name);
    let may_write = |name: &str| edit.columns.iter().any(|column| column == name) && in_change(name).is_some();
    let null = Value::Null;
    let get = |row: &'_ [Value], name: &str| -> Value { in_change(name).map_or(Value::Null, |at| row[at].clone()) };

    let rows = change_table.rows(&Query::default())?.rows;
    let key_values = |row: &[Value]| -> Vec<Value> { edit.key.iter().map(|name| get(row, name)).collect() };
    let lookups: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| key_values(row))
        .filter(|key| key.iter().all(|value| *value != Value::Null))
        .collect();
    let current = find_by_keys(table, &edit.key, &lookups)?;
    let mut state: HashMap<Vec<KeyPart>, Option<Vec<Value>>> = current.iter().map(|(key, row)| (key.clone(), Some(row.clone()))).collect();
    let mut touched: Vec<Vec<KeyPart>> = Vec::new();
    let file = meta.get("file").and_then(Json::as_str).unwrap_or_default();
    let mut result = Applied {
        file_changed: file != hex(&target.file_id()),
        ..Applied::default()
    };

    for row in &rows {
        let op = match get(row, OP) {
            Value::String(op) => op,
            _ => String::new(),
        };
        let values = key_values(row);
        let key: Vec<(String, Value)> = edit.key.iter().cloned().zip(values.iter().cloned()).collect();
        let mut refuse = |reason: String| {
            result.refused.push(Refusal {
                op: op.clone(),
                key: key.clone(),
                reason,
            })
        };
        if !["add", "update", "delete"].contains(&op.as_str()) {
            refuse(format!("unknown operation '{op}'"));
            continue;
        }
        if values.contains(&Value::Null) {
            refuse("no key".into());
            continue;
        }
        if op == "add" && !edit.add {
            refuse("the document doesn't allow adding rows".into());
            continue;
        }
        if op == "delete" && !edit.delete {
            refuse("the document doesn't allow deleting rows".into());
            continue;
        }
        let set: Vec<String> = if op == "delete" {
            Vec::new()
        } else {
            let names = match get(row, SET) {
                Value::Json(Json::Array(names)) => names.iter().map(|name| name.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>(),
                _ => None,
            };
            let Some(names) = names else {
                refuse("no list of the columns it sets".into());
                continue;
            };
            names
        };
        if let Some(name) = set.iter().find(|name| !may_write(name)) {
            refuse(format!("column '{name}' can't be changed by this sender"));
            continue;
        }
        let text = key_of(&values);
        let now = state.get(&text).cloned().flatten();
        let changed_since = |names: &[String], now: &[Value]| -> Vec<ChangedColumn> {
            names
                .iter()
                .filter_map(|name| {
                    let here = now.get(in_table(name)?).unwrap_or(&null);
                    let before = get(row, &format!("{BEFORE}{name}"));
                    (*here != before).then(|| ChangedColumn {
                        name: name.clone(),
                        before,
                        wanted: (op != "delete").then(|| get(row, name)),
                        now: here.clone(),
                    })
                })
                .collect()
        };
        let conflict = |kind: ConflictKind, columns: Vec<ChangedColumn>| Conflict {
            op: op.clone(),
            key: key.clone(),
            kind,
            columns,
        };
        let mut touch = |state: &mut HashMap<Vec<KeyPart>, Option<Vec<Value>>>, next: Option<Vec<Value>>| {
            if !touched.contains(&text) {
                touched.push(text.clone());
            }
            state.insert(text.clone(), next);
        };
        if op == "update" || (op == "add" && now.is_some()) {
            let Some(now) = now else {
                result.conflicts.push(conflict(ConflictKind::Missing, Vec::new()));
                continue;
            };
            if op == "add" {
                if !overwrite {
                    result.conflicts.push(conflict(ConflictKind::Exists, Vec::new()));
                    continue;
                }
            } else {
                let changed = changed_since(&set, &now);
                if !changed.is_empty() && !overwrite {
                    result.conflicts.push(conflict(ConflictKind::Changed, changed));
                    continue;
                }
            }
            let mut next = now.clone();
            for name in &set {
                if let Some(at) = in_table(name) {
                    next[at] = get(row, name);
                }
            }
            touch(&mut state, Some(next));
            result.updated += 1;
        } else if op == "add" {
            let mut next = vec![Value::Null; columns.len()];
            for name in edit.key.iter().chain(&set) {
                if let Some(at) = in_table(name) {
                    next[at] = get(row, name);
                }
            }
            if let Some(empty) = columns.iter().zip(&next).find(|(column, value)| !column.nullable && **value == Value::Null) {
                refuse(format!("column '{}' can't be empty", empty.0.name));
                continue;
            }
            touch(&mut state, Some(next));
            result.added += 1;
        } else {
            let Some(now) = now else {
                result.conflicts.push(conflict(ConflictKind::Missing, Vec::new()));
                continue;
            };
            let saw: Vec<String> = edit
                .columns
                .iter()
                .filter(|name| in_change(&format!("{BEFORE}{name}")).is_some())
                .cloned()
                .collect();
            let changed = changed_since(&saw, &now);
            if !changed.is_empty() && !overwrite {
                result.conflicts.push(conflict(ConflictKind::Changed, changed));
                continue;
            }
            touch(&mut state, None);
            result.deleted += 1;
        }
    }

    let positions: Vec<usize> = edit.key.iter().filter_map(|name| in_table(name)).collect();
    let mut upsert = Vec::new();
    let mut remove = Vec::new();
    for text in &touched {
        match state.get(text).cloned().flatten() {
            Some(row) => upsert.push(row),
            None => {
                if let Some(row) = current.get(text) {
                    remove.push(positions.iter().map(|at| row[*at].clone()).collect());
                }
            }
        }
    }
    Ok(Plan { upsert, remove, result })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access;
    use crate::keys;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name)
    }

    fn test_key(name: &str) -> String {
        let keys = Json::parse(&std::fs::read_to_string(fixture("keys.json")).unwrap()).unwrap();
        keys.get(name).and_then(Json::as_str).unwrap().to_owned()
    }

    fn named(values: &[(&str, &str)]) -> Vec<(String, Value)> {
        values
            .iter()
            .map(|(name, value)| ((*name).to_owned(), Value::String((*value).into())))
            .collect()
    }

    /// A shared file's change file opens with the submission key the owner derives for the sender (spec 7.8), and
    /// names the sender by its key id.
    #[test]
    fn a_shared_files_change_file_is_sealed_with_the_senders_submission_key() {
        let file = fixture("edit-limits/js-edit-limits.jzm");
        let bob = Reader::open_path_with(&file, &OpenOptions::key(test_key("bob"))).unwrap();
        let changes = Changes {
            update: vec![named(&[("ack", "A-1"), ("ackAction", "acknowledged")])],
            ..Changes::default()
        };
        let made = write_changes(&bob, &changes, None, None).unwrap();
        assert!(matches!(Reader::open_with(made.clone(), &OpenOptions::default()), Err(Error::Key(_))));
        assert!(
            Reader::open_with(made.clone(), &OpenOptions::key(test_key("key"))).is_err(),
            "not with the owner key"
        );
        let owner = keys::parse_key(&test_key("key")).unwrap();
        let id = access::slot_id(keys::parse_any_key(&test_key("bob")).unwrap().secret());
        let submission = keys::key_text(&access::submission_key(&owner, &id));
        let opened = Reader::open_with(made, &OpenOptions::key(submission)).unwrap();
        let meta = opened.metadata().get(META).unwrap();
        assert_eq!(meta.get("sender").and_then(Json::as_str), Some(hex(&id).as_str()));
        assert_eq!(meta.get("columns"), Some(&Json::parse(r#"["ward","ackAction","ackNote"]"#).unwrap()));
        assert_eq!(meta.get("file").and_then(Json::as_str), Some(hex(&bob.file_id()).as_str()));
        // Sally's limit narrows the columns her change file lists.
        let sally = Reader::open_path_with(&file, &OpenOptions::key(test_key("sally"))).unwrap();
        let changes = Changes {
            update: vec![named(&[("ack", "A-3"), ("ackNote", "isolation started")])],
            ..Changes::default()
        };
        let made = write_changes(&sally, &changes, None, None).unwrap();
        let id = access::slot_id(keys::parse_any_key(&test_key("sally")).unwrap().secret());
        let opened = Reader::open_with(made, &OpenOptions::key(keys::key_text(&access::submission_key(&owner, &id)))).unwrap();
        let meta = opened.metadata().get(META).unwrap();
        assert_eq!(meta.get("columns"), Some(&Json::parse(r#"["ackNote"]"#).unwrap()));
        let table = opened.table(None).unwrap();
        let names: Vec<&str> = table.columns().iter().map(|column| column.name.as_str()).collect();
        assert_eq!(names, ["jazmin.op", "jazmin.set", "ack", "ackNote", "jazmin.before.ackNote"]);
    }

    #[test]
    fn a_limit_is_read_as_the_other_libraries_read_it() {
        let read = |text: &str, limits: bool| read_limit(Some(&Json::parse(text).unwrap()), limits);
        assert_eq!(read_limit(None, false), Ok(None));
        assert_eq!(read_limit(None, true), Err(()), "a key without a limit in a file with limits sends nothing");
        assert_eq!(read("{}", true), Ok(None));
        assert_eq!(read(r#"{"add":false}"#, false), Ok(Some((None, Some(false), None))));
        assert_eq!(
            read(r#"{"columns":["a","b"],"delete":true}"#, false),
            Ok(Some((Some(vec!["a".into(), "b".into()]), None, Some(true))))
        );
        for bad in [
            r#"null"#,
            r#"[]"#,
            r#"{"rows":[]}"#,
            r#"{"columns":"a"}"#,
            r#"{"columns":["a","a"]}"#,
            r#"{"columns":[""]}"#,
            r#"{"columns":[1]}"#,
            r#"{"add":1}"#,
            r#"{"delete":"no"}"#,
        ] {
            assert_eq!(read(bad, false), Err(()), "{bad}");
        }
    }
}
