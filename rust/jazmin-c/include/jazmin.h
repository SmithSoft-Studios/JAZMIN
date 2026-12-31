/*
 * JAZMIN for C: reads and writes JAZMIN files, a compact, indexed, optionally encrypted file format for tables of data.
 * https://jazmin.smithsoft.co.za/    MIT license
 *
 * Made from rust/jazmin-c/src/lib.rs by cbindgen: change that file, not this one.
 *
 * - Every function that can fail gives its kind of error, or JAZMIN_OK. When "error" is not NULL it also gives the
 *   message: free it with jazmin_error_free.
 * - What the library gives, the caller gives back with the matching _free function. Freeing NULL does nothing.
 * - Text is UTF-8 that ends with a zero byte, paths on Windows too.
 * - One reader may be used from several threads at once; one stream, one writer or one set of secrets by one thread
 *   at a time. Nothing may use any of them while it is freed, or after.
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
 A single embedded file streamed block by block (the core's `FileBlocks`): read it with jazmin_file_next.
 */
typedef struct jazmin_file_stream jazmin_file_stream;

/*
 An open file.
 */
typedef struct jazmin_reader jazmin_reader;

/*
 A cache of open readers (the Rust core's `JazminReaderCache`): one file per tenant, kept open across requests.
 */
typedef struct jazmin_reader_cache jazmin_reader_cache;

/*
 A reader leased from a jazmin_reader_cache. Its reader is got with jazmin_reader_cache_lease_reader; freeing it with
 jazmin_reader_cache_lease_free returns the reader to the cache for the next request.
 */
typedef struct jazmin_reader_lease jazmin_reader_lease;

/*
 Keys, passwords and tokens for writing, each under a name: the JSON of a writing function gives the name, never
 the secret.
 */
typedef struct jazmin_secrets jazmin_secrets;

/*
 The rows of a query, as an Arrow IPC stream or as CSV text.
 */
typedef struct jazmin_stream jazmin_stream;

/*
 A transaction: calls collected in memory and written by jazmin_transaction_commit as one append, all of them or
 none. No lock is held and no file is opened until commit.
 */
typedef struct jazmin_transaction jazmin_transaction;

/*
 A file being made, or one being added to.
 */
typedef struct jazmin_writer jazmin_writer;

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
 Called as a long write goes (jazmin_writer_on_progress): `stage` is "sort", "write" or "indexes"; `done` is the rows
 done, or the table's indexes done; `total` points to the rows, or the table's indexes, that the stage will reach, or
 is NULL when that is not known (a new file, and an append, do not know how many rows are to come). Returning non-zero
 stops the write, which leaves nothing of a new file and the file being appended to or updated as it was; returning 0
 goes on. The pointers are the library's and last only for the call: copy what is to be kept.
 */
typedef int32_t (*jazmin_progress)(void *ctx, const char *stage, uint64_t done, const uint64_t *total);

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
 Whether the file at this reader's path is no longer the version it opened (spec 11.2): an append added a version,
 or update, compaction or a key rotation replaced it, or a copy with another version was put in its place. A file
 that is gone counts as changed; an unfinished append does not. The check is cheap (the file's id, size, last 44
 bytes and header are compared). *out is set to 1 when the file changed and 0 when it did not. A reader opened from
 bytes has no path and gives JAZMIN_VALIDATION.
 */
jazmin_status jazmin_reader_changed(const struct jazmin_reader *reader, uint8_t *out, struct jazmin_error **error);

/*
 Opens the new version of the file, if there is one (see jazmin_reader_changed). When nothing changed, *out is set
 to NULL and this reader goes on reading its version; otherwise *out is a new reader of the new version, opened from
 the same path with the same options, which the caller frees with jazmin_reader_free, and this reader still reads
 its own version until it is freed. A new version that cannot be opened (a revoked or expired key, a damaged file)
 gives what jazmin_open_path would, and this reader is untouched. A reader opened from bytes gives JAZMIN_VALIDATION.
 */
jazmin_status jazmin_reader_refresh(const struct jazmin_reader *reader,
                                    struct jazmin_reader **out,
                                    struct jazmin_error **error);

/*
 Makes a cache of open readers (the Rust core's JazminReaderCache): a server that keeps one file per tenant keeps
 the readers open across requests instead of opening a file each time. *out is a new cache, freed with
 jazmin_reader_cache_free. max is the most readers kept open (a common default is 100); 0 is refused.
 */
jazmin_status jazmin_reader_cache_new(size_t max, struct jazmin_reader_cache **out, struct jazmin_error **error);

/*
 Leases a reader of the file at path, opened as jazmin_open_path opens it (key, password, unlock_token and
 options_json are the same). On a cache hit the reader is checked and refreshed if its file changed; on a miss the
 file is opened and cached. A key that cannot open the file is refused as jazmin_open_path would. *out is a lease,
 whose reader is read with jazmin_reader_cache_lease_reader and which is freed with jazmin_reader_cache_lease_free.
 */
jazmin_status jazmin_reader_cache_open(const struct jazmin_reader_cache *cache,
                                       const char *path,
                                       const char *key,
                                       const char *password,
                                       const char *unlock_token,
                                       const char *options_json,
                                       struct jazmin_reader_lease **out,
                                       struct jazmin_error **error);

/*
 The lease's reader, for the read functions (jazmin_describe, jazmin_query, jazmin_count and the rest). It is valid
 until the lease is freed; do not free it with jazmin_reader_free. NULL for a NULL lease.
 */
const struct jazmin_reader *jazmin_reader_cache_lease_reader(const struct jazmin_reader_lease *lease);

/*
 Frees a lease and returns its reader to the cache for the next request. A reader whose lock was opened is not
 kept. Freeing NULL does nothing.
 */
void jazmin_reader_cache_lease_free(struct jazmin_reader_lease *lease);

/*
 Drops every reader the cache holds; one a lease still holds is dropped when its lease is freed. The cache stays
 usable. Does nothing for a NULL cache.
 */
void jazmin_reader_cache_clear(const struct jazmin_reader_cache *cache);

/*
 Frees a cache and drops the readers it holds; a lease still open goes on working and is freed on its own. Freeing
 NULL does nothing.
 */
void jazmin_reader_cache_free(struct jazmin_reader_cache *cache);

