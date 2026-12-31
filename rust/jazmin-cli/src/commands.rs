//! The read commands. Each parses its arguments, opens the file with the secrets given, does one operation through
//! the core, and prints JSON (a bare key, for `keygen`). Output shapes match `jazmin::describe`, so the tool and the
//! C bindings agree.

use jazmin::{
    append, apply_changes, compact, describe, generate_access_key, generate_key, update, value_text, verify_publisher, write_changes, write_csv, Append,
    ApplyOptions, Codec, Json, OpenOptions, PublisherOptions, Query, Reader, Rows, Update,
};

use crate::args::{self, Parsed};
use crate::secret::{self, StdinOnce};
use crate::write::{self, CreateOptions, Format, ImportOptions};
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

/// The key and password a write command uses: resolved from secrets (file, env or stdin), at most one via stdin.
fn key_password(p: &Parsed) -> Result<(Option<String>, Option<String>), Fail> {
    let mut stdin = StdinOnce::default();
    let key = secret::resolve(p, "key", &mut stdin)?;
    let password = secret::resolve(p, "password", &mut stdin)?;
    Ok((key, password))
}

/// A `--codec` value: `none` or `deflate`.
fn codec(p: &Parsed) -> Result<Option<Codec>, Fail> {
    match p.opt("codec") {
        Some("none") => Ok(Some(Codec::None)),
        Some("deflate") => Ok(Some(Codec::Deflate)),
        Some(other) => Err(Fail::Usage(format!("codec is '{other}', not none or deflate"))),
        None => Ok(None),
    }
}

/// A `--delimiter` value: one character (`,` by default).
fn delimiter(p: &Parsed) -> Result<char, Fail> {
    match p.opt("delimiter") {
        Some(text) => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Ok(c),
                _ => Err(Fail::Usage("--delimiter is one character".to_owned())),
            }
        }
        None => Ok(','),
    }
}

/// A comma-separated `--sorted-by` list of column names.
fn sorted_by(p: &Parsed) -> Vec<String> {
    p.opt("sorted-by")
        .map(|s| s.split(',').map(|name| name.trim().to_owned()).collect())
        .unwrap_or_default()
}

/// The format of a `--from` data file: `--format` when given, else the path's extension.
fn from_format(p: &Parsed, from: &str) -> Result<Format, Fail> {
    match p.opt("format") {
        Some(name) => Format::named(name),
        None => Format::of_path(from),
    }
}

fn import_options(p: &Parsed) -> Result<ImportOptions, Fail> {
    Ok(ImportOptions {
        delimiter: delimiter(p)?,
        infer_types: !p.flag("no-infer-types"),
        detect_dates: p.flag("detect-dates"),
    })
}

pub fn create(args: &[String]) -> Result<(), Fail> {
    let flags = &["detect-dates", "no-infer-types"];
    let p = parse(
        args,
        flags,
        &[
            "spec",
            "from",
            "format",
            "table",
            "sorted-by",
            "chunk-rows",
            "codec",
            "delimiter",
            "kdf-iterations",
        ],
    )?;
    let path = file(&p)?;
    let (key, password) = key_password(&p)?;
    let options = CreateOptions {
        key,
        password,
        kdf_iterations: whole(&p, "kdf-iterations")?.map(|n| n as u32),
        chunk_rows: whole(&p, "chunk-rows")?.map(|n| n as usize),
        codec: codec(&p)?,
        sorted_by: sorted_by(&p),
    };
    let rows = match (p.opt("spec"), p.opt("from")) {
        (Some(_), Some(_)) => return Err(Fail::Usage("give --spec or --from, not both".to_owned())),
        (Some(spec), None) => {
            let spec = read_json(spec)?;
            write::create_spec(path, &spec, &options)?
        }
        (None, Some(from)) => {
            let format = from_format(&p, from)?;
            write::create_from(path, from, format, &import_options(&p)?, &options)?
        }
        (None, None) => return Err(Fail::Usage("create needs --from <data> or --spec <spec.json>".to_owned())),
    };
    print(&Json::Object(vec![
        ("file".to_owned(), Json::String(path.to_owned())),
        ("rows".to_owned(), Json::Number(rows.to_string())),
    ]));
    Ok(())
}

