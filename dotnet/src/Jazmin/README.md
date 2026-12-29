# Jazmin

**JAZMIN** is a compact, indexed, optionally encrypted file format for lists of records. This is the library for
.NET 10, shaped like Newtonsoft.Json and with no third-party dependencies. It reads and writes the same files as the
libraries for JavaScript (npm: [`@smithsoft-studios/jazmin`](https://www.npmjs.com/package/@smithsoft-studios/jazmin)),
Python (PyPI: [`jazmin`](https://pypi.org/project/jazmin/)) and Java (Maven Central:
[`za.co.smithsoft:jazmin`](https://central.sonatype.com/artifact/za.co.smithsoft/jazmin)).

**[Website](https://jazmin.smithsoft.co.za/)** · **[Try it in your browser](https://jazmin.smithsoft.co.za/#playground)** · **[Demos](https://jazmin.smithsoft.co.za/demos.html)** ·
**[Developers](https://jazmin.smithsoft.co.za/developers.html)** · **[JAZMIN Scout for VS Code](https://jazmin.smithsoft.co.za/scout.html)**

```bash
dotnet add package Jazmin
```

```csharp
using Jazmin;
using Jazmin.Serialization;

// One-liners, like Newtonsoft.Json
var key = JazminKey.Generate(); // store it safely, e.g. in a secrets vault
byte[] bytes = JazminConvert.SerializeObject(customers, new() { Key = key });
List<Customer> back = JazminConvert.DeserializeObject<List<Customer>>(bytes, new() { Key = key })!;

// Query a file: only the index pages and the chunks holding matches are read
using var reader = JazminReader.Open("customers.jzm", new() { Key = key });
var za = reader.Query<Customer>(c => c.Country == "ZA" && c.Name.Contains("Smith")).ToList();

// Or a whole LINQ query run by the reader: the condition, Skip/Take and Count read only what they need
var page = reader.AsQueryable<Customer>().Where(c => c.Country == "ZA").Skip(20).Take(10).ToList();
```

## What it does

- **Small files:** about 24× smaller than JSON, and 61% smaller than gzipped JSON.
- **Fast lookups with little memory:** a query reads the index and the matching chunks, not the whole file.
- **Encryption:** AES-256-GCM on every section, with tamper detection.
- **Access control:** one file, many keys. Each access key sees only its rows and columns, and keys can expire.
- **Several tables per file,** embedded files, and append-only updates.
- **Lists and classes as nested columns** (opt-in `NestedColumns`, or `[JazminNested]` per property): stored as columns
  of their fields, smaller and faster to read than JSON text; LINQ reads only the fields a query uses.
- **Records sent back:** people with an access key send records back in small files locked with their submission
  key, which only someone who opened the shared file has. `JazminFile.FileSubmission` checks and files them: the
  sender's grant and expiry, their own rows only, records sent again, attached files checked by their first bytes.
- **Is compacting worth it?** `reader.Storage()` reports the bytes in use and no longer used, deleted rows still stored,
  and each index's segments, reading only the file's directories.
- **Change a file you already have,** in one rewrite that keeps the rest (`JazminFile.Update`): `Indexes` and `SortedBy`
  change indexes and the sort order; `AddTables`, `RenameTables`, `RemoveTables` change its tables; `Links` declares how
  tables refer to each other, and `reader.CheckLinks()` checks them against the rows; `Set` + `Where`, and `Tables`
  (`JazminTableChanges`) for the others, change rows in several tables at once.
- **Which versions read a file:** `reader.ReaderFeatures` lists the features a file needs (empty for every 1.x).
- **Editable documents:** `JazminFile.WriteChanges` and `ApplyChanges` make and apply the change files a document's
  readers send, with conflicts held for the owner.
- **Newtonsoft-style serializer:** attributes, converters, naming strategies, default values, polymorphism and
  references.
- **LINQ the reader runs:** `AsQueryable<T>()` turns conditions, `Skip`/`Take`, counts and sort order into one query on
  the file, reading only the columns it uses.
- **Export shapes saved in the file:** `JazminWriteOptions.Shapes`, then `JazminShape.FromFile(reader, "Totals")`; in a
  shared file each key sees only the shapes it can use.
- **Memory or speed first,** key and password changes without rewriting rows, and rows as a JSON stream.
- **Apache Arrow:** `reader.ToArrowIpc(...)`, `GetRow`/`GetRows` and `JazminArrow.ReadRows`/`ArrowColumns`/`WriteArrow`
  read and write Apache Arrow IPC streams with no extra dependency; the optional `Jazmin.Arrow` package adds
  Apache.Arrow `Table`/`RecordBatch` conversions over them.
- **ASP.NET Core:** the `Jazmin.AspNetCore` package serves a file's embedded files from an endpoint.

Full documentation, the format specification, and the JavaScript, Python and Java libraries:
[github.com/SmithSoft-Studios/JAZMIN](https://github.com/SmithSoft-Studios/JAZMIN).

MIT licence. JAZMIN™ is a trademark of SmithSoft Pty Ltd. The MIT licence covers the code, not the name: please don't
call another product or service JAZMIN, or use the JAZMIN logo for one.
