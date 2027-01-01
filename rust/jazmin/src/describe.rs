//! What a file says about itself, as JSON. A member with nothing to say is left out.
//!
//! This is the one place the description is built, so the C bindings (Python, C, Java, Go, Swift, C++) and the
//! command-line tool all give the same JSON. It takes a [`Reader`] and the core types; nothing here is specific to a
//! binding.

use crate::{
    datetime_text, value_text, Column, Error, Json, LinkSide, LockInfo, PublisherIdentity, PublisherResult, Reader, SortKey, Table, Type, Value, Verified,
};

/// An object of the members that are there.
fn object<const N: usize>(members: [(&str, Option<Json>); N]) -> Json {
    let given = members.into_iter().filter_map(|(name, value)| Some((name.to_owned(), value?)));
    Json::Object(given.collect())
}

fn text(value: &str) -> Option<Json> {
    Some(Json::String(value.to_owned()))
}

fn maybe(value: &Option<String>) -> Option<Json> {
    value.as_deref().and_then(text)
}

fn number(value: impl ToString) -> Option<Json> {
    Some(Json::Number(value.to_string()))
}

fn flag(value: bool) -> Option<Json> {
    Some(Json::Bool(value))
}

fn time(ms: Option<i64>) -> Option<Json> {
    ms.map(|ms| Json::String(datetime_text(ms)))
}

fn list<T>(items: &[T], each: impl Fn(&T) -> Json) -> Option<Json> {
    Some(Json::Array(items.iter().map(each).collect()))
}

fn texts(values: &[String]) -> Option<Json> {
    list(values, |value| Json::String(value.clone()))
}

/// What `jazmin_describe` gives: what a file holds, for the `what` asked (file, files, locks, masked, access,
/// package, shapes).
pub fn describe(reader: &Reader, what: &str) -> Result<Json, Error> {
    Ok(match what {
        "file" => {
            let mut tables = Vec::new();
            for name in reader.tables() {
                tables.push(table(name, &reader.table(Some(name))?));
            }
            object([
                ("tables", Some(Json::Array(tables))),
                ("metadata", Some(reader.metadata().clone())),
                (
                    "links",
                    list(&reader.links(), |link| {
                        object([("name", text(&link.name)), ("from", side(&link.from)), ("to", side(&link.to))])
                    }),
                ),
                ("encrypted", flag(reader.is_encrypted())),
                // The PBKDF2 rounds of a password file (spec 7.2); left out for any other file.
                ("kdfIterations", reader.password_iterations().map(|n| Json::Number(n.to_string()))),
                ("readerFeatures", texts(reader.reader_features())),
                ("writerFeatures", texts(reader.writer_features())),
                ("created", time(Some(reader.created()))),
                // As the other libraries give it: the last append or, with none, when the file was written.
                (
                    "writtenAt",
                    time(Some(if reader.modified() != 0 { reader.modified() } else { reader.created() })),
                ),
            ])
        }
        "files" => {
            let files = reader.files()?.into_iter().map(|f| {
                object([
                    ("path", text(&f.path)),
                    ("type", text(&f.media_type)),
                    ("size", number(f.size)),
                    ("sha256", text(&f.sha256)),
                    ("lock", maybe(&f.lock)),
                    ("actions", Some(f.actions)),
                    // Per-file enrichment (spec 6.8, format 1.7), each left out when the reader has none, like lock:
                    // the file's groups (owner and single-key files), each group's actions when they differ (owner
                    // only), and the file's page.
                    ("groups", f.groups.as_deref().and_then(texts)),
                    ("groupActions", f.group_actions),
                    ("page", f.page),
                ])
            });
            Json::Array(files.collect())
        }
        "locks" => Json::Array(reader.locks()?.iter().map(lock).collect()),
        "masked" => {
            let mut all = Vec::new();
            for name in reader.tables() {
                all.extend(reader.table(Some(name))?.masked()?.iter().map(|m| {
                    object([
                        ("table", text(name)),
                        ("column", text(&m.column)),
                        ("type", text(&m.type_name)),
                        ("group", text(&m.group)),
                        ("lock", Some(lock(&m.lock))),
                        ("shown", maybe(&m.shown)),
                        ("unmasked", maybe(&m.unmasked)),
                        ("at", number(m.at)),
                    ])
                }));
            }
            Json::Array(all)
        }
        "access" => {
            // What is the same for every table once (who the key is, or the grants), then what each table has.
            const OF_A_TABLE: [&str; 4] = ["partitionBy", "columnGroups", "visibleColumnGroups", "groupColumns"];
            let mut of_file: Vec<(String, Json)> = Vec::new();
            let mut tables = Vec::new();
            for name in reader.tables() {
                let Some(info) = reader.table(Some(name))?.access()? else {
                    return Ok(Json::Null);
                };
                let Some(Json::Object(members)) = Json::parse(&info.json()) else {
                    return Err(Error::Format("The access details are not an object".into()));
                };
                let (of_table, rest): (Vec<_>, Vec<_>) = members.into_iter().partition(|(member, _)| OF_A_TABLE.contains(&member.as_str()));
                if tables.is_empty() {
                    of_file = rest;
                }
                tables.push(Json::Object(
                    std::iter::once(("table".to_owned(), Json::String(name.to_owned()))).chain(of_table).collect(),
                ));
            }
            of_file.push(("tables".to_owned(), Json::Array(tables)));
            Json::Object(of_file)
        }
        "package" => reader.package()?.unwrap_or(Json::Null),
        "shapes" => {
            let shapes = reader.shapes()?.iter().map(|s| {
                object([
                    ("name", text(&s.name)),
                    ("description", maybe(&s.description)),
                    ("default", s.default.then_some(Json::Bool(true))),
                    ("table", maybe(&s.table)),
                    ("shape", Some(s.shape.clone())),
                ])
            });
            Json::Array(shapes.collect())
        }
        _ => {
            return Err(Error::Validation(format!(
                "what is '{what}', and not one of access, file, files, locks, masked, package and shapes"
            )))
        }
    })
}

