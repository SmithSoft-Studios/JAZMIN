// A portable copy of a .jzm: the web viewer as one HTML file with the .jzm inside, as the viewer's "Save as HTML"
// makes it (js/src/portable.js portableHtml). Opened in a browser from disk, offline, it shows the file as the viewer
// does and asks for its key. The viewer's assets (js/viewer/*, and the built js/browser/jazmin-browser-*.js reader) are
// embedded straight from the repository, so the .NET output is byte-for-byte what the JavaScript library writes, with
// no hand-copied content to drift. Presentation only: the file inside is the encrypted file as it is.
using System.Text;
using System.Text.RegularExpressions;
using Jazmin.Format;

namespace Jazmin;

public static partial class JazminFile
{
    // The browser reader's add-ons the viewer loads when first needed (viewer.js, addOn): a copy opens offline, so they
    // go inline after the core, as the viewer's own Save as HTML puts them. The same list as portable.js READER_ADD_ONS.
    private static readonly string[] ReaderAddOns = ["shapes", "writer", "publisher"];

    /// <summary>
    /// The web viewer as one HTML file with the file at <paramref name="path"/> inside: its styles and scripts inline,
    /// and the .jzm as base64, which the viewer opens when the page loads. Opened in a browser from disk (offline), it
    /// shows the file as the viewer does and asks for its key; the file inside is the encrypted file as it is. The same
    /// text the JavaScript library's <c>portableHtml</c> writes. <paramref name="name"/> names the file in the viewer
    /// (default: the path's file name).
    /// </summary>
    public static string PortableHtml(string path, string? name = null) => PortableHtml(File.ReadAllBytes(path), name ?? Path.GetFileName(path));

    /// <summary>The web viewer as one HTML file with <paramref name="file"/>'s bytes inside (see the overload that takes
    /// a path). <paramref name="name"/> names the file in the viewer (default <c>file.jzm</c>).</summary>
    public static string PortableHtml(byte[] file, string name = "file.jzm")
    {
        ArgumentNullException.ThrowIfNull(file);
        if (file.Length < FormatConstants.PreambleSize || !file.AsSpan(0, 4).SequenceEqual(FormatConstants.Magic))
            throw new JazminValidationException("PortableHtml: not a JAZMIN file");

        var html = ReadAsset("index.html");
        // Styles and scripts inline (as the viewer's Save as HTML), so the page needs nothing beside it.
        html = StyleLink().Replace(html, m => $"<style data-jz-inline=\"css\">{ReadAsset(m.Groups[1].Value)}</style>", 1);
        html = InlineScript().Replace(html, ScriptReplace);
        html = AppLink().Replace(html, ""); // an installed app's manifest and icon: not for a copy
        var embedded = $"<script id=\"jz-embedded\" type=\"application/octet-stream\" data-name=\"{Attribute(name)}\">{Convert.ToBase64String(file)}</script>";
        return BodyTag().Replace(html, m => $"{m.Value}\n{embedded}", 1);
    }

    /// <summary>One <c>data-jz-inline</c> script, inline: its source, with any <c>&lt;/script</c> escaped so a file that
    /// contains it cannot end its element early (as portable.js inline does).</summary>
    private static string Inline(string kind, string src) =>
        $"<script data-jz-inline=\"{kind}\">{ClosingScript().Replace(ReadAsset(src), "<\\/script")}</script>";

    private static string ScriptReplace(Match m)
    {
        var src = m.Groups[1].Value;
        var kind = m.Groups[2].Value;
        if (kind != "reader" || !src.EndsWith("jazmin-browser-core.js", StringComparison.Ordinal)) return Inline(kind, src);
        // The reader's core, then its add-ons after it (the viewer loads them when first needed; a copy has them inline).
        var head = src[..^"core.js".Length];
        var parts = new List<string> { Inline(kind, src) };
        foreach (var addOn in ReaderAddOns) parts.Add(Inline($"reader-{addOn}", $"{head}{addOn}.js"));
        return string.Join("\n", parts);
    }

    /// <summary>A viewer asset, read as UTF-8 text from the embedded copy of the repository file. <paramref name="relative"/>
    /// is viewer-relative (<c>viewer.css</c>, or <c>../browser/jazmin-browser-core.js</c>), as index.html names it.</summary>
    private static string ReadAsset(string relative)
    {
        const string browser = "../browser/";
        var resource = relative.StartsWith(browser, StringComparison.Ordinal)
            ? "Jazmin.browser." + relative[browser.Length..]
            : "Jazmin.viewer." + relative;
        using var stream = typeof(JazminFile).Assembly.GetManifestResourceStream(resource)
            ?? throw new InvalidOperationException($"The viewer asset '{relative}' is missing from the Jazmin package");
        using var reader = new StreamReader(stream, new UTF8Encoding(encoderShouldEmitUTF8Identifier: false));
        return reader.ReadToEnd();
    }

    /// <summary>Escapes a value for an HTML attribute, as portable.js's attribute() does (&amp;, " and &lt; only).</summary>
    private static string Attribute(string text) =>
        text.Replace("&", "&amp;").Replace("\"", "&quot;").Replace("<", "&lt;");

    [GeneratedRegex("<link rel=\"stylesheet\" href=\"([^\"]+)\" data-jz-inline=\"css\">")]
    private static partial Regex StyleLink();

    [GeneratedRegex("<script src=\"([^\"]+)\" data-jz-inline=\"(\\w+)\"></script>")]
    private static partial Regex InlineScript();

    [GeneratedRegex("<link rel=\"(?:manifest|icon)\"[^>]*>\r?\n?")]
    private static partial Regex AppLink();

    [GeneratedRegex("<body([^>]*)>")]
    private static partial Regex BodyTag();

    [GeneratedRegex("</script", RegexOptions.IgnoreCase)]
    private static partial Regex ClosingScript();
}
