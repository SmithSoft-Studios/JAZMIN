using System.Text.Json.Nodes;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// Page-settings validation lives in core Jazmin (JazminPageSettings.Check), so it needs no Microsoft.Playwright: this
/// test project references only Jazmin and Jazmin.AspNetCore. Jazmin.Playwright's CheckPageSettings delegates here (its
/// own cases are in Jazmin.Playwright.Tests.RenderTests).
/// </summary>
public class PageSettingsTests
{
    [Fact]
    public void KeepsValidSettings()
    {
        var clean = JazminPageSettings.Check(JsonNode.Parse(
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
    public void RefusesBadSettings(string json, string message)
    {
        var e = Assert.Throws<JazminValidationException>(() => JazminPageSettings.Check(JsonNode.Parse(json)!));
        Assert.Contains(message, e.Message);
    }

    [Fact]
    public void ThePublicCheckUsesThePageSettingsLabel()
    {
        var e = Assert.Throws<JazminValidationException>(() => JazminPageSettings.Check(JsonNode.Parse("{\"wobble\":true}")!));
        Assert.StartsWith("page settings", e.Message);
    }
}
