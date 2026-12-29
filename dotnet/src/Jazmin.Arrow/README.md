# Jazmin.Arrow

Apache.Arrow object conversions for [JAZMIN](https://jazmin.smithsoft.co.za/), layered over the raw Arrow IPC surface
in the main `Jazmin` package.

The main `Jazmin` package reads and writes Apache Arrow IPC bytes itself, with **no dependency** (`ToArrowIpc`,
`GetRow`, `GetRows`, `ArrowColumns`, `ReadRows`, `WriteArrow`). This companion package adds conversions to and from
Apache.Arrow's own objects for callers who already work with them:

```csharp
using Jazmin;
using Jazmin.Arrow;

using var reader = JazminReader.Open("people.jzm");

// A query's rows as an Apache.Arrow Table (or RecordBatches)
Apache.Arrow.Table table = reader.ToArrow(JazminFilter.Eq("country", "ZA"));

// An Apache.Arrow table's rows written into a JAZMIN file
using var writer = JazminWriter.Create("copy.jzm", JazminArrow.ArrowColumns(/* ... */));
writer.WriteArrow(table);

// Or get the rows for an append / update
var (columns, rows) = ArrowInterop.FromArrow(table);
```

Every conversion goes through the same Arrow IPC bytes the JAZMIN core, Python and C libraries read and write, so a
stream produced here parses in pyarrow and a stream pyarrow produced is read here. This mirrors Python's optional
`pyarrow` extra: the main package works fully without this one.

MIT licensed.
