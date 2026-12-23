using System.Text;
using System.Text.Json.Nodes;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// Limits per key on what a key may send back (spec 7.9.1): a grant's Edit narrows the document's package.edit for its
/// key; writers store the settings as editByKey and name the writer feature edit-limits while a limit narrows something;
/// WriteChanges and ApplyChanges keep each key to its limit; a limit an older release lost allows nothing. Mirrors
/// js/test/edit-limits.test.js.
/// </summary>
public class EditLimitsTests
{
    private static readonly JazminColumn[] Columns =
    [
        new("ack", JazminType.String) { Nullable = false },
        new("ward", JazminType.String) { Nullable = false },
        new("result", JazminType.String),
        new("ackAction", JazminType.String),
        new("ackNote", JazminType.String),
    ];

    private static readonly JazminEditSettings Edit = new() { Key = ["ack"], Columns = ["ward", "ackAction", "ackNote"], Add = true, Delete = true };
    private static readonly JazminEditLimit IpcLimit = new() { Columns = ["ackNote"], Add = false, Delete = false };
    private static readonly JazminFileInput Doc = new("index.html", Encoding.UTF8.GetBytes("<p>critical results</p>"));

    private static Dictionary<string, object?> Row(string ack, string ward, string result) =>
        new() { ["ack"] = ack, ["ward"] = ward, ["result"] = result, ["ackAction"] = null, ["ackNote"] = null };

    private static readonly Dictionary<string, object?>[] Acks = [Row("A-1", "W1", "K+ 6.9"), Row("A-2", "W1", "Hb 6.1"), Row("A-3", "W2", "Na 118")];

    private sealed record Hospital(string File, JazminKey Owner, JazminAccessKey Doctor, JazminAccessKey Ipc);

    private static Hospital Make(Func<JazminAccessKey, JazminAccessKey, List<JazminGrant>>? grants = null, JazminEditSettings? edit = null,
        Dictionary<string, string[]>? columnGroups = null, bool noEdit = false, JazminMask? mask = null, bool locked = false)
    {
        // With a mask, the column 'result' is masked by the lock 'pay'; locked: the file has that lock, for a mask given later.
        var columns = mask is null ? Columns : Columns.Select(c => c.Name == "result" ? new JazminColumn(c.Name, c.Type) { Mask = mask } : c).ToArray();
        var file = Path.Combine(Directory.CreateTempSubdirectory("jazmin-edit-limits-").FullName, "acks.jzm");
        var owner = JazminKey.Generate();
        var doctor = owner.CreateAccessKey();
        var ipc = owner.CreateAccessKey();
        using var writer = JazminWriter.Create(file, columns, new JazminWriteOptions
        {
            Key = owner,
            Files = [Doc],
            Locks = locked || mask is not null ? new Dictionary<string, JazminLockOptions?> { ["pay"] = new() { Password = "correct horse", Iterations = 1000 } } : null,
            Package = new JazminPackage { Entry = "index.html", Edit = noEdit ? null : edit ?? Edit },
            Access = new JazminAccessOptions
            {
                PartitionBy = "ward",
                ColumnGroups = columnGroups ?? new(),
                Grants = grants?.Invoke(doctor, ipc) ??
                [
                    new JazminGrant(doctor) { Label = "Doctor" },
                    new JazminGrant(ipc) { Label = "Infection control", Edit = IpcLimit },
                ],
            },
        });
        foreach (var row in Acks) writer.WriteRow(row);
        return new Hospital(file, owner, doctor, ipc);
    }

    private static JazminReader As(string file, JazminAccessKey key) => JazminReader.Open(file, new JazminReadOptions { AccessKey = key, AccessState = null });

    private static Dictionary<string, JazminGrantInfo> GrantsOf(string file, JazminKey owner)
    {
        using var r = JazminReader.Open(file, new JazminReadOptions { Key = owner });
        return r.Access!.Grants!.ToDictionary(g => g.Label ?? g.KeyId);
    }

    private static IReadOnlyList<string> FeaturesOf(string file, JazminKey owner)
    {
        using var r = JazminReader.Open(file, new JazminReadOptions { Key = owner });
        return r.WriterFeatures;
    }

    private static Dictionary<string, JazminRow> RowsOf(string file, JazminKey owner)
    {
        using var r = JazminReader.Open(file, new JazminReadOptions { Key = owner });
        return r.Rows().ToDictionary(x => (string)x["ack"]!);
    }

