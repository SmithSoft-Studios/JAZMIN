using Jazmin.Formats;
using Jazmin.Query;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// Options of a query and of CSV that have no meaning are refused (TASKS H-102; spec 9.6 and 10.2). Before, a quote or
/// a line end was taken as the CSV delimiter, to write and to read, and so was half of a character; a negative limit
/// gave no rows and a negative offset was read as none, with no error. Mirrors js/test/query-and-csv-options.test.js.
/// </summary>
public sealed class QueryAndCsvOptionsTests : IDisposable
{
    private const string One = "The CSV delimiter is one character";
    private const string Meaning = "The CSV delimiter can't be a quote or a line end";
    private const string End = "The line end of CSV is \"\\r\\n\", \"\\n\" or \"\\r\"";
    private static readonly JazminColumn[] Columns = [new("id", JazminType.Int), new("name", JazminType.String)];

    /// <summary>What is no delimiter, and what the refusal says. A <c>char</c> holds one UTF-16 unit: half of a character is one.</summary>
    public static readonly TheoryData<char, string> NoDelimiter = new()
    {
        { '"', Meaning }, { '\n', Meaning }, { '\r', Meaning }, { '\uD83D', One }, { '\uDE00', One },
    };

    private readonly string _folder = Directory.CreateTempSubdirectory("jazmin-options-").FullName;
    private readonly string _file;

    public QueryAndCsvOptionsTests()
    {
        _file = Path.Combine(_folder, "rows.jzm");
        using var writer = JazminWriter.Create(_file, Columns);
        writer.WriteValues(1L, "Ann");
        writer.WriteValues(2L, "Bo,b");
        writer.WriteValues(3L, "Cy");
        writer.WriteValues(4L, "Di");
        writer.WriteValues(5L, "Ed");
    }

    public void Dispose() => Directory.Delete(_folder, recursive: true);

    private static string Csv(JazminReader reader, char delimiter, string? newline = null, JazminQueryOptions? options = null)
    {
        var output = new StringWriter();
        if (newline is null) CsvFormat.Write(output, reader.Columns, reader.Find((JazminFilter?)null, options), delimiter);
        else CsvFormat.Write(output, reader.Columns, reader.Find((JazminFilter?)null, options), delimiter, newline);
        return output.ToString();
    }

    [Theory]
    [MemberData(nameof(NoDelimiter))]
    public void CsvOutADelimiterThatIsAQuoteALineEndOrHalfACharacterIsRefused(char delimiter, string words)
    {
        using var reader = JazminReader.Open(_file);
        var output = new StringWriter();
        Assert.Equal(words, Assert.Throws<JazminValidationException>(() => CsvFormat.Write(output, reader.Columns, reader.Rows(), delimiter)).Message);
        Assert.Equal(words, Assert.Throws<JazminValidationException>(() => CsvFormat.Write(output, reader.Columns, reader.Rows(), delimiter, "\n")).Message);
        // Also where no row is written.
        Assert.Equal(words, Assert.Throws<JazminValidationException>(() => CsvFormat.Write(output, reader.Columns, [], delimiter)).Message);
        Assert.Equal("", output.ToString()); // nothing is written of what is refused
    }

