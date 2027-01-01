//! The JAZMIN command-line tool (`jazmin`): drives JAZMIN operations from a shell or an agent, over the Rust core
//! (docs/design/cli.md, #670). The read surface is inspect, schema, query, get, count, versions, verify, check and
//! keygen (and a read command may open the file as of an earlier version with `--as-of`); the
//! write surface is create, append, compact and convert; the management surface is update (change a shared file's
//! rows, masks, grants, locks and settings), the change-file flow write-changes / apply-changes, stored files
//! (put-file / get-file / list-files), the owner's unlock tokens for online keys and locks, and key rotation
//! (rotate-key / rotate-owner-key).
//!
//! Output is JSON on stdout (so an agent can parse it); diagnostics go to stderr. The process exit code is the C
//! status of the first failure (6.1 of the design), so a script can branch on the kind of failure without parsing
//! text; a usage error exits 64.

mod args;
mod commands;
mod secret;
mod write;

use jazmin::Error;

/// Why the tool stopped.
pub enum Fail {
    /// A bad command line: a missing argument, an unknown flag, an unreadable secret. Exit 64.
    Usage(String),
    /// The core refused or could not do the work. Exit is its C status.
    Jazmin(Error),
}

impl From<Error> for Fail {
    fn from(error: Error) -> Self {
        Fail::Jazmin(error)
    }
}

impl From<std::io::Error> for Fail {
    fn from(error: std::io::Error) -> Self {
        // A spec that cannot be read, or an output that cannot be written: the core's IO status (exit 8).
        Fail::Jazmin(Error::Io(error))
    }
}

impl Fail {
    /// The process exit code: usage 64, otherwise the C status of the error (design §6).
    fn code(&self) -> i32 {
        match self {
            Fail::Usage(_) => 64,
            Fail::Jazmin(error) => match error {
                Error::Format(_) => 1,
                Error::Key(_) => 2,
                Error::UnlockRequired(_) => 3,
                Error::AccessExpired(_) => 4,
                Error::FileLocked(_) => 5,
                Error::Validation(_) => 6,
                Error::Unsupported(_) => 7,
                Error::Io(_) => 8,
            },
        }
    }

    /// The short kind, for the `--json` error object.
    fn kind(&self) -> &'static str {
        match self {
            Fail::Usage(_) => "usage",
            Fail::Jazmin(error) => match error {
                Error::Format(_) => "format",
                Error::Key(_) => "key",
                Error::UnlockRequired(_) => "unlockRequired",
                Error::AccessExpired(_) => "accessExpired",
                Error::FileLocked(_) => "fileLocked",
                Error::Validation(_) => "validation",
                Error::Unsupported(_) => "unsupported",
                Error::Io(_) => "io",
            },
        }
    }

    fn message(&self) -> String {
        match self {
            Fail::Usage(message) => message.clone(),
            Fail::Jazmin(error) => error.to_string(),
        }
    }
}

const USAGE: &str = "\
jazmin - drive JAZMIN (.jzm) files from the shell or an agent

Usage: jazmin <command> [<file>] [options]

Read commands:
  inspect <file> [--what file|files|locks|masked|access|package|shapes]
                    What the file holds, as JSON (default: file).
  schema <file> [--table T]
                    One row of the table as a JSON Schema (draft 2020-12).
  query <file> [--filter JSON] [--select a,b] [--offset N] [--limit N]
               [--reverse] [--format jsonl|json|csv] [--delimiter S] [--table T]
                    Rows matching a filter, as JSON lines (default), JSON or CSV.
  query <file> (--shape NAME | --shape-file F) [--format json|xml] [--root R]
               [--filter JSON] [--pretty] [--table T]
                    Export a saved shape, or a shape from a file, as JSON or XML.
  get <file> --row N [--table T] [--select a,b]
                    One row by its position (from 0), as a JSON object.
  count <file> [--filter JSON] [--table T]
                    How many rows match, as {\"count\": N}.
  versions <file>   The file's versions, newest first (spec 11.3), as JSON: each
                    version's number (0 is the full write, k the file after k
                    appends), when it was written, its note and each table's
                    live row count.
  verify <file>     Who published the file (its signature) and that it is unchanged.
  check <file> [--quick]
                    That every section is intact, with the key.
  keygen [--access | --unlock-token | --file-unlock-token]
                    A new owner key; an access key from an owner key (--access);
                    or an unlock token for an online key (--unlock-token) or an
                    online lock (--file-unlock-token).

A read command (inspect, schema, query, get, count, versions) may take --as-of N
to open the file as it was at version N (spec 11.3): 0 is the full write, k the
file after k appends. A version past the newest is a validation error.

