//! Who a shared file is shared with, as a reader says it (spec 7.6.5): never a key, and nothing a key can be made
//! from. A grant is named by its key's id, which is what [`crate::access_key_id`] gives for a key.

use crate::changes::read_limit;
use crate::json::Json;
use crate::writer::{EditLimit, Granted};
use crate::{Error, Result};

/// One grant of a shared file, as its owner reads it (spec 7.6.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantInfo {
    /// The id of the grant's access key, as 16 hexadecimal digits: not the key.
    pub key_id: String,
    /// The partitions whose rows the key opens.
    pub rows: Granted,
    /// The column groups the key opens, the groups of its masked columns among them.
    pub columns: Granted,
    pub label: Option<String>,
    /// An online key: it opens the file only with an unlock token (spec 7.7).
    pub online: bool,
    /// When the key expires, in milliseconds since 1970 UTC.
    pub expires: Option<i64>,
    /// The file groups the key opens besides those every key does (spec 6.8); `None` when the grant names none.
    pub files: Option<Granted>,
    /// The key's limit on what it sends back (spec 7.9.1); `None` when it has none.
    pub edit: Option<EditLimit>,
    /// The file's grants have limits and this one's was lost: the key may send nothing until it is granted again.
    pub edit_lost: bool,
    /// The grant has a limit that cannot be read: the key may send nothing.
    pub edit_unreadable: bool,
}

/// What the owner key is told: the grants, and the columns of each column group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerAccess {
    pub grants: Vec<GrantInfo>,
    /// Each column group of the table with the names of its columns, in the table's order.
    pub group_columns: Vec<(String, Vec<String>)>,
}

/// What an access key is told of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyAccess {
    /// The key's id, as the owner's grants list it.
    pub key_id: String,
    pub online: bool,
    pub expires: Option<i64>,
    /// The key's limit on what it sends back (spec 7.9.1); `None` when it has none.
    pub edit: Option<EditLimit>,
    /// The file's grants have limits and this key's was lost, or cannot be read: it may send nothing.
    pub edit_lost: bool,
}

/// How a table of a shared file is shared, as the key that opened the file is told (spec 7.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessInfo {
    pub is_owner: bool,
    /// The column whose value is a row's partition.
    pub partition_by: Option<String>,
    /// The table's column groups, in its order.
    pub column_groups: Vec<String>,
    /// The names of the partitions the key opens: every one for the owner.
    pub visible_partitions: Vec<String>,
    /// The column groups the key opens.
    pub visible_column_groups: Vec<String>,
    /// With the owner key.
    pub owner: Option<OwnerAccess>,
    /// With an access key.
    pub key: Option<KeyAccess>,
}

fn malformed(what: &str) -> Error {
    Error::Format(format!("A grant of the owner directory has {what}"))
}

fn names(value: &Json, what: &str) -> Result<Vec<String>> {
    let list = value.as_array().ok_or_else(|| malformed(what))?;
    list.iter()
        .map(|name| name.as_str().map(str::to_owned).ok_or_else(|| malformed(what)))
        .collect()
}

/// `"*"` or a list of names; left out is every one (spec 7.6.5).
fn granted(value: Option<&Json>, what: &str) -> Result<Granted> {
    match value {
        None => Ok(Granted::All),
        Some(Json::String(all)) if all == "*" => Ok(Granted::All),
        Some(list) => Ok(Granted::Named(names(list, what)?)),
    }
}

/// A limit as a grant or a key's slot holds it, read as a change file's sender's is: the limit, whether it was
/// lost, whether it cannot be read.
pub(crate) fn limit_of(stored: Option<&Json>, limits_file: bool) -> (Option<EditLimit>, bool, bool) {
    match (stored, read_limit(stored, limits_file)) {
        (_, Ok(Some((columns, add, delete)))) => (Some(EditLimit { columns, add, delete }), false, false),
        (_, Ok(None)) => (None, false, false),
        (Some(_), Err(())) => (None, false, true),
        (None, Err(())) => (None, true, false),
    }
}

/// A grant of the owner directory (spec 7.6.5), without its key: `id` is the key's id, worked out by the reader.
pub(crate) fn grant_info(grant: &Json, key_id: String, limits_file: bool) -> Result<GrantInfo> {
    let columns = if grant.get("allColumns").and_then(Json::as_bool) == Some(true) {
        Granted::All
    } else {
        // The groups of the masked columns a key was granted are kept apart from its other groups (spec 7.6.8).
        match (granted(grant.get("columns"), "columns that are not names")?, grant.get("maskedColumns")) {
            (Granted::Named(mut groups), Some(masked)) if masked.as_array().is_some() => {
                groups.extend(names(masked, "masked columns that are not names")?);
                Granted::Named(groups)
            }
            (groups, _) => groups,
        }
    };
    let expires = match grant.get("expires") {
        None | Some(Json::Null) => None,
        Some(Json::String(when)) => Some(crate::filter::parse_datetime(when).ok_or_else(|| malformed("an expiry that is not a time"))?),
        Some(when) => Some(
            when.as_f64()
                .filter(|ms| ms.fract() == 0.0)
                .ok_or_else(|| malformed("an expiry that is not a time"))? as i64,
        ),
    };
    let (edit, edit_lost, edit_unreadable) = limit_of(grant.get("edit"), limits_file);
    Ok(GrantInfo {
        key_id,
        rows: granted(grant.get("rows"), "rows that are not names")?,
        columns,
        label: grant.get("label").and_then(Json::as_str).map(str::to_owned),
        online: grant.get("mode").and_then(Json::as_str) == Some("online"),
        expires,
        files: grant.get("files").map(|files| granted(Some(files), "files that are not names")).transpose()?,
        edit,
        edit_lost,
        edit_unreadable,
    })
}

