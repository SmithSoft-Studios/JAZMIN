//! Runs the format's conformance suite (`spec/conformance`): each case names a fixture, how to open it, one thing to
//! do and the result. A case with an operation this runner does not know fails; none is skipped.

use std::fs;
use std::path::{Path, PathBuf};

use jazmin::{
    append, apply_changes, datetime_text, update, verify_publisher_trusting, write_changes, Access, AccessState, AddFile, Append, ApplyOptions, Changes, Codec,
    Column, ColumnGroup, EditLimit, EditSettings, Error, FileContent, FileLock, FileSource, Grant, Granted, Json, Mask, MaskShow, OpenOptions, Package,
    PublisherIdentity, PublisherOptions, Query, Reader, SortKey, StatusAnswer, StoreFile, Table, TableChanges, Type, Update, Value, WriteOptions, WriteTable,
    Writer,
};

/// The levels of the suite this library passes. `the_levels_this_library_passes` fails if any of their cases fails.
const LEVELS: [&str; 8] = ["plain", "query", "encrypted", "shared", "files", "signed", "merged", "versions"];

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
    let mut members = vec![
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
    ];
    // The whole order, only when a key compares text another way (spec 6.7).
    if !table.sort().is_empty() {
        let keys = table.sort().iter().map(|key| {
            Json::Object(vec![
                ("column".into(), text(&key.column)),
                ("nocase".into(), Json::Bool(key.nocase)),
                ("natural".into(), Json::Bool(key.natural)),
            ])
        });
        members.insert(5, ("sort".into(), Json::Array(keys.collect())));
    }
    // The PBKDF2 rounds of a password file (spec 7.2); left out for any other file.
    if let Some(iterations) = reader.password_iterations() {
        members.push(("kdfIterations".into(), Json::Number(iterations.to_string())));
    }
    Json::Object(members)
}

fn count_of(action: &Json, name: &str) -> Option<u64> {
    action.get(name).map(|v| v.as_f64().unwrap_or_else(|| panic!("{name} is a number")) as u64)
}

/// The rows an action asks for. A negative offset or limit (spec 9.6) cannot be given to the core, whose counts are
/// unsigned: the type refuses it, and this says so as the refusal the case expects. (A cast would make 0 of it.)
fn query_of(action: &Json) -> Result<Query, Error> {
    for name in ["offset", "limit"] {
        if action.get(name).and_then(Json::as_f64).is_some_and(|count| count < 0.0) {
            return Err(Error::Validation(format!("{name} must be a whole number that is not negative")));
        }
    }
    Ok(Query {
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
    })
}

fn rows_of(table: &Table, query: &Query) -> Result<Json, Error> {
    let found = table.rows(query)?;
    Ok(Json::Array(found.rows.iter().map(|row| row_of(&found.columns, row)).collect()))
}

/// SHA-256 (FIPS 180-4) as lower-case hex, written out here so that what the library read is checked by code that
/// is not the library's.
fn sha256_hex(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
        0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut message = bytes.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(bytes.len() as u64 * 8).to_be_bytes());
    for block in message.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let choose = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(choose).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let majority = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            v = [
                t1.wrapping_add(s0.wrapping_add(majority)),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for (total, add) in h.iter_mut().zip(v) {
            *total = total.wrapping_add(add);
        }
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

#[test]
fn the_sha256_of_this_file_is_the_standards() {
    // FIPS 180-4, appendix B.1 and B.2, and the empty message.
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
}

fn number(n: u64) -> Json {
    Json::Number(n.to_string())
}

/// XML text in the form cases compare (README, "The XML of a shape"): the declaration and the whitespace between
/// elements are dropped, an empty element is a start tag and an end tag, and text and attribute values are written
/// with `&`, `<`, `>` and `"` escaped and no other character reference.
fn comparable_xml(text: &str) -> String {
    const SPACE: [char; 4] = [' ', '\t', '\r', '\n'];
    fn escaped(out: &mut String, text: &str) {
        for c in text.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                c => out.push(c),
            }
        }
    }
    // Text with its references resolved, then escaped the one way. First it is made what an XML reader gives for the
    // text as written (XML 1.0, 2.11 and 3.3.3): a line end is a line feed, and in an attribute's value a tab and a
    // line end are each a space. A character reference is not text as written: a carriage return that is to come
    // back is written as one.
    fn encode(out: &mut String, text: &str, attribute: bool) {
        let read = text.replace("\r\n", "\n").replace('\r', "\n");
        let read = if attribute { read.replace(['\t', '\n'], " ") } else { read };
        let mut rest = read.as_str();
        while let Some(at) = rest.find('&') {
            escaped(out, &rest[..at]);
            let tail = &rest[at + 1..];
            let reference = tail.find(';').map(|end| (&tail[..end], &tail[end + 1..]));
            let resolved = reference.and_then(|(name, after)| {
                let c = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => match name.strip_prefix("#x") {
                        Some(hex) => u32::from_str_radix(hex, 16).ok().and_then(char::from_u32),
                        None => name.strip_prefix('#').and_then(|digits| digits.parse().ok()).and_then(char::from_u32),
                    },
                };
                c.map(|c| (c, after))
            });
            match resolved {
                Some((c, after)) => {
                    escaped(out, c.encode_utf8(&mut [0; 4]));
                    rest = after;
                }
                None => {
                    out.push_str("&amp;");
                    rest = tail;
                }
            }
        }
        escaped(out, rest);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        if !rest[..at].trim_matches(SPACE).is_empty() {
            encode(&mut out, &rest[..at], false);
        }
        // A tag ends at the first `>` that is not inside an attribute's quotes.
        let tag = &rest[at..];
        let mut quoted = false;
        let end = tag.find(|c| {
            quoted ^= c == '"';
            c == '>' && !quoted
        });
        let end = end.unwrap_or(tag.len() - 1);
        let (inner, after) = (&tag[1..end], &tag[end + 1..]);
        rest = after;
        if inner.starts_with('?') {
            continue;
        }
        if let Some(name) = inner.strip_prefix('/') {
            out.push_str(&format!("</{}>", name.trim_matches(SPACE)));
            continue;
        }
        let (inner, empty) = match inner.strip_suffix('/') {
            Some(inner) => (inner, true),
            None => (inner, false),
        };
        let name_end = inner.find(SPACE).unwrap_or(inner.len());
        let name = &inner[..name_end];
        out.push('<');
        out.push_str(name);
        let mut attributes = &inner[name_end..];
        while let Some(equals) = attributes.find('=') {
            let value = &attributes[equals + 1..];
            let Some(open) = value.find('"') else { break };
            let Some(close) = value[open + 1..].find('"') else { break };
            out.push(' ');
            out.push_str(attributes[..equals].trim_matches(SPACE));
            out.push_str("=\"");
            encode(&mut out, &value[open + 1..open + 1 + close], true);
            out.push('"');
            attributes = &value[open + close + 2..];
        }
        out.push('>');
        if empty {
            out.push_str(&format!("</{name}>"));
        }
    }
    if !rest.trim_matches(SPACE).is_empty() {
        encode(&mut out, rest, false);
    }
    out
}

