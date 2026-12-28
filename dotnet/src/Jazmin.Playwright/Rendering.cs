// The browser-free core of rendering a JAZMIN document, ported from js/src/server.js and files.js so .NET renders a
// template the way JavaScript and the viewer do. These helpers answer the page's window.jazmin from the file and
// settle its page settings; JazminDocument drives a real browser over them. Rows are materialised as they are read
// (a JazminRow is a view over a reused chunk buffer, so it must not be held), exactly as the JavaScript template does.
using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Jazmin.Query;

namespace Jazmin.Playwright;

/// <summary>One table a document reads.</summary>
internal sealed record TableEntry(string Name, JazminReader Reader, JsonNode? Scope, long? RowCount, string? Refused);

internal static partial class Rendering
{
    // The origin a document has when rendered here: requests to it are answered from the file (.invalid never resolves).
    internal const string Origin = "https://jazmin.invalid";
    // jazmin.rows() holds up to this many rows (as in the viewer); a larger table reads a page at a time with query().
    internal const long TemplateRows = 20000;
    // A sorted query keeps offset + limit rows in memory.
    internal const long SortKeep = 100000;
    // JavaScript's Number.MAX_SAFE_INTEGER: an int past this loses precision as a JSON number, so it crosses as a string.
    private const long MaxSafeInt = (1L << 53) - 1;

    private static readonly HashSet<string> Ordered = ["bool", "int", "float", "decimal", "string", "datetime"];
    private static readonly string[] PdfFormats =
        ["A0", "A1", "A2", "A3", "A4", "A5", "A6", "Letter", "Legal", "Tabloid", "Ledger"];

    [GeneratedRegex(@"^(?:0|\d+(?:\.\d+)?(?:px|in|cm|mm))$")]
    private static partial Regex CssLength();

    // The types that run as a document (get a Content-Security-Policy), as in server.js ACTIVE.
    [GeneratedRegex(@"^(text/html|application/xhtml\+xml|image/svg\+xml|text/xml|application/xml)\b")]
    private static partial Regex ActiveType();

    private static readonly Dictionary<string, string> NoHeaders = [];

    /// <summary>What a request for one of the package's files is answered with (status, headers, body): the file's
    /// bytes with its content type and ETag, a document's Content-Security-Policy on the active types, 403 for a
    /// locked file, 404 for one that is not there. The browser gives the page its own origin, so no sandbox is set
    /// (createFileHandler in js/src/server.js, as renderDocument uses it).</summary>
    internal readonly record struct FileAnswer(int Status, IReadOnlyDictionary<string, string> Headers, byte[] Body);

    internal static FileAnswer Serve(JazminReader reader, string path, bool head)
    {
        JazminEmbeddedFile? file = null;
        foreach (var f in reader.Files) if (f.Path == path) { file = f; break; }
        if (file is null) return new FileAnswer(404, NoHeaders, []);
        if (file.Lock is { Unlocked: false }) return new FileAnswer(403, NoHeaders, []);
        var headers = new Dictionary<string, string> { ["content-type"] = file.Type, ["etag"] = $"\"{file.Sha256}\"" };
        if (ActiveType().IsMatch(file.Type)) headers["content-security-policy"] = DocumentPolicy.For(reader.Package, Origin);
        return head ? new FileAnswer(200, headers, []) : new FileAnswer(200, headers, reader.ReadFile(path));
    }

    internal static string TypeName(JazminType type) => type switch
    {
        JazminType.Bool => "bool",
        JazminType.Int => "int",
        JazminType.Float => "float",
        JazminType.Decimal => "decimal",
        JazminType.String => "string",
        JazminType.DateTime => "datetime",
        JazminType.Binary => "binary",
        JazminType.Json => "json",
        JazminType.List => "list",
        JazminType.Object => "object",
        _ => throw new JazminValidationException($"Unknown type {type}"),
    };

    internal static Dictionary<string, JazminType> ColumnTypes(JazminReader reader)
    {
        var types = new Dictionary<string, JazminType>(reader.Columns.Count);
        foreach (var c in reader.Columns) types[c.Name] = c.Type;
        return types;
    }

