using System.Text;
using System.Text.Json.Nodes;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// The framework-agnostic file handler in core Jazmin (JazminFileHandler): embedded files served by path, with byte
/// ranges (206/416), ETags (304), HEAD, the document policy and sandbox on pages and SVG, and a 403 for a file behind
/// a lock the reader has not unlocked (spec 6.8.1). Mirrors js/test/server.test.js's createFileHandler cases.
/// </summary>
public sealed class FileHandlerTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("jazmin-filehandler-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    private (JazminReader Reader, byte[] Big) FilesFile()
    {
        var key = JazminKey.Generate();
        var big = new byte[600_000];
        for (var i = 0; i < big.Length; i++) big[i] = (byte)((i * 31 + 7) & 255);
        var path = Path.Combine(_dir, $"files-{Guid.NewGuid():N}.jzm");
        using (var writer = JazminWriter.Create(path, [new JazminColumn("n", JazminType.Int)], new JazminWriteOptions
        {
            Key = key,
            Files =
            [
                new JazminFileInput("index.html", Encoding.UTF8.GetBytes("<!doctype html><p>Page</p>")),
                new JazminFileInput("media/big file.bin", big),
                new JazminFileInput("img/logo.svg", Encoding.UTF8.GetBytes("<svg xmlns=\"http://www.w3.org/2000/svg\"/>")),
            ],
            Package = new JazminPackage { Entry = "index.html", AllowedOrigins = ["https://fonts.example.com"] },
        }))
            writer.WriteValues([1L]);
        return (JazminReader.Open(path, new JazminReadOptions { Key = key }), big);
    }

    private JazminReader LockedFile()
    {
        var owner = JazminKey.Generate();
        var access = owner.CreateAccessKey();
        var path = Path.Combine(_dir, $"locked-{Guid.NewGuid():N}.jzm");
        using (var writer = JazminWriter.Create(path, [new JazminColumn("id", JazminType.Int), new JazminColumn("group", JazminType.String)],
                   new JazminWriteOptions
                   {
                       Key = owner,
                       Access = new JazminAccessOptions { PartitionBy = "group", Grants = [new JazminGrant(access) { Rows = ["A"] }] },
                       Files =
                       [
                           new JazminFileInput("open.txt", Encoding.UTF8.GetBytes("open")) { Groups = ["A"] },
                           new JazminFileInput("secret.html", Encoding.UTF8.GetBytes("<!doctype html><p>secret</p>")) { Groups = ["A"], Lock = "pw" },
                       ],
                       Locks = new Dictionary<string, JazminLockOptions?> { ["pw"] = new() { Password = "open sesame", Iterations = 1000 } },
                       Package = new JazminPackage { Entry = "open.txt" },
                   }))
            writer.WriteValues([1L, "A"]);
        return JazminReader.Open(path, new JazminReadOptions { AccessKey = access });
    }

    private static byte[] Stream(JazminFileResponse response)
    {
        using var stream = response.OpenStream();
        using var memory = new MemoryStream();
        stream.CopyTo(memory);
        return memory.ToArray();
    }

    [Fact]
    public void FilesServedByPath_WholeOrAByteRange_WithETagsTypesAndThePolicy()
    {
        var (reader, big) = FilesFile();
        using var _ = reader;
        var handle = new JazminFileHandler(reader);

        var whole = handle.Handle("/media/big%20file.bin");
        Assert.Equal(200, whole.Status);
        Assert.Equal(big, whole.Body);
        Assert.Equal(big, Stream(whole));
        var sha = reader.Files.Single(f => f.Path == "media/big file.bin").Sha256;
        Assert.Equal("application/octet-stream", whole.Headers["content-type"]);
        Assert.Equal("600000", whole.Headers["content-length"]);
        Assert.Equal($"\"{sha}\"", whole.Headers["etag"]);
        Assert.Equal("bytes", whole.Headers["accept-ranges"]);
        Assert.Equal("nosniff", whole.Headers["x-content-type-options"]);
        Assert.Equal("private, no-cache", whole.Headers["cache-control"]);
        Assert.False(whole.Headers.ContainsKey("content-security-policy"));

        foreach (var (range, start, end) in new (string, int, int)[]
                 {
                     ("bytes=0-99", 0, 100), ("bytes=262100-262299", 262100, 262300), ("bytes=599900-", 599900, 600000),
                     ("bytes=-50", 599950, 600000), ("bytes=10-9999999", 10, 600000),
                 })
        {
            var part = handle.Handle("media/big file.bin", new JazminFileRequest { Range = range });
            Assert.Equal(206, part.Status);
            Assert.Equal($"bytes {start}-{end - 1}/600000", part.Headers["content-range"]);
            Assert.Equal((end - start).ToString(), part.Headers["content-length"]);
            Assert.Equal(big[start..end], part.Body);
            Assert.Equal(big[start..end], Stream(part));
        }

        var beyond = handle.Handle("media/big file.bin", new JazminFileRequest { Range = "bytes=600000-" });
        Assert.Equal(416, beyond.Status);
        Assert.Equal("bytes */600000", beyond.Headers["content-range"]);
        Assert.Equal(200, handle.Handle("media/big file.bin", new JazminFileRequest { Range = "bytes=0-1,5-6" }).Status); // several ranges: the whole file
        Assert.Equal(304, handle.Handle("media/big file.bin", new JazminFileRequest { IfNoneMatch = $"\"{sha}\"" }).Status);

        var head = handle.Handle("media/big file.bin", new JazminFileRequest { Method = "HEAD" });
        Assert.Equal(200, head.Status);
        Assert.Equal("600000", head.Headers["content-length"]);
        Assert.Empty(head.Body);

        Assert.Equal(404, handle.Handle("nope.txt").Status);
        Assert.Equal(405, handle.Handle("index.html", new JazminFileRequest { Method = "POST" }).Status);
        Assert.Equal(400, handle.Handle("%E0%A4%A").Status);

        foreach (var page in new[] { "index.html", "img/logo.svg" })
        {
            var policy = handle.Handle(page).Headers["content-security-policy"];
            Assert.Contains("default-src 'none'", policy);
            Assert.Contains("font-src blob: data: 'self' https://fonts.example.com", policy);
            Assert.Contains("sandbox allow-scripts", policy);
        }
        var noSandbox = new JazminFileHandler(reader, new JazminFileHandlerOptions { Sandbox = false });
        Assert.DoesNotContain("sandbox", noSandbox.Handle("index.html").Headers["content-security-policy"]);
    }

    [Fact]
    public void AnAccessKey_IsServedOnlyTheFilesItCanSee()
    {
        var keys = JsonNode.Parse(File.ReadAllText(Path.Combine(Fuzzing.Fixtures, "keys.json")))!;
        var bob = JazminAccessKey.Parse((string)keys["bob"]!);
        using var reader = JazminReader.Open(Path.Combine(Fuzzing.Fixtures, "js-files-access.jzm"),
            new JazminReadOptions { AccessKey = bob, CheckClockRollback = false });
        var handle = new JazminFileHandler(reader);
        Assert.Equal(200, handle.Handle("docs/za.bin").Status);
        Assert.Equal(404, handle.Handle("docs/shared.bin").Status); // another key's file
    }

    [Fact]
    public void AFileBehindALockTheReaderHasNotUnlocked_Is403_BeforeAnyHeaderOrByte()
    {
        using var reader = LockedFile();
        var handle = new JazminFileHandler(reader);

        var get = handle.Handle("secret.html");
        Assert.Equal(403, get.Status);
        Assert.False(get.Headers.ContainsKey("etag"));
        Assert.False(get.Headers.ContainsKey("content-security-policy"));
        Assert.Equal("File is locked", Encoding.UTF8.GetString(get.Body));
        Assert.Equal(403, handle.Handle("secret.html", new JazminFileRequest { Method = "HEAD" }).Status);
        Assert.Equal(200, handle.Handle("open.txt").Status); // an open file beside it is served as usual

        // Once the reader unlocks the lock, the same handler serves the file (the lock state is read live).
        reader.Unlock("pw", password: "open sesame");
        Assert.Equal(200, handle.Handle("secret.html").Status);
    }
}
