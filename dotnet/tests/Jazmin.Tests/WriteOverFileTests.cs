using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// A new file written to a path where a file is (TASKS H-101). The new one is written beside the file that is there and
/// takes its place when it is whole (spec 11): a write that is refused at a row, or that is given up, leaves the file
/// that was there as it was. Before, the path was opened first, which empties it: one bad row lost the last good file.
/// Mirrors js/test/write-over-file.test.js.
/// </summary>
public sealed class WriteOverFileTests : IDisposable
{
    private static readonly JazminColumn[] Columns = [new("id", JazminType.Int), new("name", JazminType.String)];

    /// <summary>A stored file given twice: refused when the writer has its file open.</summary>
    private static readonly JazminWriteOptions Twice = new()
    {
        Files = [new JazminFileInput("a.txt", "a"u8.ToArray()), new JazminFileInput("a.txt", "b"u8.ToArray())],
    };
    private readonly string _folder = Directory.CreateTempSubdirectory("jazmin-write-over-").FullName;
    private readonly string _file;
    private readonly byte[] _was;

    public WriteOverFileTests()
    {
        _file = Path.Combine(_folder, "people.jzm");
        using (var writer = JazminWriter.Create(_file, Columns))
        {
            writer.WriteValues(1L, "Ann");
            writer.WriteValues(2L, "Bob");
        }
        _was = File.ReadAllBytes(_file);
    }

    public void Dispose() => Directory.Delete(_folder, recursive: true);

    private string[] Names(string? folder = null) => [.. Directory.EnumerateFileSystemEntries(folder ?? _folder).Select(Path.GetFileName).Order(StringComparer.Ordinal)!];

    private static List<(long, string)> Read(string path)
    {
        using var reader = JazminReader.Open(path);
        return [.. reader.Rows().Select(row => ((long)row["id"]!, (string)row["name"]!))];
    }

    /// <summary>The file that was there, byte for byte, and nothing beside it.</summary>
    private void AsItWas(params string[] others)
    {
        Assert.Equal(_was, File.ReadAllBytes(_file));
        Assert.Equal([.. others.Append("people.jzm").Order(StringComparer.Ordinal)], Names());
        Assert.Equal([(1L, "Ann"), (2L, "Bob")], Read(_file));
    }

    [Fact]
    public void A_writer_that_is_refused_at_a_row_leaves_the_file_that_was_there()
    {
        Assert.Throws<JazminValidationException>(() =>
        {
            using var writer = JazminWriter.Create(_file, Columns);
            writer.WriteValues(3L, "Cy");
            writer.WriteValues("four", "Di");
        });
        AsItWas();
    }

    [Fact]
    public void A_writer_that_is_refused_after_many_chunks_leaves_the_file_that_was_there()
    {
        Assert.Throws<JazminValidationException>(() =>
        {
            using var writer = JazminWriter.Create(_file, Columns, new JazminWriteOptions { ChunkRows = 1000 });
            for (var id = 0L; id < 20000; id++) writer.WriteValues(id, $"name {id}");
            writer.WriteValues("twenty thousand", "bad");
        });
        AsItWas();
    }

    [Fact]
    public void A_writer_that_is_given_up_leaves_the_file_that_was_there()
    {
        var writer = JazminWriter.Create(_file, Columns);
        writer.WriteValues(9L, "Ivy");
        writer.Abort();
        AsItWas();
        writer.Dispose();
        AsItWas();
    }

    [Fact]
    public void A_writer_of_tables_that_is_refused_leaves_the_file_that_was_there()
    {
        var options = new JazminWriteOptions { Tables = [new JazminTable("a", Columns), new JazminTable("b", Columns)] };
        Assert.Throws<JazminValidationException>(() =>
        {
            using var writer = JazminWriter.Create(_file, options);
            writer.WriteValues(1L, "x");
            writer.StartTable("b");
            writer.WriteValues("two", "y");
        });
        AsItWas();
    }

