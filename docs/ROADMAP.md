# JAZMIN roadmap: parity first, then more languages, then the root key

Written 2026-12-26, against `origin/main` at 1.8.12. This note sets the order of the larger pieces of work. It is a
planning note, not a design note: any format change named here still needs its own design note and the owner's
approval first (see [CONTRIBUTING.md](CONTRIBUTING.md)); the per-task detail stays in [TASKS.md](TASKS.md).

Operational matters of keys, hosting, vetting, vendors and costs do not belong in this public repository. The root-key
ceremony and the certification service are planned in the private `smithsoft-trust` repository; this note refers only
to what the libraries and the spec must do.

## The decision that shapes the order

Close the gaps in the **existing** languages first, so that everything an application needs is possible in every one
of them (JavaScript, .NET, the Rust core, Python, C, Java) — **then** add C++, Swift and Go, **then** stand up the
root key. Adding languages before parity would copy today's gaps into three more bindings; C++, Swift and Go all bind
the **C** interface, so closing C's gaps is a prerequisite for them, not a parallel nicety.

## What counts as "parity"

- **In the parity bar** (must be possible everywhere): open and read, the query/filter language, write with indexes,
  import and export, update, append, change files, access control and sharing, the owner-side key service, rotation,
  compaction, masks, embedded files, publisher verification, saved shapes, whole-file verify, and Arrow interop.
- **Host-specific, not held to uniform parity:** the **viewer and browser reader** (JavaScript by nature), and the
  **page / server / PDF-render helpers**, which only make sense where there is an HTTP stack and a renderer — that is
  issue #569 for Python and .NET, not something the C or Java bindings should carry.
- **Idiomatic, optional:** a language's native query sugar — JavaScript arrow-function queries (J-10), .NET LINQ
  (J-2). Each binding has the portable dict/JSON filter already; a native builder is a nicety, not a gap.

## Parity matrix (2026-12-26)

Legend: ✅ full · 🔶 partial · ❌ none · — not applicable. JavaScript and .NET are the reference.

