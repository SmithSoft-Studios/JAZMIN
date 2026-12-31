using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// First-class versions (spec 11.3): Versions() lists a file's versions newest-first, and JazminReadOptions.AsOf opens
/// an earlier one. Mirrors js/test/versions.test.js and rust/jazmin/tests/versions.rs so the implementations agree.
/// </summary>
public sealed class VersionsTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("jazmin-versions-").FullName;

    public void Dispose() => Directory.Delete(_dir, true);

    private static readonly JazminColumn[] Columns =
    {
        new("id", JazminType.Int) { Nullable = false, Indexes = [JazminIndexKind.Sorted] },
        new("country", JazminType.String),
    };

    private static Dictionary<string, object?> Row(long id, string country = "ZA") => new() { ["id"] = id, ["country"] = country };

    private string Path_(string name) => System.IO.Path.Combine(_dir, name);

    private string Write(string name, IEnumerable<Dictionary<string, object?>> rows, JazminWriteOptions? options = null)
    {
        var path = Path_(name);
        using var writer = JazminWriter.Create(path, Columns, options);
        foreach (var row in rows) writer.WriteRow(row);
        return path;
    }

    /// <summary>Writes v0 and two appends, each with its own note. key/password carry to the appends too.</summary>
    private string ThreeVersions(string name, JazminKey? key = null, string? password = null)
    {
        var path = Write(name, [Row(1), Row(2)], new JazminWriteOptions { Key = key, Password = password, Note = "first" });
        JazminFile.Append(path, new JazminAppend { Key = key, Password = password, Insert = [Row(3, "KE")], Note = "added KE" });
        JazminFile.Append(path, new JazminAppend { Key = key, Password = password, Insert = [Row(4)], Note = "added ZA" });
        return path;
    }

    private static long LiveRows(JazminVersion v) => v.Rows.Sum(t => t.Rows);

    private static long[] Ids(string path, JazminReadOptions? options = null)
    {
        using var r = JazminReader.Open(path, options);
        return r.Find((Jazmin.Query.JazminFilter?)null).Select(x => (long)x["id"]!).OrderBy(x => x).ToArray();
    }

    [Fact]
    public void A_new_file_has_one_version_numbered_zero_with_its_note()
    {
        var path = Write("new.jzm", [Row(1), Row(2)], new JazminWriteOptions { Note = "the first write" });
        using var r = JazminReader.Open(path);
        var v = r.Versions();
        Assert.Single(v);
        Assert.Equal(0, v[0].Version);
        Assert.Equal("the first write", v[0].Note);
        Assert.Equal(2, LiveRows(v[0]));
    }

    [Fact]
    public void A_write_with_no_note_reports_a_null_note()
    {
        var path = Write("nonote.jzm", [Row(1)]);
        using var r = JazminReader.Open(path);
        Assert.Null(r.Versions()[0].Note);
    }

    [Fact]
    public void Appends_make_versions_newest_first_each_with_its_own_note_and_live_rows()
    {
        var path = ThreeVersions("appends.jzm");
        using var r = JazminReader.Open(path);
        var v = r.Versions();
        Assert.Equal(new[] { 2, 1, 0 }, v.Select(x => x.Version).ToArray());
        Assert.Equal(new[] { "added ZA", "added KE", "first" }, v.Select(x => x.Note).ToArray());
        Assert.Equal(new long[] { 4, 3, 2 }, v.Select(LiveRows).ToArray());
    }

    [Fact]
    public void Open_as_of_sees_only_that_version()
    {
        var path = ThreeVersions("asof.jzm");
        Assert.Equal(new long[] { 1, 2 }, Ids(path, new JazminReadOptions { AsOf = 0 }));
        Assert.Equal(new long[] { 1, 2, 3 }, Ids(path, new JazminReadOptions { AsOf = 1 }));
        Assert.Equal(new long[] { 1, 2, 3, 4 }, Ids(path, new JazminReadOptions { AsOf = 2 }));
        Assert.Equal(Ids(path), Ids(path, new JazminReadOptions { AsOf = 2 })); // the default is the newest
    }

    [Fact]
    public void A_version_past_the_newest_is_a_validation_error()
    {
        var path = ThreeVersions("past.jzm");
        Assert.Throws<JazminValidationException>(() => JazminReader.Open(path, new JazminReadOptions { AsOf = 3 }));
        Assert.Throws<JazminValidationException>(() => JazminReader.Open(path, new JazminReadOptions { AsOf = -1 }));
    }

    [Fact]
    public void Compact_collapses_the_history_to_one_version_with_its_note()
    {
        var path = ThreeVersions("compact.jzm");
        JazminFile.Compact(path, new JazminUpdate { Note = "compacted" });
        using var r = JazminReader.Open(path);
        var v = r.Versions();
        Assert.Single(v);
        Assert.Equal(0, v[0].Version);
        Assert.Equal("compacted", v[0].Note);
        Assert.Equal(4, LiveRows(v[0]));
        Assert.Throws<JazminValidationException>(() => JazminReader.Open(path, new JazminReadOptions { AsOf = 1 })); // earlier versions gone
    }

    [Fact]
    public void A_password_encrypted_file_lists_and_opens_its_versions()
    {
        const string password = "correct horse battery staple";
        var path = ThreeVersions("encrypted.jzm", password: password);
        using (var r = JazminReader.Open(path, new JazminReadOptions { Password = password }))
        {
            Assert.Equal(new[] { 2, 1, 0 }, r.Versions().Select(x => x.Version).ToArray());
        }
        Assert.Equal(new long[] { 1, 2 }, Ids(path, new JazminReadOptions { Password = password, AsOf = 0 }));
    }

    [Fact]
    public void An_access_controlled_file_lists_versions_for_the_owner_and_refuses_a_granted_key()
    {
        var owner = JazminKey.Generate();
        var bob = owner.CreateAccessKey();
        var path = Write("access.jzm", [Row(1), Row(2)],
            new JazminWriteOptions { Key = owner, Access = new JazminAccessOptions { Grants = { new JazminGrant(bob) { Columns = ["*"] } } }, Note = "first" });
        JazminFile.Append(path, new JazminAppend { Key = owner, Insert = [Row(3, "KE")], Note = "added KE" });
        using (var asOwner = JazminReader.Open(path, new JazminReadOptions { Key = owner }))
        {
            Assert.Equal(new[] { 1, 0 }, asOwner.Versions().Select(x => x.Version).ToArray());
            Assert.Equal(new[] { "added KE", "first" }, asOwner.Versions().Select(x => x.Note).ToArray());
        }
        using var asBob = JazminReader.Open(path, new JazminReadOptions { AccessKey = bob });
        Assert.Throws<JazminKeyException>(() => asBob.Versions()); // the owner's header is needed to enumerate
    }

    [Theory]
    [InlineData("js-appended.jzm")]
    [InlineData("dotnet-appended.jzm")]
    [InlineData("rust-appended.jzm")]
    public void An_old_appended_fixture_enumerates_by_the_backward_scan(string name)
    {
        // The released fixtures were written before versions existed: their headers carry no `previous`, so Versions()
        // must find the earlier version by scanning. Each is one full write (400 rows) plus one append (490 rows).
        var fixture = System.IO.Path.Combine(Fixtures, name);
        using (var r = JazminReader.Open(fixture))
        {
            var v = r.Versions();
            Assert.Equal(2, v.Count);
            Assert.Equal(new[] { 1, 0 }, v.Select(x => x.Version).ToArray());
            Assert.All(v, x => Assert.Null(x.Note)); // old files have no notes
        }
        Assert.Equal(400, Ids(fixture, new JazminReadOptions { AsOf = 0 }).Length);
        Assert.Equal(490, Ids(fixture).Length);
    }

    [Theory]
    [InlineData("js-versioned.jzm")]
    [InlineData("dotnet-versioned.jzm")]
    public void Reads_a_versioned_fixture_written_by_either_library(string name)
    {
        // js-versioned.jzm (js/scripts/make-versioned-fixtures.mjs) and dotnet-versioned.jzm (InteropTests) have the same
        // content: v0 {1,2,3}, append {4,5} "added east africa", append {6} delete 1 "added NA, dropped 1". Reading each
        // proves .NET reads the `previous`/`note` fields whichever library wrote them.
        var fixture = System.IO.Path.Combine(Fixtures, name);
        using (var r = JazminReader.Open(fixture))
        {
            var v = r.Versions();
            Assert.Equal(new[] { 2, 1, 0 }, v.Select(x => x.Version).ToArray());
            Assert.Equal(new[] { "added NA, dropped 1", "added east africa", "first write" }, v.Select(x => x.Note).ToArray());
            Assert.Equal(new long[] { 5, 5, 3 }, v.Select(LiveRows).ToArray());
        }
        Assert.Equal(new long[] { 1, 2, 3 }, Ids(fixture, new JazminReadOptions { AsOf = 0 }));
        Assert.Equal(new long[] { 1, 2, 3, 4, 5 }, Ids(fixture, new JazminReadOptions { AsOf = 1 }));
        Assert.Equal(new long[] { 2, 3, 4, 5, 6 }, Ids(fixture, new JazminReadOptions { AsOf = 2 }));
    }

    private static readonly string Fixtures = FindFixtures();

    private static string FindFixtures()
    {
        for (var dir = new DirectoryInfo(AppContext.BaseDirectory); dir is not null; dir = dir.Parent)
        {
            var candidate = System.IO.Path.Combine(dir.FullName, "spec", "fixtures");
            if (File.Exists(System.IO.Path.Combine(candidate, "dataset.json"))) return candidate;
        }
        throw new InvalidOperationException("spec/fixtures/dataset.json not found");
    }
}
