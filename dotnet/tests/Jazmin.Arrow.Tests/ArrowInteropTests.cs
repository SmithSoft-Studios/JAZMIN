using System.Text.Json.Nodes;
using Apache.Arrow;
using Apache.Arrow.Ipc;
using Apache.Arrow.Types;
using Jazmin.Query;
using Xunit;

namespace Jazmin.Arrow.Tests;

/// <summary>
/// The optional Jazmin.Arrow package: that a .NET-written Arrow stream parses in Apache.Arrow, that a reader's rows
/// become an Apache.Arrow Table, and that an Apache.Arrow table or a hand-built record batch feeds the JAZMIN writer /
/// Arrow-in path. Together with the main package's tests this proves the two libraries read each other's Arrow bytes.
/// </summary>
public sealed class ArrowInteropTests
{
    private static JazminColumn[] Columns() =>
    [
        new("ok", JazminType.Bool),
        new("id", JazminType.Int) { Nullable = false },
        new("score", JazminType.Float),
        new("price", JazminType.Decimal),
        new("name", JazminType.String),
        new("at", JazminType.DateTime),
        new("extra", JazminType.Json),
    ];

    private static IReadOnlyList<Dictionary<string, object?>> Rows()
    {
        var rows = new List<Dictionary<string, object?>>();
        for (var i = 0; i < 6; i++)
            rows.Add(new Dictionary<string, object?>
            {
                ["ok"] = i % 2 == 0,
                ["id"] = (long)(10 + i),
                ["score"] = i + 0.5,
                ["price"] = $"{i}.25",
                ["name"] = $"name {i}",
                ["at"] = new DateTime(2025, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddHours(i),
                ["extra"] = JsonNode.Parse($$"""{"i":{{i}}}"""),
            });
        rows.Add(new Dictionary<string, object?>
        {
            ["ok"] = null, ["id"] = 99L, ["score"] = null, ["price"] = null, ["name"] = null, ["at"] = null, ["extra"] = null,
        });
        return rows;
    }

    private static string WriteSample()
    {
        var path = Path.Combine(Path.GetTempPath(), $"arrow-interop-{Guid.NewGuid():N}.jzm");
        using var writer = JazminWriter.Create(path, Columns());
        foreach (var row in Rows()) writer.WriteRow(row);
        return path;
    }

    [Fact]
    public void JazminWrittenStreamParsesInApacheArrow()
    {
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            var ipc = reader.ToArrowIpc();
            using var stream = new MemoryStream(ipc);
            using var arrow = new ArrowStreamReader(stream);
            var names = arrow.Schema.FieldsList.Select(f => f.Name).ToArray();
            Assert.Equal(new[] { "ok", "id", "score", "price", "name", "at", "extra" }, names);
            Assert.IsType<Int64Type>(arrow.Schema.GetFieldByName("id").DataType);
            Assert.IsType<TimestampType>(arrow.Schema.GetFieldByName("at").DataType);

            long total = 0;
            var ids = new List<long>();
            RecordBatch? batch;
            while ((batch = arrow.ReadNextRecordBatch()) is not null)
            {
                var idCol = (Int64Array)batch.Column("id");
                for (var r = 0; r < batch.Length; r++) ids.Add(idCol.GetValue(r)!.Value);
                total += batch.Length;
            }
            Assert.Equal(reader.RowCount, total);
            Assert.Equal(reader.Rows().Select(row => (long)row["id"]!), ids);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void ToArrowGivesATable()
    {
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            var table = reader.ToArrow();
            Assert.Equal(reader.RowCount, table.RowCount);
            Assert.Equal(reader.Columns.Count, table.ColumnCount);
            Assert.Equal("name", table.Column(4).Name);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void FromArrowTableRoundTrips()
    {
        var path = WriteSample();
        try
        {
            List<JazminRow> expected;
            IReadOnlyList<JazminColumn> columns;
            Table table;
            using (var reader = JazminReader.Open(path))
            {
                expected = reader.Rows().ToList();
                columns = reader.Columns;
                table = reader.ToArrow();
            }
            var (fromColumns, rows) = ArrowInterop.FromArrow(table);
            Assert.Equal(columns.Select(c => c.Name), fromColumns.Select(c => c.Name));
            var actual = rows.ToList();
            Assert.Equal(expected.Count, actual.Count);
            for (var r = 0; r < expected.Count; r++)
                foreach (var col in columns)
                    AssertValueEqual($"row {r} col {col.Name}", expected[r][col.Name], actual[r][col.Name]);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void ArrowInFromAnApacheArrowBuiltStream()
    {
        // A record batch built with Apache.Arrow's own builders (not from JAZMIN), written to IPC, read by the main
        // package, then written into a JAZMIN file. The appended rows must match what was built.
        var ids = new long?[] { 1, 2, 3, null };
        var names = new[] { "ann", "ben", null, "dee" };
        var scores = new double?[] { 1.5, 2.5, null, 4.5 };
        var idArray = new Int64Array.Builder().Append(1).Append(2).Append(3).AppendNull().Build();
        var nameArray = new StringArray.Builder().Append("ann").Append("ben").AppendNull().Append("dee").Build();
        var scoreArray = new DoubleArray.Builder().Append(1.5).Append(2.5).AppendNull().Append(4.5).Build();
        var schema = new Schema(
            new[]
            {
                new Field("id", Int64Type.Default, true),
                new Field("name", StringType.Default, true),
                new Field("score", DoubleType.Default, true),
            }, null);
        var batch = new RecordBatch(schema, new IArrowArray[] { idArray, nameArray, scoreArray }, 4);

        byte[] ipc;
        using (var stream = new MemoryStream())
        {
            using (var writer = new ArrowStreamWriter(stream, schema, leaveOpen: true))
            {
                writer.WriteStart();
                writer.WriteRecordBatch(batch);
                writer.WriteEnd();
            }
            ipc = stream.ToArray();
        }

        // The main package reads the Apache.Arrow-written bytes.
        var columns = JazminArrow.ArrowColumns(ipc);
        Assert.Equal(new[] { "id", "name", "score" }, columns.Select(c => c.Name));
        Assert.Equal(new[] { JazminType.Int, JazminType.String, JazminType.Float }, columns.Select(c => c.Type));

        var path = Path.Combine(Path.GetTempPath(), $"arrow-built-{Guid.NewGuid():N}.jzm");
        try
        {
            using (var writer = JazminWriter.Create(path, columns))
                writer.WriteArrow(ipc);
            using var reader = JazminReader.Open(path);
            var rows = reader.Rows().ToList();
            Assert.Equal(4, rows.Count);
            for (var r = 0; r < 4; r++)
            {
                Assert.Equal(ids[r], rows[r]["id"] is long l ? l : (long?)null);
                Assert.Equal(names[r], rows[r]["name"]);
                Assert.Equal(scores[r], rows[r]["score"] is double d ? d : (double?)null);
            }
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void WriteArrowFromATable()
    {
        var source = WriteSample();
        var target = Path.Combine(Path.GetTempPath(), $"arrow-table-in-{Guid.NewGuid():N}.jzm");
        try
        {
            Table table;
            List<JazminRow> expected;
            IReadOnlyList<JazminColumn> columns;
            using (var reader = JazminReader.Open(source))
            {
                table = reader.ToArrow();
                expected = reader.Rows().ToList();
                columns = reader.Columns;
            }
            using (var writer = JazminWriter.Create(target, columns))
                writer.WriteArrow(table);
            using (var reader = JazminReader.Open(target))
            {
                var actual = reader.Rows().ToList();
                Assert.Equal(expected.Count, actual.Count);
                for (var r = 0; r < expected.Count; r++)
                    foreach (var col in columns)
                        AssertValueEqual($"row {r} col {col.Name}", expected[r][col.Name], actual[r][col.Name]);
            }
        }
        finally
        {
            File.Delete(source);
            File.Delete(target);
        }
    }

    // An Arrow timestamp column of the given unit, holding the raw unit-since-1970 values verbatim (not via
    // DateTimeOffset, which quantises to 100 ns and caps at year 9999), so a test controls the exact stored integer.
    private static byte[] TimestampIpc(TimeUnit unit, params long[] values)
    {
        var type = new TimestampType(unit, "UTC");
        var valueBuffer = new ArrowBuffer.Builder<long>().AppendRange(values).Build();
        var array = new TimestampArray(new ArrayData(type, values.Length, 0, 0, new[] { ArrowBuffer.Empty, valueBuffer }));
        var schema = new Schema(new[] { new Field("t", type, true) }, null);
        var batch = new RecordBatch(schema, new IArrowArray[] { array }, values.Length);
        using var stream = new MemoryStream();
        using (var writer = new ArrowStreamWriter(stream, schema, leaveOpen: true))
        {
            writer.WriteStart();
            writer.WriteRecordBatch(batch);
            writer.WriteEnd();
        }
        return stream.ToArray();
    }

    [Fact]
    public void ReadsNanosecondTimestampsWithoutPrecisionLoss()
    {
        // A nanosecond timestamp whose millisecond value is not exactly representable as a double. Reading it must use
        // integer floor division (like the Rust core's div_euclid), not (double) division, which rounds 1.7e18 up
        // across a millisecond boundary and reads the instant 1 ms too high.
        var ipc = TimestampIpc(TimeUnit.Nanosecond, 1_699_999_999_999_999_999L);
        var (_, rows) = JazminArrow.ReadRows(ipc);
        var at = (DateTime)rows.Single()["t"]!;
        Assert.Equal(DateTimeOffset.FromUnixTimeMilliseconds(1_699_999_999_999L).UtcDateTime, at);
    }

    [Fact]
    public void AForeignTimestampOutOfRangeIsAJazminError()
    {
        // A microsecond timestamp whose millisecond value is far past year 9999 (the most .NET's DateTime can hold):
        // the reader refuses it with a JazminException, not a raw ArgumentOutOfRangeException that escapes the contract.
        var ipc = TimestampIpc(TimeUnit.Microsecond, 9_000_000_000_000_000_000L);
        var (_, rows) = JazminArrow.ReadRows(ipc);
        var error = Assert.Throws<JazminValidationException>(() => rows.ToList());
        Assert.Contains("out of range", error.Message);
    }

    private static void AssertValueEqual(string column, object? expected, object? actual)
    {
        switch (expected)
        {
            case null:
                Assert.True(actual is null, $"{column}: expected null, got {actual}");
                break;
            case JsonNode je:
                Assert.True(actual is JsonNode ja && JsonNode.DeepEquals(je, ja), $"{column}: json differs");
                break;
            case byte[] eb:
                Assert.True(actual is byte[] ab && eb.AsSpan().SequenceEqual(ab), $"{column}: binary differs");
                break;
            case DateTime edt:
                Assert.True(actual is DateTime adt && edt.ToUniversalTime() == adt.ToUniversalTime(), $"{column}: datetime differs");
                break;
            default:
                Assert.Equal(expected, actual);
                break;
        }
    }
}
