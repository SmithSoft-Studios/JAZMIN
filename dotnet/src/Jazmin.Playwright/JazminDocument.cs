// Renders a JAZMIN file's document to PDF or an image in a Playwright browser the caller supplies, the .NET companion
// to the JavaScript library's renderPdf/renderImage (js/src/server.js renderDocument). The page is given the viewer's
// window.jazmin API (mode 'print'), answered from the file by Rendering; only the package's files and its allowed
// origins are reachable, in a browser context of its own.
using System.Reflection;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Playwright;

namespace Jazmin.Playwright;

/// <summary>A document that asked the browser to download a file (jazmin.download).</summary>
/// <param name="Filename">The name the document gave it.</param>
/// <param name="Type">Its content type, or "" when the document gave none.</param>
/// <param name="Bytes">Its bytes.</param>
public sealed record JazminDownload(string Filename, string Type, byte[] Bytes);

/// <summary>When a render is finished loading.</summary>
public enum JazminWaitFor
{
    /// <summary>When the document calls <c>jazmin.ready()</c> (the default).</summary>
    Ready,

    /// <summary>When the page has loaded, for documents that never call <c>jazmin.ready()</c>.</summary>
    Load,
}

/// <summary>Options for <see cref="JazminDocument.RenderPdfAsync(string, IBrowser, JazminRenderOptions?, CancellationToken)"/>
/// and the image render. Each is optional.</summary>
public sealed class JazminRenderOptions
{
    /// <summary>The master or owner key, when the file is opened from a path or bytes.</summary>
    public JazminKey? Key { get; init; }

    /// <summary>An access key, when the file is opened from a path or bytes.</summary>
    public JazminAccessKey? AccessKey { get; init; }

    /// <summary>The password, when the file has one.</summary>
    public string? Password { get; init; }

    /// <summary>The unlock token for an online key.</summary>
    public string? UnlockToken { get; init; }

    /// <summary>The table the document reads as its main table (the first by default).</summary>
    public string? Table { get; init; }

    /// <summary>The page to render (the package's <c>entry</c> by default).</summary>
    public string? Entry { get; init; }

    /// <summary>Limit the document to the rows this filter (spec 9, as JSON) keeps, in each table it fits.</summary>
    public JsonNode? Filter { get; init; }

    /// <summary>A filter of its own for named tables: <c>{ table: filter-or-null }</c> (null reads the table whole).</summary>
    public JsonObject? TableFilters { get; init; }

    /// <summary>Page settings for a document that sets none.</summary>
    public JazminPdfSettings? PdfDefaults { get; init; }

    /// <summary>The browser's own PDF page settings, applied last (PDF render).</summary>
    public JazminPdfSettings? Pdf { get; init; }

    /// <summary>The viewport (image render defaults to 1200 x 800 CSS pixels).</summary>
    public ViewportSize? Viewport { get; init; }

    /// <summary>The browser's screenshot options (image render; PNG, whole page, by default).</summary>
    public PageScreenshotOptions? Image { get; init; }

    /// <summary>When the render is finished loading.</summary>
    public JazminWaitFor WaitFor { get; init; } = JazminWaitFor.Ready;

    /// <summary>How long to wait, in milliseconds.</summary>
    public int TimeoutMs { get; init; } = 30000;

    /// <summary>Called with what the document passed to <c>jazmin.ready()</c> (an empty object with <c>WaitFor.Load</c>).</summary>
    public Action<JsonNode>? OnReady { get; init; }

    /// <summary>Called when the document asks the browser to download a file (jazmin.download).</summary>
    public Action<JazminDownload>? OnDownload { get; init; }
}

/// <summary>Renders a JAZMIN file's document to PDF or an image.</summary>
public static class JazminDocument
{
    private static readonly Lazy<string> ApiSource = new(() =>
    {
        using var stream = typeof(JazminDocument).Assembly.GetManifestResourceStream("Jazmin.Playwright.document-api.js")
            ?? throw new InvalidOperationException("document-api.js is missing from the package");
        using var reader = new StreamReader(stream);
        return reader.ReadToEnd();
    });

