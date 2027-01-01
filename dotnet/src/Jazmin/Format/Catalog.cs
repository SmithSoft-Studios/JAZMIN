namespace Jazmin.Format;

// Catalog messages of spec/jazmin.proto (spec 6), with their Protocol Buffers encoding.

/// <summary>Where a section is; Digest (SHA-256 of the whole section) in access-controlled files.</summary>
internal sealed record SectionRef(long Offset, int Length, byte[]? Digest = null);

internal sealed class ColumnDef
{
    public int Position { get; init; }
    public required string Name { get; init; }
    public JazminType Type { get; init; }
    public bool Required { get; init; }
    public string? Description { get; init; }
    public string? Attributes { get; init; } // JSON object as text
    public ColumnDef? Item { get; init; } // lists (spec 5.4)
    public List<ColumnDef>? Fields { get; init; } // objects (spec 5.4)

    /// <summary>The definition of a column (and of its item or fields, at any depth).</summary>
    public static ColumnDef Of(JazminColumn c, int position) => new()
    {
        Position = position,
        Name = c.Name,
        Type = c.Type,
        Required = !c.Nullable,
        Description = c.Description,
        Attributes = c.Attributes?.ToJsonString(),
        Item = c.Item is null ? null : Of(c.Item, 0),
        Fields = c.Fields?.Select((f, i) => Of(f, i)).ToList(),
    };

    /// <summary>The column this defines (and its item or fields, at any depth).</summary>
    public JazminColumn ToColumn() => new(Name, Type)
    {
        Nullable = !Required,
        Description = Description,
        Attributes = Attributes is null ? null : Values.ParseJson(Attributes, "Column attributes", uniqueNames: true) as System.Text.Json.Nodes.JsonObject,
        Item = Item?.ToColumn(),
        Fields = Fields?.Select(f => f.ToColumn()).ToArray(),
    };
}

internal sealed class ColumnGroupDef
{
    public required string Name { get; init; }
    public List<ColumnDef> Columns { get; init; } = new(); // the default group, and every group of other files
    public int ColumnCount { get; init; } // restricted groups
    public SectionRef? Definitions { get; init; } // restricted groups: a ColumnDefinitions section
}

internal sealed class PartitionDef
{
    public byte[] Id { get; init; } = []; // 12 bytes in access-controlled files; empty otherwise
    public List<SectionRef> Segments { get; init; } = new();
}

internal sealed record IndexRef(string Column, string Kind, SectionRef Section, int Segment);

internal sealed class TableDef
{
    public string Name { get; set; } = "";
    public int ColumnCount { get; set; }
    public List<ColumnGroupDef> ColumnGroups { get; set; } = new();
    public List<string> SortedBy { get; set; } = new();
    public List<JazminSortKey> Sort { get; set; } = new(); // other text orders (spec 6.7), field 13
    public string PartitionBy { get; set; } = "";
    public long RowCount { get; set; }
    public long DeletedCount { get; set; }
    public int ChunkCount { get; set; }
    public List<PartitionDef> Partitions { get; set; } = new();
    public SectionRef? PartitionTable { get; set; }
    public List<IndexRef> Indexes { get; set; } = new();
    public SectionRef? Deletes { get; set; }
}

internal sealed class FilesInfo
{
    public List<(string Group, SectionRef Section)> Directories { get; init; } = new();
    public int NextContent { get; init; }
    public string Package { get; init; } = ""; // JSON object as text
    public int Segment { get; init; }
}

internal sealed record AccessRefs(SectionRef OwnerDirectory, SectionRef OwnerCatalog);

/// <summary>
/// A chunk map section (spec 7.6.5): chunks in ordinal order, each with its row count and partition (an index into
/// <see cref="Partitions"/>: partition ids as text, each listed once). The owner finds a row's partition with it,
/// without every partition's chunk directory.
/// </summary>
internal sealed record ChunkMap(List<long> RowCounts, List<string> Partitions, List<long> PartitionOf)
{
    public static ChunkMap Empty() => new(new List<long>(), new List<string>(), new List<long>());
}

/// <summary>
/// A table in the owner catalog: its indexes, and its chunk map sections when the file has them - the one its last full
/// write wrote, and the chunks appended since (written by the append numbered <see cref="ChunkMapSegment"/>).
/// </summary>
internal sealed record OwnerTable(int Table, List<IndexRef> Indexes, SectionRef? ChunkMap = null, SectionRef? ChunkMapAppended = null, int ChunkMapSegment = 0);