    [Theory]
    [MemberData(nameof(NoDelimiter))]
    public void CsvInADelimiterThatIsAQuoteALineEndOrHalfACharacterIsRefused(char delimiter, string words)
    {
        Assert.Equal(words, Assert.Throws<JazminValidationException>(() => CsvFormat.Parse("a,b\n1,2\n", delimiter)).Message);
        // Refused when the records are asked for, before anything is read: the reader is not touched.
        var text = new Untouched();
        Assert.Equal(words, Assert.Throws<JazminValidationException>(() => CsvFormat.ReadRecords(text, delimiter)).Message);
        Assert.False(text.Read_);
        var input = Path.Combine(_folder, "in.csv");
        File.WriteAllText(input, "a,b\n1,2\n");
        var none = Path.Combine(_folder, "none.jzm");
        Assert.Equal(words, Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(input, none, delimiter: delimiter)).Message);
        Assert.False(File.Exists(none));
        // Over a file that is there, with the columns worked out and with them given: the file stays as it was.
        var was = File.ReadAllBytes(_file);
        Assert.Equal(words, Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(input, _file, delimiter: delimiter)).Message);
        JazminColumn[] given = [new("a", JazminType.Int), new("b", JazminType.Int)];
        Assert.Equal(words, Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(input, _file, delimiter: delimiter, columns: given)).Message);
        Assert.Equal(was, File.ReadAllBytes(_file));
        Assert.Equal(["in.csv", "rows.jzm"], Directory.EnumerateFileSystemEntries(_folder).Select(Path.GetFileName).Order(StringComparer.Ordinal));
    }

    /// <summary>A reader of text that says whether anything was read from it.</summary>
    private sealed class Untouched : StringReader
    {
        public Untouched() : base("a,b\n1,2\n") { }

        public bool Read_ { get; private set; }

        public override int Read(char[] buffer, int index, int count)
        {
            Read_ = true;
            return base.Read(buffer, index, count);
        }
    }

    [Fact]
    public void OneCharacterThatIsNotAQuoteOrALineEndIsADelimiterAndTheTextReadsBack()
    {
        using var reader = JazminReader.Open(_file);
        foreach (var delimiter in new[] { ',', ';', '\t', ' ', '|', '\u00a7', '\u20ac', '\0' })
        {
            var text = Csv(reader, delimiter);
            Assert.StartsWith($"id{delimiter}name\r\n1{delimiter}Ann\r\n", text);
            var back = CsvFormat.Parse(text, delimiter);
            Assert.Equal(["Ann", "Bo,b", "Cy", "Di", "Ed"], back.Rows.Select(row => (string?)row[1]));
            Assert.Equal(6, CsvFormat.ReadRecords(new StringReader(text), delimiter).Count());
        }
        Assert.Equal("id,name\n1,Ann\n", Csv(reader, ',', "\n", new JazminQueryOptions { Limit = 1 }));
        Assert.Equal("id,name\r1,Ann\r", Csv(reader, ',', "\r", new JazminQueryOptions { Limit = 1 }));
        foreach (var newline in new[] { "", "x", "\n\r", "\r\n\r\n", "\u2028" })
        {
            Assert.Equal(End, Assert.Throws<JazminValidationException>(() => Csv(reader, ',', newline)).Message);
        }
    }

    [Theory]
    [InlineData(-1)]
    [InlineData(-5)]
    [InlineData(long.MinValue)]
    public void ANegativeLimitOrOffsetIsRefusedBeforeARowIsGiven(long value)
    {
        using var reader = JazminReader.Open(_file);
        foreach (var (name, options) in new (string, Func<JazminQueryOptions>)[]
        {
            ("limit", () => new JazminQueryOptions { Limit = value }),
            ("offset", () => new JazminQueryOptions { Offset = value }),
            ("limit", () => new JazminQueryOptions { Limit = value, Reverse = true }),
            ("offset", () => new JazminQueryOptions { Offset = value, Reverse = true, Select = ["id"] }),
        })
        {
            var words = $"{name} must be a whole number that is not negative";
            // Refused when the rows are asked for, and not when the first one is: nothing is enumerated here.
            Assert.Equal(words, Assert.Throws<JazminValidationException>(() => reader.Rows(options())).Message);
            Assert.Equal(words, Assert.Throws<JazminValidationException>(() => reader.Find(JazminFilter.Gt("id", 1L), options())).Message);
            Assert.Equal(words, Assert.Throws<JazminValidationException>(() => reader.Find(JazminFilter.Eq("id", -1L), options())).Message); // where no row matches
            Assert.Equal(words, Assert.Throws<JazminValidationException>(() => reader.Find("{\"id\":{\"gt\":1}}", options())).Message);
            Assert.Equal(words, Assert.Throws<JazminValidationException>(() => reader.FindAsync((JazminFilter?)null, options())).Message);
            Assert.Equal(words, Assert.Throws<JazminValidationException>(() => reader.RowsAsync(options())).Message);
            Assert.Equal(words, Assert.Throws<JazminValidationException>(() => reader.ExportView(null, options())).Message);
            Assert.Equal(words, Assert.Throws<JazminValidationException>(() => reader.Explain(null, analyze: true, options())).Message);
        }
        Assert.Equal("offset must be a whole number that is not negative",
            Assert.Throws<JazminValidationException>(() => reader.Estimate((JazminFilter?)null, value)).Message);
    }

    [Fact]
    public void WholeNumbersFromZeroBoundTheRowsAndOneNotGivenBoundsNothing()
    {
        using var reader = JazminReader.Open(_file);
        long[] Ids(JazminQueryOptions? options = null) => [.. reader.Rows(options).Select(row => (long)row["id"]!)];
        long[] all = [1, 2, 3, 4, 5];
        Assert.Equal(all, Ids());
        Assert.Equal(all, Ids(new JazminQueryOptions()));
        Assert.Equal([], Ids(new JazminQueryOptions { Limit = 0 }));
        Assert.Equal([1, 2], Ids(new JazminQueryOptions { Limit = 2 }));
        Assert.Equal(all, Ids(new JazminQueryOptions { Limit = null }));
        Assert.Equal(all, Ids(new JazminQueryOptions { Limit = long.MaxValue }));
        Assert.Equal(all, Ids(new JazminQueryOptions { Offset = 0 }));
        Assert.Equal([4, 5], Ids(new JazminQueryOptions { Offset = 3 }));
        Assert.Equal([], Ids(new JazminQueryOptions { Offset = 99 }));
        Assert.Equal([2, 3], Ids(new JazminQueryOptions { Offset = 1, Limit = 2 }));
        Assert.Equal([4, 3], Ids(new JazminQueryOptions { Offset = 1, Limit = 2, Reverse = true }));
        Assert.Equal(5, reader.Estimate((JazminFilter?)null).Rows);
        // LINQ keeps its own meaning for a negative Skip or Take: none skipped, none taken.
        Assert.Equal(5, reader.AsQueryable<Person>().Skip(-1).Count());
        Assert.Equal(0, reader.AsQueryable<Person>().Take(-1).Count());
    }

    private sealed class Person
    {
        public long Id { get; set; }

        public string? Name { get; set; }
    }
}