    /// <summary>Renders a file's document (its package <c>entry</c> page, or <see cref="JazminRenderOptions.Entry"/>) to
    /// PDF in a Playwright browser (Chromium) you supply, and returns the PDF bytes, as <c>renderPdf</c> does in
    /// JavaScript. The page gets the viewer's window.jazmin API (mode 'print'), answered from the file here; only the
    /// package's files and its allowed origins are reachable, in a browser context of its own. Finishes when the
    /// document calls <c>jazmin.ready()</c> (or, with <see cref="JazminWaitFor.Load"/>, when it has loaded).
    /// <para>Page settings, each over the ones before: A4 with backgrounds; <see cref="JazminRenderOptions.PdfDefaults"/>;
    /// the package's; the page's file's; the stored page's; the page's own (jazmin.setActions pdf);
    /// <see cref="JazminRenderOptions.Pdf"/>.</para></summary>
    public static Task<byte[]> RenderPdfAsync(string path, IBrowser browser, JazminRenderOptions? options = null, CancellationToken cancellationToken = default)
        => RenderOwnedAsync(() => JazminReader.Open(path, ReadOptions(options)), browser, options, isPdf: true, cancellationToken);

    /// <inheritdoc cref="RenderPdfAsync(string, IBrowser, JazminRenderOptions?, CancellationToken)"/>
    public static Task<byte[]> RenderPdfAsync(byte[] data, IBrowser browser, JazminRenderOptions? options = null, CancellationToken cancellationToken = default)
        => RenderOwnedAsync(() => JazminReader.Open(data, ReadOptions(options)), browser, options, isPdf: true, cancellationToken);

    /// <summary>Renders an already-open reader's document to PDF. The reader is left open for the caller to dispose.</summary>
    public static Task<byte[]> RenderPdfAsync(JazminReader reader, IBrowser browser, JazminRenderOptions? options = null, CancellationToken cancellationToken = default)
        => RenderCoreAsync(reader, own: false, browser, options ?? new JazminRenderOptions(), isPdf: true, cancellationToken);

    /// <summary>Renders a file's document to an image (PNG by default), as <see cref="RenderPdfAsync(string, IBrowser, JazminRenderOptions?, CancellationToken)"/>
    /// renders it to PDF: the whole page, at <see cref="JazminRenderOptions.Viewport"/> (1200 x 800 CSS pixels by
    /// default).</summary>
    public static Task<byte[]> RenderImageAsync(string path, IBrowser browser, JazminRenderOptions? options = null, CancellationToken cancellationToken = default)
        => RenderOwnedAsync(() => JazminReader.Open(path, ReadOptions(options)), browser, options, isPdf: false, cancellationToken);

    /// <inheritdoc cref="RenderImageAsync(string, IBrowser, JazminRenderOptions?, CancellationToken)"/>
    public static Task<byte[]> RenderImageAsync(byte[] data, IBrowser browser, JazminRenderOptions? options = null, CancellationToken cancellationToken = default)
        => RenderOwnedAsync(() => JazminReader.Open(data, ReadOptions(options)), browser, options, isPdf: false, cancellationToken);

    /// <summary>Renders an already-open reader's document to an image. The reader is left open for the caller.</summary>
    public static Task<byte[]> RenderImageAsync(JazminReader reader, IBrowser browser, JazminRenderOptions? options = null, CancellationToken cancellationToken = default)
        => RenderCoreAsync(reader, own: false, browser, options ?? new JazminRenderOptions(), isPdf: false, cancellationToken);

    /// <summary>Checks page settings from an untrusted place (a page's savePdf) as a writer checks package.pdf, and
    /// returns a clean copy with only the settings browsers take (format, landscape, margin, scale, printBackground,
    /// preferCSSPageSize), or throws <see cref="JazminValidationException"/>. The check lives in the core Jazmin package
    /// (<see cref="JazminPageSettings.Check(JsonNode)"/>); this method stays for callers already using it.</summary>
    public static JsonObject CheckPageSettings(JsonNode settings) => JazminPageSettings.Check(settings);

    private static JazminReadOptions ReadOptions(JazminRenderOptions? o) => new()
    {
        Key = o?.Key,
        AccessKey = o?.AccessKey,
        Password = o?.Password,
        UnlockToken = o?.UnlockToken,
        Table = o?.Table,
    };