/// JSON text in the form cases compare (README, "The text of a shape"): no whitespace between tokens. Strings and
/// numbers stay as the library wrote them: it writes strings in the suite's one way already, and a case that shows
/// otherwise should fail.
fn comparable_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut in_string, mut escaped) = (false, false);
    for c in text.chars() {
        if in_string {
            out.push(c);
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if !c.is_whitespace() {
            out.push(c);
            in_string = c == '"';
        }
    }
    out
}

/// A lock as the suite writes it.
fn lock_json(l: &jazmin::LockInfo) -> Json {
    let mut members = vec![
        ("id".to_owned(), text(&l.id)),
        ("kind".into(), text(l.kind.name())),
        ("unlocked".into(), Json::Bool(l.unlocked)),
    ];
    if let Some(service) = &l.key_service {
        members.push(("keyService".into(), text(service)));
    }
    Json::Object(members)
}

fn result(name: &str, value: Json) -> Json {
    Json::Object(vec![(name.into(), value)])
}

/// Milliseconds since 1970 of `YYYY-MM-DDTHH:MM:SS.mmmZ`, the one form the suite writes a time in.
fn instant(text: &str) -> i64 {
    let number = |range: std::ops::Range<usize>| text[range].parse::<i64>().expect("a time as the suite writes it");
    assert!(text.len() == 24 && text.ends_with('Z'), "{text}");
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    // Days from 1970-01-01 (the civil calendar, as in Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    ((days * 24 + number(11..13)) * 60 + number(14..16)) * 60_000 + number(17..19) * 1000 + number(20..23)
}

/// `verify-publisher` (README, "Publisher signatures"): the file is not opened as a reader. The case gives all that a
/// reader holds: the roots it trusts, the arc of the certifier's identifiers, the time, a revocation list, an online
/// status answer, and in `open` the file's key or password, which only reads the facts.
fn verify_publisher_case(case: &Json, file: &str) -> Result<Json, Error> {
    let action = case.get("do").expect("a case has 'do'");
    let given = |name: &str| action.get(name).and_then(Json::as_str);
    let text = |file: &str| fs::read_to_string(spec().join(file)).expect("a file the case names").trim().to_owned();
    let secret = |name: &str| {
        case.get("open")
            .map(resolve)
            .and_then(|open| open.get(name).and_then(Json::as_str).map(str::to_owned))
    };
    let options = PublisherOptions {
        key: secret("key"),
        password: secret("password"),
        revocation_list: given("revocationList").map(text),
        status_answer: action.get("statusAnswer").map(|answer| StatusAnswer {
            answer: text(answer.get("file").and_then(Json::as_str).expect("statusAnswer names its file")),
            nonce: answer.get("nonce").and_then(Json::as_str).expect("statusAnswer has a nonce").to_owned(),
        }),
    };
    let roots: Vec<Vec<u8>> = action
        .get("roots")
        .and_then(Json::as_array)
        .expect("verify-publisher has roots")
        .iter()
        .map(|root| fs::read(spec().join(root.as_str().expect("a root's file"))).expect("a root"))
        .collect();
    let source = FileSource::new(fs::File::open(spec().join("fixtures").join(file))?)?;
    let at = instant(given("at").expect("verify-publisher has a time"));
    let r = verify_publisher_trusting(&source, &options, &roots, given("arc").expect("verify-publisher has an arc"), at)?;
    let optional = |value: &Option<String>| value.as_deref().map_or(Json::Null, text_json);
    let time = |value: Option<i64>| value.map_or(Json::Null, |ms| text_json(&datetime_text(ms)));
    let who = |p: &PublisherIdentity| {
        vec![
            ("name".to_owned(), optional(&p.name)),
            ("organization".to_owned(), optional(&p.organization)),
            ("registration".to_owned(), optional(&p.registration)),
            ("country".to_owned(), optional(&p.country)),
            ("domain".to_owned(), optional(&p.domain)),
            ("kind".to_owned(), optional(&p.kind)),
        ]
    };
    let mut members = vec![
        ("status".to_owned(), text_json(r.status.name())),
        ("reason".to_owned(), r.reason.map_or(Json::Null, text_json)),
    ];
    members.extend(who(&r.publisher));
    members.extend([
        ("code".to_owned(), optional(&r.code)),
        ("documentKind".to_owned(), optional(&r.document_kind)),
        ("credential".to_owned(), optional(&r.credential)),
        ("signedAt".to_owned(), time(r.signed_at)),
        ("timestamp".to_owned(), time(r.timestamp)),
        ("cosigners".to_owned(), Json::Array(r.cosigners.iter().map(|c| Json::Object(who(c))).collect())),
        (
            "facts".to_owned(),
            r.facts.as_ref().map_or(Json::Null, |facts| {
                Json::Object(facts.iter().map(|(name, value)| (name.clone(), text_json(value))).collect())
            }),
        ),
        ("factsNeedKey".to_owned(), Json::Bool(r.facts_need_key)),
        (
            "statusAnswer".to_owned(),
            r.status_answer.as_ref().map_or(Json::Null, |s| {
                Json::Object(vec![("status".to_owned(), text_json(&s.status)), ("from".to_owned(), time(s.from))])
            }),
        ),
        ("checkedAt".to_owned(), time(r.checked_at)),
    ]);
    Ok(result("publisher", Json::Object(members)))
}

