using Jazmin.Query;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// Masked columns (spec 7.6.8): a column shown masked until its lock opens, with a shown column made by a rule and, for
/// masked rows only, an unmasked column.
/// </summary>
[Collection("Temporary sort folders")] // a re-sort here makes and deletes jazmin-sort-* in the temp folder, which other tests count
public class MasksTests
{
    private const int Iterations = 1000; // the lowest allowed: tests stay quick

    private static JazminColumn[] Columns() =>
    [
        new("id", JazminType.Int), new("dept", JazminType.String), new("name", JazminType.String),
        new("account", JazminType.String) { Mask = new JazminMask("pay") { Show = JazminMaskShow.KeepFormat(4) } },
        new("email", JazminType.String) { Mask = new JazminMask("pay") { Show = JazminMaskShow.KeepFormat() } },
        new("salary", JazminType.Decimal) { Mask = new JazminMask("hr") { Rows = JazminFilter.Gte("id", 2L) } },
    ];

    private static readonly Dictionary<string, object?>[] Staff =
    [
        new() { ["id"] = 1L, ["dept"] = "A", ["name"] = "Ann", ["account"] = "4821 0393 7712 4821", ["email"] = "thandi@example.com", ["salary"] = "52000.00" },
        new() { ["id"] = 2L, ["dept"] = "A", ["name"] = "Ben", ["account"] = "1111 2222 3333 4444", ["email"] = "ben@example.org", ["salary"] = "61000.50" },
        new() { ["id"] = 3L, ["dept"] = "B", ["name"] = "Cas", ["account"] = "9", ["email"] = null, ["salary"] = null },
    ];

    private static Dictionary<string, JazminLockOptions?> Locks() => new()
    {
        ["pay"] = new() { Password = "pw", Iterations = Iterations },
        ["hr"] = new() { Online = true },
    };

    private sealed record StaffFile(JazminKey Owner, JazminAccessKey Staff, JazminAccessKey DeptB, string Path);

    private static byte[] Write(IEnumerable<JazminColumn> columns, IEnumerable<IReadOnlyDictionary<string, object?>> rows, JazminWriteOptions options)
    {
        var stream = new MemoryStream();
        using (var writer = new JazminWriter(stream, columns, options, leaveOpen: true))
            foreach (var row in rows) writer.WriteRow(row);
        return stream.ToArray();
    }

    private static StaffFile WriteStaff()
    {
        var owner = JazminKey.Generate();
        var (staff, deptB) = (owner.CreateAccessKey(), owner.CreateAccessKey());
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-masks-").FullName, "staff.jzm");
        File.WriteAllBytes(path, Write(Columns(), Staff, new JazminWriteOptions
        {
            Key = owner,
            Access = new JazminAccessOptions { PartitionBy = "dept", Grants = [new JazminGrant(staff), new JazminGrant(deptB) { Rows = ["B"] }] },
            Locks = Locks(),
        }));
        return new StaffFile(owner, staff, deptB, path);
    }

    private static JazminReader AsKey(string path, JazminAccessKey key) => JazminReader.Open(File.ReadAllBytes(path), new JazminReadOptions { AccessKey = key });

    private static object? Value(JazminRow row, string column) => row.TryGetValue(column, out var value) ? value : "(none)";

    [Fact]
    public void What_a_masked_value_shows_by_each_rule()
    {
        Assert.Equal("••••4821", Masks.ShownText(JazminMaskShow.LastOf(4), "4821 0393 7712 4821"));
        Assert.Equal("••••", Masks.ShownText(JazminMaskShow.LastOf(4), "482")); // too short to show any of it
        Assert.Equal("85••••87", Masks.ShownText(JazminMaskShow.FirstAndLast(2, 2), "8501015009087"));
        Assert.Equal("•••• ••••-•••• 4821", Masks.ShownText(JazminMaskShow.KeepFormat(4), "4821 0393-7712 4821"));
        Assert.Equal("t•••••@example.com", Masks.ShownText(JazminMaskShow.KeepFormat(4), "thandi@example.com")); // an email keeps its domain
        Assert.Equal("••••50", Masks.ShownText(JazminMaskShow.LastOf(2), "61000.50"));
        Assert.Equal("••••😀", Masks.ShownText(JazminMaskShow.LastOf(1), "ab😀")); // by code points: a character is never split
        Assert.Null(Masks.ShownText(JazminMaskShow.LastOf(4), null));
        Assert.Equal("2024-03-01T10:00:00.000Z", Masks.TextOf(JazminType.DateTime, 1709287200000L));
        Assert.Equal("true", Masks.TextOf(JazminType.Bool, true));
    }

    [Fact]
    public void A_group_name_has_no_line_feed_at_its_end()
    {
        // In a .NET pattern $ also matches before a line feed that ends the text, so "mask.account\n" passed as the
        // name of a group. The JavaScript library and the core make the name from a hash of the column's name then,
        // and refuse such a name for a column group (TASKS H-90).
        Assert.Equal("mask.b4c43717363e9ee6", Masks.GroupName("account\n"));
        Assert.Equal("mask.c6ac47d6c54d865f", Masks.GroupName(new string('c', 58) + "\n"));
        Assert.Equal("mask.b4c43717363e9ee6.open", Masks.OpenGroupName(Masks.GroupName("account\n")));
        Assert.Equal("mask.589cc8587a9193c6.open", Masks.OpenGroupName("pii\n"));
        // Names that are group names stay as they were.
        Assert.Equal("mask.card", Masks.GroupName("card"));
        Assert.Equal("mask.card.open", Masks.OpenGroupName("mask.card"));
        Assert.Equal("mask." + new string('c', 59), Masks.GroupName(new string('c', 59)));
        Assert.Equal("mask.b6d04f3a8ef970c9.open", Masks.OpenGroupName(Masks.GroupName(new string('c', 59))));

        var owner = JazminKey.Generate();
        JazminColumn[] columns = [new("id", JazminType.Int), new("note", JazminType.String)];
        Dictionary<string, object?>[] rows = [new() { ["id"] = 1L, ["note"] = "n" }];
        byte[] Grouped(string name) => Write(columns, rows, new JazminWriteOptions
        {
            Key = owner,
            Access = new JazminAccessOptions { ColumnGroups = new() { [name] = ["note"] }, Grants = [new JazminGrant(owner.CreateAccessKey()) { AllRows = true, AllColumns = true }] },
        });
        foreach (var name in new[] { "pii\n", "\n", "pii\r\n", "a\nb", "pii\n\n" })
            Assert.Equal($"Invalid column group name '{name}'", Assert.Throws<JazminValidationException>(() => Grouped(name)).Message);
        Assert.NotEmpty(Grouped("pii"));
        Assert.NotEmpty(Grouped("A-z_0.9"));

        // A masked column whose name ends with a line feed is written, and read masked and unmasked as any other.
        JazminColumn[] masked = [new("id", JazminType.Int), new("account\n", JazminType.String) { Mask = new JazminMask("pay") { Show = JazminMaskShow.LastOf(4) } }];
        var key = owner.CreateAccessKey();
        var file = Write(masked, [new Dictionary<string, object?> { ["id"] = 1L, ["account\n"] = "4821 0393 7712 4821" }], new JazminWriteOptions
        {
            Key = owner,
            Access = new JazminAccessOptions { Grants = [new JazminGrant(key) { AllRows = true, AllColumns = true }] },
            Locks = new Dictionary<string, JazminLockOptions?> { ["pay"] = new() { Password = "pw", Iterations = Iterations } },
        });
        using var locked = JazminReader.Open(file, new JazminReadOptions { AccessKey = key });
        var mask = locked.Masked.Single();
        Assert.Equal(("account\n", "mask.b4c43717363e9ee6", "account\n_shown"), (mask.Column, mask.Group, mask.Shown));
        Assert.Equal("••••4821", locked.Rows().Single()[mask.Shown!]);
        Assert.DoesNotContain(locked.Columns, c => c.Name == "account\n");
        locked.Unlock("pay", password: "pw");
        Assert.Equal("4821 0393 7712 4821", locked.Rows().Single()["account\n"]);
        using var asOwner = JazminReader.Open(file, new JazminReadOptions { Key = owner });
        Assert.Equal("4821 0393 7712 4821", asOwner.Rows().Single()["account\n"]);
    }

