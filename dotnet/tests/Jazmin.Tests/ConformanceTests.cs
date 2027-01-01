using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Jazmin.Formats;
using Jazmin.Query;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// The conformance suite (spec/conformance): every case, with this library. The cases are data that any implementation
/// of the format reads; each one's expected result was written from the JavaScript library
/// (js/scripts/make-conformance.mjs), so a case that passes here is one both libraries answer alike. Mirrors
/// js/test/conformance.test.js.
/// </summary>
[Collection("Fixture files")] // reads the fixtures, which InteropTests writes: not at the same time (Windows refuses)
public sealed class ConformanceTests
{
    internal static readonly string Spec = FindSpec();
    private static readonly Dictionary<string, JsonNode> Documents = new();

    private static string FindSpec()
    {
        for (var dir = new DirectoryInfo(AppContext.BaseDirectory); dir is not null; dir = dir.Parent)
        {
            var candidate = Path.Combine(dir.FullName, "spec");
            if (Directory.Exists(Path.Combine(candidate, "conformance", "cases"))) return candidate;
        }
        throw new DirectoryNotFoundException("spec/conformance/cases not found");
    }

    /// <summary>Every case file, as "level/name.json".</summary>
    private static List<string> CaseFileNames()
    {
        var root = Path.Combine(Spec, "conformance", "cases");
        return Directory.EnumerateFiles(root, "*.json", SearchOption.AllDirectories)
            .Select(file => Path.GetRelativePath(root, file).Replace('\\', '/')).Order(StringComparer.Ordinal).ToList();
    }

    public static TheoryData<string> CaseFiles()
    {
        var data = new TheoryData<string>();
        foreach (var file in CaseFileNames()) data.Add(file);
        return data;
    }

    [Fact]
    public void TheSuiteHasCases_EachWithAnIdOfItsOwn()
    {
        var ids = CaseFileNames().SelectMany(file => Load(file)["cases"]!.AsArray().Select(c => (string)c!["id"]!)).ToList();
        Assert.True(ids.Count >= 200, $"{ids.Count} cases");
        Assert.Equal(ids.Count, ids.Distinct().Count());
    }

    [Theory]
    [MemberData(nameof(CaseFiles))]
    public void EveryCaseGivesItsExpectedResult(string caseFile)
    {
        // The cases of the write level are written first: TheWriteLevel.
        if (caseFile.StartsWith("write/", StringComparison.Ordinal) || caseFile.StartsWith("sequences/", StringComparison.Ordinal)) return;
        var failures = new List<string>();
        foreach (var testCase in Load(caseFile)["cases"]!.AsArray().Select(c => c!.AsObject()))
        {
            var expect = testCase["expect"]!.DeepClone().AsObject();
            if (expect["rows"] is JsonObject) expect["rows"] = Resolve(expect["rows"])!.DeepClone();
            foreach (var file in testCase["files"]!.AsArray().Select(f => (string)f!))
            {
                var got = Run(testCase, file);
                // A description is compared member by member: a case leaves out what depends on the writer.
                if (expect["describe"] is JsonObject wanted && got["describe"] is JsonObject described)
                    foreach (var name in described.Select(m => m.Key).Where(name => !wanted.ContainsKey(name)).ToList()) described.Remove(name);
                var difference = expect["errorIfAny"] is { } allowed
                    ? got["error"] is null || (string)got["error"]! == (string)allowed! ? null : $"error {got["error"]}"
                    : Difference(expect, got, "");
                if (difference is not null) failures.Add($"{(string)testCase["id"]!} ({file}): {difference}");
            }
        }
        Assert.True(failures.Count == 0, string.Join("\n", failures.Take(20)) + (failures.Count > 20 ? $"\n... and {failures.Count - 20} more" : ""));
    }

    private static JsonObject Load(string caseFile) =>
        JsonNode.Parse(File.ReadAllText(Path.Combine(Spec, "conformance", "cases", caseFile)))!.AsObject();

    /// <summary>The value a <c>{ "$ref": "fixtures/keys.json#/key" }</c> names: a file under spec/, and a JSON Pointer into it.</summary>
    /// <summary>The object with a member more, when it has a value.</summary>
    private static JsonNode? With(JsonObject o, string name, string? value)
    {
        if (value is not null) o[name] = value;
        return o;
    }

    private static JsonNode? Resolve(JsonNode? value)
    {
        if (value is not JsonObject o || o["$ref"] is not { } reference) return value;
        var parts = ((string)reference!).Split('#');
        if (!Documents.TryGetValue(parts[0], out var at))
            Documents[parts[0]] = at = JsonNode.Parse(File.ReadAllText(Path.Combine(Spec, parts[0])))!;
        foreach (var part in (parts.Length > 1 ? parts[1] : "").Split('/').Skip(1))
            at = at[part.Replace("~1", "/").Replace("~0", "~")] ?? throw new InvalidOperationException($"{(string)reference!}: nothing at {part}");
        return at;
    }

    // ---- running a case ----

    private static JazminReadOptions OpenOptions(JsonNode? given)
    {
        var options = new JazminReadOptions();
        if (Resolve(given?["key"]) is { } key)
        {
            var text = (string)key!;
            if (text.StartsWith("jza1-", StringComparison.Ordinal)) options.AccessKey = JazminAccessKey.Parse(text);
            else options.Key = JazminKey.Parse(text);
        }
        if (Resolve(given?["password"]) is { } password) options.Password = (string)password!;
        if (Resolve(given?["unlockToken"]) is { } token) options.UnlockToken = (string)token!;
        // The time the reader takes as the current time (spec 7.7).
        if (given?["now"] is { } now) options.Now = DateTimeOffset.Parse((string)now!, System.Globalization.CultureInfo.InvariantCulture);
        // Open the file as of an earlier version (spec 11.3).
        if (given?["asOf"] is { } asOf) options.AsOf = (int)(long)asOf!;
        // A key that expires keeps a record of when it was last used (spec 7.7). The suite reads files only: it keeps none.
        options.CheckClockRollback = false;
        return options;
    }

    /// <summary>What this library gives for a case and one of its files: its result in the form of <c>expect</c>, or <c>{ "error": kind }</c>.</summary>
    private static JsonObject Run(JsonObject testCase, string file)
    {
        try
        {
            if ((string)testCase["do"]!["op"]! == "verify-publisher") return Publisher(testCase, file);
            // A fixture, or a file a write case wrote, by its full path.
            using var reader = JazminReader.Open(Path.Combine(Spec, "fixtures", file), OpenOptions(testCase["open"]));
            // Locks of stored files (spec 6.8.1) are opened once the file is, in the order given.
            foreach (var unlock in testCase["open"]?["unlock"]?.AsArray() ?? [])
                reader.Unlock((string)unlock!["lock"]!, (string?)Resolve(unlock["password"]), (string?)Resolve(unlock["unlockToken"]));
            if (testCase["table"] is null) return Perform(reader, testCase["do"]!.AsObject());
            using var table = reader.OpenTable((string)testCase["table"]!);
            return Perform(table, testCase["do"]!.AsObject());
        }
        catch (JazminException error)
        {
            return new JsonObject { ["error"] = ErrorKind(error) };
        }
    }

