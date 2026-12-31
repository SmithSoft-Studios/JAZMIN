# Design: first-class versions (#305, item 3)

Status: **proposed — design PR, for the owner's approval in the issue before any code** (format change). Old readers
must still open every file written so far (format 1.0, releases 1.0.0 to 1.7.x), and new readers must still open those
files. This note and the spec text in `docs/rfc/` are the whole of the change to agree; building follows approval.

Scope: **versions listing and open "as of"**, with a small additive format field so the walk is cheap and fails
closed (Option B, owner decision 2026-12-31). A per-row tamper-evidence hash chain (#305's "what did the AI change?"
at row granularity) is **out of scope** here — a separate, heavier format *and* crypto design; for signed files,
whole-version tamper is already caught by the publisher signature and `check`/`verify`.

## 1. Goal

An append-only `.jzm` file already contains its whole history: an append adds bytes after the current trailer and
changes no existing byte (§11.2). An agent that writes a file over many steps — or a person auditing one — wants to:

1. **List the versions** a file holds: for each, when it was written, how many rows each table had, and an optional
   note the writer left.
2. **Open the file "as of" a version**: read it exactly as it was at version *k*, ignoring later appends.

Today neither is a first-class operation, and — crucially — there is **no way to locate an earlier version cheaply**.

## 2. What exists today

- The preamble's APPENDED flag (§4.1) says a file has been appended to.
- Each version is `[its sections][header][trailer]`; the trailer (§4.2) is a **fixed 44 bytes at the end of the
  file** and points only to *its own* header, key slots and signature — **not** to the previous version.
- A version's header (§6.1) carries `created`, `modified`, `append_count`, free-form `metadata`, and each table's
  row/chunk counts. The reader already exposes the latest version's `appendCount` and `writtenAt`
  (`= modified || created`).
- To recover from an interrupted append, a reader **scans backwards from the end for the most recent valid trailer**
  (§11.2): magic `JZM1`, correct CRC, and sections that lie where the trailer says.

So the data per version exists in each version's header — but there is no chain from one version to the previous,
only a backward byte-scan that validates trailers one at a time. That is O(file) and leans on recovery machinery; it
is fine for a single step, poor as the basis for `versions()`.

## 3. The change

### 3.1 Format — one optional, ignorable header field (no trailer change)

The trailer is fixed-size and found at a fixed offset from the end of the file; **growing it would break every old
reader**, which looks for the magic at a known offset. So the pointer goes in the **`Header` message (§6.1)**, where
unknown fields are already ignored:

- **`previous`** (optional, a 64-bit offset): the absolute file offset of the **previous version's trailer** — the
  trailer this append superseded. Absent or `0` in a file's first version. A reader that does not understand it
  ignores it and reads the file exactly as today.
- **`note`** (optional, UTF-8 text): a short note the writer recorded for *this* version (e.g. what an agent changed).
  Distinct from `metadata` (which is free-form application data, rewritten wholesale each version); `note` is a
  first-class, per-version string that `versions()` surfaces. Set from a new `note` option on `append`/`update`.

Both are additive. **No new `reader_features` entry** (§12): a reader need not understand either to read the file, so
old readers keep reading new files. The format version does not change; files stay format-1.0-compatible.

### 3.2 Writer

On an append (§11.2) or an `update` that supersedes a prior version, the new header records `previous` = the offset
where the superseded trailer began (the end of the superseded version's last section). The writer already knows this
offset: it is where the new content starts. `note` is written when the caller passed one.

A full rewrite / compaction produces a **single-version file** (`append_count` 0, APPENDED clear): it writes **no**
`previous`, and history is intentionally gone — the same as today (a compaction already drops superseded bytes).

### 3.3 Reader

- **`versions()`** → a list, **newest first**, each entry: `{ version, writtenAt, note?, rows: { <table>: n },
  appendCount }` (`version` is the index, 0 the original). Implementation: start at the open trailer, read its
  header, emit an entry, follow `previous` to the prior trailer, repeat. **Fallback:** a file without `previous`
  (anything written before this change, and compacted files) is walked by the existing backward trailer-scan, so
  `versions()` works on every existing file.
- **Open "as of"**: a new open option `asOf: k` (the version index) — or a convenience `openAsOf(path, k, …)`. The
  reader walks to version *k*'s trailer and opens pinned to it, exactly as the recovery path opens an earlier
  trailer; every section of that version lies before that trailer, so nothing later is visible. Keys carry over
  (appends reuse the key/salt and, for access-controlled files, `H`/`O`), so the same secret opens every version.
- **CLI** (#670): `jazmin versions <file> [--json]` and `jazmin query <file> --as-of k …`.

### 3.4 Fail-closed rules (security and speed)

- Each step validates the trailer it lands on (magic, CRC, structural checks) exactly as §11.2 recovery does. A
  `previous` that points outside the file, is not 8-byte-addressable to a valid trailer, or forms a cycle → the
  reader **stops and reports a format error** (it does not trust a bad pointer, and it does not loop). A reader MAY
  instead fall back to the backward-scan for a merely-absent `previous`, but never for a present-but-invalid one.
- `asOf` past the newest version, or negative, is a validation error; `asOf` equal to the newest is the normal open.
- The walk is O(versions), each step one trailer (44 bytes) + one header — no O(file) scan when the chain is present.

## 4. Compatibility and proof

- **Old readers, new files:** `previous`/`note` are ignored; the file reads as today. A fixture written with the
  chain is added to `spec/fixtures`; the existing cross-read jobs prove JS, .NET and the core all still open it.
- **New readers, old files:** `versions()` falls back to the backward-scan; `asOf` works via the scan. Existing
  fixtures (1.0 … 1.7.x) are the proof — they must enumerate correctly with no `previous`.
- **Conformance:** a new **`versions`** level in `spec/conformance`: cases that create + append twice and assert the
  version list (counts, order, notes) and that `asOf k` returns version *k*'s rows. Both reference implementations
  (JS, .NET) and every core-based runner must agree, as for every other level.

## 5. Open sub-questions for the owner

1. **`note` vs `metadata`.** Add the dedicated `note` field (this note's proposal), or surface each version's
   `metadata` and add no field? A dedicated field keeps app data and the version note from colliding.
2. **Version identity.** Index (`0`, `1`, …) only, or also allow `asOf` by timestamp / by `writtenAt`? Index is
   unambiguous; a timestamp is friendlier but needs a tie-break rule.
3. **Order.** `versions()` newest-first (proposed) or oldest-first?
4. **`previous` meaning.** Offset of the previous *trailer* (proposed — direct 44-byte read), or the previous
   version's total byte length (self-relative, survives a file that was relocated but is one subtraction away from the
   same place)? Offsets are what every other section uses (§4), so the trailer offset matches the format's style.

## 6. Spec text

The companion spec changes are in `docs/rfc/draft-jazmin-format-03.md`: `previous` and `note` added to §6.1 (Header),
a line in §11.2 (step 8) on writing `previous`, a new §11.3 (Reading a file's versions) with the walk, the fallback
and the fail-closed rules, and a note in §12 that neither field needs a reader feature.

The `Header` message in `spec/jazmin.proto` gains the two optional fields (`previous`, a fixed64/uint64 offset, and
`note`, a string); their field numbers are assigned in the build PR, not here, so the design PR stays prose-only.