    /// <summary>A value crossing into the page by column type, as the JavaScript bridge sends it (server.js encodeValue):
    /// datetimes as ISO UTC text, ints past 2^53 and non-finite floats as text, decimals as their canonical text,
    /// binary as base64.</summary>
    internal static JsonNode? EncodeValue(JazminType type, object? v)
    {
        if (v is null) return null;
        switch (type)
        {
            case JazminType.DateTime:
                // JavaScript's Date.toISOString(): UTC, always three-digit milliseconds, a trailing Z.
                return JsonValue.Create(((DateTime)v).ToUniversalTime().ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture));
            case JazminType.Int:
                var n = (long)v;
                return n >= -MaxSafeInt && n <= MaxSafeInt ? JsonValue.Create(n) : JsonValue.Create(n.ToString(CultureInfo.InvariantCulture));
            case JazminType.Float:
                var d = (double)v;
                if (double.IsNaN(d)) return JsonValue.Create("NaN");
                if (double.IsPositiveInfinity(d)) return JsonValue.Create("Infinity");
                if (double.IsNegativeInfinity(d)) return JsonValue.Create("-Infinity");
                return JsonValue.Create(d);
            case JazminType.Decimal:
                return JsonValue.Create((string)v); // the reader gives a decimal as its canonical text
            case JazminType.Binary:
                return JsonValue.Create(Convert.ToBase64String((byte[])v));
            case JazminType.Bool:
                return JsonValue.Create((bool)v);
            case JazminType.String:
                return JsonValue.Create((string)v);
            default: // json, list, object: already JSON
                return v is JsonNode node ? node.DeepClone() : JsonValue.Create(v.ToString());
        }
    }

    /// <summary>A row encoded for the page, as a JSON object; `select` keeps only those columns (and their order).</summary>
    internal static JsonObject EncodeRow(JazminRow row, IReadOnlyDictionary<string, JazminType> types, IReadOnlyList<string>? select)
    {
        var obj = new JsonObject();
        if (select is not null)
            foreach (var name in select)
                obj[name] = EncodeValue(types[name], row.TryGetValue(name, out var v) ? v : null);
        else
            foreach (var kv in row)
                obj[kv.Key] = EncodeValue(types[kv.Key], kv.Value);
        return obj;
    }

    /// <summary>A filter, and the filter it is limited to (renderPdf's filter): both must match.</summary>
    internal static JsonNode? Within(JsonNode? scope, JsonNode? filter)
    {
        if (scope is not null)
            return filter is not null ? new JsonObject { ["and"] = new JsonArray(scope.DeepClone(), filter.DeepClone()) } : scope.DeepClone();
        return filter?.DeepClone();
    }

    private static JazminFilter? ToFilter(JsonNode? filter) => filter is null ? null : JazminFilter.Parse(filter.ToJsonString());

    private static int CompareDecimals(string a, string b)
    {
        static (bool Negative, string Whole, string Fraction) Parse(string text)
        {
            var negative = text.StartsWith('-');
            var body = negative || text.StartsWith('+') ? text[1..] : text;
            var dot = body.IndexOf('.');
            var whole = (dot < 0 ? body : body[..dot]).TrimStart('0');
            var fraction = (dot < 0 ? "" : body[(dot + 1)..]).TrimEnd('0');
            return (negative, whole, fraction);
        }
        var x = Parse(a);
        var y = Parse(b);
        static bool Zero((bool Negative, string Whole, string Fraction) v) => v.Whole.Length == 0 && v.Fraction.Length == 0;
        var xn = x.Negative && !Zero(x);
        var yn = y.Negative && !Zero(y);
        if (xn != yn) return xn ? -1 : 1;
        var c = x.Whole.Length - y.Whole.Length;
        if (c == 0) c = string.CompareOrdinal(x.Whole, y.Whole);
        if (c == 0)
        {
            var w = Math.Max(x.Fraction.Length, y.Fraction.Length);
            c = string.CompareOrdinal(x.Fraction.PadRight(w, '0'), y.Fraction.PadRight(w, '0'));
        }
        if (c == 0) return 0;
        return xn ? -Math.Sign(c) : Math.Sign(c);
    }

    /// <summary>Ascending order of a column's values, nulls first: decimals by value, dates by time, strings by UTF-16
    /// code unit (ordinal, as JavaScript's &lt; compares them), NaN last. Returns -1, 0 or 1.</summary>
    internal static int CompareValues(JazminType type, object? a, object? b)
    {
        var an = a is null;
        var bn = b is null;
        if (an || bn) return an && bn ? 0 : an ? -1 : 1;
        switch (type)
        {
            case JazminType.Decimal:
                return CompareDecimals((string)a!, (string)b!);
            case JazminType.DateTime:
                return ((DateTime)a!).CompareTo((DateTime)b!);
            case JazminType.Float:
                var da = (double)a!;
                var db = (double)b!;
                if (double.IsNaN(da) || double.IsNaN(db)) return double.IsNaN(da) == double.IsNaN(db) ? 0 : double.IsNaN(da) ? 1 : -1;
                return da < db ? -1 : da > db ? 1 : 0;
            case JazminType.String:
                return Math.Sign(string.CompareOrdinal((string)a!, (string)b!));
            case JazminType.Int:
                return ((long)a!).CompareTo((long)b!);
            case JazminType.Bool:
                return ((bool)a!).CompareTo((bool)b!);
            default:
                return 0;
        }
    }

    /// <summary>jazmin.query(filter, {select, orderBy ('col'/'-col'), reverse, offset, limit}): a page, sorted keeping
    /// offset + limit rows; reverse without orderBy reads the file last first (server.js templateQuery). Rows are
    /// encoded as they are read.</summary>
    internal static JsonArray TemplateQuery(JazminReader reader, JsonNode? filter, IReadOnlyDictionary<string, JazminType> types,
        IReadOnlyList<string>? select, string? orderBy, bool reverse, long offset, long limit)
    {
        if (orderBy is not null && reverse)
            throw new JazminValidationException("orderBy and reverse go separately: reverse reads the file last first");
        var jf = ToFilter(filter);
        var result = new JsonArray();
        if (orderBy is null)
        {
            foreach (var row in reader.Find(jf, new JazminQueryOptions { Select = select, Offset = offset, Limit = limit, Reverse = reverse }))
                result.Add(EncodeRow(row, types, select));
            return result;
        }
        var descending = orderBy.StartsWith('-');
        var name = descending ? orderBy[1..] : orderBy;
        if (!types.TryGetValue(name, out var type))
            throw new JazminValidationException($"orderBy: unknown column '{name}'");
        if (!Ordered.Contains(TypeName(type)))
            throw new JazminValidationException($"orderBy: column '{name}' ({TypeName(type)}) has no order");
        if (offset + limit > SortKeep)
            throw new JazminValidationException($"orderBy: a sorted query reads the first {SortKeep} rows; narrow it with a filter");
        var sign = descending ? -1 : 1;
        var keep = new List<(object? Key, long Seq, JsonObject Row)>();
        long seq = 0;
        var bound = 2 * (offset + limit) + 1024;
        var window = (int)(offset + limit);
        int Order((object? Key, long Seq, JsonObject Row) x, (object? Key, long Seq, JsonObject Row) y)
        {
            var c = sign * CompareValues(type, x.Key, y.Key);
            return c != 0 ? c : x.Seq.CompareTo(y.Seq);
        }
        foreach (var row in reader.Find(jf))
        {
            keep.Add((row.TryGetValue(name, out var key) ? key : null, seq++, EncodeRow(row, types, select)));
            if (keep.Count >= bound)
            {
                keep.Sort(Order);
                if (keep.Count > window) keep.RemoveRange(window, keep.Count - window);
            }
        }
        keep.Sort(Order);
        foreach (var kept in keep.Skip((int)offset).Take((int)limit)) result.Add(kept.Row);
        return result;
    }

    /// <summary>The tables a document reads, by name, with the same filter/tableFilters rules and refusal as
    /// server.js documentTables. Sub-readers opened here are added to `opened` and kept referenced; closing the owned
    /// main reader at the end releases them (closing any reader of a file closes the whole file).</summary>
    internal static Dictionary<string, TableEntry> DocumentTables(JazminReader reader, JsonNode? filter, JsonObject? tableFilters, List<JazminReader> opened)
    {
        var names = reader.Tables.Count > 0 ? reader.Tables : [reader.TableName];
        if (tableFilters is not null)
            foreach (var pair in tableFilters)
                if (!names.Contains(pair.Key))
                    throw new JazminValidationException($"tableFilters: the file has no table '{pair.Key}'");
        var tables = new Dictionary<string, TableEntry>();
        foreach (var name in names)
        {
            var r = name == reader.TableName ? reader : reader.OpenTable(name);
            if (!ReferenceEquals(r, reader)) opened.Add(r);
            var own = tableFilters is not null && tableFilters.ContainsKey(name);
            var scope = own ? tableFilters![name] : filter;
            string? refused = null;
            long? rowCount = null;
            if (scope is null)
            {
                rowCount = r.RowCount;
            }
            else
            {
                try
                {
                    rowCount = r.Count(ToFilter(scope));
                }
                catch (JazminValidationException e)
                {
                    if (own || ReferenceEquals(r, reader)) throw;
                    refused = $"This document is limited to {filter?.ToJsonString()}, which doesn't fit table '{name}' " +
                              $"({e.Message}): give it a filter of its own (renderPdf tableFilters; null reads it whole)";
                    scope = null;
                }
            }
            tables[name] = new TableEntry(name, r, scope, rowCount, refused);
        }
        return tables;
    }

    /// <summary>The window.jazmin boot the page is given (mode 'print'), answered from the file. access crosses
    /// camelCase (isOwner/online/expires) as the page reads it.</summary>
    internal static JsonObject BuildBoot(JazminReader reader, Dictionary<string, TableEntry> tables, TableEntry main, IReadOnlyCollection<string> allowed)
    {
        var scope = main.Scope;
        var rowCount = main.RowCount;
        var types = ColumnTypes(main.Reader);
        JsonNode? rows = null;
        if (rowCount is not null && rowCount <= TemplateRows)
        {
            var array = new JsonArray();
            foreach (var row in main.Reader.Find(ToFilter(scope))) array.Add(EncodeRow(row, types, null));
            rows = array;
        }
        var tableList = new JsonArray();
        foreach (var t in tables.Values)
        {
            var cols = new JsonArray();
            foreach (var c in t.Reader.Columns) cols.Add(new JsonObject { ["name"] = c.Name, ["type"] = TypeName(c.Type) });
            tableList.Add(new JsonObject { ["name"] = t.Name, ["columns"] = cols, ["rowCount"] = t.Refused is not null ? null : t.RowCount });
        }
        var columns = new JsonArray();
        foreach (var c in reader.Columns) columns.Add(new JsonObject { ["name"] = c.Name, ["type"] = TypeName(c.Type) });
        var access = reader.Access;
        var paths = new JsonArray();
        foreach (var f in reader.Files) paths.Add(f.Path);
        var origins = new JsonArray();
        foreach (var o in allowed) origins.Add(o);
        return new JsonObject
        {
            ["origin"] = Origin,
            ["mode"] = "print",
            ["filter"] = scope?.DeepClone(),
            ["metadata"] = reader.Metadata.DeepClone(),
            ["table"] = reader.TableName,
            ["tables"] = tableList,
            ["columns"] = columns,
            ["access"] = access is null ? null : new JsonObject
            {
                ["isOwner"] = false,
                ["online"] = access.Online,
                ["expires"] = access.Expires is { } e ? e.UtcDateTime.ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture) : null,
            },
            ["rowCount"] = rowCount,
            ["rows"] = rows,
            ["paths"] = paths,
            ["allowedOrigins"] = origins,
        };
    }

    /// <summary>Answer one window.__jazminCall request (query, count, file, download) as JSON text {"result"} or
    /// {"error"}, matching server.js's handler.</summary>
    internal static string HandleCall(string text, JazminReader reader, Dictionary<string, TableEntry> tables, TableEntry main, Action<JazminDownload>? onDownload)
    {
        TableEntry TableFor(string? name)
        {
            TableEntry? t = name is null ? main : (tables.TryGetValue(name, out var found) ? found : null);
            if (t is null) throw new JazminValidationException($"The file has no table '{name}'");
            if (t.Refused is not null) throw new JazminValidationException(t.Refused);
            return t;
        }
        try
        {
            var message = JsonNode.Parse(text)!.AsObject();
            var kind = (string?)message["type"];
            var payload = message["payload"]?.AsObject() ?? new JsonObject();
            JsonNode? result;
            switch (kind)
            {
                case "query":
                {
                    var options = payload["options"]?.AsObject() ?? new JsonObject();
                    var t = TableFor((string?)options["table"]);
                    var select = options["select"]?.AsArray().Select(n => (string)n!).ToList();
                    result = TemplateQuery(t.Reader, Within(t.Scope, payload["filter"]), ColumnTypes(t.Reader),
                        select, (string?)options["orderBy"], (bool?)options["reverse"] ?? false,
                        (long?)options["offset"] ?? 0, (long?)options["limit"] ?? 100);
                    break;
                }
                case "count":
                {
                    var t = TableFor((string?)payload["table"]);
                    result = JsonValue.Create(t.Reader.Count(ToFilter(Within(t.Scope, payload["filter"]))));
                    break;
                }
                case "file":
                {
                    var path = (string)payload["path"]!;
                    JazminEmbeddedFile? info = null;
                    foreach (var f in reader.Files) if (f.Path == path) { info = f; break; }
                    result = new JsonObject { ["type"] = info?.Type ?? "", ["bytes"] = Convert.ToBase64String(reader.ReadFile(path)) };
                    break;
                }
                case "download":
                    onDownload?.Invoke(new JazminDownload((string)payload["filename"]!, (string?)payload["type"] ?? "",
                        Convert.FromBase64String((string)payload["bytes"]!)));
                    result = JsonValue.Create(true);
                    break;
                default:
                    throw new JazminValidationException($"Unknown request '{kind}'");
            }
            return new JsonObject { ["result"] = result }.ToJsonString();
        }
        catch (Exception e) // any failure crosses back as {error}, as the JavaScript handler does
        {
            return new JsonObject { ["error"] = e.Message }.ToJsonString();
        }
    }

    /// <summary>Page settings checked as a writer checks package.pdf: a clean JSON copy with only the settings browsers
    /// take, or a JazminValidationException (files.js normalizePdf). For settings from an untrusted place.</summary>
    internal static JsonObject NormalizePdf(JsonNode? pdf, string where)
    {
        if (pdf is not JsonObject obj)
            throw new JazminValidationException($"{where} must be an object");
        var outp = new JsonObject();
        foreach (var pair in obj)
        {
            var name = pair.Key;
            var value = pair.Value;
            switch (name)
            {
                case "format":
                    var format = value?.GetValueKind() == JsonValueKind.String ? (string?)value : null;
                    if (format is null || Array.IndexOf(PdfFormats, format) < 0)
                        throw new JazminValidationException($"{where}.format: '{value}' is not one of {string.Join(", ", PdfFormats)}");
                    outp["format"] = format;
                    break;
                case "landscape":
                case "printBackground":
                case "preferCSSPageSize":
                    if (value?.GetValueKind() is not (JsonValueKind.True or JsonValueKind.False))
                        throw new JazminValidationException($"{where}.{name} must be true or false");
                    outp[name] = (bool)value!;
                    break;
                case "scale":
                    if (value?.GetValueKind() != JsonValueKind.Number || (double)value! is var s && !(s >= 0.1 && s <= 2))
                        throw new JazminValidationException($"{where}.scale must be a number from 0.1 to 2");
                    outp["scale"] = s;
                    break;
                case "margin":
                    if (value is not JsonObject margin)
                        throw new JazminValidationException($"{where}.margin must be an object: {{ top, right, bottom, left }}");
                    var outMargin = new JsonObject();
                    foreach (var side in margin)
                    {
                        if (side.Key is not ("top" or "right" or "bottom" or "left"))
                            throw new JazminValidationException($"{where}.margin: unknown side '{side.Key}'");
                        var length = side.Value?.GetValueKind() == JsonValueKind.String ? (string?)side.Value : null;
                        if (length is null || !CssLength().IsMatch(length))
                            throw new JazminValidationException($"{where}.margin.{side.Key}: '{side.Value}' must be a length such as 12mm, 1cm, 0.5in or 20px");
                        outMargin[side.Key] = length;
                    }
                    outp["margin"] = outMargin;
                    break;
                default:
                    throw new JazminValidationException($"{where}: unknown setting '{name}' (format, landscape, margin, scale, printBackground, preferCSSPageSize)");
            }
        }
        return outp;
    }
}
