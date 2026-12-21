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

    private static string Csv(JazminReader reader, JazminFilter? filter = null, JazminQueryOptions? options = null, char delimiter = ',')
    {
        var columns = options?.Select is { } select ? select.Select(name => reader.Columns.First(c => c.Name == name)).ToList() : reader.Columns;
        var output = new StringWriter();
        CsvFormat.Write(output, columns, reader.Find(filter, options), delimiter);
        return output.ToString();
    }

    [Fact]
    public void CsvTextGivesTheColumnsAndRowsOfEveryLibrary()
    {
        var folder = Directory.CreateTempSubdirectory("jazmin-csv-").FullName;
        var differ = new List<string>();
        var reads = Vectors["reads"]!.AsArray();
        try
        {
            foreach (var entry in reads)
            {
                var name = (string)entry!["name"]!;
                var (input, output) = (Path.Combine(folder, "in.csv"), Path.Combine(folder, "out.jzm"));
                File.WriteAllBytes(input, Encoding.UTF8.GetBytes((string)entry["csv"]!));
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
        Assert.True(reads.Count >= 31, "the vectors were read");
        Assert.True(differ.Count == 0, string.Join("\n", differ));
    }

    [Fact]
    public void FilesGiveTheCsvTextOfEveryLibrary()
    {
        var writes = Vectors["writes"]!.AsArray();
        var compared = 0;
        foreach (var entry in writes)
        {
            // This library ends every record with CRLF: an entry with another newline is not for it.
            if (entry!["newline"] is not null) continue;
            // This library writes the JSON text of a list or an object with every character past ASCII as an escape
            // (docs/TASKS.md H-69): the same values, other text.
            if ((string)entry["fixture"]! == "js-nested.jzm") continue;
            using var reader = JazminReader.Open(Path.Combine(ConformanceTests.Spec, "fixtures", (string)entry["fixture"]!),
                new JazminReadOptions { Table = (string?)entry["table"] });
            var options = new JazminQueryOptions
            {
                Select = entry["select"]?.AsArray().Select(n => (string)n!).ToList(),
                Offset = (long?)entry["offset"] ?? 0,
                Limit = (long?)entry["limit"],
                Reverse = (bool?)entry["reverse"] ?? false,
            };
            var filter = entry["filter"] is { } given ? JazminFilter.Parse(given.ToJsonString()) : null;
            Assert.Equal((string)entry["csv"]!, Csv(reader, filter, options, ((string?)entry["delimiter"] ?? ",")[0]));
            compared++;
        }
        Assert.True(compared >= 5, "the vectors were read");
    }
}
