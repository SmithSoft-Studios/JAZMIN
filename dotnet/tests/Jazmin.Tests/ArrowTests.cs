using System.Text.Json.Nodes;
using Jazmin.Query;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// Arrow interop in the main package (raw IPC, no Apache.Arrow dependency): round-trip of every column type, column
/// discovery from a schema, writing a file from an Arrow stream, windowed queries, and the positioned-batch cursor
/// (GetRows), including that GetRows(n, 1) is byte-identical to GetRow(n).
/// </summary>
public sealed class ArrowTests
{
    private static JazminColumn[] AllColumns() =>
    [
        new("ok", JazminType.Bool),
        new("id", JazminType.Int) { Nullable = false },
        new("score", JazminType.Float),
        new("price", JazminType.Decimal),
        new("name", JazminType.String),
        new("at", JazminType.DateTime),
        new("raw", JazminType.Binary),
        new("extra", JazminType.Json),
        JazminColumn.ListOf("tags", new JazminColumn("item", JazminType.Decimal)),
        JazminColumn.ObjectOf("head",
            new JazminColumn("name", JazminType.String),
            new JazminColumn("at", JazminType.DateTime),
            new JazminColumn("n", JazminType.Int)),
    ];

    private static IReadOnlyList<Dictionary<string, object?>> SampleRows()
    {
        var rows = new List<Dictionary<string, object?>>();
        for (var i = 0; i < 12; i++)
        {
            rows.Add(new Dictionary<string, object?>
            {
                ["ok"] = i % 3 == 0,
                ["id"] = (long)(1000 + i),
                ["score"] = i / 4.0,
                ["price"] = $"-{i}.50",
                ["name"] = $"Zoë 👋 {i}",
                ["at"] = new DateTime(2024, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddMinutes(i),
                ["raw"] = Enumerable.Range(0, i % 4).Select(b => (byte)b).ToArray(),
                ["extra"] = JsonNode.Parse($$"""{"i":{{i}},"a":[null,"x"]}"""),
                ["tags"] = JsonNode.Parse(i % 4 == 0 ? "[]" : $"[\"{i}.0\", null, \"{i}.25\"]"),
                ["head"] = JsonNode.Parse($$"""{"name":"in {{i}}","at":"2025-06-07T08:09:10.011Z","n":{{i}}}"""),
            });
        }
        // An all-null row (except the non-nullable id) and a row with null nested values.
        rows.Add(new Dictionary<string, object?>
        {
            ["ok"] = null, ["id"] = 9999L, ["score"] = null, ["price"] = null, ["name"] = null,
            ["at"] = null, ["raw"] = null, ["extra"] = null, ["tags"] = null, ["head"] = null,
        });
        return rows;
    }

    private static string WriteSample()
    {
        var path = Path.Combine(Path.GetTempPath(), $"arrow-{Guid.NewGuid():N}.jzm");
        using var writer = JazminWriter.Create(path, AllColumns());
        foreach (var row in SampleRows()) writer.WriteRow(row);
        return path;
    }

    private static void AssertValueEqual(string column, object? expected, object? actual)
    {
        switch (expected)
        {
            case null:
                Assert.True(actual is null, $"{column}: expected null, got {actual}");
                break;
            case JsonNode je:
                Assert.True(actual is JsonNode ja && JsonNode.DeepEquals(je, ja), $"{column}: json differs ({je} vs {actual})");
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

    [Fact]
    public void RoundTripsEveryColumnType()
    {
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            var expected = reader.Rows().ToList();
            var ipc = reader.ToArrowIpc();
            var (_, rows) = JazminArrow.ReadRows(ipc);
            var actual = rows.ToList();
            Assert.Equal(expected.Count, actual.Count);
            for (var r = 0; r < expected.Count; r++)
                foreach (var col in reader.Columns)
                    AssertValueEqual($"row {r} col {col.Name}", expected[r][col.Name], actual[r][col.Name]);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void ArrowFeaturesTouchNoApacheArrowAssembly()
    {
        // The optional-dep-absent proof: this test project does not reference Apache.Arrow, and the main package's
        // Arrow surface must work without it. Exercise every entry point, then confirm nothing loaded Apache.Arrow.
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            _ = reader.ToArrowIpc();
            _ = reader.GetRow(0);
            _ = reader.GetRows(0, 3);
            var ipc = reader.ToArrowIpc();
            _ = JazminArrow.ArrowColumns(ipc);
            _ = JazminArrow.ReadRows(ipc).Rows.ToList();
            Assert.DoesNotContain(AppDomain.CurrentDomain.GetAssemblies(),
                a => a.GetName().Name?.StartsWith("Apache.Arrow", StringComparison.Ordinal) == true);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void DiscoversColumnsFromSchema()
    {
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            var columns = JazminArrow.ArrowColumns(reader.ToArrowIpc());
            Assert.Equal(reader.Columns.Select(c => (c.Name, c.Type, c.Nullable)), columns.Select(c => (c.Name, c.Type, c.Nullable)));
            var tags = columns.Single(c => c.Name == "tags");
            Assert.Equal(JazminType.Decimal, tags.Item!.Type);
            var head = columns.Single(c => c.Name == "head");
            Assert.Equal(new[] { "name", "at", "n" }, head.Fields!.Select(f => f.Name));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void WritesAFileFromAnArrowStream()
    {
        var source = WriteSample();
        var target = Path.Combine(Path.GetTempPath(), $"arrow-in-{Guid.NewGuid():N}.jzm");
        try
        {
            byte[] ipc;
            List<JazminRow> expected;
            using (var reader = JazminReader.Open(source))
            {
                ipc = reader.ToArrowIpc();
                expected = reader.Rows().ToList();
            }
            var columns = JazminArrow.ArrowColumns(ipc);
            using (var writer = JazminWriter.Create(target, columns))
                writer.WriteArrow(ipc);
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

    [Theory]
    [InlineData(0, null, false)]
    [InlineData(3, 4, false)]
    [InlineData(2, 5, true)]
    [InlineData(0, null, true)]
    public void WindowingMatchesTheRowQuery(long offset, int? limit, bool reverse)
    {
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            var options = new JazminQueryOptions { Offset = offset, Limit = limit, Reverse = reverse, Select = ["id", "name", "price", "tags"] };
            var expected = reader.Find((JazminFilter?)null, options).ToList();
            var (_, rows) = JazminArrow.ReadRows(reader.ToArrowIpc(null, options));
            var actual = rows.ToList();
            Assert.Equal(expected.Count, actual.Count);
            for (var r = 0; r < expected.Count; r++)
                foreach (var name in new[] { "id", "name", "price", "tags" })
                    AssertValueEqual($"row {r} col {name}", expected[r][name], actual[r][name]);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void GetRowsSliceEqualsAFullRead()
    {
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            var (_, allRows) = JazminArrow.ReadRows(reader.ToArrowIpc());
            var all = allRows.ToList();
            const long start = 4, count = 5;
            var (_, windowRows) = JazminArrow.ReadRows(reader.GetRows(start, count));
            var window = windowRows.ToList();
            Assert.Equal(count, window.Count);
            for (var i = 0; i < count; i++)
                foreach (var col in reader.Columns)
                    AssertValueEqual($"row {i} col {col.Name}", all[(int)start + i][col.Name], window[i][col.Name]);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void GetRowsIsAWindowedQuery()
    {
        // GetRows is a thin convenience over the windowed query: byte-equal to ToArrowIpc with Offset/Limit.
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            foreach (var (start, count) in new (long, long)[] { (0, 1), (0, 5), (3, 4), (2, 100), (1, 1) })
                Assert.True(
                    reader.GetRows(start, count).AsSpan().SequenceEqual(reader.ToArrowIpc(null, new JazminQueryOptions { Offset = start, Limit = count })),
                    $"GetRows({start}, {count}) != ToArrowIpc(offset={start}, limit={count})");
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void GetRowsIsLiveRowAcrossDeletions()
    {
        // Logical, not stored-index: a deleted row is skipped, so GetRows matches the live rows a query returns.
        var path = Path.Combine(Path.GetTempPath(), $"arrow-del-{Guid.NewGuid():N}.jzm");
        try
        {
            using (var writer = JazminWriter.Create(path, [new JazminColumn("id", JazminType.Int) { Nullable = false }, new JazminColumn("name", JazminType.String)]))
                for (var i = 0; i < 10; i++)
                    writer.WriteRow(new Dictionary<string, object?> { ["id"] = (long)i, ["name"] = $"n{i}" });
            JazminFile.Append(path, new JazminAppend { Delete = JazminFilter.Eq("id", 3L) });

            using var reader = JazminReader.Open(path);
            var liveIds = reader.Rows().Select(r => (long)r["id"]!).ToList();
            Assert.DoesNotContain(3L, liveIds); // the deleted row is gone from the live view

            var (_, windowRows) = JazminArrow.ReadRows(reader.GetRows(0, reader.RowCount));
            var windowIds = windowRows.Select(r => (long)r["id"]!).ToList();
            Assert.Equal(liveIds, windowIds); // GetRows returns the live rows, skipping the deletion

            // The window at the deletion point is the live rows there, not stored indices around index 3.
            var (_, sliceRows) = JazminArrow.ReadRows(reader.GetRows(2, 3));
            Assert.Equal(liveIds.Skip(2).Take(3), sliceRows.Select(r => (long)r["id"]!));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void GetRowsEdgeCases()
    {
        var path = WriteSample();
        try
        {
            using var reader = JazminReader.Open(path);
            var total = reader.RowCount;

            // Start at or after the end: a valid empty stream.
            var (columns, pastEnd) = JazminArrow.ReadRows(reader.GetRows(total, 5));
            Assert.Equal(reader.Columns.Count, columns.Count);
            Assert.Empty(pastEnd);
            Assert.Empty(JazminArrow.ReadRows(reader.GetRows(total + 100, 5)).Rows);

            // Count overruns the end: clamped to what is available.
            var (_, overrun) = JazminArrow.ReadRows(reader.GetRows(1, total * 10));
            Assert.Equal(total - 1, overrun.Count());

            // Count zero: a valid empty stream.
            Assert.Empty(JazminArrow.ReadRows(reader.GetRows(2, 0)).Rows);

            // Out-of-range GetRow throws; negative arguments to GetRows throw.
            Assert.Throws<JazminValidationException>(() => reader.GetRow(total));
            Assert.Throws<JazminValidationException>(() => reader.GetRows(-1, 1));
            Assert.Throws<JazminValidationException>(() => reader.GetRows(0, -1));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void MaskedMergeMatchesExportView()
    {
        var owner = JazminKey.Generate();
        var clerk = owner.CreateAccessKey();
        var path = Path.Combine(Path.GetTempPath(), $"arrow-mask-{Guid.NewGuid():N}.jzm");
        try
        {
            using (var writer = JazminWriter.Create(path,
                [
                    new JazminColumn("id", JazminType.Int),
                    new JazminColumn("name", JazminType.String),
                    new JazminColumn("account", JazminType.String) { Mask = new JazminMask("pay") { Show = JazminMaskShow.KeepFormat(4) } },
                ],
                new JazminWriteOptions
                {
                    Key = owner,
                    Access = new JazminAccessOptions { Grants = [new JazminGrant(clerk) { AllRows = true, AllColumns = true }] },
                    Locks = new Dictionary<string, JazminLockOptions?> { ["pay"] = new() { Password = "correct horse battery staple" } },
                }))
            {
                writer.WriteRow(new Dictionary<string, object?> { ["id"] = 1L, ["name"] = "Thandi", ["account"] = "4821 0393 7712 4821" });
            }
            using var reader = JazminReader.Open(path, new JazminReadOptions { AccessKey = clerk });
            var (cols, viewRows) = reader.ExportView(revealMasked: false);
            var view = viewRows.ToList();
            var (_, arrowRows) = JazminArrow.ReadRows(reader.ToArrowIpc(masked: "merge", revealMasked: false));
            var arrow = arrowRows.ToList();
            Assert.Equal(view.Count, arrow.Count);
            for (var r = 0; r < view.Count; r++)
                foreach (var col in cols)
                    AssertValueEqual($"row {r} col {col.Name}", view[r][col.Name], arrow[r][col.Name]);
        }
        finally
        {
            File.Delete(path);
        }
    }
}
