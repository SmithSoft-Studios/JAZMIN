using Jazmin.Query;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// The typed multi-table one-shot write (<see cref="JazminConvert.SerializeObjects"/> and the matching
/// <see cref="JazminSerializer.Serialize(System.IO.Stream, System.Collections.Generic.IReadOnlyDictionary{string, object})"/>):
/// several named tables written to one file in one call, mirroring Python <c>write(file, rows={...})</c> and
/// JavaScript <c>write(target, {table: rows})</c>. Pure ergonomics over the low-level multi-table writer; the single-table
/// <see cref="JazminConvert.SerializeObject"/> is untouched (its own tests still pass).
/// </summary>
public class MultiTableWriteTests
{
    public sealed class Printer
    {
        public int Id { get; set; }
        public string Name { get; set; } = "";
        public bool Color { get; set; }
    }

    public sealed class Job
    {
        public int Id { get; set; }
        public int PrinterId { get; set; }
        public int Pages { get; set; }
    }

    private static readonly List<Printer> Printers =
    [
        new() { Id = 1, Name = "HP LaserJet", Color = false },
        new() { Id = 2, Name = "Epson EcoTank", Color = true },
    ];

    private static readonly List<Job> Jobs =
    [
        new() { Id = 10, PrinterId = 1, Pages = 3 },
        new() { Id = 11, PrinterId = 2, Pages = 1 },
        new() { Id = 12, PrinterId = 1, Pages = 8 },
    ];

    private static IReadOnlyDictionary<string, object> Both() =>
        new Dictionary<string, object> { ["printers"] = Printers, ["jobs"] = Jobs };

    [Fact]
    public void SeveralTypedTables_RoundTrip_InDeclaredOrder()
    {
        var bytes = JazminConvert.SerializeObjects(Both());

        using var reader = JazminReader.Open(bytes);
        Assert.Equal(new[] { "printers", "jobs" }, reader.Tables); // insertion order of the dictionary

        using var printers = reader.OpenTable("printers");
        using var jobs = reader.OpenTable("jobs");

        var backPrinters = printers.Rows<Printer>().ToList();
        Assert.Equal(Printers.Select(p => (p.Id, p.Name, p.Color)), backPrinters.Select(p => (p.Id, p.Name, p.Color)));

        var backJobs = jobs.Rows<Job>().ToList();
        Assert.Equal(Jobs.Select(j => (j.Id, j.PrinterId, j.Pages)), backJobs.Select(j => (j.Id, j.PrinterId, j.Pages)));

        // A typed Query<T> over one of the tables still works.
        Assert.Equal(new[] { 10, 12 }, jobs.Query<Job>(j => j.PrinterId == 1).Select(j => j.Id).OrderBy(id => id).ToArray());
    }

    [Fact]
    public void TypedAndUntypedTables_InTheSameCall()
    {
        var events = new List<Dictionary<string, object?>>
        {
            new() { ["at"] = "2026-01-01", ["code"] = 200L },
            new() { ["at"] = "2026-01-02", ["code"] = 500L },
        };
        var bytes = JazminConvert.SerializeObjects(new Dictionary<string, object>
        {
            ["printers"] = Printers,       // typed rows
            ["events"] = events,           // untyped dictionary rows
        });

        using var reader = JazminReader.Open(bytes);
        Assert.Equal(new[] { "printers", "events" }, reader.Tables);

        using var printers = reader.OpenTable("printers");
        Assert.Equal(2, printers.Rows<Printer>().Count());

        using var eventsTable = reader.OpenTable("events");
        var rows = eventsTable.Find((JazminFilter?)null).ToList();
        Assert.Equal(new[] { "at", "code" }, eventsTable.Columns.Select(c => c.Name).ToArray());
        Assert.Equal(new object?[] { "2026-01-01", 200L }, new[] { rows[0]["at"], rows[0]["code"] });
        Assert.Equal(new object?[] { "2026-01-02", 500L }, new[] { rows[1]["at"], rows[1]["code"] });
    }

    [Fact]
    public void EmptyTypedCollection_StillDeclaresItsColumns()
    {
        var bytes = JazminConvert.SerializeObjects(new Dictionary<string, object>
        {
            ["printers"] = new List<Printer>(), // no rows, but the table and its columns are still written
            ["jobs"] = Jobs,
        });

        using var reader = JazminReader.Open(bytes);
        Assert.Equal(new[] { "printers", "jobs" }, reader.Tables);

        using var printers = reader.OpenTable("printers");
        Assert.Equal(new[] { "Id", "Name", "Color" }, printers.Columns.Select(c => c.Name).ToArray());
        Assert.Empty(printers.Rows<Printer>());

        using var jobs = reader.OpenTable("jobs");
        Assert.Equal(3, jobs.Rows<Job>().Count());
    }

