<p align="center"><img src="docs/images/jazmin-logo.png" alt="JAZMIN logo" width="240"></p>

# JAZMIN

**Javascript Secure Zipped Multi Index Notation** is a compact, indexed,
optionally encrypted file format for lists of records, with libraries for
**JavaScript/TypeScript**, **.NET**, **Python** and **Java** that read and write the same files.

[![npm](https://img.shields.io/npm/v/@smithsoft-studios/jazmin?label=npm)](https://www.npmjs.com/package/@smithsoft-studios/jazmin)
[![NuGet](https://img.shields.io/nuget/v/Jazmin?label=NuGet)](https://www.nuget.org/packages/Jazmin)
[![PyPI](https://img.shields.io/pypi/v/jazmin?label=PyPI)](https://pypi.org/project/jazmin/)
[![CI](https://github.com/SmithSoft-Studios/JAZMIN/actions/workflows/ci.yml/badge.svg)](https://github.com/SmithSoft-Studios/JAZMIN/actions/workflows/ci.yml)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)

**[Website](https://jazmin.smithsoft.co.za/)** · **[Try it in your browser](https://jazmin.smithsoft.co.za/#playground)** · **[Demos](https://jazmin.smithsoft.co.za/demos.html)** ·
**[Developers](https://jazmin.smithsoft.co.za/developers.html)** · **[JAZMIN Scout for VS Code](https://jazmin.smithsoft.co.za/scout.html)**

```js
// JavaScript
const bytes = JAZMIN.stringify(rows, { key });
const r = open('customers.jzm', { key });
for (const c of r.find({ country: 'ZA', name: { icontains: 'smith' } })) console.log(c);
```

```csharp
// .NET - shaped like Newtonsoft.Json, no third-party dependencies
byte[] bytes = JazminConvert.SerializeObject(customers, new() { Key = key });
using var reader = JazminReader.Open("customers.jzm", new() { Key = key });
var za = reader.Query<Customer>(c => c.Country == "ZA" && c.Name.Contains("Smith")).ToList();
```

```python
# Python - rows as dicts; to_pandas() and to_arrow() when you want them
import jazmin

with jazmin.open("customers.jzm", key=key) as reader:
    za = list(reader.find({"country": "ZA", "name": {"icontains": "smith"}}))
```

Measured on 200,000 records (details and caveats in the user guide):

| Measure | Result |
|---|---|
| File size | About **24× smaller than JSON**, and 61% smaller than gzipped JSON (75% with Brotli) |
| Find a record by id | **74–189× faster** than System.Text.Json or Newtonsoft; **64× faster** than `JSON.parse` |
| Read a whole file | **2.8× faster** than System.Text.Json, 6.6× faster than Newtonsoft and 2.4× faster than `JSON.parse` |
| Memory per lookup | **327× less** than Newtonsoft (0.6 MB against 196 MB); under 0.1 MB in Node, against 42 MB for `JSON.parse` |
| Encryption | AES-256-GCM on every section, with a typo-safe key format and tamper detection, at near-zero extra cost. `verify()` and `jazmin check` check a whole file, also the parts no query reads |
| Conversion | Lossless JSON round trip, plus CSV and XML. **Export shapes** turn rows into nested JSON/XML (one entry per client with its transactions and totals), validated and streamed; a file can carry them by name, each key seeing only those it can use |
| Lists and objects | Opt-in **nested columns**: a list or an object is stored as columns of its fields, smaller and faster to read than JSON text. Filters reach inside them (`any`, `all`, `match`), and .NET LINQ reads only the fields a query uses |
| Access control | One file, many keys: each access key sees only its rows and columns. Files are signed by the owner, and only the owner can update them |
| Records sent back | People in the field send records, photos and PDFs from a phone, written offline in the browser and locked with a key they get only by opening the shared file. The owner's service checks and files them, and a record sent again updates the filed one: the rules are library API, `fileSubmission()` ([sample](js/examples/filing-service)) |
| Time-limited access | Each key can expire (2 hours, 2 weeks, 5 years...). **Offline** keys are checked by the library; **online** keys also need an unlock token from your key service, which can require 2FA ([sample](dotnet/samples/Jazmin.KeyService)) |
| Updates | Full rewrite with `update()`, or fast **append-only** changes with `append()` and a `compact()` you control; `reader.storage()` says whether compacting would help, and by how much. Several changes as one append: a **transaction** (`beginAppend()`, all or nothing), or a **group writer** (`openWriter()`) that merges many callers' writes into few appends |
| Key changes | A new key or password without rewriting the rows; for a shared file, a new owner key and new access keys that see exactly what the old ones did |
| Memory or speed | One `priority` setting chooses the least memory, the most speed, or a balance; opt-in **compact indexes** make index files much smaller |
| LINQ (.NET) | `reader.AsQueryable<T>()`: conditions, `Skip`/`Take`, counts and sort order run in the reader, reading only the columns a query uses |
| On a server | Serve a file's embedded files from Node or ASP.NET Core (byte ranges, per key), and print a file's own document to PDF with the same template the viewer shows. A **reader cache** keeps readers open across requests (one file per tenant) and picks up new versions (`refresh()`) |
| Queries in JavaScript | `from(reader).where((t) => t.city === 'Durban').select(…)`: arrow functions, LINQ-style, read into filters the file's indexes answer, reading only the columns they use; joins, groups and sorts; in Node and the browser |
| Several tables | One file can hold several tables, like workbook sheets: client details once, transactions by client. Access follows the link, and a file's own document reads every table |
| Changing a file you have | One rewrite changes what you ask and keeps the rest: add, change or remove indexes, sort the rows another way, add, rename or remove tables, declare **links** between tables and check them against the rows, and change rows in several tables at once (`set` + `where`: a client's number changed everywhere) |
| Masked and locked | In a shared file, a column can be **masked** (`•••• 4821`) until a password or a 2FA check at your key service opens it, and stored files **locked** the same way. The viewer reveals one value at a time, masks it again when you look away, and exports stay masked unless you ask |
| Long jobs | Reads and rewrites report **progress** and can be **stopped**; `estimate()` says what a read will cost before it runs; very large rewrites stay within a memory budget |
| Reading order | Read the **last rows first** (`reverse: true`) as fast as the first, and keep rows in orders that ignore case or put `A2` before `A10` |
| Viewer | Open `.jzm` files in a browser, as an installed app, a hosted page, a folder on disk, inside your own page (which can pass it the file) or one HTML file: the document, the data and the files, with any kind of key. Nothing is uploaded. Small files open from disk with no choosing, as scripts ([sample](js/examples/from-disk)) |
| Documents | A file's own document prints as the file asks: page settings, a print mode, Save as PDF, and images, in the viewer or on a server. **Editable documents** let people change, add and delete rows; their changes travel as small change files the owner applies, with conflicts held back. A document can have several **pages**, shown as tabs (a client list, the transactions, a summary with charts), each saying whether it needs the internet |
| Platforms | Node.js 22.23.4, 24.22.1 or 26.15.1 and later, and TypeScript; .NET 10 (10.0.14 or later for Brotli files; no third-party dependencies); Python 3.9 and later (Linux, Windows and macOS); Java 22 and later (Linux, Windows and macOS). The Python package does not have every feature listed here yet: see [its README](python/README.md) |

Writing with indexes is slower than System.Text.Json, because the indexes are
built as the file is written. JSON remains the right choice for small API
payloads. The user guide shows the trade-offs.

## Install

```bash
npm install @smithsoft-studios/jazmin   # Node.js 22.23.4, 24.22.1 or 26.15.1 and later; TypeScript
dotnet add package Jazmin               # .NET 10
dotnet add package Jazmin.AspNetCore    # .NET: serve embedded files from ASP.NET Core
pip install jazmin                      # Python 3.9 and later: reads, writes and updates files
# Java 22 and later (Maven Central): za.co.smithsoft:jazmin:0.2.0, see java/README.md
# C and C++ (and languages that call a C library): a per-system archive (header, libraries, CMake, pkg-config),
#   see rust/jazmin-c/README.md and docs/design/cpp.md; the first release is pending
```

## Documentation

- [User guide](docs/USER-GUIDE.md): JavaScript, TypeScript, .NET, [Python](docs/USER-GUIDE.md#27-python-guide) and [Java](docs/USER-GUIDE.md#29-java-reading-and-writing) examples; migrating from Newtonsoft; benchmarks; security
- [Samples and demos](docs/SAMPLES.md): where each feature is shown, in code (JavaScript and .NET) and in the demo gallery
- [Format specification (RFC draft)](docs/rfc/draft-jazmin-format-03.md) and its [Protocol Buffers schema](spec/jazmin.proto)
- [Research summary](docs/RESEARCH.md): JSON/XML/CSV, BSON/MongoDB, Parquet, compression and cryptography
- [Security review package](docs/SECURITY-REVIEW.md): threat model, key hierarchy and the internal review's findings
- [Reporting a vulnerability](SECURITY.md)
- [Backlog](docs/TASKS.md) and [how to maintain and extend](docs/CONTRIBUTING.md)

## Quick commands

```bash
cd js && npm test && npm run typecheck          # JavaScript + TypeScript
cd dotnet && dotnet test                        # needs the .NET 10 SDK
JAZMIN_WRITE_FIXTURES=1 dotnet test             # also refresh the dotnet-*.jzm interop fixtures
npx @smithsoft-studios/jazmin --help           # the command-line tool: inspect, query, explain, advise, convert, keygen
```

## Licence

MIT: see [LICENSE](LICENSE).

JAZMIN™ is a trademark of SmithSoft Pty Ltd. The MIT licence covers the code, not the name: please don't
call another product or service JAZMIN, or use the JAZMIN logo for one.
