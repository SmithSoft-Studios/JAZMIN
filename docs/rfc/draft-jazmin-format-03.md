```
Internet-Draft                                              JAZMIN Project
Intended status: Informational                              October 2026
                                                    draft-jazmin-format-03

        JAZMIN: Javascript Secure Zipped Multi Index Notation
                     File Format, Version 1.0
```

## Abstract

JAZMIN is a binary container for tabular records: rows with named, typed
columns, stored column by column in compressed chunks. A file combines a
self-describing schema, per-chunk statistics, secondary indexes, optional
authenticated encryption, per-key access to partitions and column groups,
append-only updates and embedded files, so that a reader can locate and
decode only the data a query needs. This document specifies version 1.0 of
the format: its byte layout, value encodings, catalog, indexes, key
hierarchy, filter language and conversion rules to and from JSON, CSV and
XML.

## Status of This Memo

This is a project draft, not an IETF standard. It is versioned with the
reference implementations in this repository (JavaScript and .NET) and is the
normative contract between them. Where this document and an implementation
disagree, the implementation has a bug. Earlier drafts (draft-01 and
draft-02, formats "1.0" to "1.3" with magic `JZMN`) described pre-release
formats that this version replaces; see Appendix B.

## Table of Contents

1.  Introduction
2.  Conventions and Terminology
3.  Design Goals
4.  File Layout
5.  Data Types and Value Encoding
6.  Catalog
7.  Encryption and Keys
8.  Indexes
9.  Filter Language
10. Conversion to JSON, CSV and XML
11. Reader and Writer Requirements
12. Features and Extensibility
13. Security Considerations
14. Media Type Registration
15. References
Appendix A. Worked Example
Appendix B. Change Log
Appendix C. Design Notes (informative)

---

## 1. Introduction

JSON is the default interchange format for records, but large JSON documents
must usually be parsed in full before a single record can be read. Each record
repeats every property name, and JSON has no native compression, indexing or
encryption. CSV is smaller but untyped, and XML is more verbose than JSON.

JAZMIN keeps JSON's ease of use while addressing these issues:

- **Small:** values are stored column by column inside chunks, with
  per-column encodings (delta, dictionary, bit maps, scaled decimals), and
  every section is compressed.
- **Fast to query:** a reader decodes only the chunks and columns a query
  needs. Per-chunk statistics, sorted indexes and trigram indexes let it skip
  everything that cannot match.
- **Optionally secure:** every section can be encrypted with AES-256-GCM
  under its own key. One owner key can issue access keys that each open only
  some partitions (rows grouped by a column's value) and column groups, for a
  limited time if required.
- **Convertible:** a file converts losslessly to and from JSON arrays of
  objects, and to and from CSV and XML by defined conventions.

Like a Parquet footer, the catalog (the header and the sections it points
to) is written *after* the data. A writer can therefore stream any number of
rows without knowing row counts, offsets or index contents in advance. A
fixed-size trailer at the end of the file points to the header.

## 2. Conventions and Terminology

The key words "MUST", "MUST NOT", "REQUIRED", "SHALL", "SHALL NOT", "SHOULD",
"SHOULD NOT", "RECOMMENDED", "MAY" and "OPTIONAL" are to be interpreted as
described in BCP 14 [RFC2119] [RFC8174] when, and only when, they appear in
all capitals.

- **Table:** a set of rows sharing one list of columns. A file holds one or
  more tables.
- **Row:** one record. Rows are numbered from 0 per table in write order (the
  *row id*).
- **Column:** a named, typed field shared by all rows of a table. Columns
  have a *position* (0-based) in the table's column list.
- **Column group:** a set of columns stored, and in access-controlled files
  locked, together. Files that are not access-controlled have one group,
  `*`.
- **Partition:** the rows of a table that share a value of the partition
  column (access-controlled files), or all rows of the table.
- **Chunk:** a run of consecutive rows of one partition, stored as one
  section per column group (a *chunk part*). Chunks are numbered per table in
  write order (the *ordinal*).
- **Section:** a unit of storage: a 16-byte envelope followed by a payload
  that may be compressed and encrypted (4.3).
- **Catalog:** the header and the sections that describe where the data is
  (6).
- **Key form:** the comparable representation of a value (5.2).

All multi-byte integers are little-endian. "varint" means unsigned LEB128.
"zigzag varint" means a signed integer mapped with ZigZag encoding,
`(n << 1) ^ (n >> 63)` for 64-bit values, and then written as a varint.
"big zigzag varint" is the same mapping applied to an integer of any size
(`n >= 0 ? 2n : -2n - 1`), written as a varint of as many bytes as needed.

**JSON texts.** Besides the values of `json` columns, a file holds JSON
texts that readers use themselves: metadata (6.6), column attributes (6.2),
package settings and file directories (6.8), key-slot bundles (7.6.4) and
the owner directory (7.6.5). A name MUST NOT appear twice in one object of
these texts, at any depth: [RFC8259] leaves the meaning of a repeated name
open, and readers that keep the first, keep the last or fail would read one
file differently. Readers MUST reject a file whose JSON texts repeat a name.
Names are compared after their escapes are decoded, and case matters
(`"Name"` and `"name"` differ). The values of `json` columns are application
data and are not subject to this rule.

## 3. Design Goals

In priority order:

1. correctness and interoperability between implementations;
2. fast selective reads with bounded memory;
3. small files;
4. optional confidentiality, integrity and per-key access;
5. room to grow without breaking files (12);
6. simple implementations without third-party runtime dependencies.

Non-goals: in-place updates (files are written once, and changed by
appending or by writing a new version, 11); arbitrary nested documents as
first-class columns (nested values are stored in `json` columns).

## 4. File Layout

```
+---------------------------+  offset 0
| Preamble (64 bytes)       |
+---------------------------+  offset 64
| Chunk parts               |
| Index sections            |
| Statistics sections       |
| Embedded-file sections    |
| Catalog sections          |
| Key slots      (access)   |
| Header                    |
| Signature      (access)   |
+---------------------------+
| Trailer (44 bytes)        |
+---------------------------+  end of file
```

Readers MUST locate every section only through the offsets recorded in the
trailer and the catalog. The order above is the reference writers' order;
only the trailer's position is fixed.

### 4.1. Preamble

| Offset | Size | Field          | Description                                                  |
|-------:|-----:|----------------|--------------------------------------------------------------|
| 0      | 4    | magic          | ASCII `JZM1` (0x4A 0x5A 0x4D 0x31)                            |
| 4      | 2    | flags          | bit 0 ENCRYPTED, bit 1 PASSWORD, bit 2 ACCESS (7.6), bit 3 APPENDED (11.2). Other bits MUST be 0; readers MUST reject files with unknown bits |
| 6      | 2    | reserved       | 0                                                            |
| 8      | 16   | file_id        | Random bytes, unique per file version; bound into every encrypted section (7.4) |
| 24     | 32   | salt           | Random when ENCRYPTED, otherwise zero                        |
| 56     | 4    | kdf_iterations | PBKDF2 iterations when PASSWORD is set, otherwise 0          |
| 60     | 4    | reserved       | 0                                                            |

A reader that finds the magic `JZMN` (0x4A 0x5A 0x4D 0x4E) has a file in a
pre-release draft format. It MUST refuse it, and SHOULD say so.

### 4.2. Trailer

| Offset | Size | Field             | Description                                              |
|-------:|-----:|-------------------|----------------------------------------------------------|
| 0      | 8    | header_offset     | Absolute offset of the header section                    |
| 8      | 4    | header_length     | Length of the header section (envelope included)         |
| 12     | 8    | keyslots_offset   | Access-controlled files: the key-slot list section (7.6.4); otherwise 0 |
| 20     | 4    | keyslots_length   | Its length, or 0                                         |
| 24     | 8    | signature_offset  | Access-controlled files: the signature section (7.6.4); otherwise 0 |
| 32     | 4    | signature_length  | Its length, or 0                                         |
| 36     | 4    | trailer_crc       | CRC-32 of trailer bytes 0..35                            |
| 40     | 4    | magic             | ASCII `JZM1`                                             |

A trailer is **valid** when its magic and CRC are correct, every section it
names lies after the preamble and before the trailer, and the section that
ends last (header or signature) ends exactly where the trailer begins. A file
without a valid trailer at its end is incomplete (for example, a writer
crashed) and readers MUST reject it, except as described in 11.2.

### 4.3. Section Envelope

Every section is stored as:

| Offset | Size | Field          | Description                                                   |
|-------:|-----:|----------------|---------------------------------------------------------------|
| 0      | 1    | codec          | 0 = none, 1 = Deflate (raw, [RFC1951]), 2 = Brotli ([RFC7932]); 3 is reserved for Zstandard (12) |
| 1      | 1    | flags          | bit 0 ENCRYPTED; other bits 0                                 |
| 2      | 2    | reserved       | 0                                                             |
| 4      | 4    | raw_length     | Length of the payload after decryption and decompression      |
| 8      | 4    | payload_length | Length of the stored payload that follows the envelope        |
| 12     | 4    | crc32          | CRC-32 (IEEE 802.3) of the stored payload bytes               |

The payload is produced by **raw → compress → encrypt**. The CRC is computed
over the stored payload, after encryption.

- Writers MUST store a section with codec 0 when compression does not make it
  smaller.
- Readers MUST verify, in order, the CRC, the authentication tag (if
  encrypted) and that the decompressed length equals `raw_length`.
- Sections are limited to 2^32 − 1 bytes, raw and stored.

### 4.4. Section Identifiers

Every section has an identifier (UTF-8 text). It is bound into the
section's encryption (7.4) and selects its key (7.3, 7.6.3). `<t>` is the
table number (0-based), `<p>` a partition's text form (`*` for the single
partition of a file that is not access-controlled, otherwise its id in
base64url without padding, 7.6.3), and `<g>` a column group name. The other
numbers can all be worked out from the catalog, so every reader of a section
knows its identifier without extra fields:

- `<k>`: the position of a directory segment in its partition's list
  (0-based); the suffix `/<k>` is omitted for the first segment. A statistics
  block uses the number of its segment.
- `<n>` in `deletes/<n>`: the number of deleted row ids the section lists,
  which only grows until a compaction.
- `<d>`: the position of a delta in the header's `deltas` (0-based).
- `<s>`: the append number recorded with the section (`IndexRef.segment`,
  `FilesInfo.segment`); the suffix is omitted when it is 0.

| Section                          | Identifier                                  |
|----------------------------------|---------------------------------------------|
| Header                           | `header`                                    |
| Chunk part                       | `<t>/chunk/<ordinal>/<g>`                   |
| Chunk directory segment          | `<t>/dir/<p>[/<k>]`                          |
| Partition table                  | `<t>/partitions`                            |
| Statistics block *b* of a segment| `<t>/stats/<p>/<b>[/<k>]`                    |
| Column definitions               | `<t>/columns/<g>`                           |
| Deleted rows                     | `<t>/deletes/<n>`                           |
| Index (sorted directory, trigram)| `<t>/index/<column>/<kind>[/<s>]`            |
| Sorted index page *n*            | `<t>/index/<column>/sorted[/<s>]/page/<n>`   |
| Sorted index null postings       | `<t>/index/<column>/sorted[/<s>]/nulls`      |
| Append delta                     | `delta/<d>`                                 |
| Owner directory / owner catalog  | `owner` / `owner/catalog`                   |
| Chunk map / chunks appended since | `<t>/chunkmap` / `<t>/chunkmap/<s>` (7.6.5) |
| Embedded-file directory / block  | `files/dir[/<group>][/<s>]` / `file/<id>/<b>` (6.8) |
| Key-slot list / key-slot page *n* / signature | `keyslots` / `keyslots/<n>` / `signature` |

## 5. Data Types and Value Encoding

### 5.1. Types

| Type       | Meaning                                         | Value encoding (non-null)                                   |
|------------|-------------------------------------------------|-------------------------------------------------------------|
| `bool`     | true / false                                    | 1 byte: 0 or 1                                               |
| `int`      | signed 64-bit integer                           | zigzag varint                                                |
| `float`    | IEEE 754 binary64                               | 8 bytes                                                      |
| `decimal`  | exact decimal number                            | varint *scale*, then big zigzag varint *m*: the value is m × 10^−scale |
| `string`   | Unicode text                                    | varint length + UTF-8                                        |
| `datetime` | instant since 1970-01-01T00:00Z, in the column's unit (milliseconds in 1.0) | zigzag varint                    |
| `binary`   | bytes                                           | varint length + bytes                                        |
| `json`     | any JSON value (nested objects, arrays)         | varint length + UTF-8 JSON text [RFC8259]                    |
| `list`     | items of one type (5.4)                         | in streams of their own (5.4)                                |
| `object`   | named fields, each of its own type (5.4)        | in streams of their own (5.4)                                |

Notes:

- **Decimals** are written and read as text matching `-?\d+(\.\d+)?` (no
  exponent). The digits after the point give the scale: `12.50` is *m* = 1250,
  scale 2, and is read back as `12.50`. Text is canonical: leading zeros are
  removed and `-0`, `-0.0` and so on become `0`, `0.0`. Writers MUST reject a
  scale above 255 or more than 256 significant digits.
- **Datetimes** are UTC. Implementations MUST convert local times to UTC
  before encoding. A `datetime` represents an instant in the proleptic
  Gregorian years 1 to 9999 inclusive — from `0001-01-01T00:00:00.000Z` to
  `9999-12-31T23:59:59.999Z`. In the millisecond unit of format 1.0 that is
  −62135596800000 to 253402300799999. A writer MUST refuse a value outside this
  range, and a reader MUST refuse a file whose decoded `datetime` falls outside
  it (a format error).
- **`json`** values MUST NOT be the JSON literal `null`, which is a null cell.
- **Lists and objects** need the reader feature `nested-columns` (12). Their
  items and fields have any type, lists and objects included, at most 64
  levels below the column.

### 5.2. Key Form and Ordering

To compare values, implementations convert them to *key form*:

- `datetime`: its integer.
- `float`: −0 becomes +0.
- `decimal`: (*m*, scale) reduced by removing trailing zeros of *m* while the
  scale is above 0, so `1.50` and `1.5` have the key form (15, 1).
- every other type: unchanged.

Ordering per type:

- `bool`: false < true.
- `int`, `datetime`: numeric order.
- `float`: numeric order. NaN is unordered: it is never equal to any value,
  is never indexed, and is excluded from statistics.
- `decimal`: numeric order of *m* × 10^−scale. Values are equal when their key
  forms are equal.
- `string`: ordinal order of UTF-16 code units (JavaScript `<`, .NET
  `string.CompareOrdinal`).

`binary`, `json`, `list` and `object` are not ordered and have no key form.

### 5.3. Chunk Encoding

A chunk part's raw payload stores one *stream* per column of its column group,
in position order:

```
payload = for each column, in position order:
            stream_length : varint
            stream        : stream_length bytes
```

`stream_length` lets a reader skip columns it does not need. A stream is:

```
stream = flags      : 1 byte
                      bits 0-3  encoding (table below)
                      bit 4     HAS_NULLS
                      bits 5-7  reserved, MUST be 0
         null_bitmap: ceil(row_count / 8) bytes, only when HAS_NULLS is set;
                      bit r (LSB first) set => row r is null
         body       : the values of the non-null rows, in row order
```

`row_count` is the chunk's row count from its directory (6.3).

| Id | Encoding | Column types | Body |
|---|---|---|---|
| 0 | plain | all | each value encoded as in 5.1 |
| 1 | delta | `int`, `datetime` | the first value as a zigzag varint, then each later value as the zigzag varint of (value − previous value) |
| 2 | dictionary | `string`, `decimal` | `k` (varint, at least 1), then `k` distinct entries encoded as in 5.1, then one varint index (< `k`) per value |
| 3 | bitmap | `bool` | `ceil(n / 8)` bytes, where `n` is the number of values; bit `i` (LSB first) is value `i` |
| 4 | scaled float | `float` | per value: one byte `s`. If `s` ≤ 22, a zigzag varint `m` with \|m\| ≤ 2^53 follows, and the value is `m / 10^s` computed as one IEEE 754 binary64 division. If `s` = 255, the 8-byte binary64 value follows. Other values of `s` are invalid |
| 5 | nested | `list`, `object` | the streams of the values' parts (5.4) |

Rules:

- Writers choose each stream's encoding. Readers MUST support every encoding
  in the table (nested, with the reader feature `nested-columns`). New
  encodings are added only through reader features (12).
- `list` and `object` columns use encoding 5, and no other column does.
- Writers MUST use delta only when every difference fits in a signed 64-bit
  integer, and scaled float with `s` ≤ 22 only when `m / 10^s` reproduces the
  value's bits exactly. −0, NaN and infinities use `s` = 255.
- Readers MUST reject: an unknown encoding or one not allowed for the column
  type; reserved flag bits that are set; a stream whose length does not match
  its contents; a dictionary index out of range; a payload with bytes left
  over.

Informative: the reference writers use delta for `int` and `datetime` when it
is smaller than plain, dictionary when at most half the values are distinct,
bitmap for `bool`, and scaled float when most values are short decimals.

### 5.4. Nested Columns

A `list` or `object` column stores the parts of its values in streams of
their own, so a reader decodes only the fields a query uses, and repeated
text is stored once per chunk. Its definition (6.2) gives the type of a
list's items (`item`) or an object's fields (`fields`: at least one, in
position order, with unique names). A file with such a column MUST list the
reader feature `nested-columns` (12).

The column's stream uses encoding 5. After its flags and null bitmap (5.3),
its body holds *child streams*. Each is in the stream format of 5.3
(`stream_length`, flags, null bitmap, body), but counts *entries* instead of
rows:

```
object body = for each field, in position order:
                stream_length : varint
                stream        : one entry per non-null object
list body   = stream_length : varint
              lengths       : an int stream, one entry per non-null list
              stream_length : varint
              items         : one entry per item: sum(lengths) entries
```

- The column's entries are the chunk's rows. A field's entries are its
  object's non-null entries, in order. A list's items are the items of its
  non-null lists, in order: the first list's items, then the next list's.
- The lengths stream uses plain or delta encoding, with HAS_NULLS clear.
  Each length is a list's number of items (0 or more).
- A child stream for a list or object uses encoding 5 again. Any other child
  stream uses the encodings of its type (5.3).
- An item or field that is not `required` may be null; its stream's null
  bitmap says which.
- **Fields added later.** An object's body MAY end before its last fields:
  their streams are missing, and each of its entries has null for them.
  This is how a file gains fields when rows are appended (11.2): chunks
  written before keep their bytes, and the definition in the catalog gains
  the fields. Writers add fields only at the end of an object, and only
  fields that are not `required`; they never remove, rename, reorder or
  change fields of a file they append to (a rewrite can). Readers MUST
  reject a missing stream of a `required` field.

Example: a column `staff`, a list of objects {`name`: string, `tags`: list of
string}, with three rows: `[{"name":"A","tags":["x"]},{"name":null,"tags":[]}]`,
null, and `[]`:

```
staff  : flags 0x15 (encoding 5, HAS_NULLS), nulls 0b010
  lengths : flags 0x00, 2, 0            (rows 0 and 2)
  items   : flags 0x05                  (2 objects, none null)
    name  : flags 0x10, nulls 0b10, "A"
    tags  : flags 0x05                  (2 lists, none null)
      lengths : flags 0x00, 1, 0
      items   : flags 0x00, "x"
```

As bytes, with each stream's length first (a chunk part holding only this
column): `17 15 02 03 00 04 00 10 05 04 10 02 01 41 09 05 03 00 02 00 03 00 01
78`.

In addition to 5.3 (and the missing fields above), readers MUST reject: a lengths stream with HAS_NULLS set
or a negative length; lengths whose sum exceeds 2^31 − 1; a definition nested
more than 64 levels below its column (6.2); a list without an item, an object
without fields, or either on another type.

Informative: the reference libraries store list and object members this way
only when asked to (a setting, or a per-member attribute); otherwise such
members are `json` columns. A lookup of one row decodes only that row's
slice of each stream.

## 6. Catalog

The header and the catalog sections are messages of the schema
`spec/jazmin.proto`, encoded with the Protocol Buffers wire format [PROTOBUF].
Readers MUST ignore fields they do not recognise. Writers MUST NOT give a
different meaning to a field defined there. Repeated numeric fields are
packed. In the descriptions below, a list "as differences" holds its first
value as is and every later value as the difference from the previous one.

### 6.1. Header

The header section (`header`) holds a `Header` message:

- `reader_features` and `writer_features` (12).
- `created`, and `modified` / `append_count` for appended files (11.2).
- `previous` and `note`: the version chain and this version's optional note
  (11.3). Both are optional (12); a reader that does not use them ignores them.
- `metadata`: a free-form JSON object, as text, for application data. In an
  encrypted file it is encrypted with the rest of the header.
- `tables`: at least one `Table` (6.2).
- `keyring`: the secrets of a file encrypted with a key or password (7.3).
- `files`: embedded files (6.8).
- `access`: access-controlled files (7.6).
- `deltas`: the append deltas (11.2), oldest first.

A reader opening a file reads the trailer, the header and, for a key holder
of an access-controlled file, the key slots and signature (7.6). Everything
else is read when a query needs it.

### 6.2. Tables and Columns

A `Table` has a `name`, its `column_count`, its column groups, `sorted_by`
and `sort` (6.7), `partition_by` (7.6.2), its row, deleted-row and chunk counts, its
partitions (6.3), its indexes (8) and its deleted rows (11.2).

- **Columns** have a `position`, a unique non-empty `name`, a `type`,
  `required` (nulls not allowed), an optional `description` and optional
  `attributes` (a JSON object as text, for units, display formats and so on),
  and for `datetime` a `unit`.
- **Lists and objects** (5.4) also have their `item` or their `fields`, which
  are `Column` messages too. A field's `position` is its index among its
  object's fields; `required` says whether an item or field may never be
  null. Items and fields have no indexes.
- **Column groups** list every column exactly once. The default group `*`
  comes first; a table whose columns are all in named groups has no group
  `*`. Files that are not access-controlled have only `*`, listing
  every column. In access-controlled files, restricted groups list only
  their `column_count` and a `definitions` section (7.6.5).
