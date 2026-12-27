# jazmin (Python)

Reads, writes and updates [JAZMIN](https://jazmin.smithsoft.co.za/) files: a compact, indexed, optionally encrypted
file format for tables of data. The libraries for JavaScript and TypeScript (npm:
[`@smithsoft-studios/jazmin`](https://www.npmjs.com/package/@smithsoft-studios/jazmin)), .NET (NuGet:
[`Jazmin`](https://www.nuget.org/packages/Jazmin)) and Java (Maven Central:
[`za.co.smithsoft:jazmin`](https://central.sonatype.com/artifact/za.co.smithsoft/jazmin)) read and write the same files.

```python
import jazmin

with jazmin.open("customers.jzm") as reader:
    for row in reader.find({"country": "ZA", "name": {"icontains": "smith"}}):
        print(row["name"])
```

**It reads.** It opens files with no key, files encrypted with a key or a password, and (since version 0.2.0) files
shared with access keys and embedded files. A filter reads only the parts of the table that the
file's statistics and indexes say may hold its rows.

**It writes** (since version 0.3.0): a file of one table or several, lists and objects included, from rows that
are dicts or tuples, with indexes and a sort order when asked, and encrypted with a key or a password when one
is given, or shared with access keys that each open some of its rows and columns ([Writing](#writing)). It
updates a file in its place: rows inserted, upserted, deleted and set ([Updating](#updating)), or appended without
writing the file again ([Appending](#appending)).

**Since version 0.6.0** it also reads and writes CSV, compacts a file, reports progress while writing, grants and
revokes access by key, gives a file new keys, does the owner's side of online keys and locks (a key service), and
gives a masked column as one column, as viewers show it.

**Since version 0.7.0** a file that takes the place of another keeps its owner, its group and its access list;
`reader.access` says who a shared file is shared with; and Arrow output and pandas give a masked column as one
column when asked.

## Install

```bash
pip install jazmin
pip install jazmin[pandas]    # with pandas, for to_pandas()
pip install jazmin[arrow]     # with pyarrow, for to_arrow() (since 0.3.0) and to write tables
```

(Version 0.0.0 on PyPI was an empty placeholder that held the name.)

There is a ready-built wheel for each of these, one for every Python from 3.9, so nothing is compiled on install:

| System | Processors | Needs |
|---|---|---|
| Linux | x86-64, arm64 | glibc 2.28 or later (manylinux_2_28), or musl 1.2 (Alpine; musllinux_1_2) |
| Windows | x86-64, arm64 | On arm64: Python 3.11 or later |
| macOS | arm64, x86-64 | |

Anywhere else, pip builds the source package, which needs a Rust toolchain and a C compiler. Before a release, each
wheel is installed and tested on its own system, on the oldest and the newest Python. pandas is optional; pandas 3
needs a newer Python than 3.9, so on an old Python pip picks an older pandas.

## How it is built

The reading is done by the Rust core of the repository, [rust/jazmin](https://github.com/SmithSoft-Studios/JAZMIN/blob/main/rust/jazmin/README.md), the same code for
every language after JavaScript and .NET. This package adds only the Python side: values, exceptions, iteration.

## What it passes

The format has a conformance suite, [spec/conformance](https://github.com/SmithSoft-Studios/JAZMIN/blob/main/spec/conformance/README.md): cases that any implementation
runs against the same files. This package runs it through its Python API (`tests/test_conformance.py`), on every build.

| Level | Cases | This package |
|---|---|---|
| `plain`: files with no key, damaged files included | 72 | **passes all** |
| `query`: every filter operator | 151 | **passes all** |
| `encrypted`: a key or a password | 25 | **passes all** |
| `shared`: files shared with access keys, by their owner key and by access keys | 160 | **passes all** |
| `files`: embedded files, package settings and saved shapes, files behind locks | 227 | **passes all** |
| `signed`: publisher signatures (spec 6.9) | 83 | **passes all** |
| `write`: files written from each case's rows and options — with no key, with a key or a password, and with stored files — and read back | 29 | **passes all** |

## Use

```python
import jazmin

with jazmin.open("people.jzm") as reader:           # a path, or the file's bytes
    reader.columns          # [{'name': 'id', 'type': 'int', 'nullable': False}, ...]
    reader.row_count        # also len(reader)
    reader.metadata         # the file's own metadata, a dict
    reader.kdf_iterations   # the PBKDF2 rounds of a password file (spec 7.2); None for any other file

    for row in reader:                              # every row, as a dict
        ...
    for row in reader.rows(select=["id", "name"], offset=100, limit=50, reverse=True):
        ...
    for row in reader.find({"country": "ZA", "score": {"gt": 100}}, select=["name"]):
        ...
    reader.count({"active": True})
    reader.get(250)                                 # one row by its number

    reader.verify()                                 # checks every part of the file

    reader.files                                    # embedded files: [{'path': ..., 'type': ..., 'size': ..., 'sha256': ...}]
    reader.read_file("docs/terms.pdf")              # one of them, as bytes (since 0.2.0)
    reader.locks                                    # locks of files and masked columns: [{'id': 'contracts', 'kind': 'password', ...}]
    reader.unlock("contracts", password="...")      # opens a lock while the file is open (since 0.3.0)
    reader.masked                                   # masked columns: [{'column': 'salary', 'lock': {...}, 'shown': 'salary_shown', ...}]
    reader.access                                   # how a shared file is shared: the owner's list of grants, or what this key is (since 0.7.0)
    reader.unlock("pay", password="...")            # a masked column's lock: 'salary' is now in reader.columns (since 0.3.0)
    reader.read_file_range("video.mp4", 0, 65536)   # a part of one: only that part is read
    reader.package                                  # the package settings, a dict, or None (since 0.3.0)
    reader.shapes                                   # the saved export shapes this key can use (since 0.3.0)
    reader.to_json({"$groupBy": "country",          # an export shape run to JSON text (since 0.3.0)
                    "$rows": {"country": "country", "people": {"$count": True}}})
    reader.to_json("People by country")             # a saved shape, by its name
    reader.to_xml("People by country", root="people")   # the same shapes as XML (since 0.3.0)
    reader.to_json({"$rows": {"name": "name",       # with rows of another table of the file ($from)
                              "orders": {"$from": "orders", "$on": {"client_id": "id"}, "$rows": "amount", "$limit": 3}}})

    frame = reader.to_pandas({"country": "ZA"})     # needs pandas: pip install jazmin[pandas]
    lists = reader.to_columns(select=["id", "score"])   # {'id': [...], 'score': [...]}, no pandas needed
    table = reader.to_arrow({"country": "ZA"})      # a pyarrow Table: pip install jazmin[arrow] (since 0.3.0)
    stream = reader.to_arrow_ipc()                  # the same as an Arrow IPC stream, in bytes: no other package

# A file with a key ("jzk1-...") or a password.
reader = jazmin.open("secret.jzm", key=key_text)
reader = jazmin.open("locked.jzm", password="correct horse")

# A file shared with access keys ("jza1-..."): the rows and columns this key was granted. Since 0.2.0.
reader = jazmin.open("shared.jzm", key=access_key_text)
# An online key also needs its unlock token ("jzu1-...") from the owner's key service. Since 0.3.0.
reader = jazmin.open("shared.jzm", key=access_key_text, unlock_token=token_text)
# A key that expires records when it last opened the file, in ~/.jazmin/access-state (on Windows:
# %LOCALAPPDATA%\Jazmin\access-state), as the JavaScript and .NET libraries do: a clock set back is refused.
# access_state="folder" keeps the records elsewhere; access_state=False keeps none. Since 0.3.0.

# A file with several tables.
with jazmin.open("shop.jzm", table="orders") as orders:
    customers = orders.table("customers")           # the same open file; closing either closes it
```

A runnable tour: [`examples/quickstart.py`](https://github.com/SmithSoft-Studios/JAZMIN/blob/main/python/examples/quickstart.py).

### Filters

A filter is the format's own filter language (spec 9) as a dict, so the same filter works in JavaScript, .NET and
Python: `{"country": "ZA"}`, `{"score": {"gte": 50, "lt": 90}}`, `{"name": {"icontains": "smith"}}`,
`{"or": [{...}, {...}]}`. A value in a filter may be a `Decimal`, a `date`, or a `datetime` **with a time zone**; a
`datetime` without one is refused, because it does not say which moment it means.

`offset` and `limit` are whole numbers from 0, in every call that takes them: `limit=0` gives no rows, and a
negative one is a `JazminValidationError` (up to 0.6.0 an `OverflowError`).

### Types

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

**One limit:** the format holds dates further from today than Python's `datetime` does (years 1 to 9999). Reading
such a value raises `OverflowError`, which names the column and the value.

### Writing

Since version 0.3.0.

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

- **A column** is a dict, as `reader.columns` gives it, so a table that was read can be written again:
  `jazmin.write("copy.jzm", reader.columns, reader, metadata=reader.metadata)`. Its `type` is `bool`, `int`,
  `float`, `decimal`, `string`, `datetime`, `binary`, `json`, `list` or `object`; `nullable` is `True` when left
  out.
- **Lists and objects:** a column of type `list` has an `item` (a column; its name may be left out), and one of
  type `object` has `fields` (a list of columns), to 64 levels: `{"name": "staff", "type": "list", "item": {"type":
  "object", "fields": [{"name": "name", "type": "string"}, {"name": "tags", "type": "list", "item": {"type":
  "string"}}]}}`. A list's value is a list or a tuple; an object's is a dict by its fields' names, where a field
  left out is null and a name it has not is refused. They are stored by field, not as JSON text, so a filter on a
  field inside (`{"staff": {"any": {"name": "Thandi"}}}`) passes over chunks. A value that does not fit names
  where: `Column 'staff[].tags[]' is string: a value of type int cannot be written to it`.
- **A row** is a dict by the columns' names, or a list or tuple in their order. A name left out of a dict is null; a
  name the table has not is refused.
- **A value** must be of its column's Python type, the same types that reading gives (see [Types](#types)):
  nothing is converted that could lose something. An `int` is also taken in a `float` or a `decimal` column, and
  text of digits in a `decimal` column; a `bool` is not a number; a `float` is not a decimal. A `datetime` must have
  a time zone, and is kept to the millisecond (what is less is cut off). A `json` value is what `json.dumps`
  takes. A row that is refused (`JazminValidationError`, which names the column) is not written, and the writer
  goes on.
- **In a `with` block** the file is finished when the block ends, and removed if the block fails. Without one, call
  `finish()`: a file that was not finished is not a JAZMIN file. `abort()` gives the file up and removes it.
  `jazmin.write` leaves no file when a row is refused or the rows fail.
- **Over a file that is there**, the new file is written beside it (`people.jzm.<12 hex digits>.tmp`) and takes its
  place when it is finished. A writer that is refused, fails, is given up or is never finished leaves the file that
  was there as it was; a reader that has it open keeps the file it opened; a file can be written again from its own
  rows. The new file has the permissions of the one it replaces, and a symbolic link stays a link. The folder
  needs room for both files while the new one is written. A file that holds nothing, and a file in a folder that
  takes no new file, is written in its place as before. A finished file is flushed to storage
  before `finish()` or `jazmin.write` returns, so it is whole after a power failure. The flush takes a few
  milliseconds (about 6 ms where it was measured), which shows when you write many small files.
- **Memory:** rows are held until a chunk is full (`chunk_rows`, 4,096, or about `chunk_bytes`, 1 MB), so one
  chunk is in memory however many rows are written.
- **Indexes:** `indexes=[("country", "sorted"), ("name", "trigram")]` gives the table indexes, so that a filter
  reads only the rows it is after. `sorted` is for a column that has an order (bool, int, float, decimal, string,
  datetime) and serves equal to, one of, ranges and null; `trigram` is for a string column and serves text inside
  it (`contains`). An index is the pair `(column, kind)` or a dict with `column` and `kind`, as `reader.indexes`
  gives them, so a file that was read can be written again with its indexes:
  `jazmin.write("copy.jzm", reader.columns, reader, indexes=reader.indexes, sorted_by=reader.sorted_by)`. An index
  on a column that cannot have one is `JazminValidationError`, before a file is made. Indexes are built in memory
  while the rows are written: see the figures below.
- **A sort order:** `sorted_by=["country", "name"]` says the rows come sorted by those columns, nulls first, which
  lets a reader find the first column's values quickly without an index (one asked for on it is not written). The
  writer does not sort: a row that is out of the order is refused (`Row 7 is out of order for sorted_by [country,
  name]`) and not written.
- **Options:** `codec="none"` writes without compression; `level` is 0 (fastest) to 10 (smallest), 6 when not given.
- **Several tables:** give `tables` in place of `columns`, each a dict with the table's `name` and `columns`, and
  when wanted its own `indexes` and `sorted_by`:

  ```python
  tables = [
      {"name": "people", "columns": people_columns, "indexes": [("name", "trigram")]},
      {"name": "countries", "columns": country_columns, "sorted_by": ["country"]},
  ]
  with jazmin.Writer("both.jzm", tables=tables) as writer:
      writer.write_rows(people)              # rows go to the first table
      writer.start_table("countries")        # and from here to this one
      writer.write_rows(countries)

  jazmin.write("both.jzm", rows={"people": people, "countries": countries}, tables=tables)   # the same in one call
  ```

  Tables are written in any order, each once: starting another ends the one rows went to. The file lists them in
  the order they were given, and a table that is never started (or left out of `rows`) is written with no rows.
  `writer.table` is the name of the table rows go to, and `writer.columns` and `writer.row_count` are that
  table's. What is wrong in a table is refused before a file is made and says which: `Table 'countries':
  sorted_by: unknown column 'nowhere'`. Read a table with `jazmin.open("both.jzm", table="countries")`.
- **A key or a password:** with `key` or `password` the whole file is encrypted (AES-256-GCM), and nothing of it
  is read without it: not its rows, its column names, its metadata or its indexes.

  ```python
  key = jazmin.generate_key()                      # "jzk1-...": keep it as a password is kept
  jazmin.write("people.jzm", columns, rows, key=key)
  with jazmin.open("people.jzm", key=key) as reader:
      ...
  jazmin.write("people.jzm", columns, rows, password=password)        # or a password, in place of a key
  ```

  One of the two, not both; an empty password, and a key whose text is mistyped, are refused before a file is
  made (`JazminValidationError`, `JazminKeyError`). A password is made into the key in `kdf_iterations` rounds
  (600,000 when not given; 1,000 to 10,000,000): more rounds make each guess slower, and opening the file too. A
  key that is lost cannot be made again, and a password is as strong as it is hard to guess. Take a key from
  the environment or a secrets store, not from a source file or a command line. Measured, 200,000 rows of 9 columns from tuples, five runs: 613 to 640 ms and 15.9 to 16.0 MB with a key,
  against 603 to 645 ms and 15.5 to 15.8 MB with no key; 713 to 736 ms with a password of 600,000 rounds
  (TASKS H-44: the key is made from the password twice).
- **Shared with access keys:** with `access` the file's key is its owner key, which reads everything, and each
  access key reads only the rows and the columns of its grant.

  ```python
  owner = jazmin.generate_key()                    # the owner's key: it reads all, and only it writes the file
  thandi = jazmin.generate_access_key(owner)       # "jza1-...": give it to Thandi
  jazmin.write("pay.jzm", columns, rows, key=owner, access={
      "partition_by": "branch",                    # rows are divided by this column's value
      "column_groups": {"pay": ["salary", "bonus"]},   # columns that only some keys read
      "grants": [{"key": thandi, "rows": ["George"], "columns": ["*"], "label": "Thandi"}],
  })
  with jazmin.open("pay.jzm", key=thandi) as reader:   # the rows of George, without salary and bonus
      ...
  ```

  `partition_by` names a `string` or `int` column; a partition is named by the value as text. A grant's `rows`
  is `"*"` for every partition, or a list of them; its `columns` is `"*"` for every column group, or a list of
  their names, where `"*"` in the list is the columns in no group. Say both: one left out is all of them too, with
  a `FutureWarning` (since 0.7.0; see [Granting and revoking](#updating)). Give the rows a
  partition at a time: a chunk holds rows of one partition, so each change of partition starts a chunk; or give
  `regroup=True`, which stores each partition's rows together in the order the other libraries keep (200,000 rows
  in 100 partitions given mixed: 0.27 s, 30 MB and a file of 1.0 MB, against 5.4 s, 120 MB and 25 MB). With
  `tables`, each table has its own `partition_by` and `column_groups`, and `access` has the grants. A key of
  another owner, a column in two groups, a group a grant names that no table has, and `access` with a password
  or without a key are refused before a file is made.

  A grant may be limited: `"expires"` is a datetime with a time zone, after which the readers refuse its key
  (`JazminAccessExpiredError`; a grant whose time has passed when the file is written is left out), and
  `"unlock_token"` makes it an online grant, whose key opens the file only together with the token:

  ```python
  token = jazmin.generate_unlock_token()           # "jzu1-...": keep it, and give it out when you choose
  grant = {"key": thandi, "expires": datetime(2030, 1, 1, tzinfo=timezone.utc), "unlock_token": token}
  ...
  jazmin.open("pay.jzm", key=thandi, unlock_token=token)   # without the token: JazminUnlockRequiredError
  ```

  It is the reader that refuses a key past its time, so the limit holds for whoever reads with this software.
  An online key is useless without its token; write the file again with the same token and the tokens you gave
  out still open it. A grant's `"files"` (`"*"` or a list of file groups) gives its key the stored files and
  saved shapes of those groups ([embedded files](#writing)). Measured, 200,000 rows of 9 columns from tuples, a country at a time, five runs: 605 to 648 ms and 16.3 to
  16.6 MB shared (6 partitions, 2 column groups, 2 access keys), against 597 to 626 ms and 15.4 to 16.0 MB
  with no key and 589 to 618 ms with a key.
- **Locks and masked columns** (since 0.3.0): in a shared file, a stored file can be behind a lock, and a
  column can be masked under one. A key that sees the file, or was granted the column, reads it once
  `reader.unlock` opens the lock; until then a masked column shows what its mask says.

  ```python
  token = jazmin.generate_file_unlock_token()        # "jzf1-...": keep it, and give it out when you choose
  locks = [
      {"id": "contracts", "password": "a long passphrase"},
      {"id": "pay", "unlock_token": token, "key_service": "https://keys.example.com/jazmin"},
  ]
  columns = [
      {"name": "id", "type": "int"},
      {"name": "branch", "type": "string"},
      {"name": "account", "type": "string", "mask": {"lock": "pay", "show": {"keep_format": True, "last": 4}}},
      {"name": "salary", "type": "decimal", "mask": {"lock": "pay", "rows": {"grade": {"gte": "M1"}}}},
      {"name": "grade", "type": "string"},
  ]
  grants = [{"key": thandi, "rows": ["George"], "columns": ["*", "mask.account"]}]
  with jazmin.Writer("pay.jzm", columns, key=owner, access={"partition_by": "branch", "grants": grants}, locks=locks) as writer:
      writer.write_rows(rows)
      writer.add_file("contract.pdf", file="contract.pdf", lock="contracts")
  with jazmin.open("pay.jzm", key=thandi) as reader:
      reader.masked                                   # account: shown as account_shown, "••••-••••-••••-4821"
      reader.unlock("pay", unlock_token=token)        # now "account" is one of reader.columns
  ```

  **A masked column as one column** (since 0.6.0). `find` and `rows` give the columns as stored
  (`account_shown`, and `account` once unlocked); with `masked="merge"` they give one `account` column, as the
  viewer shows it and as JavaScript's `maskedView` does:

  ```python
  reader.find({"branch": "George"}, masked="merge")       # 'account': '••••-••••-••••-4821' until its lock is open
  reader.rows(masked="merge", reveal_masked=False)        # what values show, also once unlocked
  reader.rows(masked="merge", reveal_masked=["account"])  # only these columns give their values
  reader.masked_view()                                    # {'columns': [...], 'select': [...]}; None: no masked column
  reader.to_csv("pay.csv")                                # merged; masked="raw" for the columns as stored
  ```

  A row's value is its unmasked value when it has one, else its value when the lock is open and the column is
  revealed, else what it shows (the shown column, or `••••`). A column that may hold what values show is text.
  `select` names the view's columns, in the order wanted; a filter names the columns as stored. A `select` names
  a column once, with `masked="raw"` too: `select=["id", "name", "id"]` is a `JazminValidationError`, `Column 'id'
  is in select more than once`, from `rows`, `find`, `to_columns`, `to_arrow`, `to_arrow_ipc`, `to_pandas` and
  `to_csv` (since 0.7.0: up to 0.6.0 a row held the column once and the Arrow stream twice).

  `to_pandas`, `to_arrow`, `to_arrow_ipc` and `to_columns` give the columns as stored too, and take the same
  two arguments (since 0.7.0): `reader.to_arrow(masked="merge")` has one `account` column, which is text until
  its lock is open, and `reader.to_pandas(masked="merge", reveal_masked=False)` keeps what values show.

  A lock has its `id`, and a `password`, an `unlock_token` (`jzf1-...`, from
  `jazmin.generate_file_unlock_token()`) or both; when wanted `iterations` (the password's PBKDF2 rounds, 600,000
  when not given) and `key_service` (where viewers get the token, when it is not the file's
  `package["keyService"]`). Keep an online lock's token: a file written again with it is opened by the tokens
  you gave out. A column's `mask` names its `lock`, and when wanted what a masked value shows (`show`:
  `"none"`, the default, `{"last": 4}`, `{"first": 1, "last": 2}`, `{"keep_format": True, "last": 4}`, or
  `{"column": "band"}`, a column you fill) and which rows are masked (`rows`, a filter: the others' values go to
  `<column>_unmasked`, which the keys granted the column read without the lock). The writer makes
  `<column>_shown`. A masked column is in a column group of its own, `mask.<column>`: a grant of every column
  (`"columns": "*"`) has it, and a list of groups has it when it names it. A string, int, float, decimal,
  datetime or bool column can be masked, not the partition column. With `tables`, each table's columns have
  their own masks. Measured, 200,000 rows of 9 columns from tuples in a shared file, five runs: with two masked
  columns (one showing its form, one its first and last letters in half the rows) 570 to 586 ms and 18.4 to
  18.7 MB, against 472 to 491 ms and 17.6 to 18.1 MB with none; with 20 stored files of 256 kB, half of them
  locked, 550 to 564 ms and 18.0 to 18.4 MB.
- **Embedded files** (since 0.3.0): a file may store other files, such as a page, its styles, images and
  documents, with no key, with a key or with a password.

  ```python
  with jazmin.Writer("report.jzm", columns, package={"entry": "index.html", "title": "Report"}) as writer:
      writer.write_rows(rows)
      writer.add_file("index.html", "<h1>Report</h1>")              # text is stored as UTF-8
      writer.add_file("img/logo.png", logo_bytes, actions={"save": False})
      writer.add_file("video/intro.mp4", file="intro.mp4")          # read from disk, a block at a time

  jazmin.write("report.jzm", columns, rows, files=[{"path": "index.html", "content": "<h1>Report</h1>"}])
  ```

  `add_file` may be called at any time before the file is finished. A path is relative, with `/` between its
  parts, and is stored once; the same bytes under several paths are stored once. `type` is the media type
  (else from the path's extension), `actions` what viewers may do with the file (`open`, `save`, `print`,
  `pdf`, `image`, `list`: they steer viewers, and do not stop whoever opens the file from reading it; `"pdf"`
  may be page settings for the file's PDFs instead, such as `{"format": "A4", "landscape": True}`).

  `package` is the document's settings, with the names `Reader.package` gives them back under, so the settings
  of one file can be given to another:

  ```python
  package = {
      "title": "Report",
      "allowedOrigins": ["https://api.example.com"],     # what the document may load from and send to
      "online": "optional",                              # or "required": only with an origin
      "allowWasm": True,
      "pdf": {"format": "A4", "landscape": True, "margin": {"top": "12mm"}, "scale": 0.9},
      "pages": [                                         # shown as tabs; the first opens first
          {"path": "index.html", "title": "Summary"},
          {"path": "people.html", "title": "People", "table": "people", "actions": {"print": False}},
      ],
      "files": ["lib/", "style.css"],                    # the document's own files, kept out of viewers' lists
  }
  ```

  `entry` is the stored file that opens first; with `pages` it is one of them, the first when not given. A
  setting that is not known is refused; `keyService` is the owner's key service for the file's online locks.
  `edit` is what the document may change (spec 7.9): `{"key": ["claim"], "columns": ["status"], "add": True,
  "delete": False}`, and `table` when it is not the first; the key's columns are string, int, decimal, datetime or
  bool columns, and with `add` every column that can't be empty is set by a change. `masks` is how viewers show
  masked columns' revealed values, by column: `{"card": {"reveal": "value", "seconds": 30, "whenHidden": True,
  "idleSeconds": 120, "export": False}}` (seconds from 0 to 86400). Changes come back as change files
  ([Change files](#change-files)). With a key or a password nothing
  of a stored file or of its path is in the clear. A file given as `file=` is read twice, and must not change
  meanwhile; `content` is held in memory by you, so give large files as `file=`. In a file shared with access keys a stored file or a saved shape in
  the group `"*"` (none given) is for every key, one in a group named as a partition for the keys granted it,
  and a grant's `"files"` gives its key other groups (`"*"` for all).
  Measured, a file of 300 MB of random bytes, five runs: from disk in 4.7 to 6.1 s with 12.6 to 13.3 MB of
  memory (with a key 4.5 to 5.8 s and 13.2 to 13.4 MB); from `bytes` in 5.0 to 6.2 s, with the 300 MB you hold.
- **Saved export shapes** (since 0.3.0): a file may keep export shapes by name, for viewers to offer and for
  `reader.to_json("name")` and `to_xml` to run.

  ```python
  by_country = {"$groupBy": "country", "$rows": {"country": "country", "people": {"$count": True}}}
  jazmin.write("people.jzm", columns, rows, shapes=[
      {"name": "People by country", "shape": by_country, "description": "How many people live in each country", "default": True},
  ])
  with jazmin.open("people.jzm") as reader:
      print(reader.to_json("People by country"))
  ```

  A shape is a dict as `Reader.shapes` gives it back: `name` (1 to 200 characters, once in the file) and `shape`,
  and when wanted `description`, `default` (at most one for each group), `table` (the table it reads: the first
  when not given) and `groups`. Each is checked against the tables before anything is written: one that would
  not run is a `JazminValidationError` that names the shape and the mistake; in a file shared with access
  keys, also against every key that sees it.
- **Links between tables** (spec 6.6): `links=[{"name": "client", "from": {"table": "transactions", "columns":
  ["clientId"]}, "to": {"table": "clients", "columns": ["clientId"]}}]`, checked against the tables before anything
  is written and kept in the metadata. `Reader.links` reads them back, and `Reader.check_links(limit=10)` checks
  each against the rows the key sees: `missing`, `empty`, `duplicate_targets` and their `examples`.
- **Text orders** (spec 6.7): a key of `sorted_by` may be `{"column": "name", "nocase": True, "natural": True}`,
  a string column sorted ignoring case and accents, with the numbers inside it by value, or either. `Reader.sort`
  reads such an order back (`Reader.sorted_by` keeps its plain leading keys); appends and updates keep it.
- **Tables of other packages** (since 0.5.0): `jazmin.write("people.jzm", rows=frame)` writes a pandas
  `DataFrame`, a pyarrow `Table`, `RecordBatch` or `RecordBatchReader`, or a polars `DataFrame`, with the table's own
  columns, or those you give. `Writer.write_rows`, `append` and `update` take one in place of rows too. Needs pyarrow 14 or later.
  Section 27.7 of the [user guide](https://github.com/SmithSoft-Studios/JAZMIN/blob/main/docs/USER-GUIDE.md#27-python-guide)
  says which types become which. Measured (five runs, 200,000 rows of seven columns, memory above what the data takes):

  | Written from | Time | Memory |
  |---|---|---|
  | a pyarrow `Table` | 281 to 374 ms | 1.5 MB |
  | a pandas `DataFrame` | 307 to 384 ms | 2.0 MB |
  | tuples made beforehand | 345 to 421 ms | 1.5 MB |
  | `frame.to_dict("records")` | 903 to 966 ms | 48.3 MB |
- In rows, numpy values are not Python values, and are refused. A writer is for one thread at a time.

Measured (in Docker on one machine, five runs, a new process each): 200,000 rows of 9 columns, one of each scalar
type and a json column, written from a generator of dicts in 671 to 1,135 ms (four of the five runs 671 to 693
ms) and from tuples in 611 to 650 ms, with 14.5 to 14.8 MB of memory; making the same rows and throwing them away
took 199 to 204 ms and 11.4 to 11.5 MB. The file is the one the core writes from Rust (2.82 MB). By type,
200,000 values of one column, rows made beforehand: int 13 to 56 ms, bool 11 to 14, binary 14 to 18, float 24 to
34, string 40 to 44, datetime 49 to 55, decimal 68 to 77, json 111 to 118. Lists and objects: 200,000 rows of
an id and a list of up to three dicts (a name, a `Decimal`, a bool and a list of text) in 480 to 502 ms and 14.2 to
14.5 MB, of which making the rows is 135 to 141 ms; the file, 1.73 MB, holds the rows the core writes from Rust.
The same rows in a `json` column: 584 to 605 ms and a file of 2.16 MB. With indexes (the 200,000 rows of 9 columns,
a sorted index on four columns, a trigram index on the name, and a sort order): 946 to 992 ms from tuples and
1,035 to 1,062 ms from dicts, with 42.9 to 43.3 MB, against 618 to 639 ms, 674 to 719 ms and 14.7 to 14.8 MB
without them in the same runs; the file, 4.84 MB, is the size of the one the core writes from Rust, and the
JavaScript library gets the same rows from it as from the JavaScript writer's for 15 filters. The memory of
indexes grows with the rows (TASKS H-42).

**Progress while writing** (since 0.6.0). `jazmin.write`, `jazmin.Writer`, `jazmin.from_csv` and
`jazmin.import_csv_file` take `progress=report`: `report` is called with
`{"stage": "write", "done": 200000, "total": None}` after each chunk of rows (the rows written so far, of all
tables; the total is not known) and with `{"stage": "indexes", "done": 1, "total": 2}` after each of a table's
indexes. An exception it raises stops the writing and comes out of the call that was writing; with `progress`,
Ctrl+C stops it between two chunks too. `jazmin.write` and a `with` block then leave no file. `report` must not
use the writer. Measured on 1,000,000 rows from CSV (245 calls, three runs): 808 to 827 ms with it, 804 to 829 ms
without.

### Updating

`jazmin.update` changes a file's rows and metadata and writes it again in its place (spec 11.1), as the
JavaScript library's `update` does (since 0.3.0):

```python
done = jazmin.update(
    "people.jzm",
    insert=[{"id": 9000, "name": "Lerato"}],                   # added after the others
    upsert=[{"id": 20, "name": "Thandi"}], key_columns=["id"],  # replaces the row with id 20, or is added
    delete={"country": "NA"},                                  # a filter of the rows to delete
    set={"active": False}, where={"id": {"lt": 10}},           # set in the rows the filter matches
    metadata={"version": 2},                                   # merged into the file's
)
# {'row_count': 404, 'inserted': 1, 'updated': 10, 'deleted': 99}
```

- Rows are dicts by the columns' names, or tuples, as `write` takes them. An upserted row takes the place of the
  first row with its key; later rows with that key go. Keys compare by value: `-0.0` is `0.0`, and decimals
  compare by value. `where={}` sets the values in every row.
- These changes are for the file's first table. `tables={"countries": {"insert": [...], "delete": {...}}}` gives
  other tables' changes by name (the same names: `insert`, `upsert`, `key_columns`, `delete`, `set`,
  `where`). The result then has `tables`, the counts of each table named there.
- In a sorted table, inserted and upserted rows go to their place in the order, and so do rows whose sort columns
  `set` changes.
- Indexes, the sort order, column descriptions and metadata carry over. A file with a key or a password needs it
  (`key=` or `password=`), and is written again with it.
- The new version is written beside the file, flushed to disk, and takes its place only when complete: if a row
  is refused or anything fails, the file is as it was and nothing is left beside it. Python's lock is released
  while the file is read and written.
- One writer at a time (since 0.6.0): `<file>.lock` is held while it works, as for `jazmin.append`, and an update or
  an append that finds another writer's lock fails with `OSError`. If a program was killed while it wrote, delete the
  lock file. In 0.3.0 to 0.5.0 an update took no lock: rows another program appended meanwhile were lost.
- A file shared with access keys is updated with its owner key (since 0.4.0). `revoke=["jza1-..."]` takes keys' access away, and
  `grants=[{"key": "jza1-...", "rows": ["ZA"], "columns": "*", "label": "Thandi"}]` gives access, as in `jazmin.write`. A grant of a
  key that has one **replaces it whole**: `rows` or `columns` left out mean every one. Only its `edit` limit is kept
  unless you give one (`{}` for no limit). Keys not named keep their grants, an online key its unlock token; a grant
  that has expired is dropped. A revoked key opens nothing of the new version, but still opens an old copy.
- Stored files, the document's settings and saved shapes stay as they are, for the keys that saw them (since 0.4.0). Stored files
  are copied a block at a time and stay compressed as they are unless you give `codec` or `level`.
- Locks and masked columns stay too (since 0.4.0): the passwords and unlock tokens already given out open the new version. A row
  added or changed is masked, or not, by the mask's `rows`. Set the masked column itself: the columns made from it
  (`<column>_shown`, `<column>_unmasked`) are refused in `set`. A column masked in some rows only cannot be one of the
  `key_columns`.
- `add_files=` and `remove_files=` (since 0.5.0) change the stored files, `add_shapes=` and `remove_shapes=` the saved
  shapes, as `write` takes them in `files` and `shapes`: one whose path or name is there already is replaced whole.
  `package=` is the document's settings, in place of all the file has; a file they name cannot be removed. Wrong paths,
  names and settings are refused before the new version is written.
- Settings that allow no more than a key's limit does (`edit`, spec 7.9.1) leave a shared file without that limit. If
  you allow more again later, grant the key again with its limit.
- `indexes={"name": ["sorted", "trigram"], "note": None}` (since 0.5.0) gives the indexes a column has afterwards; columns
  not named keep theirs. The first column of the sort order gets no sorted index: the order finds its values.
- `columns=[...]` (since 0.5.0) gives lists and objects new fields at the end of their objects, as `append` takes them.
  The rows already there have null in them.
- `sorted_by=[...]` (since 0.5.0) puts every row in a new order, as `write` takes it (`[]` for none). Rows equal in it
  keep the order they had. Up to 25,000 rows, or about 32 MB of them, are sorted in memory; more go through temporary
  files in the system's temp folder, each encrypted with a key made for it and never kept. The old first sort column
  gets a sorted index, unless `indexes` names it.
- `add_tables=[{"name": "visits", "columns": [...], "rows": visits}]`, `remove_tables=["old"]` and
  `rename_tables={"tx": "transactions"}` (since 0.5.0) change the file's tables, and `links=[...]` the links between
  them. `rows` is any iterable, or a pandas or Arrow table, read while the table is written, so the rows need not all
  be in memory. Saved shapes, links and the document's settings follow a new name, and a table they read is not removed.
- `compact_indexes=True` (since 0.5.0), also in `jazmin.write`, makes the sorted indexes much smaller on whole numbers,
  dates and texts that start alike. JAZMIN 1.2 and later read them; older readers refuse the file. An update and an
  append keep them as the file has them. Python 0.4.0 and older can fail to look up text in such a file.
- `progress=report` (since 0.5.0) calls `report` with `{"stage": "write", "done": 200000, "total": 1000000}` as the update
  goes; the stages are `sort`, `write` and `indexes`. An exception it raises stops the update, and so does Ctrl+C: the
  file is then as it was.
- `locks=[{"id": "contracts", "password": "a new passphrase"}]` (since 0.5.0) adds a lock or changes one, and
  `remove_locks=["pay"]` removes one: its files stay, unlocked. The old password does not open the new version, but still
  opens copies of the old one. `"online": True` goes on with the unlock token the lock has. A lock that a masked column
  is under cannot be removed.
- `masks={"phone": {"lock": "pay", "show": {"last": 4}}, "salary": None}` (since 0.5.0) masks columns of a shared file,
  or changes or takes away (`None`) the masks they have. Every key that had the column gets it masked, or reads it again;
  no other key gets it. Filters, `set` and `key_columns` in the same update name the column itself, and find its values
  in every row.

Measured with one stored file of 100 MB (1,000 rows, a key, 9 rows deleted, six runs each in Docker on one machine): 541
to 574 ms for text and 478 to 516 ms for random bytes, with 3.1 to 3.4 MB of memory above the start; the JavaScript
library, the same files: 1.6 s and 1.7 to 1.8 s, with 86 to 103 MB. A shared file of 300,000 rows with a masked column,
the same way: 364 to 425 ms with 4.7 to 7.0 MB, and 444 to 476 ms with 106 to 109 MB in JavaScript.

Measured (in Docker on one machine, five runs, a new process each): 200,000 rows of 9 columns, with the rows of NA
deleted, a column set in 20,000 rows, 1,000 rows upserted and 1,000 inserted, all made in Python: 413 to 424 ms, with
21.8 to 21.9 MB of memory (11.7 MB is Python with the package loaded). The same update from Rust, in the same session,
343 to 353 ms; the JavaScript library, 1.3 to 1.9 s and 188 to 190 MB.

**Granting and revoking** (since 0.6.0). In a file shared with access keys, its owner gives a key access
or more of it, and takes it away, as the JavaScript library's `grantAccess` and `revokeAccess` do:

```python
jazmin.grant_access("team.jzm", owner, thandi, rows=["ZA", "NA"])       # more rows; all else as she has it
jazmin.grant_access("team.jzm", owner, thandi, label="Thandi (audit)", edit={"columns": ["note"]})
jazmin.grant_access("team.jzm", owner, sipho, rows="*", columns="*")    # a new key: say its rows and its columns
jazmin.revoke_access("team.jzm", owner, sipho)
```

- **Who the file is shared with** (since 0.7.0). `reader.access` is `None` for a file that is not shared. With the
  owner key it has `grants`: a list of dicts with `key_id`, `rows`, `columns`, `files`, `label`, `mode`
  (`'offline'` or `'online'`), `expires`, `edit`, `edit_lost` and `edit_unreadable`, so a grant or a revocation
  can be checked. A grant is named by its key's id, which `jazmin.access_key_id(key)` gives for a key: no key is
  in the list, so it can be shown and logged. With an access key it says what that key is: `key_id`,
  `visible_partitions`, `visible_column_groups`, `online`, `expires`, `edit`.
- `grant_access` takes `rows` (`"*"` or a list of partitions), `columns` (`"*"` or a list of column groups),
  `label` and `edit` (the key's limit on what it may send back, as a grant takes it; `{}` for none). A key that
  has a grant keeps what is not given: its rows, column groups, label, the time it expires, that it is an online
  key and its unlock token, its file groups and its limit. So a key granted again is never widened by accident.
  `jazmin.update(file, grants=[...])` puts a whole grant in the place of the old one instead.
- A key with no grant, or one whose time has passed, gets every row and column group unless told otherwise.
- **Say a grant's rows and its columns** (the warning since 0.7.0). `"*"` is all of them. A grant that
  leaves out its rows or its columns opens all of them too, so a line left out by mistake gives a key the whole
  file: `write`, `Writer`, `update` and `append` then give a `FutureWarning` at the line that gave the grant, and
  so does `grant_access` for a key with no grant. The next major version refuses such a grant, as the Java library
  does; `python -W error::FutureWarning` refuses it now, before anything is written. A key that has a grant and is
  granted again by `grant_access` keeps what it is not given, with no warning.
- Both are updates: the file is written again with secrets of its own, one writer at a time, and what is refused
  (a key that is not the owner's, a column group the file has not) leaves it as it was. A revoked key opens
  nothing of the new version; copies of the old one stay readable to it. They give what `update` gives.

Measured (in Docker on one machine, a new process each, three runs): a shared file of 1,000,000 rows in 50
partitions. `grant_access` 582 to 619 ms, `revoke_access` 562 to 598 ms, each with 23 MB of memory.

**A key service** (since 0.6.0): the owner's side of online keys and online locks, as the JavaScript
library's `inspect`, `issueUnlockToken`, `listUnlockTokens`, `accessKeyOf`, `issueFileUnlockToken` and
`listFileUnlockTokens`:

```python
jazmin.inspect("statement.jzm")      # no key: {'file_id': '5b0c...', 'version': '1.0', 'encrypted': True,
                                     #   'password_protected': False, 'access_controlled': True, 'appended': False}
key_id = jazmin.access_key_id(user2)                                  # '3f9c2a...': names the key without giving it
token = jazmin.issue_unlock_token("statement.jzm", owner, key_id)     # 'jzu1-...'; or give the key itself
jazmin.list_unlock_tokens("statement.jzm", owner)                     # [{'key_id', 'label', 'expires', 'token'}, ...]
jazmin.access_key_of("statement.jzm", owner, key_id)                  # 'jza1-...': the key that id names
jazmin.list_file_unlock_tokens("statement.jzm", owner)                # [{'lock_id', 'kind', 'key_service', 'token'}, ...]
jazmin.issue_file_unlock_token("statement.jzm", owner, "vault")       # 'jzf1-...', for reader.unlock("vault", unlock_token=...)
```

- `inspect` reads the file's first 64 bytes and needs no key. A program with an online key sends `file_id` and its
  key's id to your key service, which answers with the token.
- `issue_unlock_token` is what the service calls before it hands a token out: it raises `JazminValidationError`
  for a key the file does not grant and for an offline key (which needs no token), and `JazminAccessExpiredError`
  once the grant's time has passed. `now=` (a datetime with a time zone) is the time to check at.
- `list_unlock_tokens` is for a service that stores the tokens and not the owner key. It lists every online key,
  also one whose time has passed. A token is the same after an update or an append, and new after
  `rotate_owner_key`.
- All but `inspect` and `access_key_id` need the owner key: another key raises `JazminKeyError`, and an access key
  or a file that is not shared `JazminValidationError`. None of them changes the file.

**New keys** (since 0.6.0), as the JavaScript library's `rotateKey` and `rotateOwnerKey`:

```python
jazmin.rotate_key("people.jzm", key=old, new_key=jazmin.generate_key())       # or password=, new_password=
done = jazmin.rotate_owner_key("team.jzm", owner)                             # new_key= to choose the new owner key
done["owner_key"]                    # 'jzk1-...': the owner key from now on
done["access_keys"]                  # [{'previous': '3f9c...', 'key': 'jza1-...', 'label': 'Thandi', 'online': False,
                                     #   'expires': None, 'unlock_token': None}, ...]
```

- `rotate_key` writes the file again under the new key, or the new password (made into its key in
  `kdf_iterations` rounds, 600,000 when not given): only that opens the result. Nothing of the file's earlier
  versions is left under the old key. It gives `{"bytes": <the new size>}`. A file with no key has none to change;
  a shared file takes `rotate_owner_key`.
- `rotate_owner_key` is for an owner key that someone else may know. An access key says whose it is, so every
  grant gets a new one, in the file's order of grants: `previous` is the id of the key the grant had. A grant keeps
  its rows, columns, file groups, label, the time it expires and its limit; an online grant gets a new unlock
  token; a grant whose time has passed is left out. The old owner key, access keys and unlock tokens open nothing
  of the new version. What it gives is the only record of the new keys: keep it.
- Copies of the old version that are already out stay readable with the old keys: a new key protects what is
  written from now on.
- Both are updates: one writer at a time, and what is refused leaves the file as it was.

**Compacting** (since 0.6.0). `jazmin.compact("people.jzm")` is an update with no changes, as the
JavaScript library's `compact` is: the file is written again in full, so what appends left behind is gone (the rows
they deleted or replaced, the earlier versions, and a piece of each index per append).

```python
done = jazmin.compact("people.jzm")          # key=, password=, progress= as for update
# {'row_count': 905000, 'bytes_before': 5362993, 'bytes_after': 4827712}
```

The sizes are read while the file is held, so they are of the version read and the version written. The other
keywords are an update's for how the file is written: `codec`, `level`, `chunk_rows`, `chunk_bytes`, `indexes`,
`sorted_by`, `compact_indexes`. Not yet: `regroup` (each partition's rows together in a shared file) and the count
of expired grants left out, which the JavaScript library's has.

Measured (in Docker on one machine, a new process each, three runs): a file of 1,000,000 rows of five columns after
five appends that each added 1,000 rows and deleted 20,000, so 905,000 rows. Compacted in 637 to 639 ms with 23 MB
of memory, 5,362,993 bytes to 4,827,712; with `progress` (221 calls) 619 to 665 ms. The JavaScript library, a file
made the same way: 561 to 587 ms with 150 to 151 MB.

### Appending

`jazmin.append` adds to a table of a file without writing the file again (spec 11.2), as the JavaScript library's
`append` does (since 0.3.0):

```python
done = jazmin.append(
    "people.jzm",
    insert=[{"id": 9000, "name": "Lerato"}],                   # added after the table's rows
    upsert=[{"id": 20, "name": "Thandi"}], key_columns=["id"],  # the rows with id 20 deleted, this one added
    delete={"country": "NA"},                                  # a filter of the rows to delete
)
# {'row_count': 490, 'inserted': 1, 'updated': 1, 'deleted': 33, 'append_count': 1, 'deleted_row_count': 34,
#  'expired_grants_removed': 0}
```

- Rows are dicts or tuples, as `write` takes them. Of several upserted rows with one key, the last is kept.
  `table=` names the table (the first when not given); `metadata=` is merged into the file's.
- Only the new rows are written, after the file's last version, which is not changed: a reader that opened the
  file before keeps reading it. Deleted rows stay in the file until it is written again whole (`jazmin.update`).
- In a sorted table, the rows are put in its order and must sort at or after its last row, deleted or not.
- A file with a key or a password needs it; the new rows are encrypted with the file's own keys.
- `<file>.lock` is held while it works: an append that finds another writer's lock fails with `OSError`. If
  anything fails, the file is as it was. Python's lock is released while the file is read and written.
- `progress=report` (since this version) calls `report` with `{"stage": "write", "done": 5000, "total": None}` as
  each chunk is written (`"indexes"` as a table's indexes are built), as `update` does; `total` is None, since an
  append does not know how many rows are to come. An exception it raises stops the append, comes out of the call,
  and leaves the file as it was; Ctrl+C stops it too.
- A file shared with access keys takes appends from its owner key (`key=` the owner's `jzk1-...`): the new rows go
  to their partitions, each access key sees what its grant opens of them, and every grant stays as it was. An
  access key is refused with `JazminKeyError`.
- Since 0.4.0, rows of a partition the file did not have open for the keys that are granted it, by name or with every partition.
  Grants that have expired are left out of the new version; `expired_grants_removed` in the result counts them. The
  file keeps its secrets: write it again with `jazmin.update` to lock out whoever kept those of an old version.
- Locks and masked columns stay (since 0.4.0), and the rows added are masked, or not, by the mask's own rule.
- Lists and objects can be given new fields (since 0.4.0): `columns=[{"name": "tasks", "type": "list", ...}]` has the
  whole definition of each, as `write` takes it, with the new fields at the end of its objects. They must allow null,
  which the rows written before have in them. A whole new column needs the file written again, in every library.
- `add_files=` (since 0.4.0) stores files, each a dict as `write` takes them in `files=`, and `remove_files=` names the paths of those
  to remove. A file whose path is stored already is replaced. The files that stay are not written again, and bytes the
  file has already are not stored twice. In a shared file each key sees the files of its groups, also of a group the
  file did not have until then. A file that the document's settings name can be replaced, not removed. The bytes of a
  removed or replaced file stay in the file until it is written again whole (`jazmin.update`).
- `grants=` (since 0.4.0) grants keys access to a shared file, or more of it: dicts as `write` takes them in `access`, each in place of
  the key's old grant, whose limit (`edit`) it keeps unless one is given; an online key keeps its unlock token. The rows before are opened too, and nothing is
  written again but the key slots. The file keeps its secrets, so a grant that opens less in any way (rows, columns,
  files, an earlier expiry, online where it was not, another unlock token) is refused: `jazmin.update` does that, and
  revokes keys. It also makes an online key an offline one.

Measured (in Docker on one machine, the package copied into the container, a new process each): 200,000 rows of
9 columns, 1,000 rows inserted, 1,000 upserted by id and the 33,167 rows of NA deleted, all made in Python: 73 to
78 ms, with 20.0 to 20.2 MB of memory. The same append from Rust in the same session: 59 to 64 ms.

### Change files

A document whose package has `edit` takes changes to its rows as change files (spec 7.9), as the JavaScript
library's `writeChanges` and `applyChanges` make and apply them (since 0.3.0):

```python
with jazmin.open("claims.jzm") as document:
    change = jazmin.write_changes(document, {
        "update": [{"claim": "C-1", "status": "paid"}],   # the key and the columns that change
        "add": [{"claim": "C-9", "status": "new"}],       # the key and the columns it sets
        "delete": [{"claim": "C-2"}],                     # the key alone
    })                                                    # bytes, to send
done = jazmin.apply_changes("claims.jzm", change)
# {'sender': None, 'file_changed': False, 'updated': 1, 'added': 1, 'deleted': 1, 'conflicts': [], 'refused': []}
```

- `write_changes` checks what the sender can (the columns the document lets change, one change per row, rows
  that are there or, to add, are not, the values' types), and records the values the sender saw. A file with a
  key or a password gives it (`key=`, `password=`), and the change file is sealed with it.
- `apply_changes` checks every change again against the document's settings as they are now. A change to a row
  that changed since the sender's copy, an added key that is there and a row that is gone are held as
  `conflicts` (`{"op", "key", "kind": "changed" | "exists" | "missing"}`, and for `changed` the `columns` with
  the values `before`, `wanted` and `now`); `overwrite=True` applies them too. A change the document does not
  allow is `refused` (`{"op", "key", "reason"}`). `dry_run=True` writes nothing. The changed rows are appended.
- In a file shared with access keys, `write_changes` takes the file opened with the sender's access key: the
  change file is sealed with its submission key and holds only what its limit lets it send.
- The owner applies them with the owner key: the sender is the grant whose submission key opens the change file
  (`key_id=` names it when you know it; `sender` in the result is its key id), and its changes are refused
  outside its partitions, column groups and limit. A grant that expires takes a change file written and received
  (`received_at=`, a `datetime` with a time zone; now when not given) at or before it expires.
- **Limits per key** (spec 7.9.1): a grant's `edit` narrows what its key may send back, as in the JavaScript
  library: `{"key": ipc, "rows": "*", "edit": {"columns": ["ackNote"], "add": False, "delete": False}}`. A limit
  can only narrow: one that names a column the document doesn't let change, or one outside the grant's column
  groups, or allows adding or deleting where the document doesn't, is refused (`JazminValidationError`). The file
  then keeps the document's settings as `editByKey` (`Reader.package` gives them as `edit`) and names the writer
  feature `edit-limits`. The limit stays in the file when the document's settings are changed to allow no more than it
  does, and holds when they allow more again.
- In a sorted table, changes to rows that do not sort at its end write the file again, as `jazmin.update` does.

Measured (in Docker on one machine, the package copied into the container, a new process each, five runs): a
document of 200,000 rows with a sorted index on its key, 1,000 rows updated, 100 added and 100 deleted. The change
file is made in 60 to 63 ms and applied in 86 to 97 ms (one first run took 571 ms), with 19.7 to 20.0 MB of memory.
From Rust in the same session: made in 31 to 33 ms, applied in 73 to 102 ms.

### CSV

CSV out and in (spec 10.2), with the same rules and the same text as the JavaScript and .NET libraries: all of them
run one set of vectors, [spec/conformance/csv.json](../spec/conformance/csv.json). Since version 0.6.0.

```python
with jazmin.open("customers.jzm") as reader:
    text = reader.to_csv()                                         # every row, as text
    rows = reader.to_csv("za.csv", filter={"country": "ZA"}, select=["id", "name"], limit=1000)   # to a file
    reader.to_csv("customers.tsv", delimiter="\t", newline="\n")

jazmin.from_csv("id,name\n1,Thandi\n2,\n", "people.jzm")           # text, or bytes of UTF-8: gives the row count
jazmin.import_csv_file("transactions.csv", "transactions.jzm", indexes=[("account", "sorted")])
jazmin.import_csv_file("za.csv", "za.jzm", columns=[{"name": "id", "type": "int"}, {"name": "name", "type": "string"}])
```

- `to_csv` writes a header of the columns' names and a record for each row that `filter`, `select`, `offset`,
  `limit` and `reverse` choose (as `find`). A null is an empty field and the empty text is `""`; a field is in
  quotes when it has a quote, a line end, the delimiter or white space at an end. A datetime is ISO 8601 in UTC,
  binary is Base64, a `json`, list or object value is JSON text, and a float that is no number is `NaN`,
  `Infinity` or `-Infinity`. `delimiter` is one character that is not a quote or a line end; `newline` is CRLF unless given, and can
  be LF or CR. Any other is a `JazminValidationError`, and nothing is written. With a path the CSV is
  written to that file as UTF-8, a block at a time, and the number of rows is given; a request that is refused
  (a column the table has not, say) makes no file and leaves the one that was there. Over a file that is there the
  CSV is written beside it (`<name>.<12 hex digits>.tmp`) and takes its place when it is whole: an export that
  fails part way (a damaged chunk, a full disk) leaves the file that was there as it was, and where none was it
  leaves none (since 0.7.0: up to 0.6.0 the part that was written stayed at the path, and it reads as a whole
  CSV). A pipe or a device at the path is written to as it is. A masked column is written as
  one column, as viewers show it (below, "A masked column as one column"); `masked="raw"` writes the columns as
  the file stores them.
- `from_csv` and `import_csv_file` take the first record as the names of the columns (one left out is `column1`,
  `column2` and so on). An unquoted empty field is null. A record may have fewer fields than the header, not more.
  Line ends are LF, CRLF or CR, and a byte order mark is passed over.
- Without `columns`, they are worked out from every record: an int, a float or a bool only when every value in
  the column is one (whole numbers among other numbers make a float), and text otherwise; nullable when a record
  has no value there. `infer_types=False` makes every column text, which keeps codes such as `0042`. The CSV is
  read twice: once for the columns, once for the rows.
- With `columns` (as `Reader.columns` gives them), the header's names are found among them in any order (one that
  is none of them, or that is there twice, is refused), a column the header leaves out is null, and each value is
  read as its column's type: a datetime as ISO 8601 with `Z` or an offset, binary as Base64, json as JSON text. So
  a file goes to CSV and back with every value. A value that is not of its type is a `JazminValidationError` with
  its line and column (`CSV line 3, column 'id': not a whole number that an int holds`), as in every JAZMIN
  library (the JavaScript and .NET libraries since 1.8.11; they convert what they can up to 1.8.10).
  List and object columns are not read from CSV.
- Every other keyword is the `Writer`'s: `metadata`, `indexes`, `sorted_by`, `key`, `password`, `access`,
  `chunk_rows` and the rest. CSV that is refused leaves no file.

Measured (in Docker on one machine, a new process each, three runs): a CSV file of 1,000,000 rows of five columns
(an int, quoted text, a float, a bool and a date kept as text), 70,000,033 bytes. The peak is the process's own.

| What | Time | Peak memory |
|---|---|---|
| `import_csv_file` (the columns worked out: read twice) | 798 to 803 ms | 19 MB |
| `to_csv(path)` | 422 to 438 ms | 19 MB |
| `from_csv(bytes)`, the 70 MB of CSV held by the caller (one run) | 817 ms | 85 MB |
| For comparison: rows as dicts into Python's `csv` module (one run) | 951 ms | 20 MB |
| The JavaScript library's `importCSVFile`, Node 24 | 1,574 to 1,626 ms | 326 to 375 MB |
| The JavaScript library's `exportFile(reader, 'csv', path)` | 567 to 604 ms | 177 to 180 MB |

The CSV that comes out is byte for byte the CSV that went in, from both libraries. The core reads and writes it a
block at a time, and no Python value is made of a cell.

### Serving embedded files

The same helpers the JavaScript library has, for serving a file's embedded files (spec 6.8) — invoices, photos or
videos stored with the records. A WSGI application for Flask, Django or `wsgiref`, and an ASGI one for Starlette or
FastAPI; standard library only, no new dependency.

```python
import jazmin
from wsgiref.simple_server import make_server

reader = jazmin.open("claims.jzm", key=access_key)      # what this key can see is what is served
app = jazmin.serve_files(reader, prefix="/files/")       # a WSGI app; serve_files_asgi(reader, ...) for ASGI
make_server("", 8080, app).serve_forever()               # GET /files/claims/CL-0015/photo-1.png
```

- **Byte ranges** (`Range: bytes=…`, one per request, 206) are served from the blocks they fall in, so a video
  streams and seeks without reading the whole file. Whole files stream a 256 KiB block at a time, with the file's
  SHA-256 checked at the end.
- **Caching:** each file's ETag is its SHA-256, so an unchanged file is answered 304.
- **Only what the key can see** is served; other files are 404, as if absent.
- **A file behind a lock** the reader has not unlocked is 403, decided before any header, so nothing of it is sent.
  `reader.unlock(...)` first to serve it; the lock state is checked live.
- **Pages and SVG are sandboxed:** they get the document's security policy and, by default, a sandbox.
- **A request outside the prefix, and a 404,** go to a `fallback` application when you pass one.
- **Your own server, interception or tests:** `jazmin.file_handler(reader)` gives
  `handle(path, *, method="GET", range=None, if_none_match=None)` → an object with `status`, `headers`, `body()`
  and `chunks()`, with no server; `jazmin.document_policy(reader.package)` builds the policy string on its own. The
  policy string is byte-for-byte the JavaScript and .NET libraries'.
- **A page opened from disk:** `jazmin.portable_script(file, name=...)` writes the `.jzm` as a script a page can load
  with `JazminBrowser.openScript()`, byte-for-byte the text the JavaScript (`portableScript`) and .NET
  (`JazminFile.PortableScript`) libraries write. `file` is a path or bytes; the file inside stays encrypted, so the
  page still needs the key.

### Rendering a document

`jazmin.render_pdf` / `jazmin.render_image` render a file's document in a browser you supply, as JavaScript's
`renderPdf` / `renderImage` do. Install [Playwright](https://playwright.dev/python/) (a test-time dependency — the
package itself depends on no browser) and pass a launched browser:

```python
import jazmin
from playwright.sync_api import sync_playwright

with sync_playwright() as p:
    browser = p.chromium.launch(channel="chrome")    # your own Chrome/Chromium; nothing is downloaded
    pdf = jazmin.render_pdf("report.jzm", browser=browser, key=access_key)
    png = jazmin.render_image("report.jzm", browser=browser)
    browser.close()
```

- The page gets the viewer's `window.jazmin` API (`jazmin.mode` 'print'), answered from the file, from the one shared
  source — so a document renders the same in Python, JavaScript and the viewer.
- `file` is a path, bytes or an open `Reader`; `entry` names the page (the package's `entry` by default). `filter`
  limits the document to those rows; `table_filters` ({table: filter or None}) gives another table its own.
- Only the package's files and its allowed origins are reachable. `render_pdf` resolves when the document calls
  `jazmin.ready()` (or with `wait_for="load"`); `timeout`, `on_ready` and `on_download` work as in JavaScript. Page
  settings follow the same precedence (A4 with backgrounds; `pdf_defaults`; package; file; stored page; the page's
  own; `pdf`). `render_image` takes `viewport` and `image`.
- `jazmin.check_page_settings(settings)` checks page settings (as JavaScript's `checkPageSettings`): a clean copy, or
  a `JazminValidationError`.

### Publisher signatures

`jazmin.verify_publisher` checks a file's publisher signature (spec 6.9.8), as the JavaScript and .NET libraries'
`verifyPublisher` do: who published it, that not one byte changed since, and the facts and code they signed.

```python
result = jazmin.verify_publisher("payslip.jzm", password=password)   # a path, or the file's bytes
if result["status"] == "certified":
    print(result["name"], result["registration"], result["document_kind"], result["code"], result["facts"])
```

- It trusts only the built-in roots, and **there are none yet**: they come when SmithSoft's certification service
  launches. Until then a signed file is `"signed"` (by a key that isn't a verified publisher, with no name), never
  `"certified"`; that it hasn't changed is checked now.
- The result is a dict: `status` (`"certified"`, `"withdrawn"`, `"superseded"`, `"signed"`, `"none"`, `"invalid"`,
  `"changed"` or `"not-verified"`), `reason`, `name`, `organization`, `registration`, `country`, `domain`, `kind`,
  `code`, `document_kind`, `credential`, `signed_at` and `timestamp` (datetimes in UTC), `cosigners`, `facts`,
  `facts_need_key`, `status_answer` and `checked_at`.
- `key=` or `password=` only read the facts of an encrypted file; one that doesn't open it leaves `facts` `None`.
  `revocation_list=` is a list you hold, and `status_answer=` an online answer for your own nonce
  (`{"answer": ..., "nonce": ...}`).

### Errors

| Exception | When |
|---|---|
| `jazmin.JazminFormatError` | The file is not a JAZMIN file, or is damaged |
| `jazmin.JazminKeyError` | No key, the wrong key or password, a key for a file that has none, or a row that this access key cannot see |
| `jazmin.JazminAccessExpiredError` | The access key has expired, or the clock is behind the time the file was written (a `JazminKeyError`) |
| `jazmin.JazminFileLockedError` | The embedded file is behind a lock that `reader.unlock` has not opened (a `JazminKeyError`). Since 0.3.0 |
| `jazmin.JazminUnlockRequiredError` | The access key is an online key and no unlock token was given (a `JazminKeyError`). Since 0.6.0: from `jazmin.open` it has `file_id` and `key_id`, what a program sends to the key service. In 0.2.0: every online key |
| `jazmin.JazminValidationError` | The request is wrong: an unknown column or table (or a column this access key cannot see), a bad filter, a row number out of range |
| `jazmin.JazminUnsupportedError` | A part of a file this version does not read yet |
| `OSError` (`FileNotFoundError`, ...) | The file could not be read from disk |
| `ValueError` | The reader was used after `close()` |
| `TypeError` | A filter that is not a dict, or a value in it that a filter cannot hold; in `update`, changes of the wrong kind (rows that are not a list, `set` that is not a dict) |

All the `Jazmin...Error` classes are `jazmin.JazminError`.

### Closing, threads and memory

- **Close the reader** (a `with` block, or `close()`): the file is then released at once, for every reader of it and
  every loop over its rows. On Windows the file can be removed or replaced straight after.
- **Rows are read a part of the table at a time,** as the loop asks for them, so a table larger than memory can be
  read row by row. `to_columns` and `to_pandas` hold the whole result, as their purpose is.
- **Other Python threads run while a file is read:** the lock on the interpreter is released while the core reads,
  decrypts and decompresses. One reader may be used from several threads.

## Keys and passwords

The cryptography is not this package's own, and not the core's: it comes from
[aws-lc-rs](https://github.com/aws/aws-lc-rs) (why: [docs/design/core-cryptography.md](https://github.com/SmithSoft-Studios/JAZMIN/blob/main/docs/design/core-cryptography.md)).
A key or password is never put in an exception or in a reader's `repr`. Python keeps text it was given until the
garbage collector frees it, so this package cannot wipe a key from memory: do not keep a key in a long-lived variable
you do not need, and take it from the environment or a secrets store, not from source code.

## Speed and memory

Measured, several runs each, never estimated. The file: 200,000 rows of 9 columns (one of each scalar type and a
`json` column), 3,054,631 bytes, written by `rust/bench/make-file.mjs`. Each run is a new process, in Docker on one
machine (Linux x86-64, Python 3.13); the peak is the process's own. Five runs each.

| What | Time | Peak memory |
|---|---|---|
| `import jazmin` alone | | 9.2 MB |
| Every row, one dict at a time (`for row in reader`) | 254 to 265 ms | 17.8 to 18.1 MB |
| A filter that selects 9,992 rows | 58 to 71 ms | 14.2 to 14.5 MB |
| `to_columns()`: all 1,800,000 values kept | 385 to 403 ms | 187 to 188 MB |
| `to_pandas()` (pandas alone holds 67 MB) | 800 to 842 ms | 266 to 268 MB |

As Arrow (since 0.3.0), measured the same way on the same file, with Python 3.13, pyarrow 26.0.1 and pandas 3.1.2
installed together (pandas then uses pyarrow, and holds 100 MB alone; pyarrow alone holds 52 MB):

| What | Time | Peak memory |
|---|---|---|
| `to_arrow_ipc()`: the stream, 22,215,848 bytes | 160 to 166 ms | 58 MB |
| `to_arrow()`: a pyarrow `Table` | 248 to 276 ms | 101 to 102 MB |
| `to_arrow().to_pandas()` | 455 to 484 ms | 194 to 201 MB |
| `to_pandas()`, here | 836 to 893 ms | 322 to 324 MB |

For comparison, the same file and machine: the Rust core alone reads every row in 104 ms (6.6 to 6.8 MB), the .NET
library in 87 to 92 ms (85 to 93 MB), the JavaScript library in 169 to 177 ms (149 to 151 MB). So Python pays about
150 ms to make 1,800,000 Python values and 200,000 dicts, and keeps the core's low memory when rows are not kept.

Where the time goes, by column type (200,000 values each, with the dict and the loop; best and worst of five):
`bool`, `float`, `int`, `binary`, `string` 22 to 34 ms each; `decimal` 50 to 54 ms; `datetime` 56 to 59 ms; `json` 73
to 77 ms.

`to_pandas` builds Python values first and lets pandas convert them, which is about half its time; `to_arrow` makes
no Python value for a cell. Known and not done yet: the stream is held twice for a moment (once by the core, once as
`bytes`), about 22 MB of the 101 here, and the core fills Arrow's columns from rows of values, not straight from the
file's own columns. Indexes and chunk statistics are used: 100 rows of one chunk of this file, by a range of `id`, take 13 to 24
ms with the import, where reading every chunk took 37 to 42 ms.

To repeat: `python bench/read_all.py big.jzm` (see the top of that file).

## Dependencies

At run time: none in Python. pandas is optional (`pip install jazmin[pandas]`), and is imported only by `to_pandas`;
pyarrow is optional (`pip install jazmin[arrow]`), and is imported only by `to_arrow` and to write a table of another package. The Arrow stream is written by
the core itself.

Built into the module, with versions fixed by `Cargo.lock`, and checked against the RustSec advisory database in CI:

| Crate | For | Licence |
|---|---|---|
| `jazmin` (the core, in this repository) and what it needs: see [its list](https://github.com/SmithSoft-Studios/JAZMIN/blob/main/rust/jazmin/README.md#dependencies) | Reading the format | MIT; its own list for the rest |
| `pyo3` (with `pyo3-ffi`, `pyo3-macros`, `pyo3-macros-backend`, `pyo3-build-config`; and `libc`, `once_cell`, `portable-atomic`; to build: `heck`, `proc-macro2`, `quote`, `syn`, `unicode-ident`, `target-lexicon`) | The Python side | MIT OR Apache-2.0 (`unicode-ident` also Unicode-3.0; `target-lexicon` Apache-2.0 WITH LLVM-exception) |

The module is built for Python's stable interface (abi3), so one build for a system serves every Python from 3.9.

## Working on it

Needs Python 3.9 or later, the Rust toolchain of `rust-toolchain.toml`, a C compiler (for the cryptography library)
and [maturin](https://www.maturin.rs/) (`pip install maturin`). In `python/`, inside a virtual environment:

```bash
maturin develop --release                      # builds the module into this folder
python -m unittest discover -s tests -v        # the tests and the conformance suite
python examples/quickstart.py
cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings
```

CI builds a wheel on Linux, Windows and macOS, installs it and runs the same tests against the installed package,
on the oldest and the newest Python.

`src/lib.rs` decides nothing about the format: it turns the core's values and errors into Python's. A change to how
a file is read belongs in `rust/jazmin`, with a conformance case.
