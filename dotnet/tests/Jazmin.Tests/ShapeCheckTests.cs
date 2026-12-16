using System.Text.Json.Nodes;
using Jazmin;
using Jazmin.Formats;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// The shared vectors for the check of an export shape (spec 10.4): spec/conformance/shape-check.json, which the
/// JavaScript library and the Rust core run too. Every library accepts the same shapes and names the same place.
/// </summary>
public class ShapeCheckTests
{
    private static readonly JsonObject Vectors =
        JsonNode.Parse(File.ReadAllText(Path.Combine(ConformanceTests.Spec, "conformance", "shape-check.json")))!.AsObject();

    private static IReadOnlyList<JazminColumn> Columns(JsonNode table) =>
        table.AsArray().Select(c => new JazminColumn((string)c!["name"]!, Enum.Parse<JazminType>((string)c["type"]!, ignoreCase: true))).ToList();

    /// <summary>What this library says of a shape: null when it is accepted, else its message.</summary>
    private static string? Mistake(string shape)
    {
        var tables = Vectors["tables"]!.AsObject().ToDictionary(t => t.Key, t => Columns(t.Value!));
        try
        {
            var parsed = JsonNode.Parse(shape) as JsonObject ?? throw new JazminValidationException("Shape: must be an object");
            JazminShape.Check(parsed, (string)Vectors["reads"]!, name => tables.GetValueOrDefault(name));
            return null;
        }
        catch (JazminValidationException e)
        {
            return e.Message;
        }
    }

    /// <summary>The place a message names: "Shape at a.b: ..." gives "a.b", "Shape: ..." gives "".</summary>
    private static string Place(string message)
    {
        Assert.StartsWith("Shape", message);
        var rest = message["Shape".Length..];
        if (rest.StartsWith(": ")) return "";
        Assert.StartsWith(" at ", rest);
        return rest[" at ".Length..rest.IndexOf(": ", StringComparison.Ordinal)];
    }

    [Fact]
    public void EveryShapeIsAcceptedOrRefusedAtTheSamePlaceAsInEveryLibrary()
    {
        var differ = new List<string>();
        var shapes = Vectors["shapes"]!.AsArray();
        foreach (var entry in shapes)
        {
            var shape = (string)entry!["shape"]!;
            var mistake = Mistake(shape);
            var expected = entry["ok"] is not null ? "ok" : $"at '{(string)entry["at"]!}'";
            var found = mistake is null ? "ok" : $"at '{Place(mistake)}'";
            if (found != expected) differ.Add($"{shape}: expected {expected}, found {found} ({mistake})");
            else if (entry["message"] is { } message && mistake != (string)message!) differ.Add($"{shape}: message '{mistake}', expected '{(string)message!}'");
        }
        Assert.True(shapes.Count >= 72, "the vectors were read");
        Assert.True(differ.Count == 0, string.Join("\n", differ));
    }
}
