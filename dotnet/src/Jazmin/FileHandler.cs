// A framework-agnostic handler that answers requests for a reader's embedded files by path, with no web framework: the
// .NET companion to the JavaScript library's createFileHandler (js/src/server.js) and Python's file_handler. For
// request interception, a web view, a plain HttpListener, or Jazmin.AspNetCore's MapJazminFiles, which calls it. One
// byte range per request (206/416), ETags from each file's SHA-256 (304), 403 for a file behind a lock the reader has
// not unlocked (spec 6.8.1), and the document policy (with a sandbox by default) on the types a browser runs script in.
// Presentation/IO only: it reads what the reader's key can see, nothing more.
using System.Text;
using System.Text.RegularExpressions;

namespace Jazmin;

/// <summary>How <see cref="JazminFileHandler"/> serves files.</summary>
public sealed class JazminFileHandlerOptions
{
    /// <summary>Where the files are served from, for the document policy on pages and SVG (default <c>"'self'"</c>).</summary>
    public string Origin { get; init; } = "'self'";

    /// <summary>Add a sandbox to the policy on pages and SVG (the default), so a stored page cannot act as your site.
    /// Turn it off only for files served from an origin of their own.</summary>
    public bool Sandbox { get; init; } = true;
}

/// <summary>A request to <see cref="JazminFileHandler.Handle"/>: the method and the conditional/range headers that
/// shape the answer. Each is optional.</summary>
public sealed class JazminFileRequest
{
    /// <summary>The HTTP method (default <c>GET</c>); anything but GET or HEAD is 405.</summary>
    public string Method { get; init; } = "GET";

    /// <summary>The <c>Range</c> header, if any (one <c>bytes=</c> range is honoured; anything else serves the whole file).</summary>
    public string? Range { get; init; }

    /// <summary>The <c>If-None-Match</c> header, if any (a match on the file's ETag, or <c>*</c>, answers 304).</summary>
    public string? IfNoneMatch { get; init; }
}

/// <summary>What <see cref="JazminFileHandler.Handle"/> answers: a status, response headers (lower-case names), and the
/// body — read whole with <see cref="Body"/> or streamed block by block with <see cref="OpenStream"/>, so a large file
/// is never held whole.</summary>
public sealed class JazminFileResponse
{
    private readonly Func<byte[]> _body;
    private readonly Func<Stream>? _stream;

    internal JazminFileResponse(int status, IReadOnlyDictionary<string, string> headers, Func<byte[]>? body = null, Func<Stream>? stream = null)
    {
        Status = status;
        Headers = headers;
        _body = body ?? (static () => []);
        _stream = stream;
    }

    /// <summary>The HTTP status code.</summary>
    public int Status { get; }

    /// <summary>The response headers, with lower-case names (as the JavaScript and Python handlers give them).</summary>
    public IReadOnlyDictionary<string, string> Headers { get; }

    /// <summary>The body, read when asked for (empty for 304, 405 and a HEAD or range-not-satisfiable answer).</summary>
    public byte[] Body => _body();

    /// <summary>The body as a read-only stream, read block by block for a large file.</summary>
    public Stream OpenStream() => _stream?.Invoke() ?? new MemoryStream(_body(), writable: false);
}

