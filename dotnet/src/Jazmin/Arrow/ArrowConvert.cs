using System.Globalization;
using System.Text.Json.Nodes;
using Jazmin.Format;

namespace Jazmin;

/// <summary>
/// Turns a reader's row values into the core's typed Arrow form (see <see cref="ArrowIpcWriter"/>). A scalar value comes
/// as the reader gives it (a <c>DateTime</c>, a decimal string, a <c>JsonNode</c> for json); a list or object comes as a
/// <see cref="JsonNode"/> tree whose leaves follow the same convention, so the one converter handles both the top level
/// and every level under it.
/// </summary>
internal static class ArrowConvert
{
    /// <summary>A row's values (full column order) as the Arrow writer's typed form.</summary>
    public static object?[] ToArrowRow(IReadOnlyList<JazminColumn> columns, Func<JazminColumn, object?> valueOf)
    {
        var row = new object?[columns.Count];
        for (var i = 0; i < columns.Count; i++) row[i] = ToTyped(columns[i], valueOf(columns[i]));
        return row;
    }

    public static object? ToTyped(JazminColumn column, object? value)
    {
        if (value is null || value is JsonValue jv && jv.GetValueKind() == System.Text.Json.JsonValueKind.Null) return null;
        switch (column.Type)
        {
            case JazminType.Bool: return AsBool(value);
            case JazminType.Int: return AsLong(value);
            case JazminType.Float: return AsDouble(value);
            case JazminType.Decimal: return value is string ds ? ds : ((JsonNode)value).ToJsonString();
            case JazminType.String: return AsString(value);
            case JazminType.DateTime: return Values.ToEpochMs(value is JsonNode dn ? AsString(dn) : value)
                ?? throw new JazminValidationException($"Column '{column.Name}' has a datetime that is not a valid value");
            case JazminType.Binary: return value is byte[] b ? b : Convert.FromBase64String(AsString(value));
            case JazminType.Json: return value as JsonNode ?? throw new JazminValidationException($"Column '{column.Name}' holds a value that is not JSON");
            case JazminType.List:
            {
                if (value is not JsonArray array) throw new JazminValidationException($"Column '{column.Name}' holds a value that is not a list");
                var item = column.Item ?? throw new JazminValidationException($"List column '{column.Name}' has no item type");
                var items = new List<object?>(array.Count);
                foreach (var element in array) items.Add(ToTyped(item, element));
                return items;
            }
            case JazminType.Object:
            {
                if (value is not JsonObject obj) throw new JazminValidationException($"Column '{column.Name}' holds a value that is not an object");
                var fields = column.Fields ?? throw new JazminValidationException($"Object column '{column.Name}' has no fields");
                var values = new object?[fields.Count];
                for (var i = 0; i < fields.Count; i++)
                    values[i] = ToTyped(fields[i], obj.TryGetPropertyValue(fields[i].Name, out var child) ? child : null);
                return values;
            }
            default: throw new JazminValidationException($"Column '{column.Name}' has a type Arrow cannot hold");
        }
    }

    private static bool AsBool(object? v) => v is bool b ? b : ((JsonNode)v!).GetValue<bool>();

    private static long AsLong(object? v) => v switch
    {
        long l => l,
        int i => i,
        _ => ((JsonNode)v!).GetValue<long>(),
    };

    private static double AsDouble(object? v) => v switch
    {
        double d => d,
        float f => f,
        long l => l,
        int i => i,
        JsonNode n => AsDoubleJson(n),
        _ => Convert.ToDouble(v, CultureInfo.InvariantCulture),
    };

    private static double AsDoubleJson(JsonNode n)
    {
        try
        {
            return n.GetValue<double>();
        }
        catch (Exception e) when (e is InvalidOperationException or FormatException)
        {
            var text = n.GetValue<string>();
            return text switch
            {
                "Infinity" => double.PositiveInfinity,
                "-Infinity" => double.NegativeInfinity,
                "NaN" => double.NaN,
                _ => double.Parse(text, CultureInfo.InvariantCulture),
            };
        }
    }

    private static string AsString(object? v) => v is string s ? s : ((JsonNode)v!).GetValue<string>();
}