| Capability | JS | .NET | Core | Python | C | Java |
|---|---|---|---|---|---|---|
| Open (path/bytes/key/password/access/online) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Read / query (filter, count, select, lookup) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Write rows + indexes + regroup | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Import CSV | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Import JSON / XML | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Export CSV / JSON / XML | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Export shapes (+ table links) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| **shapeSchema (JSON Schema of a shape)** | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| **jsonSchema (JSON Schema of a table's rows, J-8)** | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Update (full editing surface) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Append (insert/upsert/delete/grow/files/grant) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Progress / cancel on long writes** | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Transactions / group-commit** | ✅ | ✅ | 🔶 | ✅ | 🔶 | ✅ |
| &nbsp;&nbsp;↳ batched-append engine + transactions (no group writer) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Change files (+limits, read-back, dry run) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Shared write (grants/expiry/online/masks/files/shapes) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Incremental grant + revoke + access() list | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Key service (issue/list tokens, accessKeyOf, …)** | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Rotation (rotateKey / rotateOwnerKey) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Compact (dedicated + regroup + after-append)** | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Masks (read / merged view / reveal) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Embedded files (add/read/range/pkg/locks/tokens) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| &nbsp;&nbsp;↳ per-file group_actions + page in the public API (spec 6.8) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| &nbsp;&nbsp;↳ streamed single-file embed (block by block) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Whole-file verify (full) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| &nbsp;&nbsp;↳ quick verify variant | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Publisher verify | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Saved shapes (write / list / use by name) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Arrow interop | — | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Reader refresh / changed / cache** | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| — Host-specific — | | | | | | |
| Page / server / PDF-render helpers (#569) | ✅ | ✅ | — | ✅ | — | — |
| Viewer / browser reader | ✅ | — | — | — | — | — |
| Schema codegen — C#/TS (`--as cs\|ts`, J-8) | ✅ | — | — | — | — | — |
| — Net-new, missing everywhere — | | | | | | |
| File versions / "what changed" (#305) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |

## The gap program (parity first)

### Tier 1 — cross-language capability gaps that block real apps

1. **✅ Done — JSON / XML import in the core (#573)** → Python, C, Java, with the **#574** conformance levels. No
   format change. All six surfaces now import JSON/XML as well as export them, streamed below file size (PRs #582–591).
2. **✅ Done — Key service for C and Java (#568).** All six surfaces now run the owner-side key service: `inspect`,
   `accessKeyId`, `issueUnlockToken` / `listUnlockTokens`, `accessKeyOf`, `issueFileUnlockToken` /
   `listFileUnlockTokens`. C landed first (PRs #618–#619), then Java (`Jazmin.inspect`/`accessKeyId`/… over the C ABI
   through Panama). Crypto / key-handling — the owner reviews and merges. No format change.
3. **✅ Done — Reader lifecycle (J-11 parity):** `refresh()` / `changed()` and a reader cache in the core → Python, C,
   Java (and a `JazminReaderCache` on all six). No format change. (Follow-up H-116 — re-deriving a password key on
   `refresh` rather than reusing it — stays deferred.)
4. **✅ Done — Progress and cancel on long writes** (`write`, `update`, `compact`, `append`): the Rust core
   (`Updating::on_progress`, `Writer::on_progress`, `Appending::on_progress`) and Python (`progress=` on `write`,
   `update`, `compact`, `append`) report `{stage, done, total}` and stop when the callback raises, leaving the file as
   it was with no temporary file left behind. C now has `jazmin_writer_on_progress` (a `jazmin_progress` callback set on
   the create/append/update writer handle; returning non-zero stops the write) and Java `JazminWriter.onProgress`
   (a `ProgressListener` of `Progress(stage, done, total)`; throwing stops the write, as Python's raising callback does).
   No format change. **Deferred (narrow):** C's one-shot `jazmin_compact` (#619) takes a path, not a writer handle, so
   it reports no progress yet; tracked in `docs/TASKS.md` item 4.
5. **Compaction ergonomics:** a dedicated `compact` in C (`jazmin_compact`, PR #619) and Java (`Jazmin.compact`) —
   done; regroup-on-compact and the expired-grant count in the core and Python — done (H-71):
   `Update::regroup`/`regroup=True` and `Compacted::expired_grants_removed`/`compact`'s `expired_grants_removed`. No
   format change.

### Tier 2 — smaller parity gaps

6. **`shapeSchema`** — done on every surface: the core and Python (`Table::shape_schema`/`Reader::saved_shape_schema`,
   `Reader.shape_schema`), and now C (`jazmin_shape_schema`/`jazmin_saved_shape_schema`) and Java
   (`JazminReader.shapeSchema`/`savedShapeSchema`).
7. **Streaming a single embedded file** (file-like / chunked) — **done on every surface**: the core
   (`Reader::open_file`, a `FileBlocks` iterator of blocks), Python (`reader.open_file`, an iterator of `bytes`), C
   (`jazmin_open_file`/`jazmin_file_next`/`jazmin_file_free`, a file-stream handle beside the query stream) and Java
   (`JazminReader.openFile`, a `java.io.InputStream`), mirroring JavaScript's `openFile` and .NET's `OpenFile`; peak
   memory is about one block rather than the whole file.
8. **A quick verify** mode on an open reader — **done on every surface**: the core (`Reader::verify_quick`), Python
   (`verify(quick=True)`), C (`jazmin_verify_quick`) and Java (`verify(boolean quick)`), beside JavaScript's
   `verify({ quick })` and .NET's `Verify(quick: true)`. Each section's CRC-32 and envelope without decompressing it, a
   plain file only.
9. **Java ergonomics:** `open(InputStream)` and `char[]` (wipeable) passwords and keys are **done** — `Jazmin.open(InputStream[, OpenOptions])`
   (reads the stream into memory, then opens from bytes), and a `char[]` overload beside every `String` key/password/token
   (on `OpenOptions`, the write/compact/apply/rotate/publisher options, `Grant` and `LockSpec`; `JazminReader.unlock`
   stays `String`-only, a `char[]` overload there would make the existing `unlock(id, null, null)` call ambiguous):
   encoded to UTF-8 without going through a `String` and zeroed in a `finally` once the native call returns. Additive
   Java API only; no format or crypto change. **A positioned windowed Arrow read now has its C ABI:** Java already has
   single-row random access (`getRow(table, row)`) and a forward Arrow stream (`query()`), and a convenience for a
   windowed read by position is now built in the core and C — `Table::arrow_rows(start, count)` /
   `jazmin_get_rows(reader, table, start, count, …)`, a thin convenience over a query with an `offset` and a `limit`
   (live-row positions, the same bytes; **not** a generalization of the stored-index `arrow_row` / `jazmin_get_row`,
   which fail on a deleted row — see docs/design/arrow-window.md); IO only, no format change. Every binding now has
   the convenience — core `Table::arrow_rows`, C `jazmin_get_rows`, .NET `GetRows(start, count)`, Java
   `getRows(table, start, count)` (J-12) and Python `Reader.get_rows(start=, count=)` (bound to one table, so no table
   argument) — all a thin convenience over a windowed query with the same live-row semantics; the Arrow interop row is
   now ✅ across the board.

### Tier 3 — host-specific helpers (the Scout "reports" item)

10. **#569 page, server and PDF helpers for Python and .NET.** .NET is now complete: `renderPdf`/`renderImage`
    (`Jazmin.Playwright`), `PortableScript`, `PortableHtml`, the framework-agnostic `JazminFileHandler` in core,
    `DocumentPolicy`, `JazminPageSettings.Check` (page-settings validation) in core, and `MapJazminFiles`
    (`Jazmin.AspNetCore`).
    Python still owns the row (`portable_html` and the rest). Settle the issue's open Decisions first. Not held against
    C or Java.

## Sequence

- **Phase 1 — close parity (Tier 1), as one coordinated effort with the conformance suite (#574).** This is the bulk
  of "everything possible everywhere".
- **Phase 2 — Tier 2 parity + #569** (Python/.NET report and PDF helpers — the Scout "report code beyond JavaScript"
  need).
- **Phase 3 — new languages, on a now-complete C interface:** #570 Go → #572 C++ → #571 Swift. Design-first each.
  Go is on main — reading (#652), writing (#653) and packaging (#654) merged; its release is the owner's. The C++
  design note is drafted ([cpp.md](design/cpp.md), 2026-12-30), awaiting the owner's decisions.
- **Phase 4 — the root key** (see below).

### Parallel track — agentic development (net-new, not gated on parity)

- **J-8 schema + codegen** (JSON Schema per table, C#/TypeScript). ✅ Done: JSON Schema (`jsonSchema`) on all six
  surfaces (JS/.NET built it, then ported to core/Python/C/Java); C#/TypeScript codegen (`--as cs|ts`) stays a
  JavaScript-CLI nicety. No format gate.
- **File versions (#305 item 3): ✅ done.** `versions()` and open "as of" — the "what did the AI change?" feature.
  **Design approved (#675)** (`docs/design/versions.md`): two optional `Header` fields (`previous`, `note`), additive
  and backward-compatible, no crypto, no format-version bump. A per-row hash chain (tamper-evidence) is scoped out and
  would be its own proposal. Built in every language (core, JavaScript, .NET, Python, C, Java, Go, Swift, C++) and the
  CLI (`jazmin versions`, `--as-of`), proven by the cross-language fixtures (`js-versioned.jzm`, `dotnet-versioned.jzm`)
  and a `versions` conformance level that all ten runners pass.

### Phase 4 — verified origin and the root key

Reader verification is already shipped in all six surfaces (publisher verify is ✅ across the matrix) and the viewer
renders every state, with `certified` gated behind the service launching. What remains is the trust anchor and its
operation — the irreversible part. **Move the design now** (built-in root, rotation, cross-certificate, revocation)
and close **H-33** and **H-34** with vectors, in parallel with Phase 1. **Run the ceremony the cycle after the parity
work and the new languages land**, and only after the external security review (**S-4**) is complete. A root baked
into released libraries cannot be cleanly walked back; agentic use raises the value of provenance, which is a reason to
design now and not to rush the anchor. (#191.)

## Owner-approval gates (do not start without sign-off)

- **Format changes:** file versions (#305), per-column compression (P-25), P-13 default, #191, #455, #192.
- **Crypto / key-handling:** the key service (#568), rotation changes, Track D / the root key.
- **Releases, tags and publishing** — always the owner.
