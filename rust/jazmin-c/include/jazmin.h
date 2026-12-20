/*
 * JAZMIN for C: reads JAZMIN files, a compact, indexed, optionally encrypted file format for tables of data.
 * https://jazmin.smithsoft.co.za/    MIT license
 *
 * Made from rust/jazmin-c/src/lib.rs by cbindgen: change that file, not this one.
 *
 * - Every function that can fail gives its kind of error, or JAZMIN_OK. When "error" is not NULL it also gives the
 *   message: free it with jazmin_error_free.
 * - What the library gives, the caller gives back with the matching _free function. Freeing NULL does nothing.
 * - Text is UTF-8 that ends with a zero byte, paths on Windows too.
 * - One reader may be used from several threads at once; one stream by one thread at a time. Nothing may use a reader
 *   or a stream while it is freed, or after.
 */

#ifndef JAZMIN_H
#define JAZMIN_H

#include <stddef.h>
#include <stdint.h>

/*
 The version of this interface. It is raised when a program made for the one before would no longer work.
 */
#define JAZMIN_ABI_VERSION 1

/*
 What went wrong.
 */
typedef struct jazmin_error jazmin_error;

/*
 An open file.
 */
typedef struct jazmin_reader jazmin_reader;

/*
 The rows of a query, as an Arrow IPC stream.
 */
typedef struct jazmin_stream jazmin_stream;

/*
 Bytes the library gives. Text is UTF-8. A zero byte follows the bytes, which len does not count.
 */
typedef struct jazmin_buffer {
  const uint8_t *data;
  size_t len;
  /*
   For the library: what jazmin_buffer_free frees.
   */
  void *owner;
} jazmin_buffer;

/*
 What a function gives: JAZMIN_OK, or the kind of error.
 */
typedef int32_t jazmin_status;

/*
 All went well.
 */
#define JAZMIN_OK 0

/*
 The file is damaged, or is not a JAZMIN file.
 */
#define JAZMIN_FORMAT 1

/*
 No key, the wrong key, or a row the key cannot see.
 */
#define JAZMIN_KEY 2

/*
 The key is an online key, and needs an unlock token.
 */
#define JAZMIN_UNLOCK_REQUIRED 3

/*
 The key has expired.
 */
#define JAZMIN_ACCESS_EXPIRED 4

/*
 The stored file is behind a lock that is not open: see jazmin_unlock.
 */
#define JAZMIN_FILE_LOCKED 5

/*
 The request is wrong: an unknown column or table, a bad filter, text that is not UTF-8, a NULL where none may be.
 */
#define JAZMIN_VALIDATION 6

/*
 The file has something this version does not read yet.
 */
#define JAZMIN_UNSUPPORTED 7

/*
 The file could not be read from where it is stored.
 */
#define JAZMIN_IO 8

/*
 A fault in the library itself.
 */
#define JAZMIN_INTERNAL 99

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/*
 The library's version, such as "0.1.0". Not to be freed.
 */
const char *jazmin_version(void);

/*
 The JAZMIN_ABI_VERSION of the library that runs, which may not be the one the program was compiled with.
 */
uint32_t jazmin_abi_version(void);

/*
 The message of an error, for people to read. It lives as long as the error. NULL gives an empty text.
 */
const char *jazmin_error_message(const struct jazmin_error *error);

/*
 Frees an error.
 */
void jazmin_error_free(struct jazmin_error *error);

/*
 Frees a buffer's bytes and empties it. The struct itself is the caller's. Freeing it again does nothing.
 */
void jazmin_buffer_free(struct jazmin_buffer *buffer);

/*
 Opens a file. key, password, unlock_token and options_json may each be NULL: give what the file was written with.
 The key is the file's key ("jzk1-...") or an access key ("jza1-...").

 options_json: {"now": 1766232000000, "accessState": "folder"}, each optional. now is the time a key that expires is
 checked against, in milliseconds since 1970 (the clock, without it). accessState is the folder for the record of a
 key's last use (one of the user's own, without it), or false to keep none. Never put a key or a password in it.

 Rows that are added to the file later are seen by opening it again.
 */
jazmin_status jazmin_open_path(const char *path,
                               const char *key,
                               const char *password,
                               const char *unlock_token,
                               const char *options_json,
                               struct jazmin_reader **out,
                               struct jazmin_error **error);

/*
 Opens a file from its bytes, which are copied. See jazmin_open_path for the rest.
 */
jazmin_status jazmin_open_memory(const uint8_t *data,
                                 size_t len,
                                 const char *key,
                                 const char *password,
                                 const char *unlock_token,
                                 const char *options_json,
                                 struct jazmin_reader **out,
                                 struct jazmin_error **error);

/*
 Closes a file. Streams of its rows still work, and are freed on their own.
 */
void jazmin_reader_free(struct jazmin_reader *reader);

/*
 What the file says, as JSON text. what is one of:

 "file": {"tables": [{"name", "columns", "rowCount", "sortedBy", "sort", "indexes"}], "metadata", "links",
 "encrypted", "readerFeatures", "writerFeatures", "created", "modified"}, with what this key can see. A file's only
 table may have no name: its name is then "".

 "files": the stored files, [{"path", "type", "size", "sha256", "lock", "actions"}].

 "locks": [{"id", "kind", "unlocked", "keyService"}].

 "masked": the masked columns, [{"table", "column", "type", "group", "lock", "shown", "unmasked", "at"}].

 "package": the settings for viewers, an object, or null.

 "shapes": the saved export shapes, [{"name", "description", "default", "table", "shape"}].

 A member that has nothing to say is left out. Programs must allow members they do not know.
 */
