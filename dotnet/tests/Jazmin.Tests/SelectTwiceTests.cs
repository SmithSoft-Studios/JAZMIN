using System.Text.Json;
using Jazmin.Formats;
using Jazmin.Query;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// A select names a column once (spec 9.5). Named twice it is refused, in every way rows are asked for. Before, a row
/// held the column twice, and an export wrote it twice: JSON with a member twice. Mirrors js/test/select-twice.test.js.
/// </summary>
[Collection("Fixture files")] // reads the fixtures, which InteropTests writes: not at the same time (Windows refuses)
public sealed class SelectTwiceTests
{
    private static readonly string Fixtures = Path.Combine(ConformanceTests.Spec, "fixtures");

    public static TheoryData<string[], string> Twice => new()
    {
        { ["id", "id"], "id" },
        { ["id", "name", "id"], "id" },
        { ["name", "id", "name", "id"], "name" },
        { ["id", "name", "name", "name"], "name" },
    };

    private static void Refused(string name, Action run, string way)
    {
        var error = Assert.Throws<JazminValidationException>(run);
        Assert.True(error.Message == $"Column '{name}' is in select more than once", $"{way}: {error.Message}");
    }

    [Theory]
    [MemberData(nameof(Twice))]
    public void A_select_that_names_a_column_twice_is_refused_however_rows_are_asked_for(string[] select, string name)
    {
        using var reader = JazminReader.Open(Path.Combine(Fixtures, "dotnet-plain.jzm"));
        JazminQueryOptions Options(bool reverse = false) => new() { Select = select, Limit = 2, Reverse = reverse };
        // Said at the call, not when the rows are first asked for.
        Refused(name, () => reader.Find(JazminFilter.Eq("id", 7L), Options()), "Find");
        Refused(name, () => reader.Find("""{"id":7}""", Options()), "Find, a filter in JSON");
        Refused(name, () => reader.Find((JazminFilter?)null, Options(reverse: true)), "Find, last rows first");
        Refused(name, () => reader.Find(JazminFilter.Eq("id", -1L), Options()), "Find, no row matches");
        Refused(name, () => reader.Find(JazminFilter.Eq("id", -1L), Options(reverse: true)), "Find, no row matches, last rows first");
        Refused(name, () => reader.Rows(Options()), "Rows");
        Refused(name, () => reader.FindAsync((JazminFilter?)null, Options()), "FindAsync");
        Refused(name, () => reader.RowsAsync(Options()), "RowsAsync");
        Refused(name, () => reader.ExportView(null, Options()), "ExportView");
        Refused(name, () => _ = new JazminJsonReader(reader, null, Options()), "JazminJsonReader");
        Refused(name, () => new JazminJsonStream(reader, null, Options()).Dispose(), "JazminJsonStream");
    }

    [Fact]
    public void A_column_that_is_not_there_is_said_first_and_each_column_once_is_read_in_the_order_asked()
    {
        using var reader = JazminReader.Open(Path.Combine(Fixtures, "dotnet-plain.jzm"));
        var unknown = Assert.Throws<JazminValidationException>(() => reader.Rows(new JazminQueryOptions { Select = ["id", "nope", "id"] }));
        Assert.StartsWith("Unknown column 'nope'", unknown.Message);
        var row = reader.Rows(new JazminQueryOptions { Select = ["name", "id"], Limit = 1 }).Single();
        Assert.Equal(["name", "id"], row.Keys);
        var (columns, rows) = reader.ExportView(null, new JazminQueryOptions { Select = ["name", "id"], Limit = 1 });
        Assert.Equal(["name", "id"], columns.Select(c => c.Name));
        Assert.Equal(["name", "id"], rows.Single().Keys);
    }

