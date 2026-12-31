# First-class versions: `versions()` and open "as of" (`previous`, `note`)

Status: **proposed — design PR for [#305] item 3, tracked by [#675]. No implementation in this PR.** This is a
**format change** (two new optional `Header` fields), so it needs the owner's approval in the issue before any code.
The change is additive and backward-compatible: old readers ignore the new fields, new readers still enumerate every
file written so far, the trailer does not change, and there is **no crypto change and no format-version bump**.

[#305]: https://github.com/SmithSoft-Studios/JAZMIN/issues/305
[#675]: https://github.com/SmithSoft-Studios/JAZMIN/issues/675

## Why

An appended JAZMIN file already *is* a stack of versions: an append writes new sections, a new header and a new
trailer after the previous trailer and changes no existing byte (RFC §11.2), so version 2 is version 1's bytes plus
the appended bytes, and a reader that opened version 1 keeps reading it. When the JAZMIN Lab demos needed to show the
history of a document and to open an earlier state, we had to emulate it in page code: an embedded `version.json`, a
hand-rolled hash chain per row, and a signature over its head. That is boilerplate every project would rewrite, and
it stores in the data what the container already knows structurally.

The format records `created`, `modified`, `append_count` and the append `deltas` (RFC §6.1), but there is no way to
**enumerate** the versions with a time and an optional note for each, and no way to **open the file as it was** at an
earlier version. This note adds both, at the scope the owner chose in [#675]: a versions listing and open-as-of,
backed by the smallest additive field that makes the walk cheap. **Row-level tamper-evidence (a per-row hash chain)
is deliberately out of scope here** (see [Alternatives](#alternatives-considered)); it can be its own proposal.

## Scope (chosen in [#675])

- **In:** list the versions an append-only file contains (newest first), each with its version number, write time,
  optional note and per-table row counts; open the file **as of** a version so nothing appended later is visible.
- **In (format):** two optional, ignorable `Header` fields — `previous` and `note` — and the reader/writer rules
  around them.
- **Out (this PR):** any implementation; row-level tamper-evidence / hash chains; delta-sync helpers (that is #305
  item 2b, and depends on B3); a new trailer field or any trailer change.

## The format change

The trailer is fixed-size and found at a fixed offset from the end of the file (RFC §4.2), so it is **not** touched.
All the new information goes in the `Header` message (RFC §6.1), which already carries the per-version `created`,
`modified` and `append_count`. Two optional fields are added:

| Proto field | Name | Type | Meaning |
|---|---|---|---|
| 12 | `previous` | `uint64` | The absolute offset of the **previous version's trailer** (RFC §4.2). Absent or `0` on a file's first version (a full write or a compaction). |
| 13 | `note` | `string` | An optional, free-form note for **this** version — for example what an agent changed. `""` means none. In an encrypted file it is encrypted with the rest of the header. |

Both are **optional catalog fields**, so by RFC §12 (first bullet) they need no reader feature, no writer feature and
no change to the magic or the format version: a reader that does not know them ignores them.

`previous` turns version enumeration into a **walk**: from the file's trailer a reader reads the header, follows
`previous` to the prior version's trailer (44 bytes), reads that header, follows *its* `previous`, and so on —
`O(versions)` steps, each a trailer plus a header, instead of an `O(file)` backward byte-scan for trailer magic.
`note` is the one genuinely new piece of per-version content; it is the field users asked for.

### What an append writes (addition to RFC §11.2)

When a writer appends (RFC §11.2 step 8, "a new header … and a new trailer"), it also:

- sets `previous` in the new header to the offset at which the **current** (about-to-become-previous) trailer begins
  — that is `file_length_before_the_append − 44`;
- sets `note` in the new header to the note the caller gave for this append, or leaves it empty.

A **full write** (a new file, RFC §11.1) and a **compaction** (RFC §11.2, which has `append_count` 0 and clears the
APPENDED flag) write no `previous` (there is no previous version in the file) and `note` is the note for version 0,
if any. Nothing else in §11.2 changes. A compaction therefore **collapses the file to a single version**, discarding
the earlier versions' bytes and their notes — the existing, intentional way to drop a file's history.

### Reading the versions (addition to RFC §11)

A reader enumerates versions newest-first:

1. Start at the file's trailer (the one at the end, or — for a file with the APPENDED flag whose last bytes are not a
   valid trailer — the most recent valid trailer found by the backward scan already specified in RFC §11.2). This is
   the newest version; its header's `append_count` is its version number *s*.
2. Read the header. Record `{ version, writtenAt, note?, rows per table, appendCount }`, where `writtenAt` is the
   header's `modified` for an appended version and its `created` for version 0.
3. If the header has a non-zero `previous`, read the 44-byte trailer at that offset (it MUST be a valid trailer, RFC
   §4.2, lying wholly before this version's header), then its header, and repeat from step 2.
4. If the header has no `previous` but its `append_count` is greater than 0, the older versions were written by a
   writer that did not set `previous`. The reader MUST fall back to the backward byte-scan (RFC §11.2) to find the
   next older valid trailer, and continue. This is the path every file written in formats 1.0 … 1.7.x takes for
   **all** of its versions, so enumeration never depends on the new field.

A reader MAY stop early once it has the versions the caller asked for.

### Opening as of a version (addition to RFC §11)

Opening with `asOf = k` opens the file **as the version whose `append_count` is _k_**: the reader locates that
version's trailer (by the walk above, or the fallback scan) and treats it as the file's trailer — it reads that
version's header and sees only the sections that version named. Rows, deletes, indexes, stored files and metadata are
exactly what that version held; nothing appended after version *k* is visible. `asOf` equal to the newest version is
the same as opening normally. An `asOf` greater than the newest version, or negative, is a validation error.

**Access-controlled files.** Appends reuse the file's key, salt, `H` and `O` (RFC §11.2), and a key keeps the secrets
it has already received, so a key that can open the newest version can open an earlier one with the same secret. A
key that was **not yet granted** at version *k* (its key slot is not in that version) gets the ordinary access error
for `asOf k`, exactly as if it had opened that older file. `asOf` grants no new visibility: it is a narrower view of
the same file, never a wider one.

## API shape (built only after approval)

Mirrors the existing reader surface on every binding; names shown for the core and the dynamic bindings.

- `versions()` → newest-first list of `{ version, writtenAt, note?, tables: { <name>: rowCount }, appendCount }`.
- open option `asOf: k` — pin the reader to version *k* (see above).
- CLI (`#670`): `jazmin versions <file>` (prints the list as JSON) and `jazmin query <file> --as-of k`
  (and `inspect`/`count`/`get`/`schema` accept `--as-of` too, since each just opens the file).

All read-only; no writer API changes except an optional per-append `note` (e.g. `append(path, { …, note })`) and the
optional `note` at create. The writer change is additive and is itself covered by the "optional catalog field" rule.

## Compatibility

- **Old reader, new file.** `previous` and `note` are unknown optional fields; the reader ignores them and reads the
  file exactly as today (RFC §12). It still sees `created`, `modified` and `append_count`.
- **New reader, old file (1.0 … 1.7.x).** No header has `previous`, so enumeration takes the fallback backward scan
  from the first step; every version is still listed and `asOf` still works. The `spec/fixtures` files written by
  earlier releases are the proof and MUST keep enumerating.
- **New reader, mixed file** (older versions appended by an old writer, newer by a new writer). The walk follows
  `previous` while it is present and falls back to the scan for the gap, so the list is complete either way.
- **Writers.** A writer that does not set `previous` produces a correct file; a later new reader just scans for those
  versions. There is therefore **no writer feature**: an append that omits `previous` degrades a reader from a walk to
  a scan, it never makes a version unreadable.
- No trailer change, no preamble change, no new section kind, no crypto, no `JZM1` change, no format-version bump.

## Alternatives considered

- **A separate per-version records section** (a `versions` catalog listing every version). Rejected for this scope:
  it duplicates what the header chain already encodes, and it must be rewritten on every append, which an append is
  designed to avoid. `previous` keeps each version's facts in that version's own header.
- **A new trailer field** pointing at the previous trailer. Rejected: the trailer is fixed-size and its position is
  the one fixed thing in the file (RFC §4.2, §4 "only the trailer's position is fixed"); changing it is a far larger
  compatibility surface than an optional header field, for no extra benefit.
- **Row-level tamper-evidence** (a per-table row hash chain, as the demo built). Deferred to its own proposal: it is a
  crypto/format change with its own threat model and cost, and §13 already notes that integrity against tampering is
  the job of encryption or the publisher signature, not CRC. Keeping it out keeps this change "no crypto".

## Security considerations

- `note` is user-supplied text. In an unencrypted file it is readable like any metadata; applications MUST NOT put
  secrets in it. In an encrypted file it is encrypted with the rest of the header. (RFC §13 already says metadata is
  visible in unencrypted files and must not hold secrets; `note` is the same.)
- `previous` exposes the number of versions and their trailer offsets. The file's size and section count already leak
  roughly this (RFC §13, "Confidentiality covers content, not shape"), so it reveals nothing new about content.
- `asOf` never widens access (above); revocation still "applies to new versions only" (RFC §13), so opening an old
  version with a still-valid old key gives what that key was granted in that version — unchanged by this feature.

## Test plan (for the implementation PR, after approval)

- New `spec/fixtures` files with several appended versions, each carrying a `note`, written by one library and
  enumerated and opened `asOf` each version by the other — the usual both-libraries-agree proof.
- Every existing fixture (1.0 … 1.7.x) MUST still enumerate (via the fallback scan) and open `asOf` each of its
  versions.
- A mixed file (one version without `previous`, a later one with it) enumerates completely.
- A conformance level (or an extension of `sequences`) that lists versions and reads a table `asOf` each, across all
  runners, so JS, .NET, the core and the bindings agree byte-for-byte on the listing and on each version's rows.

## Open questions — recommendations for the owner's decision

1. **Version numbering surfaced to users.** `append_count` (0-based: 0 = the full write, *k* after *k* appends), or a
   1-based count?
   **Recommendation: 0-based, `= append_count`.** It is the number already in the header, so `asOf k` is a direct
   lookup with no off-by-one for six implementations to translate (a parity risk the project guards against); it is
   consistent with compaction (which resets `append_count` to 0, so a compacted file is version 0 again); and the
   listing's `writtenAt` and `note` keep each entry self-describing despite "version 0" reading oddly at first.
2. **`note` at create.** Only on `append`, or on every full version write?
   **Recommendation: on every write that makes a version — `create`, `append` and `compaction`.** It is one optional
   header field on every version, so uniform is less code and less to test across the libraries than an append-only
   special case; version 0 ("initial import …") and a compacted version ("compacted …") both benefit, which is the
   "what happened to this file" story itself.
3. **`--as-of` reach.** Every read command, or only `query` and a dedicated `versions`?
   **Recommendation: every read-only command (`query`, `get`, `count`, `inspect`, `schema`, `verify`, `check`), and
   refused on every write/management command.** `as-of` is only an open-time choice of trailer, so honouring it on
   every read path is the uniform, simpler design; an allowlist of some reads would be arbitrary. The real boundary is
   read vs write: a historical version cannot be appended to or modified (the format is linear and append-only, with
   no branching), so `append`, `update`, `write-changes`, `apply-changes`, `rotate-*` and `put-file` MUST reject
   `--as-of` with a usage error.