jazmin_status jazmin_describe(const struct jazmin_reader *reader,
                              const char *what,
                              struct jazmin_buffer *out,
                              struct jazmin_error **error);

/*
 The rows a query selects, as an Arrow IPC stream: read it with jazmin_stream_next. table may be NULL for the first.

 query_json: {"filter": {"country": "ZA"}, "select": ["id", "name"], "offset": 0, "limit": 10, "reverse": false},
 each optional; NULL for every row and column. The filter is JAZMIN's filter language, as in every other library.
 reverse gives the last row first, and then offset and limit count from the end.
 */
jazmin_status jazmin_query(const struct jazmin_reader *reader,
                           const char *table,
                           const char *query_json,
                           struct jazmin_stream **out,
                           struct jazmin_error **error);

/*
 The next piece of the stream: first the schema, then a batch of rows each time, then the mark that ends the stream.
 After that mark len is 0. The pieces one after another are a whole Arrow IPC stream, which Arrow's libraries read.
 Free each piece.

 int is a 64-bit integer, float a double, datetime a timestamp in milliseconds (UTC), list a list and object a
 struct. A decimal is its text ("12.50"), and a json value its JSON text.

 A stream that gave an error gives only errors after it: it is not whole.
 */
jazmin_status jazmin_stream_next(struct jazmin_stream *stream, struct jazmin_buffer *out, struct jazmin_error **error);

/*
 Frees a stream, at its end or before.
 */
void jazmin_stream_free(struct jazmin_stream *stream);

/*
 How many rows a filter selects; every row with NULL. table may be NULL for the first.
 */
jazmin_status jazmin_count(const struct jazmin_reader *reader,
                           const char *table,
                           const char *filter_json,
                           uint64_t *out,
                           struct jazmin_error **error);

/*
 One row by its number, from 0, as a whole Arrow IPC stream of one row. table may be NULL for the first.
 */
jazmin_status jazmin_get_row(const struct jazmin_reader *reader,
                             const char *table,
                             uint64_t row,
                             struct jazmin_buffer *out,
                             struct jazmin_error **error);

/*
 Runs an export shape over a table's rows, and gives its JSON or XML as text. table may be NULL for the first.
 shape_json is the shape, an object; or the name of a saved shape as a JSON string ("\"invoice\""), which reads the
 table it was saved for: table is then NULL.

 options_json: {"filter": {...}, "format": "json" or "xml", "pretty": false, "root": "export"}, each optional, or
 NULL. pretty is for JSON; root is the name of the outermost XML element.
 */
jazmin_status jazmin_export(const struct jazmin_reader *reader,
                            const char *table,
                            const char *shape_json,
                            const char *options_json,
                            struct jazmin_buffer *out,
                            struct jazmin_error **error);

/*
 The bytes of a stored file from start up to, not including, end; UINT64_MAX is its end. A whole file (start 0, end
 UINT64_MAX) is checked against its SHA-256. A path this key does not see is JAZMIN_VALIDATION.
 */
jazmin_status jazmin_read_file(const struct jazmin_reader *reader,
                               const char *path,
                               uint64_t start,
                               uint64_t end,
                               struct jazmin_buffer *out,
                               struct jazmin_error **error);

/*
 Opens a lock, for as long as the reader is open: with a password, an unlock token ("jzf1-..."), or both, as its kind
 in jazmin_describe's "locks" asks. The stored files behind it can then be read, and its masked columns are columns
 of their tables. Streams that were open keep the columns they started with.
 */
jazmin_status jazmin_unlock(const struct jazmin_reader *reader,
                            const char *lock,
                            const char *password,
                            const char *unlock_token,
                            struct jazmin_error **error);

/*
 Reads and checks every part of the file: JAZMIN_FORMAT when any of it was changed or damaged. Gives JSON text:
 {"checkedBy": "checksum", "encryption" or "signature", "sections", "bytes", "unusedBytes", "publisherBytes"}.
 */
jazmin_status jazmin_verify(const struct jazmin_reader *reader, struct jazmin_buffer *out, struct jazmin_error **error);

/*
 Checks the links between the file's tables against the rows this key sees. Gives JSON text: [{"name", "from", "to",
 "rows", "empty", "missing", "examples", "duplicateTargets", "duplicateExamples", "method"}], with at most limit
 examples of each kind.
 */
jazmin_status jazmin_check_links(const struct jazmin_reader *reader,
                                 uint64_t limit,
                                 struct jazmin_buffer *out,
                                 struct jazmin_error **error);

/*
 Checks who published a file. An unsigned file, a bad signature and a damaged file are answers, not errors. key and
 password may be NULL: they are only used to read the signed facts of an encrypted file.

 options_json: {"revocationList": "...", "statusAnswer": {"answer": "...", "nonce": "..."}}, each optional, or NULL.

 Gives JSON text: {"status": "certified", "withdrawn", "superseded", "signed", "none", "invalid", "changed" or
 "not-verified", "reason", "publisher", "code", "documentKind", "credential", "signedAt", "timestamp", "cosigners",
 "facts", "factsNeedKey", "statusAnswer", "checkedAt"}. Who signed is given for a certified result only.
 */
jazmin_status jazmin_verify_publisher(const char *path,
                                      const char *key,
                                      const char *password,
                                      const char *options_json,
                                      struct jazmin_buffer *out,
                                      struct jazmin_error **error);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* JAZMIN_H */
