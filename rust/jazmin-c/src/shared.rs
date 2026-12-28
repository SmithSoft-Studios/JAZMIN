//! The options that make a file shared, a document, or a keeper of files, as JSON, made into what the core takes:
//! `access`, a column's `mask`, `locks`, `package`, `shapes`, and the description of a file to store. The names are
//! those of the JavaScript library, but for one thing: where a key, a password or a token goes, the JSON has the
//! name it was given under in the secrets. As everywhere here, a member that is not known is refused by its name,
//! and no message repeats a value.

use std::collections::HashMap;

use jazmin::{
    Access, ColumnGroup, EditLimit, EditSettings, Error, FileLock, Grant, Granted, GroupFileActions, GroupPage, Json, Mask, MaskSettings, MaskShow, Online,
    Package, Page, PdfMargin, PdfSettings, Reveal, SaveShape, StoreFile,
};

use crate::invalid;
use crate::request::{flag, json, object, string, whole, wrong};

/// The secrets a caller gave, by name. `None`: none were given.
pub type Secrets<'a> = Option<&'a HashMap<String, String>>;

/// The items of a member that is a list.
pub(crate) fn items(place: &str, value: Json, of: &str) -> Result<Vec<Json>, Error> {
    match value {
        Json::Array(items) => Ok(items),
        _ => Err(invalid(format!("{place} is not a list of {of}"))),
    }
}

/// The members of a member that is an object of things by name: any name may be there.
pub(crate) fn named(place: &str, value: Json, of: &str) -> Result<Vec<(String, Json)>, Error> {
    match value {
        Json::Object(members) => Ok(members),
        _ => Err(invalid(format!("{place} is not an object of {of}"))),
    }
}

/// A list of texts.
pub(crate) fn names(place: &str, value: Json, of: &str) -> Result<Vec<String>, Error> {
    let texts = items(place, value, of)?.into_iter().map(|item| match item {
        Json::String(text) => Ok(text),
        _ => Err(invalid(format!("{place} is not a list of {of}"))),
    });
    texts.collect()
}

/// The secrets that a list names, each by its name.
pub fn secrets_named(place: &str, value: Json, secrets: Secrets) -> Result<Vec<String>, Error> {
    let named = items(place, value, "names of secrets")?.into_iter().enumerate();
    named.map(|(n, name)| secret(place, &format!("[{n}]"), name, secrets)).collect()
}

/// The secret that a member names. The message has the member and never the name: a caller may have put the secret
/// itself where its name goes.
fn secret(place: &str, member: &str, value: Json, secrets: Secrets) -> Result<String, Error> {
    let name = string(place, member, value)?;
    secrets.and_then(|secrets| secrets.get(&name)).cloned().ok_or_else(|| {
        invalid(format!(
            "{place}: {member} is the name of a secret, and the secrets that were given have none of that name"
        ))
    })
}

/// What a grant opens: `"*"` for all, or a list of names.
fn granted(place: &str, member: &str, value: Json, of: &str) -> Result<Granted, Error> {
    match value {
        Json::String(all) if all == "*" => Ok(Granted::All),
        Json::Array(_) => Ok(Granted::Named(names(&format!("{place}.{member}"), value, of)?)),
        _ => Err(wrong(place, member, &format!("\"*\" or a list of {of}"))),
    }
}

/// A grant's limit on what its key may send back (spec 7.9.1). An empty object narrows nothing.
fn edit_limit(place: &str, given: Json) -> Result<EditLimit, Error> {
    let mut limit = EditLimit::default();
    for (member, value) in object(place, given, &["columns", "add", "delete"])? {
        match member.as_str() {
            "columns" => limit.columns = Some(names(&format!("{place}.columns"), value, "column names")?),
            "add" => limit.add = Some(flag(place, "add", &value)?),
            _ => limit.delete = Some(flag(place, "delete", &value)?),
        }
    }
    Ok(limit)
}

