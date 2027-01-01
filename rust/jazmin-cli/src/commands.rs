//! The read commands. Each parses its arguments, opens the file with the secrets given, does one operation through
//! the core, and prints JSON (a bare key, for `keygen`). Output shapes match `jazmin::describe`, so the tool and the
//! C bindings agree.

use jazmin::{
    append, apply_changes, compact, describe, generate_access_key, generate_file_unlock_token, generate_key, generate_unlock_token, issue_file_unlock_token,
    issue_unlock_token, list_file_unlock_tokens, list_unlock_tokens, rotate_key, rotate_owner_key, update, value_text, verify_publisher, write_changes,
    write_csv, AddFile, Append, ApplyOptions, Codec, FileContent, Json, OpenOptions, PublisherOptions, Query, Reader, Rows, ShapeOptions, StoreFile, Update,
};

use std::io::Write;

use crate::args::{self, Parsed};
use crate::secret::{self, StdinOnce};
use crate::write::{self, CreateOptions, Format, ImportOptions};
use crate::Fail;

/// The names of the secrets a command may take, each as `-file`, `-env` or `-stdin`.
const SECRETS: &[&str] = &[
    "key",
    "password",
    "unlock-token",
    "owner-key",
    "access-key",
    "new-key",
    "new-password",
    "new-owner-key",
];

/// The `--<secret>-stdin` flags: boolean, so the parser must not read a value after them.
const SECRET_STDIN: &[&str] = &[
    "key-stdin",
    "password-stdin",
    "unlock-token-stdin",
    "owner-key-stdin",
    "access-key-stdin",
    "new-key-stdin",
    "new-password-stdin",
    "new-owner-key-stdin",
];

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

/// Opens the file at the command's `<file>` with the key, password and unlock token given, and — when `--as-of N` is
/// passed — as of an earlier version (spec 11.3), seeing only what that version held.
fn open(p: &Parsed) -> Result<Reader, Fail> {
    let mut options = secret::open_options(p)?;
    options.as_of = whole(p, "as-of")?;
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

/// A whole-number option that has to fit in a `u32` (how the format stores the KDF iteration count). A larger value
/// is refused, never silently truncated: truncation could wrap a deliberately high iteration count down into the
/// accepted range and quietly weaken a password-derived key.
fn whole_u32(p: &Parsed, name: &str) -> Result<Option<u32>, Fail> {
    match whole(p, name)? {
        Some(n) => Ok(Some(u32::try_from(n).map_err(|_| Fail::Usage(format!("--{name} is at most {}", u32::MAX)))?)),
        None => Ok(None),
    }
}

pub fn inspect(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["what", "as-of"])?;
    let reader = open(&p)?;
    print(&describe::describe(&reader, p.opt("what").unwrap_or("file"))?);
    Ok(())
}

/// The file's versions, newest first (spec 11.3), as a JSON array: each version's number (0 is the full write, k the
/// file after k appends), when it was written, its note and each table's live row count — the same JSON the libraries
/// give. With `--as-of N`, the versions up to N (the file opened as of that version).
pub fn versions(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["as-of"])?;
    let reader = open(&p)?;
    print(&describe::versions(&reader)?);
    Ok(())
}

pub fn schema(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["table", "as-of"])?;
    let reader = open(&p)?;
    print(&reader.table(p.opt("table"))?.json_schema());
    Ok(())
}

