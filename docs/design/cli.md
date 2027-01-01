# Design: a full-functionality command-line tool (#670)

Status: **accepted and built.** The owner approved this design (2026-12-31); the Rust `jazmin` CLI shipped in #686
and gained the `versions` command and `--as-of` with first-class file versions (#305 item 3, spec §11.3). This note
records the design **as built** — the authoritative surface is `jazmin help` and `rust/jazmin-cli/`; §4 and §8 below
are reconciled with what shipped. This is **not a format or crypto change**: the tool drives operations the format
already supports, through the Rust core. No change to `docs/rfc/`, the format or the cryptography.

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

### 4.1 Reading and inspecting

- `inspect <file> [--what file|files|locks|masked|access|package|shapes]` — what the file holds, as JSON (default
  `file`: format, encryption, tables, columns, rows, chunks, indexes). The other `--what` views replace the separate
  `describe` command the first draft proposed.
- `schema <file> [--table T]` — a row of the table as a JSON Schema (draft 2020-12). (The C#/TypeScript codegen of
  the JS CLI is not in the first release; `schema --as cs|ts` is a follow-up.)
- `query <file> [--filter J] [--select a,b] [--offset N] [--limit N] [--reverse] [--format jsonl|json|csv] [--delimiter S] [--table T]`
  and `query <file> (--shape NAME | --shape-file F) [--format json|xml] [--root R] [--filter J] [--pretty] [--table T]`.
- `count <file> [--filter J] [--table T]`, `get <file> --row N [--table T] [--select a,b]`.
- `versions <file>` — the file's versions, newest first (spec §11.3), as JSON: each version's number (0 is the full
  write, k the file after k appends), when it was written, its note, and each table's live row count.
- `verify <file>` (who published it, and that it is unchanged), `check <file> [--quick]` (every section intact, with the key).

A read command (`inspect`, `schema`, `query`, `get`, `count`, `versions`) may take `--as-of N` to open the file as it
was at version N (spec §11.3): 0 is the full write, k the file after k appends; a version past the newest is a
validation error. (`explain`/`analyze` and `advise` from the JS CLI are not in the first release — a follow-up.)

### 4.2 Writing and converting

- `create <file> (--from DATA | --spec SPEC.json)` — a new file imported from JSON / JSON Lines / CSV / XML
  (`--from data.csv`, with `--format`, `--detect-dates`, `--no-infer-types`), or from a write spec
  (`--spec`: columns/rows/tables/metadata/files), with `--sorted-by`, `--chunk-rows`, `--codec`, `--delimiter` and
  encryption (§5, `--kdf-iterations N`). The grants and locks a shared file needs live in the spec, where each secret
  names an env var or file rather than holding the value.
- `append <file> (--from DATA | --spec SPEC.json) [--table T]` — add rows from a data file, or from a spec (insert,
  upsert, delete, grants and stored files).
- `update <file> (--spec SPEC.json | --delete FILTER [--metadata JSON])` — delete a filter's rows, set/clear masks,
  grant/revoke access keys, add or change locks, and set the document's edit settings. Needs the owner key or password.
- `compact <file>` — rewrite without superseded data.
- `convert <in> <out>` — between a data file and a JAZMIN file, by the extensions: DATA → `.jzm` (like
  `create --from`), or `.jzm` → JSON / JSON Lines / CSV.

### 4.3 Change files (spec 7.9)

- `write-changes <file> --changes CHANGES.json --out CHANGE.jzc` — a reader's key proposes changes (update/add/delete
  rows) as a change file, for the owner to apply.
- `apply-changes <file> --change change.jzc [--overwrite] [--dry-run]` — the owner applies them; `--dry-run` reports
  what would happen and writes nothing.

### 4.4 Stored files, locks and keys

- `put-file <file> --path P --from DATA [--media-type T] [--groups g,h] [--lock L]`,
  `get-file <file> --path P [--out O]`, `list-files <file>`.
- `unlock`-related: `issue-unlock-token`, `list-unlock-tokens`, `issue-file-unlock-token`, `list-file-unlock-tokens`.
- `keygen [--access | --unlock-token | --file-unlock-token]` (a new owner key; or, from an owner key, an access key,
  an unlock token for an online key, or an unlock token for an online lock),
  `rotate-key <file> (--new-key-* | --new-password-*) [--kdf-iterations N]`,
  `rotate-owner-key <file> [--new-owner-key-*]` (a new owner key and a fresh access key for each grant).

Transactions/group-commit are a programmatic API (a long-lived handle); they are **out of scope** for the CLI, which
is one operation per invocation.

## 5. Secrets, never on `argv`

Every credential is given by one of, checked in this order, and never as a bare value on the command line:

- `--key-file PATH` / `--key-env NAME` / `--key-stdin`, and the same `-file`/`-env`/`-stdin` trio for `--password-*`,
  `--unlock-token-*`, `--access-key-*`, `--new-key-*`, `--new-password-*`, `--owner-key-*` and `--new-owner-key-*`.
  At most one secret may come from stdin.
- For the several grants/locks a shared-file `create`/`update` needs, the **write spec** (`--spec`) holds them: each
  grant's key, a lock's password and a revoked key names an env var (`{"env":"NAME"}`) or a file (`{"file":"PATH"}`)
  that holds it — the real keys stay out of the spec, exactly as the bindings keep them out of the options JSON.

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
| 4 | ACCESS_EXPIRED | 64 | usage (bad command line) |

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

## 8. Decisions (resolved, as built)

1. **Binary name and install.** The binary is `jazmin`. Install is release-time (the owner's): per-platform binaries
   from CI, with `cargo install` and a Homebrew formula as options — not built in this work. The `PATH` overlap with
   the JS CLI is left to the release to document; both are named `jazmin` and do the read commands the same way.
2. **Conformance entry.** The CLI joins the suite as a **writer**, built in the `core-writes` job (the Rust toolchain
   is already there): it drives the **write** and **sequences** levels through `argv`, and the JavaScript and .NET
   libraries read every file it writes. The read levels are covered by the core and the bindings, so the CLI is not a
   reader in the matrix.
3. **Scope of the first release.** All of §4 shipped — read, write/convert, management, change files, stored files and
   the key service. The only JS-CLI extras left for a follow-up are the `schema` C#/TypeScript codegen and
   `explain`/`advise`.
4. **`convert` overlap.** `convert` is kept (JS-CLI parity) alongside `create --from` and `query --format`, not made
   an alias — it is the familiar one-shot name for a file-to-file conversion.

## 9. Not in scope

Transactions/group-commit (programmatic), the per-language convenience CLIs, packaging/signing/distribution
(release-time), and anything that would change the file format (that is #305 and its own design).