fn grant(place: &str, given: Json, secrets: Secrets) -> Result<Grant, Error> {
    let mut grant = Grant::default();
    let mut has_key = false;
    let known = ["key", "rows", "columns", "files", "label", "expires", "unlockToken", "edit"];
    for (member, value) in object(place, given, &known)? {
        match member.as_str() {
            "key" => {
                grant.key = secret(place, "key", value, secrets)?;
                has_key = true;
            }
            "rows" => grant.rows = granted(place, "rows", value, "partitions")?,
            "columns" => grant.columns = granted(place, "columns", value, "column groups")?,
            "files" => grant.files = Some(granted(place, "files", value, "file groups")?),
            "label" => grant.label = Some(string(place, "label", value)?),
            "expires" => {
                let wanted = "a whole number of milliseconds since 1970";
                let at = whole(place, "expires", &value).map_err(|_| wrong(place, "expires", wanted))?;
                grant.expires = Some(i64::try_from(at).map_err(|_| wrong(place, "expires", wanted))?);
            }
            "unlockToken" => grant.unlock_token = Some(secret(place, "unlockToken", value, secrets)?),
            _ => grant.edit = Some(edit_limit(&format!("{place}.edit"), value)?),
        }
    }
    if !has_key {
        return Err(invalid(format!("{place} needs its key: the name of an access key among the secrets")));
    }
    Ok(grant)
}

/// Grants, each with its key by its name among the secrets.
pub fn grants(place: &str, value: Json, secrets: Secrets) -> Result<Vec<Grant>, Error> {
    let grants = items(place, value, "grants")?.into_iter().enumerate();
    grants.map(|(n, given)| grant(&format!("{place}[{n}]"), given, secrets)).collect()
}

/// Column groups: each group's columns by its name.
pub fn column_groups(place: &str, value: Json) -> Result<Vec<ColumnGroup>, Error> {
    let groups = named(place, value, "lists of column names by group name")?.into_iter().map(|(name, columns)| {
        Ok(ColumnGroup {
            columns: names(&format!("{place}: a group"), columns, "column names")?,
            name,
        })
    });
    groups.collect()
}

/// What makes a file shared (spec 7.6): `partitionBy`, `columnGroups` and `grants`.
pub fn access(given: Json, secrets: Secrets) -> Result<Access, Error> {
    let mut access = Access::default();
    for (member, value) in object("access", given, &["partitionBy", "columnGroups", "grants"])? {
        match member.as_str() {
            "partitionBy" => access.partition_by = Some(string("access", "partitionBy", value)?),
            "columnGroups" => access.column_groups = column_groups("access.columnGroups", value)?,
            _ => access.grants = grants("access.grants", value, secrets)?,
        }
    }
    Ok(access)
}