internal sealed class HeaderDef
{
    public List<string> ReaderFeatures { get; set; } = new();
    public List<string> WriterFeatures { get; set; } = new();
    public long Created { get; set; } // ms since 1970
    public long Modified { get; set; }
    public int AppendCount { get; set; }
    public string Metadata { get; set; } = ""; // JSON object as text
    public List<TableDef> Tables { get; set; } = new();
    public Dictionary<string, byte[]>? Keyring { get; set; }
    public FilesInfo? Files { get; set; }
    public AccessRefs? Access { get; set; }
    public List<SectionRef> Deltas { get; set; } = new();
    public ulong Previous { get; set; } // the previous version's trailer offset, set on an append (spec 11.3); 0 on v0
    public string Note { get; set; } = ""; // this version's note (spec 11.3)
}

internal sealed class ChunkEntry
{
    public int Ordinal { get; init; }
    public long RowStart { get; init; }
    public int RowCount { get; init; }
    public required SectionRef[] Parts { get; init; } // one per column group
}

internal sealed record StatsBlock(int[] Columns, SectionRef Section);

internal sealed record ChunkDirectory(List<ChunkEntry> Chunks, List<StatsBlock> Statistics);

/// <summary>
/// One directory segment as lists, without an object per chunk (readers keep chunk details in arrays): offsets, lengths
/// and digests (32 bytes each) hold <c>groupCount</c> parts per chunk.
/// </summary>
internal sealed record ChunkDirectoryLists(
    int[] Ordinals, long[] RowStarts, int[] RowCounts, long[] Offsets, int[] Lengths, byte[]? Digests, List<StatsBlock> Statistics);

/// <summary>One column of a statistics section: per chunk, the null count and bounds in key form (empty = unbounded).</summary>
internal sealed record ColumnStatsEntry(long[] NullCounts, byte[][] Min, byte[][] Max)
{
    /// <summary>A nested column's leaves (spec 6.4); empty for other columns.</summary>
    public LeafStatsEntry[] Leaves { get; init; } = [];
}

/// <summary>One leaf of a nested column, per chunk of a segment: its entries, its nulls, and bounds in key form.</summary>
internal sealed record LeafStatsEntry(int[] Path, long[] Counts, long[] NullCounts, byte[][] Min, byte[][] Max);

internal sealed record IndexPageRef(byte[] First, int Count, SectionRef At);

internal sealed record IndexDirectory(List<IndexPageRef> Pages, SectionRef? Nulls);

internal static class Catalog
{
    private const int DigestSize = 32;

    private static JazminFormatException Bad(string what) => new($"Catalog: {what}");

    private static int TypeId(JazminType type) => type switch
    {
        JazminType.Bool => 1,
        JazminType.Int => 2,
        JazminType.Float => 3,
        JazminType.Decimal => 4,
        JazminType.String => 5,
        JazminType.DateTime => 6,
        JazminType.Binary => 7,
        JazminType.Json => 8,
        JazminType.List => 9,
        JazminType.Object => 10,
        _ => throw new JazminValidationException($"Unknown type {type}"),
    };

    private static JazminType TypeOf(ulong id, string column) => id switch
    {
        1 => JazminType.Bool,
        2 => JazminType.Int,
        3 => JazminType.Float,
        4 => JazminType.Decimal,
        5 => JazminType.String,
        6 => JazminType.DateTime,
        7 => JazminType.Binary,
        8 => JazminType.Json,
        9 => JazminType.List,
        10 => JazminType.Object,
        _ => throw Bad($"column '{column}' has an unknown type"),
    };

    /// <summary>Numbers stored as differences: the first absolute, then each from the previous one.</summary>
    private static long[] Differences(IReadOnlyList<long> values)
    {
        var output = new long[values.Count];
        long previous = 0;
        for (var i = 0; i < values.Count; i++)
        {
            output[i] = values[i] - previous;
            previous = values[i];
        }
        return output;
    }

    private static List<long> Cumulative(List<long> values)
    {
        long total = 0;
        try
        {
            for (var i = 0; i < values.Count; i++) values[i] = total = checked(total + values[i]);
        }
        catch (OverflowException)
        {
            throw Bad("value out of range");
        }
        return values;
    }

    private static int Int(long v) => v is >= 0 and <= int.MaxValue ? (int)v : throw Bad("value out of range");

    // ---- SectionRef ---------------------------------------------------------------------------------

    private static Action<ProtoWriter> WriteRef(SectionRef r) => w =>
    {
        w.UInt(1, r.Offset).UInt(2, (ulong)r.Length);
        if (r.Digest is not null) w.Bytes(3, r.Digest);
    };

