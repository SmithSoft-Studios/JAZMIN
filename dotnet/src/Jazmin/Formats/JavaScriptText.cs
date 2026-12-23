using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Jazmin.Formats;

/// <summary>
/// Text as the JavaScript library and the Rust core write it, so that the same value is the same text in every
/// library (spec 10.2): a float as ECMAScript lays a number out, and JSON text with the escapes JSON needs and no
/// others.
/// </summary>
internal static class JavaScriptText
{
    private static readonly JsonSerializerOptions FewEscapes = new() { Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping };

    /// <summary>
    /// A float: the fewest digits that read back as the same value, with an exponent only from 1e21 up and below
    /// 0.000001 (<c>100</c>, <c>0.000001</c>, <c>1e+21</c>, <c>1e-7</c>). Zero has no sign.
    /// </summary>
    public static string Number(double value)
    {
        if (value == 0) return "0"; // also -0
        var text = value.ToString("R", CultureInfo.InvariantCulture);
        if (!text.Contains('E')) return text; // also NaN, Infinity and -Infinity
        var laid = Builder();
        AppendLaidOut(laid, text);
        return Text(laid);
    }

    [ThreadStatic]
    private static StringBuilder? Kept;

    /// <summary>One builder a thread, used again for every value: an export writes one of these texts for each row.</summary>
    private static StringBuilder Builder()
    {
        var builder = Kept ?? new StringBuilder(256);
        Kept = null;
        return builder;
    }

    private static string Text(StringBuilder builder)
    {
        var text = builder.ToString();
        if (builder.Capacity <= 4096)
        {
            builder.Clear();
            Kept = builder;
        }
        return text;
    }

    private static void AppendNumber(StringBuilder text, double value)
    {
        if (value == 0)
        {
            text.Append('0');
            return;
        }
        Span<char> buffer = stackalloc char[32];
        value.TryFormat(buffer, out var length, "R", CultureInfo.InvariantCulture);
        AppendLaidOut(text, buffer[..length]);
    }

    /// <summary>
    /// .NET's round-trip text of a number, laid out as JavaScript's. .NET has the same digits and uses an exponent for
    /// every value JavaScript uses one for, and for more: so text without one is JavaScript's already.
    /// </summary>
    private static void AppendLaidOut(StringBuilder laid, ReadOnlySpan<char> text)
    {
        var e = text.IndexOf('E');
        if (e < 0)
        {
            laid.Append(text);
            return;
        }
        var negative = text[0] == '-';
        var mantissa = text[(negative ? 1 : 0)..e];
        var exponent = int.Parse(text[(e + 1)..], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture);
        Span<char> digits = stackalloc char[mantissa.Length];
        var count = 0;
        foreach (var c in mantissa) if (c != '.') digits[count++] = c;
        digits = digits[..count];
        var point = exponent + 1; // where the point goes, counted from the first digit
        if (negative) laid.Append('-');
        if (count <= point && point <= 21) laid.Append(digits).Append('0', point - count);
        else if (0 < point && point <= 21) laid.Append(digits[..point]).Append('.').Append(digits[point..]);
        else if (-6 < point && point <= 0) laid.Append("0.").Append('0', -point).Append(digits);
        else
        {
            laid.Append(digits[0]);
            if (count > 1) laid.Append('.').Append(digits[1..]);
            Span<char> size = stackalloc char[4];
            Math.Abs(exponent).TryFormat(size, out var length, default, CultureInfo.InvariantCulture);
            laid.Append('e').Append(exponent < 0 ? '-' : '+').Append(size[..length]);
        }
    }

    /// <summary>
    /// The value of a <c>json</c> column as text with no white space: the strings with the escapes of JavaScript's
    /// JSON.stringify, the numbers with the text they have. The value is most often still as it was read from the
    /// file's text, and .NET then writes it without building its members: so its own writer is used, and only the
    /// escapes JSON does not need are taken out of what it wrote.
    /// </summary>
    public static string JsonColumn(JsonNode node)
    {
        var written = node.ToJsonString(FewEscapes);
        var at = written.IndexOf("\\u", StringComparison.Ordinal);
        if (at < 0) return written;
        // A backslash is only ever in a string, and begins an escape there.
        var text = Builder();
        var from = 0;
        for (var i = written.IndexOf('\\'); i >= 0 && i + 1 < written.Length; i = written.IndexOf('\\', i))
        {
            if (written[i + 1] != 'u')
            {
                i += 2; // \" \\ \b \f \n \r \t: as JSON.stringify writes them
                continue;
            }
            var unit = (char)ushort.Parse(written.AsSpan(i + 2, 4), NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture);
            text.Append(written, from, i - from);
            var whole = char.IsHighSurrogate(unit) && i + 12 <= written.Length && written[i + 6] == '\\' && written[i + 7] == 'u'
                && ushort.TryParse(written.AsSpan(i + 8, 4), NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var second) && char.IsLowSurrogate((char)second)
                ? (char)second : '\0';
            if (whole != '\0')
            {
                text.Append(unit).Append(whole);
                i += 12;
            }
            else
            {
                AppendUnit(text, unit, lone: char.IsSurrogate(unit));
                i += 6;
            }
            from = i;
        }
        return Text(text.Append(written, from, written.Length - from));
    }

