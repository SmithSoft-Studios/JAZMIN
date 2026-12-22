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

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(text: &str, limits_file: bool) -> Result<GrantInfo> {
        grant_info(&Json::parse(text).unwrap(), "0123456789abcdef".into(), limits_file)
    }

    fn named(names: &[&str]) -> Granted {
        Granted::Named(names.iter().map(|name| (*name).to_owned()).collect())
    }

    /// What a grant opens: `"*"`, names, or every one when it does not say (spec 7.6.5).
    #[test]
    fn a_grant_says_what_it_opens() {
        let all = grant(r#"{"key": "never read here"}"#, false).unwrap();
        assert_eq!((all.rows.clone(), all.columns.clone(), all.files.clone()), (Granted::All, Granted::All, None));
        assert_eq!((all.label.as_deref(), all.online, all.expires), (None, false, None));
        assert_eq!((all.edit.clone(), all.edit_lost, all.edit_unreadable), (None, false, false));
        assert_eq!(all.key_id, "0123456789abcdef");

        let some = grant(
            r#"{"rows": ["ZA", ""], "columns": ["*"], "files": ["docs"], "label": "Bob", "mode": "online"}"#,
            false,
        )
        .unwrap();
        assert_eq!(
            (some.rows, some.columns, some.files),
            (named(&["ZA", ""]), named(&["*"]), Some(named(&["docs"])))
        );
        assert_eq!((some.label.as_deref(), some.online), (Some("Bob"), true));

        let stars = grant(r#"{"rows": "*", "columns": "*", "files": "*", "mode": "offline"}"#, false).unwrap();
        assert_eq!(
            (stars.rows, stars.columns, stars.files, stars.online),
            (Granted::All, Granted::All, Some(Granted::All), false)
        );
        // No rows and no files is not every row and every file.
        let none = grant(r#"{"rows": [], "columns": [], "files": []}"#, false).unwrap();
        assert_eq!((none.rows, none.columns, none.files), (named(&[]), named(&[]), Some(named(&[]))));
    }

    /// The groups of a key's masked columns are kept apart in the directory (spec 7.6.8) and given with its others;
    /// `allColumns` is every group, whatever else is there.
    #[test]
    fn masked_groups_are_among_the_columns() {
        let masked = grant(r#"{"columns": ["*"], "maskedColumns": ["mask.score", "mask.name"]}"#, false).unwrap();
        assert_eq!(masked.columns, named(&["*", "mask.score", "mask.name"]));
        let all = grant(r#"{"columns": ["*"], "maskedColumns": ["mask.score"], "allColumns": true}"#, false).unwrap();
        assert_eq!(all.columns, Granted::All);
        let not_all = grant(r#"{"columns": ["*"], "allColumns": false}"#, false).unwrap();
        assert_eq!(not_all.columns, named(&["*"]));
        // Every group stays every group; masked columns that are no list are not read as one.
        assert_eq!(
            grant(r#"{"columns": "*", "maskedColumns": ["mask.score"]}"#, false).unwrap().columns,
            Granted::All
        );
        assert_eq!(grant(r#"{"columns": ["a"], "maskedColumns": "x"}"#, false).unwrap().columns, named(&["a"]));
    }

    #[test]
    fn an_expiry_is_a_time_as_text_or_in_milliseconds() {
        let at = 4_070_908_800_000;
        assert_eq!(grant(r#"{"expires": "2099-01-01T00:00:00.000Z"}"#, false).unwrap().expires, Some(at));
        assert_eq!(grant(r#"{"expires": 4070908800000}"#, false).unwrap().expires, Some(at));
        assert_eq!(grant(r#"{"expires": null}"#, false).unwrap().expires, None);
        for bad in [r#"{"expires": "soon"}"#, r#"{"expires": 1.5}"#, r#"{"expires": true}"#] {
            assert!(matches!(grant(bad, false), Err(Error::Format(message)) if message.contains("expiry")), "{bad}");
        }
    }

    /// What is not a name is refused: a list is never read as fewer names than it has.
    #[test]
    fn names_that_are_not_names_are_refused() {
        for bad in [
            r#"{"rows": [1]}"#,
            r#"{"rows": "ZA"}"#,
            r#"{"columns": {"a": 1}}"#,
            r#"{"files": [null]}"#,
            r#"{"columns": ["a"], "maskedColumns": [2]}"#,
        ] {
            assert!(matches!(grant(bad, false), Err(Error::Format(_))), "{bad}");
        }
    }

    /// A limit as a change file's sender's is read (spec 7.9.1): one that narrows something; none; lost in a file
    /// whose grants have limits; there but not readable.
    #[test]
    fn a_limit_is_read_lost_or_unreadable() {
        let limited = grant(r#"{"edit": {"columns": ["note"], "add": false}}"#, true).unwrap();
        let expected = EditLimit {
            columns: Some(vec!["note".into()]),
            add: Some(false),
            delete: None,
        };
        assert_eq!((limited.edit, limited.edit_lost, limited.edit_unreadable), (Some(expected), false, false));
        let none = grant(r#"{"edit": {}}"#, true).unwrap();
        assert_eq!((none.edit, none.edit_lost, none.edit_unreadable), (None, false, false));
        let lost = grant("{}", true).unwrap();
        assert_eq!((lost.edit, lost.edit_lost, lost.edit_unreadable), (None, true, false));
        let no_limits = grant("{}", false).unwrap();
        assert_eq!((no_limits.edit, no_limits.edit_lost, no_limits.edit_unreadable), (None, false, false));
        for unreadable in [r#"{"edit": {"columns": "note"}}"#, r#"{"edit": {"more": 1}}"#, r#"{"edit": 7}"#] {
            let grant = grant(unreadable, false).unwrap();
            assert_eq!((grant.edit, grant.edit_lost, grant.edit_unreadable), (None, false, true), "{unreadable}");
        }
    }

    /// The JSON has a member only for what there is, text is escaped, and no key is in it.
    #[test]
    fn the_json_says_what_there_is() {
        let key = AccessInfo {
            is_owner: false,
            partition_by: None,
            column_groups: vec!["*".into(), "p\"ii".into()],
            visible_partitions: vec![String::new(), "ZA".into()],
            visible_column_groups: vec!["*".into()],
            owner: None,
            key: Some(KeyAccess {
                key_id: "00ff".into(),
                online: true,
                expires: Some(4_070_908_800_000),
                edit: Some(EditLimit {
                    columns: Some(Vec::new()),
                    add: None,
                    delete: Some(true),
                }),
                edit_lost: true,
            }),
        };
        assert_eq!(
            key.json(),
            r#"{"isOwner":false,"partitionBy":null,"columnGroups":["*","p\"ii"],"visiblePartitions":["","ZA"],"visibleColumnGroups":["*"],"keyId":"00ff","online":true,"expires":"2099-01-01T00:00:00.000Z","edit":{"columns":[],"delete":true},"editLost":true}"#
        );
        let plain = grant(r#"{"key": "jza1-secret"}"#, false).unwrap();
        let full = grant(
            r#"{"key": "jza1-secret", "rows": ["ZA"], "files": "*", "label": "B\n", "mode": "online", "expires": 0, "edit": {"add": true}}"#,
            true,
        )
        .unwrap();
        let unreadable = grant(r#"{"edit": 1}"#, true).unwrap();
        let owner = AccessInfo {
            is_owner: true,
            partition_by: Some("country".into()),
            column_groups: vec!["*".into()],
            visible_partitions: Vec::new(),
            visible_column_groups: vec!["*".into()],
            owner: Some(OwnerAccess {
                grants: vec![plain, full, unreadable, grant("{}", true).unwrap()],
                group_columns: vec![("*".into(), vec!["id".into(), "name".into()]), ("none".into(), Vec::new())],
            }),
            key: None,
        };
        let json = owner.json();
        assert_eq!(
            json,
            concat!(
                r#"{"isOwner":true,"partitionBy":"country","columnGroups":["*"],"visiblePartitions":[],"visibleColumnGroups":["*"],"grants":["#,
                r#"{"keyId":"0123456789abcdef","rows":"*","columns":"*","mode":"offline"},"#,
                r#"{"keyId":"0123456789abcdef","rows":["ZA"],"columns":"*","label":"B\n","mode":"online","expires":"1970-01-01T00:00:00.000Z","files":"*","edit":{"add":true}},"#,
                r#"{"keyId":"0123456789abcdef","rows":"*","columns":"*","mode":"offline","editUnreadable":true},"#,
                r#"{"keyId":"0123456789abcdef","rows":"*","columns":"*","mode":"offline","editLost":true}"#,
                r#"],"groupColumns":{"*":["id","name"],"none":[]}}"#
            )
        );
        assert!(!json.contains("jza1") && Json::parse(&json).is_some());
    }
}
