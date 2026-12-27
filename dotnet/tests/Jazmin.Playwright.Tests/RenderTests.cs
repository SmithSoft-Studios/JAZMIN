using System.Reflection;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Playwright;
using Xunit;

namespace Jazmin.Playwright.Tests;

/// <summary>Shared file builders.</summary>
internal static class Fixture
{
    public static byte[] Write(IEnumerable<JazminColumn> columns, IEnumerable<object?[]> rows, JazminWriteOptions? options = null)
    {
        using var stream = new MemoryStream();
        using (var writer = new JazminWriter(stream, columns, options, leaveOpen: true))
            foreach (var row in rows) writer.WriteValues(row);
        return stream.ToArray();
    }

    public static readonly JazminColumn[] People =
        [new("id", JazminType.Int) { Nullable = false }, new("name", JazminType.String), new("score", JazminType.Float)];

    public static object?[][] PeopleRows() =>
    [
        [1L, "Ann", 9.5],
        [2L, "Bob", 3.0],
        [3L, "Cara", 7.0],
    ];

    /// <summary>A people file with an index.html document (package entry).</summary>
    public static byte[] Document(string html) => Write(People, PeopleRows(), new JazminWriteOptions
    {
        Files = [new JazminFileInput("index.html", Encoding.UTF8.GetBytes(html))],
        Package = new JazminPackage { Entry = "index.html" },
    });
}

public class RenderDataTests
{
    // ---- the value bridge (encodeValue) ----

    [Fact]
    public void An_int_within_range_crosses_as_a_number()
    {
        var r = Rendering.EncodeValue(JazminType.Int, 42L)!;
        Assert.Equal(JsonValueKind.Number, r.GetValueKind());
        Assert.Equal(42L, r.GetValue<long>());
    }

    [Fact]
    public void An_int_past_2_to_the_53_crosses_as_a_string()
    {
        var big = (1L << 53) + 1;
        var r = Rendering.EncodeValue(JazminType.Int, big)!;
        Assert.Equal(JsonValueKind.String, r.GetValueKind());
        Assert.Equal("9007199254740993", r.GetValue<string>());
        // The largest safe int is still a number.
        Assert.Equal(JsonValueKind.Number, Rendering.EncodeValue(JazminType.Int, (1L << 53) - 1)!.GetValueKind());
    }

    [Fact]
    public void A_datetime_crosses_as_ISO_UTC_with_milliseconds()
    {
        var r = Rendering.EncodeValue(JazminType.DateTime, new DateTime(2024, 1, 2, 3, 4, 5, 678, DateTimeKind.Utc))!;
        Assert.Equal("2024-01-02T03:04:05.678Z", r.GetValue<string>());
    }

    [Fact]
    public void A_non_finite_float_crosses_as_a_string()
    {
        Assert.Equal("NaN", Rendering.EncodeValue(JazminType.Float, double.NaN)!.GetValue<string>());
        Assert.Equal("Infinity", Rendering.EncodeValue(JazminType.Float, double.PositiveInfinity)!.GetValue<string>());
        Assert.Equal("-Infinity", Rendering.EncodeValue(JazminType.Float, double.NegativeInfinity)!.GetValue<string>());
        Assert.Equal(1.5, Rendering.EncodeValue(JazminType.Float, 1.5)!.GetValue<double>());
    }

    [Fact]
    public void A_decimal_crosses_as_its_text_and_binary_as_base64()
    {
        Assert.Equal("1234.50", Rendering.EncodeValue(JazminType.Decimal, "1234.50")!.GetValue<string>());
        Assert.Equal("AQID", Rendering.EncodeValue(JazminType.Binary, new byte[] { 1, 2, 3 })!.GetValue<string>());
    }