/// <summary>
/// Answers requests for a reader's embedded files by path, with no web framework (the .NET companion to the JavaScript
/// <c>createFileHandler</c> and Python <c>file_handler</c>). Only files the reader's key can see are served (404
/// otherwise); a file behind a lock the reader has not unlocked is 403 (spec 6.8.1), checked live so an
/// <see cref="JazminReader.Unlock"/> on the reader is seen at once. One byte range per request (206/416), ETags from
/// the files' SHA-256 (304), and the document policy — with a sandbox by default — on pages and SVG.
/// </summary>
public sealed partial class JazminFileHandler
{
    private readonly JazminReader _reader;
    private readonly string _policy;
    private static readonly UTF8Encoding Utf8Strict = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);

    // The types a browser can run script in: served with the document policy (and a sandbox), as server.js ACTIVE.
    [GeneratedRegex(@"^(text/html|application/xhtml\+xml|image/svg\+xml|text/xml|application/xml)\b", RegexOptions.IgnoreCase)]
    private static partial Regex ActiveType();

    [GeneratedRegex(@"^bytes=(\d*)-(\d*)$")]
    private static partial Regex RangeHeader();

    /// <summary>A handler for <paramref name="reader"/>'s embedded files.</summary>
    public JazminFileHandler(JazminReader reader, JazminFileHandlerOptions? options = null)
    {
        _reader = reader ?? throw new JazminValidationException("JazminFileHandler needs a JazminReader");
        var settings = options ?? new JazminFileHandlerOptions();
        _policy = DocumentPolicy.For(reader.Package, settings.Origin) + (settings.Sandbox ? $"; {DocumentPolicy.Sandbox}" : "");
    }

    /// <summary>Answers one request for the file at <paramref name="requestPath"/> (a URL path, percent-encoded as in a
    /// URL; a query or fragment and leading slashes are dropped).</summary>
    public JazminFileResponse Handle(string requestPath, JazminFileRequest? request = null)
    {
        var req = request ?? new JazminFileRequest();
        if (!TryResolvePath(requestPath, out var path))
            return Text(400, "Bad path");

        // The file's metadata and live lock state, from the reader's key's view (reader.Files is recomputed each call,
        // so an unlock between requests is seen). Absent or not visible with this key: the same 404.
        JazminEmbeddedFile? file = null;
        foreach (var f in _reader.Files) if (f.Path == path) { file = f; break; }
        if (file is null) return Text(404, "Not found");
        if (req.Method is not ("GET" or "HEAD")) return new JazminFileResponse(405, new Dictionary<string, string> { ["allow"] = "GET, HEAD" });
        // A file behind a lock the reader has not unlocked (spec 6.8.1): 403 before any header, so nothing of it is
        // written and no byte sent. The caller can unlock the reader first. Fail closed.
        if (file.Lock is { Unlocked: false }) return Text(403, "File is locked");

        var size = file.Size;
        var etag = $"\"{file.Sha256}\"";
        var headers = new Dictionary<string, string>
        {
            ["content-type"] = string.IsNullOrEmpty(file.Type) ? "application/octet-stream" : file.Type,
            ["accept-ranges"] = "bytes",
            ["etag"] = etag,
            ["cache-control"] = "private, no-cache",
            ["x-content-type-options"] = "nosniff",
        };
        if (ActiveType().IsMatch(headers["content-type"])) headers["content-security-policy"] = _policy;
        if (req.IfNoneMatch is { } inm && inm.Split(',').Any(t => t.Trim() == etag || t.Trim() == "*"))
            return new JazminFileResponse(304, headers);

        var range = req.Range is null ? (RangeKind.None, 0L, 0L) : ParseRange(req.Range, size);
        if (range.Item1 == RangeKind.Unsatisfiable)
        {
            headers["content-range"] = $"bytes */{size}";
            return new JazminFileResponse(416, headers);
        }
        var partial = range.Item1 == RangeKind.Ok;
        var start = partial ? range.Item2 : 0;
        var end = partial ? range.Item3 : size;
        headers["content-length"] = (end - start).ToString(System.Globalization.CultureInfo.InvariantCulture);
        if (partial) headers["content-range"] = $"bytes {start}-{end - 1}/{size}";
        var status = partial ? 206 : 200;
        if (req.Method == "HEAD") return new JazminFileResponse(status, headers);
        return new JazminFileResponse(status, headers,
            () => partial ? _reader.ReadFileRange(path, start, end) : _reader.ReadFile(path),
            () => partial ? RangeStream(path, start, end) : _reader.OpenFile(path));
    }

    /// <summary>A read-only, seekable stream over bytes [start, end) of an embedded file, decoded block by block.</summary>
    private Stream RangeStream(string path, long start, long end)
    {
        var inner = _reader.OpenFile(path);
        inner.Seek(start, SeekOrigin.Begin);
        return new BoundedStream(inner, end - start);
    }

    private static JazminFileResponse Text(int status, string message) =>
        new(status, new Dictionary<string, string> { ["content-type"] = "text/plain; charset=utf-8" }, () => Encoding.UTF8.GetBytes(message));

    private enum RangeKind { None, Unsatisfiable, Ok }

    /// <summary>One byte range of a file of <paramref name="size"/> bytes, as server.js parseRange reads it: a range
    /// (Ok, [start, end)), Unsatisfiable, or None (ignore: serve the whole file), for the <c>Range</c> header.</summary>
    private static (RangeKind, long, long) ParseRange(string header, long size)
    {
        var m = RangeHeader().Match(header.Trim());
        if (!m.Success || (m.Groups[1].Value.Length == 0 && m.Groups[2].Value.Length == 0)) return (RangeKind.None, 0, 0);
        static long ParseOr(string s, long fallback) => long.TryParse(s, System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture, out var v) ? v : fallback;
        if (m.Groups[1].Value.Length == 0)
        {
            var suffix = ParseOr(m.Groups[2].Value, long.MaxValue);
            return suffix == 0 ? (RangeKind.Unsatisfiable, 0, 0) : (RangeKind.Ok, Math.Max(0, size - suffix), size);
        }
        var start = ParseOr(m.Groups[1].Value, long.MaxValue);
        var last = m.Groups[2].Value.Length == 0 ? size - 1 : Math.Min(ParseOr(m.Groups[2].Value, size - 1), size - 1);
        if (start >= size || last < start) return (RangeKind.Unsatisfiable, 0, 0);
        return (RangeKind.Ok, start, last + 1);
    }

    /// <summary>The resource path a request names: percent-decoded (as <c>decodeURIComponent</c>, which rejects a bad
    /// escape — 400), with a query or fragment and any leading slashes dropped. False when the escape is malformed.</summary>
    internal static bool TryResolvePath(string requestPath, out string path)
    {
        var raw = requestPath ?? "";
        var cut = raw.IndexOfAny(['?', '#']);
        if (cut >= 0) raw = raw[..cut];
        if (!TryDecodeComponent(raw, out var decoded)) { path = ""; return false; }
        path = decoded.TrimStart('/');
        return true;
    }

    /// <summary>Decodes percent-escapes as <c>decodeURIComponent</c> does: %XX bytes, read as UTF-8, with any literal
    /// characters between them. Returns false on a malformed escape or invalid UTF-8 (decodeURIComponent would throw).</summary>
    private static bool TryDecodeComponent(string s, out string result)
    {
        var sb = new StringBuilder(s.Length);
        var bytes = new List<byte>();
        bool Flush()
        {
            if (bytes.Count == 0) return true;
            try { sb.Append(Utf8Strict.GetString(bytes.ToArray())); }
            catch (DecoderFallbackException) { return false; }
            bytes.Clear();
            return true;
        }
        for (var i = 0; i < s.Length; i++)
        {
            var c = s[i];
            if (c == '%')
            {
                if (i + 2 >= s.Length) { result = ""; return false; }
                var hi = HexValue(s[i + 1]);
                var lo = HexValue(s[i + 2]);
                if (hi < 0 || lo < 0) { result = ""; return false; }
                bytes.Add((byte)(hi * 16 + lo));
                i += 2;
            }
            else
            {
                if (!Flush()) { result = ""; return false; }
                sb.Append(c);
            }
        }
        if (!Flush()) { result = ""; return false; }
        result = sb.ToString();
        return true;
    }

    private static int HexValue(char c) => c switch
    {
        >= '0' and <= '9' => c - '0',
        >= 'a' and <= 'f' => c - 'a' + 10,
        >= 'A' and <= 'F' => c - 'A' + 10,
        _ => -1,
    };

    /// <summary>A read-only stream that yields at most <c>length</c> bytes of an inner stream, then disposes it.</summary>
    private sealed class BoundedStream(Stream inner, long length) : Stream
    {
        private long _remaining = length;

        public override bool CanRead => true;
        public override bool CanSeek => false;
        public override bool CanWrite => false;
        public override long Length => throw new NotSupportedException();
        public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }

        public override int Read(byte[] buffer, int offset, int count)
        {
            if (_remaining <= 0) return 0;
            var n = inner.Read(buffer, offset, (int)Math.Min(count, _remaining));
            _remaining -= n;
            return n;
        }

        public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
        {
            if (_remaining <= 0) return 0;
            var n = await inner.ReadAsync(buffer[..(int)Math.Min(buffer.Length, _remaining)], cancellationToken).ConfigureAwait(false);
            _remaining -= n;
            return n;
        }

        public override void Flush() { }
        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();
        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();

        protected override void Dispose(bool disposing)
        {
            if (disposing) inner.Dispose();
            base.Dispose(disposing);
        }
    }
}
