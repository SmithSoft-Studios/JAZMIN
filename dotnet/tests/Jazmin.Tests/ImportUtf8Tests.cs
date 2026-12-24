using System.Text;
using Jazmin.Formats;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// A JSON, CSV or XML file that is read is UTF-8 text (spec 10.1, 10.2, 10.3): one with bytes that are not UTF-8 is refused,
/// wherever they stand in the buffers the file is read in. Read the usual way, each such byte becomes U+FFFD, and a
/// file saved in another encoding is imported as other text than it holds, with no error. (The shared vectors hold
/// the bytes of small files: <see cref="CsvVectorTests"/>, <see cref="XmlVectorTests"/>, <see cref="JsonVectorTests"/>.)
/// </summary>
public sealed class ImportUtf8Tests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("jazmin-utf8-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    private static readonly List<JazminColumn> Columns = [new("id", JazminType.Int) { Nullable = true }, new("a", JazminType.String) { Nullable = true }];

    /// <summary><c>Extra</c>: the rows that the head holds (an array begins with an object, so that each row has a comma before it).</summary>
    private sealed record Kind(string Extension, string Head, Func<int, string, string> Row, string Tail, string Words,
        Action<string, string, IReadOnlyList<JazminColumn>?> Import, int Extra = 0);

    private static readonly Kind[] Kinds =
    [
        new("csv", "id,a\n", (i, text) => $"{i},{text}\n", "", "CSV is not UTF-8 text",
            (input, output, columns) => JazminConvert.FromCsvFile(input, output, columns: columns)),
        new("xml", "<jazmin>", (i, text) => $"<row><id>{i}</id><a>{text}</a></row>\n", "</jazmin>\n", "XML is not UTF-8 text",
            (input, output, columns) => JazminConvert.FromXmlFile(input, output, columns: columns)),
        new("json", "[{\"id\":-1,\"a\":\"first\"}\n", (i, text) => $",{{\"id\":{i},\"a\":\"{text}\"}}\n", "]\n", "JSON is not UTF-8 text",
            (input, output, columns) => JazminConvert.FromJsonFile(input, output, columns: columns), Extra: 1),
        new("jsonl", "", (i, text) => $"{{\"id\":{i},\"a\":\"{text}\"}}\n", "", "JSON is not UTF-8 text",
            (input, output, columns) => JazminConvert.FromJsonFile(input, output, columns: columns)),
    ];

    /// <summary>The text of column <c>a</c> in the one row whose <c>id</c> is given.</summary>
    private static string? TextOf(JazminReader reader, int id) => (string?)reader.Find(Jazmin.Query.JazminFilter.Parse($"{{\"id\":{id}}}")).Single()["a"];

    private static byte[] Utf8(string text) => Encoding.UTF8.GetBytes(text);

    /// <summary>
    /// The file is read 64 KiB at a time. A character that the end of a buffer cuts is a character; cut short there, or
    /// with a byte of another encoding at any place around it, the file is refused in the library's words and no
    /// file is left: with the columns worked out (the file is read twice) and with them given (once, so rows were
    /// written before the bytes were come to).
    /// </summary>
    [Fact]
    public void ACharacterCutByTheEndOfABufferIsRead_AndAByteThatIsNotUtf8IsRefusedWhereverItStands()
    {
        const int Buffer = 1 << 16;
        var (read, refused) = (0, 0);
        foreach (var kind in Kinds)
        {
            var (input, output) = (Path.Combine(_dir, $"in.{kind.Extension}"), Path.Combine(_dir, "out.jzm"));
            foreach (var buffers in new[] { 1, 2, 5 })
            {
                // Rows up to shortly before the end of a buffer, then a row whose value reaches it.
                var before = new StringBuilder(kind.Head);
                var n = 0;
                for (; Encoding.UTF8.GetByteCount(before.ToString()) < buffers * Buffer - 2048; n++) before.Append(kind.Row(n, $"caf\u00e9 {n}"));
                var parts = kind.Row(n, "\0").Split('\0');
                var start = Utf8(before + parts[0]);
                var after = Utf8(parts[1] + kind.Row(n + 1, "last") + kind.Tail);
                byte[] Made(int at, byte[] value) =>
                    [.. start, .. Enumerable.Repeat((byte)'p', buffers * Buffer - start.Length - at), .. value, .. after];

                void Refused(byte[] data, string what)
                {
                    foreach (var columns in new[] { null, Columns })
                    {
                        File.WriteAllBytes(input, data);
                        File.Delete(output);
                        var error = Assert.Throws<JazminValidationException>(() => kind.Import(input, output, columns));
                        Assert.True(error.Message == kind.Words, $"{kind.Extension}, {buffers} buffers, {what}: {error.Message}");
                        Assert.False(File.Exists(output), $"{kind.Extension}, {what}: a file is left");
                        NotHeld(input);
                        refused++;
                    }
                }

                foreach (var character in new[] { "\u00e9", "\u20ac", "\U0001F44B" })
                {
                    var bytes = Utf8(character);
                    for (var at = 1; at < bytes.Length; at++)
                    {
                        foreach (var columns in new[] { null, Columns })
                        {
                            File.WriteAllBytes(input, Made(at, bytes));
                            File.Delete(output);
                            kind.Import(input, output, columns);
                            NotHeld(input);
                            using var reader = JazminReader.Open(File.ReadAllBytes(output));
                            Assert.Equal(n + 2 + kind.Extra, reader.RowCount);
                            var last = TextOf(reader, n)!;
                            Assert.Equal(buffers * Buffer - start.Length - at + character.Length, last.Length);
                            Assert.True(last.EndsWith("p" + character, StringComparison.Ordinal) && !last.Contains('\uFFFD'), $"{kind.Extension} {character} {at}");
                            read++;
                        }
                        Refused(Made(at, bytes[..at]), $"a character of {bytes.Length} bytes cut short after {at}");
                    }
                }
                Refused(Made(1, [0xE9]), "a byte of Latin-1 as the last of a buffer");
                Refused(Made(0, [0xE9]), "a byte of Latin-1 as the first of the next buffer");
                Refused(Made(2, [0xE9, (byte)'p']), "a byte of Latin-1 before the last of a buffer");
                Refused([.. Made(1, Utf8("pp")), 0xE9], "a byte of Latin-1 at the very end");
                Refused([.. Made(1, Utf8("pp")), 0xF0, 0x9F, 0x91], "the file ends inside a character");
                Refused([0xEF, 0xBB, 0xBF, .. Made(1, [0xE9])], "a byte of Latin-1 after a byte order mark");
            }
        }
        Assert.True(read >= 144 && refused >= 288, $"{read} read, {refused} refused");
    }

    /// <summary>The file that was read is closed: it can be opened by one that shares it with no one.</summary>
    private static void NotHeld(string path)
    {
        using var alone = new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
    }

    /// <summary>
    /// The reader of a file's text, in each way a reader is asked for text: it gives the text, and refuses bytes that
    /// are not UTF-8 in the library's words, where the platform's reader would say a
    /// <see cref="DecoderFallbackException"/> or give U+FFFD.
    /// </summary>
    [Fact]
    public void TheReaderOfAFilesTextGivesTheText_AndRefusesOtherBytes_HoweverItIsAsked()
    {
        var path = Path.Combine(_dir, "text.csv");
        const string Text = "id,a\n1,Ren\u00e9e \U0001F44B\n";
        var ways = new (string Name, Func<TextReader, string> Read)[]
        {
            ("an array", reader =>
            {
                var (text, buffer) = (new StringBuilder(), new char[5]);
                for (int read; (read = reader.Read(buffer, 1, 3)) > 0;) text.Append(buffer, 1, read);
                return text.ToString();
            }),
            ("a span", reader =>
            {
                var text = new StringBuilder();
                Span<char> buffer = stackalloc char[3];
                for (int read; (read = reader.Read(buffer)) > 0;) text.Append(buffer[..read]);
                return text.ToString();
            }),
            ("one character at a time", reader =>
            {
                var text = new StringBuilder();
                for (int next; (next = reader.Read()) >= 0;) text.Append((char)next);
                return text.ToString();
            }),
            ("a look at the next character, then it", reader =>
            {
                var text = new StringBuilder();
                for (int next; (next = reader.Peek()) >= 0;)
                {
                    Assert.Equal(next, reader.Read());
                    text.Append((char)next);
                }
                return text.ToString();
            }),
            ("to the end", reader => reader.ReadToEnd()),
            ("a line at a time", reader =>
            {
                var text = new StringBuilder();
                while (reader.ReadLine() is { } line) text.Append(line).Append('\n');
                return text.ToString();
            }),
        };
        foreach (var (name, read) in ways)
        {
            foreach (var mark in new byte[][] { [], [0xEF, 0xBB, 0xBF] })
            {
                File.WriteAllBytes(path, [.. mark, .. Utf8(Text)]);
                using (var reader = new Utf8FileText(path, "CSV")) Assert.Equal(Text, read(reader));
                NotHeld(path);
                // The same text in Latin-1, and the text cut short inside its last character.
                foreach (var bytes in new[] { Encoding.Latin1.GetBytes("id,a\n1,Ren\u00e9e\n"), Utf8(Text)[..^3] })
                {
                    File.WriteAllBytes(path, [.. mark, .. bytes]);
                    using (var reader = new Utf8FileText(path, "CSV"))
                    {
                        var error = Assert.Throws<JazminValidationException>(() => read(reader));
                        Assert.True(error.Message == "CSV is not UTF-8 text", $"{name}: {error.Message}");
                    }
                    NotHeld(path);
                }
            }
        }
        using (var reader = new Utf8FileText(path, "XML")) Assert.Equal("XML is not UTF-8 text", Assert.Throws<JazminValidationException>(reader.ReadToEnd).Message);
    }

    /// <summary>
    /// The reader of a file's bytes (a JSON array is read from bytes): it gives the bytes as they stand, and refuses
    /// bytes that are not UTF-8 in the library's words, wherever a block of the file ends and however it is asked.
    /// What it gave before it refuses is text: no byte is given that was not looked at, and no half of a character.
    /// The files are those of the three sets of vectors.
    /// </summary>
    [Fact]
    public void TheReaderOfAFilesBytesGivesTheBytes_AndRefusesBytesThatAreNotUtf8_WhereverABlockEndsAndHoweverItIsAsked()
    {
        var strict = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);
        bool IsText(ReadOnlySpan<byte> bytes)
        {
            try
            {
                strict.GetCharCount(bytes);
                return true;
            }
            catch (DecoderFallbackException)
            {
                return false;
            }
        }
        var files = new[] { "csv.json", "xml.json", "json.json" }
            .SelectMany(name => System.Text.Json.Nodes.JsonNode.Parse(File.ReadAllText(Path.Combine(ConformanceTests.Spec, "conformance", name)))!["bytes"]!.AsArray())
            .Select(entry => Convert.FromHexString((string)entry!["hex"]!)).ToList();
        // And characters of each length at the edges of UTF-8, alone, twice and between others, and with a byte less.
        foreach (var code in new[] { 0x7F, 0x80, 0x7FF, 0x800, 0xD7FF, 0xE000, 0xFFFD, 0xFFFF, 0x10000, 0x10FFFF })
        {
            var character = Utf8(char.ConvertFromUtf32(code));
            files.AddRange([character, [.. character, .. character], [(byte)'a', .. character, .. Utf8("\u00e9")], [.. Utf8("abc"), .. character], [.. Utf8("abcd"), .. character, .. character]]);
            for (var at = 0; at < character.Length; at++) files.Add([(byte)'x', .. character[..at], .. character[(at + 1)..], (byte)'y']);
            for (var length = 1; length < character.Length; length++) files.Add([.. Utf8("abcdef"), .. character[..length]]);
        }
        var ways = new (string Name, Func<Stream, MemoryStream, int, bool> Read)[]
        {
            ("an array", (stream, given, size) =>
            {
                var buffer = new byte[size + 2];
                var read = stream.Read(buffer, 1, size);
                given.Write(buffer, 1, read);
                return read > 0;
            }),
            ("a span", (stream, given, size) =>
            {
                Span<byte> buffer = stackalloc byte[size];
                var read = stream.Read(buffer);
                given.Write(buffer[..read]);
                return read > 0;
            }),
            ("memory, waited for", (stream, given, size) =>
            {
                var buffer = new byte[size];
                var read = stream.ReadAsync(buffer.AsMemory()).AsTask().GetAwaiter().GetResult();
                given.Write(buffer, 0, read);
                return read > 0;
            }),
            ("an array, waited for", (stream, given, size) =>
            {
                var buffer = new byte[size + 1];
                var read = stream.ReadAsync(buffer, 1, size).GetAwaiter().GetResult();
                given.Write(buffer, 1, read);
                return read > 0;
            }),
            ("a byte at a time", (stream, given, _) =>
            {
                var next = stream.ReadByte();
                if (next >= 0) given.WriteByte((byte)next);
                return next >= 0;
            }),
            ("copied to the end", (stream, given, size) =>
            {
                stream.CopyTo(given, size);
                return false;
            }),
        };
        var path = Path.Combine(_dir, "bytes.json");
        var (text, other) = (0, 0);
        for (var n = 0; n < files.Count; n++)
        {
            var data = files[n];
            File.WriteAllBytes(path, data);
            var expected = IsText(data);
            foreach (var block in new[] { 4, 5, 6, 7, 1 << 16 })
            {
                for (var way = 0; way < ways.Length; way++)
                {
                    var size = new[] { 1, 2, 3, 5, 64 }[(n + way + block) % 5];
                    var what = $"{Convert.ToHexString(data)}, blocks of {block}, {ways[way].Name}, {size} at a time";
                    using var given = new MemoryStream();
                    var refused = false;
                    using (var stream = new Utf8FileBytes(path, "JSON", block))
                    {
                        Assert.Equal(0, stream.Read([], 0, 0)); // asked for nothing: nothing, and it is not the end
                        try
                        {
                            while (ways[way].Read(stream, given, size)) { }
                            Assert.Equal(0, stream.Read(new byte[3], 0, 3)); // at the end it stays at the end
                        }
                        catch (JazminValidationException error)
                        {
                            Assert.True(error.Message == "JSON is not UTF-8 text", $"{what}: {error.Message}");
                            refused = true;
                        }
                    }
                    Assert.True(refused == !expected, $"{what}: {(refused ? "refused" : "given")}");
                    var got = given.ToArray();
                    if (expected) Assert.True(got.AsSpan().SequenceEqual(data), $"{what}: given {Convert.ToHexString(got)}");
                    else Assert.True(data.AsSpan().StartsWith(got) && IsText(got), $"{what}: given {Convert.ToHexString(got)} before it was refused");
                    NotHeld(path);
                }
            }
            if (expected) text++;
            else other++;
        }
        Assert.True(text >= 100 && other >= 350, $"{text} files of text, {other} of other bytes");
    }

    /// <summary>
    /// A JSON file has two faults: it is not JSON, and bytes near its end are not UTF-8. A block is held to UTF-8
    /// before anything of it is read, so a file that is read in one block is refused for its bytes, in the library's
    /// words, whatever else is wrong with it. Without the bytes it is refused for its other fault.
    /// </summary>
    [Fact]
    public void AJsonFileWithAnotherFaultTooIsRefusedForItsBytes_WhenOneBlockHoldsBoth()
    {
        var (input, output) = (Path.Combine(_dir, "two.json"), Path.Combine(_dir, "two.jzm"));
        var texts = new[] { "[{\"a\":1},{\"a\":", "{\"a\":1}\n{\"a\":", "[{\"a\":1}]x", "[{\"a\":1 \"b\":2}]", "{\"a\":1}\n{\"a\":1 \"b\":2}\n" };
        var tails = new byte[][]
        {
            [0xE9, 0x41], [0xE2, 0x41], [0xF0, 0x41, 0x42], [0xF0, 0x9F, 0x41], [0xC3, 0x41, 0x42, 0x43], [0xFF], [0x80], [0xC0], [0xC1], [0xF5], [0xF8],
            [0xE0, 0x9F], [0xED, 0xA0], [0xF0, 0x8F], [0xF4, 0x90], [0xF0, 0x90, 0x41],
        };
        foreach (var text in texts)
        {
            foreach (var columns in new[] { null, new List<JazminColumn> { new("a", JazminType.Int) { Nullable = true } } })
            {
                foreach (var tail in tails)
                {
                    File.WriteAllBytes(input, [.. Utf8(text), .. tail]);
                    var error = Assert.Throws<JazminValidationException>(() => JazminConvert.FromJsonFile(input, output, columns: columns));
                    Assert.True(error.Message == "JSON is not UTF-8 text", $"{text} then {Convert.ToHexString(tail)}: {error.Message}");
                    Assert.False(File.Exists(output), $"{text}: a file is left");
                    NotHeld(input);
                }
                // The file ends inside a character: known only at its end, so it is refused for whichever fault is come to first.
                foreach (var tail in new byte[][] { [0xE9], [0x41, 0xC3], [0xF0, 0x9F, 0x91] })
                {
                    File.WriteAllBytes(input, [.. Utf8(text), .. tail]);
                    Assert.ThrowsAny<Exception>(() => JazminConvert.FromJsonFile(input, output, columns: columns));
                    Assert.False(File.Exists(output), $"{text}: a file is left");
                    NotHeld(input);
                }
                File.WriteAllBytes(input, Utf8(text));
                var other = Assert.ThrowsAny<Exception>(() => JazminConvert.FromJsonFile(input, output, columns: columns));
                Assert.False(other.Message.Contains("UTF-8", StringComparison.Ordinal), $"{text}: {other.Message}");
                Assert.False(File.Exists(output), $"{text}: a file is left");
                NotHeld(input);
            }
        }
    }

    /// <summary>
    /// A file in UTF-16 or UTF-32 is not UTF-8, and is refused with its byte order mark as without: no encoding is
    /// found by a mark (spec 10.2). Up to 1.8.10 the mark was followed, and such a file was read.
    /// </summary>
    [Fact]
    public void AFileInUtf16OrUtf32IsRefused_WithItsByteOrderMarkAsWithout()
    {
        var encodings = new (string Name, Encoding Encoding)[]
        {
            ("UTF-16 little-endian", new UnicodeEncoding(bigEndian: false, byteOrderMark: true)),
            ("UTF-16 big-endian", new UnicodeEncoding(bigEndian: true, byteOrderMark: true)),
            ("UTF-32 little-endian", new UTF32Encoding(bigEndian: false, byteOrderMark: true)),
            ("UTF-32 big-endian", new UTF32Encoding(bigEndian: true, byteOrderMark: true)),
        };
        var refused = 0;
        foreach (var kind in Kinds)
        {
            var (input, output) = (Path.Combine(_dir, $"other.{kind.Extension}"), Path.Combine(_dir, "other.jzm"));
            foreach (var (name, encoding) in encodings)
            {
                foreach (var value in new[] { "Ann", "Ren\u00e9e \U0001F44B" })
                {
                    var text = kind.Head + kind.Row(1, value) + kind.Tail;
                    foreach (var columns in new[] { null, Columns })
                    {
                        // As File.WriteAllText writes it in the encoding: the byte order mark, then the text.
                        File.WriteAllText(input, text, encoding);
                        Assert.True(File.ReadAllBytes(input).AsSpan().StartsWith(encoding.GetPreamble()), name);
                        File.Delete(output);
                        var error = Assert.Throws<JazminValidationException>(() => kind.Import(input, output, columns));
                        Assert.True(error.Message == kind.Words, $"{kind.Extension}, {name}, {value}: {error.Message}");
                        Assert.False(File.Exists(output), $"{kind.Extension}, {name}: a file is left");
                        NotHeld(input);
                        refused++;

                        // What the guide says to do with such a file makes UTF-8 of it, which is read.
                        File.WriteAllText(input, File.ReadAllText(input));
                        kind.Import(input, output, columns);
                        using (var made = JazminReader.Open(File.ReadAllBytes(output)))
                            Assert.Equal(value, TextOf(made, 1));
                        File.Delete(output);

                        // With no mark, text outside ASCII makes bytes that no UTF-8 has: refused too, for that or
                        // for the zero bytes, whichever is come to first.
                        if (value == "Ann") continue;
                        File.WriteAllBytes(input, encoding.GetBytes(text));
                        Assert.Throws<JazminValidationException>(() => kind.Import(input, output, columns));
                        Assert.False(File.Exists(output), $"{kind.Extension}, {name} with no mark: a file is left");
                        NotHeld(input);
                        refused++;
                    }
                }
            }

            // The same text in UTF-8, with its byte order mark: read.
            File.WriteAllText(input, kind.Head + kind.Row(1, "Ren\u00e9e \U0001F44B") + kind.Tail, new UTF8Encoding(encoderShouldEmitUTF8Identifier: true));
            File.Delete(output);
            kind.Import(input, output, null);
            using var reader = JazminReader.Open(File.ReadAllBytes(output));
            Assert.Equal("Ren\u00e9e \U0001F44B", TextOf(reader, 1));
        }
        Assert.Equal(96, refused);
    }

    /// <summary>
    /// A byte order mark of UTF-8 is passed over and the text after it is held to UTF-8 as any other. (A reader that
    /// finds the mark by detection reads on with an encoding of its own, which replaces a byte that is none.)
    /// </summary>
    [Fact]
    public void AByteOrderMarkIsPassedOver_AndTheTextAfterItIsHeldToUtf8()
    {
        byte[] mark = [0xEF, 0xBB, 0xBF];
        foreach (var kind in Kinds)
        {
            var (input, output) = (Path.Combine(_dir, $"in.{kind.Extension}"), Path.Combine(_dir, "out.jzm"));
            foreach (var columns in new[] { null, Columns })
            {
                File.WriteAllBytes(input, [.. mark, .. Utf8(kind.Head + kind.Row(1, "Ren\u00e9e \U0001F44B") + kind.Tail)]);
                File.Delete(output);
                kind.Import(input, output, columns);
                using (var reader = JazminReader.Open(File.ReadAllBytes(output)))
                    Assert.Equal("Ren\u00e9e \U0001F44B", TextOf(reader, 1));

                var row = Utf8(kind.Row(1, "caf\0"));
                row[Array.IndexOf(row, (byte)0)] = 0xE9; // the text in Latin-1
                File.WriteAllBytes(input, [.. mark, .. Utf8(kind.Head), .. row, .. Utf8(kind.Tail)]);
                File.Delete(output);
                var error = Assert.Throws<JazminValidationException>(() => kind.Import(input, output, columns));
                Assert.Equal(kind.Words, error.Message);
                Assert.False(File.Exists(output));
            }
        }
    }
}
