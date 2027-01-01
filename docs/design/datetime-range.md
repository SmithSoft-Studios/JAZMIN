# Datetime range: years 1 to 9999

Status: **Design, awaiting the owner's approval (2027-01-01).** Not built. Found by the pre-release cross-language
audit. The owner chose a **clean break** (2027-01-01): restrict the format and reject out-of-range values on read as
well as write. Build it only after approval, with the fixtures and conformance vectors below.

## The gap today

A `datetime` is stored as an instant since 1970 in the column's unit (milliseconds in 1.0), as a zigzag varint (spec
5.1). The binary format therefore holds any instant a signed 64-bit count of milliseconds can express — about
±271,821 years. Rust and JavaScript expose that full range (JavaScript's `Date` tops out at ±8.64 × 10¹⁵ ms, which is
the same bound). The CSV rules already note that a datetime "before the year 0000 or after 9999 … is not read from
CSV" (10.2), but the binary value can still carry it.

**.NET cannot.** Its public datetime type is `System.DateTime`, whose range is `0001-01-01` to `9999-12-31`. A file
written by Rust or JavaScript with a datetime outside that range cannot be represented or read by the .NET library at
all. So the "same file opens everywhere" promise does not hold for out-of-range datetimes.

## The decision (owner, 2027-01-01): a clean break

Restrict the `datetime` type to the instants of the proleptic Gregorian years **1 to 9999**, inclusive, and **reject a
value outside that range on read and on write** — not clamp, not keep reading old out-of-range values. The owner chose
the clean break over a softer "read old values, forbid new ones" option.

Concretely, in the millisecond unit of format 1.0:

- lowest allowed: `0001-01-01T00:00:00.000Z` = **−62135596800000** ms;
- highest allowed: `9999-12-31T23:59:59.999Z` = **253402300799999** ms.

(For a later unit — say microseconds — the same two instants bound the range in that unit.)

A writer MUST refuse a `datetime` outside this range. A reader MUST refuse a file whose `datetime` value, once decoded,
falls outside it — a format error, in the same spirit as the other decode checks.

## Compatibility — this is the one with read impact

This **narrows** what the format holds, so it is the single decision of the four that can make an existing file
unreadable: a file that already stored a `datetime` outside years 1–9999 (which only Rust or JavaScript could have
written) would be refused by every library afterwards, including the ones that wrote it.

Before building, confirm:

1. **No published fixture** in `spec/fixtures` carries an out-of-range datetime (they should all be ordinary dates).
2. Whether any real file is known to. The audit saw none; out-of-range datetimes are a theoretical capability, not
   something the writers produce from ordinary input.

Because it is a genuine tightening of stored values, the spec note should be explicit that this bound is part of the
`datetime` type from this version on, and the CHANGELOG/compat section of the implementation PR must call out the
clean break plainly. No reader feature is added: an old reader (1.0–1.x) still opens such a value; the new rule is that
new readers refuse it, matching .NET.

## Proposed spec text

**5.1, the Notes block** (extend the "Datetimes are UTC" note):

> **Datetimes** are UTC; implementations MUST convert local times to UTC before encoding. A `datetime` represents an
> instant in the proleptic Gregorian years 1 to 9999 inclusive — from `0001-01-01T00:00:00.000Z` to
> `9999-12-31T23:59:59.999Z`. In the millisecond unit of format 1.0 that is −62135596800000 to 253402300799999. A
> writer MUST refuse a value outside this range, and a reader MUST refuse a file whose decoded `datetime` falls outside
> it (a format error).

**10.2 (CSV)** — replace the sentence about six-digit years, which described values the format no longer holds:

> The year has four digits (0001 to 9999); the format does not hold a datetime outside that range (5.1).

## How each library changes

- **Rust core:** bound the `datetime` value on encode (writer) and on decode (reader) to the two constants above; a
  format error on read, a validation error on write. Covers C, Python, Java, Go, Swift, C++ through the C ABI.
- **JavaScript:** the same two checks on write and on read; the browser reader too.
- **.NET:** already cannot exceed the range; add the explicit write-side validation error (instead of a lower-level
  overflow) so the message matches, and the read-side check for a foreign file.

## Test plan

- **Conformance vectors:** the two boundary instants (min and max) round-trip; one millisecond below the min and one
  above the max are each refused, on write and on read, by every runner.
- **Fixtures:** a small `spec/fixtures` file at the boundaries that JS and .NET both read; and a hand-built
  out-of-range file that every library refuses with a format error (to prove the read-side check).
- Unit tests in each library for the two constants and the off-by-one rejections.

## Outside scope

The storage encoding (zigzag varint, 5.1) and the unit mechanism are unchanged. Only the representable value range is
pinned.
