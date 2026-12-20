# A C header on the Rust core

Status: **proposed, waiting for the owner's decisions** (at the end). Step 6 of
[more-languages.md](more-languages.md), issue #337. No change to the file format. No code is written yet.

## What it is for

Nearly every language can call a C library. One small C interface on the Rust core lets Java, Go, C++ and Swift use the
core, as Python does today, without a copy of JAZMIN in each. Most people will never call it themselves: they install a
package for their language, and that package calls it.

The JavaScript, .NET and Python libraries do not change.

## How it works, in short

1. **Rows go through as Arrow batches.** The [Arrow C interface](https://arrow.apache.org/docs/format/CDataInterface.html)
   is three small C structs that describe columns in memory. Arrow's libraries for Java, Go and C++ read them, and a
   program can also read them with no Arrow library at all.
2. **Everything else goes through as JSON text:** the query, the options, and what a file says about itself (tables,
   columns, files, locks). Filters already are JSON (spec 9).
3. **So there are few functions:** 18 for reading. A new option is a new JSON member, not a new function, and old
   programs keep working.

## The header, as proposed (reading)

This draft compiles as C11 and as C++17. Names may still change in the pull request that builds it.

```c
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* From the Arrow C stream interface; a program that uses Arrow has it already. */
struct ArrowArrayStream;

typedef struct jazmin_reader jazmin_reader; /* an open file */
typedef struct jazmin_error jazmin_error;   /* what went wrong */

/* The kinds of error, as the conformance suite names them. */
typedef int32_t jazmin_status;
#define JAZMIN_OK 0
#define JAZMIN_FORMAT 1          /* damaged, or not a JAZMIN file */
#define JAZMIN_KEY 2             /* no key, or the wrong one */
#define JAZMIN_UNLOCK_REQUIRED 3 /* an online key needs its unlock token */
#define JAZMIN_ACCESS_EXPIRED 4
#define JAZMIN_FILE_LOCKED 5
#define JAZMIN_VALIDATION 6      /* the request is wrong */
#define JAZMIN_UNSUPPORTED 7     /* this version does not do it yet */
#define JAZMIN_IO 8
#define JAZMIN_INTERNAL 99       /* a fault in the library itself */

/* Bytes the library gives. Text is UTF-8, with a zero byte after it that len does not count. */
typedef struct jazmin_buffer {
  uint8_t *data;
  size_t len;
} jazmin_buffer;
void jazmin_buffer_free(jazmin_buffer *buffer);

const char *jazmin_version(void);
uint32_t jazmin_abi_version(void);

const char *jazmin_error_message(const jazmin_error *error);
void jazmin_error_free(jazmin_error *error);

/* key, password and options may be NULL. options: {"unlockToken": "...", "now": ...} */
jazmin_status jazmin_open_path(const char *path, const char *key, const char *password,
                               const char *options_json, jazmin_reader **out, jazmin_error **error);
jazmin_status jazmin_open_memory(const uint8_t *data, size_t len, const char *key, const char *password,
                                 const char *options_json, jazmin_reader **out, jazmin_error **error);
void jazmin_reader_free(jazmin_reader *reader);

/* What the file says, as JSON. what: "file" (tables, columns, indexes, metadata, links), "files", "locks",
   "masked", "package" or "shapes". */
jazmin_status jazmin_describe(const jazmin_reader *reader, const char *what,
                              jazmin_buffer *out, jazmin_error **error);

/* table may be NULL for the first one.
   query: {"filter": {...}, "select": [...], "offset": 0, "limit": 10, "reverse": false}; NULL for every row. */
jazmin_status jazmin_query(const jazmin_reader *reader, const char *table, const char *query_json,
                           struct ArrowArrayStream *out, jazmin_error **error);
jazmin_status jazmin_count(const jazmin_reader *reader, const char *table, const char *filter_json,
                           uint64_t *out, jazmin_error **error);
jazmin_status jazmin_get_row(const jazmin_reader *reader, const char *table, uint64_t row,
                             struct ArrowArrayStream *out, jazmin_error **error);

/* An export shape (spec 10) as JSON or XML text. */
jazmin_status jazmin_export(const jazmin_reader *reader, const char *table, const char *shape_json,
                            const char *options_json, jazmin_buffer *out, jazmin_error **error);

/* end is the place after the last byte; UINT64_MAX for the end of the file. */
jazmin_status jazmin_read_file(const jazmin_reader *reader, const char *path, uint64_t start, uint64_t end,
                               jazmin_buffer *out, jazmin_error **error);

jazmin_status jazmin_unlock(const jazmin_reader *reader, const char *lock, const char *password,
                            const char *unlock_token, jazmin_error **error);

/* What was checked, as JSON. */
jazmin_status jazmin_verify(const jazmin_reader *reader, jazmin_buffer *out, jazmin_error **error);
jazmin_status jazmin_check_links(const jazmin_reader *reader, uint64_t limit, jazmin_buffer *out, jazmin_error **error);
jazmin_status jazmin_verify_publisher(const char *path, const char *options_json,
                                      jazmin_buffer *out, jazmin_error **error);

#ifdef __cplusplus
}
#endif
```

## The rules of the interface

- **Who frees what:** what the library gives, the caller gives back with the matching function. An Arrow stream has its
  own `release`. Freeing NULL does nothing. A stream keeps what it needs of the file, so the reader may be freed first.
- **Errors:** every function that can fail returns its kind. With `error` not NULL, it also gives a message. Errors are
  not kept per thread, because Go moves work between threads.
- **Threads:** one reader may be used from several threads at once. One stream is for one thread at a time.
- **Text** is UTF-8 that ends with a zero byte, paths on Windows too.
- **A fault in the library** gives `JAZMIN_INTERNAL` and never runs on into the caller's code.
- **Keys and passwords** are parameters of their own when a file is opened, never part of an error message.
- **Types in Arrow** are those the Python package uses: a `decimal` is its text, as an Arrow decimal column can't hold
  every JAZMIN decimal; a `datetime` is a timestamp in milliseconds, UTC.

## Safety

The core has no `unsafe` code, and stays so (`#![forbid(unsafe_code)]`). A C interface can't do without it: pointers
come from outside. So it goes in a small crate of its own, `rust/jazmin-c`, which only checks and converts arguments and
calls the core. It decodes no file and has no cryptography.

A caller can still make mistakes that no library can catch, such as freeing a reader twice. The packages on top of it
exist so that their users can't.

## How it is proved

| Check | Where |
|---|---|
| The conformance suite's reading levels, through the built library itself | Linux, Windows and macOS |
| A C program and a C++ program that use every function, with warnings as errors | the same |
| The same programs with a memory checker: nothing leaked, nothing read after it was freed | Linux |
| The wrong arguments: NULL, text that isn't UTF-8, JSON that isn't valid, damaged files | all |
| The header is the one the code gives (made by [cbindgen](https://github.com/mozilla/cbindgen), compared in CI) | Linux |
| Time and memory beside the Python package's Arrow export, several runs | in the pull request |

## Steps

Each is one pull request.

1. **Reading:** the header above. The core gets one addition: its Arrow batches as columns in memory, where it now gives
   them as a stream of messages.
2. **Writing:** new files from Arrow streams, `append`, `update`, change files, and making keys.
3. **Java**, as the plan says, with a short design of its own.

## Decisions for the owner

1. **Rows as Arrow batches?** Recommended. The other ways:
   - *Rows as JSON text:* the simplest to call. But every value becomes text and is read again, and each language
     must turn decimals, dates and large numbers back itself.
   - *A function per value* ("the integer in row 5, column 2"): no Arrow to learn. But it takes a call across the
     border for each value, and many more functions.
2. **Queries, options and descriptions as JSON text?** Recommended, as above. The other way is a C struct for each, which
   can't grow without breaking older programs.
3. **Reading first, then writing**, as for Python? Recommended.
4. **A crate of its own with the `unsafe` code**, and **cbindgen** as a tool in CI only, not a dependency of the library?
   Recommended.
5. **Nothing published yet?** Recommended: until the first package uses it, the header may change, and people build it
   from this repository. It gets the version 0.1, and a promise to stay stable comes with 1.0.
