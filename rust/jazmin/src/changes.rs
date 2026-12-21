//! Changes made through a document (spec 7.9): [`write_changes`] makes a change file from an open file, as its
//! document's viewer does; [`apply_changes`] writes one into the file, checking every change again and holding those
//! whose rows changed since the sender's copy. As the JavaScript and .NET libraries make and apply them, so a change
//! file one makes, another applies.
//!
//! In a file shared with access keys, an access key's holder makes change files sealed with its submission key, and
//! narrowed by its limit (spec 7.8, 7.9.1); the owner applies them, the sender found by the submission key that
//! opens the change file, and each change checked against the sender's grant and limit.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::access;
use crate::append::{Append, Appending, WriterLock};
use crate::error::{Error, Result};
use crate::json::Json;
use crate::reader::{find_key, OpenOptions, Query, Reader, Table};
use crate::shape::KeyPart;
use crate::update::{TableChanges, Update, Updating};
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
    /// In a shared file: the access key id (16 hexadecimal digits) of the grant the change file came from, when the
    /// service that received it knows it. Otherwise each grant's submission key is tried.
    pub key_id: Option<String>,
    /// In a shared file: when the change file arrived, in milliseconds since 1970 (now when not given). A grant that
    /// expires takes only change files written and received at or before it expires.
    pub received_at: Option<i64>,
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
pub(crate) struct Edit {
    pub(crate) table: Option<String>,
    pub(crate) key: Vec<String>,
    pub(crate) columns: Vec<String>,
    pub(crate) add: bool,
    pub(crate) delete: bool,
}