fn text_json(s: &str) -> Json {
    Json::String(s.into())
}

/// Opens the file and does the case's one operation: the result as the suite writes it, or the library's error.
fn perform(case: &Json, file: &str) -> Result<Json, Error> {
    if case.get("do").and_then(|action| action.get("op")).and_then(Json::as_str) == Some("verify-publisher") {
        return verify_publisher_case(case, file);
    }
    let secret = |name: &str| {
        case.get("open")
            .map(resolve)
            .and_then(|open| open.get(name).and_then(Json::as_str).map(str::to_owned))
    };
    // The time the reader takes as the current time (spec 7.7), written as the suite writes a datetime.
    let now = case
        .get("open")
        .and_then(|open| open.get("now"))
        .map(|now| instant(now.as_str().expect("now is text")));
    // Open the file as of an earlier version (spec 11.3), when the case asks for it.
    let as_of = case
        .get("open")
        .and_then(|open| open.get("asOf"))
        .map(|v| v.as_f64().expect("asOf is a number") as u64);
    let options = OpenOptions {
        key: secret("key"),
        password: secret("password"),
        unlock_token: secret("unlockToken"),
        now,
        // The suite only reads: no record of a key's last use is kept (spec/conformance/README.md, "The clock").
        access_state: AccessState::Off,
        as_of,
    };
    let reader = Reader::open_path_with(spec().join("fixtures").join(file), &options)?;
    // Locks of stored files (spec 6.8.1) are opened once the file is, in the order given.
    let unlocks = case.get("open").and_then(|open| open.get("unlock")).and_then(Json::as_array);
    for unlock in unlocks.into_iter().flatten().map(resolve) {
        let given = |name: &str| unlock.get(name).and_then(Json::as_str);
        reader.unlock(given("lock").expect("an unlock names its lock"), given("password"), given("unlockToken"))?;
    }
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
                    ..query_of(action)?
                },
            )?,
        ),
        "find" => result("rows", rows_of(&table, &query_of(action)?)?),
        "count" => result("count", Json::Number(table.count(action.get("filter"))?.to_string())),
        "get" => result("row", row_of(table.columns(), &table.get(count_of(action, "row").expect("get has a row"))?)),
        "verify" => result("verify", result("checkedBy", text(reader.verify()?.checked_by.name()))),
        "versions" => {
            // The versions a file holds (spec 11.3), newest first. writtenAt is left out of the comparison: it is a
            // real time that differs per fixture and is text through the C interface, so only version, note and rows
            // are compared.
            let Json::Array(entries) = jazmin::describe::versions(&reader)? else {
                panic!("versions is an array")
            };
            let trimmed = entries
                .into_iter()
                .map(|entry| {
                    let Json::Object(members) = entry else { panic!("a version is an object") };
                    Json::Object(members.into_iter().filter(|(name, _)| name != "writtenAt").collect())
                })
                .collect();
            result("versions", Json::Array(trimmed))
        }
        "send" => {
            // A change file made with this key (spec 7.9): {} when the key may send these changes, else the refusal.
            change_file(&reader, table.columns(), action)?;
            Json::Object(Vec::new())
        }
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
        "files" => {
            let file = |f: &jazmin::EmbeddedFile| {
                let mut members = vec![
                    ("path".to_owned(), text(&f.path)),
                    ("type".into(), text(&f.media_type)),
                    ("size".into(), number(f.size)),
                    ("sha256".into(), text(&f.sha256)),
                ];
                if let Some(lock) = &f.lock {
                    members.push(("lock".into(), text(lock)));
                }
                Json::Object(members)
            };
            result("files", Json::Array(reader.files()?.iter().map(file).collect()))
        }
        "access" => {
            // Who the file is shared with (spec 7.6.5), in the core's own JSON; the partitions in the order of their
            // names as text.
            let Some(mut info) = table.access()? else {
                return Ok(result("access", Json::Null));
            };
            info.visible_partitions.sort();
            result("access", Json::parse(&info.json()).expect("the core's JSON is JSON"))
        }
        "locks" => result("locks", Json::Array(reader.locks()?.iter().map(lock_json).collect())),
        "merged" => {
            // Each masked column as one column (spec 7.6.8), as exports give it; a table with none, as it is.
            let reveal = match action.get("reveal") {
                None | Some(Json::Bool(true)) => jazmin::RevealMasked::All,
                Some(Json::Bool(false)) => jazmin::RevealMasked::Nothing,
                Some(only) => jazmin::RevealMasked::Only(
                    only.as_array()
                        .expect("reveal is true, false or a list")
                        .iter()
                        .map(|name| name.as_str().expect("a column name").to_owned())
                        .collect(),
                ),
            };
            let query = query_of(action)?;
            let (columns, rows) = match table.masked_view(query.select.as_deref(), &reveal)? {
                Some(view) => {
                    let found = table.rows(&view.query(&query))?;
                    (view.columns().to_vec(), found.rows.into_iter().map(|row| view.row(row)).collect())
                }
                None => {
                    let found = table.rows(&query)?;
                    (found.columns, found.rows)
                }
            };
            let named = |column: &Column| {
                Json::Object(vec![
                    ("name".to_owned(), text(&column.name)),
                    ("type".to_owned(), text(column.column_type.name())),
                ])
            };
            let members = vec![
                ("columns".to_owned(), Json::Array(columns.iter().map(named).collect())),
                (
                    "rows".to_owned(),
                    Json::Array(rows.iter().map(|row: &Vec<Value>| row_of(&columns, row)).collect()),
                ),
            ];
            result("merged", Json::Object(members))
        }
        "masked" => {
            let masked = |m: &jazmin::MaskedColumn| {
                let mut members = vec![
                    ("column".to_owned(), text(&m.column)),
                    ("type".into(), text(&m.type_name)),
                    ("group".into(), text(&m.group)),
                    ("lock".into(), lock_json(&m.lock)),
                ];
                if let Some(shown) = &m.shown {
                    members.push(("shown".into(), text(shown)));
                }
                if let Some(unmasked) = &m.unmasked {
                    members.push(("unmasked".into(), text(unmasked)));
                }
                members.push(("at".into(), Json::Number(m.at.to_string())));
                Json::Object(members)
            };
            result("masked", Json::Array(table.masked()?.iter().map(masked).collect()))
        }
        "shapes" => {
            let shape = |s: &jazmin::SavedShape| {
                let mut members = vec![("name".to_owned(), text(&s.name))];
                if let Some(description) = &s.description {
                    members.push(("description".into(), text(description)));
                }
                if s.default {
                    members.push(("default".into(), Json::Bool(true)));
                }
                if let Some(table) = &s.table {
                    members.push(("table".into(), text(table)));
                }
                members.push(("shape".into(), s.shape.clone()));
                Json::Object(members)
            };
            result("shapes", Json::Array(reader.shapes()?.iter().map(shape).collect()))
        }
        "package" => result("package", reader.package()?.unwrap_or(Json::Null)),
        "shape" => {
            let options = jazmin::ShapeOptions {
                filter: action.get("filter").cloned(),
                pretty: action.get("pretty").and_then(Json::as_bool).unwrap_or(false),
            };
            // Text where a shape goes is the name of a saved shape, which reads the table it was saved for.
            let shape = action.get("shape").expect("shape has a shape");
            if action.get("format").and_then(Json::as_str) == Some("xml") {
                let root = action.get("root").and_then(Json::as_str).unwrap_or("export");
                let xml = match shape {
                    Json::String(name) => reader.saved_shape_xml(name, &options, root)?,
                    shape => table.shape_xml(shape, &options, root)?,
                };
                return Ok(result("xml", text(&comparable_xml(&xml))));
            }
            let json = match shape {
                Json::String(name) => reader.saved_shape_json(name, &options)?,
                shape => table.shape_json(shape, &options)?,
            };
            result("json", text(&comparable_json(&json)))
        }
        "actions" => {
            let path = action.get("path").and_then(Json::as_str).expect("actions has a path");
            let files = reader.files()?;
            let file = files.iter().find(|f| f.path == path);
            // A reader lists files; a path that is not in the list is the caller's mistake.
            let file = file.ok_or_else(|| Error::Validation(format!("No file '{path}' is visible with this key")))?;
            result("actions", file.actions.clone())
        }
        "read-file" => {
            // What was read, not what the file says of it: the bytes' own length and SHA-256.
            let bytes = reader.read_file(action.get("path").and_then(Json::as_str).expect("read-file has a path"))?;
            let read = vec![("size".into(), number(bytes.len() as u64)), ("sha256".into(), text(&sha256_hex(&bytes)))];
            result("file", Json::Object(read))
        }
        "read-file-range" => {
            let path = action.get("path").and_then(Json::as_str).expect("read-file-range has a path");
            let bytes = reader.read_file_range(path, count_of(action, "start").unwrap_or(0), count_of(action, "end"))?;
            result("bytes", text(&base64(&bytes)))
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
    // The write and sequences levels have a test of their own: `the_write_level`.
    for level in levels
        .iter()
        .filter(|level| !LEVELS.contains(&level.as_str()) && *level != "write" && *level != "sequences")
    {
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

// ---- The write level: this library writes each case, then reads it as the case's checks say ----

fn type_named(name: &str) -> Type {
    match name {
        "bool" => Type::Bool,
        "int" => Type::Int,
        "float" => Type::Float,
        "decimal" => Type::Decimal,
        "string" => Type::String,
        "datetime" => Type::DateTime,
        "binary" => Type::Binary,
        "json" => Type::Json,
        "list" => Type::List,
        "object" => Type::Object,
        other => panic!("a type the suite does not use: {other}"),
    }
}

/// A column as a `write` case gives it: `name`, `type`, `nullable` (true when left out), `description`,
/// `attributes`, a list's `item` and an object's `fields`.
fn column_from(given: &Json) -> Column {
    let text = |name: &str| given.get(name).and_then(Json::as_str).map(str::to_owned);
    Column {
        name: text("name").unwrap_or_else(|| "item".into()),
        column_type: type_named(&text("type").expect("a column has a type")),
        nullable: !matches!(given.get("nullable"), Some(Json::Bool(false))),
        description: text("description"),
        attributes: given.get("attributes").cloned(),
        item: given.get("item").map(|item| Box::new(column_from(item))),
        fields: given
            .get("fields")
            .and_then(Json::as_array)
            .map_or_else(Vec::new, |fields| fields.iter().map(column_from).collect()),
    }
}

fn unbase64(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=') {
        let v = ALPHABET.iter().position(|a| *a == c).expect("base64") as u32;
        bits = (bits << 6) | v;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// A value as the suite writes it (README, "Values"), as this library takes it: the inverse of `canonical`.
fn native(column: &Column, value: &Json) -> Value {
    if matches!(value, Json::Null) {
        return Value::Null;
    }
    let text = || value.as_str().unwrap_or_else(|| panic!("{}: {value:?} is not text", column.name)).to_owned();
    match column.column_type {
        Type::Bool => Value::Bool(matches!(value, Json::Bool(true))),
        Type::Int => Value::Int(text().parse().expect("an int as text")),
        Type::Float => match value {
            Json::String(s) => Value::Float(match s.as_str() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                other => panic!("a float as text: {other}"),
            }),
            _ => Value::Float(value.as_f64().expect("a float")),
        },
        Type::Decimal => Value::Decimal(text()),
        Type::String => Value::String(text()),
        Type::DateTime => Value::DateTime(instant(&text())),
        Type::Binary => Value::Binary(unbase64(&text())),
        Type::Json => Value::Json(value.clone()),
        Type::List => {
            let item = column.item.as_deref().expect("a list has an item");
            Value::List(value.as_array().expect("a list").iter().map(|v| native(item, v)).collect())
        }
        Type::Object => Value::Object(
            column
                .fields
                .iter()
                .map(|field| native(field, value.get(&field.name).unwrap_or(&Json::Null)))
                .collect(),
        ),
    }
}

/// A table of a `write` case: its definition and its rows.
fn table_from(given: &Json) -> (WriteTable, Vec<Vec<Value>>) {
    let columns_json = resolve(given.get("columns").expect("a table has columns"));
    let columns_json = columns_json.as_array().expect("columns are a list");
    let columns: Vec<Column> = columns_json.iter().map(column_from).collect();
    let mut indexes = Vec::new();
    for (column, given) in columns.iter().zip(columns_json) {
        for kind in given.get("index").and_then(Json::as_array).into_iter().flatten() {
            indexes.push(jazmin::Index {
                column: column.name.clone(),
                kind: kind.as_str().expect("an index kind").into(),
            });
        }
    }
    let keys: Vec<SortKey> = given
        .get("sortedBy")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|key| match key {
            Json::String(name) => SortKey::new(name.as_str()),
            _ => SortKey {
                column: key.get("column").and_then(Json::as_str).expect("a key's column").into(),
                nocase: matches!(key.get("nocase"), Some(Json::Bool(true))),
                natural: matches!(key.get("natural"), Some(Json::Bool(true))),
            },
        })
        .collect();
    let (sorted_by, sort) = if keys.iter().all(|key| !key.nocase && !key.natural) {
        (keys.into_iter().map(|key| key.column).collect(), Vec::new())
    } else {
        (Vec::new(), keys)
    };
    let rows = resolve(given.get("rows").expect("a table has rows"))
        .as_array()
        .expect("rows are a list")
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|column| native(column, row.get(&column.name).unwrap_or(&Json::Null)))
                .collect()
        })
        .collect();
    let name = given.get("name").and_then(Json::as_str).unwrap_or_default().to_owned();
    (
        WriteTable {
            name,
            columns,
            indexes,
            sorted_by,
            sort,
            ..WriteTable::default()
        },
        rows,
    )
}