/// What a masked value shows: `"none"`, `{"last"}`, `{"first", "last"}`, `{"keepFormat": true, "last"}` or
/// `{"column"}`.
fn show(place: &str, given: Json) -> Result<MaskShow, Error> {
    let kinds = "\"none\", {\"last\": 4}, {\"first\": 1, \"last\": 2}, {\"keepFormat\": true, \"last\": 4} or {\"column\": \"name\"}";
    if let Json::String(text) = &given {
        return if text == "none" {
            Ok(MaskShow::None)
        } else {
            Err(wrong(place, "show", kinds))
        };
    }
    if !matches!(given, Json::Object(_)) {
        return Err(wrong(place, "show", kinds));
    }
    let place = format!("{place}.show");
    // The core refuses a count above 64: one that does not fit is given as one it refuses.
    let count = |member: &str, value: &Json| -> Result<u32, Error> { Ok(u32::try_from(whole(&place, member, value)?).unwrap_or(u32::MAX)) };
    let (mut first, mut last, mut keep, mut column) = (None, None, None, None);
    for (member, value) in object(&place, given, &["first", "last", "keepFormat", "column"])? {
        match member.as_str() {
            "first" => first = Some(count("first", &value)?),
            "last" => last = Some(count("last", &value)?),
            "keepFormat" => keep = Some(flag(&place, "keepFormat", &value)?),
            _ => column = Some(string(&place, "column", value)?),
        }
    }
    match (column, keep, first, last) {
        (Some(column), None, None, None) => Ok(MaskShow::Column(column)),
        (Some(_), ..) => Err(invalid(format!("{place}: column names the column the owner gives the shown values in, alone"))),
        (None, Some(true), None, last) => Ok(MaskShow::KeepFormat { last: last.unwrap_or(4) }),
        (None, Some(_), ..) => Err(invalid(format!("{place} with keepFormat is {{\"keepFormat\": true, \"last\": 4}}"))),
        (None, None, Some(first), last) => Ok(MaskShow::FirstLast {
            first,
            last: last.unwrap_or(0),
        }),
        (None, None, None, Some(last)) => Ok(MaskShow::Last(last)),
        (None, None, None, None) => Err(invalid(format!("{place} needs last, first, keepFormat or column"))),
    }
}

/// A column's mask (spec 7.6.8): the `lock` that opens it, and when wanted `show` and `rows`, a filter.
pub fn mask(place: &str, column: &str, given: Json) -> Result<Mask, Error> {
    let mut mask = Mask::new(column, "");
    let mut locked = false;
    for (member, value) in object(place, given, &["lock", "show", "rows"])? {
        match member.as_str() {
            "lock" => {
                mask.lock = string(place, "lock", value)?;
                locked = true;
            }
            "show" => mask.show = show(place, value)?,
            _ => mask.rows = Some(value),
        }
    }
    if !locked {
        return Err(invalid(format!("{place} needs its lock: the id of one of locks")));
    }
    Ok(mask)
}

/// The locks of stored files and masked columns (spec 6.8.1): each with its `id`, and a `password`, an `unlockToken`
/// or both, by their names among the secrets.
///
/// `update`: the locks are those of an update, which may have `"online": true`: a lock that goes on with the unlock
/// token it has.
pub fn locks(value: Json, secrets: Secrets, update: bool) -> Result<Vec<FileLock>, Error> {
    let mut locks = Vec::new();
    for (n, given) in items("locks", value, "locks")?.into_iter().enumerate() {
        let place = format!("locks[{n}]");
        let mut lock = FileLock::new("");
        let mut has_id = false;
        let known: &[&str] = if update {
            &["id", "password", "unlockToken", "online", "iterations", "keyService"]
        } else {
            &["id", "password", "unlockToken", "iterations", "keyService"]
        };
        for (member, value) in object(&place, given, known)? {
            match member.as_str() {
                "id" => {
                    lock.id = string(&place, "id", value)?;
                    has_id = true;
                }
                "password" => lock.password = Some(secret(&place, "password", value, secrets)?),
                "unlockToken" => lock.unlock_token = Some(secret(&place, "unlockToken", value, secrets)?),
                "online" => lock.online = flag(&place, "online", &value)?,
                // What does not fit is refused by the core as out of range.
                "iterations" => lock.iterations = u32::try_from(whole(&place, "iterations", &value)?).unwrap_or(0),
                _ => lock.key_service = Some(string(&place, "keyService", value)?),
            }
        }
        if !has_id {
            return Err(invalid(format!("{place} needs its id")));
        }
        locks.push(lock);
    }
    Ok(locks)
}