pub fn append_rows(args: &[String]) -> Result<(), Fail> {
    let flags = &["detect-dates", "no-infer-types"];
    let p = parse(args, flags, &["spec", "from", "format", "table", "delimiter"])?;
    let path = file(&p)?;
    let (key, password) = key_password(&p)?;
    // The table's columns as the file has them now: imported or spec rows are matched to these.
    let open = OpenOptions {
        key: key.clone(),
        password: password.clone(),
        ..OpenOptions::default()
    };
    let columns = Reader::open_path_with(path, &open)?.table(p.opt("table"))?.columns().to_vec();
    // From a spec: the full append surface (insert/upsert, delete, grants, stored files). From a data file: rows only.
    let mut changes = match (p.opt("spec"), p.opt("from")) {
        (Some(_), Some(_)) => return Err(Fail::Usage("give --spec or --from, not both".to_owned())),
        (Some(spec), None) => write::append_of(&read_json(spec)?, &columns)?,
        (None, Some(from)) => {
            let format = from_format(&p, from)?;
            let mut insert = Vec::new();
            write::stream_rows(from, format, &columns, &import_options(&p)?, |row| {
                insert.push(row);
                Ok(())
            })?;
            Append { insert, ..Append::default() }
        }
        (None, None) => return Err(Fail::Usage("append needs --from <data> or --spec <spec.json>".to_owned())),
    };
    let n = (changes.insert.len() + changes.upsert.len()) as u64;
    changes.table = p.opt("table").map(str::to_owned);
    changes.key = key;
    changes.password = password;
    append(path, &changes)?;
    print(&Json::Object(vec![
        ("file".to_owned(), Json::String(path.to_owned())),
        ("inserted".to_owned(), Json::Number(n.to_string())),
    ]));
    Ok(())
}

pub fn update_file(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["spec", "table", "delete", "metadata"])?;
    let path = file(&p)?;
    let (key, password) = key_password(&p)?;
    // The table's columns as the file has them now: spec rows, masks and filters are matched to these.
    let open = OpenOptions {
        key: key.clone(),
        password: password.clone(),
        ..OpenOptions::default()
    };
    let columns = Reader::open_path_with(path, &open)?.table(p.opt("table"))?.columns().to_vec();
    // A spec carries the whole change (inserts, deletes, masks, grants, revokes, locks, settings). The convenience
    // flags --delete and --metadata make the common small change without one.
    let spec = match p.opt("spec") {
        Some(spec) => read_json(spec)?,
        None => {
            let mut members = Vec::new();
            if let Some(table) = p.opt("table") {
                members.push(("table".to_owned(), Json::String(table.to_owned())));
            }
            if let Some(delete) = p.opt("delete") {
                members.push((
                    "delete".to_owned(),
                    Json::parse(delete).ok_or_else(|| Fail::Usage("--delete is not valid JSON".to_owned()))?,
                ));
            }
            if let Some(metadata) = p.opt("metadata") {
                members.push((
                    "metadata".to_owned(),
                    Json::parse(metadata).ok_or_else(|| Fail::Usage("--metadata is not valid JSON".to_owned()))?,
                ));
            }
            if members.is_empty() {
                return Err(Fail::Usage("update needs --spec <spec.json>, or --delete / --metadata".to_owned()));
            }
            Json::Object(members)
        }
    };
    let mut changes = write::update_of(&spec, &columns)?;
    changes.key = key;
    changes.password = password;
    let done = update(path, &changes)?;
    // One Updated per table; report the totals across them.
    let total = |pick: fn(&jazmin::Updated) -> u64| done.iter().map(|(_, u)| pick(u)).sum::<u64>();
    print(&Json::Object(vec![
        ("file".to_owned(), Json::String(path.to_owned())),
        ("rows".to_owned(), Json::Number(total(|u| u.row_count).to_string())),
        ("inserted".to_owned(), Json::Number(total(|u| u.inserted).to_string())),
        ("updated".to_owned(), Json::Number(total(|u| u.updated).to_string())),
        ("deleted".to_owned(), Json::Number(total(|u| u.deleted).to_string())),
    ]));
    Ok(())
}

pub fn write_changes_file(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["changes", "spec", "out", "table"])?;
    // The change file to write, and the proposed changes: both checked before any work, so a missing one is a plain
    // usage error.
    let out = p
        .opt("out")
        .ok_or_else(|| Fail::Usage("write-changes needs --out <change.jzc> for the change file".to_owned()))?;
    let spec = p
        .opt("changes")
        .or_else(|| p.opt("spec"))
        .ok_or_else(|| Fail::Usage("write-changes needs --changes <changes.json> (update/add/delete rows)".to_owned()))?;
    // A reader's own key opens the file; the proposed changes are converted to its columns.
    let reader = open(&p)?;
    let columns = reader.table(p.opt("table"))?.columns().to_vec();
    let changes = write::changes_of(&read_json(spec)?, &columns)?;
    let bytes = write_changes(&reader, &changes, None, None)?;
    std::fs::write(out, &bytes)?;
    print(&Json::Object(vec![
        ("change".to_owned(), Json::String(out.to_owned())),
        ("bytes".to_owned(), Json::Number(bytes.len().to_string())),
    ]));
    Ok(())
}