fn names(list: &Json) -> Vec<String> {
    let names = list.as_array().expect("a list of names").iter();
    names.map(|name| name.as_str().expect("a name").to_owned()).collect()
}

fn flag(given: Option<&Json>) -> Option<bool> {
    match given {
        Some(Json::Bool(flag)) => Some(*flag),
        _ => None,
    }
}

/// A grant of a shared file (README, "Sequences"). `rows` and `columns` left out: all.
fn grant_from(given: &Json) -> Grant {
    let granted = |name: &str| given.get(name).filter(|list| list.as_array().is_some()).map(names);
    Grant {
        key: resolve(given.get("key").expect("a grant has a key")).as_str().expect("a key").to_owned(),
        rows: granted("rows").map_or(Granted::All, Granted::Named),
        columns: granted("columns").map_or(Granted::All, Granted::Named),
        // The file groups the key sees besides everyone's and its partitions'; `None` when not given: no others.
        files: granted("files").map(Granted::Named),
        label: given.get("label").and_then(Json::as_str).map(str::to_owned),
        expires: given.get("expires").and_then(Json::as_str).map(instant),
        // {}: no limit.
        edit: given.get("edit").map(|limit| EditLimit {
            columns: limit.get("columns").map(names),
            add: flag(limit.get("add")),
            delete: flag(limit.get("delete")),
        }),
        ..Grant::default()
    }
}

