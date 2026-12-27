using System.Linq;
using Xunit;

namespace Jazmin.Tests;

// The public DocumentPolicy in the core Jazmin package (no Jazmin.AspNetCore here, so these prove it is reachable
// without that package). The same strings js/src/server.js documentPolicy() and Python's document_policy give.
public class DocumentPolicyTests
{
    [Fact]
    public void IsTheViewers()
    {
        Assert.Equal(
            "default-src 'none'; script-src 'unsafe-inline' blob:; style-src 'unsafe-inline' blob:; img-src blob: data:; font-src blob: data:; "
            + "media-src blob: data:; object-src blob:; frame-src blob:; worker-src blob:; connect-src blob: data:",
            DocumentPolicy.For(null));
        Assert.Equal(
            "default-src 'none'; script-src 'unsafe-inline' blob: 'wasm-unsafe-eval' https://api.example.com; style-src 'unsafe-inline' blob: https://api.example.com; "
            + "img-src blob: data: https://api.example.com; font-src blob: data: https://api.example.com; media-src blob: data: https://api.example.com; "
            + "object-src blob:; frame-src blob:; worker-src blob:; connect-src blob: data: https://api.example.com",
            DocumentPolicy.For(new JazminPackage { AllowedOrigins = ["https://api.example.com"], AllowWasm = true }));
    }

    [Fact]
    public void KeepsOnlyCleanHttpsOrigins()
    {
        // Defence in depth: even if a package reached here with origins a conformant writer refuses, the policy keeps
        // only clean https origins, so nothing widens it and no ';' injects a directive.
        var policy = DocumentPolicy.For(
            new JazminPackage
            {
                AllowedOrigins = ["https://api.example.com", "http://plain.example", "*", "evil", "https://a.example; script-src https://attacker.example *", "https://b.example"],
            },
            "'self'");
        var scriptSrc = policy.Split("; ").Where(d => d.StartsWith("script-src")).ToList();
        Assert.Single(scriptSrc);
        Assert.Equal("script-src 'unsafe-inline' blob: 'self' https://api.example.com https://b.example", scriptSrc[0]);
        Assert.DoesNotContain("http://plain.example", policy);
        Assert.DoesNotContain("attacker", policy);
        Assert.DoesNotContain(" *", policy);
    }

    [Fact]
    public void Sandbox_IsTheViewersSandboxDirective() =>
        Assert.Equal("sandbox allow-scripts allow-downloads allow-popups", DocumentPolicy.Sandbox);
}
