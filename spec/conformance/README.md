# JAZMIN conformance suite

Cases that any implementation of the format can run to prove it reads JAZMIN files correctly. A case names a file in
[`../fixtures`](../fixtures), how to open it, one thing to do, and the result that must come back. The cases are JSON,
so every language reads them with its own test tools. The `write` level proves a writer the same way: a case gives
what to write, and the reads that check the file (below, "Writing"). The `sequences` level proves what a file is
after several changes: a case gives a file to write, the owner's changes to it one after another, and what each key
then reads and may send back (below, "Sequences").

The JavaScript and .NET libraries both pass every case, on every build
(`js/test/conformance.test.js` and `conformance-write.test.js`, `dotnet/tests/Jazmin.Tests/ConformanceTests.cs`).
The Rust core and the Python package pass every case too (`rust/jazmin/tests/conformance.rs`,
`python/tests/test_conformance.py`). The C interface (`rust/jazmin-c/tests/conformance.py`) passes every level:
it gives rows as Arrow, and for `merged` its query asks for each masked column as one column
(`"masked": "merge"`). The Java library (`java/src/test/java/za/co/smithsoft/jazmin/ConformanceTest.java` and
`WriteConformanceTest.java`) passes every level through the C interface. The Go module
(`go/conformance/conformance_test.go`), the Swift package (`swift/Tests/JazminTests/ConformanceTests.swift`) and the
C++ header (`cpp/tests/conformance/conformance.cpp`) pass every reading level the same way.

The format itself is specified in [`docs/rfc`](../../docs/rfc/draft-jazmin-format-03.md). The `spec` member of each
case lists the sections it proves.

## Layout

```
spec/conformance/
  README.md           this page
  case.schema.json    a JSON Schema (draft 2020-12) for the case files
  cases/<level>/*.json    the cases, in groups
  rows/*.json         rows that several cases expect
spec/fixtures/        the files the cases read (not copied here)
```

## Levels

An implementation claims levels. It passes a level when it passes every case in that level's folder.

