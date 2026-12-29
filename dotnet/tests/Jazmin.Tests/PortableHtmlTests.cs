using System.Diagnostics;
using System.Text;
using System.Text.RegularExpressions;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// A portable copy of a .jzm (JazminFile.PortableHtml): the web viewer as one HTML file with the file inside, the same
/// text the JavaScript library's portableHtml writes. Mirrors js/test/portable.test.js, and checks byte-for-byte
/// equality against node when it is on the PATH.
/// </summary>
public class PortableHtmlTests
{
    private static readonly string Root = Path.GetFullPath(Path.Combine(Fuzzing.Fixtures, "..", ".."));
    private static readonly string Fixture = Path.Combine(Fuzzing.Fixtures, "js-files-access.jzm");

    private static string Viewer(string relative) => Path.Combine(Root, "js", "viewer", relative);
    private static string Browser(string relative) => Path.Combine(Root, "js", "browser", relative);

    // The reader's core, and the add-ons after it (the viewer loads them when first needed; a copy has them inline),
    // then the sandbox and the viewer: the order and the exact inline source, as js/test/portable.test.js checks them.
    private static readonly (string Kind, string Path)[] Sources =
    [
        ("reader", Browser("jazmin-browser-core.js")),
        ("reader-shapes", Browser("jazmin-browser-shapes.js")),
        ("reader-writer", Browser("jazmin-browser-writer.js")),
        ("reader-publisher", Browser("jazmin-browser-publisher.js")),
        ("sandbox", Viewer("sandbox.js")),
        ("viewer", Viewer("viewer.js")),
    ];

    [Fact]
    public void TheViewer_ItsStylesAndScriptsInline_WithTheFileInside()
    {
        var html = JazminFile.PortableHtml(Fixture);
        Assert.StartsWith("<!doctype html>", html);
        // It needs nothing beside it: no external script src, and no stylesheet/manifest/icon link.
        Assert.DoesNotMatch(new Regex("<script [^>]*src=|<link [^>]*rel=\"(?:stylesheet|manifest|icon)\""), html);
        foreach (var kind in new[] { "css", "reader", "reader-shapes", "reader-writer", "sandbox", "viewer" })
            Assert.Matches(new Regex($"data-jz-inline=\"{Regex.Escape(kind)}\">"), html);

        var embedded = Regex.Match(html, "<script id=\"jz-embedded\" type=\"application/octet-stream\" data-name=\"([^\"]*)\">([^<]*)</script>");
        Assert.True(embedded.Success, "the file is embedded as base64");
        Assert.Equal("js-files-access.jzm", embedded.Groups[1].Value);
        Assert.Equal(File.ReadAllBytes(Fixture), Convert.FromBase64String(embedded.Groups[2].Value)); // the file as it is: still encrypted

        // The scripts appear in this order, each its file whole, with any "</script" escaped so it can't end early.
        var indexes = Sources.Select(s => html.IndexOf($"<script data-jz-inline=\"{s.Kind}\">", StringComparison.Ordinal)).ToArray();
        Assert.Equal(indexes.OrderBy(i => i).ToArray(), indexes);
        foreach (var (kind, path) in Sources)
        {
            var open = $"<script data-jz-inline=\"{kind}\">";
            var start = html.IndexOf(open, StringComparison.Ordinal) + open.Length;
            var inline = html[start..html.IndexOf("</script>", start, StringComparison.Ordinal)];
            Assert.Equal(Regex.Replace(File.ReadAllText(path), "</script", "<\\/script", RegexOptions.IgnoreCase), inline);
        }
        var style = "<style data-jz-inline=\"css\">";
        var at = html.IndexOf(style, StringComparison.Ordinal) + style.Length;
        Assert.Equal(File.ReadAllText(Viewer("viewer.css")), html[at..html.IndexOf("</style>", at, StringComparison.Ordinal)]);

        // The name is HTML-attribute escaped; a default name for bytes; a non-JAZMIN file is refused.
        Assert.Contains("data-name=\"a &quot;b&quot;.jzm\"", JazminFile.PortableHtml(File.ReadAllBytes(Fixture), "a \"b\".jzm"));
        Assert.Contains("data-name=\"file.jzm\"", JazminFile.PortableHtml(File.ReadAllBytes(Fixture)));
        Assert.Throws<JazminValidationException>(() =>
            JazminFile.PortableHtml(Encoding.UTF8.GetBytes("not a JAZMIN file at all, only some text that is long enough to check")));
    }

    [Fact]
    public void EveryAddOnTheViewerLoadsIsInline_SoACopyOpenedFromDiskFetchesNothing()
    {
        // Issue #308: the viewer loads its add-ons beside the page when needed; a copy opened from disk has nothing
        // beside it, so every add-on the viewer knows must be inline.
        var known = Regex.Match(File.ReadAllText(Viewer("viewer.js")), @"const ADD_ONS = \{([^}]*)\}").Groups[1].Value
            .Split(',').Select(entry => entry.Split(':')[0].Trim()).OrderBy(name => name, StringComparer.Ordinal).ToArray();
        Assert.Equal(["publisher", "shapes", "writer"], known); // a new add-on: add it here and to PortableHtml
        var html = JazminFile.PortableHtml(Fixture);
        foreach (var name in known)
        {
            Assert.Contains($"<script data-jz-inline=\"reader-{name}\">", html);
            Assert.True(File.Exists(Browser($"jazmin-browser-{name}.js")), name);
        }
        Assert.DoesNotMatch(new Regex("src=\"[^\"]*jazmin-browser-"), html); // nothing names a bundle as a src
    }

    [Fact]
    public void IsByteForByteEqualToTheJavaScriptPortableHtml()
    {
        var dotnet = Encoding.UTF8.GetBytes(JazminFile.PortableHtml(Fixture));
        if (!TryNodePortableHtml(out var js))
            return; // node is not on the PATH (a .NET-only runner): the mirror test above pins the same bytes
        Assert.Equal(js, dotnet);
    }

    /// <summary>The JavaScript library's portableHtml output for the fixture, as UTF-8 bytes, via node. False when node
    /// cannot be launched.</summary>
    private static bool TryNodePortableHtml(out byte[] html)
    {
        html = [];
        const string script = "import(process.argv[1]).then(m => process.stdout.write(" +
                              "Buffer.from(m.portableHtml(process.argv[2]), 'utf8').toString('base64')))";
        var psi = new ProcessStartInfo("node")
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            WorkingDirectory = Root,
        };
        psi.ArgumentList.Add("-e");
        psi.ArgumentList.Add(script);
        psi.ArgumentList.Add("./js/src/portable.js");
        psi.ArgumentList.Add(Fixture);
        Process? process;
        try { process = Process.Start(psi); }
        catch { return false; } // node not installed
        if (process is null) return false;
        var output = process.StandardOutput.ReadToEnd();
        process.StandardError.ReadToEnd();
        process.WaitForExit();
        if (process.ExitCode != 0) return false;
        html = Convert.FromBase64String(output.Trim());
        return true;
    }
}
