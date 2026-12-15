//! Runs the format's conformance suite (`spec/conformance`): each case names a fixture, how to open it, one thing to
//! do and the result. A case with an operation this runner does not know fails; none is skipped.

use std::fs;
use std::path::{Path, PathBuf};

use jazmin::{datetime_text, Column, Error, Json, OpenOptions, Query, Reader, Table, Type, Value};

/// The levels of the suite this library passes. `the_levels_this_library_passes` fails if any of their cases fails.
const LEVELS: [&str; 4] = ["plain", "query", "encrypted", "shared"];

fn spec() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec")
}

fn read_json(path: &Path) -> Json {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    Json::parse(&text).unwrap_or_else(|| panic!("{} is not valid JSON", path.display()))
}

/// Replaces `{ "$ref": "<file>#<pointer>" }` by the value it stands for: a file under `spec/`, and a JSON Pointer
/// (RFC 6901) into it.
fn resolve(value: &Json) -> Json {
    match value {
        Json::Object(members) if members.len() == 1 && members[0].0 == "$ref" => {
            let reference = members[0].1.as_str().expect("$ref is text");
            let (file, pointer) = reference.split_once('#').unwrap_or((reference, ""));
            let mut found = read_json(&spec().join(file));
            for token in pointer.split('/').skip(1) {
                let token = token.replace("~1", "/").replace("~0", "~");
                found = match &found {
                    Json::Array(items) => items[token.parse::<usize>().expect("an array index")].clone(),
                    other => other.get(&token).unwrap_or_else(|| panic!("{reference}: no '{token}'")).clone(),
                };
            }
            found
        }
        Json::Object(members) => Json::Object(members.iter().map(|(name, v)| (name.clone(), resolve(v))).collect()),
        Json::Array(items) => Json::Array(items.iter().map(resolve).collect()),
        other => other.clone(),
    }
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = u32::from(chunk[0]) << 16 | u32::from(*chunk.get(1).unwrap_or(&0)) << 8 | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// A value in the form the suite writes it (README, "Values").
fn canonical(column: &Column, value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::String(i.to_string()),
        Value::Float(f) if f.is_nan() => Json::String("NaN".into()),
        Value::Float(f) if f.is_infinite() => Json::String(if *f > 0.0 { "Infinity" } else { "-Infinity" }.into()),
        Value::Float(f) => Json::Number(format!("{f:?}")),
        Value::Decimal(text) => Json::String(text.clone()),
        Value::String(text) => Json::String(text.clone()),
        Value::DateTime(ms) => Json::String(datetime_text(*ms)),
        Value::Binary(bytes) => Json::String(base64(bytes)),
        Value::Json(json) => json.clone(),
        Value::List(items) => Json::Array(
            items
                .iter()
                .map(|item| canonical(column.item.as_deref().expect("a list has an item"), item))
                .collect(),
        ),
        Value::Object(values) => Json::Object(
            column
                .fields
                .iter()
                .zip(values)
                .map(|(field, v)| (field.name.clone(), canonical(field, v)))
                .collect(),
        ),
    }
}

fn row_of(columns: &[Column], row: &[Value]) -> Json {
    Json::Object(
        columns
            .iter()
            .zip(row)
            .map(|(column, value)| (column.name.clone(), canonical(column, value)))
            .collect(),
    )
}

fn text(s: &str) -> Json {
    Json::String(s.into())
}

fn texts<S: AsRef<str>>(items: &[S], sorted: bool) -> Json {
    let mut items: Vec<String> = items.iter().map(|s| s.as_ref().to_owned()).collect();
    if sorted {
        items.sort();
    }
    Json::Array(items.into_iter().map(Json::String).collect())
}

fn column_of(c: &Column) -> Json {
    let mut out = vec![
        ("name".to_owned(), text(&c.name)),
        ("type".to_owned(), text(c.column_type.name())),
        ("nullable".to_owned(), Json::Bool(c.nullable)),
    ];
    if let Some(item) = &c.item {
        out.push(("item".into(), column_of(item)));
    }
    if c.column_type == Type::Object {
        out.push(("fields".into(), Json::Array(c.fields.iter().map(column_of).collect())));
    }
    Json::Object(out)
}