/*
 What the file says, as JSON text. what is one of:

 "file": {"tables": [{"name", "columns", "rowCount", "sortedBy", "sort", "indexes"}], "metadata", "links",
 "encrypted", "kdfIterations" (a password file only), "readerFeatures", "writerFeatures", "created", "writtenAt"}, with what this key can see. A file's only
 table may have no name: its name is then "". "writtenAt" is when the file was last appended to or, if it never was,
 when it was created; an update writes the file again, and so gives it a new "created".

 "files": the stored files, [{"path", "type", "size", "sha256", "lock", "actions", "groups", "groupActions",
 "page"}]. "groups" is the file's file groups (the owner and single-key files only; "*" for everyone);
 "groupActions" is each group's actions by name, for the owner of a shared file when they differ; "page" is the
 file's page in the document (shared files, format 1.7). Each is left out when there is nothing to say, like "lock".

 "locks": [{"id", "kind", "unlocked", "keyService"}].

 "masked": the masked columns, [{"table", "column", "type", "group", "lock", "shown", "unmasked", "at"}].

 "package": the settings for viewers, an object, or null.

 "access": how the file is shared with access keys, or null for a file that is not. {"isOwner",
 "visiblePartitions", "tables": [{"table", "partitionBy", "columnGroups", "visibleColumnGroups"}]}; with an access
 key also "keyId" (the key's id, 16 hexadecimal digits), "online", "expires", "edit" (its limit on what it sends
 back: {"columns", "add", "delete"}, those it has) and "editLost"; with the owner key also "grants": [{"keyId",
 "rows", "columns", "label", "mode" ("offline" or "online"), "expires", "files", "edit", "editLost",
 "editUnreadable"}], where "rows", "columns" and "files" are "*" or a list of names, and for each table
 "groupColumns": {group: [column names]}. A grant is named by its key's id: no key is ever given.

 "shapes": the saved export shapes, [{"name", "description", "default", "table", "shape"}].

 A member that has nothing to say is left out. Programs must allow members they do not know.
 */
jazmin_status jazmin_describe(const struct jazmin_reader *reader,
                              const char *what,
                              struct jazmin_buffer *out,
                              struct jazmin_error **error);

/*
 The file's versions, newest first (spec 11.3), as a JSON array in out (its own jazmin_buffer, freed with
 jazmin_buffer_free). Each is {"version" (0 is the full write, k the file after k appends), "writtenAt" (ISO 8601),
 "note" (null when none), "rows": [{"table", "rows"}] (each table's live row count)}. Open an earlier version by
 passing {"asOf": k} as the options_json of jazmin_open_path / jazmin_open_memory. For an access-controlled file this
 needs the owner key. The same JSON the command-line tool's `versions` prints.
 */
jazmin_status jazmin_versions(const struct jazmin_reader *reader,
                              struct jazmin_buffer *out,
                              struct jazmin_error **error);

/*
 The rows a query selects, as an Arrow IPC stream: read it with jazmin_stream_next. table may be NULL for the first.

 query_json: {"filter": {"country": "ZA"}, "select": ["id", "name"], "offset": 0, "limit": 10, "reverse": false},
 each optional; NULL for every row and column. The filter is JAZMIN's filter language, as in every other library.
 reverse gives the last row first, and then offset and limit count from the end.

 Masked columns come as the file stores them: for each, the columns that hold what it shows and what is not masked,
 and the column itself once its lock is open. With "masked": "merge" in query_json each is one column, as viewers
 show it and jazmin_export_csv writes it: a row's value when it is not masked there, or when the column's lock is
 open, and else what its mask shows. "reveal" (with "merge") says which unlocked columns give their values: true
 (when not given), false, or a list of column names. A column that may hold what a mask shows is text. select then
 names columns of that view; the filter names the columns as the file stores them, as always. "masked": "raw" is
 the same as not giving it.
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

 The stream of jazmin_export_csv gives CSV text: the header and the first records, then more records each time,
 until len is 0. A piece is whole records, and never ends inside one.

 A stream that gave an error gives only errors after it: it is not whole.
 */
jazmin_status jazmin_stream_next(struct jazmin_stream *stream, struct jazmin_buffer *out, struct jazmin_error **error);

/*
 Frees a stream, at its end or before.
 */
void jazmin_stream_free(struct jazmin_stream *stream);

/*
 The rows a query selects as CSV text (RFC 4180): read it with jazmin_stream_next, a piece at a time, so that a table
 of any size is never held. table may be NULL for the first; query_json is as for jazmin_query, without "masked"
 and "reveal": here they are options.

 The first record is the header, the columns' names. A null is an empty field, and text that is empty is "". A field
 is in quotes when it is empty, has a quote, a line end or the delimiter, or begins or ends with white space. A
 datetime is ISO 8601 in UTC, binary is Base64, and a json, list or object value is its JSON text.

 options_json: {"delimiter": ",", "newline": "\r\n", "masked": "merge", "reveal": true}, each optional, or NULL.
 delimiter is one character; newline is "\r\n", "\n" or "\r". A masked column is written as one column, as viewers
 show it: with its values when its lock is open (jazmin_unlock), else with what its mask shows. "reveal": false
 writes what the mask shows also when the lock is open, and a list of column names reveals those only. "masked":
 "raw" writes the columns as the file stores them, as jazmin_query gives them when it is not asked otherwise.
 */
jazmin_status jazmin_export_csv(const struct jazmin_reader *reader,
                                const char *table,
                                const char *query_json,
                                const char *options_json,
                                struct jazmin_stream **out,
                                struct jazmin_error **error);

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
 A window of up to count LIVE rows starting at the start-th live row (from 0), as a whole Arrow IPC stream: a
 convenience for reading a page of rows by its position, the same as jazmin_query with {"offset": start, "limit":
 count} and the same bytes. These are logical positions: deleted rows are not counted and not given, as a query's
 offset and limit are. This differs from jazmin_get_row, which takes a STORED row number and fails on a deleted
 row; the two are not interchangeable. A start at or past the live row count gives a valid empty stream (the
 schema, no rows); count is clamped to the live rows from start on, so it never fails on an overrun, and count 0
 gives an empty stream. table may be NULL for the first.
 */
