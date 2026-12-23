using System.Text;
using System.Text.Json.Nodes;
using Jazmin.Formats;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// Streaming CSV import (TASKS C-2): records read a buffer at a time must be exactly those of the whole text, and a file
/// imported with <see cref="JazminConvert.FromCsvFile"/> must equal <see cref="JazminConvert.FromCsv"/> of its text.
/// </summary>
public sealed class CsvStreamTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("jazmin-csv-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    /// <summary>The parser before streaming (1.1.0), on the whole text: the reference the streaming one must match.</summary>
    private static List<string?[]> ReferenceRecords(string text, char delimiter)
    {
        var records = new List<string?[]>();
        var record = new List<string?>();
        var field = new StringBuilder();
        bool quoted = false, inQuotes = false;
        void EndField()
        {
            record.Add(quoted || field.Length > 0 ? field.ToString() : null);
            field.Clear();
            quoted = false;
        }
        for (var i = 0; i < text.Length; i++)
        {
            var ch = text[i];
            if (inQuotes)
            {
                if (ch == '"')
                {
                    if (i + 1 < text.Length && text[i + 1] == '"')
                    {
                        field.Append('"');
                        i++;
                    }
                    else inQuotes = false;
                }
                else field.Append(ch);
                continue;
            }
            if (ch == '"' && field.Length == 0 && !quoted)
            {
                inQuotes = true;
                quoted = true;
            }
            else if (ch == delimiter) EndField();
            else if (ch is '\r' or '\n')
            {
                EndField();
                records.Add(record.ToArray());
                record.Clear();
                if (ch == '\r' && i + 1 < text.Length && text[i + 1] == '\n') i++;
            }
            else field.Append(ch);
        }
        if (inQuotes) throw new JazminValidationException("CSV ends inside a quoted field");
        if (field.Length > 0 || quoted || record.Count > 0)
        {
            EndField();
            records.Add(record.ToArray());
        }
        return records;
    }

    /// <summary>Hands out at most a few characters per read, so quotes and line endings fall across buffers.</summary>
    private sealed class TrickleReader(string text, Random random) : TextReader
    {
        private int _at;

        public override int Read(char[] buffer, int index, int count)
        {
            var n = Math.Min(Math.Min(count, 1 + random.Next(3)), text.Length - _at);
            text.CopyTo(_at, buffer, index, n);
            _at += n;
            return n;
        }
    }

    private static string Outcome(Func<IEnumerable<string?[]>> records)
    {
        try
        {
            return string.Join("|", records().Select(r => string.Join(",", r.Select(f => f is null ? "<null>" : $"[{f}]"))));
        }
        catch (JazminValidationException e)
        {
            return "error: " + e.Message;
        }
    }

    [Fact]
    public void RecordsReadInPieces_EqualThoseOfTheWholeText()
    {
        var random = new Random(7);
        string[] parts = ["a", "bc", " ", "\"", "\"\"", "\r", "\n", "\r\n", "é", "日本", "\"x\"\"y\"", ""];
        for (var n = 0; n < 3000; n++)
        {
            var delimiter = n % 3 == 0 ? ';' : ',';
            var text = new StringBuilder();
            for (var k = random.Next(60); k > 0; k--) text.Append(random.Next(parts.Length + 1) is var p && p == parts.Length ? delimiter.ToString() : parts[p]);
            if (random.Next(2) == 0) text.Append('"');
            var csv = text.ToString();
            var expected = Outcome(() => ReferenceRecords(csv, delimiter));
            Assert.Equal(expected, Outcome(() => CsvFormat.ReadRecords(new StringReader(csv), delimiter).ToList()));
            Assert.Equal(expected, Outcome(() => CsvFormat.ReadRecords(new TrickleReader(csv, random), delimiter).ToList()));
        }
    }

    [Fact]
    public void FromCsvFile_GivesWhatFromCsvGives()
    {
        var lines = new List<string> { "id,amount,active,label,when" };
        for (var i = 0; i < 2500; i++)
            lines.Add($"{i},{(i % 7 == 0 ? "" : (i * 1.25).ToString(System.Globalization.CultureInfo.InvariantCulture))},{i % 2 == 0},{(i % 5 == 0 ? "" : $"\"L, {i % 9}\"")},2026-10-{1 + i % 28:00}");
        var text = "﻿" + string.Join("\r\n", lines) + "\r\n";
        var csv = Path.Combine(_dir, "rows.csv");
        File.WriteAllText(csv, text, new UTF8Encoding(false));
        var output = Path.Combine(_dir, "rows.jzm");
        JazminConvert.FromCsvFile(csv, output);
        using var expected = JazminReader.Open(JazminConvert.FromCsv(text));
        using var actual = JazminReader.Open(output);
        Assert.Equal(expected.Columns.Select(c => (c.Name, c.Type, c.Nullable)), actual.Columns.Select(c => (c.Name, c.Type, c.Nullable)));
        Assert.Equal(expected.Rows().Select(r => string.Join("|", r.Values)), actual.Rows().Select(r => string.Join("|", r.Values)));
    }

    [Fact]
    public void FromCsvFile_WithColumns_ReadsEachValueAsItsType_SoACsvExportImportsBackExactly()
    {
        JazminColumn[] columns =
        [
            new("id", JazminType.Int), new("at", JazminType.DateTime), new("price", JazminType.Decimal), new("ok", JazminType.Bool),
            new("data", JazminType.Binary), new("meta", JazminType.Json), new("ratio", JazminType.Float),
        ];
        var path = Path.Combine(_dir, "typed.jzm");
        using (var writer = JazminWriter.Create(path, columns.Select(c => new JazminColumn(c.Name, c.Type) { Nullable = true }).ToList()))
        {
            for (var i = 0; i < 300; i++)
                writer.WriteValues([(long)i, i % 4 == 0 ? null : new DateTime(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddMinutes(i), $"{i}.05", i % 3 == 0,
                    new byte[] { (byte)i, 7 }, JsonNode.Parse($"{{\"i\":{i},\"tags\":[\"a\",\"b\"]}}"), i / 8.0]);
        }
        var bytes = File.ReadAllBytes(path);
        var csv = Path.Combine(_dir, "export.csv");
        File.WriteAllText(csv, JazminConvert.ToCsv(bytes));
        using var source = JazminReader.Open(bytes);
        var back = Path.Combine(_dir, "back.jzm");
        JazminConvert.FromCsvFile(csv, back, columns: source.Columns);
        using var imported = JazminReader.Open(back);
        Assert.Equal(source.Rows().Select(Text), imported.Rows().Select(Text));

        static string Text(JazminRow row) => string.Join("|", row.Values.Select(v => v switch
        {
            byte[] b => Convert.ToBase64String(b),
            JsonNode node => node.ToJsonString(),
            DateTime d => d.ToString("O"),
            _ => v?.ToString(),
        }));
    }

    [Fact]
    public void FromCsvFile_ReportsWhatIsWrong_AndLeavesNoOutput()
    {
        string File_(string text)
        {
            var path = Path.Combine(_dir, $"bad-{Guid.NewGuid():N}.csv");
            File.WriteAllText(path, text);
            return path;
        }
        var output = Path.Combine(_dir, "bad.jzm");
        Assert.Contains("CSV has no header row", Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(File_(""), output)).Message);
        Assert.Contains("CSV line 3 has more fields than the header",
            Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(File_("a,b\n1,2\n1,2,3\n"), output)).Message);
        Assert.Contains("CSV ends inside a quoted field",
            Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(File_("a,b\n\"1,2\n"), output)).Message);
        Assert.Contains("CSV column 'c' is not one of the columns given", Assert.Throws<JazminValidationException>(() =>
            JazminConvert.FromCsvFile(File_("a,c\n1,2\n"), output, columns: [new JazminColumn("a", JazminType.Int), new JazminColumn("b", JazminType.Int)])).Message);
        // A header that names a column twice: with the columns given, one of the two values would be lost without a
        // word. The first thing wrong with a header, from the left, is the one said.
        foreach (var (text, message) in new[]
        {
            ("a,b,a\n1,2,3\n", "CSV column 'a' is in the header more than once"),
            ("b,b\n", "CSV column 'b' is in the header more than once"),
            ("a,a,c\n", "CSV column 'a' is in the header more than once"),
            ("a,c,a\n", "CSV column 'c' is not one of the columns given"),
        })
        {
            Assert.Equal(message, Assert.Throws<JazminValidationException>(() =>
                JazminConvert.FromCsvFile(File_(text), output, columns: [new JazminColumn("a", JazminType.Int), new JazminColumn("b", JazminType.Int)])).Message);
        }
        // With the columns worked out, the table would have two columns of one name.
        Assert.Contains("Duplicate column 'a'", Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(File_("a,a\n1,2\n"), output)).Message);
        Assert.False(File.Exists(output));
    }

    [Fact]
    public void ACsvValueThatIsNotOfItsColumnsType_IsRefusedWithItsLineAndColumn_OnEveryWayIn()
    {
        string File_(string text)
        {
            var path = Path.Combine(_dir, $"bad-{Guid.NewGuid():N}.csv");
            File.WriteAllText(path, text);
            return path;
        }
        var output = Path.Combine(_dir, "refused.jzm");
        // With the columns worked out: a whole number that a long does not hold is not made into another number.
        const string past = "n\n1\n99999999999999999999\n";
        Assert.Equal("CSV line 3, column 'n': not a whole number that an int holds", Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsv(past)).Message);
        Assert.Equal("CSV line 3, column 'n': not a whole number that an int holds",
            Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(File_(past), output)).Message);
        // With the columns given. Each of these was taken before, or ended in an exception that is not the library's:
        // "1,5" as 15, yes as false, 30 February and a time with no zone as dates, and the rest a FormatException.
        foreach (var (type, text, wanted) in new[]
        {
            (JazminType.Int, "\"\"", "a whole number that an int holds"), (JazminType.Int, " 5", "a whole number that an int holds"),
            (JazminType.Int, "1e3", "a whole number that an int holds"), (JazminType.Float, "\"1,5\"", "a number"), (JazminType.Float, "abc", "a number"),
            (JazminType.Bool, "yes", "true or false"), (JazminType.Bool, "1", "true or false"),
            (JazminType.DateTime, "14 March 2026", "a date and time, such as 2026-03-14T22:00:00.000Z"),
            (JazminType.DateTime, "2026-03-14T22:00:00", "a date and time, such as 2026-03-14T22:00:00.000Z"),
            (JazminType.Decimal, "1e3", "a decimal, such as -12.50"), (JazminType.Binary, "!!", "bytes as Base64 text"), (JazminType.Json, "{", "JSON text"),
        })
        {
            var refused = Assert.Throws<JazminValidationException>(() =>
                JazminConvert.FromCsvFile(File_($"a,v\n1,\n2,{text}\n"), output, columns: [new JazminColumn("v", type), new JazminColumn("a", JazminType.Int)]));
            Assert.Equal($"CSV line 3, column 'v': not {wanted}", refused.Message);
            Assert.False(File.Exists(output), $"no file is left of text that was refused: {type} {text}");
        }
        // A list or an object column is not read from CSV: said by its name, at its first value.
        var list = new JazminColumn("v", JazminType.List) { Item = new JazminColumn("item", JazminType.Int) };
        Assert.Equal("CSV column 'v': a list or an object column is not read from CSV",
            Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(File_("v\n\"[1,2]\"\n"), output, columns: [list])).Message);
        Assert.False(File.Exists(output));
    }

    [Fact]
    public void WhatIsANumberOrABoolInCsv_IsSaidByOneRule_WhetherTheColumnsAreGivenOrWorkedOut()
    {
        // The forms of spec 10.2, as the regular expressions of the JavaScript library say them: the digits are 0 to 9
        // and the letters a to z, whatever else .NET calls a digit or the same letter.
        var isInt = new System.Text.RegularExpressions.Regex("^-?[0-9]+$");
        var isFloat = new System.Text.RegularExpressions.Regex(@"^-?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][-+]?[0-9]+)?$");
        var isBool = new System.Text.RegularExpressions.Regex("^([tT][rR][uU][eE]|[fF][aA][lL][sS][eE])$");
        string[] alphabet = ["0", "7", "9", "-", "+", ".", "e", "E", "t", "r", "u", "f", "a", "l", "s", "T", "R", "U", "x", " ", "\u0665", "\u017F", "\u212A", "_", ","];
        var samples = new List<string> { "", "-", ".", "1", "-1", "1.", ".5", "-.5", "1e5", "1E+5", "1e-5", "e5", "1e", "true", "FALSE", "True", "+1", "0x10", " 1", "1 ", "fal\u017Fe", "\u0661\u0662" };
        var random = new Random(7);
        for (var n = 0; n < 50_000; n++)
        {
            var text = new StringBuilder();
            for (var k = random.Next(7); k > 0; k--) text.Append(alphabet[random.Next(alphabet.Length)]);
            samples.Add(text.ToString());
        }
        var numbers = 0;
        foreach (var text in samples)
        {
            var expected = isInt.IsMatch(text) ? JazminType.Int : isFloat.IsMatch(text) ? JazminType.Float : isBool.IsMatch(text) ? JazminType.Bool : JazminType.String;
            Assert.True(TextValues.TypeOf(text) == expected, $"'{text}' is {TextValues.TypeOf(text)}, expected {expected}");
            if (expected != JazminType.String) numbers++;
            foreach (var type in new[] { JazminType.Int, JazminType.Float, JazminType.Bool })
            {
                var column = new JazminColumn("v", type);
                var one = expected == type || (type == JazminType.Float && expected == JazminType.Int) || (type == JazminType.Float && text is "NaN" or "Infinity" or "-Infinity");
                if (one && type == JazminType.Int && !long.TryParse(text, out _)) one = false; // a whole number that a long does not hold
                if (one) Assert.NotNull(TextValues.FromCsv(column, text, 0));
                else Assert.StartsWith("CSV line 2, column 'v': not ", Assert.Throws<JazminValidationException>(() => TextValues.FromCsv(column, text, 0)).Message);
            }
        }
        Assert.True(numbers > 800, $"{numbers} texts were numbers or bools");
    }

    [Fact]
    public void ADateAndTimeInCsv_IsReadAsDotNetReadsTheSameIsoText_AndNothingElseIsOne()
    {
        var random = new Random(11);
        var first = new DateTimeOffset(1, 1, 1, 0, 0, 0, TimeSpan.Zero).ToUnixTimeMilliseconds();
        var last = new DateTimeOffset(9999, 12, 31, 23, 59, 59, 999, TimeSpan.Zero).ToUnixTimeMilliseconds();
        for (var n = 0; n < 20_000; n++)
        {
            // Any day of the years 0001 to 9999 (those a DateTimeOffset holds), with a time and an offset, in each form.
            var ms = random.NextInt64(first, last + 1);
            var at = DateTimeOffset.FromUnixTimeMilliseconds(ms);
            var iso = at.ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", System.Globalization.CultureInfo.InvariantCulture);
            var (date, time) = (iso[..10], iso[11..23]);
            Assert.Equal(ms, TextValues.DateTimeMs(iso));
            Assert.Equal(ms - at.Millisecond, TextValues.DateTimeMs($"{date}T{time[..8]}Z"));
            Assert.Equal(ms - at.Millisecond - at.Second * 1000, TextValues.DateTimeMs($"{date}T{time[..5]}Z"));
            Assert.Equal(new DateTimeOffset(at.Year, at.Month, at.Day, 0, 0, 0, TimeSpan.Zero).ToUnixTimeMilliseconds(), TextValues.DateTimeMs(date));
            Assert.Equal(new DateTimeOffset(at.Year, at.Month, 1, 0, 0, 0, TimeSpan.Zero).ToUnixTimeMilliseconds(), TextValues.DateTimeMs(date[..7]));
            var (hours, minutes, sign) = (random.Next(24), random.Next(60), random.Next(2) == 0 ? '+' : '-');
            Assert.Equal(ms - (sign == '+' ? 1 : -1) * (hours * 60 + minutes) * 60_000L, TextValues.DateTimeMs($"{date}T{time}{sign}{hours:00}:{minutes:00}"));
            // A day its month does not have.
            Assert.Null(TextValues.DateTimeMs($"{date[..8]}{DateTime.DaysInMonth(at.Year, at.Month) + 1:00}"));
        }
        // The year 0, which a DateTimeOffset does not hold: the day before the first day of the year 1 is its last.
        Assert.Equal(first - 86_400_000, TextValues.DateTimeMs("0000-12-31"));
        Assert.Equal(first - 366L * 86_400_000, TextValues.DateTimeMs("0000")); // a leap year
        Assert.Equal(first - 366L * 86_400_000 + 59L * 86_400_000, TextValues.DateTimeMs("0000-02-29"));
        foreach (var text in new[] { "", "2026-03-14T22:00:00", "2026-03-14 22:00:00Z", "2026-02-29", "14 March 2026", "2026-03-14T22:00.5Z", "2026-03-14T22:00:00.Z", "2026-03-14T22:00:00+0200", "2026-03-14Z", "+002026-03-14" })
            Assert.Null(TextValues.DateTimeMs(text));
    }

    [Fact]
    public void Base64InCsv_IsReadFromWhatAnEncoderWrites_InEitherAlphabet_AndFromNothingElse()
    {
        var random = new Random(5);
        for (var n = 0; n < 5000; n++)
        {
            var bytes = new byte[random.Next(12)];
            random.NextBytes(bytes);
            var standard = Convert.ToBase64String(bytes);
            var url = standard.Replace('+', '-').Replace('/', '_');
            foreach (var text in new[] { standard, standard.TrimEnd('='), url, url.TrimEnd('=') }) Assert.Equal(bytes, TextValues.Base64Bytes(text));
            // One character changed, added or taken away: the bytes of the text that results, or it is refused; never
            // the bytes of other text, as when a character is passed over.
            var at = random.Next(standard.Length + 1);
            var changed = "A= !\n-"[random.Next(6)];
            foreach (var text in new[] { standard[..at] + changed + standard[at..], at < standard.Length ? standard.Remove(at, 1) : standard })
            {
                if (TextValues.Base64Bytes(text) is not { } read) continue;
                var body = text.TrimEnd('=');
                Assert.Matches("^[A-Za-z0-9+/_-]*$", body);
                Assert.Equal(body.Replace('-', '+').Replace('_', '/'), Convert.ToBase64String(read).TrimEnd('='));
                Assert.True(text.Length == body.Length || text.Length % 4 == 0, text);
            }
        }
    }
}