    [Theory]
    [InlineData("id", "name", "id")]
    [InlineData("name", "id", "name")]
    [InlineData("score", "score")]
    public void Masked_columns_as_one_column_a_column_named_twice_is_refused_masked_or_not(params string[] select)
    {
        using var keys = JsonDocument.Parse(File.ReadAllText(Path.Combine(Fixtures, "keys.json")));
        var bob = JazminAccessKey.Parse(keys.RootElement.GetProperty("bob").GetString()!);
        using var reader = JazminReader.Open(Path.Combine(Fixtures, "dotnet-masks-access.jzm"), new JazminReadOptions { AccessKey = bob });
        var name = select.First(n => select.Count(other => other == n) > 1);
        var options = new JazminQueryOptions { Select = select, Limit = 2 };
        Refused(name, () => reader.ExportView(null, options), "ExportView");
        Refused(name, () => reader.ExportView(null, options, revealMasked: false), "ExportView, masked values not shown");
        Refused(name, () => new JazminJsonStream(reader, null, options).Dispose(), "JazminJsonStream");
        var (columns, _) = reader.ExportView(null, new JazminQueryOptions { Select = ["score", "id"], Limit = 1 });
        Assert.Equal(["score", "id"], columns.Select(c => c.Name));
        // A name that is not a column of the view is said first.
        var unknown = Assert.Throws<JazminValidationException>(() => reader.ExportView(null, new JazminQueryOptions { Select = ["id", "nope", "id"] }));
        Assert.StartsWith("Unknown column 'nope'", unknown.Message);
    }

    /// <summary>
    /// A link is not a select: a side may name a column twice (one column of this table against two of the other), and
    /// the link is checked as before, the side it points from and the side it points to, with the target's keys held
    /// and with both tables read side by side (a table may be sorted by a column named twice).
    /// </summary>
    [Theory]
    [InlineData(false, "hash")]
    [InlineData(true, "merge")]
    public void A_link_whose_side_names_a_column_twice_is_still_checked(bool sorted, string method)
    {
        var folder = Directory.CreateTempSubdirectory("jazmin-select-twice-").FullName;
        try
        {
            var file = Path.Combine(folder, "links.jzm");
            var (twice, pair) = (new JazminLinkSide("transactions", ["clientId", "clientId"]), new JazminLinkSide("clients", ["clientId", "altId"]));
            using (var writer = JazminWriter.Create(file, new JazminWriteOptions
            {
                Links = [new JazminLink("both", twice, pair), new JazminLink("back", pair, twice)],
                Tables = [
                    new JazminTable("clients", [new("clientId", JazminType.String), new("altId", JazminType.String)]) { SortedBy = sorted ? pair.Columns : null },
                    new JazminTable("transactions", [new JazminColumn("clientId", JazminType.String) { Nullable = true }]) { SortedBy = sorted ? twice.Columns : null },
                ],
            }))
            {
                foreach (var (id, alt) in new[] { ("C1", "C1"), ("C2", "X"), ("C4", "C4"), ("C4", "C4") })
                    writer.WriteRow(new Dictionary<string, object?> { ["clientId"] = id, ["altId"] = alt });
                writer.StartTable("transactions");
                foreach (var id in new[] { null, "C1", "C2", "C4", "C9" }) writer.WriteRow(new Dictionary<string, object?> { ["clientId"] = id });
            }
            using var reader = JazminReader.Open(file);
            static string Keys(IReadOnlyList<object?[]> keys) => string.Join(" ", keys.Select(key => string.Join(",", key)));
            var seen = reader.CheckLinks().Select(c => $"{c.Name} {c.Method} {c.Rows} {c.Empty} {c.Missing} {c.DuplicateTargets} [{Keys(c.Examples)}] [{Keys(c.DuplicateExamples)}]");
            Assert.Equal([$"both {method} 5 1 2 1 [C2,C2 C9,C9] [C4,C4]", $"back {method} 4 0 1 0 [C2,X] []"], seen);
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }

    /// <summary>Names are compared as they are: two columns whose names differ by case only are two columns.</summary>
    [Fact]
    public void Columns_whose_names_differ_by_case_only_are_both_selected()
    {
        var folder = Directory.CreateTempSubdirectory("jazmin-select-twice-").FullName;
        try
        {
            var file = Path.Combine(folder, "case.jzm");
            using (var writer = JazminWriter.Create(file, [new JazminColumn("a", JazminType.Int), new JazminColumn("A", JazminType.Int)]))
                writer.WriteRow(new Dictionary<string, object?> { ["a"] = 1L, ["A"] = 2L });
            using var reader = JazminReader.Open(file);
            var row = reader.Rows(new JazminQueryOptions { Select = ["A", "a"] }).Single();
            Assert.Equal([("A", 2L), ("a", 1L)], row.Select(pair => (pair.Key, (long)pair.Value!)));
            Refused("A", () => reader.Rows(new JazminQueryOptions { Select = ["A", "a", "A"] }), "Rows");
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }
}
