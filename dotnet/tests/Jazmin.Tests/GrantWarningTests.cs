using System.Diagnostics;
using Jazmin.Query;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// A grant that does not say its rows, or its columns, opens them all (spec 7.6). It still does, and warns once in a
/// process (a trace warning): the next major version refuses such a grant (TASKS H-74), as the Java library does today.
/// The warning is the process's, so these tests run apart from every other.
/// </summary>
[Collection("Grant warning")]
public class GrantWarningTests
{
    private const string Warning = "A grant did not say its rows, or its columns, and so opens all of them. Say AllRows = true and "
        + "AllColumns = true when that is meant, or list them (Rows, Columns). The next major version of JAZMIN refuses a grant that leaves either out.";

    private static readonly JazminColumn[] Columns = [new("id", JazminType.Int), new("country", JazminType.String), new("pay", JazminType.Float)];

    private sealed class Heard : TraceListener
    {
        public List<string> Lines { get; } = [];

        public override void Write(string? message)
        {
        }

        public override void WriteLine(string? message)
        {
        }

        public override void TraceEvent(TraceEventCache? eventCache, string source, TraceEventType eventType, int id, string? message)
        {
            if (eventType == TraceEventType.Warning && message is not null && message.Contains("grant", StringComparison.Ordinal)) Lines.Add(message);
        }

        public override void TraceEvent(TraceEventCache? eventCache, string source, TraceEventType eventType, int id, string? format, params object?[]? args) =>
            TraceEvent(eventCache, source, eventType, id, format);
    }

    /// <summary>The warnings of what is done, with the process as one that has not warned yet.</summary>
    private static List<string> Warnings(Action act)
    {
        var heard = new Heard();
        OpenGrant.Reset();
        Trace.Listeners.Add(heard);
        try
        {
            act();
        }
        finally
        {
            Trace.Listeners.Remove(heard);
        }
        return heard.Lines;
    }

    private sealed record Shared(string Path, JazminKey Owner, JazminAccessKey Bob, JazminAccessKey Sally, JazminAccessKey Carol);

    private static Shared Write(Func<JazminAccessKey, JazminAccessKey, JazminAccessKey, List<JazminGrant>> grants)
    {
        var owner = JazminKey.Generate();
        var (bob, sally, carol) = (owner.CreateAccessKey(), owner.CreateAccessKey(), owner.CreateAccessKey());
        var path = Path.Combine(Directory.CreateTempSubdirectory("jazmin-grant-").FullName, "shared.jzm");
        using var writer = JazminWriter.Create(path, Columns, new JazminWriteOptions
        {
            Key = owner,
            Access = new JazminAccessOptions { PartitionBy = "country", ColumnGroups = new() { ["money"] = ["pay"] }, Grants = grants(bob, sally, carol) },
        });
        writer.WriteRow(new Dictionary<string, object?> { ["id"] = 1L, ["country"] = "ZA", ["pay"] = 1.5 });
        writer.WriteRow(new Dictionary<string, object?> { ["id"] = 2L, ["country"] = "NA", ["pay"] = 2.5 });
        return new Shared(path, owner, bob, sally, carol);
    }

    private static string Seen(string path, JazminAccessKey key)
    {
        using var reader = JazminReader.Open(path, new JazminReadOptions { AccessKey = key, AccessState = null });
        return $"{reader.Rows().Count()} rows, {reader.Columns.Count} columns";
    }

    [Fact]
    public void A_grant_that_says_its_rows_and_its_columns_warns_of_nothing_however_it_says_them()
    {
        Shared? file = null;
        var warnings = Warnings(() => file = Write((bob, sally, carol) =>
        [
            new JazminGrant(bob) { Rows = ["ZA"], Columns = ["*"] },
            new JazminGrant(sally) { AllRows = true, AllColumns = true },
            new JazminGrant(carol) { Rows = [], Columns = ["*", "money"] },
        ]));
        Assert.Empty(warnings);
        Assert.Equal(("1 rows, 2 columns", "2 rows, 3 columns"), (Seen(file!.Path, file.Bob), Seen(file.Path, file.Sally)));
        // As the owner reads it back, a grant of everything has no list, as before.
        using var reader = JazminReader.Open(file.Path, new JazminReadOptions { Key = file.Owner });
        var all = reader.Access!.Grants!.Single(g => g.KeyId == file.Sally.Id);
        Assert.True(all.Rows is null && all.Columns is null);
    }