    private static string Show(JazminEditLimit? limit) => limit is null ? "none" : Changes.EditLimitJson(limit).ToJsonString();

    private static string Show(JazminEditSettings? edit) => edit is null ? "null"
        : $"{string.Join(",", edit.Key)}|{string.Join(",", edit.Columns)}|{edit.Add}|{edit.Delete}";

    /// <summary>A change file made by hand with a key's submission key: a sender who bypasses WriteChanges.</summary>
    private static byte[] Forged(string file, JazminAccessKey key, params Dictionary<string, object?>[] rows)
    {
        using var r = As(file, key);
        string[] names = ["ward", "ackAction", "ackNote"];
        var columns = new List<JazminColumn> { new("jazmin.op", JazminType.String) { Nullable = false }, new("jazmin.set", JazminType.Json), new("ack", JazminType.String) { Nullable = false } };
        foreach (var n in names) columns.AddRange([new JazminColumn(n, JazminType.String), new JazminColumn($"jazmin.before.{n}", JazminType.String)]);
        var stream = new MemoryStream();
        using (var writer = new JazminWriter(stream, columns, new JazminWriteOptions
        {
            Key = r.SubmissionKey,
            Metadata = new JsonObject
            {
                ["jazmin.changes"] = new JsonObject
                {
                    ["version"] = 1, ["file"] = r.FileId, ["table"] = r.TableName, ["key"] = new JsonArray("ack"),
                    ["columns"] = new JsonArray(names.Select(n => (JsonNode?)n).ToArray()), ["sender"] = r.Access!.KeyId,
                },
            },
        }, leaveOpen: true))
        {
            foreach (var row in rows)
            {
                var full = names.SelectMany(n => new[] { n, $"jazmin.before.{n}" }).ToDictionary(n => n, _ => (object?)null);
                foreach (var (name, value) in row) full[name] = value;
                writer.WriteRow(full);
            }
        }
        return stream.ToArray();
    }

    private static Dictionary<string, object?> Change(string op, string ack, string[]? set, params (string Name, object? Value)[] values)
    {
        var row = new Dictionary<string, object?> { ["jazmin.op"] = op, ["jazmin.set"] = set is null ? null : new JsonArray(set.Select(s => (JsonNode?)s).ToArray()), ["ack"] = ack };
        foreach (var (name, value) in values) row[name] = value;
        return row;
    }

    private static Dictionary<string, object?> Update(string ack, string column, string value) => new() { ["ack"] = ack, [column] = value };

    [Fact]
    public void AFileWithoutLimits_IsWrittenAsBefore()
    {
        var h = Make((d, i) => [new JazminGrant(d) { Label = "Doctor" }, new JazminGrant(i) { Label = "Infection control" }]);
        Assert.Empty(FeaturesOf(h.File, h.Owner));
        Assert.All(GrantsOf(h.File, h.Owner).Values, g => Assert.True(g.Edit is null && !g.EditLost && !g.EditUnreadable));
        using (var r = As(h.File, h.Ipc))
        {
            Assert.Null(r.Access!.Edit);
            Assert.False(r.Access.EditLost);
            Assert.Equal(Show(Edit), Show(r.Edit));
        }
        // A limit that can never narrow anything (no columns, add and delete allowed) is none.
        foreach (var limit in new[] { new JazminEditLimit { Add = true }, new JazminEditLimit { Add = true, Delete = true } })
        {
            var same = Make((d, i) => [new JazminGrant(d), new JazminGrant(i) { Label = "ipc", Edit = limit }]);
            Assert.Empty(FeaturesOf(same.File, same.Owner));
            Assert.Null(GrantsOf(same.File, same.Owner)["ipc"].Edit);
        }
    }

