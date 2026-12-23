using System.Text;
using System.Text.Json.Nodes;
using Jazmin;
using Jazmin.Formats;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// The shared vectors for XML (spec 10.3): spec/conformance/xml.json, which the JavaScript library runs too. Both
/// libraries read the same columns and rows from XML text and refuse the same texts: with the same words where the
/// rule is the spec's, and each in the words of its parser where the text is not well-formed XML.
/// </summary>
public class XmlVectorTests
{
    private static readonly JsonObject Vectors =
        JsonNode.Parse(File.ReadAllText(Path.Combine(ConformanceTests.Spec, "conformance", "xml.json")))!.AsObject();

    private static string Found(JazminReader reader)
    {
        var csv = new StringWriter();
        CsvFormat.Write(csv, reader.Columns, reader.Find((Jazmin.Query.JazminFilter?)null, null), ',');
        var columns = reader.Columns.Select(c => $"{c.Name} {c.Type.ToString().ToLowerInvariant()} {c.Nullable}");
        return $"{string.Join(", ", columns)} | {reader.RowCount} | {csv}";
    }

    private static JazminColumn Column(JsonNode c) => new((string?)c["name"] ?? "item", Enum.Parse<JazminType>((string)c["type"]!, ignoreCase: true))
    {
        Nullable = (bool?)c["nullable"] ?? true,
        Item = c["item"] is { } item ? Column(item) : null,
        Fields = c["fields"] is JsonArray fields ? fields.Select(f => Column(f!)).ToList() : null,
    };

    [Fact]
    public void XmlTextGivesTheColumnsAndRowsOfEveryLibrary_AsTextAndAsAFile()
    {
        var folder = Directory.CreateTempSubdirectory("jazmin-xml-").FullName;
        var differ = new List<string>();
        var (reads, bytes) = (Vectors["reads"]!.AsArray(), Vectors["bytes"]!.AsArray());
        try
        {
            // Each text of reads, and each file of bytes (hex: a file is UTF-8 text, and one with bytes that are not is
            // refused, not read with U+FFFD in their place).
            foreach (var entry in reads.Concat(bytes))
            {
                var name = (string)entry!["name"]!;
                var data = entry["hex"] is { } hex ? Convert.FromHexString((string)hex!) : null;
                var xml = data is null ? (string)entry["xml"]! : "";
                var infer = (bool?)entry["inferTypes"] ?? true;
                var (input, output) = (Path.Combine(folder, "in.xml"), Path.Combine(folder, "out.jzm"));
                var given = name.StartsWith("columns given", StringComparison.Ordinal) ? entry["columns"]!.AsArray().Select(c => Column(c!)).ToList() : null;
                var refused = entry["refused"] is not null;
                var expected = refused ? "refused"
                    : entry["error"] is { } error ? $"refused: {(string)error!}"
                    : $"{string.Join(", ", entry["columns"]!.AsArray().Select(c => $"{(string)c!["name"]!} {(string)c["type"]!} {(bool)c["nullable"]!}"))} | {(long)entry["rows"]!} | {(string)entry["written"]!}";

                string Answer(Func<JazminReader> read)
                {
                    try
                    {
                        using var reader = read();
                        return Found(reader);
                    }
                    catch (JazminValidationException e)
                    {
                        return refused ? "refused" : $"refused: {e.Message}";
                    }
                }

                var asFile = Answer(() =>
                {
                    File.WriteAllBytes(input, data ?? Encoding.UTF8.GetBytes(xml));
                    File.Delete(output);
                    JazminConvert.FromXmlFile(input, output, inferTypes: infer, columns: given);
                    return JazminReader.Open(File.ReadAllBytes(output));
                });
                if (asFile != expected) differ.Add($"{name}, as a file:\n  found    {asFile}\n  expected {expected}");
                if (asFile.StartsWith("refused", StringComparison.Ordinal)) Assert.False(File.Exists(output), name);
                if (given is not null || data is not null) continue; // text is read with its columns worked out
                var asText = Answer(() => JazminReader.Open(JazminConvert.FromXml(xml, inferTypes: infer)));
                if (asText != expected) differ.Add($"{name}, as text:\n  found    {asText}\n  expected {expected}");
            }
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
        Assert.True(reads.Count >= 487 && bytes.Count >= 98, "the vectors were read");
        Assert.True(bytes.Count(entry => (string?)entry!["error"] == "XML is not UTF-8 text") >= 83, "the files that are not UTF-8");
        Assert.True(differ.Count == 0, string.Join("\n", differ));
    }

    /// <summary>
    /// A table is written as the XML every library writes for it, compared in the form the suite compares XML in
    /// (which takes the text as an XML reader gives it, so a carriage return has to be a character reference), and
    /// read again the XML gives the same rows: as text, and as a file with the columns given.
    /// </summary>
    [Fact]
    public void ATableIsWrittenAsTheXmlOfEveryLibrary_AndReadAgainItGivesTheSameRows()
    {
        var folder = Directory.CreateTempSubdirectory("jazmin-xml-").FullName;
        var differ = new List<string>();
        var writes = Vectors["writes"]!.AsArray();
        static string Shown(IEnumerable<IEnumerable<string?>> rows) =>
            new JsonArray(rows.Select(row => (JsonNode)new JsonArray(row.Select(v => (JsonNode?)v).ToArray())).ToArray()).ToJsonString();
        try
        {
            foreach (var entry in writes)
            {
                var name = (string)entry!["name"]!;
                var names = entry["columns"]!.AsArray().Select(c => (string)c!).ToList();
                var columns = names.Select(n => new JazminColumn(n, JazminType.String) { Nullable = true }).ToList();
                var rows = entry["rows"]!.AsArray().Select(row => row!.AsArray().Select(v => (string?)v).ToList()).ToList();
                var (table, input, output) = (Path.Combine(folder, "table.jzm"), Path.Combine(folder, "in.xml"), Path.Combine(folder, "out.jzm"));
                File.Delete(table);
                using (var writer = JazminWriter.Create(table, columns))
                {
                    foreach (var row in rows) writer.WriteValues(row.Cast<object?>().ToArray());
                }
                var xml = JazminConvert.ToXml(File.ReadAllBytes(table));
                var comparable = ConformanceTests.ComparableXml(xml);
                if (comparable != (string)entry["xml"]!) differ.Add($"{name}, written:\n  found    {comparable}\n  expected {(string)entry["xml"]!}");

                var expected = Shown(rows);
                string Rows(JazminReader reader) => Shown(reader.Rows().Select(row => names.Select(n => row.TryGetValue(n, out var v) ? (string?)v : null)));
                using (var asText = JazminReader.Open(JazminConvert.FromXml(xml, inferTypes: false)))
                {
                    if (Rows(asText) != expected) differ.Add($"{name}, read again as text:\n  found    {Rows(asText)}\n  expected {expected}");
                }
                File.WriteAllBytes(input, Encoding.UTF8.GetBytes(xml));
                File.Delete(output);
                JazminConvert.FromXmlFile(input, output, columns: columns);
                using var asFile = JazminReader.Open(File.ReadAllBytes(output));
                if (Rows(asFile) != expected) differ.Add($"{name}, read again as a file:\n  found    {Rows(asFile)}\n  expected {expected}");
            }
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
        Assert.True(writes.Count >= 8, "the vectors were written");
        Assert.True(differ.Count == 0, string.Join("\n", differ));
    }
}