/// Page settings for PDFs (spec 6.8).
fn pdf(place: &str, given: Json) -> Result<PdfSettings, Error> {
    let mut pdf = PdfSettings::default();
    let known = ["format", "landscape", "margin", "scale", "printBackground", "preferCSSPageSize"];
    for (member, value) in object(place, given, &known)? {
        match member.as_str() {
            "format" => pdf.format = Some(string(place, "format", value)?),
            "landscape" => pdf.landscape = Some(flag(place, "landscape", &value)?),
            "printBackground" => pdf.print_background = Some(flag(place, "printBackground", &value)?),
            "preferCSSPageSize" => pdf.prefer_css_page_size = Some(flag(place, "preferCSSPageSize", &value)?),
            "scale" => {
                let number = match &value {
                    Json::Number(_) => value.as_f64(),
                    _ => None,
                };
                pdf.scale = Some(number.ok_or_else(|| wrong(place, "scale", "a number from 0.1 to 2"))?);
            }
            _ => {
                let place = format!("{place}.margin");
                let mut margin = PdfMargin::default();
                for (side, length) in object(&place, value, &["top", "right", "bottom", "left"])? {
                    let length = Some(string(&place, &side, length)?);
                    match side.as_str() {
                        "top" => margin.top = length,
                        "right" => margin.right = length,
                        "bottom" => margin.bottom = length,
                        _ => margin.left = length,
                    }
                }
                pdf.margin = Some(margin);
            }
        }
    }
    Ok(pdf)
}

fn online(place: &str, value: Json) -> Result<Online, Error> {
    match value.as_str() {
        Some("required") => Ok(Online::Required),
        Some("optional") => Ok(Online::Optional),
        _ => Err(wrong(place, "online", "\"required\" or \"optional\"")),
    }
}

/// Actions, each allowed or not.
fn actions(place: &str, value: Json) -> Result<Vec<(String, bool)>, Error> {
    let actions = named(place, value, "actions, each true or false")?.into_iter().map(|(action, allowed)| {
        let allowed = flag(place, &action, &allowed)?;
        Ok((action, allowed))
    });
    actions.collect()
}

/// What a document lets its keys send back (spec 7.9).
fn edit(given: Json) -> Result<EditSettings, Error> {
    const PLACE: &str = "package.edit";
    let mut edit = EditSettings::default();
    for (member, value) in object(PLACE, given, &["table", "key", "columns", "add", "delete"])? {
        match member.as_str() {
            "table" => edit.table = Some(string(PLACE, "table", value)?),
            "key" => edit.key = names("package.edit.key", value, "column names")?,
            "columns" => edit.columns = names("package.edit.columns", value, "column names")?,
            "add" => edit.add = Some(flag(PLACE, "add", &value)?),
            _ => edit.delete = Some(flag(PLACE, "delete", &value)?),
        }
    }
    Ok(edit)
}

/// How viewers show masked columns' revealed values (spec 7.6.8): each column's settings by its name.
fn mask_settings(value: Json) -> Result<Vec<(String, MaskSettings)>, Error> {
    let mut masks = Vec::new();
    for (column, given) in named("package.masks", value, "each masked column's settings by its name")? {
        // The column's name is the caller's, and may be anything: the place does not repeat it.
        let place = format!("package.masks[{}]", masks.len());
        let seconds = |member: &str, value: &Json| -> Result<u32, Error> {
            let wanted = "a whole number of seconds from 0 to 86400";
            let seconds = whole(&place, member, value).map_err(|_| wrong(&place, member, wanted))?;
            u32::try_from(seconds)
                .ok()
                .filter(|seconds| *seconds <= 86_400)
                .ok_or_else(|| wrong(&place, member, wanted))
        };
        let mut kept = MaskSettings::default();
        for (member, value) in object(&place, given, &["reveal", "seconds", "whenHidden", "idleSeconds", "export"])? {
            match member.as_str() {
                "reveal" => {
                    kept.reveal = Some(match value.as_str() {
                        Some("value") => Reveal::Value,
                        Some("column") => Reveal::Column,
                        _ => return Err(wrong(&place, "reveal", "\"value\" or \"column\"")),
                    })
                }
                "seconds" => kept.seconds = Some(seconds("seconds", &value)?),
                "whenHidden" => kept.when_hidden = Some(flag(&place, "whenHidden", &value)?),
                "idleSeconds" => kept.idle_seconds = Some(seconds("idleSeconds", &value)?),
                _ => kept.export = Some(flag(&place, "export", &value)?),
            }
        }
        masks.push((column, kept));
    }
    Ok(masks)
}

