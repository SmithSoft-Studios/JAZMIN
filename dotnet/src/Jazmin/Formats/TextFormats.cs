using System.Buffers;
using System.Globalization;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using System.Text.Unicode;
using System.Xml;
using Jazmin.Format;
using Jazmin.Query;
using Jazmin.Serialization;
using Formatting = Jazmin.Serialization.Formatting;

namespace Jazmin.Formats;

/// <summary>Rows in a format-neutral shape: column definitions plus values in column order.</summary>
public sealed record TabularData(IReadOnlyList<JazminColumn> Columns, IReadOnlyList<object?[]> Rows);

internal static class TextValues
{
    public static string ToText(JazminType type, object value) => value switch
    {
        DateTime dt => dt.ToUniversalTime().ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture),
        byte[] bytes => System.Convert.ToBase64String(bytes),
        // A json value is most often as it was read; the value of a list or an object was made here from its items and fields.
        JsonNode node => type == JazminType.Json ? JavaScriptText.JsonColumn(node) : JavaScriptText.Json(node),
        bool b => b ? "true" : "false",
        double d => JavaScriptText.Number(d),
        IFormattable f => f.ToString(null, CultureInfo.InvariantCulture),
        _ => value.ToString() ?? "",
    };

    /// <summary>The digits 0 to 9 from <paramref name="at"/> on: where they end. (A digit of another script is not one.)</summary>
    private static int DigitsEnd(string v, int at)
    {
        while (at < v.Length && v[at] is >= '0' and <= '9') at++;
        return at;
    }

    /// <summary>A whole number as text has it (spec 10.2): <c>-?[0-9]+</c>.</summary>
    internal static bool IsIntText(string v)
    {
        var start = v.Length > 0 && v[0] == '-' ? 1 : 0;
        return v.Length > start && DigitsEnd(v, start) == v.Length;
    }

    /// <summary>A number as text has it (spec 10.2): <c>-?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][-+]?[0-9]+)?</c>, which every whole number is too.</summary>
    internal static bool IsFloatText(string v)
    {
        var i = v.Length > 0 && v[0] == '-' ? 1 : 0;
        var whole = DigitsEnd(v, i);
        if (whole > i)
        {
            i = whole;
            if (i < v.Length && v[i] == '.') i = DigitsEnd(v, i + 1);
        }
        else if (i < v.Length && v[i] == '.' && DigitsEnd(v, i + 1) > i + 1) i = DigitsEnd(v, i + 1);
        else return false;
        if (i < v.Length && v[i] is 'e' or 'E')
        {
            i++;
            if (i < v.Length && v[i] is '+' or '-') i++;
            var exponent = DigitsEnd(v, i);
            if (exponent == i) return false;
            i = exponent;
        }
        return i == v.Length;
    }

    /// <summary><paramref name="word"/> (in lower case) in any case of the letters a to z. (A letter of another script is not one of them.)</summary>
    private static bool IsWord(string v, string word)
    {
        if (v.Length != word.Length) return false;
        for (var i = 0; i < v.Length; i++) if ((v[i] | 0x20) != word[i] || v[i] > 'z') return false;
        return true;
    }

    /// <summary>
    /// A column is int/float/bool only when every present value matches; otherwise string. The rows are CSV records, or
    /// with <paramref name="xml"/> the rows of XML: a value that is not of its column's type is refused with its line or
    /// its row (spec 10.2, 10.3).
    /// </summary>
    public static TabularData FromText(IReadOnlyList<string> names, IReadOnlyList<string?[]> rows, bool inferTypes, bool xml)
    {
        var inference = new TextColumnInference(names, inferTypes);
        foreach (var row in rows) inference.Add(row);
        var columns = inference.Columns();
        return new TabularData(columns, rows.Select((row, n) => Values(columns, row, n, xml)).ToList());
    }

    /// <summary>A record (<paramref name="n"/>, from 0) as values of <paramref name="columns"/> (positional; a missing field is null).</summary>
    private static object?[] Values(IReadOnlyList<JazminColumn> columns, string?[] row, long n, bool xml)
    {
        var values = new object?[columns.Count];
        for (var i = 0; i < values.Length; i++) values[i] = Read(columns[i], i < row.Length ? row[i] : null, n, xml);
        return values;
    }

    /// <summary>
    /// The type a present text value is inferred as: int, float, bool or string (spec 10.2). A whole number is an int
    /// whether or not a long holds it: one that it does not hold is refused when the value is read, never rounded.
    /// </summary>
    public static JazminType TypeOf(string v) =>
        IsIntText(v) ? JazminType.Int
        : IsFloatText(v) ? JazminType.Float
        : IsWord(v, "true") || IsWord(v, "false") ? JazminType.Bool
        : JazminType.String;

    /// <summary>The header is line 1 of CSV, so the record 0 is on line 2; the rows of XML are counted from 1.</summary>
    private static JazminValidationException NotOf(JazminColumn column, long n, string wanted, bool xml) =>
        new(xml ? $"XML row {n + 1}, column '{column.Name}': not {wanted}" : $"CSV line {n + 2}, column '{column.Name}': not {wanted}");

    /// <summary>
    /// A CSV field (of the record <paramref name="n"/>, from 0) as a value of its column (spec 10.2): the forms of the
    /// column's type and no others. Text that is not of the type is refused with its line and column, and never made
    /// into another value (double.Parse reads "1,5" as 15, and DateTimeOffset.Parse much that is no date here).
    /// </summary>
    public static object? FromCsv(JazminColumn column, string? text, long n) => Read(column, text, n, xml: false);

    /// <summary>
    /// The text of an XML element (of the row <paramref name="n"/>, from 0) as a value of its column (spec 10.3): by the
    /// rule CSV has. An empty element is the text of no characters, so it is no number.
    /// </summary>
    public static object? FromXml(JazminColumn column, string? text, long n) => Read(column, text, n, xml: true);

    private static object? Read(JazminColumn column, string? text, long n, bool xml)
    {
        if (text is null) return null;
        switch (column.Type)
        {
            case JazminType.String:
                return text;
            case JazminType.Int:
                return IsIntText(text) && long.TryParse(text, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var whole)
                    ? whole
                    : throw NotOf(column, n, "a whole number that an int holds", xml);
            case JazminType.Float:
                return IsFloatText(text) ? double.Parse(text, NumberStyles.Float, CultureInfo.InvariantCulture)
                    : text == "NaN" ? double.NaN
                    : text == "Infinity" ? double.PositiveInfinity
                    : text == "-Infinity" ? double.NegativeInfinity
                    : throw NotOf(column, n, "a number", xml);
            case JazminType.Bool:
                return IsWord(text, "true") ? true : IsWord(text, "false") ? false : throw NotOf(column, n, "true or false", xml);
            case JazminType.Decimal:
                return Decimals.IsText(text) ? text : throw NotOf(column, n, "a decimal, such as -12.50", xml); // the writer reads it from its text
            case JazminType.DateTime:
                return DateTimeMs(text) ?? throw NotOf(column, n, "a date and time, such as 2026-03-14T22:00:00.000Z", xml);
            case JazminType.Binary:
                return Base64Bytes(text) ?? throw NotOf(column, n, "bytes as Base64 text", xml);
            case JazminType.Json:
                try
                {
                    return JsonNode.Parse(text); // the text null is a null: a json column has no other null
                }
                catch (JsonException)
                {
                    throw NotOf(column, n, "JSON text", xml);
                }
            default:
                var format = xml ? "XML" : "CSV";
                throw new JazminValidationException($"{format} column '{column.Name}': a list or an object column is not read from {format}");
        }
    }

    private static int? Digits(string text, int at, int count)
    {
        if (at + count > text.Length) return null;
        var value = 0;
        for (var i = at; i < at + count; i++)
        {
            if (text[i] is < '0' or > '9') return null;
            value = value * 10 + (text[i] - '0');
        }
        return value;
    }

    /// <summary>
    /// A date and time as CSV has it (spec 10.2), in milliseconds since 1970, or null for any other text: a date
    /// (<c>2026-03-14</c>, <c>2026-03</c>, <c>2026</c>), which is midnight UTC, and after it, if any, <c>T</c>, a time
    /// (<c>22:00</c>, <c>22:00:00</c>, <c>22:00:00.000</c>) and <c>Z</c> or an offset (<c>+02:00</c>). A time with no
    /// <c>Z</c> and no offset is not one: what it means would depend on the computer's time zone. The day is one its
    /// month has.
    /// </summary>
    internal static long? DateTimeMs(string text)
    {
        if (Digits(text, 0, 4) is not { } year) return null;
        int at = 4, month = 1, day = 1;
        if (at < text.Length && text[at] == '-')
        {
            if (Digits(text, at + 1, 2) is not { } m) return null;
            (month, at) = (m, at + 3);
            if (at < text.Length && text[at] == '-')
            {
                if (Digits(text, at + 1, 2) is not { } d) return null;
                (day, at) = (d, at + 3);
            }
        }
        if (month is < 1 or > 12) return null;
        var leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        ReadOnlySpan<int> daysInMonth = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        if (day < 1 || day > daysInMonth[month - 1] + (month == 2 && leap ? 1 : 0)) return null;
        // Days since 1970-01-01 (the civil-from-days arithmetic, with March as the first month of the year). The year
        // is 0 to 9999, so no division here is of a number below zero but that of the year before year 0.
        long y = month <= 2 ? year - 1 : year;
        var era = y >= 0 ? y / 400 : -1;
        var yearOfEra = y - era * 400;
        long dayOfYear = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        var ms = (era * 146_097 + yearOfEra * 365 + yearOfEra / 4 - yearOfEra / 100 + dayOfYear - 719_468) * 86_400_000;
        if (at == text.Length) return ms;
        if (text[at] != 'T' || Digits(text, at + 1, 2) is not { } hour || at + 3 >= text.Length || text[at + 3] != ':' || Digits(text, at + 4, 2) is not { } minute) return null;
        at += 6;
        int second = 0, millis = 0;
        if (at < text.Length && text[at] == ':')
        {
            if (Digits(text, at + 1, 2) is not { } s) return null;
            (second, at) = (s, at + 3);
            if (at < text.Length && text[at] == '.')
            {
                var end = DigitsEnd(text, at + 1);
                var digits = end - at - 1;
                if (digits is < 1 or > 9) return null;
                // Digits after the third are dropped: a value in a file has whole milliseconds.
                for (var i = 0; i < 3; i++) millis = millis * 10 + (i < digits ? text[at + 1 + i] - '0' : 0);
                at = end;
            }
        }
        if (hour > 23 || minute > 59 || second > 59 || at >= text.Length) return null;
        var offset = 0;
        if (text[at] == 'Z') at++;
        else if (text[at] is '+' or '-')
        {
            if (Digits(text, at + 1, 2) is not { } hours || at + 3 >= text.Length || text[at + 3] != ':' || Digits(text, at + 4, 2) is not { } minutes) return null;
            if (hours > 23 || minutes > 59) return null;
            offset = (hours * 60 + minutes) * (text[at] == '-' ? -1 : 1);
            at += 6;
        }
        else return null;
        return at == text.Length ? ms + ((hour * 60L + minute - offset) * 60 + second) * 1000 + millis : null;
    }

    /// <summary>The value of a character of Base64 text, in either alphabet of RFC 4648, or -1.</summary>
    private static int Base64Value(char c) => c switch
    {
        >= 'A' and <= 'Z' => c - 'A',
        >= 'a' and <= 'z' => c - 'a' + 26,
        >= '0' and <= '9' => c - '0' + 52,
        '+' or '-' => 62,
        '/' or '_' => 63,
        _ => -1,
    };

    /// <summary>
    /// The bytes of Base64 text as CSV has it (spec 10.2), or null for any other text: either alphabet of RFC 4648, with
    /// its padding or with none. Nothing is passed over: white space, a character of neither alphabet, padding that is
    /// not the text's own, and a last character with bits that no encoder leaves set are all refused.
    /// </summary>
    internal static byte[]? Base64Bytes(string text)
    {
        var end = text.Length;
        while (end > 0 && text[end - 1] == '=') end--;
        var padding = text.Length - end;
        if (padding > 2 || (padding > 0 && text.Length % 4 != 0) || end % 4 == 1) return null;
        var bytes = new byte[end * 3 / 4];
        int held = 0, bits = 0, to = 0;
        for (var i = 0; i < end; i++)
        {
            var value = Base64Value(text[i]);
            if (value < 0) return null;
            held = (held << 6) | value;
            bits += 6;
            if (bits >= 8)
            {
                bits -= 8;
                bytes[to++] = (byte)(held >> bits);
                held &= (1 << bits) - 1;
            }
        }
        return held == 0 ? bytes : null; // the bits left over are padding, and are zero in text that an encoder wrote
    }
}

