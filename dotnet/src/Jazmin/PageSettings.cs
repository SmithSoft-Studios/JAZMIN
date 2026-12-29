using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace Jazmin;

/// <summary>
/// Checks document page settings (the PDF page settings a document may ask for: format, landscape, margin, scale,
/// printBackground, preferCSSPageSize), as a writer checks <c>package.pdf</c> (spec 6.8, files.js <c>normalizePdf</c>).
/// For settings from an untrusted place — a page's <c>jazmin.savePdf</c> — before they reach a browser. Lives in the
/// core <c>Jazmin</c> package so validation needs no Microsoft.Playwright; <c>Jazmin.Playwright</c> delegates here.
/// </summary>
public static partial class JazminPageSettings
{
    private static readonly string[] Formats =
        ["A0", "A1", "A2", "A3", "A4", "A5", "A6", "Letter", "Legal", "Tabloid", "Ledger"];

    [GeneratedRegex(@"^(?:0|\d+(?:\.\d+)?(?:px|in|cm|mm))$")]
    private static partial Regex CssLength();

    /// <summary>Checks <paramref name="settings"/> and returns a clean JSON copy with only the settings browsers take,
    /// or throws <see cref="JazminValidationException"/>.</summary>
    public static JsonObject Check(JsonNode settings) => Check(settings, "page settings");

    /// <summary>The check, with the name to use in error messages (the render pipeline names the place the settings
    /// came from).</summary>
    internal static JsonObject Check(JsonNode? settings, string where)
    {
        if (settings is not JsonObject obj)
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
                    if (format is null || Array.IndexOf(Formats, format) < 0)
                        throw new JazminValidationException($"{where}.format: '{value}' is not one of {string.Join(", ", Formats)}");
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