- Writers MUST reject a null value in a `required` column and values that do
  not match the column type.
- Readers MUST reject a table in which two of the columns they can read have
  the same name (compared exactly, as text): a reader that took either would
  give one column's values as the other's.

A file MAY hold several tables. A reader that exposes one table at a time
MUST let the caller choose the table by name and SHOULD default to the first.

**Changing a file's tables** (adding, renaming or removing tables when a file
is written again). Other parts of a file name tables: links (6.6), saved
export shapes (6.8) and the document's `edit` (7.9). A writer that changes a
file's tables:

- SHOULD give a renamed table's new name wherever the file names it;
- SHOULD refuse to remove a table that a link, a saved shape or `edit` still
  uses, unless the same rewrite changes them too;
- where a saved shape or `edit` leaves `table` out (the first table), and
  the change makes another table the first, SHOULD name the table it read,
  so that it keeps reading the same rows.

### 6.3. Partitions and Chunk Directories

A table's **partitions** are listed in the header (`partitions`), in a
`PartitionTable` section (`partition_table`), or both. A writer MAY use the
section when there are many partitions, and the reference writers do so
above 64. A table without a partition column has exactly one partition: in a
file that is not access-controlled its id is empty, and in an
access-controlled file it is the partition named `*`, with an id derived like
any other (7.6.3). Readers combine the lists and then apply the deltas
(11.2).

Partition table entries are sorted by id. Writers SHOULD encode each
`Partition`'s `id` field first, so that a reader can find its own partitions
in a large table without decoding the others. A reader needs only the
partitions it reads: a key holder its own, and the owner those its query
selects.

Each partition lists its **chunk directory segments**, oldest first. A
segment is a `ChunkDirectory` section (`<t>/dir/<p>[/<k>]`) describing some
of the partition's chunks, in ascending ordinal order:

- `ordinals`, `row_starts` (the first row id of each chunk), both as
  differences, and `row_counts`;
- for each chunk, one part per column group, in group order: `part_offsets`
  (as differences, across the whole segment) and `part_lengths`, and in
  access-controlled files `part_digests` (32 bytes per part);
- `statistics`: the segment's statistics blocks (6.4).

Rules:

- Within a table, ordinals are unique and numbered from 0 with no gaps. A
  chunk's rows are `row_start` to `row_start + row_count − 1`. Chunks of all
  partitions together cover the table's row ids exactly once, in ordinal
  order.
- Readers MUST reject a segment whose lists have inconsistent lengths, and
  parts that lie outside the file.

### 6.4. Statistics

Each directory segment lists **statistics blocks**. A block covers some
columns (`columns`, by position) for every chunk of the segment and points to
a `Statistics` section holding, per covered column, one entry per chunk:

- `null_counts`: the number of null cells;
- `min` and `max`: bounds in key form (6.5), or empty when unbounded.

Bounds are present only for ordered types. A float bound is omitted when it
is not finite. A string `min` MAY be truncated to its first 64 UTF-16 code
units (without splitting a surrogate pair), because a prefix is still a lower
bound. A string `max` MUST be omitted when it is longer than 64 code units.

- In access-controlled files, a block MUST cover columns of one column group
  only, and is locked like that group's chunk parts (7.6.3).
- Statistics are optional: a segment MAY list no blocks, or blocks for some
  columns only. Readers treat missing statistics as unknown.
- Readers MUST reject a block whose lists do not have one entry per chunk of
  the segment.
- A reader MAY skip a chunk only when statistics prove no row can match
  (9.4).

**Leaves of nested columns.** A `list` or `object` column's entry MAY also
list statistics of its **leaves** (`leaves`): the fields and items inside it
that are not lists or objects. Each names its leaf by `path`, the field
positions from the column to it; a list's item adds no position, so the
item of a list of strings has the path of the list. Per chunk of the segment
it holds:

- `value_counts`: the leaf's entries in the chunk, null or not (one per item
  of the lists, or per object that is not null, that holds it);
- `null_counts`: how many of them are null;
- `min` and `max`: bounds over the entries that are not null, as for columns.

Leaves are optional, like other statistics: an entry MAY list some leaves or
none, and segments MAY differ (a segment written before a field was added
has none for it). Readers MUST reject an entry that lists leaves for a
column that is not a list or object, a path that does not lead to a leaf, a
path listed twice, lists without one entry per chunk, or a null count larger
than its value count. Readers that do not know `leaves` ignore them, as a
new optional field (Appendix B).

Informative: the reference writers write every leaf of every nested column.
On 5,000 companies with departments, employees and projects, they add 0.4%
to the file.

Informative: the reference writers write one block per column for tables
with one partition, so a query loads only the statistics of the columns it
filters on; and one block per partition and column group in
access-controlled files, which keeps the number of sections small with many
partitions.

### 6.5. Key-Form Bytes

Statistics bounds and sorted-index keys store key forms as bytes:

| Type       | Bytes                                                          |
|------------|----------------------------------------------------------------|
| `bool`     | 1 byte: 0 or 1                                                 |
| `int`, `datetime` | zigzag varint                                           |
| `float`    | 8 bytes binary64 (finite values only)                          |
| `decimal`  | varint scale, then big zigzag varint *m*, of the reduced key form |
| `string`   | UTF-8 (in index pages: varint length + UTF-8, as in 5.1)       |

### 6.6. Metadata

`metadata` is a free-form JSON object for application data (source system,
export time, owner and so on).

**Links between tables** (informative; no reader feature). The metadata member
`jazmin.links`, when present, declares links between the file's tables: an
array of `{ "name", "from": { "table", "columns" }, "to": { "table",
"columns" } }`, where each row of `from` refers to the row of `to` whose
columns hold equal values, column by column. Names are unique; `table` is a
table's name (`""` for a file's single unnamed table); the two column lists
have the same length and their columns the same types. Readers MAY use links
to show related rows or check them; readers that do not know the member ignore
it. Writers that rename or remove a table follow 6.2.

### 6.7. Sort Order

`sorted_by` lists column names. It declares that a table's rows are in
non-decreasing order of those columns, compared as in 5.2 with nulls first.
Writers MUST reject rows that break the declared order. Readers MAY rely on
it, for example to binary-search the statistics of the leading column, and
writers SHOULD NOT build a sorted index on the leading column, because
statistics already locate its values.

**Other text orders** (`sort`, optional). A table MAY declare its order as
`sort`, a list of keys `{ column, nocase, natural }`, so that text columns
sort ignoring case and accents (`nocase`), with the numbers inside them by
value (`natural`), or both. `nocase` and `natural` apply only to `string`
columns. Nulls come first, as in `sorted_by`.

- **`nocase`:** a value compares as its *folded* form: decomposed (Unicode
  NFD), without its nonspacing marks (General Category Mn), each code point
  lowercased by its simple lowercase mapping. So `apple`, `Banana` and
  `Émile` sort in that order.
- **`natural`:** a value is split into runs of ASCII digits (`0` to `9`) and
  runs of other characters, which are compared in turn: two digit runs by
  numeric value (leading zeros ignored; equal values: the shorter run
  first), two other runs as text (5.2, folded first with `nocase`), and a
  digit run before another run. A value that runs out first comes first. So
  `A2` sorts before `A10`.
- Values that compare equal (`apple` and `Apple` under `nocase`) MAY be in
  any order among themselves.