| Level | Covers | Spec |
|---|---|---|
| `plain` | Files with no key: layout, sections, both codecs, every type, chunks, nested columns, several tables, appended and deleted rows, damaged files | 4, 5, 6.1-6.7, 11, 12 |
| `query` | Filters: every operator, counts, paging, filters on lists and objects, filters a reader must refuse | 8, 9 |
| `encrypted` | Files with a key or a password; what does not open them | 7.1-7.5 |
| `shared` | Access-controlled files: the owner key, and access keys that see some partitions and column groups; a key that expires, read at a given time; an online key with its unlock token; what does not open them; an owner's chunk map that is wrong. **First part:** masked columns, read once their locks are opened. Submission keys are to come | 7.6, 7.6.8, 7.7 |
| `files` | Embedded files: the list a key sees, a file whole, a part of a file; in an access-controlled file, the files each key was granted. The package settings, what viewers may do with a file, the saved export shapes a key can use, and an export shape run to JSON and to XML, with its links to other tables. Files behind locks: opened by a password, by an unlock token, by both, and by the owner key | 6.8, 6.8.1, 10.1, 10.3, 10.4 |
| `signed` | Publisher signatures: what a reader concludes about each file of `fixtures/publisher`, as its `expected.json` says, with no key and with each of the file's keys; keys that do not read the facts; a revocation list, an online status answer, or neither; other roots than the test root, and none | 6.9 |
| `merged` | A masked column as one column, as viewers show it and exports give it: with its locks closed and opened, its values revealed or not, and a table with no masked column | 7.6.8 |
| `versions` | The versions a file holds: a chain of three, each with a note, newest first, and opening the file as of an earlier version (`asOf`); and an older file, written before versions, whose versions are found by the backward trailer scan. `writtenAt` is a real time that differs per fixture, so the cases compare each version's number, note and live row count | 11.2, 11.3 |
| `write` | Writing a file: every type, nested columns, chunks of any size, no rows, metadata, indexes, several tables, a declared order (text that ignores case, numbers by value), and what a writer must refuse. With a key or a password (every section encrypted, opened only by the right one; a KDF count below the floor or above the reference limit refused). Stored files (spec 6.8), read back by path and by range. The case form is below, "Writing" | 5, 6.1-6.4, 6.6, 6.7, 6.8, 7.2, 7.3, 8 |
| `sequences` | A shared file after a series of the owner's changes: updates, appends, grants given, changed and revoked, and the document's settings changed. What each key reads afterwards, and what it may send back: a key's limit holds until the owner takes it away. Change files made with a key and applied by the owner, before and after such changes: what is applied, held and refused, and a row with no partition value. Columns masked, unmasked and masked another way, with their locks: what each key then reads with the lock closed and open, and that its grant keeps everything else. Stored files (spec 6.8) carried through the changes and added, replaced and removed by appends and updates, with their file groups and locks; a key or password file given its first file this way, which makes the keyring's file secret; a step the writer must refuse (narrowing a key's file groups by an append) leaves the file as it was. A writer that finds another at work: a lock file beside the file (spec 11.2) refuses an append, an update or an applied change file, which leaves the file and the lock as they were, while readers are not blocked. The case form is below, "Sequences" | 6.8, 6.8.1, 7.6, 7.6.8, 7.9, 7.9.1, 11.1, 11.2 |

The suite now covers every level it set out to. New cases are added as the spec or the libraries grow.

## A case file

```json
{
  "level": "encrypted",
  "about": "What the group is about.",
  "cases": [
    {
      "id": "encrypted/key/find",
      "spec": ["7.3", "9.2"],
      "files": ["js-key.jzm", "dotnet-key.jzm"],
      "open": { "key": { "$ref": "fixtures/keys.json#/key" } },
      "do": { "op": "find", "filter": { "country": "ZA", "score": { "gte": 50 } }, "select": ["id"] },
      "expect": { "rows": [{ "id": "360" }, { "id": "365" }] }
    }
  ]
}
```

| Member | Meaning |
|---|---|
| `id` | The case's name: `level/group/name`. Unique in the suite |
| `spec` | The sections of the specification the case proves |
| `files` | Files under `spec/fixtures`. The case is run once for each, and **each must give the same result** |
| `table` | The table to use, by name, in a file with several. Left out: the first table |
| `open` | How to open the file (for `verify-publisher`: what reads the facts, below): `key` (a master key `jzk1-...` or an access key `jza1-...`) or `password`. Left out: no key. With an online access key, `unlockToken` (`jzu1-...`, spec 7.7). `now`: the time the reader takes as the current time (below) |
| `do` | What to do: one operation (below) |
| `expect` | The result (below) |

**`{ "$ref": "<file>#<pointer>" }`** stands for a value kept elsewhere: a file under `spec/`, and a JSON Pointer
(RFC 6901) into it. It is used for keys, passwords and unlock tokens (so that no case repeats one) and for the expected `rows`.
All keys in `fixtures` are made up and published on purpose.

**Unlock tokens.** An online key opens a file only with that file's unlock token, which the owner's key service
gives out (spec 7.7). The tokens of the fixtures' online grants are in
[unlock-tokens.json](unlock-tokens.json), by file and then by the name of the key in `fixtures/keys.json`. Each
file has its own, so a case that uses one names one file. They were worked out with the fixtures' owner key, which
is published too. Only the fixtures the JavaScript library wrote have one: a token belongs to one writing of a
file, and the `dotnet-*.jzm` fixtures are written again by the .NET tests on every build.

The same file has the unlock tokens of the locks of stored files and of masked columns (spec 6.8.1, 7.6.8,
`jzf1-...`), as `lock-<lock id>` beside the keys' names.

**Locks.** A case's `open` may have `unlock`: a list of `{ "lock", "password", "unlockToken" }`, each a lock of
stored files or of masked columns to open once the file is open, in the order given, with what is given (spec
6.8.1). An error from opening a lock is the case's result, as an error from opening the file is. What the case
does is done after the locks are opened: a masked column that was unlocked is one of the table's columns.

**CSV.** [csv.json](csv.json) is apart from the cases too (spec 10.2). `reads`: CSV texts, each read with a
delimiter, with or without type inference, or with the columns given; an entry gives the columns, the number of rows
and those rows written as CSV again (`written`, which says what each value was read as), or it is refused
(`error`, the JavaScript library's message). Among them, for each type of column, one entry
with every form a value of it is read from, and one entry for each text that is refused as not of the type (spec
10.2: an empty text in an `int` column, `1,5` in a `float` column, `yes` in a `bool` column, a time with no zone,
Base64 with white space in it). `bytes`: the bytes of files, as hex (`hex`), read as the texts of `reads` are and
with the same answers. A file is UTF-8 text: an entry whose bytes are not (a byte of Latin-1, a character cut short,
a longer form than the shortest, half a surrogate pair, a character cut in two by a quote or a delimiter, a file in
UTF-16 or UTF-32 with its byte order mark and without) is refused
as `CSV is not UTF-8 text`, and is not read with U+FFFD in place of those bytes; beside them are the first and the
last character of each length, which are read. `writes`: files of `spec/fixtures`, the rows a filter, `select`,
`limit`, `offset` and `reverse` choose, and the CSV text they make. Every implementation that reads or writes CSV
must give the same columns, rows and text and refuse the same entries. The JavaScript library writes the file
(`node js/scripts/make-csv-vectors.mjs`) and its tests fail when it no longer answers so; the .NET library, the Rust
core, the Python package, the C interface (`rust/jazmin-c/tests/conformance.py`) and the Java library (`CsvTest`)
each run it, `bytes` as well as `reads`. Through C and Java each text is read twice: given whole, and given 1, 2,
3 or 7 bytes at a time.

**XML.** [xml.json](xml.json) is the same for XML (spec 10.3). `reads`: XML texts, each read with or without type
inference, or with the columns given; an entry gives the columns, the number of rows and those rows written as CSV
(`written`, which says what each value was read as), or it is refused. `error` is the message where the rule is the
spec's (a row with two elements for one column, a value that is not of its column's type, text outside the values):
every library gives it word for word. `refused` marks text that is not well-formed XML 1.0, or that has a document
type declaration, which every library refuses in the words of its own parser; beside them are texts that look like
one of those faults and are read (`]]>` in an attribute's value, a comment with one hyphen). The entries named
`names: ...` are for the names that are read (ASCII letters, digits, `_`, `.`, `-`, and no prefix): a name
with a prefix or with a character outside ASCII is an `error` in the same words in every library, when it is the
name of an element, an attribute or a processing instruction; where the name is one XML does not have, where its
prefix was never declared, and where a namespace declaration or `xml:space` is not what XML says, the text is
`refused`; and namespace declarations and `xml:lang` are passed over. `bytes`: the bytes of files, as hex, as in
the CSV vectors: a file whose bytes are not UTF-8 is refused as `XML is not UTF-8 text`, wherever they stand (in a
comment too) and whatever encoding its XML declaration names. The values are those of the CSV vectors: for each type, one entry with every
form it is read from and one for each text that is refused. `writes`: tables of string columns (`columns`, their
names) with their rows (`rows`: a text for each column, `null` for none), and `xml`, the XML written for the
table in the form of "The XML of a shape" below. That form takes the text as an XML reader gives it, so these
entries hold a writer to writing a carriage return as a character reference, and in the name of a `field` a tab
and a line feed too. An implementation writes the table, compares, and reads its own XML again to the same rows.
The JavaScript library writes the file (`node js/scripts/make-xml-vectors.mjs`) and its tests fail when it no
longer answers so; they hold the browser library to the same XML. The .NET library (`XmlVectorTests`) runs it,
each text as text and as a file. The Rust core does not read XML, and writes it for an export shape only: the case
`files/shape-xml/line-ends-and-tabs` holds it, and every other library, to the same rule.

**JSON.** [json.json](json.json) is for JSON that is read from a file (spec 10.1). `bytes`: the bytes of files, as
hex (`hex`), each an array of objects or JSON Lines, read with the columns worked out or with them given
(`columns`). An entry gives the columns, the number of rows and those rows written as CSV (`written`), or it is
refused (`error`). A file is UTF-8 text: an entry whose bytes are not (the bytes of the CSV vectors, in a value, in
a name, between two objects, after a backslash, as the first byte and at the very end; a character cut in two by a
quote; a file in Latin-1, or in UTF-16 or UTF-32 with its byte order mark) is refused as `JSON is not UTF-8 text`,
and is not read with U+FFFD in place of those bytes; beside them are the first and the last character of each
length, text as itself and as escapes, and a file that begins with the byte order mark of UTF-8, which are read. The
JavaScript library writes the file (`node js/scripts/make-json-vectors.mjs`) and its tests fail when it no longer
answers so; the .NET library (`JsonVectorTests`) runs it. The Rust core does not read rows from JSON.

**The check of an export shape.** [shape-check.json](shape-check.json) is apart from the cases: it needs no file.
It gives two tables' columns and 72 export shapes (spec 10.4) as JSON text, each read from the table named in
`reads`. A shape is accepted (`ok`), or refused with the place of its first mistake (`at`; an empty string is the
shape itself). An implementation that checks shapes must agree on `ok` and `at` for every one. `message` is the
JavaScript library's wording, which an implementation may use but need not; it is left out where the wording is a
filter's. The messages of the libraries here have the form `Shape at <place>: <message>`, or `Shape: <message>`.

## Operations

| `do.op` | Other members of `do` | Result in `expect` |
|---|---|---|
| `open` | | `{}`: the file opened |
| `describe` | | `describe`: what the file says about the table (below) |
| `rows` | `select`, `offset`, `limit`, `reverse` | `rows`: the table's rows, in file order |
| `find` | `filter` (spec 9), and the same four | `rows`: the rows the filter selects, in file order |
| `count` | `filter` (left out: every row) | `count`: how many rows the filter selects |
| `get` | `row`: a row number, from 0 | `row`: that row |
| `verify` | | `verify.checkedBy`: how the whole file was checked: `checksum` (a file with no key), `encryption`, or `signature` (an access-controlled file, by its owner). With an access key it is a `validation` error: only the owner can open every section |
| `read-all` | | `{}`: every table was described and read to its last row, and the whole file was checked |
| `send` | `update`, `add`, `delete`: rows of a change file (spec 7.9), each the key and the columns it sets, with values in the forms of "Values" | `{}`: the key may send these changes, and a change file was made (its bytes are not compared). `{ "error": "validation" }`: the document or the key's limit (spec 7.9.1) does not allow them. Used by the `sequences` level |
| `files` | | `files`: the embedded files the key sees (spec 6.8), sorted by `path` as text: each `path`, `type` (its media type), `size` in bytes and `sha256` (lower-case hex), and for a file behind a lock `lock`, the lock's id |
| `masked` | | `masked`: the table's masked columns that the key was granted (spec 7.6.8), in the order of the table's columns, whether their locks are open or not: each `column`, `type` (as text, spec 5.1), `group` (its column group), `lock` (as in `locks`), `shown` and `unmasked` (the names of those columns, when it has them) and `at`, its place among the columns the key reads, now or once unlocked. For the owner key: every masked column of the table. How the owner masked a column (the rule, the rows) is not part of the result |
| `merged` | `filter`, `select`, `offset`, `limit`, `reverse`, and `reveal`: `true` (the default), `false`, or the names of the masked columns to reveal | `merged`: the table with each masked column as one column (spec 7.6.8, "As one column"): `columns`, each `name` and `type` of that view in order, and `rows`, the rows the filter selects with their values in those columns, in the forms of "Values". A table of which the key was granted no masked column gives its columns and rows as they are. `select` names columns of the view, which come in the order asked; a name the view does not have (an unknown one, a shown or an unmasked column, a masked column the key was not granted) is `{ "error": "validation" }`. The cases are in the level `merged` |
| `access` | | `access`: how the table is shared with access keys (spec 7.6.5), or `null` for a file that is not: `isOwner`, `partitionBy` (or `null`), `columnGroups` (the table's, in its order), `visiblePartitions` (the names of the partitions the key opens, in the order of the names as text) and `visibleColumnGroups`. With an access key also `keyId` (the key's id, 16 lower-case hexadecimal digits), `online`, and when it has them `expires` (a time as in "Values"), `edit` (its limit, spec 7.9.1: `columns`, `add`, `delete`, those it has) and `editLost: true`. With the owner key also `grants`, in the owner directory's order, each `keyId`, `rows` and `columns` (`"*"` or a list of names; the column groups of a grant's masked columns are among its columns), `mode` (`offline` or `online`), and when it has them `label`, `expires`, `files` (`"*"` or names), `edit`, `editLost: true` and `editUnreadable: true`; and `groupColumns`, the columns of each column group. No key is in it |
| `locks` | | `locks`: the locks of the embedded files the key sees (spec 6.8.1) and of the masked columns it was granted (spec 7.6.8), sorted by `id` as text: each `id`, `kind` (`password`, `online` or `both`), `unlocked` (whether it is open: always for the owner key) and, for a lock that needs an unlock token and a file that names a key service (the lock's own, else the file's, spec 6.8.2), `keyService` |
| `read-file` | `path` | `file`: the `size` and `sha256` of the bytes that were read. Work both out from the bytes: do not copy them from the list |
| `shapes` | | `shapes`: the saved export shapes the key can use (spec 6.8), in the order of their names as text: each `name`, `shape`, and `description`, `default` (only when `true`) and `table` when the file gives them. The file groups a shape is for are not part of the result |
| `shape` | `shape`: an export shape (spec 10.4), or as text the name of a saved shape, which reads the table it was saved for; `filter` (the rows the shape is given); `pretty`; `format` (`"xml"` for XML; JSON without it) and, for XML, `root` (the root element's name; `export` without it) | `json`: the shape's JSON, or `xml`: its XML, each in the form below. A shape with a mistake, a filter with one, and a name that is not a saved shape the key can use are `validation` |
| `package` | | `package`: the file's package settings (spec 6.8) as the file holds them, a JSON object, or `null` for a file with none. Settings stored as `editByKey` (spec 7.9.1) are given as `edit` |
| `actions` | `path` | `actions`: what viewers may do with that embedded file, as a reader takes it: of `open`, `save`, `print`, `image`, `list` and `pdf`, the ones the file gives with a value of the right type. `{}` when it gives none: everything is allowed. A path the key does not see is `validation` |
| `read-file-range` | `path`, `start`, `end` (left out: the end of the file) | `bytes`: bytes `start` up to, not including, `end`, as base64. An `end` past the end of the file means the end of the file; a `start` past it is a `validation` error |
| `verify-publisher` | `roots`, `arc`, `at`, and when the reader holds them `revocationList` and `statusAnswer` (below) | `publisher`: what the reader concludes about the file's publisher signature (spec 6.9.8, below) |

**The text of a shape.** The `json` of a `shape` case is the text the implementation wrote, with two things done to
it so that implementations that write the same JSON values compare equal: whitespace between tokens is taken out
(so a `pretty` case tests that the text is still the same JSON, not its indents), and each string is written the
shortest way (`"`, `\` and the characters below U+0020 escaped, as `\b`, `\f`, `\n`, `\r`, `\t` or `\u00XX`;
every other character as it is). Numbers are compared as text, as written: an int with its digits, a decimal
with its digits and scale (`1.50` is not `1.5`), a float with the shortest digits that give the same double
back, in the form JavaScript writes a number (`0.1`, `1e+21`, `1e-7`). Members are in the shape's order.

**The XML of a shape.** Implementations lay XML out differently, so the `xml` of a `shape` case is the text the
implementation wrote, brought to one form:

- the XML declaration is taken out, and so is text between tags that is only spaces, tabs and line breaks (so a
  value of nothing but those compares equal to an empty one);
- an empty element is a start tag and an end tag: `<a/>` and `<a />` become `<a></a>`;
- a start tag is `<name>`, or with attributes `<name attr="value">`, one space before each attribute, the
  attributes in the order written, their values in double quotes;
- text is taken as an XML reader gives it (XML 1.0, sections 2.11 and 3.3.3): a line end as written, CR LF or
  a CR alone, is a line feed; in an attribute's value a tab, a line feed and a carriage return as written are
  each a space, and CR LF is one space. So a writer that writes a carriage return as it is does not give the
  `xml` of a case whose value has one: it has to write a character reference (`&#xD;`, spec 10.3);
- then in text and in attribute values every character reference is resolved (`&quot;`, `&apos;`, `&#xA;`,
  `&#10;`) and `&`, `<`, `>` and `"` are written `&amp;`, `&lt;`, `&gt;` and `&quot;`, and every other
  character as it is.

Nothing is written between the pieces. Numbers inside the text are compared as written, as in JSON. A column
that is a list or an object is its JSON text; the cases use none with text beyond ASCII, where implementations
write the JSON differently (`ô` or `ô`). A value XML 1.0 cannot hold is `validation`.

**Names as text are in the order of their UTF-16 code units** (the paths of `files`, the names of `shapes`): the
order JavaScript's and .NET's plain string comparison gives. It differs from the order of the UTF-8 bytes only where
a character outside the Basic Multilingual Plane meets one from U+E000 on.

- **`select`** names the columns to return. A row then has those columns only. A name that is not a column, and a
  column named twice, are `validation` errors (spec 9.5), also where no row matches: `select-a-column-twice` in `plain`
  and `query`, two cases of `query` where no row matches and the last row is asked for first, and three cases of
  `merged` (a column twice, a masked column twice, and a table with no masked column).
- **`offset`** and **`limit`** count the rows that match, after deleted rows are left out.
- **`reverse: true`** gives the last row first; `offset` and `limit` then count from the end.
- **A row number** (`get`) counts every row ever written, deleted ones included. Asking for a deleted row, or a
  number past the end, is a `validation` error.

### Publisher signatures (`verify-publisher`)

The file is not opened as a reader opens it: its publisher signature is verified as spec 6.9.8 says, and a file that
is not a valid file has a result too (`not-verified`), not an error. A case gives everything the reader holds, so
that nothing is built into a runner. Each path is a file under `spec/`, as in a `$ref`.

| Member of `do` | Meaning |
|---|---|
| `roots` | The root certificates the reader trusts (spec 6.9.4), DER files. `[]`: it trusts none. Readers have their roots built in, so an implementation needs a way, for its tests only, to be given these |
| `arc` | The arc of the certifier's object identifiers (spec 6.9.4): `2.999.1` for the test certificates, whose identifiers are `.1` to `.6` under it |
| `at` | The time of reading, `YYYY-MM-DDTHH:MM:SS.mmmZ`. Every case has the time `fixtures/publisher/expected.json` gives (`verifyAt`) |
| `revocationList` | A revocation list the reader holds (spec 6.9.5): a file with a compact JWS. Left out: it holds none |
| `statusAnswer` | An online status answer the reader asked for: `file` (a compact JWS) and `nonce`, the nonce it asked with. Left out: it asked for none |

White space around the text of a JWS file is not part of it. The case's `open` gives the `key` (a master key, an
owner key or an access key) or the `password` the reader has for the file. It is used for one thing, reading the
facts of an encrypted file (spec 6.9.3): a key or a password that does not open the file leaves the facts unread and
is not an error. Text that is not a key at all (a mistyped one) is a `key` error.

`publisher` always has every member below; one with nothing to show is `null` (`cosigners`: `[]`).

| Member | Meaning |
|---|---|
| `status` | `certified`, `signed`, `changed`, `withdrawn`, `superseded`, `invalid`, `none` (no publisher signature) or `not-verified` (not a valid file) |
| `reason` | For `changed`: `digest` or `coverage`. For `invalid`: `block`, `algorithms`, `signature`, `chain`, `timestamp`, `log`, `revoked` or `facts`. For `not-verified`: `not-a-valid-file`. Else `null` |
| `name`, `organization`, `registration`, `country`, `domain`, `kind` | The publisher, from its certificate (spec 6.9.4): commonName, organizationName, organizationIdentifier, countryName, the first dNSName, and `company` or `individual` |
| `code`, `documentKind`, `credential`, `signedAt` | From the signed document (spec 6.9.3, 6.9.6): its code, its kind, the credential that signed, and the time the signer claims |
| `timestamp` | The time the publisher signature's timestamp proves (spec 6.9.5) |
| `cosigners` | Each co-signer, in the block's order, with the six members of the publisher's identity |
| `facts` | The signed facts, an object of text values; `null` when the file has none, or is encrypted and nothing given reads it |
| `factsNeedKey` | The file is encrypted, so its facts need its key or password |
| `statusAnswer` | The status stored in the block, when it verifies: `status` (`valid`, `revoked`, `withdrawn` or `superseded`) and `from` |
| `checkedAt` | How fresh the revocation check is: the time of the newest statement used about the publisher's certificate (the stored status, the list, the online answer) |

Times are `YYYY-MM-DDTHH:MM:SS.mmmZ`, as a `datetime` is: a runner writes each time its library gives in that form, and a
library that cut a time to the second fails the cases whose times have milliseconds (`signed-milliseconds`,
`superseded-milliseconds`). Only `certified`, `withdrawn` and `superseded` show
anything: with every other status, each member but `status` and `reason` is `null`, `[]` or `false` (spec
6.9.8: a reader must not show a name, a code or facts from a signature it does not trust).

The results of `cases/signed/vectors.json` are those of `fixtures/publisher/expected.json`, which was written with
the files by a verifier of its own: `make-conformance.mjs` fails if a result is not what that file says.

### What `describe` gives

| Member | Meaning |
|---|---|
| `tables` | The names of the file's tables, in order. A file with one unnamed table gives `[""]` |
| `table` | The name of the table described |
| `columns` | Each column in order: `name`, `type`, `nullable`, and for a list its `item`, for an object its `fields` |
| `indexes` | Each index as `column:kind`, sorted as text |
| `sortedBy` | The table's sort columns (spec 6.7); `[]` when it has none |
| `sort` | Given only when a key of the table's order compares text another way (spec 6.7): every key, as `{column, nocase, natural}` with both flags `true` or `false`. `sortedBy` then holds the plain keys before the first such key |
| `columns` with an access key | Only the columns of the groups the key was granted (spec 7.6.6) |
| `indexes` with an access key | `[]`: only the owner has the indexes (spec 7.6.5) |
| `rowCount` | The rows the key may see, deleted rows left out |
| `metadata` | The file's metadata (spec 6.6) |
| `readerFeatures`, `writerFeatures` | The header's feature lists (spec 12), sorted as text |
| `encrypted` | `true` when the file needs a key or a password |

Only the members a case lists are compared. A case leaves one out when it depends on which release wrote the file:
a table sorted by a column has no sorted index on that column when written since 1.2.0, and has one when written
before (spec 6.7), and both files are right.

## Writing

A case of the `write` level has no `files` and no `do`. Its `write` says what to write, and then either:

- `checks`: the file is written, and each check is a read of it in the form of the other levels, a `do` and its
  `expect` (with `table` for a file of several tables), as above; or
- `expect`: `{ "error": "validation" }`, the writer refuses what it was given, and no file is left.

```json
{
  "id": "write/order/sorted-by",
  "spec": ["6.7"],
  "write": {
    "columns": [{ "name": "country", "type": "string", "nullable": false }, { "name": "people", "type": "int" }],
    "rows": [{ "country": "BW", "people": "100" }, { "country": "NA", "people": "100" }],
    "sortedBy": ["country"]
  },
  "checks": [{ "do": { "op": "describe" }, "expect": { "describe": { "sortedBy": ["country"] } } }]
}
```

| Member of `write` | Meaning |
|---|---|
| `columns` | The columns, in order: `name`, `type`, and when wanted `nullable` (`true` when left out), `description`, `attributes`, `index` (the indexes to build on it, `sorted` and `trigram`), and for a list its `item`, for an object its `fields` |
| `rows` | The rows, each an object by column name in the form of "Values" below. A name left out is null |
| `sortedBy` | The table's order (spec 6.7): each key a column's name, or `{ column, nocase, natural }` for text compared another way |
| `tables` | In place of `columns`, `rows` and `sortedBy`: several tables, each with its `name` and those three, written in the order given |
| `chunkRows` | The most rows in a chunk. Left out: the writer's own choice |
| `codec` | `deflate` or `none`. Left out: the writer's own choice. No read shows the codec: a writer that compresses anyway still passes |
| `metadata` | The file's metadata (spec 6.6) |

`columns`, `rows` and `metadata` may be references (`$ref`), as rows in `expect` are.

**How a writer is proven.** Two writers never write the same bytes, so no file is compared with another. An
implementation writes each case and reads it back with its own reader; then the JavaScript and .NET libraries read
its files. With `JAZMIN_WRITTEN` set to a folder, each library's tests write the cases into a folder of their own in
it (`js`, `dotnet`, `rust`, `python`), and the JavaScript and .NET tests run every case's checks on every other
folder there; a case with no file in a folder fails. CI does this in the job "Core writes, JavaScript and .NET read":
the core writes, then JavaScript (reading the core's files), then .NET (reading both).

## Sequences

Most faults in who reads or changes what do not show in a file that was written once. They show after the second
or third change: a grant given again, settings narrowed and widened, an append after an update. A case of the
`sequences` level is such a history, and every implementation that writes must leave the same file at its end.

A case has `write` (a shared file), `steps` (the owner's changes, in order; `[]` for none) and `checks`. Each check
has `open` with the key to read the file with, a `do` and its `expect`, as in the other levels.

```json
{
  "id": "sequences/limits/settings-narrowed-then-widened",
  "spec": ["7.9.1"],
  "write": {
    "columns": [{ "name": "ack", "type": "string", "nullable": false }, { "name": "ward", "type": "string", "nullable": false }, { "name": "ackNote", "type": "string" }],
    "rows": [{ "ack": "A-1", "ward": "W1" }],
    "key": { "$ref": "fixtures/keys.json#/key" },
    "access": { "partitionBy": "ward", "grants": [{ "key": { "$ref": "fixtures/keys.json#/sally" }, "edit": { "columns": ["ackNote"], "delete": false } }] },
    "edit": { "key": ["ack"], "columns": ["ward", "ackNote"], "delete": true }
  },
  "steps": [
    { "update": { "edit": { "key": ["ack"], "columns": ["ackNote"] } } },
    { "update": { "edit": { "key": ["ack"], "columns": ["ward", "ackNote"], "delete": true } } }
  ],
  "checks": [
    { "open": { "key": { "$ref": "fixtures/keys.json#/sally" } }, "do": { "op": "send", "delete": [{ "ack": "A-1" }] }, "expect": { "error": "validation" } }
  ]
}
```

| Member of `write` | Meaning |
|---|---|
| `columns`, `rows` | As in "Writing". A column may have `mask` (below, "Masks") |
| `key` | The owner key the file is written with, and every step is done with |
| `access` | `partitionBy`, the column whose values are the partitions (spec 7.6.2), `grants`, and `columnGroups`: each group's name and its columns (spec 7.6.3). Left out: every column is in the group `*` |
| `locks` | The locks of masked columns (spec 6.8.1): each `id`, `password` and `iterations` |
| `edit` | What the document lets keys send back (spec 7.9): `key`, `columns`, `add`, `delete`. Left out: nothing |

A grant has `key` (an access key), `rows` (the partitions; left out: all), `columns` (the column groups; left out:
all), `label`, `expires` (a time, as "Values" writes one), and `edit`, the key's limit (spec 7.9.1): `columns`,
`add`, `delete`, each when wanted. An `edit` of `{}` is no limit: it takes a limit away. A grant with no `edit`,
given to a key that has a limit, keeps the limit.

**Masks.** A mask (spec 7.6.8) has `lock` (the `id` of one of the file's locks), `show` and `rows`. `show` is what
a masked value shows: left out or `"none"`, nothing of it; `{ "last": 2 }`, its last characters;
`{ "first": 1, "last": 2 }`, its first and last; `{ "keepFormat": true, "last": 4 }`, its form and its last
characters; `{ "column": name }`, a column the owner fills. `rows` is a filter (spec 9): the rows that are masked;
left out, every row. A column of `write` has its mask as `mask`; an `update` step gives, changes and takes away
masks with `masks`.

A change of masks changes the column groups a grant names, and nothing else of it (spec 7.6.8, "Changing masks"). So
the cases of `masks.json` give two keys a limit each and one of them a label and an expiry, change the masks every
way there is (a column masked; a mask taken away; what it shows, or the rows it covers, changed; each for a mask
that shows nothing, one that shows part of a value and one of some rows), and then check what each key was granted
(`access`), what it may send back (`send`), what it reads with the lock closed and open (`rows`, `merged`,
`masked`, `locks`) and what the file says it needs (`describe`). A library that makes a grant again member by
member, and leaves one out, fails here.

| Step | Members | Meaning |
|---|---|---|
| `update` | `insert` (rows), `delete` (a filter, spec 9), `grants`, `revoke` (access keys), `edit` (the document's settings anew; `null` for none), `masks` (by column: a mask to give it or to have in place of the one it has; `null` takes its mask away), `addFiles` (stored files to add or replace, spec 6.8), `removeFiles` (paths), `locks` (a new password for a lock, keeping its count, spec 6.8.1), `expect` | The file is written again (spec 11.1) |
| `append` | `insert` (rows), `grants`, `addFiles`, `removeFiles`, `expect` | The file is appended to (spec 11.2) |
| `change` | `id`, `key` (an access key), `update`, `add`, `delete` (rows, as the `send` operation takes them) | A change file (spec 7.9) is made with the key, from the file as it is at this step, and kept under `id`. The file is not changed |
| `apply` | `change` (the `id` of a change file made earlier), `overwrite` (`true`: rows that changed since the sender's copy are changed too), `expect` | The owner applies the change file to the file as it is now |
| `hold` | `text` | The runner itself makes `<file>.lock` beside the file, failing if it is there, and writes the UTF-8 of `text` into it: another writer is at work (spec 11.2). The library does not do this |
| `release` | none (`{}`) | The runner removes `<file>.lock`; it must still be there, holding the bytes `hold` wrote (no library touched a lock it did not make). The library does not do this |

An `apply` step's `expect` is what applying gave: `updated`, `added` and `deleted` (rows), `conflicts` (changes
held: the row changed since the sender's copy, an added row's key is there, or the row is gone) and `refused`
(changes the settings, the sender's grant or its limit do not allow now). Or it is `{ "error": kind }`: nothing of the
change file was applied, the file is as it was, and the steps go on. A change file is judged by the file as it is when
it is applied, not as it was when the change file was made: that is why a case makes one, changes the file, and
applies it afterwards.

An `append` or `update` step's `expect`, when it has one, is a refusal: `{ "error": kind }` (the writer refuses it, e.g.
an append that narrows a key's grant) or `{ "refused": "another-writer" }` (a `hold` is in force, spec 11.2; any error
passes, so a runner need not agree on a kind). An `apply` step's `expect` may also be `{ "refused": "another-writer" }`.
Either way the file is left byte for byte as it was, nothing of a writer's own is beside it (no half-written temp file),
and a lock a `hold` made is kept with the bytes it was given. A `change` step is never refused, and a step with no
`expect` must succeed: a case whose step fails unexpectedly, fails. A check is `describe` (compared by the members it lists), `rows`,
`find`, `count`, `get`, `send`, `access`, `masked`, `locks` or `merged`; a key that no longer opens the file gives
`{ "error": "key" }`. A check's `open` may have `unlock` (above, "Locks"): a lock that the key sees nothing of (it was
granted no masked column of it, or the last mask of it was taken away) is not one it can open, a `validation` error.

A row that a step inserts has the table's columns as `write` gives them. A table with a masked column may have more
(the column of what a mask shows, the column of the values that are not masked): the row leaves them empty, and
the writer fills them by the mask's rule.

**How it is proven.** As the `write` level: each implementation writes the file, does the steps and runs the checks
with its own reader; with `JAZMIN_WRITTEN` set, the file it is left with is kept, and the JavaScript and .NET
libraries run the same checks on every implementation's file. An implementation with no call for a step (it cannot
append, say) does not pass the level.

## Results

Exactly one of these is in `expect`:

| `expect` | The case passes when |
|---|---|
| a result (`rows`, `row`, `count`, `describe`, `verify`, `files`, `file`, `bytes`, `publisher` and the others above, or `{}`) | The operation gives exactly this |
| `{ "error": "<kind>" }` | Opening the file or the operation is refused with an error of this kind |
| `{ "errorIfAny": "<kind>" }` | The operation ends without an error, **or** is refused with an error of this kind. Any other error, a hang or a crash fails the case. Used for damaged files that a reader may or may not notice (below) |

**Kinds of error.** Only the kind is compared, never the wording.

| Kind | Meaning | JavaScript | .NET |
|---|---|---|---|
| `format` | The file is damaged or is not a JAZMIN file | `JazminFormatError` | `JazminFormatException` |
| `key` | No key, the wrong key or the wrong kind of key | `JazminKeyError` | `JazminKeyException` |
| `validation` | The request is wrong: an unknown column, table or operator, a row number out of range, a path the file does not have. With an access key, a column the key cannot see is an unknown column, and an embedded file it was not granted is a path the file does not have | `JazminValidationError` | `JazminValidationException` |
| `unlock-required` | The key is an online key and no unlock token was given (spec 7.7) | `JazminUnlockRequiredError` | `JazminUnlockRequiredException` |
| `access-expired` | The key has expired, or the clock is more than five minutes behind the time the file was written (spec 7.7) | `JazminAccessExpiredError` | `JazminAccessExpiredException` |
| `file-locked` | The embedded file is behind a lock that was not opened (spec 6.8.1) | `JazminFileLockedError` | `JazminFileLockedException` |

`unlock-required`, `access-expired` and `file-locked` are kinds of their own, not `key`, though each library's
error for them is also a key error. An unlock token that is mistyped, or is another file's or another lock's, is
`key`, and so is a wrong password of a lock. A lock that the key does not see, and a lock given less than it
needs (a token without the password), are `validation`. The levels to come add `submission-rejected`.

**The clock.** A key that expires is checked against the current time (spec 7.7). A case that gives `open.now`
(`YYYY-MM-DDTHH:MM:SS.mmmZ`) is run as at that time: an implementation needs a way to be given the time, as the
libraries have (`now`, `Now`). Without it the time of the run is used; the fixtures' keys expire in 2099. A runner
keeps no last-seen record: the suite only reads.

**Nothing in a result depends on the bytes of a file.** Two writers never produce the same bytes (nonces and salts
are random, compressors differ), so sizes, offsets and section counts are never expected.

## Values

Rows are objects, one member per column. Members are compared by name: their order does not matter (the order of
columns is checked by `describe`). Numbers are compared by value.

| Type | In a case | Why |
|---|---|---|
| `int` | A string of digits: `"360"`, `"-7"` | Values beyond 2^53 survive every JSON parser |
| `decimal` | A string, the canonical text of spec 5.1: `"250.50"` | The scale is part of the value |
| `float` | A JSON number; `"NaN"`, `"Infinity"`, `"-Infinity"` as strings | JSON has no such numbers |
| `datetime` | `"YYYY-MM-DDTHH:mm:ss.sssZ"` | Spec 10.1 |
| `binary` | base64, with padding | Spec 10.1 |
| `bool`, `string` | As JSON | |
| `json` | The value as it is | |
| `list` | An array of its items, each in the form of the item's type | |
| `object` | An object with **every** field, each in the form of its type | |
| null | `null` | |

This is the JSON mapping of spec 10.1 with one change: an `int` and a `decimal` are strings, not numbers.

## Damaged files

`cases/plain/damaged.json` reads everything in each file of `fixtures/damaged` (`read-all`). Each of these files once
made a reader fail in the wrong way. Spec 11 says what must happen: a format error, never a crash, a hang, an
over-read or another kind of error.

- Where the damage is met by reading every row, the case expects `{ "error": "format" }`.
- Where it is not (the damage sits in an index or in statistics that a plain read does not use), the case expects
  `{ "errorIfAny": "format" }`: a reader that notices and a reader that does not are both right.

## Files whose chunk map is wrong

`cases/shared/chunk-map.json` reads the files of `fixtures/chunk-map`. Each holds the rows of
`fixtures/js-many-partitions-access.jzm` and an owner's chunk map (spec 7.6.5) that is wrong in one way:

| File | Its map |
|---|---|
| `wrong-partition.jzm` | Names each chunk of the first write in another chunk's partition |
| `wrong-rows.jzm` | Has the right number of chunks and rows, with each odd chunk's rows counted in the chunk before it |
| `shifted-rows.jzm` | Counts chunk 20 a row too many and chunk 80 a row too few: chunks 21 to 79 have their true partition and row count, and a first row one too high |
| `short.jzm` | Does not cover the table: the last chunk is missing |
| `long.jzm` | Covers one chunk more than the table has |
| `unknown-partition.jzm` | Names one chunk (the row with id 42) in a partition the table does not have |
| `unlisted-partition.jzm` | Names the last appended chunk in a partition its section does not list |

Every other section is what a writer writes, so the files are signed and open. The map only says where to look: each
case lists the files whose map is right first, and expects the same result from all of them. The table is partitioned
by `id`, so a filter on `id` names its partitions and needs no map; the cases that make an owner use the map look
rows up by another indexed column (`name`, `joined`, `country`) or by row number. An access key never reads the map.

The files are written by `js/scripts/make-chunk-map-fixtures.mjs` (with `--check`: checks the ones that are there).

## Adding an implementation

1. Read the case files with your language's JSON parser. Resolve each `$ref`.
2. For each case and each of its `files`: open the file, do the operation, put the result in the forms above, and
   compare it with `expect`. Map your library's errors to the kinds.
3. A case with an `op` your runner does not know fails: do not skip it. Nor a step of a `sequences` case.
4. Say in your README which levels you pass.

The existing runners are short and can be used as a model: `js/test/conformance-helpers.js` (about 150 lines),
`dotnet/tests/Jazmin.Tests/ConformanceTests.cs` and, for an implementation that does not pass every level yet,
`rust/jazmin/tests/conformance.rs` and `python/tests/test_conformance.py`.

## Where the expected results come from

A result is in the suite only when the JavaScript and .NET libraries each give it:

- `js/scripts/make-conformance.mjs` lists the cases and writes each `expect` from the JavaScript library.
- It fails if two files of one case give different results, or if rows differ from the data the fixtures were
  written from (`fixtures/dataset.json`, `fixtures/nested-filters.json`).
- The .NET tests then run the written files unchanged. A case the .NET library answers differently fails the build.

Where the two libraries disagree, the specification decides. Where the specification does not say, that is a gap in
it, to be closed in `docs/rfc`.

## Changing the suite

Edit the list in `js/scripts/make-conformance.mjs`, then in `js/`:

```bash
node scripts/make-conformance.mjs           # writes cases/ and rows/
node scripts/make-conformance.mjs --check   # fails if a file would change (npm test runs this)
```

Both commands also check every case file against `case.schema.json` (with a JSON Schema validator kept as a
development dependency of `js/`, not of the library) and fail if one does not match, so the schema is held in step
with the cases. Add a case's new member to the schema in the same change.

Then run `npm test` and `dotnet test`. Do not edit the files under `cases/` and `rows/` by hand.

## Not in the suite

Speed, memory and how many bytes a query reads (the benchmarks check those for the two libraries); the shape of each
library's API; writing files (to come); the viewer.
