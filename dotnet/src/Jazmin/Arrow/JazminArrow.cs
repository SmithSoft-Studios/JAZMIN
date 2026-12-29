using Jazmin.Query;

namespace Jazmin;

/// <summary>
/// Arrow interop, raw IPC, in the main package (no dependency on Apache.Arrow): the rows of a query as an Apache Arrow
/// IPC stream, one row or a window of rows as a stream, and the rows of an Arrow stream as a table's rows. The bytes are
/// the Apache Arrow columnar format (version 1, metadata version 5), the same the Rust core, Python and C libraries
/// read and write, so a .NET stream parses in pyarrow and a stream pyarrow or the core wrote is read here. The optional
/// <c>Jazmin.Arrow</c> package layers Apache.Arrow object conversions over this surface.
/// </summary>
public static class JazminArrow
{
    /// <summary>The rows of a query (the same controls <see cref="JazminReader.Find(JazminFilter?, JazminQueryOptions?)"/>
    /// takes) as an Arrow IPC stream. With <paramref name="masked"/> "merge" each masked column (spec 7.6.8) is one
    /// column, as viewers show it (see <see cref="JazminReader.ExportView"/>), and <paramref name="revealMasked"/> /
    /// <paramref name="revealOnly"/> say which unlocked ones give their values; "raw" (the default) gives the columns as
    /// the reader lists them. Equivalent to Python's <c>to_arrow_ipc</c>.</summary>
    public static byte[] ToArrowIpc(this JazminReader reader, JazminFilter? filter = null, JazminQueryOptions? options = null,
        string masked = "raw", bool revealMasked = true, IReadOnlyCollection<string>? revealOnly = null)
    {
        ArgumentNullException.ThrowIfNull(reader);
        IReadOnlyList<JazminColumn> columns;
        IEnumerable<JazminRow> rows;
        switch (masked)
        {
            case "raw":
                columns = Selected(reader, options);
                rows = reader.Find(filter, options);
                break;
            case "merge":
                (columns, rows) = reader.ExportView(filter, options, revealMasked, revealOnly);
                break;
            default:
                throw new JazminValidationException("masked must be \"raw\" or \"merge\"");
        }
        using var stream = new MemoryStream();
        WriteStream(columns, rows.Select(row => ArrowConvert.ToArrowRow(columns, col => row.TryGetValue(col.Name, out var v) ? v : null)), stream);
        return stream.ToArray();
    }

    /// <summary>One row by its <em>stored</em> number as a whole Arrow IPC stream of one row (mirrors the core's
    /// <c>arrow_row</c> / C's <c>jazmin_get_row</c>): the stored-index single-row primitive. The row must be visible with
    /// the reader's key; a stored index that is out of range or has been deleted throws
    /// <see cref="JazminValidationException"/>. For a logical window use <see cref="GetRows"/>.</summary>
    public static byte[] GetRow(this JazminReader reader, long row)
    {
        ArgumentNullException.ThrowIfNull(reader);
        var columns = reader.Columns;
        var got = reader.Get(row); // stored-index: throws on an out-of-range, deleted or not-visible row
        using var stream = new MemoryStream();
        WriteStream(columns, new[] { ArrowConvert.ToArrowRow(columns, col => got.TryGetValue(col.Name, out var v) ? v : null) }, stream);
        return stream.ToArray();
    }

    /// <summary>A live-row window as one Arrow IPC stream: the same rows as <see cref="ToArrowIpc"/> (and
    /// <see cref="JazminReader.Find(JazminFilter?, JazminQueryOptions?)"/>) with <c>Offset</c> = <paramref name="start"/>
    /// and <c>Limit</c> = <paramref name="count"/> — the <paramref name="count"/> live rows beginning at the
    /// <paramref name="start"/>-th live row. A thin convenience over the windowed query: <em>logical</em>, not
    /// stored-index, so deleted rows are skipped (unlike <see cref="GetRow"/>). <c>start</c> at or after the last live
    /// row gives a valid empty stream, and <c>count</c> is clamped to the rows available. The same semantics on every
    /// surface.</summary>
    public static byte[] GetRows(this JazminReader reader, long start, long count)
    {
        ArgumentNullException.ThrowIfNull(reader);
        if (start < 0) throw new JazminValidationException("start must be a whole number that is not negative");
        if (count < 0) throw new JazminValidationException("count must be a whole number that is not negative");
        return reader.ToArrowIpc(null, new JazminQueryOptions { Offset = start, Limit = count });
    }