- **Unicode version:** the decompositions, the nonspacing marks and the
  lowercase mappings are those of the Unicode version an implementation has
  (its runtime's, or tables it carries), which the format does not name. Code
  points assigned since an older version may fold differently there, so an
  order of text holding them is the order of the version that wrote it.
  Readers do not check the order of the rows; a writer that appends to or
  rewrites the table checks the new rows against the order as it folds them,
  and MAY refuse rows that another version would accept.
- **`sorted_by` with `sort`:** writers write in `sorted_by` the leading keys
  of `sort` that use neither `nocase` nor `natural` (all of them for a plain
  order, which then needs no `sort`), so readers that don't know `sort`
  still rely on the part of the order they understand, and binary-search the
  leading column when it is plain. Readers that know `sort` take the order
  from it.
- Statistics and indexes compare as in 5.2 in every table: a filter means the
  same whatever the order. Only the leading key's statistics are searched,
  and only when it is plain.
- Writers MUST reject rows that break the order of `sort`, and keep it when
  they append to or rewrite the table. Writers that don't know `sort` drop it
  when they rewrite the table: the table then keeps only its `sorted_by`
  part, which is still true. No reader or writer feature is needed.

### 6.8. Embedded Files

A file MAY also store other files: HTML, scripts, styles, fonts, images,
audio, video, PDFs and so on. The header's `files` lists the **file
directory** sections (`directories`, each with a `group`), the next unused
content id (`next_content`), viewer settings (`package`, a JSON object as
text) and `segment` when an append wrote the directories.

- In files that are not access-controlled there is one directory, with group
  `*`. In access-controlled files there is one per file group, with `group`
  set to the group id (7.6.3).
- `package` holds the entry path (which MUST be a stored path), a title, the
  https origins the page may contact, whether WebAssembly is allowed, `pdf`,
  the page settings for the document's PDFs (below), and `edit`, what the
  document may change (7.9; in a shared file whose grants limit what keys
  send back, stored as `editByKey` instead, 7.9.1), `keyService`, the https address of the
  owner's key service for the file's online locks (6.8.2), `masks`, how
  viewers show masked columns' revealed values (7.6.8), `online`,
  whether the document needs the network, `pages`, the document's pages,
  and `files`, the document's own files (below). Viewers MUST
  treat stored files as untrusted content and SHOULD derive the page's
  security policy from these settings only.
- Each entry of `allowedOrigins` MUST be exactly an https origin: an https
  URL equal to its own origin, with no path, query, fragment or userinfo. A
  writer MUST refuse anything else. Because the page's security policy is
  built from these entries, a reader, and anything that builds that policy,
  MUST ignore any entry that is not such an origin, so that a file written
  by another tool cannot widen the policy or inject a directive into it.
- **Settings that cannot be read:** `package`, when it is not empty, MUST
  be a JSON object. A file whose `package` is not JSON, repeats a name
  (2), or is any other JSON value (an array, a number, text, `null`) is
  damaged: a reader MUST fail with a format error when it is asked for the
  settings, and a whole-file check MUST fail. A reader that does not need
  the settings MAY still read the file's tables and embedded files; one that
  reads them when it opens a file, as a viewer does, refuses the file.
- **Documents that need the network:** `online` is `"required"` (the
  document does not work offline: it loads scripts, styles or data it needs
  from the https origins it may contact) or `"optional"` (it works offline
  with less, such as a font that falls back). Writers MUST refuse it without
  at least one such origin. Viewers SHOULD tell the person that the document
  needs to be online, and with `"required"`, while the device is offline,
  SHOULD say so instead of showing a document that can't work. Readers that don't know `online` ignore it.
- **Pages:** `pages` is an ordered array of the document's pages, each an
  object with `path` (a stored path), `title` (text) and optionally
  `online` (as above, for that page, over the package's), `table` (the
  table a page's queries read when they name none; else the first table),
  `pdf` (page settings, over the package's) and `actions` (`print`, `pdf`,
  `image`, each `true` or `false`, over the page file's own). A path MUST
  NOT be listed twice. With `pages`, `entry` MUST be one of them (writers
  SHOULD set it to the first when it is left out): it is the page that
  opens first, and the one viewers that don't know `pages` show. Viewers
  SHOULD show each page the key can see as a tab, in order, and load a
  page when it is first shown; while the device is offline, a page that
  needs the network SHOULD say so in its own tab without keeping the
  others from showing. A page's buttons follow its actions; the page MAY
  turn an allowed action off and back on while it is shown, never on when
  it isn't allowed.
- **Pages only some keys see:** in an access-controlled file, a file's
  entry in a file group's directory MAY have `page`, an object with the
  members of a `pages` entry except `path`, and optionally `order` (a
  number). Only keys that read that directory know of the page. Viewers
  SHOULD show such pages after the package's `pages`, by `order` (pages
  without it last), then by path. The package settings are in the header,
  which every key reads: a page whose name only some keys may know MUST
  NOT be named in `pages` or `files`.
- **The document's own files:** `files` is an array of stored paths, or
  folders (a path ending in `/`, for every stored file under it), of files
  the document's pages use, such as scripts, styles and fonts. Viewers
  SHOULD NOT list them, or the pages, in lists of the file's files; pages
  load them as before, and a key that sees a file can read it. Writers MUST
  refuse a path that isn't stored and a folder no stored file is in.
  Readers that don't know `pages`, `page` or `files` ignore them, and show
  `entry` and list every file.
- Writers MUST NOT reuse a content id within a file, so block section ids
  stay unique across appends.

**File directory** (UTF-8 JSON; section id `files/dir`, or `files/dir/<group
id>` in access-controlled files, followed by `/<s>` when written by append
*s*):

```json
{
  "files": [ { "path": "img/logo.png", "type": "image/png", "content": 0, "groups": ["*"],
               "actions": { "save": false } } ],
  "contents": [ {
    "id": 0, "size": 3150, "sha256": "<hex>", "blockSize": 262144, "key": "<base64>",
    "blocks": [ { "offset": 0, "length": 0, "digest": "<base64>" } ]
  } ]
}
```

- `path` is relative, separated by `/`, 1 to 1024 characters, without empty,
  `.` or `..` segments or backslashes. A directory MUST NOT list a path
  twice.
- `type` is a media type. `content` refers to an entry of `contents`.
- `groups` (files that are not access-controlled) lists the groups that may
  see the file: `*` for everyone, or group names. Access-controlled
  directories omit it, so a key does not learn the names of other groups.
- `actions` (optional) says what viewers may do with the file: `open` (show
  it), `save` (save it as it is), `print` (print the page), `pdf` (save the
  page as PDF), `image` (save the page as an image) and `list` (show it in
  lists of the file's files; `false` for one the document page uses, such as
  a script or a font, which the page can still load), each `true` or
  `false`; `pdf` MAY instead be page settings, which allow it. An action
  left out is allowed. Writers MUST NOT write other actions or other types.
  Readers MUST ignore actions they do not know and values of the wrong
  type, and SHOULD take page settings they do not know as `true`. Actions
  steer viewers: a key that sees a file can read it whatever they say.
- In access-controlled files each file group's directory lists a file with
  its own `actions`, which MAY differ from group to group. A key that sees
  a file through several groups SHOULD take an action as allowed when any of
  those directories allows it (an action left out being allowed), and page
  settings for PDFs from the first directory that allows them. Writers that
  rewrite a file's directories SHOULD keep each group's actions.
- **Page settings** (`package.pdf`, and `pdf` in `actions`) are a JSON
  object of optional members: `format` (`A0` to `A6`, `Letter`, `Legal`,
  `Tabloid` or `Ledger`), `landscape`, `printBackground` and
  `preferCSSPageSize` (booleans: the last lets the page's CSS `@page` size
  win), `scale` (0.1 to 2) and `margin` (`top`, `right`, `bottom`, `left`:
  `0` or a number followed by `px`, `in`, `cm` or `mm`). Writers MUST NOT
  write other members or values. A page's PDF uses the package's settings,
  then its file's, each member over the one before.
- **Stored once:** within one version of a file, writers MUST store identical
  bytes (the same `sha256`) as a single content, however many paths or groups
  refer to it.
- A content's bytes are split into blocks of `blockSize` bytes (the last may
  be shorter). Block `b` is the section `file/<id>/<b>` (compressed when that
  helps). An empty file has no blocks.
- `key` (encrypted files only) is the content's random 32-byte key `K`. Block
  `b` is encrypted with `HKDF-SHA256(ikm = K, salt = preamble.salt,
  info = "JAZMIN/1/file/<id>/<b>")`.
- `digest` (access-controlled files only) is the base64 SHA-256 of the
  block's whole section. Readers MUST verify it.
- Readers MUST check `sha256` when they read a whole file.

Directory keys: none (not encrypted); `HKDF-SHA256(ikm = master, salt =
keyring.files, info = "JAZMIN/1/" || section_id)` (key or password); and in
access-controlled files `HKDF-SHA256(ikm = F(id), salt = preamble.salt, info
= "JAZMIN/1/" || section_id)`, where `F(id) = HKDF-SHA256(ikm = O, salt =
preamble.salt, info = "JAZMIN/1/file-group/" || id)`.

In access-controlled files, file groups use the partition id derivation
(7.6.3) on the group's name, and the owner directory lists `fileGroups`. A
grant MAY carry `files`: `*` or a list of extra file-group names. A key sees a
file group when its name is `*`, is in the grant's `files`, is one of the
grant's partitions, or the grant has `partitions: "*"` and the name is a
partition present in the file. The access bundle carries `files`: the ids of
the groups the key sees, mapped to base64 `F(id)`. A reader opens every
directory it has a secret for and merges the entries by path.

An append writes new directory sections (with `segment`) listing every
remaining file; files it keeps refer to their existing contents, and a file
it adds MAY refer to an existing content with the same bytes and the same
lock (or none). New contents are numbered from `next_content`, and the new
header's `next_content` is past them. In a file encrypted with a key or a
password that had no directory, `keyring.files` may still be empty: the
append then makes that secret, and the new header's keyring has it beside the
two it had. A file that an append removes or replaces, or whose groups it
narrows, is no longer listed, but its content stays in the file: a key that
could read it can still read it in the version before. Only a full rewrite
takes it out: it stores the files again under fresh keys and keeps only
referenced contents.

**Saved export shapes.** A directory MAY also list named export shapes
(`shapes`), which viewers and tools offer by name:

```json
"shapes": [ { "name": "Monthly totals", "description": "Per account", "default": true,
              "table": "transactions", "groups": ["*"], "shape": { "$rows": "amount" } } ]
```

- `name` (1 to 200 characters) is unique within the file, and `shape` is
  an export shape (10.4), a JSON object. `description` (at most 2,000
  characters), `default` (offered first; at most one per group) and
  `table` (the table the shape reads; left out, the file's first table) are
  optional. A file keeps at most 1,000 shapes.
- A shape is listed in the directory of each group that sees it, with
  `groups` as for files: written in files that are not access-controlled,
  left out in access-controlled ones.
- In access-controlled files, a shape's text names columns, whose names
  are secret from keys that can't see them (7.6.5). Writers MUST NOT give
  a key a group with a shape that uses a column, in any table it reads,
  that the key can't see: they refuse the write or the grant. Readers
  SHOULD list only the shapes that use columns their key can see (checked
  as 10.4 checks a shape), and MUST ignore entries that are not
  well-formed. A shape whose `table` the file does not have, or that links
  to a table the file does not have, is not listed either.

#### 6.8.1. Locked Files

In an access-controlled file, a stored content MAY be **locked**: opening it
needs, besides a key that sees it, a password, an unlock token from the
owner's key service, or both. A key that sees a locked content's file learns
its path, type and size, not its bytes. Locks are named; one lock MAY cover
several contents, so one password or token opens them all. Files that are not
access-controlled MUST NOT hold locks. A file with a lock (in its owner
directory) names the **writer feature** `file-locks` (12): a writer that
rewrote its directories without the locks would lose the locked contents'
keys.

- A locked content's entry in `contents` has `lock` (the lock's id, 1 to 64
  characters) and no `key`. Every directory that lists the content locks it
  with the same lock.
- A directory that lists a locked content has a member `locks`, an array of
  the locks its contents use: `{ "id": "<id>", "kind": "password" |
  "online" | "both", "salt": "<base64, 16 bytes>", "iterations": n,
  "keys": { "<content id>": "<base64>" }, "keyService": "https://..." }`.
  `iterations` is present for the password kinds; `keyService` (optional,
  online kinds) is the lock's own key service (6.8.2). `keys` holds, for each content of the directory with this
  lock, its key `K` sealed under the lock key: `nonce (12) || AES-256-GCM(K)
  || tag (16)`, with additional data `"JAZMIN/1/lock/" || id || "/" ||
  content id` (decimal).
- **The lock key `L`** (32 bytes):
  - `password`: `PBKDF2-HMAC-SHA256(UTF-8(password), salt, iterations, 32)`,
    with the limits of 7.2 on `iterations`;
  - `online`: `HKDF-SHA256(ikm = S, salt, info = "JAZMIN/1/lock/" || id)`,
    where `S` is the lock's secret, 32 random bytes;
  - `both`: `HKDF-SHA256(ikm = P || S, salt, info = "JAZMIN/1/lock/" || id)`,
    where `P` is the password's PBKDF2 output as for `password`.
- **The owner holds every lock** (7.6.5): the owner directory's `locks` is
  `[ { "id", "kind", "salt", "iterations", "key": "<base64 L>", "secret":
  "<base64 S>", "keyService" } ]`, with the lock's `salt`, `iterations`
  and `keyService` as in its directories and `secret` for the online
  kinds. With the owner key a reader opens locked contents without a
  password or token, and writers that rewrite the file (11.2, compaction)
  keep each lock's id, kind, salt, `L`, `S` and `keyService`, sealing each
  content's key again in the new version's directories. Changing a lock's
  password changes `L` and the sealed keys, not the contents.
- **An unlock token** gives `S` to a reader of an online lock:
  `"jzf1-" || base64url_nopad(S || SHA-256(S)[0..3])`. A key service, which
  holds `S` (from the owner directory, or the owner's list), SHOULD issue it
  only after its own checks (sign-in, 2FA, the person's grant, an audit
  record). Readers MUST verify the 4-byte checksum.
- **Readers** list a locked content's files with their lock (`id`, `kind`)
  and refuse to read them until unlocked. Given a password or token, a reader
  derives `L` and opens a key in `keys`; a tag that doesn't verify means the
  password or token is wrong. An unlock lasts while the reader is open.
- Readers that don't know locks see a content with no `key` and SHOULD
  refuse to read it, saying it has no key; they read everything else.
- **Limits:** a password lock can be guessed offline by whoever has the file
  and a key that sees the content, as fast as PBKDF2 allows; an online lock
  can't, as `S` is not in the file. Once a locked file is open, its bytes can
  be copied: a lock decides who can open, as actions (6.8) decide what
  viewers offer.

#### 6.8.2. Unlocking with a Key Service

A viewer can get an online lock's unlock token (6.8.1) from the owner's key
service itself, so the person signs in there and passes its checks (2FA)
instead of copying a token.

- **Where:** a lock's `keyService`, else the package's `keyService` (6.8):
  an https URL without user name, password or fragment (or an http one on
  a loopback host, `localhost`, `127.0.0.1` or `[::1]`, for development and
  tests). In access-controlled
  files both are inside sections the owner signs (7.6.5), so a viewer
  contacts only a service the owner chose. Readers MUST ignore an address
  that is not such a URL.
- **The request:** the viewer opens, in a new top-level window (so the
  service's own sign-in works), the address with the query parameters
  `jazmin=unlock`, `file` (the file id, hex), `lock` (the lock id) and
  `origin` (the viewer's origin, `null` for a page opened from disk), added
  to any it has. It sends no key, password or file content.
- **The answer:** after its checks, the service's page posts to
  `window.opener` the message `{ "type": "jazmin:file-unlock", "file",
  "lock", "token": "jzf1-..." }` with target origin `origin` (`*` when it is
  `null`). The viewer MUST accept it only from the key service's origin and
  for the file and lock it asked for, and then unlocks as with a pasted
  token. A token opens nothing without a key that sees the locked content.
- Online access keys (7.7) need their token before any of the file can be
  read, so a file can't name their service: their tokens are given as
  before.

### 6.9. Publisher Signature

A file MAY carry a **publisher signature**: proof of who published it,
checked against certificates that chain to a root the reader trusts (6.9.4),
with the document's **facts** (6.9.3) signed with it. It is OPTIONAL in every
file, shared or not, encrypted or not, and needs no reader or writer
feature: readers that don't know it ignore it.

#### 6.9.1. The Block and Where It Is

The publisher signature is a **block** placed immediately before the header
section: it ends exactly at `header_offset` (4.2). No catalog field refers to
it; readers find it by reading the 16 bytes before the header. A file without
a block has other bytes there, or none.

| Offset (from the block's end) | Size | Field        | Description                                          |
|------------------------------:|-----:|--------------|------------------------------------------------------|
| −16                           | 4    | block_length | Length of the payload that precedes this footer       |
| −12                           | 4    | crc32        | CRC-32 of the payload                                 |
| −8                            | 2    | version      | 1                                                     |
| −6                            | 2    | reserved     | 0                                                     |
| −4                            | 4    | magic        | ASCII `JZPS`                                          |

The payload is a `PublisherSignatures` message (6.9.6), unencrypted and
uncompressed. Readers of releases 1.0 to 1.7 see the block as unused bytes,
as they see a previous header after an append (11.2), and read the file as
before.

**Coverage.** Let `B` be the offset where the block's payload starts. The
signature covers every byte of the file except the block itself and the
trailer:

- every byte before `B` (the preamble, its flags included, and every section
  before the block);
- the header section, and in access-controlled files the signature section
  (7.6.4), by their bytes;
- and nothing else: the block, the header and (when present) the signature
  section MUST together fill the file from `B` to the trailer, with no other
  byte.

The trailer's offsets locate the header and signature sections and are not
covered: inserting the block moves them. Every section the trailer and the
catalog point to lies in a covered range, so a reader never shows a byte the
signature doesn't cover.

**What a reader concludes about the block:**

- No magic before the header: the file has **no** publisher signature. This
  is also what an append, update or compaction leaves (they write a new
  header elsewhere), and what moving bytes between the block and the header
  leaves: a signed file that is changed this way shows as not signed, never
  as signed. A relying party that expects a signature MUST treat "none" as
  failure, and confirms with the certifier (6.9.8).
- Magic present, but a wrong CRC, an unknown `version`, a non-zero
  `reserved`, a `block_length` that would start the payload inside the
  preamble, or a payload that isn't a valid `PublisherSignatures`: **invalid**
  (a damaged signature block, reason `block`).
- Any byte after `B` other than the block, the header and the signature
  section, or a file digest that doesn't match: **changed**.
- A file whose last bytes are not a valid trailer is not a valid file (4.2)
  and is not verified at all.

#### 6.9.2. What Is Signed

The **file digest** is:

```
D = SHA-256("JAZMIN/1/publisher-file" || file_id || SHA-256(bytes[0, B))
            || SHA-256(header section bytes) || SHA-256(signature section bytes, or no bytes))
```

`SignedDocument` (6.9.6) holds `D`, the file id, the document code and kind,
the facts' digest, the credential that signed, the time the signer claims,
and `algorithms`: **one entry per signature in the block, in the order of
`signatures`**. Each signature is over:

```
"JAZMIN/1/publisher" || the SignedDocument message's bytes, as stored in PublisherSignatures.signed
```

Because every signature signs the whole list, removing or reordering any
signature (to leave a weaker one, or to hide a co-signer) makes the list
wrong: readers MUST treat a block whose signatures' algorithms don't equal
`algorithms`, entry for entry, as **invalid**.

- The **first** signature has the role `publisher`; there is exactly one.
  Any others have the role `cosigner` (a second officer, or an auditor), and
  sign the same bytes with their own certified keys.
- Algorithms in this version: `ES256` (ECDSA P-256 with SHA-256, the signature
  as r || s, 64 bytes). `ML-DSA-65` (FIPS 204) is reserved for a later
  revision.
- Each signature carries its certificates (6.9.4), an RFC 3161 timestamp over
  the SHA-256 of its value, and a transparency-log receipt (6.9.5).

#### 6.9.3. Facts, Document Code and Kind

**Facts** are a JSON object of text values, chosen by the publisher for the
document's **kind**, for example
`{ "period": "2026-09", "recipient": "••••1234", "net": "12345.67", "currency": "ZAR" }`.
Their digest is `SHA-256(salt || JCS(facts))`, where `salt` is 16 random
bytes and `JCS` is the JSON Canonicalization Scheme [RFC8785]. The salt keeps
a guess of the facts from being confirmed against the digest.

- **Stored** in `PublisherSignatures.facts` as `salt || JCS(facts)`. In a file
  that isn't encrypted, as it is. In an encrypted file, encrypted with
  AES-256-GCM (7.1), uncompressed, stored as `nonce (12) || ciphertext || tag
  (16)`, with the associated data
  `file_id || 0x00 0x01 0x00 0x00 || u32(length of salt || JCS(facts)) || "publisher/facts"`
  (the form of 7.4 for an envelope with codec 0 and the ENCRYPTED flag), under
  the key derived as the header's key is, with its own label:

  ```
  key or password files:   HKDF-SHA256(ikm = master, salt = preamble.salt, info = "JAZMIN/1/publisher/facts")
  access-controlled files: HKDF-SHA256(ikm = H,      salt = preamble.salt, info = "JAZMIN/1/publisher/facts")
  ```

  Every key that reads the header reads the facts, and nobody else.
- **Kinds** with their fact names, in this version: `payslip` (`period`,
  `recipient`, `gross`, `net`, `currency`), `statement` (`period`, `account`,
  `closing`, `currency`), `invoice` (`number`, `date`, `buyer`, `total`,
  `currency`), `certificate` (`subject`, `issued`, `expires`) and
  `tax-certificate` (`year`, `recipient`). Other names are allowed;
  `recipient` and `account` values SHOULD be masked as shown above.
- The **document code** is issued by the certifier's signing service:
  `JZ-` followed by two groups of five symbols of Crockford's Base32
  alphabet, separated by `-`, the last symbol a check (the sum of the other
  nine symbols' values, each multiplied by its position from 1, modulo 32);
  for example `JZ-7F3K9-2QD40`. It is unique per signed document, and short
  enough to type or read out.

Readers SHOULD show the facts and the code in their own interface, beside the
result (6.9.8), never relying on the document's pages to show them.

#### 6.9.4. Certificates and Roots

Certificates are X.509 v3 [RFC5280], DER-encoded, limited to this profile;
readers MUST refuse any other, with their own strict parser (no general
X.509 processing is needed):

| Certificate | Key | Signed with | CA | Key usage (critical) | Extended key usage |
|---|---|---|---|---|---|
| Root | ECDSA P-384 | ecdsa-with-SHA384 (self) | yes, path length 2 | keyCertSign, cRLSign | none |
| Cross-certificate | ECDSA P-384 (a new root's key) | ecdsa-with-SHA384 (by a trusted root) | yes, path length 2 | keyCertSign, cRLSign | none |
| Issuing | ECDSA P-256 | ecdsa-with-SHA384 (by a root) | yes, path length 0 | keyCertSign, cRLSign | none |
| Publisher | ECDSA P-256 | ecdsa-with-SHA256 | no | digitalSignature | `id-jazmin-document-signing` |
| Status | ECDSA P-256 | ecdsa-with-SHA256 | no | digitalSignature | `id-jazmin-status` |
| Confirmation | ECDSA P-256 | ecdsa-with-SHA256 | no | digitalSignature | `id-jazmin-confirmation` |
| Log | ECDSA P-256 | ecdsa-with-SHA256 | no | digitalSignature | `id-jazmin-log` |
| Time-stamping | ECDSA P-256 | ecdsa-with-SHA256 | no | digitalSignature | id-kp-timeStamping (critical) |

- **Extensions** allowed, and no others: basicConstraints (critical),
  keyUsage (critical), extKeyUsage (critical only for time-stamping),
  certificatePolicies (holding `id-jazmin-policy`), subjectKeyIdentifier
  (REQUIRED in root, cross- and issuing certificates), authorityKeyIdentifier
  (REQUIRED in every certificate but a root), subjectAltName (publisher
  certificates only), and
  `id-jazmin-publisher-kind` (publisher certificates only, non-critical, a
  UTF8String `company` or `individual`). Each leaf certificate (publisher,
  status, confirmation, log, time-stamping) has exactly one of the extended
  key usages above; root, cross- and issuing certificates have none.
- **A publisher certificate's subject** holds `commonName` (the verified
  name), `countryName` (ISO 3166-1), and for a company `organizationName` and
  `organizationIdentifier` (2.5.4.97) in the ETSI form [EN319412-1]: `NTR`,
  the country, `-` and the registration number (for example
  `NTRZA-2020/123456/07`), or `LEIXG-` and an LEI. For a sole trader,
  `organizationName` is the trading name when there is one. A verified domain
  is in subjectAltName as a dNSName.
- **Chains** are the leaf, then its issuing certificate, then optionally a
  **cross-certificate**: a root's key certified by another root. A reader
  finds a certificate's issuer by its issuer name and authorityKeyIdentifier,
  among the chain and the block's shared certificates (6.9.6). A chain is
  trusted when the issuing certificate is signed by a trusted root, or by the
  root in the cross-certificate and the cross-certificate is signed by a
  trusted root. No other chain is accepted. This is how a new root works
  before readers have it built in.
- **Trusted roots** are those built into the reader. Readers MUST NOT let users
  or files add roots for this purpose.
- **Validity:** a signature's certificates MUST be valid at the time its
  timestamp proves (6.9.5), not at the time of reading: a certificate that has
  since expired still verifies documents signed while it was valid. A status
  or confirmation certificate MUST be valid at the `time` (or `issued`) of the
  statement it signed.
- The object identifiers (`id-jazmin-*`) are under the arc
  `1.3.6.1.4.1.67330.1`: SmithSoft's IANA Private Enterprise Number 67330
  [PEN], then `1` for JAZMIN. `.1` policy, `.2` document signing, `.3` status,
  `.4` confirmation, `.5` publisher kind, `.6` log; for example
  `id-jazmin-policy` is `1.3.6.1.4.1.67330.1.1`. Test vectors use the same
  numbers under `2.999.1` (ITU-T X.660's arc for examples), which no real
  certificate uses. An identifier under the arc is never reused or given
  another meaning: a change of meaning, such as a new certificate policy, gets
  a new number.

#### 6.9.5. Time, the Log and Status

- **Timestamp:** an RFC 3161 TimeStampToken [RFC3161] over the SHA-256 of
  the signature's value, signed by a time-stamping certificate whose chain is
  trusted (6.9.4), with `id-jazmin-policy` as its TSTInfo policy. The time it
  proves is the time of signing; `signed_at` is only what the signer claimed,
  and readers use the timestamp. A token SHOULD
  NOT carry certificates the block already carries (6.9.6).
- **Precision:** `signed_at` is in milliseconds (6.9.6), and a token's
  `genTime` and the times of a statement (below) MAY have a fraction of a
  second. A reader keeps at least the milliseconds of each of these times, in
  what it compares and in the result it gives: it does not cut or round one
  to the second.
- **The log:** the certifier's transparency log is a Merkle tree as in
  [RFC9162] (2.1). The entry for a signature is
  `"JAZMIN/1/log" || SHA-256(PublisherSignatures.signed) || SHA-256(the signature's value)`,
  and its leaf hash is `SHA-256(0x00 || entry)`, so each signature, a
  co-signature included, has its own leaf, and the log holds no facts.
  Checkpoints are C2SP signed notes [C2SP] in the `tlog-checkpoint` form,
  signed with signature type `0x02` (ECDSA P-256: a DER-encoded ECDSA
  signature over the SHA-256 of the note's text) by a log certificate's key
  (6.9.4). The log's **origin**, which is also the key name on the signature
  line, is the log certificate's `commonName`, which MUST be a valid C2SP
  origin (no spaces or `+`, for example `log.smithsoft.co.za/jazmin`); the key ID is the first 4
  bytes of the SHA-256 of the key's DER SubjectPublicKeyInfo. The log
  certificate MUST be valid at the time the signature's timestamp proves. A signature's **receipt** is a C2SP `tlog-proof@v1`
  text: the entry's index, its inclusion proof and the checkpoint.
  Checkpoints MAY carry witnesses' cosignatures (`PublisherSignatures.witnesses`
  is reserved for them).
- **Status, revocation lists and receipts** are JSON Web Signatures
  [RFC7515] in compact form, algorithm `ES256`. The protected header names
  the signer's certificate with `x5t#S256` (its SHA-256 thumbprint), and
  carries it in `x5c` unless the block already does. Times are RFC 3339 UTC strings
  ending in `Z`, with or without a fraction of a second;
  digests and nonces are base64url without padding; serial numbers are
  lowercase hexadecimal; a certificate is named by `{ "issuer", "serial" }`,
  `issuer` being the base64url SHA-256 of its issuing certificate's DER
  SubjectPublicKeyInfo.
  - **Status answer** (status certificate): `{ "digest": D, "certificate":
    { "issuer", "serial" }, "code", "status": "valid" | "revoked" |
    "withdrawn" | "superseded", "from"?, "time", "nonce" }`. `nonce` is the
    asker's random value (at least 16 bytes); a status stored at signing uses
    `D` as its nonce. It is about the `publisher` signature's certificate.
  - **Revocation list** (status certificate): `{ "issued", "next",
    "revoked": [{ "certificate": { "issuer", "serial" }, "from", "reason" }] }`,
    `reason` one of RFC 5280's reason names (`keyCompromise`,
    `affiliationChanged`, `superseded`, `cessationOfOperation`,
    `privilegeWithdrawn`). A certificate revoked from a time is invalid for
    signatures timestamped at or after it.
  - **Confirmation receipt** (confirmation certificate): `{ "party", "digest",
    "code", "facts", "status", "time" }`, `facts` being the facts' digest and
    `party` the relying party's account.
- **Which status wins**, question by question:
  - *Is a certificate revoked?* The most recent, by `time` or `issued`, of the
    statements about it a reader has: the status stored in the block (for the
    publisher's certificate), revocation lists, and online answers for its own
    nonce. Co-signers' certificates are checked with lists and online answers.
  - *Is the document withdrawn or superseded?* Only status answers say so (a
    list doesn't): the most recent of the stored status and online answers.
  - `from` is REQUIRED with `revoked`, `withdrawn` and `superseded`.
  - A stored status that doesn't verify, or lacks a required field, is ignored,
    as if the block had none.
- A **withdrawn** or **superseded** document is one its publisher took back
  or replaced; its signature is still valid, and readers SHOULD say so.

#### 6.9.6. Messages

```
PublisherSignatures {                // the block's payload
  bytes signed = 1;                  // a SignedDocument, encoded: the bytes signatures sign
  repeated PublisherSignature signatures = 2;   // the publisher's first, then any co-signers
  bytes facts = 3;                   // salt || JCS(facts); encrypted in encrypted files (6.9.3)
  string status = 4;                 // a status answer at signing (6.9.5)
  repeated bytes certificates = 5;   // DER: certificates shared by the block, each once: time-stamping, status, log,
                                     // and their issuing (or cross-) certificates when no signature's chain carries them
  repeated string witnesses = 15;    // reserved
}
SignedDocument {
  uint32 version = 1;                // 1
  bytes file_id = 2;
  bytes file_digest = 3;             // D (6.9.2)
  string code = 4;                   // the document code (6.9.3)
  string kind = 5;                   // the document kind (6.9.3), or ""
  bytes facts_digest = 6;            // SHA-256(salt || JCS(facts)), or empty
  repeated string algorithms = 7;    // one per signature, in order (6.9.2)
  string credential = 8;             // which credential signed, as the certifier names it
  int64 signed_at = 9;               // as the signer claims it (milliseconds); the timestamp proves it
  bytes holder = 15;                 // reserved: holder binding
}
PublisherSignature {
  string algorithm = 1;              // "ES256"
  bytes value = 2;                   // the signature (6.9.2)
  repeated bytes certificates = 3;   // DER: the leaf, its issuing certificate, optionally a cross-certificate
  string role = 4;                   // "publisher" or "cosigner"
  bytes timestamp = 5;               // RFC 3161 TimeStampToken
  string log_receipt = 6;            // C2SP tlog-proof@v1 (6.9.5)
}
```

#### 6.9.7. Paper

A document's page MAY show a QR code of the form `JZ1:` followed by the Base45
[RFC9285] encoding of the zlib-compressed bytes of a COSE_Sign1 [RFC9052]
object, signed with the publisher's key (algorithm ES256, `alg` -7, in the
protected header with `kid` (label 4): the first 8 bytes of the SHA-256 of the
publisher's certificate). Its payload is a CBOR map with text keys `code`,
`kind`, `facts` (a map of text values) and `signed_at` (an integer,
milliseconds). The QR carries no certificates: a reader needs the publisher's
certificate (already held, or fetched from the certifier by `kid`) to check
it offline; the certifier's portal checks it online.

#### 6.9.8. Verifying, and What Readers Show

To verify a file, a reader:

1. finds the block (6.9.1) and checks its CRC, version and coverage;
2. computes `D` and checks it against `file_digest`, and the file id;
3. checks that `algorithms` equals the signatures' algorithms, entry for
   entry, that the first signature is the publisher's, and each signature it
   knows over `"JAZMIN/1/publisher" || signed`;
4. checks each signature's chain (6.9.4), timestamp (inside the chain's
   validity) and log receipt;
5. checks revocation (6.9.5);
6. with a key that reads the header, decrypts the facts and checks them
   against `facts_digest`.

Its result is one of:

- **certified**: steps 1 to 5 pass with trusted chains for the publisher and
  every co-signer; with the verified name, kind and code, and the facts when
  it could read them;
- **signed**: steps 1 to 3 pass, but the publisher's certificate doesn't chain
  to a trusted root (including a self-signed certificate: signing with one's
  own key). Readers MUST NOT show any name, facts or code from it, only that
  the document was signed by an unknown key and not changed since;
- **changed**, **withdrawn** or **superseded**, **invalid** (with the reason),
  or **none** (6.9.1).

An **invalid** result names its reason: `block` (a damaged block, 6.9.1),
`algorithms` (the block's list of signatures: algorithms that don't match, a
first signature that isn't the publisher's, more than one publisher, or an
unknown role), `signature`, `chain` (including a co-signer whose chain isn't
trusted beside a trusted publisher), `timestamp`, `log`, `revoked` or `facts`.

Readers that show a result:

- SHOULD show it in their own interface, never inside the document's pages;
  a reader embedded in another site's page SHOULD NOT show a certified
  result, and SHOULD offer the certifier's portal instead;
- SHOULD show how fresh their revocation check is.

**Sealed documents.** Viewers MUST show the pages of a file with a certified
result without network access: its package's `allowedOrigins` are ignored for
it, and viewers SHOULD say that the document asked for the internet and was
shown without it. (A later revision may allow external files pinned by
digest.)

**Confirmation.** A certified result is the reader's own check. A
**confirmation** is the certifier's statement, from its own service, that it
signed this document and of its status, given as a confirmation receipt
(6.9.5) or on the certifier's portal. A confirmation comes from the certifier
itself.

**Space.** The block is not a section the catalog lists, so tools that report
a file's unused bytes SHOULD count it apart. A compaction or rewrite removes
it (the file must be signed again).

## 7. Encryption and Keys

### 7.1. Algorithms

| Purpose                        | Algorithm                                                  |
|--------------------------------|------------------------------------------------------------|
| Authenticated encryption       | AES-256-GCM, 96-bit random nonce, 128-bit tag [NIST SP 800-38D] |
| Key derivation from a key      | HKDF-SHA256 [RFC5869]                                       |
| Key derivation from a password | PBKDF2-HMAC-SHA256 [RFC8018]                                |
| Owner signatures               | ECDSA P-256 with SHA-256 [FIPS 186-5]                       |
| Integrity of plaintext files   | CRC-32 (detects accidental corruption only)                 |

All of these are available natively in browsers (WebCrypto), Node.js and
.NET. No custom cryptography is used. An encrypted section's stored payload
is `nonce (12) || ciphertext || tag (16)`.

### 7.2. Master Key

The master key is 32 random bytes. Its text form is:

```
"jzk1-" || base64url_nopad( key || SHA-256(key)[0..3] )
```

The 4-byte checksum lets software detect a mistyped or truncated key before
attempting decryption. Implementations MUST verify it when parsing.

Alternatively the master key is derived from a password:
`master = PBKDF2-HMAC-SHA256(UTF-8(password), salt, kdf_iterations, 32)`. The
PASSWORD flag is set and `kdf_iterations` is recorded in the preamble.
Writers SHOULD use at least 600,000 iterations and MUST NOT use fewer than
1,000. Readers MUST honour the recorded value, MUST refuse a value below
1,000, and MAY refuse a value above a limit of their own, before deriving
the key: a hostile file could otherwise tie up the reader for hours. The
reference implementations write and read at most 10,000,000.

### 7.3. Keys of Files Encrypted With a Key or Password

```
header_key  = HKDF-SHA256(ikm = master, salt = preamble.salt,  info = "JAZMIN/1/header")
section_key = HKDF-SHA256(ikm = master, salt = keyring[group], info = "JAZMIN/1/" || section_id)
```

The header carries the keyring: three 32-byte random secrets. The `index`
group locks index sections, `files` the embedded-file directories (present
only when the file stores files), and `data` every other section. Each
section's key depends on both the master key and a keyring secret, so every
section has a unique key.

### 7.4. Associated Data

Every encrypted section uses this associated data:

```
AAD = file_id (16 bytes) || envelope bytes 0..7 || UTF-8(section_id)
```

This binds each ciphertext to its file, codec, length and identity. Moving,
swapping or copying sections, or changing the codec byte, makes
authentication fail.

### 7.5. Rules

- In an encrypted file, every section except the key slots and the signature
  MUST be encrypted. A reader MUST reject an unencrypted section where
  encryption is required, which prevents downgrade attacks.
- A reader given a key or password for a file that is not encrypted MUST
  fail rather than silently read plaintext.
- Nonces MUST come from a cryptographically secure random generator. Because
  every section key is unique, random 96-bit nonces are safe. An append
  (11.2) seals the header again, and in an access-controlled file the owner
  catalog and, when they change, the owner directory and the key slots,
  and a restricted column group's definitions when its columns gained fields,
  under the keys they had: once for each append, each time with a new random
  nonce. A writer MUST NOT derive a nonce or use one again.
- Writing a new version of a file MUST use a new `file_id` and salt. Appends
  keep them (11.2).

### 7.6. Access-Controlled Files

An access-controlled file lets one **owner key** issue any number of **access
keys**. Each access key opens only the partitions and column groups it was
granted, and only the owner key can produce a file that readers accept. Such
a file sets the flags ENCRYPTED and ACCESS. PASSWORD MUST NOT be set, and
`kdf_iterations` is 0.

#### 7.6.1. Keys

- **Owner key:** a master key as in 7.2 (`jzk1-...`).
- **Owner signing key** (ECDSA P-256), derived deterministically:

  ```
  d = (OS2IP(HKDF-SHA256(ikm = owner key, salt = "", info = "JAZMIN/1/owner-signing", L = 48)) mod (n - 1)) + 1
  Q = d * G                       (65-byte uncompressed point 0x04 || X || Y)
  fingerprint = SHA-256(Q)[0..7]
  ```

  Here `n` is the order of P-256.
- **Access key text:**
  `"jza1-" || base64url_nopad( secret(32) || fingerprint(8) || SHA-256(secret || fingerprint)[0..3] )`.
  `secret` is 32 random bytes chosen by the owner. Readers MUST verify the
  checksum.
- **Slot id:** `SHA-256("JAZMIN/1/slot-id" || s)[0..7]`, where `s` is the
  owner key bytes or the access key's secret.

#### 7.6.2. Partitions and Column Groups

- **Partitions.** If a table's `partition_by` names a column (of type
  `string` or `int`, in the default column group), each row belongs to the
  partition named by that value's text form: decimal digits for `int`, the
  empty string for null. Otherwise the table has one partition. **A chunk
  MUST contain rows of one partition only**, so writers start a new chunk
  when the partition changes, and SHOULD receive rows grouped by partition.
- **Column groups.** Groups are named (`[A-Za-z0-9_.-]{1,64}`). Columns not
  listed in a named group form the default group `*`, which comes first. The
  partition column and the `sorted_by` columns MUST be in the default group.
- Partition names and column-group names are shared by all tables of a file:
  a grant of partition `C1` covers `C1` in every table.

#### 7.6.3. Secrets

Each version of a file has two fresh random 32-byte secrets, `H` (header) and
`O` (owner). Everything else is derived from them, with the preamble salt:

| Purpose                     | Derivation |
|-----------------------------|------------|
| Partition id                | `HMAC-SHA256(HKDF(O, salt, "JAZMIN/1/partition-id"), UTF-8(name))[0..11]` |
| Partition secret `P(id)`    | `HKDF(O, salt, "JAZMIN/1/partition/" \|\| base64url(id))` |
| Column group secret `C(g)`  | `HKDF(O, salt, "JAZMIN/1/column-group/" \|\| g)` |

Section keys (`HKDF(ikm, salt, info)` with `info = "JAZMIN/1/" || section_id`
unless stated):

| Sections | ikm |
|---|---|
| Header | `H`, with `info = "JAZMIN/1/header"` |
| Partition table, append deltas, deleted rows | `H` |
| Chunk directory segments of partition *p* | `P(p)` |
| Chunk parts, and statistics blocks, of partition *p* and column group *g* | `P(p) \|\| C(g)` |
| Column definitions of group *g* | `C(g)` |
| Indexes, index pages, owner catalog, chunk map | `O` |
| Owner directory | `O`, with `info = "JAZMIN/1/owner"` |

So:
- opening a chunk part or its statistics needs both its partition's secret
  and its column group's secret;
- an access key receives only the secrets it was granted, from which `O` and
  every other secret cannot be computed;
- partition ids are keyed by `O`, so they reveal nothing about names.

#### 7.6.4. Key Slots and Signature

**Key slots** are kept in **pages**, so that a key holder reads and checks
only the page that holds its slot, however many keys the file has. The slots,
sorted by slot id (ids unique), are split into consecutive pages. Each page is
a section `keyslots/<n>` (n = 0, 1, ...), unencrypted, codec 0, whose raw
payload is:

```
slot count      u32
slot table      count x { slot id (8) | offset u32 | length u32 }, sorted by id;
                the high bit of length marks an online slot (7.7)
sealed slots    offsets are relative to the first sealed slot
```

The **key-slot list** (`keyslots`, unencrypted, codec 0), which the trailer
names, lists the pages:

```
page count      u32
pages           count x { first slot id (8) | offset u64 | length u32 | SHA-256 of the page section (32) },
                sorted by first slot id
```

A key's slot can only be in the last page whose first slot id is not greater
than the key's slot id. Writers choose the page size; the reference writers
aim at about 16 KiB of raw payload per page. Readers MUST refuse a key-slot
list, key-slot page or signature section that is encrypted or uses a codec
other than 0.

A sealed slot is `nonce || AES-256-GCM(key = HKDF(s, salt, "JAZMIN/1/slot"),
aad = file_id || slot id) || tag` over a UTF-8 JSON bundle, where `s` is the
key the slot belongs to:

- **Owner bundle:** `{ "header": b64(H), "owner": b64(O) }`
- **Access bundle:** `{ "header": b64(H), "partitions": { id: b64(P(id)) },
  "partitionNames": { id: name }, "columns": { g: b64(C(g)) } }` (ids in
  base64url), plus `expires` / `online` (7.7), `files` (6.8),
  `submission` (7.8), `masks` (7.6.8) and `edit` (7.9.1). Readers MUST ignore bundle fields
  they don't know.

In a bundle, `b64` is the base64 of RFC 4648 section 4, with its padding
(a 32-byte secret is 44 characters, the last `=`): writers MUST write it so.
The partition ids are base64url without padding, as in section ids (4.4). A
bundle names each partition id and each column group once: a grant that
names a partition or a group twice gives it once.

A grant of all rows (`rows: "*"`) covers every partition present in that
version of the file.

**Signature section** (`signature`): unencrypted, codec 0. Its raw payload is
the owner public key `Q` (65 bytes) followed by an ECDSA P-256 / SHA-256
signature (64 bytes, r || s) over:

```
"JAZMIN/1/signature" || file_id || SHA-256(key-slot list section bytes) || SHA-256(header section bytes)
```

The key-slot list holds every page's digest, and every other section's digest
is in the header or in a section the header's digests cover, so the signature
covers the whole file.

#### 7.6.5. Catalog Differences

- Every `SectionRef` carries the section's SHA-256 (`digest`), and every
  chunk directory segment carries its parts' digests. Readers MUST verify
  each section they read against its digest, and MUST refuse a reference
  without one. In encrypted files, readers MUST also refuse an embedded
  content without a `key` (6.8).
- The owner directory SHOULD be stored with codec 0: its size would
  otherwise hint at the secrets and names it holds (13).
- The header's restricted column groups list only their name,
  `column_count` and `definitions`. A key holder decrypts the definitions of
  the groups it was granted, so it does not learn the names or types of
  other groups' columns.
- Indexes are listed in the owner catalog (`AccessInfo.owner_catalog`),
  not in the table, because they describe every partition and their column
  names could reveal restricted columns. Only the owner uses indexes.
- **Chunk map.** A table's entry in the owner catalog MAY reference a
  chunk map: for every chunk ordinal, its row count and its partition (a
  `ChunkMap` message). A chunk's first row id is the sum of the earlier
  chunks' row counts. With it, the owner finds the partition holding a row
  an index names and reads only that partition's chunk directory, instead
  of every partition's. Only the owner reads it (key `O`), because it
  reveals every partition's size.
  - **Sections:** a full write writes the table's whole map as section
    `<t>/chunkmap` (`chunk_map`). An append keeps it, and writes the chunks
    appended since the full write, the earlier appends' and its own, as
    `<t>/chunkmap/<s>` (`chunk_map_appended`, with `chunk_map_segment` =
    *s*). So a reader reads at most two map sections, and an append writes
    only the appended chunks, not the whole map.
  - **Writers** that write one MUST cover every chunk of the table. An
    append to a file without one, or with one that does not cover its
    chunks, writes none.
  - **Readers** join the two sections, and MUST ignore a map whose chunk
    count or total row count differs from the table's. A map only says
    where to look: readers MUST check the chunk directories they then read
    against it, and on any difference read every partition's directory
    instead. A chunk the map puts in a partition the table does not have,
    or in one its section does not list, is such a difference. A map that
    is wrong is not an error and never changes what a query returns: the
    rows, the counts and the errors are those of the same file without a
    map.
  - **Files without a map** remain valid; readers then read every
    partition's chunk directory, as before.
- The owner directory (`owner`, UTF-8 JSON) holds `{ "partitions": [names],
  "fileGroups": [names], "grants": [ { "key": "jza1-...", "rows": "*" |
  [partition names], "columns": "*" | [names], "files": ..., "label": "...", "expires":
  ..., "mode": ..., "share": ..., "edit": ... } ], "locks": [ { "id", "kind", "salt", "iterations",
  "key", "secret" } ], "masks": [ ... ] }` (`locks`: 6.8.1; `masks`: 7.6.8; `edit`: 7.9.1).
  Only the owner reads it.

#### 7.6.6. Reading

1. Read the signature section. With an owner key, `Q` MUST equal the key's
   derived public key. With an access key, `fingerprint(Q)` MUST equal the
   key's fingerprint. Otherwise fail with "not signed by the owner of this
   key".
2. Verify the signature. If it fails, raise a format error.
3. Find the page that can hold the key's slot in the key-slot list (binary
   search), read it and verify it against its digest; then find the slot in
   the page (binary search). If there is none, fail with "not granted".
   Unseal it (7.7) and decrypt the header. A slot marked online cannot be
   unsealed without its unlock token (7.7): a reader that has none fails
   with "unlock required", before the bundle, and so its `expires`, can be
   read.
4. For each table, find the key's partitions (their ids are in the bundle)
   in the header's partitions and the partition table (6.3), and add the
   segments that deltas list for them. Read only their directory segments,
   and the definitions of the granted column groups. A column group is
   granted when the bundle's `columns` has its secret; this holds for the
   default group `*` too, which a key may be without. The owner reads a
   partition's directory segments when a query needs that partition; with a
   chunk map (7.6.5), an index lookup needs only the partitions holding the
   rows it names.
5. Apply what the key may see. Readers MUST NOT return other partitions'
   rows or other groups' columns, and SHOULD report how many rows are
   hidden. A filter or projection naming a column the key cannot see MUST
   fail as if the column did not exist. Row ids are the table's, whatever
   the key: a request for one row by its id, when the row is in a partition
   the key cannot read, MUST fail with a key error, and MUST NOT say
   whether the row exists.

**Checking a whole file.** Only the owner key opens every section, so only
it can check a whole file: the signature again, then every section the
catalog names against its digest. A reader that offers such a check MUST
refuse it for an access key, as a request that is wrong, not as damage. The
signature section is in no digest and its envelope's reserved bytes (4.3)
are not in its CRC-32, so the check MUST refuse a signature section whose
reserved bytes are not 0.

#### 7.6.7. Authority

- Only the owner key can create or modify an access-controlled file that
  readers accept. Writers MUST reject a grant whose fingerprint does not
  match the owner key.
- Every new version (11.1) MUST use a fresh `file_id`, salt, `H` and `O`.
  Revoked keys therefore cannot read new versions.

#### 7.6.8. Masked Columns

A column of an access-controlled file MAY be **masked**: a key granted it sees
that the column is there, and a shown part the owner chose (`••••4821`), but
not its values, until the key holder unlocks it with a password, an unlock
token, or both: the locks of 6.8.1.

- **A masked column group** holds one masked column, of one table. Its name
  is chosen by the writer (the reference writers use `mask.` and the
  column's name, or a name made from it when that isn't a valid group name).
  Grants name it as any column group.
- **In a key slot** that grants it, the group is not in `columns`. The access
  bundle's member `masks` holds `{ "locks": { "<lock id>": { "kind",
  "salt", "iterations", "keyService" } }, "groups": { "<group>": { "lock":
  "<lock id>", "sealed": "<base64>", "column": { "table", "position",
  "name", "type", "shown", "unmasked" } } } }`: the lock as in 6.8.1 (without
  `keys`), the group secret `C(g)` sealed under the lock key `L` (`nonce (12)
  || AES-256-GCM(C(g)) || tag (16)`, additional data `"JAZMIN/1/lock/" ||
  lock id || "/column-group/" || g`), and the column: its table (the table's
  index in the header), position and name, its type (5.1) as text, and the
  names of its shown and unmasked columns when it has them.
- **The shown column** (`shown`, optional) is an ordinary column that holds
  what a masked value shows: text the writer made from the value by a rule,
  or values the owner gave. It is stored, filtered, sorted and indexed as any
  column.
- **The open group:** the shown column the writer made and the unmasked
  column (below) are in a column group of their own, granted plainly (not
  locked) to exactly the grants that have the masked group, so a key without
  the masked column sees nothing of it: not what it shows, nor the values of
  its unmasked rows. Writers MUST NOT put them in a group a key can have
  without the masked group. The reference writers name it the masked group's
  name and `.open` (or a name made from it), and add it to a grant that names
  the masked group. A shown column the owner fills stays in the owner's group.
- **Masked rows only** (`unmasked`, optional): a masked column MAY be null in
  rows that don't need masking, with their values in an ordinary column of
  the same type, the *unmasked* column (in the open group), which is null in
  the masked rows.
  Readers give both columns as they are (a filter on one doesn't see the
  other's values); viewers that know masks show a row's value from the
  unmasked column when it is not null, else from the masked column once
  unlocked, else as masked.
- **As one column:** a reader or an export that gives a masked column as one
  column, as viewers show it, MUST give each row's value by this rule, in
  this order: (1) the value in the unmasked column, when the column has one
  and the value is not null: the row is not masked; (2) the value in the
  masked column, when its lock is unlocked and its values are to be revealed;
  (3) null, when the lock is unlocked and the value in the masked column is
  null: an empty value is known to be empty; (4) the value in the shown
  column, when the column has one; (5) the text `••••` (four times U+2022).
  When the values are not to be revealed, the value of (1) is given as text,
  in the form CSV gives it (10.2), and the column is a string column: it may
  hold what values show. When they are, the column has its own type. The
  column stands where the masked column was defined, and the shown and
  unmasked columns are not given beside it. When the columns to give are
  named, they are given in the order named, and a name that is not a column
  of this view is refused: an unknown name, a shown or an unmasked column,
  and a masked column the key was not granted. A filter still names the
  columns as stored. A key that was not granted the masked column gets none of this.
- **Readers** list a masked column (name, type, lock, and its place among
  the columns they give, now or once unlocked, so viewers show it where it
  was defined) and give no value for it until its lock is unlocked: then they derive `L`, open `C(g)` (a tag that
  doesn't verify means a wrong password or token), and read the group as any
  granted group. An unlock lasts while the reader is open.
- **The owner** derives `C(g)` as for any group. The owner directory's
  `masks` lists `[ { "group", "lock", "table", "position", "column", "type",
  "shown", "unmasked", "show", "rows" } ]`, so rewrites and appends keep them
  and write every key slot again (`show`: the rule
  the shown column is made by; `rows`: the filter (9) of the rows masked, for
  rows added later; both writer conventions); its `locks` holds the locks
  (6.8.1).
- **Nothing else in these groups:** the masked group and its open group MUST
  hold no other column, of any table: those columns would be given to keys
  with the mask, or be locked with it. A writer MUST refuse, in a new file and
  in a rewrite, a mask that needs a group with another column in it, and a
  table that adds such a group; it MUST NOT take the group's name and leave
  its columns to another group. The name of the open group is kept free also
  when the mask has no shown or unmasked column. A file that has such groups
  already (see Appendix B) MAY be rewritten as it is.
- **Changing masks:** a rewrite MAY mask a column that wasn't masked, or
  unmask one, without widening anyone's access. A column masked moves into
  its own masked group, which every grant that covered the group it was in
  gets (masked), a grant given in the same rewrite too; a group left with no
  column in any table is no longer named by grants, and one that another
  table still has stays. When a mask goes, its open group MUST be taken from
  every grant, also when another table has a group of that name (as files
  of earlier releases can, see Appendix B): keys may have it by the mask only.
  With the mask, its rows get their shown values, and with a rows filter the
  value of each row that doesn't match moves to the unmasked column. A column
  unmasked keeps its group, now given plainly to the grants that had it
  masked; the shown column the writer made goes (one the owner fills stays),
  and the unmasked column's values move back into the column. Of a grant, a
  change of masks changes the column groups it names and nothing else: the
  grant MUST keep its partitions, file groups, label, expiry, mode and
  share, and its limit (7.9.1), as every grant written again does (11.1). A
  limit that was lost stays lost.
- **Older readers** don't know `masks`: to them the masked group is a group
  their key isn't granted, so the column is hidden; the shown and unmasked
  columns are ordinary columns.
- **Grants in the owner directory** name masked groups in `maskedColumns`,
  not in `columns`, and a grant of every group lists the groups that aren't
  masked in `columns`, with `allColumns: true`. So a writer that doesn't know
  masks grants no one a masked group when it rewrites the key slots: the
  column is hidden from keys rather than given to them unmasked.
- **Writer feature:** a file with a masked column names the writer feature
  `masked-columns` (12): a writer that rewrote its key slots without `masks`
  would leave keys without the column.
- **Viewer settings:** the package's `masks` (6.8) MAY say, for a masked
  column by name, how viewers show revealed values: `{ "reveal": "value" |
  "column", "seconds": n, "whenHidden": bool, "idleSeconds": n, "export":
  bool }`: one value at a time or the whole column; how long a revealed value
  shows (0: while unlocked); whether it is masked again when the viewer's
  window is hidden or loses focus; after how long without input (0: never);
  and whether viewers may export its revealed values when the person asks
  (false: an export has what values show). Readers SHOULD default to `value`,
  30, true, 60 and true; viewers SHOULD export what values show unless the
  person asks for the revealed values. These steer viewers: a key holder who
  unlocked a column can read its values with the library whatever they say.
  Viewers SHOULD also mask revealed values in what they print. A viewer MAY
  tell a page that embeds it, when that page asks, that a value or a column
  was revealed (the column and the lock); it MUST NOT pass on the value or
  which row it was.

### 7.7. Time-Limited Access

A grant MAY carry an expiry and a mode. These live in the owner directory;
the access bundle carries `expires` and, for online grants, `online: true`.
`expires` is a date and time as text, in the form of [RFC3339] with `Z` or
an offset; writers write UTC with milliseconds
(`2099-01-01T00:00:00.000Z`). A reader MUST refuse to open a file with a
bundle whose `expires` it cannot read (a format error): a key that expires
must never open as one that does not.
The owner directory also keeps an online grant's `share` (base64, 32 random
bytes), which never goes into the bundle. Writers MUST omit grants whose
expiry is not after the time of writing.

**Offline grants (library-enforced).** When a reader opens a file with an
access key whose bundle has `expires`, it MUST refuse if any of these holds:

1. the current time is after `expires`;
2. the current time is more than 5 minutes earlier than the header's
   `modified` (or `created`) time;
3. the current time is more than 5 minutes earlier than the last time this
   key opened this file on this device.

For check 3, readers SHOULD keep a per-user record named `<file_id
hex>.<key id hex>.json`, containing `{ "lastSeen": <epoch ms>, "mac": <hex>
}`, where `mac = HMAC-SHA256(HKDF(access secret, salt = file_id, info =
"JAZMIN/1/last-seen"), decimal lastSeen)`. Readers MUST refuse when the MAC
does not verify, and update `lastSeen` when the clock is later.

- **The name.** `key id` is the access key's slot id (7.6.1), 16 lower-case
  hexadecimal characters, as `file_id` is 32.
- **The MAC** is over the ASCII decimal digits of `lastSeen`, a whole number
  of milliseconds with no sign, fraction or exponent, and is written as 64
  lower-case hexadecimal characters.
- **A record that cannot be read** (not JSON, a member missing, a
  `lastSeen` that is not a number) is refused as one whose MAC does not
  verify. A reader MUST NOT write over a record it refuses.
- **When it is written.** Only for a key whose bundle has `expires`, only
  after checks 1 and 2 pass, and only when the current time is later than
  `lastSeen`: a clock that is behind by 5 minutes or less opens the file and
  leaves the record as it is. Writers of the record SHOULD replace it in one
  step (write beside it, then rename).
- **Where.** Implementations on one device SHOULD share the records, so that
  a file opened with one of them is protected in all. The reference
  libraries keep them in `%LOCALAPPDATA%\Jazmin\access-state` on Windows and
  `~/.jazmin/access-state` elsewhere.
- **A reader that keeps no record** (a browser, or software that only checks
  files) applies checks 1 and 2 only.

Test vector: for the access secret `00 01 02 ... 1f`, the file id
`00 01 02 ... 0f` and `lastSeen` 1700000000000, the MAC key is
`9285b4328a6d948d6e103c9710f9baa78a7e92501556a820daf347273e78224b` and the
record is
`{"lastSeen":1700000000000,"mac":"4b4888f5f036acce8f1b3b2e521f627eb0eca08407ff280a51d2fff5fbe544e9"}`.

**Online grants (key-service-enforced).** The slot is sealed with `KEK =
HKDF(access secret || share, salt, "JAZMIN/1/slot")` and marked online in the
slot table. A reader cannot open it without the share, which the owner's key
service provides as an **unlock token**:
`"jzu1-" || base64url_nopad(share || SHA-256(share)[0..3])`. To request one, a
client needs only the file id (from the preamble) and its key id. A key
service SHOULD issue tokens only before the grant's expiry and MAY apply any
other policy (authentication, 2FA, auditing). Readers MUST also apply the
offline checks to online grants that carry `expires`. Shares stay the same
across appends and rewrites, so stored tokens remain valid until the grant is
revoked or expires.

A reader given an unlock token checks its form first (the prefix, 36 bytes,
the checksum) and refuses one that is not a token with a key error, whichever
key it came with. A share that does not open the slot (another file's token,
or another key's) is a key error too, not "unlock required". The share of a
well-formed token given with a key whose slot is not online is not used: the
file opens as it would without it.

**Limits.** Offline expiry is enforced by readers: someone who controls their
machine can delete the last-seen record or use a modified reader. Online
expiry prevents new opens after expiry, but not the use of data already
obtained.

### 7.8. Submission Keys

An access key's holder can send files back to the owner, for example
records captured offline, without holding any key that opens the owner's
shared file. Such a file is an ordinary file encrypted with a key (7.3). Its
master key is the holder's **submission key**:

```
submission key = HKDF-SHA256(ikm = owner key, salt = "", info = "JAZMIN/1/submission/" || key id, L = 32)
```

Here `key id` is the access key's slot id (7.6.1) in lowercase hexadecimal
(16 characters).

- **Writers** SHOULD put it, base64, in each access bundle as `submission`
  (7.6.4).
- **The holder** gets it only by opening the shared file with the access key
  (and, for an online grant, its unlock token). The owner derives it.
- **The guarantee:** a file locked with it was made by someone who opened the
  shared file with that key. An access key alone, without the file, is not
  enough.
- **Readers** that don't know the field ignore it. Files written before it
  have none, until the owner's next rewrite.

The submission key opens nothing in the shared file. Neither the owner key nor
the access key can be worked out from it.

Software that files submitted files into a shared file:
- SHOULD identify the sender by the access key's slot id and open the file
  with that key's submission key;
- SHOULD refuse a file that does not open with it;
- SHOULD write the rows only into the partitions granted to that key;
- SHOULD refuse the files of revoked or expired keys.

Test vector: for the owner key `00 01 02 ... 1f` and the key id
`0001020304050607`, the submission key is
`457ac056dd344efb467cdc8a574b1469c328daafd2f09fe14782cd2818ecf29e`.

### 7.9. Change Files

A file's document MAY let people change, add and delete rows of one table.
The package (6.8) says what it may change in `edit`:

```json
{ "table": "claims", "key": ["claim"], "columns": ["status", "note"], "add": true, "delete": false }
```

- `table` (optional, default the first table); `key`, one or more columns
  that identify a row (string, int, decimal, datetime or bool); `columns`, the
  columns a change may set, not the key's; `add` and `delete` (optional,
  default false). At least one of `columns`, `add` and `delete` allows
  something.
- Writers MUST check that the table and columns exist, and, when `add` is
  true, that every column that can't be empty is a key column, an editable
  column or the partition column.

In a shared file whose grants limit what keys may send back (7.9.1), the same
object is stored as `editByKey`, and `edit` is absent. Everything this section
says of `edit` then holds for `editByKey`.

Changes reach the file as a **change file**: an ordinary file with one table,
`changes`, and the metadata member `jazmin.changes`:
`{ "version": 1, "file", "table", "key", "columns", "sender", "based" }`
(the file id the changes were made on, in hexadecimal; the table and key; the
editable columns the sender sees; the sender's access key id, or null;
`{ "writtenAt", "appendCount" }` of the sender's copy). Its columns:

| Column | Type | |
|---|---|---|
| `jazmin.op` | string, not null | `update`, `add` or `delete` |
| `jazmin.set` | json | the columns an update or add sets (null for delete) |
| each key column | as in the file | |
| each editable column | as in the file, nullable | the value wanted |
| `jazmin.before.` + each editable column | as in the file, nullable | the value the sender saw: of the columns an update sets; of all of them for a delete |

A shared file's change file is encrypted with the sender's submission key
(7.8); another encrypted file's with its own key or password (7.3); an
unencrypted file's is not encrypted.

Applying a change file:
- MUST use the file's `edit` at the time of applying, and MUST refuse a
  change file whose table or key differs, or whose columns have other types.
- In a shared file, MUST identify the sender as 7.8 says (a grant whose
  submission key opens the change file; not revoked; written and received
  before the grant expires), and MUST refuse each change to a row in a
  partition the grant doesn't cover, or that sets a column the grant doesn't
  cover. The partitions and column groups are those of the table `edit`
  names, which may differ from another table's in the same file. An added row
  without the partition column goes into the grant's partition when the grant
  has exactly one, and is refused otherwise. In detail:
  - **The sender:** a grant in the owner directory (7.6.5); a key without
    one there is revoked. Software MAY be told the sender's key id by the
    service that received the file, and then tries only that grant's
    submission key; otherwise it tries each grant's.
  - **Expiry:** a grant with `expires` takes a change file only if the file
    was received at or before that moment, and written at or before it. The
    time written is the change file's `modified`, or its `created` when it
    has none (6.1); the time received is the receiving software's, as it
    knew it when the file arrived. An `expires` that isn't a date allows
    nothing.
  - **A row's partition** is named as 7.6.2 says, by the partition column's
    value: its text, the decimal digits of an `int`, and the empty string
    for null. A grant's `rows` (7.6.5) are such names, or `"*"` for every
    partition.
  - **Partitions checked:** a change to a row that exists is refused when the
    row's partition, as the file has it now, isn't granted. An update or add
    that sets the partition column is refused when the partition it names
    isn't granted, so a row can't be moved out of the grant's partitions, nor
    into another's.
  - **The partition column as a key column:** when the partition column is
    one of `edit.key`, a row names its partition in its key. An added row
    is refused when the partition its key names isn't granted, as one that
    sets the partition column is, and it is not put into another partition.
  - **An added row that names no partition** (the partition column is
    neither set nor one of `edit.key`): with a grant of exactly one
    partition and a `string` partition column, the column takes that
    partition's name. Otherwise, a grant of every partition included, the
    row is refused: a partition name is not turned into an `int`.
  - **Columns covered:** those of the column groups the grant names in
    `columns` and `maskedColumns`, or every column when `columns` is
    `"*"` or `allColumns` is true (7.6.8).
- MUST refuse changes `edit` doesn't allow (an operation, a column), or that
  the sender's limit doesn't allow (7.9.1), and added rows that would leave a
  column that can't be empty empty.
- SHOULD hold, not apply, a change to a row that changed since the sender's
  copy (a `jazmin.before.` value differs from the row's), an added key that
  exists, or a change to a row that is gone; and report each, with the values
  before, wanted and now. Software MAY apply held changes when the owner asks.
- The file id is informative: a rewrite gives a file a new id, so it is not
  checked.

#### 7.9.1. Limits per Key

A grant of a shared file MAY narrow what its key may send back. Its limit,
`edit`, is a JSON object with the optional members `columns` (an array of
distinct, non-empty names of columns of the table the document edits), `add`
and `delete` (`true` or `false`). An absent member narrows nothing: `columns`
means every column the document allows; `add` and `delete`, as the document
has them. A limit MUST NOT have other members.

```json
{ "key": "jza1-...", "rows": ["W1", "W2"], "edit": { "columns": ["ackNote"], "add": false, "delete": false } }
```

- **Where:** the limit is in the grant in the owner directory (7.6.5) and, as
  the same JSON value, in the key's access bundle (7.6.4). Software that
  applies change files MUST use the owner directory's; the bundle's tells the
  key holder.
- **The intersection:** a sender may set a column only if the document's
  settings, its limit and its grant's column groups all allow it; may add
  rows only if the document and its limit allow it; and may delete rows
  likewise. All three are taken at the time of applying. A limit can only
  narrow: when a grant is given, writers MUST refuse a limit that names a
  column the document doesn't allow or that is outside the grant's column
  groups, or that allows adding or deleting where the document doesn't. A
  limit kept from before that names more than the document now allows is
  valid; the intersection applies.
- **editByKey:** a limit *can narrow* when it has `columns`, or `add` or
  `delete` that is `false`, whatever the document allows now. When at least
  one grant has a limit that can narrow, or a limit that was lost or cannot
  be read, writers MUST store the document's settings as
  `package.editByKey` and leave out `package.edit`, MUST write a limit on
  every grant in both places (`{}` for a key without one; none for a lost
  one, see below), and MUST name the writer feature `edit-limits` (12).
  Otherwise writers MUST store the settings as `package.edit` and leave out
  `editByKey`, the limits and the feature. So a limit stays until the owner
  removes it or the grant ends: it is kept when the document has no settings,
  and when they allow no more than the limit does, and it holds again when
  the document allows more. (Readers that don't know `editByKey` find no
  `edit`, and so treat the document as one that takes no changes.)
- **Fail closed:** in a file with `editByKey` or the writer feature
  `edit-limits`, a grant without a limit, or with a limit that isn't well
  formed, allows nothing: software that applies change files MUST refuse each
  of its key's changes, and SHOULD say that the key needs to be granted
  again. Readers SHOULD report such grants to the owner, and writers MUST
  keep them so until a grant with a limit is given for the key.
- **Carrying:** appends, rewrites and key rotations MUST keep each grant's
  limit. A grant given again for the same key without a limit keeps the one
  it had; software MAY offer a way to remove it. An append MAY narrow or
  widen a limit (unlike the rest of a grant, 11.2): it writes the owner
  directory and the key slots again.
- **Senders:** software that makes change files SHOULD refuse changes the
  key's limit doesn't allow, and viewers SHOULD give the document only what
  the key may do.
- **Refusals:** a change outside the limit is refused, never held; an
  overwrite does not apply it.

## 8. Indexes

**Postings** are lists of ascending row ids, written as `varint count,
varint first, varint delta...`. Every index section and page, and the
deleted-rows section, starts with one **encoding byte**: 0 for the encodings
in this document. Other values are reserved for reader features (12), and
readers MUST reject them otherwise.

### 8.1. Sorted Index (`sorted`)

Allowed for ordered types (`bool`, `int`, `float`, `decimal`, `string`,
`datetime`). The index's entries are its distinct key forms in ascending
order (5.2), each with its postings; NaN floats are not indexed. The entries
are cut into **pages**, each its own section, with an `IndexDirectory`
section in front:

- **Page payload:** encoding byte (0), varint entry count, then per entry the
  key (6.5, strings with their length) and its postings.
- **Directory:** each page's `first_keys`, `entry_counts`, `page_offsets` (as
  differences), `page_lengths` and, in access-controlled files,
  `page_digests`; and `nulls`, a section holding the encoding byte and the
  postings of null cells (absent when there are none). A first key is in
  key form (6.5); every page has one, so for a `string` index no bytes are
  the empty text, not an absent key.

**Page payload, encoding 1** (reader feature `index-deltas`, 12): as
encoding 0, with keys and first row ids as differences from the previous
entry's. Each page decodes on its own:

- **`int` and `datetime` keys:** the page's first key is a zigzag varint, as
  in encoding 0; each later key is a varint of its difference from the
  previous key (at least 1, as keys ascend).
- **`string` keys:** varint *shared*, varint *rest*, then *rest* bytes. The
  key's UTF-8 bytes are the first *shared* bytes of the previous key's,
  followed by those (*shared* is 0 for the page's first key).
- **Keys of other types:** as in encoding 0.
- **Postings:** varint count (at least 1); the first row id as a zigzag
  varint of its difference from the previous entry's first row id (from 0
  for the page's first entry); then varint deltas, as in encoding 0.

A file with a page in encoding 1 lists `index-deltas` in `reader_features`.
Readers MUST reject encoding 1 in a file that does not.

A key *v* can only be on the last page whose first key is at most *v*. `eq`
and `in` read that page; `gt` and `gte` read it and every later page; `lt`
and `lte` read every page up to it; `startsWith` reads from the prefix's page
while the next page's first key still starts with the prefix. Readers MUST
check that a page holds `entry_count` entries.

Informative: the reference writers cut pages of about 64 KiB of raw entries,
so a small index is one page. They cut encoding 1 pages where encoding 0
pages would be cut, so a lookup decodes as many entries, and write encoding
1 only when asked to, until a major version makes it the default.

### 8.2. Trigram Index (`trigram`)

Allowed for `string`. Each value is lower-cased with ASCII-only folding
(`A`–`Z` become `a`–`z`; every other code unit is unchanged), which keeps the
index identical across implementations, and split into its distinct
overlapping 3-code-unit substrings. The payload is:

```
encoding byte (0)
varint gram_count
repeat gram_count (ascending, ordinal):
    3 x uint16 code units
    postings
```

To answer `contains` or `icontains` with text *t*, the reader intersects the
postings of all trigrams of *t*. The result is a superset of the matches, and
the reader MUST then evaluate the real condition on each candidate. The index
cannot help when *t* is shorter than 3 code units, or for `icontains` when
*t* contains non-ASCII characters.

### 8.3. Index Segments

An index entry (`IndexRef`) names the `column`, the `kind`, the `section` and
the `segment`: 0 for an index written with the file, *s* for the index of the
rows added by append *s*. Readers MUST combine every segment of a column and
kind by the union of their results.

## 9. Filter Language

### 9.1. Syntax

A filter is a JSON object, deliberately the same shape as common GraphQL
`where` input types:

```json
{ "country": "ZA",
  "age": { "gte": 18, "lt": 65 },
  "or": [ { "name": { "icontains": "smith" } }, { "vip": true } ],
  "not": { "status": { "in": ["closed", "void"] } } }
```

- Members of one object are combined with AND.
- `and` / `or` take arrays of filters; `not` takes one filter.
- `{ "col": value }` is shorthand for `{ "col": { "eq": value } }`.
- `{ "col": null }` means `isNull: true`.

### 9.2. Operators

| Operator              | Types              | Meaning                                         |
|-----------------------|--------------------|-------------------------------------------------|
| `eq`, `ne`, `in`      | ordered types      | equal / not equal / equal to any element of an array |
| `gt` `gte` `lt` `lte` | ordered types      | comparison (5.2)                                |
| `contains`            | `string`           | case-sensitive substring                        |
| `icontains`           | `string`           | case-insensitive substring                      |
| `startsWith`          | `string`           | case-sensitive prefix                           |
| `isNull`              | all                | `true`: cell is null; `false`: cell is not null |
| `any`, `all`          | `list`             | at least one item / every item matches a filter |
| `match`               | `object`           | the object's fields match a filter              |

Operands are converted to the column type: `"42"` is accepted for an `int`
column, an ISO-8601 string for a `datetime` column, and a number or decimal
text for a `decimal` column. An unknown column, an unknown operator, or an
operator invalid for the column type MUST be reported as an error.

**Case-insensitive matching (`icontains`).** The reader folds both the stored
value and the operand by Unicode **simple case folding** — the mappings of
`CaseFolding.txt` with status `C` or `S` — and then tests whether the folded
operand is a substring of the folded value, by Unicode scalar value. Simple
case folding is independent of locale and of a code point's position, so every
implementation folds a given string the same way; it maps each code point to
one or keeps it, and it neither decomposes a character nor removes its accents
(so `café` does not match `cafe`). This is a *case* fold only, narrower than the
`nocase` collation of 6.7, which also drops accents. The Unicode version is the
implementation's own, as for `nocase` (6.7): a code point assigned since an
older version may fold differently there. The trigram index (8.2) folds ASCII
only and remains a superset pre-filter; the reader applies this fold when it
checks each candidate.

**Lists and objects (5.4).** The operand of `any`, `all` and `match` is a
filter:

```json
{ "lines": { "any": { "sku": "A", "qty": { "gt": 5 } } },
  "head":  { "match": { "city": "Durban", "geo": { "match": { "lat": { "lt": 0 } } } } },
  "tags":  { "any": "vip" } }
```

- For an object (`match`), or a list whose items are objects, the filter is
  over the fields, as a filter is over columns: fields by name, with `and`,
  `or` and `not`. All the conditions of one filter apply to the same item.
- For a list whose items are not objects, the filter is a condition on the
  item itself: an operator object (`{ "startsWith": "v" }`), or a value as
  shorthand for `eq`. A list whose items are lists takes `any` or `all`
  again.
- `any` is true when at least one item matches, `all` when every item
  does: an empty list fails `any` and passes `all`. A null list or object
  matches neither (9.3), nor `match`. An item that is a null object matches
  no filter of its fields.

### 9.3. Null Semantics

As in SQL, every operator except `isNull` is false when the cell is null. In
particular, `ne` does not match nulls; to include them, combine it with
`isNull`. `{ "col": null }` means `isNull: true` for every type, and so does
`{ "field": null }` in a filter of a list's or object's fields.

### 9.4. Evaluation Strategy (informative)

1. **Index planning.** For an AND, intersect the candidates of every
   condition with a usable index. For an OR, take the union, but only if
   every branch has a usable index. NOT and `ne` produce no candidates.
2. **Chunk pruning.** Without candidates, skip any chunk whose statistics
   prove no row can match. For `any` and `match` (9.2), a chunk can be
   skipped when, for some condition of the inner filter, its leaf's
   statistics prove no entry meets it (9.2's conditions of one filter must
   hold for the same item, so each must hold for some entry). `all` cannot
   be pruned this way, since an empty list matches it, and nor can `not`.
   A chunk whose list or object column is null in every row matches no
   `any`, `all` or `match` on it.
3. **Exact check.** Always evaluate the full filter on each row read.

Indexes and statistics are optimisations only: results MUST equal those of a
full scan.

### 9.5. The Columns a Query Gives

A query MAY name the columns its rows are to have (`select`): each row then
has those columns, in the order named, and no others. Before any row is
given, and also where the query has no row to give, readers MUST refuse:

- a name that is not a column the key reads; and
- a list that names a column twice. A row holds a column once, so such a
  list has no one answer: rows by name would hold the column once, rows by
  position twice, and an export a column twice, which for CSV is a header
  that 10.2 makes an error when it is read.

The rule is for the columns a caller asks for, whatever gives the rows:
rows, columns as arrays, an Arrow stream, or an export to JSON, CSV or XML;
and it is the same where masked columns are given as one column each
(7.6.8), whose names are then the names to give. What a reader reads for
itself is not a `select`: the columns of a link's side (6.6) and the key
columns of an upsert (11.1) MAY name a column twice, and a column that two
masked columns show is read once for both.

### 9.6. The Rows a Query Gives

A query MAY bound the rows it gives, with an `offset` (rows that are passed
over first) and a `limit` (the most rows that are given after those). Rows
are passed over and counted in the order the query gives them: the last
first, where it asks for that. Each is a whole number that is not negative.
A `limit` of 0 gives no row, and so does an `offset` at or past the number
of rows there are to give. An `offset` that is not given passes over no row,
and a `limit` that is not given bounds nothing.

Before any row is given, and also where the query has no row to give,
readers MUST refuse an `offset` or a `limit` that is negative, and one
that is not a whole number where the reader's language lets such a value be
given (a fraction, text, a value that is not a number). A reader MUST NOT
read a negative `limit` as no rows or as no limit, nor a negative `offset`
as none: a caller whose sum went wrong (a page before the first, say) would
be given other rows than it asked for, or none, with no error.

The rule is for the bounds a caller asks for, whatever gives the rows:
rows, columns as arrays, an Arrow stream, an estimate of what a read would
cost, or an export to JSON, CSV or XML. How "not given" is said is each
library's own (an option left out, a null), and a library MAY have a value
that says "no limit" in so many words. A reader MAY refuse a number that
is larger than it can count with (2^53 − 1 in JavaScript).

## 10. Conversion to JSON, CSV and XML

### 10.1. JSON

A table corresponds to a JSON array of objects, one per row, with members in
column order.

| Type       | JSON representation                                 |
|------------|-----------------------------------------------------|
| `int`      | number (exact digits, even beyond 2^53)             |
| `decimal`  | number, with the value's canonical text (5.1)       |
| `float`    | number; NaN and ±Infinity become `null`             |
| `datetime` | string `YYYY-MM-DDTHH:mm:ss.sssZ`                   |
| `binary`   | base64 string                                       |
| `json`     | the nested value                                    |
| `list`     | array of its items                                  |
| `object`   | object with every field, in position order          |

The items and fields of lists and objects use the forms of their types, and
a null item or field is `null`.

Null cells are written as `null`, or omitted when the caller asks. When
importing JSON without a schema: a number is an `int` when its value is an
integer that a signed 64-bit integer holds, whatever its spelling (`10`, `10.0`
and `1e1` are the integer 10); a number whose value is an integer that a signed
64-bit integer does not hold is an error, not a rounded `float` (as for CSV,
10.2); every other number becomes `float` (`int` mixed with `float` becomes
`float`). Strings become `string` (datetime detection is optional); booleans
become `bool`; objects and arrays become `json`; any other mix becomes `json`.
A column is nullable if any row omits it or holds null.

**Nesting depth.** A reader MUST refuse JSON nested more than 1000 levels deep
(an array or object within an array or object counts one level), a format
error. This bounds the work of parsing untrusted input. It applies to imported
JSON and to the file's own JSON texts (4); it is separate from the 64-level
limit on `nested-columns` values (5.1).

**The bytes are UTF-8 text, and bytes that are not are an error,** as in
10.2. JSON text is UTF-8 ([RFC8259], section 8.1). A reader that is given
the bytes of JSON (a file, say: an array of objects, or an object on each
line) MUST refuse them when they are not UTF-8 [RFC3629], wherever they
stand: in a string, in the name of a member, and between two values too.
It MUST NOT read such bytes as U+FFFD, nor as any other character: a file
saved in another encoding would be imported as other text than it holds,
with no error. This is asked of the bytes as they stand, before anything of
JSON is taken out of them: a quote or an escape between two bytes does not
make one character of them. A file in UTF-16 or UTF-32 is an error, with
its byte order mark as without: no encoding is found by a mark. A byte
order mark of UTF-8 before everything else is passed over. Bytes that have
another fault as well (an object that is not ended, say) are an error for
either; which of the two a reader names is not fixed here.

**Surrogate escapes.** Within a JSON string, a `\u` escape for a surrogate
code point (U+D800–U+DFFF) is valid only as a high surrogate (U+D800–U+DBFF)
immediately followed by the escape of a low surrogate (U+DC00–U+DFFF), together
one character. A reader MUST refuse an unpaired surrogate — a high surrogate not
so followed, or a low surrogate not so preceded — as a format error. It MUST
NOT keep it as an unpaired code unit nor read it as U+FFFD or any other
character, for the reason raw non-UTF-8 bytes are refused above: a lone
surrogate denotes no character, and silently keeping or replacing it would store
other text than the input holds.

### 10.2. CSV

Follows [RFC4180]; the first record is the header. An **unquoted empty field
is null**; a **quoted empty field (`""`) is an empty string**. Values use the
text forms from 10.1 (JSON text for `json` columns). On import, a column
becomes `int`, `float` or `bool` only if every non-null value matches;
otherwise it is `string`. Type inference can be turned off, for example to
keep leading zeros.

Reading, in full:

- Fields are parted by the delimiter: a comma, unless the caller asks for
  another. **A delimiter is one character** (one Unicode scalar value), and
  **not a quote (U+0022), CR or LF**, which mean something else in CSV. A
  reader MUST refuse any other delimiter (no character, more than one, a
  character with a mark that joins it, half a surrogate pair, a quote, CR,
  LF) before it reads anything, and so before it makes or changes a file.
  It MUST NOT read with a part of what it was given, nor with none. A
  library whose type for a character holds one UTF-16 code unit cannot be
  given a delimiter above U+FFFF, and need not take one.
- A record ends with CRLF, LF or CR; the last record need not end with one.
  A UTF-8 byte order mark before the header is passed over.
- **The bytes are UTF-8 text, and bytes that are not are an error.** A
  reader that is given the bytes of CSV (a file, say) MUST refuse them when
  they are not UTF-8 [RFC3629]: a byte that UTF-8 has not (`FF`), a byte of
  another encoding (`E9`, an `é` of Latin-1), a character cut short, a
  longer form of a character than its shortest (`C0 AF`, and `C0 80` for
  U+0000), half a surrogate pair, a pair written as two characters of three
  bytes, and a number past U+10FFFF. It MUST NOT read such bytes as U+FFFD,
  nor as any other character: a file saved in another encoding would be
  imported as other text than it holds, with no error. This is asked of
  the bytes as they stand, before anything of CSV is taken out of them: a
  quote, a delimiter or a line end between two bytes does not make one
  character of them (`C3 22 A9` is not an `é` with a quote in it). U+FFFD
  that stands in the text as itself (`EF BF BD`) is a character like any
  other. A reader need not work out which other encoding the bytes are in,
  and MUST NOT read them in another encoding for how they begin: bytes that
  begin with the byte order mark of UTF-16 (`FF FE`, `FE FF`) or of UTF-32
  (`FF FE 00 00`, `00 00 FE FF`) are not UTF-8, and are an error.
  Bytes that have another fault as well (a quoted field that is not ended,
  say) are an error for either; which of the two a reader names is not
  fixed here.
- A quote opens a quoted field only as the first character of the field;
  anywhere else it is a character like any other. Inside a quoted field two
  quotes are one quote. Text that ends inside a quoted field is an error.
- A header field that is null names its column `column<N>`, N being its
  place counted from 1.
- A header that has the same name twice is an error, whether the columns
  are worked out or given: a table has one column of a name, and a column
  one value in a row. Names are compared exactly, as text: `id` and `ID`
  are two names.
- A record may have fewer fields than the header: the columns left over are
  null. A line with nothing on it is therefore a record of nulls. A record
  with more fields than the header is an error.
- With inference, an `int` is `-?[0-9]+`, a `float` is
  `-?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][-+]?[0-9]+)?`, and a `bool` is
  `true` or `false` in any case. Integers among other numbers make the
  column `float`; any other mix, and a column with no value at all, is
  `string`. A column is nullable when a record has no value in it. The
  digits are `0` to `9` and the letters those of `true` and `false` in
  ASCII: a digit or a letter of another script makes no number and no
  `bool`.
- CSV with no header record is an error: text of no bytes, and text that is
  a byte order mark and nothing else, have none.
- When the caller gives the columns (those of a table that is there, say),
  no type is inferred. Each header field names one of the columns, in any
  order, and a header name that is none of them is an error. When more than
  one thing is wrong with a header, the first from the left is the one
  reported. A column the header leaves out is null in every row.
- A field that is not null is read as its column's type, from the forms
  below and from no others, whether the type was inferred or given. **Text
  that is not of its column's type is an error**, which names the record's
  line (the header is line 1) and the column. A reader MUST NOT make it
  into another value (a zero, a NaN, `false`, another day) nor into null,
  and MUST NOT pass over any of it: white space before or after a value is
  part of no form but JSON's.
  - `string`: the text.
  - `int`: `-?[0-9]+`, a number that a signed 64-bit integer holds. A
    whole number that it does not hold is an error with inference too: it
    is not rounded to a `float`. (In a column that is a `float` by its
    other values, it is read as one.)
  - `float`: an `int` or a `float` as inference knows them, above, or
    `NaN`, `Infinity` or `-Infinity`, spelt so. The value is the nearest
    that a float has: a number too large for one is an infinity, and one
    too small is zero.
  - `bool`: `true` or `false` in any case.
  - `decimal`: `-?[0-9]+(\.[0-9]+)?`, within the limits of 5.1.
  - `datetime`: a date, which is midnight UTC: `YYYY-MM-DD`, or `YYYY-MM`
    or `YYYY` for the first day of the month or the year. After it there
    may be `T` and a time: `HH:MM`, `HH:MM:SS`, or `HH:MM:SS` with a point
    and one to nine digits, of which those after the third are dropped; and
    then, always, `Z` or an offset, `+HH:MM` or `-HH:MM`. The month is 01
    to 12 and the day one that the month has in that year; the hour is 00
    to 23, the minute and the second 00 to 59, and an offset at most 23:59.
    A time with no `Z` and no offset is an error: what it means would
    depend on the reader's time zone. The year has four digits (0001 to 9999);
    the format does not hold a datetime outside that range (5.1).
  - `binary`: Base64 [RFC4648], in the alphabet of its section 4 or of its
    section 5, with its padding or with none. Padding that is not the
    text's own, a character of neither alphabet (white space is one) and a
    last character with bits that no encoder leaves set are errors. Text of
    no characters is a value of no bytes.
  - `json`: one JSON text [RFC8259], with the white space JSON allows
    around it. The text `null` is a null (5.1).
  - `list` and `object` columns are not read from CSV: a value in one is
    an error.
- Text may be given whole or a piece at a time, cut at any byte (inside a
  character, a quoted field or a CRLF): it reads the same. Text given in
  pieces has ended only when its giver says so, as CSV has no mark for its
  end; until then its last record is not taken for whole.

Writing: fields are parted by the delimiter, which is what it is for
reading (one character, not a quote, CR or LF; a comma unless the caller
asks for another). A field is quoted when it is empty, when it holds a
quote, CR, LF or the delimiter, and when it begins or ends with white space
(so that a program that trims fields reads it whole). Records end with CRLF
unless the caller asks for another line end: LF or CR, and no other. A
writer MUST refuse another delimiter and another line end before it writes
anything, and so before a file at the path of an export is made or changed,
and also where there is no row to write: text written with one does not
read back as the rows it was written from. The rows that are written are
those of 9.6.

The text of a value, so that the same rows are the same text from every
writer:

- A `float` has the fewest digits that read back as the same value. It is
  written plain from 0.000001 up to, and not including, 1e21 (`0.000001`,
  `100`, `123456789012345680000`), and otherwise as its first digit, a
  point and the digits after it when there are any, `e`, the sign of the
  exponent and the exponent (`1e+21`, `1.5e-7`). Zero has no sign. This is
  how [ECMA262] writes a number (Number::toString). A float that is not
  finite is written `NaN`, `Infinity` or `-Infinity`.
- The JSON text of a `json`, `list` or `object` value has no white space.
  A string in it has the escapes JSON requires and no others: `\"`, `\\`,
  and for the characters below U+0020 `\b`, `\t`, `\n`, `\f`, `\r` or
  `\u00` and two lower-case hexadecimal digits. Every other character is
  written as it is. A float that is an item of a list or a field of an
  object is written as a float is above, and `null` when it is not finite
  (10.1).
