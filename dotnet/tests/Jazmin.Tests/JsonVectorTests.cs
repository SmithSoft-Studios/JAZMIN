using System.Text.Json.Nodes;
using Jazmin;
using Jazmin.Formats;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// The shared vectors for JSON that is read from a file (spec 10.1): spec/conformance/json.json, which the JavaScript
/// library runs too. Both libraries read the same columns and rows from the bytes of a file, an array of objects or
/// JSON Lines, and refuse a file whose bytes are not UTF-8 in the same words: it is not read with U+FFFD in place of
/// those bytes.
/// </summary>
public class JsonVectorTests
{
    private static readonly JsonNode Vectors =
        JsonNode.Parse(File.ReadAllText(Path.Combine(ConformanceTests.Spec, "conformance", "json.json")))!;

    private static readonly JsonArray Bytes = Vectors["bytes"]!.AsArray();

    private static readonly JsonArray Reads = Vectors["reads"]!.AsArray();

    private static string Found(JazminReader reader)
    {
        var csv = new StringWriter();
        CsvFormat.Write(csv, reader.Columns, reader.Find((Jazmin.Query.JazminFilter?)null, null), ',');
        var columns = reader.Columns.Select(c => $"{c.Name} {c.Type.ToString().ToLowerInvariant()} {c.Nullable}");
        return $"{string.Join(", ", columns)} | {reader.RowCount} | {csv}";
    }

    private static JazminColumn Column(JsonNode c) =>
        new((string)c["name"]!, Enum.Parse<JazminType>((string)c["type"]!, ignoreCase: true)) { Nullable = (bool?)c["nullable"] ?? true };

    [Fact]
    public void TheBytesOfAJsonFileGiveTheColumnsAndRowsOfEveryLibrary_AndBytesThatAreNotUtf8AreRefused()
    {
        var folder = Directory.CreateTempSubdirectory("jazmin-json-").FullName;
        var differ = new List<string>();
        try
        {
            foreach (var entry in Bytes)
            {
                var name = (string)entry!["name"]!;
                var (input, output) = (Path.Combine(folder, "in.json"), Path.Combine(folder, "out.jzm"));
                var given = name.StartsWith("columns given", StringComparison.Ordinal) ? entry["columns"]!.AsArray().Select(c => Column(c!)).ToList() : null;
                var expected = entry["error"] is { } error ? $"refused: {(string)error!}"
                    : $"{string.Join(", ", entry["columns"]!.AsArray().Select(c => $"{(string)c!["name"]!} {(string)c["type"]!} {(bool)c["nullable"]!}"))} | {(long)entry["rows"]!} | {(string)entry["written"]!}";
                string found;
                File.WriteAllBytes(input, Convert.FromHexString((string)entry["hex"]!));
                File.Delete(output);
                try
                {
                    JazminConvert.FromJsonFile(input, output, columns: given);
                    using var reader = JazminReader.Open(File.ReadAllBytes(output));
                    found = Found(reader);
                }
                catch (JazminValidationException e)
                {
                    found = $"refused: {e.Message}";
                }
                catch (Exception e)
                {
                    found = $"an error that is not the library's, {e.GetType().Name}: {e.Message}";
                }
                if (found != expected) differ.Add($"{name}:\n  found    {found}\n  expected {expected}");
                if (!found.Contains(" | ", StringComparison.Ordinal)) Assert.False(File.Exists(output), $"{name}: a file is left");
                // The file that was read is closed: it can be opened by one that shares it with no one.
                using var alone = new FileStream(input, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
            }
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
        Assert.True(Bytes.Count >= 184, "the vectors were read");
        Assert.True(Bytes.Count(entry => (string?)entry!["error"] == "JSON is not UTF-8 text") >= 154, "the files that are not UTF-8");
        Assert.True(differ.Count == 0, $"{differ.Count} of {Bytes.Count} differ:\n{string.Join("\n", differ)}");
    }

    [Fact]
    public void JsonTextGivesTheColumnsAndRowsOfEveryLibrary()
    {
        var folder = Directory.CreateTempSubdirectory("jazmin-json-").FullName;
        var differ = new List<string>();
        try
        {
            foreach (var entry in Reads)
            {
                var name = (string)entry!["name"]!;
                var (input, output) = (Path.Combine(folder, "in.json"), Path.Combine(folder, "out.jzm"));
                var given = name.StartsWith("columns given", StringComparison.Ordinal) ? entry["columns"]!.AsArray().Select(c => Column(c!)).ToList() : null;
                var expected = entry["error"] is { } error ? $"refused: {(string)error!}"
                    : $"{string.Join(", ", entry["columns"]!.AsArray().Select(c => $"{(string)c!["name"]!} {(string)c["type"]!} {(bool)c["nullable"]!}"))} | {(long)entry["rows"]!} | {(string)entry["written"]!}";
                string found;
                File.WriteAllText(input, (string)entry["json"]!);
                File.Delete(output);
                try
                {
                    JazminConvert.FromJsonFile(input, output, columns: given);
                    using var reader = JazminReader.Open(File.ReadAllBytes(output));
                    found = Found(reader);
                }
                catch (JazminValidationException e)
                {
                    found = $"refused: {e.Message}";
                }
                catch (Exception e)
                {
                    found = $"an error that is not the library's, {e.GetType().Name}: {e.Message}";
                }
                if (found != expected) differ.Add($"{name}:\n  found    {found}\n  expected {expected}");
            }
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
        Assert.True(Reads.Count >= 17, "the reads vectors were read");
        Assert.True(differ.Count == 0, $"{differ.Count} of {Reads.Count} differ:\n{string.Join("\n", differ)}");
    }
}