/// A column's mask (README, "Sequences"): its lock, what a masked value shows, and the rows that are masked.
fn mask_from(column: &str, given: &Json) -> Mask {
    let number = |name: &str| given.get("show").and_then(|show| show.get(name)).and_then(Json::as_f64).map(|n| n as u32);
    let show = match given.get("show") {
        None | Some(Json::String(_)) => MaskShow::None,
        Some(show) => match (show.get("column").and_then(Json::as_str), show.get("keepFormat"), number("first")) {
            (Some(name), ..) => MaskShow::Column(name.to_owned()),
            (_, Some(_), _) => MaskShow::KeepFormat {
                last: number("last").unwrap_or(4),
            },
            (_, _, Some(first)) => MaskShow::FirstLast {
                first,
                last: number("last").unwrap_or(0),
            },
            _ => MaskShow::Last(number("last").unwrap_or(0)),
        },
    };
    Mask {
        show,
        rows: given.get("rows").cloned(),
        ..Mask::new(column, given.get("lock").and_then(Json::as_str).expect("a mask has a lock"))
    }
}

/// The members of a JSON object, in its order; none for anything else.
fn members(given: Option<&Json>) -> &[(String, Json)] {
    match given {
        Some(Json::Object(members)) => members,
        _ => &[],
    }
}

/// The document's settings with what keys may send back (spec 7.9); `null`: nothing.
fn settings_from(edit: &Json) -> Package {
    let edit = edit.get("key").map(|key| EditSettings {
        key: names(key),
        columns: edit.get("columns").map(names).unwrap_or_default(),
        add: flag(edit.get("add")),
        delete: flag(edit.get("delete")),
        ..EditSettings::default()
    });
    Package { edit, ..Package::default() }
}