- A number inside the value of a `json` column is the one case left open:
  a writer may keep the text the number was stored with, or write it again
  from its value.

Vectors for all of this are in `spec/conformance/csv.json`.

### 10.3. XML

```xml
<?xml version="1.0" encoding="UTF-8"?>
<jazmin>
  <row><id>1</id><name>Ann</name></row>
  <row><id>2</id><field name="first name">Bob</field></row>
</jazmin>
```

Null cells are omitted. A column whose name is not a valid XML name, or that
starts with `xml`, is written as `<field name="...">`. Values with characters
forbidden by XML 1.0 cannot be exported: writers MUST report an error rather
than corrupt the output.

**The root element and the rows are named `jazmin` and `row`, or as the
caller asks.** A writer that takes these names from its caller writes each
as it stands, so it MUST refuse one that is not a name of the kind a reader
reads (below): a letter of A-Z or a-z or `_`, then letters, digits, `_`,
`.` and `-`. It MUST refuse it before it writes anything, and MUST NOT
write it changed or escaped. Text that is no such name would make a
document that is not XML, or one with other elements than the caller
asked for. The same holds for the root element of an export shape (10.4).

**Line ends, so that every character of a value comes back.** An XML
reader gives a carriage return that stands in a document as a line feed, and
CR LF as one line feed ([XML 1.0] section 2.11); in the value of an
attribute it gives a tab and a line end as spaces (section 3.3.3). A
character written as a character reference is given as it is. So:

