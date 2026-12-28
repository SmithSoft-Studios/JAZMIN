# jazmin (Rust)

Reads, writes and updates [JAZMIN](https://jazmin.smithsoft.co.za/) files: a compact, indexed, optionally encrypted file format
for tables of data. This crate is the shared core for the languages that come after JavaScript and .NET (the plan:
[docs/design/more-languages.md](../../docs/design/more-languages.md)).

**Version 0.1 reads files with no key, files encrypted with a key or a password, and files shared with access
keys.** It writes files with no key, files encrypted with a key or a password, and files shared with access
keys, keys that expire and online keys among them: one table or several, lists and objects, indexes and a sort
order, embedded files with their locks, masked columns and saved export shapes ([Writing](#writing)). It updates
files that are not shared ([Updating](#updating)) and appends to them ([Appending](#appending)); change files are not
written yet. It is not published yet; `jazmin` 0.0.0 on crates.io is an empty
placeholder that holds the name.

## What it passes

The format has a conformance suite, [spec/conformance](../../spec/conformance/README.md): cases that any
implementation runs against the shared fixtures.

| Level | Cases | This crate |
|---|---|---|
| `plain`: files with no key, damaged files included | 72 | **passes all** |
| `query`: every filter operator | 151 | **passes all** |
| `encrypted`: a key or a password | 25 | **passes all** |
| `shared` (the first part): access-controlled files, by their owner key and by access keys, online keys and keys that expire, masked columns, an owner's chunk map that is wrong | 160 | **passes all** |
| `files` (the first part): embedded files, listed and read whole or in part; package settings, actions and saved shapes; an export shape run to JSON and to XML, with links; files behind locks | 227 | **passes all** |
| `signed`: publisher signatures (spec 6.9), with the test PKI's roots, revocation lists and status answers | 83 | **passes all** |
| `write`: files written from each case's rows and options — with no key, with a key or a password, and with stored files — read back, and read by the JavaScript and .NET libraries in CI | 29 | **passes all** |

What this version does not handle is refused with an error that says so (`Error::Unsupported`), never answered
wrongly.

**A file shared with access keys** (spec 7.6) opens with its owner key (`jzk1-...`) or an access key (`jza1-...`),
given the same way. Before anything is read, the file's signature is checked, and that it was signed by the owner of
the key it is opened with: a file that someone else wrote or changed is refused. An access key then reads the rows and
columns it was granted and nothing else: the table has its columns only, `row_count` is its rows, a filter on a column
it cannot see is an unknown column, and a row of another key's by its number is `Error::Key`. Every section read is
checked against its digest. The indexes are the owner's alone, so an access key's filters use chunk statistics.
`verify()` is for the owner key: it checks the signature and every section.

A key that expires (spec 7.7) is refused after its time, and when the computer's clock is more than five minutes
behind the time the file was written (`Error::AccessExpired`). `OpenOptions::now` gives the time to check against
instead of the system clock. An online key opens the file with its unlock token for that file,
`OpenOptions::unlock_token` (`jzu1-...`, from the owner's key service); without one it gives
`Error::UnlockRequired`, and a token that is mistyped or is another file's is `Error::Key`. A key that expires keeps a record of when it last opened the file (spec 7.7, check 3), in the folder the
JavaScript and .NET libraries use (`%LOCALAPPDATA%\Jazmin\access-state` on Windows, `~/.jazmin/access-state`
elsewhere), so the three share it: a clock set back by more than five minutes since then, or a record that was
changed, is `Error::AccessExpired`. `OpenOptions::access_state` gives another folder (`AccessState::Directory`) or
keeps no record (`AccessState::Off`).

With the owner key, a lookup that an index narrows, and `Table::get`, read the chunk directories of the partitions
that hold their rows, which the owner's chunk map names (spec 7.6.5), and no statistics. The directories read are
checked against the map; every partition is read when they differ, when the file has no map, for a filter no index
narrows, and once lookups have read half as many directories as the table has partitions (they are then read once
and kept). One row by its id from 250,000 rows in 1,000 partitions, the file opened each time: 1.8 to 2.4 ms, where
reading every partition took 8.6 to 8.9 ms.

Opening a table costs in step with its partitions, not with the square of their number: the partitions the
header, the partition table and the appends name are sorted once to find those named again, a key slot's names
are sorted to check that none is repeated, and an access key's partitions are found by halving a sorted list.
With the owner key, opening the table of a file with 10,000 partitions takes 2.4 ms (it took 84 ms), with 1,000
partitions 0.20 ms (1.07 ms); the file opened and one row read by its id, through Python: 4.6 ms (72 ms) and 0.77
to 0.80 ms (1.5 ms). With an access key that holds 5,000 of 10,000 partitions, opening the file takes 3.2 ms (45
ms) and its table 11 ms (112 ms). What still grows with the partitions is in docs/TASKS.md, H-35.

**Masked columns** (spec 7.6.8): a key that was granted a masked column is told it is there, and reads it only
once its lock is opened. `table.masked()` lists them: the column, its type as text, its column group, its lock,
the columns that hold what its values show (`shown`) and its values in the rows that are not masked
(`unmasked`), and `at`, its place among the columns. Until then it is not among `table.columns()` and rows do
not have it; the shown and unmasked columns are ordinary columns. `reader.unlock(id, password, unlock_token)`
opens the lock, as for a file behind a lock (below): a table taken after that with `reader.table(...)` has the
column, and a `Table` taken before keeps the columns it had. `reader.locks()` lists these locks with those of
the files. The owner key reads every column. Not done: one merged column that gives each row's value or what
it shows, as the JavaScript and .NET libraries can; a caller puts the three columns together.

**Embedded files** (spec 6.8): `reader.files()` lists the files the key sees (path, media type, size, SHA-256);
`read_file(path)` gives one whole, checked against its SHA-256; `read_file_range(path, start, end)` gives a part
and reads only the blocks that hold it. In an access-controlled file a key sees the files with no group and those
of the groups it was granted; any other file is, to that key, a path that is not there (`Error::Validation`), and
each block is checked against its digest. `verify()` checks every embedded file's blocks.

`reader.package()` gives the file's package settings, a JSON object as the file holds it (settings stored as
`editByKey`, spec 7.9.1, are given as `edit`), or `None`. Each file in `reader.files()` has `actions`: what viewers
may do with it, as a reader takes them (the actions it knows, of the right types; page settings it does not know
count as allowed; a file seen through two file groups may do what either allows).

`reader.shapes()` lists the saved export shapes the key can use, in the order of their names (`SavedShape`: name,
description, default, table, shape). A shape that uses a column the key cannot see, in the table it reads or one it
links to, is left out: each is checked as spec 10.4 checks a shape.

**An export shape is run to JSON** (spec 10.4). `table.write_shape_json(&shape, &ShapeOptions::default(), &mut out)`
writes the JSON of a shape to anything that takes bytes; `table.shape_json` gives it as a `String`, and
`reader.saved_shape_json(name, &options)` runs a saved shape on the table it was saved for. `ShapeOptions` has a
`filter` for the rows the shape is given, and `pretty`. The shape is checked first: a mistake is
`Error::Validation` with its place, and no row is read. The text is the JavaScript library's, character for
character: numbers are exact (an int of any size, a decimal with its digits, a float with the shortest digits).
A list in file order is written as its rows are read, one chunk in memory at a time; a sorted list with a limit
keeps only the rows that can still be among the first; a group keeps its totals and the rows its own lists read.
A sorted list without a limit keeps its rows until the last is read. See `examples/shape_json.rs`.

**The same shape as XML** (spec 10.3, 10.4): `table.write_shape_xml(&shape, &options, "export", &mut out)`,
`table.shape_xml` and `reader.saved_shape_xml`, each with the root element's name. An object's members are child
elements, a list is an element whose items are child elements (`item`, or the list's `$xmlItem`), other values
are text; a null, a float that is not finite and a `$one` that links no row are left out. A name that is not an
XML name is written as `<field name="...">`. A value or a name with a character XML 1.0 cannot hold is
`Error::Validation`; what was written before it is of no use. The text is the JavaScript library's, character
for character, one element to a line.

**A shape links to the file's other tables** (`$from` with `$on`; spec 10.4, "Links"). The linked table is read
once, before the first row is written, with the same key: an access key links only the rows and columns it was
granted. By the values it is linked on, a link keeps what it can still write: for `$one` without lists, the first
row and the totals; for a list with a limit and no groups, that many rows (the first ones in the list's order);
otherwise every linked row, of the columns the link uses.

**Files behind locks** (spec 6.8.1): in an access-controlled file a stored file can be behind a lock, opened by
a password, by an unlock token from the owner's key service (`jzf1-...`), or by both. `reader.locks()` lists the
locks of the files the key sees, each file names its `lock`, and `reader.unlock(id, password, unlock_token)`
opens one for as long as the file is open, in every copy of the reader. Until then reading the file is
`Error::FileLocked`. A wrong password or token is `Error::Key`; a lock the key does not see, or one given less
than it needs, `Error::Validation`. The owner key opens every lock. A password lock can be guessed by whoever
has the file and a key that sees the locked file, as fast as PBKDF2 allows; an online lock cannot.

Not done yet: a whole file is given in memory, not as a stream.

**A filter reads only the chunks that may hold its rows.** Each chunk of a table keeps the lowest and highest value
and the number of nulls of every column (spec 6.4). A chunk whose figures show that no row can match is passed over
without being read, and one whose figures show that every row matches is counted, or passed over for an offset,
without being read.

**A sorted index finds the rows of a value** (spec 8.1): `eq`, `in`, the ranges, `startsWith` and `isNull` on a column
that has one. Only the index's directory and the pages that can hold the values are read, and then only the chunks
with rows the index named. Lookups are chosen by cost, as the other libraries choose them: a lookup is made when it
reads less than the chunks it would save, and the conditions of an `and` are narrowed cheapest first. A count that
one lookup answers exactly reads no chunk at all.

**A trigram index finds text inside a value** (spec 8.2): `contains` and `icontains` on a column that has one, for
text of three characters or more (`icontains` only for ASCII text, which is all the index folds). The index is one
section; a search walks it once and keeps only the row ids it needs. Text that is common (in over a quarter of the
rows, all through the table) is searched for by reading the chunks, which is then cheaper.

Every row that is read is still checked against the whole filter. This version does not use the statistics of the
fields inside lists and objects.

## Use

```rust
use jazmin::{Json, OpenOptions, Query, Reader};

let reader = Reader::open_path("people.jzm")?;
let table = reader.table(None)?; // the first table; Some("name") for another
println!("{} rows", table.row_count());

// A page of rows, in memory.
let page = table.rows(&Query { select: Some(vec!["id".into(), "name".into()]), limit: Some(10), ..Query::default() })?;

// Every row of a large table, one chunk in memory at a time.
table.for_each_row(&Query::default(), |row| { /* ... */ })?;

// The same, for a caller that pulls rows (an iterator in another language): the rows of one chunk at a time.
let mut cursor = table.cursor(&Query::default())?;
while let Some(rows) = table.next_rows(&mut cursor)? { /* ... */ }

// A filter (spec 9), as JSON: the same language as the JavaScript and .NET libraries.
let filter = Json::parse(r#"{"country":"ZA","or":[{"name":{"icontains":"smith"}},{"score":{"gt":80}}]}"#);
let how_many = table.count(filter.as_ref())?;
let found = table.rows(&Query { filter, ..Query::default() })?;

// A file with a key ("jzk1-...") or a password. The wrong one, or none, is Error::Key.
let secret = Reader::open_path_with("secret.jzm", &OpenOptions::key(key_text))?;
let locked = Reader::open_path_with("locked.jzm", &OpenOptions::password("correct horse"))?;

let row = table.get(250)?;  // one row by its number
reader.verify()?;           // every section of the file, not only those that were read
```

`examples/read_all.rs` is a complete program: `cargo run --release --example read_all -- people.jzm`.

## Writing

```rust
use jazmin::{Column, Type, Value, WriteOptions, Writer};

let column = |name: &str, column_type, nullable| Column {
    name: name.into(), column_type, nullable, description: None, attributes: None, item: None, fields: Vec::new(),
};
let columns = vec![column("id", Type::Int, false), column("name", Type::String, true)];
let file = std::io::BufWriter::new(std::fs::File::create("people.jzm")?);
let mut writer = Writer::new(file, columns, &WriteOptions::default())?;
writer.write_row(vec![Value::Int(1), Value::String("Thandi".into())])?;
writer.write_row(vec![Value::Int(2), Value::Null])?;
writer.finish()?;        // a file that was not finished is not a JAZMIN file
```

A `Writer` writes to anything that is `std::io::Write`, front to back: it never goes back in what it wrote. A row is
one value for each column; a value that is not of its column's type, or a null where the column allows none, is
`Error::Validation`, names the column, and leaves the row out. Rows are kept by column until a chunk is full
(`chunk_rows`, 4,096, or about `chunk_bytes`, 1 MB), so one chunk is in memory, however many rows are written. Each
column of a chunk is then written the way the specification allows that takes the fewest bytes: numbers that run as
differences, floats with few digits as scaled integers, text that repeats as a dictionary, booleans as bits; and
each chunk's nulls, least and greatest value go in the statistics that let a reader pass over it. Sections are
compressed with DEFLATE (`Codec::Deflate`, `level` 6) unless that makes them no smaller.

A column may be a list or an object (spec 5.4): a `Column` of `Type::List` with its `item`, or of `Type::Object`
with its `fields`, to 64 levels below the column. Their values are `Value::List` (the items) and `Value::Object`
(a value for each field, in the fields' order):

```rust
let tags = Column { item: Some(Box::new(column("item", Type::String, true))), ..column("tags", Type::List, true) };
let head = Column { fields: vec![column("name", Type::String, false), tags], ..column("head", Type::Object, true) };
let mut writer = Writer::new(file, vec![column("id", Type::Int, false), head], &WriteOptions::default())?;
writer.write_row(vec![
    Value::Int(1),
    Value::Object(vec![Value::String("Thandi".into()), Value::List(vec![Value::String("lead".into())])]),
])?;
```

The parts of a list or an object are kept in streams of their own, each encoded as a column of its type is, and
the statistics of each part (the leaves of spec 6.4) are written, so that the JavaScript and .NET readers pass
over chunks for a filter on a field inside. A value that is not as its column says names where: `Column
'head.tags[]': the value is not a string`. A file with such a column lists the reader feature `nested-columns`.

A table may have indexes (spec 8) and declare the order its rows come in (spec 6.7):

```rust
use jazmin::Index;

let options = WriteOptions {
    indexes: vec![
        Index { column: "country".into(), kind: "sorted".into() },   // equal to, one of, ranges, null
        Index { column: "name".into(), kind: "trigram".into() },     // text inside the name
    ],
    sorted_by: vec!["id".into()],
    ..WriteOptions::default()
};
```

A `sorted` index is for a column that has an order (bool, int, float, decimal, string, datetime) and a `trigram`
index for a string column; another column, or another kind, is `Error::Validation`. With `sorted_by`, a row that
comes before the row before it (nulls first, then the order of spec 5.2) is refused: `Row 7 is out of order for
sorted_by [group, amount]`. A sorted index on the first column of the order is not written, because readers find
its values from the chunks' statistics. The indexes are built in memory while the rows are written and written
when the file is finished: about 16 bytes for each row and sorted index, each distinct text of a text column
once, and a trigram index at about its size in the file (TASKS H-42).

A file may hold several tables (spec 6.2), each with a name, its columns, and its own indexes and sort order:

```rust
use jazmin::WriteTable;

let tables = vec![
    WriteTable { name: "people".into(), columns: people_columns, ..WriteTable::default() },
    WriteTable { name: "countries".into(), columns: country_columns, sorted_by: vec!["country".into()], ..WriteTable::default() },
];
let mut writer = Writer::with_tables(file, tables, &WriteOptions::default())?;
writer.write_row(person)?;              // rows go to the first table
writer.start_table("countries")?;       // and from here to this one
writer.write_row(country)?;
writer.finish()?;
```

Tables are written in any order, each once: starting another ends the one rows went to. The file lists them in the
order they were declared, and a table that is never started is written with no rows. `writer.table()` is the name
of the table rows go to, and `columns()` and `row_count()` are that table's. What is wrong in a table is refused
before anything is written, and says which: `Table 'countries': sorted_by: unknown column 'nowhere'`. A reader
opens a table by name (`reader.table(Some("countries"))`), and the first when none is named.

A file is encrypted with a key or with a password (spec 7.2 to 7.5):

```rust
let key = jazmin::generate_key()?;      // "jzk1-...": 32 random bytes and a checksum. Keep it as a password is kept.
let options = WriteOptions { key: Some(key.clone()), ..WriteOptions::default() };
// or: WriteOptions { password: Some(password), ..WriteOptions::default() }
let mut writer = Writer::new(file, columns, &options)?;
// ...
let reader = Reader::open_path_with("people.jzm", &jazmin::OpenOptions::key(key))?;
```

Every section of such a file is encrypted (AES-256-GCM), after it is compressed, with a key of its own, and the
file's id, the section's name and the start of its envelope are bound to it: a section that is changed, moved
or taken from another file does not open. Each file has a new id, a new salt and new keyring secrets, so two
files written with one key share no section key. Without the key nothing of the file is read: not its rows, its
column names, its metadata or its indexes. A password is turned into the key by PBKDF2-HMAC-SHA256 with the
file's salt, in `kdf_iterations` rounds: 600,000 when not given, and from 1,000 to 10,000,000 (opening the file
runs them again). `reader.password_iterations()` gives that count for a password file, and `None` for any other.
A key and a password together, an empty password, and a key whose text is mistyped (its
checksum shows it) are refused before anything is written. A key that is lost cannot be made again, and the file
with it is lost; a password is as strong as it is hard to guess.

A file is shared with access keys (spec 7.6): its owner reads all of it, and each access key the rows and the
columns it was granted, and nothing else.

```rust
use jazmin::{Access, ColumnGroup, Grant, Granted};

let owner = jazmin::generate_key()?;                    // "jzk1-...": the owner key
let bob = jazmin::generate_access_key(&owner)?;         // "jza1-...": a key to hand to one reader
let options = WriteOptions {
    key: Some(owner.clone()),
    access: Some(Access {
        partition_by: Some("country".into()),           // a row belongs to the partition its country names
        column_groups: vec![ColumnGroup { name: "pii".into(), columns: vec!["balance".into()] }],
        grants: vec![Grant {
            key: bob.clone(),
            rows: Granted::Named(vec!["ZA".into()]),    // or Granted::All
            columns: Granted::Named(vec!["*".into()]),  // the columns in no named group; not "pii"
            label: Some("Bob".into()),
            ..Grant::default()
        }],
    }),
    ..WriteOptions::default()
};
let mut writer = Writer::new(file, columns, &options)?;
```

A row belongs to the partition named by its value in the `partition_by` column (a string or an int column; a
null is the partition with the empty name), and a table with no such column is one partition, `*`. A chunk holds
rows of one partition, so **give the rows partition by partition**: each time the partition changes the writer
ends the chunk, and rows that come mixed make a chunk for every few rows; or set `WriteOptions::regroup`, which holds
rows back by partition and stores each partition's rows together, in the order the JavaScript and .NET writers keep
(200,000 rows in 100 partitions given mixed: 0.27 s, 30 MB and a file of 1.0 MB, against 5.4 s, 120 MB and 25 MB,
through Python). Columns in no named group are the
default group `*`. A grant names partitions and column groups, or takes all of either; a partition that is named
and has no rows in the file gives nothing. With `Writer::with_tables` each `WriteTable` has its own
`partition_by` and `column_groups`, and the names are the file's: a grant of `ZA` is of `ZA` in every table.

**Embedded files and saved shapes in a shared file** (spec 6.8) are seen by file group: a stored file or a shape
in the group `*` (none named) is for every key; one in a group named as a partition is for the keys granted
that partition (with `Granted::All`, every partition the file has); and `Grant::files` gives a key other
groups by name, or all of them with `Granted::All`. A key does not learn that a group it was not given exists.
Each group's directory is encrypted with a secret only that group's keys are given; a file in several groups is
stored once. Every key that sees a saved shape must see every column the shape uses: a shape that does not fit
a key that sees it is refused (`Error::Validation`, with the shape, the key's id and label, and the column),
when the writer is made for what is certain then, and by `finish` once the partitions the file has are known.

**Locked files** (spec 6.8.1): in a shared file, a stored file may also need a password, an unlock token from
your key service, or both, before a key that sees it can read it.

```rust
use jazmin::{generate_file_unlock_token, FileLock, Package, StoreFile};

let token = generate_file_unlock_token()?;                      // "jzf1-...": keep it, give it out from your key service
let options = WriteOptions {
    locks: vec![
        FileLock { password: Some("long passphrase".into()), ..FileLock::new("contracts") },
        FileLock { unlock_token: Some(token.clone()), ..FileLock::new("payroll") },
    ],
    package: Some(Package { key_service: Some("https://keys.example.com/jazmin".into()), ..Package::default() }),
    ..options
};
writer.add_file(&StoreFile { path: "pay/slips.pdf".into(), lock: Some("payroll".into()), ..StoreFile::default() }, &bytes)?;
```

- A key that sees a locked file lists it with its lock, and reads it after `Reader::unlock`. The owner key opens
  every lock. One lock may cover several files.
- An online lock's secret is not in the file: only its token opens it, so it cannot be guessed from the file.
  A password lock can be guessed offline by whoever has the file and a key that sees what it locks, as fast as
  PBKDF2 allows (`iterations`, 600,000 by default): give a long password. Write the file again with the same
  token and the tokens you gave out still open it.
- `key_service` (of a lock, else `Package::key_service`) is where viewers ask for the token (spec 6.8.2).
- Locks are refused in a file that is not shared: its one key or password would open them all.

What such a file holds (spec 7.6.3 to 7.6.5): two random secrets of its own, from which the key of every
partition and of every column group is derived; each chunk in a part for each column group, encrypted with a
key made from its partition's and its group's; a key slot for the owner and one for each grant, sealed with
that key, holding only the secrets that key was granted; the SHA-256 of every section beside whatever names
it; and the owner's signature (ECDSA P-256) over the key slots and the header, so that a reader refuses a file
that someone else wrote or changed. The names and types of the columns of a restricted group are in a section
only that group's key opens. The indexes are the owner's alone. Every file has new secrets, a new salt and a
new id: two files of one owner share no key, and the same partition has another id in each.

Refused before anything is written (`Error::Validation`, or `Error::Key` for a key whose text is mistyped): no
owner key, a password, or an access key as the owner key; a partition column that is not there, is not a
string or an int, or is in a named group; a column of the sort order in a named group; a group with a name that
is not 1 to 64 of `A-Z a-z 0-9 _ . -`, with no column, with a column that is not there or is in another group;
a grant with a key that is not an access key, that another owner key issued, that is there twice, or of a
column group no table has. The owner key and the access keys are not shown when the options are printed. The
owner key cannot be made again from the file: without it the file cannot be read whole or written again, and
whoever holds an access key keeps what it was granted in this file for good.

**A grant may be limited** (spec 7.7). `expires` is the time its key stops opening the file, in milliseconds
since 1970 UTC. `unlock_token` makes it an online grant: the key opens the file only together with that token.

```rust
let token = jazmin::generate_unlock_token()?;           // "jzu1-...": keep it, and give it out when you choose
let grant = Grant {
    key: carol.clone(),
    expires: Some(1_893_456_000_000),                   // 2030-01-01T00:00:00Z
    unlock_token: Some(token.clone()),
    ..Grant::default()
};
// Carol opens the file with her key and the token:
let options = OpenOptions { unlock_token: Some(token), ..OpenOptions::key(carol) };
```

- **A key that expires** is refused by the readers after its time (`Error::AccessExpired`), and when the clock
  is more than five minutes behind the time the file was written. It is the reader that refuses: the limit
  holds for whoever reads with this software, and someone who changes their reader or their clock is not held
  by it. A grant whose time is not after the time the file is written (`created`, or the clock) is left out of
  the file, though it is still checked: its key opens nothing. A time outside the years 0 to 9999, which the
  readers could not read back, is refused.
- **An online key** is useless without its token (`Error::UnlockRequired`), which only you can give: the key's
  slot is sealed under the key and the token's 32 random bytes together. Give the token out each time, or once,
  from a service of your own that decides who may have it and until when; nothing here runs that service. The
  token is kept in the file for the owner alone (the owner directory), so the JavaScript and .NET libraries
  issue the same token from the file with the owner key. Write the file again with the same token and the
  tokens already given out still open it; with a new token they do not. What is not an unlock token is refused
  before anything is written (`Error::Key`, naming the grant). The token is not shown when a grant is printed.

**Masked columns** (spec 7.6.8): a column a key reads only once it opens a lock (the locks of
`WriteOptions::locks`, below), showing until then what you choose.

```rust
use jazmin::{Mask, MaskShow};

let access = Access {
    masks: vec![
        Mask { show: MaskShow::KeepFormat { last: 4 }, ..Mask::new("card", "cards") },   // ••••-••••-••••-4821
        Mask { rows: Json::parse(r#"{"salary":{"gte":100000}}"#), ..Mask::new("salary", "pay") },
    ],
    grants: vec![Grant { columns: Granted::Named(vec!["*".into(), "mask.card".into()]), ..grant }],
    ..access
};
```

- Each masked column goes into a column group of its own, `mask.<column>`: a grant names it to give the
  column, masked, to its key (a grant of every group gets them all). A key granted it lists it
  (`table.masked()`) and reads it after `Reader::unlock`; the owner key reads it as any column.
- `show`: what a masked value shows, in a column the writer adds, `<column>_shown` (`Last`, `FirstLast`,
  `KeepFormat`), made as the JavaScript and .NET libraries make it; or `MaskShow::Column`, a column you fill.
- `rows`: a filter of the rows that are masked. The values of the others go to `<column>_unmasked`, which
  keys granted the column read without the lock.
- The columns the masks add come at the end of the table, in a group given with the masked one, so a key
  without it sees nothing of the column. Rows come with the columns you gave (`Writer::columns` has them all).
- Masked columns need a shared file: a string, int, float, decimal, datetime or bool column that is not the
  partition column or a `sorted_by` one.

Not written yet (TASKS H-46): what a key may change and send back (7.8, 7.9), appends, and the owner's chunk
map (7.6.5: without it the owner's lookups read every partition's chunk directory, as with any file that has
none).

**Embedded files** (spec 6.8): a file may store other files, such as a page, its styles, images and documents,
in a file with no key, with a key or with a password.

```rust
use jazmin::{Package, StoreFile};

let options = WriteOptions {
    package: Some(Package { entry: Some("index.html".into()), title: Some("Report".into()), ..Package::default() }),
    ..WriteOptions::default()
};
let mut writer = Writer::new(file, columns, &options)?;
writer.add_file(&StoreFile { path: "index.html".into(), ..StoreFile::default() }, b"<h1>Report</h1>")?;
// A file on disk is read from, a block at a time: it is never whole in memory.
let logo = StoreFile { path: "img/logo.png".into(), actions: vec![("save".into(), false)], ..StoreFile::default() };
writer.add_file_from(&logo, &mut std::fs::File::open("logo.png")?)?;
```

- `add_file` and `add_file_from` may be called at any time before `finish`, between rows too. A path is 1 to
  1024 characters, relative, with `/` between its parts and no empty part, `.`, `..` or backslash, and is
  stored once. The type is the one given, or from the path's extension (`application/octet-stream` when it is
  not known).
- **The same bytes are stored once**, under however many paths. For that a source is read twice: once for its
  SHA-256, once for its blocks of 256 KiB, one in memory at a time. A source that does not give the same bytes
  both times is refused, and the file being written is then of no use.
- With a key or a password each content is encrypted with a random key of its own, which is in the files'
  directory, itself encrypted; nothing of a stored file or of its path is in the clear.
- `actions` says what viewers may do with a file (`open`, `save`, `print`, `pdf`, `image`, `list`): they steer
  viewers, and do not stop whoever opens the file from reading it. `pdf` gives page settings for PDFs made of
  the file (`PdfSettings`: paper, landscape, margins, scale, backgrounds), stored as its `pdf` action.
  `groups` names who may see it (everyone when empty).
- **`Package` is the document's settings**, which viewers read:

  ```rust
  use jazmin::{Online, Package, Page, PdfSettings};

  let package = Package {
      title: Some("Report".into()),
      allowed_origins: vec!["https://api.example.com".into()],   // what the document may load from and send to
      online: Some(Online::Optional),                            // it uses the network when there is one
      allow_wasm: Some(true),
      pdf: Some(PdfSettings { format: Some("A4".into()), landscape: Some(true), ..PdfSettings::default() }),
      pages: vec![                                               // shown as tabs; the first opens first
          Page { path: "index.html".into(), title: "Summary".into(), ..Page::default() },
          Page { path: "people.html".into(), title: "People".into(), table: Some("people".into()), ..Page::default() },
      ],
      files: vec!["lib/".into(), "style.css".into()],            // the document's own files, kept out of viewers' lists
      ..Package::default()
  };
  ```

  `entry` is the stored file that opens first; with `pages` it is one of them, the first when it is not given.
  A page has a title, and may have its own `online`, `pdf` and `actions` (`print`, `pdf`, `image`) and name
  the table it is about. An origin is `https://` and a host in lower case (or an IPv4 address), with a port
  when it is not 443 and nothing after it; `online` needs at least one. What does not need the stored files
  is checked by `Writer::new`, the rest (paths that must be stored) by `finish`.
- `key_service` is the owner's key service for the file's online locks (below).
- `edit` is what the document may change in the rows of one table (spec 7.9), and `masks` how viewers show
  masked columns' revealed values (spec 7.6.8):

  ```rust
  use jazmin::{EditSettings, MaskSettings, Package, Reveal};

  let package = Package {
      edit: Some(EditSettings {
          key: vec!["claim".into()],                  // string, int, decimal, datetime or bool columns
          columns: vec!["status".into(), "note".into()],
          add: Some(true),                            // every column that can't be empty is then set by a change
          delete: Some(false),
          ..EditSettings::default()                   // table: the first when not given
      }),
      masks: vec![("card".into(), MaskSettings { reveal: Some(Reveal::Value), seconds: Some(30), ..MaskSettings::default() })],
      ..Package::default()
  };
  ```

  They are checked as the JavaScript writer checks them. Changes come back as change files ([Change
  files](#change-files)).
- In a file shared with access keys, a grant's `edit` limits what its key may send back ([Change
  files](#change-files), "Limits per key").
- Not yet (TASKS H-47): a page of a file group's own.

**Saved export shapes** (spec 6.8, 10.4): a file may keep export shapes by name, for viewers and tools to offer
and for `Reader::saved_shape_json` and `saved_shape_xml` to run.

```rust
use jazmin::{Json, SaveShape};

let by_country = Json::parse(r#"{"$groupBy":"country","$rows":{"country":"country","people":{"$count":true}}}"#).unwrap();
let options = WriteOptions {
    shapes: vec![SaveShape {
        description: Some("How many people live in each country".into()),
        default: true,
        ..SaveShape::new("People by country", by_country)
    }],
    ..WriteOptions::default()
};
```

- A shape has a name of 1 to 200 characters that no other shape of the file has, and may have a description (at
  most 2000 characters), the table it reads (the first when not given) and the file groups that see it (everyone
  when empty). At most one is the default for each group, and a file keeps at most 1000.
- **Each shape is checked when the writer is made**, as a reader checks a shape before it runs it: against the
  columns of the table it reads and of every table it links to. A shape that would not run is refused, with the
  shape's name and the mistake.
- The shapes are in the files' directory, compressed, and encrypted in a file with a key or a password. A file
  may have shapes and no stored files.
- In a file shared with access keys each key lists the shapes of the file groups it sees (see above).

**Links between tables** (spec 6.6): `WriteOptions::links` declares them, each a `Link` with its `name` and two
`LinkSide`s (a table, `""` for a file's one unnamed table, and its columns). They are checked against the tables
before anything is written (each table and column there, the columns paired of the same type) and kept in the
metadata as `jazmin.links`; `Some(vec![])` removes the metadata's. `Reader::links` reads them, and
`Reader::check_links(limit)` checks each against the rows the reader sees: `missing` rows whose link finds
nothing, with the first `limit` as `examples`; `empty` rows with no value to link by; `duplicate_targets`, target
keys that repeat. Only the link columns are read, a chunk at a time. Tables sorted by their link columns are read
side by side (`LinkMethod::Merge`), holding almost nothing; otherwise the target's keys are held (`Hash`), and so in
a file shared with access keys, whose tables are read a partition at a time, and for a text order of its own.
`spec/fixtures/links/links.json` gives the tables, links and checks that `rust-links.jzm`, `js-links.jzm` and
`dotnet-links.jzm` each give, in every library's tests.

### Text orders

`WriteOptions::sort` (and `WriteTable::sort`) is the order, in place of `sorted_by`, when it compares text in other
ways (spec 6.7): `SortKey::new("name").nocase()` ignores case and accents, `.natural()` reads the numbers inside the
text by value (`A2` before `A10`), and both may be given. A row out of that order is refused. The file keeps the
plain keys before the first other one as its `sorted_by` too, for readers that don't know these orders; a leading
key that is not plain keeps its sorted index. `Table::sort` reads the order back, and appends and updates keep it.
Folding is by Unicode 18.0: Rust's lowercasing, and `src/unicode_tables.rs`, made by `scripts/unicode-tables.mjs`
from `UnicodeData.txt` (a test checks the two are of the same version). `spec/fixtures/text-orders/rust-text-orders.jzm` is read,
and appended to, by the JavaScript and .NET tests.
The JavaScript and .NET libraries read what it writes, and use its indexes: `spec/fixtures/rust-plain.jzm` (with the
indexes of `js-plain.jzm`), `rust-tables.jzm` (two tables), `rust-nested.jzm` (lists and objects), `rust-key.jzm`
and `rust-password.jzm` (the test key and test password of `keys.json`), `rust-access.jzm` (shared with the
four test access keys: Carol's an online key that expires, Erin's one that expires), `rust-files-key.jzm`
(the embedded files and settings of `js-files-key.jzm`), `rust-document-key.jzm` (the files, their actions
and the page settings of `js-document-key.jzm`), `rust-shapes-key.jzm` (two tables and the saved shapes of
`saved-shapes.json`), `rust-files-access.jzm` (the files of `js-files-access.jzm` shared with the test keys,
Bob's key also given the file group `template`), `rust-shapes-access.jzm` (the shapes shared, Sally's key also
given the group `finance`), `rust-locks-access.jzm` (the locked files of `js-locks-access.jzm`, with its
unlock tokens) and `rust-masks-access.jzm` (the masked columns of `js-masks-access.jzm`, with its unlock
tokens) are written by this
crate's tests (`JAZMIN_WRITE_FIXTURES=1 cargo test --test writer`) and read by theirs, and by the conformance
suite in all four.

`cargo run --release --example write_rows -- people.jzm 200000` writes that many rows, reads the file back and
checks it whole. Measured that way, in Docker on one machine, five runs: 200,000 rows of 9 columns in 288 to 289 ms,
with 5.9 to 6.2 MB of memory, a file of 2.82 MB. The JavaScript writer, the same rows, on one thread: 392 to 475 ms,
136 to 137 MB, 3.05 MB. Without compression the core took 170 to 187 ms (14.4 MB); see TASKS H-36 for what the
compression level does. Rows of an id and a list of up to three objects (a name, a decimal, a boolean and a list
of text), 200,000 of them, five runs: 246 to 252 ms, 5.8 to 6.1 MB, a file of 1.73 MB; the JavaScript writer, one
thread: 401 to 440 ms, 138 to 157 MB, 1.77 MB. The JavaScript library reads the same rows from both files.

With `indexed` after the number of rows, the example writes a sorted index on four columns, a trigram index on the
name, and the sort order. The same 200,000 rows, five runs: 600 to 611 ms and 34.9 to 35.1 MB, a file of 4.84 MB;
the JavaScript writer with the same indexes, one thread: 751 to 786 ms, 255 to 257 MB, 5.43 MB. One million rows,
one run: 3.1 s and 148 MB (1.4 s and 6.3 MB without indexes). Fifteen filters gave the same rows from both files
in the JavaScript library, which used the indexes of both alike.

With `shared` after the number of rows, and the owner key in `JAZMIN_KEY`, the example writes the rows country
by country as six partitions, with `balance` and `blob` in a column group of their own, for two access keys it
makes. The same 200,000 rows, five runs: 265 to 273 ms and 6.9 to 7.2 MB, a file of 2.74 MB; in the
same runs, with a key and no sharing 282 to 299 ms and 6.0 to 6.5 MB, and with no key 280 to 309 ms and
6.1 to 6.6 MB (their rows are not in the order of the countries, and their files are 2.82 MB). One million rows,
one run: 1.35 s and 7.4 MB, a file of 13.7 MB (1.45 s and 6.3 MB with no key). The JavaScript writer, the same shared file, one thread: 427 to 462 ms, 155 to 157 MB, a file of 3.01 MB.
What grows while a shared file is written: for each chunk and column group, where its part is and its SHA-256;
the statistics of each chunk, as in any file; and a name and an id for each partition. When the file is
finished the key slots are made in memory before the first is written, each with a secret of 32 bytes for
every partition its key was granted, so a file of many keys with many partitions needs the most memory at its
end (TASKS H-46).

## Updating

`jazmin::update` changes the rows and metadata of a file and writes it again in its place (spec 11.1), as the
JavaScript library's `update` does:

```rust
use jazmin::{update, Json, TableChanges, Update, Value};

let changes = TableChanges {
    delete: Json::parse(r#"{"country": "NA"}"#),
    set: vec![("active".into(), Value::Bool(false))],
    set_where: Json::parse(r#"{"id": {"lt": 10}}"#),
    upsert: vec![row_for_id_20],
    key_columns: vec!["id".into()],
    insert: vec![a_new_row],
};
let done = update("people.jzm", &Update { tables: vec![("people".into(), changes)], ..Update::default() })?;
// [("people", Updated { row_count, inserted, updated, deleted })]
```

- `Updating::open` and `Updating::apply` do the same in two steps: between them the tables and their columns are
  known (a binding turns its own values into rows with them), and the file is opened, and a password's key
  derived, once. The Python package's `jazmin.update` works this way.
- For each table: rows inserted after the others; rows upserted by key columns (an upserted row takes the place
  of the first row with its key, later rows with that key go, and a key not in the table is inserted); rows a
  filter matches deleted; and columns set in the rows another filter matches. Keys compare as filters do: -0 is
  0, decimals by value. A table named nowhere is copied as it is. `metadata` is merged into the file's.
- In a sorted table, the rows given are merged in at their place in the order, after the rows equal to them, and
  so are rows whose sort columns `set` changes. `sorted_by` gives a table a new order; a large one is sorted through
  encrypted temporary files.
- Locks are added, changed and removed (`locks`, `remove_locks`); those not named stay.
- `Updating::on_progress` is told how far an update is, and can stop it: the file is then as it was.
- Sorted indexes stay compact (spec 8.1, encoding 1) when the file's are; `compact_indexes` changes that.
- Tables are added, removed and renamed (`add_tables`, `remove_tables`, `rename_tables`), and their links changed
  (`links`). `update_with` asks for the rows of an added table as it writes them, so they need not all be in memory.
  Saved shapes, links and the document's settings follow a new name; a table they read is not removed.
- Indexes, the sort order, column descriptions and the metadata carry over. A file with a key or a password is
  opened with it and written again with it; a password keeps the file's rounds.
- The new version is written beside the file, flushed to disk, and only then takes its place; on Windows a file
  another program holds open is moved aside first. If anything fails, the file is as it was and nothing is left
  beside it.

- A file shared with access keys is updated with its owner key. The new version has secrets of its own, and each
  grant is made again with them: a key keeps its partitions, column groups, expiry and limit, an online key the unlock
  token it had. `Update::revoke` takes keys' grants away; `Update::grants` adds grants, or replaces a key's whole, but
  for a limit it does not give. What cannot be read of a grant is refused, not made again without it.

- Stored files, the document's settings (also those the core does not know) and saved shapes stay as they are. In a
  shared file each file group keeps its own actions for a file, and a page stays with the groups that had it. A
  stored file is copied a block at a time under a new key and checked against its SHA-256; its blocks stay compressed
  as they are, unless `Update::codec` or `Update::level` is given. Measured with one stored file of 100 MB (1,000 rows, a key, 9 rows deleted, six runs each in Docker on one machine): 541
  to 574 ms for text and 478 to 516 ms for random bytes, with 3.1 to 3.4 MB of memory above the start; the JavaScript
  library, the same files: 1.6 s and 1.7 to 1.8 s, with 86 to 103 MB.

- Locks and masked columns stay (spec 6.8.1, 7.6.8): each lock keeps its salt, its key and an online one its secret, so
  the passwords and tokens given out open the new version. A row added or changed is masked, or not, by the mask's rule.
  `TableChanges::set` takes the masked column, not the columns made from it. An owner directory whose locks or masks
  cannot be read, or do not fit the file, is refused. Measured as above, six runs each: a locked file of 100 MB of text,
  189 to 243 ms with 3.3 to 3.6 MB (JavaScript: 315 to 338 ms, 75 to 85 MB); 300,000 rows with a masked column, 364 to
  425 ms with 4.7 to 7.0 MB (JavaScript: 444 to 476 ms, 106 to 109 MB).

Refused, and the file left as it was: files with a writer feature the core does not keep (spec 12). Tables, indexes and the sort order are not
changed yet (TASKS H-48). `spec/fixtures/updates/rust-updated-access.jzm` is `js-access.jzm` updated, rows and grants;
the JavaScript tests make the same update and compare what each key sees.
Measured (Docker on one machine, five runs each, 200,000 rows of 4 columns, 9 rows deleted, through the Python
package): 186 to 210 ms and 4.5 to 4.9 MB above the start with one grant, 216 to 238 ms and 8.8 to 9.1 MB with 2,000;
with a key and no grants 180 to 191 ms and 4.1 to 4.3 MB. The JavaScript library, the same files: 219 to 246 ms, 271 to
289 ms and 211 to 225 ms, with 66 to 73 MB.

`spec/fixtures/rust-update-tables.jzm` is `js-tables.jzm` updated with the changes of
`spec/fixtures/update-changes.json` (`JAZMIN_WRITE_FIXTURES=1 cargo test --test update`); the JavaScript tests
make the same update of their own copy and compare the two, table by table.

`cargo run --release --example update_rows -- people.jzm` updates a file `write_rows` wrote: the rows of NA
deleted, a column set in 20,000 rows, 1,000 rows upserted and 1,000 inserted. On 200,000 rows, in Docker on one
machine, five runs: 390 to 604 ms (the machine was busy; the runs vary), with 12.5 to 13.0 MB of memory. The
JavaScript library, the same update of the same file: 1.3 to 1.9 s, 188 to 190 MB. The changes cost little: the
same file rewritten with no changes took 420 to 476 ms in the same runs. The time is reading every row, writing it
again and flushing the file; chunks no change touches are decoded and encoded again (TASKS H-48).

`jazmin::compact` writes a file again in full with no changes: the rows that appends deleted or replaced are left
out, the versions before the last are gone, and each index is one piece again. It is `update` with nothing to
change, takes what an update takes, and gives the size of the file before and after:

```rust
use jazmin::{compact, Update};

let done = compact("people.jzm", &Update::default())?;
// Compacted { tables: [("people", Updated { row_count, .. })], bytes_before, bytes_after }
```

`cargo run --release --example compact_file -- people.jzm` does that to a file. Measured on 200,901 rows of nine
columns in a file that five appends had added rows to and a sixth had deleted 4,099 rows from
(`rust/bench/make-file.mjs` with `appended`), in Docker on one machine, fifteen runs, each a process of its own:
335 to 377 ms with 11.3 to 11.6 MB of memory, and a file of 3.14 MB became one of 2.84 MB. The JavaScript library,
the same file (`rust/bench/compact.mjs`): 452 to 499 ms, 182 to 187 MB, 3.09 MB. The same file with a key: 335 to
348 ms and 11.4 to 11.7 MB, against 473 to 518 ms and 196 to 200 MB. With indexes (sorted on four columns, a
trigram index on one): 652 to 670 ms and 40.1 to 40.3 MB, against 796 to 848 ms and 298 to 314 MB. Shared with
four access keys: 839 to 865 ms and 44.2 to 44.6 MB, against 1.82 to 1.89 s and 404 to 418 MB.

Where that time goes, from a profile of 900,000 rows with no indexes (1.55 to 1.61 s; reading every row of that
file and writing nothing takes 0.49 to 0.50 s of it): 36% is compressing the new chunks (44% in the file with
indexes), 11% is the allocator, and most of the rest is decoding the rows and encoding them again. Reading the
rows on a second thread while the first writes was tried, and was slower: 2.9 to 4.3 s, with 26 to 27 MB against
11 MB. A row's values are then made by one thread and freed by the other; why that costs so much was not looked
into. What would save most of the time is not to decode, encode and compress the chunks that no change touches
(TASKS H-48 and H-71).

## Appending

`jazmin::append` adds to one table of a file without writing the file again (spec 11.2), as the JavaScript
library's `append` does:

```rust
use jazmin::{append, Append, Json};

let done = append("people.jzm", &Append {
    insert: new_rows,
    upsert: changed_rows,
    key_columns: vec!["id".into()],
    delete: Json::parse(r#"{"country": "NA"}"#),
    ..Append::default()
})?;
// Appended { row_count, inserted, updated, deleted, append_count, deleted_row_count }
```

- The new chunks, a directory segment, a segment of each index, the deleted rows and a new header go after the
  file's last trailer, then a new trailer. Nothing before it changes but the preamble's APPENDED flag: a reader
  that opened the file earlier keeps reading its version.
- `insert`'s rows, then `upsert`'s, are added. An upserted row deletes the rows with its key; of several with one
  key, the last is kept. `delete` is a filter; its rows are deleted. A deleted row stays in the file, left out by
  every reader, until the file is written again whole (`update`). `metadata` is merged into the file's.
- In a sorted table, the rows are put in its order and must sort at or after its last row, deleted or not; rows
  for the middle need `update`.
- A file with a key or a password is opened with it; the new sections are encrypted with the file's own keys.
- A file shared with access keys (spec 7.6) is appended to by its owner, with the owner key: the new rows go to
  their partitions, sealed with the file's own secrets, and each access key sees what its grant opens of them. A
  new owner catalog holds the indexes and, in a file that has one, the chunk map; the owner signs the new version.
  An access key is refused (`Error::Key`).
- The key slots and the owner directory of a shared file stay as they are, unless rows go into a partition the file
  did not have or a grant has expired. They are then written again (spec 11.2): the keys that are granted the new
  partition, by name or with every partition, get its secret, and expired grants are left out
  (`Appended::expired_grants_removed`). Every other grant keeps its limit (spec 7.9.1) and an online key its unlock
  token. The file's secrets are kept: `update` gives it new ones.
- `Append::grants` grants keys access, or more than they had, each grant in place of the key's old one; the key slots
  are written again. A key keeps its limit unless one is given, and an online key its unlock token. When the last limit goes or the first comes, the
  writer feature `edit-limits` and the name of the document's edit settings go with it (spec 7.9.1). Since the file
  keeps its secrets, a grant that opens less is refused: fewer partitions, column groups or file groups, an earlier
  expiry, online where it was offline, or another unlock token. There is no revoking: `update` does both,
  and makes an online key an offline one.
- Lists and objects may be given new fields at the end of their objects (`Append::columns`, spec 5.4), which must allow
  null: the rows written before have null in them. `grown_columns` gives the columns the new rows then have. No other
  change to the columns is made by an append. `rust-nested-grown.jzm` is made as `js-nested-grown.jzm` is.
- Locks and masked columns (spec 6.8.1, 7.6.8) stay, and rows added are masked, or not, by the mask's own rule. A
  key column masked in some rows only is refused, as `update` refuses it.
- `Append::add_files` stores files (spec 6.8), from memory or from a file on disk, which is read a block at a time;
  one whose path is stored already takes its place. `Append::remove_files` removes some. The files that stay are not
  read or written: new directories name their contents where they are, under their own ids and keys, with their locks,
  actions, pages and saved shapes. Bytes the file has already, under the same lock or none, are not stored again. When
  a shared file comes to have other file groups, the key slots are written again as for a new partition. What the
  document's settings name (its first page, its pages, its own files) must stay or be given anew. Removed bytes stay in
  the file until `update` writes it again.
- One writer at a time: the file `<path>.lock` is created while the append works and removed afterwards; an append
  that finds it stops. The sections are flushed to disk before the trailer that names them, and the trailer after.
  An append that did not finish leaves bytes that readers pass over and the next append cuts off; one that fails
  cuts the file back to the version before it.

Refused, and the file left as it was: files with a writer feature the core does not keep. What is not taken yet is in
TASKS H-49. `spec/fixtures/rust-appended.jzm` is 400 rows of the dataset with the other 100 appended
and the ids under 10 deleted, as `js-appended.jzm` is made, and `rust-appended-access.jzm` the same, shared as
`rust-access.jzm` is (`JAZMIN_WRITE_FIXTURES=1 cargo test --test append`). `updates/rust-appended-masks-access.jzm` is
`js-masks-access.jzm` with rows appended, some of a new partition (`--test update`), and
`updates/rust-appended-files-access.jzm` is `js-files-access.jzm` with files added, replaced and removed, some of a new
file group (`--test append`). `edit-limits/rust-edit-limits-granted.jzm` is `js-edit-limits.jzm` with one key granted
and another granted more.

`cargo run --release --example append_rows -- people.jzm` appends to a file `write_rows` wrote: 1,000 rows
inserted, 1,000 upserted by id and the rows of NA deleted. On 200,000 rows, in Docker on one machine, the core and
the JavaScript library taking turns on fresh copies of the same file: 59 to 67 ms in five runs of six (one took
193 ms) with 7.9 to 8.5 MB of memory; the JavaScript library 208 to 281 ms with 156 to 162 MB. Only the new rows
are written; the existing rows are read for the delete filter and again for the upserted keys (one pass would do:
TASKS H-49).

A small file added to a file that stores 50 MB, the same way: 22 to 35 ms with 5.4 to 5.7 MB of memory in five runs;
the JavaScript library 45 to 53 ms (one run 359 ms) with 54 MB. To one that stores 2,000 files: 41 to 45 ms with 12.5 to
12.6 MB; JavaScript 92 to 98 ms with 65 to 67 MB. A file of 100 MB added from disk: 1.8 to 1.9 s for both, with 6.2 to
6.4 MB of memory; JavaScript, which is given its bytes, 235 to 240 MB. About 21 ms of a small append are the two
flushes to disk.

One key granted, with nothing else in the append, in five runs each: 4 to 12 ms with 5.5 to 5.8 MB of memory where ten
keys had access, and 53 to 59 ms with 15.5 to 15.9 MB where 5,000 had, whose key slots are all written again; the
JavaScript library 22 to 34 ms with 53 to 55 MB, and 181 to 235 ms with 108 to 122 MB.

## Change files

A document whose package has `edit` takes changes to its rows as **change files** (spec 7.9): `write_changes`
makes one, as the document's viewer does, and `apply_changes` writes one into the file, as the JavaScript and .NET
libraries make and apply them.

```rust
use jazmin::{apply_changes, write_changes, ApplyOptions, Changes, Reader, Value};

let changes = Changes {
    update: vec![vec![("claim".into(), Value::String("C-1".into())), ("status".into(), Value::String("paid".into()))]],
    add: vec![new_claim],
    delete: vec![vec![("claim".into(), Value::String("C-2".into()))]],
};
let change = write_changes(&Reader::open_path("claims.jzm")?, &changes, None, None)?;   // bytes, to send
let done = apply_changes("claims.jzm", &change, &ApplyOptions::default())?;
// Applied { sender, file_changed, updated, added, deleted, conflicts, refused }
```

- `write_changes` checks what the sender can: the columns the document lets change, a key in every row, one change
  per row, rows that are there (or, to add, are not), the values' types. Each row records the values the sender
  saw. A file with a key or a password gives it, and the change file is sealed with it.
- `apply_changes` checks every change again against the document's settings as they are now. A change to a row
  that changed since the sender's copy, an added key that is there and a row that is gone are **held**, as
  conflicts with the values before, wanted and now; `overwrite` applies them too. A change the document does not
  allow is **refused**. `dry_run` writes nothing. `file_changed` says the change file was made on another file
  (informative: a rewrite gives a file a new id). A document with a key takes only change files sealed with it.
- The changes are appended to the file (spec 11.2): only the changed rows are written.

In a file shared with access keys, `write_changes` is given the file opened with the sender's access key: the change
file is sealed with that key's submission key (spec 7.8), names it as the sender, and holds only what its limit lets
it send (spec 7.9.1: columns, adding and deleting rows); a key whose limit was lost sends nothing, and the owner
changes the file directly. `edit-limits/rust-edit-limits-sent.jzm` is one the core made with bob's key; the
JavaScript and .NET tests apply it with the owner key.

**Limits per key** (spec 7.9.1). A grant's `edit` narrows what its key may send back: the columns it may set, and
whether it may add or delete rows. A limit can only narrow: one that names a column the document doesn't let change,
or one outside the grant's column groups, or allows adding or deleting where the document doesn't, is refused.

```rust
use jazmin::{EditLimit, Grant, Granted};

let notes_only = Grant {
    key: ipc_key,
    rows: Granted::All,
    edit: Some(EditLimit { columns: Some(vec!["ackNote".into()]), add: Some(false), delete: Some(false) }),
    ..Grant::default()
};
```

When a limit narrows something, the writer stores the document's settings as `package.editByKey` (a reader gives
them as `edit`), writes every grant's limit in the owner directory and in its key's slot (`{}` for a grant without
one), and names the writer feature `edit-limits`, so that releases that don't know limits apply no change file.
Limits that narrow nothing are not written. With no `package.edit`, a limit that says anything is kept.
`edit-limits/rust-edit-limits.jzm` is `edit-limits/edit-limits.json`'s file written by the core
(`JAZMIN_WRITE_FIXTURES=1 cargo test --test changes`); the JavaScript and .NET tests read it and apply the
JavaScript library's change file to it. An append and an update keep the limits as they are.

The owner applies them with `apply_changes` and the owner key (spec 7.9): the sender is the grant whose submission
key opens the change file, tried on its header alone (`ApplyOptions::key_id` names it when the service that
received the file knows it), and `Applied::sender` gives its key id. A grant that expires takes a change file
written and received (`received_at`, now when not given) at or before it expires. Each change is refused outside the
grant's partitions (a row's partition as it is now, and the one an update or add names), its column groups and its
limit; a key whose limit was lost has each change refused. An added row without its partition column goes into the
grant's partition when it has one and the column is text. The changes are appended as the owner (spec 11.2).

In a sorted table, changes to rows that do not sort at its end write the file again with `update`. `spec/fixtures/rust-edit-changes.jzm` is the core's change file for
`rust-edit-key.jzm` (`JAZMIN_WRITE_FIXTURES=1 cargo test --test changes`); the JavaScript and .NET tests apply it.

`cargo run --release --example change_rows -- people.jzm document.jzm` copies a file `write_rows` wrote into a
document whose rows change, makes a change file (1,000 rows updated, 100 added, 100 deleted) and applies it.
On a file of 200,000 rows (three runs, Docker on Windows): the change file is made in 30–36 ms and applied in
71–73 ms, with the process at 14 MB at most; the JavaScript library takes 61–82 ms and 179–196 ms, at 258–280 MB.

## Publisher signatures

`verify_publisher` checks a file's publisher signature (spec 6.9.8): who published it, that not one byte changed since,
and the facts and document code they signed. It gives the same results as the JavaScript and .NET libraries' `verifyPublisher`
(the suite's level `signed`).

```rust
use jazmin::{verify_publisher, PublisherOptions, PublisherStatus};

let result = verify_publisher("payslip.jzm", &PublisherOptions { password: Some(password), ..PublisherOptions::default() })?;
match result.status {
    PublisherStatus::Certified => println!("{:?} {:?} {:?}", result.publisher.name, result.code, result.facts),
    PublisherStatus::Signed => println!("signed by a key that isn't a verified publisher"),
    other => println!("{} ({:?})", other.name(), result.reason),
}
```

- **It trusts only the built-in roots, and there are none yet.** They are added when SmithSoft's certification
  service launches, so until then a signed file is `Signed`, never `Certified`; that it hasn't changed is checked now.
  The suite's test roots are given only through `verify_publisher_trusting`, which the documentation leaves out: it is
  for this repository's tests.
- `key` or `password` only read the facts of an encrypted file: one that doesn't open it leaves them unread (`facts`
  `None`) and is no error. A key whose text is not a key is an error (`Error::Key`).
- `revocation_list` is a list the app holds, and `status_answer` an online answer for the app's own nonce (spec 6.9.5).
- `verify_publisher_source` takes any [`Source`]: bytes in memory too.

**What it reads.** The trailer, the block before the header, the header and the signature section; the bytes before
the block go through SHA-256 a megabyte at a time, into one buffer, so a large file is never held whole. Certificates
are read by a strict DER reader of the crate's own (`src/der.rs`: minimal lengths, no BER), as spec 6.9.4 asks; every
signature (ECDSA P-256 and P-384) is checked by aws-lc-rs through `src/crypto.rs`.

**Times.** A statement's time must be one the calendar has (RFC 3339): 30 February or the hour 24 makes the statement
unusable, as in the .NET library. Times finer than a millisecond are cut to the millisecond, as in the JavaScript
library (TASKS H-45).

## Arrow

`table.write_arrow(&query, &mut out)` writes the rows of a query as an Arrow IPC stream (the Apache Arrow columnar
format), and `table.arrow(&query)` gives it in memory. Any Arrow library reads it: pyarrow, and through it pandas
and polars, Arrow for Java, C++ and JavaScript. The stream is the schema, then record batches (the rows of a chunk
of the table, or of several chunks that give few rows, at least 4,096 rows but for the last), then the end mark, so
about one chunk of the table is in memory at a time. The crate writes the format itself, with no Arrow library.

| Column type | Arrow |
|---|---|
| `bool`, `int`, `float` | `Bool`, `Int` (64 bits, signed), `FloatingPoint` (double) |
| `string`, `binary` | `Utf8`, `Binary` |
| `datetime` | `Timestamp` (milliseconds, `UTC`) |
| `decimal` | `Utf8`: the canonical text, such as `12.50`, with the field metadata `jazmin:type` = `decimal`. Each value has its own number of digits after the point, up to 255; an Arrow decimal column has one scale and at most 76 digits |
| `json` | `Utf8`: the JSON text, as the extension type `arrow.json` |
| `list`, `object` | `List` of the item type (the field `item`); `Struct` of the fields |

A column that cannot be null is a field that is not nullable; a field of an object that can be null is nullable.
A column with more than 2 GB of text or bytes in one batch is `Error::Unsupported`. The streams of two fixtures are
pinned in the crate's tests, and the Python package's tests have pyarrow read and validate them.

**Writing from Arrow.** `ArrowSchema::read` takes the schema message of such a stream, `columns()` gives the columns
of a table that holds its data, and `rows(message, &columns)` the rows of a record batch, for `Writer::write_row`, an
append or an update. It also takes integers of 8 to 64 bits, `FloatingPoint` (single), `LargeUtf8`, `LargeBinary`,
`LargeList`, `Decimal` (128 bits) and timestamps of any unit that have a time zone. Other types, dictionaries and
compressed buffers are refused: an Arrow library casts them first, as the Python package has pyarrow do. Every offset
and length in a message is checked before it is used.

## Values

| Column type | `Value` |
|---|---|
| `bool`, `int`, `float`, `string`, `binary` | `Bool`, `Int(i64)`, `Float(f64)`, `String`, `Binary(Vec<u8>)` |
| `decimal` | `Decimal(String)`: the canonical text, such as `12.50` (the digits after the point are part of the value) |
| `datetime` | `DateTime(i64)`: milliseconds since 1970-01-01T00:00Z; `datetime_text` writes it as text |
| `json` | `Json`: the value, with numbers kept as their text |
| `list`, `object` | `List(Vec<Value>)`; `Object(Vec<Value>)`, one value per field in the order of `Column::fields` |
| a null cell | `Null` |

## Filters

The whole language of spec 9: `eq`, `ne`, `in`, `gt`, `gte`, `lt`, `lte`, `contains`, `icontains`, `startsWith`,
`isNull`, `and`, `or`, `not`, and `any`, `all` and `match` on lists and objects. A filter that does not fit the table
(an unknown column or operator, an operator that does not fit the column's type, a value that cannot be converted)
is `Error::Validation`.

Three things to know about values in a filter:

- **A date and time needs `Z` or an offset** (`2015-03-14T22:00:00Z`, `2015-03-14T22:00+02:00`), or is a date alone
  (`2015-03-14`, midnight UTC). One with neither is refused: what it means depends on the computer's time zone.
- **A whole number is taken as written**, also beyond 2^53 (`{"id": 9007199254740993}`).
With a key in the environment variable `JAZMIN_KEY` the example encrypts the file. The same 200,000 rows, five runs,
measured together: 286 to 297 ms and 6.2 to 6.4 MB with no key; 286 to 299 ms and 6.2 to 6.6 MB with a key, a file
1.8 KB longer (28 bytes a section and the keyring); 328 to 345 ms with a password, of which the 600,000 rounds
are about 45 ms; with the five indexes 592 to 613 ms and 34.8 to 35.2 MB with no key, 603 to 613 ms and 34.9 to
35.1 MB with a key. One million rows, one run: 1.39 s and 6.6 MB with no key, 1.40 s and 7.0 MB with a key.

- **`icontains` compares in lower case** by Unicode's rules, as the JavaScript library does.

## Keys and passwords

- **No cryptography of our own.** AES-256-GCM, HKDF-SHA256, HMAC-SHA256, PBKDF2-HMAC-SHA256, SHA-256 and ECDSA P-256 come from
  [aws-lc-rs](https://github.com/aws/aws-lc-rs) (why: [docs/design/core-cryptography.md](../../docs/design/core-cryptography.md)).
  One module, `src/crypto.rs`, is the only code that names it.
- **A key's text is checked before it is used** (its checksum, spec 7.2), and a file with no key is refused when a
  key or password is given for it (spec 7.5): the caller believes it is protected.
- **A password file says how many rounds to run.** Fewer than 1,000 or more than 10,000,000 is refused before
  anything is derived, as the other libraries do.
- **Every change to an encrypted file is found:** a section that its key does not open is an error, and `verify`
  opens every section. The tests change every byte of an encrypted fixture in turn; none is read without an error.
- **Secrets are not printed:** `OpenOptions`, `WriteOptions` and the key types say only whether a secret is set.
- **Writing:** a nonce is 12 new random bytes for each section, from the library's generator, and a section's key
  seals that one section; the file's id, salt and keyring secrets are new for each file (spec 7.5).
- **Writing a shared file:** its two secrets, its salt and its id are new random bytes for each file, and every
  other key is derived from them by HKDF (spec 7.6.3), so no key of one file is a key of another. A key slot is
  sealed once, under a key made from its holder's key and the file's salt, and holds only what that key was
  granted. The file is signed by the library, ECDSA P-256 with SHA-256, with the signing key that is derived
  from the owner key as the specification says; the signature covers the file's id, the key slots and the
  header, and through the digests they hold, every section.
- Keep a key out of command lines and source files. The example program takes it from the environment.

## Untrusted files

Every length, offset and count in a file is treated as untrusted (spec 11): damage gives `Error::Format`, never a
crash or an over-read. The crate has no `unsafe` code. Its tests change every byte of a fixture in turn and read
everything each time, and run every file of `spec/fixtures/damaged`.

## Dependencies

Three, with what they need themselves. Versions are fixed by `rust/Cargo.lock`, and CI checks them against the
RustSec advisory database on every build.

| Crate | For | Licence |
|---|---|---|
| `aws-lc-rs` (and `aws-lc-sys`, `zeroize`; to build them: `cc`, `cmake`, `dunce`, `find-msvc-tools`, `jobserver`, `libc`, `pkg-config`, `shlex`) | Cryptography | ISC and Apache-2.0 (AWS-LC's parts also MIT and BSD-3-Clause); the build helpers MIT OR Apache-2.0 |
| `miniz_oxide` (and `adler2`) | Deflate | MIT OR Zlib OR Apache-2.0 (`adler2`: 0BSD OR MIT OR Apache-2.0) |
| `brotli-decompressor` (and `alloc-no-stdlib`, `alloc-stdlib`) | Brotli | BSD-3-Clause/MIT (the two others: BSD-3-Clause) |

The Protocol Buffers reader, CRC-32, the JSON parser and the decimal arithmetic are the crate's own, as in the
JavaScript and .NET libraries.

**To build:** a Rust compiler and, for `aws-lc-rs`, a C compiler. On Windows it uses the assembled objects it ships
(the `prebuilt-nasm` feature), so NASM is not needed.

## Speed and memory

Measured on every change that could move them, against the JavaScript and .NET libraries, several runs each, and
improved where a profile shows how. The figures of each change are in its pull request.

```bash
node rust/bench/make-file.mjs big.jzm          # 200,000 rows, 9 columns, the same every time (from the repository root)
node rust/bench/make-file.mjs big-key.jzm 200000 key   # the same, encrypted with the published test key
cd rust
cargo run --release --example read_all -- ../big.jzm                                           # every row
cargo run --release --example read_all -- ../big.jzm '{"country":"ZA","score":{"gt":100}}'     # the rows of a filter
cargo run --release --example read_all -- ../big.jzm '{"id":{"gte":150000,"lt":150100}}'       # rows of one chunk
node rust/bench/make-file.mjs big-ix.jzm 200000 indexes   # the same rows, with indexes (sorted on four columns, trigram on name)
cargo run --release --example read_all -- ../big-ix.jzm '{"name":{"startsWith":"Person 1999"}}'   # an index lookup
node rust/bench/make-file.mjs big-access.jzm 200000 access   # shared: partitions by country, two access keys (keys.json)
JAZMIN_KEY=jza1-... cargo run --release --example read_all -- ../big-access.jzm   # the rows of one access key
node rust/bench/make-file.mjs big-files.jzm 1000 files      # with a key, and two embedded files (64 MiB and 1 MiB)
node rust/bench/make-file.mjs big-appended.jzm 200000 plain appended   # five appends and a delete: a file to compact
node rust/bench/compact.mjs big-appended.jzm                           # the JavaScript library's compact, of a copy
cargo run --release --example compact_file -- ../big-appended.jzm     # the core's, of the file itself
```

The example prints the time and, on Linux, the most memory the process held. To see where the time goes on Linux:
build with `CARGO_PROFILE_RELEASE_DEBUG=1`, then `perf record -g target/release/examples/read_all ../big.jzm` and
`perf report --no-children`.

What a reader does to stay small and fast: one chunk of a table in memory at a time; a filter's columns are decoded
first, and the other columns only for the rows that match (text is not checked or copied, JSON not parsed, for the
rest); a page of rows, or one row by its number, is built the same way; a chunk whose statistics rule it out is not
read, and only the statistics of the filter's own columns are loaded.

Known and not done yet: a trigram index is read and walked whole by every search, none of it is kept; a chunk is
read and decompressed whole for one row an index named, so values that are in every chunk cost as
much as a scan (a group of columns is one section: reading less of it needs a format change); an index page is read
again by the next lookup, none is kept; a range on the column a table is sorted by checks each chunk's statistics in
turn, not by binary search; the statistics of fields inside lists and objects are not used; lists and objects are
decoded for every row of a chunk.

## Working on it

In `rust/` (the toolchain is fixed by `rust-toolchain.toml`):

```bash
cargo test --locked                                  # unit tests, the reader's tests, the conformance suite
cargo test --locked --test conformance -- --ignored --nocapture   # how far the other levels are
cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings
```

A level is added to `LEVELS` in `tests/conformance.rs` when every one of its cases passes; from then on a failing
case fails the build.
