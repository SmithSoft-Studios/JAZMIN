namespace Jazmin;

/// <summary>
/// The Content-Security-Policy the JAZMIN viewer gives a package's document (js/viewer/viewer.js, <c>policy()</c>):
/// the package's allowed origins are its only network access, for scripts, styles, images, fonts, audio and video,
/// and requests. The same text as the JavaScript (<c>documentPolicy</c>) and Python (<c>document_policy</c>)
/// libraries for the same settings. Public so any host — Blazor, a plain <c>HttpListener</c>, a web view that
/// intercepts requests — can set the same policy, not only <c>MapJazminFiles</c> in <c>Jazmin.AspNetCore</c>.
/// </summary>
public static class DocumentPolicy
{
    /// <summary>The sandbox a page or SVG is served with by default, appended to the policy as a directive.</summary>
    public const string Sandbox = "sandbox allow-scripts allow-downloads allow-popups";

    /// <summary>
    /// The policy for a document's <paramref name="package"/> (a reader's <see cref="JazminReader.Package"/>, or null).
    /// <paramref name="self"/> names where the package's own files are served from (an origin, or <c>"'self'"</c>);
    /// it, then the package's allowed origins, are the only network access the policy grants.
    /// </summary>
    public static string For(JazminPackage? package, string? self = null)
    {
        // Keep only clean https origins (spec 6.8). The reader already drops anything else; the policy is built here
        // too, so a stray entry (http, a bare word, '*', or a ';' that would inject a directive) never reaches it.
        static bool IsHttpsOrigin(string o) =>
            Uri.TryCreate(o, UriKind.Absolute, out var uri) && uri.Scheme == "https" && $"{uri.Scheme}://{uri.Authority}" == o;
        var clean = (package?.AllowedOrigins ?? []).Where(IsHttpsOrigin);
        var origins = string.Join(' ', (self is null ? [] : new[] { self }).Concat(clean));
        var extra = origins.Length > 0 ? $" {origins}" : "";
        var wasm = package?.AllowWasm == true ? " 'wasm-unsafe-eval'" : "";
        return string.Join("; ",
            "default-src 'none'",
            $"script-src 'unsafe-inline' blob:{wasm}{extra}",
            $"style-src 'unsafe-inline' blob:{extra}",
            $"img-src blob: data:{extra}",
            $"font-src blob: data:{extra}",
            $"media-src blob: data:{extra}",
            "object-src blob:", "frame-src blob:", "worker-src blob:",
            $"connect-src blob: data:{extra}");
    }
}
