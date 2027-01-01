using Jazmin.Formats;
using System.Globalization;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Nodes;
using Jazmin.Query;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// Reads the files written by the JavaScript library (spec/fixtures/js-*.jzm) and writes
/// dotnet-*.jzm for the JavaScript tests to read, all checked against spec/fixtures/dataset.json.
/// </summary>
[Collection("Fixture files")] // writes the dotnet-*.jzm fixtures that StorageTests reads: not at the same time (Windows refuses)
public class InteropTests
{
    internal static readonly string Dir = FindFixtures();

    /// <summary>
    /// Where the dotnet-*.jzm files are written. Only when JAZMIN_WRITE_FIXTURES=1 (as in CI, or when
    /// regenerating fixtures after a format change) do they replace the shared files that the
    /// JavaScript tests read; otherwise a temp folder is used, so local test runs leave the repo clean.
    /// Other test classes run beside this one, so they must not read spec/fixtures/dotnet-*.jzm: the file
    /// may be being rewritten (on Linux the writer's lock then fails, elsewhere a reader may see half a file).
    /// </summary>
    private static readonly string OutDir = Environment.GetEnvironmentVariable("JAZMIN_WRITE_FIXTURES") == "1"
        ? Dir
        : Directory.CreateTempSubdirectory("jazmin-fixtures-").FullName;
    private static readonly JsonObject Dataset = JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "dataset.json")))!.AsObject();
    private static readonly JsonObject Keys = JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "keys.json")))!.AsObject();

    private static string FindFixtures()
    {
        for (var dir = new DirectoryInfo(AppContext.BaseDirectory); dir is not null; dir = dir.Parent)
        {
            var candidate = Path.Combine(dir.FullName, "spec", "fixtures");
            if (File.Exists(Path.Combine(candidate, "dataset.json"))) return candidate;
        }
        throw new InvalidOperationException("spec/fixtures/dataset.json not found - run `node scripts/make-fixtures.js` in js/");
    }

    private static List<JazminColumn> DatasetColumns() => Dataset["columns"]!.AsArray().Select(c => new JazminColumn(
        (string)c!["name"]!, TypeNames.Parse((string)c["type"]!))
    {
        Nullable = (bool?)c["nullable"] ?? true,
        Description = (string?)c["description"],
        Attributes = c["attributes"]?.DeepClone().AsObject(),
        Indexes = c["index"]?.AsArray().Select(k => TypeNames.ParseIndex((string)k!)!.Value).ToArray() ?? Array.Empty<JazminIndexKind>(),
    }).ToList();

    private static List<JsonObject> DatasetRows() => Dataset["rows"]!.AsArray().Select(r => r!.AsObject()).ToList();

    /// <summary>Appended fixtures: rows [0, AppendSplit) written, the rest appended, then ids &lt; 10 deleted.</summary>
    private const int AppendSplit = 400;

    /// <summary>
    /// *-many-partitions-access.jzm: rows [0, 100) written partitioned by id (more partitions than the header lists, so a
    /// partition table), then rows up to 120 appended (a delta) and ids &lt; 10 deleted.
    /// </summary>
    private static readonly (int Written, int Total) PartitionsSplit = (100, 120);

    private static bool AppendedLive(JsonObject r) => long.Parse((string)r["id"]!, CultureInfo.InvariantCulture) >= 10;

    /// <summary>Dataset rows a fixture should contain, in its order.</summary>
    private static List<JsonObject> LiveRows(string file) =>
        file.Contains("-regrouped") ? RegroupedOrder(DatasetRows())
        : file.Contains("-many-partitions") ? DatasetRows().Take(PartitionsSplit.Total).Where(AppendedLive).ToList()
        : file.Contains("-appended") ? DatasetRows().Where(AppendedLive).ToList()
        : DatasetRows();

    /// <summary>
    /// *-regrouped-access.jzm: the dataset written with the access fixture's options, ChunkRows 64 and Regroup (issue
    /// #275). The order both writers store its rows in: rows held per partition (country), a partition's rows written
    /// once it holds ChunkRows, the rest at the end, the partition held first first (no limit is reached with 500 rows).
    /// Mirrored in js/test/fixture-helpers.js (regroupedOrder).
    /// </summary>
    private static List<JsonObject> RegroupedOrder(List<JsonObject> rows, int chunkRows = 64)
    {
        var held = new List<(string? Country, List<JsonObject> Rows)>();
        var stored = new List<JsonObject>();
        foreach (var row in rows)
        {
            var country = (string?)row["country"];
            var at = held.FindIndex(h => h.Country == country);
            if (at < 0)
            {
                held.Add((country, []));
                at = held.Count - 1;
            }
            held[at].Rows.Add(row);
            if (held[at].Rows.Count < chunkRows) continue;
            stored.AddRange(held[at].Rows);
            held.RemoveAt(at);
        }
        foreach (var (_, list) in held) stored.AddRange(list);
        return stored;
    }

    /// <summary>Canonical text of a dataset cell (int as string, datetime ISO, binary base64...).</summary>
    private static string Canonical(JazminType type, JsonNode? node) => node is null ? "<null>" : type switch
    {
        JazminType.Float => ((double)node).ToString("R", CultureInfo.InvariantCulture),
        JazminType.Bool => (bool)node ? "true" : "false",
        JazminType.Json => node.ToJsonString(),
        JazminType.DateTime => DateTime.Parse((string)node!, CultureInfo.InvariantCulture, DateTimeStyles.AdjustToUniversal).ToString("O"),
        _ => (string)node!,
    };

    private static string Canonical(JazminType type, object? value) => value switch
    {
        null => "<null>",
        double d => d.ToString("R", CultureInfo.InvariantCulture),
        bool b => b ? "true" : "false",
        JsonNode n => n.ToJsonString(),
        DateTime dt => dt.ToString("O"),
        byte[] bytes => Convert.ToBase64String(bytes),
        long l => l.ToString(CultureInfo.InvariantCulture),
        _ => (string)value,
    };

    private static object? FromDataset(JazminType type, JsonNode? node) => node is null ? null : type switch
    {
        JazminType.Int => long.Parse((string)node!, CultureInfo.InvariantCulture),
        JazminType.Float => (double)node,
        JazminType.Bool => (bool)node,
        JazminType.DateTime => DateTime.Parse((string)node!, CultureInfo.InvariantCulture, DateTimeStyles.AdjustToUniversal),
        JazminType.Binary => Convert.FromBase64String((string)node!),
        JazminType.Json => node.DeepClone(),
        _ => (string)node!,
    };

    private static JazminReadOptions OptionsFor(string file) =>
        file.EndsWith("-key.jzm") ? new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) }
        : file.EndsWith("-password.jzm") ? new JazminReadOptions { Password = (string)Keys["password"]! }
        : new JazminReadOptions();

    private static void AssertMatchesDataset(string file, string? dir = null)
    {
        using var reader = JazminReader.Open(Path.Combine(dir ?? Dir, file), OptionsFor(file));
        var columns = DatasetColumns();
        Assert.Equal(columns.Select(c => (c.Name, c.Type)), reader.Columns.Select(c => (c.Name, c.Type)));
        Assert.True(JsonNode.DeepEquals(Dataset["metadata"], reader.Metadata));

        var expected = LiveRows(file);
        var actual = reader.Rows().ToList();
        Assert.Equal(expected.Count, actual.Count);
        for (var r = 0; r < expected.Count; r++)
            foreach (var c in columns)
                Assert.Equal(Canonical(c.Type, expected[r][c.Name]), Canonical(c.Type, actual[r][c.Name]));

        void ExpectIds(JazminFilter filter, Func<JsonObject, bool> predicate) => Assert.Equal(
            expected.Where(predicate).Select(x => (string)x["id"]!),
            reader.Find(filter).Select(x => ((long)x["id"]!).ToString(CultureInfo.InvariantCulture)));

        ExpectIds(JazminFilter.Eq("country", "BW"), x => (string?)x["country"] == "BW");
        ExpectIds(JazminFilter.IContains("name", "johnson"), x => ((string?)x["name"])?.Contains("johnson", StringComparison.OrdinalIgnoreCase) == true);
        ExpectIds(JazminFilter.Gte("joined", "2015-03-01T00:00:00.000Z") & JazminFilter.Lt("joined", "2015-03-05T00:00:00.000Z"),
            x => x["joined"] is not null && string.CompareOrdinal((string)x["joined"]!, "2015-03-01T00:00:00.000Z") >= 0
                 && string.CompareOrdinal((string)x["joined"]!, "2015-03-05T00:00:00.000Z") < 0);
        ExpectIds(JazminFilter.Gt("id", "9007199254740992"), x => long.Parse((string)x["id"]!, CultureInfo.InvariantCulture) > 9007199254740992L);
        ExpectIds(JazminFilter.Eq("active", true) & JazminFilter.Gt("score", 50.0),
            x => (bool?)x["active"] == true && x["score"] is not null && (double)x["score"]! > 50);
        if (!file.Contains("-appended"))
        {
            // The shared export shape gives the same output from files written by either library.
            var shape = JazminShape.Parse(File.ReadAllText(Path.Combine(Dir, "shape.json")));
            var expectedShape = JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "shape-expected.json")));
            var actualShape = JsonNode.Parse(shape.ToJson(reader));
            Assert.True(JsonNode.DeepEquals(expectedShape, actualShape), actualShape!.ToJsonString());
        }
        if (file.Contains("-paged"))
        {
            // A prefix lookup and a null lookup across the pages of paged indexes.
            ExpectIds(JazminFilter.StartsWith("name", "Person 1"), x => ((string?)x["name"])?.StartsWith("Person 1", StringComparison.Ordinal) == true);
            ExpectIds(JazminFilter.IsNull("country"), x => x["country"] is null);
        }
    }

    private static JazminAccessOptions AccessFixture() => new()
    {
        PartitionBy = "country",
        ColumnGroups = new() { ["pii"] = ["balance", "blob"] },
        Grants =
        [
            new JazminGrant(JazminAccessKey.Parse((string)Keys["bob"]!)) { Rows = ["ZA"], Columns = ["*"], Label = "Bob" },
            new JazminGrant(JazminAccessKey.Parse((string)Keys["sally"]!)) { Rows = ["BW", "NA"], Label = "Sally" },
            new JazminGrant(JazminAccessKey.Parse((string)Keys["carol"]!)) { Columns = ["*"], Label = "Carol", Mode = JazminGrantMode.Online, Expires = FixtureExpiry },
            new JazminGrant(JazminAccessKey.Parse((string)Keys["erin"]!)) { Columns = ["*"], Label = "Erin", Expires = FixtureExpiry },
        ],
    };

    private static readonly DateTimeOffset FixtureExpiry = new(2099, 1, 1, 0, 0, 0, TimeSpan.Zero);

    /// <summary>Access options for *-many-partitions-access.jzm (mirrored in js/test/fixture-helpers.js).</summary>
    private static JazminAccessOptions PartitionsFixture() => new()
    {
        PartitionBy = "id",
        ColumnGroups = new() { ["pii"] = ["balance", "blob"] },
        Grants =
        [
            new JazminGrant(JazminAccessKey.Parse((string)Keys["bob"]!)) { Rows = ["7", "42", "105"], Columns = ["*"], Label = "Bob" },
            new JazminGrant(JazminAccessKey.Parse((string)Keys["sally"]!)) { Label = "Sally" },
        ],
    };

    // ---- embedded files, mirrored from js/test/fixture-helpers.js --------------------------------------

    private static List<JazminFileInput> FixtureFiles()
    {
        var pattern = Enumerable.Range(0, 600_000).Select(i => (byte)((i * 31 + 7) & 255)).ToArray();
        return
        [
            new JazminFileInput("index.html", System.Text.Encoding.UTF8.GetBytes("<h1>JAZMIN interop</h1>")),
            new JazminFileInput("docs/za.bin", pattern) { Groups = ["ZA"] },
            new JazminFileInput("docs/shared.bin", pattern) { Groups = ["BW", "NA"] },
            new JazminFileInput("img/logo.svg", System.Text.Encoding.UTF8.GetBytes("<svg xmlns=\"http://www.w3.org/2000/svg\"/>")) { Groups = ["template"] },
            new JazminFileInput("empty.txt", []),
        ];
    }

    // ---- stored files behind locks (spec 6.8.1), mirrored from lockFixtureFiles and FIXTURE_LOCKS in fixture-helpers.js ----

    private static List<JazminFileInput> LockFixtureFiles()
    {
        var pattern = Enumerable.Range(0, 600_000).Select(i => (byte)((i * 17 + 3) & 255)).ToArray();
        byte[] Text(string text) => System.Text.Encoding.UTF8.GetBytes(text);
        return
        [
            new JazminFileInput("index.html", Text("<h1>JAZMIN locks</h1>")),
            new JazminFileInput("img/logo.svg", Text("<svg xmlns=\"http://www.w3.org/2000/svg\"/>")) { Groups = ["template"] },
            new JazminFileInput("contracts/za.txt", Text("Contract for ZA")) { Groups = ["ZA"], Lock = "contracts" },
            new JazminFileInput("contracts/terms.txt", Text("Terms for every reader")) { Lock = "contracts" },
            new JazminFileInput("pay/slips.bin", pattern) { Groups = ["BW", "NA"], Lock = "payroll" },
            new JazminFileInput("board/minutes.txt", Text("Minutes of the board")) { Lock = "board" },
        ];
    }

    private static void AssertLocks(string path)
    {
        var files = LockFixtureFiles().ToDictionary(f => f.Path, f => f.Content!);
        // The owner key opens every lock.
        using (var owner = JazminReader.Open(path, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) }))
        {
            Assert.Equal(["board:Both:True", "contracts:Password:True", "payroll:Online:True"], owner.Locks.Select(l => $"{l.Id}:{l.Kind}:{l.Unlocked}"));
            Assert.Equal("https://pay.example/unlock", owner.Locks[2].KeyService);
            Assert.Equal("https://keys.example/jazmin", owner.Locks[0].KeyService);
            foreach (var (name, content) in files) Assert.Equal(content, owner.ReadFile(name));
        }
        // Bob sees the files of ZA: the lock on the payroll file is not his to know of.
        using var bob = JazminReader.Open(path, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["bob"]!), CheckClockRollback = false });
        Assert.Equal(["board:Both:False", "contracts:Password:False"], bob.Locks.Select(l => $"{l.Id}:{l.Kind}:{l.Unlocked}"));
        Assert.Equal(files["index.html"], bob.ReadFile("index.html"));
        Assert.Throws<JazminFileLockedException>(() => bob.ReadFile("contracts/za.txt"));
        Assert.Throws<JazminKeyException>(() => bob.Unlock("contracts", password: "not the password"));
        Assert.Throws<JazminFileLockedException>(() => bob.ReadFile("contracts/terms.txt"));
        bob.Unlock("contracts", password: "open-contracts");
        Assert.Equal(files["contracts/za.txt"], bob.ReadFile("contracts/za.txt"));
        Assert.Equal(files["contracts/terms.txt"], bob.ReadFile("contracts/terms.txt"));
        Assert.Throws<JazminFileLockedException>(() => bob.ReadFile("board/minutes.txt"));
    }

    [Theory]
    [InlineData("js-locks-access.jzm")]
    [InlineData("rust-locks-access.jzm")] // written by the Rust core (rust/jazmin, tests/writer.rs)
    public void ReadsLockedFilesWrittenByJavaScript(string file) => AssertLocks(Path.Combine(Dir, file));

    [Fact]
    public void WritesLockedFilesForJavaScript()
    {
        var columns = DatasetColumns();
        var path = Path.Combine(OutDir, "dotnet-locks-access.jzm");
        using (var writer = JazminWriter.Create(path, columns, new JazminWriteOptions
        {
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = JazminKey.Parse((string)Keys["key"]!),
            Access = FilesAccessFixture(),
            Files = LockFixtureFiles(),
            Package = new JazminPackage { Entry = "index.html", Title = "Interop locks", KeyService = "https://keys.example/jazmin" },
            Locks = new Dictionary<string, JazminLockOptions?>
            {
                ["contracts"] = new() { Password = "open-contracts", Iterations = 1000 },
                ["payroll"] = new() { Online = true, KeyService = "https://pay.example/unlock" },
                ["board"] = new() { Password = "board-password", Online = true, Iterations = 1000 },
            },
        }))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
        }
        AssertAccessViews("dotnet-locks-access.jzm", OutDir);
        AssertLocks(path);
    }

    // ---- masked columns (spec 7.6.8), mirrored from maskFixtureColumns, MASK_LOCKS and masksAccessFixture in fixture-helpers.js ----

    private static string Described(JazminMaskedColumn m) => $"{m.Column}:{m.Type}:{m.Group}:{m.Lock.Id}:{m.Lock.Kind}:{m.Lock.Unlocked}:{m.Shown}:{m.Unmasked}:{m.At}";

    private static void AssertMasks(string path)
    {
        // The owner sees every column, and how each is masked.
        using (var owner = JazminReader.Open(path, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) }))
        {
            Assert.Equal(["id", "name", "country", "score", "balance", "joined", "active", "blob", "extra", "name_shown", "name_unmasked"], owner.Columns.Select(c => c.Name));
            Assert.Equal(
                ["name:String:mask.name:names:Online:True:name_shown:name_unmasked:1", "score:Float:mask.score:scores:Password:True:::3", "joined:DateTime:mask.joined:dates:Both:True:::5"],
                owner.Masked.Select(Described));
        }
        // Bob was granted two of the three: listed, and not among his columns until their locks are opened.
        using var bob = JazminReader.Open(path, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["bob"]!), CheckClockRollback = false });
        Assert.Equal(["id", "country", "active", "extra", "name_shown", "name_unmasked"], bob.Columns.Select(c => c.Name));
        Assert.Equal(["name:String:mask.name:names:Online:False:name_shown:name_unmasked:1", "score:Float:mask.score:scores:Password:False:::2"], bob.Masked.Select(Described));
        Assert.Equal(["names:Online:False", "scores:Password:False"], bob.Locks.Select(l => $"{l.Id}:{l.Kind}:{l.Unlocked}"));
        Assert.Throws<JazminKeyException>(() => bob.Unlock("scores", password: "not the password"));
        bob.Unlock("scores", password: "see-scores");
        Assert.Equal(["id", "country", "score", "active", "extra", "name_shown", "name_unmasked"], bob.Columns.Select(c => c.Name));
        var row = bob.Find(JazminFilter.Eq("id", 155L)).Single();
        Assert.Equal(-1.25, row["score"]);
        Assert.StartsWith("P••••", (string)row["name_shown"]!);
        Assert.Null(row["name_unmasked"]);
        Assert.Equal("Person 5 Smith", bob.Find(JazminFilter.Eq("id", 5L)).Single()["name_unmasked"]);
        // Erin was granted none: to her the file has no masked column and no lock.
        using var erin = JazminReader.Open(path, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["erin"]!), CheckClockRollback = false });
        Assert.Empty(erin.Masked);
        Assert.Empty(erin.Locks);
        Assert.Equal(["id", "country", "active", "extra"], erin.Columns.Select(c => c.Name));
    }

    [Theory]
    [InlineData("js-masks-access.jzm")]
    [InlineData("rust-masks-access.jzm")] // written by the Rust core (rust/jazmin, tests/writer.rs)
    public void ReadsMaskedColumnsWrittenByJavaScript(string file) => AssertMasks(Path.Combine(Dir, file));

    [Fact]
    public void WritesMaskedColumnsForJavaScript()
    {
        var masks = new Dictionary<string, JazminMask>
        {
            ["score"] = new("scores"),
            ["name"] = new("names") { Show = JazminMaskShow.FirstAndLast(1, 2), Rows = JazminFilter.Gte("id", 100L) },
            ["joined"] = new("dates"),
        };
        var columns = DatasetColumns().Select(c => masks.TryGetValue(c.Name, out var mask)
            ? new JazminColumn(c.Name, c.Type) { Nullable = c.Nullable, Description = c.Description, Attributes = c.Attributes, Indexes = c.Indexes, Mask = mask }
            : c).ToList();
        var access = AccessFixture();
        var bob = access.Grants[0];
        access.Grants[0] = new JazminGrant(bob.Key) { Rows = bob.Rows, Columns = ["*", "mask.score", "mask.name"], Label = bob.Label };
        var path = Path.Combine(OutDir, "dotnet-masks-access.jzm");
        using (var writer = JazminWriter.Create(path, columns, new JazminWriteOptions
        {
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = JazminKey.Parse((string)Keys["key"]!),
            Access = access,
            Locks = new Dictionary<string, JazminLockOptions?>
            {
                ["scores"] = new() { Password = "see-scores", Iterations = 1000 },
                ["names"] = new() { Online = true },
                ["dates"] = new() { Password = "see-dates", Online = true, Iterations = 1000 },
            },
        }))
        {
            foreach (var row in DatasetRows())
                writer.WriteRow(columns.ToDictionary(c => c.Name, c => FromDataset(c.Type, row[c.Name])));
        }
        AssertMasks(path);
    }

    // A document (format 1.4): what viewers may do with its files, and page settings for its PDFs. Mirrored from
    // DOCUMENT_FILES and DOCUMENT_PACKAGE in js/test/fixture-helpers.js.
    private static List<JazminFileInput> DocumentFiles() =>
    [
        new JazminFileInput("index.html", System.Text.Encoding.UTF8.GetBytes("<h1>JAZMIN interop document</h1>"))
        {
            Actions = new JazminFileActions { Print = false, PdfSettings = new JazminPdfSettings { Format = "A5", Margin = new JazminPdfMargin { Top = "12mm" } } },
        },
        new JazminFileInput("data.csv", System.Text.Encoding.UTF8.GetBytes("a,b\n1,2\n")) { Actions = new JazminFileActions { Open = false, Save = false } },
        new JazminFileInput("logo.svg", System.Text.Encoding.UTF8.GetBytes("<svg xmlns=\"http://www.w3.org/2000/svg\"/>")),
    ];

    private static readonly JazminPackage DocumentPackage = new()
    {
        Entry = "index.html", Title = "Document", Pdf = new JazminPdfSettings { Format = "Letter", Landscape = true, Scale = 0.9 },
    };

    private static void AssertDocument(string path)
    {
        using var reader = JazminReader.Open(path, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        var expected = DocumentFiles();
        Assert.Equal(expected.ToDictionary(f => f.Path, f => f.Actions), reader.Files.ToDictionary(f => f.Path, f => f.Actions));
        foreach (var f in expected) Assert.Equal(f.Content, reader.ReadFile(f.Path));
        Assert.Equal(DocumentPackage.Entry, reader.Package!.Entry);
        Assert.Equal(DocumentPackage.Title, reader.Package.Title);
        Assert.Equal(DocumentPackage.Pdf, reader.Package.Pdf);
    }

    [Fact]
    public void ReadsADocumentsFileActionsWrittenByJavaScript() => AssertDocument(Path.Combine(Dir, "js-document-key.jzm"));

    /// <summary>The same document written by the Rust core (rust/jazmin, tests/writer.rs).</summary>
    [Fact]
    public void ReadsADocumentsFileActionsWrittenByTheRustCore()
    {
        AssertDocument(Path.Combine(Dir, "rust-document-key.jzm"));
        AssertMatchesDataset("rust-document-key.jzm");
    }

    /// <summary>Every fixture's reader features (spec 3.2): compact indexes and nested columns, by both libraries; none for the rest.</summary>
    [Fact]
    public void ReaderFeatures_AreWhatEachFixtureNeeds()
    {
        var names = Directory.GetFiles(Dir, "*.jzm").Select(Path.GetFileName).ToList();
        Assert.True(names.Count >= 40);
        foreach (var name in names)
        {
            var path = Path.Combine(Dir, name!);
            var info = JazminFile.Inspect(path);
            var options = info.AccessControlled ? new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["bob"]!), CheckClockRollback = false }
                : info.PasswordProtected ? new JazminReadOptions { Password = (string)Keys["password"]! }
                : info.Encrypted ? new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) } : null;
            using var reader = JazminReader.Open(path, options);
            string[] expected = [.. name!.Contains("paged-compact") ? ["index-deltas"] : Array.Empty<string>(), .. name.Contains("nested") ? ["nested-columns"] : Array.Empty<string>()];
            Assert.True(expected.SequenceEqual(reader.ReaderFeatures), $"{name}: {string.Join(", ", reader.ReaderFeatures)}");
        }
    }

    // ---- change files (spec 7.9), mirrored from EDIT_* in js/test/fixture-helpers.js ------------------------------

    private static readonly JazminColumn[] EditColumns =
    [
        new("claim", JazminType.String) { Nullable = false }, new("region", JazminType.String) { Nullable = false }, new("status", JazminType.String),
        new("amount", JazminType.Decimal), new("due", JazminType.DateTime), new("note", JazminType.String),
    ];

    private static Dictionary<string, object?> EditRow(string claim, string region, string? status, string? amount, DateTime? due, string? note) =>
        new() { ["claim"] = claim, ["region"] = region, ["status"] = status, ["amount"] = amount, ["due"] = due, ["note"] = note };

    private static readonly Dictionary<string, object?>[] EditRows =
    [
        EditRow("C-1", "A", "open", "100.50", new DateTime(2026, 10, 1, 0, 0, 0, DateTimeKind.Utc), null),
        EditRow("C-2", "A", "open", "20.00", null, "call back"),
        EditRow("C-3", "B", "closed", "7.25", null, null),
    ];

    private static readonly JazminEditSettings EditSettings = new() { Key = ["claim"], Columns = ["region", "status", "amount", "due", "note"], Add = true, Delete = true };

    private static readonly Dictionary<string, object?>[] EditAfter =
    [
        EditRow("C-1", "A", "paid", "99.95", new DateTime(2026, 11, 1, 0, 0, 0, DateTimeKind.Utc), null),
        EditRow("C-3", "B", "closed", "7.25", null, null),
        EditRow("C-9", "B", "new", null, null, "from the document"),
    ];

    private static void AssertChangesApply(string source, string change, bool fileChanged = false)
    {
        var key = JazminKey.Parse((string)Keys["key"]!);
        var copy = Path.Combine(Directory.CreateTempSubdirectory("jazmin-edit-").FullName, "edit.jzm");
        File.Copy(source, copy);
        var result = JazminFile.ApplyChanges(copy, File.ReadAllBytes(change), new JazminApplyChangesOptions { Key = key });
        Assert.Equal((null, fileChanged, 1L, 1L, 1L, 0, 0), (result.Sender, result.FileChanged, result.Updated, result.Added, result.Deleted, result.Conflicts.Count, result.Refused.Count));
        using var after = JazminReader.Open(copy, new JazminReadOptions { Key = key });
        var rows = after.Rows().OrderBy(r => (string)r["claim"]!, StringComparer.Ordinal).ToList();
        Assert.Equal(EditAfter.Length, rows.Count);
        for (var i = 0; i < rows.Count; i++)
            foreach (var (name, value) in EditAfter[i])
                Assert.True(Equals(value, rows[i][name] is DateTime d ? d.ToUniversalTime() : rows[i][name]), $"{EditAfter[i]["claim"]}.{name}: {rows[i][name]} != {value}");
    }

    [Fact]
    public void AppliesChangeFilesWrittenByJavaScript() => AssertChangesApply(Path.Combine(Dir, "js-edit-key.jzm"), Path.Combine(Dir, "js-edit-changes.jzm"));

    /// <summary>The Rust core's document (rust/jazmin, tests/writer.rs) with the edit settings of js-edit-key.jzm: the
    /// JavaScript change file applies to it (made for another file, so FileChanged).</summary>
    [Fact]
    public void AppliesChangeFilesToTheRustCoresDocument() =>
        AssertChangesApply(Path.Combine(Dir, "rust-edit-key.jzm"), Path.Combine(Dir, "js-edit-changes.jzm"), fileChanged: true);

    /// <summary>The Rust core's change file (rust/jazmin, tests/changes.rs), made on rust-edit-key.jzm.</summary>
    [Fact]
    public void AppliesChangeFilesWrittenByTheRustCore() =>
        AssertChangesApply(Path.Combine(Dir, "rust-edit-key.jzm"), Path.Combine(Dir, "rust-edit-changes.jzm"));

    [Fact]
    public void WritesChangeFilesForJavaScript()
    {
        var key = JazminKey.Parse((string)Keys["key"]!);
        var source = Path.Combine(OutDir, "dotnet-edit-key.jzm");
        using (var writer = JazminWriter.Create(source, EditColumns, new JazminWriteOptions
        {
            Key = key,
            Files = [new JazminFileInput("index.html", System.Text.Encoding.UTF8.GetBytes("<h1>Claims</h1>"))],
            Package = new JazminPackage { Entry = "index.html", Edit = EditSettings },
        }))
        {
            foreach (var row in EditRows) writer.WriteRow(row);
        }
        using (var reader = JazminReader.Open(source, new JazminReadOptions { Key = key }))
        {
            var change = JazminFile.WriteChanges(reader, new JazminChanges
            {
                Update = [new Dictionary<string, object?> { ["claim"] = "C-1", ["status"] = "paid", ["amount"] = "99.95", ["due"] = new DateTime(2026, 11, 1, 0, 0, 0, DateTimeKind.Utc) }],
                Add = [new Dictionary<string, object?> { ["claim"] = "C-9", ["region"] = "B", ["status"] = "new", ["note"] = "from the document" }],
                Delete = [new Dictionary<string, object?> { ["claim"] = "C-2" }],
            }, key);
            File.WriteAllBytes(Path.Combine(OutDir, "dotnet-edit-changes.jzm"), change);
        }
        AssertChangesApply(source, Path.Combine(OutDir, "dotnet-edit-changes.jzm"));
    }

    // ---- limits per key (spec 7.9.1): spec/fixtures/edit-limits/edit-limits.json -----------------------------------

    private static readonly string LimitsDir = Path.Combine(Dir, "edit-limits");
    private static readonly JsonObject Limits = JsonNode.Parse(File.ReadAllText(Path.Combine(LimitsDir, "edit-limits.json")))!.AsObject();

    private static JazminEditLimit? LimitFrom(JsonNode? node) => Changes.EditLimitFrom(node, limitsFile: false).Edit;

    private static string Show(JazminEditLimit? limit) => limit is null ? "null" : Changes.EditLimitJson(limit).ToJsonString();

    private static string Show(JazminEditSettings? edit) => edit is null ? "null"
        : $"{edit.Table}|{string.Join(",", edit.Key)}|{string.Join(",", edit.Columns)}|{edit.Add}|{edit.Delete}";

    private static JazminEditSettings EditSettingsFrom(JsonNode? node) => Changes.EditFrom(node)!;

    /// <summary>Reads each key's limit, applies the limited key's change file, and the lost file's refusals (when there is one).</summary>
    private static void AssertLimits(string file, string changeFile, string? lostFile)
    {
        var owner = JazminKey.Parse((string)Keys["key"]!);
        using (var asOwner = JazminReader.Open(file, new JazminReadOptions { Key = owner }))
        {
            Assert.Equal(Limits["writerFeatures"]!.AsArray().Select(f => (string)f!).ToList(), asOwner.WriterFeatures);
            Assert.Equal(Show(EditSettingsFrom(Limits["package"]!["edit"])), Show(asOwner.Package!.Edit));
            var byLabel = asOwner.Access!.Grants!.ToDictionary(g => g.Label!);
            foreach (var g in Limits["grants"]!.AsArray())
                Assert.Equal(Show(LimitFrom(g!["edit"])), Show(byLabel[(string)g["label"]!].Edit));
        }
        foreach (var (name, seen) in Limits["seen"]!.AsObject())
        {
            using var r = JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!), AccessState = null });
            Assert.Equal(Show(LimitFrom(seen!["limit"])), Show(r.Access!.Edit));
            Assert.Equal(Show(EditSettingsFrom(seen["edit"])), Show(r.Edit));
        }
        var copy = Path.Combine(Directory.CreateTempSubdirectory("jazmin-edit-limits-").FullName, "acks.jzm");
        File.Copy(file, copy);
        var change = File.ReadAllBytes(changeFile);
        var applied = Limits["applied"]!;
        var result = JazminFile.ApplyChanges(copy, change, new JazminApplyChangesOptions { Key = owner });
        Assert.Equal(((long)applied["updated"]!, (long)applied["added"]!, (long)applied["deleted"]!, 0), (result.Updated, result.Added, result.Deleted, result.Conflicts.Count));
        Assert.Equal(applied["refused"]!.AsArray().Select(x => $"{x!["op"]} {x["key"]!["ack"]}: {x["reason"]}").ToList(),
            result.Refused.Select(x => $"{x.Op} {x.Key["ack"]}: {x.Reason}").ToList());
        using (var after = JazminReader.Open(copy, new JazminReadOptions { Key = owner }))
        {
            var rows = after.Rows().ToDictionary(row => (string)row["ack"]!);
            foreach (var (ack, expected) in applied["after"]!.AsObject())
                Assert.Equal(((string?)expected!["ackAction"], (string?)expected["ackNote"]), ((string?)rows[ack]["ackAction"], (string?)rows[ack]["ackNote"]));
        }
        if (lostFile is null) return;
        var lost = Path.Combine(Path.GetDirectoryName(copy)!, "lost.jzm");
        File.Copy(lostFile, lost);
        var lostKey = (string)Limits["lost"]!["key"]!;
        var lostLabel = (string)Limits["grants"]!.AsArray().First(g => (string)g!["key"]! == lostKey)!["label"]!;
        using (var lostOwner = JazminReader.Open(lost, new JazminReadOptions { Key = owner }))
            Assert.True(lostOwner.Access!.Grants!.Single(g => g.Label == lostLabel).EditLost);
        var refusedAll = JazminFile.ApplyChanges(lost, change, new JazminApplyChangesOptions { Key = owner });
        Assert.Equal((0L, 0L, 0L), (refusedAll.Updated, refusedAll.Added, refusedAll.Deleted));
        Assert.Equal(Limits["change"]!["rows"]!.AsArray().Count, refusedAll.Refused.Count);
        Assert.All(refusedAll.Refused, x => Assert.Equal((string)Limits["lost"]!["refused"]!, x.Reason));
    }

    /// <summary>Bob's change file made by the Rust core, sealed with his submission key (spec 7.8), applied by the owner.</summary>
    [Fact]
    public void AppliesTheChangeFileTheRustCoreSentWithAnAccessKey()
    {
        var copy = Path.Combine(Directory.CreateTempSubdirectory("jazmin-edit-limits-").FullName, "acks.jzm");
        File.Copy(Path.Combine(LimitsDir, "js-edit-limits.jzm"), copy);
        string bobId;
        using (var bob = JazminReader.Open(copy, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["bob"]!), AccessState = null }))
            bobId = bob.Access!.KeyId!;
        var owner = JazminKey.Parse((string)Keys["key"]!);
        var result = JazminFile.ApplyChanges(copy, File.ReadAllBytes(Path.Combine(LimitsDir, "rust-edit-limits-sent.jzm")), new JazminApplyChangesOptions { Key = owner });
        Assert.Equal((bobId, false, 1L, 1L, 1L, 0, 0), (result.Sender, result.FileChanged, result.Updated, result.Added, result.Deleted, result.Conflicts.Count, result.Refused.Count));
        using var after = JazminReader.Open(copy, new JazminReadOptions { Key = owner });
        var rows = after.Rows().ToDictionary(row => (string)row["ack"]!, row => $"{row["ward"]}|{row["ackAction"]}|{row["ackNote"]}");
        Assert.Equal(new Dictionary<string, string> { ["A-1"] = "W1|acknowledged|seen", ["A-3"] = "W2||", ["A-9"] = "W2||from the ward" }, rows);
    }

    /// <summary>
    /// The limits the Rust core wrote (rust-edit-limits.jzm), with the JavaScript library's change file for sally, which
    /// the same keys open. The core writes no file whose limits were lost: that is what older releases' appends leave.
    /// </summary>
    [Fact]
    public void ReadsLimitsPerKeyWrittenByTheRustCore() => AssertLimits(
        Path.Combine(LimitsDir, "rust-edit-limits.jzm"), Path.Combine(LimitsDir, "js-edit-limits-changes.jzm"), null);

    [Fact]
    public void ReadsLimitsPerKeyWrittenByJavaScript() => AssertLimits(
        Path.Combine(LimitsDir, "js-edit-limits.jzm"), Path.Combine(LimitsDir, "js-edit-limits-changes.jzm"), Path.Combine(LimitsDir, "js-edit-limits-lost.jzm"));

    /// <summary>A limit that narrows nothing for now is in the file, and holds when the document allows more again (spec 7.9.1).</summary>
    private static void AssertLimitKept(string file)
    {
        var owner = JazminKey.Parse((string)Keys["key"]!);
        var copy = Path.Combine(Directory.CreateTempSubdirectory("jazmin-edit-limits-").FullName, "acks.jzm");
        File.Copy(file, copy);
        using (var asOwner = JazminReader.Open(copy, new JazminReadOptions { Key = owner }))
        {
            Assert.Equal(new[] { "edit-limits" }, asOwner.WriterFeatures);
            Assert.Equal(Show(EditSettingsFrom(Limits["kept"]!["edit"])), Show(asOwner.Package!.Edit));
            Assert.Equal(
                Limits["grants"]!.AsArray().Select(g => $"{g!["label"]}: {((string)g["key"]! == "sally" ? Show(LimitFrom(g["edit"])) : "null")}").ToList(),
                asOwner.Access!.Grants!.Select(g => $"{g.Label}: {Show(g.Edit)}").ToList());
        }
        JazminFile.Update(copy, new JazminUpdate
        {
            Key = owner, Package = new JazminPackage { Entry = (string)Limits["package"]!["entry"]!, Edit = EditSettingsFrom(Limits["package"]!["edit"]) },
        });
        foreach (var (name, edit) in Limits["kept"]!["again"]!.AsObject())
        {
            using var r = JazminReader.Open(copy, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!), AccessState = null });
            Assert.Equal(Show(EditSettingsFrom(edit)), Show(r.Edit));
        }
    }

    [Theory]
    [InlineData("js")]
    [InlineData("rust")]
    public void ALimitThatNarrowsNothingForNow_IsKeptByTheOtherLibraries(string writer) =>
        AssertLimitKept(Path.Combine(LimitsDir, $"{writer}-edit-limits-kept.jzm"));

    [Fact]
    public void WritesLimitsPerKeyForJavaScript()
    {
        var outDir = Path.Combine(OutDir, "edit-limits");
        Directory.CreateDirectory(outDir);
        var owner = JazminKey.Parse((string)Keys["key"]!);
        var columns = Limits["columns"]!.AsArray().Select(c => new JazminColumn((string)c!["name"]!, TypeNames.Parse((string)c["type"]!)) { Nullable = (bool?)c["nullable"] ?? true }).ToArray();
        var rows = Limits["rows"]!.AsArray().Select(r => r!.AsObject().ToDictionary(kv => kv.Key, kv => (object?)(string?)kv.Value)).ToList();
        void Write(string name, bool lost = false, bool kept = false)
        {
            using var writer = JazminWriter.Create(Path.Combine(outDir, name), columns, new JazminWriteOptions
            {
                Key = owner,
                Files = Limits["files"]!.AsArray().Select(f => new JazminFileInput((string)f!["path"]!, System.Text.Encoding.UTF8.GetBytes((string)f["content"]!))).ToList(),
                Package = new JazminPackage { Entry = (string)Limits["package"]!["entry"]!, Edit = EditSettingsFrom((kept ? Limits["kept"] : Limits["package"])!["edit"]) },
                Access = new JazminAccessOptions
                {
                    PartitionBy = (string)Limits["partitionBy"]!,
                    Grants = Limits["grants"]!.AsArray().Select(g =>
                    {
                        var key = (string)g!["key"]!;
                        var isLost = lost && key == (string)Limits["lost"]!["key"]!;
                        var none = isLost || (kept && Limits["kept"]!["unlimited"]!.AsArray().Any(n => (string)n! == key));
                        return new JazminGrant(JazminAccessKey.Parse((string)Keys[key]!))
                        {
                            Rows = JazminReader.ListOrAll(g["rows"]), Label = (string?)g["label"],
                            Edit = none ? null : LimitFrom(g["edit"]), EditLost = isLost,
                        };
                    }).ToList(),
                },
            });
            foreach (var row in rows) writer.WriteRow(row);
        }
        Write("dotnet-edit-limits.jzm");
        Write("dotnet-edit-limits-lost.jzm", lost: true);
        Write("dotnet-edit-limits-kept.jzm", kept: true);
        AssertLimitKept(Path.Combine(outDir, "dotnet-edit-limits-kept.jzm"));
        // The limited key's change file outside its limit, made by hand with its submission key.
        using (var sender = JazminReader.Open(Path.Combine(outDir, "dotnet-edit-limits.jzm"), new JazminReadOptions
        {
            AccessKey = JazminAccessKey.Parse((string)Keys[(string)Limits["change"]!["sender"]!]!), AccessState = null,
        }))
        {
            var names = Limits["change"]!["columns"]!.AsArray().Select(n => (string)n!).ToList();
            var changeColumns = new List<JazminColumn> { new("jazmin.op", JazminType.String) { Nullable = false }, new("jazmin.set", JazminType.Json), new("ack", JazminType.String) { Nullable = false } };
            foreach (var n in names) changeColumns.AddRange([new JazminColumn(n, JazminType.String), new JazminColumn($"jazmin.before.{n}", JazminType.String)]);
            using var writer = JazminWriter.Create(Path.Combine(outDir, "dotnet-edit-limits-changes.jzm"), changeColumns, new JazminWriteOptions
            {
                Key = sender.SubmissionKey,
                Metadata = new JsonObject
                {
                    ["jazmin.changes"] = new JsonObject
                    {
                        ["version"] = 1, ["file"] = sender.FileId, ["table"] = sender.TableName, ["key"] = new JsonArray("ack"),
                        ["columns"] = new JsonArray(names.Select(n => (JsonNode?)n).ToArray()), ["sender"] = sender.Access!.KeyId,
                    },
                },
            });
            foreach (var row in Limits["change"]!["rows"]!.AsArray())
            {
                var full = names.SelectMany(n => new[] { n, $"jazmin.before.{n}" }).ToDictionary(n => n, _ => (object?)null);
                foreach (var (name, value) in row!.AsObject())
                    full[name] = name == "jazmin.set" ? value?.DeepClone() : (object?)(string?)value;
                writer.WriteRow(full);
            }
        }
        AssertLimits(Path.Combine(outDir, "dotnet-edit-limits.jzm"), Path.Combine(outDir, "dotnet-edit-limits-changes.jzm"), Path.Combine(outDir, "dotnet-edit-limits-lost.jzm"));
    }

    [Fact]
    public void WritesADocumentsFileActionsForJavaScript()
    {
        const string file = "dotnet-document-key.jzm";
        var columns = DatasetColumns();
        using (var writer = JazminWriter.Create(Path.Combine(OutDir, file), columns, new JazminWriteOptions
        {
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = JazminKey.Parse((string)Keys["key"]!),
            Files = DocumentFiles(),
            Package = DocumentPackage,
        }))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
        }
        AssertMatchesDataset(file, OutDir);
        AssertDocument(Path.Combine(OutDir, file));
    }

    private static readonly Dictionary<string, string[]> FilesViews = new()
    {
        ["key"] = ["docs/shared.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html"],
        ["bob"] = ["docs/za.bin", "empty.txt", "img/logo.svg", "index.html"],
        ["sally"] = ["docs/shared.bin", "empty.txt", "index.html"],
        ["carol"] = ["docs/shared.bin", "docs/za.bin", "empty.txt", "index.html"],
        ["erin"] = ["docs/shared.bin", "docs/za.bin", "empty.txt", "index.html"],
    };

    private static JazminAccessOptions FilesAccessFixture()
    {
        var access = AccessFixture();
        var bob = access.Grants[0];
        access.Grants[0] = new JazminGrant(bob.Key) { Rows = bob.Rows, Columns = bob.Columns, Label = bob.Label, Files = ["template"] };
        return access;
    }

    private static void AssertFilesViews(string file, string? dir, bool accessControlled)
    {
        var path = Path.Combine(dir ?? Dir, file);
        var expected = FixtureFiles().ToDictionary(f => f.Path, f => f.Content!);
        var owner = JazminKey.Parse((string)Keys["key"]!);
        foreach (var (name, paths) in FilesViews.Where(v => accessControlled || v.Key == "key"))
        {
            var options = name == "key" ? new JazminReadOptions { Key = owner } : new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!), CheckClockRollback = false };
            if (name == "carol") options.UnlockToken = JazminFile.IssueUnlockToken(path, owner, options.AccessKey!.Id);
            using var reader = JazminReader.Open(path, options);
            Assert.Equal(paths, reader.Files.Select(f => f.Path).Order(StringComparer.Ordinal));
            foreach (var p in paths) Assert.Equal(expected[p], reader.ReadFile(p));
            Assert.Equal("index.html", reader.Package!.Entry);
            Assert.Equal("Interop", reader.Package.Title);
        }
    }

    [Theory]
    [InlineData("js-files-key.jzm", false)]
    [InlineData("js-files-access.jzm", true)]
    [InlineData("rust-files-access.jzm", true)] // written by the Rust core (rust/jazmin, tests/writer.rs)
    public void ReadsEmbeddedFilesWrittenByJavaScript(string file, bool accessControlled) => AssertFilesViews(file, null, accessControlled);

    /// <summary>Embedded files written by the Rust core (rust/jazmin, tests/writer.rs): the files and the settings of
    /// js-files-key.jzm, and the whole file checks with no byte unaccounted for.</summary>
    [Fact]
    public void ReadsEmbeddedFilesWrittenByTheRustCore()
    {
        const string file = "rust-files-key.jzm";
        AssertFilesViews(file, null, false);
        AssertMatchesDataset(file);
        using var reader = JazminReader.Open(Path.Combine(Dir, file), new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        Assert.Equal(0, reader.Verify().UnusedBytes);
        Assert.Equal("index", reader.Explain(JazminFilter.Eq("id", 250)).Strategy);
        Assert.All(reader.Files, f => Assert.Null(f.Actions));
    }

    /// <summary>
    /// A file's per-group actions and a page (spec 6.8), written by the Rust core (rust-files-enriched.jzm) and by
    /// JavaScript (js-files-enriched.jzm): the owner reads the groups, the per-group actions (which differ, so they
    /// are surfaced) and the page; a key that sees the file through several groups reads what any of them allows and
    /// the page, but not the owner's view.
    /// </summary>
    [Theory]
    [InlineData("rust-files-enriched.jzm")]
    [InlineData("js-files-enriched.jzm")]
    public void ReadsEnrichedEmbeddedFiles(string file)
    {
        var path = Path.Combine(Dir, file);
        using (var owner = JazminReader.Open(path, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) }))
        {
            var report = owner.Files.Single(f => f.Path == "report.html");
            Assert.Equal(new[] { "ZA", "template" }, report.Groups);
            Assert.NotNull(report.GroupActions);
            Assert.Equal(new JazminFileActions { Print = false, Pdf = false }, report.GroupActions!["ZA"]);
            Assert.Equal(new JazminFileActions { Print = true }, report.GroupActions!["template"]);
            Assert.Equal(new JazminPage { Title = "Report", Order = 2 }, report.Page);
            Assert.Equal(new JazminFileActions { Print = true }, report.Actions); // through both groups: what either allows
        }
        using var bob = JazminReader.Open(path, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["bob"]!), CheckClockRollback = false });
        var bobReport = bob.Files.Single(f => f.Path == "report.html");
        Assert.Equal(new JazminFileActions { Print = true }, bobReport.Actions);
        Assert.Equal(new JazminPage { Title = "Report", Order = 2 }, bobReport.Page);
        Assert.Null(bobReport.GroupActions); // only the owner sees each group's actions
        Assert.Null(bobReport.Groups); // an access key is not told the groups
    }

    /// <summary>Embedded files written by the browser writer (js/browser): the same files, and no package settings.</summary>
    [Fact]
    public void ReadsEmbeddedFilesWrittenInTheBrowser()
    {
        const string file = "browser-files-key.jzm";
        AssertMatchesDataset(file);
        var expected = FixtureFiles().ToDictionary(f => f.Path, f => f.Content!);
        using var reader = JazminReader.Open(Path.Combine(Dir, file), new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        Assert.Equal(FilesViews["key"], reader.Files.Select(f => f.Path).Order(StringComparer.Ordinal));
        foreach (var p in FilesViews["key"]) Assert.Equal(expected[p], reader.ReadFile(p));
        Assert.Null(reader.Package);
    }

    [Theory]
    [InlineData("dotnet-files-key.jzm", false)]
    [InlineData("dotnet-files-access.jzm", true)]
    public void WritesEmbeddedFilesForJavaScript(string file, bool accessControlled)
    {
        var columns = DatasetColumns();
        using (var writer = JazminWriter.Create(Path.Combine(OutDir, file), columns, new JazminWriteOptions
        {
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = JazminKey.Parse((string)Keys["key"]!),
            Access = accessControlled ? FilesAccessFixture() : null,
            ChunkMap = false, // written as before the owner chunk map (spec 7.6.5), so readers keep reading such files
            Files = FixtureFiles(),
            Package = new JazminPackage { Entry = "index.html", Title = "Interop" },
        }))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
        }
        if (accessControlled) AssertAccessViews(file, OutDir);
        else AssertMatchesDataset(file, OutDir);
        AssertFilesViews(file, OutDir, accessControlled);
    }

    /// <summary>
    /// The owner's chunk map (spec 7.6.5): written by either library, read by both; older files without one read as
    /// before. Owner lookups by id find the rows either way.
    /// </summary>
    [Theory]
    [InlineData("js-access.jzm", true)]
    [InlineData("js-appended-access.jzm", true)]
    [InlineData("js-many-partitions-access.jzm", true)]
    [InlineData("js-regrouped-access.jzm", true)]
    [InlineData("js-tables-access.jzm", true)]
    [InlineData("js-files-access.jzm", false)]
    [InlineData("dotnet-access.jzm", true)]
    [InlineData("dotnet-appended-access.jzm", true)]
    [InlineData("dotnet-many-partitions-access.jzm", true)]
    [InlineData("dotnet-regrouped-access.jzm", true)]
    [InlineData("dotnet-tables-access.jzm", true)]
    [InlineData("dotnet-files-access.jzm", false)]
    public void Owner_chunk_maps_are_read_across_libraries(string file, bool hasMap)
    {
        var owner = JazminKey.Parse((string)Keys["key"]!);
        var path = Path.Combine(Dir, file);
        List<JazminRow> all;
        using (var reader = JazminReader.Open(path, new JazminReadOptions { Key = owner }))
        {
            var map = reader.AppendState().ChunkMap;
            Assert.Equal(hasMap, map is not null);
            if (map is not null) Assert.Equal(reader.ChunkCount, map.Chunks);
            all = reader.Rows().ToList();
        }
        foreach (var id in new[] { (long)all[0]["id"]!, (long)all[all.Count / 2]["id"]!, (long)all[^1]["id"]!, -1L })
        {
            using var reader = JazminReader.Open(path, new JazminReadOptions { Key = owner });
            Assert.Equal(all.Where(r => (long)r["id"]! == id).Select(r => r.RowId), reader.Find(JazminFilter.Eq("id", id)).Select(r => r.RowId));
        }
    }

    /// <summary>Opens an access fixture with each key and checks it shows exactly that key's grant.</summary>
    private static void AssertAccessViews(string file, string? dir = null)
    {
        var owner = JazminKey.Parse((string)Keys["key"]!);
        var carol = JazminAccessKey.Parse((string)Keys["carol"]!);
        var views = file.Contains("-many-partitions")
            ? new (JazminReadOptions Options, Func<JsonObject, bool> Visible, string[] Hidden)[]
            {
                (new() { Key = owner }, _ => true, []),
                (new() { AccessKey = JazminAccessKey.Parse((string)Keys["bob"]!) }, r => (string)r["id"]! is "7" or "42" or "105", ["balance", "blob"]),
                (new() { AccessKey = JazminAccessKey.Parse((string)Keys["sally"]!) }, _ => true, []),
            }
            : new (JazminReadOptions Options, Func<JsonObject, bool> Visible, string[] Hidden)[]
            {
                (new() { Key = owner }, _ => true, []),
                (new() { AccessKey = JazminAccessKey.Parse((string)Keys["bob"]!) }, r => (string?)r["country"] == "ZA", ["balance", "blob"]),
                (new() { AccessKey = JazminAccessKey.Parse((string)Keys["sally"]!) }, r => (string?)r["country"] is "BW" or "NA", []),
                (new() { AccessKey = carol, UnlockToken = JazminFile.IssueUnlockToken(Path.Combine(dir ?? Dir, file), owner, carol.Id), CheckClockRollback = false },
                    _ => true, ["balance", "blob"]),
                (new() { AccessKey = JazminAccessKey.Parse((string)Keys["erin"]!), CheckClockRollback = false }, _ => true, ["balance", "blob"]),
            };
        foreach (var (options, visible, hidden) in views)
        {
            using var reader = JazminReader.Open(Path.Combine(dir ?? Dir, file), options);
            if (options.AccessKey is { } accessKey && (accessKey.Id == carol.Id || options.CheckClockRollback == false))
            {
                Assert.Equal(accessKey.Id == carol.Id, reader.Access!.Online);
                Assert.Equal(FixtureExpiry, reader.Access.Expires);
            }
            var columns = DatasetColumns().Where(c => !hidden.Contains(c.Name)).ToList();
            Assert.Equal(columns.Select(c => c.Name), reader.Columns.Select(c => c.Name));
            var live = LiveRows(file);
            var expected = live.Where(visible).ToList();
            var actual = reader.Rows().ToList();
            Assert.Equal(expected.Count, actual.Count);
            for (var r = 0; r < expected.Count; r++)
                foreach (var c in columns)
                    Assert.Equal(Canonical(c.Type, expected[r][c.Name]), Canonical(c.Type, actual[r][c.Name]));
            Assert.Equal(live.Count - expected.Count, reader.HiddenRowCount);
        }
    }

    [Theory]
    [InlineData("js-access.jzm")]
    [InlineData("js-many-partitions-access.jzm")]
    [InlineData("js-regrouped-access.jzm")]
    public void ReadsAccessControlledFileWrittenByJavaScript(string file) => AssertAccessViews(file);

    [Fact]
    public void WritesAccessControlledFileForJavaScript()
    {
        const string file = "dotnet-access.jzm";
        var columns = DatasetColumns();
        using (var writer = JazminWriter.Create(Path.Combine(OutDir, file), columns, new JazminWriteOptions
        {
            ChunkRows = 64,
            KeySlotPageBytes = 300, // key slots in small pages (spec 7.6.4), so readers of either library find slots across pages
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = JazminKey.Parse((string)Keys["key"]!),
            Access = AccessFixture(),
        }))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
        }
        AssertAccessViews(file, OutDir);
    }

    /// <summary>
    /// Written with Regroup (issue #275): each country's rows together, in the order RegroupedOrder gives, so a country
    /// spans ceil(rows / 64) chunks, where the same rows written as they come make a chunk of nearly every row.
    /// </summary>
    [Fact]
    public void WritesRegroupedAccessFileForJavaScript()
    {
        const string file = "dotnet-regrouped-access.jzm";
        var columns = DatasetColumns();
        using (var writer = JazminWriter.Create(Path.Combine(OutDir, file), columns, new JazminWriteOptions
        {
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = JazminKey.Parse((string)Keys["key"]!),
            Access = AccessFixture(),
            Regroup = true,
        }))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
        }
        AssertAccessViews(file, OutDir);
        AssertRegroupedChunks(Path.Combine(OutDir, file));
    }

    [Fact]
    public void ReadsRegroupedAccessFileWrittenByJavaScript() => AssertRegroupedChunks(Path.Combine(Dir, "js-regrouped-access.jzm"));

    /// <summary>Written by the Rust core with regroup from the same rows (rust/jazmin, tests/writer.rs): the same order,
    /// each key's view, and each country in as few chunks as its rows need.</summary>
    [Fact]
    public void ReadsRegroupedAccessFileWrittenByTheRustCore()
    {
        AssertAccessViews("rust-regrouped-access.jzm");
        AssertRegroupedChunks(Path.Combine(Dir, "rust-regrouped-access.jzm"));
    }

    private static void AssertRegroupedChunks(string path)
    {
        using var reader = JazminReader.Open(path, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        var expected = DatasetRows().GroupBy(r => (string?)r["country"]).Sum(g => (g.Count() + 63) / 64);
        Assert.Equal(expected, reader.ChunkCount);
    }

    [Fact]
    public void ReadsAppendedFilesWrittenByJavaScript()
    {
        AssertMatchesDataset("js-appended.jzm");
        AssertAccessViews("js-appended-access.jzm");
    }

    [Theory]
    [InlineData("dotnet-appended.jzm", false)]
    [InlineData("dotnet-appended-access.jzm", true)]
    [InlineData("dotnet-many-partitions-access.jzm", true)]
    public void WritesAppendedFilesForJavaScript(string file, bool accessControlled)
    {
        var columns = DatasetColumns();
        var key = accessControlled ? JazminKey.Parse((string)Keys["key"]!) : null;
        var manyPartitions = file.Contains("-many-partitions");
        var (written, total) = manyPartitions ? PartitionsSplit : (AppendSplit, DatasetRows().Count);
        var rows = DatasetRows().Take(total).Select(row => columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray()).ToList();
        var path = Path.Combine(OutDir, file);
        using (var writer = JazminWriter.Create(path, columns, new JazminWriteOptions
        {
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = key,
            Access = !accessControlled ? null : manyPartitions ? PartitionsFixture() : AccessFixture(),
        }))
        {
            foreach (var values in rows.Take(written)) writer.WriteValues(values);
        }
        JazminFile.Append(path, new JazminAppend
        {
            Key = key,
            ChunkRows = 64,
            Insert = rows.Skip(written).Select(v => (IReadOnlyDictionary<string, object?>)columns.Select((c, i) => (c.Name, v[i])).ToDictionary(x => x.Name, x => x.Item2)).ToList(),
            Delete = JazminFilter.Lt("id", 10),
        });
        if (accessControlled) AssertAccessViews(file, OutDir);
        else AssertMatchesDataset(file, OutDir);
    }

    /// <summary>
    /// A versioned file (spec 11.3) for the JavaScript and Rust tests: a full write and two appends, each version with
    /// its own note. Must match js/scripts/make-versioned-fixtures.mjs byte-for-row so every implementation's versions()
    /// and as-of agree. Written to OutDir; committed as spec/fixtures/dotnet-versioned.jzm when JAZMIN_WRITE_FIXTURES=1.
    /// </summary>
    [Fact]
    public void WritesVersionedFileForOthers()
    {
        var columns = new JazminColumn[]
        {
            new("id", JazminType.Int) { Nullable = false, Indexes = [JazminIndexKind.Sorted] },
            new("country", JazminType.String),
        };
        Dictionary<string, object?> Row(long id, string country) => new() { ["id"] = id, ["country"] = country };
        var path = Path.Combine(OutDir, "dotnet-versioned.jzm");
        using (var writer = JazminWriter.Create(path, columns, new JazminWriteOptions { Note = "first write" }))
        {
            writer.WriteRow(Row(1, "ZA"));
            writer.WriteRow(Row(2, "NG"));
            writer.WriteRow(Row(3, "ZA"));
        }
        JazminFile.Append(path, new JazminAppend { Insert = [Row(4, "KE"), Row(5, "ZA")], Note = "added east africa" });
        JazminFile.Append(path, new JazminAppend { Insert = [Row(6, "NA")], Delete = JazminFilter.Eq("id", 1), Note = "added NA, dropped 1" });

        using var reader = JazminReader.Open(path);
        Assert.Equal(new[] { 2, 1, 0 }, reader.Versions().Select(v => v.Version).ToArray());
        Assert.Equal(new[] { "added NA, dropped 1", "added east africa", "first write" }, reader.Versions().Select(v => v.Note).ToArray());
    }

    // ---- several tables (D-3), mirrored from js/test/fixture-helpers.js ----------------------------------

    private static readonly JazminColumn[] CountryColumns =
    [
        new("country", JazminType.String) { Indexes = [JazminIndexKind.Sorted] }, new("people", JazminType.Int), new("firstId", JazminType.Int),
    ];

    /// <summary>The second table of *-tables*.jzm: one row per country of the dataset, sorted by country.</summary>
    private static List<object?[]> CountryRows() => DatasetRows()
        .Where(r => r["country"] is not null)
        .GroupBy(r => (string)r["country"]!)
        .OrderBy(g => g.Key, StringComparer.Ordinal)
        .Select(g => new object?[] { g.Key, (long)g.Count(), long.Parse((string)g.First()["id"]!, CultureInfo.InvariantCulture) })
        .ToList();

    private static JazminWriteOptions TablesFixture(bool accessControlled)
    {
        var access = accessControlled ? AccessFixture() : null;
        return new JazminWriteOptions
        {
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = accessControlled ? JazminKey.Parse((string)Keys["key"]!) : null,
            Access = access is null ? null : new JazminAccessOptions { Grants = access.Grants },
            Tables =
            [
                new JazminTable("people", DatasetColumns()) { PartitionBy = access?.PartitionBy, ColumnGroups = access?.ColumnGroups ?? new() },
                new JazminTable("countries", CountryColumns) { SortedBy = ["country"], PartitionBy = access?.PartitionBy },
            ],
        };
    }

    /// <summary>The first table is the dataset (checked like the other fixtures); the second, read with each key, shows its countries.</summary>
    private static void AssertTablesViews(string file, string? dir, bool accessControlled)
    {
        var path = Path.Combine(dir ?? Dir, file);
        if (accessControlled) AssertAccessViews(file, dir);
        else AssertMatchesDataset(file, dir);
        var owner = JazminKey.Parse((string)Keys["key"]!);
        JazminReadOptions As(string key) => new() { AccessKey = JazminAccessKey.Parse((string)Keys[key]!), CheckClockRollback = false };
        var views = accessControlled
            ? new (JazminReadOptions Options, Func<string, bool> Visible)[]
            {
                (new() { Key = owner }, _ => true), (As("bob"), c => c == "ZA"), (As("sally"), c => c is "BW" or "NA"), (As("erin"), _ => true),
            }
            : [(new JazminReadOptions(), _ => true)];
        foreach (var (options, visible) in views)
        {
            using var people = JazminReader.Open(path, options);
            using var countries = people.OpenTable("countries");
            Assert.Equal(["people", "countries"], people.Tables);
            Assert.Equal(CountryColumns.Select(c => c.Name), countries.Columns.Select(c => c.Name));
            var expected = CountryRows().Where(r => visible((string)r[0]!)).Select(r => string.Join("|", r.Select(v => Canonical(JazminType.String, v)))).ToList();
            Assert.Equal(expected, countries.Rows().Select(r => string.Join("|", CountryColumns.Select(c => Canonical(c.Type, r[c.Name])))));
        }
        if (!accessControlled)
        {
            // A shape linking the two tables gives the same output from files written by either library.
            using var people = JazminReader.Open(path);
            var shape = JazminShape.Parse(File.ReadAllText(Path.Combine(Dir, "shape-links.json")));
            var expectedLinks = JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "shape-links-expected.json")));
            var actualLinks = JsonNode.Parse(shape.ToJson(people));
            Assert.True(JsonNode.DeepEquals(expectedLinks, actualLinks), actualLinks!.ToJsonString());
        }
    }

    [Theory]
    [InlineData("js-tables.jzm", false)]
    [InlineData("js-tables-access.jzm", true)]
    public void ReadsTablesWrittenByJavaScript(string file, bool accessControlled) => AssertTablesViews(file, null, accessControlled);

    /// <summary>Written by the Rust core (rust/jazmin, tests/writer.rs) from the tables of js-tables.jzm.</summary>
    [Fact]
    public void ReadsTablesWrittenByTheRustCore() => AssertTablesViews("rust-tables.jzm", null, false);

    [Theory]
    [InlineData("dotnet-tables.jzm", false)]
    [InlineData("dotnet-tables-access.jzm", true)]
    public void WritesTablesForJavaScript(string file, bool accessControlled)
    {
        var columns = DatasetColumns();
        using (var writer = JazminWriter.Create(Path.Combine(OutDir, file), TablesFixture(accessControlled)))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
            writer.StartTable("countries");
            foreach (var row in CountryRows()) writer.WriteValues(row);
        }
        AssertTablesViews(file, OutDir, accessControlled);
    }

    private static readonly JsonObject SavedShapesFixture = JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "saved-shapes.json")))!.AsObject();

    /// <summary>The saved shapes of spec/fixtures/saved-shapes.json (docs/design/saved-shapes.md).</summary>
    private static List<JazminSavedShape> SavedShapes() => SavedShapesFixture["shapes"]!.AsArray().Select(s => new JazminSavedShape((string)s!["name"]!, s["shape"]!.DeepClone().AsObject())
    {
        Description = (string?)s["description"],
        IsDefault = (bool?)s["default"] ?? false,
        Table = (string?)s["table"],
        Groups = s["groups"]?.AsArray().Select(g => (string)g!).ToList(),
    }).ToList();

    /// <summary>Each key lists exactly the saved shapes it can use, and a saved shape gives what the shape itself gives.</summary>
    private static void AssertSavedShapes(string file, string? dir)
    {
        var path = Path.Combine(dir ?? Dir, file);
        var views = SavedShapesFixture["views"]!.AsObject().Where(v => file.Contains("-access") || v.Key == "key");
        foreach (var (keyName, names) in views)
        {
            var options = keyName == "key"
                ? new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) }
                : new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[keyName]!), CheckClockRollback = false };
            using var reader = JazminReader.Open(path, options);
            var expected = names!.AsArray().Select(n => SavedShapes().Single(s => s.Name == (string)n!)).ToList();
            Assert.Equal(expected.Select(s => s.Name), reader.Shapes.Select(s => s.Name));
            foreach (var (want, got) in expected.Zip(reader.Shapes))
            {
                Assert.Equal((want.Description, want.IsDefault, want.Table), (got.Description, got.IsDefault, got.Table));
                Assert.True(JsonNode.DeepEquals(want.Shape, got.Shape), got.Shape.ToJsonString());
                Assert.Equal(keyName == "key" ? want.Groups ?? ["*"] : null, got.Groups); // the owner's and single-key files' only
                using var table = want.Table is null ? null : reader.OpenTable(want.Table);
                Assert.Equal(JazminShape.FromJson(want.Shape).ToJson(table ?? reader), JazminShape.FromFile(reader, want.Name).ToJson(reader));
            }
        }
    }

    [Theory]
    [InlineData("js-shapes-key.jzm")]
    [InlineData("js-shapes-access.jzm")]
    [InlineData("rust-shapes-key.jzm")] // written by the Rust core (rust/jazmin, tests/writer.rs)
    [InlineData("rust-shapes-access.jzm")]
    public void ReadsSavedShapesWrittenByJavaScript(string file) => AssertSavedShapes(file, null);

    /// <summary>The tables fixtures with the saved shapes; in the shared one, Sally's key also sees the file group 'finance'.</summary>
    [Theory]
    [InlineData("dotnet-shapes-key.jzm", false)]
    [InlineData("dotnet-shapes-access.jzm", true)]
    public void WritesSavedShapesForJavaScript(string file, bool accessControlled)
    {
        var options = TablesFixture(accessControlled);
        options.Key = JazminKey.Parse((string)Keys["key"]!);
        options.Shapes = SavedShapes();
        if (options.Access is { } access)
        {
            var sally = access.Grants[1];
            access.Grants[1] = new JazminGrant(sally.Key) { Rows = sally.Rows, Columns = sally.Columns, Label = sally.Label, Files = ["finance"] };
        }
        var columns = DatasetColumns();
        using (var writer = JazminWriter.Create(Path.Combine(OutDir, file), options))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
            writer.StartTable("countries");
            foreach (var row in CountryRows()) writer.WriteValues(row);
        }
        AssertSavedShapes(file, OutDir);
    }

    [Theory]
    [InlineData("js-plain.jzm")]
    [InlineData("js-brotli.jzm")]
    [InlineData("js-key.jzm")]
    [InlineData("js-password.jzm")]
    [InlineData("js-paged-key.jzm")]
    [InlineData("js-paged-compact.jzm")] // sorted index keys as differences (reader feature 'index-deltas')
    [InlineData("browser-plain.jzm")] // written by the browser writer (js/browser), without indexes
    [InlineData("browser-key.jzm")]
    [InlineData("browser-password.jzm")]
    public void ReadsFilesWrittenByJavaScript(string file) => AssertMatchesDataset(file);

    /// <summary>Written by the Rust core (rust/jazmin, tests/writer.rs), with the indexes js-plain.jzm has and with
    /// the compact ones of js-paged-compact.jzm.</summary>
    [Theory]
    [InlineData("rust-plain.jzm")]
    [InlineData("rust-paged-compact.jzm")]
    public void ReadsTheFileWrittenByTheRustCore(string file) => AssertMatchesDataset(file);

    /// <summary>Written by the Rust core (rust/jazmin, tests/append.rs): 400 rows, the rest appended and ids &lt; 10
    /// deleted, as js-appended.jzm was made.</summary>
    [Fact]
    public void ReadsTheAppendedFileWrittenByTheRustCore() => AssertMatchesDataset("rust-appended.jzm");

    /// <summary>Written by the Rust core with the test key and the test password of keys.json: every section opens
    /// with the key its name gives, the indexes are used, and nothing else opens the file.</summary>
    [Theory]
    [InlineData("rust-key.jzm")]
    [InlineData("rust-password.jzm")]
    public void ReadsFilesTheRustCoreEncrypted(string file)
    {
        AssertMatchesDataset(file);
        var bytes = File.ReadAllBytes(Path.Combine(Dir, file));
        using (var reader = JazminReader.Open(bytes, OptionsFor(file)))
        {
            Assert.True(reader.IsEncrypted);
            Assert.Equal(file.Contains("password") ? (int?)(int)Keys["kdfIterations"]! : null, reader.KdfIterations);
            var verified = reader.Verify();
            Assert.Equal("encryption", verified.CheckedBy);
            Assert.Equal(0, verified.UnusedBytes);
            Assert.Equal("index", reader.Explain(JazminFilter.Eq("id", 250)).Strategy);
            Assert.Equal(1, reader.Count(JazminFilter.Eq("id", 250)));
        }
        Assert.Throws<JazminKeyException>(() => JazminReader.Open(bytes));
        Assert.Throws<JazminKeyException>(() => JazminReader.Open(bytes, new JazminReadOptions { Key = JazminKey.Generate() }));
        Assert.Throws<JazminKeyException>(() => JazminReader.Open(bytes, new JazminReadOptions { Password = (string)Keys["password"]! + "!" }));
    }

    /// <summary>Written by the Rust core, shared with the access keys of keys.json (Carol's an online key that expires,
    /// Erin's one that expires): the owner's signature holds, the owner reads through the indexes, each key sees its
    /// grant, and nothing else opens it.</summary>
    [Fact]
    public void ReadsTheFileTheRustCoreShared()
    {
        const string file = "rust-access.jzm";
        AssertAccessViews(file);
        var bytes = File.ReadAllBytes(Path.Combine(Dir, file));
        var owner = JazminKey.Parse((string)Keys["key"]!);
        using (var reader = JazminReader.Open(bytes, new JazminReadOptions { Key = owner }))
        {
            var verified = reader.Verify();
            Assert.Equal("signature", verified.CheckedBy);
            Assert.Equal(0, verified.UnusedBytes);
            Assert.Equal("index", reader.Explain(JazminFilter.Eq("id", 250)).Strategy);
            Assert.Equal(1, reader.Count(JazminFilter.Eq("id", 250)));
            Assert.Equal(["Bob", "Sally", "Carol", "Erin"], reader.Access!.Grants!.Select(g => g.Label));
        }
        Assert.Throws<JazminKeyException>(() => JazminReader.Open(bytes));
        Assert.Throws<JazminKeyException>(() => JazminReader.Open(bytes, new JazminReadOptions { Key = JazminKey.Generate() }));
        Assert.Throws<JazminKeyException>(() => JazminReader.Open(bytes, new JazminReadOptions { Password = (string)Keys["password"]! }));
        // Carol's key is an online key: alone it is told to get its token.
        Assert.Throws<JazminUnlockRequiredException>(() => JazminReader.Open(bytes, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["carol"]!) }));
    }

    /// <summary>Written by the Rust core with the grants of rust-access.jzm: 400 rows, then the rest appended by the
    /// owner and the ids under 10 deleted. Each key sees its grant, the new signature holds, and the indexes find
    /// the appended rows.</summary>
    [Fact]
    public void ReadsTheSharedFileTheRustCoreAppendedTo()
    {
        const string file = "rust-appended-access.jzm";
        AssertAccessViews(file);
        var owner = JazminKey.Parse((string)Keys["key"]!);
        using var reader = JazminReader.Open(Path.Combine(Dir, file), new JazminReadOptions { Key = owner });
        using var ours = JazminReader.Open(Path.Combine(Dir, "dotnet-appended-access.jzm"), new JazminReadOptions { Key = owner });
        Assert.Equal("signature", reader.Verify().CheckedBy);
        foreach (var filter in new[] { JazminFilter.Eq("id", 450), JazminFilter.Eq("id", 5), JazminFilter.Eq("country", "ZA"), JazminFilter.Eq("active", true) })
        {
            Assert.Equal("index", reader.Explain(filter).Strategy);
            Assert.Equal(ours.Count(filter), reader.Count(filter));
        }
        Assert.Equal(1, reader.Count(JazminFilter.Eq("id", 450)));
    }

    /// <summary>js-access.jzm updated by the Rust core as its owner (rust/jazmin, tests/update.rs): Bob revoked, Sally
    /// granted fewer rows, Erin's grant kept, rows replaced, deleted and added.</summary>
    [Fact]
    public void ReadsTheSharedFileTheRustCoreUpdated()
    {
        var file = Path.Combine(Dir, "updates", "rust-updated-access.jzm");
        using var owner = JazminReader.Open(file, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        Assert.Equal("signature", owner.Verify().CheckedBy);
        Assert.Equal(0, owner.Count(JazminFilter.Lt("id", 10)));
        Assert.Equal(1, owner.Count(JazminFilter.Eq("country", "XX")));
        JazminReader As(string name) => JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!) });
        Assert.Throws<JazminKeyException>(() => As("bob"));
        Assert.Throws<JazminUnlockRequiredException>(() => As("carol"));
        using var erin = As("erin");
        Assert.Equal(owner.RowCount, erin.RowCount);
        using var sally = As("sally");
        Assert.Equal(owner.Count(JazminFilter.Eq("country", "BW")), sally.RowCount);
        Assert.Equal(1, sally.Count(JazminFilter.Eq("name", "Replaced")));
        Assert.Equal(1, sally.Count(JazminFilter.Eq("id", 501)));
    }

    /// <summary>js-document-access.jzm updated by the Rust core as its owner (rust/jazmin, tests/update.rs): each key is
    /// told of the stored files, shapes and settings what it was told before.</summary>
    [Fact]
    public void ReadsTheSharedDocumentTheRustCoreUpdated()
    {
        string Seen(string file, string name)
        {
            var options = name == "key"
                ? new JazminReadOptions { Key = JazminKey.Parse((string)Keys[name]!) }
                : new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!) };
            using var reader = JazminReader.Open(Path.Combine(Dir, "updates", file), options);
            if (name == "key") Assert.Equal("signature", reader.Verify().CheckedBy);
            var files = reader.Files.Select(f => $"{JsonSerializer.Serialize(f)} {Convert.ToHexString(SHA256.HashData(reader.ReadFile(f.Path)))}");
            return string.Join("\n", files) + JsonSerializer.Serialize(reader.Package) + JsonSerializer.Serialize(reader.Shapes);
        }
        foreach (var name in new[] { "key", "bob", "sally", "erin" })
            Assert.Equal(Seen("js-document-access.jzm", name), Seen("rust-updated-document-access.jzm", name));
        Assert.Contains("Board pack", Seen("rust-updated-document-access.jzm", "bob"));
        Assert.DoesNotContain("Board pack", Seen("rust-updated-document-access.jzm", "sally"));
    }

    /// <summary>js-document-access.jzm with its stored files, settings and saved shapes changed by the Rust core as its
    /// owner (rust/jazmin, tests/update.rs): each key sees those of its file groups.</summary>
    [Theory]
    [InlineData("key", "again.html board.html data/log.txt index.html notes/terms.txt report.html", "Ids Notes")]
    [InlineData("bob", "again.html board.html data/log.txt index.html report.html", "Notes")]
    [InlineData("sally", "again.html data/log.txt index.html notes/terms.txt report.html", "Ids Notes")]
    public void ReadsTheFilesSettingsAndShapesTheRustCoreChanged(string name, string paths, string shapes)
    {
        var options = name == "key"
            ? new JazminReadOptions { Key = JazminKey.Parse((string)Keys[name]!) }
            : new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!) };
        using var reader = JazminReader.Open(Path.Combine(Dir, "updates", "rust-updated-files-access.jzm"), options);
        if (name == "key") Assert.Equal("signature", reader.Verify().CheckedBy);
        Assert.Equal(paths, string.Join(" ", reader.Files.Select(f => f.Path).Order(StringComparer.Ordinal)));
        Assert.Equal(shapes, string.Join(" ", reader.Shapes.Select(s => s.Name).Order(StringComparer.Ordinal)));
        Assert.Equal("<h1>New report</h1>", System.Text.Encoding.UTF8.GetString(reader.ReadFile("report.html")));
        Assert.Equal(reader.ReadFile("index.html"), reader.ReadFile("again.html"));
        Assert.Equal("Claims 2026", reader.Package!.Title);
        Assert.Equal("again.html", reader.Package.Entry);
    }

    /// <summary>js-locks-access.jzm and js-masks-access.jzm updated by the Rust core as their owner (rust/jazmin,
    /// tests/update.rs): every lock opens with the password it had, the owner opens them all, and a row added or changed is
    /// masked by the mask's own rule.</summary>
    [Theory]
    [InlineData("locks")]
    [InlineData("masks")]
    public void ReadsTheLocksAndMasksTheRustCoreUpdated(string kind)
    {
        var file = Path.Combine(Dir, "updates", $"rust-updated-{kind}-access.jzm");
        using var owner = JazminReader.Open(file, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        using var before = JazminReader.Open(Path.Combine(Dir, $"js-{kind}-access.jzm"), new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        Assert.Equal("signature", owner.Verify().CheckedBy);
        Assert.Equal(before.Locks, owner.Locks);
        Assert.Equal(before.Masked.Select(Described), owner.Masked.Select(Described));
        foreach (var f in before.Files) Assert.Equal(before.ReadFile(f.Path), owner.ReadFile(f.Path));

        JazminReader As(string name) => JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!), CheckClockRollback = false });
        Assert.Throws<JazminKeyException>(() => As("bob"));
        using var erin = As("erin");
        Assert.Equal(3, erin.Locks.Count);
        Assert.All(erin.Locks, l => Assert.False(l.Unlocked));
        if (kind == "locks")
        {
            Assert.Throws<JazminFileLockedException>(() => erin.ReadFile("contracts/terms.txt"));
            erin.Unlock("contracts", password: "open-contracts");
            Assert.Equal("Terms for every reader", System.Text.Encoding.UTF8.GetString(erin.ReadFile("contracts/terms.txt")));
            return;
        }
        Assert.Equal(["name", "score", "joined"], erin.Masked.Select(m => m.Column));
        Assert.DoesNotContain("score", erin.Columns.Select(c => c.Name));
        Dictionary<string, object?> Row(long id) => erin.Find(JazminFilter.Eq("id", id)).Single().ToDictionary(p => p.Key, p => p.Value);
        foreach (var (id, shown, open) in new (long, string?, string?)[] { (150, "R••••on", null), (1000, "P••••or", null), (5, null, "Renamed Person"), (-1, null, "Person -1 Okafor") })
        {
            Assert.Equal(shown, Row(id)["name_shown"]);
            Assert.Equal(open, Row(id)["name_unmasked"]);
        }
        erin.Unlock("scores", password: "see-scores");
        Assert.Equal(7.25, Row(150)["score"]);
    }

    /// <summary>js-locks-access.jzm with its locks changed by the Rust core as its owner (rust/jazmin, tests/update.rs): a
    /// new password, a password beside a token, one lock removed and one added.</summary>
    [Fact]
    public void ReadsTheLocksTheRustCoreChanged()
    {
        var file = Path.Combine(Dir, "updates", "rust-updated-lock-changes-access.jzm");
        using var sally = JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["sally"]!), CheckClockRollback = false });
        Assert.Equal(["contracts", "extra", "payroll"], sally.Locks.Select(l => l.Id));
        Assert.Equal("https://pay.example/unlock", sally.Locks[2].KeyService);
        Assert.Equal("Minutes of the board", System.Text.Encoding.UTF8.GetString(sally.ReadFile("board/minutes.txt")));
        Assert.Throws<JazminFileLockedException>(() => sally.ReadFile("contracts/terms.txt"));
        Assert.Throws<JazminKeyException>(() => sally.Unlock("contracts", password: "open-contracts"));
        sally.Unlock("contracts", password: "changed-contracts");
        sally.Unlock("extra", password: "open-extra");
        sally.Unlock("payroll", password: "pay-password", unlockToken: JazminFile.IssueFileUnlockToken(Path.Combine(Dir, "js-locks-access.jzm"), JazminKey.Parse((string)Keys["key"]!), "payroll"));
        Assert.Equal("Terms for every reader", System.Text.Encoding.UTF8.GetString(sally.ReadFile("contracts/terms.txt")));
        Assert.Equal("Behind a new lock", System.Text.Encoding.UTF8.GetString(sally.ReadFile("extra.txt")));
        Assert.Equal(600_000, sally.ReadFile("pay/slips.bin").Length);
    }

    /// <summary>js-masks-access.jzm with its masks changed by the Rust core as its owner (rust/jazmin, tests/update.rs):
    /// one changed, one taken away, two given and one kept.</summary>
    [Fact]
    public void ReadsTheMasksTheRustCoreChanged()
    {
        var file = Path.Combine(Dir, "updates", "rust-updated-mask-changes-access.jzm");
        using var sally = JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["sally"]!), CheckClockRollback = false });
        Assert.Equal(["name scores", "balance extra", "joined dates", "active names"], sally.Masked.Select(m => $"{m.Column} {m.Lock.Id}"));
        Assert.Equal(["id", "country", "score", "blob", "extra", "name_shown", "name_unmasked", "balance_shown"], sally.Columns.Select(c => c.Name));
        sally.Unlock("extra", password: "open-extra");
        sally.Unlock("scores", password: "see-scores");
        Assert.Contains("balance", sally.Columns.Select(c => c.Name));
        Assert.Contains("name", sally.Columns.Select(c => c.Name));
        using var erin = JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["erin"]!), CheckClockRollback = false });
        Assert.Equal(["active"], erin.Masked.Select(m => m.Column));
        Assert.Equal(["id", "country", "extra"], erin.Columns.Select(c => c.Name));
        using var owner = JazminReader.Open(file, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        Assert.Equal("signature", owner.Verify().CheckedBy);
        Assert.Equal(499, owner.RowCount);
    }

    /// <summary>js-edit-limits.jzm after an append by the Rust core that grants erin a ward with a limit of her own, and
    /// carol a second ward with the limit she had (rust/jazmin, tests/append.rs).</summary>
    [Fact]
    public void ReadsTheGrantsTheRustCoreAppended()
    {
        var file = Path.Combine(LimitsDir, "rust-edit-limits-granted.jzm");
        using var owner = JazminReader.Open(file, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        Assert.Equal("signature", owner.Verify().CheckedBy);
        Assert.Equal(new[] { "edit-limits" }, owner.WriterFeatures);
        var byLabel = owner.Access!.Grants!.ToDictionary(g => g.Label!);
        Assert.Equal(new[] { "Doctor", "Infection control", "Read only", "Ward 2" }, byLabel.Keys.OrderBy(l => l, StringComparer.Ordinal));
        Assert.Equal("{\"columns\":[\"ackAction\"],\"add\":false,\"delete\":false}", Show(byLabel["Ward 2"].Edit));
        Assert.Equal("{\"columns\":[],\"add\":false,\"delete\":false}", Show(byLabel["Read only"].Edit));
        string[] Acks(string name)
        {
            using var reader = JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!), AccessState = null });
            return reader.Rows().Select(row => (string)row["ack"]!).OrderBy(a => a, StringComparer.Ordinal).ToArray();
        }
        Assert.Equal(new[] { "A-3" }, Acks("erin"));
        Assert.Equal(new[] { "A-1", "A-2", "A-3" }, Acks("carol"));
        Assert.Equal(3, Acks("bob").Length);
    }

    /// <summary>js-files-access.jzm appended to by the Rust core as its owner (rust/jazmin, tests/append.rs): files
    /// added, one of them for a group the file did not have, one replaced and one removed.</summary>
    [Fact]
    public void ReadsTheStoredFilesTheRustCoreAppended()
    {
        var file = Path.Combine(Dir, "updates", "rust-appended-files-access.jzm");
        using var owner = JazminReader.Open(file, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        Assert.Equal("signature", owner.Verify().CheckedBy);
        string[] Sorted(JazminReader reader) => reader.Files.Select(f => f.Path).OrderBy(p => p, StringComparer.Ordinal).ToArray();
        Assert.Equal(new[] { "docs/copy.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html", "news/all.txt", "news/erin.txt" }, Sorted(owner));
        Assert.Equal("for the keys with every row", System.Text.Encoding.UTF8.GetString(owner.ReadFile("news/erin.txt")));
        JazminReader As(string name) => JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!), CheckClockRollback = false });
        using var bob = As("bob");
        Assert.Equal(new[] { "docs/copy.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html", "news/all.txt" }, Sorted(bob));
        Assert.Equal("news", System.Text.Encoding.UTF8.GetString(bob.ReadFile("news/all.txt")));
        Assert.Equal(bob.ReadFile("docs/za.bin"), bob.ReadFile("docs/copy.bin"));
        Assert.Equal("not empty now", System.Text.Encoding.UTF8.GetString(bob.ReadFile("empty.txt")));
        using var sally = As("sally");
        Assert.Equal(new[] { "empty.txt", "index.html" }, Sorted(sally));
    }

    /// <summary>js-masks-access.jzm appended to by the Rust core as its owner (rust/jazmin, tests/update.rs), with rows
    /// of a new partition: the keys granted every partition read them, masked by the mask's own rule.</summary>
    [Fact]
    public void ReadsTheMasksAndTheNewPartitionTheRustCoreAppended()
    {
        var file = Path.Combine(Dir, "updates", "rust-appended-masks-access.jzm");
        var ours = JazminFilter.Eq("country", "XX");
        using var owner = JazminReader.Open(file, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!) });
        Assert.Equal("signature", owner.Verify().CheckedBy);
        Assert.Equal(2, owner.Count(ours));
        JazminReader As(string name) => JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys[name]!), CheckClockRollback = false });
        var rows = owner.Find(ours).ToDictionary(r => Convert.ToInt64(r["id"]));
        Assert.Equal(("P••••or", null), ((string?)rows[1001]["name_shown"], rows[1001]["name_unmasked"]));
        Assert.Equal((null, "Person -1 Okafor"), (rows[-1]["name_shown"], (string?)rows[-1]["name_unmasked"]));
        using var erin = As("erin");
        Assert.Equal(2, erin.Count(ours));
        using var sally = As("sally");
        Assert.True(sally.RowCount > 0);
        Assert.Equal(0, sally.Count(ours));
        using var bob = As("bob");
        Assert.Equal(0, bob.Count(ours));
        var added = bob.Find(JazminFilter.Eq("id", 1000)).Single();
        Assert.Equal(("P••••or", null), ((string?)added["name_shown"], added["name_unmasked"]));
        Assert.DoesNotContain("name", bob.Columns.Select(c => c.Name));
    }

    /// <summary>The indexes the Rust core wrote are used, and give the rows the JavaScript writer's file gives.</summary>
    [Fact]
    public void UsesTheIndexesWrittenByTheRustCore()
    {
        using var reader = JazminReader.Open(File.ReadAllBytes(Path.Combine(Dir, "rust-plain.jzm")));
        using var ours = JazminReader.Open(File.ReadAllBytes(Path.Combine(Dir, "js-plain.jzm")));
        var filters = new[]
        {
            JazminFilter.Eq("id", 250), JazminFilter.Eq("country", "ZA"), JazminFilter.Eq("active", true),
            JazminFilter.Eq("name", "Person 42 Ndlovu"), JazminFilter.IsNull("country"),
        };
        foreach (var filter in filters)
        {
            Assert.Equal("index", reader.Explain(filter).Strategy);
            Assert.Equal(ours.Count(filter), reader.Count(filter));
        }
        var contains = JazminFilter.IContains("name", "NDLOVU");
        Assert.Equal(ours.Count(contains), reader.Count(contains));
        Assert.True(reader.Count(contains) > 0);
    }

    /// <summary>
    /// Sorted indexes in many small pages (spec 8.1), read back by the JavaScript tests; the compact one has keys and
    /// first row ids as differences (reader feature 'index-deltas').
    /// </summary>
    [Theory]
    [InlineData("dotnet-paged-key.jzm", false)]
    [InlineData("dotnet-paged-compact.jzm", true)]
    public void WritesPagedIndexFixtureForJavaScript(string file, bool compact)
    {
        var columns = DatasetColumns();
        var options = new JazminWriteOptions
        {
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = compact ? null : JazminKey.Parse((string)Keys["key"]!),
            IndexPageBytes = 512,
            CompactIndexes = compact,
        };
        using (var writer = JazminWriter.Create(Path.Combine(OutDir, file), columns, options))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
        }
        AssertMatchesDataset(file, OutDir);
    }

    [Theory]
    [InlineData("dotnet-plain.jzm", JazminCodec.Deflate, false, false)]
    [InlineData("dotnet-brotli.jzm", JazminCodec.Brotli, false, false)]
    [InlineData("dotnet-key.jzm", JazminCodec.Deflate, true, false)]
    [InlineData("dotnet-password.jzm", JazminCodec.Deflate, false, true)]
    public void WritesFilesForJavaScript(string file, JazminCodec codec, bool useKey, bool usePassword)
    {
        var columns = DatasetColumns();
        var options = new JazminWriteOptions
        {
            Codec = codec,
            ChunkRows = 64,
            Metadata = Dataset["metadata"]!.DeepClone().AsObject(),
            Key = useKey ? JazminKey.Parse((string)Keys["key"]!) : null,
            Password = usePassword ? (string)Keys["password"]! : null,
            KdfIterations = (int)Keys["kdfIterations"]!,
        };
        using (var writer = JazminWriter.Create(Path.Combine(OutDir, file), columns, options))
        {
            foreach (var row in DatasetRows())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row[c.Name])).ToArray());
        }
        AssertMatchesDataset(file, OutDir);
    }

    // ---- decimals at several scales (spec 5.2, 10.4): spec/fixtures/decimals.json, each decimal as its text ----

    private static readonly JsonObject DecimalsFixture = JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "decimals.json")))!.AsObject();

    /// <summary>Shapes that group decimals.json, and their JSON: the text the JavaScript library and the Rust core give.</summary>
    private static readonly (string Shape, string Json)[] DecimalGroups =
    [
        ("""{"$rows":{"price":"price","n":{"$count":true},"ids":{"$rows":"id"}},"$groupBy":"price"}""",
            """[{"price":1,"n":4,"ids":[0,1,2,18]},{"price":0,"n":4,"ids":[3,4,5,6]},{"price":2.5,"n":2,"ids":[7,8]},{"price":null,"n":2,"ids":[9,15]},{"price":100,"n":2,"ids":[10,11]},{"price":-3.10,"n":2,"ids":[12,13]},{"price":3.1,"n":2,"ids":[14,19]},{"price":12345678901234567890.10,"n":2,"ids":[16,17]}]"""),
        ("""{"$rows":{"item":"item","price":"price","n":{"$count":true},"sum":{"$sum":"paid"}},"$groupBy":["item","price"]}""",
            """[{"item":"tea","price":1,"n":4,"sum":23.000},{"item":"milk","price":0,"n":4,"sum":16.500},{"item":"rice","price":2.5,"n":2,"sum":8.500},{"item":"rice","price":null,"n":1,"sum":9.5},{"item":"tea","price":100,"n":2,"sum":10.50},{"item":"salt","price":-3.10,"n":2,"sum":26.00},{"item":"salt","price":3.1,"n":2,"sum":14.500},{"item":null,"price":null,"n":1,"sum":null},{"item":"rice","price":12345678901234567890.10,"n":2,"sum":34.000}]"""),
        ("""{"$rows":{"price":"price","n":{"$count":true},"low":{"$min":"paid"}},"$groupBy":"price","$sort":["-price"]}""",
            """[{"price":12345678901234567890.10,"n":2,"low":16.50},{"price":100,"n":2,"low":10.50},{"price":3.1,"n":2,"low":14.500},{"price":2.5,"n":2,"low":8.500},{"price":1,"n":4,"low":0.5},{"price":0,"n":4,"low":4.50},{"price":-3.10,"n":2,"low":12.5},{"price":null,"n":2,"low":9.5}]"""),
    ];

    private static void AssertDecimals(string path)
    {
        var columns = DecimalsFixture["columns"]!.AsArray();
        using var reader = JazminReader.Open(path);
        var actual = reader.Rows().ToList();
        var expected = DecimalsFixture["rows"]!.AsArray();
        Assert.Equal(expected.Count, actual.Count);
        for (var r = 0; r < expected.Count; r++)
            foreach (var c in reader.Columns)
            {
                // -0.0 is written as 0.0: a decimal zero has no sign (spec 5.2).
                var cell = Canonical(c.Type, expected[r]![c.Name]);
                Assert.Equal(cell == "-0.0" ? "0.0" : cell, Canonical(c.Type, actual[r][c.Name]));
            }
        Assert.Equal(columns.Select(c => (string)c!["name"]!), reader.Columns.Select(c => c.Name));
        foreach (var (shape, json) in DecimalGroups) Assert.Equal(json, JazminShape.Parse(shape).ToJson(reader));
    }

    [Fact]
    public void ReadsDecimalsWrittenByJavaScript_AndGroupsThemByValue() => AssertDecimals(Path.Combine(Dir, "js-decimals.jzm"));

    [Fact]
    public void WritesDecimalsForJavaScript_AndGroupsThemByValue()
    {
        var columns = DecimalsFixture["columns"]!.AsArray().Select(c => NestedDefinition(c!, "")).ToArray();
        var path = Path.Combine(OutDir, "dotnet-decimals.jzm");
        using (var writer = JazminWriter.Create(path, columns, new JazminWriteOptions { ChunkRows = 4 }))
            foreach (var row in DecimalsFixture["rows"]!.AsArray())
                writer.WriteValues(columns.Select(c => FromDataset(c.Type, row![c.Name])).ToArray());
        AssertDecimals(path);
    }

    // ---- nested columns (spec 5.4): spec/fixtures/nested.json, in the form JSON output writes its rows ----

    private static readonly JsonObject NestedFixture = JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "nested.json")))!.AsObject();

    private static JazminColumn NestedDefinition(JsonNode c, string name) => new((string?)c["name"] ?? name, TypeNames.Parse((string)c["type"]!))
    {
        Nullable = (bool?)c["nullable"] ?? true,
        Item = c["item"] is { } item ? NestedDefinition(item, "item") : null,
        Fields = c["fields"]?.AsArray().Select(f => NestedDefinition(f!, "")).ToArray(),
    };

    private static void AssertNested(byte[] bytes)
    {
        var rows = NestedFixture["rows"]!;
        var actual = JsonNode.Parse(JazminConvert.ToJson(bytes));
        Assert.True(JsonNode.DeepEquals(rows, actual), "JSON output differs from nested.json");
        foreach (var id in new[] { 0, 37, 149 })
            Assert.True(JsonNode.DeepEquals(new JsonArray(rows[id]!.DeepClone()), JsonNode.Parse(JazminConvert.ToJson(bytes, null, JazminFilter.Eq("id", (long)id)))), $"row {id}");
    }

    [Fact]
    public void ReadsNestedColumnsWrittenByJavaScript() => AssertNested(File.ReadAllBytes(Path.Combine(Dir, "js-nested.jzm")));

    /// <summary>Written by the Rust core (rust/jazmin, tests/writer.rs) from the rows of js-nested.jzm.</summary>
    [Fact]
    public void ReadsNestedColumnsWrittenByTheRustCore() => AssertNested(File.ReadAllBytes(Path.Combine(Dir, "rust-nested.jzm")));

    [Fact]
    public void WritesNestedColumnsForJavaScript()
    {
        var columns = NestedFixture["columns"]!.AsArray().Select(c => NestedDefinition(c!, "")).ToArray();
        var path = Path.Combine(OutDir, "dotnet-nested.jzm");
        using (var writer = JazminWriter.Create(path, columns, new JazminWriteOptions { ChunkRows = 64 }))
            foreach (var row in NestedFixture["rows"]!.AsArray())
                writer.WriteValues(columns.Select(c => c.Type == JazminType.Int ? (object?)(long)row![c.Name]! : row![c.Name]?.DeepClone()).ToArray());
        AssertNested(File.ReadAllBytes(path));
    }

    // ---- nested columns given fields by appending (spec 5.4): *-nested-grown.jzm ----

    private const int NestedGrownSplit = 100; // rows before it were written without the fields added later

    /// <summary>The nested columns without their last fields (staff items' projects, head's at), as first written.</summary>
    private static JazminColumn[] NestedColumnsBefore() => NestedFixture["columns"]!.AsArray().Select(c =>
    {
        var column = NestedDefinition(c!, "");
        if (column.Name == "staff")
        {
            var item = column.Item!;
            return JazminColumn.ListOf("staff", new JazminColumn("item", item.Type) { Nullable = item.Nullable, Fields = item.Fields!.Take(item.Fields!.Count - 1).ToArray() });
        }
        return column.Name == "head" ? new JazminColumn("head", column.Type) { Nullable = column.Nullable, Fields = column.Fields!.Take(column.Fields!.Count - 1).ToArray() } : column;
    }).ToArray();

    /// <summary>A nested.json row without the fields added later, or (as read back) with them null.</summary>
    private static JsonObject NestedRowBefore(JsonNode row, bool asRead)
    {
        var copy = row.DeepClone().AsObject();
        void Strip(JsonObject? o, string name)
        {
            if (o is null) return;
            o.Remove(name);
            if (asRead) o[name] = null;
        }
        if (copy["staff"] is JsonArray staff) foreach (var item in staff) Strip(item as JsonObject, "projects");
        Strip(copy["head"] as JsonObject, "at");
        return copy;
    }

    private static void AssertNestedGrown(byte[] bytes)
    {
        var expected = new JsonArray(NestedFixture["rows"]!.AsArray().Select(r => (JsonNode?)((long)r!["id"]! < NestedGrownSplit ? NestedRowBefore(r, true) : r.DeepClone())).ToArray());
        Assert.True(JsonNode.DeepEquals(expected, JsonNode.Parse(JazminConvert.ToJson(bytes))), "JSON output differs");
        foreach (var id in new[] { 0, 99, 100, 149 })
            Assert.True(JsonNode.DeepEquals(new JsonArray(expected[id]!.DeepClone()), JsonNode.Parse(JazminConvert.ToJson(bytes, null, JazminFilter.Eq("id", (long)id)))), $"row {id}");
    }

    [Fact]
    public void ReadsNestedColumnsGrownByJavaScript() => AssertNestedGrown(File.ReadAllBytes(Path.Combine(Dir, "js-nested-grown.jzm")));

    /// <summary>Appended to by the Rust core (rust/jazmin, tests/append.rs) as js-nested-grown.jzm was.</summary>
    [Fact]
    public void ReadsNestedColumnsGrownByTheRustCore() => AssertNestedGrown(File.ReadAllBytes(Path.Combine(Dir, "rust-nested-grown.jzm")));

    /// <summary>js-tables-access.jzm with a table renamed and one added by the Rust core's update, as each key sees it.</summary>
    [Fact]
    public void ReadsTheTablesTheRustCoreAddedAndRenamed()
    {
        var file = Path.Combine(Dir, "updates", "rust-updated-tables-access.jzm");
        JazminReader Table(string table) => JazminReader.Open(file, new JazminReadOptions { Key = JazminKey.Parse((string)Keys["key"]!), Table = table });
        using var owner = Table("visits");
        owner.Verify();
        Assert.Equal(["people", "lands", "visits"], owner.Tables);
        Assert.Equal(60, owner.RowCount);
        Assert.Equal("land", Assert.Single(owner.Links).Name);
        using var lands = Table("lands");
        Assert.Equal(5, lands.RowCount);
        using var bob = JazminReader.Open(file, new JazminReadOptions { AccessKey = JazminAccessKey.Parse((string)Keys["bob"]!), Table = "visits" });
        Assert.Equal(12, bob.RowCount); // one country of the five
    }

    /// <summary>js-plain.jzm put in an order that ignores case and reads numbers by the Rust core's update.</summary>
    [Fact]
    public void ReadsTheOrderTheRustCoreGave()
    {
        using var reader = JazminReader.Open(Path.Combine(Dir, "updates", "rust-updated-order.jzm"));
        reader.Verify();
        var names = reader.Rows().Select(r => r["name"] as string).ToList();
        Assert.True(names.IndexOf("person 9") < names.IndexOf("PERSON 10"));
        Assert.Equal(names.IndexOf("Émile") + 1, names.IndexOf("emile"));
        Assert.Equal(1003L, Assert.Single(reader.Find(JazminFilter.Eq("name", "person 9")))["id"]);
    }

    /// <summary>js-nested.jzm given new fields and an index by the Rust core's update (rust/jazmin, tests/update.rs).</summary>
    [Fact]
    public void ReadsTheFieldsAndTheIndexTheRustCoreAdded()
    {
        using var reader = JazminReader.Open(Path.Combine(Dir, "updates", "rust-updated-columns.jzm"));
        reader.Verify();
        Assert.Equal(141, reader.RowCount);
        Assert.Equal("id", Assert.Single(reader.Indexes).Column);
        var staff = reader.Columns.Single(c => c.Name == "staff");
        Assert.Equal("shift", staff.Item!.Fields![^1].Name);
        Assert.Equal(2, reader.Count(JazminFilter.Parse("""{"staff": {"any": {"shift": "night"}}}""")));
        Assert.Equal(1, reader.Count(JazminFilter.Parse("""{"id": 1000}""")));
    }

    [Fact]
    public void WritesNestedColumnsGrownForJavaScript()
    {
        var before = NestedColumnsBefore();
        var full = NestedFixture["columns"]!.AsArray().Select(c => NestedDefinition(c!, "")).ToArray();
        var rows = NestedFixture["rows"]!.AsArray();
        var path = Path.Combine(OutDir, "dotnet-nested-grown.jzm");
        object? Value(JazminColumn c, JsonNode row) => c.Type == JazminType.Int ? (object?)(long)row[c.Name]! : row[c.Name]?.DeepClone();
        using (var writer = JazminWriter.Create(path, before, new JazminWriteOptions { ChunkRows = 64 }))
            foreach (var row in rows.Take(NestedGrownSplit))
                writer.WriteValues(before.Select(c => Value(c, NestedRowBefore(row!, false))).ToArray());
        JazminFile.Append(path, new JazminAppend
        {
            Insert = [.. rows.Skip(NestedGrownSplit).Select(row => (IReadOnlyDictionary<string, object?>)full.ToDictionary(c => c.Name, c => Value(c, row!)))],
            Columns = [.. full.Where(c => c.Name is "staff" or "head")],
            ChunkRows = 64,
        });
        AssertNestedGrown(File.ReadAllBytes(path));
    }

    /// <summary>Filters on nested columns (spec 9.2), with the ids each selects in nested.json: the same from either writer's file.</summary>
    [Theory]
    [InlineData("js-nested.jzm")]
    [InlineData("dotnet-nested.jzm")]
    public void FiltersOnNestedColumns_SelectTheRowsTheFixtureLists(string file)
    {
        var path = Path.Combine(Dir, file);
        if (!File.Exists(path)) return; // dotnet-nested.jzm: written by WritesNestedColumnsForJavaScript
        using var reader = JazminReader.Open(path);
        foreach (var item in JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "nested-filters.json")))!.AsArray())
        {
            var filter = JazminFilter.Parse(item!["filter"]!.ToJsonString());
            var ids = item["ids"]!.AsArray().Select(x => (long)x!).ToList();
            Assert.True(ids.SequenceEqual(reader.Find(filter).Select(r => (long)r["id"]!)), item["filter"]!.ToJsonString());
            Assert.Equal(ids.Count, reader.Count(filter));
        }
    }

    // ---- JSON Schema of a table's rows (J-8, docs/design/schema-and-codegen.md): the cross-library golden ----

    /// <summary>
    /// Every interop fixture gives the golden JSON Schema in spec/conformance/json-schema.json, byte-for-byte (the same
    /// text the JavaScript library gives, js/test/schema.test.js). The goldens were generated from the JavaScript
    /// library, the reference; this proves JazminReader.JsonSchema() matches it.
    /// </summary>
    [Fact]
    public void JsonSchema_MatchesTheGoldenForEveryFixture()
    {
        var golden = JsonNode.Parse(File.ReadAllText(Path.Combine(Dir, "..", "conformance", "json-schema.json")))!.AsObject();
        var schemas = golden["schemas"]!.AsObject();
        var checkedAny = false;
        foreach (var entry in golden["fixtures"]!.AsArray())
        {
            var file = (string)entry!["file"]!;
            var path = Path.Combine(Dir, file);
            if (!File.Exists(path)) continue; // dotnet-*.jzm: written when the fixtures are regenerated (JAZMIN_WRITE_FIXTURES=1)
            var table = (string?)entry["table"];
            var expected = schemas[(string)entry["schema"]!]!.ToJsonString();
            using var reader = JazminReader.Open(path);
            using var target = table is null ? null : reader.OpenTable(table);
            Assert.Equal(expected, (target ?? reader).JsonSchema().ToJsonString());
            checkedAny = true;
        }
        Assert.True(checkedAny, "no schema fixtures were found in spec/fixtures");
    }
}