    [Fact]
    public void A_grant_with_only_its_key_still_opens_everything_and_warns_once()
    {
        Shared? file = null;
        var warnings = Warnings(() =>
        {
            Write((bob, sally, _) => [new JazminGrant(bob), new JazminGrant(sally)]);
            file = Write((_, _, carol) => [new JazminGrant(carol)]);
        });
        Assert.Equal([Warning], warnings);
        Assert.Equal("2 rows, 3 columns", Seen(file!.Path, file.Carol));
    }

    [Fact]
    public void Rows_without_columns_warns_and_so_does_columns_without_rows()
    {
        Shared? file = null;
        Assert.Equal([Warning], Warnings(() => file = Write((bob, _, _) => [new JazminGrant(bob) { Rows = ["ZA"] }])));
        Assert.Equal("1 rows, 3 columns", Seen(file!.Path, file.Bob));
        Assert.Equal([Warning], Warnings(() => file = Write((bob, _, _) => [new JazminGrant(bob) { Columns = ["*"] }])));
        Assert.Equal("2 rows, 2 columns", Seen(file!.Path, file.Bob));
        Assert.Equal([Warning], Warnings(() => Write((bob, _, _) => [new JazminGrant(bob) { AllRows = true }])));
        Assert.Equal([Warning], Warnings(() => Write((bob, _, _) => [new JazminGrant(bob) { AllColumns = true }])));
    }

    [Fact]
    public void A_grant_that_says_all_and_lists_some_is_refused()
    {
        var rows = Assert.Throws<JazminValidationException>(() => Write((bob, _, _) => [new JazminGrant(bob) { AllRows = true, Rows = ["ZA"], AllColumns = true }]));
        Assert.Equal("A grant says AllRows and lists Rows: say one of them", rows.Message);
        var columns = Assert.Throws<JazminValidationException>(() => Write((bob, _, _) => [new JazminGrant(bob) { AllRows = true, AllColumns = true, Columns = ["*"] }]));
        Assert.Equal("A grant says AllColumns and lists Columns: say one of them", columns.Message);
    }