    [Fact]
    public void Bool_string_json_and_null_cross_as_themselves()
    {
        Assert.True(Rendering.EncodeValue(JazminType.Bool, true)!.GetValue<bool>());
        Assert.Equal("hi", Rendering.EncodeValue(JazminType.String, "hi")!.GetValue<string>());
        Assert.Equal("[1,2]", Rendering.EncodeValue(JazminType.Json, JsonNode.Parse("[1,2]"))!.ToJsonString());
        Assert.Null(Rendering.EncodeValue(JazminType.String, null));
    }

    // ---- order (compareValues) ----

    [Fact]
    public void Strings_sort_by_UTF16_code_unit()
    {
        Assert.True(Rendering.CompareValues(JazminType.String, "Z", "a") < 0); // 'Z' (90) before 'a' (97)
        Assert.True(Rendering.CompareValues(JazminType.String, "apple", "apricot") < 0);
        Assert.Equal(0, Rendering.CompareValues(JazminType.String, "=", "="));
    }

    [Fact]
    public void Decimals_sort_by_value()
    {
        Assert.True(Rendering.CompareValues(JazminType.Decimal, "9", "10") < 0);
        Assert.True(Rendering.CompareValues(JazminType.Decimal, "-0.01", "0") < 0);
        Assert.Equal(0, Rendering.CompareValues(JazminType.Decimal, "1.50", "1.5"));
    }

    [Fact]
    public void Nulls_sort_first_and_NaN_last()
    {
        Assert.True(Rendering.CompareValues(JazminType.String, null, "x") < 0);
        Assert.True(Rendering.CompareValues(JazminType.String, "x", null) > 0);
        Assert.Equal(0, Rendering.CompareValues(JazminType.Int, null, null));
        Assert.True(Rendering.CompareValues(JazminType.Float, double.NaN, 1.0) > 0);
        Assert.True(Rendering.CompareValues(JazminType.Float, 1.0, double.NaN) < 0);
        Assert.Equal(0, Rendering.CompareValues(JazminType.Float, double.NaN, double.NaN));
    }

    [Fact]
    public void Datetimes_and_ints_sort_naturally()
    {
        Assert.True(Rendering.CompareValues(JazminType.DateTime, new DateTime(2020, 1, 1), new DateTime(2021, 1, 1)) < 0);
        Assert.True(Rendering.CompareValues(JazminType.Int, 2L, 10L) < 0);
        Assert.True(Rendering.CompareValues(JazminType.Bool, false, true) < 0);
    }

    // ---- within ----

    [Fact]
    public void Within_composes_a_scope_and_a_filter()
    {
        Assert.Null(Rendering.Within(null, null));
        Assert.Equal("{\"a\":1}", Rendering.Within(JsonNode.Parse("{\"a\":1}"), null)!.ToJsonString());
        Assert.Equal("{\"b\":2}", Rendering.Within(null, JsonNode.Parse("{\"b\":2}"))!.ToJsonString());
        Assert.Equal("{\"and\":[{\"a\":1},{\"b\":2}]}",
            Rendering.Within(JsonNode.Parse("{\"a\":1}"), JsonNode.Parse("{\"b\":2}"))!.ToJsonString());
    }

    // ---- templateQuery ----

    [Fact]
    public void TemplateQuery_reads_sorts_windows_and_projects()
    {
        using var reader = JazminReader.Open(Fixture.Write(Fixture.People, Fixture.PeopleRows()));
        var types = Rendering.ColumnTypes(reader);

        var all = Rendering.TemplateQuery(reader, null, types, null, null, false, 0, 100);
        Assert.Equal(3, all.Count);
        Assert.Equal("Ann", (string)all[0]!["name"]!);

        var byName = Rendering.TemplateQuery(reader, null, types, null, "name", false, 0, 100);
        Assert.Equal(["Ann", "Bob", "Cara"], byName.Select(r => (string)r!["name"]!));

        var byScoreDesc = Rendering.TemplateQuery(reader, null, types, null, "-score", false, 0, 100);
        Assert.Equal([9.5, 7.0, 3.0], byScoreDesc.Select(r => (double)r!["score"]!));

        var projected = Rendering.TemplateQuery(reader, null, types, ["id"], null, false, 0, 100);
        Assert.All(projected, r => Assert.Equal(["id"], ((JsonObject)r!).Select(p => p.Key)));

        var window = Rendering.TemplateQuery(reader, null, types, null, "name", false, 1, 1);
        Assert.Equal("Bob", (string)Assert.Single(window)!["name"]!);

        var reversed = Rendering.TemplateQuery(reader, null, types, null, null, true, 0, 100);
        Assert.Equal("Cara", (string)reversed[0]!["name"]!);

        Assert.Throws<JazminValidationException>(() => Rendering.TemplateQuery(reader, null, types, null, "name", true, 0, 1));
        Assert.Throws<JazminValidationException>(() => Rendering.TemplateQuery(reader, null, types, null, "missing", false, 0, 1));
    }