Write commands:
  create <file> (--from DATA | --spec SPEC.json)
               [--format json|jsonl|csv|xml] [--table T] [--sorted-by a,b]
               [--chunk-rows N] [--codec none|deflate] [--delimiter S]
               [--kdf-iterations N] [--detect-dates] [--no-infer-types]
                    A new file: imported from JSON/JSON Lines/CSV/XML (--from),
                    or from a write spec (--spec: columns/rows/tables/metadata/
                    files). Encrypt it with a key or password (secrets, below).
  append <file> (--from DATA | --spec SPEC.json) [--format ...] [--table T]
                    Add rows to a table, from a data file or a spec (insert,
                    upsert, delete, grants and stored files).
  compact <file>    Rewrite the file without superseded data.
  convert <in> <out>
                    Between a data file and a JAZMIN file, by the extensions:
                    DATA -> .jzm (like create --from), or .jzm -> json|jsonl|csv.

Management commands (shared files, spec 7.6/7.9/11):
  update <file> (--spec SPEC.json | --delete FILTER [--metadata JSON])
                    Change a file: delete rows by a filter, set or clear masks,
                    grant or revoke access keys, add or change locks, and set the
                    document's edit settings. Needs the owner key or password.
  write-changes <file> --changes CHANGES.json --out CHANGE.jzc
                    A reader's key proposes changes (update/add/delete rows) as a
                    change file, for the owner to apply.
  apply-changes <file> --change CHANGE.jzc [--overwrite] [--dry-run]
                    The owner applies a change file; --dry-run reports what would
                    happen and writes nothing. Reports updated/added/deleted and
                    the conflicts and refusals.

Stored files (spec 6.8):
  list-files <file> The files stored in the document, as JSON.
  get-file <file> --path P [--out O]
                    A stored file's bytes, to a file (--out) or stdout.
  put-file <file> --path P --from DATA [--media-type T] [--groups g,h] [--lock L]
                    Store a file (one at that path takes its place). Needs the key.

The owner's key service and keys (spec 7.7, 6.8.2, 7.4) — all need the owner key:
  issue-unlock-token <file> --access-key-(file|env|stdin) ...
                    An unlock token for an online access key (prints the token).
  list-unlock-tokens <file>
  issue-file-unlock-token <file> --lock L
                    An unlock token for an online file lock (prints the token).
  list-file-unlock-tokens <file>
  rotate-key <file> (--new-key-* | --new-password-*) [--kdf-iterations N]
                    Re-encrypt a key/password file with a new secret you supply.
  rotate-owner-key <file> [--new-owner-key-*]
                    A shared file: a new owner key and a fresh access key for each
                    grant (prints them, to give out again).

In a spec, a shared file's secrets never hold the value: a grant's key, a lock's
password and a revoked key each name an environment variable ({\"env\":\"NAME\"})
or a file ({\"file\":\"PATH\"}) that holds it.

Secrets (never on the command line): for any secret, give
  --key-file PATH | --key-env NAME | --key-stdin   (the same for --password-*,
  --unlock-token-*, --access-key-*, --new-key-*, --new-password-*, --owner-key-*
  and --new-owner-key-*). At most one secret may come from stdin.

Every failure's exit code is its kind: 1 format, 2 key, 3 unlock-required,
4 access-expired, 5 file-locked, 6 validation, 7 unsupported, 8 io; 64 usage.
";

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(&argv) {
        Ok(()) => 0,
        Err(fail) => {
            // A one-line JSON error object to stderr, so a caller gets the kind and message without parsing prose.
            eprintln!(
                "{{\"error\":{{\"status\":{},\"kind\":\"{}\",\"message\":{}}}}}",
                fail.code(),
                fail.kind(),
                jazmin::Json::String(fail.message())
            );
            fail.code()
        }
    };
    std::process::exit(code);
}

fn run(argv: &[String]) -> Result<(), Fail> {
    let Some(command) = argv.first() else {
        print!("{USAGE}");
        return Ok(());
    };
    let rest = &argv[1..];
    match command.as_str() {
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            Ok(())
        }
        "inspect" => commands::inspect(rest),
        "schema" => commands::schema(rest),
        "query" => commands::query(rest),
        "get" => commands::get_row(rest),
        "count" => commands::count(rest),
        "versions" => commands::versions(rest),
        "verify" => commands::verify(rest),
        "check" => commands::check(rest),
        "keygen" => commands::keygen(rest),
        "create" => commands::create(rest),
        "append" => commands::append_rows(rest),
        "update" => commands::update_file(rest),
        "compact" => commands::compact_file(rest),
        "convert" => commands::convert(rest),
        "write-changes" => commands::write_changes_file(rest),
        "apply-changes" => commands::apply_changes_file(rest),
        "list-files" => commands::list_files(rest),
        "get-file" => commands::get_file(rest),
        "put-file" => commands::put_file(rest),
        "issue-unlock-token" => commands::issue_unlock_token_cmd(rest),
        "list-unlock-tokens" => commands::list_unlock_tokens_cmd(rest),
        "issue-file-unlock-token" => commands::issue_file_unlock_token_cmd(rest),
        "list-file-unlock-tokens" => commands::list_file_unlock_tokens_cmd(rest),
        "rotate-key" => commands::rotate_key_cmd(rest),
        "rotate-owner-key" => commands::rotate_owner_key_cmd(rest),
        other => Err(Fail::Usage(format!("unknown command '{other}'; run 'jazmin help'"))),
    }
}