    [Fact]
    public void FileWidePassword_AppliesToEveryTable()
    {
        var settings = new JazminSerializerSettings { Password = "s3cret", KdfIterations = 1000 };
        var bytes = JazminConvert.SerializeObjects(Both(), settings);

        // No/wrong password cannot open any table of the file.
        Assert.Throws<JazminKeyException>(() => JazminReader.Open(bytes, new JazminReadOptions { Password = "wrong" }));

        using var reader = JazminReader.Open(bytes, settings.ToReadOptions());
        using var printers = reader.OpenTable("printers");
        using var jobs = reader.OpenTable("jobs");
        Assert.Equal(2, printers.Rows<Printer>().Count());
        Assert.Equal(3, jobs.Rows<Job>().Count());
    }

    [Fact]
    public void FileWideIndex_AppliesToTablesThatHaveTheColumn()
    {
        var settings = new JazminSerializerSettings { Indexes = new() { ["Id"] = [JazminIndexKind.Sorted] } };
        var bytes = JazminConvert.SerializeObjects(Both(), settings);

        using var reader = JazminReader.Open(bytes);
        using var printers = reader.OpenTable("printers");
        using var jobs = reader.OpenTable("jobs");
        Assert.Contains(("Id", JazminIndexKind.Sorted), printers.Indexes);
        Assert.Contains(("Id", JazminIndexKind.Sorted), jobs.Indexes);

        // A name in no table is a mistake, as it is for the single-table write.
        var bad = new JazminSerializerSettings { Indexes = new() { ["Nope"] = [JazminIndexKind.Sorted] } };
        Assert.Throws<JazminValidationException>(() => JazminConvert.SerializeObjects(Both(), bad));
    }

    [Fact]
    public void SameStructureAsTheLowLevelWriterByHand()
    {
        // JAZMIN files are not byte-identical across writes (each gets a random file id, spec 6.1), so this proves the
        // convenience is a thin wrapper by building the same file by hand with the low-level multi-table writer and the
        // same TypeMap, then comparing the decoded structure: table order, columns (name/type/nullable/indexes), rows.
        var settings = new JazminSerializerSettings();
        var pMap = TypeMap.For(typeof(Printer), settings);
        var jMap = TypeMap.For(typeof(Job), settings);

        using var stream = new MemoryStream();
        var options = settings.ToWriteOptions();
        options.Tables = [new JazminTable("printers", pMap.Columns), new JazminTable("jobs", jMap.Columns)];
        using (var writer = new JazminWriter(stream, options, leaveOpen: true))
        {
            foreach (var p in Printers) writer.WriteValues(pMap.ToValues(p, settings));
            writer.StartTable("jobs");
            foreach (var j in Jobs) writer.WriteValues(jMap.ToValues(j, settings));
            writer.Finish();
        }
        var byHand = stream.ToArray();

        var wrapper = JazminConvert.SerializeObjects(Both(), settings);

        Assert.Equal(Structure(byHand), Structure(wrapper));
    }

    /// <summary>Every table's name, columns (name, type, nullable, indexes) and rows (name/value pairs), as text.</summary>
    private static string Structure(byte[] file)
    {
        using var root = JazminReader.Open(file);
        var sb = new System.Text.StringBuilder();
        foreach (var name in root.Tables)
        {
            using var t = root.OpenTable(name);
            sb.Append("TABLE ").Append(name).Append('\n');
            foreach (var c in t.Columns)
                sb.Append("  COL ").Append(c.Name).Append(':').Append(c.Type).Append(c.Nullable ? '?' : '!')
                    .Append(" idx=").Append(string.Join(",", c.Indexes)).Append('\n');
            foreach (var row in t.Find((JazminFilter?)null))
                sb.Append("  ROW ").Append(string.Join(", ", row.Select(p => $"{p.Key}={p.Value}"))).Append('\n');
        }
        return sb.ToString();
    }

    [Fact]
    public void SerializeToPath_WritesAReadableFile()
    {
        var path = Path.Combine(Path.GetTempPath(), $"jazmin-multitable-{Guid.NewGuid():N}.jzm");
        try
        {
            new JazminSerializer().Serialize(path, Both());
            using var reader = JazminReader.Open(path);
            Assert.Equal(new[] { "printers", "jobs" }, reader.Tables);
            using var printers = reader.OpenTable("printers");
            using var jobs = reader.OpenTable("jobs");
            Assert.Equal(2, printers.Rows<Printer>().Count());
            Assert.Equal(3, jobs.Rows<Job>().Count());
        }
        finally
        {
            File.Delete(path);
        }
    }
}
