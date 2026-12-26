# JAZMIN roadmap: Scout 0.4.0 and agentic development

Written 2026-12-26. This note prioritises the library work that unblocks JAZMIN Scout 0.4.0, lays the rails for
agentic (AI-assisted) use of JAZMIN files, and closes the cross-language gaps that keep the standard honest. It is a
planning note, not a design note: format changes named here still need their own design note and the owner's approval
first (see [CONTRIBUTING.md](CONTRIBUTING.md) and the backlog in [TASKS.md](TASKS.md)).

Nothing operational about keys, hosting, vetting, vendors or costs belongs in this public repository. The root-key
ceremony and the certification service are planned in the private `smithsoft-trust` repository; this note refers only
to what the libraries and the spec must do.

## Where things stand (2026-12-26)

- Released: **1.8.10**. Branch `fix/core-windows-access-list` (H-108, H-115) is clean.
- The JavaScript and .NET libraries are mature: format 1.0, access control, masks, saved shapes, nested columns,
  embedded files and documents, the viewer, publisher **verification**, and per-key edit limits are all shipped and
  conformance-tested.
- The Rust core and the Python, C and Java bindings are in a parity sprint. Most December work is the core reaching
  feature parity and the cross-language "in-step" audit. **That audit is where almost all the real gaps now live**
  (the `Keeping the libraries in step` table in [TASKS.md](TASKS.md): roughly forty open items).
- Scout is blocked only on a small, well-identified set of library capabilities — the five rows of the Scout 0.4.0
  plan — not on anything broken.

## The four tracks

### Track A — Unblock Scout 0.4.0 (mostly no format change: fast, low risk)

| Order | Issue | What it gives Scout | Gate |
|---|---|---|---|
| A1 | **#573** JSON/XML import in the Rust core, for Python, C and Java | "Make" code from any source in all four languages | No format change. Needs the conformance vectors of Track C1 (today's `json.json` has only UTF-8 cases). |
| A2 | **#568** Java and C key service (`inspect`, issue/list tokens, `accessKeyOf`, `compact`) | Online keys for Java teams | Crypto / key-handling: the owner reviews and merges. The core already has it all. |
| A3 | **#569** Python and .NET page and server helpers, PDF and image rendering, document policy | Report code beyond JavaScript | No format change, but several **Decisions** are flagged in the issue (what to port; the PDF engine for .NET and Python). Settle those first. |

A1 and A2 are small; ship them first. A3 is the heaviest Scout item — pull the owner's decisions out before building.

### Track B — Enable agentic development (the strategic bet)

An AI agent working on JAZMIN data needs three things the libraries do not yet fully give.

