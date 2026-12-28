# A reader cache in the core: `JazminReaderCache`, for Python, C and Java

Status: **proposed, awaiting the owner's approval.** The last slice of reader-lifecycle parity (J-11, roadmap item 3,
[TASKS.md](../TASKS.md) item 3). The primitive it builds on — `changed()` / `refresh()` — is done and merged in the
Rust core, Python, C and Java (PRs #608–#611). **Nothing here changes the file format**, the on-disk bytes, the
cryptography of a file, or the JavaScript and .NET libraries. It adds one in-memory, per-process convenience component
to the Rust core and surfaces it through Python, C and Java. No figure appears below until it is built and measured;
each step says what it must measure.

## Why

A server that keeps each customer's data in a file of its own — one file per tenant, each under its own key — would
otherwise open the file on every request. JavaScript and .NET already avoid that with `JazminReaderCache`: it keeps
readers open, hands a **lease** to each request, follows each file to its new versions with `changed()`/`refresh()`,
and bounds how many it holds. The J-11 measurement on 1,000 tenant files of 500 rows was Node 1.01 → 0.46 ms per
request (73 KB per cached reader) and .NET 1.07 → 0.83 ms (55 KB). Python, C and Java have `changed()`/`refresh()` now
but no cache, so a Python or Java server must hand-roll the subtle part — leases, eviction, expiry, and the fail-closed
rules — itself. This note is about giving them the same cache.

## The decision: one implementation, in the core

The cache lives **once in the Rust core** (`rust/jazmin/src/reader_cache.rs`), and C, Python and Java use it through
the C ABI. JavaScript and .NET keep their native caches as the reference. The alternative — a separate cache in each
binding — was rejected: the C library is a thin shell over the core, so a "C cache" is core Rust code anyway, and
Python and Java would then each carry their own copy of the lease/eviction/expiry/thread-safety logic, three parallel
implementations of the one genuinely subtle piece, against the parity-first principle of the rest of the roadmap.

This is the part asked of the owner, because it is the one new decision and it touches secrets (below). Everything else
— leases, the LRU bound, expiry checked on open, and the per-language surface — is a mechanical port of the JS/.NET
design that the owner has already approved and shipped.

## Keying, and how secrets are held

The cache must hand a request the reader it opened under **the same key** — never another tenant's reader — without
keeping raw keys or passwords as map keys. JavaScript and .NET key each entry by the file's path together with an
**HMAC-SHA256** of the opening key, password, unlock token, table and priority, under a 32-byte random secret made once
for the cache. The core already has exactly this primitive, centralised in `src/crypto.rs`:

- `crypto::random_bytes::<32>()` makes the per-cache secret once, wrapped in `Secret` (which zeroizes on drop); it is
  never exposed and is dropped with the cache.
- `crypto::hmac_sha256(&secret, message)` computes the tag over a length-prefixed encoding of
  `[key, password, unlock token, table, priority]`. The key is first parsed and re-exported to its canonical form (so
  two spellings of one key match), exactly as JavaScript does.
- The bytes assembled for that message are zeroized immediately after the tag is computed. The stored map key is only
  the path and the 32-byte tag — opaque, and not reversible to the secret.

**No new secret surface.** Since the `changed()`/`refresh()` slice (PR #608), a core `Reader` already retains the
`OpenOptions` it was opened with — key, password and unlock token included — because `refresh()` re-opens from them.
A cached reader therefore already holds its opening secrets for as long as it is cached; the cache's own addition is
only the per-cache MAC secret and the opaque tags. The cache clones no `Secret` and derives no file key: it reuses the
reader's own `refresh()`, so the deferred password-key question (H-116) is untouched here.

**For the owner to confirm:** (a) HMAC-SHA256 under a per-cache random secret, reusing `crypto::hmac_sha256`, as the
entry key — matching JS/.NET; (b) that a cached reader holding its `OpenOptions` (already true after #608) is the
accepted secret lifetime, and the cache adds only the per-cache MAC secret; (c) that the assembled MAC message is
zeroized after use. If the owner would rather the cache not rely on the reader retaining its options, the alternative
is for the cache to hold the opening options itself and open a fresh reader each time a lease is taken — more secret
handling, not less, so the recommendation is (a)–(c).

## Fail-closed, and leases

These mirror the JS/.NET contract and are not in question, but the note records them because they are the rules a
server depends on:

- **Never a stale version.** On every `open()` the cache asks an **idle** cached reader `changed()`; if it changed, the
  reader is refreshed (or dropped and re-opened) before a lease is handed out. A reader **in use** (an outstanding
  lease) is never refreshed or closed under its holder — a stream or a request under way is never disturbed.
- **An expired or revoked key is refused, not served.** If a cached reader's key has expired (spec 7.7) by the time of
  a later `open()`, the entry is dropped and the open is refused **exactly as `open()` refuses it** (`Error::Key` /
  `JazminKeyException` / `JAZMIN_KEY`), never a reader from the cache. A key that cannot open the file at all is refused
  as `open()` refuses it and nothing is cached. This is the fail-closed rule.
- **A reader that opened a lock is never shared.** A reader on which `unlock()` was called is kept for its current
  holder only and never handed to another request (its unlocked state outlives the one request, which must not leak to
  a request that holds no token).

## Bound, expiry, thread-safety

- **LRU bound.** The cache holds at most `max` readers (default 100, as .NET). Beyond that, the least-recently-leased
  **idle** reader is closed first; a reader in use is never counted out.
- **Expiry on open.** A key that expires is checked against the clock on each `open()` (not on a timer), so no
  background thread is needed and a file is never read under an expired key.
- **Thread-safe.** Several threads share one cache. The Rust core guards its table with a `Mutex`; a lease is an
  `Arc`-counted hold on a reader so the reader stays open for the whole request even if the cache evicts or refreshes
  its slot meanwhile. `clear()` closes every idle reader and forgets it; `close()` closes the cache (idle readers now,
  in-use readers when their leases drop).

## The per-language surface

- **Rust core:** `JazminReaderCache::new(max)`, `.open(path, &OpenOptions) -> Result<Lease>`, `.clear()`, `.close()`;
  `Lease` derefs to `&Reader` and returns the reader to the cache when dropped. The reference implementation.
- **C:** `jazmin_reader_cache_new`, `jazmin_reader_cache_open` (gives a lease handle), `jazmin_reader_lease_reader`
  (borrows the `jazmin_reader *` for the existing read functions), `jazmin_reader_lease_free` (returns it),
  `jazmin_reader_cache_clear`, `jazmin_reader_cache_free`. The header is regenerated with cbindgen; the ABI version is
  raised only if an existing function changes (these are additive, so it stays 1).
- **Python:** `jazmin.ReaderCache(max=100)`; `with cache.open(path, key=...) as reader:` — the lease is a context
  manager that returns a `Reader`; `cache.clear()`, `cache.close()`.
- **Java:** `JazminReaderCache` with `JazminReaderLease` (`AutoCloseable`, `reader()` gives the `JazminReader`),
  `clear()`, `close()` — matching the C# names the owner already approved.

## Tests and what it measures

Mirror `js/test/reader-cache` and the .NET `JazminReaderCache` tests, in the core and in each binding: reuse of a
cached reader, change detection on open, leases kept across a refresh, the LRU bound, per-key entries (two keys to one
path are two entries), expiry, a failed refresh, a reader that opened a lock not shared, `clear()` / `close()`, and
(where the language has threads) many threads at once. **Memory first, then speed, measured on this machine**: the
same 1,000-tenant-files shape as J-11, reporting per-request time cached vs. uncached and bytes per cached reader for
Python, C and Java, against the JS/.NET figures above — no number is stated until it is measured.

## Not a format change

The cache reads files through the existing reader; it writes nothing, changes no on-disk byte, and adds no file
member or flag. Every file written so far stays readable, unchanged. It is an in-memory, per-process component only.
The only cryptographic primitive it uses, `crypto::hmac_sha256`, is already in the core and already centralised in
`src/crypto.rs`; it introduces no new dependency and no new file cryptography.
