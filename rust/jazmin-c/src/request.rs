//! What a caller asks for, as JSON text, made into what the core takes. A member that is not known is refused by name:
//! a misspelt option, or one of a later version, is never passed over.

use std::path::PathBuf;

use jazmin::{AccessState, Error, Json, OpenOptions, PublisherOptions, Query, RevealMasked, ShapeOptions, StatusAnswer};

use crate::invalid;

/// JSON text, in which no object may repeat a name.
pub fn json(name: &str, text: &str) -> Result<Json, Error> {
    Json::parse_unique(text).ok_or_else(|| invalid(format!("{name} is not valid JSON, or repeats a name in one object")))
}

/// The members of an object of options, without those that are null. `known`: the names there are.
pub(crate) fn members(name: &str, text: Option<&str>, known: &[&str]) -> Result<Vec<(String, Json)>, Error> {
    match text {
        Some(text) => object(name, json(name, text)?, known),
        None => Ok(Vec::new()),
    }
}

pub(crate) fn object(name: &str, given: Json, known: &[&str]) -> Result<Vec<(String, Json)>, Error> {
    let Json::Object(mut members) = given else {
        return Err(invalid(format!("{name} is not a JSON object")));
    };
    // The member's name and never its value, which may be a secret that was put here by mistake.
    if let Some((member, _)) = members.iter().find(|(member, _)| !known.contains(&member.as_str())) {
        return Err(invalid(format!("{name} has no option '{member}': the options are {}", known.join(", "))));
    }
    members.retain(|(_, value)| *value != Json::Null);
    Ok(members)
}

pub(crate) fn wrong(name: &str, member: &str, wanted: &str) -> Error {
    invalid(format!("{name}: {member} is not {wanted}"))
}

pub(crate) fn whole(name: &str, member: &str, value: &Json) -> Result<u64, Error> {
    let number = match value {
        Json::Number(text) => text.parse().ok(),
        _ => None,
    };
    number.ok_or_else(|| wrong(name, member, "a whole number from 0"))
}

pub(crate) fn flag(name: &str, member: &str, value: &Json) -> Result<bool, Error> {
    value.as_bool().ok_or_else(|| wrong(name, member, "true or false"))
}

pub(crate) fn string(name: &str, member: &str, value: Json) -> Result<String, Error> {
    match value {
        Json::String(text) => Ok(text),
        _ => Err(wrong(name, member, "text")),
    }
}

pub fn open_options(key: Option<&str>, password: Option<&str>, unlock_token: Option<&str>, options: Option<&str>) -> Result<OpenOptions, Error> {
    const NAME: &str = "options_json";
    let mut out = OpenOptions {
        key: key.map(str::to_owned),
        password: password.map(str::to_owned),
        unlock_token: unlock_token.map(str::to_owned),
        ..OpenOptions::default()
    };
    for (member, value) in members(NAME, options, &["now", "accessState", "asOf"])? {
        match (member.as_str(), value) {
            ("now", value) => {
                let now = match value {
                    Json::Number(text) => text.parse().ok(),
                    _ => None,
                };
                out.now = Some(now.ok_or_else(|| wrong(NAME, "now", "a whole number of milliseconds since 1970"))?);
            }
            // Open the file as of an earlier version (spec 11.3): the version number from jazmin_versions.
            ("asOf", Json::Number(text)) => {
                out.as_of = Some(text.parse().map_err(|_| wrong(NAME, "asOf", "a version number: a whole number from 0"))?);
            }
            // A non-number asOf must be an error, not fall through to the accessState arms below (which match on the
            // value alone): "2" would silently set the access-state folder and open the newest version, false would
            // turn the record off.
            ("asOf", _) => return Err(wrong(NAME, "asOf", "a version number: a whole number from 0")),
            ("accessState", Json::Bool(false)) => out.access_state = AccessState::Off,
            ("accessState", Json::String(folder)) if !folder.is_empty() => out.access_state = AccessState::Directory(PathBuf::from(folder)),
            _ => return Err(wrong(NAME, "accessState", "a folder, or false to keep no record")),
        }
    }
    Ok(out)
}

