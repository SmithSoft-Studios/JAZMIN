using System.Diagnostics.CodeAnalysis;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Routing;

namespace Jazmin.AspNetCore;

/// <summary>The .jzm file a request reads, and how to open it (its key, password or access key).</summary>
public sealed record JazminFileSource(string Path, JazminReadOptions Options);

/// <summary>How <see cref="JazminEndpointRouteBuilderExtensions.MapJazminFiles"/> serves files.</summary>
public sealed class JazminFilesOptions
{
    /// <summary>
    /// Pages and SVG (types a browser runs script in) are served sandboxed (default), so a stored page cannot act as
    /// your site. Turn it off only for files served from an origin of their own.
    /// </summary>
    public bool Sandbox { get; set; } = true;

    /// <summary>Where the files are served from, for the document policy (default: the same origin, "'self'").</summary>
    public string Origin { get; set; } = "'self'";

    /// <summary>The Cache-Control header (default "private, no-cache": the browser checks the ETag each time).</summary>
    public string CacheControl { get; set; } = "private, no-cache";
}

/// <summary>ASP.NET Core endpoints for JAZMIN files.</summary>
public static class JazminEndpointRouteBuilderExtensions
{
    /// <summary>
    /// Serves the embedded files of .jzm files at <c>{pattern}/{path}</c> (GET and HEAD): for example
    /// <c>app.MapJazminFiles("/docs/{id}", ctx => ...)</c> serves <c>/docs/42/invoices/2026-03.pdf</c>.
    /// <paramref name="resolver"/> picks the file and the key for a request (from its route values and user), or null
    /// for 404; each request opens the file with that key, so it serves only the files that key can see.
    /// <list type="bullet">
    /// <item>Byte ranges (one per request) are read from the blocks they fall in, so videos stream and seek.</item>
    /// <item>ETags are the files' SHA-256 (304 when unchanged).</item>
    /// <item>Pages and SVG get the viewer's document policy and, by default, a sandbox.</item>
    /// <item>A key that cannot open the file (wrong, expired, revoked) answers 403.</item>
    /// </list>
    /// </summary>
    public static RouteHandlerBuilder MapJazminFiles(this IEndpointRouteBuilder endpoints, [StringSyntax("Route")] string pattern,
        Func<HttpContext, ValueTask<JazminFileSource?>> resolver, JazminFilesOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(resolver);
        var settings = options ?? new JazminFilesOptions();
        return endpoints.MapMethods($"{pattern.TrimEnd('/')}/{{**jazminPath}}", [HttpMethods.Get, HttpMethods.Head],
            (Delegate)((HttpContext context) => ServeAsync(context, resolver, settings))); // writes the response itself
    }

    // Statuses for which the response is the status alone (no headers, no body), as the previous Results.NotFound /
    // Results.StatusCode gave them: a key or file that does not fit, a locked file (spec 6.8.1), and a bad method/path.
    private static readonly HashSet<int> StatusOnly = [StatusCodes.Status400BadRequest, StatusCodes.Status403Forbidden,
        StatusCodes.Status404NotFound, StatusCodes.Status405MethodNotAllowed];

    private static async Task ServeAsync(HttpContext context, Func<HttpContext, ValueTask<JazminFileSource?>> resolver, JazminFilesOptions settings)
    {
        var path = context.Request.RouteValues["jazminPath"] as string;
        if (string.IsNullOrEmpty(path) || await resolver(context) is not { } source)
        {
            context.Response.StatusCode = StatusCodes.Status404NotFound;
            return;
        }
        JazminReader reader;
        try
        {
            reader = await JazminReader.OpenAsync(source.Path, source.Options, context.RequestAborted);
        }
        catch (JazminKeyException)
        {
            context.Response.StatusCode = StatusCodes.Status403Forbidden;
            return;
        }
        catch (IOException e) when (e is FileNotFoundException or DirectoryNotFoundException)
        {
            context.Response.StatusCode = StatusCodes.Status404NotFound;
            return;
        }
        context.Response.RegisterForDispose(reader);

        // The framework-agnostic core handler decides status, headers, ranges, ETags, the policy and the locked-file
        // 403; this endpoint only writes its answer. The route value is already URL-decoded, so it is re-encoded for the
        // handler, which decodes it back (the handler also serves raw hosts, where the path is still encoded).
        var handler = new JazminFileHandler(reader, new JazminFileHandlerOptions { Origin = settings.Origin, Sandbox = settings.Sandbox });
        var encoded = string.Join('/', path.Split('/').Select(Uri.EscapeDataString));
        var response = handler.Handle(encoded, new JazminFileRequest
        {
            Method = context.Request.Method,
            Range = context.Request.Headers.Range.Count > 0 ? context.Request.Headers.Range.ToString() : null,
            IfNoneMatch = context.Request.Headers.IfNoneMatch.Count > 0 ? context.Request.Headers.IfNoneMatch.ToString() : null,
        });

        if (StatusOnly.Contains(response.Status))
        {
            context.Response.StatusCode = response.Status;
            return;
        }
        context.Response.StatusCode = response.Status;
        foreach (var header in response.Headers)
            context.Response.Headers[header.Key] = string.Equals(header.Key, "cache-control", StringComparison.OrdinalIgnoreCase)
                ? settings.CacheControl : header.Value;

        if (response.Status is not (StatusCodes.Status200OK or StatusCodes.Status206PartialContent) || HttpMethods.IsHead(context.Request.Method))
            return; // 304 and 416, and every HEAD: headers only, no body (Content-Length already set)
        await using var stream = response.OpenStream();
        await stream.CopyToAsync(context.Response.Body, context.RequestAborted);
    }
}
