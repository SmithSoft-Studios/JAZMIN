# A C header on the Rust core

Status: **decided on 2026-12-20** (the decisions are at the end). Step 6 of [more-languages.md](more-languages.md),
issue #337. No change to the file format. **Reading is built:** [rust/jazmin-c](../../rust/jazmin-c/README.md), whose
[jazmin.h](../../rust/jazmin-c/include/jazmin.h) is the header now; the one below is the draft that was approved.

## What it is for

Nearly every language can call a C library. One small C interface on the Rust core lets Java, Go, C++ and Swift use the
core, as Python does today, without a copy of JAZMIN in each. Most people will never call it themselves: they install a
package for their language, and that package calls it.

The JavaScript, .NET and Python libraries do not change.

## How it works, in short

1. **Rows go through as an Arrow stream, in bytes.** The
   [Arrow IPC stream format](https://arrow.apache.org/docs/format/Columnar.html#ipc-streaming-format) is a schema, then
   batches of rows by column. Arrow's libraries for Java, Go, C++ and other languages read it. The core writes and
   reads this format already: the Python package uses it for `to_arrow()` and for writing pandas and Arrow tables.
2. **A piece at a time.** The caller asks for the next piece of the stream: first the schema, then one batch for each
   call. About one chunk of the table is in memory at a time, and a caller that has enough stops asking.
3. **Everything else goes through as JSON text:** the query, the options, and what a file says about itself (tables,
   columns, files, locks). Filters already are JSON (spec 9).
4. **So there are few functions:** 20 for reading. A new option is a new JSON member, not a new function, and old
   programs keep working.

## The header, as proposed (reading)

This draft compiles as C11 and as C++17. Names may still change in the pull request that builds it.

```c
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct jazmin_reader jazmin_reader; /* an open file */
typedef struct jazmin_stream jazmin_stream; /* the rows of a query, as an Arrow stream */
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

/* key, password, unlock_token and options may be NULL. options: {"now": ..., "accessState": ...}; no secrets. */
jazmin_status jazmin_open_path(const char *path, const char *key, const char *password, const char *unlock_token,
                               const char *options_json, jazmin_reader **out, jazmin_error **error);
jazmin_status jazmin_open_memory(const uint8_t *data, size_t len, const char *key, const char *password,
                                 const char *unlock_token, const char *options_json,
                                 jazmin_reader **out, jazmin_error **error);
void jazmin_reader_free(jazmin_reader *reader);

/* What the file says, as JSON. what: "file" (tables, columns, indexes, metadata, links), "files", "locks",
   "masked", "package" or "shapes". */
jazmin_status jazmin_describe(const jazmin_reader *reader, const char *what,
                              jazmin_buffer *out, jazmin_error **error);

/* table may be NULL for the first one.
   query: {"filter": {...}, "select": [...], "offset": 0, "limit": 10, "reverse": false}; NULL for every row. */
jazmin_status jazmin_query(const jazmin_reader *reader, const char *table, const char *query_json,
                           jazmin_stream **out, jazmin_error **error);

/* The next piece of the Arrow IPC stream: the schema, then a batch of rows for each call, then the mark that ends
   the stream. After that, len is 0. The pieces one after another are a whole stream. */
jazmin_status jazmin_stream_next(jazmin_stream *stream, jazmin_buffer *out, jazmin_error **error);
void jazmin_stream_free(jazmin_stream *stream);

jazmin_status jazmin_count(const jazmin_reader *reader, const char *table, const char *filter_json,
                           uint64_t *out, jazmin_error **error);

/* One row by its number, as a whole Arrow IPC stream of one row. */
jazmin_status jazmin_get_row(const jazmin_reader *reader, const char *table, uint64_t row,
                             jazmin_buffer *out, jazmin_error **error);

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

- **Who frees what:** what the library gives, the caller gives back with the matching function. Freeing NULL does
  nothing. A stream keeps what it needs of the file, so the reader may be freed first.
- **Errors:** every function that can fail returns its kind. With `error` not NULL, it also gives a message. Errors are
  not kept per thread, because Go moves work between threads.
- **Threads:** one reader may be used from several threads at once. One stream is for one thread at a time.
- **Text** is UTF-8 that ends with a zero byte, paths on Windows too.
- **A fault in the library** gives `JAZMIN_INTERNAL` and never runs on into the caller's code.
- **Secrets** (keys, passwords, unlock tokens) are parameters of their own, never members of the JSON options, and
  never part of an error message.
- **Types in Arrow** are those the Python package uses: a `decimal` is its text, as an Arrow decimal column can't hold
  every JAZMIN decimal; a `datetime` is a timestamp in milliseconds, UTC.

## Safety

The core has no `unsafe` code, and stays so (`#![forbid(unsafe_code)]`). A C interface can't do without it: pointers
come from outside. So it goes in a small crate of its own, `rust/jazmin-c`. That crate reads the text and bytes the
caller points to, hands out and takes back readers, streams and buffers, and calls the core. It decodes no file, builds
no Arrow data and has no cryptography.

A caller can still make mistakes that no library can catch, such as freeing a reader twice. The packages on top of it
exist so that their users can't.

## How it is proved

| Check | Where |
|---|---|
| The conformance suite's reading levels, through the built library itself | Linux, Windows and macOS |
| A C program and a C++ program that use every function, with warnings as errors | the same |
| The same programs with a memory checker: nothing leaked, nothing read after it was freed | Linux |
| The wrong arguments: NULL, text that isn't UTF-8, JSON that isn't valid, damaged files | all |
| An Arrow library other than our own reads the streams (pyarrow, which CI has already) | Linux |
| The header is the one the code gives (made by [cbindgen](https://github.com/mozilla/cbindgen), compared in CI) | Linux |
| Time and memory beside the Python package's Arrow export, several runs | in the pull request |

## Steps

Each is one pull request.

1. **Reading:** the header above. The core gets one small addition: its Arrow stream a piece at a time, where it now
   writes a whole stream.
2. **Writing:** new files from Arrow streams, `append`, `update`, change files, and making keys. The core reads Arrow
   streams already. Its functions are proposed in [c-header-writing.md](c-header-writing.md).
3. **Java**, as the plan says, with a short design of its own.

## Not in the first version

- **Arrow's C data interface** (columns handed over in memory, with no bytes between). It could be faster for very
  large results, by how much is not measured. It needs much more `unsafe` code, and in Java a second native library.
  It can be added later as one more function, without breaking anything, if measurements ask for it.
- **Files that are not on disk or in memory** (read over a network by the caller's own function).
- **Progress reports** for long checks.

## Decisions

Made on 2026-12-20. The owner asked for the recommendations to be reviewed, then adjusted or accepted. The review
changed the first, tightened the second and the fourth, and accepted the others.

1. **Rows as an Arrow IPC stream in bytes, a piece at a time.** The first proposal was Arrow's C data interface. The
   review changed it:
   - the core writes and reads IPC streams already, tested and released in the Python package, so this needs almost no
     new code and no new `unsafe` code;
   - Java's Arrow library reads an IPC stream with its plain Java part, but needs a native library of its own for the
     C data interface;
   - the conformance suite can then check the C library's rows with the core's own Arrow reader.

   What it costs: the batch is copied once into the bytes. This is not measured yet; the reading pull request measures
   it. Not chosen: rows as JSON text (every value becomes text and is read again), and a function per value (a call
   across the border for each value).
2. **Queries, options and descriptions as JSON text.** Accepted, with one change from the review: no secret is ever in
   the JSON. The unlock token became a parameter of its own.
3. **Reading first, then writing**, as for Python. Accepted.
4. **A crate of its own with the `unsafe` code, and cbindgen as a tool in CI only**, at a fixed version, not a
   dependency of the library. Accepted. With decision 1 the crate is as small as this note first said: the first
   proposal would have had it build Arrow structures in `unsafe` code, which the note did not say.
5. **Nothing published yet.** Accepted: until the first package uses it, the header may change, and people build it
   from this repository. It gets the version 0.1, and a promise to stay stable comes with 1.0. **Being given out now
   (2026-12-30):** the C++ layer ([cpp.md](cpp.md), step 1) is giving the C library out as a per-system archive — the
   header, the shared and static libraries, a CMake package and pkg-config, built by `.github/workflows/c-package.yml`.
   This is the first time the interface is published; "may still change until 1.0" holds. The first release is the
   owner's.