pub fn apply_changes_file(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &["overwrite", "dry-run"], &["change"])?;
    let path = file(&p)?;
    let (key, password) = key_password(&p)?;
    let change = p
        .opt("change")
        .ok_or_else(|| Fail::Usage("apply-changes needs --change <change.jzc>".to_owned()))?;
    let bytes = std::fs::read(change)?;
    let options = ApplyOptions {
        key,
        password,
        overwrite: p.flag("overwrite"),
        dry_run: p.flag("dry-run"),
        ..ApplyOptions::default()
    };
    let done = apply_changes(path, &bytes, &options)?;
    print(&Json::Object(vec![
        ("file".to_owned(), Json::String(path.to_owned())),
        ("updated".to_owned(), Json::Number(done.updated.to_string())),
        ("added".to_owned(), Json::Number(done.added.to_string())),
        ("deleted".to_owned(), Json::Number(done.deleted.to_string())),
        ("conflicts".to_owned(), Json::Number(done.conflicts.len().to_string())),
        ("refused".to_owned(), Json::Number(done.refused.len().to_string())),
    ]));
    Ok(())
}

pub fn compact_file(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &[])?;
    let path = file(&p)?;
    let (key, password) = key_password(&p)?;
    let update = Update {
        key,
        password,
        ..Update::default()
    };
    let done = compact(path, &update)?;
    print(&Json::Object(vec![
        ("file".to_owned(), Json::String(path.to_owned())),
        ("bytesBefore".to_owned(), Json::Number(done.bytes_before.to_string())),
        ("bytesAfter".to_owned(), Json::Number(done.bytes_after.to_string())),
    ]));
    Ok(())
}

pub fn convert(args: &[String]) -> Result<(), Fail> {
    let flags = &["detect-dates", "no-infer-types"];
    let p = parse(
        args,
        flags,
        &["format", "table", "sorted-by", "chunk-rows", "codec", "delimiter", "kdf-iterations"],
    )?;
    let (input, output) = match p.positional.as_slice() {
        [input, output] => (input.as_str(), output.as_str()),
        _ => return Err(Fail::Usage("convert <in> <out>".to_owned())),
    };
    let (in_format, out_format) = (Format::of_path(input)?, Format::of_path(output)?);
    let (key, password) = key_password(&p)?;
    match (in_format, out_format) {
        (Format::Jazmin, Format::Jazmin) => Err(Fail::Usage("convert goes between a data file and a JAZMIN file".to_owned())),
        // Import data into a new JAZMIN file: the same path as `create --from`.
        (_, Format::Jazmin) => {
            let options = CreateOptions {
                key,
                password,
                kdf_iterations: whole(&p, "kdf-iterations")?.map(|n| n as u32),
                chunk_rows: whole(&p, "chunk-rows")?.map(|n| n as usize),
                codec: codec(&p)?,
                sorted_by: sorted_by(&p),
            };
            let rows = write::create_from(output, input, in_format, &import_options(&p)?, &options)?;
            print(&Json::Object(vec![
                ("file".to_owned(), Json::String(output.to_owned())),
                ("rows".to_owned(), Json::Number(rows.to_string())),
            ]));
            Ok(())
        }
        // Export a JAZMIN file's rows to data: the same read path as `query`.
        (Format::Jazmin, _) => {
            let open = OpenOptions {
                key,
                password,
                ..OpenOptions::default()
            };
            let reader = Reader::open_path_with(input, &open)?;
            let table = reader.table(p.opt("table"))?;
            let query = Query::default();
            let mut out = std::io::BufWriter::new(std::fs::File::create(output)?);
            match out_format {
                Format::Csv => {
                    write_csv(&table, &query, &delimiter(&p)?.to_string(), "\n", None, &mut out)?;
                }
                Format::Xml => {
                    return Err(Fail::Usage(
                        "convert to xml is not supported; export an XML shape with a saved shape".to_owned(),
                    ))
                }
                data => write::export_rows(&rows(&table.rows(&query)?), data, &mut out)?,
            }
            print(&Json::Object(vec![("file".to_owned(), Json::String(output.to_owned()))]));
            Ok(())
        }
        // Data to data: no JAZMIN file on either side.
        _ => Err(Fail::Usage("convert needs a .jzm file on one side and a data file on the other".to_owned())),
    }
}

/// Reads and parses a JSON file (a spec), a usage error when it is not JSON.
fn read_json(path: &str) -> Result<Json, Fail> {
    let text = std::fs::read_to_string(path)?;
    Json::parse(&text).ok_or_else(|| Fail::Usage(format!("'{path}' is not valid JSON")))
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