    /// <summary>The columns a table would have for the rows of an Arrow stream, taken from its schema (mirrors C's
    /// <c>jazmin_arrow_columns</c>): each field's name, nullability and the JAZMIN type its Arrow type becomes.</summary>
    public static IReadOnlyList<JazminColumn> ArrowColumns(byte[] ipc)
    {
        ArgumentNullException.ThrowIfNull(ipc);
        return Schema(ipc).Schema.Columns();
    }

    /// <summary>The rows of an Arrow IPC stream as a table's rows (each a dictionary of column name to value), ready for
    /// <see cref="JazminWriter"/>, <c>Insert</c>/<c>Upsert</c> on an append or update, or inspection. With no
    /// <paramref name="columns"/> they are taken from the stream's schema; otherwise an Arrow column is read into the
    /// JAZMIN column of the same name (a value is cast where nothing is lost). Equivalent to Python's
    /// <c>write</c>/<c>append</c>/<c>update</c> taking a pyarrow table.</summary>
    public static (IReadOnlyList<JazminColumn> Columns, IEnumerable<IReadOnlyDictionary<string, object?>> Rows) ReadRows(
        byte[] ipc, IReadOnlyList<JazminColumn>? columns = null)
    {
        ArgumentNullException.ThrowIfNull(ipc);
        var (schema, firstBatch) = Schema(ipc);
        var resolved = columns ?? schema.Columns();
        return (resolved, Batches(ipc, schema, resolved, firstBatch));
    }

    /// <summary>Writes the rows of an Arrow IPC stream into an open writer (its columns are matched by name).</summary>
    public static void WriteArrow(this JazminWriter writer, byte[] ipc)
    {
        ArgumentNullException.ThrowIfNull(writer);
        var (_, rows) = ReadRows(ipc);
        foreach (var row in rows) writer.WriteRow(row);
    }

    private static IReadOnlyList<JazminColumn> Selected(JazminReader reader, JazminQueryOptions? options)
    {
        if (options?.Select is not { } select) return reader.Columns;
        return select.Select(name => reader.Columns.FirstOrDefault(c => c.Name == name)
            ?? throw new JazminValidationException($"Unknown column '{name}'")).ToList();
    }

    /// <summary>The fewest rows of a record batch, but for the last one, so one chunk's rows are in memory at a time.</summary>
    private const int BatchRows = 8192;

    private static void WriteStream(IReadOnlyList<JazminColumn> columns, IEnumerable<object?[]> rows, Stream outp)
    {
        ArrowIpcWriter.WriteSchema(columns, outp);
        var batch = new List<object?[]>(BatchRows);
        foreach (var row in rows)
        {
            batch.Add(row);
            if (batch.Count == BatchRows)
            {
                ArrowIpcWriter.WriteBatch(columns, batch, outp);
                batch.Clear();
            }
        }
        if (batch.Count > 0) ArrowIpcWriter.WriteBatch(columns, batch, outp);
        ArrowIpcWriter.WriteEnd(outp);
    }

    /// <summary>Reads the schema message and returns where the first record batch (or the end) begins.</summary>
    private static (ArrowIpcReader.Schema Schema, int Next) Schema(byte[] ipc)
    {
        var piece = ArrowIpcReader.Piece(ipc);
        if (piece.Kind != ArrowPieceKind.Schema)
            throw new JazminValidationException("The Arrow data does not begin with a schema message");
        return (ArrowIpcReader.Schema.Read(ipc[..piece.Size]), piece.Size);
    }

    private static IEnumerable<IReadOnlyDictionary<string, object?>> Batches(
        byte[] ipc, ArrowIpcReader.Schema schema, IReadOnlyList<JazminColumn> columns, int next)
    {
        var at = next;
        while (at < ipc.Length)
        {
            var piece = ArrowIpcReader.Piece(ipc.AsSpan(at));
            switch (piece.Kind)
            {
                case ArrowPieceKind.Batch:
                    foreach (var row in schema.Rows(ipc[at..(at + piece.Size)], columns))
                    {
                        var dict = new Dictionary<string, object?>(columns.Count, StringComparer.Ordinal);
                        for (var i = 0; i < columns.Count; i++) dict[columns[i].Name] = row[i];
                        yield return dict;
                    }
                    at += piece.Size;
                    break;
                case ArrowPieceKind.End:
                    yield break;
                case ArrowPieceKind.Schema:
                    throw new JazminValidationException("The Arrow stream has more than one schema message");
                default:
                    throw new JazminFormatException("The Arrow data is damaged");
            }
        }
    }
}
