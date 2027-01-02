# JAZMIN User Guide

**JAZMIN** (Javascript Secure Zipped Multi Index Notation) is a file format and
library for storing lists of records, the kind of data you would normally put
in a JSON array, a CSV file or a database export. A JAZMIN file is:

- **Small:** compressed, with column names stored once. Typically about 9×
  smaller than the same data as JSON.
- **Fast to search:** built-in indexes find matching records without loading
  the whole file.
- **Optionally encrypted:** every part is protected with AES-256 under one key
  or password.
- **Convertible:** it turns into JSON, CSV or XML and back, with one call.

Libraries are available for **JavaScript/TypeScript (Node.js)** and **.NET**.
They read and write exactly the same files. A **Python** package reads and writes them ([section 27](#27-python-guide)),
and so does a **Java** library ([section 29](#29-java-reading-and-writing)). A **Go** module reads them
([section 30](#30-go-reading); writing comes later).

> Every example in this guide is taken from code that runs:
> [js/examples/quickstart.mjs](../js/examples/quickstart.mjs),
> [js/examples/typescript/quickstart.ts](../js/examples/typescript/quickstart.ts),
> [dotnet/samples/Jazmin.Samples/Program.cs](../dotnet/samples/Jazmin.Samples/Program.cs),
> [python/examples/quickstart.py](../python/examples/quickstart.py), and for Java
> [java/examples/Quickstart.java](../java/examples/Quickstart.java) and
> [java/examples/Write.java](../java/examples/Write.java).

## Contents

1. [When to use JAZMIN (and when not to)](#1-when-to-use-jazmin-and-when-not-to)
2. [Installation](#2-installation)
3. [Core concepts](#3-core-concepts)
4. [JavaScript guide](#4-javascript-guide)
5. [TypeScript guide](#5-typescript-guide)
6. [.NET guide](#6-net-guide)
7. [Migrating from Newtonsoft.Json](#7-migrating-from-newtonsoftjson)
8. [Querying: filters, GraphQL and LINQ](#8-querying-filters-graphql-and-linq)
9. [Performance and benchmarks](#9-performance-and-benchmarks)
10. [Security guide](#10-security-guide)
11. [Converting to and from JSON, CSV and XML](#11-converting-to-and-from-json-csv-and-xml)
12. [Errors and troubleshooting](#12-errors-and-troubleshooting)
13. [Limits](#13-limits)
14. [Recipe: one large file, processed section by section](#14-recipe-one-large-file-processed-section-by-section)
15. [Access control: one file, many keys](#15-access-control-one-file-many-keys)
16. [Updating files](#16-updating-files)
17. [Appending: fast, frequent changes](#17-appending-fast-frequent-changes)
18. [Time-limited access](#18-time-limited-access)
19. [Embedded files](#19-embedded-files)
20. [Speed and memory: practical recipes](#20-speed-and-memory-practical-recipes)
21. [Export shapes: nested JSON and XML](#21-export-shapes-nested-json-and-xml)
22. [Async: servers and streaming sources](#22-async-servers-and-streaming-sources)
23. [Several tables in one file](#23-several-tables-in-one-file)
24. [The viewer: open .jzm files in a browser](#24-the-viewer-open-jzm-files-in-a-browser)
25. [The command-line tool](#25-the-command-line-tool)
26. [Publisher signatures: who published a file](#26-publisher-signatures-who-published-a-file)
27. [Python guide](#27-python-guide)
28. [Reading from C](#28-reading-from-c)
29. [Java: reading and writing](#29-java-reading-and-writing)
30. [Go: reading](#30-go-reading)
31. [Go: writing](#31-go-writing)

---

## 1. When to use JAZMIN (and when not to)

**Use JAZMIN for:**

- large data exports, archives, caches and data handed between systems;
- **one large file processed a section at a time**, for example one PDF per client statement (see [section 14](#14-recipe-one-large-file-processed-section-by-section));
- files where you need one record, or a filtered subset, without loading everything;
- data that must be encrypted at rest;
- **one file shared by many people who may each see only part of it** (see [section 15](#15-access-control-one-file-many-keys));
- replacing a "JSON file + gzip + separate encryption step" pipeline with one format.

**Keep using JSON for:**

- small API request/response bodies that browsers or third parties read directly;
- configuration files and anything people edit by hand;
- payloads of a few hundred bytes (JAZMIN adds about 300 bytes of fixed overhead).

**Consider Parquet for** analytics that aggregate whole columns across billions
of rows.

## 2. Installation

**JavaScript / TypeScript** (Node.js 22.23.4, 24.22.1 or 26.15.1 or later, no runtime dependencies). On Node.js 26,
26.15.1 fixes a critical flaw in `JSON.parse` (CVE-2026-143945) that the JSON text in a file could reach; 22 and 24 do
not have it. Releases before 22.23.4, 24.22.1 and 26.12.1, and all of 20.x, 23.x and 25.x, have a flaw in their Brotli
decoder (CVE-2026-111497): on them the library refuses to read Brotli-compressed sections, and says to update. Set `JAZMIN_ALLOW_BROTLI=1` only if your build
has the fix backported. Change files and submissions that use Brotli are refused on every release (JAZMIN never writes
them with it).

```bash
npm install @smithsoft-studios/jazmin
```

```js
import { open, write } from '@smithsoft-studios/jazmin';
```

**.NET** (.NET 10.0.14 or later, no third-party dependencies): Earlier .NET 10 releases, and .NET 11 previews before
RC3, have a flaw in their Brotli decoder (CVE-2026-111497). The library refuses Brotli-compressed sections before they
reach that decoder; deflate and uncompressed files are unaffected. Update the deployed runtime to 10.0.14 or later
(SDK 10.0.114 or 10.0.403) before reading Brotli files; self-contained and NativeAOT apps are rebuilt with it.

```bash
dotnet add package Jazmin
```

**Python** (3.9 or later; reads and writes files, see [section 27](#27-python-guide)). Ready-built for Linux, Windows
and macOS, so nothing is compiled on install:

```bash
pip install jazmin
```

**Java** (22 or later, no other library; reads and writes files, see [section 29](#29-java-reading-and-writing)).
On Maven Central, with the format's core inside the jar for Linux, macOS and Windows. Start Java with
`--enable-native-access=ALL-UNNAMED`.

```xml
<dependency>
  <groupId>za.co.smithsoft</groupId>
  <artifactId>jazmin</artifactId>
  <version>0.2.0</version>
</dependency>
```

To use the code in this repository instead, run `npm install ../path/to/JSZMIN/js`,
or add `<ProjectReference Include="..\path\to\JSZMIN\dotnet\src\Jazmin\Jazmin.csproj" />`.

## 3. Core concepts

### 3.1 What is inside a file

```
Catalog ─┬─ header         : the table and its columns (name, type, nullable, description, attributes)
         ├─ metadata       : your own key/value information (source, owner, export date...)
         ├─ directories    : where each chunk is, with min/max statistics per column
         ├─ indexes        : sorted and trigram indexes for fast lookups
         └─ keyring        : extra secrets for unlocking sections (encrypted files only)
Data    ─── chunks of rows : stored column by column, typed, binary and compressed
```

The data is split into **chunks**, 4,096 rows each by default. Each chunk is
compressed, and optionally encrypted, separately. To read row 765,432 the
library opens only the chunk that contains it. Inside a chunk each column is
stored on its own, so a query decodes only the columns it uses. With a
filter, it decodes the filter's columns first. It decodes the columns it
returns only for chunks with matching rows, and makes their text, decimal,
json and binary values only for the matching rows.

The catalog is physically stored at the *end* of the file, so writers can
stream millions of rows without holding them in memory. It uses the Protocol
Buffers format ([`spec/jazmin.proto`](../spec/jazmin.proto)), so standard tools
can read a decrypted header.

### 3.2 Column types

| JAZMIN type | JavaScript value | .NET value | Notes |
|---|---|---|---|
| `bool` | `boolean` | `bool` | |
| `int` | `number` (or `bigint` beyond ±2^53) | `long` | 64-bit signed |
| `float` | `number` | `double` | 64-bit IEEE 754 |
| `decimal` | `string` such as `"1520.75"` | `string` in rows; `decimal` on your classes | Exact; never rounded. Compared by value: `12.5` equals `12.50` |
| `string` | `string` | `string` | UTF-8 |
| `datetime` | `Date` | `DateTime` (UTC) | Millisecond precision; the years 1 to 9999 (`0001-01-01` to `9999-12-31`, UTC). A value outside that range is refused |
| `binary` | `Buffer` | `byte[]` | |
| `json` | any JSON value | `JsonNode` | For nested objects and arrays |
| `list` | array of its items | `List<T>`, `T[]` | Items of one type, stored as columns (nested columns: 4.2, 6.2). Needs JAZMIN 1.4 to read |
| `object` | object with every field | your classes | Named fields, each stored as a column (4.2, 6.2). Needs JAZMIN 1.4 to read |

Every column has a name, a type, `nullable` (default true), and an optional
`description` and `attributes` (a free-form object, for example
`{ "unit": "kPa" }`).

### 3.3 Indexes

| Index | Speeds up | Allowed on |
|---|---|---|
| `sorted` | `eq`, `in`, `gt`, `gte`, `lt`, `lte`, `startsWith`, `isNull` | bool, int, float, decimal, string, datetime |
| `trigram` | `contains`, `icontains` | string |

Indexes make the file somewhat larger (about 20–30% for three indexed
columns) and writing slower. Add them only to columns you search on.
Without indexes, the library still skips chunks whose min/max statistics
rule them out, for the fields inside nested columns too (8.1).

A `sorted` index is stored in pages of about 64 KiB. For a column with
millions of different account numbers, a lookup reads a small directory and
one page, rather than the whole index. A small index is a single page.

A `sorted` index on the first `sortedBy` column is not written: chunk
statistics already find its values.

**Compact indexes** (`compactIndexes: true`, .NET `CompactIndexes = true`)
store each key as its difference from the previous one (text: only the part
after what it shares with the previous key). Indexes on whole numbers and
dates become much smaller, and lookups are as fast or faster: there is less
to read and decompress.

```js
write('accounts.jzm', rows, { columns, compactIndexes: true });
update('accounts.jzm', { compactIndexes: false }); // back to what every reader reads
```

```python
jazmin.write("accounts.jzm", columns, rows, indexes=[("account", "sorted")], compact_indexes=True)  # since 0.5.0
```

```csharp
using var writer = JazminWriter.Create(path, columns, new JazminWriteOptions { CompactIndexes = true });
JazminFile.Update(path, new JazminUpdate { CompactIndexes = false });
```

- **Who can read them:** JAZMIN 1.2 and later, in Node, .NET and the
  browser. Readers before 1.2 refuse such a file with a clear message that
  names the feature (`index-deltas`). Use them once every reader of your
  files is on 1.2.
- **Which features a file needs:** `reader.readerFeatures` (.NET
  `reader.ReaderFeatures`, the browser reader's `readerFeatures`, and
  `jazmin inspect`) lists them: `index-deltas` for compact indexes,
  `nested-columns` for nested columns (1.4 and later), and nothing for files
  every 1.x release reads.
- **Default:** off until 2.0, so new files stay readable by 1.0 and 1.1.
- **Appends** keep the file's choice; `update()` and `compact()` keep it
  unless you pass the option.
- **Measured** on 200,000 rows with indexes on an id, a code and a date: the
  file is 1.8 MB instead of 4.5 MB, and lookups took 5–16% less time. On the
  proposals benchmark (200,000 transactions, sorted by time) the indexes
  are 2.4 MB instead of 3.4 MB: a unique random reference code can't be
  stored in less space.

### 3.4 Encryption in one paragraph

You supply either a **key** or a **password**:

- **Key:** 32 random bytes, written as text like `jzk1-oBn_xyc...`. The
  text includes a checksum, so a mistyped key is reported as a typo rather
  than as wrong data.
- **Password:** turned into a key with PBKDF2, a deliberately slow
  password-to-key function.

The key unlocks the header. The header holds extra secrets which, *combined
with your key*, unlock each chunk and index with its own unique key.
Everything is authenticated, so tampering is detected: in each part of the
file when it is read, and in the whole file with `reader.verify()` (17.6).

---

## 4. JavaScript guide

```js
import { JAZMIN, JazminKey, JazminWriter, open, write, toJSON, toCSV, exportFile, fromCSV } from '@smithsoft-studios/jazmin';
```

### 4.1 The JSON-like one-liners

```js
const bytes = JAZMIN.stringify([{ id: 1, name: 'Ann' }, { id: 2, name: 'Bob' }]); // Buffer
const rows  = JAZMIN.parse(bytes);                                                 // [{ id: 1, name: 'Ann' }, ...]
```

The schema is inferred from the data:

- whole numbers become `int` and other numbers `float`;
- objects and arrays become `json`;
- a column becomes nullable if any row leaves it out.

### 4.2 Writing with a schema, indexes, metadata and encryption

```js
const key = JazminKey.generate();          // store key.export() in your secret manager

write('customers.jzm', customers, {
  columns: [
    { name: 'id',      type: 'int',      nullable: false, index: 'sorted', description: 'Customer number' },
    { name: 'name',    type: 'string',   index: ['sorted', 'trigram'] },
    { name: 'country', type: 'string',   index: 'sorted' },
    { name: 'balance', type: 'decimal' },
    { name: 'joined',  type: 'datetime' },
  ],
  metadata: { source: 'crm', exportedBy: 'nightly-job' },
  key,                                     // or: password: '...'
  codec: 'brotli',                         // 'deflate' (default), 'brotli' (smaller), 'none'
});
```

Pass `null` instead of a path to get a `Buffer` back. Rows are validated:

- a wrong type, a misspelt column name, or `null` in a non-nullable column
  throws a `JazminValidationError` that names the row and column;
- when writing to a path, a failed `write()` deletes the half-written file, and a file that was at the path
  stays as it was.

**Writing over a file.** Where a file is at the path already, the new one is written beside it
(`customers.jzm.<12 hex digits>.tmp`, in the same folder) and takes its place in one step when it is whole. A write
that is refused at a row, or whose rows end in an error, leaves the file that was there byte for byte; a reader that
has it open keeps reading the file it opened; and a file can be written again from its own rows. This holds for
`write`, `writeAsync`, `JazminWriter`, the importers (`fromCSV`, `importCSVFile` and the others) and `jazmin
convert`; in .NET for `JazminWriter.Create`, `JazminConvert.FromCsvFile`, `FromJsonFile` and `FromXmlFile`, and
`JazminSerializer.Serialize(path, value)`; in Python for `jazmin.write`, `jazmin.Writer`, `from_csv` and
`import_csv_file`. The C library and the Java library have always written a new file this way. Good to know:

- The file keeps what protects it (JavaScript and .NET, since 1.8.11): its permissions, its
  owner and its group, its extended access list on Linux, and its access list on Windows. While it is written the
  new file is its writer's alone (mode 600). This holds for every call that puts a new version in a file's place:
  a write or an export over a file, `update`, `compact` and the calls that change keys. Python, C and Java
  do it in the way JavaScript does, on Linux, macOS and Windows (what differs on Windows is below). Every library
  gives all of it to the open file
  that was written, and takes it from the open file that was read, never by a name: a call is refused, and the
  file is as it was, where another file was put under the name of its file beside meanwhile. JavaScript and .NET
  do it in different ways, since Node has no call for an access list and .NET has. JavaScript:
  - **Linux and macOS:** the new file is given the owner and group of the file that was there, then its
    permissions. Root can give any; another user can give a group they are in. Where the owner cannot be given
    (a file of someone else, changed by a member of its group; or, in a container that maps only some users, an
    owner the system has no number for), the new version is written into the file that is there, which stays the
    same file.
  - **Linux, extended access lists** (the entries of `setfacl`): Node has no call that reads or gives one, so at each
    replace the library asks the system's `getfacl` (in `/usr/bin` or `/bin`, never one found by `PATH`) whether the
    file and the new file beside it have the same list. The tool is handed the two open files, so it tells of these
    very files, also in a process that gave up root after it started. They nearly always have the same list, and the
    file is replaced in one step. Where they differ (the file has entries of its own, or its folder gives new files
    entries that the file has not), the new version is written into the file. Without `getfacl` the system's `ls` tells
    only whether a file has an extended list: where either has one, the new version is written into the file. Where
    neither tool tells (the `ls` of Alpine does not, and an image with no tools or no `/proc` has none), the file is
    replaced in one step as before, and an extended list is **not** kept: install the `acl` package where files have
    such lists. On macOS extended lists are not looked at yet.
  - **Windows:** Node has no call that keeps an access list, so at each replace the library asks the system's
    `icacls` whether the file's list is the one a new file gets in that folder. It asks when the file beside is
    made, before a byte is written to it. The lists nearly always are the same, and the file is replaced in one
    step, as before. The file beside is opened with nothing shared: no other program opens, moves or removes it
    while it is written, whatever list it has. A file with a list of its own has its file beside closed to all but
    its owner as well, and the new version is then written into the file; where `icacls` cannot be run, the new
    version is written into the file too. The path may be written with forward slashes, or from the working
    folder. A read-only file is read-only after it. The
    file's owner is not kept on Windows yet where the file is replaced in one step: it becomes the account that
    made the change (the access list says who may read and write, and that is kept).
  - **Python, C and Java on Windows** ask `icacls` as JavaScript does, and twice: when the file beside is made,
    and again when the new version is whole, so a list given to the file meanwhile is kept. The file is held open
    while its new version is made: it is not moved or removed meanwhile, and a program that opens it and lets no
    other program write it (`File.OpenRead` of .NET does) is refused until the call ends. The readers of the
    JAZMIN libraries share the file, and are not refused. A new version that is written into the file goes through
    that open file. Where it cannot be written (a read-only file, or one that another program lets no one write),
    the call is refused and the file is as it was. It costs two runs of `icacls` for each replace, about 35 ms
    as measured (the change log has the figures).
  - **What it costs:** one program is started for each replace: 20 to 25 ms on Windows (two for a file with a
    list of its own) and 1 to 2 ms on Linux (more in a process that holds much memory), as measured for the
    change log. `append` (section 17) replaces
    no file and starts none.
  - **.NET** asks the system itself and starts no program, so it costs next to nothing (the change log has the
    figures), and a file with a list of its own is replaced in one step too. It reads what protects the file
    when the new version is whole, through the file it opened to read, so a change made meanwhile is kept.
    - **Linux:** the new file is given the owner and group of the file that was there, its extended access list
      (or the list its folder gave it is taken off), then its permissions, and takes the place in one step.
      Where the owner cannot be given (a file of someone else, changed by a member of its group), the new
      version is written into the file that is there.
    - **Windows:** the file beside is given the file's access list when it is made, and again when it takes
      the place, through the open file, which no other program can open, move or remove meanwhile. The owner
      is given too where the account may give it; elsewhere the new file is its maker's.
      Where the list cannot be given whole (a file that was moved keeps entries of the folder it came from; an
      account may write a file and not change its list), the file beside is closed to all but the account that
      writes it, and the new version is written into the file.
    - **macOS:** the new file is given the owner and group of the file that was there, then its permissions,
      through the open file, and takes the place in one step. Where the owner cannot be given, the new version
      is written into the file that is there: it is opened by its name, and written only if it is the file that
      was read. Extended lists are not looked at yet.
  - **Python, C and Java** (Linux and macOS) give the owner and group, then the permissions, as the open file
    that was read has them when the new version is whole: a change made meanwhile is kept. On Linux `getfacl`
    (or `ls`) is handed the two open files, and where their extended lists differ the new version is written
    into the file: Linux opens that file through the open file, so a system with no `/proc` refuses the call
    there and leaves the file as it was. A program that gave up root after it started may not open its own
    files through `/proc`: there the lists are not told, as where no tool tells. In C and Java a file that
    the user may neither read nor write to is not replaced (the system's error says so), and what is at the
    path and is no file (a pipe, a device) is not opened: the new file that takes its place is its writer's
    alone. On macOS extended lists are not looked at yet.
  - **Written into the file** is not one step. A reader that has the file open is given an error and not rows
    of a mix; a program that is stopped during it leaves a file that is not whole, with the whole new version
    beside it. If it fails part way, the error names that file (`customers.jzm.<12 hex digits>.new`): put it in
    the file's place. On Windows the .NET library does not write into a file that another program holds open
    against writing: the error says to close that program, or to use `Append`. While its bytes are written into
    the file, the file beside is its writer's alone. A symbolic link at the path is followed for this only where
    the link is the writer's own: where another user made the link, the call is refused (`Cannot replace <path>:
    it is a symbolic link made by another user ...`) and the file it leads to is as it was; give the path of the
    file itself. Where the file itself cannot be written either (it is read-only, or not the user's to write),
    the call is refused with an error that names the file, and the file is as it was.
- A symbolic link at the path stays, and the file it names is replaced. Another name for the same file (a hard
  link) keeps the old file.
- For the time of the write the folder holds both files, so the disk needs room for both. A program that is
  stopped part way (a crash, a power cut) leaves the `.tmp` file, which can be deleted: the file at the path is
  the one that was there, whole.
- A file that may not be written to is refused by the system, as before. On Windows, a file that another program
  holds open without letting it be renamed is refused too (`Cannot replace …: another program has it open`), and
  stays as it was; before, the JavaScript and Python libraries wrote it over under that program. JAZMIN's own
  readers let it be replaced.
- The path itself is written to, as before, where nothing is at it, where the file there holds nothing, where the
  folder takes no new file (you may write the file but not make one beside it), and where what is there is no file
  (a device, a pipe). A file made there is deleted when the write fails; a device or a pipe is never deleted.

**Nested columns (opt-in).** A `list` column holds arrays of items of one
type (its `item`); an `object` column holds objects with named `fields`. Each
field is stored as a column is, instead of as JSON text: numbers as numbers,
and repeated text once per chunk. Lists and objects can hold each other, up
to 64 levels deep.

```js
write('companies.jzm', companies, {
  columns: [
    { name: 'id', type: 'int', nullable: false },
    {
      name: 'departments', type: 'list', item: {
        type: 'object', fields: [
          { name: 'name', type: 'string' },
          { name: 'budget', type: 'decimal' },
          { name: 'staff', type: 'list', item: { type: 'string', nullable: false } },
        ],
      },
    },
  ],
});
[...open('companies.jzm').find({ id: 1 })][0].departments;
// [{ name: 'Sales', budget: '1200.50', staff: ['Ann', 'Ben'] }, ...]
```

Measured on 5,000 companies, each with departments, employees and projects
(Node.js 24; peak memory of each step in its own process):

| | JSON columns | Nested columns |
|---|---|---|
| File size | 4.32 MB | 2.64 MB |
| Write | 1,327 ms | 604 ms |
| Read every company | 385 ms, 584 MB peak | 227 ms, 504 MB peak |
| A report over 6 nested fields | 495 ms | 345 ms |
| Open the file and read one company | 0.84 ms, 88 MB peak | 0.97 ms, 76 MB peak |

Good to know:

- **Values read back in the forms of their types:** `Date` for datetimes,
  `Buffer` for binary, text for decimals, `bigint` beyond ±2^53, and every
  field present (`null` when it was missing). JSON, CSV and XML output write
  them as JSON.
- **JSON from elsewhere can be written as it is:** fields also take ISO date
  text, decimals as numbers, binary as base64 text, and `"NaN"` /
  `"Infinity"` for floats.
- **A bad value refuses its row whole,** wherever it is, and the error names
  where: `Column 'departments[].budget': ...`. The rows before and after
  are written.
- **Objects can gain fields.** `append()` and `update()` take the grown
  definitions in `columns`, with new fields at the end of their objects
  (fields that may be null); rows written before read them as `null`:

  ```js
  append('companies.jzm', { insert: newRows, columns: [departmentsWithHeadcount] });
  ```

  Removing, renaming or retyping a field needs the file written again.
- Nested columns can't be indexed or sorted by. Filters check them with
  `any`, `all` and `match` (8.1).
- The browser reader and writer (section 24) and the viewer read and write
  them too. Files with nested columns need JAZMIN 1.4 or later; earlier
  versions refuse them, never misread them.

### 4.3 Reading and querying

```js
const reader = open('customers.jzm', { key: key.export() });   // reads only the header

reader.columns;     // [{ name: 'id', type: 'int', nullable: false, description: 'Customer number' }, ...]
reader.metadata;    // { source: 'crm', exportedBy: 'nightly-job' }
reader.rowCount;    // 3
reader.kdfIterations;  // the PBKDF2 rounds of a password-protected file; undefined for any other file
// (Python: reader.kdf_iterations; .NET: reader.KdfIterations; Java: reader.describe().kdfIterations(); C: "kdfIterations" in jazmin_describe)

for (const row of reader.find({ country: 'ZA', name: { icontains: 'ndlovu' } })) {
  console.log(row);  // { id: 3, name: 'Thabo Ndlovu', country: 'ZA', balance: '0.00', joined: 2025-06-07T00:00:00.000Z }
}

reader.get(1);                                      // row by position (many? sort them first: section 9.9)
reader.count({ country: 'ZA' });                    // 2 (reads as little as it can: section 9.10)
reader.columnArrays(null, { select: ['balance'] });  // { rowCount, values: { balance: Float64Array }, nulls } (section 9.11)
reader.explain({ id: 3 });                          // { strategy: 'index', candidateRows: 1 }
reader.explain({ id: 3 }, { analyze: true });       // ... plus rows, bytesRead, chunksRead, ... (section 9.6)
[...reader.rows({ offset: 1, limit: 1 })];          // paging
[...reader.find({ id: { gte: 2 } }, { select: ['id', 'name'] })];  // projection
reader.close();
```

`find()` and `rows()` are **generators**: rows are produced one at a time and
only one chunk is held in memory. Use `for...of` to stream, or `[...]` to
collect.

`select` names each column once, in the order you want them in a row. A name
that is not a column, and a column named twice (`select: ['id', 'name',
'id']`), are refused with a validation error (`Column 'id' is in select more
than once`): by every library (JavaScript, .NET, Python, C, Java and the
browser reader), and however the rows are asked for: rows, column arrays, an
Arrow stream, and exports to JSON, CSV and XML. Releases up to 1.8.10 (Python
0.6.0, Java 0.1.0) answered such a `select`, each library in its own way.

**The file's schema as JSON Schema.** `reader.jsonSchema()` returns a JSON Schema
(draft 2020-12) describing one row of the reader's table, nested list and object
columns included (spec 5.4):

```js
const reader = open('customers.jzm');
reader.jsonSchema();
// {
//   $schema: 'https://json-schema.org/draft/2020-12/schema',
//   type: 'object',
//   properties: {
//     id: { type: 'integer' },                               // non-nullable
//     name: { type: ['string', 'null'] },                    // nullable -> null added to the type
//     joined: { type: ['string', 'null'], format: 'date-time' },
//     blob: { type: ['string', 'null'], contentEncoding: 'base64' },
//     extra: {},                                             // json: any value
//   },
//   required: ['id'],                                         // the non-nullable columns
//   additionalProperties: false,
// }
```

The type mapping is `bool`→`boolean`, `int`→`integer`, `float`/`decimal`→`number`
(a `float` that is not finite reads as null, so null is added to its type),
`string`→`string`, `datetime`→`{ string, "date-time" }`, `binary`→`{ string, base64 }`,
`json`→any; a `list` is an `array` with `items`, an `object` is an `object` with its
`properties`, `required` (all its fields) and `additionalProperties: false`. For a
multi-table file it describes the open table; `reader.openTable(name).jsonSchema()`
covers the others.

The .NET library gives the **same** schema from `reader.JsonSchema()` (a
`System.Text.Json.Nodes.JsonObject`), byte-for-byte for every file. From the command
line, `jazmin schema file.jzm [--table name]` prints it:

```sh
jazmin schema customers.jzm                 # the open table as a JSON Schema
jazmin schema sales.jzm --table line_items  # another table of a multi-table file
```

The Rust core, Python, C and Java give the **same** schema, byte-for-byte for every
file. It is derived from the columns the key can see — no row is read:

```python
reader.json_schema()                          # Python: a dict (the open table)
reader.table("line_items").json_schema()      # another table of a multi-table file
```

```rust
let schema = reader.table(None)?.json_schema();   // Rust core: a jazmin::Json object
```

```java
Map<String, Object> schema = reader.jsonSchema(null);           // Java: the first table
Map<String, Object> items  = reader.jsonSchema("line_items");   // a named table
```

```c
/* C: JSON text, freed by jazmin_buffer_free; table may be NULL for the first. */
jazmin_json_schema(reader, "line_items", &buffer, &error);
```

**Generate code from a file (`--as cs|ts`).** The same command turns a table's
columns into C# classes (for the .NET library's `Query<T>` / `DeserializeObject<T>`)
or TypeScript interfaces (for what `find()` returns):

```sh
jazmin schema customers.jzm --as cs   # C# classes
jazmin schema customers.jzm --as ts   # TypeScript interfaces
```

C# maps `int`→`long`, `decimal`→`decimal`, `datetime`→`DateTime`, `binary`→`byte[]`,
`bool`→`bool`, `float`→`double`, `string`→`string`, `json`→`JsonNode?`; a nullable
column is `T?`, a nested `object` becomes its own class and a `list` an
`IReadOnlyList<...>`. The property is the PascalCase of the column, with a
`[JazminProperty("<col>")]` only where that name would not bind (e.g. `first_name`):

```csharp
namespace Jazmin.Generated;

public class Row
{
    public long Id { get; set; }

    [JazminProperty("first_name")]
    public string? FirstName { get; set; }

    public DateTime? Joined { get; set; }
}
```

TypeScript uses the types the reader returns — `int`→`number | bigint`,
`decimal`→`string`, `datetime`→`Date`, `binary`→`Uint8Array`, `json`→`unknown` — a
nullable column adds `| null`, and a non-identifier column name is quoted:

```ts
export interface Row {
  id: number | bigint;
  first_name: string | null;
  joined: Date | null;
}
```

The top type is named after the table (an unnamed table's is `Row`; `--name`
overrides it), and `--namespace` sets the C# namespace (default `Jazmin.Generated`).
Code generation is the JavaScript CLI only (there is no .NET CLI); the types are
derived from the file's columns, so nothing is written to it.

### 4.4 Streaming very large data

```js
const writer = new JazminWriter('big.jzm', {
  columns: [{ name: 'id', type: 'int', nullable: false, index: 'sorted' }, { name: 'reading', type: 'float' }],
  codec: 'brotli',
});
for (let i = 0; i < 1_000_000; i++) writer.writeRow({ id: i, reading: Math.sin(i / 1000) });
writer.finish();   // writes indexes, header and trailer - required

const r = open('big.jzm');
[...r.find({ id: 765432 })];  // reads one chunk, not one million rows
```

Memory while writing is one chunk plus the index lists.

### 4.5 Converting

```js
toJSON(reader, { pretty: true, omitNulls: true, filter: { country: 'ZA' }, select: ['id', 'name'] });
toCSV(reader);
toXML(reader);
exportFile(reader, 'csv', 'customers.csv');          // streams to disk

fromJSON(jsonText, 'customers.jzm', { indexes: { id: 'sorted' } });
fromCSV(csvText, 'customers.jzm', { inferTypes: true });
fromXML(xmlText, null);                              // -> Buffer
```

`exportFile` makes its file when the export has text for it. An export that is refused before then (a `select` or
a filter that names no column, a shape the table does not fit) throws, makes no file, and leaves a file that was at
the path as it was.

**An export over a file.** Where a file with something in it is at the path, the export is written beside it
(`customers.csv.<12 hex digits>.tmp`, in the same folder) and takes its place in one step when it is whole, as a
new `.jzm` file does (section 4.2). An export that fails part way (a damaged chunk, a full disk) throws and leaves
the file that was there as it was; where no file was, it leaves none. So after an export the path has a whole
export or what it had before, never part of one. Up to 1.8.10 the part that was written stayed at the path, and a
CSV of part of the rows reads as a whole file. Python's `to_csv(path)` does the same (section 27.11).

Good to know:

- The four points of "Writing over a file" in section 4.2 hold here too: room for both files, another name for the
  same file (a hard link) keeps the old one, a symbolic link stays a link, and on Windows a file that another
  program holds open without letting it be renamed is refused.
- The export is put on storage before it takes the place of a file, so a power failure leaves one of the two.
- A pipe or a device at the path (`/dev/stdout`, a named pipe) is written to as it is, and is never removed.

### 4.6 Errors

All errors extend `JazminError`:

| Error | Meaning |
|---|---|
| `JazminValidationError` | Bad data, schema, filter or options passed in by your code |
| `JazminKeyError` | Missing, mistyped or wrong key/password, or tampered encrypted data |
| `JazminFormatError` | Not a JAZMIN file, truncated, corrupted, or an unsupported version |

---

## 5. TypeScript guide

The package ships type definitions (`src/index.d.ts`), so no `@types`
package is needed.

```ts
import { JAZMIN, JazminKey, JazminKeyError, open, write, toCSV, type Filter, type JazminColumnInput } from '@smithsoft-studios/jazmin';

interface Customer { id: number; name: string; country: string | null; joined: Date; }

const columns: JazminColumnInput[] = [
  { name: 'id', type: 'int', nullable: false, index: 'sorted', description: 'Customer number' },
  { name: 'name', type: 'string', index: ['sorted', 'trigram'] },
  { name: 'country', type: 'string', index: 'sorted' },
  { name: 'joined', type: 'datetime' },
];

const key = JazminKey.generate();
write('customers.jzm', customers as unknown as Record<string, unknown>[], { columns, key });

const reader = open('customers.jzm', { key: key.export() });
const where: Filter = { country: 'ZA', name: { icontains: 'john' } };   // type-checked filter
for (const row of reader.find(where, { select: ['id', 'name'] })) {
  const id = row.id as number;     // rows are Record<string, JazminValue>
}

try {
  open('customers.jzm', { key: JazminKey.generate() });
} catch (e) {
  if (e instanceof JazminKeyError) console.log('wrong key rejected');
}
```

To get typed rows, wrap the reader once:

```ts
function* typed<T>(rows: Iterable<Record<string, unknown>>): Generator<T> {
  for (const row of rows) yield row as T;
}
for (const c of typed<Customer>(reader.find({ country: 'ZA' }))) console.log(c.name);
```

---

## 6. .NET guide

```csharp
using Jazmin;
using Jazmin.Query;
using Jazmin.Serialization;
```

### 6.1 One-liners (the Newtonsoft way)

```csharp
byte[] bytes = JazminConvert.SerializeObject(customers);
List<Customer> back = JazminConvert.DeserializeObject<List<Customer>>(bytes)!;
Customer first     = JazminConvert.DeserializeObject<Customer>(bytes)!;      // first row
Customer[] array   = JazminConvert.DeserializeObject<Customer[]>(bytes)!;
List<JazminRow> raw = JazminConvert.DeserializeObject(bytes);               // untyped
```

These also work:

- serializing a `List<Dictionary<string, object?>>`;
- deserializing to `Dictionary<string, object?>`, `JsonObject` or `JazminRow`;
- records and immutable classes, which are matched through their constructor.

### 6.2 Shaping the schema with attributes

```csharp
public class Customer
{
    [JazminIndex]                                                     // sorted index
    public int Id { get; set; }

    [JazminIndex(JazminIndexKind.Sorted, JazminIndexKind.Trigram)]
    [Description("Full name")]                                        // System.ComponentModel
    public string Name { get; set; } = "";

    [JazminProperty("country_code", Description = "ISO 3166 alpha-2")]
    public string? Country { get; set; }

    public Tier Tier { get; set; }            // enums are stored as their names
    public decimal Balance { get; set; }      // exact
    public DateTime Joined { get; set; }
    public List<string> Tags { get; set; } = new();   // stored in a json column

    [JazminIgnore]                            // or System.Text.Json [JsonIgnore]
    public string? PasswordHash { get; set; }
}
```

How .NET property types map to columns:

| .NET property type | Column type |
|---|---|
| `bool` | `bool` |
| integer types | `int` |
| `float`, `double` | `float` |
| `decimal` | `decimal` |
| `string`, `char`, `Guid`, `TimeSpan`, `TimeOnly`, enums | `string` |
| `DateTime`, `DateTimeOffset`, `DateOnly` | `datetime` |
| `byte[]` | `binary` |
| anything else (lists, nested classes) | `json`, or `list` / `object` with nested columns (below) |

A `json` column is read straight from its stored UTF-8 into your property's
type, with no text or `JsonNode` in between. An untyped row gives a
`JsonNode`, made when you first read the value. On 200,000 orders whose
customer and items are `json` columns, a LINQ report takes 3.1 s and
allocates 965 MB (6.8 s and 1.6 GB in 1.2). Reading the same data from one
JSON file with System.Text.Json takes 4.4 s, or 2.8 s streamed.

`[JsonPropertyName]` from System.Text.Json is honoured too. Column names are
matched case-insensitively when reading, as Newtonsoft does.

**Nested columns (opt-in).** With `NestedColumns = true`, lists, arrays and
classes are stored as columns of their own fields (`list` and `object`
columns) instead of JSON text. Each field is then stored as a column is:
numbers as numbers, and repeated text once per chunk. Reading builds your
objects straight from the stored values, with no JSON in between.
`[JazminNested]` turns this on for one property, and `[JazminNested(false)]`
keeps a property as JSON when the setting is on.

```csharp
var settings = new JazminSerializerSettings { NestedColumns = true };
File.WriteAllBytes("companies.jzm", JazminConvert.SerializeObject(companies, settings));

// Reading needs no settings: the file says how each column is stored.
var back = JazminConvert.DeserializeObject<List<Company>>(File.ReadAllBytes("companies.jzm"));
```

Measured on 5,000 companies, each with departments, employees and projects
(.NET 10, medians of three runs):

| | JSON columns | Nested columns |
|---|---|---|
| File size | 4.03 MB | 2.48 MB |
| Write | 685 ms, 413 MB allocated | 330 ms, 91 MB |
| Read every company | 1,615 ms, 345 MB | 435 ms, 145 MB |
| LINQ report over 6 nested fields | 960 ms, 390 MB | 466 ms, 195 MB |
| Open the file and read one company | 0.58 ms, 238 KB | 0.65 ms, 207 KB |

Good to know:

- **Files with nested columns need JAZMIN 1.4 or later to read.** Earlier
  versions refuse them with an "unknown type" error; they never misread
  them. JavaScript, the browser and the viewer read and write them too
  (4.2). Files without nested columns are unchanged.
- **What can be nested:** arrays, `List<T>` and the interfaces a `List<T>`
  fits (`IList<T>`, `IReadOnlyList<T>`, `IEnumerable<T>` and so on), and
  classes with public properties, up to 64 levels deep. **What stays JSON:**
  other collections such as `HashSet<T>`, dictionaries, `object`, `JsonNode`
  and `JsonElement`, polymorphic types (`[JsonDerivedType]`), and a class
  inside itself, such as an `Employee` property of `Employee`.
  `[JazminNested]` on such a property is an error.
- **Dates inside nested columns are stored as `datetime` columns are:** UTC,
  to the millisecond. JSON output writes them as it writes `datetime`
  columns (`2026-01-02T00:00:00.000Z`).
- **Very small files can be slightly larger,** because each field has a few
  bytes of its own. Sample 17 stores 500 companies in 13.5 KB instead of
  33.5 KB.
- Nested columns and their fields can't be indexed or sorted by. Filters
  check them with `any`, `all` and `match` (8.1), and LINQ conditions on
  them become those filters (8.3).
- **A bad value refuses its row whole,** wherever it is (the error names it,
  as in `Column 'Departments[].Budget'`); the writer goes on with the next
  row, as with any other bad value.
- **Classes can gain members.** `JazminFile.Append` and `JazminFile.Update`
  add the new members of your nested objects as fields at the end; rows
  written before read them as `null` (or the member's default). For rows
  given as JSON, pass the grown definitions in `JazminAppend.Columns`.
  Removing, renaming or retyping a field needs the file written again. A
  member the file has no field for is never left out silently: writing it
  any other way is an error that names it.
- **LINQ reads only the nested fields a query uses,** at any depth (8.3):
  the report above reads 6 of 23 fields, and the others are passed over
  (384 -> 312 ms, 195 -> 130 MB allocated). Objects the query returns
  whole, passes to a method, compares or groups by are read whole.

### 6.3 Settings

```csharp
var settings = new JazminSerializerSettings
{
    Key = JazminKey.Parse(Environment.GetEnvironmentVariable("JAZMIN_KEY")!), // or Password = "..."
    Codec = JazminCodec.Brotli,
    ChunkRows = 4096,
    Metadata = new JsonObject { ["source"] = "crm" },
    Indexes = new() { ["Country"] = new[] { JazminIndexKind.Sorted } },   // extra indexes without attributes
    Formatting = Formatting.Indented,                    // JSON output
    NullValueHandling = NullValueHandling.Ignore,        // JSON output
    NamingStrategy = JazminNamingStrategy.CamelCase,     // FirstName -> firstName (also SnakeCase, KebabCase)
    Converters = [new MoneyConverter()],                 // your own types (below)
    DefaultValueHandling = DefaultValueHandling.IgnoreAndPopulate, // defaults stored as null, filled in again on reading
    PreserveReferencesHandling = PreserveReferencesHandling.Objects, // a repeated object is stored once ($id / $ref)
    NestedColumns = true,                                // lists and classes as columns of their fields (6.2)
};
new JazminSerializer(settings).Serialize("customers.jzm", customers);
```

Settings that change how types map to columns (naming, converters, default
values, references) are cached per settings instance. Create the settings
once and reuse them, as with Newtonsoft's settings.

**Custom converters** store a type of your own in a column (counterpart of
Newtonsoft's `JsonConverter`). Register them in `Converters`, or put
`[JazminConverter(typeof(...))]` on a property or on the type itself.

```csharp
public readonly record struct Money(long Cents, string Currency);

public sealed class MoneyConverter : JazminConverter<Money>
{
    public override JazminType ColumnType => JazminType.String;                 // how the column stores it
    public override object? Write(Money value) => $"{value.Cents} {value.Currency}";
    public override Money Read(object stored)
    {
        var parts = ((string)stored).Split(' ');
        return new Money(long.Parse(parts[0]), parts[1]);
    }
}
```

Filters and LINQ predicates on a converted property run in memory after
reading, because the file stores the converted form.

**Polymorphic types** are opt-in, with a closed list of types: list the
derived types on the base type with System.Text.Json's `[JsonDerivedType]`.
Each row records its type in a `$type` column (rename it with
`[JsonPolymorphic(TypeDiscriminatorPropertyName = "kind")]`).

```csharp
[JsonDerivedType(typeof(Dog), "dog")]
[JsonDerivedType(typeof(Cat), "cat")]
public abstract class Animal { public string Name { get; set; } = ""; }

var animals = JazminConvert.DeserializeObject<List<Animal>>(bytes);  // Dog and Cat instances
```

Newtonsoft's `TypeNameHandling` writes .NET type names into the data and
loads whatever type the data names, which has been a source of serious
security bugs. JAZMIN only creates the types listed on the base type, and
refuses any other name.

### 6.4 Reading, LINQ and filters

```csharp
using var reader = JazminReader.Open("customers.jzm", new JazminReadOptions { Key = key });

// LINQ: translated to index lookups where possible, then checked exactly.
foreach (var c in reader.Query<Customer>(c => c.Country == "ZA" && c.Balance > 100m))
    Console.WriteLine(c.Name);

// Ordinary LINQ operators work on the streamed result.
var top = reader.Query<Customer>(c => c.Tier == Tier.Gold).OrderByDescending(c => c.Balance).Take(10).ToList();

// Or the whole query in the reader (section 8.3): the condition, Skip/Take and the count read only what they need.
var customers = reader.AsQueryable<Customer>();
var page = customers.Where(c => c.Country == "ZA").Skip(20).Take(10).ToList();
int gold = customers.Count(c => c.Tier == Tier.Gold);
var names = customers.Where(c => c.Balance > 100m).Select(c => new { c.Id, c.Name }).ToList(); // reads 3 columns

// Untyped rows with the filter builder ...
foreach (JazminRow row in reader.Find(JazminFilter.Eq("Country", "ZA") & JazminFilter.IContains("Name", "ndlovu")))
    Console.WriteLine($"{row.RowId}: {row["Name"]}");

// ... or the JSON filter language (identical to JavaScript and GraphQL "where").
reader.Find("""{ "Name": { "icontains": "ndlovu" } }""");

reader.Get(42);                                    // by row position
reader.Count(JazminFilter.Eq("Country", "ZA"));
reader.Explain(JazminFilter.Eq("Id", 3));          // JazminPlan { Strategy = index, CandidateRows = 1, ... }
reader.Explain(JazminFilter.Eq("Id", 3), analyze: true).Cost;   // rows, bytes read, ... (section 9.6)
reader.Rows(new JazminQueryOptions { Select = new[] { "Id", "Name" }, Offset = 100, Limit = 50 });   // paging + projection
```

### 6.5 Streaming writer and reader

```csharp
var columns = new[]
{
    new JazminColumn("id", JazminType.Int) { Nullable = false, Indexes = new[] { JazminIndexKind.Sorted } },
    new JazminColumn("reading", JazminType.Float) { Description = "Sensor reading", Attributes = new JsonObject { ["unit"] = "kPa" } },
};
using (var writer = JazminWriter.Create("big.jzm", columns, new JazminWriteOptions { Codec = JazminCodec.Brotli }))
{
    for (long i = 0; i < 1_000_000; i++) writer.WriteValues(i, Math.Sin(i / 1000.0));   // fastest
    // or writer.WriteRow(new Dictionary<string, object?> { ["id"] = i, ["reading"] = 0.5 });
}   // Dispose finishes the file (unless a row failed validation)
    // Over a file that is there: written beside it, and in its place when finished (section 4.2). A writer
    // that failed, or that Abort() gave up, leaves the file that was there as it was.

using var stream = File.OpenRead("customers.jzm");
foreach (var item in new JazminSerializer().DeserializeEnumerable<Customer>(stream))   // one row at a time
    Console.WriteLine(item.Name);
```

`JazminReader` and `JazminWriter` are not thread-safe. Use one reader per
thread; opening a reader is cheap.

---

## 7. Migrating from Newtonsoft.Json

| Newtonsoft.Json | JAZMIN | Notes |
|---|---|---|
| `JsonConvert.SerializeObject(list)` | `JazminConvert.SerializeObject(list)` | Returns `byte[]` (binary), not `string` |
| `JsonConvert.DeserializeObject<List<T>>(json)` | `JazminConvert.DeserializeObject<List<T>>(bytes)` | |
| `JsonConvert.DeserializeObject<T>(json)` | `JazminConvert.DeserializeObject<T>(bytes)` | First row |
| `JsonSerializer.Serialize(writer, value)` | `new JazminSerializer(settings).Serialize(stream, value)` | |
| `JsonSerializer.Deserialize<T>(reader)` | `serializer.Deserialize<T>(stream)` / `DeserializeEnumerable<T>(stream)` | Streaming |
| `JsonSerializerSettings` | `JazminSerializerSettings` | Plus key/password, codec, indexes, metadata |
| `Formatting.Indented` | `Formatting.Indented` | Applies to JSON output |
| `NullValueHandling.Ignore` | `NullValueHandling.Ignore` | Applies to JSON output |
| `[JsonProperty("name")]` | `[JazminProperty("name")]` | `[JsonPropertyName]` also works |
| `[JsonIgnore]` (Newtonsoft) | `[JazminIgnore]` | System.Text.Json `[JsonIgnore]` also works |
| reading a JSON file | `JazminConvert.FromJson(json)` once, then query the `.jzm` | |
| producing JSON for an API | `JazminConvert.ToJson(bytes, settings, filter)` | Uses System.Text.Json internally |
| `JObject` / `JToken` LINQ-to-JSON | `JazminRow`, `JsonNode` | No JToken-style DOM editing (see TASKS.md) |
| `JsonConverter` custom converters | `JazminConverter<T>` in `settings.Converters` or `[JazminConverter]` | See §6.3 |
| `[JsonConverter(typeof(X))]` | `[JazminConverter(typeof(X))]` | On a property or a type |
| `CamelCasePropertyNamesContractResolver` / `NamingStrategy` | `NamingStrategy = JazminNamingStrategy.CamelCase` | Also `SnakeCase`, `KebabCase`; explicit names stay |
| `DefaultValueHandling` | `DefaultValueHandling` | Same values; `Ignore` stores defaults as null |
| `TypeNameHandling` | `[JsonDerivedType]` on the base type | Opt-in and closed: data cannot name a type to load |
| `PreserveReferencesHandling.Objects` | `PreserveReferencesHandling.Objects` | `$id` / `$ref`, as Newtonsoft writes them |

**Suggested approach:**

1. Keep JSON at your API edges.
2. Use JAZMIN for files, caches, exports and data you query.
3. Change one data flow at a time, and use `ToJson` and `FromJson` where
   the two formats meet.

---

## 8. Querying: filters, GraphQL and LINQ

### 8.1 Filter language reference

The same JSON shape works in JavaScript, in .NET (`reader.Find(json)`) and
as a GraphQL `where` argument:

```json
{
  "country": "ZA",                                   // shorthand for { "eq": "ZA" }
  "age": { "gte": 18, "lt": 65 },                    // several operators = AND
  "or":  [ { "name": { "icontains": "smith" } }, { "vip": true } ],
  "not": { "status": { "in": ["closed", "void"] } },
  "email": null                                      // shorthand for { "isNull": true }
}
```

Operators: `eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `in`, `contains`,
`icontains`, `startsWith` and `isNull`.

`icontains` is a case-insensitive substring match: it folds both the value and
the operand by Unicode **simple case folding** (spec 9.2) and tests for a
substring. Because simple folding is locale- and context-free, every library
folds a string the same way (so a query on non-ASCII text matches identically
everywhere). It folds case only, not accents: `café` does not match `cafe`.

As in SQL, comparisons with a null cell are false, so `ne` does **not**
match nulls. String operands are converted to the column's type, so
`{"id": {"eq": "42"}}` works for an `int` column.

An `in` list can be long: it is checked with a hash set, so counting the
matches of 20,000 values among 100,000 rows takes 18 ms in JavaScript and
36 ms in .NET (where LINQ's `ids.Contains(x.Id)` becomes `in` too).

**Nested columns** (lists and objects, 4.2 and 6.2) take three more
operators, each with a filter of their own:

```json
{
  "lines": { "any": { "sku": "A", "qty": { "gt": 5 } } },  // a line with sku A and more than 5 (the same line)
  "steps": { "all": { "done": true } },                     // every step done (an empty list: yes)
  "head":  { "match": { "city": "Durban" } },               // the object's fields
  "tags":  { "any": "vip" }                                 // items that are not objects: the item itself
}
```

They nest: `{ "departments": { "any": { "employees": { "any": { "role":
"Lead" } } } } }`. A null list or object matches nothing. In .NET,
`JazminFilter.Any`, `All` and `Match` build the same filters
(`JazminFilter.Itself` names the item of a list of plain values).

A nested column the filter checks but the rows don't return (a `select`
without it, or `count`) is decoded with only the fields the filter reads.
Files also keep min/max statistics of the fields inside nested columns, so
`any` and `match` skip the chunks where no item can match. On 5,000
companies in Node.js, the names of those with an employee of a given id take
4.4 ms and 61 MB instead of 186 ms and 197 MB: 35-40 ms come from reading
only the filter's fields, the rest from skipped chunks. Statistics help
when a field's values are grouped by chunk, as ids or dates that grow with
the rows are. Where they're spread over every chunk, and for `all` and
`not`, every chunk is read.

### 8.2 GraphQL

JAZMIN does not depend on a GraphQL server. Instead, its filter objects
*are* GraphQL `where` inputs, so a resolver passes them straight through.

```graphql
input StringFilter { eq: String ne: String in: [String!] contains: String icontains: String startsWith: String isNull: Boolean }
input IntFilter    { eq: Int ne: Int gt: Int gte: Int lt: Int lte: Int in: [Int!] isNull: Boolean }
input CustomerWhere { id: IntFilter name: StringFilter country: StringFilter and: [CustomerWhere!] or: [CustomerWhere!] not: CustomerWhere }

type Customer { id: Int! name: String country: String balance: Float }
type Query {
  customers(where: CustomerWhere, limit: Int = 50, offset: Int = 0): [Customer!]!
  customerCount(where: CustomerWhere): Int!
  customersAfter(after: Int = 0, first: Int = 50, where: CustomerWhere): [Customer!]!
}
```

```js
// Resolvers (any GraphQL server: Apollo, Yoga, graphql-js...)

// The columns a query asks for, so only those are decoded. With fragments
// (`...`), every column: their fields are not listed at this level.
function columnsOf(info, reader) {
  const selections = info.fieldNodes[0].selectionSet?.selections ?? [];
  if (selections.some((s) => s.kind !== 'Field')) return undefined;
  const asked = new Set(selections.map((s) => s.name.value));
  return reader.columns.map((c) => c.name).filter((name) => asked.has(name));
}

const resolvers = {
  Query: {
    customers: (_, { where, limit, offset }, context, info) =>
      [...reader.find(where ?? null, { select: columnsOf(info, reader), limit, offset })],
    customerCount: (_, { where }) => reader.count(where ?? undefined),
    // Pages after a known id: in a file sorted by id, the chunks before it are skipped.
    customersAfter: (_, { after, first, where }, context, info) =>
      [...reader.find({ and: [where ?? {}, { id: { gt: after } }] }, { select: columnsOf(info, reader), limit: first })],
  },
};
```

- **Only the fields asked for are decoded.** A query for `{ id name }` reads
  two columns, however wide the file (`select`, section 9.5). Aliases and
  `__typename` work as usual.
- **Totals:** `count()` answers from chunk statistics where it can, without
  reading rows (section 9.10).
- **Deep pages:** in a file written with `sortedBy: ['id']`, a page after id
  190,000 of 200,000 read 3 of its 49 chunks. Unlike `offset` with a filter,
  this stays fast however deep, and pages don't shift when rows are added.
- **Shared files:** open the file with the caller's access key, and each
  query sees only that person's rows and columns. Fields for columns they
  can't see come back `null`.
- **.NET** (HotChocolate, GraphQL.NET): serialize the `where` argument to
  JSON and call `reader.Find(json, new JazminQueryOptions { Select = fields,
  Limit = limit })`, with the requested field names as `fields`; totals come
  from `reader.Count(JazminFilter.Parse(json))`.

### 8.3 LINQ support (.NET)

`reader.Query<T>(predicate)` always returns exactly what the predicate
selects. The library translates as much of the predicate as it can into an
index-aware filter, then runs your compiled predicate on each candidate
row. Translation therefore affects only speed, never results.

| Expression | Uses index / statistics |
|---|---|
| `==`, `!=`, `<`, `<=`, `>`, `>=` against constants or captured variables (bool, numbers, strings, enums, dates) | ✔ |
| `&&`, `\|\|`, `!` (on comparisons and the calls below) | ✔ |
| `x.Name.Contains("a")`, `x.Name.StartsWith("a")` | ✔ |
| `list.Contains(x.Country)` (a list, an array, any collection; arrays also as C# 14 compiles them) | ✔ |
| `x.IsActive` (bool property) | ✔ |
| Nested columns (6.2): `x.Lines.Any(l => ...)`, `x.Lines.All(l => ...)`, `x.Tags.Contains("vip")`, `x.Ship.City == "Durban"` | ✔ (as `any`, `all`, `match`: 8.1) |
| `decimal` comparisons, method calls, arithmetic (`x.Id % 7 == 0`) | ✘ (scanned, still correct) |

#### Whole queries: `AsQueryable<T>()`

`reader.AsQueryable<T>()` gives an `IQueryable<T>`. Write the query with the
usual LINQ operators; the reader runs as much of it as it can, so less of
the file is read and fewer objects are built. Results are always the ones
LINQ gives over a list of the same objects.

```csharp
using var reader = JazminReader.Open("orders.jzm");   // sortedBy: ["Id"]
var orders = reader.AsQueryable<Order>();

var page = orders.Where(o => o.Region == "ZA").Skip(40).Take(20).ToList(); // filter, offset and limit in the reader
int za = orders.Count(o => o.Region == "ZA");                               // no objects built
bool any = orders.Any(o => o.Customer == "C-1042");                         // an index lookup, with an index on Customer
var first = orders.OrderBy(o => o.Id).Take(10).ToList();                    // stored in that order: reads 10 rows
var lines = orders.Where(o => o.Paid).Select(o => new { o.Id, o.Amount });  // reads 3 columns
decimal total = orders.Where(o => o.Region == "NA").Sum(o => o.Amount);     // reads 2 columns
```

| Operator | What the reader does |
|---|---|
| `Where`, and the condition of `Count`, `Any`, `First`, `Single`, `Last` | Becomes a filter, as in `Query<T>`: indexes and chunk statistics, and parts it can't translate checked on each object |
| `Skip`, `Take` | The filter's offset and limit: whole chunks before the offset are skipped unread (when nothing is checked on each object) |
| `Count`, `LongCount`, `Any` | Answered without building objects, from indexes or chunk statistics where the filter allows |
| `OrderBy` / `ThenBy` along the file's `sortedBy` columns | Nothing to do: rows are stored in that order. Needs ascending keys of non-nullable columns; numbers, dates and bools as they are, strings with `StringComparer.Ordinal` |
| `Select`; `Sum`, `Average`, `Min`, `Max` with a selector | Only the columns they use are read |
| Everything from the first operator it can't do (`OrderByDescending`, `GroupBy`, `Join`, a `Where` after `Take`...) | Runs in memory on the rows read, as LINQ to Objects. The rows are read with only the columns the whole query uses (below) |

- **Only the columns a query uses are read,** wherever it uses them: in
  `Where`, `Select`, `SelectMany`, `GroupBy`, `Join`, nested queries, and
  through anonymous objects and groups. A `Join` with another table, or
  with the same one, reads only the columns used of each. Every column is
  read when the rows themselves may be used in ways the query doesn't show:
  - you receive them, or `ToList()` them before the rest of the query;
  - they're passed to a method, or formatted;
  - they're compared or sorted whole (`Distinct()`, a `GroupBy` key of
    whole rows), or cast;
  - a computed property is used.

  On 200,000 orders of 10 members, grouping by region and summing amounts
  takes 0.25 s and 57 MB instead of 1.1 s and 261 MB. A collection member
  (`List<Department>`) is one JSON column, read whole when the query uses it;
  as a nested column (6.2), only the fields the query reads of it are
  decoded, by the same rules: objects returned whole, passed to a method,
  compared or grouped by are read whole, and a computed property reads all
  of its object's fields.
- **Conditions on nested columns are checked as chunks are decoded.**
  `o.Lines.Any(l => l.Sku == "A" && l.Qty > 5)` becomes an `any` filter
  (8.1), `o.Ship.City == "Durban"` a `match`, and `o.Tags.Contains("vip")`
  an `any` on the item. Only matching rows' objects are built, and the
  column is decoded with only the fields the condition and the query read.
  On 5,000 companies, the names of those with an employee of a given id take
  3 ms and 1 MB instead of 25 ms and 23 MB, and the companies with a lead
  among the first employees of their Build department, returned whole, 4 ms
  and 2 MB instead of 167 ms and 143 MB. Both find their values in a few
  chunks (8.1); with values spread over every chunk, reading only the
  condition's fields still takes them to 13 ms and 91 ms. Parts the filter can't hold
  (a `decimal` comparison, a method call) are checked on each object, as
  elsewhere. `l != null &&` before an item's conditions is fine: a null item
  matches no item's filter. Where LINQ to Objects would throw on a null list
  or object, the row simply doesn't match. No settings are needed: the file
  says which columns are nested.
- **Queries are compiled once per shape.** The parts of a query that run in
  memory (operators after the reader's part, and conditions it can't check)
  are compiled the first time a query of that shape runs, then reused with
  each call's values: a lookup in a loop, `q.Where(c => c.Id == id)
  .Select(c => c.Name)`, takes 0.34 ms instead of 1.05 ms. The same holds
  for `reader.Query<T>(predicate)`. Nothing to set up: there's no compiled
  query to declare.
- **Sub-queries of other tables inside a lambda are read once.** For
  example, `customers.Select(c => orders.Where(o => o.CustomerId == c.Id)...)`
  would otherwise run a query for every customer:
  - when the condition pairs a member with a value of the outer row
    (`o.CustomerId == c.Id`), the table is read once and kept by that member,
    so each customer's orders are a lookup;
  - other sub-queries run as LINQ to Objects over their rows, read once.

  The first few outer rows still run their own queries, which use indexes. A
  table is read once only when that costs less, so a query for one customer
  reads no whole table. Tables of more than 1,000,000 rows (100,000 with
  priority `Memory`, 10,000,000 with `Speed`) keep a query per row. Results
  are those of LINQ to Objects. On 5,000 customers and 50,000 orders, the
  latest 5 orders of each customer, with their product and payment, take
  0.43 s instead of 64 s. The same code over in-memory lists takes 2.1 s,
  because each customer scans every order.
- **Typed rows read only the columns their type maps,** here and in
  `Query<T>` / `Rows<T>`: a class of 9 properties over a 300-column file
  decodes 9 columns.
- **Files that preserve references** (`PreserveReferencesHandling.Objects`)
  run the whole query in memory, because their rows refer to earlier rows.
- **Like the reader,** a query is not thread-safe, and is read while the
  reader is open. For async code, use `QueryAsync<T>`.

Measured on .NET 10 (200,000 rows x 300 columns, a type mapping 9 of them;
`Query<T>` in 1.1.0 followed by LINQ to Objects, against `AsQueryable`):

| Query | 1.1.0 | `AsQueryable` |
|---|---:|---:|
| Every row as objects | 3.2-3.7 s | 0.30 s |
| A condition and two columns (`Where` + `Select`) | 3.6 s | 0.35-0.37 s |
| `Count(condition)` | 3.3-3.9 s, 63 MB | 0.25 s, 56 MB |
| `Skip(150_000).Take(10)` | 2.5-2.7 s, 63 MB | 0.05 s, 35 MB |
| `OrderBy(o => o.Id).Take(10)` (file sorted by id) | 3.5 s, 100 MB | 0.05 s, 35 MB |
| `Sum(o => o.Qty)` | 3.2-3.4 s | 0.25 s |
| `First(o => o.Id == 123_456)` | 0.08-0.09 s | 0.07 s |

### 8.4 Queries with arrow functions (JavaScript)

`from(reader)` queries a table with arrow
functions, LINQ-style, in Node and the browser. The reader still uses the
file's indexes, statistics and sort order, and reads only the columns the
functions use:

```js
import { from, open } from '@smithsoft-studios/jazmin';

const transactions = open('bank.jzm', { password }).openTable('transactions');
const big = from(transactions)
  .where((t) => t.category === 'Travel' && t.amount < -20000)   // read as { category: 'Travel', amount: { lt: -20000 } }
  .orderByDescending((t) => t.date)
  .select((t) => ({ when: t.date, where: t.merchant, amount: t.amount }))
  .take(20)
  .toArray();

const city = 'Durban';
const spent = from(clients)
  .where((c, $) => c.city === $.city, { city })                 // values from outside: the second argument
  .join(from(transactions).where((t) => t.amount < 0), (c) => c.id, (t) => t.client, (c, t) => ({ id: c.id, name: c.name, amount: t.amount }))
  .groupBy((x) => x.id, (id, rows) => ({ name: rows.first().name, spent: rows.sum((x) => x.amount) }))
  .orderBy((x) => x.spent)
  .toArray();

// The newest first, read from the end of the file (1.7): reverse() straight after the where functions, or after
// orderBy on the file's own sort order. Elsewhere it reverses in memory, as LINQ's Reverse does.
const latest = from(transactions).where((t) => t.category === 'Travel').reverse().take(20).toArray();

// In the browser the same, awaited: await JazminBrowser.from(reader).where(…).toArray()
```

In .NET, LINQ's `Reverse()` in the same places reads last first:
`reader.AsQueryable<Txn>().Where(t => t.Category == "Travel").Reverse().Take(20)`.

**How a function becomes a filter.** JavaScript doesn't tell a library what a
function does, as C# does for LINQ, so `where` reads the function's text and
turns what it can into the filter language (section 8.1):
`===`, `==`, `!==`, `!=`, `<`, `<=`, `>`, `>=` between a column and a value;
`&&`, `||`, `!`; `.includes(…)`, `.startsWith(…)`,
`.toLowerCase().includes(…)` on text; `[…].includes(t.column)`; `== null`; a
column on its own (`t.active`).

- **Always the function's answer.** The filter only narrows the rows read;
  the function then runs on each of them, unless the filter says exactly
  what it says. A function the library can't fully read (a helper call, a
  regular expression, statements) still gives the right rows: it just reads
  more of them. JavaScript's own rules hold, for example `null < 5` is true,
  so those rows are let through too.
- **Values from outside the function:** its text doesn't carry the values of
  the variables it uses. The answer is still right, but to let indexes use
  them, pass them as the second argument and read them through the second
  parameter: `(c, $) => c.city === $.city, { city }`.
- **`explain()`** shows the filter, whether it is exact, the columns read, the
  offset and limit given to the reader, what runs in memory, and notes on
  what wasn't translated (`city: a value from outside the function; …`).
- **The rest runs in memory**, as LINQ to Objects: `select`, `orderBy` and
  `thenBy` (none when they follow the file's `sortedBy`), `skip` and `take`
  (given to the reader when nothing before them runs in memory), `join` and
  `groupJoin` (the inner side read once, by key), `groupBy` (groups are
  queries, so `rows.sum(…)` works), and `count`, `sum`, `min`, `max`,
  `average`, `first`, `firstOrDefault`, `any`.
- **Decimal values are text.** `orderBy((t) => t.amount)` on a decimal column
  of the table sorts by exact value; after `select`, the text is just text, so
  sort by `Number(x.amount)`. `sum` and `average` add decimals as numbers (for
  exact totals, use an export shape's `$sum`).
- **Not translated:** nested fields (`t.address.city`) and comparisons between
  two columns: they run in JavaScript.

Measured in Node on the from-disk sample's 1,000,000 transactions (section
24.4), each query against plain JavaScript over every row
(`[...reader.rows()].filter(f)`, about 0.6 s):

| Query | Rows | `from` |
|---|---:|---:|
| `where((t) => t.account === 'ACC-1042')` (indexed) | 2,053 | 0.14 s |
| `count((t) => t.category === 'Travel' && t.amount < -20000)` | 3,763 | 0.12 s |
| `count((t) => t.merchant.toLowerCase().includes('coffee'))` (text index) | 63,535 | 0.15 s |
| `orderBy((t) => t.date).take(10)` (the file is sorted by date) | 10 | 2 ms |
| `where(…city…).select((t) => [t.date, t.amount])` (two columns read) | 107,993 | 0.21 s |

---

## 9. Performance and benchmarks

The tables show measured results on 200,000 customer records with 8 fields,
run on an Intel i7-12700H laptop under Windows 11. Each figure is the best of
3 runs after a warm-up run, which is applied to every contender alike.

Re-run on your own data with `npm run bench` (in `js/`) or
`dotnet run -c Release -f net10.0 --project bench/Jazmin.Benchmarks` (in `dotnet/`).
`npm run bench:proposals` shows what typical statement queries read (bytes,
rows and time per query); docs/CONTRIBUTING.md explains it.
`npm run bench:filing` measures filing the records phones send back
(section 15.6); the results are in `js/examples/filing-service/README.md`.

### 9.1 .NET 10 (vs Newtonsoft.Json 13.0.3 and System.Text.Json)

| Measure | Newtonsoft | System.Text.Json | **JAZMIN** |
|---|---:|---:|---:|
| File size | 30,529 KB | not measured | **1,297 KB** (deflate) / **838 KB** (brotli) |
| File size, gzipped JSON for comparison | 3,324 KB | | |
| File size with 3 indexes + AES-256 encryption | | | 2,235 KB |
| Find one record by id (open file → result) | 265 ms | 104 ms | **1.4 ms** (1.3 ms encrypted) |
| Filter `Country == "NA" && Age > 80` | 276 ms | | **13 ms** |
| Memory allocated for one lookup | 196 MB | | **0.6 MB** |
| Deserialize every record | 211 ms | 91 ms | **32 ms** |
| Serialize every record | 103 ms | 57 ms | **42 ms** (94 ms with 3 indexes) |

### 9.2 Node.js 24 (vs native JSON)

| Measure | JSON | **JAZMIN** |
|---|---:|---:|
| File size | 31,307 KB (gzip: 3,338 KB) | **1,292 KB** (deflate) / **838 KB** (brotli) |
| Find one record by id | 109 ms | **1.7 ms** (1.7 ms encrypted) |
| Read every record | 109 ms | **45 ms** |
| Write every record | 277 ms | **169 ms** (309 ms with 3 indexes) |
| Broad filter matching 1 row in 8, spread through the file | 116 ms | **13 ms** |
| Text search (`contains`) | 112 ms | **21 ms** |
| Memory to answer a lookup (`--expose-gc`) | 42 MB | **under 0.1 MB** |

On Node 26 (same day), JAZMIN takes 1.8 ms per lookup and 58 ms to read every
record; `JSON.parse` is about 10% faster there than on Node 24.

Measured on 5 October 2026, and re-run for 1.1.0 on 6 October: every figure
within 10%. Since 1.0.0, query planning (sections 9.7 and 9.8)
took lookups from 2.7 to 1.7 ms in Node and from 3.7 to 1.9 ms in .NET, and
the filter from 56 to 13 ms and from 40 to 13 ms. In 1.2.0, .NET readers of
files with the same columns share their compiled row code, which took the .NET
lookup from about 2.0 to 1.4 ms (issue #70).

**Checked again for 1.2.0** on 7 October, against 1.1.0 side by side on the
same machine, runs alternating (the machine was busier than on 5 October, so
both took longer than the tables show): Node unchanged within noise; .NET
lookups 2.6-2.7 ms (1.1.0) against 1.9 ms (1.2.0), the filter 15-17 ms
against 12-14 ms, the rest unchanged; file sizes identical. The memory for one
.NET lookup is 1.1 MB in both.

**Checked again for 1.6.0** on 14 October, against the published 1.5.0
side by side, each workload in its own process, alternating, medians of 5 to 7
rounds (300,000 rows): the same within noise in time and in memory. Node:
writing, a lookup, a query, reading every row, JSON and CSV exports, a
grouped shape, update and append. .NET: writing, a lookup, a LINQ query,
reading every row, a JSON export, update and append.

**Checked again for 1.5.0** on 10 October, against the published 1.4.0 side
by side, each workload in its own process, alternating (300,000 rows): Node,
the browser reader and .NET the same within noise for writing, opening and
queries, reading every row, JSON and CSV exports, a grouped shape, update
and append, in time and in memory.

**Checked again for 1.4.0** on 9 October, against 1.3.0 side by side, 3 runs
each, alternating. The machine was busier than on 5 October, so both took
longer than the tables show; file sizes are identical.
- **Node:** text search about twice as fast (38-42 ms against 17-24 ms) and
  writing with 3 indexes 5-15% faster; lookups the same or faster; reading,
  filtering and writing without indexes unchanged.
- **.NET:** writing with 3 indexes about 15% faster (127-135 ms against
  111 ms); the rest unchanged within noise. One lookup allocates 0.6 MB, in
  1.3.0 too (1.1 MB in 1.2.0).

### 9.3 What the numbers mean

- **Size:** about 24× smaller than JSON and 61% smaller than *gzipped* JSON
  with deflate. With Brotli, 75% smaller than gzipped JSON. These numbers come
  from regular benchmark data; expect less on very varied data.
- **Finding specific records:** 55–139× faster than parsing JSON in .NET, and
  about 64× in Node.
- **Reading a whole file:** faster than `JSON.parse` and System.Text.Json.
- **Writing:** without indexes, faster than `JSON.stringify` in Node and
  than both .NET serializers. Indexes are built as the file is written:
  - **.NET, with 3 indexes:** a little faster than Newtonsoft, and about
    1.6× System.Text.Json.
  - **Node, with 3 indexes:** about 1.1× `JSON.stringify`.

  JAZMIN also compresses as it writes; the JSON serializers do not.
- **Indexes** are now the largest part of an indexed file, and smaller
  indexes are on the roadmap.

### 9.4 Wide tables: 1,000,000 rows × 300 columns

A table nobody can hold in memory as JSON: 300 million values, written and
read as streams on both sides. Each test ran in its own process. JSON was
read with each platform's streaming parser.

Re-run with `node bench/wide.js [rows] [columns]` (in `js/`), or
`dotnet run -c Release -f net10.0 --project bench/Jazmin.Benchmarks -- wide [rows] [columns]` (in `dotnet/`).

| Measure | JSON (Node) | **JAZMIN (Node)** | JSON (.NET 10, System.Text.Json) | **JAZMIN (.NET 10)** |
|---|---:|---:|---:|---:|
| File size | 6,346 MB (gzip 1,393 MB) | **643 MB** | 6,212 MB | **649 MB** |
| Open the file | — | **0.01 s**, 63 MB | — | **0.03 s**, 34 MB |
| Look up one id | 52.0 s, 291 MB | **0.03 s**, 76 MB | 24.1 s, 47 MB | **0.08 s**, 45 MB |
| Sum 3 of the 300 columns | 70.6 s, 293 MB | **3.4 s**, 121 MB | 35.5 s, 47 MB | **1.1 s**, 67 MB |
| Filter on 2 columns | 75.4 s, 293 MB | **3.4 s**, 134 MB | 33.5 s, 49 MB | **1.2 s**, 67 MB |
| Read every row | 100.2 s, 292 MB | **15.9 s**, 204 MB (98 MB¹) | 38.2 s, 47 MB | **10.4 s**, 64 MB |
| Write | 81.8 s, 251 MB | **69 s**, 338 MB² | 14.8 s, 48 MB | **11.3 s**, 144 MB |

Times include generating the rows, which both sides do in the same way.
Memory is the peak working set of the process doing that step. On this
machine, repeated runs of the same step vary by up to 20%, so the Node writes
were run back to back. ¹ With `node --max-semi-space-size=8` (see 20.5).
² With 2 worker threads (the default). On the main thread only
(`maxDegreeOfParallelism: 1`): 90 s, 319 MB. The Node writes were measured
again on 7 October 2026.

- **Reads:** they decode only the columns a query uses. Chunk statistics are
  loaded per column, on demand, so opening a file costs the same however
  many columns it has. In .NET, values stay in typed arrays until you read
  them, and chunks are decoded ahead on worker threads, within a memory
  budget.
- **Writes in .NET** encode, compress and encrypt chunks on worker threads.
  They are faster than System.Text.Json, which does not compress.
- **Node** keeps a chunk's values in typed buffers while writing, and
  compresses chunks on worker threads. It reuses its read buffers while
  reading. Most of the remaining read memory is
  garbage V8 has not yet collected: JAZMIN itself keeps about 11 MB alive
  during a full scan (see 20.5).
- **Still open:** with Node's default settings, writing uses about a third
  more memory than `JSON.stringify`, mostly garbage collected late. With
  `--max-old-space-size=64 --max-semi-space-size=2`, 200,000 of these rows
  are written in 123 MB (JSON: 108 MB). TASKS P-15.

### 9.5 Tuning

| Setting | Default | Change it when |
|---|---|---|
| `codec` | `deflate` | Use `brotli` for archives (smaller, slower to write), or `none` for already-compressed data |
| `chunkRows` | 4096 | Lower (e.g. 512) for many single-row lookups; higher for whole-file reads |
| `select` (query option) | every column | List only the columns you need. Only those, and the columns the filter uses, are decoded, on every kind of query: scans, index lookups and access-controlled files. In access-controlled files, a column group none of whose columns is needed is not read at all. A one-column read through an index took 45% of the time of reading every column |
| indexes | none | Add `sorted` to columns used in `eq` / range filters, and `trigram` to text searched with `contains`. A `sorted` index on the first `sortedBy` column is not written, because chunk statistics already find its values; readers never used it. Large sorted indexes are paged automatically |
| `compactIndexes` (JS) / `CompactIndexes` (.NET) / `compact_indexes` (Python, Rust) | off | Turn on for much smaller indexes on whole numbers and dates, once every reader of the file is on 1.2 or later (3.3) |
| `regroup` (JS, Python, Rust) / `Regroup` (.NET) | off | Access-controlled files whose rows arrive with partitions mixed: rows are stored grouped by partition (a different row order), so chunks stay full instead of one per row (15.5) |
| `kdfIterations` | 600,000 | Do not lower it in production. It only affects password-based files. Allowed: 1,000 to 10,000,000; readers refuse files outside that range |
| `maxDegreeOfParallelism` (JS) / `MaxDegreeOfParallelism` (.NET writer) | By `priority` (20.4). Balanced: JS up to 2 worker threads; .NET one thread per core, up to 16 | Set 1, or `priority` memory, for the lowest memory. Raise it in .NET for faster writes. In JS, more than 2 gains little, because preparing rows on the main thread is the limit. JS compaction of a shared file is the exception: 2 threads made it only about 5% faster than 1, for about 35 MB more (250,000 records); for other files they made it about twice as fast |

### 9.6 Seeing what a query reads

`explain(filter)` says how a query will run: through an index (with the
number of candidate rows), or as a scan (with the chunks its statistics skip).

With `analyze`, it also **runs the query** and reports what it actually read:

| Field | Meaning |
|---|---|
| `rows` | Rows returned |
| `bytesRead` | Bytes read from the file: chunks, index pages, statistics and directories (the first query of a reader also reads the chunk directories, which opening leaves for it) |
| `chunksRead` | Chunks read and decoded |
| `indexPagesRead` | Index sections read: directories, pages and trigram indexes |
| `columnsDecoded` | Column streams decoded (one per column per chunk; a chunk without matching rows decodes only the filter's columns) |
| `ms` (.NET: `Elapsed`) | Time taken |

```js
const reader = open('statements.jzm', { key });
reader.explain({ account: 'ACC-100001' }, { analyze: true, limit: 50 });
// { strategy: 'scan', chunks: 49, chunksSkipped: 48, rows: 50,
//   bytesRead: 102806, chunksRead: 1, indexPagesRead: 0, columnsDecoded: 9, ms: 6.1 }
```

```csharp
using var reader = JazminReader.Open("statements.jzm", new() { Key = key });
var plan = reader.Explain(JazminFilter.Eq("account", "ACC-100001"), analyze: true, new() { Limit = 50 });
Console.WriteLine($"{plan.Strategy}: {plan.Cost!.Rows} rows, {plan.Cost.BytesRead} bytes, {plan.Cost.ChunksRead} chunks");
```

- **Use a freshly opened reader.** A reader keeps the indexes it has loaded
  and its last decoded chunk, and doesn't read them again. On a reused reader,
  `analyze` shows only what *that* query added.
- **What to look for.** A query that reads many chunks to return a few rows
  usually needs a better layout:
  - sort the file by the column you filter on (`sortedBy`);
  - use smaller chunks (`chunkRows`);
  - or add an index.

**Before a query runs: `estimate()`** (1.7). It says what a read would cost without reading a row, from the chunk
directories, statistics and indexes: `chunks`, `rows` and `bytes` that `find()` reads at most (a `limit` can end it
sooner), and `countChunks`, `countRows` and `countBytes` that `count()` reads, 0 when indexes or statistics answer it.
A program can warn before a slow query, or ask first, as JAZMIN Scout does. The browser reader gives the same figures
(`await reader.estimate(filter)`). On the from-disk demo's 1,000,000
transactions (sorted by date, indexed by account):

```js
reader.estimate({ city: 'Durban' });         // no index: { chunks: 245, rows: 1000000, bytes: 8337930, countChunks: 245, ... }
reader.estimate({ account: 'ACC-1042' });    // an index: { chunks: 244, rows: 2053, ..., countChunks: 0, countRows: 0, countBytes: 0 }
reader.estimate({ date: { gte: '2026-12-01T00:00:00Z' } });   // the sort order: { chunks: 22, rows: 86592, ..., countChunks: 1 }
```

```csharp
var estimate = reader.Estimate(JazminFilter.Eq("city", "Durban"));   // JazminReadEstimate(Chunks: 245, Rows: 1000000, ...)
```

The count of `city` then took 107 ms; the other two counts 0 and 2 ms. Estimating took under 7 ms. One case costs
more: a range an index answers with millions of rows (`id >= 20,000,000` of 25,000,000) took about 1 s, because the
reader lists the index's rows to plan the read, as the read itself does.

### 9.7 Paging

`offset` and `limit` page through results. Each is a whole number from 0
(spec 9.6): `limit: 0` gives no rows, and one that is not given bounds
nothing. A negative one is refused when the rows are asked for (`offset must
be a whole number that is not negative`, `limit must be a whole number that is
not negative`), before a row is given and also where no row matches; up to
1.8.10 a negative limit gave no rows and a negative offset was read as none,
with no error. In JavaScript a fraction and what is no number (`'10'`, `NaN`)
are refused too, `null` is "not given", and `limit: Infinity` is all rows.
LINQ's `Skip` and `Take` keep their own meaning for a negative count (none
skipped, none taken).

A chunk that lies wholly before the
offset is **counted, not read**, as long as every row in it is known to match.
That holds:

- **with no filter:** every row matches;
- **when chunk statistics prove it:** for example a date range on the file's
  first `sortedBy` column, or a value that fills whole chunks;
- **in access-controlled files,** for a filter that names one partition
  (`{ account: 'ACC-1' }` when the file is partitioned by account).

So the last page costs about the same as the first:

```js
reader.rows({ offset: reader.rowCount - 50, limit: 50 });   // the newest 50 rows (in a file sorted by time)
reader.rows({ offset: 150000, limit: 50 });                 // a deep page
```

On 200,000 transactions (`npm run bench:proposals`):

| Query | 1.0.0 | Now |
|---|---:|---:|
| Deep page (offset 150,000) | 3,563 KB, 59 ms | 97 KB, 1.7 ms |
| Newest 50 | 4,709 KB, 78 ms | 82 KB, 1.5 ms |

**Last first: `reverse: true`** (1.7). The reader starts at the last chunk,
so in a file sorted by date the newest rows come first, as fast as the
oldest; `offset` and `limit` count from the end. It works with any filter,
an index lookup and an access key, and in `findAsync`, `findBatchesAsync`,
exports (`toJSON(reader, { reverse: true, limit: 20 })`) and the browser
reader (`find`, `query`). .NET: `new JazminQueryOptions { Reverse = true }`.

```js
reader.rows({ reverse: true, limit: 50 });                    // the newest 50, newest first
reader.find({ account: 'A7' }, { reverse: true, limit: 20 }); // one account's latest 20
```

On 1,000,000 rows sorted by time (the newest 20 that match; before, the
matches were counted and the last page read):

| Query | Count, then the last page | `reverse: true` |
|---|---:|---:|
| One account (an index) | 46.5 ms | 5.2 ms |
| `amount > 999` (a scan) | 159 ms | 2.2 ms |
| No filter (newest 50) | 0.4 ms | 0.3 ms |

Rows with the same sort value come last first too. To keep them in file
order, sort instead (`orderByDescending`), which reads every match.

- **Float columns:** a filter on a float column can't skip chunks this way.
  Its statistics leave out `NaN` values, so they can't prove that every row
  matches.
- **Filtered deep pages:** when a filter's matches are spread through many
  chunks, the reader has to read those chunks to count their matches.
  *Keyset paging* avoids that: remember the last row of a page and ask for the
  rows after it, for example `{ account, at: { gt: lastAt } }` with
  `limit: 50`.
- **The browser reader** pages the same way. Its `query()` counts chunks
  whose every row matches without reading them, and `{ total: false }` reads
  only the page.

### 9.8 How a query chooses between indexes and a scan

For each query the reader first works out which chunks a scan would have to
read. Chunk statistics, the file's sort order and, in access-controlled
files, the partition a filter names often leave only a few. Then it decides
whether indexes can do better:

- **Conditions on one column become one lookup.** For example,
  `{ at: { gte: monday, lt: tuesday } }` reads only the index pages for that
  day. Before 1.1, each bound read about half the index.
- **An index is used only when it reads less than the scan would.** The cost
  of a lookup comes from the index's directory, so it's known before any
  index page is read. Lookups of up to 8 KB are always made.
  - On a file sorted by account, a page of one account's rows after a time,
    `{ account, at: { gt: lastAt } }`, scans that account's one or two chunks
    instead of reading megabytes of the time index.
  - When a filter has several conditions, the cheapest lookups are used and
    the rest are checked row by row.
- **Text search uses its index only when the text is rare enough to help.**
  A trigram index lists, for each three-letter piece of text, the rows that
  contain it.
  - When even the rarest piece of the search text is in over a quarter of
    the rows a scan reads, spread across them, the reader scans instead.
    Those rows fall in almost every chunk, and checking each row is quicker.
  - Common text in rows that sit together (say, the first months of a log)
    still uses the index, which skips the chunks around them.
  - Only the rows of the pieces a search uses are read from the index,
    rarest piece first. Before 1.4 the whole index was decoded first.
- **Index results only narrow the scan.** Only chunks the scan would read are
  read, and in them only the rows the index names are checked, with the same
  fast column decoding as a scan.
- **A few rows of a chunk are decoded on their own** (Node and the browser
  reader, from 1.4). When an index names only a few rows of a chunk, or only
  a few of its rows match, just their values are decoded. The values between
  them are stepped over without being made. .NET reads each column only as
  far as the last row a query needs.

`explain(filter)` shows the choice (`strategy: 'index'` or `'scan'`), and
`{ analyze: true }` shows what it read (section 9.6).

On 200,000 transactions sorted by account (`npm run bench:proposals`):

| Query | 1.0.0 | Now |
|---|---:|---:|
| A page of one account's rows after a time | 3,785 KB, 109 ms | 102 KB, 2.2 ms |
| One day across all accounts | 7,467 KB, 206 ms | 4,938 KB, 70 ms |

In .NET, the same changes took a lookup by id from 3.7 to 2.1 ms, and an
indexed filter from 40 to 12 ms.

### 9.9 Fetching many rows by position

`get(rowId)` reads the chunk that holds the row, and the reader keeps only
the last chunk it decoded. Fetching rows **in position order** reads each
chunk once. Fetching them in any other order can read the same chunk again
and again.

So when you hold a list of row positions, for example from your own pointer
table or a join between tables, sort it first:

```js
const ordered = [...rowIds].sort((a, b) => a - b);
const rows = ordered.map((id) => reader.get(id));    // one pass over the file
```

```csharp
var rows = rowIds.Order().Select(reader.Get).ToList();    // one pass over the file
```

On 200,000 transactions sorted by account, fetching the 549 rows of one day
(`npm run bench:proposals`):

| Order | Read | Time |
|---|---:|---:|
| Time order, as the rows came | 53,815 KB | 673 ms |
| Sorted by position first | 4,895 KB | 62 ms |

If you need the rows in the original order, sort a copy for fetching and look
the rows up by position afterwards. When the rows can be described by a
filter, `find()` is better still: it reads only the chunks that can match.

### 9.10 Counting

`count(filter)` returns the number of matching rows. It reads as little as
it can, in this order:

- **From an index alone.** When sorted indexes answer the filter exactly, the
  count is the number of rows the index names, and no rows are read. That
  holds for one condition (`eq`, `in`, a range or `isNull: true`), or range
  conditions on one column, on an indexed column. `startsWith` and text
  search still check rows.
- **Whole chunks by their row counts.** A chunk whose statistics prove every
  row matches is counted without being read. For example, a date range on
  the file's first `sortedBy` column reads only the chunks at either end.
- **Only the filter's columns** of the other chunks are decoded.

So a dashboard that counts rows per month, or per status, reads a fraction
of the file. On 200,000 transactions (`npm run bench:proposals`):

| Query | 1.0.0 | Now |
|---|---:|---:|
| 12 monthly counts over a year (file sorted by time) | 5,771 KB, 104 ms | 1,062 KB, 15 ms |
| One account's count (file sorted by time, `account` indexed) | 4,766 KB, 81 ms | 57 KB, 1.2 ms |

- **.NET** counts the same way. The 12 monthly counts took 81 ms in 1.0.0
  and 32 ms now. On 1,000,000 rows, they took 257 ms and now take 16 ms.
- **The browser reader** counts the same way, and `query()` uses it for
  `total`.
- **Access keys** don't use indexes (only the owner can read them), so they
  count from chunk statistics and the partitions a filter names.

### 9.11 Column arrays for charts

A chart needs a few columns of many rows. `find()` gives an object per row,
which costs about 160 bytes each. `columnArrays()` gives one array per column
instead:

```js
const { rowCount, values, nulls } = reader.columnArrays({ at: { gte: start } }, { select: ['at', 'amount'] });
values.at;       // Float64Array of milliseconds since 1970 (UTC)
values.amount;   // Float64Array
chart.draw(values.at, values.amount);
```

| Column type | Array |
|---|---|
| `int`, `float`, `datetime` | `Float64Array` (dates as milliseconds) |
| `bool` | `Uint8Array` (1 = true) |
| Other types | A plain array |

- **Nulls:** a plain array holds `null` itself. A typed array can't, so a
  null row holds `NaN` (0 for bools), and `nulls[column]` marks it. That
  bitmap exists only when the column has nulls. Bit `i & 7` of byte `i >> 3`
  is set for row `i`.
- **Integers beyond ±2⁵³** are refused, because a `Float64Array` can't hold
  them exactly. Use `find()` for those.
- **Options:** `select` picks the columns (default: every visible one), and
  `filter`, `offset` and `limit` work as in `find()`.

200,000 rows of a date and an amount, memory kept after the call:

| Reader | Row objects | `columnArrays()` |
|---|---:|---:|
| Node | 30.7 MB | **3.3 MB** |
| Browser reader | 34.8 MB | **3.8 MB** |

The raw arrays are 3.1 MB. On a phone, a dashboard showing 250,000 rows keeps
about 5 MB instead of 43 MB.

It is also faster than `find()`: values go from the decoded columns straight
into the arrays, with no object per row and no `Date` per date. One million
rows, two columns:

| Reader | A number and a float | A date and a float |
|---|---:|---:|
| Node | 121 ms | 135 ms |
| Browser reader | 300 ms | 305 ms |

---

### 9.12 Other formats, for reference: Parquet, Arrow, SQLite, MessagePack

How JAZMIN compares with formats built for other jobs, on the same 200,000
customers as sections 9.1 and 9.2. These are for reference: they show where
JAZMIN is strong, and what it can work towards.

| Format | What it's for | Library used |
|---|---|---|
| **Parquet** | Columnar files for analytics | Node: hyparquet and hyparquet-writer. .NET: Parquet.Net |
| **Arrow IPC** | Columns as they are in memory, shared without copying | apache-arrow; Apache.Arrow |
| **SQLite** | An embedded SQL database with B-tree indexes | node:sqlite; Microsoft.Data.Sqlite |
| **MessagePack** | Binary JSON: a whole document in one go | msgpackr; MessagePack-CSharp |

- **Same work for every format:** the same rows, written to a file and
  queried from that file. Each query opens the file, as JAZMIN's do. Every
  answer is checked against the expected one.
- **Each library is used as it documents, with its defaults:**
  - JAZMIN is deflate with 3 indexes (id, name trigram, country);
  - SQLite has the same id and country indexes;
  - Parquet and Arrow have no indexes; their queries read only the columns
    they need, and the Node Parquet reader skips row groups by their
    statistics.
- **Machine and timing:** the same laptop as sections 9.1 and 9.2, on
  9 October 2026, with the 1.4 code. Each cell is the best of 2 runs, each run
  the best of 3 after a warm-up. The laptop was busier than for 9.1 and 9.2,
  so compare across a row.
- **Counting:** in both libraries JAZMIN counts without building an object
  per row, as its guides show: `count()` in Node,
  `AsQueryable<T>().Count(predicate)` in .NET. (Before, the .NET filter and
  text search built every matching row as a C# object to count them.)
- **Memory:** each operation runs in a process of its own.
  - It runs first on a file of 1,000 rows, so the library's code is loaded and
    compiled.
  - Then it runs on the real file while the process's memory is sampled
    throughout (RSS in Node, the working set in .NET).
  - The figure is how far memory rises above where it was before: objects,
    buffers and native memory (SQLite's) alike. It is the lower of 2 runs.
- **Run them yourself:**
  - Node: `npm install` then `npm run bench` in `js/bench/formats`;
  - .NET: `dotnet run -c Release --project bench/Jazmin.FormatBenchmarks` in
    `dotnet/`.

  They are kept apart from the libraries, so neither package depends on
  these formats. The memory measurement adds a few minutes.

**Node.js 24:**

| Measure | JAZMIN | Parquet | Arrow IPC | SQLite | MessagePack |
|---|---:|---:|---:|---:|---:|
| File size | **2,227 KB** | 2,935 KB | 12,027 KB | 15,340 KB | 21,626 KB |
| Write every row | 285 ms | 476 ms | 416 ms | 484 ms | **127 ms** |
| Read every row (objects) | **70 ms** | 188 ms | 726 ms | 690 ms | 225 ms |
| Sum one column | 20.8 ms | 31.5 ms | **7.8 ms** | 18.6 ms | 219.1 ms |
| Find one row by id (open → row) | 2.0 ms | 125.7 ms | 8.4 ms | **0.6 ms** | 194.1 ms |
| Filter: country = NA, age > 80 | 18.2 ms | 74.9 ms | **11.8 ms** | 20.6 ms | 224.1 ms |
| Text search: name contains 'Ndlovu' | **16.6 ms** | 27.7 ms | 21.3 ms | 27.4 ms | 229.0 ms |

**.NET 10:**

| Measure | JAZMIN | Parquet | Arrow IPC | SQLite | MessagePack |
|---|---:|---:|---:|---:|---:|
| File size | **2,232 KB** | 3,659 KB | 13,980 KB | 15,340 KB | 11,872 KB |
| Write every row | 123 ms | 98 ms | 51 ms | 476 ms | **34 ms** |
| Read every row (objects) | **39 ms** | 162 ms | 323 ms | 233 ms | 46 ms |
| Sum one column | 26.7 ms | **2.8 ms** | 5.5 ms | 14.0 ms | 48.7 ms |
| Find one row by id (open → row) | 0.9 ms | 95.8 ms | 5.3 ms | **0.4 ms** | 45.6 ms |
| Filter: country = NA, age > 80 | 6.0 ms | 12.4 ms | **5.8 ms** | 12.9 ms | 44.3 ms |
| Text search: name contains 'Ndlovu' | **6.8 ms** | 15.6 ms | 9.0 ms | 18.7 ms | 47.2 ms |

**Memory, Node.js 24** (peak memory added):

| Measure | JAZMIN | Parquet | Arrow IPC | SQLite | MessagePack |
|---|---:|---:|---:|---:|---:|
| Write every row | 109.5 MB | 180.0 MB | 230.0 MB | **16.8 MB** | 43.7 MB |
| Read every row (objects) | **66.7 MB** | 111.3 MB | 101.2 MB | 283.7 MB | 151.3 MB |
| Sum one column | 10.6 MB | 33.2 MB | 13.4 MB | **2.0 MB** | 154.1 MB |
| Find one row by id (open → row) | 0.6 MB | 87.2 MB | 12.9 MB | **0.2 MB** | 151.0 MB |
| Filter: country = NA, age > 80 | 12.4 MB | 50.1 MB | 14.4 MB | **2.1 MB** | 151.2 MB |
| Text search: name contains 'Ndlovu' | 12.1 MB | 19.0 MB | 16.0 MB | **1.8 MB** | 151.5 MB |

**Memory, .NET 10** (peak memory added):

| Measure | JAZMIN | Parquet | Arrow IPC | SQLite | MessagePack |
|---|---:|---:|---:|---:|---:|
| Write every row | 72.8 MB | 58.0 MB | 46.7 MB | **18.2 MB** | 23.8 MB |
| Read every row (objects) | 59.1 MB | 99.5 MB | 77.9 MB | **12.6 MB** | 55.7 MB |
| Sum one column | 19.3 MB | 10.5 MB | 14.1 MB | **1.8 MB** | 55.8 MB |
| Find one row by id (open → row) | 0.7 MB | 83.0 MB | 13.8 MB | **0.1 MB** | 55.7 MB |
| Filter: country = NA, age > 80 | 15.9 MB | 27.7 MB | 15.4 MB | **1.8 MB** | 55.7 MB |
| Text search: name contains 'Ndlovu' | 10.7 MB | 33.7 MB | 23.5 MB | **1.8 MB** | 55.7 MB |

SQLite needs almost no memory for a query: it reads its file a page at a time
through a small cache, and returns a count or one row. Its reads of every row
are another matter in Node (282 MB, for its row objects).

**Where JAZMIN leads:**
- **Smallest file in both, with its 3 indexes:** Parquet's is a third to two
  thirds larger, with none. Arrow and SQLite files are 5-7 times larger, MessagePack's 5-10
  times.
- **Fastest to read every row**, in both, and in Node with the least memory
  (67 MB, against 101-284 MB).
- **Fastest text search**, in both, with its trigram index: 16.6 ms in Node
  and 6.8 ms in .NET.
- **Little memory for queries that use its indexes or statistics:** finding
  one row takes 0.6 MB in Node and 0.7 MB in .NET; Parquet and MessagePack take
  56-151 MB, reading the whole file or the column first.
- **Finding one row by id:** second only to SQLite's B-tree, and 3-110 times
  faster than the formats without an index.
- **The only one with keys, encryption and per-key access** (sections 10 and
  15).

**What it can work towards** (TASKS P-25):
- **Finding one row by id:** SQLite takes 0.4-0.6 ms. JAZMIN takes 0.9 ms in
  .NET and 2.0 ms in Node.
  - In 1.4 Node decodes only the row's values (section 9.8): 2.7 -> 1.9 ms
    side by side with the code before, and 1.15 -> 0.70 ms once Node has
    optimised the code, as fast as SQLite.
  - Most of what is left in Node is the library being compiled on its first
    calls.
  - In 1.4 .NET decodes a lookup's chunk on the query's thread and reads each
    column only as far as the row: 1.6 -> 1.2 ms side by side with the code
    before, and 0.63 -> 0.49 ms for a LINQ lookup once warm.
- **Sums over a column:** Parquet.Net reads one Snappy-compressed column in
  2.8 ms and Arrow its uncompressed one in 5.5 ms, where JAZMIN takes 27 ms.
  In Node, Arrow takes 7.8 ms and JAZMIN 20.8 ms.
  - JAZMIN compresses each chunk whole, all its columns together, with
    deflate, to save space (memory first, section 20.4). A sum of one column
    decompresses all eight.
  - Closing this gap needs columns compressed apart, or a faster codec: a
    format change, for after 1.4.
- **Filters:** in Node, Arrow is about 1.5 times as fast (11.8 against
  18.2 ms); in .NET, JAZMIN is level with it (6.0 against 5.8 ms).
- **Text search for a common word:** an eighth of the names contain
  'Ndlovu'. Since 1.4 a search reads only the parts of the trigram index it
  needs, and scans when the word is in most rows (section 9.8).
  - Node: 35.0 -> 16.6 ms, the fastest here (Arrow 21.3 ms).
  - .NET: 6.8 ms, the fastest here (Arrow 9.0 ms). Loading the index costs
    .NET 1.5-3 ms per query (3.5-7 ms before 1.4 reused its buffer).
- **Writing:** MessagePack writes 2-4 times faster. It stores a document as it
  is, with no columns, compression or indexes to build.
- **Memory:**
  - The text search, since 1.4: 12 MB in Node (was 34 MB) and 11 MB in .NET
    (was 49 MB), less than Arrow's 16 and 24 MB.
  - Writing in Node adds 110 MB, against 17 MB for SQLite and 44 MB for
    MessagePack. In 1.4 index building keeps row ids as the bytes the file
    stores: before, it added 181-185 MB.
  - In .NET, a filter takes 16 MB, as Arrow's 15 MB, and a sum 19 MB against
    Arrow's 14 MB. With the default priority, chunks are decoded ahead on up
    to 4 threads; `JazminPriority.Memory` uses only the calling thread (16 MB
    for the sum).

### 9.13 A key spanning many partitions

An access key can be granted thousands of partitions: a compliance officer's
key over every customer, for example. Each partition has its own directory,
statistics and chunks, each a section of the file with a key of its own.

- **In the browser,** each read of a File or Blob is answered by another
  process: about half a millisecond in Chrome however small it is. So the
  browser reader reads the sections it knows it needs together (the
  partitions' directories when it opens, their statistics for a filter, the
  chunks a count reads), in reads of up to 1 MiB, and decrypts up to 16 at a
  time. A lookup or a page of rows reads only what it needs, as before.
- **Keep each partition's rows together** (section 15.5). A chunk belongs to
  one partition, so rows written in turn for each customer make a chunk of
  every row: the file below grows from 2.9 MB to 65 MB, and every read is
  slow however it is done. `compact({ key, regroup: true })` rewrites such a
  file with each partition's rows together (section 17.4), and `write()` with
  `regroup: true` writes it that way from the start (section 15.5).

`npm run bench:partitions` (in `js/`) writes 600,000 rows into 2,400
partitions, one per customer, and grants one key every partition and another
key one. It times opening and one filter with each key in the Node reader,
the browser reader and, with `--chrome`, the viewer in Chrome. Measured on
18 October 2026 (Linux, 4 cores of a 2.8 GHz Xeon, 16 GB, Node 22.22,
Chrome 141 headless), the median of 3 runs each, three times:

| Key spanning all 2,400 partitions, rows grouped by customer | Before | Now |
|---|---:|---:|
| Viewer in Chrome: unlock to the first page | 2.06-2.25 s | 0.29-0.36 s |
| Viewer in Chrome: a filter's first page | 2.28-2.52 s | 0.30-0.32 s |
| Viewer in Chrome: the filter's 8,572 rows counted | 3.30-3.77 s | 0.56-0.66 s |
| Viewer in Chrome: memory held afterwards | 3.5-3.6 MB | 3.6 MB |
| Browser reader in Node: open and count | 2.92-3.19 s | 1.66-1.83 s |
| Node reader: open and count | 0.46-0.50 s | 0.44-0.47 s |

- **A key for one partition** opens the file in about 50-70 ms in the viewer
  and counts in 7-14 ms, as before.
- **Memory:** what the viewer holds after the count is the same. While it
  reads, its heap peaks about 10 MB higher (+29-31 MB against +18-20 MB). In
  Node (the browser reader under Node 24, a key spanning 2,400 partitions, 600,000
  rows grouped by customer, three runs, a new process each) open and count took
  437-456 ms against 820-865 ms, held the same 13 MB after a forced collection,
  and the process peaked at 134-135 MB against 106-112 MB: a transient of
  roughly 15-25 MB that does not grow with the number of partitions (about +20 MB
  at 600, +25 MB at 2,400, +13 MB at 9,600, each about twice as fast) and does not
  change with how many sections are read together, so it is not a leak and not
  the read-ahead. With a small young generation it narrows to about 16 MB.
- **Writing** the 600,000 rows takes 1.8-2.3 s into 2,400 partitions and
  0.9-1.1 s with none. Rows in turn for each customer (600,000 chunks of one
  row) take 62-67 s to write; the viewer then shows the first page in
  4.3-4.6 s (was 9.0-10.4 s) and counts in 7.3-8.1 s (was 12.8-14.1 s), and
  holds 305 MB.


**What is protected.** In an encrypted file, the data, column names and
types, metadata and indexes are all encrypted and authenticated. The
following remain visible:

- the file size and the size of each section;
- whether a password was used.

**Keys:**

- Generate keys with `JazminKey.generate()` / `JazminKey.Generate()`.
- Get the key's text with `export()` / `Export()` and store it in a secret
  manager such as Azure Key Vault, AWS Secrets Manager or HashiCorp Vault.
  Never store it next to the file or in source control.
- Until 2.0, `toString()` / `ToString()` gives the same secret text, so a key
  put into a log line or an error message leaks it. From 2.0 it won't: an
  access key will print only its id. Use `export()` wherever you mean to save
  or send a key.
- **If the key is lost, the data cannot be recovered.**
- The `jzk1-...` text contains a checksum, so a typo produces "Key checksum
  mismatch" rather than a confusing decryption failure.

**Passwords:** suitable for people. For services, prefer keys. PBKDF2
slows down guessing, but a weak password is still weak.

**Changing a file's key or password** (when a key may have leaked, or
someone who knew it leaves):

```js
rotateKey('statements.jzm', { key: oldKey, newKey: JazminKey.generate() });
rotateKey('statements.jzm', { password: 'old one', newPassword: 'new one' });
```

```csharp
JazminFile.RotateKey(path, new JazminKeyRotation { Key = oldKey, NewKey = JazminKey.Generate() });
```

- **Only the new key or password opens the file afterwards.** Nothing is
  shared with the old version: the master key, file id, salt and every
  section's key are new.
- **Fast, because rows are not decoded:** each section is decrypted and
  encrypted again as it is stored. On a 176 MB file (200,000 rows × 300
  columns) it took 0.7 s at 138 MB in Node and 0.7 s at 45 MB in .NET,
  against 33 s at about 450 MB and 14 s at 120 MB for a full rewrite.
- **A file with appends is compacted first,** so that its earlier versions,
  still under the old key, are not kept.
- **Keys and passwords can change places:** pass `newPassword` (and
  `kdfIterations`) for a key-encrypted file, or `newKey` for a
  password-encrypted one.
- **What it can't do:** undo a leak. Anyone who held the old key and a copy
  of the old file can still read that copy.
- **Shared (access-controlled) files** (section 15) use `rotateOwnerKey`,
  below.
- **Python, Java and C** have both: `jazmin.rotate_key` and
  `jazmin.rotate_owner_key` (section 27.8), `Jazmin.rotateKey` and
  `Jazmin.rotateOwnerKey` (section 29), `jazmin_rotate_key` and
  `jazmin_rotate_owner_key` (section 28).

**If a shared file's owner key leaks:** give the file a new owner key.

```js
const { ownerKey, accessKeys } = rotateOwnerKey('collect.jzm', { key: oldOwnerKey });
// Store ownerKey.export() in your secret manager. Then, for each person:
for (const k of accessKeys) send(k.label, k.key.export()); // k.previous is the id of the key it replaces
```

```csharp
var result = JazminFile.RotateOwnerKey(path, oldOwnerKey);
foreach (var k in result.AccessKeys) Send(k.Label, k.Key.Export()); // k.PreviousKeyId: the key it replaces
```

- **Everyone gets a new access key.** Each access key carries a stamp of
  the owner key that issued it, and readers check that stamp to catch
  forged files, so no old key can work with a new owner key. Each new key
  opens exactly what the old one did: the same rows, columns, embedded
  files, label, expiry and mode.
- **Online keys need new unlock tokens:** issue them with the new owner key
  (`issueUnlockToken` / `JazminFile.IssueUnlockToken`).
- **Expired grants are dropped,** as `update()` drops them.
- **The file is rewritten** with fresh secrets throughout, as `update()`
  does. Afterwards, neither the old owner key nor any old access key opens
  it.
- **If only one person's access key leaks,** you don't need this:
  `revokeAccess()` and `grantAccess()` replace just that key (section 15).

**Sharing one file with many people:** give each person an access key that opens only their rows and
columns. See [section 15](#15-access-control-one-file-many-keys).

**Keep a shared file's master key off web pages.** It reads everything,
changes the file, and gives and takes away access, and it can't be revoked.
- **Where it belongs:** servers and tools you control. Keep it in a secret
  manager.
- **Browsers:** they refuse it (section 24). For browsing, use a full-read
  access key.

**Tampering:** any change to an encrypted file is detected. This covers
editing bytes, swapping chunks, copying sections from another file, and
stripping encryption. Plain files have CRC checks, which catch accidental
damage only.
- **When:** a reader checks each part of the file when it reads it. A change
  in a part no query reads (an index you don't use, say) goes unnoticed until
  something reads it.
- **Before you trust a file you received,** check all of it with
  `reader.verify()` or `jazmin check` (17.6).

**Do not mix attacker-supplied text and secrets in one compressed and
encrypted file** if an attacker can see the file size. Compression can leak
information through size changes (see RFC §13). For such cases, use
`codec: 'none'`.

---

## 11. Converting to and from JSON, CSV and XML

| Direction | JavaScript | .NET |
|---|---|---|
| JSON → JAZMIN | `fromJSON(text, target, options)` | `JazminConvert.FromJson(json, settings)` |
| JAZMIN → JSON | `toJSON(reader, { filter, select, pretty, omitNulls })` | `JazminConvert.ToJson(bytes, settings, filter)` |
| CSV → JAZMIN | `fromCSV(text, target, { inferTypes })` | `JazminConvert.FromCsv(csv, settings, inferTypes)` |
| CSV file of any size → JAZMIN | `importCSVFile(path, target, { inferTypes, delimiter, columns })` | `JazminConvert.FromCsvFile(path, output, settings, inferTypes, delimiter, columns)` |
| XML file of any size → JAZMIN | `importXMLFile(path, target, { inferTypes, columns })` | `JazminConvert.FromXmlFile(path, output, settings, inferTypes, columns)` |
| JAZMIN → CSV | `toCSV(reader, options)` | `JazminConvert.ToCsv(bytes, settings, filter)` |
| XML → JAZMIN | `fromXML(text, target)` | `JazminConvert.FromXml(xml, settings)` |
| JAZMIN → XML | `toXML(reader, options)` | `JazminConvert.ToXml(bytes, settings, filter)` |
| Stream to file | `exportFile(reader, 'json' \| 'csv' \| 'xml', path, options)` | `JsonFormat.Write`, `CsvFormat.Write`, `XmlFormat.Write` |
| Nested JSON / XML (section 21) | `toJSON(reader, { shape })`, `toXML(reader, { shape })`, `exportFile(..., { shape })` | `JazminShape.Parse(json).ToJson(reader)`, `.ToXml(reader)`, `.WriteJson(reader, stream)` |

Python: `reader.to_csv()`, `jazmin.from_csv` and `jazmin.import_csv_file` (section 27.11). C:
`jazmin_export_csv`, `jazmin_csv_columns` and `jazmin_writer_csv` (section 28). Java: `reader.exportCsv()`,
`Jazmin.csvColumns` and `writer.csv` (section 29). All have the same rules and write the same text: one set of
CSV vectors (`spec/conformance/csv.json`) is run by the JavaScript and .NET libraries, the Rust core, the Python
package, the C interface and the Java library.

Conversion rules worth knowing:

- **JSON:** large integers and decimals are written exactly, even beyond
  JavaScript's 2^53 limit. Dates use ISO-8601 UTC format, and binary data
  is base64. Nested columns (`list`, `object`) are written as JSON arrays
  and objects, as `json` columns are.
- **CSV:** an empty field means *null*, while `""` means an *empty string*,
  so round trips keep the difference. Types are inferred unless you set
  `inferTypes: false`; turn inference off for codes with leading zeros
  such as `0042`. Every library writes the same text for the same rows: a
  float with the fewest digits that read back as the same value (`0.1`,
  `100`, `1e+21`, `1e-7`), and the JSON text of a `json`, list or object
  value with no escapes but those JSON needs (the .NET library wrote
  `1E+21` and `C\u00F4te`, up to 1.8.9). Records end with CRLF unless you
  ask for another line end: `newline` in JavaScript, and in .NET
  `CsvFormat.Write(output, columns, rows, delimiter, "\n")` (since 1.8.10).
- **CSV: the delimiter is one character that is not a quote or a line end**
  (spec 10.2), to read and to write, and the line end to write is CRLF, LF
  or CR. Any other is refused before anything is read or written (`The CSV
  delimiter is one character`, `The CSV delimiter can't be a quote or a line
  end`, `The line end of CSV is "\r\n", "\n" or "\r"`), and no file is
  made: text written with it does not read back as the rows it was written
  from. A tab, a space and a character that is not ASCII (`§`, `€`) are
  delimiters. .NET and Java take the delimiter as a `char`, which holds no
  character above U+FFFF; half of such a character is refused. In JavaScript
  `null` is "not given": a comma, and CRLF. Up to 1.8.10 the JavaScript
  library took any text as either, and .NET a quote or a line end as the
  delimiter. The C interface says the same in its own words (`options_json:
  delimiter is not one character`), and so the Java library.
- **CSV in and XML in: a file that is not UTF-8 is refused** (`CSV is not
  UTF-8 text`, `XML is not UTF-8 text`), and no file is left. This is
  `importCSVFile` and `importXMLFile`, .NET's `FromCsvFile` and
  `FromXmlFile`, `jazmin convert`, and CSV given as bytes or as a file in
  Python, C and Java. A file from a spreadsheet is often in another
  encoding (Windows-1252, Latin-1): save it as UTF-8 first (in Excel, "CSV
  UTF-8 (Comma delimited)"). The whole file is looked at, so in XML a byte
  in a comment refuses it too, and the encoding that an XML declaration
  names is not used. A byte order mark of UTF-8 at the start is passed
  over. A file in UTF-16 or UTF-32 is refused as well, with its byte order
  mark as without: it is not UTF-8 (Windows PowerShell 5 writes UTF-16 with
  `>` and `Out-File`; in .NET, `File.WriteAllText(path,
  File.ReadAllText(path))` makes UTF-8 of such a file). **Up to 1.8.10,**
  the .NET library read a file in UTF-16 or UTF-32 that began with its byte
  order mark, and the other libraries refused it.
  **Up to 1.8.10, Python 0.6.0 and Java 0.1.0:** the JavaScript and
  .NET libraries read each byte that is not UTF-8 as `�` (U+FFFD) with no
  error, so `Renée` saved as Latin-1 was imported as `Ren�e`; and the
  JavaScript library and the Rust core (so Python, C and Java) read a CSV
  field whose closing quote stood between the bytes of a character as if
  the quote were not there.
- **JSON in: a file that is not UTF-8 is refused** (`JSON is not UTF-8
  text`), and no file is left. This is `importJSONFile`, .NET's
  `FromJsonFile` and `jazmin convert`, for an array of objects and for
  JSON Lines. The whole file is looked at: a byte in a name, or between two
  objects, refuses it as one in a value does. A file in UTF-16 or UTF-32 is
  refused as well, with its byte order mark as without; a byte order mark
  of UTF-8 at the start is passed over. Save such a file as UTF-8 first, as
  for CSV above. **Up to 1.8.10,** the JavaScript library read each byte
  that is not UTF-8 as `�` (U+FFFD) with no error, in a value and in a
  name, so `Renée` saved as Latin-1 was imported as `Ren�e`. The .NET
  library did the same for JSON Lines, and read a JSON Lines file in
  UTF-16 or UTF-32 that began with its byte order mark; for an array it
  ended in an error of the platform (`InvalidOperationException`) that did
  not say what was wrong with the file.
- **CSV in: a value that is not of its column's type is refused,** with
  its line and its column (`CSV line 3, column 'id': not a whole number
  that an int holds`), and no file is left. It is never made into another
  value. Every library reads a value from the same forms (spec 10.2), with
  no white space around it:

  | Type | Read from | Refused, for example |
  |---|---|---|
  | `int` | `5`, `-5`, `007` | `+5`, `1.5`, `1e3`, an empty text (`""`), a number that 64 bits do not hold |
  | `float` | `1.5`, `5`, `.5`, `1e3`, `NaN`, `Infinity`, `-Infinity` | `1,5`, `+1.5`, `nan`, `abc` |
  | `bool` | `true` or `false`, in any case | `yes`, `1`, `0` |
  | `decimal` | `12.50`, `-0.01`, `5` | `.5`, `5.`, `1e3`, `+5` |
  | `datetime` | `2026-03-14T22:00:00.000Z`, `2026-03-14T22:00+02:00`, `2026-03-14`, `2026-03`, `2026` | a time with no `Z` and no offset, `14 March 2026`, `2026-02-30`, a year of more than four digits |
  | `binary` | Base64, in either alphabet, with its padding or with none | white space in it, any other character |
  | `json` | JSON text; `null` is a null | text that is not JSON |

  A date alone is midnight UTC. A time must say its zone, as what it means
  would otherwise depend on the computer that reads it. The digits are `0`
  to `9`: digits of another script are text. **Since 1.8.11 in
  JavaScript and .NET:** up to 1.8.10 they read much else (an empty text in
  an `int` column as 0, `1,5` in a `float` column as 15 in .NET and NaN in
  JavaScript, `yes` as `false`, `2026-02-30` as 2 March in JavaScript), or
  ended in an error that was not the library's (`SyntaxError`,
  `FormatException`). And with the columns worked out, a whole number that
  64 bits do not hold became a float in .NET, rounded: now it is refused
  there too, as it was in JavaScript (set `inferTypes: false` to keep such
  numbers as text). Python, C and Java refused nearly all of this already;
  since Python 0.7.0 and Java 0.2.0 they also refuse `+5` in an `int`
  column, Base64 with padding that is not its own and a time with a
  fraction but no seconds (`22:00.5Z`), and read the JSON text `null` as a
  null.
- **XML:** the shape is `<jazmin><row><column>value</column></row></jazmin>`.
  Null values are left out. Column names that are not valid XML names are
  written as `<field name="...">`. A value or a column name with a
  character XML 1.0 cannot hold (a control character other than tab and the
  line ends, U+FFFE, U+FFFF) is not written: `toXML` (.NET `ToXml`) ends
  in a `JazminValidationError` (.NET `JazminValidationException`),
  `Value contains characters that XML 1.0 cannot represent`. Up to 1.8.10
  the .NET library ended in the platform's `ArgumentException` there.
- **XML out: the root and the rows can be named** (JavaScript and the
  browser library): `toXML(reader, { root: 'people', row: 'person' })`
  writes `<people><person>…</person></people>`. A name has the letters A-Z
  and a-z, digits, `_`, `.` and `-`, and begins with a letter or `_`: the
  names that are read. Any other text is refused before anything is read or
  written (`'a b' is not a valid XML element name`), and no file is made,
  as for the root of an export shape (section 21). **Up to 1.8.10 the two
  names were written as given:** a name with a space or with `<` in it
  made a file that is not XML. Check a name that comes from outside your
  program before you upgrade, or upgrade: a name with a prefix (`a:b`) or
  with a letter outside A-Z (`café`) was written before, could not be read
  back, and is refused now. The .NET library writes `jazmin` and `row` and
  takes no other names; Python, C and Java write XML by an export shape
  only, and check its root.
- **XML out: every line end of a value comes back** (spec 10.3; not yet
  released). A carriage return in a value is written as `&#xD;`, because
  an XML reader gives one that stands in a document as a line feed. So
  `a\r\nb` is written `a&#xD;` and a line feed and `b`, and any XML
  reader gives `a\r\nb` for it. In the name of a `field` a tab and a line
  feed are written `&#x9;` and `&#xA;`, as a reader gives them as spaces
  there. This holds for `toXML`, for an export shape's XML (section 21) and
  for the browser library, and for `to_xml` in Python, C and Java since
  Python 0.7.0 and Java 0.2.0. **Up to 1.8.10 a carriage return in a value
  did not come back from an XML export:** the .NET library wrote each line
  end of a value as the line end of the computer (`a\r\nb` as `a\nb` on
  Linux, `a\nb` as `a\r\nb` on Windows), and the others wrote the
  carriage return as it was, which an XML reader gives as a line feed. CSV
  and JSON always kept it.
- **XML in** (spec 10.3; since 1.8.11, see below what 1.8.10 does):
  - **A null is an element left out.** An empty element (`<n/>` or
    `<n></n>`) is the empty text, not a null.
  - **A value is read by the rule CSV has,** in the table above, and text
    that is not of its column's type is refused with its row and its
    column: `XML row 3, column 'id': not a whole number that an int holds`.
    So an empty element in an `int` column is refused: it is not 0. In a
    `string` column it is the empty text, and in a `binary` column no bytes.
  - **A row has one element for a column.** A row such as
    `<row><id>1</id><name>x</name><id>2</id></row>` is refused: `XML row 1
    has more than one element for column 'id'`.
  - **Line ends are read as XML reads them:** CR LF and a CR alone in a
    value are a line feed, and `&#xD;` is a carriage return. Up to 1.8.10
    the JavaScript library kept a carriage return as it stood, where the
    .NET library and every XML reader gave a line feed.
  - **Text outside the values is refused** (`Unexpected text in XML`), and
    so is an element inside a value, a second root element and text after
    the root. White space, comments and processing instructions may stand
    between the rows and the elements.
  - **XML that is not well-formed is refused** with a
    `JazminValidationError` (.NET `JazminValidationException`), in the
    words of the library's parser: an `&` that begins no reference
    (`x & y`), an entity other than the five XML has (`&nbsp;`), a
    reference to a character XML has not (`&#0;`), a control character,
    `]]>` in a value, an attribute twice in a tag, an end tag of another
    name, an XML declaration that is not first or not of version 1.0, a
    document with no root element. In .NET the `XmlException` is its
    `InnerException`.
  - **A name has only the letters A to Z and a to z, digits, `_`, `.`
    and `-`, and no namespace prefix.** A document with another name is
    refused, whether it is the name of an element, of an attribute or of a
    processing instruction: `XML name 'p:a' is not read: a name has the
    letters A-Z and a-z, digits, '_', '.' and '-', and no prefix (a column
    of another name is <field name="...">)`. So:
    - `<p:amount>` is refused. Take the prefix off, or write the column
      as `<field name="p:amount">`.
    - `<naïve>` is refused. Write `<field name="naïve">`, which is
      what `toXML` writes for such a column.
    - An attribute with a prefix is refused (`xsi:nil="true"`,
      `xsi:type`). For a null, leave the element out.
    - Namespace declarations are passed over (`xmlns="..."`,
      `xmlns:xsi="..."`), so the XML of .NET's `XmlSerializer` and of
      `DataTable.WriteXml` is read as before; and so are `xml:lang` and
      `xml:space`.

    In .NET a prefix that was never declared, and a name with a character
    that XML has in no name, are refused in the words of the platform's
    parser.
  - **A document with a `<!DOCTYPE` is refused:** `XML with a document
    type declaration (DOCTYPE) is not read` (in .NET, the words of the
    platform's parser). No DTD is ever read, and a document that has one can
    say other text than is read without it. When the line only names the
    kind of document, take it out.
  - A refused import leaves no file.

  **Up to 1.8.10,** of two elements for one column the later was kept and
  the other dropped without a word. An empty element in an `int` or `float`
  column was 0 in JavaScript and a `FormatException` in .NET, and other
  values were read as CSV values were (`1,5` as 15 in .NET, `yes` as
  `false`). **The .NET library stopped reading at text between two rows:
  the rows after it were left out, with no error.** The JavaScript library
  read the rows of a second root element as more rows. And XML that is not
  well-formed was an `XmlException` in .NET: code that catches that must
  catch `JazminValidationException` since 1.8.11. **The
  JavaScript library read text that is not well-formed XML:** `&#0;` as
  the character 0, `x & y` as it stood, `<a>1</b>` as a value, an
  attribute twice as its first, and `&constructor;` as the text of a
  JavaScript function; `&#x110000;` ended in a `RangeError`; and it passed
  over a `<!DOCTYPE`. The .NET library read an XML declaration of version
  `1.00`, or with an encoding that is no name. **An element with a prefix
  was one column in JavaScript and another in .NET:** `<p:a>` was the
  column `p:a` in JavaScript and `a` in .NET. The .NET library read a
  name with a letter outside ASCII, which the JavaScript library refused;
  and both read `<a xsi:nil="true"/>` as the empty text.

### 11.1 Large CSV and XML files

`importCSVFile` and `importXMLFile` (.NET `JazminConvert.FromCsvFile` and
`FromXmlFile`) read a file a block at a time, so its size doesn't matter.
They read it twice: first to work out the column types, as `fromCSV` and
`fromXML` do, then to write the rows. CSV and XML files are read as UTF-8,
and one whose bytes are not UTF-8 is refused (section 11); for XML that is
whatever encoding its XML declaration names. A file in UTF-16 or UTF-32 is
refused too, by every library, with a byte order mark as without.

```js
import { importCSVFile } from '@smithsoft-studios/jazmin';

importCSVFile('transactions.csv', 'transactions.jzm', { indexes: { account: 'sorted' } });

// With the columns known (here, those of a file it was exported from), each value is read as its column's
// type and the file is read once. Every header name must be one of the columns, and none may be there twice.
importCSVFile('export.csv', 'back.jzm', { columns: reader.columns });
```

```csharp
JazminConvert.FromCsvFile("transactions.csv", "transactions.jzm");
JazminConvert.FromCsvFile("export.csv", "back.jzm", columns: reader.Columns);
JazminConvert.FromXmlFile("transactions.xml", "transactions.jzm");
```

In XML a column can first appear in a later row: it is then nullable, as
`fromXML` infers it. With `columns`, every element must name one of them.

A 1 GB file:

| Library | CSV (10 million rows) | XML (4.6 million rows) |
|---|---:|---:|
| .NET | 14 s, **63 MB** | 11 s, **65 MB** |
| Node, with `--max-old-space-size=64 --max-semi-space-size=2` | 44 s, **92 MB** | 48 s, **86 MB** |
| Node, without those flags (it collects garbage late) | 32 s, 316 MB | 41 s, 250 MB |

With `fromCSV` or `fromXML`, Node holds the text and then every row as an
object: a 200 MB file took 1.6 GB (CSV) and 1.3 GB (XML).

### 11.2 Rows as a JSON stream or JSON tokens (.NET)

For code that already consumes JSON, a query's rows can be read as JSON
without writing it to a file or a string first:

```csharp
using Jazmin.Formats;

// Bytes, written as they are read: for any System.Text.Json pipeline, or an HTTP response.
using var stream = new JazminJsonStream(reader, JazminFilter.Eq("account", "ACC-100001"), new() { Select = ["at", "amount"] });
await foreach (var line in JsonSerializer.DeserializeAsyncEnumerable<StatementLine>(stream)) { /* ... */ }
// ASP.NET: return Results.Stream(new JazminJsonStream(reader), "application/json");

// Tokens, one at a time, as Newtonsoft's JsonReader gives them: no JSON text is written or parsed.
using var json = new JazminJsonReader(reader);
while (json.Read())
{
    if (json.TokenType == JazminJsonToken.PropertyName) Console.Write($"{json.Path} = ");
    else if (json.Value is not null) Console.WriteLine(json.Value);
}
```

- **The JSON is that of `JazminConvert.ToJson`:** an array of row objects,
  the same bytes. `JazminJsonStream` takes `Formatting` and
  `NullValueHandling` as `ToJson` does.
- **Tokens:** `StartArray`, `StartObject`, `PropertyName`, `Integer` (a
  `long`), `Float` (a `double`, or a decimal as its exact text), `String`,
  `Boolean`, `Null`, `Date` (a UTC `DateTime`), `Bytes` (a `byte[]`),
  `EndObject` and `EndArray`. A `json` column's value comes as nested tokens.
  `Depth` and `Path` (`[3].amount`, `[3].extra.tags[0]`) are as in Newtonsoft.
- **Memory stays low however many rows the query returns:** the stream holds
  about 64 KiB of text at a time. 200,000 rows × 300 columns (1.3 GB of JSON
  from a 135 MB file): the stream 7.1 s at 63 MB, the token reader 4.8 s
  (120 million tokens) at 62 MB, and `DeserializeAsyncEnumerable` over the
  stream 13 s at 70 MB.

### 11.3 Rows as an Arrow IPC stream (.NET)

A query's rows can be read as an [Apache Arrow](https://arrow.apache.org/) IPC stream straight from the main `Jazmin`
package, which **depends on nothing** — the bytes are the Apache Arrow columnar format (version 1, metadata version 5),
the same the Rust core, Python and C libraries read and write, so a .NET-written stream parses in pyarrow, polars or
DuckDB, and a stream any of them wrote is read here. This mirrors Python's `to_arrow_ipc`.

```csharp
using Jazmin;

using var reader = JazminReader.Open("people.jzm");

// A query's rows as Arrow IPC bytes. Same controls as Find: filter, Select, Offset, Limit, Reverse.
byte[] ipc = reader.ToArrowIpc(JazminFilter.Eq("country", "ZA"), new() { Select = ["id", "score"] });

// Read an Arrow stream's rows back (columns taken from the schema, or pass your own).
var (columns, rows) = JazminArrow.ReadRows(ipc);
IReadOnlyList<JazminColumn> fromSchema = JazminArrow.ArrowColumns(ipc);   // column discovery only

// GetRow(row) is the stored-index single-row primitive (it throws on an out-of-range or deleted index).
byte[] one = reader.GetRow(42);
// GetRows is a live-row window — a convenience over the windowed query (the count live rows from the start-th live
// row, as ToArrowIpc with Offset/Limit). Logical, not stored-index: deleted rows are skipped.
byte[] page = reader.GetRows(start: 1000, count: 100);   // start past the last live row → an empty stream; count is clamped

// Write an Arrow stream's rows into a new file, or into an append/update's Insert.
using var writer = JazminWriter.Create("copy.jzm", JazminArrow.ArrowColumns(ipc));
writer.WriteArrow(ipc);
```

With `masked: "merge"` each masked column (section 15.7) is one column as viewers show it, as `ExportView` gives it;
`revealMasked` / `revealOnly` say which unlocked ones give their values. The type mapping is the same table as Python's
(section 27.5): `datetime` → `timestamp[ms, tz=UTC]`, `decimal` → a `string` with the field metadata `jazmin:type` =
`decimal`, `json` → a `string` with the extension type `arrow.json`, `list`/`object` → Arrow `list`/`struct`.

The optional **`Jazmin.Arrow`** package adds conversions to and from Apache.Arrow's own objects, layered over this raw
byte surface (it references the `Apache.Arrow` NuGet; the main package does not):

```csharp
using Jazmin.Arrow;

Apache.Arrow.Table table = reader.ToArrow();             // or ToArrowBatches(...) for RecordBatches
var (cols, rows) = ArrowInterop.FromArrow(table);        // an Apache.Arrow table's rows for a writer/append/update
writer.WriteArrow(table);                                // or straight into an open writer
```

---

## 12. Errors and troubleshooting

| Message | Cause | Fix |
|---|---|---|
| `This file is encrypted - supply a key or password` | Opened without a key | Pass `key` / `password` |
| `Key checksum mismatch - the key text is mistyped or corrupted` | Typo or truncated key text | Copy the key again |
| `Decryption failed - wrong key/password or the data was tampered with` | Wrong key, or modified file | Check the key; restore the file from backup |
| `A key was supplied but the file is not encrypted` | You expected an encrypted file but got a plain one | Investigate the source: this guards against a downgrade attack |
| `Missing trailer - file is truncated or incomplete` | Writer crashed, or the copy was cut short | Re-create or re-copy the file |
| `Section 'chunk/3' failed its CRC-32 check` | Disk or transfer corruption | Restore the file from backup |
| `Column 'age': expected an integer, got string` | Wrong value type | Fix the data or the column type |
| `Row 12: unknown column 'nme'` | Typo in a property name | Fix the name (or remove the extra property) |
| `Invalid filter: unknown column 'x'` | Filter names a column that does not exist, or one your access key cannot see | Check `reader.columns` |
| `This file uses a pre-release JAZMIN draft format` | Written by a JAZMIN version from before format 1.0 | Write it again from its source data |
| `This file needs the 'x' feature, which this JAZMIN reader does not support` | Written by a newer JAZMIN that uses a newer feature | Upgrade JAZMIN |

## 13. Limits

| Item | Limit |
|---|---|
| Section (chunk/index/header) size | 4 GiB each |
| Integers | 64-bit signed |
| Dates | Millisecond precision. .NET supports years 1–9999 |
| Nested columns | 64 levels of lists and objects within one another |
| Rows per file | 2^53 in JavaScript, 2^63 in .NET |
| Updates | By rewrite with atomic replace (section 16), or by append for frequent changes (section 17) |
| Concurrency | Readers and writers are single-threaded objects. Open one per thread |
| Browser | `@smithsoft-studios/jazmin/browser` (section 24) reads every file except Brotli-compressed ones, and writes files with one key, a password or none |
| Large JSON import | Streams with `importJSONFile` / `JazminConvert.FromJsonFile` at any size. `fromJSON` / `FromJson` (text in memory) are for small inputs |
| Large CSV and XML import | Streams with `importCSVFile` / `importXMLFile` (.NET `FromCsvFile` / `FromXmlFile`) at any size (section 11.1) |
| Partial-access keys | Yes, by partition and/or column group (section 15) |

## 14. Recipe: one large file, processed section by section

**The problem this solves.** A large JSON file (say 300 MB) holds many
sections, such as one per client statement. Each PDF needs only one section.
With JSON, every section means reading and parsing the *whole* file again.
That is slow and memory-hungry, and the usual workaround is to split the
JSON into thousands of small files.

**With JAZMIN:**

1. Convert the JSON once, streaming.
2. Open the result once. This reads only the header.
3. Ask for each section as you need it. Only the chunk(s) holding that section
   are read and decompressed.

### 14.1 Measured on a 271 MB statement file

The test file has 1.37 million lines in 5,000 sections, about 274 lines
each. You can re-run it with `node bench/sections.js 300 5000`.

| | Old: reload the JSON per section | **JAZMIN** |
|---|---:|---:|
| Time to get one section | 1.3 s | **0.3–0.4 ms** (p99: 3.4 ms) |
| All 5,000 sections | ≈ 1.8 hours | **1.5–2 s** |
| Peak memory of the process | 1,659 MB | **73–85 MB** (an idle Node process is ~50 MB) |
| One-off conversion | — | 9 s, 71 MB peak, file 23.6 MB |
| Pre-splitting into thousands of files | needed | **not needed** |

Peak memory is measured for the whole process, with Node's standard
`--max-old-space-size` and `--max-semi-space-size=2` flags. Without the
second flag, Node on a machine with plenty of RAM lets short-lived garbage
grow to about 150 MB before collecting it. That is harmless but makes memory
graphs look worse. For many PDF workers on one server, set both flags.

### 14.2 Compared with *streaming* JSON readers

Streaming JSON readers (Newtonsoft `JsonTextReader`, System.Text.Json
`DeserializeAsyncEnumerable`, or a streaming parser in Node) fix JSON's
*memory* problem, but not its *access* problem. To reach a section, they must
read from the start of the file to that section.

| Same 271 MB file | Streaming JSON | **JAZMIN** |
|---|---:|---:|
| Section near the start | 2–48 ms | **0.3–1.8 ms** |
| Section in the middle | 0.7–1.3 s | **0.3–1.8 ms** |
| Section at the end | 1.3–2.6 s | **0.3–1.8 ms** |
| All 5,000 sections, one at a time | ≈ 1.2–1.7 hours | **1.4–2.3 s** |
| Memory allocated per section (.NET) | up to 416 MB (STJ), 747 MB (Newtonsoft) | **≈ 3 MB** |
| Full sequential read, Node | 3.2 s | **1.3 s** |
| Full sequential read, .NET, raw rows | STJ 1.2 s, Newtonsoft 1.7 s | **0.9 s** |
| Full sequential read, .NET, into C# objects | STJ **1.2 s**, Newtonsoft 1.7 s | 1.4 s |

The only case where streaming JSON leads is reading *everything once* into
C# objects with System.Text.Json, by about 15%. Re-run with
`dotnet run -c Release -f net10.0 --project bench/Jazmin.Benchmarks -- streaming statements.json 5000`.

### 14.3 JavaScript

```js
import { importJSONFile, open } from '@smithsoft-studios/jazmin';

// Once (e.g. when the data arrives): streams the JSON, never loads it whole.
// Works with a JSON array or JSON Lines. Add `key` to encrypt.
importJSONFile('statements.json', 'statements.jzm', { indexes: { section: 'sorted' } });

// In the PDF worker: open once, then fetch sections on demand.
const reader = open('statements.jzm');
for (const sectionId of sectionIds) {
  const lines = [...reader.find({ section: sectionId })];   // only this section's rows
  await renderPdf(sectionId, lines);                         // e.g. Puppeteer page.setContent + page.pdf
}
reader.close();
```

To process **every** section in file order, stream the rows and group
consecutive ones. That needs no index and reads each chunk exactly once:

```js
function* bySection(rows, column) {
  let current;
  let batch = [];
  for (const row of rows) {
    if (batch.length && row[column] !== current) {
      yield [current, batch];
      batch = [];
    }
    current = row[column];
    batch.push(row);
  }
  if (batch.length) yield [current, batch];
}

for (const [sectionId, lines] of bySection(reader.rows(), 'section')) await renderPdf(sectionId, lines);
```

### 14.4 .NET

```csharp
// Once: streams the JSON (array or JSON Lines), never loads it whole.
JazminConvert.FromJsonFile("statements.json", "statements.jzm", new JazminSerializerSettings
{
    Indexes = new() { ["section"] = new[] { JazminIndexKind.Sorted } },
});

// In the worker: open once, fetch sections on demand.
using var reader = JazminReader.Open("statements.jzm");
foreach (var sectionId in sectionIds)
{
    List<StatementLine> lines = reader.Query<StatementLine>(l => l.Section == sectionId).ToList();
    await RenderPdfAsync(sectionId, lines);
}
```

### 14.5 Getting the best results

- **Declare the order:** pass `sortedBy: ['section']` (or `SortedBy`) when converting or writing. The reader
  then finds a section by binary search, and updates keep the order.
- **Keep each section's rows together.** Statement data usually already is.
  Then even *without* an index, chunk statistics take the reader straight to
  the right chunk. A `sorted` index on the section column makes lookups
  slightly faster, and still finds rows that are scattered through the file.
- **Open once per worker, not once per section.** Opening reads the header,
  which is cheap (3 ms here), but there is no need to repeat it.
- **One reader per thread or worker.** Readers are not thread-safe.
- **Encrypt for transport and storage** by adding `key` (or `Key`). In
  these tests, reading encrypted sections costs about the same as reading
  plain ones. Fetch the key from your secrets endpoint at start-up and pass
  the `jzk1-...` text straight to `JazminKey.parse` / `JazminKey.Parse`.
  Never log it.

## 15. Access control: one file, many keys

An access-controlled file has one **owner key** (`jzk1-...`) and any number of
**access keys** (`jza1-...`). Each access key sees only what it was granted:

- **Partitions:** all rows sharing a value of one column (`partitionBy`), for
  example one client's statement section.
- **Column groups:** named sets of columns, for example `pii: ['salary',
  'idNumber']`. All other columns are in the default group `*`.

| Who | Can read | Can write / update / grant |
|---|---|---|
| Owner key | everything, using indexes | yes, and is the only key that can |
| Access key | only its granted rows and columns; other rows are simply not returned | no |
| Any other key | nothing (*not granted* or *not signed by the owner of this key*) | no |

Every access-controlled file is **digitally signed by the owner**. An access
key cannot produce a file that verifies as the owner's, and readers reject
files whose signature or contents were changed.

### 15.1 JavaScript

```js
import { JazminKey, open, write, grantAccess, revokeAccess } from '@smithsoft-studios/jazmin';

const owner = JazminKey.generate();          // keep in your secret store; it controls the file
const bob = owner.createAccessKey();         // send bob.export() to Bob (e.g. via your secrets API)

write('statements.jzm', lines, {
  key: owner,
  sortedBy: ['section'],                     // keeps each section in one place (fast + small)
  access: {
    partitionBy: 'section',
    columnGroups: { pii: ['salary', 'idNumber'] },
    grants: [{ key: bob, rows: ['ACC000123'], columns: ['*'], label: 'Bob' }],
  },
});

const view = open('statements.jzm', { key: bobKeyText });   // jza1-... text works directly
view.columns;          // no salary / idNumber
[...view.rows()];      // only section ACC000123
view.hiddenRowCount;   // how many rows Bob may not see
view.access;           // { isOwner: false, visiblePartitions: ['ACC000123'], visibleColumnGroups: ['*'], ... }
// The owner's view also lists the grants and, in groupColumns, the columns of each column group:
// { '*': ['section', 'name', ...], pii: ['salary', 'idNumber'] }
// Each grant: { keyId, rows, columns, label, mode, expires, files } - files: the key's extra file groups (next
// release; .NET JazminGrantInfo.Files), so a tool can change a grant without losing them: a new grant replaces it whole.
// grantAccess() for a key already granted changes only what it is given: Carol keeps her expiry, online mode and file
// groups below. A key not granted before gets every partition and column group it is not given: say both (15.5).
// A label is the owner's note: it is kept in the owner's part of the file, so only the owner key reads it. A key
// holder's reader, and a document's `jazmin.access`, carry no label; a page that names a role works it out from
// visibleColumnGroups or visiblePartitions.

grantAccess('statements.jzm', owner, carol, { rows: '*', columns: ['*', 'pii'], label: 'Auditor' });
revokeAccess('statements.jzm', owner, bob);  // Bob cannot open the new version
```

### 15.2 TypeScript

```ts
import { JazminKey, open, write, type AccessOptions } from '@smithsoft-studios/jazmin';

const owner = JazminKey.generate();
const bob = owner.createAccessKey();
const access: AccessOptions = {
  partitionBy: 'section',
  columnGroups: { money: ['amount'] },
  grants: [{ key: bob, rows: ['B'], columns: ['*'], label: 'Bob' }],
};
write('shared.jzm', [{ section: 'A', amount: 1 }, { section: 'B', amount: 2 }], { key: owner, sortedBy: ['section'], access });
const bobView = open('shared.jzm', { key: bob.export() });
console.log([...bobView.rows()], bobView.hiddenRowCount); // [ { section: 'B' } ] 1
```

### 15.3 .NET

```csharp
var owner = JazminKey.Generate();
var bob = owner.CreateAccessKey();                       // bob.Export() -> "jza1-..."

using (var writer = JazminWriter.Create("statements.jzm", columns, new JazminWriteOptions
{
    Key = owner,
    SortedBy = ["section"],
    Access = new JazminAccessOptions
    {
        PartitionBy = "section",
        ColumnGroups = new() { ["pii"] = ["salary", "idNumber"] },
        Grants = [new JazminGrant(bob) { Rows = ["ACC000123"], Columns = ["*"], Label = "Bob" }],
    },
}))
{
    foreach (var line in lines) writer.WriteValues(line.Section, line.Number, line.Salary, line.IdNumber);
}

using var view = JazminReader.Open("statements.jzm", new JazminReadOptions { AccessKey = JazminAccessKey.Parse(bobKeyText) });
var mine = view.Query<StatementLine>(l => l.Section == "ACC000123").ToList();   // hidden columns stay default
Console.WriteLine($"{view.RowCount} visible, {view.HiddenRowCount} hidden");

// AllRows and AllColumns: since 1.8.10. Before it, Rows and Columns left out (null) are all (section 15.5).
JazminFile.GrantAccess("statements.jzm", owner, new JazminGrant(carol) { AllRows = true, AllColumns = true, Label = "Auditor" });
JazminFile.RevokeAccess("statements.jzm", owner, bob);
```

### 15.4 Performance (1.37M lines, 5,000 sections, one client key per section)

| | JavaScript | .NET |
|---|---:|---:|
| Write | 2.0 s | 1.2 s |
| Client: open file + read own section | 1.7 ms | 1.6 ms |
| Owner: open file + read one section | 2.1 ms | 1.8 ms |
| Owner: per section, file already open | 0.27 ms | 0.21 ms |

(`bench/access.js` grants one client key; the .NET benchmark grants 5,000.)

**Owner lookups by an index** (an id, a few values) read only the partitions
that hold the matching records. The file keeps a small chunk map for the
owner: which partition each chunk of records is in. So the time doesn't grow
with the number of partitions. Finding one record by id in a file of 250,000
records:

| Partitions | JavaScript | .NET |
|---:|---:|---:|
| 100 | 1.7 ms (4.9 ms without the map) | 3.1 ms (5.0 ms without) |
| 1,000 | 2.0 ms (49 ms without) | 2.7 ms (28 ms without) |

Files written before the map existed get one at their next compaction or
full rewrite; until then they read every partition's chunk directory.

**Appends** don't read the partitions either: a one-record append to the same
file takes about the same time with 1,000 partitions as with 100 (JavaScript
16 and 12 ms, .NET 23 and 14 ms; before, 57 and 16 ms, and 41 and 16 ms).

Opening reads only what the key needs: a short signed list of key-slot pages,
the one page that holds its slot, the header, and its own partitions' chunk
directories. So a client's open stays about the same however many keys the
file has: 1.4 ms in .NET with 1, 5,000 or 50,000 keys. The owner reads a
partition's directory the first time it reads that partition. The .NET
figures are steady-state; the first few calls in a new process include JIT
compilation.

### 15.5 Good to know

- **Say a grant's rows and its columns.** A grant that leaves out its rows opens every partition, and one that
  leaves out its columns opens every column group (spec 7.6). So a line left out by mistake gives a key the whole
  file. Say both, with the word for "all" when that is what you mean:

  | Library | Every row | Every column | A grant that leaves one out |
  |---|---|---|---|
  | JavaScript | `rows: '*'` | `columns: '*'` | opens all, with a warning (since 1.8.10) |
  | .NET | `AllRows = true` (since 1.8.10) | `AllColumns = true` (since 1.8.10) | opens all, with a warning (since 1.8.10) |
  | Python | `"rows": "*"` | `"columns": "*"` | opens all, with a warning (since 0.7.0) |
  | Java | `allRows()` | `allColumns()` | is refused |
  | C | `"rows": "*"` | `"columns": "*"` | opens all, and says nothing |

  The next major versions of the JavaScript, .NET and Python libraries refuse such a grant, as Java does. Until
  then each warns in its own way, and can make it an error now:

  - **JavaScript:** a `DeprecationWarning` with the code `JAZMIN_GRANT_ALL`, once in a process.
    `node --trace-deprecation` shows where the grant was given and `--no-deprecation` hides it.
    `node --throw-deprecation` stops the process with it, which suits a test run: Node throws it after the call, so
    the file has been written by then.
  - **.NET:** a trace warning (`System.Diagnostics.Trace`), once in a process: the debugger's output shows it, and
    so does any trace listener the program has. `AppContext.SetSwitch("Jazmin.RequireGrantRowsAndColumns", true)`
    refuses such a grant now, with a `JazminValidationException`. A grant that says `AllRows` and also lists `Rows`
    is refused (and so for columns).
  - **Python:** a `FutureWarning` at the line that gave the grant, shown once for that line.
    `python -W error::FutureWarning` refuses such a grant now, before anything is written.

  The grants a file has are carried over by an update, an append and a key rotation as they are, with no warning.
  `grantAccess` (JavaScript) and `grant_access` (Python) change only what they are given for a key that has a
  grant, and warn of nothing; for a key with no grant they open every row and column they are not given, and say
  so. In .NET a grant given to `GrantAccess` is a whole grant: say its rows and its columns each time. A grant made
  again from the owner's list (`reader.Access.Grants`, where `Rows` and `Columns` are null for all) says
  `AllRows = info.Rows is null` and `AllColumns = info.Columns is null`.
- **Keep each partition's rows together** (for example `sortedBy` the
  partition column, or `regroup`, below). A chunk belongs to exactly one
  partition, so interleaved rows produce many tiny chunks (section 9.13
  measures it). The partition column and the `sortedBy` columns must be in
  the default column group `*`, because every key needs them.
- **Rows that arrive mixed: `regroup`.** When rows come in the order they
  happened (each city's sales in turn, say), the writer can group them:

  ```js
  write('sales.jzm', rows, { columns, key: owner, access: { partitionBy: 'city', grants }, regroup: true });
  ```

  ```csharp
  var options = new JazminWriteOptions { Key = owner, Access = new() { PartitionBy = "city", Grants = grants }, Regroup = true };
  ```

  ```python
  # Python (since 0.3.0); in the Rust core, WriteOptions { regroup: true, .. }
  jazmin.write("sales.jzm", columns, rows, key=owner, access={"partition_by": "city", "grants": grants}, regroup=True)
  ```

  All four store the same rows in the same order: the Rust core and the
  Python package hold rows back and write them out as JavaScript and .NET
  do, counting text by its UTF-16 units as they do.

  - **The stored order changes.** Rows are stored grouped by partition, each
    partition's rows in the order given. `rows()`, `get(n)` and row numbers
    follow the stored order, not the order given. Every key still sees
    exactly its rows and columns; sort or filter when order matters.
  - **Memory stays bounded.** The writer holds back at most 65,536 rows, or
    about 16 MB as `chunkBytes` counts them. A partition's rows are written
    once they fill a chunk; at the limit, the partitions holding the most
    are written, until half the limit is held. A few partitions never reach
    it (8 partitions hold at most 8 chunks of rows). With hundreds of
    partitions or very wide rows, chunks are then smaller than `chunkRows`,
    but still far from one per row: 600,000 streamed rows in 2,400
    partitions made about 15,500 to 16,000 chunks (the JS and .NET
    benchmarks write different random text; given the same rows, both
    libraries store the same chunks), where nearly every row would be a
    chunk. In Node the rows held are kept as bytes
    outside the JavaScript heap; in .NET as values. A row held keeps its own
    copy of its values, so a buffer or list reused for the next row is fine.
  - **Text can take twice the bytes counted.** `chunkBytes` counts a
    character as one byte. Held text takes two bytes a character in .NET,
    and in Node too when it has any character beyond Latin-1 (`€`, Greek,
    Cyrillic, Chinese, emoji). Measured in Node with 60,000 rows of 1,000
    characters in 100 partitions, 16 MB counted as held: peak memory
    95-96 MB for Latin text, 133-136 MB for Chinese text (three runs each,
    23 October 2026, the machine below).
  - **`sortedBy`** must start with the partition column (the rows then
    arrive grouped, and are written as given); any other order is refused,
    as `compact({ regroup: true })` refuses it.
  - **Off by default:** without it, files are written exactly as before.
    In JavaScript, `reader.advise()` points at it when a file's partitions
    are spread out (section 25.1).
  - **Measured** with the setup of issue #275: 50,000 rows, `partitionBy`
    city of 8 in random order, a column group `private` holding `note`, and
    grants for Durban, Cape Town and head office. Three runs each,
    interleaved, on 22 October 2026 (Windows 11, Core i7-3820 at 3.6 GHz,
    4 cores, Node 24.22, .NET 10); peak memory is the process's peak RSS
    (Node) or peak working set (.NET):

    | 50,000 rows | Rows as given | `regroup` |
    |---|---:|---:|
    | JS, an array: time | 12.3-20.7 s | 0.34-0.41 s |
    | JS, an array: peak memory | 462-467 MB | 136 MB |
    | JS, streamed (a generator): time | 12.2-12.9 s | 0.59-0.71 s |
    | JS, streamed: peak memory | 422-452 MB | 96 MB |
    | JS: file, chunks | 11.90 MB, 43,835 | 0.46 MB, 16 |
    | .NET, an array: time | 3.2-3.4 s | 0.35-0.36 s |
    | .NET, an array: peak memory | 157-167 MB | 80-81 MB |
    | .NET, streamed: time | 3.2-3.4 s | 0.44-0.50 s |
    | .NET, streamed: peak memory | 149-152 MB | 69-70 MB |
    | .NET: file, chunks | 12.59 MB, 43,762 | 0.84 MB, 16 |

    The same rows already grouped by city, written without `regroup`, took
    0.56-0.58 s and 96 MB (JS) and 0.34-0.38 s and 53 MB (.NET). With
    400,000 streamed rows, `regroup` took 3.3-3.6 s and 126-127 MB in JS
    (grouped rows: 3.1-3.6 s, 137-138 MB), and 1.65-1.82 s and 85-87 MB in
    .NET (grouped rows: 0.98-1.11 s, 59-61 MB): holding the rows costs .NET
    about 0.7 s and 25 MB there. The two benchmarks' random text differs, so
    compare file sizes within a library.

    The Rust core through Python, and JavaScript, with the same 200,000
    streamed rows of four columns in 100 partitions in random order (an
    owner key and one grant; five runs each, 18 December 2026, in Docker on
    a Windows 11 workstation):

    | 200,000 rows | Rows as given | `regroup` |
    |---|---:|---:|
    | Core (Python): time | 5.37-5.39 s | 0.27-0.28 s |
    | Core (Python): peak memory | 120-121 MB | 30 MB |
    | Core: file | 25.2 MB | 1.00 MB |
    | JS: time | 8.88-9.02 s | 0.26-0.27 s |
    | JS: peak memory | 338-346 MB | 121-122 MB |
    | JS: file | 25.4 MB | 1.00 MB |
- **Revoking a key protects new versions only.** Every update writes fresh
  secrets, so a revoked key cannot open the new file. Copies of the old file
  that the person already has remain readable with their old key.
- **Hidden from key holders:** other partitions' rows, statistics and chunk
  directories, and the names and types of columns in groups they were not
  granted.
- **Not hidden from key holders:** the default group's column names and
  types, file metadata, how many partitions there are, and the size of each
  section. Do not put secrets in metadata or in the default group's column
  names.
- **Statistics:** scans skip chunks using their min/max statistics, as in
  ordinary files: a key's scans over its own partitions, and the owner's
  searches across all partitions.
- **Only the owner uses indexes**, because an index would reveal every
  partition's values. Access keys don't need them: their own rows are found
  directly.
- **Key delivery:** fetch the access key text from your secrets endpoint at
  start-up and pass it to `open` / `JazminAccessKey.Parse`. Never log it. The
  key's `id` (`bob.id`, `bob.Id`) is safe to log.

### 15.6 Sending records back to the owner

People in the field capture records, often offline, and the owner files them
into the shared file. Only the owner's key can change the shared file, so a
person sends their records back in a small file of their own:

- **The submission key:** each access key has one. It's sealed in that key's
  slot of the shared file, so a person gets it only by opening the shared file
  with their access key, plus the unlock token for an online grant
  (`reader.submissionKey`). The owner derives the same key from the owner key
  and the access key's id.
- **What a submitted file proves:** a file locked with that key was made by
  someone who opened the shared file with that access key. An access key that
  leaked, without the shared file, isn't enough to send anything.
- **Filing:** the owner checks that the sender still has a grant, opens the
  file with the sender's submission key, and appends its rows.
  `fileSubmission()` does all of this, with the rules below.
- **Safety:** the submission key opens nothing in the shared file. Neither
  the owner key nor the access key can be worked out from it.

```js
// The phone or field app (holds Bob's access key only): open the shared file, then send records back.
const key = open('shared.jzm', { key: bobKeyText }).submissionKey;    // in a browser: (await JazminBrowser.open(file, { key })).submissionKey
write(null, records, { columns, key });
// The filing service (holds the owner key), told the sender's key id with the upload:
accessKeyOf('shared.jzm', owner, keyId);                               // refuses a key with no grant
const sent = open(upload, { key: owner.submissionKey(keyId) });       // refuses a file made without the sender's key
append('shared.jzm', { key: owner, insert: [...sent.rows()].map((r) => ({ ...r, section: 'B' })) });
```

```csharp
var key = JazminReader.Open("shared.jzm", new JazminReadOptions { AccessKey = bob }).SubmissionKey;   // field app
JazminFile.AccessKeyOf("shared.jzm", owner, keyId);                                                  // filing service
using var sent = JazminReader.Open(upload, new JazminReadOptions { Key = owner.SubmissionKey(keyId) });
```

**Filing with the library:** `fileSubmission()` applies every rule below in one
call: one read of the shared file and one append.

```js
import { JazminSubmissionRejectedError, fileSubmission } from '@smithsoft-studios/jazmin';

try {
  const result = fileSubmission('shared.jzm', upload, { key: owner, keyId, receivedAt: Date.now() });
  // { sender, filed, updated, duplicates, files, ignoredColumns }
} catch (error) {
  if (error instanceof JazminSubmissionRejectedError) { /* tell the sender error.message; keep the batch aside */ }
  else throw error;                                     // the file busy, a full disk: try again later
}
fileSubmission('shared.jzm', upload, { key: owner, keyId, dryRun: true }); // what would be filed, writing nothing
```

```csharp
try
{
    var result = JazminFile.FileSubmission("shared.jzm", upload, new JazminFileSubmissionOptions { Key = owner, KeyId = keyId, ReceivedAt = DateTimeOffset.UtcNow });
}
catch (JazminSubmissionRejectedException rejected) { /* tell the sender rejected.Message */ }
```

| Option | Default | |
|---|---|---|
| `keyId` | (required) | The sender's access key id, sent with the upload |
| `receivedAt` | now | When the batch arrived, by your server's clock |
| `idColumn` | `id` | The column that identifies a record |
| `onDuplicate` | `replace` | `skip` keeps the filed version of a record sent again |
| `filesColumn` | `attachments` | The `json` column listing each record's files |
| `fileTypes` | PDF, JPEG, PNG, WebP | The kinds of file accepted (`SUBMISSION_FILE_TYPES`) |
| `maxFileBytes` | 10 MB | Largest file |
| `maxBatchFileBytes` | 50 MB | Largest total of a batch's files |
| `dryRun` | false | Check everything, write nothing |

When filing:
- **Own rows only:** write each file's rows into the sender's own partition,
  whatever the file says, so a person can't file rows as someone else.
- **Records sent again:** give every record an id. A record whose id is
  already filed replaces the filed one, so corrections made on a phone reach
  the shared file.
  - **Last arrival wins:** if two people change the same record, the change
    that arrives last is kept.
  - **Who may change it:** anyone whose grant covers the record's partition.
    A change can't move a record to another partition.
  - **Send only what changed:** an empty value (`null`, not set, or `''`)
    leaves the field as it is, so a phone can't clear a field.
  - **Only what the sender can see:** columns the sender's grant doesn't
    cover are ignored, in new records too. So are columns the shared file
    doesn't have; the result names them (`ignoredColumns`).
  - **A file sent twice** changes nothing.
  - **`fileSubmission()`** does this by default. Pass
    `onDuplicate: 'skip'` to keep the first version instead.
- **Revoked keys:** once a key is revoked, `accessKeyOf` no longer finds it,
  and its files are refused.
- **Keys that expire:** a file is filed only if it was both written and
  received before the key expired.
  - **Written:** `reader.writtenAt` comes from the phone's clock, which its
    owner can set to anything. So on its own it can't be trusted.
  - **Received:** your server's clock. This check is what actually stops a
    key that has expired.
  - **File each upload as it arrives:** the first write to the shared file
    after a key expires removes its grant. A file that arrived in time but is
    filed after that is refused as unknown.
- **Older shared files:** files written before submission keys existed have
  none (`submissionKey` is `null`) until the owner's next rewrite or
  `compact()`.

**Files with records** (photos, PDFs): a record can have several. The phone
embeds them in the file it sends, and lists each record's files in a `json`
column, `attachments` by default:

```js
await JazminBrowser.write([
  { id: 'v-17', note: 'site visit', attachments: ['v-17/receipt.pdf', 'v-17/photo.jpg'] },
], { columns, key, files: [
  { path: 'v-17/receipt.pdf', content: receiptFile },
  { path: 'v-17/photo.jpg', content: photoFile },
] });
```

`fileSubmission()` then:
- **Checks the list:** every file a record lists must be in the batch, and
  every file in the batch must be listed.
- **Checks the kind of file:** it reads each file's first bytes. Only PDF,
  JPEG, PNG and WebP are accepted by default; the name and type the phone
  gives are ignored.
- **Checks the size:** 10 MB per file and 50 MB per batch by default.
- **Stores each file** at a path it chooses,
  `attachments/<key id>/<sha256>.<ext>`. Only keys that see the record's
  partition can open it. Identical files are stored once.
- **Rewrites the list:** the record's `attachments` becomes
  `[{ path, name, type, size }]`, so a reader opens a file with
  `readFile(path)`.
- **When a record is changed:** to keep a file, leave its entry in the
  list, as it was read from the shared file. To add one, list its path in
  the batch. To remove one, leave it out. A file no record lists any more is
  removed from the shared file.

The design is in `docs/design/browser-writer.md`, and the spec's section 7.8
defines the key.

**Speed:** filing a batch takes about 20 to 25 ms, whether it holds 1 record or 50,
whether the shared file holds 10,000 records or 250,000, and with 1,000 people
about as with 100. The filing-service
README has the full figures.

**A ready-made filing service** is in `js/examples/filing-service`. Its
`fileBatch()` calls `fileSubmission()`, and `inbox.mjs` files every batch
waiting in a folder, then compacts the shared file. Run it on a schedule where
the owner key is kept. Writing these files in a browser is section 24.3.

### 15.7 Masked columns: a password or 2FA as well as the key

A column of a shared file can be **masked** (1.7, spec 7.6.8): a key granted it
sees that the column is there and what the owner lets it show (`••••4821`),
but not its values, until it unlocks the column with a password, an unlock
token from your key service (2FA), or both: the same **locks** as stored
files (section 19.6), so one unlock can open masked columns and locked files
together.

```js
write('staff.jzm', rows, {
  key: owner, access: { partitionBy: 'dept', grants },
  columns: [
    { name: 'id', type: 'int' }, { name: 'dept', type: 'string' }, { name: 'name', type: 'string' }, { name: 'grade', type: 'string' },
    { name: 'account', type: 'string', mask: { lock: 'pay', show: { keepFormat: true, last: 4 } } },  // •••• •••• •••• 4821
    { name: 'salary', type: 'decimal', mask: { lock: 'hr', rows: { grade: { gte: 'M1' } } } },        // only managers' rows
  ],
  locks: { pay: { password: 'correct horse battery staple' }, hr: { online: true } },
  package: { masks: { salary: { reveal: 'value', seconds: 30 } } },     // how viewers show revealed values
});

const reader = open('staff.jzm', { key: accessKey });
reader.masked;               // [{ column: 'account', lock: { id: 'pay', kind: 'password', unlocked: false }, shown: 'account_shown', at: 4 }, ...]
reader.columns;              // ..., account_shown, salary_unmasked: the masked columns aren't there yet
reader.unlock('pay', { password: 'correct horse battery staple' });   // now rows have account
```

In .NET a column takes a `Mask`, and the reader lists `Masked`:

```csharp
JazminColumn[] columns =
[
    new("id", JazminType.Int), new("dept", JazminType.String), new("name", JazminType.String), new("grade", JazminType.String),
    new("account", JazminType.String) { Mask = new JazminMask("pay") { Show = JazminMaskShow.KeepFormat(4) } },
    new("salary", JazminType.Decimal) { Mask = new JazminMask("hr") { Rows = JazminFilter.Gte("grade", "M1") } },
];
using var reader = JazminReader.Open("staff.jzm", new JazminReadOptions { AccessKey = accessKey });
reader.Masked;                                                   // account (lock pay, shown in account_shown), salary (lock hr, ...)
reader.Unlock("pay", password: "correct horse battery staple");  // now rows have account
```

`JazminMaskShow` has `None`, `LastOf(4)`, `FirstAndLast(2, 2)`, `KeepFormat(4)`
and `FromColumn("label")`; `JazminPackage.Masks` takes a `JazminMaskView` per
column.

- **What a masked value shows** (`show`): `'none'` (the default), `{ last: 4 }`
  (`••••4821`), `{ first: 2, last: 2 }` (`48••••21`), `{ keepFormat: true,
  last: 4 }` (spaces and dashes kept, `•••• •••• •••• 4821`; an email keeps
  its domain, `t•••••@example.com`), or `{ column: 'label' }`, a column you
  fill (`Visa ending 4821`, `R40k–R50k`). The writer makes the shown values
  in `<column>_shown`, an ordinary column you can filter, sort and index.
- **Masking only some rows** (`rows`, a filter): the other rows' values go to
  `<column>_unmasked`, which the keys granted the masked column see. Viewers show
  the two as one column. A filter on one doesn't see the other's values. Each
  time a row is written (new, or rewritten by an update) its value goes where
  `rows` says, whichever of the two columns it was in: a row changed to match
  is masked, and one changed to no longer match is unmasked. Setting the
  masked column to null empties both. Such a column can't be one of
  `keyColumns`, as its values are in two columns. (Releases up to 1.8.5 left
  the value unmasked when a change to another column made the row match. Write
  such a file again, with `update` or `compact`, to mask it.)
- **Grants:** a masked column is in a column group of its own, `mask.<column>`.
  A grant of every column (`columns: '*'`) includes it, masked; a grant that
  lists groups gets it only if it lists that group. Its shown and unmasked
  columns go with it (a group of their own, `mask.<column>.open`): a key
  without the masked column sees nothing of it. Don't give these two names to
  a column group of your own with other columns in it, in any table: the mask
  is refused then. (Releases 1.7.0 to 1.7.10 and 1.8.0 to 1.8.7 took the group
  for the mask, and keys could read its other columns. If you have such a
  group, check what each key sees, and write the file again with another group
  name.)
- **The owner** sees every value. `update()`, `compact()` and `append()` keep
  the masks, make the shown values of new rows, and put new rows in the
  masked or the unmasked column by `rows`. Both libraries read and change
  each other's masked files.
- **In the web viewer** a masked column shows in its place, as one column:
  the row's unmasked value, else what it shows (`••••` when nothing).
  **Unlock…** in its header asks for the lock's password or token (or signs
  in at its key service); then each value has **Reveal**, which shows it with
  a countdown and **Hide**. Printing shows the masked text. The browser
  reader lists them with `await reader.masked()` (each with `at`, its place in
  `columns`), and `unlock()` builds every open table reader again with the
  column.
- **Exports** (CSV, JSON, XML) give each masked column as one column, as
  viewers show it: a row's unmasked value, else its value once unlocked, else
  what it shows (`••••` when nothing). `revealMasked: false` exports what values
  show even when unlocked (an array reveals only those columns); `masked:
  'raw'` exports the columns as stored. `select` gives the columns in the
  order asked; a name the export does not have is refused (`Unknown column`),
  and with masked columns merged that includes the shown and unmasked columns
  (JavaScript gave the table's order and left such a name out, up to 1.8.8; fixed in 1.8.9). In .NET, `reader.ExportView(filter,
  options, revealMasked)` gives the columns and rows for `CsvFormat.Write`,
  `JsonFormat.Write` and `XmlFormat.Write`; `JazminJsonStream` uses it.
- **Exports in the viewer and Scout stay masked** even once unlocked, unless
  the person ticks **Include revealed values** in the Export menu (unticked
  each time a file opens or a lock opens; Scout ticks it for the owner). A
  column whose `package.masks` setting says `export: false` is never exported
  revealed by them. A saved or typed shape that reads an unlocked masked column
  is refused unless the box is ticked. The note under the menu says which
  columns went out masked.
- **Masking or unmasking later** (an update, owner key): `update(file, {
  key: owner, masks: { phone: { lock: 'pay', show: { last: 4 } }, salary:
  null } })` (.NET `Masks = new Dictionary<string, JazminMask?> { ... }`; per
  table in `tables`). Nobody gains access: a column masked goes to the keys
  that saw it, now masked; a column unmasked goes to the keys that had it
  masked, now plain, and its shown column (when the writer made it) and
  unmasked column fold back into it. Giving a masked column a new mask
  replaces the old one (a new rule or lock).
- **Viewers** (the web viewer, Scout) show a revealed value for a while and
  mask it again: by default one value at a time, for 30 seconds, and as soon
  as the window is hidden or there is no input for 60 seconds. The file's
  `package.masks` changes that per column (`reveal: 'column'`, `seconds: 0`
  for as long as it is unlocked, `whenHidden`, `idleSeconds`). This is about
  people walking away from an open screen: a value once on screen can be
  copied.
- **Older libraries** (1.0-1.6) read the file and don't show the masked
  columns at all (the shown and unmasked columns are ordinary columns to them,
  for the same keys). Don't
  rewrite or append to it with them: they would drop the masks, and keys
  would lose the masked columns (never get them unmasked); the owner keeps the
  values.

## 16. Updating files

JAZMIN files are written once and **updated by rewriting**:

1. The file is streamed into a new version with your changes applied.
2. Indexes are rebuilt and the sort order is kept.
3. The new version replaces the original in one atomic step.

The new version keeps the file's permissions, owner and group, its extended
access list on Linux and its access list on Windows (JavaScript and .NET, since
1.8.11: section 4.2, "Writing over a file", says how, what it
costs, and what happens where a new file cannot be given them).

Readers never see a half-written file, and memory is bounded by the size of
your changes, not the size of the file. Measured: an update that inserted,
upserted and deleted a 274-row section of a 1.37M-row access-controlled file
took **3.0 s** with a **74 MB** process peak (Node.js).

| Change | JavaScript (`update`) | .NET (`JazminFile.Update`) |
|---|---|---|
| Add rows | `insert: [rows]` | `Insert = [rows]` |
| Replace rows with the same key (or add them); in one call, the last row for a key wins | `upsert: [rows], keyColumns: ['id']` | `Upsert = [rows], KeyColumns = ["id"]` |
| Remove rows | `delete: { status: 'void' }` | `Delete = JazminFilter.Eq("status", "void")` |
| Change columns on the rows a filter matches | `set: { status: 'paid' }, where: { id: 7 }` | `Set = new Dictionary<string, object?> { ["status"] = "paid" }, Where = JazminFilter.Eq("id", 7)` |
| Change metadata (merged) | `metadata: { ... }` | `Metadata = new JsonObject { ... }` |
| Access-controlled files | `grant`, `revoke` (or `grantAccess` / `revokeAccess`) | `Grant`, `Revoke` (or `GrantAccess` / `RevokeAccess`) |

```js
import { update } from '@smithsoft-studios/jazmin';

const result = update('statements.jzm', {
  key: owner,                                   // encrypted files need their key; access-controlled files need the OWNER key
  insert: [{ section: 'ACC000124', line: 0, amount: 10 }],
  upsert: [{ section: 'ACC000123', line: 4, amount: 99 }],
  keyColumns: ['section', 'line'],
  delete: { section: 'ACC000001' },
});
// { rowCount, inserted: 1, updated: 1, deleted: 274 }
```

```csharp
var result = JazminFile.Update("statements.jzm", new JazminUpdate
{
    Key = owner,
    Insert = [new Dictionary<string, object?> { ["section"] = "ACC000124", ["line"] = 0L, ["amount"] = 10.0 }],
    Upsert = [new Dictionary<string, object?> { ["section"] = "ACC000123", ["line"] = 4L, ["amount"] = 99.0 }],
    KeyColumns = ["section", "line"],
    Delete = JazminFilter.Eq("section", "ACC000001"),
});
```

Rules:

- **Sorted files stay sorted.** With `sortedBy`, new rows are merged into place.
  A row whose sort column changes moves to its new position.
- **Upsert keys compare by value,** in `update()` and `append()` (section 17)
  alike: decimals whatever their scale (`'1.5'` and `'1.50'` are one key).
- **Only the owner can update an access-controlled file.** An access key gets
  *"Only the file owner's master key can modify this file"*. Grants carry over
  unless revoked.
- **Encrypted and password files keep their protection.** Pass the same key
  or password; the PBKDF2 iteration count is kept.
- **If anything fails, the original file is untouched** and the temporary
  file is removed.
- **For frequent changes, use `append()`** (section 17). It is far cheaper
  than a rewrite and works while readers have the file open.
- **Readers that have the file open keep reading the version they opened,**
  on Windows too. They see the new version once they open the file again.
  - **On Windows,** a program that holds the file without allowing it to be
    renamed (some editors and backup tools do) still blocks a rewrite. You
    get a clear error, and the original file is untouched.
  - **JavaScript on Windows** replaces an open file in two quick steps,
    because Node has no single-step way: for an instant the file's name is
    missing, so a program opening it at that moment may not find it. .NET
    replaces it in one step where Windows and the disk allow it, and in two
    elsewhere. A JAZMIN reader (`open`, `openAsync`, `JazminReader.Open`)
    that finds the name missing on Windows tries again for about 0.1 s, so
    it opens the new version; a file that really is missing is reported that
    much later.

### 16.1 Changing indexes and the sort order

The same rewrite changes an existing file's indexes and sort order; `compact()` takes the same options. Everything
else is kept: the rows, keys and grants, embedded files, saved shapes, the document and metadata.

In the C library a rewrite that changes nothing is `jazmin_compact`, a single call that needs no writer: it gives the
size of the file before and after, read while the file's lock is held, with what it did to each table.

```c
jazmin_buffer out = {0};
/* path, key, password (both NULL for a file with neither; a shared file takes its owner key as key), options. */
jazmin_compact("orders.jzm", key, NULL, "{\"compactIndexes\": true}", &out, &error);
/* out is {"tables": [{"table", "rowCount", ...}], "bytesBefore", "bytesAfter"}. */
jazmin_buffer_free(&out);
```

The Java library (section 29) has the same single call, `Jazmin.compact`, with the file-wide write options on a
`CompactOptions` and a typed `CompactResult` (the tables, and the size before and after):

```java
// A file with no key; a shared file takes its owner key as the key.
CompactResult done = Jazmin.compact(Path.of("orders.jzm"), new CompactOptions().compactIndexes(true));
System.out.println(done.rowCount() + " rows, " + done.bytesBefore() + " -> " + done.bytesAfter() + " bytes");
```

```js
update('orders.jzm', { key, indexes: {
  customer: ['sorted', 'trigram'],   // add a text-search index beside the sorted one
  note: 'trigram',                   // change: sorted becomes text search
  city: [],                          // remove its indexes
} });                                // columns not named keep theirs
update('orders.jzm', { key, sortedBy: ['customer', 'date'] });   // a new sort order
update('orders.jzm', { key, sortedBy: null });                   // no sort order
```

```csharp
JazminFile.Update("orders.jzm", new JazminUpdate
{
    Key = key,
    Indexes = new Dictionary<string, IReadOnlyList<JazminIndexKind>> { ["customer"] = [JazminIndexKind.Sorted, JazminIndexKind.Trigram], ["city"] = [] },
    SortedBy = ["customer", "date"],   // [] for none; null keeps the file's
});
```

- **Index kinds:** `sorted` finds values, lists of values and ranges, in text, number, decimal, date and true/false
  columns. `trigram` finds text a value contains (`contains`, `icontains`), in text columns. A column can have both.
- **The first sort column needs no sorted index:** the sort order already finds its values, so none is kept. When a
  new sort order moves away from a column, that column gets a sorted index, so lookups on it stay fast, unless
  `indexes` names it.
- **A new sort order** puts every row in it, within a memory budget. Up to `sortRunRows` rows (by `priority`: 10,000,
  25,000 or 100,000) are sorted in memory at a time. Larger tables go through temporary files in the system's temp
  folder, each locked with a key made for it and never kept, so no row is written there readable. They are merged
  into the new file and then deleted. Rows with the same sort values keep the order they had. At most 256 runs are
  merged at once (1.7): with more rows than that, each run holds more of them, since each open run holds a decoded
  chunk.
- **Sorted indexes are built within a memory budget too** (1.7). A sorted index holds an entry for each value until
  the file is written: 25,000,000 different values held 3.5–4 GB. Past 1,000,000 entries (`priority: 'memory'`) or
  2,000,000 (`'balanced'`) the builder writes its sorted entries to a temporary file, encrypted with a key made for it
  and never kept, and merges
  the files into the index at the end; `'speed'` holds them all. The index is byte for byte the same.
- **In a file with several tables,** the options change the table named by `table` (the first by default).
- **Other text orders** (1.7, spec 6.7): a key of the order can compare text **ignoring case and accents**
  (`nocase`: `apple`, `Banana`, `Émile`) or with **the numbers inside it by value** (`natural`: `A2` before `A10`), or
  both. The same in `write()`, `update()` and new tables. `reader.sort` (.NET `Sort`) gives such an order;
  `reader.sortedBy` keeps its leading plain keys, the part every reader relies on (a binary search on the first, when it
  is plain). Filters still compare values exactly; reading `reverse: true` gives the order backwards. Releases 1.0 to
  1.6 read such files correctly, with only the plain part of the order; if they append to one, they drop the rest of
  it, which stays true.

  ```js
  write('people.jzm', rows, { columns, sortedBy: ['region', { column: 'name', nocase: true, natural: true }] });
  update('people.jzm', { sortedBy: [{ column: 'name', nocase: true }] });
  ```

  ```csharp
  new JazminWriteOptions { Sort = [new JazminSortKey("region"), new JazminSortKey("name") { NoCase = true, Natural = true }] };
  JazminFile.Update("people.jzm", new JazminUpdate { Sort = [new JazminSortKey("name") { NoCase = true }] });
  ```

  ```python
  jazmin.write("people.jzm", columns, rows, sorted_by=["region", {"column": "name", "nocase": True, "natural": True}])
  ```

  ```rust
  let options = WriteOptions { sort: vec![SortKey::new("region"), SortKey::new("name").nocase().natural()], ..Default::default() };
  ```

  Python and the Rust core write such orders, and keep them when they append or update (`reader.sort`,
  `Table::sort`); they don't change a table's order yet. Each library folds by the Unicode version it has (spec 6.7):
  JavaScript and .NET by their runtime's, the core by Unicode 18.0; all agree on every character of Unicode 17.0.
  Writing 1,000,000 rows sorted by a name (each run in its own process, three runs):

  | Order | JavaScript | Rust core |
  |---|---:|---:|
  | plain | 324–353 ms, +84–86 MB | 234–235 ms, +2 MB |
  | `nocase`, ASCII names | 524–532 ms, +120–121 MB | 244–268 ms, +2 MB |
  | `nocase`, accented names | 639–710 ms, +120–121 MB | 385–401 ms, +2 MB |
  | `nocase` and `natural` | 642–741 ms, +119–120 MB | 251–265 ms, +2 MB |

Measured on 1,000,000 rows (9.2 MB, sorted by id, two sorted indexes), each run in its own process
(`npm run bench:layout`; Node 24 and .NET 10 on a 12th-gen Intel i7; the range of three runs):

| Change | JavaScript | .NET |
|---|---:|---:|
| `compact()`: a rewrite that changes nothing | 1.7–1.8 s, 241–247 MB | 1.7–2.2 s, 104–107 MB |
| Add a text-search index | 2.0–2.1 s, 264–285 MB | 2.3–2.5 s, 168–172 MB |
| Remove an index | 1.4 s, 230 MB | 1.5–1.7 s, 68–69 MB |
| A new sort order (customer, id) | 5.4–6.1 s, 386–411 MB | 6.6–6.9 s, 237–245 MB |

With `priority: 'speed'` a new sort order took 5.8–5.9 s and 194–229 MB in .NET; in JavaScript 5.3–6.0 s, with the
peak at 526–528 MB.

Memory is each process's peak above where it started. A new sort order reads and writes every row twice, so it takes
about three times as long as a plain rewrite. The rows it holds at once are few (about 8 MB in JavaScript after
garbage collection); most of the peak is garbage collected later.

**Progress and Stop** (1.7). `write()`, `update()` and `compact()` take `onProgress` and `signal`, as reads do
(section 22.1); in .NET, `JazminUpdate`, `JazminWriteOptions` and `JazminFile.Compact(path, update)` take `Progress` (an
`IProgress<JazminWriteProgress>`) and a `CancellationToken`. A rewrite reports `{ stage, done, total }` in up to three stages: `sort` (rows put into a new sort
order, only when the order changes), `write` (rows written into the new file, after each chunk) and `indexes`
(indexes built at the end, for each table). `total` is the rows in the tables (null for `write()` from a generator);
for `indexes` it is the table's indexes. A stop takes effect at the next report: `write()` leaves no file, and
`update()` and `compact()` leave the file as it was, with no temporary file left behind, even after the last report.

```js
const stop = new AbortController();
update('orders.jzm', { key, sortedBy: ['customer', 'date'], signal: stop.signal,
  onProgress: ({ stage, done, total }) => showStep(stage, total ? done / total : null) });
```

```csharp
using var stop = new CancellationTokenSource();
JazminFile.Update("orders.jzm", new JazminUpdate
{
    Key = key, SortedBy = ["customer", "date"], CancellationToken = stop.Token,
    Progress = new Progress<JazminWriteProgress>(p => ShowStep(p.Stage, p.Total is { } total ? (double)p.Done / total : null)),
});
```

```python
# Python (since 0.5.0), for update(); an exception raised in the function stops it, and so does Ctrl+C
jazmin.update("orders.jzm", key=key, sorted_by=["customer", "date"],
              progress=lambda at: print(at["stage"], at["done"], "of", at["total"]))
```

In the Rust core it is `Updating::on_progress` (and `Writer::on_progress` for a direct write). There and in Python
`total` is unknown (`None`) when the update adds tables. The core and Python also report progress from `append`
(`Appending::on_progress`, and `progress=` on `jazmin.append`): `write` per chunk and `indexes` per index, with
`total` always `None` since an append does not know how many rows are to come, and no `sort` stage as an append does
not sort. There too a callback that raises stops the work and leaves the file as it was.

In the C library, set a callback on a writer handle (from `jazmin_create`, `jazmin_append` or `jazmin_update`) before
it is finished: `jazmin_writer_on_progress(writer, callback, ctx, &error)`, where the callback is
`int (*)(void *ctx, const char *stage, uint64_t done, const uint64_t *total)`. `stage` is `"sort"`, `"write"` or
`"indexes"`; `total` is `NULL` when the rows to come are not known (a new file, and an append). Set it after
`jazmin_create` but before the first rows, so the whole write is reported. Return non-zero to stop the write: the call
that was writing gives `JAZMIN_VALIDATION`, a new file is not left at its path, and an appended or updated file is as it
was. The one-shot `jazmin_compact` takes a path, not a handle, so it reports no progress.

```c
static int32_t report(void *ctx, const char *stage, uint64_t done, const uint64_t *total) {
    (void)ctx;
    if (total) fprintf(stderr, "%s: %llu of %llu\n", stage, (unsigned long long)done, (unsigned long long)*total);
    else       fprintf(stderr, "%s: %llu\n", stage, (unsigned long long)done);
    return 0; /* non-zero stops the write */
}
/* after jazmin_update(...), before jazmin_writer_finish(...) */
jazmin_writer_on_progress(writer, report, NULL, &error);
```

In Java, set a listener on the writer with `JazminWriter.onProgress`, which hands it a
`Progress(String stage, long done, OptionalLong total)` after each step; throw from the listener to stop the write (as
Python's callback raises), and the exception comes back out of the writing call (`rows`/`csv`/… while a new file is
written, `finish` for an append or an update), leaving the file as it was.

```java
try (JazminWriter writer = Jazmin.update(path, new UpdateOptions().key(key))) {
    writer.onProgress(at -> showStep(at.stage(), at.total().isPresent() ? (double) at.done() / at.total().getAsLong() : -1));
    writer.finish();
}
```

In JavaScript a rewrite holds its thread until it finishes, so stop it from `onProgress`, or from another thread that
sets a flag `onProgress` reads (as JAZMIN Scout does). In .NET, cancel the token from any thread. A .NET writer
stopped part-way deletes the file it created; on a stream, it leaves the output incomplete.

## 17. Appending: fast, frequent changes

`update()` rewrites the whole file (section 16). For frequent changes, use
**`append()`** instead:

- Changes are added to the end of the file, and existing bytes are never
  touched.
- The cost depends on the size of the change, not the file.
- Readers that already have the file open keep working, on Windows too.

You decide when to tidy up with **`compact()`**, or let `autoCompact` do it at
a threshold you choose.

Each `append()` flushes to disk twice, however few rows it has, so many small
appends cost far more than one large one: batch them (17.7).

| | `update()` (rewrite) | `append()` | `compact()` |
|---|---|---|---|
| Cost | Whole file | Size of the change | Whole file |
| Change one section of the 1.37M-row file | 2.7 s | **63 ms** | — |
| Insert in the middle of a sorted file | Yes | No: appended rows must sort after existing rows | — |
| Deleted/replaced rows | Removed | Marked deleted (skipped by readers) | Removed |
| Revoke access, or narrow a grant | Yes (fresh secrets) | No | Yes (fresh secrets) |
| File size | Minimal | Grows with every append | Back to minimal |
| Works while readers have the file open | Yes: they keep the version they opened | **Yes** | Yes: they keep the version they opened |

### 17.1 JavaScript

```js
import { append, compact, open } from '@smithsoft-studios/jazmin';

const result = append('statements.jzm', {
  key: owner,                                     // the owner key for access-controlled files
  insert: newLines,                               // in a sortedBy file: must sort after existing rows
  upsert: corrections, keyColumns: ['section', 'line'],
  delete: { section: 'ACC000001' },
  autoCompact: { appends: 20, deletedRatio: 0.25 }, // optional: compact when either is reached
});
// { rowCount, inserted, updated, deleted, appendCount, deletedRowCount, compacted }

const r = open('statements.jzm', { key: owner });
r.appendCount;       // appends since the last full write
r.deletedRowCount;   // rows waiting to be removed by compact()
r.writtenAt;         // a Date: the last append, or when the file was written; by the writer's clock
r.readerFeatures;    // the reader features it needs, e.g. ['index-deltas']: [] for files every 1.x release reads
r.close();

compact('statements.jzm', { key: owner });         // { rowCount, bytesBefore, bytesAfter }
compact('visits.jzm', { key: owner, regroup: true }); // access-controlled: each partition's rows together (17.4)
```

### 17.2 .NET

```csharp
var result = JazminFile.Append("statements.jzm", new JazminAppend
{
    Key = owner,
    Insert = newLines,
    Upsert = corrections, KeyColumns = ["section", "line"],
    Delete = JazminFilter.Eq("section", "ACC000001"),
    AutoCompact = new JazminAutoCompact(Appends: 20, DeletedRatio: 0.25),
});

using (var r = JazminReader.Open("statements.jzm", new JazminReadOptions { Key = owner }))
    Console.WriteLine($"{r.AppendCount} appends, {r.DeletedRowCount} deleted rows waiting, last written {r.WrittenAt}");

var compacted = JazminFile.Compact("statements.jzm", owner);   // RowCount, BytesBefore, BytesAfter
JazminFile.Compact("visits.jzm", owner, regroup: true);         // each partition's rows together (17.4)
```

### 17.3 Good to know

- **File growth.** Each append writes only what changed: the new rows, a
  chunk directory for each partition it added rows to, and a small new header.
  Key slots are written again only when grants or partitions change. On a file
  with 5,000 chunks that is under 1 KB per append, on top of the data.
  - **Many appends:** the header also lists every earlier append's
    directories, so what an append adds grows with the appends since the
    last compaction. In a test with one-row appends, the 600th append
    added 2.2 KB to an encrypted file, and 25 KB to an access-controlled
    file with 50 partitions.
  - **Deleted rows** keep their space until `compact()`.
  - **So pick an `autoCompact` threshold** that suits how often you append
    and delete. For example, `appends: 100` keeps both in check.
- **Opening after many appends.** Each append adds a chunk directory. A
  reader reads them when a query first needs them, not when it opens the
  file, so opening, and an append (which opens the file first), cost little
  more after hundreds of appends than after none. Measured on an encrypted
  file of 200,000 rows with sorted and trigram indexes, after 400 one-row
  appends (Windows, Node.js 24 and .NET 10; the median of 5 runs):

  | | Before 1.8 | 1.8 |
  |---|---:|---:|
  | Open and close, JavaScript | 34 ms | 4.3 ms |
  | Open and close, .NET | 20 ms | 2.5 ms |
  | Memory an open reader holds, JavaScript | 1.9 MB | 0.5 MB |
  | Memory one open allocates, .NET | 2.6 MB | 0.6 MB |
  | One-row append, JavaScript | 50 ms | 25 ms |
  | One-row append, .NET | 50 ms | 25 ms |

  The same file without appends opens in about 1 ms (JavaScript) and 0.4 ms
  (.NET), before and after. An access key other than the owner's still reads
  its own directories when it opens the file, because its `rowCount` counts
  only the rows it can see.
  - **In a browser:** the browser reader, and so the viewer, opens files
    that aren't shared the same way. After 1,000 one-row appends to 200,000
    encrypted rows it opened in 7.5 ms instead of 186 ms, and an open reader
    held 0.22 MB instead of 2.0 MB (hosted in Node.js 24; the median of 7
    runs). Its first query reads the directories, so opening and a first
    query together take as long as before.
  - **The limit:** an append to a file with `sortedBy` (or `sort`) still
    reads every chunk directory, because it needs the table's last row to
    check that the new rows sort after it. After 400 appends it took about
    the same time as before (JavaScript 57 and 44 ms, .NET 45 and 41 ms, with
    overlapping ranges). Compacting brings it back down.
- **Batch your rows.** Each `append()` call has a fixed cost: it opens the
  file, flushes it to disk twice (as the format requires for crash safety)
  and writes a new header. In JavaScript, on a file of 200,000 rows, one call
  took 14-15 ms with 1 row, 12-17 ms with 100 rows and 15-38 ms with 1,000
  rows. So append rows in batches, one call per batch, rather than one call
  per row.
- **The first append after copying a large file** can take seconds: its
  flush also writes the copy out to disk, which the system may still hold in
  memory. After copying a 500 MB file, the first one-row append took 1.3-1.6 s
  and the next 15-16 ms.
- **Crash safety.** If the process dies during an append, readers ignore the
  incomplete part and use the previous version (`reader.recovered` is
  `true`). The next append removes the incomplete part. A failed append, for
  example one with an invalid row, leaves the file exactly as it was.
- **Upsert: the last row for a key wins.** When one append's `upsert` gives
  a key more than once, only the last row for it is stored, as if the rows
  were upserted one after another; `update()` does the same. In a sorted file
  only that last row has to sort after the existing rows. Releases up to
  1.7.2 stored every row from `append()`: a file written then keeps those
  rows, also after `compact()`, until that key is upserted again.
- **One writer at a time.** `append`, `update`, `compact` and `applyChanges`
  take a lock file (`statements.jzm.lock`) while they work, from before they
  read the file. A second writer gets *"Another
  writer is changing ..."*. If a writer process was killed, delete the stale
  lock file.
- **Readers see the version they opened.** Open a new reader to see the
  latest changes, or ask an open reader with `changed()` and `refresh()`
  (section 20.10).
- **Revoking access** needs `compact()` or `update()`, because only a full
  rewrite re-locks the file with fresh secrets. New grants can be added with
  `append`, and existing ones widened.
- **Narrowing a grant** also needs `compact()` or `update()`. Narrowing means
  fewer partitions, column groups or file groups, a new or earlier expiry, or
  offline to online. An append keeps the file's secrets, and the key already
  holds them, so it could still read the new data. `append` refuses with
  *"The grant for … is narrower than before"*.
- **An online key keeps its unlock token** (section 18) when `append` grants
  it again. To cancel a token, for instance one that leaked, use `update` and
  grant the key again with `mode: 'online'` (.NET `Mode = JazminGrantMode.Online`):
  the file gets fresh secrets and the key a new token, which
  `issueUnlockToken` gives you. The old token then opens nothing of the new
  file; copies made before stay readable with it. Up to 1.8.6, `append` gave
  the key another token too, but the old one could still lead to new data: if
  you cancelled a token that way, run `compact` or `update` on the file.

### 17.4 Regrouping partitions

In an access-controlled file, each append starts new chunks: a chunk holds
one partition's rows from one append. When many people sync small batches
all day, a person's rows end up in hundreds of small chunks. `compact()`
keeps the rows in file order, so it keeps those chunks too.

`compact({ key, regroup: true })` writes each partition's rows together
instead, in their file order. Each partition then spans as few chunks as its
rows need. `reader.advise()` suggests it when partitions are spread out
(section 25.1). A new file can be written that way from the start, with
`write()`'s `regroup: true` (section 15.5).

The Rust core and Python take the same option, and all four libraries report
how many grants were dropped because their time had passed (spec 7.7):

```python
# Python: the result also has expired_grants_removed (0 in a file that is not shared)
done = jazmin.compact("visits.jzm", key=owner, regroup=True)
print(done["row_count"], done["bytes_before"], done["bytes_after"], done["expired_grants_removed"])
```

```rust
// Rust core: compact() is update() with no changes; Update::regroup groups each partition's rows
use jazmin::{compact, Update};
let done = compact("visits.jzm", &Update { key: Some(owner.into()), regroup: true, ..Update::default() })?;
// done.bytes_before, done.bytes_after, done.expired_grants_removed (0 in a file that is not shared)
```

JavaScript's `expiredGrantsRemoved` and .NET's `ExpiredGrantsRemoved` on the
compact result say the same.

A simulated year of syncs, with 50 people, 3 syncs a day for 250 days, and
4 rows per sync (150,000 rows, 37,500 appends):

| | Compacted | Compacted with `regroup` |
|---|---:|---:|
| File | 7,241 KB, 37,500 chunks | 538 KB, 50 chunks |
| One person's rows (3,000) | 125 KB read, 23 ms | 10 KB read, 2 ms |
| One person's month | 58 KB read | 11 KB read |

- **The compaction itself** took 0.8 seconds.
- **Sort order:** regrouping needs a file without `sortedBy`, or one sorted
  by the partition column first (then rows are already grouped). Otherwise
  it would break the sort order, and it refuses.

### 17.5 Does the file need compacting? `storage()`

`reader.storage()` (.NET `reader.Storage()`) shows how a file's
bytes are used, so you can tell whether compacting would help, and by how
much:

```js
const r = open('statements.jzm', { key: owner });
const s = r.storage();
r.close();
s.fileBytes;     // the file's size
s.unusedBytes;   // bytes the current version no longer uses: compact() gives them back
s.deletedRows;   // rows deleted or replaced by appends, still stored
s.deletedBytes;  // their bytes, estimated from the chunks they are in
s.appendCount;   // appends since the last full write
s.tables;        // per table: rows, deletedRows, chunks, rowsPerChunk, indexes [{ column, kind, segments }]
```

```csharp
using var r = JazminReader.Open("statements.jzm", new JazminReadOptions { Key = owner });
var s = r.Storage();   // FileBytes, UsedBytes, UnusedBytes, DeletedRows, DeletedBytes, AppendCount, Tables
```

What the numbers mean:

- **Unused bytes** are what appends leave behind: the header each append
  replaces, embedded files replaced or removed, and an interrupted append. A
  file written in full has none.
- **Deleted rows** keep their space until a compaction.
- **Index segments:** an index has one segment after a full write, and one
  more per append. A lookup reads every segment, so many segments slow
  lookups down. `compact()` merges them into one.
- **Rows per chunk:** each append adds small chunks. In a shared file,
  `compact({ regroup: true })` merges them (17.4).

`storage()` reads only the file's directories, never its rows. Shared files
need the owner key.

Measured on a 12th-gen Intel i7 (Node 24, .NET 10), with `npm run
bench:storage`:

| File | `storage()` in JavaScript | `storage()` in .NET |
|---|---:|---:|
| 1,000,000 rows | under 1 ms, nothing extra | under 0.1 ms, nothing allocated |
| The same after 200 appends | 2–4 ms, about 2 MB | 1.3–1.5 ms, 0.5 MB allocated |
| Shared, 250,000 rows in 1,000 partitions | 28–30 ms, 13–14 MB | 11–13 ms, 5 MB allocated |
| The same with the partitions' rows mixed (250,000 chunks) | 123–128 ms, about 50 MB | 104–139 ms, 76 MB allocated |

Each figure is the range of several runs, each in its own process; JavaScript's memory is the peak above what
opening the file takes.

The last file is the worst case `storage()` is there to catch: about one row
per chunk, which `compact({ regroup: true })` fixes.

### 17.6 Has the file changed? `verify()`

A reader checks each part of a file (a chunk, an index page) when it reads it,
and refuses a part that changed. It doesn't check parts it never reads. So a
file you received can open and answer queries even though a byte in an index
you never use was changed. `reader.verify()` (.NET `reader.Verify()`) checks
every section of the file:

```js
const r = open('statement.jzm', { key });
const v = r.verify();   // throws a JazminFormatError naming the first section that changed
r.close();
v.checkedBy;    // 'signature', 'encryption' or 'checksum' (below)
v.sections;     // sections checked
v.bytes;        // bytes checked
v.unusedBytes;  // bytes earlier versions left behind: not used, not checked
v.publisherBytes; // a publisher signature (section 26), checked to be whole; or 0
```

```csharp
using var r = JazminReader.Open("statement.jzm", new JazminReadOptions { Key = key });
var v = r.Verify();   // throws a JazminFormatException naming the first section that changed
```

From the command line: `jazmin check statement.jzm` (section 25).

How each kind of file is checked:

| File | Checked by | What it catches |
|---|---|---|
| Shared (access control) | Each section's SHA-256 against the owner's signature. Needs the owner key | Any change to a section |
| Encrypted with a key or password | Each section's authentication tag | Any change to a section |
| Plain | Each section's CRC-32 | Accidental damage only: anyone can change a plain file and its checksums |

- **The preamble and trailer** hold a few values no checksum or key covers
  (appends change the flags in place). `verify()` checks they are values the
  format allows: for example, no password flag on a file encrypted with a key
  and given no iteration count, and the appended flag on a file that was
  appended to. A key file given the password flag *and* a valid iteration
  count can't be told from a password file opened with its derived key, so
  that change isn't caught; nor is the appended flag set on a file never
  appended to (an append cut short leaves it set). Neither changes what the
  file holds.
- **Unused bytes** (17.5) aren't part of the current version, so they aren't
  checked. `compact()` removes them. Only appends leave them: in a file never
  appended to, any byte that isn't a section, the trailer or a publisher
  signature is a change.
- **A publisher signature** (section 26) is checked to be whole (its footer and
  checksum), and counted in `publisherBytes`. Who signed it, and whether it
  still covers the file, is `verifyPublisher()`'s check (`jazmin verify`).
  `compact()` and `update()` write the file again without it.
- **An append that didn't finish** (or a changed end of file) makes a reader
  open the version before it. `verify()` fails then.
- **A quick check of a plain file:** `verify({ quick: true })` (.NET
  `Verify(quick: true)`, Python `reader.verify(quick=True)`, C `jazmin_verify_quick`, Java `reader.verify(true)`,
  `jazmin check --quick`) checks each section's
  checksum and envelope without decompressing it: about 7 times faster in
  Node and 5 times in .NET (a plain 2.3 MB file of 200,000 rows: 27 → 3.6 ms
  and 22 → 4.5 ms, median of 5 runs). What it leaves out: the decompressed
  length in a compressed section's envelope, which no checksum covers. A
  change there is found when a query reads that section, not by the quick
  check. Encrypted and shared files are checked in full either way: their
  authentication tags and signatures cover the envelope, and nothing is
  decompressed. The choice is the checker's, so it isn't stored in the file:
  a setting in a plain file could be changed by anyone.
- **Speed and memory:** one section at a time. Measured on a
  200,000-row encrypted file of 17 MB with sorted and trigram indexes (Node 24,
  five runs, each in its own process): 66–118 ms, against 243–433 ms to read
  every row. Peak memory was about 22 MB above what opening the file takes;
  most of it is the largest section (the 5 MB trigram index) and buffers freed
  straight after.
- **In a browser:** the browser reader has the same `await reader.verify({ quick })`,
  with the same result, for plain files and files with a key or password. A
  shared file needs its owner key, which browsers never hold; its reads are
  checked against the owner's signature as always. The viewer runs it on every
  file that isn't signed, once the file has opened, and shows **Damaged** if a
  part fails (26.7). Measured in Node 24 through the browser reader, a plain
  5.9 MB file of 1,000,000 rows with sorted and trigram indexes, five runs:
  the quick check 28–34 ms with about 0.4 MB of extra memory; the same file
  encrypted (checked in full) 154–203 ms with up to about 19 MB, freed straight
  after. In full, the plain file takes 376–474 ms: the viewer uses the quick check.
- **Proof of who made a file** is a publisher signature (section 26).
  `verify()` checks that the file is whole, not who wrote it.

### 17.7 Batch writes and transactions

**Every call to `append()` flushes to disk twice, whatever its size.** The data is flushed before the end of the
append (the trailer) is written, then the trailer is flushed, so that a crash leaves either the old version or the
new one. On most disks that is most of an append's cost: one row costs about as much as a thousand. **So batch:**
give one `append()` many rows, or let the library merge calls for you, in one of two ways.

- **A transaction** writes several calls as **one append**: all of them, or none.
- **The group writer** merges many callers' calls into as few appends as it can (group commit), for a server where
  each request adds a row or two.

Both write the calls **in call order**, and each call's `delete` and `upsert` see the file as the earlier calls leave
it. The file afterwards is the one the calls give when run one after another, each its own `append()`.

```js
import { beginAppend, openWriter } from '@smithsoft-studios/jazmin';

// A transaction: one append, all or nothing. Nothing is locked until commit().
const tx = beginAppend('orders.jzm', { key, keyColumns: ['id'] }); // append()'s options, without the rows
tx.upsert([{ id: 1, status: 'paid' }]);
tx.insert([{ id: 3, status: 'new' }]);
tx.delete({ id: 2 });
const result = tx.commit();   // the append's result, as append() returns it; or tx.rollback()

// The group writer: each call resolves with the result of the append that wrote it, shared by its batch.
const writer = openWriter('orders.jzm', { key, keyColumns: ['id'], maxDelay: 0, maxRows: 10_000 });
app.post('/orders', async (req, res) => {
  const { appendCount } = await writer.insert([req.body]); // on disk once this resolves
  res.json({ ok: true, appendCount });
});
await writer.flush();          // write what is waiting now
await writer.close();          // write what is waiting, then refuse further calls
```

```csharp
using (var tx = JazminFile.BeginAppend("orders.jzm", new JazminAppend { Key = key, KeyColumns = ["id"] }))
{
    tx.Upsert([new Dictionary<string, object?> { ["id"] = 1L, ["status"] = "paid" }]);
    tx.Delete(JazminFilter.Eq("id", 2));
    var result = tx.Commit();  // Dispose without Commit rolls back
}

await using var writer = JazminFile.OpenWriter("orders.jzm", new JazminAppend { Key = key }, maxDelay: TimeSpan.Zero, maxRows: 10_000);
var appended = await writer.InsertAsync([row]);  // safe from many threads; DisposeAsync writes what is waiting
```

In **Python** the transaction is `jazmin.begin_append`; it is a context manager, and leaving the `with` block without
`commit()` (or on an exception) rolls back. The group writer is `jazmin.open_writer`: `insert`, `upsert` and `delete`
each return a `concurrent.futures.Future` of the result of the append that wrote them, a background thread merges
callers' changes into few appends, and it is a context manager that closes (flushing) at the end of the block. Its
`max_delay` is in **seconds** (the Python idiom), where the JavaScript and .NET writers take milliseconds.

```python
import jazmin

# A transaction: one append, all or nothing. Nothing is locked until commit().
with jazmin.begin_append("orders.jzm", key=key, key_columns=["id"]) as tx:  # append()'s options, without the rows
    tx.upsert([{"id": 1, "status": "paid"}])
    tx.insert([{"id": 3, "status": "new"}])
    tx.delete({"id": 2})
    result = tx.commit()  # the append's result, as append() returns it; commit is explicit

# The group writer: safe from many threads; each call resolves with the result of the append that wrote it.
with jazmin.open_writer("orders.jzm", key=key, max_delay=0.0, max_rows=10_000) as writer:
    future = writer.insert([{"id": 4, "status": "new"}])  # queued; on disk once the Future resolves
    appended = future.result()                            # the append's result, as append() returns it
    writer.flush()                                        # write what is waiting now; close() flushes then refuses more
```

In the **Rust core** the transaction is `begin_append`; calls are collected in memory and written as one append by
`commit`. Nothing is locked until then, and dropping the transaction (or `rollback`) discards it.

```rust
use jazmin::{begin_append, Append, Json, Value};

// append()'s options, without the rows (insert/upsert/delete are refused here — give them through the calls).
let mut tx = begin_append("orders.jzm", Append { key_columns: vec!["id".into()], ..Append::default() })?;
tx.upsert(vec![vec![Value::Int(1), Value::String("paid".into())]])?;
tx.insert(vec![vec![Value::Int(3), Value::String("new".into())]])?;
tx.delete(Json::parse(r#"{"id": 2}"#).unwrap())?;
let result = tx.commit()?; // one append, all or nothing; the append's result, as append() returns it
```

In the **C interface** the transaction is `jazmin_begin_append` → an opaque `jazmin_transaction`. Each
`jazmin_transaction_rows` (Arrow), `jazmin_transaction_csv`, `jazmin_transaction_json`, `jazmin_transaction_xml` (as
`"insert"` or `"upsert"`) and `jazmin_transaction_delete` adds one ordered call, its row data whole in that one call;
`jazmin_transaction_commit` writes them as one append (the JSON `jazmin_writer_finish` gives for an append),
`jazmin_transaction_rollback` discards them, and `jazmin_transaction_free` frees the handle. No file is opened and no
lock is taken until commit, which takes the lock and gives it back; a clash is refused there with `JAZMIN_VALIDATION`
and the file is left as it was. `jazmin_begin_append` takes `jazmin_append`'s options (without the rows), so a batch
is byte-for-byte a single `jazmin_append` of the merged rows.

```c
jazmin_transaction *tx = NULL;
jazmin_buffer result;
jazmin_error *error = NULL;
/* jazmin_append's options, without the rows; nothing is locked until commit. */
jazmin_begin_append("orders.jzm", key, NULL, NULL, "{\"keyColumns\": [\"id\"]}", &tx, &error);
jazmin_transaction_rows(tx, NULL, "insert", arrow_bytes, arrow_len, &error); /* a whole Arrow stream */
jazmin_transaction_delete(tx, NULL, "{\"id\": 2}", &error);
jazmin_transaction_commit(tx, &result, &error); /* one append, all or nothing */
jazmin_buffer_free(&result);
jazmin_transaction_free(tx);
```

Under the transaction, the core exposes the batched engine itself — `Appending::apply_calls(&options, &[AppendCall],
mode)` — for building a group writer on top: `ClashMode::Throw` is what a transaction uses (a clash aborts the batch);
`ClashMode::Split` stops before a clashing call and returns how many calls were `taken`, so a writer can write the
rest as the next append. The concurrent group writer (`openWriter` above) is provided by each language binding over
this engine, in the host's own concurrency model, rather than by the synchronous core.

**The group writer.** A batch starts on the next turn of the event loop (in .NET and Python, at once, on one
background task or thread), or `maxDelay` after its first call, and takes calls up to `maxRows` rows. Calls made while
a batch is being written make the next batch. In JavaScript it waits for the disk without blocking the event loop, so
a server keeps answering other requests meanwhile; in Python the thread holds the GIL only to build each append, not
while it writes. `maxDelay` is milliseconds in JavaScript and .NET and a `TimeSpan` in .NET; in Python `max_delay` is
**seconds**. Options that change the file as a whole (`metadata`, `grant`/`grants`, `addFiles`/`add_files`,
`removeFiles`/`remove_files`, `package`, `addShapes`, `removeShapes`, `locks`, `columns`) are refused, because every
batch would write them again: use `append()` or a transaction for those.

**When calls can't be one append.** One append looks up the rows to delete or replace in the file as it was, so it
can't see a row an earlier call in the same batch adds. A transaction refuses such a call at commit, and writes
nothing; the group writer starts a new append there instead, so each caller still gets what running the calls in turn
gives. That happens for:

- a `delete` whose filter matches a row an earlier call adds (in a table with masked columns, any `delete` after a
  call that adds rows: the writer changes rows as it stores them, section 15.7);
- an `upsert` with the key of a row an earlier call adds (by `insert` or `upsert`);
- in a `sortedBy` file, a call whose rows sort before rows an earlier call adds.

```text
In this transaction, call 2 (delete) matches a row that call 1 (insert) adds: one append would not see those rows
as the calls run one after another do. Commit the calls separately
```

**Errors.** A transaction is all or nothing: a commit that fails leaves the file byte for byte as it was, and ends
the transaction (begin a new one). With the group writer, each caller gets their own error: a batch that fails on a
bad value or filter is tried again in halves until the call at fault fails alone, and the others are written. An error
that isn't about one call (another writer holds the file, a full disk, a wrong key) fails the whole batch.

**What it costs.** 100 callers each adding one row to a 10,000-row file, each run in a process of its own
(`node bench/group-commit.mjs`):

| | Time until every row is on disk | Rows per second | Appends | Peak memory | Longest the event loop was blocked |
|---|---:|---:|---:|---:|---:|
| `append()` per caller | 1,065 ms (1,041-1,150) | 94 | 100 | 69 MB | 44 ms |
| `openWriter()` | 31 ms (19-63) | 3,251 | 1 | 55 MB | 26 ms |
| .NET: `JazminFile.Append` per caller | 1,905 ms (1,343-2,130) | | 100 | | |
| .NET: `JazminFile.OpenWriter` | 32 ms (30-39) | | 2 | | |

The median of 5 runs (min-max), on an Intel i7-3820 under Windows 11 with Node 24 and .NET 10, while other work ran
on the machine; .NET's six rounds took turns in one process. Times depend most on the disk: there a flush took about
2 ms, and most of each append was reading the file's directories and writing its rows. Where a flush takes longer (the
trial in GitHub #275 measured about 100 ms per one-row append, almost all of it the two flushes), merging calls saves
more. The same trial found that an append of many rows costs about what an append of one does.

The file is an ordinary appended file: a batch can't be told from an `append()` with the same rows, and every 1.x
release reads it. A batch is one append, so `autoCompact` and `appendCount` count it once.

### 17.8 Versions: the history an append-only file keeps

Because an append leaves the earlier versions' bytes in place (section 17), a file is its own history. **Version 0** is
the full write; **version _k_** is the file after _k_ appends. Each write, append or compact may carry a `note`, and a
reader can list every version and open the file **as of** an earlier one — seeing only what that version held.

```js
import { write, append, open } from '@smithsoft-studios/jazmin';

write('sales.jzm', q1, { columns, note: 'Q1' });
append('sales.jzm', { insert: q2, note: 'Q2 added' });

const r = open('sales.jzm');
r.versions();
// [ { version: 1, writtenAt: 1735689600000, note: 'Q2 added', rows: [ { table: '', rows: 2000 } ] },
//   { version: 0, writtenAt: 1735603200000, note: 'Q1',       rows: [ { table: '', rows: 1000 } ] } ]  (newest first)

const q1Only = open('sales.jzm', { asOf: 0 }); // reads the 1,000 Q1 rows, as the file was before Q2
```

```csharp
using Jazmin;

JazminWriter.Create("sales.jzm", columns, new JazminWriteOptions { Note = "Q1" });   // ... write Q1 rows
JazminFile.Append("sales.jzm", new JazminAppend { Insert = q2, Note = "Q2 added" });

using var r = JazminReader.Open("sales.jzm");
foreach (var v in r.Versions())                       // newest first: version 1 then 0
    Console.WriteLine($"{v.Version}: {v.Note} ({v.Rows.Sum(t => t.Rows)} rows at {v.WrittenAt:d})");

using var q1Only = JazminReader.Open("sales.jzm", new JazminReadOptions { AsOf = 0 });
```

Good to know:

- **It works on every file ever written.** Files from formats 1.0 … 1.7.x carry no version link, so the reader finds
  the earlier versions by the backward trailer scan (spec §11.2); they simply have no notes.
- **`compact()` collapses the history** to a single version (the earlier versions' bytes, and their notes, are dropped).
  Pass a `note` to label the compacted version.
- **An access-controlled file lists versions only with the owner key** — each version's header is the owner's (spec
  §7.6). A granted key still reads the file; it just can't enumerate its history.
- `asOf` past the newest version, or negative, is a validation error. The version chain never crosses a compaction, so
  within a file the versions are always `0 … s` with no gaps.

The note and the version chain are two optional catalog fields (spec §11.3); they're additive, so older readers ignore
them and open the file as before.

## 18. Time-limited access

Give each access key its own access period, and choose per key how strictly it
is enforced:

| Mode | How it works | Works offline | Strength |
|---|---|---|---|
| **offline** (default) | The expiry is sealed and signed inside the key's slot. The library refuses after it, and also refuses if the clock looks wound back | Yes | Stops honest users and casual clock changes |
| **online** | Opening also needs an **unlock token** from your key service, which issues it only before the expiry | No (one request per open) | Nobody can open the file after expiry |

Example: user1 for 2 hours, user2 for 2 weeks (online), user3 for 5 years.

### 18.1 JavaScript / TypeScript

```js
import { JazminUnlockRequiredError, inspect, issueUnlockToken, open, write } from '@smithsoft-studios/jazmin';

write('statement.jzm', rows, {
  key: owner,
  access: {
    grants: [
      { key: user1, rows: '*', columns: '*', expiresIn: '2h', label: 'user1' },
      { key: user2, rows: '*', columns: '*', expiresIn: '14d', mode: 'online', label: 'user2' },
      { key: user3, rows: '*', columns: '*', expiresIn: '5y', label: 'user3' },   // or expires: '2031-10-01T00:00:00Z'
    ],
  },
});

// Client with an online key: ask your key service for a token when needed.
try {
  reader = open('statement.jzm', { key: user2Text });
} catch (e) {
  if (!(e instanceof JazminUnlockRequiredError)) throw e;
  const token = await myApi.unlockToken(e.fileId, e.keyId);   // your endpoint
  reader = open('statement.jzm', { key: user2Text, unlockToken: token });
}
reader.access.expires;   // '2026-10-15T08:00:00.000Z'

// Key service (holds the owner key, or tokens it stored with listUnlockTokens):
const token = issueUnlockToken('statement.jzm', owner, keyId);  // throws JazminAccessExpiredError after expiry
inspect('statement.jzm').fileId;                                // readable without any key
```

### 18.2 .NET

```csharp
new JazminAccessOptions
{
    Grants =
    [
        // AllRows, AllColumns: since 1.8.10 (section 15.5); before it, left out is all.
        new JazminGrant(user1) { AllRows = true, AllColumns = true, ExpiresIn = TimeSpan.FromHours(2), Label = "user1" },
        new JazminGrant(user2) { AllRows = true, AllColumns = true, ExpiresIn = TimeSpan.FromDays(14), Mode = JazminGrantMode.Online, Label = "user2" },
        new JazminGrant(user3) { AllRows = true, AllColumns = true, Expires = DateTimeOffset.UtcNow.AddYears(5), Label = "user3" },
    ],
};

try
{
    using var reader = JazminReader.Open(path, new JazminReadOptions { AccessKey = user2 });
}
catch (JazminUnlockRequiredException e)
{
    var token = await myApi.GetUnlockTokenAsync(e.FileId, e.KeyId);
    using var reader = JazminReader.Open(path, new JazminReadOptions { AccessKey = user2, UnlockToken = token });
}

// Key service:
var token = JazminFile.IssueUnlockToken(path, ownerKey, keyId);   // JazminAccessExpiredException after expiry
var all = JazminFile.ListUnlockTokens(path, ownerKey);            // KeyId, Label, Expires, Token
var fileId = JazminFile.Inspect(path).FileId;
```

### 18.3 C

The C library runs the same key service. A key or token is never put in JSON: the single functions return it in the
`out` buffer, and the list functions put each token in a `jazmin_secrets` set you own and name it in their JSON
(`"token": "unlockToken.0"`), which you read back with `jazmin_secrets_get`.

```c
/* Readable with no key: the file's id and what it uses. */
jazmin_buffer info = {0};
jazmin_inspect("statement.jzm", &info, &error);     /* {"fileId", "version", "encrypted", ...} */
jazmin_buffer_free(&info);

/* Key service (holds the owner key). Issue one token, or list them all into a secrets set. */
jazmin_buffer token = {0};
jazmin_issue_unlock_token("statement.jzm", owner, keyId, NULL, &token, &error);  /* jzu1-... in token.data */
jazmin_buffer_free(&token);

jazmin_secrets *made = NULL;
jazmin_secrets_new(&made, &error);
jazmin_buffer list = {0};
jazmin_list_unlock_tokens("statement.jzm", owner, made, &list, &error);
/* list is [{"keyId", "label", "expires", "token": "unlockToken.0"}, ...]; read each token by its name: */
jazmin_buffer one = {0};
jazmin_secrets_get(made, "unlockToken.0", &one, &error);
jazmin_buffer_free(&one);
jazmin_buffer_free(&list);
jazmin_secrets_free(made);
```

`jazmin_access_key_id` gives a key's id (16 hex digits), `jazmin_access_key_of` the key a file grants by that id, and
`jazmin_list_file_unlock_tokens` / `jazmin_issue_file_unlock_token` the `jzf1-...` tokens of online locks.

The Java library (section 29) runs the same key service, with the same names, over the C library. A key or token is
never put in JSON: the list methods hand each token back as the token itself, in a typed entry.

```java
FileInfo info = Jazmin.inspect(Path.of("statement.jzm"));        // readable with no key: fileId, version, flags
String keyId = Jazmin.accessKeyId(accessKey);                    // 16 hex digits; not a secret

// Key service (holds the owner key):
String token = Jazmin.issueUnlockToken(path, ownerKey, keyId);   // JazminAccessExpiredException after expiry
List<UnlockTokenInfo> all = Jazmin.listUnlockTokens(path, ownerKey);          // keyId, label, expires, token
String granted = Jazmin.accessKeyOf(path, ownerKey, keyId);                   // the access key behind an id
List<FileUnlockTokenInfo> locks = Jazmin.listFileUnlockTokens(path, ownerKey); // online locks' jzf1-... tokens
String lockToken = Jazmin.issueFileUnlockToken(path, ownerKey, "payroll");
```

### 18.4 How winding the clock back is caught (offline keys)

1. **The file's signed date.** If the clock reads earlier than when the file
   was written, the file is refused. That date is covered by the owner's
   signature, so it can't be edited.
2. **A last-seen record per user, file and key.** It is kept in
   `%LOCALAPPDATA%\Jazmin\access-state` (Windows) or `~/.jazmin/access-state`.
   If the clock reads earlier than the last access, the file is refused with
   *"Clock rollback detected"*. The record is protected with the access key,
   so editing it is detected. JavaScript and .NET share the same record.
   - JS `accessState: { dir }`, or .NET `AccessState = new JazminDirectoryAccessStateStore(dir)`,
     moves the record. A custom store can keep it in your own database.
   - JS `accessState: false`, or .NET `CheckClockRollback = false`, turns this
     check off. Your application decides this, not the end user.
3. **5 minutes of tolerance** in each check allows for ordinary clock
   differences.

**Why the record isn't kept in the file:**
- a user could replace the file with an older copy, which would reset the
  record;
- readers would need permission to write to a shared, signed file;
- files on read-only drives couldn't be updated at all.

Kept with the user, the record survives swapping copies of the file.

### 18.5 What it does and doesn't guarantee

- **Expired keys are cut off from new versions.**
  - A full update or compaction removes expired grants and re-locks the file
    with fresh secrets, so a lapsed key can't open any version written after
    its expiry.
  - An append removes their key slots too, but keeps the existing secrets, so
    run a compaction when you need the complete cut-off.
- **Offline expiry relies on the reader.** Someone who deletes their
  last-seen record and winds the clock back, or who runs modified software,
  can still open a copy they already have. Use online mode when that matters.
- **Online expiry stops keys that have no token yet.** After the expiry the
  key service issues no more tokens. A token obtained before the expiry still
  opens the copies of the file it was issued for, by anyone who sets the
  reader's clock option (`now`, .NET `Now`; deprecated, removed in 2.0)
  back or uses modified software,
  until the owner rewrites the file. For a complete cut-off, compact or
  update the file after the expiry, or revoke the key. A rewrite drops
  expired grants and re-locks the file.
- **The owner key is never time-limited.**

### 18.6 Adding 2FA to online access

Online grants already need an unlock token from your key service. You can make
that service require a code from an authenticator app before it issues a token,
so a stolen access key alone is not enough to open the file.

The sample in `dotnet/samples/Jazmin.KeyService` does this with TotpAuthSharp:
enrolment by QR code, replay protection (each code works once), and a lockout
after repeated wrong codes. See its README for the endpoints and the
production checklist. The service can run **without the owner key**: list the
online grants' tokens on a trusted machine (`listUnlockTokens` /
`JazminFile.ListUnlockTokens`) and give it only that list
(`Jazmin__TokensFile`). Broken into, it can't open or forge a file, because a
token opens nothing without its access key.

**Try it:** `js/examples/from-disk/two-factor.html` (built by `make.mjs`)
walks through it in a browser, from disk: set up an authenticator app by QR
code, see the access key alone refused (`JazminUnlockRequiredError`), then open
the file with a code. On a laptop the service checks the code and gives the
token in about 15 ms, and the file opens in about 14 ms.

```js
try { reader = await JazminBrowser.open(bytes, { key }); }
catch (e) {
  if (!(e instanceof JazminBrowser.JazminUnlockRequiredError)) throw e;
  const { token } = await askKeyService({ fileId: e.fileId, keyId: e.keyId, code });  // after the 2FA check
  reader = await JazminBrowser.open(bytes, { key, unlockToken: token });
}
```

| Access type | Needs | Works offline |
|---|---|---|
| Offline | Access key | Yes |
| Online | Access key + unlock token | No |
| Online + 2FA | Access key + unlock token, issued only after a valid code | No |

2FA is a rule in your key service, not in the file, so it doesn't apply to
offline grants.

## 19. Embedded files

A JAZMIN file can also store files: HTML, scripts, styles, fonts, images,
audio, video, PDFs, or any other bytes. Typical uses:

- invoices attached to statement data;
- a template that renders the data as a page;
- logos for each client.

Files that store none are unchanged.

- **Stored once.** Identical bytes are stored a single time, however many
  paths or groups refer to them. Adding the same path twice is an error.
- **Stored in blocks** of 256 KiB, so you can read part of a large file (for
  example to seek in a video) without loading it all.
- **Per key, in access-controlled files.** Each file lists the groups that may
  see it:

| File | `groups` | Seen by |
|---|---|---|
| `index.html` | default (`*`) | everyone with a key to the file |
| `appendix.html` | `['A', 'B']` | keys for partitions A or B |
| `img/logoD.png` | `['D']` | keys for partition D only |
| `docs/terms.pdf` | `['A', 'B', 'C', 'D']` | A, B, C and D |
| `img/template.svg` | `['template']` | keys granted `files: ['template']` |

A key never learns the names of files it cannot see.

### 19.1 JavaScript

```js
import { append, open, write } from '@smithsoft-studios/jazmin';

write('statements.jzm', rows, {
  key: owner,
  files: [
    { path: 'index.html', content: html, actions: { pdf: { format: 'A4', margin: { top: '15mm' } } } },
    { path: 'docs/terms.pdf', file: './terms.pdf', groups: ['A', 'B', 'C', 'D'] },
    { path: 'img/logoD.png', file: './logoD.png', groups: ['D'], actions: { save: false } },
  ],
  package: { entry: 'index.html', title: 'Statement', pdf: { format: 'A4' } },   // settings for viewers
  access: { partitionBy: 'client', grants: [
    { key: clientD, rows: ['D'], columns: '*' },
    { key: designer, rows: [], columns: '*', files: ['template'] },
  ] },
});

const r = open('statements.jzm', { key: clientDText });
r.files;                                   // [{ path, type, size, sha256, actions? }] this key can see
r.readFile('img/logoD.png');               // Buffer (checked against its SHA-256)
r.readFileRange('docs/terms.pdf', 0, 1024);
r.openFile('docs/terms.pdf').pipe(res);    // a stream, block by block

append('statements.jzm', { key: owner, addFiles: [{ path: 'news.html', content: news }], removeFiles: ['old.html'] });
```

### 19.2 .NET

```csharp
using var writer = JazminWriter.Create("statements.jzm", columns, new JazminWriteOptions
{
    Key = owner,
    Files =
    [
        new JazminFileInput("index.html", htmlBytes)
        {
            Actions = new JazminFileActions { PdfSettings = new JazminPdfSettings { Format = "A4", Margin = new JazminPdfMargin { Top = "15mm" } } },
        },
        JazminFileInput.FromFile("docs/terms.pdf", "terms.pdf", groups: ["A", "B", "C", "D"]),
        new JazminFileInput("img/logoD.png", logoD) { Groups = ["D"], Actions = new JazminFileActions { Save = false } },
    ],
    Package = new JazminPackage { Entry = "index.html", Title = "Statement", Pdf = new JazminPdfSettings { Format = "A4" } },
});

using var reader = JazminReader.Open("statements.jzm", new JazminReadOptions { AccessKey = clientD });
foreach (var f in reader.Files) Console.WriteLine($"{f.Path} {f.Size} {f.Actions?.Save}");
byte[] logo = reader.ReadFile("img/logoD.png");
using Stream pdf = reader.OpenFile("docs/terms.pdf");   // seekable, decodes one block at a time

JazminFile.Append("statements.jzm", new JazminAppend { Key = owner, AddFiles = [new JazminFileInput("news.html", news)], RemoveFiles = ["old.html"] });
```

#### Document pages (.NET, 1.7)

A document can have several pages, which viewers show as tabs in the order
you list them (spec 6.8). Each page is an ordinary stored HTML file with its
own settings: the table its queries read (`Table`), whether it needs the
internet (`Online`), its PDF page settings (`Pdf`) and its Print, PDF and
image buttons (`Actions`). `Package.Files` lists the files the pages load
(scripts, styles, fonts; a folder ends in `/`), so viewers leave them, and the
pages, out of the list of the file's files.

```csharp
Package = new JazminPackage
{
    // Entry is left out: the writer sets it to the first page, the one older viewers show.
    Pages =
    [
        new JazminPage { Path = "customers.html", Title = "Customers", Table = "clients", Actions = new JazminFileActions { Print = false, Pdf = false } },
        new JazminPage { Path = "transactions.html", Title = "Transactions", Table = "transactions" },
        new JazminPage { Path = "summary.html", Title = "Summary", Online = JazminOnline.Required },   // the others still work offline
        new JazminPage { Path = "statement.html", Title = "Statement", Pdf = new JazminPdfSettings { Format = "A4" } },
    ],
    Files = ["app.js", "style.css", "fonts/"],
    AllowedOrigins = ["https://cdn.jsdelivr.net"],   // Online needs at least one
},

// Shared files: a page only some keys may know of goes in its file group's directory, not in Pages.
new JazminFileInput("bonus.html", bonusHtml) { Groups = ["managers"], Page = new JazminPage { Title = "Bonuses", Order = 1 } },

var pages = reader.Package?.Pages;                               // the pages every key knows of
var groupPages = reader.Files.Where(f => f.Page is not null);    // the pages only this key's groups know of
```

- **Checked when written.** Every page's path must be a stored file, listed
  once, with a title; `Entry`, when given, must be one of the pages; a page's
  `Table` must be one of the file's tables; each path in `Files` must be
  stored (a folder must hold a stored file). A page's `Actions` take only
  `Print`, `Pdf` and `Image`.
- **Pages every key can see the names of.** The package settings are in the
  file's header, which every key reads. In a shared file, a page whose name
  only some keys should know goes on the file itself (`JazminFileInput.Page`,
  without `Path`): only keys that see the file know of it. Viewers show those
  tabs after `Pages`, by `Order`, then by path. In the Rust core this is
  `StoreFile::page` (a `GroupPage`: `title`, `online`, `table`, `pdf`,
  `actions` and `order`, with no path of its own — the page is the file), read
  back as `EmbeddedFile::page`; the core refuses it on a file that is not
  access-controlled.
- **Kept.** Append, update and compact keep the pages, `Files` and each
  file's page; new `Package` settings in an update replace them. A renamed
  table is renamed in the pages too; removing a table a page reads is
  refused until the page no longer names it.
- **Older releases** (1.0-1.6) read these files and show `Entry` alone, as
  before; if they rewrite one, the pages are dropped and every file is listed.

### 19.3 Good to know

- **Appends** keep existing files by reference. A replaced or removed file
  keeps its space until `compact()`.
- **`update()` and `compact()`** store the files again under fresh keys, and
  drop anything no longer referenced.
- **`package` settings** (entry page, title, allowed https origins, WebAssembly)
  are guidance for viewers. A viewer must treat stored files as untrusted
  content: see the proof of concept in
  `js/poc/self-contained-html` and its findings.
- **Already-compressed files** (JPEG, PNG, MP4, PDF) are stored as they are.
  Compressing them would not help.
- **What viewers may do with each file** (`actions`, format 1.4), set when
  the file is added. Each is allowed when left out:

| Action | Viewers offer | Example: `false` for |
|---|---|---|
| `open` | showing the file | a data file only the document reads |
| `save` | saving (downloading) the file as it is | a logo, a script |
| `print` | printing the page | an on-screen dashboard |
| `pdf` | saving the page as PDF; page settings instead of `true` set its page | a page that isn't print-ready |
| `image` | saving the page as an image | a long statement |
| `list` | listing the file among the file's files (1.7) | a script, a font or a data file the page loads |

  - **They steer viewers, they don't lock the file.** Someone with a key that
    sees a file can always read it with the library. To keep a file from a
    key, use groups (above), or a lock (19.6).
  - **Actions by group** (1.7, access-controlled files): `groupActions` gives
    some of a file's groups their own actions, for example downloads for one
    group and not another. A key that sees the file through several groups may
    do what any of them allows; the owner sees each group's actions
    (`reader.files[i].groupActions`, .NET `GroupActions`), and update, compact
    and append keep them. Releases 1.0-1.6 read such files with the first
    group's actions; if they rewrite one, every group gets those.

    ```js
    { path: 'payslips.pdf', file: './payslips.pdf', groups: ['hr', 'staff'],
      groupActions: { hr: { save: true }, staff: { save: false } } }
    ```

    In the Rust core these are `StoreFile::group_actions` (a `Vec<(String,
    GroupFileActions)>`: a group's name with its actions, the same shape as
    `actions`/`pdf`) when the file is added, and the owner reads them back as
    `EmbeddedFile::group_actions` (a JSON object by group, present when the
    groups' actions differ), beside `EmbeddedFile::groups`. The core refuses
    `group_actions` on a file that is not access-controlled.
  - **Page settings** (`package.pdf` for the document, `actions.pdf` for one
    page): `format` (`A0`-`A6`, `Letter`, `Legal`, `Tabloid`, `Ledger`),
    `landscape`, `margin` (`{ top, right, bottom, left }`, such as `'12mm'`,
    `'0.5in'`), `scale` (0.1-2), `printBackground`, and `preferCSSPageSize`
    (the page's CSS `@page` size wins). A writer refuses anything else, so a
    file never holds settings a browser would reject.
  - **Older libraries** (1.0-1.3) read these files and ignore both settings,
    but drop them when they append to or update the file.

### 19.4 On a server: serving files and rendering PDFs

**Serving a file's embedded files** to browsers or apps, for example the
invoices, photos or videos stored with the records:

```js
import http from 'node:http';
import { open, serveFiles } from '@smithsoft-studios/jazmin';

const reader = open('claims.jzm', { key: accessKey });   // what this key can see is what is served
const files = serveFiles(reader, { prefix: '/files/' });
http.createServer((req, res) => files(req, res, () => { res.writeHead(404); res.end(); })).listen(8080);
// GET /files/claims/CL-0015/photo-1.png; Express: app.use(files)
```

- **Byte ranges** (`Range: bytes=…`, one range per request) are served
  from the blocks they fall in, so a video can be streamed and sought without
  reading the whole file. Whole files stream block by block.
- **Caching:** each file's ETag is its SHA-256, so an unchanged file is
  answered with 304.
- **Only what the key can see:** other files are 404, as if absent.
- **A file behind a lock** the reader has not unlocked (section 19.6) is 403,
  decided before any header, so nothing of it is sent. Unlock the reader first
  (`unlock()`, section 24.2) to serve it.
- **Pages and SVG are sandboxed:** they get the document's security policy
  (section 24.1) and a sandbox, so a file's page served from your site cannot
  act as your site (read its cookies, call its APIs). To show a document,
  open the `.jzm` in the viewer instead.
- **Your own server, interception or tests:** `createFileHandler(reader)`
  gives `handle(path, { method, range, ifNoneMatch })` →
  `{ status, headers, body, stream() }` without a server.

**Rendering a document to PDF.** `renderPdf` opens the file's document (its
package's entry page) in a browser you supply, gives it the viewer's
`window.jazmin` API (section 24.1), answered from the file, and prints it.
The same template therefore serves the viewer and batch PDFs.

```js
import { chromium } from 'playwright';                  // or: import puppeteer from 'puppeteer'
import { renderPdf } from '@smithsoft-studios/jazmin';

const browser = await chromium.launch();                  // or: await puppeteer.launch()
for (const account of accounts) {
  const pdf = await renderPdf({ file: `statements/${account}.jzm`, key, browser, pdf: { format: 'A4' } });
  fs.writeFileSync(`out/${account}.pdf`, pdf);
}
await browser.close();
```

- **The browser is yours:** a Playwright or Puppeteer browser (Chromium).
  The library itself still needs no packages.
- **When it prints:** when the document calls `jazmin.ready()`. For a page
  that never does, pass `waitFor: 'load'`. After `timeout` (30 s) it gives up
  with an error.
- **Locked down:** each document gets a browser context of its own (no
  cookies or storage shared). It can reach only its own files and its
  package's allowed origins: every other request, including to your
  internal network, is refused.
- **Downloads** the document makes (`jazmin.download`) come to
  `onDownload({ filename, type, bytes })`; what it passes to `jazmin.ready()`
  comes to `onReady(info)`.
- **Print mode:** the document sees `jazmin.mode === 'print'` (`'view'` in a
  viewer), so it can show every row and hide its buttons and filters.
- **One PDF per account from one file:** `filter` limits the rows the
  document sees (and tells it, as `jazmin.filter`):

```js
for (const account of ['A1', 'A2', 'A3']) {
  const pdf = await renderPdf({ file: 'statements.jzm', key, browser, filter: { account } });
  fs.writeFileSync(`out/${account}.pdf`, pdf);
}
```

- **Files with several tables** (section 23): the filter also
  limits every other table it fits, one that has the columns it names, so
  a client's statement reads only that client's transactions. A table it
  doesn't fit, such as a table of exchange rates, is refused, so no other
  client's rows can reach the PDF by mistake. Give such a table a filter of
  its own with `tableFilters` (`null` reads it whole):

```js
await renderPdf({ file: 'statements.jzm', key, browser, filter: { clientId }, tableFilters: { rates: null } });
```

- **Page settings,** each over the ones before: A4 with backgrounds;
  `pdfDefaults` (your paper size for documents that don't set one); the
  package's (`package.pdf`); the page's file's (`actions.pdf`); the stored
  page's (`package.pages[].pdf`, or the visible file's `page.pdf`); what the
  page set with `jazmin.setActions({ pdf })`; and `pdf` here. Settings merge
  by field, using the final visible page after navigation. Stored page
  layouts were ignored by server rendering through 1.8.3; invalid stored
  layout settings now report an error rather than reaching the browser.
  PDF layout settings do not size image exports. `renderPdf`
  renders a page whose file says `pdf: false`: you hold the key, and decide.
- **Settings from a page** (what it passes to `jazmin.savePdf`, say) are
  untrusted: pass them through `checkPageSettings(settings)` before using
  them as `pdf`. It returns a clean copy with only the page settings, or
  throws, so a page can't hand the browser other options.
- **An image instead:** `renderImage({ file, key, browser, viewport: { width:
  1200, height: 800 } })` gives a PNG of the whole page (`image: { type:
  'jpeg', quality: 80 }` for JPEG).
- **The document as one HTML file**, without a browser:
  `portableHtml('statement.jzm')` gives the viewer's "Save as HTML" page
  (section 24): the viewer with the `.jzm` inside, still encrypted, which
  asks for the key when opened. It needs nothing beside it, the publisher
  check included, so it works offline. (Copies made by 1.8.0 to 1.8.2 left
  out the publisher add-on and cannot verify a publisher offline; make them
  again with 1.8.3.)
- **Measured** with the test template (120 rows, 4 queries, an image, a file):
  about 0.3-0.5 s per PDF in Chrome, browser already running.

**ASP.NET Core** (the `Jazmin.AspNetCore` package) serves embedded files the
same way, from an endpoint:

```csharp
using Jazmin;
using Jazmin.AspNetCore;

// /docs/42/invoices/2026-03.pdf: that embedded file of statements/42.jzm, read with this person's access key.
app.MapJazminFiles("/docs/{id}", async context =>
{
    var id = (string)context.Request.RouteValues["id"]!;
    var key = await keys.AccessKeyFor(context.User, id);    // your lookup; null: 404
    return key is null ? null : new JazminFileSource($"statements/{id}.jzm", new JazminReadOptions { AccessKey = key });
}).RequireAuthorization();
```

- **Each request opens the file with the key** the resolver returns, so it
  is served only what that key can see (404 otherwise). A key that cannot
  open the file (wrong, expired, revoked) answers 403, as does a file behind
  a lock the reader has not unlocked (decided before any header).
- **Byte ranges (206/416), HEAD and 304s** are decided by the core
  `JazminFileHandler` (see below), which `MapJazminFiles` calls, over a stream
  that decodes one 256 KiB block at a time.
- **Pages and SVG** get the same policy and sandbox as in JavaScript;
  `new JazminFilesOptions { Sandbox = false, Origin = "https://files.example.com" }`
  turns the sandbox off for files served from an origin of their own.
- **Another host** (Blazor, a plain `HttpListener`, request interception in a
  web view): the framework-agnostic `JazminFileHandler` in the core `Jazmin`
  package answers requests with no web framework — the companion to JavaScript's
  `createFileHandler` and Python's `file_handler`:

  ```csharp
  using Jazmin;

  var handler = new JazminFileHandler(reader); // new JazminFileHandlerOptions { Origin, Sandbox } to configure
  JazminFileResponse r = handler.Handle(requestPath, new JazminFileRequest
  {
      Method = request.Method, Range = request.Headers["Range"], IfNoneMatch = request.Headers["If-None-Match"],
  });
  // r.Status, r.Headers (lower-case names), and r.Body or r.OpenStream() (block by block)
  ```

  It gives the same byte ranges, ETags, the locked-file 403 (spec 6.8.1,
  decided before any header, checked live) and the document policy. For the
  policy alone, `DocumentPolicy.For(reader.Package, self)` returns the same
  Content-Security-Policy string and `DocumentPolicy.Sandbox` the sandbox
  directive. (Python: `jazmin.file_handler` / `document_policy`; JavaScript:
  `createFileHandler` / `documentPolicy`.)
- **PDFs from .NET:** the `Jazmin.Playwright` package renders a document to
  PDF or an image in a Playwright browser (Chromium) you supply, as `renderPdf`
  does in JavaScript — the core `Jazmin` package stays dependency-free:

```csharp
using Jazmin.Playwright;
using Microsoft.Playwright;

using var playwright = await Playwright.CreateAsync();
await using var browser = await playwright.Chromium.LaunchAsync(new() { Channel = "chrome" }); // the system's Chrome
byte[] pdf = await JazminDocument.RenderPdfAsync("statements/42.jzm", browser, new JazminRenderOptions { Key = key });
```

  `RenderImageAsync` returns an image. `Filter`/`TableFilters`,
  `PdfDefaults`/`Pdf`, `WaitFor` (`Ready`/`Load`), `TimeoutMs`, `OnReady` and
  `OnDownload` work as in JavaScript, with the same page-settings precedence.
  (Python: `jazmin.render_pdf` / `render_image`.)
- **Settings from a page are untrusted:** `JazminPageSettings.Check(settings)`
  in the core `Jazmin` package returns a clean copy with only the page settings
  or throws, as JavaScript's `checkPageSettings` does — so it needs no
  Microsoft.Playwright (`Jazmin.Playwright`'s `JazminDocument.CheckPageSettings`
  delegates to it).
- **The document as one HTML file**, without a browser:
  `JazminFile.PortableHtml("statement.jzm")` in the core `Jazmin` package gives
  the viewer's "Save as HTML" page (section 24) — the viewer with the `.jzm`
  inside, still encrypted, which asks for the key when opened — byte-for-byte
  the same text as JavaScript's `portableHtml`. It needs nothing beside it, the
  publisher check included, so it works offline. (JavaScript: `portableHtml`.)

### 19.5 Editable documents: changes made in the document

A document can let people change the rows it shows: change them, add some,
delete some (format 1.4). The template's author says what may change, in the
package:

```js
write('claims.jzm', claims, {
  key: owner, access: { partitionBy: 'region', grants },
  files: templateFiles,
  package: { entry: 'index.html', edit: { key: ['claim'], columns: ['status', 'note'], add: true, delete: false } },
});
```

- **`key`**: the columns that identify a row. **`columns`**: what a change may
  set. **`add`**, **`delete`**: whether rows may be added or deleted. Nothing
  else can be changed through the document.
- **Where the changes go:**
  - **A file of your own** (not shared), opened with its key: written into it.
  - **A shared file:** each person works on their own copy. Their changes go
    back to the owner in a **change file**, sealed with their submission key
    (section 15.6), and the owner applies it.

```js
// The person (in an app; viewers do this for the document): a change file, with the values they saw.
const mine = open('claims.jzm', { key: bobKeyText });
const change = writeChanges(mine, {
  update: [{ claim: 'C-104', status: 'approved', note: 'Photos checked' }],   // the key, and what changes
  add: [{ claim: 'C-900', status: 'open' }],
});
// The owner: applies it. The sender is found by their submission key.
const result = applyChanges('claims.jzm', change, { key: owner });
// { sender: 'bob's key id', updated: 1, added: 1, deleted: 0, conflicts: [], refused: [] }
```

```csharp
// .NET: the same change files, both ways.
Package = new JazminPackage { Entry = "index.html", Edit = new JazminEditSettings { Key = ["claim"], Columns = ["status", "note"], Add = true } };

using var mine = JazminReader.Open("claims.jzm", new JazminReadOptions { AccessKey = bob });
byte[] change = JazminFile.WriteChanges(mine, new JazminChanges
{
    Update = [new Dictionary<string, object?> { ["claim"] = "C-104", ["status"] = "approved" }],
});
var result = JazminFile.ApplyChanges("claims.jzm", change, new JazminApplyChangesOptions { Key = owner });
foreach (var c in result.Conflicts) Console.WriteLine($"{c.Kind}: {string.Join(", ", c.Key.Values)}");
```

- **Checked again when applied:** what the document allows *now* (the owner
  can narrow or withdraw `edit` at any time), and in a shared file the
  sender's grant: only its partitions and columns. An added row without its
  partition goes into the sender's one partition; when the partition column
  is part of the row's key, the key names the partition and it must be one
  the sender is granted. Changes that aren't allowed
  are **refused**, with the reason.
- **Rows changed since the sender's copy are held:** a change file carries the
  values the sender saw. If the row has changed since (someone else's change
  applied first), the change is held as a **conflict** and reported with the
  value before, the value wanted and the value now. So are an added row whose
  key is already there and a change to a row that's gone. The owner decides:
  `applyChanges(file, change, { key: owner, overwrite: true })` applies them.
- **A table with `sortedBy` is rewritten, not appended to.** An edit is an
  appended row, which would break the table's order, so `applyChanges` then
  rewrites the file in order (as `update` does), with the same checks and the
  same result. Rows that sort after the last row still append. The rewrite
  costs the size of the file, not of the change: about 1.5 seconds for one
  row at 500,000 rows, against about 20 milliseconds for an append. For a
  large table that is edited often, leave out `sortedBy` and give the key
  column a `sorted` index, which an append keeps up to date. (Before 1.8.3 a
  change to any row but the last of a sorted table failed with "out of order
  for sortedBy".)
- **`dryRun: true`** shows what would happen without writing. **`keyId`**
  names the sender when you know it (otherwise each grant is tried), and
  **`receivedAt`** is when the change file arrived, checked against the
  sender's expiry as in section 15.6.

#### Different keys, different changes (limits per key, 1.8)

`package.edit` says what the document may change for **every** key that sees
the rows. When people do different jobs on the same table (one acknowledges,
another only adds a note; one approves, another only disputes), give a key a
**limit** with its grant. It can only narrow what `package.edit` allows:

```js
write('acks.jzm', rows, {
  columns, key: owner, files, package: { entry: 'index.html', edit: { key: ['ack'], columns: ['ackAction', 'ackNote'], add: true } },
  access: { partitionBy: 'ward', grants: [
    { key: doctor, rows: ['W1', 'W2'], columns: '*' },                                    // no limit: what the document allows
    { key: ipc, rows: ['W1', 'W2'], columns: '*', edit: { columns: ['ackNote'], add: false, delete: false } }, // notes only
  ] },
});
const asIpc = open('acks.jzm', { key: ipcKeyText });
asIpc.edit;          // { key: ['ack'], columns: ['ackNote'], add: false, delete: false }: what this key may send now
writeChanges(asIpc, { update: [{ ack: 'A-1', ackAction: 'acknowledged' }] }); // throws: Column 'ackAction' can't be changed with this key
grantAccess('acks.jzm', owner, ipc, { rows: ['W1', 'W2', 'W3'] });           // the limit is kept; { edit: null } removes it
```

```csharp
// .NET: the same.
// (AllColumns: since 1.8.10, section 15.5; before it, Columns left out is all.)
new JazminGrant(ipc) { Rows = ["W1", "W2"], AllColumns = true, Edit = new JazminEditLimit { Columns = ["ackNote"], Add = false, Delete = false } };
using var asIpc = JazminReader.Open("acks.jzm", new JazminReadOptions { AccessKey = ipc });
var allowed = asIpc.Edit;      // Columns ["ackNote"], Add false, Delete false
asIpc.Access!.Edit;            // the limit itself; the owner's Access.Grants[i].Edit, EditLost
// A grant given here is a whole grant, but for its limit: say its rows and its columns each time.
JazminFile.GrantAccess("acks.jzm", owner, new JazminGrant(ipc) { Rows = ["W1", "W2", "W3"], AllColumns = true }); // Edit not given: kept
JazminFile.GrantAccess("acks.jzm", owner,
    new JazminGrant(ipc) { Rows = ["W1", "W2", "W3"], AllColumns = true, Edit = JazminEditLimit.None }); // removed
```

```python
# Python (and the Rust core, Grant::edit with EditLimit): a limit given when the file is written.
jazmin.write("acks.jzm", columns, rows, key=owner, files=files,
             package={"entry": "index.html", "edit": {"key": ["ack"], "columns": ["ackAction", "ackNote"], "add": True}},
             access={"partition_by": "ward", "grants": [
                 {"key": doctor, "rows": ["W1", "W2"], "columns": "*"},
                 {"key": ipc, "rows": ["W1", "W2"], "columns": "*", "edit": {"columns": ["ackNote"], "add": False, "delete": False}}]})
```

The Python package and the Rust core write limits and apply change files against them; they do not grant access
to a file that is already written, nor read a key's limit back yet.

- **`columns`** the key may set (some of `package.edit.columns`), **`add:
  false`** and **`delete: false`**. A member left out narrows nothing. A limit
  that names a column the document doesn't allow, or one outside the key's
  column groups, or allows adding or deleting where the document doesn't, is
  refused when you give it.
- **The owner's `applyChanges` enforces it,** from the owner's copy of the
  grant, whatever the change file says: a change outside the key's limit is
  **refused** (never held as a conflict, and `overwrite` doesn't apply it),
  with the reason, for example "this sender's grant doesn't allow adding
  rows". A key holder who makes a change file by hand gains nothing.
- **The key holder sees their limit:** `reader.edit` is what their key may
  send now (the document's settings narrowed by the limit and the columns they
  see), and `reader.access.edit` the limit itself. The owner's
  `reader.access.grants` list each key's `edit`.
- **In the browser and the web viewer:** the browser reader gives the same
  `reader.edit` and `reader.access.edit`, and `JazminBrowser.writeChanges`
  refuses what the key may not send. The viewer gives the document
  `jazmin.edit` already narrowed to what the key may change, so a page that
  draws its buttons from it shows only those, and its review dialog says
  "With your key you can change: ackNote. You can't add or delete rows."
- **Kept:** appends, updates, compaction and a new owner key carry each
  limit. A grant given again for the key without `edit` keeps it; `edit: null`
  removes it. An append may narrow or widen a limit: unlike rows and columns,
  it isn't protected by secrets, so the file needs no re-locking.
- **Kept when you allow less for a while** (since 1.8.9): a key limited to
  `ackNote` stays limited when you change the document's settings to allow
  only `ackNote`, and then more again. Releases 1.8.0 to 1.8.8, and 0.3.0 to
  0.5.0 of the Python package, leave the limit out when they write a file
  whose settings allow no more than it does (an append, an update or a
  compaction too), and the key may then send everything the document allows
  later. Upgrade every program that writes the file. A limit that was lost this
  way doesn't come back, and the file can't show that it is gone: if you ever
  allowed less and then more, look at `reader.access.grants`, and grant the
  keys again with their `edit`.
- **Kept when masks change** (.NET: since 1.8.10): a grant that lists its
  column groups is written again when you mask a column, change a mask or
  take one away (section 15.7), and keeps its limit. The .NET library, 1.8.0
  to 1.8.9, left the limit out there (`JazminFile.Update` with `Masks`, for
  a grant with `Columns = [...]`; a grant of every column kept it), and the
  key could then send everything the document allows. The JavaScript library
  and the Python package always kept it. Upgrade the .NET programs that
  write the file. Such a limit doesn't come back either: if you changed masks
  with one of those releases, look at `reader.Access.Grants`, and grant the
  keys again with their `Edit`.

**Older releases.** A file with limits takes changes only through 1.8 or
later. While any grant has a limit that can narrow something (`columns`, `add:
false` or `delete: false`), the file stores the document's settings
under another name (`editByKey`) and names the writer feature `edit-limits`,
so that releases before 1.8 can't apply more than you allow:

| Release | Opens and reads the file | Applies a change file | Rewrites the file |
|---|---|---|---|
| 1.0 to 1.3 | yes, every key | (no change files) | yes, but the document then takes no changes |
| 1.4 to 1.6.2 | yes, every key; the viewer offers no editing | **refuses**: "The file doesn't take changes" | yes, but the document then takes no changes, or the limited keys may send nothing until you grant them again |
| 1.7 (measured: 1.7.2 and 1.7.11) | yes, every key; the viewer offers no editing | **refuses** | **refuses** (writer feature `edit-limits`), the file unchanged |

Measured with the published npm packages 1.4.0, 1.6.2, 1.7.2 and 1.7.11, and the NuGet
packages 1.4.0, 1.6.2, 1.7.2 and 1.7.11, against a file with a limited key and that
key's change file outside its limit, made by hand (`node
js/scripts/compat-previous.mjs --version <release> --out <folder>`, then
`dotnet run -c Release dotnet/scripts/compat-previous.cs -- <folder>`). If an older
release did rewrite a file, the owner's grants list marks the keys whose limit
was lost (`editLost: true`); they may send nothing until you grant them again
with `edit`. A file without limits is written exactly as before, and every
release reads and changes it as today.

### 19.6 Locked files: a password or 2FA as well as the key

In a shared file (section 15), a stored file can be **locked** (1.7). A key
that sees it learns its name, type and size, but opening it also needs a
**password**, an **unlock token** from your key service (which can ask for
2FA first), or **both**. If an access key leaks, its locked files stay shut.

One lock can cover several files: one unlock opens them all. The owner key
opens every lock without a password, so the owner can always read, change and
rewrite the file.

```js
import { write, open, issueFileUnlockToken } from '@smithsoft-studios/jazmin';

write('claim.jzm', rows, {
  key: owner, access: { partitionBy: 'region', grants },
  files: [
    { path: 'contract.pdf', file: './contract.pdf', lock: 'contracts' },
    { path: 'scan.png', file: './scan.png', lock: 'medical' },
  ],
  locks: {
    contracts: { password: 'correct horse battery staple' },
    medical: { online: true },                 // an unlock token from your key service
    // vault: { password: '...', online: true }  // both
  },
});

const reader = open('claim.jzm', { key: accessKey });
reader.files;   // [{ path: 'contract.pdf', ..., lock: { id: 'contracts', kind: 'password', unlocked: false } }, ...]
reader.readFile('contract.pdf');   // throws JazminFileLockedError (e.lock, e.kind say what to ask for)
reader.unlock('contracts', { password: 'correct horse battery staple' });
reader.readFile('contract.pdf');   // the bytes; every file of the lock is open now

// Your key service, after its own checks (sign-in, 2FA, the person's grant):
const unlockToken = issueFileUnlockToken('claim.jzm', owner, 'medical');   // 'jzf1-...'
reader.unlock('medical', { unlockToken });
```

The same in .NET:

```csharp
var options = new JazminWriteOptions
{
    Key = owner, Access = new JazminAccessOptions { PartitionBy = "region", Grants = grants },
    Files = [new JazminFileInput("contract.pdf", new FileInfo("./contract.pdf")) { Lock = "contracts" }],
    Locks = new Dictionary<string, JazminLockOptions?>
    {
        ["contracts"] = new() { Password = "correct horse battery staple" },
        ["medical"] = new() { Online = true },
    },
};

using var reader = JazminReader.Open("claim.jzm", new JazminReadOptions { AccessKey = accessKey });
reader.Files;                      // contract.pdf: Lock = JazminLockInfo("contracts", Password, Unlocked: false)
reader.ReadFile("contract.pdf");   // throws JazminFileLockedException (Lock, Kind say what to ask for)
reader.Unlock("contracts", password: "correct horse battery staple");
reader.Unlock("medical", unlockToken: JazminFile.IssueFileUnlockToken("claim.jzm", owner, "medical"));
```

- **Changing locks** (`update` or `append`, owner key; .NET `JazminUpdate.Locks`
  and `JazminAppend.Locks`): `locks: { contracts: { password: 'new' } }`
  changes a password without storing the files again;
  `{ password, online: true }` adds a password to an online lock;
  `contracts: null` removes the lock and its files stay, unlocked. Locks you
  don't name are kept. An online lock keeps its secret, so tokens already
  issued still work.
- **A wrong password or token** throws `JazminKeyError`. An unlock lasts
  while the reader is open.
- **Key services** (spec 6.8.2): `package: { keyService: 'https://keys.owner.example' }`
  names the service that gives out the file's online locks' tokens, and a
  lock can name its own (`medical: { online: true, keyService:
  'https://keys.medicalaid.example' }`), so one owner can lock attachments
  for several providers, each signing its people in with its own 2FA and
  holding only its own lock's token. `reader.locks[i].keyService` (.NET
  `JazminLockInfo.KeyService`) says where each lock's token comes from.
  A service that stores tokens instead of the owner key lists them with
  `listFileUnlockTokens(path, owner)` (.NET `JazminFile.ListFileUnlockTokens`).
- **Only shared files have locks.** In a file with one key or password, that
  key would open every lock, so the writer refuses them.
- **Password locks can be guessed offline** by whoever has the file and a key
  that sees the file, as fast as PBKDF2 allows (600,000 iterations by
  default, `iterations` to change it): use long passphrases. Online locks
  can't be guessed this way, because their secret isn't in the file.
- **Once a file is open, its bytes can be copied.** A lock decides who can
  open a file; actions (19.3) decide what viewers offer.
- **In a browser**, the browser reader has the same `files()`, `locks()` and
  `unlock()` (section 24.2), and the web viewer shows a locked file with a
  padlock and an **Unlock…** button that asks for what the lock needs. When
  the lock (or the file) names a key service, **Sign in at …** opens the
  service in a window of its own: the person signs in there and passes its
  2FA, and the service sends the token back, so nothing is copied. The
  sample service (`dotnet/samples/Jazmin.KeyService`, its README) shows it
  working. A
  document's page doesn't get a locked file (`jazmin.file()` gives `null`)
  until it is unlocked; the viewer then shows the document again with it.
- **Older libraries** (1.0-1.6) read the rows and every unlocked file, and
  refuse a locked one ("has no key"). Don't let them **append** to a file with
  locks: they don't check the file's writer feature (`file-locks`), write the
  file without its locks, and the locked files can't be opened again (1.7 says
  so, and `update({ removeFiles })` takes them out). Their `update` and
  `compact` fail without changing the file. 1.7 refuses to modify any file
  with a writer feature it doesn't know.

### 19.7 Document pages: several pages as tabs, and the document's own files

A file's document can have several pages (1.7, spec 6.8). The package settings list them in order, and the web
viewer shows each as a tab on its Document tab: a customer list, the transactions, a summary with charts, a statement
laid out for printing. Each page is an ordinary stored HTML page that reads the data itself (`jazmin.query`,
`jazmin.count`, section 24.1). The settings also name the document's **own files** (scripts, styles, fonts), which
viewers keep out of the Files tab:

```js
write('bank.jzm', { clients, transactions }, {
  tables: [{ name: 'clients', columns: clientColumns }, { name: 'transactions', columns: transactionColumns }],
  files: [
    { path: 'clients.html', file: 'site/clients.html' }, { path: 'transactions.html', file: 'site/transactions.html' },
    { path: 'summary.html', file: 'site/summary.html' }, { path: 'statement.html', file: 'site/statement.html' },
    { path: 'app.js', file: 'site/app.js' }, { path: 'fonts/inter.woff2', file: 'site/fonts/inter.woff2' },
    { path: 'terms.pdf', file: 'site/terms.pdf' },
  ],
  package: {
    pages: [
      { path: 'clients.html', title: 'Clients', table: 'clients', actions: { print: false } },
      { path: 'transactions.html', title: 'Transactions', table: 'transactions', actions: { print: false } },
      { path: 'summary.html', title: 'Summary', online: 'required' },     // Chart.js from jsDelivr
      { path: 'statement.html', title: 'Statement', pdf: { format: 'A4' } },
    ],
    files: ['app.js', 'fonts/'],                       // a folder: every file in it
    allowedOrigins: ['https://cdn.jsdelivr.net'],
  },
});
```

- **Each page's settings:** `title` (the tab's name); `table`, the table its queries read when they name none;
  `online`, over the package's (offline, the Summary tab says it needs to be online and the other tabs work);
  `pdf`, page settings for its PDFs; `actions` (`print`, `pdf`, `image`), over its file's own actions. The page's
  code can still turn an allowed button off and back on (`jazmin.setActions`), never on when it isn't allowed.
- **`entry`** is the page that opens first: one of the pages, the first when you leave it out. Viewers of releases
  1.0 to 1.6 show that page alone, and list every file.
- **The Files tab** leaves out the pages and the files in `files` (and, as before, files marked `list: false`).
  They are ordinary stored files: the pages load them, and a key that sees a file can read it.
  `reader.files` still lists them all.
- **Checked when written:** every path is a stored file (a folder has at least one), no page twice, tables exist,
  `online` needs `allowedOrigins`. Append, update and compact keep the pages; renamed tables are followed, and a
  table a page reads can't be removed.

**Pages only some keys see.** The package settings are in the file's header, which every key reads, so the names in
`pages` and `files` are seen by every key of a shared file (not the pages' contents). A page only some keys may know
of is marked on its file instead, in its file groups' directories, which only their keys read:

```js
files: [
  { path: 'index.html', content: overview },
  { path: 'board.html', content: boardPack, groups: ['directors'], page: { title: 'Board pack', order: 1 } },
],
package: { pages: [{ path: 'index.html', title: 'Overview' }] },
```

A key that sees the `directors` group gets a **Board pack** tab after the package's pages (by `order`, then by
path); other keys see neither the tab nor the file's name. `files[i].page` gives it to readers. A file's page can't
also be in `pages`, and files that aren't shared use `pages`.

## 20. Speed and memory: practical recipes

The examples below use a statements file of transactions, sorted by account:

| Column | Type |
|---|---|
| `account` | string |
| `line` | int |
| `date` | datetime |
| `description` | string |
| `amount` | float |
| `balance` | float |
| ...many more | |

They show the patterns that keep reads fast and memory flat, whatever the
file size.

### 20.1 Write once, sorted

```js
import { JazminWriter } from '@smithsoft-studios/jazmin';

// Rows arrive from your database cursor one at a time; memory stays at one chunk.
const writer = new JazminWriter('statements.jzm', {
  columns: [
    { name: 'account', type: 'string', nullable: false },
    { name: 'line', type: 'int', nullable: false },
    { name: 'date', type: 'datetime' },
    { name: 'description', type: 'string', index: 'trigram' },  // for text search
    { name: 'amount', type: 'float' },
    { name: 'balance', type: 'float' },
  ],
  sortedBy: ['account', 'line'],   // lets lookups by account skip straight to the right chunks
  maxDegreeOfParallelism: 2,       // chunks compressed on 2 worker threads (the default); 1 = this thread only
});
for await (const row of cursor) writer.writeRow(row);
writer.finish();
```

```csharp
using var writer = JazminWriter.Create("statements.jzm", columns, new JazminWriteOptions
{
    SortedBy = ["account", "line"],
    MaxDegreeOfParallelism = 8,          // chunks compressed on 8 threads; 1 = calling thread only
});
await foreach (var line in repository.StreamLinesAsync())
    writer.WriteValues(line.Account, line.Line, line.Date, line.Description, line.Amount, line.Balance);
writer.Finish();
```

**Why sorted:** each chunk records the smallest and largest `account` it
contains. A query for one account reads only the one or two chunks that can
contain it. No index is needed, and the file opens in milliseconds.

### 20.2 Read one section, with only the columns you need

```js
import { open } from '@smithsoft-studios/jazmin';

const r = open('statements.jzm');
const lines = [...r.find(
  { account: 'ACC000123' },
  { select: ['date', 'description', 'amount'] },   // other columns are never decoded
)];
r.close();
```

```csharp
using var reader = JazminReader.Open("statements.jzm");
var lines = reader.Find(JazminFilter.Eq("account", "ACC000123"),
        new JazminQueryOptions { Select = ["date", "description", "amount"] })
    .Select(r => new { Date = (DateTime)r["date"]!, Text = (string?)r["description"], Amount = (double?)r["amount"] })
    .ToList();
```

Each column is stored separately inside a chunk. A
query decodes only the columns it filters on and the ones it selects. On a
300-column file, summing 3 columns is about 10× faster than reading
whole rows.

A selective filter is cheap even when it returns whole rows. The other
columns are decoded only for chunks with matching rows, and their text,
decimal, json and binary values only for the matching rows. In Node and the
browser reader, when only a few rows of a chunk match, only their values are
decoded at all (section 9.8). On 2.5M order
lines, returning every column of 2,474 lines for one product takes 344 ms
in Node and 231 ms in .NET.

### 20.3 Stream large results; don't collect them

```js
// Constant memory: one chunk at a time.
let total = 0;
for (const row of r.find({ account: { startsWith: 'ACC00' } }, { select: ['amount'] })) total += row.amount;
```

```csharp
// .NET: typed streaming, straight from the column arrays (no boxing, no row arrays).
var serializer = new JazminSerializer();
await using var stream = File.OpenRead("statements.jzm");
foreach (var line in serializer.DeserializeEnumerable<StatementLine>(stream))
    Process(line);                          // only the properties StatementLine has are decoded
```

`ToList()`, `[...rows]` and `DeserializeObject<List<T>>` hold everything in
memory. That is fine for thousands of rows, but stream instead for millions.

### 20.4 Choose memory or speed first (`priority`)

One setting decides what reading and writing favour where memory and speed
pull apart: how many threads work at once, and how far a scan decodes
ahead. The file written and the rows read are the same whichever you choose.

```js
// JavaScript: 'memory' | 'balanced' (the default) | 'speed'
const reader = open('statements.jzm', { priority: 'speed' });
const writer = new JazminWriter('statements.jzm', { columns, priority: 'memory' });
update('statements.jzm', { insert: rows, priority: 'speed' }); // append() too
```

```csharp
// .NET: JazminPriority.Memory | Balanced (the default) | Speed
using var reader = JazminReader.Open(path, new JazminReadOptions { Priority = JazminPriority.Speed });
using var writer = JazminWriter.Create(path, columns, new JazminWriteOptions { Priority = JazminPriority.Memory });
var settings = new JazminSerializerSettings { Priority = JazminPriority.Memory }; // JazminUpdate, JazminAppend too
```

| | `memory` | `balanced` (default) | `speed` |
|---|---|---|---|
| .NET reads | the calling thread only | up to 4 chunks decoded ahead, about 128 decoded columns in flight | up to 8 chunks ahead, about 1,024 columns in flight |
| .NET writes | the calling thread only | one thread per processor, up to 16 | as balanced: more threads did not write faster |
| Node writes | this thread only | up to 2 worker threads | as balanced: 4 threads were no faster than 2 |
| Node reads | this thread | this thread | the next chunks decompressed on worker threads while rows are built: up to 4, or 2 when a scan decodes more than a quarter of the columns |
| Export shapes over unsorted files (21.5) | batches of 100,000 rows | batches of 100,000 rows | batches of 1,000,000 rows: fewer passes over the file |
| Export shapes across tables (21.6) | linked tables of up to 10,000 rows held; otherwise batches of 2,500 parents | up to 100,000 rows held; batches of 10,000 | up to 1,000,000 rows held; batches of 20,000 |

Measured on 200,000 rows × 300 columns (20 cores; medians of 3 to 5 runs,
each in its own process, the modes taking turns; peak memory of the
process):

| | `memory` | `balanced` | `speed` |
|---|---:|---:|---:|
| .NET: sum 3 columns | 0.76 s, **49 MB** | 0.27 s, 54 MB | **0.19 s**, 65 MB |
| .NET: filter on 2 columns | 0.74 s, **49 MB** | 0.26 s, 54 MB | **0.19 s**, 65 MB |
| .NET: read every row | 2.33 s, 60 MB | 2.29 s, 60 MB | **2.10 s**, 95 MB |
| .NET: write | 11.2 s, **68 MB** | 4.3 s, 79 MB | 4.5 s, 82 MB |
| Node: sum 3 columns (`columnArrays`) | 0.66 s, **125 MB** | 0.66 s, 125 MB | **0.24 s**, 196 MB |
| Node: sum 3 columns (rows) | 0.67 s, **98 MB** | 0.67 s, 98 MB | **0.24 s**, 166 MB |
| Node: filter on 2 columns | 0.70 s, **96 MB** | 0.70 s, 96 MB | **0.23 s**, 162 MB |
| Node: read every row | 4.80 s, **226 MB** | 4.80 s, 226 MB | **4.34 s**, 256 MB |
| Node: write | 19.6 s, **233 MB** | 15.0 s, 257 MB | as balanced |

- **`memory`** suits small servers, and many files read or written at the
  same time: each reader's or writer's threads hold chunks of their own.
  Narrow .NET queries become about 3 times slower. Node reads already use
  only the main thread unless you choose `speed`.
- **`speed`** suits one big job on a machine with memory to spare. Queries
  of a few columns: Node about 2.8 times as fast, .NET about 30% faster.
  Full reads of wide tables: about 10% faster (they decode ahead too, for
  about 30 MB more). In Node, each chunk is decompressed whole even when a
  query needs 3 of its 300 columns, so that work is what the workers take
  over. Workers start from a scan's third chunk, so short scans and lookups
  never pay for them, and only for files with one column group (not
  access-controlled files).
- **Looking up rows by id** costs the same in every mode: it decodes one
  chunk.
- **A thread count you set yourself** (`maxDegreeOfParallelism`,
  `MaxDegreeOfParallelism`) wins over the priority.

```csharp
// The same as Priority = Memory for reads: decode on the calling thread only.
var lean = JazminReader.Open(path, new JazminReadOptions { MaxDegreeOfParallelism = 1 });
```

### 20.5 Keep Node.js memory low

JAZMIN keeps very little alive while it reads: about 11 MB for a full scan of
a 300-column file. Most of a Node process's memory is garbage the engine has
not yet collected. By default, V8 (Node's JavaScript engine) lets
short-lived objects pile up to about 64 MB before it collects them. On a
memory-constrained server, cap that with one Node option:

```bash
node --max-semi-space-size=8 render-statements.js
# or, for any way of starting Node:
NODE_OPTIONS=--max-semi-space-size=8 npm start
```

On the wide benchmark (1,000,000 rows × 300 columns), the option gave these
results, with no measurable slowdown:

| | Default | `--max-semi-space-size=8` |
|---|---:|---:|
| Read every row | 15.9 s, 204 MB | 16.1 s, **98 MB** |
| Sum 3 columns | 3.4 s, 121 MB | 3.2 s, 118 MB |
| Write | 87.1 s, 299 MB | 86.1 s, 302 MB |

Reads that create many objects gain the most. Writes do not gain, because
their memory is not short-lived garbage.

The setting applies to the whole process, so it also helps JSON parsing and
anything else your service does. Smaller values (1–4) collect so often
that full scans ran about 40% slower in our tests, so 8 is a good default.

### 20.6 Open once, query many times

```csharp
using var reader = JazminReader.Open("statements.jzm");   // header only: milliseconds, a few MB
foreach (var account in accountsToRender)
{
    var lines = reader.Find(JazminFilter.Eq("account", account)).ToList();
    await RenderPdfAsync(account, lines);
}
```

A reader is not thread-safe. Use one reader per thread, or open one per
request. Opening is cheap because the column statistics are only loaded for
the columns a query uses, and the chunk directories (one more for each
append) by the first query that needs them. An access key other than the
owner's still reads its own directories when it opens the file, because its
`rowCount` counts only the rows it can see.
To keep readers open across requests, with a new version picked up when the
file changes, see section 20.10.

### 20.7 Look up by a second column

`sortedBy` makes one column fast to look up. For another column you search
by, such as a reference number in a file sorted by account, add a `sorted`
index:

```js
const writer = new JazminWriter('statements.jzm', {
  columns: [
    { name: 'account', type: 'string', nullable: false },
    { name: 'reference', type: 'string', index: 'sorted' },   // unique per line, millions of values
    { name: 'amount', type: 'float' },
  ],
  sortedBy: ['account'],
});
// ... writeRow ...
writer.finish();

const r = open('statements.jzm');
const [line] = r.find({ reference: 'TX-2025-000123456' });   // reads the index directory and one page
```

```csharp
var columns = new[]
{
    new JazminColumn("account", JazminType.String) { Nullable = false },
    new JazminColumn("reference", JazminType.String) { Indexes = [JazminIndexKind.Sorted] },
    new JazminColumn("amount", JazminType.Float),
};
using (var writer = JazminWriter.Create("statements.jzm", columns, new JazminWriteOptions { SortedBy = ["account"] }))
{
    // ... WriteValues ...
}
using var reader = JazminReader.Open("statements.jzm");
var line = reader.Find(JazminFilter.Eq("reference", "TX-2025-000123456")).FirstOrDefault();
```

An index over millions of values is stored in pages, so a
lookup reads only what it needs. These figures cover opening the file and
looking up one value, in Node:

| Rows (unique values) | Index in one piece (before format 1.0) | Index in pages |
|---|---:|---:|
| 1,000,000 | 149 ms, 189 MB, 7.6 MB read | **8.5 ms, 56 MB, 72 KB read** |
| 5,000,000 | 886 ms, 730 MB, 36 MB read | **10.6 ms, 58 MB, 110 KB read** |

Range queries (`gt`, `lt`...) and `startsWith` read only the pages they
span. Each reader keeps at most 8 decoded pages per index.

### 20.8 Memory checklist

| Do | Avoid |
|---|---|
| `sortedBy` on the column you look up by | Counting on an index there: statistics locate it, and the writers leave a `sorted` index on it out |
| `select` the columns you need | Reading whole rows of a wide table |
| Stream with `for…of`, `DeserializeEnumerable`, `await foreach` | `ToList()` / `[...rows]` on millions of rows |
| One reader per thread, reused | Opening the file for every row |
| `priority: 'memory'` (JS) / `Priority = JazminPriority.Memory` (.NET) on very small servers, or with many files open at once (20.4) | Many readers and writers each running their own threads on a 2-core container |
| Node: `--max-semi-space-size=8` on memory-limited servers | Judging memory by the default heap growth (mostly garbage awaiting collection) |

### 20.9 Measure on your own data

```bash
cd js && node bench/wide.js 1000000 300                      # rows, columns
cd dotnet && dotnet run -c Release -f net10.0 --project bench/Jazmin.Benchmarks -- wide 1000000 300
```

Each measurement runs in its own process and reports time and peak memory
(RSS) for JAZMIN and for streamed JSON. The files are kept so you can repeat
single steps.

### 20.10 Readers kept open: `changed()`, `refresh()` and a reader cache

A reader reads the version of the file it opened, however long it stays
open. A dashboard or a published view that keeps its reader can ask whether
the file has changed since, and open the new version:

```js
let board = open('sales.jzm', { key });
// ... later, before serving a page:
const latest = board.refresh();          // board itself when nothing changed
if (latest !== board) {
  board.close();                         // the old reader read its version until now
  board = latest;
}
board.changed();                         // false: the cheap check on its own
```

```csharp
var board = JazminReader.Open("sales.jzm", new JazminReadOptions { Key = key });
var latest = board.Refresh();            // board itself when nothing changed
if (latest != board)
{
    board.Dispose();
    board = latest;
}
```

```rust
let mut board = Reader::open_path_with("sales.jzm", &OpenOptions::key(key))?;
// ... later, before serving a page:
board = board.refresh()?;                // the new version, or the same reader when nothing changed
board.changed()?;                        // false: the cheap check on its own
```

```python
board = jazmin.open("sales.jzm", key=key)
# ... later, before serving a page:
latest = board.refresh()                 # board itself when nothing changed
if latest is not board:
    board.close()                        # the old reader read its version until now
    board = latest
board.changed()                          # False: the cheap check on its own
```

```c
/* C: changed() sets a flag; refresh() gives a new reader, or NULL when nothing changed. */
uint8_t changed = 0;
jazmin_reader_changed(board, &changed, &error);   /* the cheap check on its own */

jazmin_reader *latest = NULL;
jazmin_reader_refresh(board, &latest, &error);
if (latest != NULL) {                              /* NULL: the file had not changed */
    jazmin_reader_free(board);                     /* the old reader read its version until now */
    board = latest;
}
```

```java
JazminReader board = Jazmin.open(Path.of("sales.jzm"), OpenOptions.key(key));
// ... later, before serving a page:
JazminReader latest = board.refresh();   // board itself when nothing changed
if (latest != board) {
    board.close();                       // the old reader read its version until now
    board = latest;
}
board.changed();                         // false: the cheap check on its own
```

- **What counts as a change:** an append (a new version at the end of the
  same file), or a file that `update()`, `compact()`, `rotateKey()` or
  `rotateOwnerKey()` replaced (a new file id), or a file that is gone. So is
  a copy of the same file with another version put in its place, as a
  backup restore or a sync tool does, even when it is the same size. Bytes
  left by an interrupted append are not a change: a new reader would open the
  same version.
- **`changed()` is cheap:** it opens the file and compares its file id, its
  size, its last 44 bytes and the first 16 bytes of its header section (they
  hold its checksum) with what the reader opened. Only a file that
  grew is read further, back to the trailer a new reader would use, and
  only through the bytes added since the last check: while an append is
  being written, or after one was interrupted, each check reads just what
  is new (with 64 MB left by an unfinished append, about 1 ms per check
  instead of 40 to 100 ms). On
  Windows, a file that is open is moved aside before it is replaced, so its
  path is missing for an instant: `changed()` tries again for about 100 ms.
- **`refresh()`** returns a new reader of the new version, opened from the
  same path with the same options (key or password, table, priority), or the
  same reader when nothing changed. The old reader keeps working until you
  close it. If the new version can't be opened (the key was revoked or has
  expired, the file is damaged), `refresh()` throws what `open()` would and
  the old reader is untouched. A password file that was appended to keeps
  its salt, so JavaScript and .NET reuse the key already derived from the
  password rather than derive it again; the Rust core derives it again for
  now.
- A reader opened from a path keeps the key or password it was given until
  it is closed or dropped, to open the next version. A reader opened from
  bytes or a stream has no path: `changed()` and `refresh()` throw
  `JazminValidationError` (.NET and Java `JazminValidationException`, Rust
  `Error::Validation`, C `JAZMIN_VALIDATION`). `openAsync` readers have their
  path.

**One file per tenant: `JazminReaderCache`.** A server that keeps each
customer's data in a file of its own, with a key of its own, would otherwise
open a file on every request. A cache keeps the readers open and leases one
to each request:

```js
import { JazminReaderCache } from '@smithsoft-studios/jazmin';

const readers = new JazminReaderCache({ max: 500 });   // one per process
function invoices(tenant, customer) {
  const lease = readers.open(tenant.file, { key: tenant.key });   // or: using lease = ...
  try {
    return [...lease.reader.find({ customer })];
  } finally {
    lease.release();                    // the reader stays open for the next request
  }
}
// on shutdown: readers.close();
```

```csharp
var readers = new JazminReaderCache(500);   // one per process; thread-safe
List<JazminRow> Invoices(Tenant tenant, string customer)
{
    using var lease = readers.Open(tenant.File, new JazminReadOptions { Key = tenant.Key });
    return lease.Reader.Find(JazminFilter.Eq("customer", customer)).ToList();
}   // the lease is released (lease.Release() does the same); the reader stays open
// on shutdown: readers.Dispose();
```

```rust
let readers = JazminReaderCache::new(500)?;   // one per process; several threads may share it
// per request:
let lease = readers.open(&tenant_file, &OpenOptions::key(&tenant_key))?;
let rows = lease.reader().table(None)?.rows(&Query::default())?;   // read through lease.reader()
// the lease is dropped at the end of the request (lease.release() does the same); the reader stays open
// on shutdown: readers.close();
```

```c
/* C: a cache, a lease per request, and the lease's reader for the read functions. */
jazmin_reader_cache *readers = NULL;
jazmin_reader_cache_new(100, &readers, &error);   /* one per process */
/* per request: */
jazmin_reader_lease *lease = NULL;
jazmin_reader_cache_open(readers, path, key, NULL, NULL, NULL, &lease, &error);
const jazmin_reader *reader = jazmin_reader_cache_lease_reader(lease);
/* ... use reader with jazmin_count, jazmin_query, ... ; do not free it ... */
jazmin_reader_cache_lease_free(lease);            /* the reader stays open for the next request */
/* on shutdown: jazmin_reader_cache_free(readers); */
```

```python
# Python: a cache, and a lease per request used as a context manager.
cache = jazmin.ReaderCache(100)                    # one per process
# per request:
with cache.open(path, key=key) as reader:          # the lease is released at the end of the block
    rows = list(reader)                             # read through the leased reader
# the reader stays open for the next request; cache.close() on shutdown
```

```java
// Java: a cache, and a lease per request with try-with-resources.
JazminReaderCache cache = new JazminReaderCache(100);   // one per process
// per request:
try (JazminReaderLease lease = cache.open(path, OpenOptions.key(key))) {
    long rows = lease.reader().count();                 // read through the leased reader
}   // the lease is released at the end of the block; the reader stays open for the next request
// on shutdown: cache.close();
```

- **Never a stale version:** each `open()` checks an idle cached reader with
  `changed()`. When its file changed, the reader is replaced by `refresh()`
  and the old one closed.
- **A reader in use is never closed or replaced under its user.** A second
  request for the same file and key while the first holds its lease gets a
  reader of its own, closed when that lease is released.
- **Least recently used first:** beyond `max` readers (default 100), the
  least recently used is closed, or, while it is leased, when its lease is
  released.
- **Per key:** a reader is reused only for the same path, key, password,
  unlock token, table and priority. The cache matches them by an HMAC under a
  random secret of its own: no key or password is kept as a map key, and
  nothing is logged.
- **Expiry:** each `open()` checks whether the cached reader's key has
  expired. If it has, the reader is dropped and the file opened again, which
  fails as `open()` would.
- **Locks are per request:** a lock stays open as long as its reader
  (sections 15.7 and 19.6). So a reader whose lease called `unlock()` (.NET
  `Unlock()`) is closed when the lease is released, not kept: the next
  request with the same key gets a reader with every lock closed, and must
  unlock it itself.
- **`clear()`** closes every cached reader (leased ones when their leases are
  released); **`close()`** (.NET `Dispose()`) does the same and refuses
  `open()` from then on.
- **Don't** close a leased reader yourself, or use it after `release()`.

**What a cached reader holds:** the open file, the file's header (schema,
chunk directory), the statistics and index pages its queries have read (at
most 8 pages per index), the file's keys, and the key or password it was
opened with. When its lease is released it lets go of the last chunk it
decoded and of its read buffers, which a large file's chunk makes large:
after a `get()` each, 20 idle readers of 200,000-row files hold 0.2 MB (Node)
and 1.9 MB (.NET), against 6.4 MB and 13.7 MB if they kept them. .NET cached
readers read without a `FileStream` buffer, 64 KB less each.

Measured: 1,000 tenant files of 500 rows, each with its own key, each request
looking up one row by its id (`node bench/tenants.mjs --mode open|cache`,
`dotnet run -c Release -f net10.0 --project bench/Jazmin.Benchmarks -- tenants open|cache`;
5 runs each, the modes taking turns, medians; Windows 11, Node 24.22, .NET
10.0.13):

| | Open the file per request | `JazminReaderCache` |
|---|---:|---:|
| Node: per request | 1.01 ms | **0.46 ms** |
| Node: memory | RSS 87 MB | RSS 196 MB: 73 KB per cached reader |
| .NET: per request | 1.07 ms | **0.83 ms** |
| .NET: memory | working set 50 MB | working set 107 MB: 55 KB per cached reader |

The first request for each file opens it, as without the cache. Cache only
what you read often: with `max` readers open, memory grows by about `max` ×
the figure above, more for files with many chunks or indexes.

---

## 21. Export shapes: nested JSON and XML

A JAZMIN file holds rows. Often you need something else: one entry per
client, with that client's transactions and totals. An **export shape** is a
small JSON template that describes the output you want. You can use the same
shape in JavaScript, .NET and the browser, and get the same result.

**For a chart:** one call picks the columns and gives them the structure the
chart expects. Two lists grouped and sorted alike give Chart.js its labels
and values:

```js
const chart = JSON.parse(toJSON(reader, {
  filter: { amount: { lt: '0' } },
  shape: {
    labels: { $rows: 'category', $groupBy: 'category', $sort: ['category'] },
    data: { $rows: { $sum: 'amount' }, $groupBy: 'category', $sort: ['category'] },
  },
}));
// {"labels":["Dining","Entertainment",…],"data":[-6960.40,-2078.60,…]}
toJSON(reader, { shape: { $rows: { x: 'date', y: 'amount' } } }); // points: [{"x":"2026-01-01T11:00:00.000Z","y":-1115.81},…]
```

A shape sorts by columns, not by totals: sort a chart's bars by size in your
page. **In the browser,** `JazminBrowser.toJSON(reader, { shape })` gives the
same text, and the viewer's Export ▾ → With a shape… checks a shape as you
type it, previews it and exports it (section 24).

- **Checked up front.** A shape that names a column the file does not have,
  or that your key cannot see, is rejected before any data is read. The error
  says where the mistake is, for example
  `Shape at clients[].name: unknown or hidden column 'clientNme'`.
- **Repeated details are written once.** In a group of rows, a column gives
  the first row's value.
- **Memory stays low.** Each list is a query on the file. Only the columns
  the shape uses are decoded, and filters use indexes and statistics.

The full reference is [docs/design/export-shapes.md](design/export-shapes.md).
A file can also carry shapes under names, which the viewer and the tools
offer: section 21.7.

### 21.1 From flat rows to clients with their transactions

The file has one row per transaction:

| client | clientName | address | date | amount |
|---|---|---|---|---|
| C1 | ABC Corp | 10 Test Street | 2025-03-01 | 1000 |
| C2 | Test Ltd | 2 Test Place | 2025-03-02 | 20000 |
| C1 | ABC Corp | 10 Test Street | 2025-03-04 | 250.5 |

```js
import { open, toJSON, toXML, exportFile } from '@smithsoft-studios/jazmin';

const shape = {
  title: { $meta: 'title' },                       // a metadata member of the file
  clients: {
    $rows: {
      id: 'client',                                // a column: in a group, the first row's value
      name: 'clientName',
      address: 'address',
      balance: { $sum: 'amount' },                 // totals over the group's rows
      lines: { $count: true },
      transactions: { $rows: { date: 'date', amount: 'amount' }, $sort: ['date'], $xmlItem: 'transaction' },
    },
    $groupBy: 'client',                            // one entry per client
    $xmlItem: 'client',
  },
  total: { $sum: 'amount' },
};

const reader = open('statements.jzm');
console.log(toJSON(reader, { shape, pretty: true }));
exportFile(reader, 'xml', 'statements.xml', { shape });                         // streamed to disk
console.log(toJSON(reader, { shape, filter: { client: 'C1' } }));               // one client only
```

```csharp
using Jazmin.Formats;

var shape = JazminShape.Parse(File.ReadAllText("statement-shape.json"));       // the same JSON as above
using var reader = JazminReader.Open("statements.jzm");
shape.Validate(reader);                                                         // optional: fail early
Console.WriteLine(shape.ToJson(reader, indented: true));
using (var xml = File.CreateText("statements.xml")) shape.WriteXml(reader, xml); // streamed to disk
Console.WriteLine(shape.ToJson(reader, JazminFilter.Eq("client", "C1")));      // one client only
```

JSON output:

```json
{
  "title": "March statements",
  "clients": [
    { "id": "C1", "name": "ABC Corp", "address": "10 Test Street", "balance": 1250.5, "lines": 2,
      "transactions": [ { "date": "2025-03-01T00:00:00.000Z", "amount": 1000 },
                        { "date": "2025-03-04T00:00:00.000Z", "amount": 250.5 } ] },
    { "id": "C2", "name": "Test Ltd", "address": "2 Test Place", "balance": 20000, "lines": 1,
      "transactions": [ { "date": "2025-03-02T00:00:00.000Z", "amount": 20000 } ] }
  ],
  "total": 21250.5
}
```

XML output: members become elements, and list items use `$xmlItem`.

```xml
<export>
  <title>March statements</title>
  <clients>
    <client>
      <id>C1</id>
      <name>ABC Corp</name>
      ...
      <transactions>
        <transaction><date>2025-03-01T00:00:00.000Z</date><amount>1000</amount></transaction>
        ...
```

### 21.2 What a shape can contain

| In the shape | Gives | Where |
|---|---|---|
| `"column"` | The column's value. In a set of rows, the first row's value | anywhere |
| `12`, `true`, `null` | That literal | anywhere |
| `{ "$value": "text" }` | A constant, which can be any JSON (use it for literal text) | anywhere |
| `{ "$meta": "title" }` | A metadata member of the file | anywhere |
| `{ ... }` | A nested object | anywhere |
| `{ "$count": true }` | Number of rows | in a set |
| `{ "$sum": "c" }`, `{ "$min": "c" }`, `{ "$max": "c" }` | Total, smallest, largest (null if there are no values) | in a set |
| `{ "$rows": ... }` | A list | in a set |
| `{ "$from": "table", "$on": { ... }, "$rows": ... }` | A list of rows from another table, linked to this row (21.6) | anywhere |
| `{ "$from": "table", "$on": { ... }, "$one": ... }` | The linked rows as one set: their first values and totals (21.6) | anywhere |

A **set** is the whole file (or the export's `filter`), or a group of a
`$groupBy` list. Inside a list without `$groupBy`, each item is **one row**,
so aggregates and nested lists are not allowed there.

List options:

| Option | Meaning |
|---|---|
| `$filter` | Only rows matching this filter (section 8). The filters of enclosing lists and groups apply too |
| `$groupBy` | One item per distinct value (or combination, given an array of columns), in order of first appearance. Decimals are equal by value: `1`, `1.0` and `1.00` are one group, shown as its first row wrote it |
| `$sort` | For example `["-amount", "date"]` (`-` means descending; nulls come first) |
| `$limit` | At most this many items |
| `$xmlItem` | XML element name of each item (default `item`) |

Sums of `int` and `decimal` columns are exact, even beyond 2^53. A decimal
sum keeps the largest number of decimals among its inputs.

### 21.3 Typical shapes

**Statement header, plus lines.** Export one client's statement with a
filter. The header values come from the first line:

```json
{ "client": "client", "name": "clientName", "address": "address",
  "lines": { "$rows": { "date": "date", "description": "description", "amount": "amount" } },
  "balance": { "$sum": "amount" } }
```

```js
toJSON(reader, { shape, filter: { client: 'C1' } });
```

**Distinct values,** such as a list of countries:

```json
{ "countries": { "$rows": "country", "$groupBy": "country", "$sort": ["country"] } }
```

**Top N per group:**

```json
{ "$rows": { "client": "client", "largest": { "$rows": "amount", "$sort": ["-amount"], "$limit": 3 } },
  "$groupBy": "client" }
```

**Two levels of grouping,** for example totals per client and month (store
the month as its own column):

```json
{ "$rows": { "client": "client",
             "months": { "$rows": { "month": "month", "total": { "$sum": "amount" } }, "$groupBy": "month" } },
  "$groupBy": "client" }
```

### 21.4 Describe the output with JSON Schema

Give consumers a standard JSON Schema (draft 2020-12) of the export. It
lists each member's type, and whether it can be null, from the column
definitions:

```js
import { shapeSchema } from '@smithsoft-studios/jazmin';
fs.writeFileSync('statement.schema.json', JSON.stringify(shapeSchema(reader, shape), null, 2));
```

```csharp
File.WriteAllText("statement.schema.json", shape.ToJsonSchema(reader).ToJsonString(new() { WriteIndented = true }));
```

```python
import json
json.dump(reader.shape_schema(shape), open("statement.schema.json", "w"), indent=2)
```

```c
/* C: the schema as JSON text in a buffer; free it with jazmin_buffer_free. */
jazmin_shape_schema(reader, shape_json, &buffer, &error);
```

```java
// Java: the schema as parsed JSON (a Map).
Map<String, Object> schema = reader.shapeSchema(shape);
```

The name of a shape saved in the file works in place of `shape`, as it does for the export itself: JavaScript and
.NET take it where `shape` goes, Python's `shape_schema` and C's `jazmin_saved_shape_schema(reader, name, …)` and
Java's `savedShapeSchema(name)` take the name. No row is read.

### 21.5 Keep large exports fast and small

- **Sort the file by the column you group by** (`sortedBy: ['client']`).
  Groups then arrive one after another, and one pass writes each group as
  soon as it is complete. That pass holds only one group's rows. On 1M
  transactions for 10,000 clients, with nested lines, the export takes
  1.9 s with a 147 MB peak in Node, and 1.6-1.8 s with a 69 MB peak in .NET.
- **Without that sort,** groups whose items use only first values and
  totals still take one pass, and memory grows with the number of groups.
  Groups with nested lists are collected in batches of 100,000 rows, one
  pass over the file per batch. The same 1M-row export then takes 9.1 s
  (about 330 MB peak) in Node, and 9.4 s (116-132 MB) in .NET.
  - **With `priority: 'speed'`** on the reader (section 20.4), a batch holds
    1,000,000 rows: 4.0 s (559 MB) in Node, 5.3 s (381 MB) in .NET.
  - Measured on 8 October 2026, on a machine busier than for the other
    figures in this guide.
- **`$sort` holds its list in memory before writing.** For very large lists,
  rely on the file's own order instead.
- **Stream to disk** with `exportFile` (JS) or `WriteJson` / `WriteXml`
  (.NET) instead of building a string.

### 21.6 Nest rows from other tables

In a file with several tables (section 23), a list can take its rows from
**another table**, linked to the row it is written for. One shape then
nests each customer's orders, each order's lines, and each line's product:

```json
{ "$rows": {
    "id": "id", "name": "name",
    "orders": { "$from": "orders", "$on": { "customer_id": "id" },
      "$rows": { "id": "id", "placed": "placed", "total": "total",
        "lines": { "$from": "order_lines", "$on": { "customer_id": "customer_id", "order_id": "id" },
          "$rows": { "line": "line", "quantity": "quantity", "amount": "amount",
            "product": { "$from": "products", "$on": { "sku": "sku" }, "$one": { "name": "name", "price": "price" } } } },
        "lineCount": { "$from": "order_lines", "$on": { "customer_id": "customer_id", "order_id": "id" }, "$one": { "$count": true } } } } } }
```

```js
const customers = open('shop.jzm');                       // the first table: customers
toJSON(customers, { shape, filter: { id: 4242 } });        // one customer, with all their details
exportFile(customers, 'json', 'shop.json', { shape });     // every customer, streamed to disk
```

```csharp
var shape = JazminShape.Parse(File.ReadAllText("customer-shape.json"));   // the same JSON as above
using var customers = JazminReader.Open("shop.jzm");
Console.WriteLine(shape.ToJson(customers, JazminFilter.Eq("id", 4242L))); // one customer
using (var output = File.Create("shop.json")) shape.WriteJson(customers, output);
```

| In the shape | Meaning |
|---|---|
| `$from` | The table the rows come from. Inside the list, column names are that table's |
| `$on` | Pairs `{ linked column: column of the row it is written for }`. Rows are linked when every pair is equal, as in filters: decimals by value, and a null links nothing. Paired columns have the same type |
| `$rows` | A list of the linked rows, in the linked table's order unless `$sort` says otherwise. `$filter` (the linked table's columns), `$groupBy`, `$sort`, `$limit` and `$xmlItem` work as on other lists. Unlike other lists, it is allowed in a one-row item: that is how a row's details nest |
| `$one` | The linked rows as one set: a column gives the first linked row's value, and totals cover all of them. `null` when nothing is linked (in XML, omitted) |

- **The export's `filter`** applies to the reader's own table, so the
  filter above picks the customer, and the links follow.
- **Only the columns the shape uses** are read from each table.
- **Shared files:** each linked table is read with the same key, so a key
  sees only its partitions and column groups in every table.
- **Checked up front,** as any shape: an unknown table, an unknown or hidden
  column, or paired columns of different types are named before any data is
  read.

**Keep linked exports fast and small: sort each linked table by its link.**
When a linked table is sorted by the columns of its link, and its parents
come in that order, the libraries read it once, front to back, in step with
its parents, and hold only the current parent's rows. The parents come in
that order when the parent table is sorted by the columns they pair with,
and their list has no `$sort`. For the shape above:

```js
tables: [
  { name: 'customers', columns: customerColumns, sortedBy: ['id'] },
  { name: 'products', columns: productColumns, sortedBy: ['sku'] },
  { name: 'orders', columns: orderColumns, sortedBy: ['customer_id', 'id'] },
  { name: 'order_lines', columns: lineColumns, sortedBy: ['customer_id', 'order_id', 'line'] },
]
```

The lines are linked on both `customer_id` and `order_id`. Orders arrive
sorted by `customer_id, id`, so lines sorted by `customer_id, order_id`
follow them.

- **Small linked tables,** such as products, are read once and kept by key:
  up to 10,000 rows with priority `memory`, 100,000 by default, and
  1,000,000 with `speed` (section 20.4).
- **Otherwise,** parents are written in batches (2,500 with `memory`, 10,000
  by default, 20,000 with `speed`). Each batch fetches its linked rows with
  one query per link. When those rows lie scattered, each batch reads about
  the whole linked table, so larger batches are faster and hold more rows.

Measured on 100,000 customers, 1,000,000 orders and 2,498,976 lines, with
the shape above (360 MB of JSON). Exporting the three tables one by one,
with the same columns, takes 2.6 s (70 MB) in .NET and 4.8 s (200 MB) in
Node.

| File | .NET | Node |
|---|---|---|
| Sorted by the links, as above | 4.5 s, 84 MB | 7.2 s, 220 MB |
| The same, one customer / 1,000 customers | 0.17 s / 0.44 s | 0.08 s / 0.13 s |
| Orders and lines in time order (batches), by default | 19 s, 238 MB | 27 s, 578 MB |
| The same with priority `memory` | 37 s, 100 MB | 64 s, 364 MB |

### 21.7 Save shapes in the file

A file can carry its own export shapes, each under a name. Whoever opens it can then export "Monthly totals" without
writing the shape again: the viewer lists the shapes under Export ▾, the
command-line tool takes `--shape "Monthly totals"`, and your code passes the
name where it would pass a shape.

```js
write('statement.jzm', rows, {
  columns, key,
  shapes: [
    { name: 'Monthly totals', description: 'Spending per category', default: true, shape: totals },
    { name: 'Fees', table: 'fees', shape: { $rows: { date: 'date', fee: 'amount' } } },
  ],
});
const reader = open('statement.jzm', { key });
reader.shapes;                                  // [{ name: 'Fees', table: 'fees', … }, { name: 'Monthly totals', default: true, … }]
toJSON(reader, { shape: 'Monthly totals' });   // the saved shape, run on its own table
shapeSchema(reader, 'Monthly totals');
update('statement.jzm', { key, addShapes: [{ name: 'Fees', table: 'fees', shape: fees }], removeShapes: ['Old'] }); // append() too
```

```csharp
var totals = new JazminSavedShape("Monthly totals", JsonNode.Parse(totalsJson)!.AsObject()) { Description = "Spending per category", IsDefault = true };
using (var writer = JazminWriter.Create("statement.jzm", columns, new JazminWriteOptions { Key = key, Shapes = [totals] })) { /* rows */ }
using var reader = JazminReader.Open("statement.jzm", new JazminReadOptions { Key = key });
var names = reader.Shapes.Select(s => s.Name);
var json = JazminShape.FromFile(reader, "Monthly totals").ToJson(reader);
JazminFile.Update("statement.jzm", new JazminUpdate { Key = key, AddShapes = [fees], RemoveShapes = ["Old"] }); // JazminAppend too
```

- **What a saved shape has:** a `name` (up to 200 characters, unique in the
  file), the `shape`, and optionally a `description`, `default` (offered
  first; one per group) and `table` (the table it reads; the first table
  when left out). A saved shape runs on its own table whichever table your
  reader reads; a filter applies to that table's rows.
- **It stays with the file:** append, update, compaction and key rotation
  keep it. `addShapes` replaces a shape of the same name; `removeShapes`
  removes shapes by name. Saved shapes are encrypted with the file, like
  embedded files.
- **Checked when saved,** like any shape: a mistake is named before anything
  is written, for example
  `Saved shape 'Fees': Shape at shape[].fee: unknown or hidden column 'amont'`.

**Shared files: each key sees only the shapes it can use.** A shape's text
names columns, and a key isn't told the names of columns it can't see. So:

- **`groups` says which keys see a shape,** as for embedded files
  (section 19): `'*'` (everyone, the default), partition names, or named
  file groups that grants list in `files`.
- **Every key that would see a shape must see every column it uses,** in
  every table it reads. Otherwise the file isn't written:
  `Saved shape 'Balances' doesn't fit access key 3f2a9c… (Bob), which sees it (a shape for everyone): Shape at shape[].balance: unknown or hidden column 'balance'`.
  A later grant that would show the shape to such a key is refused the same
  way, whatever the order of the grants. (1.8.2 and earlier could accept
  such a shape when a key that sees every column was listed before a key
  limited to the ordinary column group; 1.8.3 and 1.7.6 refuse it.) Save such
  a shape for the keys that see the column, for example
  `groups: ['finance']`, with `files: ['finance']` in their grants.
- **Readers list only the shapes their key can use,** so different people
  see different shapes in the same file.

**Older versions** (1.0 to 1.4) read files with saved shapes as before; they
don't list the shapes, and when they append to, update or compact such a
file, the shapes are left out.

---

## 22. Async: servers and streaming sources

Every read and write API has an async form. Use it when:

- **A server handles other requests** while one of them scans a file (a PDF
  renderer, an API). The async forms never hold up the event loop (Node) or
  a request thread (.NET) for the length of a scan.
- **Rows come from an async source,** such as a database cursor, a message
  queue or a network stream. The async writers take them directly.

The results are exactly the same as the synchronous APIs: the same rows, in
the same order.

### 22.1 Reading

```js
import { openAsync } from '@smithsoft-studios/jazmin';

const reader = await openAsync('statements.jzm');            // header read with non-blocking reads
for await (const line of reader.findAsync({ account: 'ACC000123' }, { select: ['date', 'amount'] })) {
  await renderLine(line);                                     // other requests are served meanwhile
}

// Fastest: one array per chunk - the cost of async iteration is paid per chunk, not per row.
let total = 0;
for await (const lines of reader.findBatchesAsync({ amount: { gt: 0 } }, { select: ['amount'] })) {
  for (const line of lines) total += line.amount;
}
reader.close();
```

```csharp
using var reader = await JazminReader.OpenAsync("statements.jzm", cancellationToken: ct);
await foreach (var line in reader.FindAsync(JazminFilter.Eq("account", "ACC000123"), cancellationToken: ct))
    await RenderLineAsync(line);

await foreach (var item in reader.QueryAsync<StatementLine>(l => l.Amount > 0, cancellationToken: ct))
    Process(item);

var serializer = new JazminSerializer();
await using var stream = File.OpenRead("statements.jzm");
await foreach (var item in serializer.DeserializeAsyncEnumerable<StatementLine>(stream, ct))
    Process(item);
```

How it works:

- **JavaScript.** Chunks are read with non-blocking reads, two ahead of the
  decoding. Between chunks, the event loop runs timers and other requests.
  Decoding itself still runs on the main thread, one chunk at a time, which
  takes milliseconds.
- **.NET.** Rows are read and decoded on a thread-pool thread, 512 at a
  time, while you await. Your thread is free in the meantime. Nothing runs
  between batches, so you can use the same reader inside the loop, for
  example for a lookup. Cancellation stops the query between batches.

On a 300,000-row file, reading every row took 287 ms with `findAsync`,
against 252 ms with `find`. Summing two of 41 columns took 123 ms with
`findAsync` and 75 ms with `findBatchesAsync`, the same as `find` (78 ms).

Run one async query at a time per reader. To read in parallel, open the
file once per task, which is cheap.

**Progress and Stop** (1.7). A long read can say how far it has got and be
stopped, as the browser reader can. In JavaScript, pass `onProgress`, which
is called after each chunk with `{ done, total, matches }` (chunks read and
planned, matching rows so far), and `signal`, an `AbortSignal` that stops the
read before its next chunk. `count`, `countAsync`, `find`, `findAsync`,
`findBatchesAsync`, `columnArrays`, `explain({ analyze: true })` and the
exports (`exportFile`, `exportString`, without a shape) take both. In .NET,
`JazminQueryOptions.Progress` (an `IProgress<JazminReadProgress>`) and
`JazminQueryOptions.CancellationToken` do the same for `Find`, `FindAsync`
and `Explain(filter, true, options)`, and `Count` and `CountAsync` take both
as arguments. A read that indexes or statistics answer without reading a
chunk reports nothing.

```js
const stop = new AbortController();                          // stopButton.onclick = () => stop.abort();
const started = performance.now();
const matches = await reader.countAsync({ city: 'Durban' }, {
  signal: stop.signal,
  onProgress: ({ done, total, matches }) => {
    const ms = performance.now() - started;
    const left = (ms / done) * (total - done);                 // time left, from the speed so far
    showProgress(done / total, `${matches.toLocaleString()} so far, about ${Math.ceil(left / 1000)} s left`);
  },
});
```

```csharp
using var stop = new CancellationTokenSource();              // stopButton.Click += (_, _) => stop.Cancel();
var started = Stopwatch.StartNew();
var progress = new Progress<JazminReadProgress>(p =>
{
    var left = started.Elapsed / p.Done * (p.Total - p.Done);  // time left, from the speed so far
    ShowProgress((double)p.Done / p.Total, $"{p.Matches:N0} so far, about {Math.Ceiling(left.TotalSeconds)} s left");
});
var matches = await reader.CountAsync(JazminFilter.Eq("city", "Durban"), progress, stop.Token);
var rows = reader.Find(filter, new JazminQueryOptions { Progress = progress, CancellationToken = stop.Token });
```

A stopped read throws (or rejects with) the signal's reason, an
`AbortError`; in .NET, an `OperationCanceledException`. Use the async forms when something else must be able to stop
the read: `count` and `find` hold the thread until they finish, so only
`onProgress` itself could abort them. Without the two options, reads take the
same time as before.

### 22.2 Writing from async sources

```js
import { writeAsync, JazminWriter } from '@smithsoft-studios/jazmin';

// A database cursor, a stream... (columns are required: an async source cannot be read twice to infer them)
await writeAsync('statements.jzm', db.cursor('SELECT ...'), { columns, sortedBy: ['account'] });

// Or with a writer, mixing sources:
const writer = new JazminWriter('statements.jzm', { columns, sortedBy: ['account'] });
await writer.writeRowsAsync(firstSource);
await writer.writeRowsAsync(secondSource);
await writer.finishAsync();
```

```csharp
await using (var writer = JazminWriter.Create("statements.jzm", columns, new JazminWriteOptions { SortedBy = ["account"] }))
{
    await writer.WriteValuesAsync(ReadFromDatabaseAsync(ct), ct);   // IAsyncEnumerable<object?[]>
}                                                                  // DisposeAsync finishes the file

await new JazminSerializer().SerializeAsync(stream, repository.StreamLinesAsync(ct), ct);  // IAsyncEnumerable<T>
```

While chunks are being compressed on worker threads, the async writers
await them instead of blocking. Node also gets the event loop back after
every chunk, even when the rows come from a plain array.

## 23. Several tables in one file

A file can hold several tables, like the sheets of a workbook. Use this when
details repeat. In a statement file, for example, each client's name and
address would otherwise sit on every transaction row. With two tables,
`clients` holds those details once, and `transactions` refers to them by
`clientId`. The design is in
[docs/design/several-tables.md](design/several-tables.md).

### 23.1 Writing

Declare the tables, then write them one after another. Only the current
table's chunk is in memory, however many tables there are.

```js
import { JazminWriter, write } from '@smithsoft-studios/jazmin';

const writer = new JazminWriter('statements.jzm', {
  tables: [
    // Small chunks suit a table looked up by key: a lookup decodes one chunk.
    { name: 'clients', columns: clientColumns, sortedBy: ['clientId'], chunkRows: 256 },
    { name: 'transactions', columns: transactionColumns, sortedBy: ['clientId', 'date'], chunkRows: 1024 },
  ],
});
writer.writeRows(clients);              // rows go to the first table
writer.startTable('transactions');      // then to this one
writer.writeRows(transactions);
writer.finish();

// The same in one call, with the rows of each table by name:
write('statements.jzm', { clients, transactions }, { tables: [/* as above */] });
```

```csharp
using var writer = JazminWriter.Create("statements.jzm", new JazminWriteOptions
{
    Tables =
    [
        new JazminTable("clients", clientColumns) { SortedBy = ["clientId"], ChunkRows = 256 },
        new JazminTable("transactions", transactionColumns) { SortedBy = ["clientId", "date"], ChunkRows = 1024 },
    ],
});
foreach (var c in clients) writer.WriteRow(c);
writer.StartTable("transactions");
foreach (var t in transactions) writer.WriteRow(t);
writer.Finish();
```

**Typed, in one call (.NET).** When your rows are plain objects,
`JazminConvert.SerializeObjects` (or `JazminSerializer.Serialize(stream | path,
…)`) writes every table in one call — the multi-table mirror of
`SerializeObject` (section 6.1). Each dictionary value is one table's rows:
a typed `IEnumerable<TRow>` or a single object (mapped like `SerializeObject`,
honouring `[JazminProperty]`, `[JazminIndex]`, converters and the naming
strategy), or untyped dictionary rows. The dictionary's order is the table
order; an empty typed collection still writes its table and columns. The key or
password and the other settings apply to the whole file. This mirrors Python's
`write(file, rows={ 'clients': clients, 'transactions': transactions })` and
JavaScript's `write(target, { clients, transactions })`.

```csharp
byte[] bytes = JazminConvert.SerializeObjects(new Dictionary<string, object>
{
    ["clients"] = clients,            // IEnumerable<Client>
    ["transactions"] = transactions,  // IEnumerable<Transaction>
});
// Or straight to a file, and with file-wide settings (a password here):
new JazminSerializer(new JazminSerializerSettings { Password = pw })
    .Serialize("statements.jzm", new Dictionary<string, object> { ["clients"] = clients, ["transactions"] = transactions });
```

- **Each table** has its own `columns` (with indexes), `sortedBy`,
  `chunkRows` and `chunkBytes`. In access-controlled files it also has its
  own `partitionBy` and `columnGroups`.
- **Shared by the file:** the key or password, codec, metadata, embedded
  files and grants.
- **Order:** the file lists the tables in the order you declared them.
  `startTable` can take them in any order, each once. A table you never start
  is written empty.

### 23.2 Reading

A reader shows one table: the first, unless you name another.
`openTable` reads another table of the same file without opening it again,
so it reuses the keys and checks already done.

```js
const clients = open('statements.jzm', { key });               // the first table
clients.tables;                                                 // ['clients', 'transactions']
const transactions = clients.openTable('transactions');        // or open(..., { key, table: 'transactions' })

const client = [...clients.find({ clientId: 'C00042' })][0];
const lines = [...transactions.find({ clientId: 'C00042' })];
transactions.close();
clients.close();                                                // the file closes with the last reader
```

```csharp
using var clients = JazminReader.Open("statements.jzm", new JazminReadOptions { Key = key });
using var transactions = clients.OpenTable("transactions");     // or Table = "transactions" in the options
var client = clients.Find(JazminFilter.Eq("clientId", "C00042")).Single();
var lines = transactions.Find(JazminFilter.Eq("clientId", "C00042")).ToList();
```

**With LINQ (.NET).** Each table has its own `AsQueryable<T>()` (section
8.3). Lambda (method) syntax and query syntax both work, and the reader runs
the filter, the columns and the order it can:

```csharp
var camel = new JazminSerializerSettings { NamingStrategy = JazminNamingStrategy.CamelCase }; // ClientId -> clientId
var clientRows = clients.AsQueryable<Client>(camel);
var transactionRows = transactions.AsQueryable<Transaction>(camel);

string name = clientRows.Where(c => c.ClientId == "C00042").Select(c => c.Name).Single();   // reads 2 columns
var amounts = (from t in transactionRows
               where t.ClientId == "C00042"
               select t.Amount).ToList();                                                    // the same in query syntax

// Two tables: filter each in its reader, then join the results in memory.
var ids = clientRows.Where(c => c.Name.StartsWith("A")).Select(c => c.ClientId).ToList();
var theirs = transactionRows.Where(t => ids.Contains(t.ClientId)).ToList();                 // an `in` filter
```

A LINQ `Join` or `GroupBy` across tables runs in memory, as LINQ to
Objects, and reads only the columns the query uses of each table. A
sub-query per row (`clients.Select(c => transactions.Where(t => t.ClientId
== c.ClientId)...)`) is read once (section 8.3). For nested
output (each client with their transactions), use an export shape with
`$from` (section 21.6): it reads each table once when they are sorted by the
link.

**In the browser:** the .NET library runs in Blazor
WebAssembly, LINQ included, on unencrypted files ([dotnet/samples/Jazmin.Blazor](../dotnet/samples/Jazmin.Blazor)):
.NET in the browser has no AES-GCM or ECDSA, which locked and shared files
need. In JavaScript, the readers take filters, and arrow functions join and
group what they return: the from-disk sample's several-tables demo shows the
same queries both ways.

### 23.3 Access control across tables

Partition names and column-group names are shared by every table of a file.
A key granted client `C1` therefore sees `C1`'s rows in every table
partitioned by client: access follows the link.

```js
new JazminWriter('statements.jzm', {
  key: owner,
  access: { grants: [{ key: bob, rows: ['C1'], columns: '*' }] },
  tables: [
    { name: 'clients', columns: clientColumns, partitionBy: 'clientId', columnGroups: { contact: ['email', 'phone'] } },
    { name: 'transactions', columns: transactionColumns, partitionBy: 'clientId' },
    { name: 'rates', columns: rateColumns },     // no partitionBy: one partition, named '*'
  ],
});
```

A table without `partitionBy`, such as a lookup table of exchange rates, has
one partition named `*`. A grant of `rows: '*'` covers it; a grant of
`rows: ['C1']` does not. To share such a table, add `'*'` to the grant:
`rows: ['C1', '*']`.

### 23.4 Changing one table

`append`, `update` and `compact` take a `table` option (.NET: `Table`); the
default is the first table. Only that table's rows change.

- **An append** writes new sections for that table only. The other tables
  stay exactly as they are.
- **A full rewrite** (`update`, `compact`, granting or revoking) copies the
  other tables into the new version, because every new version gets fresh
  secrets.

```js
append('statements.jzm', { key, table: 'transactions', insert: newLines });
update('statements.jzm', { key, table: 'clients', upsert: [changedClient], keyColumns: ['clientId'] });
```

### 23.5 Adding, removing and renaming tables

`update()` (and `compact()`) changes the tables of an existing file in one rewrite that keeps everything else:

```js
update('statements.jzm', { key,
  addTables: [{ name: 'payments', columns: paymentColumns, sortedBy: ['clientId', 'date'], partitionBy: 'clientId', rows: payments }],
  removeTables: ['old'],
  renameTables: { tx: 'transactions' },
});
```

```csharp
JazminFile.Update("statements.jzm", new JazminUpdate
{
    Key = owner,
    AddTables = [new JazminAddedTable(new JazminTable("payments", paymentColumns) { SortedBy = ["clientId", "date"], PartitionBy = "clientId" }, payments)],
    RemoveTables = ["old"],
    RenameTables = new Dictionary<string, string> { ["tx"] = "transactions" },
});
```

- **Rows** of an added table can be any iterable (an array, or a generator reading another file); they are read once
  and never all held. With `sortedBy`, they are put in that order within the memory budget (16.1).
- **Shared files:** a table partitioned by the same column uses the same partition names, so access follows: a key
  granted client `C1` sees `C1`'s rows in the new table with no change to its grant (23.3).
- **Saved shapes and the document's edits** follow a rename. A table they read can't be removed until they go too (the
  error names them). Ones that read "the first table" keep reading the same table, named.
- **A file's single unnamed table** (written without `tables`) is named first: `renameTables: { '': 'clients' }`.

Measured on a 1,000,000-row file (`npm run bench:layout`, three runs each): adding a 200,000-row table took 2.0–2.2 s
in JavaScript and 2.1–2.5 s in .NET, against 1.8–1.9 s and 1.8–2.2 s for the same rewrite without it, with about the
same peak memory (242–259 MB; 109–111 MB). Sorting its rows on the way in took 2.5–2.6 s and 2.6–2.7 s.

### 23.6 Links between tables

Say once how the tables refer to each other, and every tool knows: a viewer can show a client's transactions from the
client's row, queries can follow the link, and the file can check that every row finds what it refers to.

```js
write('statements.jzm', { clients, transactions }, { tables, links: [
  { name: 'client', from: { table: 'transactions', columns: ['clientId'] }, to: { table: 'clients', columns: ['clientId'] } },
] });
update('statements.jzm', { key, links: [...] });   // replace them ([] for none)

const r = open('statements.jzm', { key });
r.links;                                            // the declared links
r.checkLinks();
// [{ name: 'client', rows: 300000, empty: 0, missing: 2, examples: [['C0999'], ['C1203']], duplicateTargets: 0, method: 'merge' }]
```

```csharp
var options = new JazminWriteOptions { Tables = tables, Links = [new JazminLink("client",
    new JazminLinkSide("transactions", ["clientId"]), new JazminLinkSide("clients", ["clientId"]))] };
var checks = reader.CheckLinks();   // Rows, Empty, Missing, Examples, DuplicateTargets, Method
```

```python
jazmin.write("statements.jzm", tables=tables, rows=rows, links=[
    {"name": "client", "from": {"table": "transactions", "columns": ["clientId"]}, "to": {"table": "clients", "columns": ["clientId"]}},
])
with jazmin.open("statements.jzm") as r:
    r.links                                         # the declared links
    r.check_links(limit=10)                         # [{"name": "client", "rows": ..., "missing": ..., "method": "merge", ...}]
```

```rust
let options = WriteOptions { links: Some(vec![Link { name: "client".into(),
    from: LinkSide { table: "transactions".into(), columns: vec!["clientId".into()] },
    to: LinkSide { table: "clients".into(), columns: vec!["clientId".into()] } }]), ..WriteOptions::default() };
let checks = Reader::open_path("statements.jzm")?.check_links(10)?;   // rows, empty, missing, examples, method
```

- **Kept in the file's metadata** (`jazmin.links`): names, tables and columns only, never values. Every key can read
  them. No format change: older readers ignore them.
- **Checked when written:** the tables and columns exist and their types are equal. Whether a target value repeats (a
  link should find one row) is what `checkLinks` reports.
- **Renaming a table** renames it in the links; **removing** one that a link uses is refused unless the links change too.
- **`checkLinks`** reads only the link columns. `missing` counts rows whose link finds nothing, `empty` rows with no
  value to link by, `duplicateTargets` target values that repeat; `examples` shows the first few. A key sees only its own
  rows, so a shared file is checked as that key sees it.
- **Python and the Rust core** (`check_links`): the same answers (`spec/fixtures/links/links.json` holds the
  checks every library's file gives). Tables in a file shared with access keys, read a partition at a time, and tables
  with a text order of their own are checked with the target's keys held (`"hash"`), where the JavaScript and .NET
  libraries may walk them side by side. The same 1,000,000 orders: side by side 112–124 ms and 4 MB, held 183–199 ms
  and 7 MB (Python, each run in its own process, five runs; the JavaScript library on the same files 97–106 ms and
  27–30 MB, 188–198 ms and 30–31 MB).
- **Speed:** when both tables are sorted by the link columns they are walked side by side (`method: 'merge'`), holding
  almost nothing; otherwise the target table's values are held (`'hash'`). For 1,000,000 orders linked to 50,000
  customers (`npm run bench:links`, three runs each, each in its own process): side by side 0.13–0.14 s and 16 MB in
  JavaScript, 0.17–0.19 s in .NET; held 0.24–0.26 s and 19 MB in JavaScript, 0.15–0.17 s in .NET.

### 23.7 Changing several tables at once

One `update()` (or `compact()`) can change rows in several tables: the options you know change the main table
(`table`), and `tables` gives the others theirs, in the same rewrite. With `set` and `where`, the rows a filter matches
get new column values. Together they re-key across tables: a client's number changed in every table that refers to it.

```js
const result = update('statements.jzm', { key,
  table: 'clients', set: { clientId: 'C0999' }, where: { clientId: 'C0123' },
  tables: { transactions: { set: { clientId: 'C0999' }, where: { clientId: 'C0123' } } },
});
// { rowCount: 50000, inserted: 0, updated: 1, deleted: 0,
//   tables: { clients: { rowCount: 50000, updated: 1, ... }, transactions: { rowCount: 1000000, updated: 20, ... } } }
reader.checkLinks(); // missing: 0 - the link still holds (23.6)
```

```csharp
var change = new JazminTableChanges { Set = new Dictionary<string, object?> { ["clientId"] = "C0999" }, Where = JazminFilter.Eq("clientId", "C0123") };
var result = JazminFile.Update("statements.jzm", new JazminUpdate
{
    Key = key, Tables = new Dictionary<string, JazminTableChanges> { ["clients"] = change, ["transactions"] = change },
});
// result.Tables["transactions"].Updated == 20
```

- **Each table** in `tables` takes `insert`, `upsert` with `keyColumns`, `delete`, `set` with `where`, `indexes` and
  `sortedBy`, as the main table does. A table not named is copied as it is. Name a table in one place only.
- **Names:** `tables` names a table as the file has it now, even while `renameTables` renames it; the result's
  `tables` uses the names afterwards, and lists the main table too. A table being added gets its rows in `addTables`.
- **In one table:** deletes go first, upserted rows replace whole rows, then `set` changes the rest that `where`
  matches; inserted rows are written as given. `where: {}` (.NET: `JazminFilter.And()`) matches every row. `updated`
  counts upserted rows that replaced one and rows set. Each `set` value is checked against its column before the file
  is read: a value of the wrong type, or empty for a column that can't be, is refused at once.
- **Sorted tables stay sorted.** Rows whose sort column is set move to their new place. When few rows match (up to the
  sort budget: 10,000, 25,000 or 100,000 rows by `priority`), they are found by the file's indexes and merged in as the
  table streams, at about the cost of a rewrite. More go through the sort (16.1).
- **Shared files:** the partition column can't be set, since the rows would leave the partitions keys are granted. The
  other columns can, and each key keeps seeing its own rows.

Measured on a 1,000,000-row file sorted by `id` (`npm run bench:layout`, three runs each, each in its own process):

| Change | JavaScript | .NET |
|---|---:|---:|
| `compact()`, for comparison | 1.7–1.8 s, 241–247 MB | 1.7–2.2 s, 104–107 MB |
| `set` a column on 200,000 rows | 2.0–2.2 s, 244–246 MB | 1.8 s, 105–112 MB |
| `set` the sort column on 20 rows (a re-key) | 2.1–2.2 s, 241–249 MB | 1.9–2.4 s, 107–111 MB |
| `set` the sort column on 200,000 rows (a re-sort) | 4.0–4.2 s, 313–314 MB | 5.0–5.3 s, 118–120 MB |

The re-key's 20 rows, sent through the full sort instead (as before the rows were merged in), took 3.8–4.4 s and
322 MB in JavaScript.

### 23.8 Is it worth it?

Measured on 20,000 clients with 11 detail columns and 300,000 transactions
(15 per client), on Node.js. Clients were in 256-row chunks and transactions
in 1,024-row chunks in both files.

| | Flat (details on every row) | Two tables |
|---|---|---|
| File size | 3.70 MB | **3.39 MB** (−8%) |
| Write | 1.28 s | **0.94 s** (−27%) |
| One client's statement (open, client, 15 lines) | 1.14 ms | **1.03 ms** with `openTable` |
| Read every transaction | 176 ms | **145 ms** (−18%) |

The size gain is modest because dictionary encoding already stores a chunk's
repeated values once. The bigger gains are elsewhere:

- each table is read without decoding the other's columns;
- a client's details are changed in one row;
- each table's chunk size can suit how it is read.

## 24. The viewer: open .jzm files in a browser

The viewer opens a `.jzm` file in a browser and shows its **document** (the
package's entry page, section 19), its **data** and its **files**. The file
is read on the person's own device: nothing is uploaded, and only the parts
needed are read from disk.

**Keys:**
- **Files with one key or a password** open with that key or password.
- **Shared files** (section 15) open only with an access key, plus its unlock
  token for online access. **The viewer and the browser reader refuse a
  shared file's master (owner) key.**
  - **Why:** that key controls the whole file, and a web page is the easiest
    place to steal a key from (browser extensions, injected scripts, whoever
    serves the page).
  - **To see everything in a browser,** the owner gives themselves a full-read
    access key: `grantAccess(file, owner, key, { rows: '*', columns: '*' })`.
    It reads every row and column but changes nothing, and it can be revoked.

It comes in these forms:

| Form | How | Good for |
|---|---|---|
| **Installed app** | Host `js/viewer` and `js/browser` side by side over HTTPS; people choose "Install". Chrome and Edge then open `.jzm` files with it, also offline | People who receive `.jzm` files often |
| **Hosted page** | The same folders on any web server; choose or drop a file | Anyone with a link |
| **Folder on disk** | The same folders on a computer; double-click `viewer/index.html`, then choose or drop a file (section 24.4) | No web server and no Node; files of any size |
| **In your own page** | `<iframe src="viewer/index.html">` in a page of yours, on a web server or on disk; people choose a file in the viewer, or your page passes it one (section 24.4) | Your own page around the viewer |
| **One HTML file** | "Save as HTML" in the viewer: the viewer and the `.jzm` in one file, opened by double-click, offline | Sending a document to someone once. Best under about 50 MB, because the browser holds the whole file; many mail systems block `.html` attachments |

Try it locally with `npm run viewer` (in `js/`). The saved HTML file still
asks for the key: the data inside it stays encrypted.

**Filtering a large file.** The viewer shows the first page of matches as
soon as it has found them, then counts the rest while the rows show:

- **While counting,** the line above the rows says how many matches it has
  found so far and how far it is ("Rows 1–50 · 361 matches so far ·
  counting 7%"), with a Stop button beside it. Then it gives the total and how
  long the filter took ("Rows 1–50 of 4,777 matching the filter · 22.2 s").
- **When the first page takes a moment** (few matches, far apart, or none),
  an overlay covers the rows: "Searching 25,000,000 rows…", how far it is,
  the matches so far, and Stop.
- **Make filters fast where people use them:** index the columns people
  filter by, or sort the file by one. A filter the file can't narrow down
  reads every row. On a 500 MB file of 25,000,000 rows, `{ "amount": 88 }`
  shows its first page in 0.4 s, and counting all 4,777 matches takes about
  20 s in a browser. With an index on `amount`, counting takes a few
  milliseconds (1 ms on 5,000,000 rows).

**Exporting.** Export ▾ beside the filter saves the rows it matches (every
row without one) as CSV, JSON or XML: the same text the libraries' `toCSV`,
`toJSON` and `toXML` write (section 11). A long export shows its progress under
the overlay, with Stop; the line below the filter then says what was saved, how
large it is and how long it took.

**Export ▾ → With a shape…** opens a box for an export shape (section 21):

- **Checked as you type** against the file's tables and the columns your key
  can see. A mistake shows where it is, for example
  `Shape at shape[].balance: unknown or hidden column 'balance'` for a key
  that can't see `balance`; a shape that fits says so.
- **Preview** shows the start of its output, **JSON Schema** the schema of
  its JSON output; **Export JSON** or **Export XML** saves it, for the rows
  the filter matches or for every row.

**Shapes saved in the file** (section 21.7) are listed under
Export ▾, the default first, each with **JSON** and **XML**. A key sees only
the shapes it can use, so people sharing a file may see different lists. A
saved shape of the table shown exports the rows the filter matches; one of
another table exports all of its rows. In the shape box, **Start from**
fills in a saved shape of the table shown, to change before exporting.

**When the file changes on disk.** A file chosen in a browser is a snapshot:
once the file on disk changes (a change file applied to it, a new copy saved
over it, even the same bytes written again), the browser refuses to read the
old one. The viewer then says "The file changed on disk since it was opened:
open it again." on its status line, with **Open again**: it opens the file
picker (the installed app, which Chrome and Edge open `.jzm` files with,
reads the file again without asking). The browser reader throws
`JazminBrowser.JazminFileChangedError` (a `JazminError`) with the same
message; its `cause` is the browser's own error (Chrome: `NotReadableError`).
A `{ size, read }` source gets the same error when its `read` throws a
browser's `NotReadableError` or `NotFoundError`; its other errors are passed
on as they are.

### 24.1 Templates: the document API

A package's entry page runs in a sandbox. It has no network access (except
the package's `allowedOrigins`), no access to browser storage, and never sees
the key. It reads the data through `window.jazmin`:

- **Allowed origins** are `https://` origins listed in the package settings,
  for example `package: { entry: 'index.html', allowedOrigins:
  ['https://fonts.googleapis.com', 'https://fonts.gstatic.com'] }`. From
  those, and only those, a template may load scripts, styles, images, fonts,
  audio and video, and make requests.
- **Each one is a trade-off:** whoever runs that site learns when the file is
  opened, a document that loads from it shows nothing of it offline, and a
  script from it runs with the data in view. Files a template needs are
  better stored in the package (section 19); a font is typically 20-100 KB.
- **Say that it needs the internet** (1.7): `online: 'required'` (it doesn't
  work offline, such as a chart library from a CDN) or `'optional'` (it works
  with less, such as a font that falls back). The viewer then says the
  document needs to be online, and with `'required'`, offline, shows a
  message instead of a half-drawn page, and the document once the device is
  back online. `online` needs `allowedOrigins`.
- **Pin what you load:** an exact version (`chart.js@4.4.6`, not `@4`) and
  an `integrity` hash on the `<script>` tag, so the browser refuses a file
  that changed.

```js
jazmin.metadata; jazmin.columns; jazmin.access; jazmin.rowCount;
const page = await jazmin.query({ country: 'ZA' }, { orderBy: '-amount', offset: 0, limit: 100, select: ['id', 'amount'] });
const total = await jazmin.count({ country: 'ZA' });
const all = jazmin.rows();                       // small data sets only (up to 20,000 rows)
img.src = jazmin.asset('img/logo.svg');          // an embedded file as an in-memory URL
const blob = await jazmin.file('terms.pdf');
jazmin.download('lines.csv', csvText, 'text/csv');
jazmin.print(); jazmin.navigate('about.html'); jazmin.ready({ rows: page.length });
```

Queries run in the viewer, which holds the reader and the key. Only the
requested page of rows crosses into the sandbox.

**Several tables** (section 23): a document reads every table
of its file. `jazmin.columns`, `rowCount` and `rows()` describe the
document's own table (`jazmin.table`, the one the file was opened at);
`query` and `count` read any table by its name:

```js
jazmin.table;                                    // 'clients'
jazmin.tables;                                   // [{ name: 'clients', columns, rowCount }, { name: 'transactions', ... }]
const lines = await jazmin.query({ clientId: 'C00042' }, { table: 'transactions', orderBy: 'date' });
const due = await jazmin.count({ paid: false }, { table: 'transactions' });
```

- **A key's view holds in every table:** an access key reads only its own
  partitions and column groups in each (section 23.3).
- **Joins are the page's:** read each table with its own filter, and put
  the results together in the page.
- **Older viewers** have no `jazmin.tables`: check `if (jazmin.tables)`
  before reading another table.

**Print-ready documents.** A page learns how it is shown, and what it may
offer, so one template works on screen and on paper:

```js
if (jazmin.mode === 'print') document.body.classList.add('print');   // 'view' in a viewer, 'print' in renderPdf
jazmin.filter;                                    // the rows a PDF was limited to, or null
jazmin.actions;                                   // { print, pdf, image }: what the viewer offers for this page
printButton.hidden = !jazmin.actions.print;       // show your own buttons by it
jazmin.setActions({ pdf: { landscape: true } });  // this page, while it is shown: off, back on, or page settings
pdfButton.onclick = () => jazmin.savePdf({ format: 'A5' });
```

- **`jazmin.actions`** combines the page's file settings (`actions`, section
  19.3), what the viewer can do, and the page's own `setActions`. The web
  viewer prints with the browser's dialog, which also saves as PDF;
  `renderPdf` offers nothing more (it is already printing).
- **`setActions`** turns actions off (or back on) and gives page settings.
  It can't allow what the page's file refuses. It lasts until another page
  is shown; that page starts from its own file's settings.
- **`print()` and `savePdf()`** throw when the action isn't allowed. In the
  web viewer `savePdf` opens the print dialog (the page's CSS `@page` sets
  the paper); viewers that render PDFs themselves use the page settings.
- **A PDF with no print dialog:** a page can make the PDF itself and save it
  with `jazmin.download(name, blob)`. The from-disk sample's report does: a
  small PDF writer (`examples/from-disk/documents/report/pdf.js`, about 5 KB,
  no library) is stored in the file beside the page and draws the report in
  the standard Helvetica fonts, so the PDF's text can be selected and
  searched. The writer travels with the file, so it works in every viewer,
  and the viewer needs nothing for it.

**Documents that change their data** (the package's `edit`, section 19.5):

```js
jazmin.edit;   // { table, key, columns, add, delete }, or null: nothing can be saved here
const result = await jazmin.saveChanges({
  update: [{ claim: 'C-104', status: 'approved' }],   // the key, and the columns that change
  add: [{ claim: 'C-900', status: 'open' }],
  delete: [{ claim: 'C-017' }],                       // the key only
});
// { saved: 'change-file', file: 'claims-changes-20261009101500.jzm', updated: 1, added: 1, deleted: 1 }
```

- **The viewer decides, not the page.** It checks the changes against `edit`
  (a change that isn't allowed rejects with the reason), shows the person
  what will change, and saves only when they confirm. Otherwise
  `saveChanges` rejects.
- **The web viewer** can't change a file on disk: it saves a change file.
  For a shared file the person sends it to the owner, who applies it
  (section 19.5); for a file of their own they apply it with the library
  (`applyChanges`).
- **In a PDF** (`renderPdf`), `jazmin.edit` is null and `saveChanges`
  rejects.

- Use relative paths (`img/logo.svg`, `about.html`), plain scripts rather
  than modules, and `window.jazmin` rather than `fetch()`.
- Links to other `.html` files in the package open inside the viewer.

### 24.2 Limits

- **Brotli sections cannot be read:** browsers have no Brotli decompressor.
  Write files meant for the viewer with deflate (the default).
- **Expiry is weaker in a browser.** The viewer refuses an expired key, and a
  clock set before the file's date, but it keeps no last-seen record.
  People can clear browser storage, so a record would not hold. Use online
  keys when expiry matters.
- **The document's files are held in memory** while it is shown. Data rows
  are read a chunk at a time.
- **Tested** in Chrome, Edge, Firefox and Safari (`npm run test:viewer`). CI
  runs Chrome and Firefox on Linux, and Safari on macOS. Safari in the iPhone
  simulator runs when asked (CONTRIBUTING, Phone check).
  - **Phones** (Safari on an iPhone, Chrome on Android) are checked by hand
    before each release. The results are in the release notes.
  - **Safari and "Save as HTML":** CI opens the saved copy in Safari from a
    web server, because Safari's automation can't open files from disk. The
    phone check covers opening it from disk.

For developers, the browser reader on its own is `@smithsoft-studios/jazmin/browser`
(`js/browser/jazmin-browser.js`). It is async and has no dependencies. It
reads every kind of file, and writes files with one key or a password
(section 24.3).

**Only what a page uses** (1.7). `jazmin-browser.js` holds everything. A page that
only reads can load the core instead, and add what else it uses after it, as
plain scripts (they work from `file://` too):

| Script | What it has | Size (gzipped) |
|---|---|---|
| `jazmin-browser.js` | everything below | 376 KiB (99 KiB) |
| `jazmin-browser-core.js` | opening, unlocking and reading files; JSON, CSV and XML exports | 190 KiB (51 KiB) |
| `jazmin-browser-shapes.js` | export shapes, `reader.shapes()`, exports with `{ shape }` | 44 KiB (11 KiB) |
| `jazmin-browser-writer.js` | `createWriter`, `write`, `writeChanges` | 52 KiB (15 KiB) |
| `jazmin-browser-queries.js` | `JazminBrowser.from` (queries with arrow functions) | 46 KiB (12 KiB) |
| `jazmin-browser-publisher.js` | `JazminBrowser.verifyPublisher` (publisher signatures, section 26) | 50 KiB (15 KiB) |

```html
<script src="jazmin-browser-core.js"></script>
<script src="jazmin-browser-shapes.js"></script>   <!-- add-ons after the core, in any order -->
```

A call that needs an add-on that isn't loaded says which one, for example "This needs
jazmin-browser-shapes.js, loaded after jazmin-browser-core.js". The core alone loads in about
3 ms less than the full script, with about 360 KB less memory (Node 24, 1.7.0: 13.0 to 13.9 against
16.2 to 16.4 ms, 1,051 against 1,409 KB; the median of 15 loads, measured twice). In npm they are
`@smithsoft-studios/jazmin/browser/core`, `…/shapes`, `…/writer`, `…/queries` and `…/publisher`. The
from-disk sample's pages each load only what they use.

```js
const reader = await JazminBrowser.open(file, { key });   // a File, Blob or bytes
for await (const row of reader.find({ country: 'ZA' })) console.log(row);
const { rows } = await reader.query({ country: 'ZA' }, { offset: 50, limit: 50, total: false });
await reader.count({ country: 'ZA' });
// Long reads: progress after each chunk, and Stop (count, query and find take both).
const stop = new AbortController();
await reader.count({ amount: 88 }, { signal: stop.signal, onProgress: ({ done, total, matches }) => show(done / total, matches) });
// Exports: the library's text (toJSON / toCSV / toXML), or a Blob to save; filter, select, offset, limit, the format's
// options (json: pretty, omitNulls; csv: delimiter, newline; xml: root, row), and signal / onProgress as above.
// A root or row name that is not an XML name is refused before anything is read, as in the library (section 11).
// A limit or offset that is no whole number from 0, and a CSV delimiter or line end with no meaning, are refused
// before anything is read, as in the library (sections 9.7 and 11).
const csv = await JazminBrowser.toCSV(reader, { filter: { country: 'ZA' } });
const blob = await JazminBrowser.exportBlob(reader, 'json', { filter: { country: 'ZA' }, pretty: true });
// Export shapes (section 21): the library's output, links between tables included; maxLength stops early (a preview).
const shaped = await JazminBrowser.toJSON(reader, { shape: { $rows: { x: 'date', y: 'amount' } }, maxLength: 20000 });
const schema = await JazminBrowser.shapeSchema(reader, shape); // also checks the shape: throws where it doesn't fit
await reader.shapes();                                 // shapes saved in the file that this key can use (section 21.7)
await JazminBrowser.from(reader).where((t) => t.city === 'Durban').take(10).toArray(); // arrow functions (section 8.4)
await JazminBrowser.toJSON(reader, { shape: 'Monthly totals' }); // one of them, by name
await reader.columnArrays(null, { select: ['at', 'amount'] }); // arrays for charts (section 9.11)
reader.submissionKey;                                  // the key to send records back with (section 15.6)
await reader.explain({ id: 7 }, { analyze: true });    // as in the library (section 9.6)
await reader.estimate({ id: 7 });                      // what a read will cost, before it runs, as in the library (9.6)
await reader.verify({ quick: true });                  // every section checked, as in the library (17.6); not for shared files
const pdf = await reader.readFile('terms.pdf');
// A locked file (section 19.6): files() and locks() say which; unlock with its password and/or unlock token first.
await reader.unlock('contracts', { password });        // or { unlockToken: 'jzf1-…' } from the owner's key service
```

**It plans queries as the library does** (sections 9.7 and 9.8):

- **What it uses:** chunk statistics (of the fields inside nested columns
  too), a binary search on the file's first `sortedBy` column, and offsets
  that skip whole chunks. For files that aren't access-controlled, it also
  uses sorted and trigram indexes, with the same cost rules.
- **What it decodes:** a filter's columns first, nested ones with only the
  fields the filter reads when the rows don't return them; the columns it
  returns only for chunks with matching rows, and their text values only for
  those rows. On 5,000 companies with departments, employees and projects,
  finding those with an employee of a given id takes 7 ms and 66 MB instead
  of 411 ms and 197 MB; on 200,000 plain rows, returning 667 whole rows takes
  160 ms instead of 240 ms.
- **What that saves:** a query reads the same chunks it would in Node. For
  example, one account's page in a 9.7 MB file reads 85 KB rather than the
  whole file.
- **Access-controlled files:** only the owner may use their indexes, so the
  browser reader relies on statistics and the sort order there.

**Opening a file by URL.** `openUrl` reads a file straight from a web server or
object storage (S3, a CDN), using HTTP range requests. Only the parts a query
needs are downloaded:

```js
const reader = await JazminBrowser.openUrl('https://files.example.com/statements-2025.jzm', {
  key,                                         // as for open()
  headers: { Authorization: `Bearer ${token}` },  // sent with every request (optional)
});
```

- **How few requests:**
  - the first request fetches the end of the file, which holds the size (from
    `Content-Range`), the header and usually the directories;
  - later reads fetch 64 KiB blocks, kept in a small cache (`blockSize`
    changes the block size).
- **Measured:** on a 3 MB file of 200,000 rows, opening it and reading one
  account's first page took **3 requests and 256 KB**.
- **The server must support range requests.** A server that answers with the
  whole file still works, but downloads it all.
- **For another origin (CORS),** the server must allow the `Range` request
  header and expose `Content-Range`:
  `Access-Control-Allow-Headers: Range` and
  `Access-Control-Expose-Headers: Content-Range`.
- **Any other source:** `open()` also accepts any
  `{ size, read(offset, length) }` object, where `read` returns the bytes or a
  promise of them.


### 24.3 Writing files in the browser

The browser module also writes files: one table, with any embedded files
(photos, PDFs), locked with a key, a password, or nothing. It's made for
**sending records back** to the owner:
records a person captures, often offline, and sends later (section 15.6).
Writing happens on the device, so nothing is uploaded until the app sends the
file.

```js
const key = (await JazminBrowser.open(sharedFile, { key: accessKeyText })).submissionKey; // or a jzk1- key, or { password }
const writer = await JazminBrowser.createWriter({ columns, key });
await writer.writeRows(records);                                 // await each call
await writer.addFile({ path: 'r1/receipt.pdf', content: fileInput.files[0] });   // a File, Blob, bytes or text
const blob = await writer.finish();                              // a Blob: store it, then upload it when online
// or in one call:
const file = await JazminBrowser.write(records, { columns, key, files: [{ path: 'r1/photo.jpg', content: photoBlob }] });
```

- **Options:** as in the library's `write()`: `columns`, `key` or
  `password` (with `kdfIterations`), `metadata`, `codec` (`'deflate'` or
  `'none'`), `chunkRows`, `chunkBytes` and `files`.
- **Embedded files** (section 19): `addFile({ path, content, type, groups })`
  or the `files` option, as in the library.
  - **Content:** a `File` (from a file input or the camera), a `Blob`, a
    `Uint8Array`, an `ArrayBuffer` or text.
  - **Type:** when you leave it out, it comes from the path's extension, as in
    the library.
  - **Copies:** identical content is stored once, however many paths use it.
  - **Memory:** each file is read whole once, to hash it. The finished file
    is held in memory until you store it, so keep a batch's files to tens of
    megabytes.
  - **Records that use files:** list each record's files in a column. The
    filing service checks and stores them (section 15.6).
- **Not written in browsers:**
  - **Shared files.** Their master key stays off web pages (section 24).
  - **Indexes.** The owner's service adds them when it compacts the shared
    file.
  - **Also:** several tables, viewer package settings, `sortedBy` and Brotli.

  Each of these is refused with a message that says why.
- **The same file as the library:** given the same rows, options and random
  bytes, it writes exactly the bytes the library writes, and CI checks this.
  It uses only the browser's own encryption (`crypto.subtle`), randomness and
  compression (`CompressionStream`), and no other code.
- **Requirements:**
  - **Encryption** needs a secure page (`https://` or `localhost`).
  - **Compression** needs Chrome 103, Firefox 113 or Safari 16.4 or later.
    Elsewhere, pass `codec: 'none'`.

### 24.4 Opening files from disk, and the viewer in your own page

The viewer needs no web server and no Node. Pages opened from disk
(`file://`) work as pages on a server do, with one difference: browsers don't
let them read a file beside them by themselves. So the person chooses the
file, or drops it, and the viewer reads only the parts it needs, straight from
disk.

> **A sample to try:** [js/examples/from-disk](../js/examples/from-disk)
> builds a folder you can copy anywhere and double-click, with demo data
> (`node examples/from-disk/make.mjs` in `js/`, about 7 seconds): a statement
> that opens by itself, with totals and a search; a page that asks for a file
> and opens it in the viewer; and 1,000,000 card transactions, indexed on the
> columns people filter by, which answer the filters it suggests in 10–80 ms.
> Its README explains how both ways work. Four demos show what a
> file can do: export shapes (a chart's data in one call, saved shapes, a shape
> lab), several tables linked by a saved shape, documents (a print-ready report
> and a task list that saves changes) and one file opened with three keys.

There are three ways:

1. **The viewer's folder.** Put the `viewer` and `browser` folders side by
   side (from the npm package, or `js/` in the repository) and double-click
   `viewer/index.html`.
2. **The viewer in your own page.** Show it in an iframe,
   `<iframe src="viewer/index.html">`, and people choose or drop the file in
   it.
3. **Your page passes the file.** Your page has its own button or drop area,
   and hands the viewer the file it gets:

```html
<input id="pick" type="file" accept=".jzm">
<iframe id="viewer" src="viewer/index.html" title="JAZMIN viewer"></iframe>
<script>
  const viewer = document.getElementById('viewer');
  document.getElementById('pick').addEventListener('change', (event) => {
    const file = event.target.files[0];
    if (file) viewer.contentWindow.postMessage({ type: 'jazmin:open', file, name: file.name }, '*');
  });
  // How it opens: 'opened', 'locked' (the person types the key in the viewer), or 'failed' with a message.
  addEventListener('message', (event) => {
    if (event.source === viewer.contentWindow && event.data?.type === 'jazmin:status') {
      console.log(event.data.name, event.data.state, event.data.message ?? '');
    }
  });
</script>
```

- **The file stays on disk.** Your page hands over a reference to the file,
  not its contents, and the viewer reads the slices it needs.
- **Your page can also show a filter's rows:**
  `postMessage({ type: 'jazmin:filter', filter }, '*')` (an object, or JSON
  text) does what typing it in the viewer's Filter box and applying it does,
  once a file is open. The sample's Try buttons use it.
- **Send the message once the iframe has loaded** (its `load` event); a
  message sent earlier is lost.
- **Where to send it:** `'*'` from a page on disk, whose origin is `null`;
  from a web server, the viewer's origin, such as
  `'https://viewer.example.com'`.
- **What your page hears:** how the file opens, and nothing else. The key is
  typed in the viewer, and the data stays there.
- **Reveals of masked values** (section 15.7), for systems that log them: add
  `reportReveals: true` to the `jazmin:open` message, and your page also hears
  `{ type: 'jazmin:revealed', name, table, column, lock, scope }` each time a
  value (`scope: 'value'`) or a whole column (`'column'`) is revealed. It
  never carries the value or which row.
- **Who can pass files:** only the page that holds the viewer's iframe. A
  document inside a `.jzm` can't, and a viewer that isn't in a frame takes no
  files this way.
- **What your page can reach:** across sites, and from disk in Chrome and
  Edge, your page can't look inside the viewer. On the same site, and from
  disk in Firefox (within one folder), it can, key field included: put the
  viewer only in pages you trust.
- **Hosting the viewer for others?** Send the header
  `Content-Security-Policy: frame-ancestors 'self'` with it if other sites
  shouldn't show it in their pages or pass it files.
- **Opening a file with no choosing at all** works from disk when the file
  comes as a script (below) or inside the page, as "Save as HTML" puts it:
  the browser then holds all of it.

**Measured** with `npm run bench:viewer` (in `js/`) on a 201 MB file of
10,000,000 rows, in Chrome, Edge and Firefox on Windows 11 (i7-12700H). The
three ways read and use the same; the ranges cover every browser and way.
Checked again in Chrome for 1.5.0: the same times, and a lookup reads 0.08 MB
(0.15 MB before):

| Step | Time | Read from disk | Extra memory |
|---|---|---|---|
| Open, first page of rows | 62–130 ms | 0.07 MB | |
| Find one row by id | 59–81 ms | 0.08 MB | 19–35 MB after the lookup (once 92 MB, Firefox) |
| A filter that reads every row | 8.3–11 s to count every match (the first page shows long before) | 166 MB, at most 69 KB at a time | peak 100–212 MB |

The memory is the browser's processes, sampled a few times a second, above
what they used before the file was chosen. A larger file reads about as
little to open and to look up a row: only filters that must read every row
take longer.

**Small files, with no choosing: the file as a script.** A page opened from
disk can't read a `.jzm` by its path, but it can load a script from any
folder. So make the file into a script, and your page opens it with no
choosing:

```bash
jazmin script reports/statement.jzm      # writes reports/statement.jzm.js
```

In code, `portableScript(file)` (Node), `JazminFile.PortableScript(path)`
(.NET) and `jazmin.portable_script(file)` (Python) return the same text
(quickstart step 18, .NET sample step 20). Your page, with the browser reader
(the sample's `small-file.html` is a whole one):

```html
<script src="jazmin-browser.js"></script>
<script>
  JazminBrowser.openScript('../reports/statement.jzm.js', { password })   // or 'file:///C:/Reports/statement.jzm.js'
    .then((table) => table.query({ country: 'ZA' }, { limit: 50 }))
    .then(({ rows, total }) => console.log(total, rows));
</script>
```

- **The path** is relative to the page, or a `file:///` address (forward
  slashes, `%20` for spaces). A page can open several such files.
- **The file inside is the `.jzm` as it is,** still encrypted: the page still
  needs the key or password. Don't put it in the page.
- **To show it in the viewer**, take the file's bytes with
  `await JazminBrowser.scriptBytes(url)` and hand them over:
  `viewer.contentWindow.postMessage({ type: 'jazmin:open', file: new Blob([bytes]), name }, '*')`.
- **The page holds the whole file in memory,** decoded once from the
  script's text, which is then let go. Make the script again whenever the
  `.jzm` changes.
- **A `.jzm.js` is a script, and the page runs it.** Load only scripts you
  made, or trust.
- **Size:** best under about 20 MB. Chrome and Edge can't load a script of a
  file over about 380 MB, so `portableScript` refuses one.

Measured with `npm run bench:viewer -- --script` (in `js/`), in Chrome, Edge
and Firefox on the same machine. The ranges cover the three browsers:

| File (script) | Load and open | One lookup | Memory the page holds |
|---|---|---|---|
| 0.4 MB (0.5 MB) | 9–12 ms | 7–18 ms | within the browser's own variation |
| 21 MB (28 MB) | 0.2–0.4 s | 7–14 ms | about 60–110 MB |
| 101 MB (135 MB) | 1.3–6.2 s | 15–22 ms | 400–450 MB, peaks of 740–850 MB |

---

## 25. The command-line tool

The npm package includes `jazmin`, a command-line tool for looking into,
querying and converting files without writing code:

```bash
npx @smithsoft-studios/jazmin --help          # or, installed in a project: npx jazmin --help
```

| Command | What it does |
|---|---|
| `jazmin inspect <file>` | What the file holds, as JSON: format, encryption, tables, rows, chunks, sort order, columns, indexes, access and embedded files |
| `jazmin query <file> --filter '<json>' --select a,b --offset n --limit n --format jsonl\|json\|csv` | The matching rows, as JSON lines (the default), a JSON array or CSV |
| `jazmin query <file> --shape '<name>' \| --shape-file <shape.json> --filter '<json>' --format json\|xml` | The output of an export shape saved in the file (by name) or in a JSON file (section 21), as JSON (the default) or XML; `inspect` lists the saved shapes |
| `jazmin get <file> --row n [--table T] [--select a,b]` | One row by its position (from 0), as a JSON object; a position past the end is a validation error |
| `jazmin versions <file>` | The file's versions, newest first (spec 11.3): each version's number (0 the full write, *k* after *k* appends), when it was written, its note and each table's live row count. Any read command takes `--as-of N` to open the file as of version *N* |
| `jazmin explain <file> --filter '<json>' --analyze` | How the query runs and, with `--analyze`, what it read (section 9.6) |
| `jazmin advise <file> --column account` | Layout advice for lookups of a column (below) |
| `jazmin convert <input> <output>` | JSON, JSON Lines, CSV or XML to `.jzm` (`--sorted-by a,b`), or `.jzm` to JSON, CSV or XML (`--filter`) |
| `jazmin keygen [--access]` | A new key or, with `--access`, an access key issued from the owner key |
| `jazmin script <file.jzm> [<file.js>] [--name <name>]` | The file as a script (default: `<file.jzm>.js` beside it), which a page opened from disk opens with `JazminBrowser.openScript()` (section 24.4). Needs no key: the file inside stays encrypted |
| `jazmin verify <file> [<file> ...] [--key <key> \| --password <text>] [--revocation-list <file>] [--json]` | Who published each file and that it hasn't changed since: its publisher signature (section 26.1). `--json` prints the results as JSON |
| `jazmin check <file> [--quick] [--json]` | That not one section changed or was damaged: every section, not only those a query reads (section 17.6; `--quick`: a plain file without decompressing). Exit code 0 unchanged, 1 changed or damaged (the section is named), 2 a usage error or an encrypted file without a key |

Every command takes `--help`. `--table <name>` picks a table in a file with
several.

Not yet in the native tool: `schema --as cs|ts` code generation (it stays the JavaScript CLI — the core has no code
generator), and `explain` / `advise` (they wait on a query plan and index advice in the core). Use the JavaScript CLI
for code generation in the meantime.

**Keys** come from the environment, `JAZMIN_KEY`, `JAZMIN_PASSWORD` and
`JAZMIN_UNLOCK_TOKEN`, or from files (`--key-file`, `--password-file`,
`--unlock-token-file`). That way they don't end up in your shell history.
The tool never prints a key, except `keygen`:

```bash
export JAZMIN_KEY="$(cat owner.key)"
jazmin query statements.jzm --filter '{"account":"ACC-100250"}' --select at,amount --limit 20
jazmin convert statements.jzm march.csv --filter '{"at":{"gte":"2025-03-01","lt":"2025-04-01"}}'
```

**Exit codes:** 0 on success, 1 when the file or key is the problem (the
message says why), and 2 when the command line is wrong. `jazmin verify`
gives 0 only for `certified`; any other result is 1 (section 26.1).

### 25.1 Layout advice

`jazmin advise` (`reader.advise({ columns })` in code) reads only the chunk
directories and statistics, not rows. It shows how the file's layout serves
lookups of the columns you name. On 200,000 transactions sorted by time,
looking up accounts:

```text
$ jazmin advise transactions-by-time.jzm --column account
200,000 rows in 49 chunks (about 4,082 rows, 96 KB each), sorted by at
account: one value's rows lie in about 49 chunk(s), about 4,708 KB to read (indexed)
- The rows of one 'account' value lie in about 49.0 of 49 chunks: a lookup reads about 4,708 KB. Writing the file with sortedBy: ["account","at"] would put them in about 2 chunks.
- One 'account' value has about 400 rows, and a chunk holds 4,096: chunkRows: 1024 would cut the chunk data a lookup reads to about 48 KB (files grow a little: smaller chunks compress slightly less well).
```

- **Following the first suggestion** cut an account page from 439 KB to
  101 KB, and an account count from 4,766 KB to 101 KB (section 9.6 shows how
  to measure this).
- **In access-controlled files,** the advice also lists each partition's
  chunks, and suggests `compact({ regroup: true })` when appends have spread
  a partition over more chunks than its rows need (section 17.4), or rows
  were written with partitions mixed; `write()` with `regroup: true` avoids
  that from the start (section 15.5).

### 25.2 The native tool, built on the core

The npm `jazmin` above needs Node. A **single native tool**, also called `jazmin`, is built on the Rust core
(`rust/jazmin-cli`, issue `#670`): one binary that drives every operation, with no runtime to install, for agents and
scripts. It runs the same implementation as the C, Python, Java, Go, Swift and C++ bindings, so the files it writes are
read by all of them. It is built from the repository today; the owner releases the per-platform binaries later.

The read surface:

```bash
jazmin inspect <file> [--what file|files|locks|masked|access|package|shapes]
jazmin schema  <file> [--table T]
jazmin query   <file> [--filter JSON] [--select a,b] [--offset N] [--limit N] [--reverse] [--format jsonl|json|csv] [--table T]
jazmin query   <file> (--shape NAME | --shape-file F) [--format json|xml] [--root R] [--filter JSON] [--pretty] [--table T]
jazmin get     <file> --row N [--table T] [--select a,b]
jazmin count   <file> [--filter JSON] [--table T]
jazmin versions <file>         # the versions the file keeps (spec 11.3)
jazmin verify  <file>          # who published it, and that it is unchanged
jazmin check   <file> [--quick] # that every section is intact
jazmin keygen  [--access]      # a new key, or an access key from an owner key

# Any read command (inspect, schema, query, get, count, versions) takes --as-of N
# to open the file as it was at version N (spec 11.3); a version past the newest
# is a validation error.
jazmin count   <file> --as-of 0   # how many rows the file had when first written
```

It prints JSON on stdout, so an agent can parse it directly. Two things differ from the npm tool on purpose:

- **Secrets are never on the command line** (an argument is world-readable through `ps` and `/proc`). A key, password
  or unlock token comes from a file, an environment variable or stdin: `--key-file PATH`, `--key-env NAME` or
  `--key-stdin` (and the same for `--password-*`, `--unlock-token-*`, and `--owner-key-*` for `keygen --access`). At
  most one secret may come from stdin. `keygen` is the only command that prints a secret.
- **The exit code is the kind of failure,** so a script can branch without reading the message: `0` success, `1`
  format, `2` key, `3` unlock-required, `4` access-expired, `5` file-locked, `6` validation, `7` unsupported, `8` io,
  and `64` for a usage error. With a failure it also prints `{"error":{"status":N,"kind":"...","message":"..."}}`.

```bash
export OWNER="$(cat owner.key)"
jazmin query statements.jzm --key-env OWNER --filter '{"account":"ACC-100250"}' --select at,amount --limit 20
```

The write surface makes and changes files:

```bash
jazmin create  <file> (--from DATA | --spec SPEC.json) [--format json|jsonl|csv|xml] [--table T]
                      [--sorted-by a,b] [--chunk-rows N] [--codec none|deflate] [--delimiter S]
                      [--kdf-iterations N] [--detect-dates] [--no-infer-types]
jazmin append  <file> (--from DATA | --spec SPEC.json) [--format ...] [--table T]
jazmin compact <file>
jazmin convert <in> <out>      # DATA -> .jzm, or .jzm -> json|jsonl|csv, by the extensions
```

- `create` makes a new file, either by **importing** a data file (JSON, JSON Lines, CSV or XML; the columns are
  inferred, and the rows are streamed so a file larger than memory still imports) or from a **write spec**, a JSON
  file in the shape of a conformance `write` case: `columns` (every type, with a list's `item` and an object's
  `fields`, and `index`), `rows`, `tables` for several, `sortedBy`, `chunkRows`, `codec`, `metadata` and stored
  `files`. Encrypt it by giving a key or password as a secret (above). A key or password never goes in the spec.
- `append` adds rows to a table, from a data file or a spec's `insert`; `compact` rewrites the file without the data
  that appends superseded; `convert` is `create --from` one way and an export the other, chosen by the file
  extensions.
- A refused write leaves **no file**: `create` writes beside the target and renames it into place only when complete.

```bash
jazmin create people.jzm --from people.csv --sorted-by country
jazmin append people.jzm --from newcomers.json
jazmin convert people.jzm people.json
```

The management surface changes a shared file and moves changes between a reader and the owner:

```bash
jazmin update <file> (--spec SPEC.json | --delete FILTER [--metadata JSON])
jazmin write-changes <file> --changes CHANGES.json --out CHANGE.jzc
jazmin apply-changes <file> --change CHANGE.jzc [--overwrite] [--dry-run]
```

- `update` changes a file with the owner key or password: a `--spec` carries the whole change — delete rows by a
  filter (spec 9), set or clear a column's mask, grant more access keys or `revoke` some, add or change locks, and set
  the document's `edit` settings (spec 7.9) — while `--delete` and `--metadata` make a small change without one.
- `write-changes` lets a reader's key propose changes (rows to `update`, `add` or `delete`) as a **change file**; the
  owner reviews it and `apply-changes` applies it, reporting how many rows were updated, added and deleted and how
  many conflicted or were refused. `--dry-run` reports what would happen and writes nothing.
- In a spec, a shared file's secrets never hold their value: a grant's `key`, a lock's `password` and a revoked key
  each name an environment variable (`{"env":"NAME"}`) or a file (`{"file":"PATH"}`), so a spec can be kept or shared
  without the keys in it.

```bash
# The owner makes a shared file whose 'note' a granted key may change, that key proposes a change, the owner applies it.
jazmin create board.jzm --spec board-spec.json --key-env OWNER          # grants name keys via {"env":"..."}
jazmin write-changes board.jzm --changes fix.json --out fix.jzc --key-env READER
jazmin apply-changes board.jzm --change fix.jzc --key-env OWNER
```

Stored files, the owner's key service and key rotation round out the tool:

```bash
jazmin list-files <file>
jazmin get-file  <file> --path P [--out O]                 # a stored file's bytes, streamed
jazmin put-file  <file> --path P --from DATA [--media-type T] [--groups g,h] [--lock L]

jazmin issue-unlock-token      <file> --access-key-env NAME   # for an online access key (prints a token)
jazmin list-unlock-tokens      <file>
jazmin issue-file-unlock-token <file> --lock L                # for an online file lock (prints a token)
jazmin list-file-unlock-tokens <file>

jazmin rotate-key       <file> (--new-key-env NAME | --new-password-env NAME) [--kdf-iterations N]
jazmin rotate-owner-key <file> [--new-owner-key-env NAME]
```

- `put-file` stores a file (one already at that path takes its place), streamed from disk a block at a time; `get-file`
  reads one back, to a file with `--out` or to stdout; `list-files` lists them (the same as `inspect --what files`).
- The **unlock-token** commands are the owner's side of online keys and locks (spec 7.7, 6.8.2): the owner issues a
  token for an online access key or file lock (which the reader then opens the file with), or lists the tokens it has
  issued. They need the owner key, and they **print** the token — its whole purpose. `keygen --unlock-token` and
  `keygen --file-unlock-token` mint the tokens an online grant or lock names when a file is created.
- `rotate-key` re-encrypts a key- or password-protected file with a **new secret you supply** (the old one no longer
  opens it). `rotate-owner-key` gives a shared file a **new owner key** and a fresh access key for every grant, and
  prints them to give out again; the old owner key and the old access keys no longer open the new version. Both are
  how you respond to a leaked key.

## 26. Publisher signatures: who published a file

A file can carry a **publisher signature** (spec 6.9): proof of which company or sole trader published it, checked
against certificates that SmithSoft issues after verifying who the publisher is. A reader learns:

- **who** published it: the verified name, registration number, country and domain, and any co-signers (an auditor,
  a second officer);
- that **not one byte changed** since it was signed;
- the **facts** the publisher signed with it (for a payslip: the period, gross and net pay), shown by your own
  interface rather than by the document's pages, which could draw anything;
- the **document code** (for example `JZ-7F3K9-2QD40`), short enough to type in or read out;
- whether the publisher has since **withdrawn** or **replaced** it.

Verifying is free, offline, and needs no key; a key or password only adds the facts of an encrypted file.

> **SmithSoft's certification comes later.** The libraries check signatures now, and the viewer shows for every file
> whether it is signed, so a file from an unknown sender can be judged. A certified result ("Verified publisher") rests
> on the roots SmithSoft publishes, built into a later release when its certification service launches (no date yet),
> so it can't be forged with a root of one's own. Until then a signed file shows as `signed` (by an unknown key, with
> no name), never `certified`. That the file hasn't changed since it was signed is checked now. The test files in
> `spec/fixtures/publisher` are signed under a test root that no release trusts.

### 26.1 Verifying

```js
import { verifyPublisher } from '@smithsoft-studios/jazmin';

const result = verifyPublisher('payslip.jzm', { password: process.env.PAYSLIP_PASSWORD });
if (result.status === 'certified') {
  console.log(`${result.name} (${result.registration}), ${result.documentKind} ${result.code}`);
  console.log(result.facts); // { period: '2026-09', recipient: '••••1234', gross: '18450.00', net: '14102.37', currency: 'ZAR' }
}
```

```csharp
var result = JazminFile.VerifyPublisher("payslip.jzm", new JazminPublisherOptions { Password = password });
if (result.Status == JazminPublisherStatus.Certified)
    Console.WriteLine($"{result.Name} ({result.Registration}), {result.DocumentKind} {result.Code}");
```

```python
# Python (since 0.3.0), and the Rust core's jazmin::verify_publisher: the same checks and results.
result = jazmin.verify_publisher("payslip.jzm", password=password)  # a path, or the file's bytes
if result["status"] == "certified":
    print(result["name"], result["registration"], result["document_kind"], result["code"], result["facts"])
```

The source is a path, a `Buffer` (JavaScript), or a `byte[]` or seekable `Stream` (.NET). The file is never loaded
whole: the verifier reads its end (the trailer, the signature block, the header) and hashes the rest in 1 MiB chunks.

**From the command line** (section 25), without writing code: `jazmin verify` prints the status in plain words and,
for a certified, withdrawn or replaced file, the publisher (name, registration, country, domain, kind), the document's
code and kind, the time-stamp, co-signers, the facts and how fresh the revocation check is. A file signed by an
unknown key shows no name.

A certified file, here `spec/fixtures/publisher/signed-plain.jzm` verified under the test root on 2026-10-17 (the
command itself can't trust that root, below):

```text
$ jazmin verify signed-plain.jzm
signed-plain.jzm: Certified: signed by Sable Line Logistics (Pty) Ltd (verified publisher), not changed since
  Publisher:    Sable Line Logistics (Pty) Ltd (company)
  Registration: NTRZA-2020/123456/07
  Country:      ZA
  Domain:       sable.example
  Document:     JZ-SKWR6-7J7YZ (payslip)
  Signed:       2026-10-01T09:00:02.000Z (time-stamp); the signer says 2026-10-01T09:00:00.000Z
  Facts:        currency ZAR, gross 18450.00, net 14102.37, period 2026-09, recipient ••••1234
  Revocation:   checked 2026-10-01T09:00:05.000Z (16 days ago)
```

Several files, as the command shows them until SmithSoft's roots are built in, with the test files:

```text
$ jazmin verify signed-plain.jzm self-signed.jzm changed-byte.jzm
signed-plain.jzm: Signed by an unknown key: not changed since, but no trusted root certifies the key, so no name is shown. Treat it as unsigned
self-signed.jzm: Signed by an unknown key: not changed since, but no trusted root certifies the key, so no name is shown. Treat it as unsigned
changed-byte.jzm: Not valid: it was changed after it was signed
3 files: 2 signed, 1 changed
```

- **Keys:** `--key` or `--password` reads the facts of an encrypted file. Typed on the command line they end up in
  your shell history, so prefer `JAZMIN_KEY` or `JAZMIN_PASSWORD` (or `--key-file`, `--password-file`).
- **`--revocation-list <file>`:** a revocation list you hold (section 26.4).
- **`--json`:** the `verifyPublisher` result as JSON; for several files, an array of them, each with its `file`.
- **Exit codes**, for scripts: 0 for `certified`; 1 for `withdrawn`, `superseded`, `signed`, `changed`, `invalid`,
  `none`, `not-verified` or a file that couldn't be read (anything a script should not rely on); 2 when the command
  line is wrong. With several files, the worst of them.
- **Trust:** the command trusts only the roots built into the release. No option, setting or file adds one
  (spec 6.9.4).

### 26.2 Results

| `status` | Meaning | What to show |
|---|---|---|
| `certified` | Signed by a publisher SmithSoft certified; nothing changed | The name, kind, code and facts, in your own interface |
| `signed` | Signed, but with a key no trusted root certifies (someone signed it with their own key) | Only "signed by an unknown key, not changed since". **Never** a name: anyone can put any name in their own certificate |
| `withdrawn`, `superseded` | Validly signed, but the publisher took it back or replaced it | The publisher and that it is withdrawn or replaced |
| `changed` | Bytes changed after signing (`reason`: `digest` or `coverage`) | Not valid |
| `invalid` | The signature doesn't hold (`reason`: `block`, `algorithms`, `signature`, `chain`, `timestamp`, `log`, `revoked` or `facts`) | Not valid |
| `none` | No publisher signature. Appending to, updating or compacting a signed file also removes it | Not signed. If you expected a signature, treat this as a failure |
| `not-verified` | Not a valid JAZMIN file (`reason`: `not-a-valid-file`) | Not valid |

`signedAt` is the time the signer claims; `timestamp` is the time an independent time-stamp proves, which is what
counts. A certificate that has expired since still verifies documents signed while it was valid. `checkedAt` says how
fresh the revocation check is.

In JavaScript these times, and `statusAnswer.from`, are text (RFC 3339, UTC), always with their milliseconds:
`2026-10-01T09:00:02.000Z`, `2026-10-13T09:30:02.250Z`. The text is of one length, so it sorts by time. In .NET
they are `DateTimeOffset` values.

### 26.3 Showing a result

- Show it in your application's own interface, never inside the document: a document's page could draw a fake badge.
- A viewer embedded in someone else's page should not show `certified`; offer SmithSoft's portal instead.
- For a decision that matters (a loan, a lease), confirm the document with SmithSoft rather than relying only on a
  check made on the applicant's device.

### 26.4 Revocation and status

A signed file carries the status SmithSoft gave it when it was signed. For a fresher answer, pass what you hold:

- `revocationList`: SmithSoft's revocation list (a compact JWS). A certificate revoked from a date makes documents
  signed after that date `invalid` (`revoked`); earlier ones stay valid.
- `statusAnswer: { answer, nonce }` (.NET `StatusAnswer = new JazminStatusAnswer(answer, nonce)`): an answer from
  SmithSoft's status service for a random nonce of your own (16 bytes or more, base64url), so an old answer can't be
  replayed.

The most recent statement wins. A list or answer that doesn't verify is ignored, and `checkedAt` then shows how old
the check is.

### 26.5 In a browser

The browser reader verifies as the libraries do, with the same results (`jazmin-browser-publisher.js`, or the full
`jazmin-browser.js`):

```js
const result = await JazminBrowser.verifyPublisher(file, { password }); // a File, Blob, ArrayBuffer or Uint8Array
```

A key is the key's text (`jzk1-…` or `jza1-…`); as when opening, a browser never takes a shared file's master key. A
`File` or `Blob` is never loaded whole: the file is hashed in 1 MiB slices with the script's own SHA-256, about
200 MB/s (WebCrypto hashes only whole buffers; Node 24, measured three times on 64 MiB). Bytes already in memory are
hashed by WebCrypto, about 1,200 MB/s.

The released scripts rely on SmithSoft's published roots, built in, so a certified result can't be forged.
`js/scripts/publisher-test-build.mjs` makes a **test build** that
trusts the test root of `spec/fixtures/publisher` instead, for tests and demos; its results say `test: true`. Never
publish one.

### 26.6 In the viewer

The viewer (section 24) checks every file it opens and shows the result in a bar of its own, under its header, never
inside the document:

- **Verified publisher** (or **Verified individual** for a sole trader): the name, the document's kind and code, and
  under **Details** the registration number, country and domain, when it was time-stamped, the credential that signed,
  any co-signers, the signed facts, and how fresh the revocation check is. An encrypted file shows who published it
  before its key or password is typed, and its facts once it opens.
- **Withdrawn** or **Replaced**, **Signed** (by a key SmithSoft doesn't certify: no name), or **Not valid** with the
  reason in plain words. A file without a publisher signature shows no bar.
- **Sealed:** a certified document is shown without the network: its package's `allowedOrigins` are ignored, and the
  viewer says the document asked for the internet (spec 6.9.8).
- **Embedded in another site's page**, the viewer shows no name, only that the file is signed: the page around it could
  draw anything beside it. A page opened from disk that shows the viewer from disk counts as the same site in Chrome,
  Edge and Safari (Firefox doesn't say where the page around a frame comes from).

The demo gallery's `signatures.html` shows each result in a test build of the viewer, marked TEST.

### 26.7 What each result looks like

The bar shows every file's state as an icon, whose name appears on hover and to screen readers: an **i** for not
signed, a **pen** for signed, a **seal with a tick** for a verified publisher, and a **warning sign** for not valid
or damaged (withdrawn and replaced have their own). The pictures of verified results come from the **test build** of the
viewer, so they say **TEST** and that the file was signed under a test root. Once SmithSoft's certification service
launches, a file it certifies shows the same bar in the released viewer, in green, without "TEST". Learn the bar's place: it is part of the viewer, above the document's tabs. Anything inside the document's
own page is the document's, and proves nothing.

**Verified publisher:** the name from the certificate SmithSoft issued, the document's kind and code.

![The bar for a verified publisher: the name, payslip and its code](images/publisher/verified-publisher.png)

**Details** adds what SmithSoft verified (registration number, country, domain), when the signature was time-stamped,
the credential that signed, any co-signers, the facts signed with the document, and how fresh the revocation check is.

![The bar's details: registration, country, domain, document, time-stamp, credential, signed facts and the revocation check](images/publisher/verified-publisher-details.png)

**Verified individual:** a sole trader, with the trading name.

![The bar for a verified individual: Thandi Mokoena, trading as TM Bookkeeping](images/publisher/verified-individual.png)

**A certified document** is shown without the internet, so what it shows can't change, and the viewer says so when
the document asked for it.

![A certified payslip in the viewer: the bar above the tabs, the note that it is shown without the internet, and the payslip](images/publisher/certified-document.png)

**Withdrawn** (or **Replaced**): the signature still holds, but the publisher took the document back or issued a newer
version. Don't use it.

![The bar for a withdrawn document: the publisher withdrew it on a date; its signature is still valid](images/publisher/withdrawn.png)

**Not signed:** the file has no publisher signature, so who created it, and whether it has been changed, can't be
confirmed. Rely on it only if you trust where it came from; if you expected a signature, treat it as a failure.

![The bar for a file that is not signed: who created it, and whether it changed, can't be confirmed](images/publisher/not-signed.png)

**Signed**, but who signed it isn't verified: the file hasn't changed since it was signed, but **no name is shown**,
because anyone can write any name in a certificate of their own. Treat it as unsigned.

![The bar for a file signed by an unknown key: no name](images/publisher/signed-unknown-key.png)

**Not valid:** changed after it was signed, or a signature that doesn't hold, with the reason. The data still opens, so
the file can be looked at, but it must not be relied on.

![The bar for a file changed after signing: not valid](images/publisher/not-valid-changed.png)

![The bar for a damaged signature block: not valid](images/publisher/not-valid-damaged.png)

**Damaged:** a file that isn't signed, in which a part failed its check (17.6). The viewer checks the whole file once
it has opened, so this can appear a moment after the data, also for a part no page has read yet. The data may still
show, but the file must not be relied on.

![The bar for a damaged file: part of it was changed or corrupted after it was written](images/publisher/damaged.png)

**In another site's page**, the viewer names nobody: the page around it could draw anything beside it.

![The viewer inside another site's page: Signed, with no name, and a pointer to the JAZMIN viewer or SmithSoft](images/publisher/embedded.png)

Up to 1.8.0, a file without a publisher signature showed no bar at all.

---

## 27. Python guide

<a id="27-python-guide-reading"></a>

The Python package reads JAZMIN files: every row, the rows a filter selects, a count, one row by its number, and a
whole-file check. Since version 0.2.0 it reads files shared with access keys (section 15), which 0.1.0 refuses with
`JazminUnsupportedError`, and lists and reads embedded files (section 19). Since version 0.3.0 it also **writes
files** (section 27.7), with a key or a password when one is given, or shared with access keys; changes them in
place (sections 27.8 to 27.10); reads files behind locks, masked columns, package settings and export shapes (all
below); and checks publisher signatures (section 26) with `jazmin.verify_publisher`, with the same results as the
other libraries. Since version 0.4.0 updates also take files shared with access keys, and grant and revoke keys; appends
grant keys too; and both keep stored files, locks and masked columns. Since version 0.5.0 it writes pandas and Arrow
tables as they are, and an update also changes tables, sort orders, indexes, files, settings and locks. Since version
0.6.0 it reads and writes CSV (section 27.11), compacts a file, reports progress while writing, gives a key more
access or takes access away, gives a file new keys, does the owner's side of online keys and locks (a key service),
and gives a masked column as one column, as viewers show it. Since version 0.7.0 a file that takes the place of
another keeps its owner, its group and its access list, `reader.access` says who a shared file is shared with, and
Arrow output and pandas give a masked column as one column when asked.

The reading is done by a Rust core in this repository, behind a Python module, so no JavaScript or .NET is needed.
A runnable tour of the same calls is [python/examples/quickstart.py](../python/examples/quickstart.py).

### 27.1 Install

```bash
pip install jazmin            # Python 3.9 or later
pip install jazmin[pandas]    # with pandas, for to_pandas()
pip install jazmin[arrow]     # with pyarrow, for to_arrow() (since version 0.3.0) and to write tables
```

There is a ready-built wheel for Linux (x86-64 and arm64; glibc 2.28 or later, or musl as on Alpine), Windows
(x86-64, and arm64 with Python 3.11 or later) and macOS (arm64 and x86-64). Anywhere else, pip builds the source
package, which needs a Rust toolchain and a C compiler.

### 27.2 Opening and reading

```python
import jazmin

with jazmin.open("people.jzm") as reader:           # a path, or the file's bytes
    reader.columns          # [{'name': 'id', 'type': 'int', 'nullable': False, ...}, ...]
    reader.row_count        # also len(reader)
    reader.metadata         # the file's own metadata, a dict

    for row in reader:                              # every row, as a dict
        ...
    for row in reader.rows(select=["id", "name"], offset=100, limit=50, reverse=True):
        ...
    reader.get(250)                                 # one row by its number
    reader.verify()                                 # checks every part of the file
    reader.verify(quick=True)                        # a plain file without decompressing: faster (17.6)
```

Rows are read a part of the table at a time, so a loop over a large file holds one part in memory, not the file.
`offset` and `limit` are whole numbers from 0: a negative one is a `JazminValidationError` (up to 0.6.0 an
`OverflowError`), in every call that takes them.
`with` closes the file when the block ends; `reader.close()` does the same, at once, on every system.

A file with a key or a password, and a file with several tables (section 23):

```python
reader = jazmin.open("secret.jzm", key=key_text)            # "jzk1-..."
reader = jazmin.open("locked.jzm", password="correct horse")

with jazmin.open("shop.jzm", table="orders") as orders:
    customers = orders.table("customers")           # the same open file; closing either closes it
```

Keep keys out of source code, as in section 10. Python cannot wipe text from memory, so do not hold a key in a
long-lived variable.

**A file shared with access keys** (section 15; since version 0.2.0) opens the same way, with its owner key or with
an access key:

```python
with jazmin.open("shared.jzm", key=access_key_text) as reader:   # "jza1-..."
    reader.columns          # the columns this key was granted
    reader.row_count        # the rows this key was granted
    for row in reader.find({"score": {"gte": 50}}):
        ...
```

The file's signature is checked before anything is read, and that it was signed by the owner of the key: a file
that someone else wrote or changed does not open. A filter on a column the key cannot see is an unknown column
(`JazminValidationError`), and `reader.get(n)` of another key's row is a `JazminKeyError`. `reader.verify()` is for
the owner key. A key that has expired raises `JazminAccessExpiredError`. A masked column (section 15.7) is
read once its lock is opened: see "Masked columns" in 27.5.

An online key (one that needs an unlock token from the owner's key service, section 18) raises
`JazminUnlockRequiredError` when it is given alone. Since version 0.3.0 it opens the file with its token
for that file:

```python
with jazmin.open("shared.jzm", key=access_key_text, unlock_token=token_text) as reader:   # "jzu1-..."
    ...
```

A token that is mistyped, or is another file's, raises `JazminKeyError`. To check a file as at another time than
now, for example in a test of a key that expires, give `now`, a `datetime` with a time zone:
`jazmin.open(path, key=key, now=datetime(2030, 1, 1, tzinfo=timezone.utc))`.

**A key that expires keeps a record of its last use** (section 18; since version 0.3.0), as in JavaScript
and .NET: one small file for the file and the key, in a folder of the user's own
(`%LOCALAPPDATA%\Jazmin\access-state` on Windows, `~/.jazmin/access-state` elsewhere). The three libraries share
the folder and the form of the record. When the computer's clock is more than five minutes behind the key's last
use, or the record was changed, the file is refused with `JazminAccessExpiredError`. A key that does not expire
keeps no record. `access_state="some/folder"` keeps the records elsewhere, for example for a service that runs as
a user with no home folder; `access_state=False` keeps none, and then a clock set back is not noticed.

### 27.3 Filters

A filter is the filter language of [section 8.1](#81-filter-language-reference) as a dict, so a filter written for
JavaScript or .NET works unchanged:

```python
for row in reader.find({"country": "ZA", "score": {"gt": 100}}, select=["name"]):
    ...
reader.count({"active": True})
reader.find({"or": [{"name": {"icontains": "smith"}}, {"joined": {"gte": "2024-01-01"}}]})
```

A value in a filter may be a `Decimal`, a `date`, or a `datetime` **with a time zone**. A `datetime` without one is
refused, because it does not say which moment it means.

A filter reads only the parts of the table that may hold its rows, as in the other libraries (section 9.8): chunk
statistics, sorted indexes and trigram indexes are all used. Every row read is still checked against the whole
filter, so the rows are the same with or without indexes.

### 27.4 Types

| In the file | In Python |
|---|---|
| `int` | `int` |
| `float` | `float` |
| `decimal` | `decimal.Decimal`, with the digits as written (`250.50` stays `250.50`) |
| `string` | `str` |
| `bool` | `bool` |
| `datetime` | `datetime.datetime` in UTC (`tzinfo=timezone.utc`), to the millisecond |
| `binary` | `bytes` |
| `json` | what `json.loads` gives |
| `list` | `list` |
| `object` | `dict`, by the names of its fields |
| null | `None` |

Python's `datetime` holds the years 1 to 9999. A date in a file outside them raises `OverflowError`, naming the
column and the value.

### 27.5 pandas, and columns without pandas

```python
frame = reader.to_pandas({"country": "ZA"})          # a DataFrame; needs pandas
lists = reader.to_columns(select=["id", "score"])    # {'id': [...], 'score': [...]}; no pandas needed
```

Both take the same filter, `select`, `offset`, `limit` and `reverse` as `find`. They hold every selected value in
memory at once; for a file larger than memory, loop over `find` or `rows`.

**Arrow** (since version 0.3.0). For a large table, Arrow is about three times as fast as `to_pandas` and
takes about a third of the memory, because no Python value is made for a cell:

```python
table = reader.to_arrow({"country": "ZA"}, select=["id", "score"])   # a pyarrow Table; needs pyarrow
frame = table.to_pandas()                                            # and from there a DataFrame

stream = reader.to_arrow_ipc()               # the same as an Arrow IPC stream, in bytes: no other package needed
polars.read_ipc_stream(stream)               # for polars, DuckDB, Arrow in another language, or a file

page = reader.get_rows(start=1000, count=100)   # a live-row window as an Arrow IPC stream, for a data grid or viewer
```

`get_rows(start=, count=)` is a convenience for the common page-by-position read: the `count` **live** rows beginning
at the `start`-th live row, as one Arrow IPC stream. It is exactly `reader.to_arrow_ipc(offset=start, limit=count)` —
the same bytes — and matches the other bindings (core `arrow_rows`, C `jazmin_get_rows`, .NET `GetRows`, Java
`getRows`). The positions are logical, as a query's `offset` and `limit` are, so deleted rows are skipped and not
counted (unlike `get`, which takes a stored row number). A `start` at or past the live row count gives a valid empty
stream; `count` is clamped to the live rows from `start` on, so an overrun never fails, and `count=0` gives an empty
stream.

| JAZMIN | Arrow |
|---|---|
| `bool`, `int`, `float` | `bool`, `int64`, `double` |
| `string`, `binary` | `string`, `binary` |
| `datetime` | `timestamp[ms, tz=UTC]` |
| `decimal` | `string`: the text, such as `12.50`. The field has the metadata `jazmin:type` = `decimal` |
| `json` | `string`: the JSON text, as the extension type `arrow.json` |
| `list`, `object` | `list` of the item type; `struct` of the fields |

A decimal is text because each JAZMIN value has its own number of digits after the point, and an Arrow decimal
column has one for all its values. To calculate with one, cast it: `pyarrow.compute.cast(table["balance"],
pyarrow.decimal128(18, 2))`, after `import pyarrow.compute`. Like `to_pandas`, these hold the whole result in memory.

**Embedded files** (section 19; since version 0.2.0):

```python
with jazmin.open("report.jzm", key=key_text) as reader:
    for f in reader.files:                           # {'path', 'type', 'size', 'sha256'}, in the order of the paths
        print(f["path"], f["type"], f["size"])
    pdf = reader.read_file("docs/terms.pdf")         # the whole file, as bytes
    start = reader.read_file_range("media/intro.mp4", 0, 65536)   # a part: only that part of the file is read
    for block in reader.open_file("media/intro.mp4"):   # block by block, about one block in memory at a time
        sink.write(block)                               # each block is bytes, in order
```

`read_file` checks the bytes against the file's SHA-256 and holds the whole file in memory; use `read_file_range`
for a part of a large one, or `open_file` to stream a whole file block by block without holding it all. `open_file`
returns an iterator of `bytes`: iterating it yields each block in order (the blocks join back to
`read_file(path)`), and the file's SHA-256 is checked once the last block has been read, so a damaged file raises
`JazminFormatError` at the end of the stream. It mirrors JavaScript's `openFile` (a `Readable` stream) and .NET's
`OpenFile` (a `Stream`). Peak memory is about one block rather than the whole file: measured with `tracemalloc` on a
64 MiB embedded file (256 blocks of 256 KiB), `read_file` peaks at 64.0 MiB while `open_file` peaks at about 512 KiB
— 0.78% of the file size, roughly 128x less (median of five runs each). With an access key, `files` lists the files
that key was granted, and any other path raises `JazminValidationError`, as a path the file does not have. A locked
file (section 19.6) raises `JazminUnsupportedError`: Python cannot unlock one yet.

**Package settings and actions** (section 19; since version 0.3.0). `reader.package` is the file's
package settings as a dict (`entry`, `title`, `pages` and so on), or `None` for a file with none; every key reads
them. Each entry of `reader.files` also has `actions`, what viewers may do with the file:

```python
with jazmin.open("report.jzm", key=key_text) as reader:
    reader.package                 # {'entry': 'index.html', 'title': 'Report', ...} or None
    for f in reader.files:
        f["actions"]               # {'save': False} : everything but saving it; {} : everything
```

An action that is not in the dict is allowed. Actions steer viewers; they do not stop the library:
`read_file` reads any file the key sees.

**Saved shapes** (section 21.7; since version 0.3.0). `reader.shapes` lists the export shapes saved in
the file that this key can use, in the order of their names:

```python
with jazmin.open("clients.jzm", key=key_text) as reader:
    for s in reader.shapes:
        s["name"], s["description"]    # 'People by country', 'How many people live in each country' (or None)
        s["default"]                   # True for the one to offer first
        s["table"]                     # the table it reads; None is the file's first table
        s["shape"]                     # the export shape, a dict
```

With an access key, a shape that uses a column the key cannot see is left out.

**Running an export shape** (section 21; since version 0.3.0). `reader.to_json(shape)` gives the JSON
text of an export shape: a template that turns the table's rows into nested JSON, with lists, groups, sorts,
limits and totals. The shape is a dict, or the name of a shape saved in the file:

```python
import json
from decimal import Decimal

with jazmin.open("clients.jzm", key=key_text) as reader:
    by_country = {
        "$groupBy": "country",
        "$sort": ["country"],
        "$rows": {
            "country": "country",
            "people": {"$count": True},
            "total": {"$sum": "balance"},
            "first": {"$rows": {"id": "id", "name": "name"}, "$limit": 3},
        },
    }
    text = reader.to_json(by_country)                        # '[{"country":null,"people":20,"total":...'
    text = reader.to_json(by_country, pretty=True)           # indented by two spaces
    text = reader.to_json(by_country, filter={"active": True})   # only the rows the filter selects
    text = reader.to_json("People by country")               # a saved shape, by its name

    data = json.loads(text, parse_float=Decimal)             # numbers are exact in the text: keep them so
```

The text is the same as the JavaScript library writes for the shape. A mistake in the shape is a
`JazminValidationError` that names its place (`Shape at people[].town: unknown or hidden column 'town'`), before
any row is read. A saved shape reads the table it was saved for; a shape given as a dict reads the reader's table
(`reader.table("fees").to_json(...)` for another).

A shape can link to the file's other tables (`$from` with `$on`, section 21.6): the linked table is read once,
with the same key, so an access key links only the rows and columns it was granted.

```python
with jazmin.open("statements.jzm", key=key_text) as reader:
    clients = {
        "$rows": {
            "name": "name",
            "last": {"$from": "transactions", "$on": {"client_id": "id"},      # their column: our column
                     "$rows": {"date": "date", "amount": "amount"}, "$sort": ["-date"], "$limit": 3},
            "totals": {"$from": "transactions", "$on": {"client_id": "id"},
                       "$one": {"count": {"$count": True}, "sum": {"$sum": "amount"}}},
        }
    }
    text = reader.to_json(clients)
```

A link keeps in memory what it can still write: the totals of each client for `$one`, three rows of each for the
list above. A linked list without a limit keeps every linked row of the columns it uses.

`reader.to_xml(shape)` gives the same shape as XML (section 21): an object's members are child elements, a list
is an element whose items are child elements, and a null is left out.

```python
    text = reader.to_xml(clients)                            # <?xml ...?><export><item><name>...
    text = reader.to_xml(clients, root="clients")            # the root element's name
    text = reader.to_xml("People by country", filter={"active": True})
```

A list's items are named `item`, or what the list's `$xmlItem` says. A name that is not an XML name is written as
`<field name="first name">`. A value with a character XML 1.0 cannot hold (a control character other than tab
and line breaks) is a `JazminValidationError`: nothing is changed silently.

**Files behind locks** (section 19.6; since version 0.3.0). In a shared file the owner can put embedded files behind a lock: a key that
sees such a file reads it only once the lock is opened, with a password, with an unlock token from the owner's
key service, or with both.

```python
with jazmin.open("clients.jzm", key=access_key) as reader:
    reader.locks        # [{'id': 'contracts', 'kind': 'password', 'unlocked': False, 'key_service': None}]
    [f["lock"] for f in reader.files]                        # each file's lock: 'contracts', or None
    reader.unlock("contracts", password="the password")      # a password lock
    reader.unlock("payroll", unlock_token="jzf1-...")        # an online lock: the token from the key service
    reader.unlock("board", password="...", unlock_token="jzf1-...")   # a lock of both kinds
    contract = reader.read_file("contracts/2026.pdf")
```

A lock stays open while the file is open. Reading a file whose lock is closed raises `JazminFileLockedError`; a
wrong password or token raises `JazminKeyError`; a lock the key does not see raises `JazminValidationError`. The
owner key opens every lock. For an online lock, `key_service` is the address the owner chose for getting its
token: this package does not contact it.

**Masked columns** (section 15.7; since version 0.3.0). The owner can mask a column: a key that was granted it sees that it is there,
and what the owner chose to show of each value (`••••4821`), and reads the values only once the column's lock
is opened. The locks are the same as for files.

```python
with jazmin.open("clients.jzm", key=access_key) as reader:
    reader.masked       # [{'column': 'account', 'type': 'string', 'group': 'mask.account', 'shown': 'account_shown',
                        #   'unmasked': None, 'at': 3, 'lock': {'id': 'accounts', 'kind': 'password', 'unlocked': False, ...}}]
    [c["name"] for c in reader.columns]                    # no 'account' yet; 'account_shown' is an ordinary column
    reader.unlock("accounts", password="the password")
    [c["name"] for c in reader.columns]                    # 'account' is the fourth column ('at': 3)
    reader.find({"account": {"startsWith": "62"}})         # and is filtered and read as any column
```

`shown` names the column with what a masked value shows. When the owner masked only some rows, `unmasked` names
the column with the values of the other rows, and the masked column is null there. These two are ordinary
columns, read with or without the lock. Rows that were being read when a lock was opened keep the columns they
started with. A key that was not granted a masked column sees nothing of it.

Since version 0.6.0: `find` and `rows` give the three columns as they are stored, or with `masked="merge"` one
column for each masked column, as the viewer shows it and as JavaScript's `maskedView` gives it (section 15.7):

```python
    reader.find({"branch": "George"}, masked="merge")      # 'account' in every row: '••••-••••-••••-4821' until unlocked
    reader.rows(masked="merge", reveal_masked=False)       # what values show, also once unlocked
    reader.rows(masked="merge", reveal_masked=["account"]) # only these columns give their values
    reader.masked_view()                                   # {'columns': [...], 'select': [...]}, or None: no masked column
```

A row's value is its unmasked value when it has one, else its value when the lock is open and the column is
revealed, else what it shows (the shown column, or `••••` when the mask shows nothing). A column that may hold
what values show is text; one that is revealed has its own type. `select` names the view's columns, in the order
wanted (the shown and unmasked columns are not among them); a filter names the columns as stored.
`masked_view(select, reveal)` gives the view's `columns`, as `reader.columns` gives a table's, and the stored
columns it reads (`select`).

`to_pandas`, `to_arrow`, `to_arrow_ipc` and `to_columns` give the columns as stored too, and take the same two
arguments (since 0.7.0):

```python
    table = reader.to_arrow(masked="merge")                       # 'account' is a text column until its lock is open
    frame = reader.to_pandas(masked="merge", reveal_masked=False) # what values show, also once unlocked
```

### 27.6 Errors

| Exception | When |
|---|---|
| `jazmin.JazminFormatError` | The file is not a JAZMIN file, or is damaged |
| `jazmin.JazminKeyError` | No key, the wrong key or password, a key for a file that has none, or a row that this access key cannot see |
| `jazmin.JazminFileLockedError` | The embedded file is behind a lock that `reader.unlock` has not opened (a `JazminKeyError`) |
| `jazmin.JazminAccessExpiredError` | The access key has expired, or the clock is behind the time the file was written (a `JazminKeyError`) |
| `jazmin.JazminUnlockRequiredError` | The access key is an online key and no unlock token was given (a `JazminKeyError`). Since 0.6.0: from `jazmin.open` it has `file_id` and `key_id`, what a program sends to the key service. In 0.2.0: every online key |
| `jazmin.JazminValidationError` | The request is wrong: an unknown column or table (or one this access key cannot see), a bad filter, a row that is not there |
| `jazmin.JazminUnsupportedError` | A valid file, or a part of one, that this version does not read yet |
| `OSError` (`FileNotFoundError`, ...) | The file could not be read from disk |
| `ValueError` | The reader was used after `close()` |
| `TypeError` | A filter that is not a dict, or a value in it that a filter cannot hold |

The `Jazmin...Error` classes are all `jazmin.JazminError`. A key or a password is never part of a message.

### 27.7 Writing a file

Since version 0.3.0. The package writes a file of one table or several, with no key or encrypted
with a key or a password; a column may be a list or an object (section 4.2).

```python
import jazmin
from datetime import datetime, timezone
from decimal import Decimal

columns = [
    {"name": "id", "type": "int", "nullable": False},
    {"name": "name", "type": "string"},
    {"name": "paid", "type": "decimal", "description": "What was paid"},
    {"name": "at", "type": "datetime"},
]

with jazmin.Writer("payments.jzm", columns, metadata={"title": "Payments"}) as writer:
    writer.write_row({"id": 1, "name": "Thandi", "paid": Decimal("120.50"), "at": datetime.now(timezone.utc)})
    writer.write_row((2, None, Decimal("80.00"), None))      # or values in the order of the columns
    writer.write_rows(rows_from_somewhere())                 # any iterable, read a row at a time

jazmin.write("copy.jzm", columns, rows)                      # the same in one call: gives the number of rows
```

**Tables of other packages** (since version 0.5.0). In place of rows, give a pandas `DataFrame`, a pyarrow `Table`,
`RecordBatch` or `RecordBatchReader` (read a batch at a time), or another table that gives Arrow data, such as polars'.
It needs pyarrow 14 or later: `pip install jazmin[arrow]`.

```python
jazmin.write("people.jzm", rows=frame)                 # the columns are the table's own
jazmin.write("people.jzm", columns, frame)             # or those you give, found by name
jazmin.append("people.jzm", insert=more)               # and in append, update and Writer.write_rows
```

- **Columns left out** come from the table's types: integers are `int`, floating-point numbers `float`, text and
  categories `string`, timestamps `datetime`, `list` and `struct` a `list` and an `object`. Give the columns for a
  `json` column, for a column with no values, and when a column may not be null.
- **Columns given** take what loses nothing: integers in a `float` column, text of digits in a `decimal` one, JSON text
  of Arrow in a `json` one (of a DataFrame, any values), and floats that are whole numbers in an `int` one, as pandas
  makes of integers when some are missing. A column the table has not is null; one JAZMIN has not is refused.
- **pandas:** missing values (`NaN`, `NaT`, `None`) are null. `Decimal` values keep their digits. An index with a name is
  written as a column, and one without is not. Column names must be text.
- **Refused, with what to do:** timestamps with no time zone (`frame["at"].dt.tz_localize("UTC")`), dates, times,
  durations, maps, and integers over 64 bits.

Writing rows:

- A column is a dict, as `reader.columns` gives it: `name`, `type` (`bool`, `int`, `float`, `decimal`, `string`,
  `datetime`, `binary`, `json`, `list` or `object`), and when wanted `nullable` (`True` when left out), `description` and
  `attributes`. So a table that was read can be written again:
  `jazmin.write("copy.jzm", reader.columns, reader, metadata=reader.metadata)`.
- A row is a dict by the columns' names (a name left out is null; a name the table has not is refused), or a list
  or tuple of values in the order of the columns.
- A column of type `list` has an `item` (a column; its name may be left out), and one of type `object` has
  `fields` (a list of columns), to 64 levels: `{"name": "tags", "type": "list", "item": {"type": "string"}}`. A
  list's value is a list or a tuple; an object's is a dict by its fields' names, where a field left out is null and
  a name it has not is refused. They are stored by field, so a filter on a field inside passes over chunks
  (section 6.2). A value that does not fit names where: `Column 'staff[].tags[]' is string: ...`.
- A value must be of its column's Python type, the types of section 27.4. An `int` is also taken in a `float` or
  a `decimal` column, and text of digits in a `decimal` column; a `bool` is not a number and a `float` is not a
  decimal. A `datetime` must have a time zone and is kept to the millisecond. A `json` value is what `json.dumps`
  takes. A row that is refused (`JazminValidationError`, naming the column) is not written, and the writer goes on.
- In a `with` block the file is finished when the block ends, and removed if the block fails. Without one, call
  `finish()`: a file that was not finished is not a JAZMIN file. `abort()` removes it. `jazmin.write` leaves no
  file when a row is refused or the rows fail.
- One chunk of rows is in memory (`chunk_rows`, 4,096, or about `chunk_bytes`, 1 MB), however many are written.
  `codec="none"` writes without compression; `level` is 0 (fastest) to 10 (smallest).
- `indexes=[("country", "sorted"), ("name", "trigram")]` gives the table indexes (section 7): each the pair
  `(column, kind)` or a dict with `column` and `kind`, as `reader.indexes` gives them. `sorted_by=["country",
  "name"]` says the rows come sorted by those columns, nulls first; the writer does not sort, and a row that is
  out of the order is refused: `Row 7 is out of order for sorted_by [country, name]`. A sorted index on the
  first column of the order is not written, because readers do not need it. A file that was read is written
  again with both: `jazmin.write("copy.jzm", reader.columns, reader, indexes=reader.indexes,
  sorted_by=reader.sorted_by)`. Indexes are built in memory while the rows are written, so their memory grows
  with the rows: 200,000 rows of 9 columns with five indexes took 43 MB, against 15 MB without.
- Several tables (section 23): give `tables` in place of `columns`, each a dict with the table's `name` and
  `columns`, and when wanted its own `indexes` and `sorted_by`. Rows go to the first table until
  `writer.start_table("countries")` starts another; tables are written in any order, each once, the file lists
  them in the order they were given, and one that is never started is written with no rows. In one call:
  `jazmin.write("both.jzm", rows={"people": people, "countries": countries}, tables=tables)`, where a table left
  out of `rows` is written with no rows. `writer.table` is the name of the table rows go to. What is wrong in a
  table is refused before a file is made, and says which table. Read one with `jazmin.open("both.jzm",
  table="countries")`.
- A key or a password (section 10): `jazmin.write("people.jzm", columns, rows, key=key)`, or `password=...` in
  its place, encrypts the whole file; `jazmin.generate_key()` gives a new key (`jzk1-...`), and
  `jazmin.open("people.jzm", key=key)` reads the file. One of the two, not both; an empty password or a mistyped
  key is refused before a file is made. `kdf_iterations` is the rounds that make a password into the key
  (600,000 when not given; 1,000 to 10,000,000). A key that is lost cannot be made again. Measured, 200,000 rows of 9 columns from tuples, five runs: 613 to 640 ms and 15.9 to 16.0 MB with a key,
  against 603 to 645 ms and 15.5 to 15.8 MB with no key; 713 to 736 ms with a password of 600,000 rounds
  (TASKS H-44: the key is made from the password twice).
- Shared with access keys (section 15): `jazmin.write("pay.jzm", columns, rows, key=owner, access={"partition_by":
  "branch", "column_groups": {"pay": ["salary", "bonus"]}, "grants": [{"key": thandi, "rows": ["George"],
  "columns": ["*"]}]})`. The file's `key` is then its owner key, which reads everything;
  `jazmin.generate_access_key(owner)` makes an access key (`jza1-...`), and each grant says which partitions
  (`rows`) and which column groups (`columns`) its key reads: `"*"` is all of them. Say both: one left out is all
  of them too, with a `FutureWarning` (since 0.7.0), and the next major version refuses it (section 15.5). Give the rows a
  partition at a time. With `tables`, each table has its own `partition_by` and `column_groups`. A grant may
  have `"expires"` (a datetime with a time zone: the key opens the file until then) and `"unlock_token"`
  (from `jazmin.generate_unlock_token()`: an online grant, whose key opens the file only together with the
  token, section 18). A grant's `"files"` (`"*"` or a list of file groups) gives its key the stored files
  and saved shapes of those groups, besides the group `"*"` and those named as its partitions. Measured, 200,000 rows of 9 columns from tuples, a country at a time, five runs: 605 to 648 ms and 16.3 to
  16.6 MB shared (6 partitions, 2 column groups, 2 access keys), against 597 to 626 ms and 15.4 to 16.0 MB
  with no key and 589 to 618 ms with a key.
- Locks and masked columns (sections 19.6 and 15): `locks=[{"id": "contracts", "password": "..."}]` gives the
  file its locks, each with a `password`, an `unlock_token` (from `jazmin.generate_file_unlock_token()`, `jzf1-...`)
  or both, and when wanted `iterations` and `key_service`; `writer.add_file(..., lock="contracts")` puts a stored
  file behind one. A column's `"mask": {"lock": "pay", "show": {"last": 4}, "rows": {"grade": {"gte": "M1"}}}`
  masks it: `show` is `"none"`, `{"last": n}`, `{"first": n, "last": n}`, `{"keep_format": True, "last": n}`
  or `{"column": name}` (spelled `keepFormat` in JavaScript and `KeepFormat` in .NET), and `rows` a filter of
  the rows that are masked. Grants name `mask.<column>` to give a key the column, masked; `"columns": "*"`
  includes it. A column group of your own cannot have that name, nor `mask.<column>.open`, with other columns in it.
  Only in a file shared with access keys. Measured, 200,000 rows of 9 columns, seven runs: 570 to
  586 ms with two masked columns, against 472 to 491 ms with none.
- Embedded files (section 19): `writer.add_file("index.html", "<h1>Report</h1>")` stores text (as UTF-8) or
  bytes under a path, and `writer.add_file("video/intro.mp4", file="intro.mp4")` stores a file from disk, read
  a block at a time, at any time before the file is finished. `jazmin.write(..., files=[{"path": "index.html",
  "content": "..."}])` takes them as a list. `type=` gives the media type (else from the path's extension),
  `actions={"save": False}` what viewers may do with the file (its `"pdf"` may be page settings for the file's
  PDFs, such as `{"format": "A4"}`). `package` is the document's settings, under the names `reader.package`
  gives them back with: `entry`, `title`, `allowedOrigins`, `allowWasm`, `online`, `pdf`, `pages`, `files`, `keyService`,
  `edit` (what the document may change, section 19.5) and `masks` (how masked values show), as section 19 describes them, for example `package={"title": "Report", "pages": [{"path": "index.html",
  "title": "Summary"}], "pdf": {"format": "A4", "landscape": True}}`. The same bytes under several paths are
  stored once. In any file, shared ones too, where `groups=` says which keys see a file. In a shared file a stored
  file also takes `group_actions={"hr": {"save": True}, "staff": {"save": False}}` (some groups' own actions, in place
  of `actions` for those groups) and `page={"title": "Report", "order": 2}` (the file is a page of the document only
  its groups' keys know of, as `GroupPage` in section 19.3); the owner reads `groups`, `group_actions` (when the
  groups' actions differ) and `page` back on `reader.files[i]`. Change files
  are not written or applied yet: use the JavaScript or .NET library for those. Measured, a file of 300 MB
  of random bytes, five runs: from disk in 4.7 to 6.1 s with 12.6 to 13.3 MB of memory; from `bytes` in 5.0 to
  6.2 s, with the 300 MB you hold.
- Saved export shapes (section 21): `jazmin.write(..., shapes=[{"name": "People by country", "shape": {...},
  "default": True}])` keeps shapes in the file by name, each a dict as `reader.shapes` gives it back (`name`,
  `shape`, and when wanted `description`, `default`, `table` and `groups`); `reader.to_json("People by country")`
  runs one. Each is checked against the tables before anything is written; in a shared file, also against
  every key that sees it, which must see each column it uses.

Since version 0.6.0: `progress=` in `jazmin.write`, `jazmin.Writer`, `jazmin.from_csv` and
`jazmin.import_csv_file` takes a function that is told how far the writing is, as an update's is (section 27.8):
`{"stage": "write", "done": 200000, "total": None}` after each chunk of rows (the rows written so far, of all
tables; a writer does not know how many are to come) and `{"stage": "indexes", "done": 1, "total": 2}` after each
of a table's indexes. An exception it raises stops the writing and is raised by the call that was writing; with
`progress`, Ctrl+C stops it between two chunks too. `jazmin.write` and a `with` block then leave no file. The
function must not use the writer itself.

### 27.8 Updating a file

Since version 0.3.0. `jazmin.update` changes a file's rows and metadata and writes it again in its place, as
`update()` does in JavaScript (section 11), with the same results:

```python
done = jazmin.update("people.jzm",
                     insert=[{"id": 9000, "name": "Lerato"}],
                     upsert=[{"id": 20, "name": "Thandi"}], key_columns=["id"],
                     delete={"country": "NA"},
                     set={"active": False}, where={"id": {"lt": 10}},
                     metadata={"version": 2})
# {'row_count': ..., 'inserted': ..., 'updated': ..., 'deleted': ...}
```

- The names are JavaScript's in Python's spelling: `key_columns` for `keyColumns`; the counts are `row_count`,
  `inserted`, `updated` and `deleted`. Rows are dicts or tuples, as `jazmin.write` takes them.
- The changes are for the first table; `tables={"countries": {...}}` gives other tables' changes, and the result
  then has each one's counts under `tables`. The first table can be named in `tables` too, in place of the other
  arguments: giving its changes both ways is refused. The order of the names in `tables` makes no difference.
  **From 0.3.0 to 0.6.0 the first table was taken there only when it was named first:** named after another
  table it was refused (`tables: give table 'a''s changes either in tables or with the other arguments, not both`)
  and the file was left as it was. With those versions, name the file's first table first.
- A file with a key or a password needs it, and is written again with it. If anything fails, the file is as it
  was.
- Since version 0.4.0, a file shared with access keys is updated with its owner key. `revoke=["jza1-..."]` takes keys' access away, and
  `grants=[{"key": "jza1-...", "rows": ["ZA"], "columns": "*", "label": "Thandi"}]` gives access, as in `jazmin.write`. A grant of a
  key that has one **replaces it whole**: `rows` or `columns` left out mean every one (section 15.5). Only its `edit` limit is kept
  unless you give one (`{}` for no limit). Keys not named keep their grants, an online key its unlock token; a grant
  that has expired is dropped. A revoked key opens nothing of the new version, but still opens an old copy.
- Since version 0.4.0, stored files, the document's settings and saved shapes stay as they are, for the keys that saw
  them.
- Since version 0.4.0, locks and masked columns stay too: the passwords and unlock tokens already given out open the new version. A row
  added or changed is masked, or not, by the mask's `rows`. Set the masked column itself: the columns made from it
  (`<column>_shown`, `<column>_unmasked`) are refused in `set`. A column masked in some rows only cannot be one of the
  `key_columns`.
- Since version 0.5.0, `add_files=` and `remove_files=` change the stored files, `add_shapes=` and
  `remove_shapes=` the saved shapes, and `package=` the document's settings:

  ```python
  jazmin.update("report.jzm",
                add_files=[{"path": "terms.pdf", "file": "new-terms.pdf"}], remove_files=["draft.txt"],
                package={"entry": "index.html", "title": "Report, March"},
                add_shapes=[{"name": "Names", "shape": {"$rows": "name"}}], remove_shapes=["Old"])
  ```

  Files and shapes are dicts as `jazmin.write` takes them (section 27.7); one whose path or name is there already is
  replaced whole, its groups, actions and lock too. The bytes of a removed or replaced file are gone from the new
  version. `package=` replaces **all** the settings, so give those you want to keep as well; a file they name cannot be
  removed. All of this is checked before the new version is written.
- **Changing `package["edit"]` in a shared file whose keys have limits** keeps the limits, also when the settings allow
  no more than a limit does (spec 7.9.1). Version 0.5.0 left such a limit out: section 19.5 says what to do.
- Since version 0.5.0, `indexes={"name": ["sorted", "trigram"], "note": None}` gives the indexes a
  column has afterwards (None or `[]` for none; columns not named keep theirs), and `columns=` gives lists and objects
  new fields, as `jazmin.append` takes them (section 27.9). Both may be given for other tables too, in `tables=`.
- Since version 0.5.0, `sorted_by=["country", {"column": "name", "nocase": True}]` puts every row in a
  new order (`[]` for none), as `jazmin.write` takes it. Rows equal in it keep the order they had. Up to 25,000 rows, or
  about 32 MB of them, are sorted in memory; a larger table goes through temporary files in the system's temp folder,
  each encrypted with a key made for it and never kept, and deleted afterwards. The old first sort column gets a sorted
  index, unless `indexes` names it.
- Since version 0.5.0, tables are added, removed and renamed, and the links between them (23.6)
  changed, by the rules of 23.5:

  ```python
  jazmin.update("statements.jzm", key=owner,
                add_tables=[{"name": "payments", "columns": payment_columns, "sorted_by": ["client_id", "date"],
                             "partition_by": "client_id", "rows": payments}],
                remove_tables=["old"], rename_tables={"tx": "transactions"}, links=[...])
  ```

  `rows` is any iterable, such as a generator, or a pandas or Arrow table. It is read while the table is written, so
  the rows need not all be in memory, and with `sorted_by` they may come in any order. `tables` names a table as the
  file has it now; the counts it gives use the names afterwards.
- Since version 0.5.0, `compact_indexes=True` or `False` writes the sorted indexes compact or not
  (section 3.3). Without it they stay as the file has them; earlier versions always wrote them plain.
- Since version 0.5.0, `progress=` takes a function that is told how far the update is, and can stop
  it (section 16). Ctrl+C stops an update too: the file is then as it was.
- Since version 0.5.0, `locks=[...]` and `remove_locks=[...]` add, change and remove the locks of a
  shared file (section 19.6). A lock with a new password no longer opens with the old one; `"online": True` goes on with
  the unlock token it has.
- Since version 0.5.0, `masks=` masks columns of a shared file, or changes or takes away the masks
  they have (section 15.7), for other tables in `tables=`:

  ```python
  jazmin.update("staff.jzm", key=owner,
                masks={"phone": {"lock": "pay", "show": {"last": 4}}, "salary": None})   # None: no mask any more
  ```

  Every key that had the column gets it masked, or reads it again once the mask is gone; no other key gets it. Filters,
  `set` and `key_columns` in the same update name the column itself, and find its values in every row.

- Since version 0.7.0: `reader.access` says how a shared file is shared, as `reader.access` does in JavaScript
  (section 15): with the owner key the list of grants, each by its key's id (`jazmin.access_key_id`) and never by
  its key; with an access key what that key opens, when it expires and its limit. `None` for a file that is not
  shared.
- Since version 0.6.0: `jazmin.grant_access("team.jzm", owner, thandi, rows=["ZA", "NA"])` and
  `jazmin.revoke_access("team.jzm", owner, thandi)`, as `grantAccess` and `revokeAccess` in JavaScript (section 15).
  `grant_access` takes `rows`, `columns`, `label` and `edit` (a limit, as a grant takes it; `{}` for none), and
  the key keeps what is not given: its rows, column groups, label, the time it expires, that it is an online key
  and its unlock token, its file groups and its limit. `grants=[...]` in `jazmin.update` puts a whole grant in the
  place of the old one instead. A key with no grant, or one whose time has passed, gets every row and column
  group unless told otherwise (since 0.7.0 with a `FutureWarning` when its rows or its columns are not
  given, section 15.5). Both write the file again with new secrets, and give what `update` gives.
- Since version 0.6.0, for a key service (section 18): `jazmin.inspect("statement.jzm")` gives what a file says
  with no key, as a dict: `file_id`, `version`, `encrypted`, `password_protected`, `access_controlled` and
  `appended`. With the owner key, `jazmin.issue_unlock_token("statement.jzm", owner, key_id)` gives the unlock
  token of an online key, by the key or its id (`jazmin.access_key_id(key)`), and raises
  `JazminAccessExpiredError` once the grant's time has passed (`now=` gives the time to check at);
  `jazmin.list_unlock_tokens("statement.jzm", owner)` gives every online key's
  `{"key_id", "label", "expires", "token"}`, and `jazmin.access_key_of("statement.jzm", owner, key_id)` the access
  key an id names. For online locks on stored files (section 19.6): `jazmin.list_file_unlock_tokens(file, owner)`
  gives `{"lock_id", "kind", "key_service", "token"}` for each, and
  `jazmin.issue_file_unlock_token(file, owner, lock_id)` one token, for `reader.unlock(lock_id, unlock_token=...)`.
  None of them changes the file.
- Since version 0.6.0: `jazmin.rotate_key("people.jzm", key=old, new_key=new)` writes a file again under another
  key, or a password (`new_password=`, with `kdf_iterations=`), as `rotateKey` in JavaScript (section 14): only
  the new one opens it, and it gives `{"bytes": ...}`. `jazmin.rotate_owner_key("team.jzm", owner)` gives a shared
  file a new owner key (made, or `new_key=`), as `rotateOwnerKey` does (section 15): every grant gets a new access
  key, and an online grant a new unlock token, and keeps everything else. It gives
  `{"owner_key": ..., "access_keys": [{"previous", "key", "label", "online", "expires", "unlock_token"}, ...]}`:
  keep it, and hand each person their new key. Copies of the old version stay readable with the old keys.
- Since version 0.6.0: `jazmin.compact("people.jzm")` is an update with no changes, as `compact()` is in
  JavaScript (section 11): the file is written again in full, without what appends left behind. It gives
  `{"row_count": ..., "bytes_before": ..., "bytes_after": ...}`, and takes `key=` or `password=`, `progress=` and
  the keywords above for how the file is written (`codec`, `level`, `chunk_rows`, `indexes`, `sorted_by`,
  `compact_indexes`). It does not regroup a shared file's partitions yet, and does not count expired grants.

### 27.9 Appending to a file

Since version 0.3.0. `jazmin.append` adds to a table of a file without writing the file again, as `append()` does
in JavaScript (section 11), with the same results:

```python
done = jazmin.append("people.jzm",
                     insert=[{"id": 9000, "name": "Lerato"}],
                     upsert=[{"id": 20, "name": "Thandi"}], key_columns=["id"],
                     delete={"country": "NA"})
# {'row_count': ..., 'inserted': ..., 'updated': ..., 'deleted': ..., 'append_count': ..., 'deleted_row_count': ...}
```

- The names are JavaScript's in Python's spelling: `key_columns`, and the counts `row_count`, `inserted`,
  `updated`, `deleted`, `append_count` and `deleted_row_count`. `table=` names the table (the first when not given).
- In a sorted table, the rows must sort at or after its last row; use `jazmin.update` for rows in the middle.
- A file with a key or a password needs it; the new rows are encrypted with the file's own keys. `<file>.lock`
  is held while it works, and by `jazmin.update` too (after version 0.5.0): a second writer gets an `OSError`. If
  anything fails, the file is as it was.
- `progress=` takes a function told how far the append is, as `jazmin.update` and `jazmin.write` do: called with
  `{"stage": "write", "done": 5000, "total": None}` as each chunk of rows is written (`"indexes"` as a table's
  indexes are built); `total` is None, since an append does not know how many rows are to come. An exception it
  raises stops the append and comes out of the call, leaving the file as it was; Ctrl+C stops it too.
- A file shared with access keys (section 15) takes appends from its owner key: the new rows go to their
  partitions, each access key sees what its grant opens of them, and every grant, with its limits, stays as it
  was. An access key is refused with `JazminKeyError`.
- `add_files=` (since version 0.4.0) stores files, each a dict as `write` takes them in `files=` (section 27.7), and `remove_files=` names the
  paths of those to remove. A file whose path is stored already is replaced; the others are not written again:

  ```python
  jazmin.append("report.jzm", add_files=[{"path": "terms.pdf", "file": "new-terms.pdf"}], remove_files=["draft.txt"])
  ```

  A removed or replaced file is no longer listed, but its bytes stay in the file until it is written again whole with
  `jazmin.update`: do that when a file must be gone.
- `grants=` (since version 0.4.0) gives keys access to a shared file, or more of it, each a dict as `write` takes them in `access` (section
  15). The key's old grant is replaced whole, but for its limit, which it keeps unless `edit` gives one, and an
  online key's unlock token, which it always keeps:

  ```python
  jazmin.append("team.jzm", key=owner, grants=[{"key": thandi, "rows": ["ZA", "NA"], "columns": "*", "label": "Thandi"}])
  ```

  An append keeps the file's secrets, so it cannot take access back: a grant that opens less than the old one, expires
  earlier or has another unlock token is refused. `jazmin.update` narrows grants, revokes keys and replaces tokens.

**The versions a file keeps** (since version 0.7.0). Every append leaves the earlier versions' bytes in place, so
the file holds its history (spec 11.3, section 17.8). `note=` on `jazmin.write`, `jazmin.append` and `jazmin.compact`
labels the version being written. `reader.versions()` lists them newest first — each a dict with `version` (0 is the
full write, *k* the file after *k* appends), `written_at` (a timezone-aware `datetime`), `note` (or `None`) and
`rows` (each table's live row count). `jazmin.open(path, as_of=k)` opens the file as it was at version *k*:

```python
jazmin.write("sales.jzm", columns=cols, rows=q1, note="Q1")
jazmin.append("sales.jzm", insert=q2, note="Q2 added")
with jazmin.open("sales.jzm") as reader:
    for v in reader.versions():                 # newest first
        print(v["version"], v["note"], sum(t["rows"] for t in v["rows"]))
q1_only = jazmin.open("sales.jzm", as_of=0)      # the file before Q2 was appended
```

A version past the newest, or a negative one, is a `JazminValidationError`. A shared file's `versions()` needs the
owner key. Files written before versions (format 1.0–1.7.x) still list their appends, found by scanning.

### 27.10 Change files

Since version 0.3.0. A document whose package has `edit` (section 27.7) takes changes to its rows as change
files, as `writeChanges` and `applyChanges` make and apply them in JavaScript (section 19.5), and a change file
one library makes, another applies:

```python
with jazmin.open("claims.jzm") as document:
    change = jazmin.write_changes(document, {"update": [{"claim": "C-1", "status": "paid"}],
                                             "delete": [{"claim": "C-2"}]})
done = jazmin.apply_changes("claims.jzm", change)
# {'sender': None, 'file_changed': False, 'updated': 1, 'added': 0, 'deleted': 1, 'conflicts': [], 'refused': []}
```

- The names are JavaScript's in Python's spelling: `file_changed`, `dry_run`. Conflicts and refusals are dicts,
  with the key as a dict by column.
- A file with a key or a password gives it, to `write_changes` and to `apply_changes`.
- In a file shared with access keys, open it with the sender's access key: `write_changes` seals the change file
  with that key's submission key and keeps to its limit (section 19.5).
- The owner applies them with the owner key: the sender is the grant whose submission key opens the change file
  (`key_id=` names it when the service that received the file knows it), and its changes are refused outside its
  partitions, column groups and limit, as section 19.5 says. A grant that expires takes a change file written and
  received (`received_at=`, a `datetime` with a time zone; now when not given) at or before it expires.
- In a sorted table, changes to rows that do not sort at its end write the file again (section 27.8), since version 0.4.0.

### 27.11 CSV

Since version 0.6.0. CSV out and in, by the rules of section 11 and with the same text as the JavaScript library
writes:

```python
with jazmin.open("customers.jzm") as reader:
    text = reader.to_csv()                                         # every row, as text
    reader.to_csv("za.csv", filter={"country": "ZA"}, select=["id", "name"], limit=1000)   # to a file: gives the row count
    reader.to_csv("customers.tsv", delimiter="\t", newline="\n")

jazmin.from_csv("id,name\n1,Thandi\n2,\n", "people.jzm")           # text (or bytes of UTF-8) to a file: gives 2
jazmin.import_csv_file("transactions.csv", "transactions.jzm",     # a CSV file of any size
                       indexes=[("account", "sorted")], key=key)
jazmin.import_csv_file("za.csv", "za.jzm", columns=[{"name": "id", "type": "int"}, {"name": "name", "type": "string"}])

jazmin.from_json('[{"id":1,"name":"Thandi"},{"id":2}]', "people.jzm")   # an array, JSON Lines or one object: gives 2
jazmin.import_json_file("events.jsonl", "events.jzm", key=key)          # a JSON file of any size
jazmin.import_json_file("za.json", "za.jzm", columns=[{"name": "id", "type": "int"}, {"name": "name", "type": "string"}])

jazmin.from_xml("<jazmin><row><id>1</id><name>Thandi</name></row></jazmin>", "people.jzm")  # tabular XML: gives 1
jazmin.import_xml_file("export.xml", "export.jzm", key=key)            # an XML file of any size, read a block at a time
```

- **Out:** a null is an empty field and the empty text is `""`. A datetime is ISO 8601 in UTC, binary is Base64,
  and a `json`, list or object value is JSON text. `filter`, `select`, `offset`, `limit` and `reverse` are
  `find`'s. `delimiter` is one character that is not a quote or a line end, and `newline` is CRLF, LF or CR;
  any other is a `JazminValidationError` and nothing is written. To a file, the rows are written a block at a time; over a file that is there the CSV is written beside
  it and takes its place when it is whole, so an export that fails part way leaves the file that was there, and
  none where none was (section 4.5; up to 0.6.0 the part that was written stayed). A masked column is written as
  one column, as JavaScript's export gives it (section 27.5): with its values once unlocked, or with
  `reveal_masked=False` (or a list of the columns to reveal) with what they show. `masked="raw"` writes the
  columns as the file stores them.
- **In, columns worked out:** the first record names the columns. A column is an int, a float or a bool only when
  every value in it is one, and text otherwise; `infer_types=False` makes every column text, which keeps codes
  such as `0042`. The file is read twice: once for the columns, once for the rows.
- **In, columns given** (`columns=`, as `Reader.columns` gives them): the header's names are found among them, in
  any order (one that is none of them, or that is there twice, is refused), and each value is read as its column's
  type, so a file goes to CSV and back with its decimals, dates and bytes. A value that is not of its type is a
  `JazminValidationError` naming its line and column. List and object columns are not read from CSV.
- Every other keyword is the writer's (section 27.7): `metadata`, `indexes`, `sorted_by`, `key`, `password`,
  `access`, `chunk_rows` and the rest. CSV that is refused leaves no file.
- No Python value is made of a cell, either way: 1,000,000 rows take under a second and 19 MB
  ([python/README.md](../python/README.md), "CSV").

### 27.12 Good to know

- **Threads:** one reader can be used from several threads; reading does not hold Python's lock. A writer is for
  one thread at a time.
- **Versions:** the Python package has its own version numbers (0.1.0 is the first), separate from the JavaScript
  and .NET libraries'. All of them read file format 1.0.
- **Measured speed and memory** are in [python/README.md](../python/README.md), with how they were measured.

### 27.13 Serving a file's embedded files

The same helpers the JavaScript library has (section 19.4), for serving a file's embedded files — the invoices,
photos or videos stored with the records — to browsers or apps. A WSGI application for Flask, Django or `wsgiref`,
and an ASGI one for Starlette or FastAPI; standard library only.

```python
import jazmin
from wsgiref.simple_server import make_server

reader = jazmin.open("claims.jzm", key=access_key)   # what this key can see is what is served
app = jazmin.serve_files(reader, prefix="/files/")    # a WSGI app; serve_files_asgi for ASGI
make_server("", 8080, app).serve_forever()
# GET /files/claims/CL-0015/photo-1.png
```

- **Byte ranges** (`Range: bytes=…`, one range per request) are served from the blocks they fall in, so a video can
  be streamed and sought without reading the whole file. Whole files stream a 256 KiB block at a time, with the
  file's SHA-256 checked at the end.
- **Caching:** each file's ETag is its SHA-256, so an unchanged file is answered with 304.
- **Only what the key can see:** other files are 404, as if absent.
- **A file behind a lock** the reader has not unlocked (section 19.6) is 403, decided before any header, so nothing
  of it is sent. Unlock the reader first (`reader.unlock(...)`) to serve it; the lock state is checked live.
- **Pages and SVG are sandboxed:** they get the document's security policy (section 24.1) and, by default, a sandbox,
  so a file's page served from your site cannot act as your site.
- **A request outside the prefix, and a 404,** go to `fallback` (another WSGI/ASGI application) when you pass one.
- **Your own server, interception or tests:** `jazmin.file_handler(reader)` gives
  `handle(path, *, method="GET", range=None, if_none_match=None)` → an object with `status`, `headers`, `body()` and
  `chunks()`, without a server. `jazmin.document_policy(reader.package)` builds the viewer's security-policy string
  on its own.
- **A page opened from disk:** `jazmin.portable_script(file, name=...)` writes the `.jzm` as a script a page can
  load (section 24.4), byte-for-byte the text the Node and .NET libraries write. `file` is a path or bytes; the file
  inside stays encrypted, so the page still needs the key.
- **The whole viewer as one file:** `jazmin.portable_html(file, name=...)` writes the web viewer as one HTML file
  with the `.jzm` inside, as the viewer's "Save as HTML" and JavaScript's `portableHtml` make it (section 24.4): the
  viewer's styles and scripts inline, the file embedded as base64. Opened from disk, offline, it shows the file as
  the viewer does and asks for its key. `file` is a path or bytes; `name` names it in the viewer. The output is
  byte-for-byte the JavaScript library's, so a copy made by any library opens the same way. The file inside stays
  encrypted. Best under about 50 MB, because the browser holds the whole file.

### 27.14 Rendering a document to PDF or an image

The same rendering the JavaScript library has (section 19.4): a file's document, run in a real browser you supply and
printed to PDF or captured as an image. The browser is yours to launch — the package depends on none — so install
[Playwright](https://playwright.dev/python/) (`pip install jazmin[render]` pulls it in; or run your own Chromium) and
pass a browser:

```python
import jazmin
from playwright.sync_api import sync_playwright

with sync_playwright() as p:
    browser = p.chromium.launch(channel="chrome")       # your own Chrome/Chromium; nothing is downloaded here
    pdf = jazmin.render_pdf("report.jzm", browser=browser, key=access_key)
    with open("report.pdf", "wb") as f:
        f.write(pdf)
    png = jazmin.render_image("report.jzm", browser=browser)   # an image of the whole page (PNG by default)
    browser.close()
```

- The page gets the viewer's **`window.jazmin` API** (section 24.1) with `jazmin.mode` `'print'`, answered from the
  file here: `query`, `count`, `rows`, `file`, `download` and the rest give exactly what the viewer gives, from the
  same shared source, so a document renders the same in Python, JavaScript and the viewer.
- **`file`** is a path, bytes or an open `Reader`; `key`, `password`, `unlock_token` and `table` open it when it is
  not already a `Reader`. **`entry`** names the page (the package's `entry` by default).
- **`filter`** limits the document to those rows (`jazmin.filter`), and each other table it fits; **`table_filters`**
  (`{table: filter or None}`) gives another table its own. A table the filter doesn't fit, and `table_filters` doesn't
  name, can't be queried — so a document limited to one client's rows can't read anyone else's in another table.
- **Only the package's files and its allowed origins** (section 24.1) are reachable; every other request is refused.
  The document runs in a browser context of its own, closed afterwards.
- **Waiting:** `render_pdf` resolves when the document calls `jazmin.ready()`; for a page that doesn't, pass
  `wait_for="load"`. `timeout` (milliseconds, default 30000) bounds both. `on_ready(info)` is given what `ready()`
  passed; `on_download({"filename", "type", "bytes"})` is called for each `jazmin.download(...)`.
- **Page settings**, each over the ones before: A4 with backgrounds; `pdf_defaults`; the package's (`package.pdf`);
  the page's file's (`actions.pdf`); the stored page's; the page's own (`jazmin.setActions({pdf})`); `pdf` (the
  browser's own PDF options). `render_image` takes `viewport` ({`width`, `height`}; default 1200 x 800) and `image`
  (the browser's screenshot options: `type`, `quality`, `full_page`, `scale`).
- **`jazmin.check_page_settings(settings)`** checks page settings as a writer checks `package.pdf` — a clean copy with
  only the settings a browser takes, or a `JazminValidationError` — for settings from an untrusted place before they
  reach a browser.

## 28. Reading from C

For C, and for languages that can call a C library, the repository has a C header on the Rust core:
[rust/jazmin-c](../rust/jazmin-c/README.md). It reads files: rows, filters, export shapes, stored files, locks, masked
columns, links and publisher signatures. It also writes new files: with no key, a key or a password, or shared with
access keys, with masked columns, stored files, locks, document settings and saved shapes; it appends to files and
updates them; and it makes and applies change files (its README shows how). `jazmin_describe(reader, "access", ...)`
says how a shared file is shared: for the owner the list of grants, by key id. `jazmin_shape_schema(reader,
shape_json, ...)` and `jazmin_saved_shape_schema(reader, name, ...)` describe a shape's JSON output as a JSON Schema
without reading a row (section 21.4). `jazmin_verify(reader, ...)` checks the whole file and `jazmin_verify_quick(reader,
...)` checks a plain file's sections without decompressing them (section 17.6). It reads and writes CSV text, a piece at a time (below), and gives a file new
keys (below). It is not published yet: you build the library from the
repository, as its README says.

```c
jazmin_query(reader, NULL, "{\"filter\": {\"country\": \"ZA\"}, \"limit\": 10}", &stream, &error);
while (jazmin_stream_next(stream, &piece, &error) == JAZMIN_OK && piece.len > 0) {
    /* the next bytes of an Arrow IPC stream: for your language's Arrow library */
    jazmin_buffer_free(&piece);
}
```

- Rows come as an Arrow stream, a piece at a time, so a large table does not have to fit in memory.
- Queries, options and descriptions are JSON text. The filters are those of section 8.
- **A window of rows by its position.** `jazmin_get_rows(reader, table, start, count, &buffer, &error)` gives up to
  `count` **live** rows beginning at the `start`-th live row as a whole Arrow IPC stream — a page for a virtualized
  data grid, a convenience for `jazmin_query` with `{"offset": start, "limit": count}` and the same bytes (so deleted
  rows are not counted and not given, as a query's offset and limit are). A `start` at or past the live row count
  gives a valid empty stream (the schema, no rows); `count` is clamped to the live rows from `start` on, so it never
  fails on an overrun, and `count` 0 gives an empty stream. The core offers the same as `Table::arrow_rows(start,
  count)`. This is distinct from `jazmin_get_row(reader, table, row, &buffer, &error)` / `Table::arrow_row(row)`,
  which gives one row by its **stored** number (from 0) and fails on a deleted row.
- A masked column (section 15.7) comes as the file stores it: the columns with what it shows and what is not
  masked, and the column itself once `jazmin_unlock` has opened its lock. With `"masked": "merge"` in the query
  it is one column, as viewers show it: a row's value where it is not masked or the lock is open, else what its
  mask shows. A column that may hold what a mask shows is text. `"reveal": false` (or a list of columns) keeps
  what the mask shows when the lock is open. `select` then names the one column, and a filter the columns as
  stored.
- A key, a password or an unlock token has a parameter of its own. Never put one in the JSON.

**A stored file, block by block.** `jazmin_read_file` gives a whole stored file at once (checked against its
SHA-256); `jazmin_open_file` streams one, about one block in memory at a time, with a handle like the query stream:

```c
jazmin_open_file(reader, "docs/terms.pdf", &file, &error);
for (;;) {
    jazmin_buffer block;
    if (jazmin_file_next(file, &block, &error) != JAZMIN_OK || block.len == 0) { jazmin_buffer_free(&block); break; }
    /* the next block of the file, in order: write it, then free it */
    jazmin_buffer_free(&block);
}
jazmin_file_free(file);   /* at its end or before */
```

- The blocks join back to exactly what `jazmin_read_file` gives. `jazmin_file_next` sets an empty buffer (`len` 0,
  `data` NULL) at the end, as `jazmin_stream_next` does. The file's SHA-256 is checked once the last block has been
  read: a file that does not match it is `JAZMIN_FORMAT` on the final step. A path this key does not see, or a file
  behind a lock that is not open, fails at `jazmin_open_file`, before any block. One file stream is for one thread at
  a time, and goes on working after its reader is freed.

**Per-group actions and a page** (1.7, section 19.3), on a shared (access-controlled) file. `jazmin_writer_file`'s
`file_json` takes two more keys beside `path`, `type`, `groups`, `actions`, `pdf` and `lock`: `groupActions`, each
file group's actions by name in place of the file's `actions` for that group (the same shape as `actions`, with `pdf`
a flag or page settings), and `page`, that the file is a page of the document (`{title, online, table, pdf, actions,
order}`). Both are refused with `JAZMIN_VALIDATION` on a file that is not shared.

```c
jazmin_writer_file(writer, "{\"path\": \"payslips.pdf\", \"groups\": [\"hr\", \"staff\"],"
    " \"groupActions\": {\"hr\": {\"save\": true}, \"staff\": {\"save\": false}},"
    " \"page\": {\"title\": \"Payslips\", \"order\": 1}}", bytes, len, NULL, &error);
```

`jazmin_describe(reader, "files", ...)` then gives each file, beside `path`/`type`/`size`/`sha256`/`lock`/`actions`,
its `groups` (the owner and single-key files), `groupActions` (the owner's per-group actions, when they differ) and
`page`, each left out when the reader has none, like `lock`.

**CSV**, for a program with no Arrow library, and for CSV files of any size (the rules are those of section 11):

```c
/* Out: a table's rows as CSV text, read as an Arrow stream is. Each piece is whole records. */
jazmin_export_csv(reader, NULL, "{\"filter\": {\"country\": \"ZA\"}}", "{\"delimiter\": \";\"}", &stream, &error);

/* In: the columns the text makes (JSON, yours to change), a new file with them, then the text, cut anywhere. */
jazmin_csv_columns(NULL, 0, "rows.csv", NULL, &columns, &error);
/* ... jazmin_create with {"columns": ...}, and for each piece of the text: */
jazmin_writer_csv(writer, NULL, "insert", piece, length, NULL, &error);
jazmin_writer_csv(writer, NULL, "insert", NULL, 0, NULL, &error);        /* the text has ended */
```

- The header names the table's columns, in any order. A column it leaves out is null, and a name the table does not
  have, or one that is there twice, is refused. Each value is read as its column's type.
- CSV has no mark for its end, so the caller says it: a call with `data` NULL. A file is not finished while a text
  is open, and text with no header is refused.

**JSON** (spec 10.1), the same table from JSON — an array of objects, JSON Lines, or a single object — given whole as
bytes or streamed from a file:

```c
/* In: the columns the JSON makes (JSON, yours to change), a new file with them, then the JSON. */
jazmin_json_columns(NULL, 0, "rows.json", NULL, &columns, &error);       /* or bytes in memory: data and len */
/* ... jazmin_create with {"columns": ...}, then the document whole as bytes: */
jazmin_writer_json(writer, NULL, "insert", NULL, data, length, &error);
/* ... or streamed from a file a block at a time (data NULL, len 0), for a file of any size: */
jazmin_writer_json(writer, NULL, "insert", "rows.json", NULL, 0, &error);
```

- The JSON is an array of objects, JSON Lines, or a single object. From a file path (`from_path`) it is read a block at
  a time, so the peak does not grow with the file; as `data` and `len` it is given whole in one call. `{"detectDates":
  true}` to `jazmin_json_columns` reads an ISO 8601 string as a datetime. A member is a column by its name; a member
  that is no column is left out, a column an object leaves out is null. A document whose bytes are not UTF-8 is refused.
- `"upsert"` in place of `"insert"` upserts by the key columns, in an append and an update.
- A masked column is one column, as viewers show it. `"reveal": false` (or a list of columns) keeps what the mask
  shows when the lock is open, and `"masked": "raw"` gives the columns as the file stores them.

**XML** (spec 10.3), the same table from the canonical tabular shape, given whole as bytes or streamed from a file:

```c
/* In: the columns the XML makes (JSON, yours to change), a new file with them, then the XML. */
jazmin_xml_columns(NULL, 0, "rows.xml", NULL, &columns, &error);         /* or bytes in memory: data and len */
/* ... jazmin_create with {"columns": ...}, then the XML whole as bytes: */
jazmin_writer_xml(writer, NULL, "insert", NULL, data, length, &error);
/* ... or streamed from a file a block at a time (data NULL, len 0), for a file of any size: */
jazmin_writer_xml(writer, NULL, "insert", "rows.xml", NULL, 0, &error);
```

- The XML is `<jazmin><row><name>Ann</name>…</row></jazmin>`: one `row` element for each row, and in it one element per
  value, its name the column's name. From a file path (`from_path`) it is read a block at a time, so the peak does not
  grow with the file; as `data` and `len` it is given whole in one call. `{"inferTypes": false}` to `jazmin_xml_columns`
  keeps every column text. An element that is no column is left out, a column no row has is null; a DOCTYPE,
  non-well-formed XML and non-UTF-8 bytes are refused. List and object columns are not read from XML.

**New keys for a file** (section 14 says when, and what it does):

```c
jazmin_rotate_key("pay.jzm", old_key, NULL, new_key, NULL, NULL, &answer, &error);      /* or a password in place of either */

jazmin_secrets_new(&made, &error);                                    /* empty: the new keys are put in it */
jazmin_rotate_owner_key("ward.jzm", owner_key, NULL, made, &answer, &error);            /* a shared file */
jazmin_secrets_get(made, "ownerKey", &secret, &error);                /* and "accessKey.0", "accessKey.1", ... */
```

- `jazmin_rotate_key` takes what opens the file now (a key or a password) and what will (a new key or a new
  password, one of the two). Its answer is `{"bytes": ...}`, the new file's size.
- `jazmin_rotate_owner_key` gives a shared file a new owner key (yours, or one it makes) and every grant a new
  access key; an online grant gets a new unlock token. No key is in its answer: the new ones are put in the set of
  secrets you give, which must be empty, and the answer has each one's name there, with the id of the key the grant
  had (`previous`), the new key's id, and the grant's label and expiry. `jazmin_secrets_get` reads one by name.
- That set is the only record of the new keys: read them before you free it.

**The versions a file keeps** (spec 11.3, section 17.8). `jazmin_versions(reader, &buffer, &error)` gives the
file's versions as a JSON array, newest first — each `{"version", "writtenAt", "note", "rows": [{"table", "rows"}]}`,
where `version` 0 is the full write and *k* the file after *k* appends, and `rows` is each table's live row count.
Open an earlier version by passing `{"asOf": k}` as the `options_json` of `jazmin_open_path` / `jazmin_open_memory`;
a version past the newest is refused. A `"note"` option on `jazmin_create`, `jazmin_append` and the compacting
`jazmin_update` labels the version being written. For a shared file, `jazmin_versions` needs the owner key.

```c
jazmin_versions(reader, &versions, &error);                /* [{"version":1,"writtenAt":"...","note":"Q2","rows":[...]}, ...] */
jazmin_open_path("sales.jzm", NULL, NULL, NULL, "{\"asOf\": 0}", &before, &error);   /* the file before the last append */
```

## 29. Java: reading and writing

The repository has a Java library, [java/](../java/README.md), that reads and writes JAZMIN files by calling the C
library of section 28. It needs Java 22 or later and no other library. It reads what the C interface reads: rows,
filters, export shapes, stored files, locks, masked columns, links and publisher signatures. It writes what the C
interface writes: new files, appends, updates and change files (below). Since 0.2.0 it also reads and writes CSV text
and gives a file new keys (both below). It is on Maven Central as
`za.co.smithsoft:jazmin` (since 0.1.0; Gradle: `implementation("za.co.smithsoft:jazmin:0.2.0")`):

```xml
<dependency>
  <groupId>za.co.smithsoft</groupId>
  <artifactId>jazmin</artifactId>
  <version>0.2.0</version>
</dependency>
```

The jar has the C library inside for Linux (x86-64 and arm64, glibc 2.28 or later), macOS (arm64 and x86-64) and
Windows (x86-64): nothing else is installed, and the library is copied out and loaded on first use. Or build it and
the C library from the repository; its README says how, and what to do on another system.

```java
import za.co.smithsoft.jazmin.*;

try (JazminReader reader = Jazmin.open(Path.of("people.jzm"), OpenOptions.key("jzk1-..."))) {
    Table table = reader.describe().tables().get(0);                 // columns, row count, indexes
    long count = reader.count(Filter.json("{\"country\": \"ZA\"}"));
    String json = reader.export("{\"$rows\": {\"id\": \"id\", \"name\": \"name\"}, \"$limit\": 10}");
    try (RowStream rows = reader.query(new Query().filter("{\"country\": \"ZA\"}").select("id", "name"))) {
        // an Arrow IPC stream, a piece at a time: give it to Apache Arrow's ArrowStreamReader
    }
    byte[] page = reader.readFile("index.html");                     // a stored file (section 19)
}
```

- Start Java with `--enable-native-access=ALL-UNNAMED`. On a system the jar has no C library for, build one and
  name it with the system property `jazmin.library`.
- Rows come as an Arrow stream (`RowStream`, an `InputStream`), a piece at a time, so a large table does not have
  to fit in memory. For rows without an Arrow library, `export` gives them as JSON or XML text in the shape you ask
  for (section 21), and `shapeSchema(shape)` / `savedShapeSchema(name)` describe that output as a JSON Schema without
  reading a row (section 21.4).
- For random access there are two reads, and they are **not** interchangeable:
  - `getRows(start, count)` (and `getRows(table, start, count)`) reads a **window of live rows** — the `count` rows
    from the `start`-th live row — as one Arrow IPC stream (`byte[]`). It is **logical**: deleted rows are not
    counted and not returned, so it is byte-for-byte the same as draining a windowed query,
    `query(new Query().table(table).offset(start).limit(count))`. Use it to page a data grid by position. A `start`
    at or past the last live row gives an empty stream; `count` is clamped to the rows left, so it never overruns;
    `count` of 0 gives an empty stream.
  - `getRow(row)` (and `getRow(table, row)`) reads **one row by its stored index** as a one-row Arrow IPC stream. It
    is the stored-index primitive and errors on a deleted or out-of-range stored row. After a delete, stored indexes
    and live positions differ: `getRow(1)` still names the second physical row (which may be deleted), while
    `getRows(1, 1)` names the second row a query would see. This mirrors .NET's `GetRows`/`GetRow` (section 11.3).
- `readFile(path)` gives a whole stored file at once; `openFile(path)` returns a `java.io.InputStream` that decodes
  one block at a time, so a large file is never whole in memory (`try (InputStream f = reader.openFile("docs/terms.pdf"))
  { f.transferTo(out); }`). The blocks join back to exactly what `readFile` gives, and the file's SHA-256 is checked
  after the last block: a damaged file ends the stream with an `IOException` from `read(...)`. It mirrors .NET's
  `OpenFile` (a `Stream`) and JavaScript's `openFile` (a `Readable`). A path this key does not see, or a locked file,
  fails at `openFile`, before any block.
- `verify()` checks the whole file; `verify(true)` is the quick check of a plain file, its sections by their checksum
  and envelope without decompressing them, with the same result on a good file (section 17.6).
- Filters and shapes are JSON text, the filters of section 8. Text that is not JSON is refused with
  `JazminValidationException`.
- A file is opened from a `Path`, from a `byte[]`, or from an `InputStream` (`Jazmin.open(stream)` /
  `Jazmin.open(stream, options)`): the stream is read fully into memory and then opened from those bytes, and it is
  read to its end but not closed (close it yourself). Prefer `open(Path, ...)` for a file on disk, which reads it as it
  goes rather than holding the whole file.
- A key, a password or an unlock token goes in `OpenOptions` (or in `unlock`), never in JSON. No message repeats
  one. Each can be given as a `String` or as a wipeable `char[]` (`OpenOptions.key(char[])`, `.password(char[])`,
  `.unlockToken(char[])`, and the same on the write, compact, apply, rotate and publisher options, and on `Grant` and
  `LockSpec`). The `char[]` is encoded to UTF-8 without becoming a `String`, so the secret does not linger on the heap;
  the overload **consumes** the array, zeroing its contents once the native call returns (whether it succeeds or
  fails), so do not reuse the array afterwards. Use `char[]` where you can clear the secret from memory; the `String`
  forms stay for convenience. (`reader.unlock(...)` takes its password and token as `String` only, for now.)
- Close a reader when you are done (try-with-resources). One reader can be used by several threads.
- Errors are `JazminException` and its kinds, named as in .NET: `JazminFormatException`, `JazminKeyException`
  (with `JazminUnlockRequiredException`, `JazminAccessExpiredException`, `JazminFileLockedException`),
  `JazminValidationException`, `JazminUnsupportedException`. A file that cannot be read from disk is an
  `IOException`.

A runnable tour is [java/examples/Quickstart.java](../java/examples/Quickstart.java).

**Writing.** Rows are Arrow IPC data: from an Arrow library, or from a reader's `query()`.

```java
String ownerKey = Jazmin.newKey();
String bobsKey = Jazmin.newAccessKey(ownerKey);
CreateOptions options = new CreateOptions()
        .columns(ColumnSpec.of("id", "int").nullable(false), ColumnSpec.of("name", "string"), ColumnSpec.of("country", "string"))
        .key(ownerKey).partitionBy("country").grant(Grant.key(bobsKey).rows("ZA").allColumns().label("Bob"));   // shared (section 15)
try (JazminWriter writer = Jazmin.create(Path.of("people.jzm"), options)) {
    writer.rows(arrowStream);                    // an InputStream or bytes, all at once or a piece at a time
    Written done = writer.finish();              // nothing is at the path until here
}
try (JazminWriter writer = Jazmin.append(path, new AppendOptions().key(ownerKey).keyColumns("id"))) {
    writer.rows(newRows).upsert(changedRows).finish();
}
try (JazminWriter writer = Jazmin.update(path, new UpdateOptions().key(ownerKey).revoke(bobsKey)
        .table("", new TableChange().delete(Filter.json("{\"country\": \"XX\"}")).index("name", "sorted")))) {
    writer.finish();
}
```

- `Jazmin.create` writes a new file, `Jazmin.append` adds to one without writing it again, and `Jazmin.update`
  writes one again with changes (sections 17 and 16 say what each does). A writer closed without `finish()` is given
  up, and the file is as it was.
- A `Grant` says which rows and which columns its key opens (`rows(...)` or `allRows()`, `columns(...)` or
  `allColumns()`): one that does not is refused, so no key gets the whole file by a call left out.
- Options are Java classes: `ColumnSpec`, `TableSpec`, `Grant`, `LockSpec`, `Mask`, `ShapeSpec`, `FileSpec`,
  `GroupPage`, `TableChange`. Keys, passwords and tokens are given to them as text; none is put in JSON or in a message.
- `writer.file(FileSpec.path("docs/a.pdf").lock("board"), bytes)` stores a file (section 19). In a shared
  (access-controlled) file, `FileSpec.groupActions(Map.of("staff", Map.of("save", false)))` gives some of the file's
  groups their own actions in place of the file's, and `FileSpec.page(GroupPage.title("Report").order(2))` makes the
  file a page of the document that only its groups' keys know of (spec 6.8, format 1.7); both are refused on a file
  that is not shared. On the read side `StoredFile.groups()` lists the groups that may see the file (for the owner and
  for files that are not shared; null for an access key, which is not told them), `groupActions()` gives the owner
  each group's actions when they differ, and `page()` gives the page's settings.
- `reader.access()` says how a shared file is shared (section 15): for the owner the grants, each by its key's id
  and never by its key (`AccessGrant`: rows, columns, label, expiry, limit), so a grant or a revocation can be
  checked; for an access key what it is. It is null for a file that is not shared.
- `reader.writeChanges(new Changes().update(Map.of("id", 7, "status", "closed")))` makes a change file with a key,
  and `Jazmin.applyChanges(path, changeFile, new ApplyOptions().key(ownerKey))` applies it for the owner (section 27.10 describes change files).

**Transactions** (several calls as one append). `Jazmin.beginAppend` collects calls in memory and writes them as one
append on `commit` — all of them or none — so many small changes cost about what one append costs (an append flushes
to disk twice whatever its size):

```java
try (JazminTransaction tx = Jazmin.beginAppend(path, new AppendOptions().key(ownerKey).keyColumns("id"))) {
    tx.insert(newRows);                         // an Arrow IPC stream, whole in one call (bytes or an InputStream)
    tx.delete(Filter.json("{\"id\": 2}"));
    tx.upsert(changedRows);
    Written done = tx.commit();                  // the file's lock is taken and given back here
}
```

- `Jazmin.beginAppend(path)` or `beginAppend(path, AppendOptions)`: the options are `append`'s that apply to the whole
  append (key, password, `keyColumns`, `table`, metadata, grants, columns, `now`, codec, …). The rows come through the
  calls, so a `delete` given as an option is refused — a delete is a call of its own.
- `insert`, `upsert` and `delete` collect calls in order; each row call's Arrow data is whole in that one call (unlike
  `JazminWriter`, where a stream may be cut across calls). `commit()` returns the same `Written` an append's `finish()`
  gives; `rollback()` discards the calls; `close()` (try-with-resources) rolls back if the transaction was not
  committed.
- No file is opened and no lock is held until `commit`, so another writer may work on the file while the calls are
  collected. A committed batch is **byte-for-byte** the file a single `Jazmin.append` of the merged rows writes: it is
  parity, not a change to the format. Each call's delete and upsert see the file as the earlier calls leave it.
- A call that would see a row an earlier call adds (a delete matching it, an upsert with its key, or rows sorting
  before it in a sorted file) is a clash: `commit` throws `JazminValidationException`, naming the two calls, and the
  file is left byte-for-byte as it was. Either way the transaction ends and refuses further calls; begin a new one.
- `new AppendOptions().now(Instant)` fixes the append's time (the version's modified time, and the moment a key's
  expiry is measured), so two appends of the same rows at the same `now` write the same bytes, as the JavaScript and
  .NET `now` option does. It applies to `Jazmin.append` too.

**The group writer** (group commit). `Jazmin.openWriter` merges many threads' calls into as few appends as it can, for
a server where requests each change a few rows: each call returns a `CompletableFuture` of the result of the append
that wrote it, so callers do not block one another and still learn what their change did.

```java
try (JazminAppendWriter writer = Jazmin.openWriter(path, new AppendOptions().key(ownerKey).keyColumns("id"))) {
    CompletableFuture<Written> a = writer.insert(List.of(Map.of("id", 10L, "v", "x"))); // rows as column-to-value maps
    CompletableFuture<Written> b = writer.delete(Filter.json("{\"id\": 2}"));
    Written wroteA = a.get();                     // the append that wrote this call; a and b may share it
} // close() writes what is still waiting, then refuses further calls
```

- `Jazmin.openWriter(path[, AppendOptions][, Duration maxDelay, int maxRows])`: a background thread drains a queue, a
  batch starting as soon as the writer is idle (or `maxDelay` after its first call) and taking queued calls up to
  `maxRows` rows (default 10,000). Rows are given as column-to-value maps (as the JavaScript and .NET writers take row
  objects), not as the Arrow streams a transaction takes. `flush()` writes what is waiting now; `close()`
  (try-with-resources) writes it and then refuses further calls.
- The options apply to every batch (key, `keyColumns`, `table`, `now`, codec, …); those that would change the file as a
  whole (`metadata`, `removeFiles`, grants, `columns`) and a `delete` given as an option are refused when the writer
  opens — use `append` or `beginAppend` for those.
- Calls are written in call order; a merged batch is **byte-for-byte** a single `Jazmin.append` of the same calls. A
  call that would see a row an earlier call adds (a clash) starts a new append; a call with a bad value or filter fails
  its own future alone (the batch is retried in halves), while any other error fails every call in that batch. The
  writer is safe to use from many threads at once.

**CSV** (since 0.2.0). Text out and in, by the rules of section 11, a piece at a
time, so a file of any size is never held:

```java
try (RowStream csv = reader.exportCsv(new Query().filter("{\"country\": \"ZA\"}").select("id", "name"));
        OutputStream out = Files.newOutputStream(Path.of("za.csv"))) {
    csv.transferTo(out);
}
List<ColumnSpec> columns = Jazmin.csvColumns(Path.of("rows.csv"));           // worked out from every record
try (JazminWriter writer = Jazmin.create(Path.of("rows.jzm"), new CreateOptions().columns(columns));
        InputStream text = Files.newInputStream(Path.of("rows.csv"))) {
    writer.csv(text).finish();
}
```

- `reader.query(new Query().maskedAsOne())` gives each masked column as one column of the Arrow stream, as
  viewers show it, where `reader.query` gives the columns as the file stores them when not asked.
  `revealMasked(false)` (or the names of the columns to reveal) keeps what the mask shows when the lock is open.
  In `exportCsv` the options say this, not the query.
- `exportCsv(query, new CsvOptions().delimiter(';').newline("\n"))` for another delimiter or line end. A masked
  column is one column, as viewers show it: with its values once its lock is open, else with what its mask shows.
  `revealMasked(false)` (or the names of the columns to reveal) keeps what the mask shows, and `maskedAsStored()`
  gives the columns as the file stores them.
- `Jazmin.csvColumns(bytes or path, new CsvOptions().inferTypes(false))` makes every column a string, which keeps
  codes such as `0042`. Change the columns before you give them to `CreateOptions`: a decimal, a datetime, an index.
- `writer.csv` takes bytes or a stream, each one whole text. Its header names the table's columns, in any order; a
  column it leaves out is null, and each value is read as its column's type. `writer.upsertCsv(table, text,
  options)` upserts by the key columns, in an append and an update. Text that is refused (no header, a record with
  more fields than the header, a value that is not of its column's type) is a `JazminValidationException`, and
  the writer then takes nothing more.
- `Jazmin.jsonColumns(bytes or path, new JsonOptions().detectDates(true))` works the columns out from JSON — an
  array of objects, JSON Lines, or a single object (spec 10.1) — and `writer.json(bytes, stream or path)` gives the
  rows; `writer.upsertJson(table, json)` upserts by the key columns. `jsonColumns(path)` and `json(path)` stream the
  file a block at a time, as CSV and XML do, so a file of any size is read with bounded memory. A member is a column by
  its name; a member that is no column is left out, a column an object leaves out is null. JSON whose bytes are not
  UTF-8 is refused.
- `Jazmin.xmlColumns(bytes or path, new XmlOptions().inferTypes(false))` works the columns out from the canonical
  tabular XML shape (`<jazmin><row><id>1</id>…</row></jazmin>`, spec 10.3), and `writer.xml(bytes, stream or path)`
  gives the rows; `writer.upsertXml(table, xml)` upserts by the key columns. `xmlColumns(path)` and `xml(path)` stream
  the file a block at a time, as CSV does, so a file of any size is read with bounded memory. An element names a
  column; an element that is no column is left out, a column a row leaves out is null. A DOCTYPE, non-well-formed XML,
  and bytes that are not UTF-8 are refused.
- `writer.upsert(InputStream)` is there too now: rows to upsert in the first table, from an Arrow stream.

**New keys for a file** (since 0.2.0; section 14 says when, and what it does):

```java
long bytes = Jazmin.rotateKey(path, new RotateOptions().key(oldKey).newKey(Jazmin.newKey()));
Jazmin.rotateKey(path, new RotateOptions().password("old one").newPassword("new one"));

OwnerKeyRotation rotated = Jazmin.rotateOwnerKey(path, oldOwnerKey);     // a shared file
store(rotated.ownerKey());
for (RotatedAccessKey key : rotated.accessKeys()) {
    send(key.label(), key.key(), key.unlockToken());                     // key.previous(): the id of the key it replaces
}
```

- `rotateKey` takes what opens the file now (`key` or `password`) and what will (`newKey` or `newPassword`,
  one of the two, with `kdfIterations` for a password). It gives the new file's size.
- `rotateOwnerKey` gives a shared file a new owner key (made, or yours as a third argument) and every grant a new
  access key; an online grant gets a new unlock token (`unlockToken()`, else null). `previous()` is the id of the
  key the grant had, as `reader.access()` lists it, and `keyId()` the new key's.
- Its answer is the only record of the new keys. Printed (`toString()`) it has the ids and labels and no key or
  token.

A runnable tour of writing is [java/examples/Write.java](../java/examples/Write.java).

**The owner's key service, and compaction** (section 18 says what a key service is for):

```java
FileInfo info = Jazmin.inspect(path);                             // readable with no key: fileId, version, flags

// With the owner key (hold it off web pages: it reads and changes everything):
String keyId = Jazmin.accessKeyId(accessKey);                     // 16 hex digits; names a key to the service
String token = Jazmin.issueUnlockToken(path, ownerKey, keyId);    // an online key's token, checked against expiry
for (UnlockTokenInfo t : Jazmin.listUnlockTokens(path, ownerKey)) send(t.keyId(), t.token());
String granted = Jazmin.accessKeyOf(path, ownerKey, keyId);       // the access key behind an id (spec 7.8)
for (FileUnlockTokenInfo l : Jazmin.listFileUnlockTokens(path, ownerKey)) store(l.lockId(), l.token());
String lockToken = Jazmin.issueFileUnlockToken(path, ownerKey, "payroll"); // for reader.unlock(id, ...)

CompactResult done = Jazmin.compact(path, new CompactOptions().key(ownerKey).compactIndexes(true));
```

- `inspect` reads the first 64 bytes and needs no key: a service can see what a file is before it is asked for
  anything. `accessKeyId` is derived from the key alone, so it is stable and is not a secret.
- `issueUnlockToken` / `listUnlockTokens` give the `jzu1-...` tokens of a file's online keys, and `issueFileUnlockToken`
  / `listFileUnlockTokens` the `jzf1-...` tokens of online locks (a password lock has none). A key or token is never in
  JSON: each list entry carries the token itself.
- `compact` writes a file again in full (spec 11.1): it drops rows that appends deleted or replaced and merges each
  index, and gives the size before and after. A file shared with access keys takes its owner key as `key`;
  `CompactOptions` has the file-wide write options (`codec`, `level`, `chunkRows`, `chunkBytes`, `compactIndexes`,
  `regroup`).

A runnable tour of the key service is [java/examples/KeyService.java](../java/examples/KeyService.java).

**The versions a file keeps** (spec 11.3). `reader.versions()` gives a `List<Version>`, newest first: each `Version`
has `version()` (0 is the full write, *k* the file after *k* appends), `writtenAt()` (an `Instant`), `note()` (null
when none) and `rows()` — one `Version.TableRows` per table with its `table()` name and live `rows()` count. Open the
file as it was at an earlier version with `OpenOptions.asOf(k)`, and label the version you write with `note(...)` on
the create, append or compact options:

```java
try (JazminReader reader = Jazmin.open(path)) {
    for (Version v : reader.versions()) {                         // newest first
        System.out.println(v.version() + " " + v.note() + " " + v.rows());
    }
}
try (JazminReader q1 = Jazmin.open("sales.jzm", new OpenOptions().asOf(0))) { /* the file before Q2 was appended */ }

Jazmin.append(path, new AppendOptions().note("Q2 sales")).rows(arrow).finish();
```

A version past the newest, or a negative one, is a validation error (`JazminException`). The chain never crosses a
compaction, which collapses the history to one version. A shared file's `versions()` needs the owner key.

## 30. Go: reading

The repository has a Go module, [go/](../go/README.md), that reads JAZMIN files by calling the C library of section 28.
It is **pure Go**: it loads the C library with [purego](https://github.com/ebitengine/purego), so it builds with
`CGO_ENABLED=0` and needs no C toolchain. It reads what the C interface reads — rows, filters, export shapes, stored
files, locks, masked columns and publisher signatures — so Go reads exactly the files JavaScript, .NET, Python, C and
Java read. It needs **Go 1.21 or later** and its only dependency is purego.

> **Work in progress.** Reading (this section), writing (section 31) and packaging are all here and pass the shared
> conformance suite: a released build embeds the C library for each system (Linux x86-64 and arm64, macOS arm64 and
> x86-64, Windows x86-64) and copies it out on first use, so a user installs nothing else and sets nothing. The module
> is not published yet: `go get go.smithsoft.co.za/jazmin` will work once the owner tags a release. To use it from a
> checkout of the repository — which embeds no library, since the binaries are not committed — name the C library
> (built from [rust/jazmin-c](../rust/jazmin-c/README.md)) with the `JAZMIN_LIBRARY` environment variable, which also
> stays as the override on any system.

```go
import (
    "errors"

    "github.com/apache/arrow-go/v18/arrow/ipc"
    "github.com/apache/arrow-go/v18/arrow/memory"

    jazmin "go.smithsoft.co.za/jazmin"
)

reader, err := jazmin.Open("people.jzm", jazmin.WithKey("jzk1-..."))
if err != nil {
    if errors.Is(err, jazmin.ErrKey) { /* the wrong key or password */ }
    return err
}
defer reader.Close()

file, _ := reader.Describe()                                  // tables, columns, row counts, indexes
n, _ := reader.CountWhere(jazmin.NewQuery().FilterJSON(`{"country": "ZA"}`))
rows10, _ := reader.Export("", `{"$rows": {"id": "id", "name": "name"}, "$limit": 10}`, "")   // JSON text

stream, _ := reader.Query(jazmin.NewQuery().FilterJSON(`{"country": "ZA"}`).Select("id", "name"))
defer stream.Close()
arrow, _ := ipc.NewReader(stream, ipc.WithAllocator(memory.DefaultAllocator))   // a record batch at a time
defer arrow.Release()
for arrow.Next() {
    record := arrow.Record()                                  // its columns, for your code
    _ = record
}

page, _ := reader.ReadFile("index.html", 0, jazmin.ReadWhole) // a stored file (section 19)
```

- **Rows come as an Arrow IPC stream.** `reader.Query(q)` returns a `*RowStream`, which is an `io.Reader`, so hand it
  straight to [Apache Arrow for Go](https://github.com/apache/arrow-go)'s `ipc.NewReader`: it decodes a record batch at
  a time and never holds the whole stream in memory. Apache Arrow for Go is a choice of your program, not a dependency
  of the module (the module pulls in purego alone). For rows without an Arrow library, `Export` gives them as JSON or
  XML text in the shape you ask for (section 21).
- **The `Query` builder** sets what a query reads: `Table`, `FilterJSON` (the filters of section 8, as JSON text),
  `Select`, `Offset`, `Limit` and `Reverse`. For a masked column (section 15.7), `MaskedAsOne` gives it as one column,
  as viewers show it, and `Reveal` (false, or a list of column names) keeps what the mask shows when the lock is open.
  `jazmin.ArrowColumns(stream)` reads a stream's columns (name and JAZMIN type) without decoding its rows, which the
  merged view needs.
- **`reader.GetRow(table, row)`** reads one row by its **stored** index as a one-row Arrow IPC stream, and errors on a
  deleted or out-of-range row. (A windowed, logical read of live rows — .NET's `GetRows` — is not in this step yet.)
- **`reader.ReadFile(path, start, end)`** reads a stored file, whole (`start` 0, `end` `jazmin.ReadWhole`, which also
  checks it against its SHA-256) or a byte range. A streaming `OpenFile` is not in this step yet.
- **`reader.Describe()`** returns the file's typed description (tables, columns, metadata, encryption). For the other
  views, `reader.DescribeJSON(what)` gives the raw JSON of `"file"`, `"files"`, `"locks"`, `"masked"`, `"access"`,
  `"package"` or `"shapes"` — the same JSON every binding returns.
- **`reader.Versions()`** lists the file's versions (spec 11.3), newest first, as `[]jazmin.FileVersion`: each with its
  number (0 is the full write, *k* the file after *k* appends), `WrittenAt`, `Note` (nil when none) and `Rows` (each
  table's live row count). Open the file as it was at an earlier version with `jazmin.WithAsOf(k)`; a version past the
  newest is `ErrValidation`. `reader.VersionsJSON()` gives the raw JSON.
- **`reader.Unlock(lock, password, unlockToken)`** opens a lock for as long as the reader is open; its stored files can
  then be read and its masked columns become columns of their tables. Pass `""` for a password or token that does not
  apply.
- **`reader.Verify()`** reads and checks every part of the file, returning the check's facts; a changed or damaged file
  is `ErrFormat`.
- **Keys, passwords and unlock tokens go in options** (`WithKey`, `WithPassword`, `WithUnlockToken`), never in JSON.
  `WithOpenOptions(json)` passes the C interface's open options (for example `{"now": 1766232000000}`).
- **Errors are typed.** Every call returns a `*jazmin.Error` whose `Code` is the C status; match a kind with
  `errors.Is` against the sentinels `jazmin.ErrFormat`, `ErrKey`, `ErrUnlockRequired`, `ErrAccessExpired`,
  `ErrFileLocked`, `ErrValidation`, `ErrUnsupported`, `ErrIO` and `ErrInternal`.
- **Close a reader when you are done.** `Close` is safe to call more than once, and a finalizer frees a reader that is
  dropped without it; one reader may be read from several goroutines. Open a file from a path (`Open`) or from bytes
  already in memory (`OpenBytes`).

A runnable tour is [go/examples/reading](../go/examples/reading/main.go). The module passes every reading level of the
shared conformance suite (plain, query, encrypted, shared, files, signed and merged), proved the same way as the other
bindings.

## 31. Go: writing

The same module writes files, by the same route: it calls the C library, so Go writes exactly what JavaScript, .NET,
Python, C and Java write. A writer is made with `Create` (a new file), `Append` (rows added after the file's last
version) or `Update` (the file written again, with changes). You give it rows — as an Arrow IPC stream, or a whole CSV,
JSON or XML document — and stored files, then `Finish` does the work and reports what it did. Nothing is at the path
until `Finish`; a writer given up (by `Close` before `Finish`) leaves the file as it was.

```go
import (
    "bytes"

    "github.com/apache/arrow-go/v18/arrow"
    "github.com/apache/arrow-go/v18/arrow/array"
    "github.com/apache/arrow-go/v18/arrow/ipc"
    "github.com/apache/arrow-go/v18/arrow/memory"

    jazmin "go.smithsoft.co.za/jazmin"
)

key, _ := jazmin.GenerateKey()                               // a new file key ("jzk1-…"); keep it
writer, err := jazmin.Create("people.jzm", jazmin.WriteOptions{
    Key:         key,                                        // omit for a plain file; Password for a password
    OptionsJSON: `{"columns":[{"name":"id","type":"int"},{"name":"name","type":"string"}]}`,
})
if err != nil {
    return err
}
defer writer.Close()

// Rows as an Arrow IPC stream — the reverse of reading (section 30).
schema := arrow.NewSchema([]arrow.Field{
    {Name: "id", Type: arrow.PrimitiveTypes.Int64},
    {Name: "name", Type: arrow.BinaryTypes.String},
}, nil)
b := array.NewRecordBuilder(memory.NewGoAllocator(), schema)
b.Field(0).(*array.Int64Builder).AppendValues([]int64{1, 2}, nil)
b.Field(1).(*array.StringBuilder).AppendValues([]string{"Ann", "Bo"}, nil)
record := b.NewRecord()

var buf bytes.Buffer
ipcw := ipc.NewWriter(&buf, ipc.WithSchema(schema), ipc.WithAllocator(memory.NewGoAllocator()))
_ = ipcw.Write(record)
_ = ipcw.Close()
if err := writer.Rows("", jazmin.Insert, buf.Bytes()); err != nil {   // "" is the first (or only) table
    return err
}

// Or, with no Arrow library at all, give a whole CSV, JSON or XML document:
//   writer.RowsCSV("", jazmin.Insert, []byte("id,name\n1,Ann\n2,Bo\n"), "")

written, err := writer.Finish()     // written.Tables: [{Table, RowCount, Inserted, Updated, Deleted}]
```

- **`Create`, `Append`, `Update`** all return a `*Writer` and take the same `WriteOptions`: `Key` or `Password` to
  encrypt (or open, for an append or update), `OptionsJSON` for everything the C interface documents for that kind of
  write (for a new file: `columns` or `tables`, `metadata`, `codec`, `chunkRows`, `sortedBy`, `access` and its grants,
  `locks`; for an append or update: the `table`, `keyColumns`, `delete`, `grants`, `revoke`, the tables' changes, and
  so on — sections 22 and 23), and `Secrets`. An append or an update holds the file's lock until `Finish` or `Close`.
- **Rows come as an Arrow IPC stream.** `writer.Rows(table, how, data)` takes a piece of an Arrow stream, so you build
  records with [Apache Arrow for Go](https://github.com/apache/arrow-go) and hand them over a batch at a time; the
  pieces may be cut anywhere. `how` is `jazmin.Insert`, or `jazmin.Upsert` (an append or update only) to replace the
  rows matching the options' `keyColumns`. Apache Arrow for Go is a choice of your program, not a dependency of the
  module.
- **Importing CSV, JSON or XML needs no Arrow library.** `RowsCSV`, `RowsJSON` and `RowsXML` add a table's rows from a
  whole document in memory (CSV is RFC 4180, with a header row; JSON is spec 10.1 — an array, JSON Lines or one object;
  XML is spec 10.3). `RowsCSVFile`, `RowsJSONFile` and `RowsXMLFile` read the same from a file on disk a block at a
  time, so a document of any size is never held in memory at once (section 27.11).
- **Stored files.** `writer.File(fileJSON, data)` stores a file in the file (section 19); `fileJSON` is
  `{"path","type","groups","actions","lock",…}` and `data` its bytes. Call it any time before `Finish`.
- **Change files.** A key holder who may not write the file sends changes back: `reader.WriteChanges(changesJSON,
  …)` on an open reader makes a change file (`{"update":[…],"add":[…],"delete":[…]}`), and the owner applies it with
  `jazmin.ApplyChanges(path, change, ApplyOptions{…})`, which reports `{Sender, FileChanged, Updated, Added, Deleted,
  Conflicts, Refused}` (section 23.6). A file shared with access keys seals the change file with the open access key;
  a key- or password-file takes its key or password.
- **Compacting.** `jazmin.Compact(path, key, password, optionsJSON)` writes a file again in full (spec 11.1): the rows
  appends deleted or replaced are dropped, old versions go, and each index becomes one piece again. It reports the
  tables and the size before and after.
- **Rotating keys.** `jazmin.RotateKey(path, key, password, newKey, newPassword, optionsJSON)` rewrites a file under a
  new key or password — only the new one opens the result — and returns the new file's size. `jazmin.RotateOwnerKey(path,
  ownerKey, newOwnerKey)` gives a file shared with access keys a new owner key and a new access key for every surviving
  grant, returning the new secrets (the only record of them: hand each person their new key).
- **Generating secrets.** `GenerateKey`, `GenerateAccessKey`, `GenerateUnlockToken` and `GenerateFileUnlockToken` make
  the keys and tokens a write needs.
- **Secrets never go in JSON.** A grant's `key` and `unlockToken`, and a lock's `password` and `unlockToken`, hold the
  *name* a secret was given in `WriteOptions.Secrets` (a `map[string]string`); the C library copies the values as the
  writer is made. This keeps keys and passwords out of the options text.
- **Errors are typed, and close a writer when you are done.** Calls return a `*jazmin.Error` (match a kind with
  `errors.Is`, section 30); after an error from a row-import call the writer takes nothing more, so `Close` it. `Close`
  is safe to call more than once, and a finalizer frees a writer dropped without it.

A runnable tour is [go/examples/writing](../go/examples/writing/main.go). The module passes both writing levels of the
shared conformance suite — `write` (a file written then read back and checked) and `sequences` (holds, change files,
applies, appends and updates, with masks, locks and grants) — proved the same way as the other bindings.

## 32. C++: reading and writing

The repository has a **header-only C++ wrapper** of the C library of section 28, [cpp/include/jazmin.hpp](../cpp/include/jazmin.hpp).
Include that one header (and `jazmin.h` beside it), link the C library, and you read and write JAZMIN files through
RAII C++ types — so C++ reads and writes exactly what JavaScript, .NET, Python, C, Java and Go do. It needs **C++17**
and nothing else; it knows nothing of the format itself (every byte is the C library's).

> **Getting the header.** Reading, writing, packaging and Apache Arrow support are all here and pass the shared
> conformance suite. The header ships in the C library's release archive for each system (section 28), which carries
> `jazmin.h`, `jazmin.hpp`, `jazmin_arrow.hpp` and the library together; `find_package(jazmin)` then gives `jazmin::c`
> (C), `jazmin::jazmin` (C++) and, when Apache Arrow C++ is found, `jazmin::arrow` to link. From a checkout of the
> repository, build the C library from [rust/jazmin-c](../rust/jazmin-c/README.md), add `cpp/include` and
> `rust/jazmin-c/include` to the include path, and link the built library. `jazmin.hpp` itself needs no Arrow library;
> only the optional `jazmin_arrow.hpp` (below) does.

```cpp
#include <jazmin.hpp>

jazmin::reader reader = jazmin::open("people.jzm", jazmin::open_options().key(jazmin::secret("jzk1-...")));

std::string file = reader.describe_json("file");                 // tables, columns, row counts, indexes (JSON)
std::uint64_t za = reader.count(jazmin::query().filter(R"({"country": "ZA"})"));
std::string rows = reader.export_shape(nullptr,                  // rows as JSON text, in the shape you ask for
    R"({"$rows": {"id": "id", "name": "name"}, "$limit": 10})");

jazmin::stream stream = reader.query(jazmin::query().filter(R"({"country": "ZA"})").select({"id", "name"}));
std::vector<std::uint8_t> arrow = stream.read_all();             // the rows as an Arrow IPC stream, to decode

jazmin::buffer page = reader.read_file("index.html", 0);         // a stored file (section 19), whole
```

- **Open** a file from a path (`jazmin::open(path, open_options)`) or from bytes already in memory
  (`jazmin::open(data, size, open_options)`). The reader frees itself (RAII); `close()` lets it go sooner, and a
  moved-from or closed reader throws rather than crash.
- **Rows come as an Arrow IPC stream.** `reader.query(q)` returns a `jazmin::stream`; `next()` gives it a piece at a
  time (the schema, then a batch each call, then an empty buffer at the end) and `read_all()` gathers it whole. Decode
  it with any Arrow library, or include the optional `jazmin_arrow.hpp` (below) to get an `arrow::Table` or a streaming
  `arrow::RecordBatchReader` straight away. For rows with no Arrow library at all, `export_shape(table, shape_json,
  options)` gives them as JSON or XML text in the shape you ask for (section 21), and `export_csv(query, csv_options)`
  as a CSV stream.
- **The `jazmin::query` builder** sets what a query reads: `table`, `filter` (the filters of section 8, as JSON text),
  `select`, `offset`, `limit` and `reverse`. `get_row(table, row)` reads one row by its **stored** index as a one-row
  stream.
- **`describe_json(what)`** returns the raw JSON of `"file"`, `"files"`, `"locks"`, `"masked"`, `"access"`, `"package"`
  or `"shapes"` — the same JSON every binding returns. `unlock`, `verify`, `read_file`/`open_file`, `changed` and
  `refresh` are the rest of the reading surface, each as the C interface documents it.
- **`versions_json()`** returns the file's versions (spec 11.3) as raw JSON, newest first — each with its number
  (0 the full write, *k* after *k* appends), `writtenAt`, `note` (null when none) and each table's live `rows`. Open
  the file as of an earlier version with `open_options().as_of(k)`; a version past the newest is a validation error.
- **Keys, passwords and unlock tokens go in options**, never in JSON: `open_options().key(secret).password(secret).unlock_token(secret)`,
  and `now(ms)` / `no_access_state()` for the C interface's open options. A `jazmin::secret` holds the text.
- **Errors are C++ exceptions by default** — a class per C status (`jazmin::format_error`, `key_error`,
  `unlock_required_error`, `access_expired_error`, `file_locked_error`, `validation_error`, `unsupported_error`,
  `io_error`), all deriving `jazmin::error` (`what()` is the library's message). Every call also has a `noexcept`
  overload taking an `error_info&` for code built with `-fno-exceptions`; define `JAZMIN_NO_EXCEPTIONS` and only those
  are declared. There is a `std::error_category` for the status codes too.

Writing takes the same route: `jazmin::create` (a new file), `jazmin::append` (rows after the file's last version) or
`jazmin::update` (the file written again, with changes) make a `jazmin::writer`. You give it rows — an Arrow IPC
stream, or a whole CSV, JSON or XML document — and stored files, then `finish()` does the work and returns what it did.
Nothing is at the path until `finish()`; a writer let go before `finish()` leaves the file as it was.

```cpp
#include <jazmin.hpp>

std::string key = jazmin::generate("key");                       // a new file key ("jzk1-…"); keep it

jazmin::write_options options;
options.key(jazmin::secret(key));                                // omit for a plain file; .password(...) for a password
options.options(R"({"columns": [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}]})");
jazmin::writer writer = jazmin::create("people.jzm", options);

// Rows with no Arrow library — a whole CSV document (its header names the columns):
std::string csv = "id,name\n1,Ann\n2,Bo\n";
writer.csv(nullptr, "insert", reinterpret_cast<const std::uint8_t*>(csv.data()), csv.size(), nullptr);
writer.csv(nullptr, "insert", nullptr, 0, nullptr);   // an empty piece ends the CSV text
// Or rows as an Arrow IPC stream (the reverse of reading), a piece at a time:
//   writer.rows(nullptr, "insert", arrow_bytes.data(), arrow_bytes.size());

std::string done = writer.finish();   // [{"table":"","rowCount":2,"inserted":2,...}] as JSON text
```

- **`create`, `append`, `update`** all return a `jazmin::writer` and take `jazmin::write_options`: `key(secret)` or
  `password(secret)` to encrypt (or to open, for an append or update), `options(json)` for everything the C interface
  documents for that kind of write (a new file's `columns`/`tables`, `metadata`, `codec`, `chunkRows`, `sortedBy`,
  `access` and its grants, `locks`; an append's or update's `table`, `keyColumns`, `delete`, `grants`, `revoke` and the
  tables' changes — sections 22 and 23), and `with_secrets(secrets)`. An append or update holds the file's lock until
  `finish()` or the writer is let go.
- **Rows.** `writer.rows(table, how, data, len)` takes a piece of an Arrow IPC stream (cut anywhere); `how` is
  `"insert"`, or `"upsert"` (an append or update only) to replace rows matching `keyColumns`. `writer.csv`,
  `writer.json` and `writer.xml` import a CSV/JSON/XML document with no Arrow library: give it in one call or cut into
  pieces, then an empty piece (data null, length 0) to end the text. The JSON and XML ones can also stream from a file
  on disk (`from_path`) so a document of any size is never held whole. `writer.file` stores a file (section 19) in the
  file.
- **Change files.** A key holder who may not write the file calls `reader.write_changes(changes_json, key, password)`
  on an open reader to make a sealed change file; the owner applies it with `jazmin::apply_changes(path, change, len,
  key, password, options_json)`, which returns `{"sender","fileChanged","updated","added","deleted","conflicts","refused"}`
  (section 23.6).
- **Compacting and rotating.** `jazmin::compact(path, key, password, options_json)` writes a file again in full (spec
  11.1). `jazmin::rotate_key(path, key, password, new_key, new_password, options_json)` rewrites it under a new key or
  password; `jazmin::rotate_owner_key(path, owner_key, new_owner_key, made)` gives a shared file a new owner key and a
  fresh access key for every surviving grant, putting the new secrets in a `jazmin::secrets` (`made.get(name)`) — the
  only record of them.
- **Secrets never go in JSON.** A grant's `key`/`unlockToken` and a lock's `password`/`unlockToken` hold the *name* a
  secret was given in a `jazmin::secrets` set (`set(name, jazmin::secret(value))`), passed with `write_options.with_secrets`;
  the C library copies the values as the writer is made. `jazmin::generate("key" | "accessKey" | "unlockToken" |
  "fileUnlockToken", owner_key)` makes the keys and tokens a write needs.
- **Close a writer when you are done.** After an error from a row-import call the writer takes nothing more; let it go
  (or `close()` it) to give the file up. `finish()` leaves the writer to be freed once, by its destructor.

**With Apache Arrow C++**, the optional header [cpp/include/jazmin_arrow.hpp](../cpp/include/jazmin_arrow.hpp) turns a
query's rows straight into an `arrow::Table`, and an `arrow::Table` into the rows a writer takes. Include it in addition
to `jazmin.hpp` and link Arrow C++ (the `jazmin::arrow` target, or `pkg-config --libs arrow`); `jazmin.hpp` on its own
never pulls Arrow in.

```cpp
#include <jazmin_arrow.hpp>
#include <arrow/api.h>

// Write an Arrow table: derive the columns from its schema, then give the writer the table's rows.
std::shared_ptr<arrow::Table> table = /* ... */;
std::string columns = jazmin::arrow::columns(*table);                       // [{"name":...,"type":...}, ...]
jazmin::writer writer = jazmin::create("people.jzm", jazmin::write_options{}.options("{\"columns\":" + columns + "}"));
jazmin::arrow::rows(writer, nullptr, "insert", *table);
writer.finish();

// Read a query back into one Arrow table, or a record batch at a time for a large result:
jazmin::reader reader = jazmin::open("people.jzm");
jazmin::stream rows = reader.query(jazmin::query());
std::shared_ptr<arrow::Table> all = jazmin::arrow::read_table(rows);        // the whole result

jazmin::stream more = reader.query(jazmin::query());
std::shared_ptr<arrow::RecordBatchReader> batches = jazmin::arrow::record_batch_reader(more);
std::shared_ptr<arrow::RecordBatch> batch;
while (batches->ReadNext(&batch).ok() && batch) { /* one batch at a time, the stream outliving the reader */ }
```

- **`to_ipc(table)`** encodes an `arrow::Table` to the Arrow IPC bytes a writer takes; **`rows(writer, table, how)`**
  does that and gives them to the writer. **`columns(table)`** (and `jazmin::arrow_columns(bytes)` in `jazmin.hpp`,
  which needs no Arrow) returns the JSON a new table's `columns` option wants, read from the schema.
- **`read_table(stream)`** decodes a whole query into an `arrow::Table`; **`record_batch_reader(stream)`** returns an
  `arrow::RecordBatchReader` that decodes batches as they arrive, so a result too large to hold whole is read a batch at
  a time. The `jazmin::stream` must outlive the reader. Errors follow `jazmin.hpp` — a throwing form and an
  `error_info&` form, and only the latter under `JAZMIN_NO_EXCEPTIONS`.

A runnable tour is [cpp/examples/quickstart.cpp](../cpp/examples/quickstart.cpp) (it writes a file and reads it back
with no Arrow library); [cpp/examples/write.cpp](../cpp/examples/write.cpp) and
[read.cpp](../cpp/examples/read.cpp) show `jazmin_arrow.hpp`. The wrapper passes every reading and writing level of the
shared conformance suite — plain, query, encrypted, shared, merged, files and signed, and `write`, `sequences`, the CSV
vectors, key rotation and compaction — proved the same way as the other bindings, and clean under AddressSanitizer and
UndefinedBehaviorSanitizer. For interop, CI has the C++ binding write a file and the JavaScript and .NET libraries —
each its own native implementation of the format — read it back and check its rows.

## 33. Swift: reading and writing

The repository has a Swift package, [swift/](../swift/README.md), that reads and writes JAZMIN files by calling the C
library of section 28. Swift imports the C interface directly — no FFI shim — so it reads and writes what the C
interface does, and reads exactly the files JavaScript, .NET, Python, C, Java and Go read.

> **Work in progress.** Reading is complete; writing covers new files so far (appends/updates and packaging follow).
> The package is the development one in this
> repository, built against the C library here (`swift test` with `-Xlinker -L…` naming the built library, or the
> Docker loop in [swift/README.md](../swift/README.md)). The published package — a binary XCFramework for Apple
> platforms, in its own repository — is a release-time matter.

```swift
import Jazmin

let reader = try JazminReader(path: "people.jzm", options: OpenOptions(key: "jzk1-..."))
defer { reader.close() }

let file = try reader.describe()                                   // the file's JSON: tables, columns, row counts
let za = try reader.count(filter: #"{"country": "ZA"}"#)           // how many rows a filter selects
let json = try reader.export(shape: #"{"$rows": {"id": "id", "name": "name"}, "$limit": 10}"#)   // JSON text

let stream = try reader.query(Query(filter: #"{"country": "ZA"}"#, select: ["id", "name"]))
let ipc = try stream.readAll()                                     // the rows as an Arrow IPC stream, for an Arrow library

let csv = try reader.exportCSV().readAll()                         // the rows as CSV text, no Arrow library needed
```

- **Rows come as an Arrow IPC stream.** `reader.query(_:table:)` returns a ``JazminStream``; read it a piece at a time
  with `next()`, or whole with `readAll()`, and hand the bytes to an Arrow library. For rows without an Arrow library,
  `export(table:shape:options:)` gives them as JSON or XML text in the shape you ask for (section 21), and
  `exportCSV(table:query:options:)` gives CSV text as a stream.
- **The `Query` value** sets what a query reads: `filter` (the filters of section 8, as JSON text), `select`, `offset`,
  `limit` and `reverse`. For a masked column (section 15.7), `maskedMerge` gives it as one column, as viewers show it,
  and `reveal` keeps what the mask shows when the lock is open. `Jazmin.arrowColumns(_:)` reads the columns an Arrow
  IPC stream declares (name and type), which is how you learn a merged masked column's type.
- **Open a lock with `reader.unlock(_:password:unlockToken:)`** (section 15.7) — it stays open for the life of the
  reader, so the stored files and masked columns behind it can then be read.
- **Read a stored file** (section 20) with `reader.readFile(_:start:end:)` — whole, or a byte range — and a whole
  read is checked against its SHA-256. For a large file, `reader.openFile(_:)` returns a `JazminFileStream` that
  streams it block by block (`next()` / `readAll()`), holding about one block at a time.
- **`reader.row(at:table:)`** reads one row by its **stored** index as a one-row Arrow IPC stream, and errors on a
  deleted or out-of-range row; **`reader.rows(start:count:table:)`** reads a window of **live** rows by position.
- **`reader.describe(_:)`** returns the file's JSON for `.file` (the default), `.files`, `.locks`, `.masked`,
  `.access`, `.package` or `.shapes` — the same JSON every binding returns. **`reader.shapeSchema(_:)`** gives the JSON
  Schema for a shape's export, and **`reader.verify()`** checks the whole file and reports what it found as JSON.
- **`reader.versions()`** lists the file's versions (spec 11.3), newest first, as `[JazminVersion]`: each with its
  `version` number (0 is the full write, *k* the file after *k* appends), `writtenAt`, `note` (nil when none) and
  `rows` (each table's live count). Open the file as it was at an earlier version with `OpenOptions(asOf:)`; a version
  past the newest is a `.validation` error. `reader.versionsJSON()` gives the raw JSON.
- **Keys, passwords and unlock tokens go in `OpenOptions`** (`key`, `password`, `unlockToken`), never in JSON; `now` and
  `accessState` are the open-time options. Open from a path (`init(path:options:)`) or from bytes
  (`init(data:options:)`).
- **Errors are typed.** A call throws a ``JazminError`` whose `kind` is the C status (`.format`, `.key`,
  `.unlockRequired`, `.accessExpired`, `.fileLocked`, `.validation`, `.unsupported`, `.io`, `.internal`), with
  `isKeyError` for the key/lock/expiry kinds; a call on a closed reader throws `.closed`.
- **Close a reader when you are done.** `close()` is safe to call more than once, and `deinit` frees a reader that is
  dropped without it.

- **Proved against the shared conformance suite.** The package reads exactly what the other libraries read: **every
  reading level the suite has — `plain`, `query`, `encrypted`, `shared`, `merged`, `files` and `signed` — passes in
  full** through it. The suite compares decoded cell values, so the tests decode the Arrow IPC with a small reader
  kept to the test target only (the package itself depends on no Arrow library — see
  [swift/README.md](../swift/README.md)). The `signed` level's publisher checks run on the C library's test-roots
  entry through a test-only C shim; a public built-in-roots `verifyPublisher` on the binding, as the other libraries
  expose, is a tracked follow-up.

### Writing a new file

```swift
import Jazmin

let options = CreateOptions(
    columns: [
        JazminColumn(name: "id", type: .int, nullable: false, index: ["sorted"]),
        JazminColumn(name: "name", type: .string, index: ["trigram", "sorted"]),
    ],
    metadata: ["title": .string("People")]
)
let writer = try JazminWriter.create(path: "people.jzm", options: options)
try writer.rows(arrowIPC)                           // a piece, or the whole, of an Arrow IPC stream of rows
try writer.file(FileSpec(path: "logo.svg", type: "image/svg+xml"), bytes: logoBytes)   // store a file (section 20)
let written = try writer.finish()                   // writes the file; written[0].rowCount, etc.
```

- **`JazminWriter.create(path:options:)`** begins a new file; **`rows(_:table:how:)`** adds a table's rows as the
  bytes of an **Arrow IPC stream** (the package depends on no Arrow library, so your Arrow library makes them — the
  write side of how `query` hands rows back); **`file(_:bytes:)`** stores a file in the document; **`finish()`** does
  the work and returns what was written. **Nothing is at the path until `finish`** — giving the writer up (`close()`,
  or letting it drop) leaves the path untouched.
- **Options are Swift structs.** `CreateOptions` takes `columns` (or `tables:` for several named tables), `sortedBy`,
  `metadata`, `chunkRows`, `codec`, `kdfIterations`, and `key`/`password` to encrypt the file. A `JazminColumn` names
  its `type`, `nullable`, `description`, and the `index` kinds to build; a `list` or `object` column carries its item
  or fields as `children`. `JazminValue` is the JSON a file's metadata holds.
- **Proved against the suite's `write` level** (118 checks: every type, nested columns, column and sort order,
  metadata and indexes, many tables, stored files, encryption, and the cases a writer must refuse), read back through
  the reader.

### Appends, updates and shared files

```swift
// Add rows after the file's last version
let appender = try JazminWriter.append(path: "people.jzm")
try appender.rows(moreRows)
try appender.finish()

// Write it again with changes: delete some rows, grant an access key
var change = UpdateOptions()
change.tables = ["": TableChange(delete: #"{"country": "ZZ"}"#)]
change.grants = [Grant(key: "jzk1-...", rows: .names(["ZA"]))]
let updater = try JazminWriter.update(path: "people.jzm", options: change)
try updater.finish()
```

- **`JazminWriter.append(path:options:)`** adds rows (and stored files) after the last version; **`update(path:options:)`**
  writes the file again with changes — delete a filter's rows, set or take away a `Mask`, grant (`Grant`) or revoke
  access keys, change `LockSpec`s and the document's settings. Both hold the file's lock until `finish()`.
- **Shared files** (spec 6.9): `CreateOptions.access` (an `AccessOptions` with `partitionBy`, `columnGroups` and
  `grants`), `CreateOptions.locks`, and `CreateOptions.package` write a file that access keys read in part. A `Grant`
  carries the access key, what it may see (`Access.all` or `.names`) of rows, columns and files, an expiry, and what
  it may edit (`GrantEdit`).
- **Keys never go in the options JSON.** A grant's key, a lock's password and unlock tokens are handed to the C
  interface as named secrets; the binding manages that set for you — you just put the real key or password in the
  `Grant`/`LockSpec`.
### Change files (a reader proposes, the owner applies)

```swift
// A reader with a grant proposes a change (spec 7.9)
let reader = try JazminReader(path: "ward.jzm", options: OpenOptions(key: "jzk1-..."))
let change = try reader.writeChanges(ChangeSet(update: [["id": .int(1), "note": .string("seen")]]))
reader.close()

// The owner applies it (dryRun first to see what would happen)
let applied = try JazminWriter.applyChanges(path: "ward.jzm", change: change, key: "jzk1-owner...")
print(applied.updated, applied.conflicts.count, applied.refused.count)
```

- **`JazminReader.writeChanges(_:)`** makes a change file the holder of the reader's key may send: rows to update, add
  or delete (`ChangeSet`). On a shared file the reader's access key seals it; on a keyed or password file, give the
  one it was opened with.
- **`JazminWriter.applyChanges(path:change:key:password:options:)`** applies it for the owner and returns
  `AppliedChanges` — how many rows were `updated`/`added`/`deleted`, the `conflicts` it held back (the row changed
  since the sender's copy), and the changes it `refused` (the document or grant did not allow them). `ApplyOptions`
  gives `dryRun` (work it out, write nothing), `overwrite` (apply held conflicts too) and `receivedAt`.
- A column can be **masked from the start** with `JazminColumn.mask` (a `Mask` naming its lock), the same mask an
  update sets or takes away.
- **Proved against the suite's `sequences` level in full** (663 checks: appends, updates, change files, conflicts and
  refusals, and one writer at a time) — and every other level, with **0 deferred** across the whole suite.

### Reading CSV into a file

```swift
let csv = Array("id,name\n1,Ada\n2,Grace\n".utf8)
let columns = try Jazmin.csvColumns(csv, inferTypes: true)   // work out the columns (comma by default)
let writer = try JazminWriter.create(path: "people.jzm", options: CreateOptions(columns: columns))
try writer.csv(csv)                                          // add the rows (whole, or in pieces with more: true)
_ = try writer.finish()
```

- **`Jazmin.csvColumns(_:delimiter:inferTypes:)`** works out a CSV document's columns to pass to `create`; with
  `inferTypes` the types come from the values, otherwise every column is text.
- **`JazminWriter.csv(_:table:how:delimiter:more:)`** adds rows from CSV text, matched to the file's columns by name.
  Give the whole document in one call, or stream it in pieces with `more: true` on every piece but the last.
- Going the other way, `JazminReader.exportCSV(…)` writes a query's rows out as CSV.
- **Proved against the suite's CSV vectors** (279 reads, 29 writes). The Swift binding is **feature-complete**, and a
  CI job has the JavaScript and .NET libraries read back every file it writes; only packaging remains.