    [Fact]
    public void The_fast_shown_text_is_the_same_as_by_code_points_for_every_rule()
    {
        string[] pieces = ["4821", " ", "-", ".", "@", "é", "ß", "Ж", "٣", "½", "x", "Z", "0", "/", "••", "名"];
        var random = new Random(7);
        JazminMaskShow[] rules = [JazminMaskShow.LastOf(0), JazminMaskShow.LastOf(4), JazminMaskShow.FirstAndLast(2, 3), JazminMaskShow.KeepFormat(0),
            JazminMaskShow.KeepFormat(4), JazminMaskShow.KeepFormat(64)];
        for (var i = 0; i < 3000; i++)
        {
            var text = string.Concat(Enumerable.Range(0, random.Next(12)).Select(_ => pieces[random.Next(pieces.Length)]));
            foreach (var rule in rules) Assert.True(Masks.ShownText(rule, text) == Masks.ShownRunes(rule, text), $"{rule.Kind} {rule.Last} '{text}'");
        }
    }

    [Fact]
    public void A_key_granted_a_masked_column_sees_it_masked_with_its_shown_and_unmasked_columns_until_it_unlocks()
    {
        var f = WriteStaff();
        using var r = AsKey(f.Path, f.Staff);
        Assert.Equal(["id", "dept", "name", "account_shown", "email_shown", "salary_unmasked"], r.Columns.Select(c => c.Name));
        Assert.Equal(
            [
                ("account", JazminType.String, "mask.account", "pay", JazminLockKind.Password, false, "account_shown", null),
                ("email", JazminType.String, "mask.email", "pay", JazminLockKind.Password, false, "email_shown", null),
                ("salary", JazminType.Decimal, "mask.salary", "hr", JazminLockKind.Online, false, null, "salary_unmasked"),
            ],
            r.Masked.Select(m => (m.Column, m.Type, m.Group, m.Lock.Id, m.Lock.Kind!.Value, m.Lock.Unlocked, m.Shown, m.Unmasked)));
        Assert.Equal([3, 3, 3], r.Masked.Select(m => m.At)); // account, email and salary come after id, dept and name
        Assert.Equal([new JazminLockInfo("hr", JazminLockKind.Online, false), new JazminLockInfo("pay", JazminLockKind.Password, false)], r.Locks);
        Assert.Equal(
            [("•••• •••• •••• 4821", "t•••••@example.com", "52000.00"), ("•••• •••• •••• 4444", "b••@example.org", null), ("9", null, null)],
            r.Rows().Select(x => (Value(x, "account_shown"), Value(x, "email_shown"), Value(x, "salary_unmasked")?.ToString())));
        Assert.Throws<JazminValidationException>(() => r.Find(JazminFilter.Eq("account", "9")).ToList()); // as for a hidden column
        Assert.Throws<JazminKeyException>(() => r.Unlock("pay", password: "nope"));

        r.Unlock("pay", password: "pw");
        Assert.Equal([3L], r.Find(JazminFilter.Eq("account", "9")).Select(x => (long)x["id"]!)); // unlocked, a column like any other
        Assert.Equal([true, true, false], r.Masked.Select(m => m.Lock.Unlocked));
        Assert.DoesNotContain(r.Columns, c => c.Name == "salary"); // its own lock still shuts salary
        r.Unlock("hr", unlockToken: JazminFile.IssueFileUnlockToken(f.Path, f.Owner, "hr"));
        Assert.Equal([(null, "52000.00"), ("61000.50", null), (null, null)],
            r.Rows().Select(x => (x["salary"]?.ToString(), x["salary_unmasked"]?.ToString())));
    }

    [Fact]
    public void A_key_not_granted_a_masked_column_sees_nothing_of_it_not_its_shown_column_nor_the_unmasked_rows_values()
    {
        var owner = JazminKey.Generate();
        var (staff, general) = (owner.CreateAccessKey(), owner.CreateAccessKey());
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-masks-").FullName, "staff.jzm");
        File.WriteAllBytes(path, Write(Columns(), Staff, new JazminWriteOptions
        {
            Key = owner, Locks = Locks(),
            Access = new JazminAccessOptions { PartitionBy = "dept", Grants = [new JazminGrant(staff), new JazminGrant(general) { Columns = ["*"] }] },
        }));
        string[] plain = ["id", "dept", "name"];
        void Sees(string when)
        {
            using (var g = AsKey(path, general))
            {
                Assert.True(g.Columns.Select(c => c.Name).SequenceEqual(plain), $"{when}: {string.Join(", ", g.Columns.Select(c => c.Name))}");
                Assert.Empty(g.Masked);
            }
            using var s = AsKey(path, staff); // every group: the masked ones and theirs (a mask given again moves its shown column last)
            Assert.Equal(new[] { "account_shown", "dept", "email_shown", "id", "name", "salary_unmasked" }, s.Columns.Select(c => c.Name).Order(StringComparer.Ordinal));
        }
        Sees("written");
        JazminFile.Compact(path, owner);
        Sees("compacted");
        JazminFile.Append(path, new JazminAppend
        {
            Key = owner, Insert = [new Dictionary<string, object?> { ["id"] = 9L, ["dept"] = "B", ["name"] = "Eve", ["account"] = "1234 5678", ["salary"] = "2.00" }],
        });
        Sees("appended");
        JazminFile.Update(path, new JazminUpdate { Key = owner, Masks = new Dictionary<string, JazminMask?> { ["account"] = new("pay") { Show = JazminMaskShow.LastOf(2) } } });
        Sees("masked again");
        JazminFile.Update(path, new JazminUpdate { Key = owner, Masks = new Dictionary<string, JazminMask?> { ["salary"] = null } });
        using (var g = AsKey(path, general)) Assert.Equal(plain, g.Columns.Select(c => c.Name));
        using (var s = AsKey(path, staff))
            Assert.Equal(new[] { "account_shown", "dept", "email_shown", "id", "name", "salary" }, s.Columns.Select(c => c.Name).Order(StringComparer.Ordinal));
    }