pub fn query(args: &[String]) -> Result<(), Fail> {
    let p = parse(
        args,
        &["reverse", "pretty"],
        &[
            "filter",
            "select",
            "offset",
            "limit",
            "format",
            "delimiter",
            "table",
            "shape",
            "shape-file",
            "root",
            "as-of",
        ],
    )?;
    let reader = open(&p)?;
    // An export shape (spec 6.8): a saved one by name (--shape), or one from a file (--shape-file), as JSON or XML.
    if p.opt("shape").is_some() || p.opt("shape-file").is_some() {
        return query_shape(&reader, &p);
    }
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

/// Exports an export shape (spec 6.8) as JSON or XML: a saved shape by name (`--shape`), or a shape read from a file
/// (`--shape-file`). The shape, not a row query, decides the output, so `--select`/`--offset`/`--limit` do not apply;
/// `--filter` narrows the rows, `--pretty` indents, and `--root` names the XML root element.
fn query_shape(reader: &Reader, p: &Parsed) -> Result<(), Fail> {
    let options = ShapeOptions {
        filter: filter(p)?,
        pretty: p.flag("pretty"),
    };
    let format = p.opt("format").unwrap_or("json");
    if format != "json" && format != "xml" {
        return Err(Fail::Usage(format!("a shape is exported as json or xml, not '{format}'")));
    }
    let root = p.opt("root").unwrap_or("rows");
    // A saved shape is found by name and knows its table; a shape file is applied to the table given (or the first).
    let shape_file = match p.opt("shape-file") {
        Some(path) => Some(read_json(path)?),
        None => None,
    };
    let text = match (p.opt("shape"), &shape_file) {
        (Some(_), Some(_)) => return Err(Fail::Usage("give --shape or --shape-file, not both".to_owned())),
        (Some(name), None) if format == "xml" => reader.saved_shape_xml(name, &options, root)?,
        (Some(name), None) => reader.saved_shape_json(name, &options)?,
        (None, Some(shape)) if format == "xml" => reader.table(p.opt("table"))?.shape_xml(shape, &options, root)?,
        (None, Some(shape)) => reader.table(p.opt("table"))?.shape_json(shape, &options)?,
        (None, None) => unreachable!("query_shape is called only with --shape or --shape-file"),
    };
    println!("{text}");
    Ok(())
}

/// One row of a table by its position (spec 6.7), as a JSON object: `get <file> --row N`. A thin convenience over the
/// windowed query (the N-th row in the table's order, counting from 0, deleted rows skipped), for scripts that want a
/// single row without an array.
pub fn get_row(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["row", "table", "select", "as-of"])?;
    let reader = open(&p)?;
    let table = reader.table(p.opt("table"))?;
    let n = whole(&p, "row")?.ok_or_else(|| Fail::Usage("get needs --row N (the row's position, from 0)".to_owned()))?;
    let query = Query {
        select: p.opt("select").map(|s| s.split(',').map(|name| name.trim().to_owned()).collect()),
        offset: n,
        limit: Some(1),
        ..Query::default()
    };
    match rows(&table.rows(&query)?).into_iter().next() {
        Some(row) => print(&row),
        None => return Err(Fail::Jazmin(jazmin::Error::Validation(format!("no row at position {n}")))),
    }
    Ok(())
}

pub fn count(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["filter", "table", "as-of"])?;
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
    let p = parse(args, &["access", "unlock-token", "file-unlock-token"], &[])?;
    if !p.positional.is_empty() {
        return Err(Fail::Usage("keygen takes no <file>".to_owned()));
    }
    let kinds = u8::from(p.flag("access")) + u8::from(p.flag("unlock-token")) + u8::from(p.flag("file-unlock-token"));
    if kinds > 1 {
        return Err(Fail::Usage(
            "keygen makes one kind of key: --access, --unlock-token or --file-unlock-token (or an owner key, with none)".to_owned(),
        ));
    }
    let key = if p.flag("access") {
        let mut stdin = StdinOnce::default();
        let owner = secret::resolve(&p, "owner-key", &mut stdin)?
            .ok_or_else(|| Fail::Usage("keygen --access needs the owner key: --owner-key-file, --owner-key-env or --owner-key-stdin".to_owned()))?;
        generate_access_key(&owner)?
    } else if p.flag("unlock-token") {
        // A token for an online access grant (spec 7.7): the owner mints it, puts it in the grant, and gives it out.
        generate_unlock_token()?
    } else if p.flag("file-unlock-token") {
        // A token for an online file lock (spec 6.8.2).
        generate_file_unlock_token()?
    } else {
        generate_key()?
    };
    // The one command that prints a secret: the whole point is to emit a new key or token.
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
        kdf_iterations: whole_u32(&p, "kdf-iterations")?,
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
                kdf_iterations: whole_u32(&p, "kdf-iterations")?,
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