/// The change file that `reader`'s key makes of the rows `given` updates, adds and deletes (spec 7.9).
fn change_file(reader: &Reader, columns: &[Column], given: &Json) -> Result<Vec<u8>, Error> {
    let changed = |name: &str| -> Vec<Vec<(String, Value)>> {
        let rows = given.get(name).and_then(Json::as_array).into_iter().flatten();
        rows.map(|row| {
            let Json::Object(members) = row else { panic!("a changed row is an object") };
            let value = |name: &str, value: &Json| {
                let column = columns.iter().find(|c| c.name == name).expect("a column of the table");
                native(column, value)
            };
            members.iter().map(|(name, given)| (name.clone(), value(name, given))).collect()
        })
        .collect()
    };
    let changes = Changes {
        update: changed("update"),
        add: changed("add"),
        delete: changed("delete"),
    };
    write_changes(reader, &changes, None, None)
}

/// What an `apply` step gave, in the form of its `expect`: the counts, or the kind of error.
fn applied(path: &Path, change: &[u8], key: Option<String>, overwrite: bool) -> Json {
    let options = ApplyOptions {
        key,
        overwrite,
        ..ApplyOptions::default()
    };
    let count = |name: &str, n: u64| (name.to_owned(), Json::Number(n.to_string()));
    Json::Object(match apply_changes(path, change, &options) {
        Ok(done) => vec![
            count("updated", done.updated),
            count("added", done.added),
            count("deleted", done.deleted),
            count("conflicts", done.conflicts.len() as u64),
            count("refused", done.refused.len() as u64),
        ],
        Err(e) => vec![("error".to_owned(), text(e.kind()))],
    })
}

/// One step of a `sequences` case, by the file's owner.
fn step(kind: &str, given: &Json, key: Option<String>, password: Option<String>, path: &Path) -> Result<(), Error> {
    // The table's columns as the file has them now: a mask may have given it a column of what it shows, or of the
    // values that are not masked. A row leaves those empty, and the writer fills them by the mask's rule.
    let options = OpenOptions {
        key: key.clone(),
        password: password.clone(),
        access_state: AccessState::Off,
        ..OpenOptions::default()
    };
    let columns: Vec<Column> = Reader::open_path_with(path, &options)?.table(None)?.columns().to_vec();
    let rows = given.get("insert").and_then(Json::as_array).into_iter().flatten();
    let row = |row: &Json| columns.iter().map(|c| native(c, row.get(&c.name).unwrap_or(&Json::Null))).collect();
    let insert: Vec<Vec<Value>> = rows.map(row).collect();
    let grants: Vec<Grant> = given.get("grants").and_then(Json::as_array).into_iter().flatten().map(grant_from).collect();
    // Stored files a step adds or replaces (spec 6.8), and the paths it removes.
    let add_files: Vec<AddFile> = given
        .get("addFiles")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|f| {
            let (file, bytes) = stored_file(f);
            AddFile {
                file,
                content: FileContent::Bytes(bytes),
            }
        })
        .collect();
    let remove_files: Vec<String> = given
        .get("removeFiles")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_owned)
        .collect();
    if kind == "append" {
        let changes = Append {
            key,
            password,
            insert,
            grants,
            add_files,
            remove_files,
            ..Append::default()
        };
        return append(path, &changes).map(|_| ());
    }
    // Locks a step adds or changes (spec 6.8.1): a new password for a lock the file has, keeping its KDF count.
    let locks: Vec<FileLock> = given
        .get("locks")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|lock| FileLock {
            password: lock.get("password").and_then(Json::as_str).map(str::to_owned),
            iterations: lock.get("iterations").and_then(Json::as_f64).map_or(FileLock::new("").iterations, |n| n as u32),
            ..FileLock::new(lock.get("id").and_then(Json::as_str).expect("a lock has an id"))
        })
        .collect();
    // A mask given or changed; `null` takes it away.
    let masks = members(given.get("masks"));
    let table = TableChanges {
        insert,
        delete: given.get("delete").cloned(),
        masks: masks
            .iter()
            .filter(|(_, mask)| !matches!(mask, Json::Null))
            .map(|(column, mask)| mask_from(column, mask))
            .collect(),
        unmask: masks
            .iter()
            .filter(|(_, mask)| matches!(mask, Json::Null))
            .map(|(column, _)| column.clone())
            .collect(),
        ..TableChanges::default()
    };
    let changes = Update {
        key,
        password,
        tables: vec![(String::new(), table)],
        grants,
        add_files,
        remove_files,
        locks,
        revoke: given
            .get("revoke")
            .map(|keys| names(&Json::Array(keys.as_array().expect("keys").iter().map(resolve).collect())))
            .unwrap_or_default(),
        package: given.get("edit").map(settings_from),
        ..Update::default()
    };
    update(path, &changes).map(|_| ())
}

/// A stored file's bytes (spec 6.8): its text as UTF-8, its base64, or a unit repeated to a size.
fn stored_bytes(content: &Json) -> Vec<u8> {
    if let Some(text) = content.get("text").and_then(Json::as_str) {
        return text.as_bytes().to_vec();
    }
    if let Some(b64) = content.get("base64").and_then(Json::as_str) {
        return unbase64(b64);
    }
    let unit = unbase64(content.get("repeat").and_then(Json::as_str).expect("repeat is base64"));
    let size = content.get("size").and_then(Json::as_f64).expect("a file has a size") as usize;
    (0..size).map(|i| unit[i % unit.len()]).collect()
}

/// A stored file as the writer takes it (spec 6.8): its path and bytes, with its type, groups, actions and lock.
fn stored_file(given: &Json) -> (StoreFile, Vec<u8>) {
    let file = StoreFile {
        path: given.get("path").and_then(Json::as_str).expect("a file has a path").to_owned(),
        media_type: given.get("type").and_then(Json::as_str).map(str::to_owned),
        groups: given
            .get("groups")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect(),
        actions: members(given.get("actions"))
            .iter()
            .filter_map(|(name, value)| value.as_bool().map(|allowed| (name.clone(), allowed)))
            .collect(),
        lock: given.get("lock").and_then(Json::as_str).map(str::to_owned),
        ..StoreFile::default()
    };
    (file, stored_bytes(given.get("content").expect("a file has content")))
}

