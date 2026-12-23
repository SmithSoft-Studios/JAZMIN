# Writing through the C header

Status: **approved by the owner on 2026-12-21** (pull request #482). **Built so far:** new files, shared files
included (`jazmin_generate`, the secrets, `jazmin_arrow_columns`, `jazmin_create`, `jazmin_writer_rows`,
`jazmin_writer_file`, `jazmin_writer_finish`, `jazmin_writer_free`), appends (`jazmin_append`), updates
(`jazmin_update`) and change files (`jazmin_write_changes`, `jazmin_apply_changes`): everything this note planned.
Java is next, with a short design of its own; see "Steps" below. Added later, by its own decision
([access-info-in-the-core.md](access-info-in-the-core.md), point 7): CSV text in and out, with `jazmin_csv_columns`,
`jazmin_writer_csv` and `jazmin_export_csv`; and by its point 4, new keys for a file, with `jazmin_rotate_key`,
`jazmin_rotate_owner_key` and `jazmin_secrets_get` (the new keys of a shared file are put in a set of secrets, so
that here too no secret is in the JSON). Step 2 of [c-header.md](c-header.md) (issue #337, TASKS
L-1). No change to the file format. Reading is built: [rust/jazmin-c](../../rust/jazmin-c/README.md). Everything that
note decided holds here too: rows as an Arrow IPC stream in bytes, the rest as JSON text, no secret in the JSON, the
`unsafe` code only in `rust/jazmin-c`, and nothing published yet.

## What it adds

Fourteen functions, beside the 20 for reading:

| For | Functions |
|---|---|
| Making keys and tokens | `jazmin_generate` |
| Giving secrets | `jazmin_secrets_new`, `jazmin_secrets_set`, `jazmin_secrets_free` |
| Columns from Arrow data | `jazmin_arrow_columns` |
| A new file, an append, an update | `jazmin_create`, `jazmin_append`, `jazmin_update` |
| What goes into it | `jazmin_writer_rows`, `jazmin_writer_file` |
| Its end | `jazmin_writer_finish`, `jazmin_writer_free` |
| Change files | `jazmin_write_changes`, `jazmin_apply_changes` |

## How it works, in short

1. **One kind of writer for all three.** `jazmin_create`, `jazmin_append` and `jazmin_update` each give a
   `jazmin_writer`. Rows and stored files are then given to it in the same way, and `jazmin_writer_finish` does the
   work and says what was done.
2. **Nothing happens to the file before `finish`.** A new file is written beside its place and put there when it is
   whole. Freeing a writer that was not finished gives up: a file that was there is as it was, and nothing is left.
3. **Secrets go in an object of their own, and the JSON names them.** See below.
4. **Rows are pushed a piece at a time,** as reading pulls them. The pieces of an Arrow stream may be cut anywhere.

## Secrets

Opening a file takes one key or password, so the reading functions have a parameter for each. Writing a shared file
takes many: an access key and perhaps an unlock token for each grant, and a password or a token for each lock. They sit
deep inside the options, which is where a secret must not be: JSON text is what programs log.

So the caller puts them in a `jazmin_secrets`, each under a name of its own choice, and the options give the name:

```c
jazmin_secrets_set(secrets, "doctor", "jza1-...", &error);
jazmin_secrets_set(secrets, "contract password", password, &error);
```

```json
{
  "access": { "partitionBy": "ward", "grants": [{ "key": "doctor", "rows": ["W1", "W2"] }] },
  "locks": [{ "id": "contract", "password": "contract password" }]
}
```

- The members that hold a secret elsewhere hold a name here: a grant's `key` and `unlockToken`, a lock's `password` and
  `unlockToken`, and each of `revoke`.
- A name that is not among the secrets is refused, and the message says which member it was and **not the name**: it may
  be a secret that was put there by mistake.
- The file's own key or password stays a parameter, as for reading.

## The header, as proposed (writing)

This draft compiles as C11 and as C++17, with the header that is there. Names may still change in the pull request that
builds it.

```c
typedef struct jazmin_secrets jazmin_secrets; /* keys, passwords and tokens, each under a name */
typedef struct jazmin_writer jazmin_writer;   /* a file being made or changed */

/* A new secret, as text. what: "key" (a file's key, jzk1-...), "accessKey" (jza1-..., of the owner key given),
   "unlockToken" (jzu1-..., for an online grant) or "fileUnlockToken" (jzf1-..., for a lock).
   owner_key is NULL but for "accessKey". */
jazmin_status jazmin_generate(const char *what, const char *owner_key, jazmin_buffer *out, jazmin_error **error);

jazmin_status jazmin_secrets_new(jazmin_secrets **out, jazmin_error **error);
/* Both texts are copied. A name that is there already is refused. */
jazmin_status jazmin_secrets_set(jazmin_secrets *secrets, const char *name, const char *value, jazmin_error **error);
void jazmin_secrets_free(jazmin_secrets *secrets);

/* The columns of a table made for Arrow data, as the JSON that jazmin_create takes, from the start of an Arrow IPC
   stream (its schema; more may follow). The caller may change them first: an index, a description, a mask. */
jazmin_status jazmin_arrow_columns(const uint8_t *data, size_t len, jazmin_buffer *out, jazmin_error **error);

/* A new file. key and password may be NULL: give one of them to encrypt it. secrets may be NULL.
   options: {"columns": [...]} for one table with no name, or {"tables": [{"name", "columns", "sortedBy"}]}; and
   "sortedBy", "metadata", "links", "access", "locks", "package", "shapes", "codec", "level", "chunkRows",
   "chunkBytes", "kdfIterations", "regroup", "compactIndexes". */
jazmin_status jazmin_create(const char *path, const char *key, const char *password, const jazmin_secrets *secrets,
                            const char *options_json, jazmin_writer **out, jazmin_error **error);

/* Rows added to a file, after its last version. The file's lock (<path>.lock) is held until the writer is freed.
   options: {"table", "delete", "keyColumns", "metadata", "removeFiles", "grants", "columns", "codec", "level",
   "chunkRows", "chunkBytes"}. */
jazmin_status jazmin_append(const char *path, const char *key, const char *password, const jazmin_secrets *secrets,
                            const char *options_json, jazmin_writer **out, jazmin_error **error);

/* A file written again with changes. The lock is held as for an append.
   options: {"tables": {"people": {"delete", "set", "where", "keyColumns", "sortedBy", "indexes", "columns", "masks",
   "unmask"}}, "addTables", "removeTables", "renameTables", "links", "metadata", "removeFiles", "package", "addShapes",
   "removeShapes", "grants", "revoke", "locks", "removeLocks", "codec", "level", "chunkRows", "chunkBytes",
   "compactIndexes"}; NULL writes it again as it is. */
jazmin_status jazmin_update(const char *path, const char *key, const char *password, const jazmin_secrets *secrets,
                            const char *options_json, jazmin_writer **out, jazmin_error **error);

/* A piece of an Arrow IPC stream with rows for a table, NULL for the first. The pieces may be cut anywhere, and the
   mark that ends the stream may be left out.
   how: "insert", or "upsert" in an append or an update, by the options' "keyColumns".
   Tables of a new file are written one after another, in any order: rows for a table that was left are refused. */
jazmin_status jazmin_writer_rows(jazmin_writer *writer, const char *table, const char *how, const uint8_t *data,
                                 size_t len, jazmin_error **error);

/* A file to store. file: {"path", "type", "groups", "actions", "pdf", "lock"}. Its bytes are data and len, or, when
   from_path is not NULL, those of that file on disk, which is read a block at a time. */
jazmin_status jazmin_writer_file(jazmin_writer *writer, const char *file_json, const uint8_t *data, size_t len,
                                 const char *from_path, jazmin_error **error);

/* Does the work, and gives what was done as JSON: [{"table", "rowCount", "inserted", "updated", "deleted"}], and for
   an append "appendCount" and "deletedRowCount" too. The writer takes nothing more, and is still to be freed. */
jazmin_status jazmin_writer_finish(jazmin_writer *writer, jazmin_buffer *out, jazmin_error **error);

/* Frees a writer. One that was not finished is given up: the file is as it was. */
void jazmin_writer_free(jazmin_writer *writer);

/* A change file (spec 7.9) with what the holder of this reader's key wants changed.
   changes: {"update": [{...}], "add": [{...}], "delete": [{...}]}, rows by column name. key and password are those the
   file was opened with, for a file that is not shared. */
jazmin_status jazmin_write_changes(const jazmin_reader *reader, const char *changes_json, const char *key,
                                   const char *password, jazmin_buffer *out, jazmin_error **error);

/* Applies one, and gives {"sender", "fileChanged", "updated", "added", "deleted", "conflicts", "refused"}.
   options: {"overwrite", "dryRun", "keyId", "receivedAt"}, or NULL. */
jazmin_status jazmin_apply_changes(const char *path, const uint8_t *change, size_t len, const char *key,
                                   const char *password, const char *options_json, jazmin_buffer *out,
                                   jazmin_error **error);
```

The names in the JSON are those of the JavaScript library, as for reading. The only difference is that a secret is
given by its name.

Values in JSON (`set`, and the rows of a change file) are as the spec's filters have them: a `decimal` and an `int` too
large for a JSON number as text, a `datetime` as ISO text, `binary` as Base64.

## What to know

- **Memory.** A new file holds about one chunk of rows, whatever its size (a `regroup` holds more, as its option says).
  An append or an update holds the rows it is given until `finish`: the core takes them as a list today. Add very many
  rows in several appends.
- **Errors.** After an error from `jazmin_writer_rows` or `jazmin_writer_finish`, the writer takes nothing more: some of
  the rows may be in it already. Free it, and the file is as it was. A file that `jazmin_writer_file` refuses is not
  stored, and the writer goes on.
- **Threads.** One writer, or one `jazmin_secrets`, is for one thread at a time. A writer copies the secrets it needs:
  they may be freed once it is made.
- **One writer at a time per file.** A second append or update of the same file fails while the first has the lock.
- **Wiping memory.** The library does not promise that a key is gone from memory once it is freed. The other libraries
  do not either.

## How it is proved

| Check | Where |
|---|---|
| The conformance suite's `write` level through the built library, its files then read by the JavaScript and .NET libraries | Linux (written and read), Windows and macOS (written) |
| Appends, updates and shared files with grants, locks, masks and limits: the same results as through the Python package, on the fixtures | all |
| Arrow streams made by pyarrow, cut at every byte of a small one | Linux |
| The C and the C++ program use every function, with warnings as errors | all |
| The memory checker: nothing leaked, also when a writer is given up half-way | Linux |
| A secret put in the JSON by mistake, in each place one could be: refused, and not in the message | all |
| A new file given up, or failed at each step: the old file is there, byte for byte, and nothing is beside it | all |
| Deliberate mistakes in the new code are caught by the tests | in the pull request |
| Time and memory beside the Python package's writing from Arrow, several runs | in the pull request |

## Steps

Each is one pull request.

1. **New files:** `jazmin_generate`, the secrets, `jazmin_arrow_columns`, `jazmin_create` and the four
   `jazmin_writer_...` functions. Done in two parts, to keep each pull request small enough to check:
   - **Built (2026-12-21):** files with no key, a key or a password: `columns`, `tables`, `sortedBy`, `metadata`,
     `links`, `codec`, `level`, `chunkRows`, `chunkBytes`, `kdfIterations`, `compactIndexes`. A column takes an
     `index` (a list of `sorted` and `trigram`).
   - **Built (2026-12-21, second part):** `access`, `locks`, `package`, `shapes`, `regroup`, and
     `jazmin_writer_file`. What the note above left open, as it was built:
     - A masked column has `mask` (`{"lock", "show", "rows"}`) in its column, as in the JavaScript library; a table
       of `tables` has its own `partitionBy` and `columnGroups`.
     - A grant's `expires` is a whole number of milliseconds since 1970, as `now` is when a file is opened. The
       JavaScript library's `expiresIn` and `mode` are not taken: an `unlockToken` makes a grant an online one.
     - `locks` is a list of `{"id", "password", "unlockToken", "iterations", "keyService"}`.
     - `jazmin_writer_file` also leaves the writer as it was when `from_path` can't be opened. After any other
       error that is not a refusal of the file (the disk is full, the file changed while it was read) the writer
       takes nothing more.
     - A stored file has no settings of its own for each group (the JavaScript library's `groupActions` and
       `page`): the core does not write them for a new file.
2. **Appends, updates and change files.** In parts, as step 1 was:
   - **Built (2026-12-21): appends,** `jazmin_append`. As it was built:
     - The lock is held until `jazmin_writer_finish` or `jazmin_writer_free`, whichever is first: the core gives it
       back when it has appended. A second append meanwhile is `JAZMIN_IO`, with the core's message.
     - The rows to insert and those to upsert are two Arrow streams, whose pieces may come in turn.
     - `jazmin_writer_file` keeps the file until the end: the core checks it with the rest, so one that can't be
       stored is refused by `jazmin_writer_finish`, and nothing is appended.
     - The result also has `expiredGrantsRemoved`.
   - **Built (2026-12-21): updates,** `jazmin_update`. As it was built:
     - Rows are given for any table of the file, by the name it has before the update, and to insert for the tables
       `addTables` adds, in any order; each table has its own two streams. They are held until the end, and so are
       the rows of an added table (the core could take those one at a time: not done).
     - `set` and `where` go together, and a value in `set` that is not of its column's type is refused when the
       file is opened, before anything is written. A member of an object that is not one of its fields is refused.
     - `masks` takes null for a mask to take away, as the JavaScript library does, and `unmask` lists such columns.
     - `revoke` is a list of names of secrets, as a grant's `key` is: an access key is never in the JSON.
     - A lock of `locks` may have `"online": true`: it goes on with the token it has.
     - The result has every table of the file as it is afterwards, with `rowCount`, `inserted`, `updated` and
       `deleted`.
     - A message from the core names an option as this interface has it (`removeTables` for the core's
       `remove_tables`); a name between quotes is the file's or the caller's, and stays. `jazmin_describe` gives
       `writtenAt`, as the other libraries do, not `modified`.
   - **Built (2026-12-21): change files,** `jazmin_write_changes` and `jazmin_apply_changes`, as above. As built:
     - The rows are of the table that the document's `edit` names. A column the table has not is given to the core
       as null, and the core refuses it, as it does a column the document does not let change.
     - A core message names a row by its key (`A row with id 1 is already there`): the key is the caller's own, and
       says which row of many is wrong. No other value is repeated.
     - In the result, a conflict's `key` is an object by column name, and `before`, `wanted` and `now` are as an
       export to JSON gives values (spec 10.1): a `decimal` is a number there, though it is given as text.
     - `receivedAt` is a whole number of milliseconds since 1970, as a grant's `expires` is.
     - A file shared with access keys takes NULL for `key` and `password` in `jazmin_write_changes`: the core
       seals with the submission key of the reader's access key.

Step 2 is done with this.

Then Java, as the plan says.

## Not in the first version

- **A new file made in memory** rather than at a path. It can be added later as one function.
- **Progress reports** for long updates, and stopping one half-way.
- **Rows for an append or an update without holding them in memory.** This is work in the core, and Python would gain
  from it too.

## Decisions for the owner

1. **Secrets in an object of their own, named in the JSON.** Recommended. Not chosen: secrets in the JSON, as it is the
   text programs log; and a function for each kind of grant and lock, which would need a new function for each new
   member.
2. **One kind of writer for a new file, an append and an update.** Recommended: there are fewer functions to
   learn, and the packages on top need one class.
3. **A new file takes its place only when it is whole.** Recommended. The Python package and the JavaScript and .NET
   libraries write a new file straight to its path, so a file that was there is lost when the writing fails half-way.
   Whether they should change too is a question of its own.
4. **Rows of an append or an update held in memory for now.** Recommended: it is what the core does, and the header
   does not change when the core gets better.