/// The settings of a file that is a document (spec 6.8), as `jazmin_describe` gives them.
pub fn package(given: Json) -> Result<Package, Error> {
    const PLACE: &str = "package";
    let mut package = Package::default();
    let known = [
        "entry",
        "title",
        "allowedOrigins",
        "allowWasm",
        "online",
        "pdf",
        "pages",
        "files",
        "keyService",
        "edit",
        "masks",
    ];
    for (member, value) in object(PLACE, given, &known)? {
        match member.as_str() {
            "entry" => package.entry = Some(string(PLACE, "entry", value)?),
            "title" => package.title = Some(string(PLACE, "title", value)?),
            "allowedOrigins" => package.allowed_origins = names("package.allowedOrigins", value, "https origins")?,
            "allowWasm" => package.allow_wasm = Some(flag(PLACE, "allowWasm", &value)?),
            "online" => package.online = Some(online(PLACE, value)?),
            "pdf" => package.pdf = Some(pdf("package.pdf", value)?),
            "files" => package.files = names("package.files", value, "stored paths, and folders that end in /")?,
            "keyService" => package.key_service = Some(string(PLACE, "keyService", value)?),
            "edit" => package.edit = Some(edit(value)?),
            "masks" => package.masks = mask_settings(value)?,
            _ => {
                for (n, given) in items("package.pages", value, "pages")?.into_iter().enumerate() {
                    let place = format!("package.pages[{n}]");
                    let mut page = Page::default();
                    for (member, value) in object(&place, given, &["path", "title", "online", "table", "pdf", "actions"])? {
                        match member.as_str() {
                            "path" => page.path = string(&place, "path", value)?,
                            "title" => page.title = string(&place, "title", value)?,
                            "online" => page.online = Some(online(&place, value)?),
                            "table" => page.table = Some(string(&place, "table", value)?),
                            "pdf" => page.pdf = Some(pdf(&format!("{place}.pdf"), value)?),
                            _ => page.actions = actions(&format!("{place}.actions"), value)?,
                        }
                    }
                    package.pages.push(page);
                }
            }
        }
    }
    Ok(package)
}

/// File groups: `"*"` for everyone, or a list of names.
fn groups(place: &str, value: Json) -> Result<Vec<String>, Error> {
    match value {
        Json::String(all) if all == "*" => Ok(vec![all]),
        Json::Array(_) => names(&format!("{place}.groups"), value, "file groups"),
        _ => Err(wrong(place, "groups", "\"*\" or a list of file groups")),
    }
}

/// Export shapes for the file to keep by name (spec 6.8).
pub fn shapes(option: &str, value: Json) -> Result<Vec<SaveShape>, Error> {
    let mut shapes = Vec::new();
    for (n, given) in items(option, value, "saved shapes")?.into_iter().enumerate() {
        let place = format!("{option}[{n}]");
        let mut kept = SaveShape::new("", Json::Null);
        let (mut has_name, mut has_shape) = (false, false);
        for (member, value) in object(&place, given, &["name", "shape", "description", "default", "table", "groups"])? {
            match member.as_str() {
                "name" => {
                    kept.name = string(&place, "name", value)?;
                    has_name = true;
                }
                "shape" => {
                    if !matches!(value, Json::Object(_)) {
                        return Err(wrong(&place, "shape", "an export shape: a JSON object"));
                    }
                    kept.shape = value;
                    has_shape = true;
                }
                "description" => kept.description = Some(string(&place, "description", value)?),
                "default" => kept.default = flag(&place, "default", &value)?,
                "table" => kept.table = Some(string(&place, "table", value)?),
                _ => kept.groups = groups(&place, value)?,
            }
        }
        if !has_name || !has_shape {
            return Err(invalid(format!("{place} needs its name and its shape")));
        }
        shapes.push(kept);
    }
    Ok(shapes)
}

