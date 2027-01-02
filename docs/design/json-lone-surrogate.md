# JSON lone surrogate: reject it

Status: **Design, awaiting the owner's approval (2027-01-01).** Not built. Found by the pre-release cross-language
audit. Build it only after approval, with the conformance vectors below.

## The gap today

A JSON string may contain a `\u` escape for a UTF-16 surrogate code point (U+D800–U+DFFF). These are meaningful only in
pairs (a high surrogate `\uD800`–`\uDBFF` followed by a low surrogate `\uDC00`–`\uDFFF`); a **lone** surrogate — a high
one not followed by a low one, or a low one on its own — denotes no character. [RFC8259] allows the escapes
syntactically but does not say what a lone one means, so the libraries chose differently on import:

- **JavaScript** keeps the lone surrogate as U+D800… (JavaScript strings are UTF-16 and allow unpaired surrogates).
- **Rust** replaces it with U+FFFD (the replacement character).
- **.NET** rejects it.

So importing `{"s": "\uD800"}` yields a different string in each library — or an error in one — and a value stored by
one can be a string no other implementation can reproduce. A lone surrogate also does not survive a round-trip to valid
UTF-8: it is exactly the kind of silently-wrong data the format tries not to create.

This is the escape case. Raw bytes that are not valid UTF-8 are already covered (10.1/10.2): a reader MUST refuse them
and MUST NOT read them as U+FFFD. The lone surrogate reaches us through a valid-UTF-8 `\u` escape, which that rule does
not reach.

## The decision (owner, 2027-01-01): reject

On import, a JSON string escape that denotes an **unpaired surrogate** is an **error** — a high surrogate not
immediately followed by the escape of a low surrogate, or a low surrogate that does not follow a high one. Not kept
(JavaScript), not replaced with U+FFFD (Rust): refused, so malformed input never becomes a different, valid-looking
string.

This matches the existing principle of 10.1/10.2 — "MUST NOT read such bytes as U+FFFD, nor as any other character" —
now extended from raw bytes to the surrogate escape. JavaScript and Rust change; .NET already rejects.

## Compatibility

- **Import input only.** No stored file changes; a file already holding whatever each library wrote is read as before.
  Only the *import* of a document that contains a lone-surrogate escape changes — from three different outcomes to one
  clean error.
- A valid surrogate **pair** (`\uD83D\uDE00` → U+1F600 😀) is unaffected and still imports correctly.
- Escapes for ordinary characters (`\u0041`, `\u00e9`) are unaffected.

## Proposed spec text (10.1)

Add after the UTF-8 paragraph:

> **Surrogate escapes.** Within a JSON string, a `\u` escape for a surrogate code point (U+D800–U+DFFF) is valid only as
> a high surrogate (U+D800–U+DBFF) immediately followed by the escape of a low surrogate (U+DC00–U+DFFF), together one
> character. A reader MUST refuse an unpaired surrogate — a high surrogate not so followed, or a low surrogate not so
> preceded — as a format error. It MUST NOT keep it as an unpaired code unit nor read it as U+FFFD or any other
> character, for the reason raw non-UTF-8 bytes are refused above: a lone surrogate denotes no character, and silently
> keeping or replacing it would store other text than the input holds.

## How each library changes

- **JavaScript:** after decoding `\u` escapes, refuse an unpaired surrogate (instead of keeping it); the browser reader
  too.
- **Rust core (and C/Python/Java/Go/Swift/C++):** refuse an unpaired surrogate (instead of substituting U+FFFD) in the
  JSON import path.
- **.NET:** already rejects; pin the behaviour and the error type with a test.

## Test plan

- **Conformance vectors:** `"\uD800"` (lone high), `"\uDC00"` (lone low), `"\uD800x"` (high not followed by low),
  `"\uDBFF\uDBFF"` (two highs) → each a format error on import; `"\uD83D\uDE00"` → U+1F600, and `"\u0041"` → `A` → both
  accepted. Every runner agrees.
- **Fixtures:** an import document with a valid surrogate pair that JS and .NET both read to the same string; a
  lone-surrogate document that every library refuses.
- Unit tests per library for each unpaired case and the valid pair.

## Outside scope

Valid surrogate pairs, BMP escapes, and the raw-bytes UTF-8 rule (10.1/10.2) are unchanged. Lone surrogates in a
`json`-column value follow the same import path and so the same rule; the format never stores an unpaired surrogate.