    [Fact]
    public void ALimitThatCanNarrow_IsKept_AlsoWhenItNarrowsNothingForNow()
    {
        var notes = new JazminEditSettings { Key = ["ack"], Columns = ["ackNote"] };
        foreach (var (limit, edit) in new[]
        {
            (new JazminEditLimit { Columns = Edit.Columns, Add = true, Delete = true }, Edit),
            (new JazminEditLimit { Add = false }, notes), (new JazminEditLimit { Delete = false }, notes),
            (new JazminEditLimit { Columns = [] }, new JazminEditSettings { Key = ["ack"], Columns = [], Add = true }),
        })
        {
            var h = Make((d, i) => [new JazminGrant(d) { Label = "Doctor" }, new JazminGrant(i) { Label = "ipc", Edit = limit }], edit);
            Assert.Equal(["edit-limits"], FeaturesOf(h.File, h.Owner));
            Assert.Equal((Show(limit), "none"), (Show(GrantsOf(h.File, h.Owner)["ipc"].Edit), Show(GrantsOf(h.File, h.Owner)["Doctor"].Edit)));
            foreach (var key in new[] { h.Doctor, h.Ipc })
            {
                using var r = As(h.File, key);
                Assert.Equal(Show(edit), Show(r.Edit));
            }
        }
    }

    [Fact]
    public void SettingsNarrowedAndThenWidened_KeepTheLimit_ThroughEveryWayOfWritingTheFile()
    {
        var h = Make();
        void Kept(JazminKey owner)
        {
            Assert.Equal(Show(IpcLimit), Show(GrantsOf(h.File, owner)["Infection control"].Edit));
            Assert.Equal(["edit-limits"], FeaturesOf(h.File, owner));
        }
        JazminFile.Update(h.File, new JazminUpdate { Key = h.Owner, Package = new JazminPackage { Entry = "index.html", Edit = new JazminEditSettings { Key = ["ack"], Columns = ["ackNote"] } } });
        Kept(h.Owner);
        JazminFile.Append(h.File, new JazminAppend { Key = h.Owner, Insert = [Row("A-4", "W1", "x")] });
        Kept(h.Owner);
        JazminFile.Append(h.File, new JazminAppend { Key = h.Owner, Grant = [new JazminGrant(h.Doctor) { Label = "Doctor" }] });
        Kept(h.Owner);
        JazminFile.Compact(h.File, h.Owner);
        JazminFile.GrantAccess(h.File, h.Owner, new JazminGrant(h.Ipc) { Rows = ["W1", "W2", "W3"], Label = "Infection control" });
        Kept(h.Owner);
        var rotated = JazminFile.RotateOwnerKey(h.File, h.Owner);
        Kept(rotated.OwnerKey);
        JazminFile.Update(h.File, new JazminUpdate { Key = rotated.OwnerKey, Package = new JazminPackage { Entry = "index.html", Edit = Edit } });
        var newIpc = rotated.AccessKeys.Single(k => k.Label == "Infection control").Key;
        using (var ipc = As(h.File, newIpc)) Assert.Equal("ack|ackNote|False|False", Show(ipc.Edit));
        var refused = JazminFile.ApplyChanges(h.File, Forged(h.File, newIpc, Change("delete", "A-2", null)), new JazminApplyChangesOptions { Key = rotated.OwnerKey }).Refused;
        Assert.Equal("this sender's grant doesn't allow deleting rows", Assert.Single(refused).Reason);
    }

    [Fact]
    public void ALimit_NarrowsTheDocument_ForItsKey()
    {
        var h = Make();
        Assert.Equal(["edit-limits"], FeaturesOf(h.File, h.Owner));
        var grants = GrantsOf(h.File, h.Owner);
        Assert.Null(grants["Doctor"].Edit);
        Assert.False(grants["Doctor"].EditLost);
        Assert.Equal(Show(IpcLimit), Show(grants["Infection control"].Edit));
        using (var ipc = As(h.File, h.Ipc))
        {
            Assert.Equal(Show(Edit), Show(ipc.Package!.Edit)); // the document's settings, from editByKey
            Assert.Equal(Show(IpcLimit), Show(ipc.Access!.Edit));
            Assert.Equal("ack|ackNote|False|False", Show(ipc.Edit));
        }
        using var doctor = As(h.File, h.Doctor);
        Assert.Null(doctor.Access!.Edit);
        Assert.Equal(Show(Edit), Show(doctor.Edit));
    }