- a writer MUST write a carriage return in a value as a character reference
  (`&#xD;` or `&#13;`). A line feed and a tab in the text of an element
  are written as they are;
- in the value of a `name` attribute a writer MUST also write a tab and a
  line feed as character references (`&#x9;`, `&#xA;`);
- a writer MUST NOT change a line end in a value to the line end of the
  computer it runs on. The line ends between the elements are the writer's
  to choose.

The same holds for the XML of an export shape (10.4).

Import reads a document of this shape:

- The root element holds one element for each row, and a row one element
  for each of its cells that is not null. The root and the rows may have any
  name. A `field` element with a `name` attribute is the column of that
  name; any other element is the column of its own name. Other attributes
  are not looked at. Names are compared exactly.
- The columns are those the rows name, in the order they first appear. **A
  null is an element left out:** a column is nullable when a row has no
  element for it. An empty element (`<n/>`, `<n></n>`) is the text of no
  characters, which could not be written otherwise.
- **A row has at most one element for a column.** A row with two (two
  elements of one name, or an element and a `field` with its name) is an
  error, which names the row (the first is row 1). A reader MUST NOT keep
  one of them and drop the other.
- An element's text is its character data and its CDATA sections, joined;
  comments and processing instructions in it are passed over. White space
  is part of the text. An element inside it is an error.