    [Fact]
    public void Masks_are_per_grant_and_per_partition_and_a_grant_without_the_masked_group_never_sees_it()
    {
        var f = WriteStaff();
        using (var b = AsKey(f.Path, f.DeptB))
        {
            Assert.Equal([3L], b.Rows().Select(x => (long)x["id"]!));
            b.Unlock("pay", password: "pw");
            Assert.Equal(["9"], b.Rows().Select(x => (string?)x["account"]));
        }
        var owner = JazminKey.Generate();
        var reader = owner.CreateAccessKey();
        var narrow = Write(Columns(), Staff, new JazminWriteOptions
        {
            Key = owner, Locks = Locks(),
            Access = new JazminAccessOptions { ColumnGroups = new() { ["contact"] = ["name"] }, Grants = [new JazminGrant(reader) { Columns = ["contact"] }] },
        });
        using var n = JazminReader.Open(narrow, new JazminReadOptions { AccessKey = reader });
        Assert.Empty(n.Masked);
        Assert.Empty(n.Locks);
    }

    [Fact]
    public void The_owner_sees_everything_and_rewrites_and_appends_keep_the_masks_with_new_rows_following_the_rows_filter()
    {
        var f = WriteStaff();
        using (var o = JazminReader.Open(f.Path, new JazminReadOptions { Key = f.Owner }))
        {
            Assert.Equal([("account", true), ("email", true), ("salary", true)], o.Masked.Select(m => (m.Column, m.Lock.Unlocked)));
            // The owner sees how each is masked, and every lock, also those only masked columns use.
            Assert.Equal([JazminMaskShow.KeepFormat(4), JazminMaskShow.KeepFormat(4), JazminMaskShow.None], o.Masked.Select(m => m.Show));
            Assert.Equal([false, false, true], o.Masked.Select(m => m.Rows is not null));
            Assert.Equal([("hr", JazminLockKind.Online, true), ("pay", JazminLockKind.Password, true)], o.Locks.Select(l => (l.Id, l.Kind!.Value, l.Unlocked)));
            Assert.Equal("61000.50", o.Rows().ElementAt(1)["salary"]?.ToString());
            Assert.Equal(["file-locks", "masked-columns"], o.WriterFeatures.Order(StringComparer.Ordinal));
            Assert.Empty(o.ReaderFeatures); // older readers read the file, the masked columns hidden
            Assert.Null(o.Access!.Grants![0].Columns); // a grant of every column group, the masked ones too
        }
        void Check(string when, (long, string?, string?, string?)[] expected)
        {
            using var r = AsKey(f.Path, f.Staff);
            Assert.True(r.Masked.Count == 3, when);
            r.Unlock("pay", password: "pw");
            Assert.Equal(expected, r.Rows().Select(x => ((long)x["id"]!, (string?)x["account"], (string?)x["account_shown"], x["salary_unmasked"]?.ToString())));
        }
        (long, string?, string?, string?)[] before =
            [(1, "4821 0393 7712 4821", "•••• •••• •••• 4821", "52000.00"), (2, "1111 2222 3333 4444", "•••• •••• •••• 4444", null), (3, "9", "9", null)];
        Check("written", before);
        JazminFile.Compact(f.Path, f.Owner);
        Check("compacted", before);
        JazminFile.Update(f.Path, new JazminUpdate
        {
            Key = f.Owner,
            Insert = [new Dictionary<string, object?> { ["id"] = 0L, ["dept"] = "A", ["name"] = "Dee", ["account"] = "7777 8888", ["salary"] = "1.00" }],
        });
        (long, string?, string?, string?) dee = (0, "7777 8888", "•••• 8888", "1.00");
        Check("updated", [.. before, dee]);
        JazminFile.Append(f.Path, new JazminAppend
        {
            Key = f.Owner,
            Insert = [new Dictionary<string, object?> { ["id"] = 9L, ["dept"] = "B", ["name"] = "Eve", ["account"] = "1234 5678", ["salary"] = "2.00" }],
        });
        Check("appended", [.. before, dee, (9, "1234 5678", "•••• 5678", null)]);
    }

    [Fact]
    public void A_rows_value_goes_where_the_rows_filter_says_each_time_it_is_written()
    {
        var (columns, masks, _) = Masks.ForTable(Columns(), []);
        Assert.Equal(["id", "dept", "name", "account", "email", "salary", "account_shown", "email_shown", "salary_unmasked"], columns.Select(c => c.Name));
        var masker = new RowMasker(masks, columns, null);
        (object?, object?) Written(long id, string? salary, string? unmasked)
        {
            var row = masker.Apply([id, "A", "x", null, null, salary, null, null, unmasked]);
            return (row[5], row[8]);
        }
        Assert.Equal(("5.00", null), Written(2, "5.00", null)); // matches: masked
        Assert.Equal((null, "5.00"), Written(1, "5.00", null)); // doesn't: unmasked
        Assert.Equal(("5.00", null), Written(2, null, "5.00")); // only an unmasked value, in a row that matches: masked
        Assert.Equal((null, "5.00"), Written(1, null, "5.00")); // in a row that doesn't: kept
        Assert.Equal(("5.00", null), Written(2, "5.00", "old")); // a masked value wins
    }

    [Fact]
    public void A_rows_filter_sees_the_whole_row_the_masked_column_itself_and_the_other_masked_columns()
    {
        JazminColumn Pay(string name, JazminFilter? rows = null) => new(name, JazminType.Int) { Mask = new JazminMask("a") { Rows = rows ?? JazminFilter.Gte("pay", 100L) } };
        var (columns, masks, _) = Masks.ForTable([Pay("pay"), Pay("bonus")], []);
        Assert.Equal(["pay", "bonus", "pay_unmasked", "bonus_unmasked"], columns.Select(c => c.Name));
        object?[] Written(RowMasker masker, params object?[] row) => [.. masker.Apply(row)];
        var all = new RowMasker(masks, columns, null);
        Assert.Equal([200L, 7L, null, null], Written(all, 200L, 7L, null, null));
        Assert.Equal([200L, 7L, null, null], Written(all, null, null, 200L, 7L));
        Assert.Equal([null, null, 50L, 7L], Written(all, 50L, 7L, null, null));
        Assert.Equal([null, null, 50L, 7L], Written(all, null, null, 50L, 7L));
        // With no filter (another writer's mask), which rows are masked isn't known: a value that isn't stays.
        var noFilter = new RowMasker(masks.Select(m => m with { Rows = null }).ToList(), columns, null);
        Assert.Equal([null, 5L, 200L, null], Written(noFilter, null, 5L, 200L, 7L));
        // The first mask moves a value the second one's filter names: it is matched before the move.
        var (_, lowMasks, _) = Masks.ForTable([Pay("pay"), Pay("bonus", JazminFilter.Lt("pay", 100L))], []);
        var low = new RowMasker(lowMasks, columns, null);
        Assert.Equal([null, 7L, 50L, null], Written(low, 50L, 7L, null, null));
    }