fn text(out: &mut String, value: &str) {
    crate::export::json_string(out, value);
}

fn list(out: &mut String, values: &[String]) {
    out.push('[');
    for (n, value) in values.iter().enumerate() {
        out.push_str(if n > 0 { "," } else { "" });
        text(out, value);
    }
    out.push(']');
}

fn all_or(out: &mut String, granted: &Granted) {
    match granted {
        Granted::All => out.push_str("\"*\""),
        Granted::Named(names) => list(out, names),
    }
}

fn limit(out: &mut String, limit: &EditLimit) {
    out.push('{');
    let mut first = true;
    let mut member = |out: &mut String, name: &str| {
        out.push_str(if std::mem::take(&mut first) { "\"" } else { ",\"" });
        out.push_str(name);
        out.push_str("\":");
    };
    if let Some(columns) = &limit.columns {
        member(out, "columns");
        list(out, columns);
    }
    if let Some(add) = limit.add {
        member(out, "add");
        out.push_str(if add { "true" } else { "false" });
    }
    if let Some(delete) = limit.delete {
        member(out, "delete");
        out.push_str(if delete { "true" } else { "false" });
    }
    out.push('}');
}

fn expires(out: &mut String, when: Option<i64>) {
    if let Some(when) = when {
        out.push_str(",\"expires\":");
        text(out, &crate::value::datetime_text(when));
    }
}

impl AccessInfo {
    /// As JSON text, with the names the JavaScript library gives (`reader.access`) and the conformance suite checks:
    /// `isOwner`, `partitionBy`, `columnGroups`, `visiblePartitions`, `visibleColumnGroups`; with the owner key
    /// `grants` (each `keyId`, `rows`, `columns`, `label`, `mode`, `expires`, `files`, `edit`, `editLost`,
    /// `editUnreadable`, those it has) and `groupColumns`; with an access key `keyId`, `online`, `expires`, `edit`,
    /// `editLost`. A time is text, as `2099-01-01T00:00:00.000Z`. All of a kind is `"*"`.
    pub fn json(&self) -> String {
        let mut out = String::from("{\"isOwner\":");
        out.push_str(if self.is_owner { "true" } else { "false" });
        out.push_str(",\"partitionBy\":");
        match &self.partition_by {
            Some(column) => text(&mut out, column),
            None => out.push_str("null"),
        }
        out.push_str(",\"columnGroups\":");
        list(&mut out, &self.column_groups);
        out.push_str(",\"visiblePartitions\":");
        list(&mut out, &self.visible_partitions);
        out.push_str(",\"visibleColumnGroups\":");
        list(&mut out, &self.visible_column_groups);
        if let Some(key) = &self.key {
            out.push_str(",\"keyId\":");
            text(&mut out, &key.key_id);
            out.push_str(if key.online { ",\"online\":true" } else { ",\"online\":false" });
            expires(&mut out, key.expires);
            if let Some(edit) = &key.edit {
                out.push_str(",\"edit\":");
                limit(&mut out, edit);
            }
            out.push_str(if key.edit_lost { ",\"editLost\":true" } else { "" });
        }
        if let Some(owner) = &self.owner {
            out.push_str(",\"grants\":[");
            for (n, grant) in owner.grants.iter().enumerate() {
                out.push_str(if n > 0 { ",{\"keyId\":" } else { "{\"keyId\":" });
                text(&mut out, &grant.key_id);
                out.push_str(",\"rows\":");
                all_or(&mut out, &grant.rows);
                out.push_str(",\"columns\":");
                all_or(&mut out, &grant.columns);
                if let Some(label) = &grant.label {
                    out.push_str(",\"label\":");
                    text(&mut out, label);
                }
                out.push_str(if grant.online { ",\"mode\":\"online\"" } else { ",\"mode\":\"offline\"" });
                expires(&mut out, grant.expires);
                if let Some(files) = &grant.files {
                    out.push_str(",\"files\":");
                    all_or(&mut out, files);
                }
                if let Some(edit) = &grant.edit {
                    out.push_str(",\"edit\":");
                    limit(&mut out, edit);
                }
                out.push_str(if grant.edit_lost { ",\"editLost\":true" } else { "" });
                out.push_str(if grant.edit_unreadable { ",\"editUnreadable\":true" } else { "" });
                out.push('}');
            }
            out.push_str("],\"groupColumns\":{");
            for (n, (group, columns)) in owner.group_columns.iter().enumerate() {
                out.push_str(if n > 0 { "," } else { "" });
                text(&mut out, group);
                out.push(':');
                list(&mut out, columns);
            }
            out.push('}');
        }
        out.push('}');
        out
    }
}
