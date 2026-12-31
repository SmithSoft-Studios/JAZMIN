//! The read commands. Each parses its arguments, opens the file with the secrets given, does one operation through
//! the core, and prints JSON (a bare key, for `keygen`). Output shapes match `jazmin::describe`, so the tool and the
//! C bindings agree.

use jazmin::{describe, generate_access_key, generate_key, value_text, verify_publisher, write_csv, Json, PublisherOptions, Query, Reader, Rows};

use crate::args::{self, Parsed};
use crate::secret::{self, StdinOnce};
use crate::Fail;

/// The names of the secrets a command may take, each as `-file`, `-env` or `-stdin`.
const SECRETS: &[&str] = &["key", "password", "unlock-token", "owner-key"];

/// The `--<secret>-stdin` flags: boolean, so the parser must not read a value after them.
const SECRET_STDIN: &[&str] = &["key-stdin", "password-stdin", "unlock-token-stdin", "owner-key-stdin"];

fn is_secret_name(name: &str) -> bool {
    SECRETS
        .iter()
        .any(|s| name == format!("{s}-file") || name == format!("{s}-env") || name == format!("{s}-stdin"))
}

/// Parses the command's arguments and rejects any `--name` it does not know (a secret name is always allowed).
fn parse(args: &[String], booleans: &[&str], options: &[&str]) -> Result<Parsed, Fail> {
    let booleans: Vec<&str> = booleans.iter().copied().chain(SECRET_STDIN.iter().copied()).collect();
    let parsed = args::parse(args, &booleans).map_err(Fail::Usage)?;
    for name in parsed.names() {
        if !booleans.contains(&name) && !options.contains(&name) && !is_secret_name(name) {
            return Err(Fail::Usage(format!("unknown option --{name}")));
        }
    }
    Ok(parsed)
}

/// The one `<file>` a command needs.
fn file(p: &Parsed) -> Result<&str, Fail> {
    match p.positional.as_slice() {
        [one] => Ok(one),
        [] => Err(Fail::Usage("a <file> is needed".to_owned())),
        _ => Err(Fail::Usage("give one <file>".to_owned())),
    }
}

/// Opens the file at the command's `<file>` with the key, password and unlock token given.
fn open(p: &Parsed) -> Result<Reader, Fail> {
    let options = secret::open_options(p)?;
    Ok(Reader::open_path_with(file(p)?, &options)?)
}

fn print(json: &Json) {
    println!("{json}");
}

fn filter(p: &Parsed) -> Result<Option<Json>, Fail> {
    match p.opt("filter") {
        Some(text) => Ok(Some(Json::parse(text).ok_or_else(|| Fail::Usage("--filter is not valid JSON".to_owned()))?)),
        None => Ok(None),
    }
}

fn whole(p: &Parsed, name: &str) -> Result<Option<u64>, Fail> {
    match p.opt(name) {
        Some(text) => Ok(Some(text.parse().map_err(|_| Fail::Usage(format!("--{name} is not a whole number")))?)),
        None => Ok(None),
    }
}

pub fn inspect(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["what"])?;
    let reader = open(&p)?;
    print(&describe::describe(&reader, p.opt("what").unwrap_or("file"))?);
    Ok(())
}

pub fn schema(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["table"])?;
    let reader = open(&p)?;
    print(&reader.table(p.opt("table"))?.json_schema());
    Ok(())
}

pub fn query(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &["reverse"], &["filter", "select", "offset", "limit", "format", "delimiter", "table"])?;
    let reader = open(&p)?;
    let table = reader.table(p.opt("table"))?;
    let query = Query {
        select: p.opt("select").map(|s| s.split(',').map(|name| name.trim().to_owned()).collect()),
        filter: filter(&p)?,
        offset: whole(&p, "offset")?.unwrap_or(0),
        limit: whole(&p, "limit")?,
        reverse: p.flag("reverse"),
    };
    match p.opt("format").unwrap_or("jsonl") {
        "csv" => {
            let mut out = std::io::stdout().lock();
            write_csv(&table, &query, p.opt("delimiter").unwrap_or(","), "\n", None, &mut out)?;
        }
        "jsonl" => {
            for row in rows(&table.rows(&query)?) {
                print(&row);
            }
        }
        "json" => print(&Json::Array(rows(&table.rows(&query)?))),
        other => return Err(Fail::Usage(format!("format is '{other}', not jsonl, json or csv"))),
    }
    Ok(())
}

pub fn count(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["filter", "table"])?;
    let reader = open(&p)?;
    let n = reader.table(p.opt("table"))?.count(filter(&p)?.as_ref())?;
    print(&Json::Object(vec![("count".to_owned(), Json::Number(n.to_string()))]));
    Ok(())
}

pub fn verify(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &[])?;
    let mut stdin = StdinOnce::default();
    let options = PublisherOptions {
        key: secret::resolve(&p, "key", &mut stdin)?,
        password: secret::resolve(&p, "password", &mut stdin)?,
        ..PublisherOptions::default()
    };
    print(&describe::publisher(&verify_publisher(file(&p)?, &options)?));
    Ok(())
}

pub fn check(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &["quick"], &[])?;
    let reader = open(&p)?;
    let verified = if p.flag("quick") { reader.verify_quick()? } else { reader.verify()? };
    print(&describe::verified(&verified));
    Ok(())
}

pub fn keygen(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &["access"], &[])?;
    if !p.positional.is_empty() {
        return Err(Fail::Usage("keygen takes no <file>".to_owned()));
    }
    let key = if p.flag("access") {
        let mut stdin = StdinOnce::default();
        let owner = secret::resolve(&p, "owner-key", &mut stdin)?
            .ok_or_else(|| Fail::Usage("keygen --access needs the owner key: --owner-key-file, --owner-key-env or --owner-key-stdin".to_owned()))?;
        generate_access_key(&owner)?
    } else {
        generate_key()?
    };
    // The one command that prints a secret: the whole point is to emit a new key.
    println!("{key}");
    Ok(())
}

/// Each row as a JSON object of its columns, values as `jazmin::describe` gives them.
fn rows(rows: &Rows) -> Vec<Json> {
    rows.rows
        .iter()
        .map(|row| {
            Json::Object(
                rows.columns
                    .iter()
                    .zip(row)
                    .map(|(column, value)| (column.name.clone(), Json::parse(&value_text(column, value)).unwrap_or(Json::Null)))
                    .collect(),
            )
        })
        .collect()
}
