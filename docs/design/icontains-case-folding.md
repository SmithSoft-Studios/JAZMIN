# `icontains`: one case fold across the libraries

Status: **Implemented 2027-01-02.** Design approved and the spec text merged (#704); the fold is now built in the Rust
core (so C, Python, Java, Go, Swift and C++), the JavaScript library and its browser reader, and the .NET library,
from one generated table (`js/scripts/make-case-fold.mjs`). Found by the pre-release cross-language audit
(docs/TASKS.md S-10 neighbours). The conformance case `write/basics/icontains-case-fold` and each library's unit tests
prove the test plan below; the interop intent is met by that write-conformance case (every runner writes the rows and
returns the same matching ids) rather than a separate static fixture.

## The gap today

The filter language (spec 9.2) lists `icontains` as "case-insensitive substring" but never says **how** a value is
folded. The implementations took that freedom three different ways:

- **Rust and JavaScript** fold with full Unicode lowercasing (so `İ` → `i̇`, a final `ς` is special-cased, the Kelvin
  sign `K` → `k`).
- **.NET** uses `string.IndexOf(..., OrdinalIgnoreCase)`, whose case rules are not the same as Unicode lowercasing.

So `{ "name": { "icontains": "…" } }` on a file with non-ASCII text can **match in one library and not in another** —
the same file, the same query, a different answer. That is a correctness and a consistency problem: a row filter feeds
masks and grants (spec 7.6.8), so "does this value match" must not depend on the language.

Note what is *not* broken: the trigram index (spec 8.2) already folds **ASCII only** and is documented as a superset
pre-filter — the reader re-checks "the real condition on each candidate" (8.2). The unspecified part is that real
per-candidate comparison. Pinning it does **not** change any stored index.

## The decision (owner, 2027-01-01)

Pin `icontains` to **Unicode simple case folding** — the 1:1 mappings in `CaseFolding.txt` with status `C` (common)
and `S` (simple). All three libraries move to it (Rust and JavaScript from lowercasing, .NET from `OrdinalIgnoreCase`).

Why simple case folding rather than lowercasing:

- **Locale- and context-free, and 1:1.** Simple folding has no Turkish-`İ`/`ı` rule, no final-sigma rule, and maps one
  code point to one. Every implementation folds a given string identically, which lowercasing cannot promise across
  runtimes.
- **The right tool for caseless matching.** Unicode defines case folding precisely for this (caseless comparison);
  lowercasing is for display.
- **Case only, not accents.** `icontains` stays a *case*-insensitive substring: `café` does **not** match `cafe`. That
  is deliberate, and different from `nocase` sort collation (6.7), which also removes accents (NFD + drop Mn marks).
  The two folds answer different questions and stay different.

## Proposed spec text (9.2)

Add, after the operators table and the "Operands are converted…" paragraph:

> **Case-insensitive matching (`icontains`).** The reader folds both the stored value and the operand by Unicode
> **simple case folding** — the mappings of `CaseFolding.txt` with status `C` or `S` — and then tests whether the
> folded operand is a substring of the folded value, by Unicode scalar value. Simple case folding is independent of
> locale and of a code point's position, so every implementation folds a given string the same way; it maps each code
> point to one or keeps it, and it neither decomposes a character nor removes its accents (so `café` does not match
> `cafe`). This is a *case* fold only, narrower than the `nocase` collation of 6.7, which also drops accents. The
> Unicode version is the implementation's own, as for `nocase` (6.7): a code point assigned since an older version may
> fold differently there. The trigram index (8.2) folds ASCII only and remains a superset pre-filter; the reader
> applies this fold when it checks each candidate.

(No change to 8.2: the trigram index stays ASCII-only, so existing `trigram` indexes are unaffected.)

## Compatibility

- **No stored bytes change.** `icontains` is evaluated at query time; no file is rewritten and no index changes. Old
  files open and read exactly as before.
- **Query results may change** for non-ASCII text: a query that matched under one library's old fold may match
  differently now. This is the intended correction — the three libraries agree afterwards. It is a behaviour change,
  not a format change, and needs no reader/writer feature.
- ASCII-only text is unaffected (simple folding of ASCII is `A`–`Z` → `a`–`z`, the same as every implementation did).

## How each library changes

- **Shared fold table.** Generate one `CaseFolding.txt` (C+S) table and carry it in each library, as the spec lets
  `nocase` carry its tables. A single generator (like the schema/codegen work) keeps JS, .NET and Rust byte-identical.
- **Rust:** replace the lowercasing in the `icontains` evaluator with the simple-fold table lookup.
- **JavaScript:** same; the browser reader too (it evaluates `icontains`).
- **.NET:** replace `OrdinalIgnoreCase` with the simple-fold lookup.
- The trigram-index code is untouched.

## Test plan

- **Conformance vectors** (`spec/conformance`): a new filter-vectors case with non-ASCII text — `İ`/`i`, `ẞ`/`ß`, `Σ`/`σ`
  (including a final `ς`), Kelvin `K`/`k`, a fullwidth `Ａ`/`a`, and an accented pair that must **not** match (`café`
  vs `cafe`) — each `icontains` query with the answer every runner must give.
- **Interop fixture** (`spec/fixtures`): a file with those rows, so JS and .NET (and every binding) return the same
  matching row ids.
- Unit tests in each library for the fold table itself against a handful of `CaseFolding.txt` entries.

## Outside scope

`contains` (case-sensitive) and `startsWith` are unchanged. The `nocase`/`natural` sort collation (6.7) is unchanged.
Accent-insensitive matching is not added.