- **B1 — File versions (#305, item 3).** "What did the AI change?", diff, and roll back. Append-only makes this
  nearly free (v2 = v1 + appended bytes). Scope: `versions()` (timestamp, row counts, note), open "as of" a version,
  and an optional per-table row hash chain for tamper-evidence. **Format change → design note and design PR first.**
  Start the design now, in parallel with Track A.
- **B2 — Schema as JSON Schema and as code (J-8).** One call per table for JSON Schema (draft 2020-12), plus C# and
  TypeScript codegen (`jazmin schema --as cs|ts`). **No format change** — this is pure leverage for any AI tool and
  can start immediately and in parallel.
- **B3 — MCP and an AI-safe query surface.** Scout plans MCP in 0.4.0. The library prerequisite is mostly B2 (so the
  agent knows what to ask) over the existing query stack (filters, lambda, LINQ, `count`, `explain`). Worth defining a
  read-only, bounded query contract the MCP tool can rely on across languages. Mostly Scout-repo work; depends on B2.

Treat B1 and B2 as co-equal with Track A, not after it: they are what make Scout *agentic* rather than merely
multi-language. B2 has no format gate, so it can begin at once.

### Track C — Keep the best standards (the real gap bucket)

- **C1 — Conformance suite expansion (#574).** The backbone. Write / encrypted / shared / append / changes levels
  (H-37, H-46, H-66). Do this **alongside A1**, since the JSON/XML import work needs new vectors anyway. A1 and C1 are
  one effort.
- **C2 — Spec-ambiguity closures.** Each is "one rule in the spec + a conformance case + make the libraries agree",
  mostly no format change, batchable by theme: JSON and datetime input (H-84, H-85, H-86); text encodings (H-96,
  H-109); shape and XML edge cases (H-13, H-14, H-15, H-19, H-20); access-control differences (H-73, H-74, H-79).
- **C3 — Hardening follow-ups.** H-115 (Windows `icacls` cost, ~34 ms a replace — needs an owner decision on allowing
  `unsafe` or a dependency in the C and Python crates); H-104, H-105, H-114 (replace-file loose ends).

### Track D — Verified origin and the root key (design now, ceremony later)

The reader side is already shipped: all four libraries verify publisher chains (H-53, 83 conformance cases) and the
viewer renders every state, with `certified` gated behind the certification service launching (F-15). What remains is
the **trust anchor and the operation around it** — the irreversible part.

- **Move now (reversible, public-repo-safe, parallel with A1/C1):** a design PR for the built-in root, rotation and
  cross-certificate handling, and revocation; and close **H-33** (cross-certificate reading, spec 6.9.4 — explicitly
  "matters on the day a new root is built in") and **H-34** (verifying at the reader's clock, spec 6.9.5) with
  vectors. No key material, no ceremony.
- **Gate before launch:** the external security review (**S-4**) complete; rotation and revocation proven by vectors;
  the private root-ceremony plan finalised in `smithsoft-trust`.
- **Pull the trigger when there is demand:** after 0.4.0 ships and publishers/users actually want verified origin,
  then run the ceremony, bake the root into a release, and turn on `certified` (#191, milestone 1.8.0).

Opinion: the engineering is reversible and iterative, but a root baked into released libraries is not — the only exit
is cross-certificate rotation. So **move on the design this cycle; run the ceremony the cycle after 0.4.0 ships.**
Agentic use raises the value of provenance (publisher signatures + the B1 hash chain are complementary), which is a
reason to start the design now, and a reason not to rush the anchor.

## Later / design-gated

- **#570** Go, **#572** C++, **#571** Swift — all design-first on the C interface; lowest of the language work.
- **#191** verified publishers (format + crypto; see Track D), **#455** cancel an unlock token (= H-59; format unless
  done via rewrite), **#192** per-file dates and watermarks (gate-first, investigate).
- Viewer: **#335** Safari timeout (= H-11, flaky driver), **#307** WebXR AR (low).

## Optimization track (secondary, continuous, always measured)

Live gaps from the benchmarks: **P-25** (sums and column reads still 5–10× slower than Parquet/Arrow; the real fix is
per-column compression — a **format change, post-1.4**); **H-99** (single-row lookup); **H-35, H-52, H-18** (core
partition and link scaling); **P-13** (make compact indexes the 2.0 default); **P-6** (zstd). None block Scout; fold
them in opportunistically.

## Suggested sequence

1. **Now, in parallel:** A1 + C1 (JSON/XML import with its conformance levels); B2 (schema + codegen, no gate);
   design notes for B1 (file versions) and Track D (root/rotation) for owner approval; A2 (Java/C key service, owner
   merges).
2. **Next:** A3 (page/report helpers, once its Decisions are made); build B1 after the design is approved; C2 in
   themed batches.
3. **After 0.4.0 ships:** external review (S-4), then the root ceremony and `certified` (Track D); begin the
   additional languages (#570, #572, #571) as demand appears.

## Owner-approval gates (do not start without sign-off)

- Any **format change**: B1 file versions, #191, #455, #192, P-6, P-13 default, per-column compression.
- Any **crypto / key-handling**: A2 (#568), Track D, the key service.
- **Releases, tags and publishing** — always the owner.