    // ---- documentTables + buildBoot ----

    [Fact]
    public void DocumentTables_names_the_table_and_refuses_an_unknown_tableFilter()
    {
        using var reader = JazminReader.Open(Fixture.Write(Fixture.People, Fixture.PeopleRows()));
        var opened = new List<JazminReader>();
        var tables = Rendering.DocumentTables(reader, null, null, opened);
        var main = Assert.Single(tables).Value;
        Assert.Equal(reader.TableName, main.Name);
        Assert.Equal(3, main.RowCount);
        Assert.Null(main.Scope);

        Assert.Throws<JazminValidationException>(() =>
            Rendering.DocumentTables(reader, null, new JsonObject { ["nope"] = null }, opened));
    }

    [Fact]
    public void BuildBoot_carries_the_rows_for_a_small_table()
    {
        using var reader = JazminReader.Open(Fixture.Write(Fixture.People, Fixture.PeopleRows()));
        var tables = Rendering.DocumentTables(reader, null, null, []);
        var main = tables[reader.TableName];
        var boot = Rendering.BuildBoot(reader, tables, main, []);

        Assert.Equal("print", (string)boot["mode"]!);
        Assert.Equal(3L, (long)boot["rowCount"]!);
        Assert.Equal(3, boot["rows"]!.AsArray().Count);
        Assert.Equal("Ann", (string)boot["rows"]![0]!["name"]!);
        Assert.Equal(reader.TableName, (string)boot["table"]!);
        Assert.Single(boot["tables"]!.AsArray());
    }

    // ---- the window.__jazminCall dispatch ----

    [Fact]
    public void HandleCall_answers_query_count_file_and_errors()
    {
        var data = Fixture.Document("<!doctype html><title>t</title>");
        using var reader = JazminReader.Open(data);
        var tables = Rendering.DocumentTables(reader, null, null, []);
        var main = tables[reader.TableName];

        var query = JsonNode.Parse(Rendering.HandleCall(
            "{\"type\":\"query\",\"payload\":{\"options\":{}}}", reader, tables, main, null))!;
        Assert.Equal(3, query["result"]!.AsArray().Count);

        var count = JsonNode.Parse(Rendering.HandleCall(
            "{\"type\":\"count\",\"payload\":{}}", reader, tables, main, null))!;
        Assert.Equal(3, (int)count["result"]!);

        var filtered = JsonNode.Parse(Rendering.HandleCall(
            "{\"type\":\"count\",\"payload\":{\"filter\":{\"name\":\"Ann\"}}}", reader, tables, main, null))!;
        Assert.Equal(1, (int)filtered["result"]!);

        var file = JsonNode.Parse(Rendering.HandleCall(
            "{\"type\":\"file\",\"payload\":{\"path\":\"index.html\"}}", reader, tables, main, null))!;
        Assert.StartsWith("text/html", (string)file["result"]!["type"]!);

        JazminDownload? got = null;
        var download = JsonNode.Parse(Rendering.HandleCall(
            "{\"type\":\"download\",\"payload\":{\"filename\":\"a.txt\",\"type\":\"text/plain\",\"bytes\":\"aGk=\"}}",
            reader, tables, main, d => got = d))!;
        Assert.True((bool)download["result"]!);
        Assert.Equal("a.txt", got!.Filename);
        Assert.Equal("hi", Encoding.UTF8.GetString(got.Bytes));

        var error = JsonNode.Parse(Rendering.HandleCall(
            "{\"type\":\"nope\",\"payload\":{}}", reader, tables, main, null))!;
        Assert.NotNull(error["error"]);
    }