/// A step the writer must refuse leaves the file as it was and nothing of its own beside it (spec 11, 11.2): the bytes
/// unchanged, no half-written temp file, and a lock file only if a `hold` made it, holding the bytes it was given.
fn refusal_kept(path: &Path, lock_path: &Path, before: &[u8], held: Option<&str>, label: &str) -> Result<(), Error> {
    if fs::read(path)? != before {
        return Err(Error::Validation(format!("{label} changed the file")));
    }
    let base = path.file_name().expect("a file name").to_string_lossy().into_owned();
    let lock_name = format!("{base}.lock");
    for entry in fs::read_dir(path.parent().expect("a parent"))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name != base && name != lock_name && name.starts_with(&base) {
            return Err(Error::Validation(format!("{label} left {name} beside the file")));
        }
    }
    match held {
        None if lock_path.exists() => return Err(Error::Validation(format!("{label} left a lock file"))),
        Some(text) if fs::read_to_string(lock_path)? != text => return Err(Error::Validation(format!("{label} changed the lock file"))),
        _ => {}
    }
    Ok(())
}

/// Writes a `write` case to `path`, and then does the steps of a `sequences` case; an error is the writer's refusal.
fn write_case(given: &Json, steps: Option<&Json>, path: &Path) -> Result<(), Error> {
    let key = given.get("key").map(|key| resolve(key).as_str().expect("a key").to_owned());
    // The password a non-shared file was written with: a step opens and rewrites the file with it, keeping its KDF count.
    let password = given.get("password").map(|p| resolve(p).as_str().expect("a password is text").to_owned());
    // The masks of a shared file's columns, and the locks that open them.
    let masked = given.get("columns").map(resolve);
    let masked = masked.as_ref().and_then(Json::as_array).into_iter().flatten();
    let masks: Vec<Mask> = masked
        .filter_map(|column| Some(mask_from(column.get("name")?.as_str()?, column.get("mask")?)))
        .collect();
    let locks = given.get("locks").and_then(Json::as_array).into_iter().flatten();
    let options = WriteOptions {
        key: key.clone(),
        access: given.get("access").map(|access| Access {
            partition_by: access.get("partitionBy").and_then(Json::as_str).map(str::to_owned),
            grants: access.get("grants").and_then(Json::as_array).into_iter().flatten().map(grant_from).collect(),
            column_groups: members(access.get("columnGroups"))
                .iter()
                .map(|(name, columns)| ColumnGroup {
                    name: name.clone(),
                    columns: names(columns),
                })
                .collect(),
            masks,
        }),
        locks: locks
            .map(|lock| FileLock {
                password: lock.get("password").and_then(Json::as_str).map(str::to_owned),
                iterations: lock.get("iterations").and_then(Json::as_f64).map_or(FileLock::new("").iterations, |n| n as u32),
                ..FileLock::new(lock.get("id").and_then(Json::as_str).expect("a lock has an id"))
            })
            .collect(),
        package: given.get("edit").map(settings_from),
        // A file encrypted with a password (spec 7.2, 7.3), and the KDF count it is written with, resolved or given.
        password: password.clone(),
        kdf_iterations: given
            .get("kdfIterations")
            .map(resolve)
            .and_then(|n| n.as_f64())
            .map_or(WriteOptions::default().kdf_iterations, |n| n as u32),
        chunk_rows: given
            .get("chunkRows")
            .and_then(Json::as_f64)
            .map_or(WriteOptions::default().chunk_rows, |n| n as usize),
        codec: match given.get("codec").and_then(Json::as_str) {
            Some("none") => Codec::None,
            _ => Codec::Deflate,
        },
        metadata: given.get("metadata").map(resolve),
        ..WriteOptions::default()
    };
    // The lock file another writer would make beside the file (spec 11.2), and the text a `hold` step put in it.
    let lock_path = {
        let mut p = path.as_os_str().to_owned();
        p.push(".lock");
        std::path::PathBuf::from(p)
    };
    let mut held: Option<String> = None;
    // A stale lock from an earlier run of the same case (a `hold` with no `release`): clear this runner's own leftover.
    let _ = fs::remove_file(&lock_path);
    let out = std::io::BufWriter::new(fs::File::create(path)?);
    let tables: Vec<(WriteTable, Vec<Vec<Value>>)> = match given.get("tables").and_then(Json::as_array) {
        Some(tables) => tables.iter().map(table_from).collect(),
        None => vec![table_from(given)],
    };
    let mut writer = if given.get("tables").is_some() {
        Writer::with_tables(out, tables.iter().map(|(table, _)| table.clone()).collect(), &options)?
    } else {
        let (table, _) = &tables[0];
        let options = WriteOptions {
            indexes: table.indexes.clone(),
            sorted_by: table.sorted_by.clone(),
            sort: table.sort.clone(),
            ..options
        };
        Writer::new(out, table.columns.clone(), &options)?
    };
    for (n, (table, rows)) in tables.iter().enumerate() {
        if n > 0 {
            writer.start_table(&table.name)?;
        }
        for row in rows {
            writer.write_row(row.clone())?;
        }
    }
    // Files stored in the document (spec 6.8): each given as text, base64 or a repeated unit.
    for stored in given.get("files").and_then(Json::as_array).into_iter().flatten() {
        let (file, bytes) = stored_file(stored);
        writer.add_file(&file, &bytes)?;
    }
    writer.finish()?;
    let columns = &tables[0].0.columns;
    let mut change_files: Vec<(String, Vec<u8>)> = Vec::new();
    for each in steps.and_then(Json::as_array).into_iter().flatten() {
        let Json::Object(members) = each else { panic!("a step is an object") };
        let (kind, given) = &members[0];
        let name = |member: &str| given.get(member).and_then(Json::as_str).expect("a name").to_owned();
        match kind.as_str() {
            // The runner makes `<path>.lock`, failing if it is there, as another writer on another computer would.
            "hold" => {
                let text = name("text");
                let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&lock_path)?;
                std::io::Write::write_all(&mut file, text.as_bytes())?;
                held = Some(text);
            }
            // The runner takes its own lock file back; it must still be there with the bytes it wrote (no library touched it).
            "release" => {
                if fs::read_to_string(&lock_path)? != held.as_deref().unwrap_or("") {
                    return Err(Error::Validation("the lock file changed before release".into()));
                }
                fs::remove_file(&lock_path)?;
                held = None;
            }
            // A change file made with a key, from the file as it is now. It is kept until a later step applies it.
            "change" => {
                let sender = resolve(given.get("key").expect("a change has a key"));
                let options = OpenOptions {
                    key: sender.as_str().map(str::to_owned),
                    access_state: AccessState::Off,
                    ..OpenOptions::default()
                };
                let reader = Reader::open_path_with(path, &options)?;
                change_files.push((name("id"), change_file(&reader, columns, given)?));
            }
            // The owner applies one: what was done, or the refusal, is the step's `expect`, and the steps go on.
            "apply" => {
                // The owner applies one; a lock another writer holds refuses it too (refused: another-writer). Making the change file only reads.
                let id = name("change");
                let (_, change) = change_files.iter().find(|(known, _)| *known == id).expect("a change file made earlier");
                let expect = given.get("expect").expect("an apply step has 'expect'");
                let refused_another = expect.get("refused").and_then(Json::as_str) == Some("another-writer");
                let before = if refused_another { fs::read(path)? } else { Vec::new() };
                let got = applied(path, change, key.clone(), given.get("overwrite").is_some());
                if refused_another {
                    if got.get("error").is_none() {
                        return Err(Error::Validation(format!("applying {id} was not refused")));
                    }
                    refusal_kept(path, &lock_path, &before, held.as_deref(), &format!("applying {id}"))?;
                } else if !same(expect, &got) {
                    return Err(Error::Validation(format!("applying {id} gave {got}, not {expect}")));
                }
            }
            _ => {
                let before = if given.get("expect").is_some() { fs::read(path)? } else { Vec::new() };
                let result = step(kind, given, key.clone(), password.clone(), path);
                match given.get("expect") {
                    // A step the writer must refuse (spec 11.1, 11.2): the file is left as it was, nothing of its own beside
                    // it, a held lock kept. `refused: another-writer` passes on any error (decision 2); `error` names the kind.
                    Some(expect) => match result {
                        Ok(()) => return Err(Error::Validation(format!("{kind} was not refused, expected {expect}"))),
                        Err(error) => {
                            if expect.get("refused").and_then(Json::as_str) != Some("another-writer") {
                                let got = Json::Object(vec![("error".into(), Json::String(error.kind().into()))]);
                                if !same(expect, &got) {
                                    return Err(Error::Validation(format!("{kind} refused with {got}, not {expect}")));
                                }
                            }
                            refusal_kept(path, &lock_path, &before, held.as_deref(), kind)?;
                        }
                    },
                    None => result?,
                }
            }
        }
    }
    Ok(())
}