// --- stored files (spec 6.8) ---

pub fn list_files(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &[])?;
    let reader = open(&p)?;
    print(&describe::describe(&reader, "files")?);
    Ok(())
}

pub fn get_file(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["path", "out"])?;
    let stored = p.opt("path").ok_or_else(|| Fail::Usage("get-file needs --path <stored path>".to_owned()))?;
    let reader = open(&p)?;
    // Streamed block by block, so a large stored file never all sits in memory.
    let mut out: Box<dyn Write> = match p.opt("out") {
        Some(path) => Box::new(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => Box::new(std::io::stdout().lock()),
    };
    let mut bytes = 0u64;
    for block in reader.open_file(stored)? {
        let block = block?;
        bytes += block.len() as u64;
        out.write_all(&block)?;
    }
    out.flush()?;
    drop(out);
    // Writing to a file, report it as JSON; to stdout, the bytes themselves are the output.
    if let Some(path) = p.opt("out") {
        print(&Json::Object(vec![
            ("file".to_owned(), Json::String(path.to_owned())),
            ("bytes".to_owned(), Json::Number(bytes.to_string())),
        ]));
    }
    Ok(())
}

pub fn put_file(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["path", "from", "media-type", "groups", "lock"])?;
    let path = file(&p)?;
    let (key, password) = key_password(&p)?;
    let stored = p.opt("path").ok_or_else(|| Fail::Usage("put-file needs --path <stored path>".to_owned()))?;
    let from = p.opt("from").ok_or_else(|| Fail::Usage("put-file needs --from <data file>".to_owned()))?;
    let groups = p.opt("groups").map(|g| g.split(',').map(|s| s.trim().to_owned()).collect()).unwrap_or_default();
    let store = StoreFile {
        path: stored.to_owned(),
        media_type: p.opt("media-type").map(str::to_owned),
        groups,
        lock: p.opt("lock").map(str::to_owned),
        ..StoreFile::default()
    };
    // Stored from the path, a block at a time; one whose path is there already takes its place.
    let changes = Append {
        key,
        password,
        add_files: vec![AddFile {
            file: store,
            content: FileContent::Path(std::path::PathBuf::from(from)),
        }],
        ..Append::default()
    };
    append(path, &changes)?;
    print(&Json::Object(vec![
        ("file".to_owned(), Json::String(path.to_owned())),
        ("stored".to_owned(), Json::String(stored.to_owned())),
    ]));
    Ok(())
}

// --- the owner's key service: unlock tokens for online keys and locks (spec 7.7, 6.8.2) ---

/// The owner key a key-service command needs (the file's own key), with a shared `StdinOnce` for other secrets.
fn owner_key(p: &Parsed, stdin: &mut StdinOnce, command: &str) -> Result<String, Fail> {
    secret::resolve(p, "key", stdin)?.ok_or_else(|| Fail::Usage(format!("{command} needs the owner key: --key-file, --key-env or --key-stdin")))
}

pub fn issue_unlock_token_cmd(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &[])?;
    let path = file(&p)?;
    let mut stdin = StdinOnce::default();
    let owner = owner_key(&p, &mut stdin, "issue-unlock-token")?;
    let access = secret::resolve(&p, "access-key", &mut stdin)?
        .ok_or_else(|| Fail::Usage("issue-unlock-token needs the access key: --access-key-file, --access-key-env or --access-key-stdin".to_owned()))?;
    // Emits a secret, as keygen does: the unlock token for the online key.
    println!("{}", issue_unlock_token(path, &owner, &access, None)?);
    Ok(())
}

pub fn list_unlock_tokens_cmd(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &[])?;
    let path = file(&p)?;
    let mut stdin = StdinOnce::default();
    let owner = owner_key(&p, &mut stdin, "list-unlock-tokens")?;
    let tokens = list_unlock_tokens(path, &owner)?;
    print(&Json::Array(
        tokens
            .iter()
            .map(|t| {
                Json::Object(vec![
                    ("keyId".to_owned(), Json::String(t.key_id.clone())),
                    ("label".to_owned(), maybe_string(t.label.as_deref())),
                    ("expires".to_owned(), maybe_number(t.expires)),
                    ("token".to_owned(), Json::String(t.token.clone())),
                ])
            })
            .collect(),
    ));
    Ok(())
}