/// <summary>
/// Infers column types from text records one at a time, so a file can be read without loading it. A column is
/// int/float/bool only when every present value matches; otherwise string.
/// </summary>
internal sealed class TextColumnInference(IReadOnlyList<string> names, bool inferTypes)
{
    private readonly List<string> _names = [.. names];
    private readonly List<JazminType?> _types = [.. new JazminType?[names.Count]];
    private readonly List<bool> _nullable = [.. new bool[names.Count]];

    public int Width => _names.Count;

    /// <summary>A column first seen after <paramref name="nullable"/> (some records came before it): XML rows name their columns.</summary>
    public void Grow(string name, bool nullable)
    {
        _names.Add(name);
        _types.Add(null);
        _nullable.Add(nullable);
    }

    public void Add(string?[] record)
    {
        for (var i = 0; i < _types.Count; i++)
        {
            var v = i < record.Length ? record[i] : null;
            if (v is null)
            {
                _nullable[i] = true;
                continue;
            }
            var type = _types[i];
            if (type == JazminType.String) continue; // a string column stays one
            var t = inferTypes ? TextValues.TypeOf(v) : JazminType.String;
            _types[i] = type is null || type == t ? t : (type, t) is (JazminType.Int, JazminType.Float) or (JazminType.Float, JazminType.Int) ? JazminType.Float : JazminType.String;
        }
    }