    [Fact]
    public void WriteChanges_KeepsTheSenderToItsLimit_AndApplyChangesAppliesWhatItAllows()
    {
        var h = Make();
        byte[] note;
        using (var ipc = As(h.File, h.Ipc))
        {
            Assert.Equal("Column 'ackAction' can't be changed with this key",
                Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Update = [Update("A-1", "ackAction", "acknowledged")] })).Message);
            Assert.Equal("This key can't add rows",
                Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Add = [new Dictionary<string, object?> { ["ack"] = "A-9", ["ward"] = "W1", ["ackNote"] = "x" }] })).Message);
            Assert.Equal("This key can't delete rows",
                Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Delete = [new Dictionary<string, object?> { ["ack"] = "A-1" }] })).Message);
            note = JazminFile.WriteChanges(ipc, new JazminChanges { Update = [Update("A-1", "ackNote", "isolation started")] });
        }
        using (var change = JazminReader.Open(note, new JazminReadOptions { Key = h.Owner.SubmissionKey(h.Ipc.Id) }))
            Assert.Equal(["ackNote"], change.Metadata!["jazmin.changes"]!["columns"]!.AsArray().Select(n => (string)n!).ToList());
        var result = JazminFile.ApplyChanges(h.File, note, new JazminApplyChangesOptions { Key = h.Owner });
        Assert.Equal((1L, 0L, 0L, 0), (result.Updated, result.Added, result.Deleted, result.Refused.Count));
        byte[] acked;
        using (var doctor = As(h.File, h.Doctor))
            acked = JazminFile.WriteChanges(doctor, new JazminChanges { Update = [Update("A-1", "ackAction", "acknowledged")], Delete = [new Dictionary<string, object?> { ["ack"] = "A-2" }] });
        result = JazminFile.ApplyChanges(h.File, acked, new JazminApplyChangesOptions { Key = h.Owner });
        Assert.Equal((1L, 1L, 0), (result.Updated, result.Deleted, result.Refused.Count));
        var rows = RowsOf(h.File, h.Owner);
        Assert.Equal(("acknowledged", "isolation started", false), ((string?)rows["A-1"]["ackAction"], (string?)rows["A-1"]["ackNote"], rows.ContainsKey("A-2")));
    }

    [Fact]
    public void ApplyChanges_RefusesAHandMadeChangeFileOutsideTheLimit_AlsoWithOverwrite()
    {
        var h = Make();
        var change = Forged(h.File, h.Ipc,
            Change("update", "A-1", ["ackAction"], ("ackAction", "acknowledged")),
            Change("add", "A-9", ["ward", "ackNote"], ("ward", "W1"), ("ackNote", "x")),
            Change("delete", "A-2", null),
            Change("update", "A-3", ["ackNote"], ("ackNote", "allowed")));
        string[] refused =
        [
            "update A-1: column 'ackAction' can't be changed by this sender",
            "add A-9: this sender's grant doesn't allow adding rows",
            "delete A-2: this sender's grant doesn't allow deleting rows",
        ];
        static string[] Refusals(JazminChangesResult r) => r.Refused.Select(x => $"{x.Op} {x.Key["ack"]}: {x.Reason}").ToArray();
        Assert.Equal(refused, Refusals(JazminFile.ApplyChanges(h.File, change, new JazminApplyChangesOptions { Key = h.Owner, DryRun = true })));
        var result = JazminFile.ApplyChanges(h.File, change, new JazminApplyChangesOptions { Key = h.Owner, Overwrite = true });
        Assert.Equal((1L, 0L, 0L), (result.Updated, result.Added, result.Deleted));
        Assert.Equal(refused, Refusals(result));
        var rows = RowsOf(h.File, h.Owner);
        Assert.Equal((null, true, "allowed", false), ((string?)rows["A-1"]["ackAction"], rows.ContainsKey("A-2"), (string?)rows["A-3"]["ackNote"], rows.ContainsKey("A-9")));
    }

    [Fact]
    public void AReadOnlyKey_MaySendNothing()
    {
        var h = Make((d, i) => [new JazminGrant(d), new JazminGrant(i) { Label = "ipc", Edit = new JazminEditLimit { Columns = [], Add = false, Delete = false } }]);
        using (var ipc = As(h.File, h.Ipc))
        {
            Assert.Equal("ack||False|False", Show(ipc.Edit));
            Assert.Equal("This key can't send changes to this document",
                Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Update = [Update("A-1", "ackNote", "x")] })).Message);
        }
        var result = JazminFile.ApplyChanges(h.File, Forged(h.File, h.Ipc, Change("update", "A-1", ["ackNote"], ("ackNote", "x"))), new JazminApplyChangesOptions { Key = h.Owner });
        Assert.Equal("column 'ackNote' can't be changed by this sender", Assert.Single(result.Refused).Reason);
    }

    [Fact]
    public void ALimitGivenWithAGrant_MayOnlyNarrow()
    {
        string Refused(JazminEditLimit limit, JazminEditSettings? edit = null, Dictionary<string, string[]>? groups = null, IReadOnlyList<string>? columns = null) =>
            Assert.Throws<JazminValidationException>(() => Make((d, i) => [new JazminGrant(d), new JazminGrant(i) { Columns = columns, Edit = limit }], edit, groups)).Message;
        Assert.Equal("grant 1: edit can only narrow the document's: 'result' isn't an editable column", Refused(new JazminEditLimit { Columns = ["result"] }));
        Assert.Equal("grant 1: edit can only narrow the document's: the document doesn't allow adding rows",
            Refused(new JazminEditLimit { Add = true }, new JazminEditSettings { Key = ["ack"], Columns = ["ackNote"] }));
        Assert.Equal("grant 1: edit can only narrow the document's: the document doesn't allow deleting rows",
            Refused(new JazminEditLimit { Delete = true }, new JazminEditSettings { Key = ["ack"], Columns = ["ackNote"] }));
        Assert.Equal("grant 1: edit.columns names a column twice", Refused(new JazminEditLimit { Columns = ["ackNote", "ackNote"] }));
        Assert.Equal("grant 1: edit.columns: 'ackAction' isn't in a column group this key sees",
            Refused(new JazminEditLimit { Columns = ["ackAction"] }, groups: new() { ["clinical"] = ["ackAction"] }, columns: ["*"]));
    }

    [Fact]
    public void Limits_AreCarriedByUpdateCompactAppendGrantAccessAndANewOwnerKey()
    {
        var h = Make();
        string LimitOf(JazminKey owner) => Show(GrantsOf(h.File, owner)["Infection control"].Edit);
        JazminFile.Update(h.File, new JazminUpdate { Key = h.Owner, Insert = [Row("A-4", "W2", "pH 7.0")] });
        Assert.Equal(Show(IpcLimit), LimitOf(h.Owner));
        JazminFile.Compact(h.File, h.Owner);
        Assert.Equal(Show(IpcLimit), LimitOf(h.Owner));
        JazminFile.Append(h.File, new JazminAppend { Key = h.Owner, Insert = [Row("A-5", "W1", "Glu 1.9")] });
        Assert.Equal(Show(IpcLimit), LimitOf(h.Owner));
        JazminFile.GrantAccess(h.File, h.Owner, new JazminGrant(h.Ipc) { Rows = ["W1"], Label = "Infection control" }); // given again: the limit is kept
        Assert.Equal(Show(IpcLimit), LimitOf(h.Owner));
        Assert.Equal(["edit-limits"], FeaturesOf(h.File, h.Owner));

        var rotation = JazminFile.RotateOwnerKey(h.File, h.Owner);
        Assert.Equal(Show(IpcLimit), LimitOf(rotation.OwnerKey));
        var newIpc = rotation.AccessKeys.Single(k => k.Label == "Infection control").Key;
        using (var ipc = As(h.File, newIpc)) Assert.Equal(Show(IpcLimit), Show(ipc.Access!.Edit));

        JazminFile.GrantAccess(h.File, rotation.OwnerKey, new JazminGrant(newIpc) { Label = "Infection control", Edit = JazminEditLimit.None }); // removed
        Assert.Equal("none", LimitOf(rotation.OwnerKey));
        Assert.Empty(FeaturesOf(h.File, rotation.OwnerKey));
    }

    /// <summary>
    /// An update that changes masks writes every grant that lists its column groups again, with the masked groups it
    /// now has (spec 7.6.8). The grant keeps everything else (11.1), its limit too (7.9.1): the key is held to it by its
    /// own reader, and by the owner who applies a change file made without one.
    /// </summary>
    [Theory]
    [InlineData("a column is masked anew")]
    [InlineData("a mask is taken away")]
    [InlineData("a mask that shows part of the value is taken away")]
    [InlineData("what a mask shows is changed")]
    public void ALimit_IsKept_WhenAnUpdateChangesMasks_ForAGrantThatListsItsColumnGroups(string when)
    {
        var showsPart = new JazminMask("pay") { Show = JazminMaskShow.LastOf(2) };
        var (before, after) = when switch
        {
            "a column is masked anew" => ((JazminMask?)null, (JazminMask?)new JazminMask("pay")),
            "a mask is taken away" => (new JazminMask("pay"), null),
            "a mask that shows part of the value is taken away" => (showsPart, null),
            _ => (new JazminMask("pay"), showsPart),
        };
        var ends = new DateTimeOffset(2099, 1, 1, 0, 0, 0, TimeSpan.Zero);
        string[] listed = before is null ? ["*"] : ["*", "mask.result"];
        var h = Make((d, i) =>
        [
            new JazminGrant(d) { Label = "Doctor", AllRows = true, AllColumns = true },
            new JazminGrant(i) { Label = "Infection control", Rows = ["W1"], Columns = listed, Expires = ends, Files = ["lab"], Edit = IpcLimit },
        ], mask: before, locked: true);
        Assert.Equal(Show(IpcLimit), Show(GrantsOf(h.File, h.Owner)["Infection control"].Edit));

        JazminFile.Update(h.File, new JazminUpdate { Key = h.Owner, Masks = new Dictionary<string, JazminMask?> { ["result"] = after } });

        var grant = GrantsOf(h.File, h.Owner)["Infection control"];
        Assert.Equal(Show(IpcLimit), Show(grant.Edit));
        Assert.False(grant.EditLost);
        Assert.Equal(["W1"], grant.Rows);
        Assert.Equal(ends, grant.Expires);
        Assert.Equal(["lab"], grant.Files);
        Assert.Equal(JazminGrantMode.Offline, grant.Mode);
        Assert.Contains("edit-limits", FeaturesOf(h.File, h.Owner));
        using (var ipc = As(h.File, h.Ipc))
        {
            Assert.Equal(Show(IpcLimit), Show(ipc.Access!.Edit));
            Assert.Equal("ack|ackNote|False|False", Show(ipc.Edit));
            Assert.Equal("Column 'ackAction' can't be changed with this key",
                Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Update = [Update("A-1", "ackAction", "acknowledged")] })).Message);
            Assert.Equal("This key can't delete rows",
                Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Delete = [new Dictionary<string, object?> { ["ack"] = "A-2" }] })).Message);
        }
        // A sender who makes the change file by hand is held to the limit by the owner's side.
        var forged = Forged(h.File, h.Ipc, Change("update", "A-1", ["ackAction"], ("ackAction", "acknowledged")), Change("update", "A-2", ["ackNote"], ("ackNote", "allowed")));
        var result = JazminFile.ApplyChanges(h.File, forged, new JazminApplyChangesOptions { Key = h.Owner, Overwrite = true });
        Assert.Equal((1L, 0L, 0L), (result.Updated, result.Added, result.Deleted));
        Assert.Equal("column 'ackAction' can't be changed by this sender", Assert.Single(result.Refused).Reason);
        var rows = RowsOf(h.File, h.Owner);
        Assert.Equal((null, "allowed"), ((string?)rows["A-1"]["ackAction"], (string?)rows["A-2"]["ackNote"]));
    }

    /// <summary>Everything the owner's list says of a grant, as text, but its key id (a new owner key gives new keys) and
    /// its column groups (a change of masks changes them). A member added to the list later is compared too.</summary>
    private static string Said(JazminGrantInfo grant) => string.Join("; ", typeof(JazminGrantInfo).GetProperties()
        .Where(p => p.Name is not (nameof(JazminGrantInfo.KeyId) or nameof(JazminGrantInfo.Columns)))
        .Select(p => p.Name + "=" + (p.GetValue(grant) switch
        {
            null => "null",
            JazminEditLimit limit => Show(limit),
            IEnumerable<string> list => string.Join(",", list),
            DateTimeOffset at => at.ToString("O"),
            var value => value.ToString(),
        })));

    /// <summary>
    /// Every change the owner makes writes the file's grants again, and each grant keeps what it had (spec 11.1). Two
    /// grants with every member set, one of them online, go through each kind of change and are compared afterwards.
    /// </summary>
    [Fact]
    public void EveryChangeTheOwnerMakes_KeepsEveryMemberOfAGrant()
    {
        var ends = new DateTimeOffset(2099, 1, 1, 0, 0, 0, TimeSpan.Zero);
        var h = Make((d, i) =>
        [
            new JazminGrant(d) { Label = "Doctor", Rows = ["W2"], Columns = ["*", "notes"], Expires = ends.AddYears(1), Files = ["ward"], Mode = JazminGrantMode.Online, Edit = new JazminEditLimit { Delete = false } },
            new JazminGrant(i) { Label = "Infection control", Rows = ["W1"], Columns = ["*", "notes"], Expires = ends, Files = ["lab"], Edit = IpcLimit },
        ], columnGroups: new() { ["notes"] = ["ackNote"] }, locked: true);
        var owner = h.Owner;
        var said = GrantsOf(h.File, owner).ToDictionary(g => g.Key, g => Said(g.Value));
        Assert.Contains("Edit=" + Show(IpcLimit), said["Infection control"]);
        Assert.Contains("Mode=Online", said["Doctor"]);

        void Kept(string after, params string[] columns)
        {
            var now = GrantsOf(h.File, owner);
            Assert.Equal(["Doctor", "Infection control"], now.Keys.Order(StringComparer.Ordinal));
            foreach (var (label, grant) in now)
            {
                Assert.True(said[label] == Said(grant), $"after {after}, {label} is no longer what it was:\n  was {said[label]}\n  now {Said(grant)}");
                Assert.True(columns.Order(StringComparer.Ordinal).SequenceEqual(grant.Columns!.Order(StringComparer.Ordinal)), $"after {after}, {label} has the column groups {string.Join(",", grant.Columns!)}");
            }
            Assert.Contains("edit-limits", FeaturesOf(h.File, owner));
        }
        JazminUpdate Masked(JazminMask? mask) => new() { Key = owner, Masks = new Dictionary<string, JazminMask?> { ["result"] = mask } };

        Kept("it was written", "*", "notes");
        JazminFile.Update(h.File, new JazminUpdate { Key = owner, Insert = [Row("A-4", "W2", "pH 7.0")] });
        Kept("an update that adds a row", "*", "notes");
        JazminFile.Append(h.File, new JazminAppend { Key = owner, Insert = [Row("A-5", "W1", "Glu 1.9")] });
        Kept("an append", "*", "notes");
        JazminFile.Compact(h.File, owner);
        Kept("a compact", "*", "notes");
        JazminFile.Update(h.File, Masked(new JazminMask("pay")));
        Kept("a column is masked", "*", "notes", "mask.result");
        JazminFile.Update(h.File, Masked(new JazminMask("pay") { Show = JazminMaskShow.LastOf(2) }));
        Kept("what the mask shows is changed", "*", "notes", "mask.result", "mask.result.open");
        JazminFile.Update(h.File, Masked(new JazminMask("pay")));
        Kept("the mask shows nothing again", "*", "notes", "mask.result");
        JazminFile.Update(h.File, Masked(null));
        Kept("the mask is taken away", "*", "notes", "mask.result");
        JazminFile.Update(h.File, new JazminUpdate { Key = owner, Delete = Query.JazminFilter.Eq("ack", "A-4") });
        Kept("an update that deletes a row", "*", "notes", "mask.result");

        owner = JazminFile.RotateOwnerKey(h.File, owner).OwnerKey;
        Kept("a new owner key", "*", "notes", "mask.result");
    }

    /// <summary>A limit that was lost allows nothing (7.9.1), and an update MUST NOT make it no limit (11.1).</summary>
    [Fact]
    public void ALimitThatWasLost_StaysLost_WhenAnUpdateChangesMasks()
    {
        var h = Make((d, i) =>
        [
            new JazminGrant(d) { Label = "Doctor", AllRows = true, AllColumns = true },
            new JazminGrant(i) { Label = "ipc", AllRows = true, Columns = ["*"], EditLost = true },
        ], locked: true);
        JazminFile.Update(h.File, new JazminUpdate { Key = h.Owner, Masks = new Dictionary<string, JazminMask?> { ["result"] = new("pay") } });
        Assert.True(GrantsOf(h.File, h.Owner)["ipc"].EditLost);
        using var ipc = As(h.File, h.Ipc);
        Assert.Equal("This key's limits were lost: ask the file's owner to grant it again",
            Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Update = [Update("A-1", "ackNote", "x")] })).Message);
    }

    [Fact]
    public void Append_MayNarrowOrWidenALimit()
    {
        var h = Make((d, i) => [new JazminGrant(d), new JazminGrant(i) { Label = "ipc" }]);
        Assert.Empty(FeaturesOf(h.File, h.Owner));
        JazminFile.Append(h.File, new JazminAppend { Key = h.Owner, Grant = [new JazminGrant(h.Ipc) { Label = "ipc", Edit = IpcLimit }] });
        Assert.Equal(Show(IpcLimit), Show(GrantsOf(h.File, h.Owner)["ipc"].Edit));
        Assert.Equal(["edit-limits"], FeaturesOf(h.File, h.Owner));
        using (var ipc = As(h.File, h.Ipc))
            Assert.Contains("can't be changed with this key", Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Update = [Update("A-1", "ackAction", "x")] })).Message);
        JazminFile.Append(h.File, new JazminAppend { Key = h.Owner, Grant = [new JazminGrant(h.Ipc) { Label = "ipc", Edit = new JazminEditLimit { Columns = ["ackAction", "ackNote"] } }] });
        Assert.Equal("{\"columns\":[\"ackAction\",\"ackNote\"]}", Show(GrantsOf(h.File, h.Owner)["ipc"].Edit));
    }

    [Fact]
    public void ALimitAnOlderReleaseLost_AllowsNothing_UntilGrantedAgainWithALimit()
    {
        // What an append by a release that doesn't know limits leaves: editByKey, the grant without edit.
        var h = Make((d, i) => [new JazminGrant(d) { Label = "Doctor" }, new JazminGrant(i) { Label = "ipc", EditLost = true }]);
        Assert.Equal(["edit-limits"], FeaturesOf(h.File, h.Owner));
        Assert.True(GrantsOf(h.File, h.Owner)["ipc"].EditLost);
        using (var ipc = As(h.File, h.Ipc))
        {
            Assert.True(ipc.Access!.EditLost);
            Assert.Equal("ack||False|False", Show(ipc.Edit));
            Assert.Equal("This key's limits were lost: ask the file's owner to grant it again",
                Assert.Throws<JazminValidationException>(() => JazminFile.WriteChanges(ipc, new JazminChanges { Update = [Update("A-1", "ackNote", "x")] })).Message);
        }
        var change = Forged(h.File, h.Ipc, Change("update", "A-1", ["ackNote"], ("ackNote", "x")));
        Assert.Equal("this sender's limits were lost when an older release rewrote the file: grant the key again",
            Assert.Single(JazminFile.ApplyChanges(h.File, change, new JazminApplyChangesOptions { Key = h.Owner }).Refused).Reason);

        JazminFile.Compact(h.File, h.Owner);
        JazminFile.GrantAccess(h.File, h.Owner, new JazminGrant(h.Ipc) { Rows = ["W1"], Label = "ipc" });
        Assert.True(GrantsOf(h.File, h.Owner)["ipc"].EditLost);
        JazminFile.GrantAccess(h.File, h.Owner, new JazminGrant(h.Ipc) { Label = "ipc", Edit = IpcLimit });
        var mended = GrantsOf(h.File, h.Owner)["ipc"];
        Assert.Equal((false, Show(IpcLimit)), (mended.EditLost, Show(mended.Edit)));
        Assert.Equal(1, JazminFile.ApplyChanges(h.File, change, new JazminApplyChangesOptions { Key = h.Owner }).Updated);
    }

    [Fact]
    public void TheDocumentWithoutEditSettings_KeepsTheLimits()
    {
        var h = Make();
        JazminFile.Update(h.File, new JazminUpdate { Key = h.Owner, Package = new JazminPackage { Entry = "index.html" } });
        Assert.Equal(Show(IpcLimit), Show(GrantsOf(h.File, h.Owner)["Infection control"].Edit));
        Assert.Equal(["edit-limits"], FeaturesOf(h.File, h.Owner));
        using (var ipc = As(h.File, h.Ipc)) Assert.Null(ipc.Edit);
        JazminFile.Update(h.File, new JazminUpdate { Key = h.Owner, Package = new JazminPackage { Entry = "index.html", Edit = Edit } });
        using (var ipc = As(h.File, h.Ipc)) Assert.Equal("ack|ackNote|False|False", Show(ipc.Edit));
    }
}
