# A password is UTF-8 bytes, with no normalization (#574)

Status: **design, awaiting the owner's approval (issue #574).** Not yet in the spec. This note proposes one clarifying
sentence for section 7.2, inherited by the lock passwords of 6.8.1. The proposed spec text is in
[Appendix A](#appendix-a-proposed-spec-text-draft-not-normative), **not** in `docs/rfc/draft-jazmin-format-03.md`, so
that merging this note changes nothing normative. It moves into the spec only after approval.

It changes nothing about what any library writes or reads: all six reference implementations already behave this way,
and the conformance case `encrypted/password` group's `password-of-several-scripts` already proves it. The clarification
only writes down a rule the spec leaves unstated today, so that a seventh implementation (C++, Swift, Go — the next
roadmap phase) cannot read it a different way.

## The idea in plain words

When a file is encrypted with a password, the master key is derived from the password's bytes:
`master = PBKDF2-HMAC-SHA256(UTF-8(password), salt, kdf_iterations, 32)` (spec 7.2). The spec writes `UTF-8(password)`
but never says **which** bytes that is when two passwords look the same on screen but differ underneath.

Unicode lets the same text be spelled with different code points. The classic example is an accented letter: "é" can be
one code point (U+00E9, precomposed) or two (U+0065 "e" + U+0301 combining acute accent, decomposed). They render
identically. Some systems silently *normalize* text to one canonical spelling (NFC or NFD) before using it; others pass
the exact code points through.

JAZMIN must pick one rule and state it, because the rule decides whether a file written with one spelling opens with the
other. **The rule, which every reference implementation already follows, is: no normalization.** The password is the
exact sequence of code points the caller supplied, encoded as UTF-8, byte for byte. Two passwords that differ in code
points are different passwords, even when they look the same.

## Why this rule (and not normalization)

- **It is what every implementation already does.** JavaScript, .NET, the Rust core, Python, C and Java all hand the
  password's own bytes to PBKDF2 without a normalization step. The conformance suite pins this down:
  `password-of-several-scripts` writes with a precomposed password and proves that opening with the decomposed spelling
  of the same text fails with a `key` error (a different derived key). Adopting normalization now would break every
  file already written, so the only compatible choice is to state the behaviour that exists.
- **It is simple and portable.** "The bytes you gave, as UTF-8" needs no Unicode normalization library, and gives the
  same answer on every platform. Normalization tables differ by Unicode version and by library; pinning to "no
  normalization" removes a whole class of cross-platform and cross-version disagreement — exactly the kind of gap the
  parity-first roadmap exists to avoid before C++, Swift and Go bind the C interface.
- **The cost is the caller's to manage, and it is small.** The caller is responsible for supplying the password
  consistently (most input methods already produce a stable spelling). This matches how password hashing is handled in
  most file and archive formats, which also hash the supplied bytes.

Security note: this is not a confidentiality trade-off. The derived key's strength is unchanged; the rule only fixes
*which* password string maps to *which* key. It lives in the public spec because the format is public and the test
keys in `spec/fixtures` are published on purpose.

## The same rule for lock passwords (6.8.1)

A locked stored-file directory derives its lock key the same way:
`L = PBKDF2-HMAC-SHA256(UTF-8(password), salt, iterations, 32)` for the `password` and `both` kinds (spec 6.8.1), and
6.8.1 already defers to 7.2 ("with the limits of 7.2 on `iterations`"). The clarification therefore belongs in 7.2, and
6.8.1 gains a short pointer so it reads `UTF-8(password)` the same way. No separate rule is needed.

## Compatibility

None at risk. No member, flag or algorithm changes. No reader or writer changes behaviour. Every file written by any
published release opens exactly as before, because the rule is the one those releases already follow. There is nothing to build after approval beyond moving the sentence from this note's appendix into
section 7.2 of the spec (and the pointer into 6.8.1).

## Appendix A: proposed spec text (draft, not normative)

Draft only. It is not part of `docs/rfc/draft-jazmin-format-03.md` until the owner approves this note; then it moves
into the spec and this appendix is removed.

**7.2, appended to the password paragraph** (after "`kdf_iterations` is recorded in the preamble."):

> `UTF-8(password)` is the password's Unicode code points encoded as UTF-8, with no normalization: implementations MUST
> use the exact code points the caller supplied and MUST NOT apply any normalization form (such as NFC or NFD) before
> encoding. Two passwords that differ in code points are distinct, even when they render alike; a file written with one
> spelling does not open with another.

**6.8.1, appended to the `password` bullet of "The lock key `L`"** (after "with the limits of 7.2 on `iterations`"):

> and `UTF-8(password)` as defined in 7.2 (the supplied code points as UTF-8, no normalization).
