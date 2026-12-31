# Design: a full-functionality command-line tool (#670)

Status: **proposed** — for the owner's review before building. This is **not a format or crypto change**: the tool
drives operations the format already supports, through the Rust core. No change to `docs/rfc/`, the format or the
cryptography.

## 1. Goal

An AI agent, a shell script, or a person at a terminal should be able to drive **every** JAZMIN operation without
writing code against a binding. Today only the JavaScript package ships a `jazmin` CLI (#15), and it is
read/analyse-only (`inspect`, `schema`, `query`, `explain`, `advise`, `convert`, `keygen`, `script`, `verify`,
`check`). There is no command for the write and management surface the libraries now have end to end — create, append,
update, stored files, locks and unlock tokens, grants and revocation, change files, compaction, key rotation — and no
CLI at all for the other languages. This tool closes that gap.

## 2. Architecture

A **single command-line tool over the Rust core** (owner decision, 2026-12-31): one native binary that exposes the
whole surface, rather than a CLI per language.

- **A new crate `rust/jazmin-cli`** (binary name `jazmin`) in the existing workspace (`rust/Cargo.toml` members
  become `["jazmin", "jazmin-c", "jazmin-cli"]`). It depends on the **`jazmin` core crate directly** — the same code
  the C interface (`jazmin-c`) and every C-based binding (Python, C, Java, Go, Swift, C++) run. It does **not** go
  through the C ABI: that would be Rust → C → Rust for no gain. Behaviour is therefore identical to those bindings by
  construction, and the conformance suite proves it equal to the JavaScript and .NET reference implementations.
- **Why one binary, not one per language** (the advantages the owner accepted): complete coverage (the core is the
  full surface); one surface to document, test and secure (one conformance entry, the smallest CVE target); no runtime
  dependency (no Node, .NET or JVM to install); fast startup, which matters when an agent invokes it many times; and
  it cannot drift from the bindings.
- **The existing JavaScript `jazmin` CLI stays** as a convenience for the JS ecosystem (no change in this work). The
  Rust tool is the canonical, full-functionality one. (Thin per-ecosystem wrappers could come later; not now.)
- **Packaging** (release-time, the owner's): per-platform binaries (macOS arm64/x64, Linux x64/arm64, Windows x64),
  built in CI from this crate and attached to the release; optionally a Homebrew formula and a `cargo install` path.
  Not built in this design.

## 3. Principles

1. **Non-interactive and scriptable.** No prompts. Input from arguments, files or stdin; output to stdout; diagnostics
   to stderr.
2. **`--json` on every command.** A stable, documented JSON object on stdout for machine use; a short human form
   otherwise. An agent never has to parse prose.
3. **Exit codes map to the C statuses** (§6), so a script can branch on the kind of failure without parsing text.
4. **Secrets never on the command line** (§5). Keys, passwords and unlock tokens come from a file, an environment
   variable or stdin — never `argv`, which is world-readable (`ps`, `/proc`). This mirrors how the bindings pass named
   secrets to the core rather than putting them in the options JSON.
5. **Nothing hidden from the format rules.** Every refusal the core makes (a narrowed grant on an append, a bad
   delimiter, an expired key) surfaces as the matching exit code and message; the tool adds no behaviour of its own.

## 4. Command surface

Grouped; each maps to core operations the libraries already expose. `<file>` is a `.jzm` path. Credentials come from
the options in §5. Every command takes `--json`.

### 4.1 Reading and inspecting (port of the JS CLI, same output)

- `inspect <file> [--table T]` — what the file holds (format, encryption, tables, columns, rows, chunks, indexes).
- `schema <file> [--as cs|ts] [--table T]` — a row's JSON Schema, or C#/TypeScript source (J-8 codegen).
- `query <file> [--filter J] [--select a,b] [--offset N] [--limit N] [--reverse] [--format jsonl|json|csv]`
  and `query <file> --shape NAME | --shape-file F [--format json|xml]`.
- `count <file> [--filter J] [--table T]`, `get <file> --row N [--table T]`.
- `explain <file> [--filter J] [--analyze]`, `advise <file> --column C …`.
- `describe <file> [files|locks|access|masked|shapes]`.
- `verify <file>…` (publisher signatures), `check <file>` (every section intact, with the key).

### 4.2 Writing and converting

- `create <file> --columns F | --from <in>` — a new file from a columns spec, or imported from JSON / JSON Lines /
  CSV / XML (`--from data.csv`), with `--sorted-by`, `--chunk-rows`, `--codec`, encryption (§5), `--access`/`--locks`
  from a spec file for shared files.
- `append <file> --from <in> [--table T]` — add rows (and `--add-file`, `--remove-file`), `--grant` more access keys.
- `update <file> …` — delete a filter's rows, set/clear masks, grant/revoke access keys, change locks and the
  document's settings.
- `compact <file>` — rewrite without superseded data.
- `convert <in> <out>` — JSON/JSONL/CSV/XML → `.jzm`, or `.jzm` → JSON/CSV/XML (the JS CLI's `convert`).

### 4.3 Change files (spec 7.9)

- `write-changes <file> --changes J [--out change.jzc]` — a reader's key proposes changes.
- `apply-changes <file> --change change.jzc [--overwrite] [--dry-run]` — the owner applies them; `--dry-run` reports
  what would happen and writes nothing.

### 4.4 Stored files, locks and keys

- `put-file <file> --path P --from DATA`, `get-file <file> --path P [--out O]`, `list-files <file>`.
- `unlock`-related: `issue-unlock-token`, `list-unlock-tokens`, `issue-file-unlock-token`, `list-file-unlock-tokens`.
- `keygen [--access]` (a new key, or an access key from the owner key), `rotate-key <file> --new-key-file …`,
  `rotate-owner-key <file> …`.

Transactions/group-commit are a programmatic API (a long-lived handle); they are **out of scope** for the CLI, which
is one operation per invocation.

## 5. Secrets, never on `argv`

Every credential is given by one of, checked in this order, and never as a bare value on the command line:

- `--key-file PATH` / `--key-env NAME` / `--key-stdin` (and the same for `--password-*`, `--unlock-token-*`).
- For the several grants/locks a shared-file `create`/`update` needs, a **spec file** (`--access access.json`,
  `--locks locks.json`) whose entries name an env var or file for each secret — the real keys stay out of the spec,
  exactly as the bindings keep them out of the options JSON.

The tool never prints a secret, except `keygen`, whose whole purpose is to emit a new one (to stdout, for the caller
to capture).

## 6. Exit codes

The process exit code is the C status of the first failure, so a script can branch without parsing text:

| code | status | code | status |
|----|----|----|----|
| 0 | OK | 5 | FILE_LOCKED |
| 1 | FORMAT | 6 | VALIDATION |
| 2 | KEY | 7 | UNSUPPORTED |
| 3 | UNLOCK_REQUIRED | 8 | IO |
| 4 | ACCESS_EXPIRED | 99 | INTERNAL |

With `--json`, a failure also prints `{"error": {"status": <code>, "kind": "...", "message": "..."}}` to stdout; the
message is the core's own words (the same text the bindings surface). Usage errors (a bad flag) exit `64`
(`EX_USAGE`), distinct from a format `VALIDATION`.

## 7. Testing

1. **The CLI is another writer in the cross-read matrix.** A conformance entry drives the suite's **write** and
   **sequences** levels through `argv`, writing each case into `JAZMIN_WRITTEN/cli/`; the existing `core-writes` job
   then has the JavaScript and .NET libraries read every file (as they now do for Swift). What the CLI writes is read,
   unchanged, by the reference implementations.
2. **Read/command tests** in `rust/jazmin-cli/tests`: each read command against the fixtures, each `--json` shape,
   each exit code, and the secrets rules (a key on `argv` is refused; from a file/env/stdin it works).
3. **`--help` and usage** are snapshot-tested so the surface cannot drift silently.

## 8. Open questions for the owner

1. **Binary name and install.** `jazmin` (clashes on `PATH` with the JS CLI if both are installed — rename one, or
   document that the native tool wins?). `cargo install` and/or Homebrew in the first release, or binaries only?
2. **Conformance entry.** Add the CLI to `core-writes` as a writer (needs the binary built in that job), or a separate
   job? (I lean: build it in `core-writes`, since the Rust toolchain is already there.)
3. **Scope of the first release.** Everything in §4, or read + create/append/update/convert/keygen first and the rest
   (change files, locks, key rotation, stored files) in a second pass?
4. **`convert` overlap.** Keep `convert` (JS-CLI parity) as well as `create --from` / `query --format`, or make
   `convert` an alias?

## 9. Not in scope

Transactions/group-commit (programmatic), the per-language convenience CLIs, packaging/signing/distribution
(release-time), and anything that would change the file format (that is #305 and its own design).