/// "masked": each masked column as one column ("merge"), or the columns as the file stores them ("raw").
fn merge(name: &str, value: &Json) -> Result<bool, Error> {
    match value.as_str() {
        Some("merge") => Ok(true),
        Some("raw") => Ok(false),
        _ => Err(wrong(name, "masked", "\"merge\" (each masked column as one column) or \"raw\" (as stored)")),
    }
}

/// "reveal": which unlocked masked columns give their values.
fn reveal(name: &str, value: &Json) -> Result<RevealMasked, Error> {
    let names = || -> Option<Vec<String>> { value.as_array()?.iter().map(|name| name.as_str().map(str::to_owned)).collect() };
    Ok(match value.as_bool() {
        Some(true) => RevealMasked::All,
        Some(false) => RevealMasked::Nothing,
        None => RevealMasked::Only(names().ok_or_else(|| wrong(name, "reveal", "true, false or a list of column names"))?),
    })
}

/// How masked columns are given, of what was asked: `None` for the columns as the file stores them.
fn masked(name: &str, merge: bool, reveal: Option<RevealMasked>) -> Result<Option<RevealMasked>, Error> {
    match (merge, reveal) {
        (true, reveal) => Ok(Some(reveal.unwrap_or_default())),
        (false, None) => Ok(None),
        (false, Some(_)) => Err(invalid(format!("{name}: reveal is for \"masked\": \"merge\""))),
    }
}

/// The rows asked for. `with_masked`: the query may also say how masked columns are given ("masked" and "reveal"),
/// which is its second answer: `None` for the columns as the file stores them, as when it says nothing.
pub fn query(text: Option<&str>, with_masked: bool) -> Result<(Query, Option<RevealMasked>), Error> {
    const NAME: &str = "query_json";
    const ROWS: [&str; 5] = ["filter", "select", "offset", "limit", "reverse"];
    const ALL: [&str; 7] = ["filter", "select", "offset", "limit", "reverse", "masked", "reveal"];
    let mut out = Query::default();
    let (mut merged, mut revealed) = (false, None);
    for (member, value) in members(NAME, text, if with_masked { &ALL } else { &ROWS })? {
        match member.as_str() {
            "masked" => merged = merge(NAME, &value)?,
            "reveal" => revealed = Some(reveal(NAME, &value)?),
            "filter" => out.filter = Some(value),
            "select" => {
                let names = value.as_array().and_then(|names| names.iter().map(|n| n.as_str().map(str::to_owned)).collect());
                out.select = Some(names.ok_or_else(|| wrong(NAME, "select", "a list of column names"))?);
            }
            "offset" => out.offset = whole(NAME, "offset", &value)?,
            "limit" => out.limit = Some(whole(NAME, "limit", &value)?),
            _ => out.reverse = flag(NAME, "reverse", &value)?,
        }
    }
    Ok((out, masked(NAME, merged, revealed)?))
}

/// The options of an export, and the XML's root element; `None` for JSON.
pub fn export_options(text: Option<&str>) -> Result<(ShapeOptions, Option<String>), Error> {
    const NAME: &str = "options_json";
    let mut out = ShapeOptions::default();
    let (mut xml, mut root) = (false, None);
    for (member, value) in members(NAME, text, &["filter", "format", "pretty", "root"])? {
        match member.as_str() {
            "filter" => out.filter = Some(value),
            "format" => {
                xml = match value.as_str() {
                    Some("json") => false,
                    Some("xml") => true,
                    _ => return Err(wrong(NAME, "format", "\"json\" or \"xml\"")),
                }
            }
            "pretty" => out.pretty = flag(NAME, "pretty", &value)?,
            _ => root = Some(string(NAME, "root", value)?),
        }
    }
    if xml && out.pretty {
        return Err(invalid("options_json: pretty is for JSON, not for XML"));
    }
    if !xml && root.is_some() {
        return Err(invalid("options_json: root is for XML: give \"format\": \"xml\" too"));
    }
    Ok((out, xml.then(|| root.unwrap_or_else(|| "export".to_owned()))))
}