fn table(name: &str, table: &Table) -> Json {
    object([
        ("name", text(name)),
        ("columns", list(table.columns(), column)),
        ("rowCount", number(table.row_count())),
        ("sortedBy", texts(table.sorted_by())),
        // The whole order, only when a key compares text in another way (spec 6.7).
        ("sort", list(table.sort(), sort_key).filter(|_| !table.sort().is_empty())),
        (
            "indexes",
            list(&table.indexes(), |index| object([("column", text(&index.column)), ("kind", text(&index.kind))])),
        ),
    ])
}

fn sort_key(key: &SortKey) -> Json {
    object([
        ("column", text(&key.column)),
        ("nocase", key.nocase.then_some(Json::Bool(true))),
        ("natural", key.natural.then_some(Json::Bool(true))),
    ])
}

/// The file's versions newest-first (spec 11.3), as `jazmin_versions` and the CLI `versions` give them: each
/// version's number, when it was written, its note (null when none) and each table's live row count. Built here so
/// the C binding and the command-line tool give the same JSON.
pub fn versions(reader: &Reader) -> Result<Json, Error> {
    Ok(Json::Array(
        reader
            .versions()?
            .iter()
            .map(|v| {
                object([
                    ("version", Some(Json::Number(v.version.to_string()))),
                    ("writtenAt", time(Some(v.written_at))),
                    ("note", Some(v.note.as_deref().map_or(Json::Null, |note| Json::String(note.to_owned())))),
                    (
                        "rows",
                        list(&v.rows, |(table, rows)| {
                            object([("table", text(table)), ("rows", Some(Json::Number(rows.to_string())))])
                        }),
                    ),
                ])
            })
            .collect(),
    ))
}

/// One column (spec 5.4), its items and fields walked.
pub fn column(def: &Column) -> Json {
    object([
        ("name", text(&def.name)),
        ("type", text(def.column_type.name())),
        ("nullable", flag(def.nullable)),
        ("description", maybe(&def.description)),
        ("attributes", def.attributes.clone()),
        ("item", def.item.as_deref().map(column)),
        ("fields", list(&def.fields, column).filter(|_| def.column_type == Type::Object)),
    ])
}