/// A file group's actions for a stored file (spec 6.8): the same shape as a file's `actions`, where `pdf` may be its
/// page settings (then an allowed `pdf` action) in place of a flag. These go in place of the file's actions for the
/// group's directory.
fn group_file_actions(place: &str, value: Json) -> Result<GroupFileActions, Error> {
    let mut group = GroupFileActions::default();
    for (action, value) in named(place, value, "actions, each true or false")? {
        if action == "pdf" && matches!(value, Json::Object(_)) {
            group.pdf = Some(pdf(&format!("{place}.pdf"), value)?);
        } else {
            group.actions.push((action.clone(), flag(place, &action, &value)?));
        }
    }
    Ok(group)
}

/// Per-group actions (spec 6.8), for a shared file: each file group's actions by its name. A group named here must be
/// one of the file's groups (the core checks it); its actions are read back by the owner when the groups differ.
fn group_actions(place: &str, value: Json) -> Result<Vec<(String, GroupFileActions)>, Error> {
    let mut all = Vec::new();
    for (name, value) in named(place, value, "each file group's actions by its name")? {
        let group = group_file_actions(&format!("{place}['{name}']"), value)?;
        all.push((name, group));
    }
    Ok(all)
}

/// A page of the document in a file group's directory (spec 6.8), for a shared file: `{title, online, table, pdf,
/// actions, order}`, the same shape as a package page but with `order` in place of `path` (the page is the file
/// itself).
fn group_page(value: Json) -> Result<GroupPage, Error> {
    const PLACE: &str = "file_json.page";
    let mut page = GroupPage::default();
    for (member, value) in object(PLACE, value, &["title", "online", "table", "pdf", "actions", "order"])? {
        match member.as_str() {
            "title" => page.title = string(PLACE, "title", value)?,
            "online" => page.online = Some(online(PLACE, value)?),
            "table" => page.table = Some(string(PLACE, "table", value)?),
            "pdf" => page.pdf = Some(pdf("file_json.page.pdf", value)?),
            "actions" => page.actions = actions("file_json.page.actions", value)?,
            // What does not fit a u32 is given as one the core refuses as out of range.
            _ => page.order = Some(u32::try_from(whole(PLACE, "order", &value)?).unwrap_or(u32::MAX)),
        }
    }
    Ok(page)
}

/// A file to store (spec 6.8), as `jazmin_writer_file` is told of it: its `path`, and when wanted `type`, `groups`,
/// `actions`, `pdf`, `lock`, and for a shared file `groupActions` and `page`.
pub fn store_file(text: &str) -> Result<StoreFile, Error> {
    const PLACE: &str = "file_json";
    let mut file = StoreFile::default();
    let mut has_path = false;
    let known = &["path", "type", "groups", "actions", "pdf", "lock", "groupActions", "page"];
    for (member, value) in object(PLACE, json(PLACE, text)?, known)? {
        match member.as_str() {
            "path" => {
                file.path = string(PLACE, "path", value)?;
                has_path = true;
            }
            "type" => file.media_type = Some(string(PLACE, "type", value)?),
            "groups" => file.groups = groups(PLACE, value)?,
            "actions" => file.actions = actions("file_json.actions", value)?,
            "pdf" => file.pdf = Some(pdf("file_json.pdf", value)?),
            "lock" => file.lock = Some(string(PLACE, "lock", value)?),
            "groupActions" => file.group_actions = group_actions("file_json.groupActions", value)?,
            _ => file.page = Some(group_page(value)?),
        }
    }
    if !has_path {
        return Err(invalid("file_json needs the file's path"));
    }
    Ok(file)
}