/// The delimiter of CSV text: one character, which is not one that CSV itself gives a meaning to.
fn delimiter(value: &Json) -> Result<char, Error> {
    const NAME: &str = "options_json";
    let mut chars = value.as_str().unwrap_or_default().chars();
    match (chars.next(), chars.next()) {
        (Some('"' | '\r' | '\n'), None) => Err(invalid("The CSV delimiter can't be a quote or a line end")),
        (Some(delimiter), None) => Ok(delimiter),
        _ => Err(wrong(NAME, "delimiter", "one character")),
    }
}

/// How CSV text is read: its delimiter, and with `infer` whether its columns' types are worked out, which is asked
/// only where the columns are.
pub fn csv_in(text: Option<&str>, infer: bool) -> Result<(char, bool), Error> {
    const NAME: &str = "options_json";
    let known: &[&str] = if infer { &["delimiter", "inferTypes"] } else { &["delimiter"] };
    let mut out = (',', true);
    for (member, value) in members(NAME, text, known)? {
        match member.as_str() {
            "delimiter" => out.0 = delimiter(&value)?,
            _ => out.1 = flag(NAME, "inferTypes", &value)?,
        }
    }
    Ok(out)
}

/// The options of JSON import (spec 10.1): `{"detectDates": bool}`, or none. `detectDates` reads an ISO 8601 string
/// as a datetime when the columns are worked out.
pub fn json_in(text: Option<&str>) -> Result<bool, Error> {
    const NAME: &str = "options_json";
    let mut detect_dates = false;
    for (_member, value) in members(NAME, text, &["detectDates"])? {
        detect_dates = flag(NAME, "detectDates", &value)?;
    }
    Ok(detect_dates)
}

/// The options of XML import (spec 10.3): `{"inferTypes": bool}`, or none; `inferTypes` is true when it is not given.
/// With it false every column is text, which keeps a value such as 0042 as it is. It is asked only where the columns
/// are worked out.
pub fn xml_in(text: Option<&str>) -> Result<bool, Error> {
    const NAME: &str = "options_json";
    let mut infer = true;
    for (_member, value) in members(NAME, text, &["inferTypes"])? {
        infer = flag(NAME, "inferTypes", &value)?;
    }
    Ok(infer)
}

/// How a table's rows are written as CSV: the delimiter, the line end, and how masked columns are given (`None`: as
/// the file stores them).
pub fn csv_out(text: Option<&str>) -> Result<(String, String, Option<RevealMasked>), Error> {
    const NAME: &str = "options_json";
    let (mut separator, mut newline) = (",".to_owned(), "\r\n".to_owned());
    let (mut merged, mut revealed) = (true, None);
    for (member, value) in members(NAME, text, &["delimiter", "newline", "masked", "reveal"])? {
        match member.as_str() {
            "delimiter" => separator = delimiter(&value)?.to_string(),
            "newline" => {
                newline = match value.as_str() {
                    Some(end @ ("\r\n" | "\n" | "\r")) => end.to_owned(),
                    _ => return Err(wrong(NAME, "newline", "\"\\r\\n\", \"\\n\" or \"\\r\"")),
                }
            }
            "masked" => merged = merge(NAME, &value)?,
            _ => revealed = Some(reveal(NAME, &value)?),
        }
    }
    Ok((separator, newline, masked(NAME, merged, revealed)?))
}

pub fn publisher_options(key: Option<&str>, password: Option<&str>, options: Option<&str>) -> Result<PublisherOptions, Error> {
    const NAME: &str = "options_json";
    let mut out = PublisherOptions {
        key: key.map(str::to_owned),
        password: password.map(str::to_owned),
        ..PublisherOptions::default()
    };
    for (member, value) in members(NAME, options, &["revocationList", "statusAnswer"])? {
        if member == "revocationList" {
            out.revocation_list = Some(string(NAME, "revocationList", value)?);
            continue;
        }
        let (mut answer, mut nonce) = (None, None);
        for (member, value) in object("statusAnswer", value, &["answer", "nonce"])? {
            let text = Some(string("statusAnswer", &member, value)?);
            if member == "answer" {
                answer = text;
            } else {
                nonce = text;
            }
        }
        let (Some(answer), Some(nonce)) = (answer, nonce) else {
            return Err(invalid("statusAnswer needs its answer and its nonce"));
        };
        out.status_answer = Some(StatusAnswer { answer, nonce });
    }
    Ok(out)
}
