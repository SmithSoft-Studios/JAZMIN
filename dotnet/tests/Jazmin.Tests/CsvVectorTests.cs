using System.Text;
using System.Text.Json.Nodes;
using Jazmin;
using Jazmin.Formats;
using Jazmin.Query;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// The shared vectors for CSV (spec 10.2): spec/conformance/csv.json, which the JavaScript library, the Rust core
/// and the Python package run too. Every library reads the same columns and rows from CSV text, refuses the same
/// texts, and writes the same CSV text from a file.
/// </summary>
public class CsvVectorTests
{
    private static readonly JsonObject Vectors =
        JsonNode.Parse(File.ReadAllText(Path.Combine(ConformanceTests.Spec, "conformance", "csv.json")))!.AsObject();

    private static string Csv(JazminReader reader, JazminFilter? filter = null, JazminQueryOptions? options = null, char delimiter = ',', string? newline = null)
    {
        var columns = options?.Select is { } select ? select.Select(name => reader.Columns.First(c => c.Name == name)).ToList() : reader.Columns;
        var output = new StringWriter();
        if (newline is null) CsvFormat.Write(output, columns, reader.Find(filter, options), delimiter);
        else CsvFormat.Write(output, columns, reader.Find(filter, options), delimiter, newline);
        return output.ToString();
    }

    /// <summary>
    /// Whether an entry's delimiter cannot be given to this library: its delimiter is a <c>char</c>, which holds one
    /// UTF-16 unit, so one of no character, of several or of a character above U+FFFF is refused by the type.
    /// </summary>
    private static bool DelimiterIsNoChar(JsonNode entry) => entry["delimiter"] is { } delimiter && ((string)delimiter!).Length != 1;

    /// <summary>
    /// Each text of <c>reads</c>, and each file of <c>bytes</c> (hex: a file is UTF-8 text, and one with bytes that
    /// are not is refused, not read with U+FFFD in their place).
    /// </summary>
    [Fact]
    public void CsvTextGivesTheColumnsAndRowsOfEveryLibrary()
    {
        var folder = Directory.CreateTempSubdirectory("jazmin-csv-").FullName;
        var differ = new List<string>();
        var byTheType = 0;
        var (reads, bytes) = (Vectors["reads"]!.AsArray(), Vectors["bytes"]!.AsArray());
        try
        {
            foreach (var entry in reads.Concat(bytes))
            {
                var name = (string)entry!["name"]!;
                if (DelimiterIsNoChar(entry))
                {
                    byTheType++;
                    continue;
                }
                var (input, output) = (Path.Combine(folder, "in.csv"), Path.Combine(folder, "out.jzm"));
                File.WriteAllBytes(input, entry["hex"] is { } hex ? Convert.FromHexString((string)hex!) : Encoding.UTF8.GetBytes((string)entry["csv"]!));
                File.Delete(output);
                var given = name.StartsWith("columns given", StringComparison.Ordinal)
                    ? entry["columns"]!.AsArray().Select(c => new JazminColumn((string)c!["name"]!, Enum.Parse<JazminType>((string)c["type"]!, ignoreCase: true))).ToList()
                    : null;
                string found;
                try
                {
                    JazminConvert.FromCsvFile(input, output, inferTypes: (bool?)entry["inferTypes"] ?? true,
                        delimiter: ((string?)entry["delimiter"] ?? ",")[0], columns: given);
                    using var reader = JazminReader.Open(File.ReadAllBytes(output));
                    var columns = reader.Columns.Select(c => $"{c.Name} {c.Type.ToString().ToLowerInvariant()} {c.Nullable}");
                    found = $"{string.Join(", ", columns)} | {reader.RowCount} | {Csv(reader)}";
                }
                catch (JazminValidationException e)
                {
                    found = $"refused: {e.Message}";
                    Assert.False(File.Exists(output), name);
                }
                var expected = entry["error"] is { } error
                    ? $"refused: {(string)error!}"
                    : $"{string.Join(", ", entry["columns"]!.AsArray().Select(c => $"{(string)c!["name"]!} {(string)c["type"]!} {(bool)c["nullable"]!}"))} | {(long)entry["rows"]!} | {(string)entry["written"]!}";
                if (found != expected) differ.Add($"{name}:\n  found    {found}\n  expected {expected}");
            }
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
        Assert.True(reads.Count >= 170 && bytes.Count >= 109, "the vectors were read");
        Assert.True(byTheType >= 4, $"{byTheType} delimiters that are not one char");
        Assert.True(bytes.Count(entry => (string?)entry!["error"] == "CSV is not UTF-8 text") >= 94, "the files that are not UTF-8");
        Assert.True(differ.Count == 0, string.Join("\n", differ));
    }

    [Fact]
    public void FilesGiveTheCsvTextOfEveryLibrary()
    {
        var writes = Vectors["writes"]!.AsArray();
        var (compared, refused, byTheType) = (0, 0, 0);
        foreach (var entry in writes)
        {
            if (DelimiterIsNoChar(entry!))
            {
                byTheType++;
                continue;
            }
            using var reader = JazminReader.Open(Path.Combine(ConformanceTests.Spec, "fixtures", (string)entry!["fixture"]!),
                new JazminReadOptions { Table = (string?)entry["table"] });
            var options = new JazminQueryOptions
            {
                Select = entry["select"]?.AsArray().Select(n => (string)n!).ToList(),
                Offset = (long?)entry["offset"] ?? 0,
                Limit = (long?)entry["limit"],
                Reverse = (bool?)entry["reverse"] ?? false,
            };
            var filter = entry["filter"] is { } given ? JazminFilter.Parse(given.ToJsonString()) : null;
            var (delimiter, newline) = (((string?)entry["delimiter"] ?? ",")[0], (string?)entry["newline"]);
            if (entry["error"] is { } error)
            {
                // A delimiter or a line end with no meaning, and a negative limit or offset (spec 10.2, 9.6): refused
                // in the words the other libraries use.
                Assert.Equal((string)error!, Assert.Throws<JazminValidationException>(() => Csv(reader, filter, options, delimiter, newline)).Message);
                refused++;
                continue;
            }
            Assert.Equal((string)entry["csv"]!, Csv(reader, filter, options, delimiter, newline));
            compared++;
        }
        Assert.True(compared >= 13 && refused >= 12 && byTheType >= 3, $"every vector was read: {compared} compared, {refused} refused, {byTheType} by the type");
    }
}