fn describe(reader: &Reader, table: &Table) -> Json {
    let indexes: Vec<String> = table.indexes().iter().map(|ix| format!("{}:{}", ix.column, ix.kind)).collect();
    Json::Object(vec![
        ("tables".into(), texts(&reader.tables(), false)),
        ("table".into(), text(table.name())),
        ("columns".into(), Json::Array(table.columns().iter().map(column_of).collect())),
        ("indexes".into(), texts(&indexes, true)),
        ("sortedBy".into(), texts(table.sorted_by(), false)),
        ("rowCount".into(), Json::Number(table.row_count().to_string())),
        ("metadata".into(), reader.metadata().clone()),
        ("readerFeatures".into(), texts(reader.reader_features(), true)),
        ("writerFeatures".into(), texts(reader.writer_features(), true)),
        ("encrypted".into(), Json::Bool(reader.is_encrypted())),
    ])
}

fn count_of(action: &Json, name: &str) -> Option<u64> {
    action.get(name).map(|v| v.as_f64().unwrap_or_else(|| panic!("{name} is a number")) as u64)
}

fn query_of(action: &Json) -> Query {
    Query {
        select: action.get("select").map(|s| {
            s.as_array()
                .expect("select is a list")
                .iter()
                .map(|n| n.as_str().expect("a column name").to_owned())
                .collect()
        }),
        filter: action.get("filter").cloned(),
        offset: count_of(action, "offset").unwrap_or(0),
        limit: count_of(action, "limit"),
        reverse: action.get("reverse").and_then(Json::as_bool).unwrap_or(false),
    }
}

fn rows_of(table: &Table, query: &Query) -> Result<Json, Error> {
    let found = table.rows(query)?;
    Ok(Json::Array(found.rows.iter().map(|row| row_of(&found.columns, row)).collect()))
}

fn result(name: &str, value: Json) -> Json {
    Json::Object(vec![(name.into(), value)])
}

/// Opens the file and does the case's one operation: the result as the suite writes it, or the library's error.
fn perform(case: &Json, file: &str) -> Result<Json, Error> {
    let secret = |name: &str| {
        case.get("open")
            .map(resolve)
            .and_then(|open| open.get(name).and_then(Json::as_str).map(str::to_owned))
    };
    let options = OpenOptions {
        key: secret("key"),
        password: secret("password"),
    };
    let reader = Reader::open_path_with(spec().join("fixtures").join(file), &options)?;
    let table = reader.table(case.get("table").map(|t| t.as_str().expect("table is a name")))?;
    let action = case.get("do").expect("a case has 'do'");
    Ok(match action.get("op").and_then(Json::as_str).expect("'do' has an op") {
        "open" => Json::Object(Vec::new()),
        "describe" => result("describe", describe(&reader, &table)),
        "rows" => result(
            "rows",
            rows_of(
                &table,
                &Query {
                    filter: None,
                    ..query_of(action)
                },
            )?,
        ),
        "find" => result("rows", rows_of(&table, &query_of(action))?),
        "count" => result("count", Json::Number(table.count(action.get("filter"))?.to_string())),
        "get" => result("row", row_of(table.columns(), &table.get(count_of(action, "row").expect("get has a row"))?)),
        "verify" => result("verify", result("checkedBy", text(reader.verify()?.checked_by.name()))),
        "read-all" => {
            // Everything a reader can be asked of a file: each table's description and rows, then the whole-file check.
            for name in reader.tables() {
                let table = reader.table(Some(name))?;
                describe(&reader, &table);
                rows_of(&table, &Query::default())?;
            }
            reader.verify()?;
            Json::Object(Vec::new())
        }
        // An operation of a level this library does not claim: its cases fail in the progress report.
        op => return Err(Error::Unsupported(format!("This library has no '{op}' yet"))),
    })
}