    public List<JazminColumn> Columns() =>
        _names.Select((name, i) => new JazminColumn(name, _types[i] ?? JazminType.String) { Nullable = _nullable[i] }).ToList();
}

/// <summary>JSON array-of-objects conversion (System.Text.Json; no third-party dependency).</summary>
public static class JsonFormat
{
    private static readonly JsonWriterOptions Compact = new() { Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    private static readonly JsonWriterOptions Indented = new() { Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping, Indented = true };

    /// <summary>Streams rows as a JSON array. int and decimal values are written exactly.</summary>
    public static void Write(Stream output, IReadOnlyList<JazminColumn> columns, IEnumerable<IReadOnlyDictionary<string, object?>> rows,
        Formatting formatting = Formatting.None, NullValueHandling nulls = NullValueHandling.Include)
    {
        using var w = new Utf8JsonWriter(output, WriterOptions(formatting));
        w.WriteStartArray();
        int[]? positions = null; // a query's rows: values read by position, not looked up by name (3 times faster on 300 columns)
        IReadOnlyList<JazminColumn>? positionsOf = null;
        foreach (var row in rows)
        {
            if (row is JazminRow r)
            {
                if (!ReferenceEquals(positionsOf, r.Columns)) (positions, positionsOf) = (Positions(columns, r), r.Columns);
                WriteRow(w, columns, r, positions!, nulls);
            }
            else
            {
                WriteRow(w, columns, row, nulls);
            }
            if (w.BytesPending > 65536) w.Flush();
        }
        w.WriteEndArray();
    }

    internal static JsonWriterOptions WriterOptions(Formatting formatting) => formatting == Formatting.Indented ? Indented : Compact;

    /// <summary>One row as a JSON object (also for <see cref="JazminJsonStream"/>).</summary>
    internal static void WriteRow(Utf8JsonWriter w, IReadOnlyList<JazminColumn> columns, IReadOnlyDictionary<string, object?> row, NullValueHandling nulls)
    {
        w.WriteStartObject();
        foreach (var c in columns)
        {
            row.TryGetValue(c.Name, out var value);
            if (value is null && nulls == NullValueHandling.Ignore) continue;
            w.WritePropertyName(c.Name);
            WriteValue(w, c.Type, Nested.ForOutput(c, value));
        }
        w.WriteEndObject();
    }

    /// <summary>One row of a query as a JSON object, its values read by position (see <see cref="Positions"/>), not looked up by name.</summary>
    internal static void WriteRow(Utf8JsonWriter w, IReadOnlyList<JazminColumn> columns, JazminRow row, int[] positions, NullValueHandling nulls)
    {
        w.WriteStartObject();
        for (var i = 0; i < columns.Count; i++)
        {
            var value = positions[i] >= 0 ? row.ValueAt(positions[i]) : null;
            if (value is null && nulls == NullValueHandling.Ignore) continue;
            w.WritePropertyName(columns[i].Name);
            WriteValue(w, columns[i].Type, Nested.ForOutput(columns[i], value));
        }
        w.WriteEndObject();
    }

    /// <summary>
    /// Each column's position in a query's rows, worked out once from its first row; -1 where the row does not have the
    /// column (not selected, or another table's), which is written as null, as a lookup by name would find nothing.
    /// </summary>
    internal static int[] Positions(IReadOnlyList<JazminColumn> columns, JazminRow row)
    {
        var all = row.Columns;
        return columns.Select(c =>
        {
            if (!row.ContainsKey(c.Name)) return -1;
            for (var i = 0; i < all.Count; i++) if (ReferenceEquals(all[i], c) || all[i].Name == c.Name) return i;
            return -1;
        }).ToArray();
    }

    /// <summary>The columns a query's rows are written with: those it selects, in that order, or every visible one.</summary>
    internal static IReadOnlyList<JazminColumn> ColumnsOf(JazminReader reader, JazminQueryOptions? options) =>
        options?.Select is { } select
            ? select.Select(name => reader.Columns.FirstOrDefault(c => c.Name == name) ?? throw new JazminValidationException($"Unknown column '{name}'")).ToList()
            : reader.Columns;

    internal static void WriteValue(Utf8JsonWriter w, JazminType type, object? value)
    {
        switch (value)
        {
            case null: w.WriteNullValue(); break;
            case bool b: w.WriteBooleanValue(b); break;
            case long l: w.WriteNumberValue(l); break;
            case double d when double.IsFinite(d): w.WriteNumberValue(d); break;
            case double: w.WriteNullValue(); break; // NaN/Infinity cannot be represented in JSON
            case string s when type == JazminType.Decimal: w.WriteRawValue(s); break;
            case string s: w.WriteStringValue(s); break;
            case DateTime: w.WriteStringValue(TextValues.ToText(type, value)); break;
            case byte[] bytes: w.WriteBase64StringValue(bytes); break;
            case JsonNode node: node.WriteTo(w); break;
            default: w.WriteStringValue(value.ToString()); break;
        }
    }

    /// <summary>Parses a JSON array of objects (or one object) and infers the schema.</summary>
    public static TabularData Parse(string json)
    {
        JsonDocument doc;
        try
        {
            doc = JsonDocument.Parse(json);
        }
        catch (JsonException e)
        {
            throw new JazminValidationException("The JSON to import is not valid", e);
        }
        using (doc)
        {
            var items = doc.RootElement.ValueKind == JsonValueKind.Array
                ? doc.RootElement.EnumerateArray().ToList()
                : new List<JsonElement> { doc.RootElement };
            var columns = InferColumns(items);
            return new TabularData(columns, items.Select(item => ToValues(columns, item)).ToList());
        }
    }

    /// <summary>
    /// Streams the objects of a JSON array file or a JSON Lines file (one object per line)
    /// without loading the whole file. Each element is independent and can be released after use.
    /// A file whose bytes are not UTF-8 text is refused (spec 10.1).
    /// </summary>
    public static IEnumerable<JsonElement> ReadObjects(string path)
    {
        if (StartsWithArray(path))
        {
            using var stream = new Utf8FileBytes(path, "JSON");
            // A manual enumerator, so a System.Text.Json failure (malformed JSON, too deeply nested, trailing data)
            // is wrapped in a JazminException - the error type the Rust core and the JavaScript library give - rather
            // than leaking out. A non-JSON fault (invalid UTF-8, raised by Utf8FileBytes) already is a JazminException.
            using var elements = JsonSerializer.DeserializeAsyncEnumerable<JsonElement>(stream).ToBlockingEnumerable().GetEnumerator();
            while (true)
            {
                JsonElement element;
                try
                {
                    if (!elements.MoveNext()) break;
                    element = elements.Current;
                }
                catch (JsonException e)
                {
                    throw new JazminValidationException("The JSON to import is not valid", e);
                }
                yield return element;
            }
            yield break;
        }
        using var reader = new Utf8FileText(path, "JSON");
        while (reader.ReadLine() is { } line)
        {
            if (string.IsNullOrWhiteSpace(line)) continue;
            JsonElement root;
            try
            {
                using var doc = JsonDocument.Parse(line);
                root = doc.RootElement.Clone();
            }
            catch (JsonException e)
            {
                throw new JazminValidationException("The JSON to import is not valid", e);
            }
            yield return root;
        }
    }

    private static bool StartsWithArray(string path)
    {
        using var reader = new Utf8FileText(path, "JSON");
        int ch;
        while ((ch = reader.Read()) >= 0)
            if (!char.IsWhiteSpace((char)ch)) return ch == '[';
        return false;
    }

    /// <summary>Infers columns from JSON objects in one pass (works on a stream of elements).</summary>
    internal static List<JazminColumn> InferColumns(IEnumerable<JsonElement> items)
    {
        var names = new List<string>();
        var types = new Dictionary<string, JazminType?>();
        var present = new Dictionary<string, long>();
        var nullable = new HashSet<string>();
        long count = 0;
        foreach (var item in items)
        {
            if (item.ValueKind != JsonValueKind.Object) throw new JazminValidationException($"JSON item {count} is not an object");
            foreach (var p in item.EnumerateObject())
            {
                if (!types.ContainsKey(p.Name))
                {
                    names.Add(p.Name);
                    types[p.Name] = null;
                    present[p.Name] = 0;
                    if (count > 0) nullable.Add(p.Name);
                }
                if (p.Value.ValueKind == JsonValueKind.Null)
                {
                    nullable.Add(p.Name);
                    continue;
                }
                present[p.Name]++;
                types[p.Name] = Merge(types[p.Name], TypeOf(p.Value));
            }
            count++;
        }
        return names.Select(name => new JazminColumn(name, types[name] ?? JazminType.String)
        {
            Nullable = nullable.Contains(name) || present[name] < count,
        }).ToList();
    }

    /// <summary>Converts one JSON object to values in column order.</summary>
    internal static object?[] ToValues(IReadOnlyList<JazminColumn> columns, JsonElement item)
    {
        if (item.ValueKind != JsonValueKind.Object) throw new JazminValidationException("JSON item is not an object");
        var values = new object?[columns.Count];
        for (var i = 0; i < columns.Count; i++)
            values[i] = item.TryGetProperty(columns[i].Name, out var v) && v.ValueKind != JsonValueKind.Null ? Convert(columns[i].Type, v) : null;
        return values;
    }

    private static JazminType TypeOf(JsonElement v) => v.ValueKind switch
    {
        JsonValueKind.True or JsonValueKind.False => JazminType.Bool,
        JsonValueKind.Number => v.TryGetInt64(out _) ? JazminType.Int : JazminType.Float,
        JsonValueKind.String => JazminType.String,
        _ => JazminType.Json,
    };

    internal static JazminType Merge(JazminType? a, JazminType b) => (a, b) switch
    {
        (null, _) => b,
        _ when a == b => b,
        (JazminType.Int, JazminType.Float) or (JazminType.Float, JazminType.Int) => JazminType.Float,
        _ => JazminType.Json, // mixed types are preserved exactly as JSON
    };

    // Arms are cast to object: otherwise C# picks JsonNode as the common type via its implicit conversions.
    private static object? Convert(JazminType type, JsonElement v) => type switch
    {
        JazminType.Bool => (object)v.GetBoolean(),
        JazminType.Int => (object)v.GetInt64(),
        JazminType.Float => (object)v.GetDouble(),
        JazminType.String => (object?)v.GetString(),
        _ => (object?)JsonNode.Parse(v.GetRawText()),
    };
}

/// <summary>RFC 4180 CSV. An unquoted empty field is null; a quoted empty field ("") is an empty string.</summary>
public static class CsvFormat
{
    /// <summary>
    /// The delimiter of CSV (spec 10.2): one character, and not a quote or a line end, which mean something else in
    /// CSV. Text written with another does not read back as the rows it was written from, so it is refused before
    /// anything is read or written. A <c>char</c> holds one UTF-16 unit: half of a character above U+FFFF is no
    /// character, and such a character cannot be given.
    /// </summary>
    internal static char Delimiter(char delimiter)
    {
        if (char.IsSurrogate(delimiter)) throw new JazminValidationException("The CSV delimiter is one character");
        if (delimiter is '"' or '\r' or '\n') throw new JazminValidationException("The CSV delimiter can't be a quote or a line end");
        return delimiter;
    }