    [Fact]
    public void A_writer_that_is_stopped_leaves_the_file_that_was_there()
    {
        using var stop = new CancellationTokenSource();
        Assert.ThrowsAny<OperationCanceledException>(() =>
        {
            using var writer = JazminWriter.Create(_file, Columns, new JazminWriteOptions { ChunkRows = 100, CancellationToken = stop.Token });
            for (var id = 0L; id < 5000; id++)
            {
                if (id == 2500) stop.Cancel();
                writer.WriteValues(id, "x");
            }
        });
        AsItWas();
    }

    [Fact]
    public void A_writer_that_is_refused_with_its_file_open_leaves_the_file_that_was_there()
    {
        Assert.Throws<JazminValidationException>(() => JazminWriter.Create(_file, Columns, Twice));
        AsItWas();
    }

    [Fact]
    public async Task A_writer_that_is_refused_at_a_row_and_disposed_in_async_code_leaves_the_file_that_was_there()
    {
        await Assert.ThrowsAsync<JazminValidationException>(async () =>
        {
            await using var writer = JazminWriter.Create(_file, Columns);
            writer.WriteValues(3L, "Cy");
            writer.WriteValues("four", "Di");
        });
        AsItWas();
        await using (var writer = JazminWriter.Create(_file, Columns)) writer.WriteValues(3L, "Cy");
        Assert.Equal([(3L, "Cy")], Read(_file));
        Assert.Equal(["people.jzm"], Names());
    }

