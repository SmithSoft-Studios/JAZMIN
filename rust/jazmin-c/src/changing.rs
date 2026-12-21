//! Change files (spec 7.9): what a caller gives as JSON made into what the core takes, and what applying one did
//! made into JSON. The names are the JavaScript library's.

use jazmin::{value_text, Applied, ApplyOptions, Changes, Column, ConflictKind, Error, Json, OpenOptions, Reader, Type, Value};

use crate::request::{flag, json, members, object, string, whole};
use crate::{invalid, values};

/// The columns of the table that the file's document lets change: none when it lets nothing change.
fn edit_columns(reader: &Reader) -> Result<Vec<Column>, Error> {
    let package = reader.package()?;
    let Some(edit) = package.as_ref().and_then(|package| package.get("edit")) else {
        return Ok(Vec::new());
    };
    Ok(reader.table(edit.get("table").and_then(Json::as_str))?.columns().to_vec())
}

/// The changes `text` asks for: `{"update": [...], "add": [...], "delete": [...]}`, each a list of rows by column
/// name, with values of the columns of the table that `reader`'s document lets change. A name the table has not is
/// given as null: the core refuses it, as it does what the document does not allow.
pub fn changes(reader: &Reader, text: &str) -> Result<Changes, Error> {
    let name = "changes_json";
    let columns = edit_columns(reader)?;
    let mut changes = Changes::default();
    for (op, rows) in object(name, json(name, text)?, &["update", "add", "delete"])? {
        let Json::Array(rows) = rows else {
            return Err(invalid(format!("{name}: {op} is not a list of rows, each an object of values by column name")));
        };
        let into = match op.as_str() {
            "update" => &mut changes.update,
            "add" => &mut changes.add,
            _ => &mut changes.delete,
        };
        into.reserve(rows.len());
        for (at, row) in rows.into_iter().enumerate() {
            let Json::Object(given) = row else {
                return Err(invalid(format!("{name}: {op}[{at}] is not an object of values by column name")));
            };
            let mut named = Vec::with_capacity(given.len());
            for (column, value) in given {
                let value = match columns.iter().find(|known| known.name == column) {
                    // The column's name is the file's, not a value; the value is never repeated.
                    Some(known) => values::value(&format!("{name}: {op}[{at}].{column}"), known, &value, 0)?,
                    None => Value::Null,
                };
                named.push((column, value));
            }
            into.push(named);
        }
    }
    Ok(changes)
}

/// How a change file is applied, from the key and password given and `{"overwrite", "dryRun", "keyId", "receivedAt"}`.
pub fn apply_options(key: Option<&str>, password: Option<&str>, text: Option<&str>) -> Result<ApplyOptions, Error> {
    let name = "options_json";
    let mut options = ApplyOptions {
        key: key.map(str::to_owned),
        password: password.map(str::to_owned),
        ..ApplyOptions::default()
    };
    for (member, value) in members(name, text, &["overwrite", "dryRun", "keyId", "receivedAt"])? {
        match member.as_str() {
            "overwrite" => options.overwrite = flag(name, &member, &value)?,
            "dryRun" => options.dry_run = flag(name, &member, &value)?,
            "keyId" => options.key_id = Some(string(name, &member, value)?),
            _ => {
                let at = i64::try_from(whole(name, &member, &value)?);
                options.received_at = Some(at.map_err(|_| invalid(format!("{name}: {member} is not a time in milliseconds since 1970")))?);
            }
        }
    }
    Ok(options)
}

fn text(out: &mut String, given: &str) {
    out.push_str(&Json::String(given.to_owned()).to_string());
}

/// A row's key as an object by column name. A key column is a string, int, decimal, datetime or bool, whose JSON
/// form does not depend on what else the column says.
fn key(out: &mut String, plain: &Column, key: &[(String, Value)]) {
    out.push('{');
    for (at, (name, value)) in key.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        text(out, name);
        out.push(':');
        out.push_str(&value_text(plain, value));
    }
    out.push('}');
}

/// What applying a change file did, as JSON text: `{"sender", "fileChanged", "updated", "added", "deleted",
/// "conflicts": [{"op", "key", "kind", "columns": [{"name", "before", "wanted", "now"}]}], "refused": [{"op", "key",
/// "reason"}]}`. Values are as an export to JSON gives them (spec 10.1). `columns` are the columns of the table that
/// changes: a list's and an object's value is written with them, and other values need none.
pub fn applied(done: &Applied, columns: &[Column]) -> String {
    let plain = Column {
        name: String::new(),
        column_type: Type::String,
        nullable: true,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    let mut out = String::from("{\"sender\":");
    match &done.sender {
        Some(sender) => text(&mut out, sender),
        None => out.push_str("null"),
    }
    out.push_str(&format!(
        ",\"fileChanged\":{},\"updated\":{},\"added\":{},\"deleted\":{},\"conflicts\":[",
        done.file_changed, done.updated, done.added, done.deleted
    ));
    for (at, conflict) in done.conflicts.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        out.push_str("{\"op\":");
        text(&mut out, &conflict.op);
        out.push_str(",\"key\":");
        key(&mut out, &plain, &conflict.key);
        out.push_str(",\"kind\":");
        out.push_str(match conflict.kind {
            ConflictKind::Changed => "\"changed\"",
            ConflictKind::Exists => "\"exists\"",
            ConflictKind::Missing => "\"missing\"",
        });
        if conflict.kind == ConflictKind::Changed {
            out.push_str(",\"columns\":[");
            for (at, column) in conflict.columns.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                let of = columns.iter().find(|known| known.name == column.name).unwrap_or(&plain);
                out.push_str("{\"name\":");
                text(&mut out, &column.name);
                out.push_str(",\"before\":");
                out.push_str(&value_text(of, &column.before));
                out.push_str(",\"wanted\":");
                out.push_str(&column.wanted.as_ref().map_or("null".to_owned(), |wanted| value_text(of, wanted)));
                out.push_str(",\"now\":");
                out.push_str(&value_text(of, &column.now));
                out.push('}');
            }
            out.push(']');
        }
        out.push('}');
    }
    out.push_str("],\"refused\":[");
    for (at, refusal) in done.refused.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        out.push_str("{\"op\":");
        text(&mut out, &refusal.op);
        out.push_str(",\"key\":");
        key(&mut out, &plain, &refusal.key);
        out.push_str(",\"reason\":");
        text(&mut out, &refusal.reason);
        out.push('}');
    }
    out.push_str("]}");
    out
}

/// Applies a change file to the file at `path`, and gives what was done as JSON text.
pub fn apply(path: &str, change: &[u8], options: &ApplyOptions) -> Result<String, Error> {
    let done = jazmin::apply_changes(path, change, options)?;
    // A list or an object is written with its column's item and fields: read them from the file only when one is there.
    let nested = done.conflicts.iter().flat_map(|conflict| &conflict.columns).any(|column| {
        [Some(&column.before), column.wanted.as_ref(), Some(&column.now)]
            .into_iter()
            .flatten()
            .any(|value| matches!(value, Value::List(_) | Value::Object(_)))
    });
    let columns = if nested {
        let open = OpenOptions {
            key: options.key.clone(),
            password: options.password.clone(),
            ..OpenOptions::default()
        };
        edit_columns(&Reader::open_path_with(path, &open)?)?
    } else {
        Vec::new()
    };
    Ok(applied(&done, &columns))
}