    // Cards masked in the rows marked secret, as js/test/masks.test.js and rust/jazmin/tests/update.rs have them.
    private static (JazminKey Owner, JazminAccessKey Bob, string Path) WriteCards(bool sorted = false)
    {
        var owner = JazminKey.Generate();
        var bob = owner.CreateAccessKey();
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-cards-").FullName, "cards.jzm");
        JazminColumn[] columns =
        [
            new("id", JazminType.Int),
            new("card", JazminType.String) { Mask = new JazminMask("cards") { Show = JazminMaskShow.LastOf(2), Rows = JazminFilter.Eq("kind", "secret") } },
            new("kind", JazminType.String),
        ];
        File.WriteAllBytes(path, Write(columns, [Card(1, "x1111", "secret"), Card(2, "x2222", "open")], new JazminWriteOptions
        {
            Key = owner,
            Access = new JazminAccessOptions { Grants = [new JazminGrant(bob)] },
            Locks = new Dictionary<string, JazminLockOptions?> { ["cards"] = new() { Password = "pw", Iterations = Iterations } },
            SortedBy = sorted ? ["id"] : null,
            Package = new JazminPackage { Edit = new JazminEditSettings { Key = ["id"], Columns = ["card", "kind"], Add = true } },
        }));
        return (owner, bob, path);
    }

    private static Dictionary<string, object?> Card(long id, string? card, string kind, string? unmasked = null)
    {
        var row = new Dictionary<string, object?> { ["id"] = id, ["card"] = card, ["kind"] = kind };
        if (unmasked is not null) row["card_unmasked"] = unmasked;
        return row;
    }