- **Line ends are read as XML reads them.** In an element's text and in a
  CDATA section, CR LF as written and a CR alone are a line feed. In the
  value of a `name` attribute a tab, a line feed and a carriage return as
  written are each a space, and CR LF is one space. A character written as a
  character reference is kept as it is: `&#xD;` is a carriage return.
- Between the rows, and between the elements of a row, there may be white
  space, comments and processing instructions. Other text there, and a
  CDATA section there, is an error: a reader MUST NOT pass over it, and
  MUST NOT end its reading at it. What follows the root element is read
  too: a second root element, or text there, is an error.
- Types are inferred as for CSV (10.2), from the elements' text. An empty
  element is the empty text, so its column is `string`. With the columns
  given, each element MUST name one of them, and a column that no row names
  is null in every row.
- A text is read as its column's type from the forms of 10.2 and from no
  others, whether the type was inferred or given. **Text that is not of its
  column's type is an error**, which names the row and the column; it is
  never made into another value, nor into null. So an empty element is an
  error in a column of any type but `string` (the empty text) and `binary`
  (no bytes): it is not 0, and not a null. `list` and `object` columns are
  not read from XML: a value in one is an error.
- A byte order mark before everything else is passed over.
- **The bytes are UTF-8 text, and bytes that are not are an error,** as in
  10.2, wherever they stand: in a comment and in a processing instruction
  too, which are otherwise passed over. A reader MUST NOT read such bytes as
  U+FFFD, nor as any other character. The encoding that an XML declaration
  names is not used: a document that says `encoding="ISO-8859-1"` is read
  as UTF-8, and is an error when its bytes are not UTF-8. A document in
  UTF-16 or UTF-32 is an error, with its byte order mark as without, and
  whatever its declaration says.
- **The text is XML 1.0, and text that is not is an error.** A reader MUST
  refuse a document that is not well-formed (XML 1.0, section 2.1). It MUST
  NOT read it as other text than it says, nor pass over the fault. So each
  of these is an error: an `&` that does not begin a reference, and a
  reference that does not end with `;`; a reference to an entity other
  than `amp`, `lt`, `gt`, `quot` and `apos` (a document without a
  DTD has no others); a character reference to a character XML 1.0 has not
  (`&#0;`, a control character other than tab, line feed and carriage
  return, half a surrogate pair, U+FFFE, U+FFFF, a number past U+10FFFF),
  and such a character as it stands; `]]>` in text; `--` in a comment; a
  processing instruction with no name; an attribute twice in one tag, `<`
  in an attribute's value, and white space in a tag that is not a space, a
  tab, a line feed or a carriage return; an end tag that does not name the
  element it ends; an XML declaration that is not the first thing in the
  document, or that does not say version `1.0` and then, if it has them,
  an encoding by a name and `standalone` as `yes` or `no`; a document
  with no root element. This holds for every attribute, also one that is
  not looked at, and inside comments and processing instructions.
- **A name that is read has the letters `A` to `Z` and `a` to `z`,
  the digits, `_`, `.` and `-`, and no colon.** It begins with a letter
  or `_`: `[A-Za-z_][A-Za-z0-9_.-]*`. This holds for the name of every
  element, every attribute and every processing instruction. **A document
  with any other name is an error.** So a reader MUST NOT read an element
  with a namespace prefix (`<p:a>`) as the column of its whole name, nor
  as the column of the part after the colon; and it MUST NOT read a name
  with a character outside ASCII (`<naïve>`). A column of such a name is
  a `field` with a `name`, which is how a writer writes it. (What a
  prefix says is in its namespace, which this shape has no place for; and
  the editions of [XML 1.0] do not give a name the same characters outside
  ASCII, so two readers would not agree on such a document.) Three things
  with a colon or of XML's own are passed over, as an attribute that is not
  looked at is:
  - a namespace declaration: the attribute `xmlns`, and `xmlns:` with a
    name that is read after it. The default namespace gives no element a
    prefix, so an element in it is the column of its name;
  - an attribute of XML's own: `xml:` with a name that is read after it
    (`xml:lang`, `xml:space`, `xml:id`). `xml:space` changes no text
    that is read;
  - an element, an attribute or a processing instruction whose name begins
    with `xml` and has no colon.

  Of these a reader MUST hold what XML says, so that a reader which knows
  namespaces and one which does not refuse the same documents
  ([XML-NAMES] sections 2.2 and 3; [XML 1.0] section 2.10): a declaration
  `xmlns:p` has a value of at least one character; the prefix `xmlns` is
  not declared; the prefix `xml` is declared only as
  `http://www.w3.org/XML/1998/namespace`, and neither another prefix nor
  the default namespace as that name; nothing is declared as
  `http://www.w3.org/2000/xmlns/`; and the value of `xml:space`,
  without the white space before and after it, is `default` or
  `preserve`. The value is the one an XML reader gives, with its
  references read. An attribute with any other prefix is an error
  (`xsi:nil="true"` says that its element is a null, which here is an
  element left out: read as it stands, the element would be the empty text).
- **A document type declaration (`<!DOCTYPE`) is an error,** wherever it
  stands and whatever it holds. Importers MUST NOT process a DTD, and MUST
  NOT pass one over: a DTD declares entities, and gives elements attributes
  that they do not write (a `name` for a `field`), so a document with one
  can say other text than a reader without it reads.

### 10.4. Export Shapes

An **export shape** is a JSON template that turns a table's rows into nested
JSON or XML: one entry per client with its transactions and totals, a
chart's labels and values, rows of another table linked to each row. Files
MAY carry shapes under names (6.8). The language is defined here so that
every implementation gives the same output for the same shape and rows.

**Contexts.** A template is evaluated in a context: a **set of rows** (the
table's rows, narrowed by the export's filter; a group; the rows a list's
filter selects; linked rows taken as one set) or **one row** (an item of a
list without `$groupBy`). The shape itself is evaluated in the set of the
table's rows.

| Node | Value | Context |
|---|---|---|
| a string | the named column's value; in a set, the first row's (null for an empty set) | both |
| a number, `true`, `false`, `null` | that literal | both |
| `{ "$value": v }` | `v`, any JSON value, as given | both |
| `{ "$meta": "k" }` | the file's metadata member `k`, or null | both |
| an object without `$` members | an object of its members, evaluated in the same context, in order | both |
| `{ "$count": true }` | the number of rows | set |
| `{ "$sum": "c" }` | the sum of `c`'s non-null values (`int`, `float`, `decimal`), or null if none | set |
| `{ "$min": "c" }`, `{ "$max": "c" }` | the smallest / largest non-null value of an ordered column (5.2), or null if none | set |
| `{ "$rows": t, … }` | a list (below) | set |
| `{ "$from": "table", "$on": {…}, "$rows" or "$one": t, … }` | rows of another table (below) | both |

- **Mistakes are reported before any row is read,** naming the place:
  members by name, list items as `[]`, so `clients[].name`, or `shape` for
  the template itself. A column that doesn't exist, or that the key can't
  see, is "unknown or hidden". Arrays are not templates; `$` members can't
  be mixed with other members; an unknown `$` member, an aggregate or a
  list without `$groupBy` in one-row context, and an aggregate on a column
  of another type are mistakes.
- **Sums:** `int` exactly, as an integer of any size; `decimal` exactly,
  with the largest scale of its values; `float` as IEEE-754 double
  additions in row order, NaN values skipped. `$min` and `$max` compare as
  key forms do (5.2): decimals by value, nulls and NaN skipped.

**Lists.** `{ "$rows": t, "$filter"?, "$groupBy"?, "$sort"?, "$limit"?,
"$xmlItem"? }` evaluates in a set and gives an array:

- `$filter` (9) narrows the set; the filters of enclosing lists and groups
  apply too.
- Without `$groupBy`: one item per row, in file order, each evaluated in
  that row's context.
- With `$groupBy` (a column name, or an array of names, of ordered types):
  one item per distinct key, in the order keys first appear, each evaluated
  in the set of its rows. Key parts are equal as in filters (decimals by
  value); null is a key of its own. So is a float NaN: the rows whose
  value is NaN are one group. −0 and 0 are the same key.
- `$sort`: an array of column names of ordered types, each optionally
  preceded by `-` for descending. Items are ordered by those values (a
  group's first values), nulls first (5.3); items that compare equal keep
  their order. Without `$sort`, the order above is kept.
- `$limit`: a non-negative integer, at most that many items, after sorting.
  It is a JSON number whose value is a whole number, however it is written
  (`5`, `5.0` and `0.5e1` are the same limit); a limit larger than a reader
  can count is no limit. No other value is a limit, `null` included.
- `$xmlItem`: the XML name of each item (default `item`).

`$filter` or `$xmlItem` given as `null` is as if it were not given.

**Links.** In a file of several tables (6.2), `$from` names a table whose
rows the node takes, and `$on` pairs that table's columns with the columns
of the row (or set) the node is written for: `{ "customer_id": "id" }`. All
pairs must be equal; paired columns have the same ordered type; a null or
NaN on either side links no row. Inside the node, column names are the
linked table's, and `$filter` narrows the linked rows.

- With `$rows` (and the list options above), the node is a list of the
  linked rows. Unlike other lists, it is allowed in one-row context: it is
  how a row's details nest.
- With `$one` (and `$filter`), the linked rows are one set, in which its
  template is evaluated; it is null when no row is linked.
- The linked table is read with the same key, so its partitions and column
  groups apply (7.6); a hidden column is a mistake, as elsewhere.

**Output.**

- **JSON:** values as in 10.1, the members of objects in template order.
  Two exports of the same shape and rows MUST be equal as JSON values;
  whitespace is not significant (the reference writers write none, or
  indent by two spaces).
- **XML:** after the XML declaration, a root element (named by the caller,
  default `export`) holds the shape's value. An object's members are child
  elements, a list is an element whose items are child elements named by
  `$xmlItem`, and other values are text, in the forms of 10.1 and 10.3
  (`$value` and `$meta` values that are not strings are written as JSON
  text). Null values, non-finite floats and a `$one` that links no row are
  omitted. Names that are not valid XML names, or that start with `xml`,
  are written as `<field name="…">`. Values with characters XML 1.0 can't
  hold are an error, as in 10.3. Two exports of the same shape and rows
  MUST have the same elements, attributes and text; whitespace between
  elements, the form of an empty element (`<a></a>` or `<a/>`) and the
  way a character is escaped are not significant.

Informative: the reference implementations also give a JSON Schema (draft
2020-12) of a shape's JSON output, read each list as a query (only the
columns it uses, with indexes and statistics), and hold rows in memory only
where groups or sorts need them.

## 11. Reader and Writer Requirements

Writers:

- MUST validate every value against its column type and `required`, and MUST
  reject rows that name unknown columns.
- MUST write the trailer only after every other section, so an interrupted
  write never yields a file that readers accept.
- SHOULD flush a new file to stable storage before reporting it written, so
  that a file its caller was told is there is whole after a power failure.
  Appends have their own, stricter rule (11.2).
- SHOULD write a new file whose path has a file already beside that file,
  in the same directory, and move it into its place in one step when it is
  whole, as an update does (11.1). A write that is refused or that fails part
  way then leaves the file that was there as it was, and a reader sees that
  file or the new one, never a mix. A file that may not be written to SHOULD
  NOT be replaced.
- SHOULD keep, for a file that takes the place of another (a new file
  written over one, an update, 11.1), what protects the file that was
  there: its permissions, its owner and its group, and its access list on
  a system that has them. A new file belongs to who made it, and has the
  access list its directory gives: put in the place as it is, it can shut
  out the file's owner, or let in people the file did not. A writer
  SHOULD give these to the open file it wrote, and SHOULD take them from
  the open file the new version was made from, not by the name of either:
  a name in a directory leads to whatever is under it at that moment, and
  others may be able to write in the directory. For the same reason it
  SHOULD make the new file as one that must not exist yet, SHOULD NOT
  open it a second time by its name, and SHOULD NOT move into the place a
  file that is no longer the one it wrote. While it is written the new
  file SHOULD NOT be open to anyone but its writer. Where a writer cannot
  give a new file what protects the old one (the system does not let this
  user, or the platform has no call for it), it SHOULD write the new
  version's bytes into the file that is there, once the new version is
  whole beside it, and it SHOULD NOT put in the place a file that people
  can read who could not read the file that was there. It SHOULD write
  them only into the file the new version was made from, and SHOULD
  refuse where another file is at the path by then. While it writes
  them the new file beside SHOULD still be open to no one but its
  writer: what it was given for the place may open it to others. A
  writer SHOULD NOT follow a symbolic link at the path to write into a
  file unless the link is the writer's own: a link that another user
  made leads where that user chose. What a writer learns
  of a file's access list it SHOULD learn at each replace: the time of a
  file's last change moves in steps on common systems (a millisecond and
  more), so it does not tell that a list is as it was. That write is not
  one step: until it is done the file is part old and part new, a reader
  that has it open is given a format error by the checks of 4.3, and a
  writer that is stopped leaves the whole new version beside the file.
- SHOULD bound memory to one chunk of rows plus the index build state. The
  reference defaults are 4,096 rows or 1 MiB of raw data per chunk.

Readers:

- MUST read only the trailer, the header and, for access-controlled files,
  the key slots, signature, partition table and the key's own directories
  when opening, and everything else on demand.
- MUST verify integrity as described in 4.3 and 7.6.5.
- MUST treat every length, offset and count as untrusted. Values outside the
  file or inconsistent with each other MUST produce a format error, never a
  crash or an over-read, and memory MUST be bounded by `raw_length`.
- MUST treat a section that is marked as encrypted, in a file whose flags
  say it has no key, as a format error wherever the section is read. All
  the sections of such a file are stored as they are, so the mark is
  damage: a reader MUST NOT report a missing key for it.

### 11.1. Updating Files

Files are never modified in place, except by appending (11.2) and where a
new file cannot be given what protects the original (11). An update
reads the current version, applies the changes (inserts, upserts by key
columns, deletes by filter, metadata, grants and revocations), writes a
complete new version to a temporary file in the same directory, and
atomically renames it over the original. Readers see the old file or the new
one, never a mix. The new version keeps the original's permissions, owner,
group and access list (11).

- A table declaring `sorted_by` MUST keep that order.
- Indexes and metadata carry over unless explicitly changed.
- Updating an access-controlled file requires the owner key, and re-issues
  the remaining grants with fresh secrets (7.6.7). A grant that is re-issued
  keeps its partitions, column groups, file groups, label, expiry, mode and
  share (7.7), so unlock tokens already given out open the new version, and
  its limit (7.9.1). Expired grants are left out. A limit that was lost or
  cannot be read MUST NOT become no limit. This holds whatever else the
  update changes: where a change gives a grant other column groups (masks,
  7.6.8; a group that no table has any more), the rest of the grant is kept
  as it was. (A writer that makes a grant again from a list of the members
  it knows to carry loses, without a sign, a member left off the list. The
  reference writers copy the whole grant and change what the update asks.)
- A grant given for a key that has one replaces it, except that the key
  keeps its limit (7.9.1) unless a limit, or none, is given.
- `set` MUST NOT change a partition column: the rows would leave the
  partitions that keys were granted.
- Embedded files, package settings and saved shapes (6.8) carry over unless
  explicitly changed. In an access-controlled file a file stays in the file
  groups that had it. Each group's directory SHOULD keep its own `actions`
  for the file, and a `page` MUST NOT be given to a group whose directory
  did not have it. A writer MUST NOT store a file whose bytes do not match
  its `sha256` under a new one.
- Locks (6.8.1) and masked columns (7.6.8) carry over unless explicitly
  changed. Each lock keeps its id, kind, salt, `L`, `S` and `keyService`, so
  the passwords and unlock tokens given out open the new version. A writer
  MUST NOT write the file again without a lock or a mask it cannot read, or
  that does not fit the file: it refuses. In a column masked in some rows
  only, the value of a row added or changed SHOULD be put in the masked or
  the unmasked column by `rows` anew, also when the change is to another
  column that `rows` names. `rows` is matched against the row with the
  value of each masked column in that column, also when it was unmasked.
  A value set in the masked column, null too, replaces the row's value in
  either column.

### 11.2. Appending to Files

An append adds changes after the current trailer without modifying any
existing byte except the preamble flags. Its cost is proportional to the
change. Readers that opened the file earlier keep reading the version they
opened.

**What an append writes**, after the previous trailer:

1. the new chunk parts;
2. for each partition that received rows, a new directory segment
   (`<t>/dir/<p>/<k>`, 4.4) with its statistics blocks;
3. for each index, a segment covering the new rows (8.3);
4. the complete sorted list of deleted row ids (`<t>/deletes/<n>`, encoding
   byte then postings), when rows were deleted;
5. a delta section (`delta/<d>`, a `Delta` message) listing the new segments
   and new partitions, when the table's partitions are in a partition table,
   when the file already has deltas, or when listing them in the header would
   exceed the writer's limit; otherwise the new segments are listed in the
   header;
6. in access-controlled files: when the file has a chunk map, a section of
   the chunks appended since its last full write (7.6.5); a new owner
   catalog; and new key-slot pages, key-slot list and owner directory only
   when grants, partitions or file groups changed;
7. when stored files changed, the new contents' blocks and new file
   directories (6.8);
8. a new header with `append_count` = *s*, `modified`, the updated counts,
   indexes, deletes and the deltas; `previous` set to the offset at which the
   current trailer begins (the file's length before this append, minus 44), and
   `note` set to the note the caller gave for this version, if any (11.3); the
   signature (access-controlled files); and a new trailer.

The previous header and trailer become unused bytes, which a compaction
removes. A writer MAY omit `previous`; a reader then enumerates the older
versions by the backward scan (11.3), so omitting it never makes a version
unreadable. A full write (11.1) and a compaction write no `previous` (there is
no earlier version in the file).

An append MAY give objects of nested columns new fields at their end (5.4):
the new header (or, for a restricted column group, a new definitions
section) holds the grown definitions, and the chunks written before have no
streams for those fields. No other change to the columns is allowed.

**Deleted rows.** Readers MUST NOT return rows in the table's deletes, and
row counts exclude them. Upserts are a deletion plus an appended row.

**Row ids and order.** Appended rows continue the table's row ids and chunk
ordinals. In a table declaring `sorted_by`, appended rows MUST sort at or
after the last existing row; inserting elsewhere needs a full rewrite.

**Flag.** The writer sets the APPENDED flag before writing anything else.

**Access-controlled files.** Only the owner key may append. `H` and `O` are
reused, because existing sections must stay readable. New grants are allowed,
and so is widening an existing one. **Revoking a key requires a full
rewrite** (7.6.7), and so does narrowing a grant: fewer partitions, column
groups or file groups, a new or earlier expiry, offline to online, or
another share for an online grant (7.7). A key
keeps the secrets it already received, so after such an append it could
still read the new data. Writers MUST refuse to narrow a grant in an append.
An online key's old unlock token still opens the version before, whose
secrets read the new data as well, so another share would not cancel it: an
online grant given again in an append MUST keep its share. A token is
cancelled by a full rewrite, with fresh secrets and a new share.
A grant's limit on what its key sends back (7.9.1) is not a narrowing in this
sense.
Appends MUST drop expired grants from the key slots. When a grant is added,
widened or dropped, the rows go into a partition the file did not have, or a
stored file or saved shape is the first of its file group (6.8), the writer
writes the owner directory and every key slot again, with the new partition's
or file group's secret in the slots of the keys that are granted it;
otherwise the trailer MAY name the key-slot list of the version before.

**Durability and recovery.** Writers MUST flush the new sections to stable
storage before writing the new trailer, and flush again afterwards. If an
append is interrupted, the file ends with bytes that are not a valid trailer.
A reader of a file with the APPENDED flag then scans backwards for the most
recent valid trailer (4.2) and uses that version. The next append MUST
truncate the file to the end of that trailer first. A writer that abandons
an append MUST restore the previous length and flags.

**One writer at a time.** A file at a path has one writer at a time, kept
by a lock file beside it, named `<path>.lock`. Software that appends to a
file at a path, or puts a new version in its place (11.1; compaction; applying
a change file, 7.9), MUST:

- create the lock file before it reads anything of the file that its changes
  depend on, in a way that fails if the lock file is there already;
- stop, changing nothing, if the lock file is there already. It MUST NOT
  remove a lock file it did not create: after a writer that was stopped
  half-way, a person removes it;
- remove the lock file once the new version is in place, or once it has given
  up.

The lock file's content has no meaning. Without the lock, what one writer
adds while another works is lost, and nothing reports it. Readers do not use
the lock, and are never blocked. Writing a new file to a path, and reading
without writing (a dry run), need no lock.

**Compaction** is a full rewrite with no changes. It drops deleted rows and
unused bytes, merges segments, and re-locks access-controlled files with
fresh secrets. The result has `append_count` 0 and the APPENDED flag clear.

### 11.3. Versions

Because an append leaves every earlier version's bytes in place (11.2), a file
holds all of its versions. Version 0 is the full write (11.1); version *k* is
the file after *k* appends, and the newest version's number is its header's
`append_count`. Two optional header fields (6.1) describe the chain:

- `previous`: the absolute offset of the previous version's trailer (4.2), or
  0/absent on version 0.
- `note`: an optional free-form note for that version.

**Enumerating versions.** A reader lists them newest first:

1. Begin at the trailer at the end of the file; for a file with the APPENDED
   flag whose last bytes are not a valid trailer, begin at the most recent
   valid trailer found by the backward scan (11.2). Read its header: this is
   the newest version, numbered by its `append_count`.
2. Record the version: its number, its write time (`modified` for an appended
   version, `created` for version 0), its `note` if any, and each table's row
   count.
3. If the header's `previous` is non-zero, it names the previous version's
   trailer (4.2). A reader MUST use it only when it both lies wholly before this
   version's header and names a header whose `append_count` is exactly one less
   than this version's number. A writer that copies unknown header fields across
   an append (6.1) can carry a stale `previous` forward — one pointing two or
   more versions back — so a reader MUST NOT follow `previous` without this
   check; following a stale pointer would drop a version from the list and
   attribute its note to the wrong version. When the pointer checks out, read
   that trailer and its header and repeat from step 2; otherwise reach the
   previous version by the backward scan (step 4).
4. If `previous` is absent, zero, or did not check out (step 3), and
   `append_count` is greater than 0, the reader MUST find the next older valid
   trailer by the backward scan (11.2) and continue. Files in formats
   1.0 … 1.7.x take this path for every version, so enumeration never depends on
   `previous`.

A reader MAY stop once it has the versions requested.

**Opening as of a version.** A reader MAY open the file as of version *k*: it
finds that version's trailer (by the walk or the scan above) and uses it as the
file's trailer, so it reads that version's header and only the sections that
version named. The rows, deletes, indexes, stored files and metadata are those
of version *k*; nothing appended later is visible. As of the newest version is
the same as opening normally; a *k* past the newest, or negative, is a
validation error. Opening as of a version grants no visibility the key does not
already have: in an access-controlled file a key not yet granted at version *k*
(its slot is absent from that version) gets the ordinary access error, and
revocation still applies to new versions only (13).

## 12. Features and Extensibility

- **Optional information** is added as new catalog fields (6). Readers ignore
  fields they do not know, so such additions need no version change.
- **Anything a reader must understand** to read correctly, such as a codec,
  a column encoding, a value type or unit, an index encoding or a new kind of
  section, is announced by a **reader feature**. Its name goes in the header's
  `reader_features` when, and only when, the file uses it. A reader that
  finds an unknown reader feature MUST refuse the file and SHOULD name the
  feature.
- **Anything a writer must preserve** when appending to or rewriting a file
  is announced by a **writer feature** (`writer_features`). A writer MUST
  refuse to modify a file with a writer feature it does not support.
  Reader features are also writer features.
- Feature names are lowercase ASCII letters, digits and `-`. Format 1.0
  defined none. Defined since: the reader features `index-deltas` (8.1) and
  `nested-columns` (5.4), and the writer features `file-locks` (6.8.1),
  `masked-columns` (7.6.8) and `edit-limits` (7.9.1). A file that uses none
  has empty lists.
- The magic `JZM1` changes only if the container itself changes
  incompatibly.

Reserved names (informative): `zstd` (codec 3, [RFC8878]), `bitpacked`
(bit-packed and run-length column encodings), `byte-stream-split` (float
encoding), `roaring` (Roaring bitmap postings and deletes), `bloom-filter`
(statistics extension), `datetime-us` and `datetime-ns` (time units).

## 13. Security Considerations

- **Confidentiality covers content, not shape.** In an encrypted file the
  total size, the number and sizes of sections, whether a password was used
  and the KDF iteration count stay visible; row counts can be roughly
  inferred. Writers that must hide sizes SHOULD use fixed chunk sizes.
- **Compression side channels.** Compressing before encrypting can leak
  information when an attacker can inject chosen data into the same section
  as a secret and observe ciphertext lengths (CRIME/BREACH). Applications
  that mix attacker-controlled data with secrets in one section SHOULD use
  codec 0.
- **Integrity of plaintext files.** CRC-32 detects accidental corruption, not
  malicious changes. Use encryption or an external signature when tampering
  matters.
- **Key management.** The master key, password or owner key is the only
  secret; lose it and the data is unrecoverable. Store keys in a secret
  manager, never next to the file. PBKDF2 slows guessing but cannot protect a
  weak password.
- **Resource exhaustion.** Readers MUST bound memory by `raw_length` and
  MUST NOT trust declared lengths or counts, list lengths (5.4) included.
- **Access control hides values and restricted column names, not shape.**
  Every key holder can see: the default column group's columns; the names and
  column counts of restricted groups; user metadata (do not store secrets
  there); the number of partitions (as opaque ids) and of key slots; and the
  sizes of sections. A key holder sees statistics only of partitions and
  column groups it was granted.
- **Revocation applies to new versions only.** A copy of an old version and
  a revoked key still give what that key was granted in that copy.
- **The signature proves who produced a file, not who saw it.** Anyone can
  copy data they may see into a file of their own; it will not verify as the
  owner's.
- **Compromise of an access key** exposes only what it was granted.
  Compromise of the owner key exposes everything and allows forging files, so
  protect it like a signing key. A key service that issues unlock tokens
  (7.7) needs only the grants' shares, not the owner key.
- **More that every key holder can see:** the ids of deleted rows in every
  partition (they are locked with `H`), and the package settings, including
  the entry path and title (6.8). Slot ids do not depend on the file, so
  someone holding several files can tell which share a key holder.
- **An appended file can be rolled back.** Cutting a file at the trailer of
  an earlier version gives that version, which the owner did sign, so readers
  accept it. Applications that need the latest version should record
  `append_count` or the file length elsewhere.
- **Shared access keys.** The owner fingerprint is 64 bits. Holders of the
  same access key rely on it to reject files not signed by the owner, so a
  forged file costs a second preimage of about 2^64 work.

## 14. Media Type Registration

- Type name: `application`
- Subtype name: `vnd.jazmin`
- Required parameters: none
- Encoding considerations: binary
- File extension: `.jzm`
- Magic number: `4A 5A 4D 31` ("JZM1") at offset 0 and in the last 4 bytes
- Security considerations: Section 13

## 15. References

- [RFC2119] Key words for use in RFCs to Indicate Requirement Levels.
- [RFC8174] Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words.
- [RFC8259] The JavaScript Object Notation (JSON) Data Interchange Format.
- [RFC4180] Common Format and MIME Type for CSV Files.
- [RFC3629] UTF-8, a transformation format of ISO 10646.
- [RFC4648] The Base16, Base32, and Base64 Data Encodings.
- [ECMA262] ECMAScript Language Specification, ECMA-262.
- [RFC1951] DEFLATE Compressed Data Format Specification.
- [RFC7932] Brotli Compressed Data Format.
- [RFC8878] Zstandard Compression and the application/zstd Media Type.
- [RFC5869] HMAC-based Extract-and-Expand Key Derivation Function (HKDF).
- [RFC8018] PKCS #5: Password-Based Cryptography Specification Version 2.1.
- [NIST SP 800-38D] Recommendation for Block Cipher Modes of Operation: GCM.
- [FIPS 186-5] Digital Signature Standard (DSS).
- [PROTOBUF] Protocol Buffers: Encoding (protobuf.dev/programming-guides/encoding).
- [XML 1.0] Extensible Markup Language (XML) 1.0 (Fifth Edition), W3C.
- [XML-NAMES] Namespaces in XML 1.0 (Third Edition), W3C.
- [RFC5280] Internet X.509 Public Key Infrastructure Certificate and CRL Profile.
- [RFC3161] Internet X.509 PKI Time-Stamp Protocol (TSP).
- [RFC7515] JSON Web Signature (JWS).
- [RFC8785] JSON Canonicalization Scheme (JCS).
- [RFC9052] CBOR Object Signing and Encryption (COSE): Structures and Process.
- [RFC9162] Certificate Transparency Version 2.0 (Merkle tree hashing and proofs).
- [RFC9285] The Base45 Data Encoding.
- [RFC3339] Date and Time on the Internet: Timestamps.
- [C2SP] Signed notes, transparency log checkpoints, cosignatures and proofs (c2sp.org/signed-note, c2sp.org/tlog-checkpoint, c2sp.org/tlog-cosignature, c2sp.org/tlog-proof).
- [EN319412-1] ETSI EN 319 412-1: Certificate Profiles; Overview and common data structures.
- [X.660] ITU-T X.660: object identifiers (the 2.999 arc for examples).
- [PEN] IANA Private Enterprise Numbers (iana.org/assignments/enterprise-numbers): 67330, SmithSoft Pty Ltd.

## Appendix A. Worked Example

Writing the rows `{id: 1, name: "Ann"}` and `{id: 2, name: null}` to a table
with columns `id: int` and `name: string` gives one chunk with one part
(column group `*`). Its raw payload is:

```
03              stream length 3: column id
  00            flags: plain, no nulls
  02 04         1 and 2 as zigzag varints
06              stream length 6: column name
  10            flags: plain, HAS_NULLS
  02            null bitmap: row 1 is null
  03 41 6E 6E   "Ann" (length 3, UTF-8)
```

That is 11 bytes, against 44 bytes for the equivalent compact JSON. Because
so little data cannot be compressed, the writer stores it with codec 0. The
preamble, catalog and trailer add a fixed overhead of a few hundred bytes, so
JAZMIN is not intended for tiny payloads.

The shared interoperability fixtures in `spec/fixtures/` contain complete
files (plain, Brotli, key, password, access-controlled, appended, paged
indexes, embedded files) written by both reference implementations.

## Appendix B. Change Log

- **draft-01, draft-02 (pre-release formats "1.0" to "1.3", magic `JZMN`):**
  row and columnar chunk layouts, JSON header, access-controlled files with
  row groups, appends, time-limited access, embedded files, paged indexes.
- **draft-03 (format 1.0, the first released format, magic `JZM1`):**
  - one chunk layout (columnar); the row layout is removed;
  - the catalog uses the Protocol Buffers wire format (`spec/jazmin.proto`),
    with binary chunk directories and statistics blocks;
  - reader and writer features replace minor versions (12);
  - tables: a file holds one or more tables;
  - "row groups" are now **partitions**; each partition has its own chunk
    directory, and access keys read only their own;
  - statistics for access-controlled files, locked like the data;
  - restricted column groups' definitions are encrypted;
  - the signature has its own section, and the trailer names the key slots
    and signature, so appends can reuse unchanged sections;
  - appends write only the directory segments of the partitions they change
    (and a delta for large partition tables);
  - `decimal` is an ordered type, stored as a scale and an integer, compared
    numerically;
  - one sorted index kind (paged), and an encoding byte on every index,
    deletes and postings section;
  - section identifiers use numbers every reader can work out from the
    catalog (4.4); statistics are optional (6.4); a table without a
    partition column in an access-controlled file has one partition named
    `*`;
  - key slots are kept in pages under a signed list, so a key holder's open
    does not grow with the number of keys (7.6.4);
  - after the internal security review: limits on password iterations
    (7.2), key-slot and signature sections only as stored (7.6.4), digests
    required (7.6.5), appends may not narrow grants (11.2), and more in
    Security Considerations (13).
- **Since format 1.0, without changing the format:** submission keys (7.8),
  carried in a new optional field of the access bundle (7.6.4).
- **Since format 1.0, new optional fields:** the owner's chunk map (7.6.5),
  sections referenced from `TableIndexes.chunk_map` and
  `chunk_map_appended` in the owner catalog. Readers that don't know them
  ignore them, as Protocol Buffers readers do with unknown fields.
- **Since format 1.0, a reader feature:** `index-deltas` (8.1), sorted
  index pages (encoding 1) whose keys and first row ids are differences from
  the previous entry's. Readers that do not know it refuse such files,
  naming it, as 12 requires.
- **Since format 1.0, a reader feature:** `nested-columns` (5.4), the
  `list` and `object` column types, stored as streams of their parts
  (encoding 5) and defined by the new `Column` fields `fields` and `item`.
  Readers that do not know it refuse such files (those of releases 1.0 to
  1.3 report the unknown column type). Their optional leaf statistics
  (6.4) are a new field of `ColumnStatistics`, which other readers ignore.
- **Since format 1.0, a rule writers already kept:** no name twice in one
  object of the JSON texts readers use themselves (2). Readers reject such a
  file; before, one library kept the last value and the other failed.
- **Since format 1.0, new optional JSON members (6.8):** a file's
  `actions` in file directories, the page settings `package.pdf`, and
  `package.edit` with change files (7.9), which are ordinary files.
  Readers that don't know them ignore them, as they do other members; the
  libraries of releases 1.0 to 1.3 also leave them out when they rewrite a
  file's directories (append, update, compaction).
- **Since format 1.0, masked columns (7.6.8):** a column of an
  access-controlled file shown masked until its lock opens: `masks` in key
  slots, the owner directory and the package settings. Readers that don't
  know them see the column as one their key isn't granted. Writer feature
  `masked-columns`; releases 1.0 to 1.6 don't check it, and an append or
  rewrite with them writes key slots and an owner directory without `masks`:
  as grants list masked groups apart (7.6.8), keys then lose the column (it
  is never given unmasked), and the owner keeps it, to mask again. A masked
  column's shown and unmasked columns are in a column group of their own
  (`<group>.open`), granted only with the masked group, so a key not granted
  the column sees nothing of it. Rewrites can mask, unmask and re-mask
  columns ("Changing masks"); no key gains access. The package setting
  `masks.<column>.export` says whether viewers may export a column's
  revealed values; viewers export what values show unless asked.
- **Since format 1.0, other text orders (6.7):** a table's optional `sort`
  (catalog field 13 of `Table`): keys that compare text ignoring case and
  accents, or with the numbers inside it by value. `sorted_by` keeps the
  leading plain keys, so readers that don't know `sort` read the table
  correctly with the part of the order they know.
- **Since format 1.0, documents that need the network (6.8):** `online` in
  the package settings, `"required"` or `"optional"`. Readers that don't know
  it ignore it; writers of releases 1.0 to 1.6 leave it out when they rewrite
  the package settings, and viewers then show the document without saying it
  needs the internet.
- **Since format 1.0, document pages (6.8):** `pages` and `files` in the
  package settings, and `page` in a file group's directory entries: the
  document's pages, shown as tabs (each with its own `online`, `table`,
  `pdf` and `actions`), and the files they use, kept out of viewers' lists.
  Readers that don't know them ignore them: viewers of releases 1.0 to 1.6
  show `entry` alone and list every file, and their rewrites leave them out.