    /// <summary>
    /// Writes the rows as CSV. <paramref name="delimiter"/> is one character that is not a quote or a line end; any
    /// other is a <see cref="JazminValidationException"/>, and nothing is written.
    /// </summary>
    public static void Write(TextWriter output, IReadOnlyList<JazminColumn> columns, IEnumerable<IReadOnlyDictionary<string, object?>> rows, char delimiter = ',') =>
        Write(output, columns, rows, delimiter, "\r\n");

    /// <summary>Writes the rows as CSV with the line end given: <c>"\r\n"</c>, <c>"\n"</c> or <c>"\r"</c>.</summary>
    public static void Write(TextWriter output, IReadOnlyList<JazminColumn> columns, IEnumerable<IReadOnlyDictionary<string, object?>> rows, char delimiter, string newline)
    {
        Delimiter(delimiter);
        if (newline is not ("\r\n" or "\n" or "\r")) throw new JazminValidationException("The line end of CSV is \"\\r\\n\", \"\\n\" or \"\\r\"");
        output.Write(string.Join(delimiter, columns.Select(c => Quote(c.Name, delimiter))));
        output.Write(newline);
        foreach (var row in rows)
        {
            for (var i = 0; i < columns.Count; i++)
            {
                if (i > 0) output.Write(delimiter);
                row.TryGetValue(columns[i].Name, out var value);
                if (value is not null) output.Write(Quote(TextValues.ToText(columns[i].Type, Nested.ForOutput(columns[i], value)!), delimiter));
            }
            output.Write(newline);
        }
    }