    // ---- page settings (normalizePdf / CheckPageSettings) ----

    [Fact]
    public void CheckPageSettings_keeps_valid_settings()
    {
        var clean = JazminDocument.CheckPageSettings(JsonNode.Parse(
            "{\"format\":\"A4\",\"landscape\":true,\"scale\":1.5,\"printBackground\":false,\"preferCSSPageSize\":true,\"margin\":{\"top\":\"1cm\",\"right\":\"10mm\",\"bottom\":\"0\",\"left\":\"0.5in\"}}")!);
        Assert.Equal("A4", (string)clean["format"]!);
        Assert.Equal("1cm", (string)clean["margin"]!["top"]!);
    }

    [Theory]
    [InlineData("{\"format\":\"A9\"}", "is not one of")]
    [InlineData("{\"scale\":3}", "0.1 to 2")]
    [InlineData("{\"margin\":{\"top\":\"3\"}}", "must be a length")]
    [InlineData("{\"margin\":{\"diagonal\":\"1cm\"}}", "unknown side")]
    [InlineData("{\"wobble\":true}", "unknown setting")]
    public void CheckPageSettings_refuses_bad_settings(string json, string message)
    {
        var e = Assert.Throws<JazminValidationException>(() => JazminDocument.CheckPageSettings(JsonNode.Parse(json)!));
        Assert.Contains(message, e.Message);
    }

    // ---- the bundled window.jazmin source ----

    [Fact]
    public void The_package_embeds_the_js_src_document_api_byte_for_byte()
    {
        using var stream = typeof(JazminDocument).Assembly.GetManifestResourceStream("Jazmin.Playwright.document-api.js");
        Assert.NotNull(stream);
        using var sr = new StreamReader(stream!);
        var embedded = sr.ReadToEnd();
        Assert.Contains("export function installApi", embedded);

        var onDisk = File.ReadAllText(Path.Combine(RepoDir(), "js", "src", "document-api.js"));
        Assert.Equal(onDisk.Replace("\r\n", "\n"), embedded.Replace("\r\n", "\n"));
    }

    internal static string RepoDir()
    {
        var dir = new DirectoryInfo(AppContext.BaseDirectory);
        while (dir is not null && !File.Exists(Path.Combine(dir.FullName, "js", "src", "document-api.js")))
            dir = dir.Parent;
        Assert.NotNull(dir);
        return dir!.FullName;
    }
}

/// <summary>A system browser (Chrome, then Edge) for the end-to-end render tests, or none.</summary>
public sealed class BrowserFixture : IAsyncLifetime
{
    private IPlaywright? _playwright;
    public IBrowser? Browser { get; private set; }

    public async Task InitializeAsync()
    {
        try
        {
            _playwright = await Microsoft.Playwright.Playwright.CreateAsync();
            foreach (var channel in new[] { "chrome", "msedge" })
            {
                try
                {
                    Browser = await _playwright.Chromium.LaunchAsync(new BrowserTypeLaunchOptions { Channel = channel });
                    return;
                }
                catch (PlaywrightException) { /* try the next channel */ }
            }
        }
        catch (Exception) { /* no driver or no browser: the tests skip */ }
    }

    public async Task DisposeAsync()
    {
        if (Browser is not null) await Browser.CloseAsync();
        _playwright?.Dispose();
    }
}

