# Cryptography for the Rust core: which library to trust

Status: **decided by the owner on 2026-12-14: aws-lc-rs** (choice B below), for the levels `encrypted` and `shared`.
This was decision 4 of [more-languages.md](more-languages.md), issue #337. The level `signed` is not decided here.
Facts below were checked on 2026-12-14; the sources are at the end.

The rule does not change: **no cryptography of our own.** The JavaScript library uses Node's `crypto` and the
browser's Web Crypto, the .NET library uses `System.Security.Cryptography`. Rust has no cryptography in its standard
library, so the core has to name a library, and that is a dependency the owner approves.

## What the core needs

| For | Algorithms (spec 7) |
|---|---|
| Level `encrypted`: a key or a password | AES-256-GCM (open; seal when writing), HKDF-SHA256, PBKDF2-HMAC-SHA256, SHA-256, a constant-time comparison |
| Level `shared`: access keys | The same, and ECDSA P-256 with SHA-256 (verify; sign and derive the owner's key when writing) |
| Writing | A secure random generator |
| Level `signed`: verified publishers (spec 6.9) | ECDSA P-256 and P-384, X.509 certificates, RFC 3161 time stamps. **Not decided here:** it needs its own note when that level is built |

## The choices

| | A. RustCrypto crates | B. aws-lc-rs | C. ring | D. The system's library | E. graviola |
|---|---|---|---|---|---|
| What it is | Pure Rust, one small crate per algorithm (`aes-gcm`, `hkdf`, `pbkdf2`, `sha2`, `p256`) | A Rust interface to AWS-LC, Amazon's C and assembly library (from BoringSSL and OpenSSL) | Rust, C and assembly, from BoringSSL | CNG on Windows, CommonCrypto on macOS, OpenSSL on Linux, through bindings | Rust with assembly from AWS's s2n-bignum |
| Maintained by | The RustCrypto volunteers | Amazon | One author; the rustls team has had access since 2025 | Each system's vendor, plus the binding crates' authors | One author (the author of rustls) |
| Newest release | `aes-gcm` 0.11.1 (2026-08-21), `sha2` 0.11.3 (2026-11-30), `p256` 0.14.0 (2026-07-03) | 1.20.0 (2026-12-12) | 0.17.14 (2025-03-11) | varies | 0.4.6 (2026-12-04) |
| Independent review | `aes-gcm`: one audit, NCC Group, 2020, no significant findings; the releases since were not audited again that I could find. `p256`: its own documentation says the curve arithmetic "has never been independently audited" | AWS-LC has FIPS 140-3 validated versions (the `fips` build; the default build is the same code base, newer and not itself the validated module) | Widely used; no audit of the current release that I found | The systems' own validations | None found; version 0.4 |
| Advisories on record (RustSec) | `aes-gcm` 1 (2023, fixed in 0.10.3), `sha2` 1 (2021, fixed), `ecdsa` 1 (2026-12-09, P-521 signing only, fixed in 0.17.1: not an algorithm we use) | `aws-lc-sys` 5 in 2026, all fixed, all in X.509, PKCS#7 and AES-CCM: none in what the first two levels use | 3 (2025): one panic, fixed; two "unmaintained" notices, since updated to "back to normal" | `openssl` crate: 18 | none |
| Crates it brings in (counted from a trial build) | 27 for `encrypted`; 49 with `p256` | 12, of which 9 are only used while building | not built | not built | not built |
| To build it | A Rust compiler only | A C compiler; on Windows also NASM, or the prebuilt objects the crate ships. No CMake, no bindgen for the default build | A C compiler | Three different back ends to write and test; Linux wheels cannot rely on the system's OpenSSL | A Rust compiler; x86-64 and arm64 only |
| Licence | MIT OR Apache-2.0 | ISC and Apache-2.0 (and the licences of AWS-LC's parts: MIT, BSD-3-Clause) | Apache-2.0 AND ISC | varies | Apache-2.0 OR ISC OR MIT-0 |

**C, D and E are not recommended.** C: one release in 21 months and an "unmaintained" notice in its recent history;
rustls itself now recommends aws-lc-rs. D: three implementations of the key code to keep the same, against the reason
for having one core. E: too young, and two processor families only.

## A trial of A and B

Two small programs, one per choice, built in a clean Linux container (`rust:1-slim`, Rust 1.100.1, x86-64) and run
three times each. Both derive the same key from the same password and salt.

| | A. RustCrypto | B. aws-lc-rs |
|---|---|---|
| Builds from nothing in | 8 s | 13 s |
| Size of the trial program | 0.7 MB | 3.2 MB |
| PBKDF2-HMAC-SHA256, 600,000 rounds (opening a password file) | 38 to 39 ms | 44 to 50 ms |
| AES-256-GCM, opening 64 MiB | 48 to 50 ms | 6 to 7 ms |
| HKDF-SHA256, 100,000 keys | 22 to 23 ms | 32 to 33 ms |
| ECDSA P-256, 1,000 verifications | 103 to 104 ms | 29 to 31 ms |

Opening sections is what a reader of an encrypted file does most: B is about seven times faster at it here. Deriving
keys is slightly faster with A. **Not tried:** Windows, macOS, arm64, and musl Linux, for either choice.

## Recommendation: B, aws-lc-rs, behind one small module

1. **Review.** It is the only choice whose code has been through a formal validation, and it has a company's
   security process behind it. A's elliptic-curve code carries its own warning that it was never audited, and the
   level `shared` depends on exactly that code.
2. **A short list.** Decision 5 allows the core a short, pinned dependency list. B is 12 crates from few publishers;
   A is 27 to 49 from more.
3. **Speed.** Seven times faster where an encrypted file spends its time.

What B costs, plainly:

- **C and assembly code in the process.** The core's own decoders stay free of `unsafe` code, but the cryptography
  is then not memory-safe Rust. (The same is true of Node and .NET today: both call C libraries.)
- **A C compiler to build from source**, and NASM or the shipped prebuilt objects on Windows. Users of the Python
  package are not affected: wheels are built in CI. Users of the Rust crate are.
- **A larger binary:** about 2.5 MB more in the trial.
- **No WebAssembly build** of the core with it. The browser has the JavaScript library, so none is planned.

**How it is built, whichever choice is made:**

- All cryptography goes through one internal module (`crypto.rs`): open and seal a section, derive a key from a key
  or a password, verify a signature. Nothing else in the core names the library, so it can be changed later without
  touching the readers.
- The versions are fixed by `Cargo.lock`, and CI checks the dependencies against the RustSec advisory database on
  every build.
- The second-reviewer rule for key code (`keys.js`, `Crypto.cs`) applies to `crypto.rs` as well.
- The conformance suite's level `encrypted` (23 cases) and the fixtures written by the two libraries are the proof
  that the core derives the same keys and opens the same files.
- **The first pull request that adds the dependency must build and pass on Linux and Windows in CI.** If B cannot be
  built on a platform we ship, that is reported before any more is built on it.

## For the owner

1. **A or B** for the levels `encrypted` and `shared`? Recommended: B. **Decided (owner, 2026-12-14): B, aws-lc-rs.**
2. If B: is a C compiler as a build requirement of the Rust crate acceptable? It comes with B; say so if it is not.
3. Agree that the level `signed` (X.509, time stamps) gets its own note before it is built? Still open.

## Sources

- crates.io, the registry's own data for each crate (versions, dates, licences), read on 2026-12-14.
- The RustSec advisory database: <https://github.com/rustsec/advisory-db> (`crates/aes-gcm`, `sha2`, `ecdsa`,
  `ring`, `aws-lc-sys`, `openssl`).
- NCC Group's public report on RustCrypto's AES-GCM (2020):
  <https://www.nccgroup.com/research/public-report-rustcrypto-aesgcm-and-chacha20pluspoly1305-implementation-review/>
- The `p256` crate's documentation (its security warning): <https://docs.rs/p256>
- aws-lc-rs: requirements and platforms <https://aws.github.io/aws-lc-rs/requirements/index.html>,
  <https://aws.github.io/aws-lc-rs/platform_support.html>; AWS on the FIPS 140-3 validation
  <https://aws.amazon.com/blogs/security/aws-lc-is-now-fips-140-3-certified>
- ring's status: <https://rustsec.org/advisories/RUSTSEC-2025-0007>; rustls's recommendation:
  <https://github.com/rustls/rustls>
