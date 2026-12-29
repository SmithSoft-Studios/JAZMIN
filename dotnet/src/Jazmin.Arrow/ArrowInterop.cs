using Apache.Arrow;
using Apache.Arrow.Ipc;
using Jazmin.Query;

namespace Jazmin.Arrow;

/// <summary>
/// Apache.Arrow object conversions for JAZMIN, layered over the raw Arrow IPC surface in the main <c>Jazmin</c> package
/// (<see cref="Jazmin.JazminArrow"/>), which depends on nothing. These helpers turn a reader's rows into an
/// <see cref="Table"/> or <see cref="RecordBatch"/>, and an Apache.Arrow table or batch into rows a JAZMIN writer,
/// append or update takes. The main package works fully without this one; this mirrors Python's optional <c>pyarrow</c>
/// extra. Every conversion goes through the same Arrow IPC bytes the core, Python and C libraries read and write.
/// </summary>
public static class ArrowInterop
{
    /// <summary>The rows of a query as an Apache.Arrow <see cref="Table"/> (the same controls, and <paramref name="masked"/>
    /// handling, as <see cref="Jazmin.JazminArrow.ToArrowIpc"/>).</summary>
    public static Table ToArrow(this JazminReader reader, JazminFilter? filter = null, JazminQueryOptions? options = null,
        string masked = "raw", bool revealMasked = true, IReadOnlyCollection<string>? revealOnly = null)
    {
        ArgumentNullException.ThrowIfNull(reader);
        var bytes = reader.ToArrowIpc(filter, options, masked, revealMasked, revealOnly);
        using var stream = new MemoryStream(bytes);
        using var ipc = new ArrowStreamReader(stream);
        var batches = new List<RecordBatch>();
        RecordBatch? batch;
        while ((batch = ipc.ReadNextRecordBatch()) is not null) batches.Add(batch);
        return Table.TableFromRecordBatches(ipc.Schema, batches);
    }

    /// <summary>The rows of a query as Apache.Arrow <see cref="RecordBatch"/>es (one per chunk of the result).</summary>
    public static IReadOnlyList<RecordBatch> ToArrowBatches(this JazminReader reader, JazminFilter? filter = null, JazminQueryOptions? options = null,
        string masked = "raw", bool revealMasked = true, IReadOnlyCollection<string>? revealOnly = null)
    {
        ArgumentNullException.ThrowIfNull(reader);
        var bytes = reader.ToArrowIpc(filter, options, masked, revealMasked, revealOnly);
        using var stream = new MemoryStream(bytes);
        using var ipc = new ArrowStreamReader(stream);
        var batches = new List<RecordBatch>();
        RecordBatch? batch;
        while ((batch = ipc.ReadNextRecordBatch()) is not null) batches.Add(batch);
        return batches;
    }

    /// <summary>The rows of an Apache.Arrow <see cref="RecordBatch"/> as a table's rows (column name to value), ready for a
    /// JAZMIN writer, or for <c>Insert</c>/<c>Upsert</c> on an append or update. With no <paramref name="columns"/> the
    /// JAZMIN columns are taken from the batch's schema.</summary>
    public static (IReadOnlyList<JazminColumn> Columns, IEnumerable<IReadOnlyDictionary<string, object?>> Rows) FromArrow(
        RecordBatch batch, IReadOnlyList<JazminColumn>? columns = null)
    {
        ArgumentNullException.ThrowIfNull(batch);
        return JazminArrow.ReadRows(ToIpc(batch.Schema, new[] { batch }), columns);
    }

    /// <summary>The rows of an Apache.Arrow <see cref="Table"/> as a table's rows (see the <see cref="RecordBatch"/> overload).</summary>
    public static (IReadOnlyList<JazminColumn> Columns, IEnumerable<IReadOnlyDictionary<string, object?>> Rows) FromArrow(
        Table table, IReadOnlyList<JazminColumn>? columns = null)
    {
        ArgumentNullException.ThrowIfNull(table);
        return JazminArrow.ReadRows(ToIpc(table.Schema, Batches(table)), columns);
    }

    /// <summary>The rows of an Apache.Arrow object (one that gives record batches) written straight into an open JAZMIN writer.</summary>
    public static void WriteArrow(this JazminWriter writer, Table table)
    {
        ArgumentNullException.ThrowIfNull(writer);
        ArgumentNullException.ThrowIfNull(table);
        writer.WriteArrow(ToIpc(table.Schema, Batches(table)));
    }

    /// <summary>The rows of an Apache.Arrow record batch written straight into an open JAZMIN writer.</summary>
    public static void WriteArrow(this JazminWriter writer, RecordBatch batch)
    {
        ArgumentNullException.ThrowIfNull(writer);
        ArgumentNullException.ThrowIfNull(batch);
        writer.WriteArrow(ToIpc(batch.Schema, new[] { batch }));
    }

    /// <summary>A schema and its record batches as one Arrow IPC stream (schema, the batches, the end mark).</summary>
    private static byte[] ToIpc(Schema schema, IEnumerable<RecordBatch> batches)
    {
        using var stream = new MemoryStream();
        using (var writer = new ArrowStreamWriter(stream, schema, leaveOpen: true))
        {
            writer.WriteStart();
            foreach (var batch in batches) writer.WriteRecordBatch(batch);
            writer.WriteEnd();
        }
        return stream.ToArray();
    }

    /// <summary>A table as record batches: one per segment where every column lies in a single chunk (the common case of
    /// a table built from record batches gives one batch per original batch).</summary>
    private static IEnumerable<RecordBatch> Batches(Table table)
    {
        var total = table.RowCount;
        if (total == 0) yield break;
        var bounds = new SortedSet<long> { 0, total };
        for (var c = 0; c < table.ColumnCount; c++)
        {
            var data = table.Column(c).Data;
            long at = 0;
            for (var i = 0; i < data.ArrayCount; i++)
            {
                at += data.ArrowArray(i).Length;
                bounds.Add(at);
            }
        }
        var edges = bounds.ToList();
        for (var k = 0; k < edges.Count - 1; k++)
        {
            var start = edges[k];
            var length = edges[k + 1] - start;
            if (length <= 0) continue;
            var arrays = new IArrowArray[table.ColumnCount];
            for (var c = 0; c < table.ColumnCount; c++) arrays[c] = Slice(table.Column(c).Data, start, (int)length);
            yield return new RecordBatch(table.Schema, arrays, (int)length);
        }
    }

    /// <summary>The slice [<paramref name="start"/>, start + <paramref name="length"/>) of a chunked array, which lies in a single chunk.</summary>
    private static IArrowArray Slice(ChunkedArray data, long start, int length)
    {
        long at = 0;
        for (var i = 0; i < data.ArrayCount; i++)
        {
            var chunk = (Apache.Arrow.Array)data.ArrowArray(i);
            if (start >= at && start < at + chunk.Length)
                return chunk.Slice((int)(start - at), length);
            at += chunk.Length;
        }
        throw new JazminValidationException("The Arrow table's chunks could not be sliced into record batches");
    }
}