    /// <summary>
    /// <c>verify-publisher</c> (README, "Publisher signatures"): the file is not opened as a reader. The case gives all
    /// that a reader holds: the roots it trusts, the arc of the certifier's identifiers, the time, a revocation list, an
    /// online status answer, and in <c>open</c> the file's key or password, which only reads the facts.
    /// </summary>
    private static JsonObject Publisher(JsonObject testCase, string file)
    {
        var action = testCase["do"]!.AsObject();
        static string Text(JsonNode path) => File.ReadAllText(Path.Combine(Spec, (string)path!)).Trim();
        var options = new JazminPublisherOptions();
        if (Resolve(testCase["open"]?["key"]) is { } key)
        {
            var text = (string)key!;
            if (text.StartsWith("jza1-", StringComparison.Ordinal)) options.AccessKey = JazminAccessKey.Parse(text);
            else options.Key = JazminKey.Parse(text);
        }
        if (Resolve(testCase["open"]?["password"]) is { } password) options.Password = (string)password!;
        if (action["revocationList"] is { } list) options.RevocationList = Text(list);
        if (action["statusAnswer"] is { } answer) options.StatusAnswer = new JazminStatusAnswer(Text(answer["file"]!), (string)answer["nonce"]!);
        var trust = new JazminPublisherTrust(
            action["roots"]!.AsArray().Select(root => File.ReadAllBytes(Path.Combine(Spec, (string)root!))).ToList(),
            (string)action["arc"]!,
            DateTimeOffset.Parse((string)action["at"]!, CultureInfo.InvariantCulture));
        var r = JazminFile.VerifyPublisher(Path.Combine(Spec, "fixtures", file), options, trust);

        static string? Time(DateTimeOffset? t) => t?.UtcDateTime.ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture);
        var result = new JsonObject
        {
            ["status"] = r.Status == JazminPublisherStatus.NotVerified ? "not-verified" : r.Status.ToString().ToLowerInvariant(),
            ["reason"] = r.Reason,
            ["name"] = r.Name, ["organization"] = r.Organization, ["registration"] = r.Registration, ["country"] = r.Country,
            ["domain"] = r.Domain, ["kind"] = r.Kind, ["code"] = r.Code, ["documentKind"] = r.DocumentKind, ["credential"] = r.Credential,
            ["signedAt"] = Time(r.SignedAt), ["timestamp"] = Time(r.Timestamp),
            ["cosigners"] = new JsonArray(r.Cosigners.Select(c => (JsonNode?)new JsonObject
            {
                ["name"] = c.Name, ["organization"] = c.Organization, ["registration"] = c.Registration, ["country"] = c.Country,
                ["domain"] = c.Domain, ["kind"] = c.Kind,
            }).ToArray()),
            ["facts"] = r.Facts is null ? null : new JsonObject(r.Facts.Select(f => KeyValuePair.Create(f.Key, (JsonNode?)f.Value))),
            ["factsNeedKey"] = r.FactsNeedKey,
            ["statusAnswer"] = r.StatusAnswer is null ? null : new JsonObject { ["status"] = r.StatusAnswer.Status, ["from"] = Time(r.StatusAnswer.From) },
            ["checkedAt"] = Time(r.CheckedAt),
        };
        return new JsonObject { ["publisher"] = result };
    }

    /// <summary>The kind of a library error, as cases name it (the most specific class first).</summary>
    private static string ErrorKind(JazminException error) => error switch
    {
        JazminAccessExpiredException => "access-expired",
        JazminUnlockRequiredException => "unlock-required",
        JazminFileLockedException => "file-locked",
        JazminSubmissionRejectedException => "submission-rejected",
        JazminFormatException => "format",
        JazminKeyException => "key",
        JazminValidationException => "validation",
        _ => "other",
    };

    private static JazminQueryOptions QueryOptions(JsonObject action) => new()
    {
        Select = action["select"]?.AsArray().Select(c => (string)c!).ToList(),
        Offset = (long?)action["offset"] ?? 0,
        Limit = (long?)action["limit"],
        Reverse = (bool?)action["reverse"] ?? false,
    };

    private static JazminFilter? Filter(JsonObject action) => action["filter"] is { } filter ? JazminFilter.Parse(filter.ToJsonString()) : null;

    private static JsonObject Perform(JazminReader reader, JsonObject action)
    {
        var columns = reader.Columns;
        JsonArray Rows(IEnumerable<JazminRow> rows) => new(rows.Select(r => (JsonNode?)RowOf(columns, r)).ToArray());
        switch ((string)action["op"]!)
        {
            case "open": return new JsonObject();
            case "describe": return new JsonObject { ["describe"] = Describe(reader) };
            case "rows": return new JsonObject { ["rows"] = Rows(reader.Rows(QueryOptions(action))) };
            case "find": return new JsonObject { ["rows"] = Rows(reader.Find(Filter(action), QueryOptions(action))) };
            case "count": return new JsonObject { ["count"] = reader.Count(Filter(action)) };
            case "get": return new JsonObject { ["row"] = RowOf(columns, reader.Get((long)action["row"]!)) };
            case "verify": return new JsonObject { ["verify"] = new JsonObject { ["checkedBy"] = reader.Verify().CheckedBy } };
            case "versions":
                // The versions a file holds (spec 11.3), newest first. WrittenAt is left out: it differs per fixture
                // and is a number in JavaScript but a time here, so the cases compare only version, note and rows.
                return new JsonObject
                {
                    ["versions"] = new JsonArray(reader.Versions().Select(v => (JsonNode)new JsonObject
                    {
                        ["version"] = v.Version,
                        ["note"] = v.Note,
                        ["rows"] = new JsonArray(v.Rows.Select(t => (JsonNode)new JsonObject { ["table"] = t.Table, ["rows"] = t.Rows }).ToArray()),
                    }).ToArray()),
                };
            case "files":
                return new JsonObject
                {
                    ["files"] = new JsonArray(reader.Files.OrderBy(f => f.Path, StringComparer.Ordinal).Select(f => With(new JsonObject
                    {
                        ["path"] = f.Path, ["type"] = f.Type, ["size"] = f.Size, ["sha256"] = f.Sha256,
                    }, "lock", f.Lock?.Id)).ToArray()),
                };
            case "access":
            {
                // Who the file is shared with (spec 7.6.5), without any key: the suite's names, a member left out when
                // the library has nothing for it, the partitions in the order of their names as text.
                var info = reader.Access;
                if (info is null) return new JsonObject { ["access"] = null };
                static JsonArray Names(IEnumerable<string> names) => new(names.Select(n => (JsonNode?)n).ToArray());
                static JsonNode AllOr(IReadOnlyList<string>? names) => names is null ? "*" : Names(names);
                static string When(DateTimeOffset? t) => t!.Value.UtcDateTime.ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture);
                static JsonObject Limit(JazminEditLimit limit)
                {
                    var o = new JsonObject();
                    if (limit.Columns is not null) o["columns"] = Names(limit.Columns);
                    if (limit.Add is not null) o["add"] = limit.Add;
                    if (limit.Delete is not null) o["delete"] = limit.Delete;
                    return o;
                }
                var access = new JsonObject
                {
                    ["isOwner"] = info.IsOwner,
                    ["partitionBy"] = info.PartitionBy,
                    ["columnGroups"] = Names(info.ColumnGroups),
                    ["visiblePartitions"] = Names(info.VisiblePartitions.OrderBy(p => p, StringComparer.Ordinal)),
                    ["visibleColumnGroups"] = Names(info.VisibleColumnGroups),
                };
                if (!info.IsOwner)
                {
                    access["keyId"] = info.KeyId;
                    access["online"] = info.Online;
                    if (info.Expires is not null) access["expires"] = When(info.Expires);
                    if (info.Edit is not null) access["edit"] = Limit(info.Edit);
                    if (info.EditLost) access["editLost"] = true;
                }
                else
                {
                    access["grants"] = new JsonArray(info.Grants!.Select(g =>
                    {
                        var grant = new JsonObject { ["keyId"] = g.KeyId, ["rows"] = AllOr(g.Rows), ["columns"] = AllOr(g.Columns) };
                        if (g.Label is not null) grant["label"] = g.Label;
                        grant["mode"] = g.Mode.ToString().ToLowerInvariant();
                        if (g.Expires is not null) grant["expires"] = When(g.Expires);
                        if (g.Files is null) grant["files"] = "*";
                        else if (g.Files.Count > 0) grant["files"] = Names(g.Files);
                        if (g.Edit is not null) grant["edit"] = Limit(g.Edit);
                        if (g.EditLost) grant["editLost"] = true;
                        if (g.EditUnreadable) grant["editUnreadable"] = true;
                        return (JsonNode?)grant;
                    }).ToArray());
                    access["groupColumns"] = new JsonObject(info.GroupColumns!.Select(g => KeyValuePair.Create(g.Key, (JsonNode?)Names(g.Value))));
                }
                return new JsonObject { ["access"] = access };
            }
            case "locks":
                return new JsonObject
                {
                    ["locks"] = new JsonArray(reader.Locks.Select(l => With(new JsonObject
                    {
                        ["id"] = l.Id, ["kind"] = l.Kind?.ToString().ToLowerInvariant(), ["unlocked"] = l.Unlocked,
                    }, "keyService", l.KeyService)).ToArray()),
                };
            case "merged":
            {
                // Each masked column as one column (spec 7.6.8), as exports give it; a table with none, as it is.
                var reveal = action["reveal"];
                var (shown, merged) = reader.ExportView(Filter(action), QueryOptions(action),
                    revealMasked: reveal is not JsonValue value || !value.TryGetValue<bool>(out var all) || all,
                    revealOnly: (reveal as JsonArray)?.Select(c => (string)c!).ToList());
                return new JsonObject
                {
                    ["merged"] = new JsonObject
                    {
                        ["columns"] = new JsonArray(shown.Select(c => (JsonNode?)new JsonObject { ["name"] = c.Name, ["type"] = TypeNames.ToName(c.Type) }).ToArray()),
                        ["rows"] = new JsonArray(merged.Select(r => (JsonNode?)RowOf(shown, r)).ToArray()),
                    },
                };
            }
            case "masked":
                // How the owner masked a column (its rule, its rows) is the owner's to read, and is not part of this level.
                return new JsonObject
                {
                    ["masked"] = new JsonArray(reader.Masked.Select(m =>
                    {
                        var entry = new JsonObject
                        {
                            ["column"] = m.Column, ["type"] = TypeNames.ToName(m.Type), ["group"] = m.Group,
                            ["lock"] = With(new JsonObject
                            {
                                ["id"] = m.Lock.Id, ["kind"] = m.Lock.Kind?.ToString().ToLowerInvariant(), ["unlocked"] = m.Lock.Unlocked,
                            }, "keyService", m.Lock.KeyService),
                        };
                        With(entry, "shown", m.Shown);
                        With(entry, "unmasked", m.Unmasked);
                        entry["at"] = m.At;
                        return (JsonNode?)entry;
                    }).ToArray()),
                };
            case "shapes":
            {
                var shapes = new JsonArray();
                foreach (var s in reader.Shapes)
                {
                    var shape = new JsonObject { ["name"] = s.Name };
                    if (s.Description is not null) shape["description"] = s.Description;
                    if (s.IsDefault) shape["default"] = true;
                    if (s.Table is not null) shape["table"] = s.Table;
                    shape["shape"] = s.Shape.DeepClone();
                    shapes.Add(shape);
                }
                return new JsonObject { ["shapes"] = shapes };
            }
            case "shape":
            {
                // Text where a shape goes is the name of a saved shape.
                var shape = action["shape"] is JsonValue named && named.TryGetValue<string>(out var name)
                    ? JazminShape.FromFile(reader, name)
                    : JazminShape.Parse(action["shape"]?.ToJsonString() ?? "null");
                var filter = action["filter"] is { } given ? JazminFilter.Parse(given.ToJsonString()) : null;
                if ((string?)action["format"] == "xml")
                    return new JsonObject { ["xml"] = ComparableXml(shape.ToXml(reader, filter, (string?)action["root"] ?? "export")) };
                return new JsonObject { ["json"] = ComparableJson(shape.ToJson(reader, filter, indented: action["pretty"]?.GetValue<bool>() ?? false)) };
            }
            case "package":
                // The settings as the file holds them: the library's typed settings, written back as JSON.
                return new JsonObject
                {
                    ["package"] = EmbeddedFiles.PackageJson(reader.Package, reader.Files.Select(f => f.Path).ToList(), reader.Tables.ToList()),
                };
            case "actions":
            {
                var path = (string)action["path"]!;
                var file = reader.Files.FirstOrDefault(f => f.Path == path) ?? throw new JazminValidationException($"No file '{path}' is visible with this key");
                return new JsonObject { ["actions"] = EmbeddedFiles.ActionsJson(file.Actions, path) ?? new JsonObject() };
            }
            case "read-file":
            {
                // What was read, not what the file says of it: the bytes' own length and SHA-256.
                var bytes = reader.ReadFile((string)action["path"]!);
                var digest = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(bytes)).ToLowerInvariant();
                return new JsonObject { ["file"] = new JsonObject { ["size"] = bytes.Length, ["sha256"] = digest } };
            }
            case "read-file-range":
                return new JsonObject { ["bytes"] = Convert.ToBase64String(reader.ReadFileRange((string)action["path"]!, (long)action["start"]!, (long?)action["end"])) };
            case "send":
            {
                // A change file made with this key (spec 7.9): {} when the key may send these changes, else the refusal.
                ChangeFile(reader, action);
                return new JsonObject();
            }
            case "read-all":
                // Everything a reader can be asked of a file: each table's description and rows, then the whole-file check.
                foreach (var name in reader.Tables)
                {
                    using var other = reader.Tables.Count > 1 ? reader.OpenTable(name) : null;
                    var table = other ?? reader;
                    Describe(table);
                    foreach (var row in table.Rows()) RowOf(table.Columns, row);
                }
                reader.Verify();
                return new JsonObject();
            default: throw new InvalidOperationException($"Unknown op {(string)action["op"]!}");
        }
    }

    private static JsonObject ColumnOf(JazminColumn c)
    {
        var column = new JsonObject { ["name"] = c.Name, ["type"] = TypeNames.ToName(c.Type), ["nullable"] = c.Nullable };
        if (c.Item is not null) column["item"] = ColumnOf(c.Item);
        if (c.Fields is not null) column["fields"] = new JsonArray(c.Fields.Select(f => (JsonNode?)ColumnOf(f)).ToArray());
        return column;
    }

    /// <summary>
    /// JSON text in the form cases compare (README, "The text of a shape"): no whitespace between tokens, every string
    /// written one way, and everything else, numbers above all, as it was written.
    /// </summary>
    /// <summary>
    /// XML text in the form cases compare (README, "The XML of a shape"): the declaration and the whitespace between
    /// elements are dropped, an empty element is a start tag and an end tag, and text and attribute values are
    /// written with &amp;, &lt;, &gt; and the double quote escaped and no other character reference.
    /// </summary>
    internal static string ComparableXml(string text)
    {
        // The text as an XML reader gives it (XML 1.0, 2.11 and 3.3.3): a line end as written is a line feed, and in
        // an attribute's value a tab and a line end as written are each a space. A character reference is not text
        // as written: a carriage return that is to come back is written as one.
        static string Encode(string s, bool attribute = false)
        {
            s = attribute ? Regex.Replace(s, "\r\n|[\t\r\n]", " ") : s.Replace("\r\n", "\n").Replace('\r', '\n');
            var decoded = Regex.Replace(s, "&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);", m =>
            {
                var e = m.Groups[1].Value;
                if (e[0] == '#')
                    return char.ConvertFromUtf32(e[1] == 'x' ? Convert.ToInt32(e[2..], 16) : int.Parse(e[1..], System.Globalization.CultureInfo.InvariantCulture));
                return e switch { "amp" => "&", "lt" => "<", "gt" => ">", "quot" => "\"", _ => "'" };
            });
            return decoded.Replace("&", "&amp;").Replace("<", "&lt;").Replace(">", "&gt;").Replace("\"", "&quot;");
        }
        var result = new System.Text.StringBuilder();
        foreach (Match match in Regex.Matches(text, "<\\?[^>]*\\?>|<[^>\"]*(?:\"[^\"]*\"[^>\"]*)*>|[^<]+"))
        {
            var token = match.Value;
            if (token.StartsWith("<?", StringComparison.Ordinal)) continue;
            if (token[0] != '<')
            {
                if (token.Trim(' ', '\t', '\r', '\n').Length > 0) result.Append(Encode(token));
            }
            else if (token[1] == '/')
            {
                result.Append("</").Append(token[2..^1].Trim(' ', '\t', '\r', '\n')).Append('>');
            }
            else
            {
                var empty = token.EndsWith("/>", StringComparison.Ordinal);
                var inner = token[1..^(empty ? 2 : 1)];
                var name = Regex.Match(inner, "^[^ \\t\\r\\n]+").Value;
                result.Append('<').Append(name);
                foreach (Match attribute in Regex.Matches(inner, "[ \\t\\r\\n]([^ \\t\\r\\n=]+)[ \\t\\r\\n]*=[ \\t\\r\\n]*\"([^\"]*)\""))
                    result.Append(' ').Append(attribute.Groups[1].Value).Append("=\"").Append(Encode(attribute.Groups[2].Value, attribute: true)).Append('"');
                result.Append('>');
                if (empty) result.Append("</").Append(name).Append('>');
            }
        }
        return result.ToString();
    }

    internal static string ComparableJson(string text) =>
        System.Text.RegularExpressions.Regex.Replace(text, @"""(?:[^""\\]|\\.)*""|\s+", token =>
        {
            if (token.Value[0] != '"') return "";
            var value = JsonSerializer.Deserialize<string>(token.Value)!;
            var written = new System.Text.StringBuilder("\"");
            foreach (var c in value)
                written.Append(c switch
                {
                    '"' => "\\\"", '\\' => "\\\\", '\b' => "\\b", '\f' => "\\f", '\n' => "\\n", '\r' => "\\r", '\t' => "\\t",
                    < ' ' => $"\\u{(int)c:x4}",
                    _ => c.ToString(),
                });
            return written.Append('"').ToString();
        });

    private static JsonArray Texts(IEnumerable<string> values) => new(values.Order(StringComparer.Ordinal).Select(v => (JsonNode?)v).ToArray());

    private static JsonObject Describe(JazminReader reader)
    {
        var described = DescribeAll(reader);
        // The whole order, only when a key compares text another way (spec 6.7).
        if (reader.Sort is { } sort)
            described.Insert(5, "sort", new JsonArray(sort.Select(k => (JsonNode?)new JsonObject { ["column"] = k.Column, ["nocase"] = k.NoCase, ["natural"] = k.Natural }).ToArray()));
        // The PBKDF2 rounds of a password file (spec 7.2); left out for any other file.
        if (reader.KdfIterations is { } iterations)
            described["kdfIterations"] = iterations;
        return described;
    }

    private static JsonObject DescribeAll(JazminReader reader) => new()
    {
        ["tables"] = new JsonArray(reader.Tables.Select(t => (JsonNode?)t).ToArray()),
        ["table"] = reader.TableName,
        ["columns"] = new JsonArray(reader.Columns.Select(c => (JsonNode?)ColumnOf(c)).ToArray()),
        ["indexes"] = Texts(reader.Indexes.Select(i => $"{i.Column}:{TypeNames.IndexName(i.Kind)}")),
        ["sortedBy"] = new JsonArray((reader.SortedBy ?? []).Select(c => (JsonNode?)c).ToArray()),
        ["rowCount"] = reader.RowCount,
        ["metadata"] = reader.Metadata,
        ["readerFeatures"] = Texts(reader.ReaderFeatures),
        ["writerFeatures"] = Texts(reader.WriterFeatures),
        ["encrypted"] = reader.IsEncrypted,
    };

    // ---- values in the form cases use (spec/conformance/README.md, "Values") ----

    private static JsonObject RowOf(IReadOnlyList<JazminColumn> columns, JazminRow row)
    {
        var result = new JsonObject();
        foreach (var c in columns)
            if (row.ContainsKey(c.Name)) result[c.Name] = Canonical(c, row[c.Name]);
        return result;
    }

    private static JsonNode? Canonical(JazminColumn column, object? value)
    {
        if (value is null) return null;
        if (value is JsonNode node && column.Type != JazminType.Json) return FromJsonOutput(column, node);
        return value switch
        {
            long l => l.ToString(CultureInfo.InvariantCulture),
            double d => double.IsFinite(d) ? d : double.IsNaN(d) ? "NaN" : d > 0 ? "Infinity" : "-Infinity",
            bool b => b,
            DateTime at => at.ToUniversalTime().ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture),
            byte[] bytes => Convert.ToBase64String(bytes),
            JsonNode json => json.DeepClone(),
            string text => text,
            _ => throw new InvalidOperationException($"Column '{column.Name}': a value of type {value.GetType().Name}"),
        };
    }

    /// <summary>
    /// A list or object, which this library gives as its JSON output (spec 10.1: an int and a decimal as numbers), in the
    /// form cases use (an int and a decimal as text, so that every JSON parser keeps their digits).
    /// </summary>
    private static JsonNode? FromJsonOutput(JazminColumn column, JsonNode? node)
    {
        if (node is null) return null;
        switch (column.Type)
        {
            case JazminType.List:
                return new JsonArray(node.AsArray().Select(item => FromJsonOutput(column.Item!, item)).ToArray());
            case JazminType.Object:
                var result = new JsonObject();
                foreach (var field in column.Fields!) result[field.Name] = FromJsonOutput(field, node[field.Name]);
                return result;
            case JazminType.Int:
            case JazminType.Decimal:
                return node.GetValueKind() == JsonValueKind.String ? (string)node! : node.ToJsonString();
            default:
                return node.DeepClone();
        }
    }

    // ---- comparing ----

    /// <summary>Where two JSON values differ (null when they are equal): members in any order, numbers by their value.</summary>
    private static string? Difference(JsonNode? want, JsonNode? got, string at)
    {
        if (want is null || got is null) return want is null && got is null ? null : $"{at}: expected {Show(want)}, got {Show(got)}";
        var kind = want.GetValueKind();
        if (kind == JsonValueKind.Object && got.GetValueKind() == kind)
        {
            var (a, b) = (want.AsObject(), got.AsObject());
            if (a.Count != b.Count || a.Any(m => !b.ContainsKey(m.Key))) return $"{at}: expected members {string.Join(",", a.Select(m => m.Key))}, got {string.Join(",", b.Select(m => m.Key))}";
            return a.Select(m => Difference(m.Value, b[m.Key], $"{at}/{m.Key}")).FirstOrDefault(d => d is not null);
        }
        if (kind == JsonValueKind.Array && got.GetValueKind() == kind)
        {
            var (a, b) = (want.AsArray(), got.AsArray());
            if (a.Count != b.Count) return $"{at}: expected {a.Count} items, got {b.Count}";
            return a.Select((item, i) => Difference(item, b[i], $"{at}/{i}")).FirstOrDefault(d => d is not null);
        }
        if (kind == JsonValueKind.Number && got.GetValueKind() == kind)
        {
            var same = double.Parse(want.ToJsonString(), CultureInfo.InvariantCulture) == double.Parse(got.ToJsonString(), CultureInfo.InvariantCulture);
            return same ? null : $"{at}: expected {Show(want)}, got {Show(got)}";
        }
        return kind == got.GetValueKind() && want.ToJsonString() == got.ToJsonString() ? null : $"{at}: expected {Show(want)}, got {Show(got)}";
    }

    private static string Show(JsonNode? node)
    {
        var text = node?.ToJsonString() ?? "null";
        return text.Length > 200 ? text[..200] + "..." : text;
    }

    // ---- The write level: this library writes each case, then reads it as the case's checks say ----

    /// <summary>
    /// Each write case written by this library (into JAZMIN_WRITTEN/dotnet when that is set), refused when the case says
    /// so, else read back as its checks say; and, with JAZMIN_WRITTEN, the files the other implementations wrote there
    /// (one folder each), read as the same checks say. Mirrors js/test/conformance-write.test.js.
    /// </summary>
    [Fact]
    public void TheWriteLevel()
    {
        var root = Environment.GetEnvironmentVariable("JAZMIN_WRITTEN");
        var dir = root is null ? Directory.CreateTempSubdirectory("jazmin-conformance-write-").FullName : Path.Combine(root, "dotnet");
        Directory.CreateDirectory(dir);
        var failures = new List<string>();
        // The sequences level is written the same way, and then changed step by step (README, "Sequences").
        var cases = CaseFileNames().Where(f => f.StartsWith("write/", StringComparison.Ordinal) || f.StartsWith("sequences/", StringComparison.Ordinal))
            .SelectMany(f => Load(f)["cases"]!.AsArray().Select(c => c!.AsObject())).ToList();
        Assert.True(cases.Count >= 125, $"{cases.Count} cases");
        try
        {
            foreach (var testCase in cases)
            {
                var id = (string)testCase["id"]!;
                var file = Path.Combine(dir, id.Replace("/", "--") + ".jzm");
                var written = WriteCase(testCase["write"]!.AsObject(), file, testCase["steps"]?.AsArray());
                if (testCase["expect"] is JsonObject expect)
                {
                    if (written != (string?)expect["error"]) failures.Add($"{id}: {(written is null ? "written" : $"a {written} error")}, not refused as {expect["error"]}");
                    if (File.Exists(file)) failures.Add($"{id}: a refused file is left");
                }
                else if (written is not null) failures.Add($"{id}: refused ({written})");
                else failures.AddRange(Checks(testCase, file, "this library"));
            }
            if (root is not null)
                foreach (var other in Directory.EnumerateDirectories(root).Where(d => Path.GetFileName(d) != "dotnet").Order(StringComparer.Ordinal))
                {
                    // An implementation that claims a level wrote every case of it. One that wrote none of a level does
                    // not claim it (the C interface and sequences, for now): that level is not read from its folder.
                    static string LevelOf(JsonObject c) => ((string)c["id"]!).Split('/')[0];
                    var claimed = cases.Where(c => File.Exists(Path.Combine(other, ((string)c["id"]!).Replace("/", "--") + ".jzm"))).Select(LevelOf).ToHashSet();
                    foreach (var testCase in cases.Where(c => c["checks"] is not null && claimed.Contains(LevelOf(c))))
                    {
                        var file = Path.Combine(other, ((string)testCase["id"]!).Replace("/", "--") + ".jzm");
                        if (!File.Exists(file)) failures.Add($"{testCase["id"]}: {Path.GetFileName(other)} wrote no file");
                        else failures.AddRange(Checks(testCase, file, Path.GetFileName(other)));
                    }
                }
        }
        finally
        {
            if (root is null) Directory.Delete(dir, true);
        }
        Assert.True(failures.Count == 0, string.Join("\n", failures.Take(20)) + (failures.Count > 20 ? $"\n... and {failures.Count - 20} more" : ""));
    }

    /// <summary>The checks of a write case on a file one implementation wrote: one line for each that fails.</summary>
    private static IEnumerable<string> Checks(JsonObject testCase, string file, string writer)
    {
        foreach (var check in testCase["checks"]!.AsArray().Select(c => c!.AsObject()))
        {
            var expect = check["expect"]!.DeepClone().AsObject();
            if (expect["rows"] is JsonObject) expect["rows"] = Resolve(expect["rows"])!.DeepClone();
            var got = Run(check, file);
            if (expect["describe"] is JsonObject wanted && got["describe"] is JsonObject described)
                foreach (var name in described.Select(m => m.Key).Where(name => !wanted.ContainsKey(name)).ToList()) described.Remove(name);
            if (Difference(expect, got, "") is { } difference) yield return $"{testCase["id"]}, written by {writer}, {check["do"]!.ToJsonString()}: {difference}";
        }
    }

    /// <summary>A column as a write case gives it.</summary>
    private static JazminColumn ColumnFrom(JsonNode given) => new((string?)given["name"] ?? "item", TypeNames.Parse((string)given["type"]!))
    {
        Nullable = given["nullable"] is not JsonValue nullable || nullable.GetValue<bool>(),
        Description = (string?)given["description"],
        Attributes = given["attributes"]?.DeepClone().AsObject(),
        Indexes = given["index"]?.AsArray().Select(k => (string)k! == "trigram" ? JazminIndexKind.Trigram : JazminIndexKind.Sorted).ToArray() ?? [],
        Item = given["item"] is { } item ? ColumnFrom(item) : null,
        Fields = given["fields"]?.AsArray().Select(f => ColumnFrom(f!)).ToArray(),
        Mask = MaskFrom(given["mask"]),
    };

    /// <summary>A column's mask as a sequences case gives it (README, "Sequences"): its lock, what it shows, the rows it masks.</summary>
    private static JazminMask? MaskFrom(JsonNode? given) => given is null ? null : new JazminMask((string)given["lock"]!)
    {
        Show = Masks.ShowFrom(given["show"]), Rows = given["rows"] is { } rows ? JazminFilter.Parse(rows.ToJsonString()) : null,
    };

    /// <summary>A value as the suite writes it, as this library takes it to write: the inverse of Canonical.</summary>
    private static object? Native(JazminColumn column, JsonNode? value)
    {
        if (value is null) return null;
        return column.Type switch
        {
            JazminType.Int => long.Parse((string)value!, CultureInfo.InvariantCulture),
            JazminType.Float => value.GetValueKind() == JsonValueKind.String
                ? (string)value! switch { "NaN" => double.NaN, "Infinity" => double.PositiveInfinity, _ => double.NegativeInfinity }
                : value.GetValue<double>(),
            JazminType.Bool => value.GetValue<bool>(),
            JazminType.Decimal or JazminType.String => (string)value!,
            JazminType.DateTime => DateTime.Parse((string)value!, CultureInfo.InvariantCulture, DateTimeStyles.AdjustToUniversal | DateTimeStyles.AssumeUniversal),
            JazminType.Binary => Convert.FromBase64String((string)value!),
            JazminType.Json => value.DeepClone(),
            // Lists and objects as JSON (spec 10.1): an int as a number, everything else as the suite writes it.
            _ => NestedJson(column, value),
        };
    }

    private static JsonNode? NestedJson(JazminColumn column, JsonNode? value) => value is null ? null : column.Type switch
    {
        JazminType.Int => JsonValue.Create(long.Parse((string)value!, CultureInfo.InvariantCulture)),
        JazminType.List => new JsonArray(value.AsArray().Select(v => NestedJson(column.Item!, v)).ToArray()),
        JazminType.Object => new JsonObject(column.Fields!.Select(f => KeyValuePair.Create(f.Name, NestedJson(f, value[f.Name])))),
        _ => value.DeepClone(),
    };

    private static (JazminTable Table, List<Dictionary<string, object?>> Rows) TableFrom(JsonObject given)
    {
        var columns = Resolve(given["columns"])!.AsArray().Select(c => ColumnFrom(c!)).ToArray();
        var keys = given["sortedBy"]?.AsArray().Select(k => k is JsonValue ? new JazminSortKey((string)k!)
            : new JazminSortKey((string)k!["column"]!) { NoCase = (bool?)k["nocase"] ?? false, Natural = (bool?)k["natural"] ?? false }).ToArray();
        var plain = keys is null || keys.All(k => !k.NoCase && !k.Natural);
        var table = new JazminTable((string?)given["name"] ?? "", columns)
        {
            SortedBy = keys is not null && plain ? keys.Select(k => k.Column).ToArray() : null,
            Sort = keys is not null && !plain ? keys : null,
        };
        var rows = Resolve(given["rows"])!.AsArray().Select(row => columns.Where(c => row!.AsObject().ContainsKey(c.Name))
            .ToDictionary(c => c.Name, c => Native(c, row![c.Name]))).ToList();
        return (table, rows);
    }

    /// <summary>A stored file's bytes (spec 6.8): its text as UTF-8, its base64, or a unit repeated to a size.</summary>
    private static byte[] StoredBytes(JsonObject content)
    {
        if (content["text"] is { } t) return System.Text.Encoding.UTF8.GetBytes((string)t!);
        if (content["base64"] is { } b) return Convert.FromBase64String((string)b!);
        var unit = Convert.FromBase64String((string)content["repeat"]!);
        var bytes = new byte[(int)content["size"]!];
        for (var i = 0; i < bytes.Length; i++) bytes[i] = unit[i % unit.Length];
        return bytes;
    }

    /// <summary>A file's actions as a case gives them (each a boolean member); null when it gives none.</summary>
    private static JazminFileActions? ActionsFrom(JsonNode? given) => given is not JsonObject a ? null : new JazminFileActions
    {
        Open = (bool?)a["open"], Save = (bool?)a["save"], Print = (bool?)a["print"],
        Pdf = (bool?)a["pdf"], Image = (bool?)a["image"], List = (bool?)a["list"],
    };

    /// <summary>A stored file as the writer takes it: its path and bytes, with its type, groups, actions and lock as the case gives them.</summary>
    private static JazminFileInput FileFrom(JsonNode? given)
    {
        var f = given!.AsObject();
        return new JazminFileInput((string)f["path"]!, StoredBytes(f["content"]!.AsObject()))
        {
            Type = (string?)f["type"],
            Groups = f["groups"] is JsonArray groups ? groups.Select(g => (string)g!).ToList() : null,
            Actions = ActionsFrom(f["actions"]),
            Lock = (string?)f["lock"],
        };
    }

    /// <summary>The change file that the reader's key makes of the rows <paramref name="given"/> updates, adds and deletes (spec 7.9).</summary>
    private static byte[] ChangeFile(JazminReader reader, JsonNode given)
    {
        IReadOnlyList<IReadOnlyDictionary<string, object?>> Changed(string name) => given[name]?.AsArray().Select(row =>
            (IReadOnlyDictionary<string, object?>)row!.AsObject().ToDictionary(m => m.Key, m => Native(reader.Columns.First(c => c.Name == m.Key), m.Value))).ToList() ?? [];
        return JazminFile.WriteChanges(reader, new JazminChanges { Update = Changed("update"), Add = Changed("add"), Delete = Changed("delete") });
    }

    /// <summary>What an apply step gave, in the form of its expect: the counts, or the kind of error.</summary>
    private static JsonObject Applied(string path, byte[] change, JazminKey? key, bool overwrite)
    {
        try
        {
            var done = JazminFile.ApplyChanges(path, change, new JazminApplyChangesOptions { Key = key, Overwrite = overwrite });
            return new JsonObject
            {
                ["updated"] = done.Updated, ["added"] = done.Added, ["deleted"] = done.Deleted, ["conflicts"] = done.Conflicts.Count, ["refused"] = done.Refused.Count,
            };
        }
        catch (JazminException error)
        {
            return new JsonObject { ["error"] = ErrorKind(error) };
        }
    }

    /// <summary>Writes a write case to <paramref name="path"/>: null when it was written, else the kind of error that refused it.</summary>
    private static string? WriteCase(JsonObject given, string path, JsonArray? steps = null)
    {
        // A shared file (README, "Sequences"): its owner key, its grants, and what its document lets keys send back.
        var key = Resolve(given["key"]) is { } text ? JazminKey.Parse((string)text!) : null;
        // The password a non-shared file was written with: a step opens and rewrites the file with it, keeping its KDF count.
        var password = given["password"] is { } writePw ? (string?)Resolve(writePw) : null;
        static string[]? Names(JsonNode? list) => list is JsonArray names ? names.Select(n => (string)n!).ToArray() : null; // "*" or left out: all
        static JazminGrant GrantOf(JsonNode g) => new(JazminAccessKey.Parse((string)Resolve(g["key"])!))
        {
            Rows = Names(g["rows"]), Columns = Names(g["columns"]), Files = Names(g["files"]), Label = (string?)g["label"],
            Expires = g["expires"] is { } ends ? DateTimeOffset.Parse((string)ends!, CultureInfo.InvariantCulture) : null,
            Edit = g["edit"] is not JsonObject limit ? null : limit.Count == 0 ? JazminEditLimit.None // {}: no limit
                : new JazminEditLimit { Columns = Names(limit["columns"]), Add = (bool?)limit["add"], Delete = (bool?)limit["delete"] },
        };
        static JazminPackage Settings(JsonNode? edit) => new()
        {
            Edit = edit is null ? null : new JazminEditSettings
            {
                Key = Names(edit["key"])!, Columns = Names(edit["columns"]) ?? [], Add = (bool?)edit["add"] ?? false, Delete = (bool?)edit["delete"] ?? false,
            },
        };
        var lockPath = path + ".lock";
        string? held = null; // the text a `hold` step wrote into `<path>.lock`, as another writer would; null when none
        // A step the writer must refuse leaves the file as it was and nothing of its own beside it (spec 11, 11.2): the
        // bytes unchanged, no half-written temp file, and a lock file only if a `hold` made it, holding the bytes given it.
        void RefusalKept(byte[] before, string label)
        {
            Assert.True(before.AsSpan().SequenceEqual(File.ReadAllBytes(path)), $"{label} changed the file");
            var baseName = Path.GetFileName(path);
            var stray = Directory.GetFiles(Path.GetDirectoryName(path)!).Select(Path.GetFileName)
                .Where(n => n != baseName && n != baseName + ".lock" && n!.StartsWith(baseName, StringComparison.Ordinal)).ToList();
            Assert.True(stray.Count == 0, $"{label} left {string.Join(", ", stray)} beside the file");
            if (held is null) Assert.False(File.Exists(lockPath), $"{label} left a lock file");
            else Assert.Equal(held, File.ReadAllText(lockPath));
        }
        try
        {
            // A stale lock from an earlier run of the same case (a `hold` with no `release`): the runner clears its own leftover.
            if (File.Exists(lockPath)) File.Delete(lockPath);
            var tables = given["tables"] is JsonArray list ? list.Select(t => TableFrom(t!.AsObject())).ToList() : [TableFrom(given)];
            var options = new JazminWriteOptions
            {
                ChunkRows = (int?)given["chunkRows"] ?? new JazminWriteOptions().ChunkRows,
                Codec = (string?)given["codec"] == "none" ? JazminCodec.None : JazminCodec.Deflate,
                Metadata = Resolve(given["metadata"])?.DeepClone().AsObject(),
                Key = key,
                // A file encrypted with a password (spec 7.2, 7.3), and the KDF count it is written with, resolved from the fixtures or given.
                Password = given["password"] is { } pw ? (string?)Resolve(pw) : null,
                KdfIterations = given["kdfIterations"] is { } kdf ? (int)Resolve(kdf)! : new JazminWriteOptions().KdfIterations,
                // Files stored in the document (spec 6.8): each given as text, base64 or a repeated unit, with its type, groups, actions and lock.
                Files = given["files"] is JsonArray storedFiles ? storedFiles.Select(FileFrom).ToList() : null,
                Access = given["access"] is { } access ? new JazminAccessOptions
                {
                    PartitionBy = (string?)access["partitionBy"], Grants = access["grants"]!.AsArray().Select(g => GrantOf(g!)).ToList(),
                    ColumnGroups = access["columnGroups"] is JsonObject groups ? groups.ToDictionary(g => g.Key, g => Names(g.Value)!) : new(),
                } : null,
                Package = given["edit"] is { } settings ? Settings(settings) : null,
                // The locks of masked columns, each opened by a password.
                Locks = given["locks"]?.AsArray().ToDictionary(l => (string)l!["id"]!, l => (JazminLockOptions?)new JazminLockOptions
                {
                    Password = (string?)l!["password"], Iterations = (int?)l["iterations"] ?? new JazminLockOptions().Iterations,
                }),
            };
            JazminWriter writer;
            if (given["tables"] is not null)
            {
                options.Tables = tables.Select(t => t.Table).ToArray();
                writer = JazminWriter.Create(path, options);
            }
            else
            {
                options.SortedBy = tables[0].Table.SortedBy;
                options.Sort = tables[0].Table.Sort;
                writer = JazminWriter.Create(path, tables[0].Table.Columns, options);
            }
            using (writer)
            {
                for (var n = 0; n < tables.Count; n++)
                {
                    if (n > 0) writer.StartTable(tables[n].Table.Name);
                    foreach (var row in tables[n].Rows) writer.WriteRow(row);
                }
                writer.Finish();
            }
            // The steps of a sequences case, one after another, each by the file's owner.
            var changeFiles = new Dictionary<string, byte[]>();
            foreach (var step in steps ?? [])
            {
                var (kind, s) = step!.AsObject().Single();
                if (kind == "hold")
                {
                    // The runner itself makes `<path>.lock`, failing if it is there, as another writer on another computer would.
                    using (var fs = new FileStream(lockPath, FileMode.CreateNew)) fs.Write(System.Text.Encoding.UTF8.GetBytes((string)s!["text"]!));
                    held = (string)s!["text"]!;
                    continue;
                }
                if (kind == "release")
                {
                    // The runner takes its own lock file back; it must still be there with the bytes it wrote (no library touched it).
                    Assert.Equal(held, File.ReadAllText(lockPath));
                    File.Delete(lockPath);
                    held = null;
                    continue;
                }
                if (kind == "change")
                {
                    // A change file made with a key, from the file as it is now. It is kept until a later step applies it.
                    using var reader = JazminReader.Open(path, OpenOptions(s));
                    changeFiles[(string)s!["id"]!] = ChangeFile(reader, s);
                    continue;
                }
                if (kind == "apply")
                {
                    // The owner applies one: what was done, or the refusal, is the step's expect, and the steps go on. A
                    // lock another writer holds refuses it too (refused: another-writer); making the change file only reads.
                    // The counts form of a successful apply also has a `refused` (a number): the another-writer refusal is the string one.
                    var refusedAnother = s!["expect"]?["refused"] is JsonValue rv && rv.GetValueKind() == JsonValueKind.String;
                    var before = refusedAnother ? File.ReadAllBytes(path) : null;
                    var got = Applied(path, changeFiles[(string)s!["change"]!], key, (bool?)s["overwrite"] ?? false);
                    if (refusedAnother)
                    {
                        if (got["error"] is null) throw new Xunit.Sdk.XunitException($"applying {s["change"]} was not refused");
                        RefusalKept(before!, $"applying {s["change"]}");
                    }
                    else if (!JsonNode.DeepEquals(got, s["expect"])) throw new Xunit.Sdk.XunitException($"applying {s["change"]} gave {got.ToJsonString()}, not {s["expect"]!.ToJsonString()}");
                    continue;
                }
                var columns = tables[0].Table.Columns;
                var insert = s!["insert"]?.AsArray().Select(row => (IReadOnlyDictionary<string, object?>)columns.Where(c => row!.AsObject().ContainsKey(c.Name))
                    .ToDictionary(c => c.Name, c => Native(c, row![c.Name]))).ToList() ?? [];
                var grants = s["grants"]?.AsArray().Select(g => GrantOf(g!)).ToList() ?? [];
                // Stored files a step adds or replaces (spec 6.8), paths it removes, and locks it adds, changes or removes (6.8.1).
                var addFiles = s["addFiles"]?.AsArray().Select(FileFrom).ToList() ?? [];
                var removeFiles = s["removeFiles"]?.AsArray().Select(n => (string)n!).ToList() ?? [];
                var locks = s["locks"]?.AsArray().ToDictionary(l => (string)l!["id"]!, l => l!["password"] is null && l["iterations"] is null ? null
                    : (JazminLockOptions?)new JazminLockOptions { Password = (string?)l["password"], Iterations = (int?)l["iterations"] ?? new JazminLockOptions().Iterations });
                var beforeStep = s["expect"] is not null ? File.ReadAllBytes(path) : null;
                try
                {
                    if (kind == "append")
                        JazminFile.Append(path, new JazminAppend { Key = key, Password = password, Insert = insert, Grant = grants, AddFiles = addFiles, RemoveFiles = removeFiles, Locks = locks });
                    else
                        JazminFile.Update(path, new JazminUpdate
                        {
                            Key = key, Password = password, Insert = insert, Grant = grants, AddFiles = addFiles, RemoveFiles = removeFiles, Locks = locks,
                            Delete = s["delete"] is { } filter ? JazminFilter.Parse(filter.ToJsonString()) : null,
                            Revoke = s["revoke"]?.AsArray().Select(k => JazminAccessKey.Parse((string)Resolve(k)!)).ToList() ?? [],
                            Package = s.AsObject().ContainsKey("edit") ? Settings(s["edit"]) : null,
                            Masks = s["masks"]?.AsObject().ToDictionary(m => m.Key, m => MaskFrom(m.Value)), // null takes a mask away
                        });
                }
                catch (JazminException error) when (s["expect"] is not null)
                {
                    // A step the writer must refuse (spec 11.1, 11.2): the file is left as it was, nothing of its own beside
                    // it, a held lock kept. `refused: another-writer` passes on any error (decision 2); `error` names the kind.
                    if ((string?)s["expect"]!["refused"] != "another-writer")
                    {
                        var got = new JsonObject { ["error"] = ErrorKind(error) };
                        if (!JsonNode.DeepEquals(got, s["expect"])) throw new Xunit.Sdk.XunitException($"{kind} refused with {got.ToJsonString()}, not {s["expect"]!.ToJsonString()}");
                    }
                    RefusalKept(beforeStep!, kind);
                    continue;
                }
                if (s["expect"] is not null) throw new Xunit.Sdk.XunitException($"{kind} was not refused, expected {s["expect"]!.ToJsonString()}");
            }
            return null;
        }
        catch (JazminException error)
        {
            if (File.Exists(path)) File.Delete(path);
            return ErrorKind(error);
        }
    }
}