    private static string Quote(string text, char delimiter) =>
        text.Length == 0 || text.IndexOfAny(new[] { '"', '\r', '\n', delimiter }) >= 0 || text.Trim() != text
            ? $"\"{text.Replace("\"", "\"\"")}\""
            : text;

    /// <summary>
    /// The columns and rows of CSV text. <paramref name="delimiter"/> is one character that is not a quote or a line
    /// end; any other is a <see cref="JazminValidationException"/>.
    /// </summary>
    public static TabularData Parse(string text, char delimiter = ',', bool inferTypes = true)
    {
        var records = ReadRecords(new StringReader(text.TrimStart('\uFEFF')), delimiter).ToList();
        if (records.Count == 0) throw new JazminValidationException("CSV has no header row");
        var names = HeaderNames(records[0]);
        var data = records.Skip(1).ToList();
        for (var n = 0; n < data.Count; n++) CheckFields(data[n], names, n);
        return TextValues.FromText(names, data, inferTypes, xml: false);
    }

    /// <summary>Column names from a CSV header record (an empty name becomes column1, column2, ...).</summary>
    internal static List<string> HeaderNames(string?[] header) => header.Select((h, i) => h ?? $"column{i + 1}").ToList();

    /// <summary>Throws when a data record (<paramref name="n"/>, from 0) has more fields than the header.</summary>
    internal static void CheckFields(string?[] record, IReadOnlyList<string> names, long n)
    {
        if (record.Length > names.Count) throw new JazminValidationException($"CSV line {n + 2} has more fields than the header");
    }

    /// <summary>
    /// The records of CSV text (RFC 4180), read from <paramref name="reader"/> a buffer at a time: a file of any size
    /// is never loaded. Fields are strings, or null for an unquoted empty field. A <paramref name="delimiter"/> that
    /// is a quote, a line end or half of a character is a <see cref="JazminValidationException"/> when the records are
    /// asked for, before anything is read.
    /// </summary>
    public static IEnumerable<string?[]> ReadRecords(TextReader reader, char delimiter = ',')
    {
        Delimiter(delimiter);
        return Records(reader, delimiter);
    }

    private static IEnumerable<string?[]> Records(TextReader reader, char delimiter)
    {
        var buffer = new char[1 << 16];
        int length = 0, at = 0;
        var record = new List<string?>();
        var field = new StringBuilder();
        bool quoted = false, inQuotes = false;
        while (true)
        {
            if (at == length)
            {
                length = reader.Read(buffer, 0, buffer.Length);
                at = 0;
                if (length == 0) break;
            }
            var ch = buffer[at++];
            if (inQuotes)
            {
                if (ch != '"') field.Append(ch);
                else if (Peek() == '"')
                {
                    field.Append('"');
                    at++;
                }
                else inQuotes = false;
                continue;
            }
            if (ch == '"' && field.Length == 0 && !quoted)
            {
                inQuotes = true;
                quoted = true;
            }
            else if (ch == delimiter) EndField();
            else if (ch is '\r' or '\n')
            {
                EndField();
                yield return record.ToArray();
                record.Clear();
                if (ch == '\r' && Peek() == '\n') at++;
            }
            else field.Append(ch);
        }
        if (inQuotes) throw new JazminValidationException("CSV ends inside a quoted field");
        if (field.Length > 0 || quoted || record.Count > 0)
        {
            EndField();
            yield return record.ToArray();
        }

        // The next character without taking it (reading the next buffer if needed), or -1 at the end.
        int Peek()
        {
            if (at == length)
            {
                length = reader.Read(buffer, 0, buffer.Length);
                at = 0;
                if (length == 0) return -1;
            }
            return buffer[at];
        }

        void EndField()
        {
            record.Add(quoted || field.Length > 0 ? field.ToString() : null);
            field.Clear();
            quoted = false;
        }
    }
}

/// <summary>
/// Collects XML text that declares UTF-8, the encoding it is saved and sent in (as the JavaScript library declares).
/// An XmlWriter declares its TextWriter's encoding, and a plain StringWriter's is UTF-16: saved as UTF-8, that text is
/// refused by readers that trust the declaration.
/// </summary>
internal sealed class Utf8StringWriter() : StringWriter(CultureInfo.InvariantCulture)
{
    private static readonly Encoding Utf8 = new UTF8Encoding(false);

    public override Encoding Encoding => Utf8;
}

