//! The JAZMIN command-line tool (`jazmin`): drives JAZMIN operations from a shell or an agent, over the Rust core
//! (docs/design/cli.md, #670). This slice is the read surface — inspect, schema, query, count, verify, check — and
//! keygen; the write surface follows.
//!
//! Output is JSON on stdout (so an agent can parse it); diagnostics go to stderr. The process exit code is the C
//! status of the first failure (6.1 of the design), so a script can branch on the kind of failure without parsing
//! text; a usage error exits 64.

mod args;
mod commands;
mod secret;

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
  count <file> [--filter JSON] [--table T]
                    How many rows match, as {\"count\": N}.
  verify <file>     Who published the file (its signature) and that it is unchanged.
  check <file> [--quick]
                    That every section is intact, with the key.
  keygen [--access] A new key, or an access key from an owner key (--access).

Secrets (never on the command line): for a key, password or unlock token, give
  --key-file PATH | --key-env NAME | --key-stdin   (same for --password-* and
  --unlock-token-*, and --owner-key-* for keygen --access). One secret via stdin.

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
        "count" => commands::count(rest),
        "verify" => commands::verify(rest),
        "check" => commands::check(rest),
        "keygen" => commands::keygen(rest),
        other => Err(Fail::Usage(format!("unknown command '{other}'; run 'jazmin help'"))),
    }
}