fn lock(lock: &LockInfo) -> Json {
    object([
        ("id", text(&lock.id)),
        ("kind", text(lock.kind.name())),
        ("unlocked", flag(lock.unlocked)),
        ("keyService", maybe(&lock.key_service)),
    ])
}

fn side(side: &LinkSide) -> Option<Json> {
    Some(object([("table", text(&side.table)), ("columns", texts(&side.columns))]))
}

/// What `jazmin_verify` gives.
pub fn verified(verified: &Verified) -> Json {
    object([
        ("checkedBy", text(verified.checked_by.name())),
        ("sections", number(verified.sections)),
        ("bytes", number(verified.bytes)),
        ("unusedBytes", number(verified.unused_bytes)),
        ("publisherBytes", number(verified.publisher_bytes)),
    ])
}

/// What `jazmin_check_links` gives: every link, with how many rows matched and examples that did not.
pub fn links_checked(reader: &Reader, limit: u64) -> Result<Json, Error> {
    let mut all = Vec::new();
    for check in reader.check_links(usize::try_from(limit).unwrap_or(usize::MAX))? {
        all.push(object([
            ("name", text(&check.link.name)),
            ("from", side(&check.link.from)),
            ("to", side(&check.link.to)),
            ("rows", number(check.rows)),
            ("empty", number(check.empty)),
            ("missing", number(check.missing)),
            ("examples", Some(keys(reader, &check.link.from, &check.examples)?)),
            ("duplicateTargets", number(check.duplicate_targets)),
            ("duplicateExamples", Some(keys(reader, &check.link.to, &check.duplicate_examples)?)),
            ("method", text(check.method.name())),
        ]));
    }
    Ok(Json::Array(all))
}

/// Values of the columns of a link's side, as JSON.
fn keys(reader: &Reader, side: &LinkSide, rows: &[Vec<Value>]) -> Result<Json, Error> {
    let table = reader.table(Some(&side.table))?;
    let columns: Vec<&Column> = side
        .columns
        .iter()
        .filter_map(|name| table.columns().iter().find(|c| c.name == *name))
        .collect();
    let value = |(column, value): (&&Column, &Value)| Json::parse(&value_text(column, value)).unwrap_or(Json::Null);
    let rows = rows.iter().map(|row| Json::Array(columns.iter().zip(row).map(value).collect()));
    Ok(Json::Array(rows.collect()))
}

/// What `jazmin_verify_publisher` gives.
pub fn publisher(result: &PublisherResult) -> Json {
    let facts = result.facts.as_ref().map(|facts| {
        let members = facts.iter().map(|(name, value)| (name.clone(), Json::String(value.clone())));
        Json::Object(members.collect())
    });
    object([
        ("status", text(result.status.name())),
        ("reason", result.reason.and_then(text)),
        (
            "publisher",
            (result.publisher != PublisherIdentity::default()).then(|| identity(&result.publisher)),
        ),
        ("code", maybe(&result.code)),
        ("documentKind", maybe(&result.document_kind)),
        ("credential", maybe(&result.credential)),
        ("signedAt", time(result.signed_at)),
        ("timestamp", time(result.timestamp)),
        ("cosigners", list(&result.cosigners, identity)),
        ("facts", facts),
        ("factsNeedKey", flag(result.facts_need_key)),
        (
            "statusAnswer",
            result
                .status_answer
                .as_ref()
                .map(|s| object([("status", text(&s.status)), ("from", time(s.from))])),
        ),
        ("checkedAt", time(result.checked_at)),
    ])
}

fn identity(who: &PublisherIdentity) -> Json {
    object([
        ("name", maybe(&who.name)),
        ("organization", maybe(&who.organization)),
        ("registration", maybe(&who.registration)),
        ("country", maybe(&who.country)),
        ("domain", maybe(&who.domain)),
        ("kind", maybe(&who.kind)),
    ])
}