/// Whether two values are the same: numbers by value, the members of objects by name in any order.
fn same(expected: &Json, actual: &Json) -> bool {
    match (expected, actual) {
        (Json::Number(_), Json::Number(_)) => expected.as_f64() == actual.as_f64(),
        (Json::Array(a), Json::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y)),
        (Json::Object(a), Json::Object(b)) => a.len() == b.len() && a.iter().all(|(name, x)| actual.get(name).is_some_and(|y| same(x, y))),
        _ => expected == actual,
    }
}

/// Why a case fails for one file, or `None` when it passes.
fn failure(case: &Json, file: &str) -> Option<String> {
    let expected = resolve(case.get("expect").expect("a case has 'expect'"));
    let outcome = perform(case, file);
    let short = |v: &Json| {
        let s = v.to_string();
        if s.chars().count() > 600 {
            format!("{}...", s.chars().take(600).collect::<String>())
        } else {
            s
        }
    };
    let error_kind = expected.get("error").or(expected.get("errorIfAny")).and_then(Json::as_str);
    match (&outcome, error_kind) {
        (Err(e), Some(kind)) if e.kind() == kind => None,
        (Ok(_), Some(_)) if expected.get("errorIfAny").is_some() => None,
        (Err(e), kind) => Some(format!(
            "{} error: {e}{}",
            e.kind(),
            kind.map(|k| format!(" (expected a {k} error)")).unwrap_or_default()
        )),
        (Ok(actual), Some(kind)) => Some(format!("expected a {kind} error, got {}", short(actual))),
        (Ok(actual), None) => {
            // 'describe' is compared on the members the case lists (README, "What describe gives").
            let matches = match (expected.get("describe"), actual.get("describe")) {
                (Some(Json::Object(listed)), Some(given)) => listed.iter().all(|(name, x)| given.get(name).is_some_and(|y| same(x, y))),
                _ => same(&expected, actual),
            };
            (!matches).then(|| format!("expected {}, got {}", short(&expected), short(actual)))
        }
    }
}

/// Runs every case of a level: (cases, failures as text).
fn run_level(level: &str) -> (usize, Vec<String>) {
    let dir = spec().join("conformance/cases").join(level);
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    let mut cases = 0;
    let mut failures = Vec::new();
    for path in files {
        let group = read_json(&path);
        assert_eq!(group.get("level").and_then(Json::as_str), Some(level), "{}", path.display());
        for case in group.get("cases").and_then(Json::as_array).expect("a case file has cases") {
            cases += 1;
            let id = case.get("id").and_then(Json::as_str).expect("a case has an id");
            for file in case.get("files").and_then(Json::as_array).expect("a case has files") {
                let file = file.as_str().expect("a file name");
                if let Some(why) = failure(case, file) {
                    failures.push(format!("{id} [{file}]: {why}"));
                }
            }
        }
    }
    (cases, failures)
}

#[test]
fn the_levels_this_library_passes() {
    for level in LEVELS {
        let (cases, failures) = run_level(level);
        assert!(cases > 0, "level {level} has no cases");
        assert!(
            failures.is_empty(),
            "level {level}: {} failures in its {cases} cases (one line per case and file):\n{}",
            failures.len(),
            failures.join("\n")
        );
        println!("level {level}: {cases} cases pass");
    }
}

/// How far the library is with the levels it does not pass yet. Run with `cargo test -- --ignored --nocapture`.
#[test]
#[ignore = "a progress report, not a check"]
fn progress_on_the_other_levels() {
    let root = spec().join("conformance/cases");
    let mut levels: Vec<String> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    levels.sort();
    for level in levels.iter().filter(|level| !LEVELS.contains(&level.as_str())) {
        let (cases, failures) = run_level(level);
        println!(
            "level {level}: {} of {cases} cases pass",
            cases
                - failures
                    .iter()
                    .map(|f| f.split(" [").next().unwrap_or(""))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
        );
    }
}
