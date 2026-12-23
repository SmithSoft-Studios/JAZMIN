using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Jazmin;
using Jazmin.Formats;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// The text of a float and of a JSON value in CSV (spec 10.2) is the text the JavaScript library and the Rust core
/// write, so that the same rows are the same CSV from every library. The expected texts here are JavaScript's own.
/// </summary>
public class JavaScriptTextTests
{
    [Fact]
    public void AFloatHasTheFewestDigits_AndAnExponentOnlyFrom1e21UpAndBelowAMillionth()
    {
        foreach (var (value, text) in new (double, string)[]
        {
            (0, "0"),
            (-0.0, "0"),
            (1, "1"),
            (-1, "-1"),
            (0.1, "0.1"),
            (1.5, "1.5"),
            (100, "100"),
            (1e15, "1000000000000000"),
            (1e16, "10000000000000000"),
            (123456789012345.6, "123456789012345.6"),
            (1234567890123456.8, "1234567890123456.8"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (1.5e21, "1.5e+21"),
            (123456789012345680000.0, "123456789012345680000"),
            (999999999999999900000.0, "999999999999999900000"),
            (1e-5, "0.00001"),
            (1e-6, "0.000001"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (0.000001234, "0.000001234"),
            (0.0000001234, "1.234e-7"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (9007199254740992.0, "9007199254740992"),
            (1234567.125, "1234567.125"),
            (1.0 / 3, "0.3333333333333333"),
            (-2.5e-10, "-2.5e-10"),
            (1e300, "1e+300"),
            (4.35, "4.35"),
            (0.30000000000000004, "0.30000000000000004"),
            (-1e22, "-1e+22"),
            (2.2250738585072014e-308, "2.2250738585072014e-308"),
            (123e-20, "1.23e-18"),
            (0.1 + 0.7, "0.7999999999999999"),
            (1e23, "1e+23"),
            (-123456789e15, "-1.23456789e+23"),
            (0.00001, "0.00001"),
            (0.0001, "0.0001"),
            (12345678912345678.0, "12345678912345678"),
            (double.NaN, "NaN"),
            (double.PositiveInfinity, "Infinity"),
            (double.NegativeInfinity, "-Infinity"),
        })
        {
            Assert.Equal(text, JavaScriptText.Number(value));
            Assert.Equal(text, TextValues.ToText(JazminType.Float, value));
        }
    }

    [Fact]
    public void EveryFloatReadsBackAsItself_AndIsLaidOutByItsSize()
    {
        // The form of JavaScript's Number::toString: digits, a point with digits after it, and an exponent with its sign.
        var form = new Regex(@"^-?(0|[1-9][0-9]*)(\.[0-9]*[1-9])?(e[+-][1-9][0-9]*)?$");
        var random = new Random(20261223);
        var bits = new byte[8];
        for (var i = 0; i < 200_000; i++)
        {
            random.NextBytes(bits);
            // Half of them of every size a float has, half of the sizes rows mostly hold.
            var value = i % 2 == 0 ? BitConverter.ToDouble(bits) : (random.NextDouble() - 0.5) * Math.Pow(10, random.Next(-9, 24));
            if (!double.IsFinite(value) || value == 0) continue;
            var text = JavaScriptText.Number(value);
            Assert.True(form.IsMatch(text), text);
            Assert.Equal(value, double.Parse(text, NumberStyles.Float, CultureInfo.InvariantCulture));
            var size = Math.Abs(value);
            Assert.True(text.Contains('e') == (size >= 1e21 || size < 1e-6), text);
            // No digit more than is needed: .NET's own shortest text has as many.
            Assert.Equal(Digits(value.ToString("R", CultureInfo.InvariantCulture)), Digits(text));
        }
    }

    /// <summary>The digits that say the value: without the sign, the point, the exponent, and the zeros that only place the point.</summary>
    private static string Digits(string text)
    {
        var e = text.IndexOfAny(['e', 'E']);
        var digits = (e < 0 ? text : text[..e]).Replace("-", "").Replace(".", "");
        return digits.Trim('0');
    }

    [Fact]
    public void JsonTextHasTheEscapesJsonNeeds_AndNoOthers()
    {
        string Text(string value)
        {
            var text = new StringBuilder();
            JavaScriptText.AppendString(text, value);
            return text.ToString();
        }
        // What JSON.stringify gives for each.
        Assert.Equal("\"Zoë <b>&'+ 名前 / 😀\"", Text("Zoë <b>&'+ 名前 / 😀"));
        Assert.Equal("\"q\\\"q back\\\\slash\"", Text("q\"q back\\slash"));
        Assert.Equal("\"\\b\\t\\n\\f\\r\"", Text("\b\t\n\f\r"));
        Assert.Equal("\"\\u0000\\u0001\\u001f \\u007f\\u0080\\u2028\\u2029\"".Replace("\\u007f", "\u007f").Replace("\\u0080", "\u0080").Replace("\\u2028", "\u2028").Replace("\\u2029", "\u2029"),
            Text("\0\u0001\u001f \u007f\u0080\u2028\u2029"));
        // Half of a pair on its own is written as an escape, in either place; a whole pair is written as it is.
        Assert.Equal("\"\\ud83d\"", Text("\ud83d"));
        Assert.Equal("\"a\\ude00b\"", Text("a\ude00b"));
        Assert.Equal("\"\\ud83dx😀\\ud83d\"", Text("\ud83dx😀\ud83d"));
        Assert.Equal("\"\"", Text(""));

        // A value as a whole: no white space, the members in their order.
        var node = JsonNode.Parse(" { \"b\" : [ 1 , 2.5 , true , null , \"C\\u00F4te\" ] , \"a\" : { } , \"\\u00e9\" : [ ] } ");
        Assert.Equal("{\"b\":[1,2.5,true,null,\"Côte\"],\"a\":{},\"é\":[]}", JavaScriptText.Json(node));
        Assert.Equal("null", JavaScriptText.Json(null));
        Assert.Equal("{\"a\":null}", JavaScriptText.Json(new JsonObject { ["a"] = null }));
        Assert.Equal("\"Côte\"", TextValues.ToText(JazminType.Json, JsonValue.Create("Côte")!));
    }

    [Fact]
    public void TheValueOfAJsonColumn_HasItsStringsWithTheEscapesJsonNeeds_AndItsNumbersAsTheyWereWritten()
    {
        static string Text(string json) => TextValues.ToText(JazminType.Json, JsonNode.Parse(json)!);
        // What .NET writes as an escape and JSON.stringify does not: a pair, the line separators, DEL, and what is past it.
        Assert.Equal("{\"a\":\"Zoë 😀 名前 <b>&'+ / \u2028\u2029\u007f\u0080\"}", Text("{ \"a\" : \"Zo\\u00eb \\ud83d\\ude00 \\u540d\\u524d <b>&'+ \\/ \\u2028\\u2029\\u007F\\u0080\" }"));
        // The escapes JSON needs stay, with lower-case digits; a backslash before a u is not the start of one.
        Assert.Equal("[\"\\u0001\\u001f\\u000b\",\"\\b\\t\\n\\f\\r\",\"q\\\"q\",\"back\\\\u0041 \\\\\\\\u00e9\",\"\\\\\"]",
            Text("[\"\\u0001\\u001F\\u000B\", \"\\b\\t\\n\\f\\r\", \"q\\\"q\", \"back\\\\u0041 \\\\\\\\u00e9\", \"\\\\\"]"));
        Assert.Equal("\"é\"", Text("\"\\u00e9\""));
        Assert.Equal("\"😀\"", Text("\"\\uD83D\\uDE00\""));
        // Numbers keep the text they were written with, as in the Rust core.
        Assert.Equal("[1E2,1.0,12345678901234567890,-0,0.10,1e+21]", Text("[1E2, 1.0, 12345678901234567890, -0, 0.10, 1e+21]"));
        Assert.Equal("{\"b\":[1,2.5,true,null,\"Côte\"],\"a\":{},\"é\":[]}", Text(" { \"b\" : [ 1 , 2.5 , true , null , \"C\\u00F4te\" ] , \"a\" : { } , \"\\u00e9\" : [ ] } "));
        // The value of a list or an object column is made from its items and fields: a float in it is laid out as JavaScript's.
        Assert.Equal("{\"name\":\"Ünï\",\"n\":1e+21,\"list\":[1e-7,0,7]}",
            TextValues.ToText(JazminType.Object, new JsonObject { ["name"] = "Ünï", ["n"] = 1e21, ["list"] = new JsonArray(1e-7, -0.0, 7L) }));
    }

    [Fact]
    public void ANumberInJson_KeepsItsTextWhenRead_AndIsLaidOutAsJavaScriptsWhenMadeHere()
    {
        // Read from JSON text: the text is kept, so that no digit is lost (the Rust core does the same).
        Assert.Equal("[1E2,1.0,12345678901234567890,-0,0.10]", JavaScriptText.Json(JsonNode.Parse("[1E2, 1.0, 12345678901234567890, -0, 0.10]")));
        // Made from .NET numbers: a float as JavaScript writes it, the others with their digits.
        var made = new JsonArray(JsonValue.Create(1e21), JsonValue.Create(1e-7), JsonValue.Create(-0.0), JsonValue.Create(1e15), JsonValue.Create(0.1),
            JsonValue.Create(0.1f), JsonValue.Create(1e-7f), JsonValue.Create(long.MaxValue), JsonValue.Create(0.10m), JsonValue.Create(7), JsonValue.Create(ulong.MaxValue));
        Assert.Equal("[1e+21,1e-7,0,1000000000000000,0.1,0.1,1e-7,9223372036854775807,0.10,7,18446744073709551615]", JavaScriptText.Json(made));
        // A value that is a string in JSON and not in .NET, and one made from a .NET object.
        Assert.Equal("\"2026-03-14T22:00:00Z\"", JavaScriptText.Json(JsonValue.Create(new DateTime(2026, 3, 14, 22, 0, 0, DateTimeKind.Utc))));
        Assert.Equal("{\"name\":\"Zoë\",\"n\":[1,2]}", JavaScriptText.Json(JsonSerializer.SerializeToNode(new { name = "Zoë", n = new[] { 1, 2 } })));
    }

    [Fact]
    public void CsvIsWrittenWithTheLineEndAsked_AndAnotherIsRefused()
    {
        var columns = new[] { new JazminColumn("id", JazminType.Int), new JazminColumn("f", JazminType.Float), new JazminColumn("j", JazminType.Json) };
        var rows = new[]
        {
            new Dictionary<string, object?> { ["id"] = 1L, ["f"] = 1e21, ["j"] = JsonNode.Parse("{\"a\":\"Zo\\u00eb\"}") },
            new Dictionary<string, object?> { ["id"] = 2L, ["f"] = -0.0, ["j"] = null },
        };
        string Csv(string? newline)
        {
            var output = new StringWriter();
            if (newline is null) CsvFormat.Write(output, columns, rows);
            else CsvFormat.Write(output, columns, rows, ';', newline);
            return output.ToString();
        }
        Assert.Equal("id,f,j\r\n1,1e+21,\"{\"\"a\"\":\"\"Zoë\"\"}\"\r\n2,0,\r\n", Csv(null));
        Assert.Equal("id;f;j\n1;1e+21;\"{\"\"a\"\":\"\"Zoë\"\"}\"\n2;0;\n", Csv("\n"));
        Assert.Equal("id;f;j\r1;1e+21;\"{\"\"a\"\":\"\"Zoë\"\"}\"\r2;0;\r", Csv("\r"));
        Assert.Equal("id;f;j\r\n1;1e+21;\"{\"\"a\"\":\"\"Zoë\"\"}\"\r\n2;0;\r\n", Csv("\r\n"));
        foreach (var other in new[] { "", "|", "\n\n", "\n\r", " " })
        {
            var refused = Assert.Throws<JazminValidationException>(() => Csv(other));
            Assert.Equal("The line end of CSV is \"\\r\\n\", \"\\n\" or \"\\r\"", refused.Message);
        }
    }
}