pub(crate) fn edit_of(reader: &Reader) -> Result<Option<Edit>> {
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

/// What a limit narrows (spec 7.9.1): the columns, adding, deleting; `None` for each it leaves as the document has it.
pub(crate) type Narrowing = (Option<Vec<String>>, Option<bool>, Option<bool>);

/// A key's limit (spec 7.9.1), read from what its slot holds: `Ok(None)` narrows nothing. A limit that is not well
/// formed, and in a file with limits a key without one, allow nothing: `Err(())`.
pub(crate) fn read_limit(value: Option<&Json>, limits_file: bool) -> std::result::Result<Option<Narrowing>, ()> {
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
/// appended to the file (spec 11.2), or written by rewriting the file (spec 11.1): in a sorted table whose changed
/// rows do not sort at its end, and in a file the core does not append to yet, such as one with locks or masked
/// columns.
///
/// A file shared with access keys takes change files with its owner key (spec 7.8, 7.9): the sender is the grant
/// whose submission key opens the change file (`key_id` names it, else each grant's is tried on the change file's
/// header), its expiry is checked against when the change file was written and when it arrived (`received_at`),
/// and each change is refused outside the grant's partitions, its column groups and its limit (7.9.1).
///
/// One writer at a time: `<path>.lock` is held from before the file is read until the changes are written, so that no
/// other writer changes a row between the comparison and the write. A dry run writes nothing and takes no lock.
pub fn apply_changes(path: impl AsRef<Path>, change: &[u8], options: &ApplyOptions) -> Result<Applied> {
    let path = path.as_ref();
    let _lock = match options.dry_run {
        true => None,
        false => Some(WriterLock::take(path)?),
    };
    let open = match (&options.key, &options.password) {
        (Some(_), Some(_)) => return Err(invalid("Give the file's key or its password, not both")),
        (Some(key), None) => OpenOptions::key(key.as_str()),
        (None, Some(password)) => OpenOptions::password(password.as_str()),
        (None, None) => OpenOptions::default(),
    };
    let (plan, edit, table_name, several) = {
        let target = Reader::open_path_with(path, &open)?;
        if target.is_shared() && target.owner_append()?.is_none() {
            return Err(invalid("A shared file's changes are applied with its owner key"));
        }
        let edit = edit_of(&target)?.ok_or_else(|| invalid("The file doesn't take changes: its document has no package.edit"))?;
        let table = target.table(edit.table.as_deref())?;
        let (changes, sender) = if target.is_shared() {
            let (changes, sender) = shared_change_file(&target, &table, change, options)?;
            (changes, Some(sender))
        } else {
            match Reader::open_with(change.to_vec(), &open) {
                Ok(changes) => (changes, None),
                Err(Error::Key(_)) => return Err(invalid("The change file doesn't open with this file's key: it was made for another file")),
                Err(error) => return Err(error),
            }
        };
        let plan = plan_changes(&target, &table, &changes, &edit, sender.as_ref(), options.overwrite)?;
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
    let (key, password) = (options.key.as_deref(), options.password.as_deref());
    match Appending::open_holding(path, key, password, None).and_then(|file| file.apply(&appended)) {
        Ok(_) => {}
        // A sorted table takes appended rows only at its end, and some files the core does not append to yet. The
        // refused append wrote nothing: the file is written again, with the rows in their place.
        Err(error) if matches!(&error, Error::Unsupported(_)) || matches!(&error, Error::Validation(message) if message.contains("must sort at or after")) => {
            let changes = TableChanges {
                upsert,
                key_columns: edit.key.clone(),
                delete,
                ..TableChanges::default()
            };
            let update = Update {
                tables: vec![(table_name, changes)],
                key: options.key.clone(),
                password: options.password.clone(),
                ..Update::default()
            };
            let rewritten = Updating::open_holding(path, key, password, None).and_then(|file| file.apply(&update));
            if let Err(Error::Unsupported(why)) = rewritten {
                return Err(Error::Unsupported(format!(
                    "The changes take writing the file again: {why} (TASKS H-48). Nothing was written"
                )));
            }
            rewritten?;
        }
        Err(error) => return Err(error),
    }
    Ok(result)
}

/// The sender of a shared file's change file (spec 7.9): its grant as the owner directory has it, read for the table
/// the document edits.
struct SenderGrant {
    key_id: String,
    /// The partition column's place in the table, when it has one.
    partition_by: Option<usize>,
    /// The partitions granted, by name; `None` for every one.
    own: Option<HashSet<String>>,
    /// The columns of the column groups granted; `None` for every one.
    covered: Option<HashSet<String>>,
    limit: Limit,
}

/// A grant's limit (spec 7.9.1), as the owner directory has it.
enum Limit {
    /// What it narrows: the columns, adding, deleting (`None` for each it leaves as the document has it).
    Read(Option<Narrowing>),
    /// In a file with limits, a grant without one: it allows nothing.
    Lost,
    /// A limit that is not well formed: it allows nothing.
    Unreadable,
}

/// The name of the partition a partition column's value puts a row in (spec 7.6.2): the text, the digits of an
/// int, the empty text for null.
fn partition_name(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Int(n) => n.to_string(),
        Value::Null => String::new(),
        other => text(other),
    }
}

/// Opens a shared file's change file (spec 7.8, 7.9): with the submission key of the grant it names (`key_id`), or
/// of each grant in turn, tried on the change file's header alone. The grant must not have expired when the change
/// file was written, nor when it arrived. Gives the change file, opened, and its sender's grant.
fn shared_change_file(target: &Reader, table: &Table, change: &[u8], options: &ApplyOptions) -> Result<(Reader, SenderGrant)> {
    let owner_key = options
        .key
        .as_deref()
        .ok_or_else(|| invalid("A shared file's changes are applied with its owner key"))?;
    let master = crate::keys::parse_key(owner_key)?;
    let owner = target
        .owner_append()?
        .ok_or_else(|| invalid("A shared file's changes are applied with its owner key"))?;
    let directory = owner.directory.ok_or_else(|| invalid("The shared file has no owner directory"))?;
    let grants: &[Json] = directory.get("grants").and_then(Json::as_array).unwrap_or_default();
    let mut candidates = Vec::with_capacity(grants.len());
    for grant in grants {
        let text = grant
            .get("key")
            .and_then(Json::as_str)
            .ok_or_else(|| invalid("A grant of the owner directory has no key"))?;
        let id = access::slot_id(crate::keys::parse_any_key(text)?.secret());
        let id_text = crate::files::hex(&id);
        if options.key_id.as_ref().is_none_or(|wanted| wanted.eq_ignore_ascii_case(&id_text)) {
            candidates.push((grant, id, id_text));
        }
    }
    if let (Some(wanted), true) = (&options.key_id, candidates.is_empty()) {
        return Err(invalid(format!("Key {wanted} has no grant in this file: unknown or revoked")));
    }
    let submission: Vec<crate::crypto::Secret> = candidates.iter().map(|(_, id, _)| access::submission_key(&master, id)).collect();
    let Some(found) = find_key(change, &submission) else {
        return Err(invalid(
            "The change file doesn't open with the submission key of any key granted this file: it was made by a revoked key, for another file, or changed",
        ));
    };
    let (grant, _, key_id) = &candidates[found];
    let changes = Reader::open_with(change.to_vec(), &OpenOptions::key(crate::keys::key_text(&submission[found])))?;
    // A grant that expires: the change file must have been written, and have arrived, at or before it expires.
    let received = options.received_at.unwrap_or_else(crate::reader::now_ms);
    let written = if changes.modified() != 0 { changes.modified() } else { changes.created() };
    if let Some(problem) = expiry_problem(grant.get("expires"), received, written) {
        return Err(invalid(format!("Key {key_id}'s change file can't be applied: {problem}")));
    }
    let sender = sender_grant(grant, key_id.clone(), table, target.has_edit_limits()?);
    Ok((changes, sender))
}

/// Why a grant with this `expires` does not let a change file be applied (spec 7.9), or `None` when it does: the
/// change file must have been written, and have arrived, at or before the time. An `expires` that isn't a date
/// allows nothing, and one that isn't text is no date. `null` or none: the grant does not expire.
fn expiry_problem(expires: Option<&Json>, received: i64, written: i64) -> Option<String> {
    let expires = match expires {
        None | Some(Json::Null) => return None,
        Some(Json::String(text)) => text.as_str(),
        Some(other) => return Some(format!("its expiry {other} isn't a date")),
    };
    match crate::filter::parse_datetime(expires) {
        None => Some(format!("its expiry '{expires}' isn't a date")),
        Some(at) if received > at => Some(format!(
            "it arrived at {}, after the key's access expired at {expires}",
            datetime_text(received)
        )),
        Some(at) if written > at => Some(format!(
            "it was written at {}, after the key's access expired at {expires}",
            datetime_text(written)
        )),
        Some(_) => None,
    }
}

/// A grant of the owner directory (spec 7.6.5), read for the table the document edits: its partitions, the columns of
/// its column groups, and its limit (7.9.1).
fn sender_grant(grant: &Json, key_id: String, table: &Table, has_limits: bool) -> SenderGrant {
    let names = |value: Option<&Json>| -> Option<HashSet<String>> {
        match value {
            Some(Json::Array(names)) => Some(names.iter().filter_map(Json::as_str).map(str::to_owned).collect()),
            _ => None,
        }
    };
    let columns = table.columns();
    let covered = if grant.get("allColumns").and_then(Json::as_bool) == Some(true) || grant.get("columns").and_then(Json::as_str) == Some("*") {
        None
    } else {
        let mut groups = names(grant.get("columns")).unwrap_or_default();
        groups.extend(names(grant.get("maskedColumns")).unwrap_or_default());
        let mut covered = HashSet::new();
        for (group, places) in table.column_groups() {
            if groups.contains(&group) {
                covered.extend(places.iter().map(|at| columns[*at].name.clone()));
            }
        }
        Some(covered)
    };
    let partition_by = table
        .definition()
        .partition_by
        .as_ref()
        .and_then(|name| columns.iter().position(|column| column.name == *name));
    let limit = match (grant.get("edit"), read_limit(grant.get("edit"), has_limits)) {
        (_, Ok(limit)) => Limit::Read(limit),
        (Some(_), Err(())) => Limit::Unreadable,
        (None, Err(())) => Limit::Lost,
    };
    SenderGrant {
        key_id,
        partition_by,
        own: names(grant.get("rows")),
        covered,
        limit,
    }
}

/// What applying a change file does: the rows to write (whole) and the keys of the rows to delete, and the result.
struct Plan {
    upsert: Vec<Vec<Value>>,
    remove: Vec<Vec<Value>>,
    result: Applied,
}

fn plan_changes(target: &Reader, table: &Table, changes: &Reader, edit: &Edit, sender: Option<&SenderGrant>, overwrite: bool) -> Result<Plan> {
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
    // What the sender may touch (spec 7.9, 7.9.1): the document's columns, of the grant's column groups, and of its
    // limit; the rows of the grant's partitions.
    let limit = match sender.map(|sender| &sender.limit) {
        Some(Limit::Read(Some(limit))) => Some(limit),
        _ => None,
    };
    let may_write = |name: &str| {
        edit.columns.iter().any(|column| column == name)
            && in_change(name).is_some()
            && sender.and_then(|sender| sender.covered.as_ref()).is_none_or(|covered| covered.contains(name))
            && limit
                .and_then(|limit| limit.0.as_ref())
                .is_none_or(|columns| columns.iter().any(|column| column == name))
    };
    let partition = sender.and_then(|sender| Some((sender.partition_by?, sender.own.as_ref()?)));
    let owns = |row: &[Value]| partition.is_none_or(|(at, own)| own.contains(&partition_name(&row[at])));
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
        sender: sender.map(|sender| sender.key_id.clone()),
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
        match sender.map(|sender| &sender.limit) {
            Some(Limit::Unreadable) => {
                refuse("this sender's grant has a limit this library can't read".into());
                continue;
            }
            Some(Limit::Lost) => {
                refuse("this sender's limits were lost when an older release rewrote the file: grant the key again".into());
                continue;
            }
            _ => {}
        }
        if op == "add" && limit.and_then(|limit| limit.1) == Some(false) {
            refuse("this sender's grant doesn't allow adding rows".into());
            continue;
        }
        if op == "delete" && limit.and_then(|limit| limit.2) == Some(false) {
            refuse("this sender's grant doesn't allow deleting rows".into());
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
        // A row of a partition the grant doesn't cover, and a row moved to one (spec 7.9).
        if let (Some(now), Some((at, _))) = (&now, partition) {
            if !owns(now) {
                refuse(format!(
                    "the row is in partition '{}', which this sender isn't granted",
                    partition_name(&now[at])
                ));
                continue;
            }
        }
        if let Some((at, own)) = partition {
            let name = &columns[at].name;
            if set.contains(name) && !own.contains(&partition_name(&get(row, name))) {
                refuse(format!("partition '{}' isn't granted to this sender", partition_name(&get(row, name))));
                continue;
            }
        }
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
            // A value set in a column masked in some rows only replaces the row's value in either of its columns.
            for mask in table.mask_groups()?.filter(|mask| set.contains(&mask.column)) {
                if let Some(at) = mask.unmasked.as_ref().and_then(|name| in_table(name)) {
                    next[at] = Value::Null;
                }
            }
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
            // An added row without the partition column goes into the grant's partition when it has exactly one. A row
            // names its partition in the column it sets, or in its key when the partition column is one of the key's.
            if let Some(at) = sender.and_then(|sender| sender.partition_by) {
                if !set.contains(&columns[at].name) && !edit.key.contains(&columns[at].name) {
                    let only = sender.and_then(|sender| sender.own.as_ref()).filter(|own| own.len() == 1);
                    match only.and_then(|own| own.iter().next()) {
                        Some(name) if columns[at].column_type == Type::String => next[at] = Value::String(name.clone()),
                        _ => {
                            refuse(format!("an added row must name its partition ({})", columns[at].name));
                            continue;
                        }
                    }
                }
            }
            if !owns(&next) {
                let at = partition.map_or(0, |(at, _)| at);
                refuse(format!("partition '{}' isn't granted to this sender", partition_name(&next[at])));
                continue;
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

    fn column(name: &str, nullable: bool, column_type: Type) -> Column {
        Column {
            name: name.into(),
            column_type,
            nullable,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }
    }

    fn text(value: &str) -> Value {
        Value::String(value.into())
    }

    /// When Erin's grant expires in `shared_acks`.
    const EXPIRES: i64 = 4_000_000_000_000;

    /// A shared file of acknowledgements by ward, its notes in the column group `notes`, whose document takes
    /// changes: Bob is granted ward W1 and the default group only, Sally everything, Erin everything until
    /// `EXPIRES`.
    fn shared_acks(path: &Path) {
        let grant = |name: &str, rows: crate::writer::Granted, columns: crate::writer::Granted, expires: Option<i64>| crate::writer::Grant {
            key: test_key(name),
            rows,
            columns,
            expires,
            ..crate::writer::Grant::default()
        };
        let named = |names: &[&str]| crate::writer::Granted::Named(names.iter().map(|name| (*name).to_owned()).collect());
        let options = WriteOptions {
            key: Some(test_key("key")),
            package: Some(crate::writer::Package {
                edit: Some(crate::writer::EditSettings {
                    key: vec!["ack".into()],
                    columns: vec!["ward".into(), "ackAction".into(), "ackNote".into()],
                    add: Some(true),
                    delete: Some(true),
                    ..crate::writer::EditSettings::default()
                }),
                ..crate::writer::Package::default()
            }),
            access: Some(crate::writer::Access {
                partition_by: Some("ward".into()),
                column_groups: vec![crate::writer::ColumnGroup {
                    name: "notes".into(),
                    columns: vec!["ackNote".into()],
                }],
                grants: vec![
                    grant("bob", named(&["W1"]), named(&["*"]), None),
                    grant("sally", crate::writer::Granted::All, crate::writer::Granted::All, None),
                    grant("erin", crate::writer::Granted::All, crate::writer::Granted::All, Some(EXPIRES)),
                ],
                masks: Vec::new(),
            }),
            ..WriteOptions::default()
        };
        let columns = vec![
            column("ack", false, Type::String),
            column("ward", false, Type::String),
            column("ackAction", true, Type::String),
            column("ackNote", true, Type::String),
        ];
        let mut writer = Writer::new(std::fs::File::create(path).unwrap(), columns, &options).unwrap();
        for (ack, ward) in [("A-1", "W1"), ("A-2", "W1"), ("A-3", "W2")] {
            writer.write_row(vec![text(ack), text(ward), Value::Null, Value::Null]).unwrap();
        }
        writer.finish().unwrap();
    }

    /// A row of a hand-made change file: the operation, the columns it sets, the key, then ward, ackAction, ackNote.
    type Sent<'a> = (&'a str, &'a [&'a str], &'a str, [Option<&'a str>; 3]);

    /// A change file for `shared_acks` made by hand, as a sender that does not keep to its grant could make one:
    /// sealed with `name`'s submission key, written at `created`. Each row: the operation, the columns it sets,
    /// the key, then ward, ackAction and ackNote.
    fn sent(path: &Path, name: &str, created: Option<i64>, rows: &[Sent]) -> Vec<u8> {
        let target = Reader::open_path_with(path, &OpenOptions::key(test_key("key"))).unwrap();
        let owner = keys::parse_key(&test_key("key")).unwrap();
        let id = access::slot_id(keys::parse_any_key(&test_key(name)).unwrap().secret());
        let editable = ["ward", "ackAction", "ackNote"];
        let meta = format!(
            r#"{{"jazmin.changes": {{"version": 1, "file": "{}", "table": "{}", "key": ["ack"], "columns": ["ward", "ackAction", "ackNote"], "sender": "{}", "based": {{"writtenAt": 0, "appendCount": 0}}}}}}"#,
            hex(&target.file_id()),
            target.table(None).unwrap().name(),
            hex(&id)
        );
        let mut columns = vec![
            column(OP, false, Type::String),
            column(SET, true, Type::Json),
            column("ack", false, Type::String),
        ];
        let target_columns = target.table(None).unwrap().columns().to_vec();
        let type_of = |name: &str| target_columns.iter().find(|column| column.name == name).unwrap().column_type;
        columns.extend(editable.iter().map(|name| column(name, true, type_of(name))));
        columns.extend(editable.iter().map(|name| column(&format!("{BEFORE}{name}"), true, type_of(name))));
        let options = WriteOptions {
            key: Some(keys::key_text(&access::submission_key(&owner, &id))),
            metadata: Some(Json::parse(&meta).unwrap()),
            created,
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(Vec::new(), columns, &options).unwrap();
        for (op, set, ack, values) in rows {
            let set = Json::Array(set.iter().map(|name| Json::String((*name).into())).collect());
            let mut row = vec![text(op), Value::Json(set), text(ack)];
            row.extend(values.iter().map(|value| value.map_or(Value::Null, text)));
            // What the sender saw: the row as `shared_acks` writes it.
            let ward = match *ack {
                "A-1" | "A-2" => text("W1"),
                "A-3" => text("W2"),
                _ => Value::Null,
            };
            row.extend([ward, Value::Null, Value::Null]);
            writer.write_row(row).unwrap();
        }
        writer.finish().unwrap()
    }

    fn owner_options() -> ApplyOptions {
        ApplyOptions {
            key: Some(test_key("key")),
            ..ApplyOptions::default()
        }
    }

    fn refusal(op: &str, ack: &str, reason: &str) -> Refusal {
        Refusal {
            op: op.into(),
            key: vec![("ack".into(), text(ack))],
            reason: reason.into(),
        }
    }

    /// The sender is the grant whose submission key opens the change file (spec 7.8), and may change only the rows
    /// of its partitions and the columns of its column groups (7.9). An added row without its partition goes into
    /// the grant's one partition.
    #[test]
    fn a_shared_files_changes_keep_to_the_senders_grant() {
        let path = std::env::temp_dir().join(format!("jazmin-shared-changes-{}.jzm", std::process::id()));
        shared_acks(&path);
        let change = sent(
            &path,
            "bob",
            None,
            &[
                ("update", &["ackAction"], "A-1", [None, Some("seen"), None]),
                ("update", &["ackNote"], "A-1", [None, None, Some("a note")]),
                ("update", &["ackAction"], "A-3", [None, Some("seen"), None]),
                ("update", &["ward"], "A-2", [Some("W2"), None, None]),
                ("add", &["ackAction"], "A-8", [None, Some("new"), None]),
                ("add", &["ward"], "A-9", [Some("W2"), None, None]),
                ("delete", &[], "A-2", [None, None, None]),
            ],
        );
        let bob = access::slot_id(keys::parse_any_key(&test_key("bob")).unwrap().secret());
        let done = apply_changes(&path, &change, &owner_options()).unwrap();
        assert_eq!(done.sender, Some(hex(&bob)));
        assert_eq!((done.updated, done.added, done.deleted), (1, 1, 1));
        assert_eq!(
            done.refused,
            [
                refusal("update", "A-1", "column 'ackNote' can't be changed by this sender"),
                refusal("update", "A-3", "the row is in partition 'W2', which this sender isn't granted"),
                refusal("update", "A-2", "partition 'W2' isn't granted to this sender"),
                refusal("add", "A-9", "partition 'W2' isn't granted to this sender"),
            ]
        );
        let owner = Reader::open_path_with(&path, &OpenOptions::key(test_key("key"))).unwrap();
        owner.verify().unwrap();
        let mut rows = owner.table(None).unwrap().rows(&Query::default()).unwrap().rows;
        rows.sort_by_key(|row| text_of(&row[0]));
        assert_eq!(
            rows,
            [
                vec![text("A-1"), text("W1"), text("seen"), Value::Null],
                vec![text("A-3"), text("W2"), Value::Null, Value::Null],
                vec![text("A-8"), text("W1"), text("new"), Value::Null],
            ]
        );
        // A key with every partition names the partition of a row it adds.
        let change = sent(&path, "sally", None, &[("add", &["ackAction"], "A-7", [None, Some("x"), None])]);
        let done = apply_changes(&path, &change, &owner_options()).unwrap();
        assert_eq!(done.refused, [refusal("add", "A-7", "an added row must name its partition (ward)")]);
        let _ = std::fs::remove_file(&path);
    }

    /// Who may apply, and which change files are taken (spec 7.8, 7.9): the owner key; a change file that opens with
    /// a grant's submission key, the one named when `key_id` names it; written and received at or before the grant
    /// expires.
    #[test]
    fn a_shared_files_change_file_is_taken_from_a_granted_key_only() {
        let path = std::env::temp_dir().join(format!("jazmin-shared-senders-{}.jzm", std::process::id()));
        shared_acks(&path);
        let before = std::fs::read(&path).unwrap();
        let rows: &[Sent] = &[("update", &["ackAction"], "A-3", [None, Some("seen"), None])];
        let refused = |change: &[u8], options: &ApplyOptions| match apply_changes(&path, change, options) {
            Err(Error::Validation(message)) => message,
            other => panic!("{other:?}"),
        };
        let change = sent(&path, "erin", None, rows);
        let with_bob = ApplyOptions {
            key: Some(test_key("bob")),
            ..ApplyOptions::default()
        };
        assert_eq!(refused(&change, &with_bob), "A shared file's changes are applied with its owner key");
        let erin = hex(&access::slot_id(keys::parse_any_key(&test_key("erin")).unwrap().secret()));
        let sally = hex(&access::slot_id(keys::parse_any_key(&test_key("sally")).unwrap().secret()));
        let named = |key_id: &str| ApplyOptions {
            key_id: Some(key_id.into()),
            ..owner_options()
        };
        assert_eq!(
            refused(&change, &named("0000000000000000")),
            "Key 0000000000000000 has no grant in this file: unknown or revoked"
        );
        let not_opened =
            "The change file doesn't open with the submission key of any key granted this file: it was made by a revoked key, for another file, or changed";
        assert_eq!(refused(&change, &named(&sally)), not_opened, "Sally's key does not open Erin's change file");
        // Carol has no grant in this file: her submission key is not tried.
        assert_eq!(refused(&sent(&path, "carol", None, rows), &owner_options()), not_opened);
        // Erin's grant expires: a change file received, or written, after that is refused.
        let late = ApplyOptions {
            received_at: Some(EXPIRES + 1),
            ..owner_options()
        };
        assert_eq!(
            refused(&change, &late),
            format!(
                "Key {erin}'s change file can't be applied: it arrived at {}, after the key's access expired at {}",
                datetime_text(EXPIRES + 1),
                datetime_text(EXPIRES)
            )
        );
        let written_late = sent(&path, "erin", Some(EXPIRES + 1), rows);
        let on_time = ApplyOptions {
            received_at: Some(EXPIRES),
            ..owner_options()
        };
        assert_eq!(
            refused(&written_late, &on_time),
            format!(
                "Key {erin}'s change file can't be applied: it was written at {}, after the key's access expired at {}",
                datetime_text(EXPIRES + 1),
                datetime_text(EXPIRES)
            )
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "nothing was written");
        // At the moment it expires, and named by its key id, it is taken.
        let done = apply_changes(
            &path,
            &change,
            &ApplyOptions {
                key_id: Some(erin.to_uppercase()),
                ..on_time
            },
        )
        .unwrap();
        assert_eq!((done.sender, done.updated), (Some(erin), 1));
        let _ = std::fs::remove_file(&path);
    }

    /// An `expires` of the owner directory that isn't a date allows nothing (spec 7.9), whatever its JSON type.
    #[test]
    fn an_expiry_that_is_not_a_date_allows_nothing() {
        let problem = |text: &str| expiry_problem(Json::parse(text).as_ref(), 10, 5);
        assert_eq!(expiry_problem(None, 10, 5), None);
        assert_eq!(problem("null"), None);
        assert_eq!(problem(r#""2099-01-01T00:00:00.000Z""#), None);
        for bad in ["1700000000000", "4070908800000", "true", "false", "0", "[]", "{}", r#""soon""#, r#""""#] {
            assert!(problem(bad).is_some_and(|why| why.contains("isn't a date")), "{bad}");
        }
        assert!(problem(r#""1970-01-01T00:00:00.007Z""#).unwrap().starts_with("it arrived at "));
        let written_late = expiry_problem(Json::parse(r#""1970-01-01T00:00:00.007Z""#).as_ref(), 6, 8);
        assert!(written_late.unwrap().starts_with("it was written at "));
    }

    /// A row whose partition column is null is in the partition named by the empty text (spec 7.6.2, 7.9): a grant
    /// of that partition covers it, and a grant of another does not.
    #[test]
    fn a_null_partition_value_is_the_partition_named_by_the_empty_text() {
        let path = std::env::temp_dir().join(format!("jazmin-shared-null-{}.jzm", std::process::id()));
        let grant = |name: &str, rows: &[&str]| crate::writer::Grant {
            key: test_key(name),
            rows: crate::writer::Granted::Named(rows.iter().map(|row| (*row).to_owned()).collect()),
            columns: crate::writer::Granted::All,
            ..crate::writer::Grant::default()
        };
        let options = WriteOptions {
            key: Some(test_key("key")),
            package: Some(crate::writer::Package {
                edit: Some(crate::writer::EditSettings {
                    key: vec!["ack".into()],
                    columns: vec!["ackAction".into()],
                    ..crate::writer::EditSettings::default()
                }),
                ..crate::writer::Package::default()
            }),
            access: Some(crate::writer::Access {
                partition_by: Some("ward".into()),
                grants: vec![grant("bob", &[""]), grant("sally", &["W1"])],
                ..crate::writer::Access::default()
            }),
            ..WriteOptions::default()
        };
        let columns = vec![
            column("ack", false, Type::String),
            column("ward", true, Type::String),
            column("ackAction", true, Type::String),
            column("ackNote", true, Type::String),
        ];
        let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns, &options).unwrap();
        writer.write_row(vec![text("A-1"), Value::Null, Value::Null, Value::Null]).unwrap();
        writer.write_row(vec![text("A-2"), text("W1"), Value::Null, Value::Null]).unwrap();
        writer.finish().unwrap();
        // `sent` gives what the sender saw of ward as `shared_acks` has it: A-1 in W1, which this file does not
        // have, so the change sets ackAction alone, which is checked against what was seen of it.
        let update = |name: &str| sent(&path, name, None, &[("update", &["ackAction"], "A-1", [None, Some("seen"), None])]);
        let done = apply_changes(&path, &update("sally"), &owner_options()).unwrap();
        assert_eq!(
            done.refused,
            [refusal("update", "A-1", "the row is in partition '', which this sender isn't granted")]
        );
        let done = apply_changes(&path, &update("bob"), &owner_options()).unwrap();
        assert_eq!((done.updated, done.refused.len()), (1, 0));
        let _ = std::fs::remove_file(&path);
    }

    /// What a grant covers (spec 7.6.5, 7.6.8, 7.9.1): the columns of the groups in `columns` and `maskedColumns`,
    /// every column with `"*"` or `allColumns`; a limit that can't be read, or is missing in a file with limits,
    /// allows nothing.
    #[test]
    fn a_grant_is_read_for_the_table_the_document_edits() {
        let path = std::env::temp_dir().join(format!("jazmin-shared-grant-{}.jzm", std::process::id()));
        shared_acks(&path);
        let owner = Reader::open_path_with(&path, &OpenOptions::key(test_key("key"))).unwrap();
        let table = owner.table(None).unwrap();
        let read = |grant: &str, limits: bool| sender_grant(&Json::parse(grant).unwrap(), "id".into(), &table, limits);
        let covered = |grant: &str| -> Option<Vec<String>> {
            read(grant, false).covered.map(|covered| {
                let mut names: Vec<String> = covered.into_iter().collect();
                names.sort();
                names
            })
        };
        let all = ["ack", "ackAction", "ackNote", "ward"].map(String::from).to_vec();
        assert_eq!(covered(r#"{"columns": ["*"]}"#), Some(all[..2].iter().chain(&all[3..]).cloned().collect()));
        assert_eq!(covered(r#"{"columns": ["notes"]}"#), Some(vec!["ackNote".to_owned()]));
        assert_eq!(covered(r#"{"columns": ["*"], "maskedColumns": ["notes"]}"#), Some(all.clone()));
        assert_eq!(covered(r#"{"columns": ["*"], "allColumns": true}"#), None);
        assert_eq!(covered(r#"{"columns": "*"}"#), None);
        let grant = read(r#"{"rows": ["W1", "W2"]}"#, false);
        assert_eq!((grant.partition_by, grant.own.map(|own| own.len())), (Some(1), Some(2)));
        assert_eq!(read(r#"{"rows": "*"}"#, false).own, None);
        assert!(matches!(read("{}", false).limit, Limit::Read(None)));
        assert!(matches!(read("{}", true).limit, Limit::Lost));
        assert!(matches!(read(r#"{"edit": 5}"#, true).limit, Limit::Unreadable));
        assert!(matches!(read(r#"{"edit": {"columns": [1]}}"#, false).limit, Limit::Unreadable));
        assert!(matches!(
            read(r#"{"edit": {"add": false}}"#, true).limit,
            Limit::Read(Some((None, Some(false), None)))
        ));
        let _ = std::fs::remove_file(&path);
    }

    /// An added row without its partition column goes into the grant's partition only when the grant has one and the
    /// column is text (spec 7.9): with two partitions, or an int column, it is refused.
    #[test]
    fn an_added_row_takes_the_grants_partition_only_when_there_is_one_to_take() {
        let path = std::env::temp_dir().join(format!("jazmin-shared-add-{}.jzm", std::process::id()));
        for ward_type in [Type::String, Type::Int] {
            let grant = |name: &str, rows: &[&str]| crate::writer::Grant {
                key: test_key(name),
                rows: crate::writer::Granted::Named(rows.iter().map(|row| (*row).to_owned()).collect()),
                columns: crate::writer::Granted::All,
                ..crate::writer::Grant::default()
            };
            let options = WriteOptions {
                key: Some(test_key("key")),
                package: Some(crate::writer::Package {
                    edit: Some(crate::writer::EditSettings {
                        key: vec!["ack".into()],
                        columns: vec!["ackAction".into()],
                        add: Some(true),
                        ..crate::writer::EditSettings::default()
                    }),
                    ..crate::writer::Package::default()
                }),
                access: Some(crate::writer::Access {
                    partition_by: Some("ward".into()),
                    grants: vec![grant("bob", &["1"]), grant("sally", &["1", "2"])],
                    ..crate::writer::Access::default()
                }),
                ..WriteOptions::default()
            };
            let columns = vec![
                column("ack", false, Type::String),
                column("ward", false, ward_type),
                column("ackAction", true, Type::String),
                column("ackNote", true, Type::String),
            ];
            let ward = |n: i64| if ward_type == Type::Int { Value::Int(n) } else { text(&n.to_string()) };
            let mut writer = Writer::new(std::fs::File::create(&path).unwrap(), columns, &options).unwrap();
            writer.write_row(vec![text("A-1"), ward(1), Value::Null, Value::Null]).unwrap();
            writer.write_row(vec![text("A-2"), ward(2), Value::Null, Value::Null]).unwrap();
            writer.finish().unwrap();
            let add = |name: &str| sent(&path, name, None, &[("add", &["ackAction"], "A-5", [None, Some("new"), None])]);
            let done = apply_changes(&path, &add("sally"), &owner_options()).unwrap();
            assert_eq!(
                done.refused,
                [refusal("add", "A-5", "an added row must name its partition (ward)")],
                "{ward_type:?}"
            );
            let done = apply_changes(&path, &add("bob"), &owner_options()).unwrap();
            if ward_type == Type::String {
                assert_eq!((done.added, done.refused.len()), (1, 0));
                let owner = Reader::open_path_with(&path, &OpenOptions::key(test_key("key"))).unwrap();
                let rows = owner.table(None).unwrap().rows(&Query::default()).unwrap().rows;
                assert!(rows.contains(&vec![text("A-5"), text("1"), text("new"), Value::Null]));
            } else {
                assert_eq!(
                    done.refused,
                    [refusal("add", "A-5", "an added row must name its partition (ward)")],
                    "{ward_type:?}"
                );
            }
        }
        let _ = std::fs::remove_file(&path);
    }

    fn text_of(value: &Value) -> String {
        match value {
            Value::String(text) => text.clone(),
            other => panic!("{other:?}"),
        }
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