/// The write level: each case written by this library (into `$JAZMIN_WRITTEN/rust` when that is set, for the other
/// libraries to read), refused when the case says so, else read back as its checks say.
#[test]
fn the_write_level() {
    let dir = match std::env::var_os("JAZMIN_WRITTEN") {
        Some(root) => PathBuf::from(root).join("rust"),
        None => std::env::temp_dir().join(format!("jazmin-conformance-write-{}", std::process::id())),
    };
    fs::create_dir_all(&dir).unwrap();
    // The sequences level is written the same way, and then changed step by step (README, "Sequences").
    let cases_in = |level: &str| {
        fs::read_dir(spec().join("conformance/cases").join(level))
            .unwrap()
            .map(|entry| entry.unwrap().path())
    };
    let mut paths: Vec<PathBuf> = cases_in("write").chain(cases_in("sequences")).collect();
    paths.sort();
    let (mut cases, mut failures) = (0, Vec::new());
    for path in paths {
        let group = read_json(&path);
        for case in group.get("cases").and_then(Json::as_array).expect("a case file has cases") {
            cases += 1;
            let id = case.get("id").and_then(Json::as_str).expect("a case has an id");
            let file = dir.join(format!("{}.jzm", id.replace('/', "--")));
            let written = write_case(case.get("write").expect("a write case has 'write'"), case.get("steps"), &file);
            match (written, case.get("expect")) {
                (Err(e), Some(expect)) => {
                    let _ = fs::remove_file(&file);
                    let kind = expect.get("error").and_then(Json::as_str);
                    if kind != Some(e.kind()) {
                        failures.push(format!("{id}: refused with a {} error ({e}), not {kind:?}", e.kind()));
                    }
                }
                (Ok(()), Some(_)) => {
                    let _ = fs::remove_file(&file);
                    failures.push(format!("{id}: written, and should have been refused"));
                }
                (Err(e), None) => failures.push(format!("{id}: refused: {e}")),
                (Ok(()), None) => {
                    for check in case.get("checks").and_then(Json::as_array).expect("a write case has checks") {
                        let name = file.to_string_lossy();
                        if let Some(why) = failure(check, &name) {
                            failures.push(format!("{id} {}: {why}", check.get("do").map(Json::to_string).unwrap_or_default()));
                        }
                    }
                }
            }
        }
    }
    if std::env::var_os("JAZMIN_WRITTEN").is_none() {
        let _ = fs::remove_dir_all(&dir);
    }
    assert!(cases >= 125, "{cases} cases");
    assert!(
        failures.is_empty(),
        "level write: {} failures in its {cases} cases:\n{}",
        failures.len(),
        failures.join("\n")
    );
    println!("level write: {cases} cases pass");
}