    [Fact]
    public void Update_append_and_GrantAccess_warn_for_a_grant_they_are_given_and_not_for_the_grants_a_file_has()
    {
        // The file's own grants are carried over as they are: nothing is left out of them.
        var file = Write((bob, sally, _) => [new JazminGrant(bob) { AllRows = true, AllColumns = true }, new JazminGrant(sally) { Rows = ["ZA"], Columns = ["*"] }]);
        var carried = Warnings(() =>
        {
            JazminFile.Update(file.Path, new JazminUpdate { Key = file.Owner, Set = new Dictionary<string, object?> { ["pay"] = 9.0 }, Where = JazminFilter.Eq("id", 1) });
            JazminFile.Append(file.Path, new JazminAppend { Key = file.Owner, Insert = [new Dictionary<string, object?> { ["id"] = 3L, ["country"] = "ZA", ["pay"] = 3.5 }] });
            JazminFile.Compact(file.Path, file.Owner);
            JazminFile.RevokeAccess(file.Path, file.Owner, file.Sally);
            JazminFile.GrantAccess(file.Path, file.Owner, new JazminGrant(file.Carol) { Rows = ["NA"], AllColumns = true });
            JazminFile.Update(file.Path, new JazminUpdate { Key = file.Owner, Grant = [new JazminGrant(file.Sally) { AllRows = true, Columns = ["money"] }] });
            JazminFile.Append(file.Path, new JazminAppend { Key = file.Owner, Grant = [new JazminGrant(file.Bob) { AllRows = true, AllColumns = true, Label = "Bob" }] });
            JazminFile.RotateOwnerKey(file.Path, file.Owner);
        });
        Assert.Empty(carried);

        // So are a grant whose columns change because a column is masked, and an online key's grant given again by an append.
        var owner = JazminKey.Generate();
        var (clerk, online) = (owner.CreateAccessKey(), owner.CreateAccessKey());
        var masked = Path.Combine(Directory.CreateTempSubdirectory("jazmin-grant-").FullName, "masked.jzm");
        using (var writer = JazminWriter.Create(masked, Columns, new JazminWriteOptions
        {
            Key = owner,
            Locks = new Dictionary<string, JazminLockOptions?> { ["pay"] = new() { Password = "pw", Iterations = 1000 } },
            Access = new JazminAccessOptions
            {
                Grants =
                [
                    new JazminGrant(clerk) { AllRows = true, Columns = ["*"] },
                    new JazminGrant(online) { AllRows = true, AllColumns = true, Mode = JazminGrantMode.Online, Label = "Online" },
                ],
            },
        }))
        {
            writer.WriteRow(new Dictionary<string, object?> { ["id"] = 1L, ["country"] = "ZA", ["pay"] = 1.5 });
        }
        Assert.Empty(Warnings(() =>
        {
            JazminFile.Update(masked, new JazminUpdate { Key = owner, Masks = new Dictionary<string, JazminMask?> { ["pay"] = new("pay") } });
            JazminFile.Append(masked, new JazminAppend
            {
                Key = owner,
                Grant = [new JazminGrant(online) { AllRows = true, AllColumns = true, Mode = JazminGrantMode.Online, Label = "Online (again)" }],
            });
        }));
        using (var reader = JazminReader.Open(masked, new JazminReadOptions { Key = owner }))
        {
            var grants = reader.Access!.Grants!.ToDictionary(g => g.Label ?? "clerk");
            Assert.Equal((null, "*, mask.pay"), (grants["clerk"].Rows, string.Join(", ", grants["clerk"].Columns!)));
            Assert.True(grants["Online (again)"].Rows is null && grants["Online (again)"].Columns is null);
        }

        Action<Shared>[] given =
        [
            f => JazminFile.Update(f.Path, new JazminUpdate { Key = f.Owner, Grant = [new JazminGrant(f.Carol)] }),
            f => JazminFile.Update(f.Path, new JazminUpdate { Key = f.Owner, Grant = [new JazminGrant(f.Carol) { Rows = ["ZA"] }] }),
            f => JazminFile.Append(f.Path, new JazminAppend { Key = f.Owner, Grant = [new JazminGrant(f.Carol) { Columns = ["*"] }] }),
            f => JazminFile.GrantAccess(f.Path, f.Owner, new JazminGrant(f.Carol)),
            f => JazminFile.GrantAccess(f.Path, f.Owner, new JazminGrant(f.Carol) { AllRows = true }),
        ];
        foreach (var call in given)
        {
            var fresh = Write((bob, _, _) => [new JazminGrant(bob) { AllRows = true, AllColumns = true }]);
            Assert.Equal([Warning], Warnings(() => call(fresh)));
            using var reader = JazminReader.Open(fresh.Path, new JazminReadOptions { AccessKey = fresh.Carol, AccessState = null });
            Assert.True(reader.RowCount > 0);
        }
    }

    [Fact]
    public void With_the_switch_such_a_grant_is_refused_now()
    {
        AppContext.SetSwitch(OpenGrant.Switch, true);
        try
        {
            var refused = Assert.Throws<JazminValidationException>(() => Write((bob, _, _) => [new JazminGrant(bob) { Rows = ["ZA"] }]));
            Assert.Equal("A grant does not say its rows, or its columns: say AllRows = true and AllColumns = true to open them all, or list them (Rows, Columns)", refused.Message);
            Assert.Empty(Warnings(() => Write((bob, _, _) => [new JazminGrant(bob) { Rows = ["ZA"], AllColumns = true }])));
        }
        finally
        {
            AppContext.SetSwitch(OpenGrant.Switch, false);
        }
        Assert.Equal("Jazmin.RequireGrantRowsAndColumns", OpenGrant.Switch);
    }
}

[CollectionDefinition("Grant warning", DisableParallelization = true)]
public sealed class GrantWarningCollection;