    /// <summary>
    /// A JSON value as text with no white space, member by member: for a value that was made here, as the value of a
    /// list or an object column is. A string has the escapes of JavaScript's JSON.stringify. A float made here is
    /// laid out as JavaScript's; a number read from JSON text keeps the text it was written with.
    /// </summary>
    public static string Json(JsonNode? node)
    {
        var text = Builder();
        Append(text, node);
        return Text(text);
    }

    private static void Append(StringBuilder text, JsonNode? node)
    {
        switch (node)
        {
            case null:
                text.Append("null");
                break;
            case JsonObject members:
                text.Append('{');
                var first = true;
                foreach (var (name, member) in members)
                {
                    if (!first) text.Append(',');
                    first = false;
                    AppendString(text, name);
                    text.Append(':');
                    Append(text, member);
                }
                text.Append('}');
                break;
            case JsonArray items:
                text.Append('[');
                for (var i = 0; i < items.Count; i++)
                {
                    if (i > 0) text.Append(',');
                    Append(text, items[i]);
                }
                text.Append(']');
                break;
            default:
                AppendValue(text, node.AsValue());
                break;
        }
    }

    private static void AppendValue(StringBuilder text, JsonValue value)
    {
        switch (value.GetValueKind())
        {
            case JsonValueKind.String:
                // A value made from a date, a Guid or the like is a string in JSON, and not one in .NET.
                AppendString(text, value.TryGetValue<string>(out var known) ? known : JsonSerializer.Deserialize<string>(value.ToJsonString())!);
                break;
            case JsonValueKind.Number:
                if (value.TryGetValue<JsonElement>(out var read))
                {
                    foreach (var digit in JsonMarshal.GetRawUtf8Value(read)) text.Append((char)digit); // as it was written
                }
                else if (value.TryGetValue<double>(out var number) && double.IsFinite(number)) AppendNumber(text, number);
                else if (value.TryGetValue<long>(out var whole)) text.Append(CultureInfo.InvariantCulture, $"{whole}");
                else
                {
                    var written = value.ToJsonString(); // a float32, a decimal and the other .NET numbers
                    if (written == "-0") text.Append('0');
                    else AppendLaidOut(text, written);
                }
                break;
            case JsonValueKind.True:
                text.Append("true");
                break;
            case JsonValueKind.False:
                text.Append("false");
                break;
            case JsonValueKind.Null:
                text.Append("null");
                break;
            default:
                // A value made from a .NET object or list: its members as JSON has them.
                Append(text, JsonNode.Parse(value.ToJsonString()));
                break;
        }
    }

    /// <summary>
    /// A string in quotes with the escapes of JSON.stringify: a quote, a backslash, the characters below a space
    /// (<c>\b \t \n \f \r</c>, or <c>\u00</c> and two lower-case digits) and half of a surrogate pair on its own.
    /// </summary>
    public static void AppendString(StringBuilder text, string value)
    {
        text.Append('"');
        var from = 0;
        for (var i = 0; i < value.Length; i++)
        {
            var c = value[i];
            if (c >= ' ' && c != '"' && c != '\\' && !char.IsSurrogate(c)) continue;
            var lone = false;
            if (char.IsSurrogate(c))
            {
                if (char.IsHighSurrogate(c) && i + 1 < value.Length && char.IsLowSurrogate(value[i + 1]))
                {
                    i++; // a whole pair is written as it is
                    continue;
                }
                lone = true;
            }
            text.Append(value, from, i - from);
            AppendUnit(text, c, lone);
            from = i + 1;
        }
        text.Append(value, from, value.Length - from).Append('"');
    }

    /// <summary>One UTF-16 unit of a string, as an escape when JSON.stringify writes one for it.</summary>
    private static void AppendUnit(StringBuilder text, char unit, bool lone)
    {
        switch (unit)
        {
            case '"': text.Append("\\\""); break;
            case '\\': text.Append("\\\\"); break;
            case '\b': text.Append("\\b"); break;
            case '\f': text.Append("\\f"); break;
            case '\n': text.Append("\\n"); break;
            case '\r': text.Append("\\r"); break;
            case '\t': text.Append("\\t"); break;
            default:
                if (unit < ' ' || lone)
                {
                    Span<char> hex = stackalloc char[4];
                    ((int)unit).TryFormat(hex, out _, "x4", CultureInfo.InvariantCulture);
                    text.Append("\\u").Append(hex);
                }
                else text.Append(unit);
                break;
        }
    }
}