- **Since format 1.0, publisher signatures (6.9):** an optional block just
  before the header, found by its footer (magic `JZPS`) and referred to by no
  catalog field, so readers that don't know it see unused bytes and read the
  file as before. It covers every byte except itself and the trailer, signs
  the document's facts, code and kind with certificates chaining to a trusted
  root, with RFC 3161 timestamps, transparency-log receipts and the status at
  signing. No reader or writer feature: an append or rewrite by any release
  leaves the file without a signature until it is signed again. The
  `id-jazmin-*` identifiers are under `1.3.6.1.4.1.67330.1` (6.9.4; the IANA
  Private Enterprise Number was assigned on 23 October 2026).
- **Since format 1.0, key services for locks (6.8.2):** `keyService` in the
  package settings and in directory and owner-directory locks. Readers that
  don't know it ignore it; writers of releases 1.0 to 1.6 leave it out when
  they rewrite the package settings, and viewers then ask for a pasted token.
- **Since format 1.0, locked files (6.8.1):** a stored content of an
  access-controlled file can need a password, an unlock token from the
  owner's key service, or both. New optional members: `lock` in a directory's
  `contents`, `locks` in directories and in the owner directory. Readers that
  don't know them read the rows and every unlocked file, and refuse a locked
  one as having no key (releases 1.0 to 1.6: "Embedded content ... has no
  key"). No reader feature: one would make those readers refuse the whole
  file. Such files name the writer feature `file-locks`, but the libraries of
  releases 1.0 to 1.6 don't check writer features: an append with them
  writes the directories without the locks, and the locked contents' keys
  are lost (their rewrites fail, as they can't read locked contents). Modify
  files with locks with release 1.7 or later.
- **Since format 1.0, a new action and actions by file group (6.8):** the
  action `list`, and in access-controlled files each file group's directory
  with its own actions, merged for a key that sees several groups. Readers
  that don't know `list` ignore it (and list the file); those of releases
  1.0 to 1.6 take a key's actions from the first group they read. When those
  libraries rewrite a file's directories (append, update, compaction), they
  leave out `list` and give every group the first group's actions, which can
  allow a group more than it was: rewrite such files with release 1.7 or
  later.
- **Since format 1.0, a new optional JSON member (6.8):** saved export
  shapes, `shapes` in file directories. Readers that don't know it ignore
  it, and the libraries of releases 1.0 to 1.4 leave it out when they
  rewrite a file's directories, as above.
- **Since format 1.0, the export-shape language specified (10.4):** as the
  reference implementations have given it since release 1.0 (links between
  tables since 1.3), so that saved shapes mean the same in every reader. No
  change to files.
- **Since format 1.0, an optional metadata member (6.6):** links between
  tables, `jazmin.links`, names only. Readers that don't know it see
  ordinary metadata: the published 1.5.0 libraries (npm and NuGet) read such
  files as 1.6 does, and npm 1.5.0 keeps the member when it appends, updates
  or compacts. No reader feature.
- **Since format 1.0, rules for writers that change a file's tables (6.2):**
  renamed tables renamed where links, saved shapes and `edit` name them,
  tables still in use not removed, and "the first table" named when another
  would become first. No change to files.
- **Since format 1.0, a clarification (8.1):** a sorted index's page always
  has a first key, so for a `string` index no bytes are the empty text, not
  an absent key. The writers always wrote it so; the readers of releases
  1.0 to 1.4 refused such an index ("Index page has no first key") when the
  smallest indexed text was empty. Files need no change.
- **Since format 1.0, clarifications (7.6.6, 7.7), found by writing a third
  reader from this document:** the form of a bundle's `expires`, and that
  one a reader cannot read is refused; the default column group `*` is
  granted like any other; an online slot is refused before its bundle is
  read; one row asked for by its id in a partition the key cannot read is a
  key error; a whole-file check is the owner's, and refuses reserved bytes
  in the signature section's envelope. No library's behaviour changes, and
  files need no change.
- **Since format 1.0, clarifications (6.2, 7.6.4), found by writing a third
  writer from this document:** a table whose columns are all in named
  column groups has no default group `*`; the secrets of a key slot's bundle
  are base64 with padding, and a bundle names a partition or a column group
  once. The writers always wrote it so. No change to files or to the
  reference libraries.
- **Since format 1.0, clarifications (7.7), found the same way:** the record
  of a key's last use (its name, the form of its MAC, a record that cannot
  be read, when it is written, where it is kept) with a test vector; and
  what a reader does with an unlock token that is not one, that is another
  file's, or that comes with a key that needs none. No change to files or to
  the reference libraries.
- **Since format 1.0, a clarification (6.8), found the same way:** a saved
  shape that reads or links to a table the file does not have is not
  listed. No change to files or to the reference libraries.
- **Since format 1.0, clarifications (10.4), found by giving every
  implementation the same shapes to check:** a `$limit` is a whole number
  however it is written, and `$filter` or `$xmlItem` given as `null` is as
  if not given. One library refused `5.0`, `1e2` and a null `$xmlItem` that
  the other accepted. No file changes.
- **Since format 1.0, a clarification (10.4), found by comparing the XML
  of three implementations:** two exports of a shape are the same when
  their elements, attributes and text are; whitespace between elements,
  the form of an empty element and the way a character is escaped are not
  significant. The reference libraries differ in all three. No file or
  library changes.
- **Since format 1.0, a clarification (10.4), found by running the same
  shapes in a third implementation:** in a `$groupBy` key, a float NaN is a
  key of its own and −0 and 0 are the same key. It is what the reference
  libraries do. No file or library changes.
- **Since format 1.0, a clarification (6.8), found the same way:** package
  settings that are valid JSON and not an object are damage, as settings
  that are not JSON are. The reference libraries differed: JavaScript gave
  the value as it was and .NET gave no settings; both now fail with a format
  error, as does their whole-file check. No conforming file is affected:
  writers only write an object.
- **Since format 1.0, a clarification (6.9.5):** the times of a publisher
  signature (`signed_at`, a timestamp's `genTime`, a statement's `time`,
  `issued` and `from`) may have a fraction of a second, and a reader keeps at
  least their milliseconds. The JavaScript library gave the times of its
  result cut to the second; .NET kept them. No file changes.
- **Since format 1.0, a clarification (7.9):** a sender's partitions and
  columns are checked against the table the document edits. The libraries of
  releases 1.4 to 1.6.0 checked them against the file's first table, so in a
  file of several tables whose edited table was not first (or had another
  partition column or groups), a sender's allowed changes could be refused.
  Change files and files need no change.
- **Since format 1.0, a clarification (7.6.5):** what a reader does with a
  chunk map that is wrong. The text said to ignore a map whose chunk count
  or row count differs from the table's and to check the chunk directories
  against it; it did not say that a partition the table does not have, or
  one the map's section does not list, is treated the same way, nor that a
  wrong map is never an error and never changes what a query returns. The
  three implementations already agreed (`spec/fixtures/chunk-map`, the
  conformance cases `shared/chunk-map`). No file is affected.
- **Since format 1.0, limits per key (7.9.1):** a grant's `edit`, in the owner
  directory and the access bundle; the document's settings stored as
  `package.editByKey` in a file with limits; the writer feature
  `edit-limits`. Readers of releases before 1.8 read such files (they
  ignore the bundle member) and find no `edit`, so they treat the document as
  one that takes no changes: their `applyChanges` refuses, and their viewers
  offer no editing. The 1.7 releases refuse to modify such files (the
  writer feature). Releases 1.0 to 1.6.2 rewrite them without the limits and
  the settings, or, when appending, without the limits, which later releases
  then treat as keys that may send nothing. Files without limits are
  unchanged.
- **Since format 1.0, one writer at a time is a rule (11.2):** the lock file
  `<path>.lock` was described as what the reference implementations do. It is
  now required of all software that changes a file at a path, with when it is
  made and removed. Found when the Rust core's update was seen to take no
  lock, and to lose what another writer appended meanwhile. No file is
  affected.
- **Since format 1.0, a limit is kept when it narrows nothing for now
  (7.9.1):** writers left the limits out when no limit narrowed the
  document's settings of that moment. An owner who allowed less for a while,
  and then more, so gave the limited keys all of it. Whether limits are
  written now depends on the grants only. No new member and no new feature:
  software that reads files with limits reads these. A file whose limits all
  allow what the document does was written with `package.edit` before and has
  `editByKey` now, so releases before 1.8 treat its document as one that
  takes no changes. Files already written stay as they are, and a limit that
  was left out before does not come back: the key is granted again with it.
- **Since format 1.0, a clarification (7.9), found by building the Rust
  core's applier:** how a shared file's change file is checked: the sender
  among the owner directory's grants, optionally named by its key id; expiry
  against the change file's `modified` (or `created`) and the time it
  arrived, both at or before `expires`; a row's partition named as 7.6.2
  says (the empty string for null); the partition of a row that exists and
  the one an update or add names, both checked; an added row without its
  partition column filled only for a grant of one partition and a `string`
  column; the columns of `maskedColumns` and `allColumns` covered. The
  JavaScript and .NET libraries named a null partition value `"null"` and
  `"\u0000"` when they applied change files, in releases up to 1.8.8, so a
  grant of that partition did not cover its rows there; later releases
  name it as 7.6.2 says. No file changes.
- **Since format 1.0, a clarification (7.9), and a fix in all three
  appliers:** the partition column as one of `edit.key`. The text spoke
  only of a row that sets the partition column, or lacks it. The JavaScript
  and .NET libraries in releases up to 1.8.8 and the Rust core up to Python
  package 0.5.0 took an added row whose key names its partition as one that
  names none: with a grant of one partition the row was stored in that
  partition, whatever its key said, under a key the file may hold already;
  with a grant of every partition it was refused. Later releases take the
  partition from the key and check it. No file changes.
- **Since format 1.0, a recommendation (11):** a writer of a new file
  SHOULD flush it to stable storage before reporting it written. The
  JavaScript and .NET libraries always did; the Python package does since
  the release after 0.5.0. No file changes.
- **Since format 1.0, a clarification (6.7):** the Unicode version of the
  `nocase` order is the implementation's, and an order of text holding code
  points assigned since an older version is the order of the version that
  wrote it. The JavaScript library folds by its runtime's version (Node 24:
  Unicode 17.0), .NET by its runtime's, and the Rust core by Unicode 18.0
  (its toolchain's lowercasing, and tables made from `UnicodeData.txt`);
  they fold every code point of Unicode 17.0 alike. No file changes.
- **Since format 1.0, a clarification (6.2):** readers reject a table that
  repeats a column name. Column names were always unique; what a reader does
  with a damaged file that repeats one was not said, and the libraries read
  it. No file changes.
- **Since format 1.0, a clarification (11.1):** what a grant keeps when an
  update re-issues it, that a grant given for a key that has one keeps the
  key's limit, and that `set` does not change a partition column. The
  JavaScript and .NET libraries did so already. Also that files, settings
  and shapes carry over, with a page staying in the file groups that had
  it (the JavaScript library gives it to every group that has the file). No
  file changes.
- **Since format 1.0, a clarification (11.1):** that locks and masked
  columns carry over with what opens them, what a writer does with those it
  cannot read, and that a changed row is masked by the mask's `rows` anew
  (the JavaScript and .NET libraries up to 1.8.5 left a value in the
  unmasked column when a change made its row match). No file changes.
- **Since format 1.0, a clarification (11.2):** an online grant given again in
  an append keeps its share. Releases up to 1.8.6 of the reference libraries
  made another one, which did not cancel the old unlock token. No change to
  files.
- **Since format 1.0, a clarification (7.6.8):** what grants name after a
  mask changes when a group is in several tables, or a column is masked
  again after its mask was taken away. Releases up to 1.8.8 of the
  JavaScript and .NET libraries took the group from grants then, so that
  keys lost columns; none gained any. No change to files.
- **Since format 1.0, a clarification (7.6.8):** a mask is refused when its
  masked or open group has other columns. Releases 1.7.0 to 1.8.7 of the
  JavaScript and .NET libraries gave those columns to keys not granted them.
  No change to files.
- **Since format 1.0, a clarification (7.6.8):** the open group of a mask
  that goes is taken from every grant, in every table. In a file with such
  groups, release 1.8.8 and earlier kept it when the mask had no shown or
  unmasked column, and Python 0.5.0 and earlier always did. No change to
  files.
- **Since format 1.0, a clarification (7.6.8, 11.1):** a change of masks
  changes the column groups a grant names and nothing else: its partitions,
  file groups, label, expiry, mode, share and limit (7.9.1) are kept.
  Releases 1.8.0 to 1.8.9 of the .NET library wrote a grant that lists its
  column groups again without its limit then, so that its key could send
  back what the limit had refused; no key came to read more. No change to
  files.
- **Since format 1.0, a clarification (10.3):** line ends in XML. A writer
  writes a carriage return in a value as a character reference, and in the
  name of a `field` a tab and a line feed too; a reader reads a line end as
  XML does. Releases up to 1.8.10 lost the carriage returns of a value in an
  XML export: the JavaScript library and the Rust core wrote them as they
  were, which an XML reader gives as line feeds, and the .NET library wrote
  every line end of a value as the line end of the computer. The JavaScript
  library read a carriage return as it stood, where the .NET library read a
  line feed. No change to files.
- **Since format 1.0, a clarification (10.3):** the names an XML import
  reads. A name has ASCII letters, digits, `_`, `.` and `-`, and no
  colon; a document with a name that has a namespace prefix, or a character
  outside ASCII, is an error, whether the name is of an element, an
  attribute or a processing instruction. Namespace declarations and the
  attributes of XML's own (`xml:lang`, `xml:space`) are passed over, when
  they are what XML says they are. Releases up to 1.8.10 read one document
  as two tables: for `<p:a>` the JavaScript library gave the column
  `p:a` and the .NET library the column `a`, so two elements `<p:a>`
  and `<q:a>` of a row were two columns in one and an error in the other.
  The .NET library read a name with a character outside ASCII and the
  JavaScript library refused it; the JavaScript library read an attribute
  with a prefix that was never declared and the .NET library refused it.
  No change to files.
- **Since format 1.0, a clarification (10.3):** an XML import reads XML
  1.0. A document that is not well-formed is an error, and so is one with a
  document type declaration. Releases up to 1.8.10 of the JavaScript library
  read such documents: a reference to a character XML has not as that
  character, an `&` that begins no reference as text, an end tag as the
  end of whatever element was open, and an entity named as a member that
  every JavaScript object has (`&constructor;`) as the text of that
  member; they passed over a document type declaration that named no
  entities. The .NET library refused all of these but an XML declaration of
  version `1.00` or with an encoding that is no name. No change to files.
- **Since format 1.0, a clarification (10.3):** what an XML import reads.
  A row has one element for a column, and two are an error; an empty
  element is the empty text; an element's text is read from the forms of
  10.2, and other text is an error, never another value; text between the
  rows or after the root is an error. Releases up to 1.8.10 of the
  JavaScript and .NET libraries kept the later of two elements. The
  JavaScript library read an empty element in a number column as 0, and the
  rows of a second root element as more rows; the .NET library ended its
  reading at text between two rows, and left out every row after it. No
  change to files.
- **Since format 1.0, a clarification (10.2):** what a CSV field is read
  from, for each type, and that text which is not of its column's type is
  an error, never another value. Releases up to 1.8.10 of the JavaScript
  and .NET libraries read much else (an empty text as 0, `1,5` as 15,
  `yes` as `false`, 30 February as 2 March) or ended in an error of the
  platform's; the Rust core read `+5` as an `int`, Base64 with padding
  that was not its own, and the JSON text `null` as a value. No change to
  files.
- **Since format 1.0, a clarification (9.5):** a `select` names a column
  once, and one that names a column twice is refused. Releases up to 1.8.10
  of the JavaScript and .NET libraries, and the Rust core up to 0.6.0 of the
  Python package and 0.1.0 of the Java library, answered such a list, each
  in its own way: JavaScript's rows held the column once and its CSV, JSON
  and XML exports twice (a CSV header no library reads); .NET's rows held
  it twice; the core's rows held it twice, and its Arrow stream had two
  columns of one name, which its own reader of Arrow data refuses. No
  change to files.
- **Since format 1.0, a clarification (9.6, 10.2):** what an `offset`, a
  `limit`, a CSV delimiter and a CSV line end may be, and that any other is
  refused. Releases up to 1.8.10 of the JavaScript library took what they
  were given: a negative `limit` gave no rows and a negative `offset` was
  read as none; a delimiter of no character, of several, of a quote or of a
  line end, and any text as the line end, were written, and such text does
  not read back; a delimiter of several characters was read as none. The
  .NET library up to 1.8.10 took a quote, CR or LF as the delimiter, to
  write and to read, and a negative `Limit` or `Offset` as JavaScript did.
  The Python package up to 0.6.0 wrote with a quote, CR or LF as the
  delimiter and with any text as the line end, and gave an error of
  Python's own (`OverflowError`) for a negative `limit` or `offset`. The
  C library and the Java library refused each of these already. No change
  to files.
- **Since format 1.0, a recommendation (11, 11.1):** a file that takes
  the place of another keeps its owner, its group and its access list,
  besides its permissions, and the new file is its writer's alone while
  it is written. These are given to the open file that was written, and
  taken from the open file that was read, not by the name of either.
  Releases up to 1.8.10 of the JavaScript and .NET libraries gave the
  new file the permissions only, and by its name: the file became its
  writer's, and on Windows it took the access list of its directory.
  Both keep them from 1.8.11 (JavaScript: an extended access list of
  Linux where the system has a tool that reads it, and none of macOS
  yet). The Rust core, and so the
  Python, C and Java libraries, keeps them from Python 0.7.0 and Java
  0.2.0, as the JavaScript library does: on Linux and macOS, and on
  Windows the access list (a file's owner is not kept there yet where
  the file is replaced in one step). No change to files.
- **Since format 1.0, a recommendation (11):** a new file whose path has a
  file already is written beside that file and moved into its place when it
  is whole. Releases up to 1.8.10 of the JavaScript and .NET libraries, and
  the Python package up to 0.6.0, wrote it in the file's place: a write that
  was refused at a row left no file there, or one that was not whole. The C
  library and the Java library wrote beside from their first release. No
  change to files.

## Appendix C. Design Notes (informative)

Measurements behind the access-control design (1.37 million rows in 5,000
partitions, one access key per partition):

- **Derived secrets.** Storing a random secret per partition in the owner's
  slot made it 477 KB. Deriving `P` and `C` from `O` keeps it at about 100
  bytes whatever the number of partitions.
- **Binary, sorted slot table.** With one JSON slot list, opening the file
  took 33 ms and grew with the number of keys. A binary search over a sorted
  table, decrypting only the matching slot, reduced it to 7–10 ms
  independent of the number of keys.
- **Owner directory.** Grants (which contain access keys) and partition
  names are needed only by the owner, so readers never pay for them.
- **Per-partition directories.** In the draft formats the header listed
  every chunk: about 1 MB of JSON at 5,000 partitions, roughly 5 ms of the
  open. Each partition now has its own directory, so an access key's open
  depends only on its own data.

The catalog's encoding follows the practice of other columnar formats
(Parquet uses Thrift, ORC and Lance use Protocol Buffers, Arrow uses
FlatBuffers): a schema-defined encoding whose readers skip unknown fields,
so optional information can be added without breaking files. Reader and
writer features follow Delta Lake's table features.