/// <summary>
/// The text of a file that is read (CSV, XML, JSON Lines; spec 10.1, 10.2, 10.3): UTF-8, and a file with a byte that is
/// none of UTF-8 is refused. Decoded the usual way, each such byte becomes U+FFFD, and a file saved in another
/// encoding is imported as other text than it holds, with no error.
/// </summary>
internal sealed class Utf8FileText(string path, string format) : TextReader
{
    // The UTF-8 byte order mark is this encoding's preamble, which the reader passes over. No other encoding is looked
    // for: a file that begins with the byte order mark of UTF-16 or UTF-32 is not UTF-8, and is refused as any other.
    private static readonly UTF8Encoding Strict = new(encoderShouldEmitUTF8Identifier: true, throwOnInvalidBytes: true);

    private readonly StreamReader _reader = new(path, Strict, detectEncodingFromByteOrderMarks: false, 1 << 16);

    public override int Read(char[] buffer, int index, int count)
    {
        try
        {
            return _reader.Read(buffer, index, count);
        }
        catch (DecoderFallbackException)
        {
            throw NotUtf8();
        }
    }

    public override int Read(Span<char> buffer)
    {
        try
        {
            return _reader.Read(buffer);
        }
        catch (DecoderFallbackException)
        {
            throw NotUtf8();
        }
    }

    public override int Read()
    {
        try
        {
            return _reader.Read();
        }
        catch (DecoderFallbackException)
        {
            throw NotUtf8();
        }
    }

    public override int Peek()
    {
        try
        {
            return _reader.Peek();
        }
        catch (DecoderFallbackException)
        {
            throw NotUtf8();
        }
    }

    public override string? ReadLine()
    {
        try
        {
            return _reader.ReadLine();
        }
        catch (DecoderFallbackException)
        {
            throw NotUtf8();
        }
    }

    private JazminValidationException NotUtf8() => new($"{format} is not UTF-8 text");

    protected override void Dispose(bool disposing)
    {
        if (disposing) _reader.Dispose();
        base.Dispose(disposing);
    }
}

/// <summary>
/// The bytes of a file that a reader of bytes reads as UTF-8 text (a JSON array; spec 10.1): they are given as they
/// stand, and a file with a byte that is none of UTF-8 is refused. The platform's JSON reader looks at the bytes of a
/// string only when the string is asked for, and then says an error of its own; bytes outside a string it names as a
/// fault of the JSON. Here every byte is looked at before it is given, so such a file is refused in the library's
/// words, wherever the bytes stand and however the file is asked for. A character that the end of a block cuts is not
/// given until its other bytes have come: so what is given is only ever bytes that were looked at, and a file that
/// ends inside a character is refused for that. (<c>blockSize</c>: the bytes read from the file at a time, 4 or more.)
/// </summary>
internal sealed class Utf8FileBytes(string path, string format, int blockSize = 1 << 16) : Stream
{
    // The blocks are held here, so the file keeps none of its own.
    private readonly FileStream _file = new(path, FileMode.Open, FileAccess.Read, FileShare.Read, bufferSize: 0, FileOptions.SequentialScan);
    private readonly byte[] _block = new byte[Math.Max(blockSize, 4)]; // a character that is cut, and a byte more
    private int _from; // _block[_from.._to]: bytes that were looked at and are not given yet
    private int _to;
    private int _cut; // _block[_to..(_to + _cut)]: the first bytes of a character that the end of the block cut
    private bool _ended;

    public override bool CanRead => true;
    public override bool CanSeek => false;
    public override bool CanWrite => false;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }

    public override int Read(byte[] buffer, int offset, int count) => Read(buffer.AsSpan(offset, count));

    public override int Read(Span<byte> buffer)
    {
        if (buffer.Length == 0) return 0;
        while (_from == _to && !_ended) Fill();
        var count = Math.Min(buffer.Length, _to - _from);
        _block.AsSpan(_from, count).CopyTo(buffer);
        _from += count;
        return count;
    }

    // The file is read as it is asked for: its reader waits for each read anyway.
    public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        return new ValueTask<int>(Read(buffer.Span));
    }

    public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken) =>
        ReadAsync(buffer.AsMemory(offset, count), cancellationToken).AsTask();

    /// <summary>The next block of the file, after the bytes of a character that the end of the last one cut.</summary>
    private void Fill()
    {
        _block.AsSpan(_to, _cut).CopyTo(_block);
        var read = _file.Read(_block, _cut, _block.Length - _cut);
        if (read == 0)
        {
            if (_cut > 0) throw NotUtf8(); // the file ends inside a character
            (_from, _to, _ended) = (0, 0, true);
            return;
        }
        var bytes = _block.AsSpan(0, _cut + read);
        // The first byte of a character says how many bytes it has. When it is one of the last three and they are too
        // few, the character is cut: it is held, and looked at when the rest has come.
        var cut = 0;
        for (var i = bytes.Length - 1; i >= 0 && i >= bytes.Length - 3; i--)
        {
            if (bytes[i] < 0x80) break;
            if (bytes[i] < 0xC0) continue; // a byte inside a character
            if (Rune.DecodeFromUtf8(bytes[i..], out _, out _) == OperationStatus.NeedMoreData) cut = bytes.Length - i;
            break;
        }
        if (!Utf8.IsValid(bytes[..^cut])) throw NotUtf8();
        (_from, _to, _cut) = (0, bytes.Length - cut, cut);
    }

    private JazminValidationException NotUtf8() => new($"{format} is not UTF-8 text");

    public override void Flush() { }
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();

    protected override void Dispose(bool disposing)
    {
        if (disposing) _file.Dispose();
        base.Dispose(disposing);
    }
}

/// <summary>
/// Canonical tabular XML: &lt;jazmin&gt;&lt;row&gt;&lt;name&gt;Ann&lt;/name&gt;&lt;/row&gt;&lt;/jazmin&gt;.
/// Nulls are omitted; names that are not valid XML names use &lt;field name="..."&gt;.
/// </summary>
public static class XmlFormat
{
    // \z and not $: in a .NET pattern $ also matches before a line feed that ends the text, and "a\n" is no name.
    private static readonly Regex XmlName = new(@"^[A-Za-z_][A-Za-z0-9_.-]*\z", RegexOptions.Compiled);