pub fn issue_file_unlock_token_cmd(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["lock"])?;
    let path = file(&p)?;
    let lock = p
        .opt("lock")
        .ok_or_else(|| Fail::Usage("issue-file-unlock-token needs --lock <lock id>".to_owned()))?;
    let mut stdin = StdinOnce::default();
    let owner = owner_key(&p, &mut stdin, "issue-file-unlock-token")?;
    println!("{}", issue_file_unlock_token(path, &owner, lock)?);
    Ok(())
}

pub fn list_file_unlock_tokens_cmd(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &[])?;
    let path = file(&p)?;
    let mut stdin = StdinOnce::default();
    let owner = owner_key(&p, &mut stdin, "list-file-unlock-tokens")?;
    let tokens = list_file_unlock_tokens(path, &owner)?;
    print(&Json::Array(
        tokens
            .iter()
            .map(|t| {
                Json::Object(vec![
                    ("lockId".to_owned(), Json::String(t.lock_id.clone())),
                    ("kind".to_owned(), Json::String(t.kind.name().to_owned())),
                    ("keyService".to_owned(), maybe_string(t.key_service.as_deref())),
                    ("token".to_owned(), Json::String(t.token.clone())),
                ])
            })
            .collect(),
    ));
    Ok(())
}

// --- key rotation (spec 7.4) ---

pub fn rotate_key_cmd(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &["kdf-iterations"])?;
    let path = file(&p)?;
    let mut stdin = StdinOnce::default();
    let key = secret::resolve(&p, "key", &mut stdin)?;
    let password = secret::resolve(&p, "password", &mut stdin)?;
    let new_key = secret::resolve(&p, "new-key", &mut stdin)?;
    let new_password = secret::resolve(&p, "new-password", &mut stdin)?;
    let kdf = whole(&p, "kdf-iterations")?.map(|n| n as u32);
    // The caller supplies the new key or password, so nothing secret is printed.
    let bytes = rotate_key(path, key.as_deref(), password.as_deref(), new_key.as_deref(), new_password.as_deref(), kdf)?;
    print(&Json::Object(vec![
        ("file".to_owned(), Json::String(path.to_owned())),
        ("bytes".to_owned(), Json::Number(bytes.to_string())),
    ]));
    Ok(())
}

pub fn rotate_owner_key_cmd(args: &[String]) -> Result<(), Fail> {
    let p = parse(args, &[], &[])?;
    let path = file(&p)?;
    let mut stdin = StdinOnce::default();
    let key = owner_key(&p, &mut stdin, "rotate-owner-key")?;
    let new_key = secret::resolve(&p, "new-owner-key", &mut stdin)?;
    let done = rotate_owner_key(path, &key, new_key.as_deref())?;
    // Emits new secrets: the new owner key, and a fresh access key for each live grant, to give out again.
    print(&Json::Object(vec![
        ("file".to_owned(), Json::String(path.to_owned())),
        ("ownerKey".to_owned(), Json::String(done.owner_key)),
        (
            "accessKeys".to_owned(),
            Json::Array(
                done.access_keys
                    .iter()
                    .map(|k| {
                        Json::Object(vec![
                            ("previous".to_owned(), Json::String(k.previous.clone())),
                            ("key".to_owned(), Json::String(k.key.clone())),
                            ("label".to_owned(), maybe_string(k.label.as_deref())),
                            ("online".to_owned(), Json::Bool(k.online)),
                            ("expires".to_owned(), maybe_number(k.expires)),
                            ("unlockToken".to_owned(), maybe_string(k.unlock_token.as_deref())),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]));
    Ok(())
}

fn maybe_string(value: Option<&str>) -> Json {
    value.map(|s| Json::String(s.to_owned())).unwrap_or(Json::Null)
}

fn maybe_number(value: Option<i64>) -> Json {
    value.map(|n| Json::Number(n.to_string())).unwrap_or(Json::Null)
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
