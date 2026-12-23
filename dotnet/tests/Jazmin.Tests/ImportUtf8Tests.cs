using System.Text;
using Jazmin.Formats;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// A CSV or XML file that is read is UTF-8 text (spec 10.2, 10.3): one with bytes that are not UTF-8 is refused,
/// wherever they stand in the buffers the file is read in. Read the usual way, each such byte becomes U+FFFD, and a
/// file saved in another encoding is imported as other text than it holds, with no error. (The shared vectors hold
/// the bytes of small files: <see cref="CsvVectorTests"/>, <see cref="XmlVectorTests"/>.)
/// </summary>
public sealed class ImportUtf8Tests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("jazmin-utf8-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    private static readonly List<JazminColumn> Columns = [new("id", JazminType.Int) { Nullable = true }, new("a", JazminType.String) { Nullable = true }];

    private sealed record Kind(string Extension, string Head, Func<int, string, string> Row, string Tail, string Words,
        Action<string, string, IReadOnlyList<JazminColumn>?> Import);

    private static readonly Kind[] Kinds =
    [
        new("csv", "id,a\n", (i, text) => $"{i},{text}\n", "", "CSV is not UTF-8 text",
            (input, output, columns) => JazminConvert.FromCsvFile(input, output, columns: columns)),
        new("xml", "<jazmin>", (i, text) => $"<row><id>{i}</id><a>{text}</a></row>\n", "</jazmin>\n", "XML is not UTF-8 text",
            (input, output, columns) => JazminConvert.FromXmlFile(input, output, columns: columns)),
    ];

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
                            Assert.Equal(n + 2, reader.RowCount);
                            var last = (string)reader.Find(Jazmin.Query.JazminFilter.Parse($"{{\"id\":{n}}}")).Single()["a"]!;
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
        Assert.True(read >= 72 && refused >= 144, $"{read} read, {refused} refused");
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
                            Assert.Equal(value, made.Find((Jazmin.Query.JazminFilter?)null).Single()["a"]);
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
            Assert.Equal("Ren\u00e9e \U0001F44B", reader.Find((Jazmin.Query.JazminFilter?)null).Single()["a"]);
        }
        Assert.Equal(48, refused);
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
                    Assert.Equal("Ren\u00e9e \U0001F44B", reader.Find((Jazmin.Query.JazminFilter?)null).Single()["a"]);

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