    private static SectionRef ReadRef(ArraySegment<byte> message)
    {
        long offset = 0;
        var length = 0;
        byte[]? digest = null;
        var r = new ProtoReader(message);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: offset = r.Int64Value(); break;
                case 2: length = r.Int32(); break;
                case 3: digest = r.ByteArray(); break;
                default: r.Skip(); break;
            }
        }
        return new SectionRef(offset, length, digest);
    }

    // ---- Columns ------------------------------------------------------------------------------------

    private static Action<ProtoWriter> WriteColumn(ColumnDef c) => w =>
    {
        w.UInt(1, (ulong)c.Position).String(2, c.Name).UInt(3, (ulong)TypeId(c.Type)).Bool(4, c.Required)
            .String(5, c.Description).String(6, c.Attributes);
        foreach (var f in c.Fields ?? []) w.Message(8, WriteColumn(f), true);
        if (c.Item is not null) w.Message(9, WriteColumn(c.Item), true);
    };

    private static ColumnDef ReadColumn(ArraySegment<byte> message, int depth = 0)
    {
        if (depth > FormatConstants.MaxNestingDepth) throw Bad($"columns are nested more than {FormatConstants.MaxNestingDepth} levels deep");
        int position = 0;
        string name = "";
        ulong type = 0, unit = 0;
        bool required = false;
        string? description = null, attributes = null;
        ColumnDef? item = null;
        List<ColumnDef>? fields = null;
        var r = new ProtoReader(message);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: position = r.Int32(); break;
                case 2: name = r.String(); break;
                case 3: type = r.UInt64(); break;
                case 4: required = r.Bool(); break;
                case 5: description = r.String(); break;
                case 6: attributes = r.String(); break;
                case 7: unit = r.UInt64(); break;
                case 8: (fields ??= []).Add(ReadColumn(r.Bytes(), depth + 1)); break;
                case 9: item = ReadColumn(r.Bytes(), depth + 1); break;
                default: r.Skip(); break;
            }
        }
        if (unit != 0) throw Bad($"column '{name}' uses an unknown time unit");
        var kind = TypeOf(type, name);
        // Spec 5.4: a list has exactly its item, an object its fields (positions in order, names unique), nothing else.
        var shaped = kind switch
        {
            JazminType.List => item is not null && fields is null,
            JazminType.Object => item is null && fields is { Count: > 0 } && fields.Select((x, i) => x.Position == i).All(ok => ok)
                && fields.Select(x => x.Name).Distinct(StringComparer.Ordinal).Count() == fields.Count,
            _ => item is null && fields is null,
        };
        if (!shaped) throw Bad($"column '{name}' has an invalid structure");
        return new ColumnDef { Position = position, Name = name, Type = kind, Required = required, Description = description, Attributes = attributes, Item = item, Fields = fields };
    }

    public static byte[] EncodeColumnDefinitions(IEnumerable<ColumnDef> columns)
    {
        var w = new ProtoWriter();
        foreach (var c in columns) w.Message(1, WriteColumn(c), true);
        return w.ToArray();
    }

    public static List<ColumnDef> DecodeColumnDefinitions(byte[] raw)
    {
        var columns = new List<ColumnDef>();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            if (f == 1) columns.Add(ReadColumn(r.Bytes()));
            else r.Skip();
        }
        return columns;
    }

    // ---- Partitions, indexes, tables ------------------------------------------------------------------

    private static Action<ProtoWriter> WritePartition(PartitionDef p) => w =>
    {
        w.Bytes(1, p.Id);
        foreach (var s in p.Segments) w.Message(2, WriteRef(s), true);
    };

    private static PartitionDef ReadPartition(ArraySegment<byte> message)
    {
        var p = new PartitionDef();
        byte[] id = [];
        var r = new ProtoReader(message);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: id = r.ByteArray(); break;
                case 2: p.Segments.Add(ReadRef(r.Bytes())); break;
                default: r.Skip(); break;
            }
        }
        return new PartitionDef { Id = id, Segments = p.Segments };
    }

    private static Action<ProtoWriter> WriteIndexRef(IndexRef ix) => w =>
        w.String(1, ix.Column).String(2, ix.Kind).Message(3, WriteRef(ix.Section)).UInt(4, (ulong)ix.Segment);

    private static IndexRef ReadIndexRef(ArraySegment<byte> message)
    {
        string column = "", kind = "";
        SectionRef? section = null;
        var segment = 0;
        var r = new ProtoReader(message);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: column = r.String(); break;
                case 2: kind = r.String(); break;
                case 3: section = ReadRef(r.Bytes()); break;
                case 4: segment = r.Int32(); break;
                default: r.Skip(); break;
            }
        }
        return new IndexRef(column, kind, section ?? throw Bad($"index on '{column}' has no section"), segment);
    }

    private static Action<ProtoWriter> WriteTable(TableDef t) => w =>
    {
        w.String(1, t.Name).UInt(2, (ulong)t.ColumnCount);
        foreach (var g in t.ColumnGroups)
        {
            w.Message(3, gw =>
            {
                gw.String(1, g.Name);
                foreach (var c in g.Columns) gw.Message(2, WriteColumn(c), true);
                gw.UInt(3, (ulong)g.ColumnCount).Message(4, g.Definitions is null ? null : WriteRef(g.Definitions));
            }, true);
        }
        foreach (var name in t.SortedBy) w.Always(4, System.Text.Encoding.UTF8.GetBytes(name));
        w.String(5, t.PartitionBy).UInt(6, t.RowCount).UInt(7, t.DeletedCount).UInt(8, (ulong)t.ChunkCount);
        foreach (var p in t.Partitions) w.Message(9, WritePartition(p), true);
        w.Message(10, t.PartitionTable is null ? null : WriteRef(t.PartitionTable));
        foreach (var ix in t.Indexes) w.Message(11, WriteIndexRef(ix), true);
        w.Message(12, t.Deletes is null ? null : WriteRef(t.Deletes));
        foreach (var k in t.Sort) w.Message(13, kw => kw.String(1, k.Column).UInt(2, k.NoCase ? 1UL : 0).UInt(3, k.Natural ? 1UL : 0), true);
    };

    private static JazminSortKey ReadSortKey(ArraySegment<byte> message)
    {
        var (column, nocase, natural) = ("", false, false);
        var r = new ProtoReader(message);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: column = r.String(); break;
                case 2: nocase = r.Int64Value() != 0; break;
                case 3: natural = r.Int64Value() != 0; break;
                default: r.Skip(); break;
            }
        }
        return new JazminSortKey(column) { NoCase = nocase, Natural = natural };
    }

    private static TableDef ReadTable(ArraySegment<byte> message)
    {
        var t = new TableDef();
        var r = new ProtoReader(message);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: t.Name = r.String(); break;
                case 2: t.ColumnCount = r.Int32(); break;
                case 3:
                {
                    string name = "";
                    var columns = new List<ColumnDef>();
                    var count = 0;
                    SectionRef? definitions = null;
                    var g = new ProtoReader(r.Bytes());
                    while (g.Next(out var gf))
                    {
                        switch (gf)
                        {
                            case 1: name = g.String(); break;
                            case 2: columns.Add(ReadColumn(g.Bytes())); break;
                            case 3: count = g.Int32(); break;
                            case 4: definitions = ReadRef(g.Bytes()); break;
                            default: g.Skip(); break;
                        }
                    }
                    t.ColumnGroups.Add(new ColumnGroupDef { Name = name, Columns = columns, ColumnCount = count, Definitions = definitions });
                    break;
                }
                case 4: t.SortedBy.Add(r.String()); break;
                case 5: t.PartitionBy = r.String(); break;
                case 6: t.RowCount = r.Int64Value(); break;
                case 7: t.DeletedCount = r.Int64Value(); break;
                case 8: t.ChunkCount = r.Int32(); break;
                case 9: t.Partitions.Add(ReadPartition(r.Bytes())); break;
                case 10: t.PartitionTable = ReadRef(r.Bytes()); break;
                case 11: t.Indexes.Add(ReadIndexRef(r.Bytes())); break;
                case 12: t.Deletes = ReadRef(r.Bytes()); break;
                case 13: t.Sort.Add(ReadSortKey(r.Bytes())); break;
                default: r.Skip(); break;
            }
        }
        return t;
    }

    // ---- Header -------------------------------------------------------------------------------------

    private static readonly string[] KeyringGroups = ["", FormatConstants.KeyringData, FormatConstants.KeyringIndex, FormatConstants.KeyringFiles];

    public static byte[] EncodeHeader(HeaderDef h)
    {
        var w = new ProtoWriter(1024);
        foreach (var f in h.ReaderFeatures) w.Always(1, System.Text.Encoding.UTF8.GetBytes(f));
        foreach (var f in h.WriterFeatures) w.Always(2, System.Text.Encoding.UTF8.GetBytes(f));
        w.Int64(3, h.Created).Int64(4, h.Modified).UInt(5, (ulong)h.AppendCount).String(6, h.Metadata);
        foreach (var t in h.Tables) w.Message(7, WriteTable(t), true);
        if (h.Keyring is { } keyring)
        {
            w.Message(8, kw =>
            {
                for (var i = 1; i < KeyringGroups.Length; i++)
                    if (keyring.TryGetValue(KeyringGroups[i], out var secret)) kw.Bytes(i, secret);
            });
        }
        if (h.Files is { } files)
        {
            w.Message(9, fw =>
            {
                foreach (var (group, section) in files.Directories) fw.Message(1, dw => dw.String(1, group).Message(2, WriteRef(section)), true);
                fw.UInt(2, (ulong)files.NextContent).String(3, files.Package).UInt(4, (ulong)files.Segment);
            }, true);
        }
        if (h.Access is { } access) w.Message(10, aw => aw.Message(1, WriteRef(access.OwnerDirectory)).Message(2, WriteRef(access.OwnerCatalog)), true);
        foreach (var d in h.Deltas) w.Message(11, WriteRef(d), true);
        // The version chain (spec 11.3): the previous version's trailer offset, and this version's note.
        if (h.Previous != 0) w.UInt(12, h.Previous);
        if (h.Note.Length != 0) w.String(13, h.Note);
        return w.ToArray();
    }

    public static HeaderDef DecodeHeader(byte[] raw)
    {
        var h = new HeaderDef();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: h.ReaderFeatures.Add(r.String()); break;
                case 2: h.WriterFeatures.Add(r.String()); break;
                case 3: h.Created = r.SignedInt64(); break;
                case 4: h.Modified = r.SignedInt64(); break;
                case 5: h.AppendCount = r.Int32(); break;
                case 6: h.Metadata = r.String(); break;
                case 7: h.Tables.Add(ReadTable(r.Bytes())); break;
                case 8:
                {
                    var keyring = new Dictionary<string, byte[]>();
                    var k = new ProtoReader(r.Bytes());
                    while (k.Next(out var kf))
                    {
                        if (kf < KeyringGroups.Length) keyring[KeyringGroups[kf]] = k.ByteArray();
                        else k.Skip();
                    }
                    h.Keyring = keyring;
                    break;
                }
                case 9:
                {
                    var directories = new List<(string, SectionRef)>();
                    int next = 0, segment = 0;
                    var package = "";
                    var fr = new ProtoReader(r.Bytes());
                    while (fr.Next(out var ff))
                    {
                        switch (ff)
                        {
                            case 1:
                            {
                                var group = "";
                                SectionRef? section = null;
                                var d = new ProtoReader(fr.Bytes());
                                while (d.Next(out var df))
                                {
                                    if (df == 1) group = d.String();
                                    else if (df == 2) section = ReadRef(d.Bytes());
                                    else d.Skip();
                                }
                                directories.Add((group, section ?? throw Bad("file directory without a section")));
                                break;
                            }
                            case 2: next = fr.Int32(); break;
                            case 3: package = fr.String(); break;
                            case 4: segment = fr.Int32(); break;
                            default: fr.Skip(); break;
                        }
                    }
                    h.Files = new FilesInfo { Directories = directories, NextContent = next, Package = package, Segment = segment };
                    break;
                }
                case 10:
                {
                    SectionRef? directory = null, catalog = null;
                    var a = new ProtoReader(r.Bytes());
                    while (a.Next(out var af))
                    {
                        if (af == 1) directory = ReadRef(a.Bytes());
                        else if (af == 2) catalog = ReadRef(a.Bytes());
                        else a.Skip();
                    }
                    h.Access = new AccessRefs(directory ?? throw Bad("owner directory is missing"), catalog ?? throw Bad("owner catalog is missing"));
                    break;
                }
                case 11: h.Deltas.Add(ReadRef(r.Bytes())); break;
                case 12: h.Previous = r.UInt64(); break;
                case 13: h.Note = r.String(); break;
                default: r.Skip(); break;
            }
        }
        if (h.Tables.Count == 0) throw Bad("the header lists no table");
        return h;
    }

    // ---- Partition table, deltas, owner catalog -------------------------------------------------------

    public static byte[] EncodePartitionTable(IEnumerable<PartitionDef> partitions)
    {
        var w = new ProtoWriter();
        foreach (var p in partitions) w.Message(1, WritePartition(p), true);
        return w.ToArray();
    }

    public static List<PartitionDef> DecodePartitionTable(byte[] raw)
    {
        var partitions = new List<PartitionDef>();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            if (f == 1) partitions.Add(ReadPartition(r.Bytes()));
            else r.Skip();
        }
        return partitions;
    }

    /// <summary>
    /// The partitions with these ids in a PartitionTable section, decoding only those: a key holder needs its own few
    /// entries, not every partition's (spec 6.3).
    /// </summary>
    public static List<PartitionDef> FindPartitions(byte[] raw, IReadOnlyList<byte[]> ids)
    {
        var found = new List<PartitionDef>();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            if (f != 1)
            {
                r.Skip();
                continue;
            }
            var entry = r.Bytes();
            var span = entry.AsSpan();
            // Writers put the id first: compare it in place. Any other field order is decoded in full.
            var idFirst = span.Length >= 2 && span[0] == 0x0a && span[1] < 0x80 && 2 + span[1] <= span.Length;
            if (idFirst)
            {
                var id = span.Slice(2, span[1]);
                var match = false;
                foreach (var want in ids) match |= id.SequenceEqual(want);
                if (match) found.Add(ReadPartition(entry));
                continue;
            }
            var p = ReadPartition(entry);
            if (ids.Any(want => want.AsSpan().SequenceEqual(p.Id))) found.Add(p);
        }
        return found;
    }

    /// <summary>Delta: new partitions, and new directory segments of existing ones, per table.</summary>
    public static byte[] EncodeDelta(int table, IEnumerable<PartitionDef> partitions)
    {
        var w = new ProtoWriter();
        w.Message(1, tw =>
        {
            tw.UInt(1, (ulong)table);
            foreach (var p in partitions) tw.Message(2, WritePartition(p), true);
        }, true);
        return w.ToArray();
    }

    public static List<(int Table, List<PartitionDef> Partitions)> DecodeDelta(byte[] raw)
    {
        var tables = new List<(int, List<PartitionDef>)>();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            if (f != 1)
            {
                r.Skip();
                continue;
            }
            var table = 0;
            var partitions = new List<PartitionDef>();
            var t = new ProtoReader(r.Bytes());
            while (t.Next(out var tf))
            {
                if (tf == 1) table = t.Int32();
                else if (tf == 2) partitions.Add(ReadPartition(t.Bytes()));
                else t.Skip();
            }
            tables.Add((table, partitions));
        }
        return tables;
    }

    /// <summary>The owner catalog (spec 7.6.5): the indexes of every table, and its chunk map sections.</summary>
    public static byte[] EncodeOwnerCatalog(IEnumerable<OwnerTable> tables)
    {
        var w = new ProtoWriter();
        foreach (var t in tables)
        {
            w.Message(1, tw =>
            {
                tw.UInt(1, (ulong)t.Table);
                foreach (var ix in t.Indexes) tw.Message(2, WriteIndexRef(ix), true);
                if (t.ChunkMap is { } map) tw.Message(3, WriteRef(map));
                if (t.ChunkMapAppended is { } appended) tw.Message(4, WriteRef(appended)).UInt(5, (ulong)t.ChunkMapSegment);
            }, true);
        }
        return w.ToArray();
    }

    /// <summary>The indexes of one table in the owner catalog.</summary>
    public static List<IndexRef> DecodeOwnerCatalog(byte[] raw, int table) =>
        DecodeOwnerCatalog(raw).FirstOrDefault(t => t.Table == table)?.Indexes ?? new List<IndexRef>();

    public static List<OwnerTable> DecodeOwnerCatalog(byte[] raw)
    {
        var tables = new List<OwnerTable>();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            if (f != 1)
            {
                r.Skip();
                continue;
            }
            var number = 0;
            var indexes = new List<IndexRef>();
            SectionRef? map = null, appended = null;
            var segment = 0;
            var t = new ProtoReader(r.Bytes());
            while (t.Next(out var tf))
            {
                if (tf == 1) number = t.Int32();
                else if (tf == 2) indexes.Add(ReadIndexRef(t.Bytes()));
                else if (tf == 3) map = ReadRef(t.Bytes());
                else if (tf == 4) appended = ReadRef(t.Bytes());
                else if (tf == 5) segment = t.Int32();
                else t.Skip();
            }
            tables.Add(new OwnerTable(number, indexes, map, appended, segment));
        }
        return tables;
    }

    /// <summary>A chunk map section (spec 7.6.5).</summary>
    public static byte[] EncodeChunkMap(ChunkMap map)
    {
        var w = new ProtoWriter();
        w.Packed(1, map.RowCounts);
        foreach (var id in map.Partitions) w.Always(2, Base64Url.Decode(id));
        w.Packed(3, map.PartitionOf);
        return w.ToArray();
    }

    public static ChunkMap DecodeChunkMap(byte[] raw)
    {
        var map = ChunkMap.Empty();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            if (f == 1) r.Packed(map.RowCounts);
            else if (f == 2) map.Partitions.Add(Base64Url.Encode(r.ByteArray()));
            else if (f == 3) r.Packed(map.PartitionOf);
            else r.Skip();
        }
        return map;
    }

    /// <summary>Chunk maps joined: the second's chunks follow the first's (partition indexes made to point at one list). Null if the second is not valid.</summary>
    public static ChunkMap? JoinChunkMaps(ChunkMap first, ChunkMap second)
    {
        var joined = new ChunkMap(new List<long>(first.RowCounts), new List<string>(first.Partitions), new List<long>(first.PartitionOf));
        var at = new Dictionary<string, int>(StringComparer.Ordinal);
        for (var i = 0; i < joined.Partitions.Count; i++) at.TryAdd(joined.Partitions[i], i);
        foreach (var p in second.PartitionOf)
        {
            if (p < 0 || p >= second.Partitions.Count) return null;
            var id = second.Partitions[(int)p];
            if (!at.TryGetValue(id, out var index))
            {
                index = joined.Partitions.Count;
                at[id] = index;
                joined.Partitions.Add(id);
            }
            joined.PartitionOf.Add(index);
        }
        joined.RowCounts.AddRange(second.RowCounts);
        return joined;
    }

    // ---- Chunk directories and statistics (spec 6.3, 6.4) ---------------------------------------------

    public static byte[] EncodeChunkDirectory(IReadOnlyList<ChunkEntry> chunks, IReadOnlyList<StatsBlock> statistics, bool withDigests)
    {
        var parts = chunks.SelectMany(c => c.Parts).ToList();
        var w = new ProtoWriter(chunks.Count * 12 + parts.Count * (withDigests ? 40 : 8) + 64);
        w.Packed(1, Differences(chunks.Select(c => (long)c.Ordinal).ToList()));
        w.Packed(2, Differences(chunks.Select(c => c.RowStart).ToList()));
        w.Packed(3, chunks.Select(c => (long)c.RowCount).ToList());
        w.Packed(4, Differences(parts.Select(p => p.Offset).ToList()));
        w.Packed(5, parts.Select(p => (long)p.Length).ToList());
        if (withDigests) w.Bytes(6, parts.SelectMany(p => p.Digest!).ToArray());
        foreach (var s in statistics) w.Message(7, sw => sw.Packed(1, s.Columns.Select(c => (long)c).ToList()).Message(2, WriteRef(s.Section)), true);
        return w.ToArray();
    }

    public static ChunkDirectory DecodeChunkDirectory(byte[] raw, int groupCount)
    {
        var d = DecodeChunkDirectoryLists(raw, groupCount);
        var chunks = new List<ChunkEntry>(d.Ordinals.Length);
        for (var i = 0; i < d.Ordinals.Length; i++)
        {
            var parts = new SectionRef[groupCount];
            for (var g = 0; g < groupCount; g++)
            {
                var k = i * groupCount + g;
                parts[g] = new SectionRef(d.Offsets[k], d.Lengths[k], d.Digests?[(k * DigestSize)..((k + 1) * DigestSize)]);
            }
            chunks.Add(new ChunkEntry { Ordinal = d.Ordinals[i], RowStart = d.RowStarts[i], RowCount = d.RowCounts[i], Parts = parts });
        }
        return new ChunkDirectory(chunks, d.Statistics);
    }

    public static ChunkDirectoryLists DecodeChunkDirectoryLists(byte[] raw, int groupCount)
    {
        List<long> ordinals = new(), rowStarts = new(), rowCounts = new(), offsets = new(), lengths = new();
        byte[]? digests = null;
        var statistics = new List<StatsBlock>();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: r.Packed(ordinals); break;
                case 2: r.Packed(rowStarts); break;
                case 3: r.Packed(rowCounts); break;
                case 4: r.Packed(offsets); break;
                case 5: r.Packed(lengths); break;
                case 6: digests = r.ByteArray(); break;
                case 7:
                {
                    var columns = new List<long>();
                    SectionRef? section = null;
                    var s = new ProtoReader(r.Bytes());
                    while (s.Next(out var sf))
                    {
                        if (sf == 1) s.Packed(columns);
                        else if (sf == 2) section = ReadRef(s.Bytes());
                        else s.Skip();
                    }
                    statistics.Add(new StatsBlock(columns.Select(Int).ToArray(), section ?? throw Bad("statistics block without a section")));
                    break;
                }
                default: r.Skip(); break;
            }
        }
        Cumulative(ordinals);
        Cumulative(rowStarts);
        Cumulative(offsets);
        var n = ordinals.Count;
        if (rowStarts.Count != n || rowCounts.Count != n || offsets.Count != n * groupCount || lengths.Count != n * groupCount)
            throw Bad("chunk directory lists are inconsistent");
        if (digests is not null && digests.Length != n * groupCount * DigestSize) throw Bad("chunk directory digests are inconsistent");
        return new ChunkDirectoryLists(ordinals.Select(Int).ToArray(), rowStarts.ToArray(), rowCounts.Select(Int).ToArray(),
            offsets.ToArray(), lengths.Select(Int).ToArray(), digests, statistics);
    }

    public static byte[] EncodeStatistics(IEnumerable<ColumnStatsEntry> columns)
    {
        var w = new ProtoWriter();
        foreach (var c in columns)
        {
            w.Message(1, cw =>
            {
                cw.Packed(1, c.NullCounts);
                foreach (var b in c.Min) cw.Always(2, b);
                foreach (var b in c.Max) cw.Always(3, b);
                foreach (var leaf in c.Leaves)
                {
                    cw.Message(4, lw =>
                    {
                        lw.Packed(1, leaf.Path.Select(p => (long)p).ToArray());
                        lw.Packed(2, leaf.Counts);
                        lw.Packed(3, leaf.NullCounts);
                        foreach (var b in leaf.Min) lw.Always(4, b);
                        foreach (var b in leaf.Max) lw.Always(5, b);
                    }, true);
                }
            }, true);
        }
        return w.ToArray();
    }

    public static List<ColumnStatsEntry> DecodeStatistics(byte[] raw)
    {
        var columns = new List<ColumnStatsEntry>();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            if (f != 1)
            {
                r.Skip();
                continue;
            }
            var nulls = new List<long>();
            List<byte[]> min = new(), max = new();
            var leaves = new List<LeafStatsEntry>();
            var c = new ProtoReader(r.Bytes());
            while (c.Next(out var cf))
            {
                switch (cf)
                {
                    case 1: c.Packed(nulls); break;
                    case 2: min.Add(c.ByteArray()); break;
                    case 3: max.Add(c.ByteArray()); break;
                    case 4: leaves.Add(DecodeLeafStatistics(c.Bytes())); break;
                    default: c.Skip(); break;
                }
            }
            columns.Add(new ColumnStatsEntry(nulls.ToArray(), min.ToArray(), max.ToArray()) { Leaves = [.. leaves] });
        }
        return columns;
    }

    private static LeafStatsEntry DecodeLeafStatistics(ArraySegment<byte> raw)
    {
        List<long> path = new(), counts = new(), nulls = new();
        List<byte[]> min = new(), max = new();
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: r.Packed(path); break;
                case 2: r.Packed(counts); break;
                case 3: r.Packed(nulls); break;
                case 4: min.Add(r.ByteArray()); break;
                case 5: max.Add(r.ByteArray()); break;
                default: r.Skip(); break;
            }
        }
        if (path.Count > FormatConstants.MaxNestingDepth || path.Exists(p => p is < 0 or > int.MaxValue)) throw Bad("statistics name a field that does not exist");
        return new LeafStatsEntry([.. path.Select(p => (int)p)], [.. counts], [.. nulls], [.. min], [.. max]);
    }

    // ---- Sorted index directory (spec 8.1) ----------------------------------------------------------

    public static byte[] EncodeIndexDirectory(IReadOnlyList<IndexPageRef> pages, SectionRef? nulls, bool withDigests)
    {
        var w = new ProtoWriter(pages.Count * 24 + 64);
        foreach (var p in pages) w.Always(1, p.First);
        w.Packed(2, pages.Select(p => (long)p.Count).ToList());
        w.Packed(3, Differences(pages.Select(p => p.At.Offset).ToList()));
        w.Packed(4, pages.Select(p => (long)p.At.Length).ToList());
        if (withDigests) w.Bytes(5, pages.SelectMany(p => p.At.Digest!).ToArray());
        w.Message(6, nulls is null ? null : WriteRef(nulls));
        return w.ToArray();
    }

    public static IndexDirectory DecodeIndexDirectory(byte[] raw)
    {
        var firsts = new List<byte[]>();
        List<long> counts = new(), offsets = new(), lengths = new();
        byte[]? digests = null;
        SectionRef? nulls = null;
        var r = new ProtoReader(raw);
        while (r.Next(out var f))
        {
            switch (f)
            {
                case 1: firsts.Add(r.ByteArray()); break;
                case 2: r.Packed(counts); break;
                case 3: r.Packed(offsets); break;
                case 4: r.Packed(lengths); break;
                case 5: digests = r.ByteArray(); break;
                case 6: nulls = ReadRef(r.Bytes()); break;
                default: r.Skip(); break;
            }
        }
        Cumulative(offsets);
        var n = firsts.Count;
        if (counts.Count != n || offsets.Count != n || lengths.Count != n) throw Bad("index directory lists are inconsistent");
        if (digests is not null && digests.Length != n * DigestSize) throw Bad("index directory digests are inconsistent");
        var pages = new List<IndexPageRef>(n);
        for (var i = 0; i < n; i++)
            pages.Add(new IndexPageRef(firsts[i], Int(counts[i]), new SectionRef(offsets[i], Int(lengths[i]), digests?[(i * DigestSize)..((i + 1) * DigestSize)])));
        return new IndexDirectory(pages, nulls);
    }
}