    private static string CardAsStored(string path, JazminKey owner, long id)
    {
        using var reader = JazminReader.Open(File.ReadAllBytes(path), new JazminReadOptions { Key = owner });
        var row = reader.Rows().Single(r => (long)r["id"]! == id);
        return string.Join(" ", new[] { "card", "card_shown", "card_unmasked" }.Select(c => row[c] ?? "-"));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void An_update_masks_a_changed_row_by_the_masks_rows_and_an_empty_value_leaves_no_old_one(bool sorted)
    {
        JazminUpdate Set(long id, params (string Column, object? Value)[] values) =>
            new() { Set = values.ToDictionary(v => v.Column, v => v.Value), Where = JazminFilter.Eq("id", id) };
        foreach (var (what, update, id, expected) in new (string, JazminUpdate, long, string)[]
        {
            ("a masked value", Set(1, ("card", "y3333")), 1, "y3333 ••••33 -"),
            ("a value not masked", Set(2, ("card", "y3333")), 2, "- - y3333"),
            ("no value, masked", Set(1, ("card", null)), 1, "- - -"),
            ("no value, not masked", Set(2, ("card", null)), 2, "- - -"),
            ("now masked", Set(2, ("kind", "secret")), 2, "x2222 ••••22 -"),
            ("no longer masked", Set(1, ("kind", "open")), 1, "- - x1111"),
            ("a new value, now masked", Set(2, ("kind", "secret"), ("card", "y3333")), 2, "y3333 ••••33 -"),
            ("moved and masked", Set(2, ("id", 8L), ("kind", "secret")), 8, "x2222 ••••22 -"),
            ("moved and emptied", Set(2, ("id", 8L), ("card", null)), 8, "- - -"),
            ("added in the other column", new JazminUpdate { Insert = [Card(3, null, "secret", "z4444")] }, 3, "z4444 ••••44 -"),
            ("given again, now masked", new JazminUpdate { Upsert = [Card(2, null, "secret", "x2222")], KeyColumns = ["id"] }, 2, "x2222 ••••22 -"),
        })
        {
            var (owner, _, path) = WriteCards(sorted);
            update.Key = owner;
            JazminFile.Update(path, update);
            Assert.True(expected == CardAsStored(path, owner, id), $"{what}: {CardAsStored(path, owner, id)}");
        }
        // Emptied with a new mask, which shows nothing.
        var again = WriteCards(sorted);
        var emptied = Set(2, ("card", null));
        emptied.Key = again.Owner;
        emptied.Masks = new Dictionary<string, JazminMask?> { ["card"] = new JazminMask("cards") { Rows = JazminFilter.Eq("kind", "secret") } };
        JazminFile.Update(again.Path, emptied);
        using var reader = JazminReader.Open(File.ReadAllBytes(again.Path), new JazminReadOptions { Key = again.Owner });
        var row = reader.Rows().Single(r => (long)r["id"]! == 2);
        Assert.Null(row["card"]);
        Assert.Null(row["card_unmasked"]);
    }

    [Fact]
    public void An_append_and_a_change_file_mask_rows_by_the_masks_rows_too()
    {
        var (owner, bob, path) = WriteCards();
        JazminFile.Append(path, new JazminAppend { Key = owner, Upsert = [Card(2, null, "secret", "x2222")], KeyColumns = ["id"] });
        Assert.Equal("x2222 ••••22 -", CardAsStored(path, owner, 2));
        void Send(string column, object? value)
        {
            byte[] change;
            using (var reader = AsKey(path, bob))
            {
                reader.Unlock("cards", password: "pw");
                change = JazminFile.WriteChanges(reader, new JazminChanges { Update = [new Dictionary<string, object?> { ["id"] = 2L, [column] = value }] });
            }
            var done = JazminFile.ApplyChanges(path, change, new JazminApplyChangesOptions { Key = owner });
            Assert.Equal((1L, 0, 0), (done.Updated, done.Conflicts.Count, done.Refused.Count));
        }
        Send("kind", "open");
        Assert.Equal("- - x2222", CardAsStored(path, owner, 2));
        Send("kind", "secret");
        Assert.Equal("x2222 ••••22 -", CardAsStored(path, owner, 2));
        Send("kind", "open");
        Send("card", null);
        Assert.Equal("- - -", CardAsStored(path, owner, 2));
    }

    [Fact]
    public void A_column_masked_in_some_rows_only_does_not_identify_a_row()
    {
        var (owner, _, path) = WriteCards();
        var before = File.ReadAllBytes(path);
        foreach (var name in new[] { "card", "card_unmasked" })
        {
            var updated = Assert.Throws<JazminValidationException>(() => JazminFile.Update(path, new JazminUpdate { Key = owner, Upsert = [Card(9, "x2222", "open")], KeyColumns = [name] }));
            Assert.Contains("masked in some rows only", updated.Message);
            var appended = Assert.Throws<JazminValidationException>(() => JazminFile.Append(path, new JazminAppend { Key = owner, Upsert = [Card(9, "x2222", "open")], KeyColumns = [name] }));
            Assert.Contains("masked in some rows only", appended.Message);
        }
        Assert.Equal(before, File.ReadAllBytes(path));
        // Unmasked in the same update, it does, and filters find its values.
        JazminFile.Update(path, new JazminUpdate
        {
            Key = owner, Upsert = [Card(9, "x2222", "open")], KeyColumns = ["card"], Delete = JazminFilter.Eq("card", "x1111"),
            Masks = new Dictionary<string, JazminMask?> { ["card"] = null },
        });
        using var reader = JazminReader.Open(File.ReadAllBytes(path), new JazminReadOptions { Key = owner });
        Assert.Equal([(9L, "x2222")], reader.Rows().Select(r => ((long)r["id"]!, (string?)r["card"])));
    }

    [Fact]
    public void An_update_unmasks_a_column_for_the_keys_that_had_it_masked_folding_its_shown_and_unmasked_columns_back()
    {
        var owner = JazminKey.Generate();
        var (staff, noMask) = (owner.CreateAccessKey(), owner.CreateAccessKey());
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-masks-").FullName, "staff.jzm");
        File.WriteAllBytes(path, Write(Columns(), Staff, new JazminWriteOptions
        {
            Key = owner, Locks = Locks(),
            Access = new JazminAccessOptions { PartitionBy = "dept", Grants = [new JazminGrant(staff), new JazminGrant(noMask) { Columns = ["*"] }] },
        }));
        JazminFile.Update(path, new JazminUpdate { Key = owner, Masks = new Dictionary<string, JazminMask?> { ["account"] = null, ["salary"] = null } });
        using (var r = AsKey(path, staff))
        {
            Assert.Equal(["id", "dept", "name", "account", "salary", "email_shown"], r.Columns.Select(c => c.Name));
            Assert.Equal(["email"], r.Masked.Select(m => m.Column));
            Assert.Equal([("4821 0393 7712 4821", "52000.00"), ("1111 2222 3333 4444", "61000.50"), ("9", null)],
                r.Rows().Select(x => ((string?)x["account"], x["salary"]?.ToString())));
        }
        using (var n = AsKey(path, noMask))
            Assert.DoesNotContain(n.Columns, c => c.Name is "account" or "salary"); // a key that never had them still hasn't
        Assert.Contains("column 'account' isn't masked", Assert.Throws<JazminValidationException>(() =>
            JazminFile.Update(path, new JazminUpdate { Key = owner, Masks = new Dictionary<string, JazminMask?> { ["account"] = null } })).Message);
    }

    [Fact]
    public void An_update_masks_a_column_anew_for_the_keys_that_saw_it_in_a_named_group_or_the_default_one()
    {
        var owner = JazminKey.Generate();
        var (contact, other) = (owner.CreateAccessKey(), owner.CreateAccessKey());
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-masks-").FullName, "people.jzm");
        File.WriteAllBytes(path, Write(
            [new("id", JazminType.Int), new("name", JazminType.String), new("phone", JazminType.String), new("email", JazminType.String)],
            [
                new Dictionary<string, object?> { ["id"] = 1L, ["name"] = "Ann", ["phone"] = "082 555 1234", ["email"] = "ann@example.com" },
                new Dictionary<string, object?> { ["id"] = 2L, ["name"] = "Ben", ["phone"] = "083 555 9876", ["email"] = "ben@example.org" },
            ],
            new JazminWriteOptions
            {
                Key = owner,
                Access = new JazminAccessOptions
                {
                    ColumnGroups = new() { ["contact"] = ["phone"] },
                    Grants = [new JazminGrant(contact) { Columns = ["*", "contact"] }, new JazminGrant(other) { Columns = ["*"] }],
                },
            }));
        JazminFile.Update(path, new JazminUpdate
        {
            Key = owner, Locks = new Dictionary<string, JazminLockOptions?> { ["pay"] = new() { Password = "pw", Iterations = Iterations } },
            Masks = new Dictionary<string, JazminMask?>
            {
                ["phone"] = new("pay") { Show = JazminMaskShow.LastOf(4) },
                ["email"] = new("pay") { Show = JazminMaskShow.KeepFormat() },
            },
        });
        using (var a = AsKey(path, contact))
        {
            Assert.Equal(["phone", "email"], a.Masked.Select(m => m.Column));
            Assert.Equal([("••••1234", "a••@example.com"), ("••••9876", "b••@example.org")], a.Rows().Select(x => ((string?)x["phone_shown"], (string?)x["email_shown"])));
            a.Unlock("pay", password: "pw");
            Assert.Equal(["082 555 1234", "083 555 9876"], a.Rows().Select(x => (string?)x["phone"]));
        }
        using (var b = AsKey(path, other))
            Assert.Equal(["email"], b.Masked.Select(m => m.Column)); // phone stays out of reach; email was in the default group
        // Given again with another rule: the shown values follow it.
        JazminFile.Update(path, new JazminUpdate { Key = owner, Masks = new Dictionary<string, JazminMask?> { ["phone"] = new("pay") { Show = JazminMaskShow.FirstAndLast(3, 2) } } });
        using (var again = AsKey(path, contact))
            Assert.Equal(["082••••34", "083••••76"], again.Rows().Select(x => (string?)x["phone_shown"]));
        Assert.Contains("Masks: no column 'nope'", Assert.Throws<JazminValidationException>(() =>
            JazminFile.Update(path, new JazminUpdate { Key = owner, Masks = new Dictionary<string, JazminMask?> { ["nope"] = new("pay") } })).Message);
    }

    // What a key sees of a table: its columns, then its masked ones, marked.
    private static string Seen(string path, JazminAccessKey key, string table)
    {
        using var reader = AsKey(path, key);
        using var t = reader.OpenTable(table);
        return string.Join(" ", t.Columns.Select(c => c.Name).Concat(t.Masked.Select(m => m.Column + "*")));
    }

    // Two tables with cards, for a key with the given column groups.
    private static (JazminKey Owner, JazminAccessKey Bob, string Path) WriteTwoTables(string[]? t, string[]? u, params string[] granted)
    {
        var owner = JazminKey.Generate();
        var bob = owner.CreateAccessKey();
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-two-").FullName, "two.jzm");
        JazminTable Table(string name, string[]? group) => new(name, [new JazminColumn("id", JazminType.Int), new JazminColumn("card", JazminType.String), new JazminColumn("note", JazminType.String)])
        {
            ColumnGroups = group is null ? [] : new() { ["priv"] = group },
        };
        using (var writer = JazminWriter.Create(path, new JazminWriteOptions
        {
            Tables = [Table("t", t), Table("u", u)],
            Key = owner, Access = new JazminAccessOptions { Grants = [new JazminGrant(bob) { Columns = granted }] },
            Locks = new Dictionary<string, JazminLockOptions?> { ["cards"] = new() { Password = "pw", Iterations = Iterations } },
        }))
        {
            writer.WriteRow(CardRow(1));
            writer.StartTable("u");
            writer.WriteRow(CardRow(1));
        }
        return (owner, bob, path);
    }

    private static Dictionary<string, JazminTableChanges> MasksOfT(JazminMask? card) =>
        new() { ["t"] = new() { Masks = new Dictionary<string, JazminMask?> { ["card"] = card } } };

    [Fact]
    public void A_column_masked_unmasked_and_masked_again_stays_with_the_keys_that_had_it()
    {
        var (owner, bob, path) = WriteTwoTables(null, null, "*");
        var mask = new JazminMask("cards") { Show = JazminMaskShow.LastOf(2) };
        const string plain = "id card note", masked = "id note card_shown card*"; // until its lock opens, it is listed as masked only
        foreach (var (card, expected) in new (JazminMask?, string)[] { (mask, masked), (null, plain), (mask, masked), (new("cards"), "id note card*"), (null, plain), (mask, masked) })
        {
            JazminFile.Update(path, new JazminUpdate { Key = owner, Tables = MasksOfT(card) });
            Assert.Equal((expected, plain), (Seen(path, bob, "t"), Seen(path, bob, "u")));
        }
    }

    [Fact]
    public void Masking_every_column_of_a_group_in_one_table_leaves_the_group_of_the_other_table_to_its_keys()
    {
        var mask = new JazminMask("cards") { Show = JazminMaskShow.LastOf(2) };
        var (owner, bob, path) = WriteTwoTables(["card"], ["card", "note"], "*", "priv");
        JazminFile.Update(path, new JazminUpdate { Key = owner, Tables = MasksOfT(mask) });
        Assert.Equal(("id note card_shown card*", "id card note"), (Seen(path, bob, "t"), Seen(path, bob, "u")));
        // Gone from the only table that has it, it is no longer named.
        var last = WriteTwoTables(["card"], null, "*", "priv");
        JazminFile.Update(last.Path, new JazminUpdate { Key = last.Owner, Tables = MasksOfT(mask) });
        using (var reader = JazminReader.Open(File.ReadAllBytes(last.Path), new JazminReadOptions { Key = last.Owner }))
            Assert.DoesNotContain("priv", reader.Access!.Grants![0].Columns!);
        Assert.Equal("id note card_shown card*", Seen(last.Path, last.Bob, "t"));
        // A table added in the same update that has the group keeps it named.
        var added = WriteTwoTables(["card"], null, "*", "priv");
        var pins = new JazminTable("v", [new JazminColumn("id", JazminType.Int), new JazminColumn("pin", JazminType.String)]) { ColumnGroups = new() { ["priv"] = ["pin"] } };
        JazminFile.Update(added.Path, new JazminUpdate
        {
            Key = added.Owner, Tables = MasksOfT(mask), AddTables = [new(pins, [new Dictionary<string, object?> { ["id"] = 1L, ["pin"] = "1" }])],
        });
        Assert.Equal("id pin", Seen(added.Path, added.Bob, "v"));
    }

    private sealed class Reports(Action<JazminWriteProgress> report) : IProgress<JazminWriteProgress>
    {
        public void Report(JazminWriteProgress value) => report(value);
    }

    [Fact]
    public void An_update_that_unmasks_a_column_sets_a_sort_column_by_its_values_masked_or_not()
    {
        var both = JazminFilter.Or(JazminFilter.Eq("card", "x1111"), JazminFilter.Eq("card", "x2222"));
        foreach (var runRows in new int?[] { null, 1 })
            foreach (var (where, ids) in new (JazminFilter, long[])[]
            {
                (JazminFilter.Eq("card", "x1111"), [2, 9]), (JazminFilter.Eq("card", "x2222"), [1, 9]), (both, [9, 9]), (JazminFilter.Eq("card", "none"), [1, 2]),
            })
                foreach (var card in new JazminMask?[] { null, new("cards") { Show = JazminMaskShow.LastOf(2) } })
                {
                    var (owner, _, path) = WriteCards(sorted: true);
                    var sorted = false;
                    var done = JazminFile.Update(path, new JazminUpdate
                    {
                        Progress = new Reports(p => sorted |= p.Stage == JazminWriteStage.Sort),
                        Key = owner, Set = new Dictionary<string, object?> { ["id"] = 9L }, Where = where, SortRunRows = runRows,
                        Masks = new Dictionary<string, JazminMask?> { ["card"] = card },
                    });
                    using var reader = JazminReader.Open(File.ReadAllBytes(path), new JazminReadOptions { Key = owner });
                    Assert.Equal(ids, reader.Rows().Select(r => (long)r["id"]!));
                    Assert.Equal(["x1111", "x2222"], reader.Rows().Select(r => (string?)r["card"]).Order());
                    Assert.Equal(ids.Count(id => id == 9), done.Updated);
                    Assert.Equal(done.Updated > (runRows ?? 2), sorted); // more rows than are held in memory are sorted
                }
        // A new sort order in the same update, for a mask that goes, is given again or is new; in memory and in runs on disk.
        var last2 = new JazminMask("cards") { Show = JazminMaskShow.LastOf(2) };
        foreach (var runRows in new int?[] { null, 1 })
            foreach (var (column, mask) in new (string, JazminMask?)[] { ("card", null), ("card", last2), ("kind", last2) })
            {
                var (owner, _, path) = WriteCards();
                JazminFile.Update(path, new JazminUpdate
                {
                    Key = owner, SortedBy = ["id"], SortRunRows = runRows, Insert = [Card(0, "x3333", "open")], Masks = new Dictionary<string, JazminMask?> { [column] = mask },
                });
                using var reader = JazminReader.Open(File.ReadAllBytes(path), new JazminReadOptions { Key = owner });
                var card = column == "card" ? "card" : "card_unmasked"; // a mask of the file that stays keeps its columns
                Assert.Equal([(0L, "x3333", "open"), (1L, column == "card" ? "x1111" : null, "secret"), (2L, "x2222", "open")],
                    reader.Rows().Select(r => ((long)r["id"]!, (string?)r[card], (string?)r["kind"])));
            }
        // A row that matches and is deleted or given again in the same update is not moved.
        var cards = WriteCards(sorted: true);
        JazminFile.Update(cards.Path, new JazminUpdate
        {
            Key = cards.Owner, Set = new Dictionary<string, object?> { ["id"] = 9L }, Where = both, Delete = JazminFilter.Eq("card", "x2222"),
            Upsert = [Card(1, "x5555", "open")], KeyColumns = ["id"], Masks = new Dictionary<string, JazminMask?> { ["card"] = null },
        });
        using var after = JazminReader.Open(File.ReadAllBytes(cards.Path), new JazminReadOptions { Key = cards.Owner });
        Assert.Equal([(1L, "x5555")], after.Rows().Select(r => ((long)r["id"]!, (string?)r["card"])));
    }

    [Fact]
    public void Exports_give_each_masked_column_as_one_column_what_it_shows_until_unlocked_and_revealed_then_its_values()
    {
        var f = WriteStaff();
        using var r = AsKey(f.Path, f.Staff);
        string Csv(bool reveal = true, IReadOnlyCollection<string>? only = null, IReadOnlyList<string>? select = null)
        {
            var (columns, rows) = r.ExportView(options: select is null ? null : new JazminQueryOptions { Select = select }, revealMasked: reveal, revealOnly: only);
            var text = new StringWriter();
            Formats.CsvFormat.Write(text, columns, rows);
            return text.ToString().Trim().ReplaceLineEndings("\n");
        }
        Assert.Equal("id,dept,name,account,email,salary\n1,A,Ann,•••• •••• •••• 4821,t•••••@example.com,52000.00\n2,A,Ben,•••• •••• •••• 4444,b••@example.org,••••\n3,B,Cas,9,,••••", Csv());
        r.Unlock("pay", password: "pw");
        Assert.Equal("id,dept,name,account,email,salary\n1,A,Ann,4821 0393 7712 4821,thandi@example.com,52000.00\n2,A,Ben,1111 2222 3333 4444,ben@example.org,••••\n3,B,Cas,9,,••••", Csv());
        Assert.StartsWith("id,dept,name,account,email,salary\n1,A,Ann,•••• •••• •••• 4821,t•••••@example.com,", Csv(reveal: false));
        Assert.StartsWith("id,dept,name,account,email,salary\n1,A,Ann,•••• •••• •••• 4821,thandi@example.com,", Csv(only: ["email"]));
        Assert.Equal("name,account\nAnn,4821 0393 7712 4821\nBen,1111 2222 3333 4444\nCas,9", Csv(select: ["name", "account"]));
        // JazminJsonStream gives them the same way.
        using var json = new Formats.JazminJsonStream(r);
        var first = System.Text.Json.JsonDocument.Parse(new StreamReader(json).ReadToEnd()).RootElement[1];
        Assert.Equal(("1111 2222 3333 4444", "••••"), (first.GetProperty("account").GetString(), first.GetProperty("salary").GetString()));
    }

    [Fact]
    public void Masks_are_checked()
    {
        var owner = JazminKey.Generate();
        var access = new JazminAccessOptions { Grants = [new JazminGrant(owner.CreateAccessKey())] };
        var locks = new Dictionary<string, JazminLockOptions?> { ["pay"] = new() { Password = "pw", Iterations = Iterations } };
        JazminColumn[] Col(JazminMask mask) => [new("id", JazminType.Int), new("account", JazminType.String) { Mask = mask }];
        string Refused(JazminColumn[] columns, JazminAccessOptions? a = null, Dictionary<string, JazminLockOptions?>? l = null, bool shared = true) =>
            Assert.Throws<JazminValidationException>(() => Write(columns, [], new JazminWriteOptions { Key = owner, Access = shared ? a ?? access : null, Locks = shared ? l ?? locks : null })).Message;

        Assert.Contains("masked columns need an access-controlled file", Refused(Col(new("pay")), shared: false));
        Assert.Contains("Column 'account': mask: no lock 'nope' (locks: pay)", Refused(Col(new("nope"))));
        Assert.Contains("needs the lock that opens it", Refused(Col(new(""))));
        Assert.Contains("Show.Last must be a whole number from 0 to 64", Refused(Col(new("pay") { Show = JazminMaskShow.LastOf(99) })));
        Assert.Contains("the shown column 'label' is not a column", Refused(Col(new("pay") { Show = JazminMaskShow.FromColumn("label") })));
        Assert.Contains("a column 'account_shown' is there already", Refused([.. Col(new("pay") { Show = JazminMaskShow.LastOf(4) }), new("account_shown", JazminType.String)]));
        Assert.Contains("a binary column can't be masked", Refused([new("id", JazminType.Int), new("photo", JazminType.Binary) { Mask = new("pay") }]));
        Assert.Contains("two column groups", Refused(Col(new("pay")), new JazminAccessOptions { Grants = access.Grants, ColumnGroups = new() { ["money"] = ["account"] } }));
        Assert.Contains("no lock 'pay'", Refused(Col(new("pay")), l: new() { ["pay"] = null }));

        // A shown column the owner fills: no rule, the values as given.
        var own = Write([.. Col(new("pay") { Show = JazminMaskShow.FromColumn("label") }), new("label", JazminType.String)],
            [new Dictionary<string, object?> { ["id"] = 1L, ["account"] = "12345", ["label"] = "Savings ending 45" }],
            new JazminWriteOptions { Key = owner, Access = access, Locks = locks });
        using var r = JazminReader.Open(own, new JazminReadOptions { AccessKey = access.Grants[0].Key });
        Assert.Equal([(1L, "Savings ending 45")], r.Rows().Select(x => ((long)x["id"]!, (string?)x["label"])));
        Assert.Equal(["id", "label"], r.Columns.Select(c => c.Name));
        Assert.Equal("label", r.Masked[0].Shown);
    }

    private static JazminColumn[] CardColumns(JazminMask? mask, string name = "card") =>
        [new("id", JazminType.Int), new(name, JazminType.String) { Mask = mask }, new("note", JazminType.String)];

    private static Dictionary<string, object?> CardRow(long id) => new() { ["id"] = id, ["card"] = "x1111", ["note"] = "private" };

    private static string RowsSeen(string path, JazminAccessKey key, string table)
    {
        using var r = JazminReader.Open(File.ReadAllBytes(path), new JazminReadOptions { AccessKey = key, Table = table, CheckClockRollback = false });
        return string.Join(" | ", r.Rows().Select(x => string.Join(" ", r.Columns.Select(c => x[c.Name]))));
    }

    // A mask's groups with other columns in them gave keys those columns (releases 1.7.0 to 1.8.7): refused, in any table.
    [Theory]
    [InlineData("t", "mask.card", "note", true)]
    [InlineData("t", "mask.card.open", "note", true)]
    [InlineData("t", "mask.card.open", "note", false)]
    [InlineData("u", "mask.card", "note", true)]
    [InlineData("u", "mask.card", "card", true)]
    [InlineData("u", "mask.card.open", "note", true)]
    [InlineData("u", "mask.card.open", "note", false)]
    public void A_mask_is_refused_when_its_column_groups_have_other_columns(string where, string group, string column, bool shows)
    {
        var owner = JazminKey.Generate();
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-clash-").FullName, "clash.jzm");
        var mask = shows ? new JazminMask("pay") { Show = JazminMaskShow.LastOf(2) } : new JazminMask("pay");
        JazminTable Table(string name, JazminMask? m) =>
            new(name, CardColumns(name == "t" ? m : null)) { ColumnGroups = name == where ? new() { [group] = [column] } : new() };
        void Create(params JazminTable[] tables)
        {
            using var writer = JazminWriter.Create(path, new JazminWriteOptions
            {
                Key = owner, Tables = tables, Access = new JazminAccessOptions { Grants = [new JazminGrant(owner.CreateAccessKey()) { Columns = ["*"] }] },
                Locks = new Dictionary<string, JazminLockOptions?> { ["pay"] = new() { Password = "pw", Iterations = Iterations } },
            });
            for (var i = 0; i < tables.Length; i++)
            {
                if (i > 0) writer.StartTable(tables[i].Name);
                writer.WriteRow(CardRow(1));
            }
            writer.Finish();
        }
        void Refused(Action action) => Assert.Equal(
            $"Column 'card': mask: the column group '{group}' that it needs has other columns, in table '{where}': give that group another name",
            Assert.Throws<JazminValidationException>(action).Message);

        Refused(() => Create(Table("t", mask), Table("u", null)));
        // In an update the file stays as it was, also when the group comes with a table added beside a masked column.
        Create(Table("t", null), Table("u", null));
        var before = File.ReadAllBytes(path);
        Refused(() => JazminFile.Update(path, new JazminUpdate
        {
            Key = owner, Tables = new Dictionary<string, JazminTableChanges> { ["t"] = new() { Masks = new Dictionary<string, JazminMask?> { ["card"] = mask } } },
        }));
        Assert.Equal(before, File.ReadAllBytes(path));
        if (where != "u") return;
        Create(Table("t", mask));
        Refused(() => JazminFile.Update(path, new JazminUpdate { Key = owner, AddTables = [new(Table("u", null), [CardRow(1)])] }));
    }

    [Fact]
    public void A_mask_is_refused_when_its_group_is_another_masks()
    {
        var owner = JazminKey.Generate();
        var options = new JazminWriteOptions
        {
            Key = owner, Access = new JazminAccessOptions { Grants = [new JazminGrant(owner.CreateAccessKey())] },
            Locks = new Dictionary<string, JazminLockOptions?> { ["pay"] = new() { Password = "pw", Iterations = Iterations } },
        };
        foreach (var mask in new[] { new JazminMask("pay"), new JazminMask("pay") { Show = JazminMaskShow.LastOf(2) } })
            Assert.Contains("the column group 'mask.card.open' that it needs has other columns: give", Assert.Throws<JazminValidationException>(
                () => Write([.. CardColumns(mask), new("card.open", JazminType.String) { Mask = new("pay") }], [], options)).Message);
        // Other names are no matter, nor a masked group given with only the masked column in it.
        var bob = owner.CreateAccessKey();
        var fine = Write(CardColumns(new JazminMask("pay") { Show = JazminMaskShow.LastOf(2) }), [CardRow(1)], new JazminWriteOptions
        {
            Key = owner, Locks = options.Locks,
            Access = new JazminAccessOptions { ColumnGroups = new() { ["mask.card"] = ["card"], ["cards"] = ["note"] }, Grants = [new JazminGrant(bob) { Columns = ["*"] }] },
        });
        using var r = JazminReader.Open(fine, new JazminReadOptions { AccessKey = bob });
        Assert.Equal(["id"], r.Columns.Select(c => c.Name));
    }

    [Fact]
    public void A_file_of_an_earlier_release_whose_mask_shares_a_column_group_is_still_updated_and_appended_to()
    {
        var keys = System.Text.Json.Nodes.JsonNode.Parse(File.ReadAllText(System.IO.Path.Combine(InteropTests.Dir, "keys.json")))!;
        var (owner, bob) = (JazminKey.Parse((string)keys["key"]!), JazminAccessKey.Parse((string)keys["bob"]!));
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-clash-").FullName, "old.jzm");
        File.Copy(System.IO.Path.Combine(InteropTests.Dir, "updates", "js-1.8.7-mask-group-clash.jzm"), path);
        JazminFile.Update(path, new JazminUpdate { Key = owner, Table = "t", Insert = [CardRow(2)] });
        JazminFile.Append(path, new JazminAppend { Key = owner, Table = "u", Insert = [CardRow(2)] });
        JazminFile.Compact(path, owner);
        Assert.Equal("1 t ••••11 | 2 private ••••11", RowsSeen(path, bob, "t"));
        Assert.Equal("1 x1111 u | 2 x1111 private", RowsSeen(path, bob, "u"));
        // Its mask given again is checked.
        Assert.Contains("'mask.card.open' that it needs has other columns, in table 'u'", Assert.Throws<JazminValidationException>(() => JazminFile.Update(path, new JazminUpdate
        {
            Key = owner, Tables = new Dictionary<string, JazminTableChanges> { ["t"] = new() { Masks = new Dictionary<string, JazminMask?> { ["card"] = new("cards") } } },
        })).Message);
        // With the mask, keys lose its open group, in every table: they may have been given it by the mask only.
        JazminFile.Update(path, new JazminUpdate { Key = owner, Tables = MasksOfT(null) });
        Assert.Equal(("1 x1111 t | 2 x1111 private", "1 x1111 | 2 x1111"), (RowsSeen(path, bob, "t"), RowsSeen(path, bob, "u")));
    }

    [Fact]
    public void Removing_a_mask_that_shows_nothing_takes_its_open_group_from_keys_too_in_every_table()
    {
        var keys = System.Text.Json.Nodes.JsonNode.Parse(File.ReadAllText(System.IO.Path.Combine(InteropTests.Dir, "keys.json")))!;
        var (owner, bob) = (JazminKey.Parse((string)keys["key"]!), JazminAccessKey.Parse((string)keys["bob"]!));
        var path = System.IO.Path.Combine(Directory.CreateTempSubdirectory("jazmin-clash-").FullName, "old.jzm");
        File.Copy(System.IO.Path.Combine(InteropTests.Dir, "updates", "js-1.8.7-mask-group-clash-bare.jzm"), path);
        Assert.Equal(("id note card*", "id card note"), (Seen(path, bob, "t"), Seen(path, bob, "u"))); // note of u was never granted
        JazminFile.Update(path, new JazminUpdate { Key = owner, Tables = MasksOfT(null) });
        Assert.Equal(("id card note", "id card"), (Seen(path, bob, "t"), Seen(path, bob, "u")));
    }

    [Fact]
    public void An_unlock_reaches_the_readers_of_the_files_other_tables_opened_before_it()
    {
        var owner = JazminKey.Generate();
        var key = owner.CreateAccessKey();
        var stream = new MemoryStream();
        using (var writer = new JazminWriter(stream, new JazminWriteOptions
        {
            Tables = [new JazminTable("notes", [new JazminColumn("n", JazminType.Int)]), new JazminTable("people", Columns())],
            Key = owner, Access = new JazminAccessOptions { Grants = [new JazminGrant(key)] }, Locks = Locks(),
        }, leaveOpen: true))
        {
            writer.WriteValues(1L);
            writer.StartTable("people");
            foreach (var row in Staff) writer.WriteRow(row);
        }
        using var notes = JazminReader.Open(stream.ToArray(), new JazminReadOptions { AccessKey = key });
        using var people = notes.OpenTable("people");
        Assert.Empty(notes.Masked);
        Assert.Equal(3, people.Masked.Count);
        Assert.DoesNotContain(people.Columns, c => c.Name == "account");
        notes.Unlock("pay", password: "pw");
        Assert.Equal(["4821 0393 7712 4821", "1111 2222 3333 4444", "9"], people.Rows().Select(x => (string?)x["account"]));
    }

    [Fact]
    public void The_package_says_how_viewers_show_revealed_values_by_column_and_is_checked()
    {
        var owner = JazminKey.Generate();
        JazminWriteOptions Options(JazminPackage package) => new()
        {
            Key = owner, Access = new JazminAccessOptions { Grants = [new JazminGrant(owner.CreateAccessKey())] }, Locks = Locks(),
            Files = [new JazminFileInput("index.html", "<p>Staff</p>"u8.ToArray())], Package = package,
        };
        var view = new JazminMaskView { Reveal = JazminMaskReveal.Column, Seconds = 0, WhenHidden = true, IdleSeconds = 120, Export = false };
        var bytes = Write(Columns(), Staff, Options(new JazminPackage { Entry = "index.html", Masks = new Dictionary<string, JazminMaskView> { ["salary"] = view } }));
        using (var r = JazminReader.Open(bytes, new JazminReadOptions { Key = owner }))
            Assert.Equal(view, r.Package!.Masks!["salary"]);
        Assert.Contains("a whole number of seconds from 0 to 86400", Assert.Throws<JazminValidationException>(() =>
            Write(Columns(), Staff, Options(new JazminPackage { Masks = new Dictionary<string, JazminMaskView> { ["salary"] = new() { Seconds = -1 } } }))).Message);
    }
}