    [Fact]
    public void An_import_that_is_refused_at_a_row_leaves_the_file_that_was_there()
    {
        var csv = Path.Combine(_folder, "in.csv");
        var json = Path.Combine(_folder, "in.json");
        var xml = Path.Combine(_folder, "in.xml");
        File.WriteAllText(csv, "id,name\r\n5,Eve\r\nsix,Fay\r\n");
        File.WriteAllText(json, """[{"id":5,"name":"Eve"},{"id":"six","name":"Fay"}]""");
        File.WriteAllText(xml, "<rows><row><id>5</id></row><row><id>six</id></row></rows>");
        Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(csv, _file, columns: Columns));
        // The platform's error today, not the library's (TASKS H-103): the file that was there stays all the same.
        Assert.ThrowsAny<Exception>(() => JazminConvert.FromJsonFile(json, _file, columns: Columns));
        Assert.Throws<JazminValidationException>(() => JazminConvert.FromXmlFile(xml, _file, columns: Columns));
        AsItWas("in.csv", "in.json", "in.xml");
    }

    private sealed class Person
    {
        public long Id { get; set; }

        public string Name => Id == 2 ? throw new InvalidOperationException("the source of the rows failed") : $"name {Id}";
    }

    [Fact]
    public void A_serializer_whose_rows_end_in_an_error_leaves_the_file_that_was_there()
    {
        var people = new[] { new Person { Id = 1 }, new Person { Id = 2 } };
        Assert.ThrowsAny<Exception>(() => new JazminSerializer().Serialize(_file, people));
        AsItWas();
    }

    [Fact]
    public void A_write_that_is_whole_takes_the_place_of_the_file_that_was_there_and_leaves_nothing_beside_it()
    {
        using (var writer = JazminWriter.Create(_file, Columns)) writer.WriteValues(3L, "Cy");
        Assert.Equal([(3L, "Cy")], Read(_file));
        Assert.True(new FileInfo(_file).Length < _was.Length, "nothing of the longer file that was there is left");

        var csv = Path.Combine(_folder, "in.csv");
        File.WriteAllText(csv, "id,name\r\n5,Eve\r\n");
        JazminConvert.FromCsvFile(csv, _file, columns: Columns);
        Assert.Equal([(5L, "Eve")], Read(_file));
        File.Delete(csv);

        var later = JazminWriter.Create(_file, Columns);
        later.WriteValues(6L, "Fay");
        Assert.Equal([(5L, "Eve")], Read(_file)); // until the writer is finished, the file that was there is read
        later.Finish();
        Assert.Equal([(6L, "Fay")], Read(_file));
        later.Dispose();

        new JazminSerializer().Serialize(_file, new[] { new Person { Id = 7 } });
        using (var reader = JazminReader.Open(_file)) Assert.Equal(1, reader.RowCount);

        JazminFile.Append(_file, new JazminAppend { Insert = [new Dictionary<string, object?> { ["Id"] = 8L, ["Name"] = "Hal" }] });
        using (var reader = JazminReader.Open(_file)) Assert.Equal(2, reader.RowCount); // and it is appended to as any file is
        Assert.Equal(["people.jzm"], Names());
    }

    [Fact]
    public void A_file_can_be_written_again_from_its_own_rows_and_a_reader_that_had_it_open_keeps_the_rows_it_opened()
    {
        using var reader = JazminReader.Open(_file);
        using (var writer = JazminWriter.Create(_file, Columns))
        {
            foreach (var row in reader.Rows()) writer.WriteValues((long)row["id"]! * 10, ((string)row["name"]!).ToUpperInvariant());
        }
        Assert.Equal([(10L, "ANN"), (20L, "BOB")], Read(_file));
        Assert.Equal([1L, 2L], reader.Rows().Select(row => (long)row["id"]!)); // the reader reads the file it opened
        reader.Dispose();
        Assert.Equal(["people.jzm"], Names());
    }

    [Fact]
    public void Where_no_file_was_an_import_that_fails_leaves_none_and_a_write_that_is_whole_leaves_only_its_file()
    {
        var csv = Path.Combine(_folder, "in.csv");
        File.WriteAllText(csv, "id,name\r\n5,Eve\r\nsix,Fay\r\n");
        var json = Path.Combine(_folder, "in.json");
        var xml = Path.Combine(_folder, "in.xml");
        File.WriteAllText(json, """[{"id":5,"name":"Eve"},{"id":"six","name":"Fay"}]""");
        File.WriteAllText(xml, "<rows><row><id>5</id></row><row><id>six</id></row></rows>");
        var made = Path.Combine(_folder, "new.jzm");
        Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(csv, made, columns: Columns));
        Assert.ThrowsAny<Exception>(() => JazminConvert.FromJsonFile(json, made, columns: Columns));
        Assert.Throws<JazminValidationException>(() => JazminConvert.FromXmlFile(xml, made, columns: Columns));
        File.Delete(json);
        File.Delete(xml);
        Assert.Equal(["in.csv", "people.jzm"], Names());

        // A writer that is refused with its file open, and one that is stopped, leave none either.
        Assert.Throws<JazminValidationException>(() => JazminWriter.Create(made, Columns, Twice));
        using (var stop = new CancellationTokenSource())
        {
            Assert.ThrowsAny<OperationCanceledException>(() =>
            {
                using var writer = JazminWriter.Create(made, Columns, new JazminWriteOptions { ChunkRows = 100, CancellationToken = stop.Token });
                for (var id = 0L; id < 5000; id++)
                {
                    if (id == 2500) stop.Cancel();
                    writer.WriteValues(id, "x");
                }
            });
        }
        Assert.Equal(["in.csv", "people.jzm"], Names());

        // A file that holds nothing (Path.GetTempFileName makes one) is written in its place, and removed as before.
        File.WriteAllBytes(made, []);
        Assert.Throws<JazminValidationException>(() => JazminConvert.FromCsvFile(csv, made, columns: Columns));
        Assert.Equal(["in.csv", "people.jzm"], Names());

        File.WriteAllBytes(made, []);
        using (var writer = JazminWriter.Create(made, Columns)) writer.WriteValues(1L, "Ann");
        Assert.Equal([(1L, "Ann")], Read(made));
        Assert.Equal(["in.csv", "new.jzm", "people.jzm"], Names());
    }

    [Fact]
    public void The_new_file_has_the_permissions_of_the_file_that_was_there_and_is_never_open_to_more_while_it_is_written()
    {
        if (OperatingSystem.IsWindows()) return; // permissions of this kind are Unix's
        const UnixFileMode owner = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        File.SetUnixFileMode(_file, owner);
        var seen = new List<UnixFileMode>();
        using (var writer = JazminWriter.Create(_file, Columns, new JazminWriteOptions { ChunkRows = 1000 }))
        {
            for (var id = 0L; id < 5000; id++) writer.WriteValues(id, $"name {id}");
            seen.AddRange(Names().Where(name => name != "people.jzm").Select(name => File.GetUnixFileMode(Path.Combine(_folder, name))));
        }
        Assert.Equal([owner], seen); // one file beside it while it is written, for its owner alone
        Assert.Equal(owner, File.GetUnixFileMode(_file));
        Assert.Equal(5000, Read(_file).Count);

        // A file that others may read is written so again.
        const UnixFileMode all = owner | UnixFileMode.GroupRead | UnixFileMode.OtherRead;
        File.SetUnixFileMode(_file, all);
        using (var writer = JazminWriter.Create(_file, Columns)) writer.WriteValues(1L, "Ann");
        Assert.Equal(all, File.GetUnixFileMode(_file));
    }

    [Fact]
    public void Through_a_symbolic_link_the_file_the_link_names_is_replaced_and_the_link_stays()
    {
        var inner = Directory.CreateDirectory(Path.Combine(_folder, "inner")).FullName;
        var link = Path.Combine(inner, "link.jzm");
        try
        {
            File.CreateSymbolicLink(link, _file);
        }
        catch (Exception e) when (OperatingSystem.IsWindows() && e is IOException or UnauthorizedAccessException)
        {
            return; // this account may not make a symbolic link
        }
        Assert.Throws<JazminValidationException>(() =>
        {
            using var writer = JazminWriter.Create(link, Columns);
            writer.WriteValues("one", "x");
        });
        Assert.Equal(_was, File.ReadAllBytes(_file));
        using (var writer = JazminWriter.Create(link, Columns)) writer.WriteValues(3L, "Cy");
        Assert.NotNull(new FileInfo(link).LinkTarget); // the link is a link still
        Assert.Equal([(3L, "Cy")], Read(_file)); // and the file it names is the new one
        Assert.Equal(["link.jzm"], Names(inner));
        Assert.Equal(["inner", "people.jzm"], Names());
    }

    [Fact]
    public void A_file_that_may_not_be_written_to_is_not_written_over()
    {
        if (Environment.IsPrivilegedProcess && !OperatingSystem.IsWindows()) return; // the system lets root write where others may not
        File.SetAttributes(_file, File.GetAttributes(_file) | FileAttributes.ReadOnly);
        try
        {
            Assert.ThrowsAny<UnauthorizedAccessException>(() => JazminWriter.Create(_file, Columns));
            AsItWas();
        }
        finally
        {
            File.SetAttributes(_file, File.GetAttributes(_file) & ~FileAttributes.ReadOnly); // so that the folder can be cleared
        }
    }

    [Fact]
    public void In_a_folder_that_takes_no_new_file_the_file_is_written_in_its_place_as_before()
    {
        if (OperatingSystem.IsWindows() || Environment.IsPrivilegedProcess) return;
        var mode = File.GetUnixFileMode(_folder);
        File.SetUnixFileMode(_folder, UnixFileMode.UserRead | UnixFileMode.UserExecute);
        try
        {
            using (var writer = JazminWriter.Create(_file, Columns)) writer.WriteValues(3L, "Cy");
            Assert.Equal([(3L, "Cy")], Read(_file));
            Assert.Equal(["people.jzm"], Names());
        }
        finally
        {
            File.SetUnixFileMode(_folder, mode); // so that the folder can be cleared
        }
    }
}