jazmin_status jazmin_get_rows(const struct jazmin_reader *reader,
                              const char *table,
                              uint64_t start,
                              uint64_t count,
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
 A JSON Schema (draft 2020-12) describing the JSON that jazmin_export gives for a shape over the first table's rows
 (spec 5.4, 10.4), as JSON text. shape_json is the shape, an object. No row is read: the shape is checked as
 jazmin_export checks it (the first mistake is JAZMIN_VALIDATION naming its place), then its output is described.
 Objects list every member as required and allow no others; a column's value has the column's JSON type, plus null
 when the column is nullable, when it is a float (a value that is not finite is null), or when it is read from a set
 that may be empty (the root). A link ($from) is described from the linked table, read with the same key. It is the
 same schema in every JAZMIN library. Freed by jazmin_buffer_free.
 */
jazmin_status jazmin_shape_schema(const struct jazmin_reader *reader,
                                  const char *shape_json,
                                  struct jazmin_buffer *out,
                                  struct jazmin_error **error);

/*
 A JSON Schema (draft 2020-12) describing one row of a table from its columns (spec 5.4), as JSON text. table may be
 NULL for the first table. A property per column, nested lists and objects walked, every non-nullable column in
 "required", and a nullable column (or a float, which is null when not finite) with null added to its type. Derived
 from the columns the key sees: no row is read and no shape is checked, so it cannot fail for the schema itself. It
 is the same schema in every JAZMIN library. Freed by jazmin_buffer_free.
 */
jazmin_status jazmin_json_schema(const struct jazmin_reader *reader,
                                 const char *table,
                                 struct jazmin_buffer *out,
                                 struct jazmin_error **error);

/*
 The JSON Schema (draft 2020-12) of a shape saved in the file, by its name (spec 6.8): see jazmin_shape_schema. The
 shape reads the table it was saved for. A name that is not among the shapes this key can see (jazmin_describe's
 "shapes") is JAZMIN_VALIDATION. Freed by jazmin_buffer_free.
 */
jazmin_status jazmin_saved_shape_schema(const struct jazmin_reader *reader,
                                        const char *name,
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
 Opens a stored file to stream block by block, holding about one block in memory rather than the whole file (which
 jazmin_read_file holds). *out is a jazmin_file_stream, read with jazmin_file_next and freed with jazmin_file_free.
 A path this key does not see (JAZMIN_VALIDATION) or a file behind a lock that is not open (JAZMIN_FILE_LOCKED) is
 refused here, before any block is read, as jazmin_read_file would be. One file stream is for one thread at a time;
 it goes on working after its reader is freed.
 */
jazmin_status jazmin_open_file(const struct jazmin_reader *reader,
                               const char *path,
                               struct jazmin_file_stream **out,
                               struct jazmin_error **error);

/*
 The next block of a file stream, in out (its own jazmin_buffer, freed with jazmin_buffer_free): the blocks one
 after another are the whole stored file, the same bytes jazmin_read_file gives. At the end out is an empty buffer
 (len 0, data NULL) and the status is JAZMIN_OK, exactly as jazmin_stream_next ends. The file's SHA-256 is checked
 once the last block has been read: a file that does not match it gives JAZMIN_FORMAT here, on the final step. A
 stream that gave an error gives only the empty end after it.
 */
jazmin_status jazmin_file_next(struct jazmin_file_stream *stream,
                               struct jazmin_buffer *out,
                               struct jazmin_error **error);

/*
 Frees a file stream, at its end or before.
 */
void jazmin_file_free(struct jazmin_file_stream *stream);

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
 Like jazmin_verify, but a quick whole-file check: each section's CRC-32, envelope and codec without decompressing it.
 The same JSON shape as jazmin_verify. A plain file is checked this way; an encrypted or signed file is checked the
 same way either way.
 */
jazmin_status jazmin_verify_quick(const struct jazmin_reader *reader,
                                  struct jazmin_buffer *out,
                                  struct jazmin_error **error);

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

/*
 A new secret, as text. what: "key" (a file's key, "jzk1-..."), "accessKey" ("jza1-...", of the owner key given),
 "unlockToken" ("jzu1-...", for an online grant) or "fileUnlockToken" ("jzf1-...", for a lock). owner_key is the
 file's key for "accessKey", and NULL for the others.
 */
jazmin_status jazmin_generate(const char *what,
                              const char *owner_key,
                              struct jazmin_buffer *out,
                              struct jazmin_error **error);

/*
 What a file says of itself with no key (spec 5.1): its id and what it uses. Reads the first 64 bytes and needs no
 key, so a key service can see what a file is before it is asked for anything. out is JSON:
 {"fileId", "version", "encrypted", "passwordProtected", "accessControlled", "appended"}, where fileId is 32
 hexadecimal digits. Freed with jazmin_buffer_free. Safe from any thread.
 */
jazmin_status jazmin_inspect(const char *path, struct jazmin_buffer *out, struct jazmin_error **error);

/*
 The id of an access key (jza1-...), as 16 hexadecimal digits: what names the key in a request to a key service,
 where the key itself is not given. An id is not a secret. access_key is the key. out is the id as text, freed with
 jazmin_buffer_free. Safe from any thread.
 */
jazmin_status jazmin_access_key_id(const char *access_key, struct jazmin_buffer *out, struct jazmin_error **error);

/*
 The unlock token of an online key, for a key service to hand to the person who holds the key (spec 7.7), when the
 file grants the key and the grant's time has not passed. owner_key is the file's key; access_key is the key
 (jza1-...) or its id. options_json is NULL or {"now": <milliseconds since 1970>}, the time to check the grant's
 expiry at. out is the token as text (jzu1-...) and nothing else, freed with jazmin_buffer_free. An offline key, or
 one with no grant here, is JAZMIN_VALIDATION; a grant whose time has passed is JAZMIN_ACCESS_EXPIRED.
 */
jazmin_status jazmin_issue_unlock_token(const char *path,
                                        const char *owner_key,
                                        const char *access_key,
                                        const char *options_json,
                                        struct jazmin_buffer *out,
                                        struct jazmin_error **error);

/*
 The unlock tokens of a file's online keys, for a key service to store (spec 7.7), in the file's order of grants.
 owner_key is the file's key. The tokens (secrets) are put in `made` under the names "unlockToken.0",
 "unlockToken.1", ... (get each with jazmin_secrets_get); out is JSON [{"keyId", "label", "expires", "token"},
 ...], where "token" is the name in `made` and "expires" is a datetime as jazmin_describe gives, or null. Freed
 with jazmin_buffer_free. Safe from any thread.
 */
jazmin_status jazmin_list_unlock_tokens(const char *path,
                                        const char *owner_key,
                                        struct jazmin_secrets *made,
                                        struct jazmin_buffer *out,
                                        struct jazmin_error **error);

/*
 The access key a shared file grants, found by the key's id (or the key itself) among the owner directory's grants
 (spec 7.8): for example to see whose grant sent a change file back. owner_key is the file's key; access_key is the
 key (jza1-...) or its id. out is the access key as text (jza1-...) and nothing else, freed with jazmin_buffer_free.
 */
jazmin_status jazmin_access_key_of(const char *path,
                                   const char *owner_key,
                                   const char *access_key,
                                   struct jazmin_buffer *out,
                                   struct jazmin_error **error);

/*
 The unlock tokens of the online locks on a file's stored files (spec 6.8.1), for a key service to store, by lock
 id. owner_key is the file's key. The tokens (secrets) are put in `made` under the names "fileUnlockToken.0",
 "fileUnlockToken.1", ... (get each with jazmin_secrets_get); out is JSON [{"lockId", "kind", "keyService",
 "token"}, ...], where "kind" is "online" or "both", "keyService" is the address the lock names or null, and
 "token" is the name in `made`. A password lock has none. Freed with jazmin_buffer_free. Safe from any thread.
 */
jazmin_status jazmin_list_file_unlock_tokens(const char *path,
                                             const char *owner_key,
                                             struct jazmin_secrets *made,
                                             struct jazmin_buffer *out,
                                             struct jazmin_error **error);

/*
 The unlock token (jzf1-...) of one online lock, which a key service hands to a person who passed its checks;
 jazmin_unlock opens the lock with it. owner_key is the file's key. out is the token as text and nothing else,
 freed with jazmin_buffer_free. A password lock, or a lock that is not there, is JAZMIN_VALIDATION.
 */
jazmin_status jazmin_issue_file_unlock_token(const char *path,
                                             const char *owner_key,
                                             const char *lock_id,
                                             struct jazmin_buffer *out,
                                             struct jazmin_error **error);

/*
 An empty set of secrets. One set is for one thread at a time.
 */
jazmin_status jazmin_secrets_new(struct jazmin_secrets **out, struct jazmin_error **error);

/*
 Puts a secret in the set under a name of the caller's choice. Both texts are copied. A name that is there already
 is refused, as is an empty one.
 */
jazmin_status jazmin_secrets_set(struct jazmin_secrets *secrets,
                                 const char *name,
                                 const char *value,
                                 struct jazmin_error **error);

/*
 A secret of the set, as text, by its name: for the secrets that a function put there
 (jazmin_rotate_owner_key). A name the set has not is refused, and the message does not repeat it.
 */
jazmin_status jazmin_secrets_get(const struct jazmin_secrets *secrets,
                                 const char *name,
                                 struct jazmin_buffer *out,
                                 struct jazmin_error **error);

/*
 Frees a set of secrets. A writer that was made with it goes on working: it copied what it needs.
 */
void jazmin_secrets_free(struct jazmin_secrets *secrets);

/*
 The columns of a table made for Arrow data, as the JSON that jazmin_create takes for "columns", from the start of
 an Arrow IPC stream: its schema, and more may follow. The caller may change them before giving them: a description,
 an index.

 Int of 8 to 64 bits becomes int, a floating point number float, Utf8 string, Binary binary, a Timestamp with a time
 zone datetime, Decimal of 128 bits decimal, a List list and a Struct object. A type that has none is
 JAZMIN_VALIDATION, by its name.
 */
jazmin_status jazmin_arrow_columns(const uint8_t *data,
                                   size_t len,
                                   struct jazmin_buffer *out,
                                   struct jazmin_error **error);

/*
 The columns of a table made for CSV text, as the JSON that jazmin_create takes for "columns": [{"name", "type",
 "nullable"}]. The text is data and len; or, when from_path is not NULL, that of the file on disk, which is read a
 block at a time (data is then NULL and len 0). All of the text is read: a column's type is that of every value in it.

 The first record is the header, the names of the columns; a name left out is column1, column2 and so on, by its
 place. A column is an int, a float or a bool when every value in it is one (whole numbers among other numbers make
 a float; true and false in any case make a bool), and else a string. It is nullable when a record has no value in
 it: an unquoted empty field is null, and "" is the empty text. The text is UTF-8; a byte order mark is passed over.

 options_json: {"delimiter": ",", "inferTypes": true}, each optional, or NULL. delimiter is one character. With
 "inferTypes": false every column is a string, which keeps a value such as 0042 as it is. The caller may change the
 columns before giving them: a decimal, a datetime, a description, an index.
 */
jazmin_status jazmin_csv_columns(const uint8_t *data,
                                 size_t len,
                                 const char *from_path,
                                 const char *options_json,
                                 struct jazmin_buffer *out,
                                 struct jazmin_error **error);

/*
 The columns of a table made for JSON text, as the JSON that jazmin_create takes for "columns": [{"name", "type",
 "nullable"}]. The text is data and len; or, when from_path is not NULL, that of the file on disk (data is then NULL
 and len 0). All of it is read: a JSON file is read whole. The JSON is an array of objects, JSON Lines, or a single
 object.

 A column's type is worked out from the objects: int, float, bool or string, a nested array or object as json, and a
 mix that no scalar type holds as json. The columns are in the order the objects first show them, and one is nullable
 when an object leaves it out or gives it null. The text is UTF-8; one whose bytes are not is refused.

 options_json: {"detectDates": true}, optional, or NULL. With it an ISO 8601 string is read as a datetime. The caller
 may change the columns before giving them: a decimal, a description, an index.
 */
jazmin_status jazmin_json_columns(const uint8_t *data,
                                  size_t len,
                                  const char *from_path,
                                  const char *options_json,
                                  struct jazmin_buffer *out,
                                  struct jazmin_error **error);

/*
 The columns of a table made for XML text (spec 10.3), as the JSON that jazmin_create takes for "columns": [{"name",
 "type", "nullable"}]. The text is data and len; or, when from_path is not NULL, that of the file on disk (data is
 then NULL and len 0). All of it is read, a block at a time: a column's type is that of every value in it. The file
 is never held in memory, so a file of any size is read.

 The text has the canonical tabular shape: a root element with one element for each row (<jazmin><row>...</row>...),
 and in a row one element for each value, the element's name its column's name (<name>Ann</name>). The columns are in
 the order the rows first show them, and one is nullable when a row leaves it out or it is first seen after the first
 row. A column is an int, a float or a bool when every value in it is one (whole numbers among other numbers make a
 float), and else a string. The text is UTF-8; one whose bytes are not is refused, as is a DOCTYPE and text that is
 not well-formed XML.

 options_json: {"inferTypes": true}, optional, or NULL. With "inferTypes": false every column is a string, which
 keeps a value such as 0042 as it is. The caller may change the columns before giving them: a decimal, a datetime, a
 description, an index.
 */
jazmin_status jazmin_xml_columns(const uint8_t *data,
                                 size_t len,
                                 const char *from_path,
                                 const char *options_json,
                                 struct jazmin_buffer *out,
                                 struct jazmin_error **error);

/*
 Starts a new file at path. key and password may be NULL: give one of them to encrypt the file. secrets may be NULL.

 Nothing is at path until jazmin_writer_finish: the file is written beside it, under another name, and takes its
 place when it is whole. A file that was at path is there, as it was, until then, and if the writer is given up.

 options_json: {"columns": [...]} for one table with no name, or {"tables": [{"name", "columns", "sortedBy"}]}; and
 "sortedBy" (with "columns"), "metadata", "links", "codec" ("deflate" or "none"), "level" (0 to 10), "chunkRows",
 "chunkBytes", "kdfIterations", "compactIndexes". A column is {"name", "type", "nullable", "description",
 "attributes", "item", "fields", "index"}, as jazmin_describe gives it; "index" is a list of "sorted" and "trigram".
 "sortedBy" is a list of column names, or of {"column", "nocase", "natural"}.

 A file shared with access keys: key is then its owner key, and options_json has "access": {"partitionBy",
 "columnGroups": {"pay": ["salary"]}, "grants": [{"key", "rows", "columns", "files", "label", "expires",
 "unlockToken", "edit": {"columns", "add", "delete"}}]}. "rows", "columns" and "files" are "*" or a list of names;
 "expires" is in milliseconds since 1970. With "tables", each table has its own "partitionBy" and "columnGroups".
 "regroup": true stores rows that come with their partitions mixed grouped by partition.

 "locks": [{"id", "password", "unlockToken", "iterations", "keyService"}] are the locks of stored files and masked
 columns. A column's "mask": {"lock", "show", "rows"} masks it until its lock is opened; "show" is "none",
 {"last": 4}, {"first": 1, "last": 2}, {"keepFormat": true, "last": 4} or {"column": "name"}, and "rows" a filter.

 "package" is the document's settings and "shapes" its saved shapes ([{"name", "shape", "description", "default",
 "table", "groups"}]), both as jazmin_describe gives them.

 Never put a key, a password or a token in options_json. A grant's "key" and "unlockToken", and a lock's "password"
 and "unlockToken", each hold the name the secret was given under in secrets (jazmin_secrets_set). The writer copies
 what it needs: the secrets may be freed once it is made.

 One writer is for one thread at a time.
 */
jazmin_status jazmin_create(const char *path,
                            const char *key,
                            const char *password,
                            const struct jazmin_secrets *secrets,
                            const char *options_json,
                            struct jazmin_writer **out,
                            struct jazmin_error **error);

/*
 Starts an append: rows added to the file at path, after its last version, without writing it again. key or password
 is the file's, or both NULL; a file shared with access keys takes its owner key. secrets may be NULL.

 The file's lock (the file <path>.lock) is taken here and held until jazmin_writer_finish, or until the writer is
 freed: another append or update of the file fails meanwhile. The rows and files that are given are held in memory
 until jazmin_writer_finish, which appends them. Until then, and if the writer is given up, the file is as it was.

 options_json, or NULL: {"table", "keyColumns", "delete", "metadata", "removeFiles", "grants", "columns", "codec",
 "level", "chunkRows", "chunkBytes", "now"}, each optional. "table" is the table added to, the first when left out.
 "keyColumns" are the columns that identify a row for the rows given as "upsert". "delete" is a filter: the rows to
 delete. "metadata" has members that replace the metadata's, or are added to it. "removeFiles" are the paths of
 stored files to leave out. "grants", in a shared file, are keys granted access, or more of it, each as in
 jazmin_create's "access", with its key by its name in secrets. "columns" are the whole definitions of list and
 object columns that are given new fields. "now" is the append's time in milliseconds since 1970 (the clock when
 left out), used for the version's modified time and to measure grant expiry: set it to write a reproducible file,
 as the JavaScript and .NET libraries' "now" option does.
 */
jazmin_status jazmin_append(const char *path,
                            const char *key,
                            const char *password,
                            const struct jazmin_secrets *secrets,
                            const char *options_json,
                            struct jazmin_writer **out,
                            struct jazmin_error **error);

/*
 Starts an update: the file at path written again, with changes. key or password is the file's, or both NULL; a
 file shared with access keys takes its owner key. secrets may be NULL.

 The file's lock is taken and held as for jazmin_append. The rows and files that are given are held in memory until
 jazmin_writer_finish, which writes the new version beside the file and puts it in its place. Until then, and if
 the writer is given up or the update fails, the file is as it was.

 options_json, or NULL to write the file again as it is: {"tables": {"people": {...}}, "addTables", "removeTables",
 "renameTables": {"people": "staff"}, "links", "metadata", "removeFiles", "package", "addShapes", "removeShapes",
 "grants", "revoke", "locks", "removeLocks", "codec", "level", "chunkRows", "chunkBytes", "compactIndexes"}.

 "tables" has each table's changes by the name it has now ("" for a table with no name): {"delete": a filter,
 "set": {"status": "closed"}, "where": a filter for the rows that are set ({} for every row), "keyColumns" for the
 rows given as "upsert", "sortedBy", "indexes": {"name": ["sorted", "trigram"]}, "columns" (lists and objects given
 new fields), "masks": {"card": {"lock", "show", "rows"}, "iban": null} (null takes a mask away, as "unmask":
 ["iban"] does)}. A value in "set" is as filters have it: a decimal as text, an int as a number or as text, a
 datetime as ISO 8601 text, binary as Base64.

 "addTables" are tables as in jazmin_create's "tables"; "package", "locks" and a grant as in jazmin_create, a lock
 also with "online": true to go on with the unlock token it has. "revoke" is a list of access keys, and like a
 grant's "key" each is the name it was given under in secrets.
 */
jazmin_status jazmin_update(const char *path,
                            const char *key,
                            const char *password,
                            const struct jazmin_secrets *secrets,
                            const char *options_json,
                            struct jazmin_writer **out,
                            struct jazmin_error **error);

/*
 Sets a progress callback on a writer, for a long write: see jazmin_progress for what it hears and how it stops the
 write. Set it after jazmin_create (before the first rows, so the whole write is reported), jazmin_append or
 jazmin_update, and before jazmin_writer_finish. callback may be NULL to report nothing (for an append or an update;
 a new file keeps the callback it was last given). ctx is passed back to the callback unchanged, or may be NULL. A
 write stopped by the callback gives JAZMIN_VALIDATION from the call that was writing, and leaves the file as it was.
 */
jazmin_status jazmin_writer_on_progress(struct jazmin_writer *writer,
                                        jazmin_progress callback,
                                        void *ctx,
                                        struct jazmin_error **error);

/*
 A piece of an Arrow IPC stream with rows for a table; table may be NULL for the first, or the only one. The pieces
 may be cut anywhere, a message need not be whole in one call, and the mark that ends the stream may be left out.
 Another stream for the same table may follow one that has ended.

 how is "insert"; in an append or an update also "upsert": the row replaces the rows with the same values in the
 "keyColumns" of the options (in an update, of the table's changes), or is added when there are none. The rows to insert and those to upsert are two streams: pieces of
 the one may come between pieces of the other.

 In a new file, rows go to one table after another, in any order: once rows are given for another table, the one
 before takes no more. A table that is given no rows is written with none. An append is to one table: table is NULL
 or its name. An update takes rows for any table of the file, by the name it has now or the one the update gives
 it, and rows to insert for the tables it adds, in any order. An Arrow column is written to the column of its name, and a column the Arrow data has not is null; a
 value of another type is taken when nothing is lost.

 After an error the writer takes nothing more: free it. Nothing is left of a new file, and a file that was being
 appended to is as it was.
 */
jazmin_status jazmin_writer_rows(struct jazmin_writer *writer,
                                 const char *table,
                                 const char *how,
                                 const uint8_t *data,
                                 size_t len,
                                 struct jazmin_error **error);

/*
 A piece of CSV text (RFC 4180, UTF-8) with rows for a table: what jazmin_writer_rows is for Arrow data, and table
 and how are as there. The text may be cut anywhere: a record, a quoted field or a character need not be whole in
 one call. The rows of the records that are whole are taken with each call, so text of any size is never held.

 CSV has no mark for its end: after the last piece, a call with data NULL (and len 0) ends the text, and its last
 record need not end with a line end. Text that is not ended is refused by jazmin_writer_finish, by rows for another
 table of a new file, and by jazmin_writer_rows for the same rows. Another text may follow one that has ended. A
 piece of no bytes (len 0, data not NULL) is nothing; text that is ended with nothing in it has no header, and is
 refused as such.

 The first record of each text is its header: it names the table's columns its fields are of, in any order, and a
 column it leaves out is null. An unquoted empty field is null, and "" is the empty text. A record may have fewer
 fields than the header, not more. A value is read as its column's type: an int, a float, true or false in any
 case, a decimal as its digits, a datetime as ISO 8601 with Z or an offset, binary as Base64, json as JSON text. A
 value that is not of its column's type is JAZMIN_VALIDATION, with its line and its column. List and object columns
 are not read from CSV.

 options_json: {"delimiter": ","}, or NULL for a comma: one character, the same with every piece of a text.

 After an error from the text the writer takes nothing more: free it. An error in the call itself (an option, how,
 a table that is not there) changes nothing, and the writer goes on.
 */
jazmin_status jazmin_writer_csv(struct jazmin_writer *writer,
                                const char *table,
                                const char *how,
                                const uint8_t *data,
                                size_t len,
                                const char *options_json,
                                struct jazmin_error **error);

/*
 JSON (spec 10.1, UTF-8) with rows for a table: what jazmin_writer_csv is for CSV, but, like jazmin_writer_xml, the
 JSON may be streamed from a file. Give it whole in one call as bytes (data and len, from_path NULL), or stream it
 from from_path a block at a time (data NULL, len 0), so that a file of any size is never held. table and how are as
 for jazmin_writer_csv. Giving both the bytes and from_path is refused. The JSON is an array of objects, JSON Lines,
 or a single object.

 Each object is a row; a member is a column by its name, read as the column's type; a member that is no column is
 left out, and a column an object leaves out is null. A value that is not of its column's type is JAZMIN_VALIDATION,
 with its row and its column. A document whose bytes are not UTF-8 is refused. No options are read when the rows are
 written (detectDates is for jazmin_json_columns).

 After an error from the JSON the writer takes nothing more: free it. An error in the call itself (a table that is
 not there, a from_path that can't be opened) changes nothing, and the writer goes on.
 */
jazmin_status jazmin_writer_json(struct jazmin_writer *writer,
                                 const char *table,
                                 const char *how,
                                 const char *from_path,
                                 const uint8_t *data,
                                 size_t len,
                                 struct jazmin_error **error);

/*
 XML (spec 10.3) with rows for a table: what jazmin_writer_json is for JSON, but the XML may be streamed from a file.
 Give it whole in one call as bytes (data and len, from_path NULL), or stream it from from_path a block at a time
 (data NULL, len 0), so that a file of any size is never held. table and how are as for jazmin_writer_json. Giving
 both the bytes and from_path is refused.

 The XML has the canonical tabular shape: a root element with one element for each row, and in a row one element for
 each value, the element's name the column it is of (<jazmin><row><name>Ann</name>...</row></jazmin>). An element that
 is no column is left out, and a column no row has is null. A value that is not of its column's type is
 JAZMIN_VALIDATION, with its row and its column; list and object columns are not read from XML. A DOCTYPE, text that
 is not well-formed XML, and text whose bytes are not UTF-8 are refused. No options are read when the rows are
 written (inferTypes is for jazmin_xml_columns).

 After an error from the XML the writer takes nothing more: free it. An error in the call itself (a table that is
 not there, a from_path that can't be opened) changes nothing, and the writer goes on.
 */
jazmin_status jazmin_writer_xml(struct jazmin_writer *writer,
                                const char *table,
                                const char *how,
                                const char *from_path,
                                const uint8_t *data,
                                size_t len,
                                struct jazmin_error **error);

/*
 Stores a file in the file. file_json: {"path", "type", "groups", "actions", "pdf", "lock", "groupActions", "page"}:
 its path in the file, and when wanted its media type, the file groups that see it ("*" or a list), what viewers may
 do with it ({"save": false}), the page settings for its PDFs, and the id of the lock (one of the options' "locks")
 that must be opened before it is read. A shared (access-controlled) file may also give "groupActions", each file
 group's actions by name in place of "actions" for that group ({"ZA": {"print": false}}), and "page", that the file
 is a page of the document ({"title", "online", "table", "pdf", "actions", "order"}); both are refused on a file
 that is not shared (format 1.7, spec 6.8).

 Its bytes are data and len; or, when from_path is not NULL, those of that file on disk, which is read a block at a
 time (data is then NULL and len 0). It may be called at any time before jazmin_writer_finish, between rows too.

 In a new file: a file that is refused as not fit to store (JAZMIN_VALIDATION), or whose from_path can't be opened
 (JAZMIN_IO), is not stored, and the writer goes on. After any other error the writer takes nothing more: free it.

 In an append or an update the file is kept until jazmin_writer_finish, which is where one that can't be stored is
 refused, and nothing is changed then. A file whose path is stored already takes its place.
 */
jazmin_status jazmin_writer_file(struct jazmin_writer *writer,
                                 const char *file_json,
                                 const uint8_t *data,
                                 size_t len,
                                 const char *from_path,
                                 struct jazmin_error **error);

/*
 Does the work. A new file is ended, flushed to storage and put at its path; an append is added to its file, an
 update writes its file again, and the file's lock is given back. Gives what was done as JSON text: [{"table", "rowCount", "inserted", "updated",
 "deleted"}], a table with no name as ""; for an append also "appendCount" (the file's appends since it was last
 written whole), "deletedRowCount" (the table's deleted rows, which stay in the file until then) and
 "expiredGrantsRemoved"; for an update every table of the file as it is afterwards. The writer takes nothing more, also after an error, and is still to be freed.
 */
jazmin_status jazmin_writer_finish(struct jazmin_writer *writer,
                                   struct jazmin_buffer *out,
                                   struct jazmin_error **error);

/*
 Writes the file at path again in full (spec 11.1): the rows that appends deleted or replaced are left out, the
 versions before the last are gone, and each index is one piece again. It is an update with no changes, with the
 size of the file before and after, read while the file's lock is held so that they are of the version read and the
 version written. key or password is what opens the file (both NULL for a file with neither; a shared file takes its
 owner key as key). options_json is NULL or the file-wide options to write with: {"codec", "level", "chunkRows",
 "chunkBytes", "compactIndexes", "regroup"}. "regroup": true stores each partition's rows together (a file shared
 with access keys, with no sort order or sorted by its partition column first), merging the many small chunks that
 appends from different keys leave behind. out is JSON {"tables": [...], "bytesBefore", "bytesAfter"}, where tables is
 as jazmin_writer_finish gives it for an update. Freed with jazmin_buffer_free. One writer at a time: another at work
 is JAZMIN_FILE_LOCKED.
 */
jazmin_status jazmin_compact(const char *path,
                             const char *key,
                             const char *password,
                             const char *options_json,
                             struct jazmin_buffer *out,
                             struct jazmin_error **error);

/*
 Frees a writer. One that was not finished is given up: nothing is left of what it wrote, a file that was at its
 path is as it was, and the lock of a file that was being appended to or updated is given back.
 */
void jazmin_writer_free(struct jazmin_writer *writer);

/*
 Starts a transaction: several calls written by jazmin_transaction_commit as one append (docs/design/transactions.md),
 all of them or none. key or password is the file's, or both NULL; a file shared with access keys takes its owner
 key. secrets may be NULL. *out is a jazmin_transaction, freed with jazmin_transaction_free.

 Unlike jazmin_append, this opens no file and takes no lock here: the file is opened and its lock taken only by
 jazmin_transaction_commit, which writes the batch and gives the lock back. Until then another writer may work on
 the file, and the calls are kept in memory.

 A committed batch is byte-for-byte the file a single jazmin_append of the merged rows writes: it is parity, not a
 change to the format (spec unchanged). The calls are written in the order they are added, and each call's delete
 and upsert see the file as the earlier calls leave it. A call that would see a row an earlier call adds is a clash
 (a delete matching it, an upsert with its key, or rows sorting before it in a sorted file): the whole batch is then
 refused at commit with JAZMIN_VALIDATION, naming the two calls, and nothing is written.

 options_json, or NULL: {"table", "keyColumns", "metadata", "removeFiles", "grants", "columns", "codec", "level",
 "chunkRows", "chunkBytes", "now"}, as jazmin_append takes them and applying to the whole append. Give no rows here:
 the rows to insert, upsert and delete come through the transaction's calls, not as options. "table" is the one
 table the transaction is to, the first when left out; "keyColumns" are the columns that identify a row for upsert;
 "now" fixes the append's time (milliseconds since 1970) for a reproducible file.
 */
jazmin_status jazmin_begin_append(const char *path,
                                  const char *key,
                                  const char *password,
                                  const struct jazmin_secrets *secrets,
                                  const char *options_json,
                                  struct jazmin_transaction **out,
                                  struct jazmin_error **error);

/*
 Adds one call to the transaction that inserts rows, or upserts them by the options' keyColumns: a whole Arrow IPC
 stream (its schema and batches, ended). table is NULL for the transaction's table, or its name as begin_append's
 options gave it. how is "insert" or "upsert". The calls are written in the order they are added. The bytes must be
 whole in the one call (unlike jazmin_writer_rows, which may be cut across calls): a transaction's call is one unit,
 and its rows are read at commit.
 */
jazmin_status jazmin_transaction_rows(struct jazmin_transaction *txn,
                                      const char *table,
                                      const char *how,
                                      const uint8_t *data,
                                      size_t len,
                                      struct jazmin_error **error);

/*
 Adds one call to the transaction with rows as CSV text (as jazmin_writer_csv reads it): the whole text in one call,
 its header first. table and how are as for jazmin_transaction_rows. options_json: {"delimiter": ","}, or NULL for a
 comma. The rows are read at commit.
 */
jazmin_status jazmin_transaction_csv(struct jazmin_transaction *txn,
                                     const char *table,
                                     const char *how,
                                     const uint8_t *data,
                                     size_t len,
                                     const char *options_json,
                                     struct jazmin_error **error);

/*
 Adds one call to the transaction with rows as JSON (spec 10.1, as jazmin_writer_json reads it): an array of objects,
 JSON Lines, or one object. Give the bytes whole in one call (data and len, from_path NULL), or a file on disk to
 read at commit (from_path, data NULL and len 0); giving both is refused. table and how are as for
 jazmin_transaction_rows.
 */
jazmin_status jazmin_transaction_json(struct jazmin_transaction *txn,
                                      const char *table,
                                      const char *how,
                                      const char *from_path,
                                      const uint8_t *data,
                                      size_t len,
                                      struct jazmin_error **error);

/*
 Adds one call to the transaction with rows as XML (spec 10.3, as jazmin_writer_xml reads it). Give the bytes whole
 in one call (data and len, from_path NULL), or a file on disk to read at commit (from_path, data NULL and len 0);
 giving both is refused. table and how are as for jazmin_transaction_rows.
 */
jazmin_status jazmin_transaction_xml(struct jazmin_transaction *txn,
                                     const char *table,
                                     const char *how,
                                     const char *from_path,
                                     const uint8_t *data,
                                     size_t len,
                                     struct jazmin_error **error);

/*
 Adds one call to the transaction that deletes the rows a filter matches (spec 9). table is NULL for the
 transaction's table, or its name. filter_json is the filter, a JSON object. The calls are written in the order they
 are added.
 */
jazmin_status jazmin_transaction_delete(struct jazmin_transaction *txn,
                                        const char *table,
                                        const char *filter_json,
                                        struct jazmin_error **error);

/*
 Writes the transaction's calls as one append and gives what was done as JSON text, the same shape
 jazmin_writer_finish gives for an append: [{"table", "rowCount", "inserted", "updated", "deleted", "appendCount",
 "deletedRowCount", "expiredGrantsRemoved"}]. The file's lock is taken here and given back before this returns.

 On a clash (a call that would see a row an earlier call adds) the whole batch is refused with JAZMIN_VALIDATION and
 the file is left byte-for-byte as it was; a bad value or filter, or the file locked by another writer, likewise
 leaves the file unchanged. Either way the transaction ends and refuses further calls: begin a new one. The handle
 is still to be freed with jazmin_transaction_free.
 */
jazmin_status jazmin_transaction_commit(struct jazmin_transaction *txn,
                                        struct jazmin_buffer *result_out,
                                        struct jazmin_error **error);

/*
 As jazmin_transaction_commit, but on a clash (a call that would see a row an earlier call adds) it writes the calls
 before the first clashing call as one append instead of refusing the whole batch, and reports through *taken_out how
 many of the collected calls were written — the "taken" prefix, always 1 or more (the first call cannot clash). The
 rest are not written: begin a new transaction with them. This is the split-mode primitive the Java group writer
 (Jazmin.openWriter) builds on; C itself exposes no group writer. It is otherwise jazmin_transaction_commit — the
 file's lock is taken and given back here, result_out is the same JSON shape, a bad value or filter or the file
 locked by another writer leaves the file unchanged, and either way the transaction ends and refuses further calls.
 taken_out may be NULL; on failure it is left 0 and result_out holds nothing.
 */
jazmin_status jazmin_transaction_commit_splitting(struct jazmin_transaction *txn,
                                                  size_t *taken_out,
                                                  struct jazmin_buffer *result_out,
                                                  struct jazmin_error **error);

/*
 Discards the transaction's calls: nothing is written. The transaction ends and refuses further calls. The handle is
 still to be freed with jazmin_transaction_free. A transaction that has already ended (committed, rolled back, or
 failed to commit) is JAZMIN_VALIDATION.
 */
jazmin_status jazmin_transaction_rollback(struct jazmin_transaction *txn, struct jazmin_error **error);

/*
 Frees a transaction. One that was not committed is given up, its calls discarded: nothing was written. Freeing NULL
 does nothing.
 */
void jazmin_transaction_free(struct jazmin_transaction *txn);

/*
 A change file (spec 7.9): what the holder of this reader's key wants changed in the file, for its owner to apply
 with jazmin_apply_changes. The file's document must let rows change (its "package" has "edit", which names the
 table, its key columns, the columns that may change, and whether rows may be added and deleted).

 changes_json: {"update": [{"id": 7, "status": "closed"}], "add": [{"id": 9, "status": "new"}], "delete": [{"id":
 3}]}, each optional: a row to update has its key and the columns that change, a row to add its key and the columns
 it sets, a row to delete its key alone. Values are as filters have them: a decimal as text, an int as a number or
 as text, a datetime as ISO 8601 text, binary as Base64.

 The changes are checked as far as the sender can: what the document and the key's limit allow, that the rows are
 there (or, to add, are not), and the values' types. The values the sender saw are taken from the reader.

 key or password: for a file with a key or a password, the one it was opened with, which the change file is sealed
 with; both NULL for a file with neither. A file shared with access keys takes both NULL too: its reader was opened
 with the sender's access key, and the change file is sealed with that key's submission key.
 */
jazmin_status jazmin_write_changes(const struct jazmin_reader *reader,
                                   const char *changes_json,
                                   const char *key,
                                   const char *password,
                                   struct jazmin_buffer *out,
                                   struct jazmin_error **error);

/*
 Applies a change file (its len bytes at change) to the file at path, as the file's document allows changes now.
 key or password is the file's, or both NULL; a file shared with access keys takes its owner key, and the sender is
 the grant whose submission key opens the change file.

 Gives, as JSON text: {"sender": the sender's access key id, or null in a file that is not shared, "fileChanged":
 whether the change file was made on another version of the file, "updated", "added", "deleted": rows, "conflicts":
 [{"op", "key": {"id": 7}, "kind": "changed", "exists" or "missing", "columns": [{"name", "before", "wanted",
 "now"}]}], "refused": [{"op", "key", "reason"}]}. A conflict is a change that was held, not applied: the row
 changed since the sender's copy ("columns" says where, with values as an export to JSON gives them), an added
 row's key is there already, or the row is gone. A refused change is one the document or the sender's grant does
 not allow. The other changes are written.

 options_json, or NULL: {"overwrite": true to apply the held changes too, "dryRun": true to work out what would be
 done and write nothing, "keyId": the sender's access key id when it is known (16 hexadecimal digits), "receivedAt":
 when the change file arrived, in milliseconds since 1970 (now when not given)}.

 One writer at a time: the file's lock is held while the changes are applied, as for jazmin_append. A dry run takes
 no lock.
 */
jazmin_status jazmin_apply_changes(const char *path,
                                   const uint8_t *change,
                                   size_t len,
                                   const char *key,
                                   const char *password,
                                   const char *options_json,
                                   struct jazmin_buffer *out,
                                   struct jazmin_error **error);

/*
 Writes the file at path again under another key, or a password (spec 11.1): only the new one opens the result.
 key or password is what opens the file now. new_key ("jzk1-...", from jazmin_generate) or new_password is what
 will: one of the two, and the other NULL. options_json, or NULL: {"kdfIterations": the rounds that make a new
 password into its key (600,000 when not given; 1,000 to 10,000,000)}.

 It is an update with no changes: nothing of the file's earlier versions is left under the old key, and the new
 version has an id and a salt of its own. Copies of the old version stay readable with the old key. A file with no
 key has none to change, and a file shared with access keys has an owner key: see jazmin_rotate_owner_key. One
 writer at a time, as for jazmin_update; if anything fails, the file is as it was.

 Gives, as JSON text: {"bytes": the new file's size}.
 */
jazmin_status jazmin_rotate_key(const char *path,
                                const char *key,
                                const char *password,
                                const char *new_key,
                                const char *new_password,
                                const char *options_json,
                                struct jazmin_buffer *out,
                                struct jazmin_error **error);

/*
 Gives a file shared with access keys a new owner key, for when the old one may be known to someone else.
 owner_key is the owner key now. new_owner_key is the new one ("jzk1-...", from jazmin_generate), or NULL for one
 that is made here. Every access key is replaced too, since each says which owner it is of (spec 7.6.6): a grant
 keeps its partitions, column groups, file groups, label, the time it expires and its limit, under a new access key,
 and an online grant gets a new unlock token. A grant whose time has passed is left out. The old owner key, the old
 access keys and the old unlock tokens open nothing of the new version; copies of the old version stay readable
 with them. One writer at a time, as for jazmin_update; if anything fails, the file is as it was.

 made is an empty set of secrets (jazmin_secrets_new): the new keys and tokens are put in it, and the answer has
 their names, never the secrets. Read each with jazmin_secrets_get, and hand each person their new key: the set is
 the only record of them. A set that holds anything is refused before the file is touched.

 Gives, as JSON text: {"ownerKey": "ownerKey" (the new owner key's name in made), "accessKeys": [{"previous": the id
 of the key the grant had (16 hexadecimal digits, as jazmin_describe gives it under "access"), "keyId": the new
 key's id, "key": its name in made, "label", "mode" and "expires" (each as jazmin_describe gives a grant's),
 "unlockToken": for an online key, its new token's name in made}]}. The grants are in the file's order, and the
 names are "accessKey.0" and "unlockToken.0" for the first of the list, "accessKey.1" for the second, and so on. A
 member that has nothing to say is left out.
 */
jazmin_status jazmin_rotate_owner_key(const char *path,
                                      const char *owner_key,
                                      const char *new_owner_key,
                                      struct jazmin_secrets *made,
                                      struct jazmin_buffer *out,
                                      struct jazmin_error **error);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* JAZMIN_H */
