using Jazmin.Query;
using Xunit;
using Xunit.Abstractions;

namespace Jazmin.Tests;

/// <summary>
/// A file with no key stores every section as it is. A section whose envelope says it is encrypted is damage there: a
/// format error wherever the section is read, as Verify says, and never a key error, which sends the reader looking
/// for a key that does not exist (spec 11; issue #344). Mirrors js/test/section-marked-encrypted.test.js.
/// </summary>
public class SectionMarkedEncryptedTests(ITestOutputHelper output)
{
    private const int Flags = 4; // the file's flags in the preamble: bit 0 there says the file has a key

    private static byte[] Fixture(string name) => File.ReadAllBytes(Path.Combine(Fuzzing.Fixtures, name));

    private static string Marked(string sectionId) => $"Section '{sectionId}' is marked as encrypted but the file is not";

    /// <summary>Everything in a file read: the first error, or null.</summary>
    private static Exception? ReadAll(byte[] bytes)
    {
        try
        {
            using var first = JazminReader.Open(bytes);
            IReadOnlyList<string?> names = first.Tables.Count > 0 ? first.Tables : [null];
            foreach (var name in names)
            {
                using var reader = name is null ? JazminReader.Open(bytes) : JazminReader.Open(bytes, new JazminReadOptions { Table = name });
                object? least = null;
                var column = reader.Columns[0].Name;
                foreach (var row in reader.Rows()) least ??= row[column];
                if (least is null) continue;
                foreach (var row in reader.Find(JazminFilter.Gte(column, least), new JazminQueryOptions { Limit = 3 })) Assert.NotNull(row);
            }
            return null;
        }
        catch (Exception error)
        {
            return error;
        }
    }

    [Fact]
    public void TheFirstChunkOfAFileWithNoKey_MarkedAsEncrypted_IsAFormatErrorThatNamesTheSection()
    {
        var bytes = Fixture("damaged/section-marked-encrypted.jzm");
        var good = Fixture("js-tables.jzm");
        Assert.Equal([65], Enumerable.Range(0, good.Length).Where(i => bytes[i] != good[i]));
        Assert.Equal(1, bytes[65] ^ good[65]);
        const string section = "0/chunk/0/*";

        using (var reader = JazminReader.Open(bytes))
        {
            Assert.Equal(Marked(section), Assert.Throws<JazminFormatException>(() => reader.Rows().Count()).Message);
            Assert.Equal(Marked(section), Assert.Throws<JazminFormatException>(() => reader.Find(JazminFilter.Eq("id", 1L)).Count()).Message);
            Assert.Equal(Marked(section), Assert.Throws<JazminFormatException>(() => reader.Get(0)).Message);
            // The check of the whole file names the same section, in its own words.
            Assert.Equal($"Section '{section}' has an invalid envelope", Assert.Throws<JazminFormatException>(() => reader.Verify()).Message);
        }

        // From a path, as from bytes.
        var folder = Directory.CreateTempSubdirectory("jazmin-marked-").FullName;
        try
        {
            var file = Path.Combine(folder, "marked.jzm");
            File.WriteAllBytes(file, bytes);
            using var reader = JazminReader.Open(file);
            Assert.Equal(Marked(section), Assert.Throws<JazminFormatException>(() => reader.Rows().Count()).Message);
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }

        // The other table of the file is not damaged, and reads.
        using var countries = JazminReader.Open(bytes, new JazminReadOptions { Table = "countries" });
        Assert.Equal(5, countries.Rows().Count());
    }

    // The lowest bit of every byte of a file in turn. In an envelope that bit is the mark; elsewhere the change is
    // other damage, or none that reading meets. Whatever it is, a file whose flags say it has no key never asks for
    // one. The sections found are the ones the JavaScript test finds, at the same bytes.
    [Theory]
    [InlineData("js-tables.jzm", 16)]
    [InlineData("js-plain.jzm", 13)]
    [InlineData("js-nested.jzm", 6)]
    public void WithOneBitChangedAnywhere_ReadingNeverAsksForAKeyTheFileDoesNotHave(string name, int sections)
    {
        var good = Fixture(name);
        Assert.Equal(0, good[Flags] & 1);
        Assert.Null(ReadAll(good));
        var (read, other) = (0, 0);
        var marked = new List<string>();
        for (var at = 0; at < good.Length; at++)
        {
            var bytes = (byte[])good.Clone();
            bytes[at] ^= 1;
            var error = ReadAll(bytes);
            if (error is null)
            {
                read++;
                continue;
            }
            Assert.True(error is JazminException, $"byte {at}: {error}");
            if (at == Flags)
            {
                // The file itself now says it has a key: here, and only here, one is asked for.
                Assert.IsType<JazminKeyException>(error);
                Assert.Contains("This file is encrypted - supply a key or password", error.Message);
                continue;
            }
            Assert.False(error is JazminKeyException, $"byte {at}: {error.Message}");
            if (error.Message.EndsWith(" is marked as encrypted but the file is not", StringComparison.Ordinal))
            {
                Assert.IsType<JazminFormatException>(error);
                marked.Add($"{error.Message.Split('\'')[1]} at {at}");
            }
            else
            {
                other++;
            }
        }
        output.WriteLine($"{name}: {good.Length} bytes; read {read}, marked as encrypted {marked.Count} ({string.Join(", ", marked)}), other damage {other}");
        Assert.Contains(marked, id => id.StartsWith("header at ", StringComparison.Ordinal));
        Assert.Contains(marked, id => id.StartsWith("0/chunk/0/", StringComparison.Ordinal));
        Assert.Equal(sections, marked.Count);
    }
}