    private static async Task<byte[]> RenderOwnedAsync(Func<JazminReader> open, IBrowser browser, JazminRenderOptions? options, bool isPdf, CancellationToken cancellationToken)
    {
        var reader = open();
        try
        {
            return await RenderCoreAsync(reader, own: true, browser, options ?? new JazminRenderOptions(), isPdf, cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            reader.Dispose(); // closes the file and every sub-reader opened for the render with it
        }
    }

    private static async Task<byte[]> RenderCoreAsync(JazminReader reader, bool own, IBrowser browser, JazminRenderOptions o, bool isPdf, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(browser);
        var what = isPdf ? "RenderPdfAsync" : "RenderImageAsync";
        var settings = reader.Package;
        var pagePath = o.Entry ?? settings?.Entry
            ?? throw new JazminValidationException("The file has no document: give Entry, or write it with package.entry");

        if (Rendering.Serve(reader, pagePath, head: true).Status != 200)
            throw new JazminValidationException($"No page '{pagePath}' is visible with this key");

        var allowed = new HashSet<string>(settings?.AllowedOrigins ?? []);
        var opened = new List<JazminReader>(); // sub-readers kept referenced for the render; released when the file closes
        var tables = Rendering.DocumentTables(reader, o.Filter, o.TableFilters, opened);
        var main = tables[reader.TableName];
        var boot = Rendering.BuildBoot(reader, tables, main, allowed);

        var defaults = o.PdfDefaults is null ? new JsonObject() : Rendering.NormalizePdf(PdfToJson(o.PdfDefaults), "PdfDefaults");

        await using var context = await browser.NewContextAsync().ConfigureAwait(false);
        var page = await context.NewPageAsync().ConfigureAwait(false);
        if (isPdf)
        {
            if (o.Viewport is { } vp) await page.SetViewportSizeAsync(vp.Width, vp.Height).ConfigureAwait(false);
        }
        else
        {
            await page.SetViewportSizeAsync(o.Viewport?.Width ?? 1200, o.Viewport?.Height ?? 800).ConfigureAwait(false);
        }

        await page.ExposeFunctionAsync<string, string>("__jazminCall",
            text => Rendering.HandleCall(text, reader, tables, main, o.OnDownload)).ConfigureAwait(false);
        await page.AddInitScriptAsync(InstallScript(boot)).ConfigureAwait(false);
        await page.RouteAsync("**/*", route => RouteAsync(route, reader, allowed)).ConfigureAwait(false);

        var timeout = o.TimeoutMs;
        var url = Rendering.Origin + "/" + string.Join("/", pagePath.Split('/').Select(Uri.EscapeDataString));
        var deadline = DateTime.UtcNow.AddMilliseconds(timeout);
        try
        {
            await page.GotoAsync(url, new PageGotoOptions { WaitUntil = WaitUntilState.Load, Timeout = timeout }).ConfigureAwait(false);
        }
        catch (TimeoutException) // Playwright .NET raises System.TimeoutException when a wait runs out
        {
            throw new JazminValidationException($"The document did not load within {timeout} ms");
        }

        JsonNode info;
        if (o.WaitFor == JazminWaitFor.Ready)
        {
            var left = (float)Math.Max(1, (deadline - DateTime.UtcNow).TotalMilliseconds);
            try
            {
                await page.WaitForFunctionAsync("() => window.__jazminReadyInfo !== undefined",
                    null, new PageWaitForFunctionOptions { Timeout = left }).ConfigureAwait(false);
            }
            catch (TimeoutException)
            {
                throw new JazminValidationException(
                    $"The document did not call jazmin.ready() within {timeout} ms (for documents that don't, use WaitFor.Load)");
            }
            var text = await page.EvaluateAsync<string>("() => window.__jazminReadyInfo").ConfigureAwait(false);
            info = JsonNode.Parse(text) ?? new JsonObject();
        }
        else
        {
            info = new JsonObject();
        }
        o.OnReady?.Invoke(info);

        if (!isPdf)
        {
            var shot = o.Image ?? new PageScreenshotOptions();
            shot.Type ??= ScreenshotType.Png;
            shot.FullPage ??= true;
            return await page.ScreenshotAsync(shot).ConfigureAwait(false);
        }

        // The final visible page after navigation, not just the requested entry, settles the PDF page settings.
        var shown = Uri.UnescapeDataString(new Uri(page.Url).AbsolutePath).TrimStart('/');
        JazminEmbeddedFile? shownFile = null;
        foreach (var f in reader.Files) if (f.Path == shown) { shownFile = f; break; }
        JazminPage? shownPage = null;
        if (shownFile is not null)
        {
            foreach (var p in settings?.Pages ?? []) if (p.Path == shown) { shownPage = p; break; }
            shownPage ??= shownFile.Page;
        }

        var raw = await page.EvaluateAsync<JsonElement?>("() => (window[Symbol.for('jazmin.pagePdf')] ?? null)").ConfigureAwait(false);
        var fromPage = raw is { } el && el.ValueKind != JsonValueKind.Null ? JsonNode.Parse(el.GetRawText()) : null;

        var pdf = new JsonObject();
        Merge(pdf, new JsonObject { ["format"] = "A4", ["printBackground"] = true });
        Merge(pdf, defaults);
        Merge(pdf, PdfToJson(settings?.Pdf));
        if (shownFile?.Actions?.PdfSettings is { } fileActionsPdf) Merge(pdf, PdfToJson(fileActionsPdf));
        if (shownPage?.Pdf is { } storedPdf) Merge(pdf, PdfToJson(storedPdf));
        if (fromPage is not null) Merge(pdf, Rendering.NormalizePdf(fromPage, "The page's jazmin.setActions pdf"));
        Merge(pdf, PdfToJson(o.Pdf));
        return await page.PdfAsync(PdfOptions(pdf)).ConfigureAwait(false);
    }

    private static string InstallScript(JsonObject boot)
    {
        // Drop the module export so the source runs as a plain init script, then install the API with this boot;
        // __jazminReady lets the render wait for jazmin.ready(). The source is the bundled js/src/document-api.js.
        var source = ReplaceFirst(ApiSource.Value, "export function installApi", "function installApi");
        return source + "\n" +
               "window.__jazminReady = (text) => { window.__jazminReadyInfo = text; };\n" +
               $"installApi({boot.ToJsonString()});\n";
    }

    private static async Task RouteAsync(IRoute route, JazminReader reader, HashSet<string> allowed)
    {
        try
        {
            var uri = new Uri(route.Request.Url);
            var origin = $"{uri.Scheme}://{uri.Authority}";
            if (origin == Rendering.Origin)
            {
                var path = Uri.UnescapeDataString(uri.AbsolutePath).TrimStart('/');
                var a = Rendering.Serve(reader, path, head: false);
                await route.FulfillAsync(new RouteFulfillOptions
                {
                    Status = a.Status,
                    Headers = a.Headers,
                    BodyBytes = a.Body,
                }).ConfigureAwait(false);
            }
            else if (allowed.Contains(origin) || uri.Scheme is "data" or "blob")
            {
                await route.ContinueAsync().ConfigureAwait(false);
            }
            else
            {
                await route.AbortAsync("blockedbyclient").ConfigureAwait(false);
            }
        }
        catch (PlaywrightException)
        {
            // The page navigated or closed before the route was handled; nothing to answer.
        }
    }

    private static JsonObject PdfToJson(JazminPdfSettings? p)
    {
        var o = new JsonObject();
        if (p is null) return o;
        if (p.Format is not null) o["format"] = p.Format;
        if (p.Landscape is not null) o["landscape"] = p.Landscape;
        if (p.Scale is not null) o["scale"] = p.Scale;
        if (p.PrintBackground is not null) o["printBackground"] = p.PrintBackground;
        if (p.PreferCssPageSize is not null) o["preferCSSPageSize"] = p.PreferCssPageSize;
        if (p.Margin is { } m)
        {
            var margin = new JsonObject();
            if (m.Top is not null) margin["top"] = m.Top;
            if (m.Right is not null) margin["right"] = m.Right;
            if (m.Bottom is not null) margin["bottom"] = m.Bottom;
            if (m.Left is not null) margin["left"] = m.Left;
            o["margin"] = margin;
        }
        return o;
    }

    private static PagePdfOptions PdfOptions(JsonObject j)
    {
        var o = new PagePdfOptions();
        if (j["format"] is { } f) o.Format = (string)f!;
        if (j["landscape"] is { } l) o.Landscape = (bool)l!;
        if (j["scale"] is { } s) o.Scale = (float)(double)s!;
        if (j["printBackground"] is { } pb) o.PrintBackground = (bool)pb!;
        if (j["preferCSSPageSize"] is { } pc) o.PreferCSSPageSize = (bool)pc!;
        if (j["margin"] is JsonObject m)
            o.Margin = new Margin { Top = (string?)m["top"], Right = (string?)m["right"], Bottom = (string?)m["bottom"], Left = (string?)m["left"] };
        return o;
    }

    private static void Merge(JsonObject target, JsonObject source)
    {
        foreach (var pair in source) target[pair.Key] = pair.Value?.DeepClone();
    }

    private static string ReplaceFirst(string text, string find, string replace)
    {
        var i = text.IndexOf(find, StringComparison.Ordinal);
        return i < 0 ? text : text[..i] + replace + text[(i + find.Length)..];
    }
}