public class RenderDocumentTests(BrowserFixture fixture) : IClassFixture<BrowserFixture>
{
    private const string ReadyHtml = """
        <!doctype html><html><body><script>
          const data = window.jazmin.rows();
          document.body.textContent = 'rows=' + data.length;
          window.jazmin.ready({ count: window.jazmin.rowCount, first: data.length ? data[0].name : null });
        </script></body></html>
        """;

    private const string QuietHtml = "<!doctype html><html><body>no ready() here</body></html>";

    // Exercises the live window.__jazminCall bridge (query, count, file) through the browser.
    private const string QueryHtml = """
        <!doctype html><html><body><script>
          (async () => {
            const q = await window.jazmin.query({ score: { gt: 5 } }, { orderBy: '-score' });
            const c = await window.jazmin.count({ name: 'Ann' });
            const blob = await window.jazmin.file('index.html');
            window.jazmin.ready({ names: q.map(r => r.name), ann: c, fileType: blob ? blob.type : null });
          })();
        </script></body></html>
        """;

    [SkippableFact]
    public async Task RenderPdf_returns_a_PDF_and_the_page_saw_the_data()
    {
        Skip.If(fixture.Browser is null, "no system Chrome or Edge is installed");
        JsonNode? info = null;
        var pdf = await JazminDocument.RenderPdfAsync(Fixture.Document(ReadyHtml), fixture.Browser!,
            new JazminRenderOptions { OnReady = i => info = i });
        Assert.Equal("%PDF-", Encoding.ASCII.GetString(pdf, 0, 5));
        Assert.Equal(3, (int)info!["count"]!);
        Assert.Equal("Ann", (string)info["first"]!);
    }

    [SkippableFact]
    public async Task RenderImage_returns_a_PNG()
    {
        Skip.If(fixture.Browser is null, "no system Chrome or Edge is installed");
        var png = await JazminDocument.RenderImageAsync(Fixture.Document(ReadyHtml), fixture.Browser!);
        Assert.Equal(new byte[] { 0x89, 0x50, 0x4E, 0x47 }, png[..4]); // the PNG signature
    }

    [SkippableFact]
    public async Task A_filter_limits_what_the_document_reads()
    {
        Skip.If(fixture.Browser is null, "no system Chrome or Edge is installed");
        JsonNode? info = null;
        await JazminDocument.RenderPdfAsync(Fixture.Document(ReadyHtml), fixture.Browser!,
            new JazminRenderOptions { Filter = JsonNode.Parse("{\"name\":\"Ann\"}"), OnReady = i => info = i });
        Assert.Equal(1, (int)info!["count"]!);
        Assert.Equal("Ann", (string)info["first"]!);
    }

    [SkippableFact]
    public async Task The_document_queries_counts_and_reads_files_over_the_bridge()
    {
        Skip.If(fixture.Browser is null, "no system Chrome or Edge is installed");
        JsonNode? info = null;
        await JazminDocument.RenderPdfAsync(Fixture.Document(QueryHtml), fixture.Browser!,
            new JazminRenderOptions { OnReady = i => info = i });
        Assert.Equal(["Ann", "Cara"], info!["names"]!.AsArray().Select(n => (string)n!)); // score > 5, by -score
        Assert.Equal(1, (int)info["ann"]!);
        Assert.Contains("text/html", (string)info["fileType"]!);
    }

    [SkippableFact]
    public async Task A_document_that_never_calls_ready_times_out_unless_WaitFor_is_Load()
    {
        Skip.If(fixture.Browser is null, "no system Chrome or Edge is installed");
        await Assert.ThrowsAsync<JazminValidationException>(() => JazminDocument.RenderPdfAsync(
            Fixture.Document(QuietHtml), fixture.Browser!, new JazminRenderOptions { TimeoutMs = 2000 }));

        var pdf = await JazminDocument.RenderPdfAsync(Fixture.Document(QuietHtml), fixture.Browser!,
            new JazminRenderOptions { WaitFor = JazminWaitFor.Load });
        Assert.Equal("%PDF-", Encoding.ASCII.GetString(pdf, 0, 5));
    }
}