    /// <summary>Whether a column of this name is written as an element of its name; otherwise as a <c>field</c> with it.</summary>
    internal static bool IsElementName(string name) => XmlName.IsMatch(name) && !name.StartsWith("xml", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// Text as XML 1.0 can hold it (spec 10.3). A character it cannot hold (a control character other than tab,
    /// line feed and carriage return, U+FFFE, U+FFFF, half a surrogate pair) is in the caller's data, so it is
    /// reported as such, before the XML writer refuses it with an error of its own.
    /// </summary>
    internal static string Checked(string text)
    {
        var at = text.AsSpan().IndexOfAnyExceptInRange('\u0020', '\uD7FF');
        if (at < 0) return text; // most text
        for (var i = at; i < text.Length; i++)
        {
            var c = text[i];
            if (c is (>= '\u0020' and <= '\uD7FF') or '\t' or '\n' or '\r' or (>= '\uE000' and <= '\uFFFD')) continue;
            if (char.IsHighSurrogate(c) && i + 1 < text.Length && char.IsLowSurrogate(text[i + 1]))
            {
                i++; // a whole pair is a character
                continue;
            }
            throw new JazminValidationException("Value contains characters that XML 1.0 cannot represent");
        }
        return text;
    }

    /// <summary>
    /// How XML is written (spec 10.3). A carriage return in a value is written as a character reference
    /// (<c>&amp;#xD;</c>): XML reads one that stands in the text as a line feed, so it would not come back, and the
    /// writer's own setting made every line end of a value the computer's. A line feed is written as it is.
    /// </summary>
    internal static XmlWriterSettings WriterSettings => new()
    {
        Indent = true, IndentChars = "  ", Encoding = new UTF8Encoding(false), NewLineHandling = NewLineHandling.Entitize,
    };

    public static void Write(TextWriter output, IReadOnlyList<JazminColumn> columns, IEnumerable<IReadOnlyDictionary<string, object?>> rows)
    {
        using var w = XmlWriter.Create(output, WriterSettings);
        // How each column is written is worked out once, and not for every value: 1 an element of its name, 2 a field
        // with its name, and 0 a field whose name was not looked at yet (it is when the column's first value is written).
        var how = new byte[columns.Count];
        for (var i = 0; i < how.Length; i++) how[i] = IsElementName(columns[i].Name) ? (byte)1 : (byte)0;
        w.WriteStartDocument();
        w.WriteStartElement("jazmin");
        foreach (var row in rows)
        {
            w.WriteStartElement("row");
            for (var i = 0; i < how.Length; i++)
            {
                var c = columns[i];
                if (!row.TryGetValue(c.Name, out var value) || value is null) continue;
                if (how[i] == 1)
                {
                    w.WriteStartElement(c.Name);
                }
                else
                {
                    if (how[i] == 0)
                    {
                        Checked(c.Name);
                        how[i] = 2;
                    }
                    w.WriteStartElement("field");
                    w.WriteAttributeString("name", c.Name);
                }
                w.WriteString(Checked(TextValues.ToText(c.Type, Nested.ForOutput(c, value)!)));
                w.WriteEndElement();
            }
            w.WriteEndElement();
        }
        w.WriteEndElement();
        w.WriteEndDocument();
    }

    public static TabularData Parse(string xml, bool inferTypes = true)
    {
        var names = new List<string>();
        var text = new StringReader(xml);
        if (xml.StartsWith('\uFEFF')) text.Read(); // a byte order mark, which a file's reader passes over too
        using var reader = XmlReader.Create(text, ReaderSettings);
        var records = ReadRows(reader, names).ToList();
        var rows = records.Select(r => Record(r, names.Count)).ToList();
        return TextValues.FromText(names, rows, inferTypes, xml: true);
    }

    internal static readonly XmlReaderSettings ReaderSettings = new() { IgnoreComments = true, DtdProcessing = DtdProcessing.Prohibit };

    /// <summary>A row (column position to text) as a positional record over the first <paramref name="width"/> columns.</summary>
    internal static string?[] Record(Dictionary<int, string> row, int width)
    {
        var record = new string?[width];
        foreach (var (i, text) in row) record[i] = text;
        return record;
    }

    /// <summary>
    /// The rows of canonical tabular XML, read from <paramref name="reader"/> as it goes (a file of any size is never
    /// loaded): each a map from column position to its text. <paramref name="names"/> fills with the columns in order
    /// of appearance. The document is read to its end. XML that is not well-formed, text outside a value, an element
    /// inside one and a row with two elements for one column are each a <see cref="JazminValidationException"/> (spec
    /// 10.3).
    /// </summary>
    public static IEnumerable<Dictionary<int, string>> ReadRows(XmlReader reader, List<string> names)
    {
        using var rows = Rows(reader, names).GetEnumerator();
        while (true)
        {
            bool more;
            try
            {
                more = rows.MoveNext();
            }
            catch (XmlException e)
            {
                throw new JazminValidationException($"XML is not well-formed: {e.Message}", e);
            }
            if (!more) yield break;
            yield return rows.Current;
        }
    }

    private static IEnumerable<Dictionary<int, string>> Rows(XmlReader reader, List<string> names)
    {
        var index = new Dictionary<string, int>(StringComparer.Ordinal);
        var elementSeen = new List<bool>(); // for each column, whether an element of its name was read: its name is checked once
        string? rowName = null; // the name of the last row, which most rows have: it is checked once too
        long row = 0;
        if (reader.ReadState == ReadState.Initial && reader.Read() && reader.NodeType == XmlNodeType.XmlDeclaration) CheckDeclaration(reader);
        if (ToContent(reader) == XmlNodeType.Element)
        {
            CheckElementName(reader, ref rowName); // the root
            if (reader.HasAttributes) Attributes(reader);
        }
        if (reader.IsEmptyElement)
        {
            reader.Read();
        }
        else
        {
            reader.ReadStartElement(); // the root
            while (AtElement(reader))
            {
                row++;
                var record = new Dictionary<int, string>();
                CheckElementName(reader, ref rowName);
                if (reader.HasAttributes) Attributes(reader);
                if (reader.IsEmptyElement)
                {
                    reader.Read();
                }
                else
                {
                    reader.ReadStartElement(); // the row
                    while (AtElement(reader))
                    {
                        // The column is the element's own name, or for a field the value of its name attribute.
                        var name = reader.LocalName;
                        if (reader.Prefix.Length != 0) throw NameNotRead(reader.Name);
                        var ofElement = true;
                        if (reader.HasAttributes && Attributes(reader) is { } attr && name == "field")
                        {
                            name = attr;
                            ofElement = false;
                        }
                        if (!index.TryGetValue(name, out var i))
                        {
                            index[name] = i = names.Count;
                            names.Add(name);
                            elementSeen.Add(false);
                        }
                        if (ofElement && !elementSeen[i])
                        {
                            if (!XmlName.IsMatch(name)) throw NameNotRead(name);
                            elementSeen[i] = true;
                        }
                        var value = Value(reader);
                        // A column has one value in a row: of two elements, neither is the one to drop without a word.
                        if (!record.TryAdd(i, value)) throw new JazminValidationException($"XML row {row} has more than one element for column '{name}'");
                    }
                    reader.ReadEndElement();
                }
                yield return record;
            }
            reader.ReadEndElement();
        }
        // What follows the root, from the node the reader is at now: the parser refuses all but comments, processing
        // instructions and white space.
        do
        {
            if (reader.NodeType == XmlNodeType.ProcessingInstruction) CheckInstruction(reader);
        }
        while (reader.Read());
    }

    private static JazminValidationException NameNotRead(string name) => new(
        $"XML name '{name}' is not read: a name has the letters A-Z and a-z, digits, '_', '.' and '-', and no prefix (a column of another name is <field name=\"...\">)");

    /// <summary>
    /// The element the reader is at has a name that is read (spec 10.3): the letters A to Z and a to z, the digits,
    /// <c>_ . -</c>, and no namespace prefix. A name with a letter outside ASCII is not read, and neither is one with a
    /// prefix: what such a name says is not known here, so its document is refused. <paramref name="last"/> is the
    /// name that was checked last (the reader gives one name as one string, so most names need no second look).
    /// </summary>
    private static void CheckElementName(XmlReader reader, ref string? last)
    {
        if (reader.Prefix.Length != 0) throw NameNotRead(reader.Name);
        var name = reader.LocalName;
        if (ReferenceEquals(name, last)) return;
        if (!XmlName.IsMatch(name)) throw NameNotRead(name);
        last = name;
    }

    /// <summary>
    /// Looks at each attribute of the element the reader is at, and leaves the reader at the element: an attribute's
    /// name is one that is read, or it is a namespace declaration (<c>xmlns:p</c>) or an attribute of XML's own
    /// (<c>xml:lang</c>, <c>xml:space</c>), which are passed over. Gives the value of the attribute <c>name</c>, or
    /// null when the element has none.
    /// </summary>
    private static string? Attributes(XmlReader reader)
    {
        string? named = null;
        while (reader.MoveToNextAttribute())
        {
            var prefix = reader.Prefix;
            var name = reader.LocalName;
            if (prefix.Length == 0)
            {
                if (name == "name") named = reader.Value;
                else if (!XmlName.IsMatch(name)) throw NameNotRead(name);
            }
            else if ((prefix != "xmlns" && prefix != "xml") || !XmlName.IsMatch(name)) throw NameNotRead(reader.Name);
        }
        reader.MoveToElement();
        return named;
    }

    /// <summary>The processing instruction the reader is at has a name that is read.</summary>
    private static void CheckInstruction(XmlReader reader)
    {
        if (!XmlName.IsMatch(reader.Name)) throw NameNotRead(reader.Name);
    }

    /// <summary>
    /// As <see cref="XmlReader.MoveToContent"/>, which passes over white space, comments and processing instructions,
    /// but a processing instruction is looked at: its name is one that is read.
    /// </summary>
    private static XmlNodeType ToContent(XmlReader reader)
    {
        do
        {
            switch (reader.NodeType)
            {
                case XmlNodeType.Element or XmlNodeType.EndElement or XmlNodeType.CDATA or XmlNodeType.Text or XmlNodeType.EntityReference or XmlNodeType.EndEntity:
                    return reader.NodeType;
                case XmlNodeType.Attribute:
                    reader.MoveToElement();
                    return reader.NodeType;
                case XmlNodeType.ProcessingInstruction:
                    CheckInstruction(reader);
                    break;
            }
        }
        while (reader.Read());
        return reader.NodeType;
    }

    private static readonly Regex EncodingName = new(@"^[A-Za-z][A-Za-z0-9._-]*\z", RegexOptions.Compiled);

    /// <summary>
    /// The XML declaration says version 1.0, and names an encoding by the rule XML has for the name (XML 1.0, 2.8 and
    /// 4.3.3). The parser takes more (<c>version="1.00"</c>, <c>encoding=""</c>), which is not XML.
    /// </summary>
    private static void CheckDeclaration(XmlReader reader)
    {
        if (reader.GetAttribute("version") != "1.0" || (reader.GetAttribute("encoding") is { } encoding && !EncodingName.IsMatch(encoding)))
            throw new JazminValidationException("XML is not well-formed: its declaration is not of version 1.0, or the encoding it names is not a name");
    }

    /// <summary>
    /// Whether the next thing at this level is an element: false at the end tag. Text there, which is not white space,
    /// is refused: reading on would leave out it and every row after it.
    /// </summary>
    private static bool AtElement(XmlReader reader) => ToContent(reader) switch
    {
        XmlNodeType.Element => true,
        XmlNodeType.EndElement => false,
        _ => throw new JazminValidationException("Unexpected text in XML"),
    };

    /// <summary>The text of the element the reader is at, which it then is past: its text and CDATA, with comments passed over.</summary>
    private static string Value(XmlReader reader)
    {
        if (reader.IsEmptyElement)
        {
            reader.Read();
            return "";
        }
        string? text = null;
        StringBuilder? joined = null;
        while (reader.Read())
        {
            switch (reader.NodeType)
            {
                case XmlNodeType.Text or XmlNodeType.CDATA or XmlNodeType.Whitespace or XmlNodeType.SignificantWhitespace:
                    if (text is null) text = reader.Value;
                    else (joined ??= new StringBuilder(text)).Append(reader.Value);
                    break;
                case XmlNodeType.EndElement:
                    reader.Read();
                    return joined?.ToString() ?? text ?? "";
                case XmlNodeType.Element:
                    throw new JazminValidationException("XML is nested deeper than root > row > field");
                case XmlNodeType.ProcessingInstruction:
                    CheckInstruction(reader);
                    break;
            }
        }
        throw new JazminValidationException("XML is not well-formed: it ends inside an element"); // the parser says so before this
    }
}
