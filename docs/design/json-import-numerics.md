# JSON import: one rule for numbers and nesting depth

Status: **Design, awaiting the owner's approval (2027-01-01).** Not built. Found by the pre-release cross-language
audit. Build it only after approval, with the conformance vectors below.

## The gaps today

When JSON is imported without a schema (spec 10.1), the libraries disagree on two things:

### 1. Which numbers are integers

Spec 10.1 says only "integers become `int` and other numbers `float`" — it never says what counts as an integer.

- **Rust and JavaScript** treat a number by its **value**: `10.0` and `1e3` are the integer `10`.
- **.NET** uses `TryGetInt64` on the token, which **fails on any decimal or exponent spelling**, so `10.0` and `1e3`
  become `float`.

So the same JSON array imports with a different column type depending on the library.

### 2. A number too big for `int`

- **Rust and JavaScript** reject a number whose integer value does not fit signed 64-bit.
- **.NET** reads it as a `double`, **silently losing precision** — a 19-digit identifier comes back as a different
  number, with no error.

This is the same hazard the CSV rules already close: 10.2 says a whole number that a 64-bit integer does not hold "is an
error with inference too: it is not rounded to a `float`." JSON import should say the same.

### 3. Nesting depth

There is **no import depth limit** in the spec. The libraries chose their own: **.NET caps at 64**, **Rust at 1000**,
**JavaScript is unbounded**. A deeply nested document therefore imports in one library, errors in another, and can
**exhaust the stack** in the unbounded one — a denial-of-service vector on untrusted input.

## The decision (owner, 2027-01-01): as recommended

1. **Integer by value.** A JSON number is imported as `int` when its mathematical value is an integer that a signed
   64-bit integer holds, whatever its spelling — `10`, `10.0` and `1e1` are all the integer `10`. This matches Rust and
   JavaScript; .NET changes.
2. **Too big is an error.** A JSON number whose value is an integer that a signed 64-bit integer does **not** hold is an
   error, not a rounded `float` — the same rule as CSV (10.2). .NET changes (no more silent precision loss).
3. **Every other number is a `float`** (a fractional value, or one of `NaN`/`±Infinity` where the producer wrote it),
   read to the nearest binary64 as today.
4. **One nesting-depth cap: 1000.** Readers MUST refuse an imported JSON document (and a `json`-column text) nested
   deeper than 1000 levels, a format error. .NET (64 → 1000) and JavaScript (unbounded → 1000) change; Rust already
   caps at 1000.

### One edge to confirm

Rule 1+2 classify a number by its **value**, so an integral value written in exponent form that overflows 64-bit — for
example `1e308` — is an *integer too big for `int`*, and so an **error**, not a `float`. That is already how Rust and
JavaScript behave (they parse the value, see an integer, see it does not fit, and refuse). It is fail-closed and avoids
a silent wrong number, but it does mean `{"x": 1e308}` cannot be imported as a float without a schema. If you would
rather such a value fall through to `float`, say so in review and I will classify only numbers written without a point
**or** exponent as integer candidates (which would then make `10.0`/`1e3` `float`, reversing decision 1 for those) — the
two cannot both hold, so this is the trade-off to pick.

## Compatibility

- **Import output only.** These rules decide the column *type* and validity of a *new* import; no existing file
  changes, and nothing is re-read differently.
- A file that used to import as `float` columns (from `10.0`) will now import as `int` — a better, lossless typing.
- A document that used to import in .NET with a precision-lost big number, or that imported in JavaScript at extreme
  depth, will now be a clean error instead of silent corruption or a crash. That is the intended hardening.
- The depth cap applies to `json`-column texts and the reader's own JSON texts (4) too, and is separate from the
  64-level limit on `nested-columns` list/object values (5.1), which is unchanged.

## Proposed spec text (10.1)

Replace the import sentence:

> When importing JSON without a schema: a number is an `int` when its value is an integer that a signed 64-bit integer
> holds, whatever its spelling (`10`, `10.0` and `1e1` are the integer 10); a number whose value is an integer that a
> signed 64-bit integer does not hold is an error, not a rounded `float` (as for CSV, 10.2); every other number becomes
> `float` (`int` mixed with `float` becomes `float`). Strings become `string` (datetime detection is optional);
> booleans become `bool`; objects and arrays become `json`; any other mix becomes `json`. A column is nullable if any
> row omits it or holds null.

And add a depth rule (10.1, near the UTF-8 paragraph):

> **Nesting depth.** A reader MUST refuse JSON nested more than 1000 levels deep (an array or object within an array or
> object counts one level), a format error. This bounds the work of parsing untrusted input. It applies to imported
> JSON and to the file's own JSON texts (4); it is separate from the 64-level limit on `nested-columns` values (5.1).

## How each library changes

- **.NET:** classify numbers by value (not `TryGetInt64` on the token); reject an out-of-range integer instead of
  reading a lossy `double`; raise the import depth cap to 1000.
- **JavaScript:** add the 1000-level import depth cap (it is unbounded today); confirm the number rules already match
  (they do) and pin them with tests.
- **Rust core (and C/Python/Java/Go/Swift/C++):** already matches the number rules and the 1000 cap; add conformance
  coverage.

## Test plan

- **Conformance vectors:** `10`, `10.0`, `1e1`, `-0`, `9223372036854775807` (max i64) → `int`; `9223372036854775808`
  and `1e308` → error; `1.5`, `1e-3` → `float`; a document at depth 1000 (ok) and 1001 (error). Every runner agrees.
- **Fixtures:** an imported file whose columns type as above, read by JS and .NET.
- Unit tests per library for the boundary integers and the depth cap off-by-one.

## Outside scope

The JSON *output* table (10.1) is unchanged (an `int` still writes its exact digits, even beyond 2^53). `decimal`
import by schema is unchanged. Duplicate-name rejection (4) is unchanged.
