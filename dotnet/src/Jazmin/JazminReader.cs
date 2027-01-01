using System.Buffers.Binary;
using System.Globalization;
using System.Linq.Expressions;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Jazmin.Format;
using Jazmin.Query;
using Jazmin.Serialization;

namespace Jazmin;

public sealed class JazminReadOptions
{
    /// <summary>
    /// Internal (a change file's sender): keys to try, in order, on a file encrypted with a key; the file opens with the
    /// first whose header key opens its header (<see cref="JazminReader.KeyIndex"/>), each tried on the header alone.
    /// </summary>
    internal IReadOnlyList<byte[]>? CandidateKeys { get; init; }

    /// <summary>
    /// Internal (ApplyChanges, FileSubmission): refuse Brotli sections. Change files and submissions are written by people
    /// the owner doesn't control, and JAZMIN never writes them with Brotli, so a Brotli section there can only be meant
    /// for the decoder (CVE-2026-111497): it is refused before anything is decompressed.
    /// </summary>
    internal bool RefuseBrotli { get; init; }

    /// <summary>Master key (also the owner key of an access-controlled file).</summary>
    public JazminKey? Key { get; set; }

    /// <summary>Access key for an access-controlled file: opens only the granted partitions and column groups.</summary>
    public JazminAccessKey? AccessKey { get; set; }

    public string? Password { get; set; }

    /// <summary>Online access keys: the "jzu1-..." token from the file owner's key service.</summary>
    public string? UnlockToken { get; set; }

    /// <summary>Clock for expiry checks (default: the system clock).</summary>
    [Obsolete("Removed in 2.0: setting the clock back lets an expired key open the file (docs/SECURITY-REVIEW.md, D1). Expiry is checked against the system clock.")]
    public DateTimeOffset? Now { get; set; }

    /// <summary>Expiring keys: where last-seen records are kept (default: <see cref="JazminDirectoryAccessStateStore.DefaultDirectory"/>).</summary>
    public IJazminAccessStateStore? AccessState { get; set; }

    /// <summary>Expiring keys: detect a clock set back since the last access (default true).</summary>
    public bool CheckClockRollback { get; set; } = true;

    /// <summary>
    /// Memory or speed first (default <see cref="JazminPriority.Balanced"/>): sets the default of
    /// <see cref="MaxDegreeOfParallelism"/> and how many decoded columns a scan keeps in flight.
    /// </summary>
    public JazminPriority Priority { get; set; }

    /// <summary>
    /// Chunks decoded ahead on worker threads during scans. The file is still read in order on the calling thread;
    /// 1 decodes everything on the calling thread. Default by <see cref="Priority"/>: Balanced up to 4, Memory 1,
    /// Speed up to 8. To bound memory, read-ahead is also limited to about 128 decoded columns in flight (Speed:
    /// 1,024), so with Balanced, full reads of very wide tables stay sequential.
    /// </summary>
    public int MaxDegreeOfParallelism
    {
        get => _maxDegreeOfParallelism ?? Priority switch
        {
            JazminPriority.Memory => 1,
            JazminPriority.Speed => Math.Min(Environment.ProcessorCount, 8),
            _ => Math.Min(Environment.ProcessorCount, 4),
        };
        set => _maxDegreeOfParallelism = value;
    }

    private int? _maxDegreeOfParallelism;

    /// <summary>The table to read, by name (default: the first). See <see cref="JazminReader.Tables"/>.</summary>
    public string? Table { get; set; }

    /// <summary>
    /// Open the file as of an earlier version (spec 11.3): the version number from <see cref="JazminReader.Versions"/>.
    /// 0 is the full write; k is the file after k appends. Default: the newest. A value past the newest is an error.
    /// </summary>
    public int? AsOf { get; set; }

    /// <summary>Internal (<see cref="JazminReader.Refresh"/>): the key the last version derived from <see cref="Password"/>.</summary>
    internal JazminReader.DerivedKey? Derived { get; set; }

    /// <summary>A copy for a reader to keep (the caller may change these options later), reading <paramref name="table"/>.</summary>
    internal JazminReadOptions Copy(string? table) => new()
    {
        CandidateKeys = CandidateKeys,
        Key = Key,
        AccessKey = AccessKey,
        Password = Password,
        UnlockToken = UnlockToken,
#pragma warning disable CS0618 // the clock option is obsolete for callers, still honoured until 2.0
        Now = Now,
#pragma warning restore CS0618
        AccessState = AccessState,
        CheckClockRollback = CheckClockRollback,
        Priority = Priority,
        _maxDegreeOfParallelism = _maxDegreeOfParallelism,
        Table = table,
        AsOf = AsOf,
    };
}

/// <summary>One version a file holds (spec 11.3), as <see cref="JazminReader.Versions"/> gives it.</summary>
/// <param name="Version">The version number: 0 is the full write, k is the file after k appends.</param>
/// <param name="WrittenAt">When this version was written.</param>
/// <param name="Note">The note given when this version was written, or null.</param>
/// <param name="Rows">Each table's live row count at this version, in the file's table order.</param>
public sealed record JazminVersion(int Version, DateTimeOffset WrittenAt, string? Note, IReadOnlyList<JazminVersionTable> Rows);

/// <summary>A table's live row count at a version (<see cref="JazminVersion.Rows"/>).</summary>
public sealed record JazminVersionTable(string Table, long Rows);

public sealed class JazminQueryOptions
{
    /// <summary>
    /// Columns to return, each named once, in the order wanted (default: all visible). A name that is not a column,
    /// and a column named twice, are a <see cref="JazminValidationException"/>.
    /// </summary>
    public IReadOnlyList<string>? Select { get; set; }

    /// <summary>Rows that are passed over first: a whole number from 0. A negative one is a <see cref="JazminValidationException"/> when the rows are asked for.</summary>
    public long Offset { get; set; }

    /// <summary>The most rows that are given: a whole number from 0, or null for all. A negative one is a <see cref="JazminValidationException"/> when the rows are asked for.</summary>
    public long? Limit { get; set; }

    /// <summary>
    /// Last row first (1.7): in a file sorted by date, the newest first, as fast as the oldest (the reader starts at the
    /// last chunk). <see cref="Offset"/> and <see cref="Limit"/> count from the end.
    /// </summary>
    public bool Reverse { get; set; }

    /// <summary>
    /// Reports how far a long read has got, after each chunk it reads (none when no chunk needs reading): see
    /// <see cref="JazminReadProgress"/>.
    /// </summary>
    public IProgress<JazminReadProgress>? Progress { get; set; }

    /// <summary>
    /// Stops the read before its next chunk, with an <see cref="OperationCanceledException"/>. Synchronous reads take it
    /// here; the async methods also take one of their own.
    /// </summary>
    public CancellationToken CancellationToken { get; set; }

    /// <summary>LINQ: nested columns trimmed to the fields a query reads, by name (see QueryUsage).</summary>
    internal IReadOnlyDictionary<string, JazminColumn>? Trimmed { get; init; }
}

/// <summary>
/// How far a long read has got, reported after each chunk: <paramref name="Done"/> chunks read of the
/// <paramref name="Total"/> it plans to read, and <paramref name="Matches"/> matching rows so far. A limit can end a read
/// before Done reaches Total.
/// </summary>
public readonly record struct JazminReadProgress(long Done, long Total, long Matches);

/// <summary>
/// Progress and stopping for one read: before each chunk is read, the chunks finished so far are reported and the token
/// checked, so a stop takes effect before the next chunk.
/// </summary>
internal sealed class ReadWatch(IProgress<JazminReadProgress>? progress, CancellationToken cancellationToken, long total)
{
    private long _started;

    /// <summary>Null when a read asks for neither: it then runs as before. A token already cancelled stops it now.</summary>
    public static ReadWatch? For(IProgress<JazminReadProgress>? progress, CancellationToken cancellationToken, Func<long> total)
    {
        if (progress is null && !cancellationToken.CanBeCanceled) return null;
        cancellationToken.ThrowIfCancellationRequested();
        return new ReadWatch(progress, cancellationToken, progress is null ? 0 : total());
    }

    public void ChunkStarts(long matches)
    {
        if (_started > 0) progress?.Report(new JazminReadProgress(_started, total, matches));
        cancellationToken.ThrowIfCancellationRequested();
        _started++;
    }

    /// <summary>The last report, once the read is done or a limit ended it.</summary>
    public void Done(long matches)
    {
        if (_started > 0) progress?.Report(new JazminReadProgress(_started, total, matches));
    }
}

/// <summary>How a filter executes: via indexes (candidate rows) or a chunk scan (chunks skipped by statistics).</summary>
/// <summary>An index's segments (<see cref="JazminReader.Storage"/>): 1 after a full write, one more per append.</summary>
public sealed record JazminIndexSegments(string Column, string Kind, int Segments);

/// <summary>A table's part of <see cref="JazminStorage"/>.</summary>
public sealed record JazminTableStorage(
    string Name, long Rows, long DeletedRows, long DeletedBytes, long Chunks, long RowsPerChunk, IReadOnlyList<JazminIndexSegments> Indexes);

/// <summary>
/// How a file's bytes are used (<see cref="JazminReader.Storage"/>): used and unused bytes, deleted rows still stored
/// (their bytes estimated), appends since the last full write, and each table's chunks and index segments.
/// </summary>
public sealed record JazminStorage(
    long FileBytes, long UsedBytes, long UnusedBytes, long DeletedRows, long DeletedBytes, int AppendCount, IReadOnlyList<JazminTableStorage> Tables);

/// <summary>
/// What <see cref="JazminReader.Verify"/> checked: how (<paramref name="CheckedBy"/>: "signature" in a shared file,
/// "encryption" in a file with a key or password, "checksum" in a plain file), the sections and their bytes, and the
/// bytes the current version doesn't use (replaced by appends), counted, not checked. <paramref name="PublisherBytes"/>:
/// the publisher signature block before the header (spec 6.9), checked whole but not who signed it
/// (<see cref="JazminFile.VerifyPublisher(string, JazminPublisherOptions?)"/> does that), or 0. The preamble (64 bytes),
/// the trailer (44), <paramref name="Bytes"/>, <paramref name="UnusedBytes"/> and <paramref name="PublisherBytes"/> make up the file.
/// </summary>
public sealed record JazminVerification(string CheckedBy, int Sections, long Bytes, long UnusedBytes, long PublisherBytes);

public sealed record JazminPlan(string Strategy, long CandidateRows, int Chunks, int ChunksSkipped)
{
    /// <summary>What the query read, from <see cref="JazminReader.Explain(JazminFilter?, bool, JazminQueryOptions?)"/> with analyze; else null.</summary>
    public JazminQueryCost? Cost { get; init; }
}

/// <summary>
/// What a read would cost, known before it starts (<see cref="JazminReader.Estimate(Query.JazminFilter?, long)"/>): the chunks, rows and stored
/// bytes Find reads at most (a limit can end it sooner; chunks an offset skips whole are left out), and the chunks, rows
/// and bytes Count reads (0 when indexes or chunk statistics answer it).
/// </summary>
public sealed record JazminReadEstimate(int Chunks, long Rows, long Bytes, int CountChunks, long CountRows, long CountBytes);

/// <summary>
/// What a query read: the rows it returned, the bytes of the sections it read (chunks, index pages, statistics and
/// directories), the chunks it read and decoded, the index sections it read, the column streams it decoded (one per
/// column per chunk) and the time it took.
/// </summary>
public sealed record JazminQueryCost(long Rows, long BytesRead, int ChunksRead, int IndexPagesRead, long ColumnsDecoded, TimeSpan Elapsed);

/// <summary>
/// Random-access reader. Opening reads the trailer and header (and, for access-controlled files, the key slots,
/// signature and the key's own chunk directories); chunks, statistics and indexes are read on demand, one decoded
/// chunk cached at a time. Not thread-safe.
/// With an access key only the granted partitions and column groups are visible: hidden rows are not returned, and
/// hidden columns are not part of <see cref="Columns"/> - their names are not readable with that key.
/// </summary>
public sealed class JazminReader : IDisposable, IIndexProvider
{
    /// <summary>Secrets from this reader's key slot (access-controlled files).</summary>
    private sealed class AccessState
    {
        public required bool IsOwner { get; init; }

        /// <summary>Owner only: every secret is derived from the owner secret.</summary>
        public required FileSecrets? Secrets { get; init; }

        public required Dictionary<string, byte[]> Partitions { get; init; }
        public required Dictionary<string, string> PartitionNames { get; init; }
        public required Dictionary<string, byte[]> ColumnSecrets { get; init; }
        public required byte[] HeaderSecret { get; init; }
        public required byte[] KeySecret { get; init; }
        public required (long Offset, int Length, byte[] Section) KeySlots { get; init; }
        public SectionRef? Signature { get; init; }
        public byte[]? SignedBy { get; init; } // the owner public key checked when the file was opened, for Verify()
        public DateTimeOffset? Expires { get; init; }
        public bool Online { get; init; }
        public byte[]? Submission { get; init; } // this access key's submission key (spec 7.8), when the file has one
        public JsonNode? EditLimit { get; init; } // what this key may send back (spec 7.9.1), as written
        public JsonObject? Directory { get; set; }
        public string? DirectoryText { get; set; }

        /// <summary>File-group id -> secret, for the embedded-file groups this key sees (spec 6.8).</summary>
        public Dictionary<string, byte[]> FileSecrets { get; init; } = new(StringComparer.Ordinal);

        /// <summary>Lock id -> lock key, for the locks of stored files this reader opened (spec 6.8.1), with every table.</summary>
        public Dictionary<string, byte[]> Unlocked { get; } = new(StringComparer.Ordinal);

        /// <summary>Owner only: the owner directory's locks, read once.</summary>
        public Dictionary<string, LockState>? OwnerLocks { get; set; }

        /// <summary>The key slot's masked columns' locks (spec 7.6.8), by id: no content keys of their own.</summary>
        public Dictionary<string, DirectoryLock> MaskLocks { get; init; } = new(StringComparer.Ordinal);

        /// <summary>The key slot's masked column groups: each one's lock, its secret sealed under it, and its column.</summary>
        public Dictionary<string, (string Lock, byte[] Sealed, JsonObject Column)> MaskGroups { get; init; } = new(StringComparer.Ordinal);

        /// <summary>The readers of the file's tables, built again when a masked column is unlocked.</summary>
        public List<JazminReader> Readers { get; } = [];
    }

    /// <summary>A column group: its columns (by position) and whether this key can open it.</summary>
    private sealed record GroupInfo(string Name, int[] Cols, bool Visible);

    /// <summary>A partition: its directory segments, how many are loaded, and its loaded chunks.</summary>
    private sealed class PartitionInfo(string id)
    {
        public string Id { get; } = id;
        public List<SectionRef> Segments { get; } = new();
        public int Loaded { get; set; }
        public bool Visible { get; set; }
        public List<int> Ordinals { get; } = new();
    }

    /// <summary>One loaded directory segment: its chunks and its statistics blocks (loaded per column on demand).</summary>
    private sealed class SegmentInfo
    {
        public required string Partition { get; init; }
        public required string Suffix { get; init; }
        public required List<StatsBlock> Statistics { get; init; }
        public List<int> Ordinals { get; } = new();
        public HashSet<int> StatsLoaded { get; } = new();
    }

    /// <summary>One column's (or nested leaf's) statistics by chunk ordinal, once a query needs them (spec 6.4).</summary>
    private sealed class ColumnStatsByChunk(int chunks, bool leaf = false)
    {
        public long[]? Counts { get; } = leaf ? new long[chunks] : null; // a leaf's entries in each chunk
        public long[] Nulls { get; } = new long[chunks];
        public object?[] Min { get; } = new object?[chunks];
        public object?[] Max { get; } = new object?[chunks];
        public bool[] Has { get; } = new bool[chunks];
        public ColumnStats View { get; } = new(); // reused: read before asking for another chunk of this column
    }

    /// <summary>What <see cref="JazminFile.Append"/> needs to continue this file.</summary>
    internal sealed record AppendStateInfo(
        HeaderDef Header, TableDef Table, byte[] FileId, byte[] Salt, ushort Flags, KeySchedule? Keys, FileSecrets? OwnerSecrets,
        JsonObject? Directory, string? DirectoryText, SectionRef? DirectoryRef, (long Offset, int Length, byte[] Section)? KeySlots,
        List<IndexRef> Indexes, Dictionary<string, int> SegmentCounts, long[] Deleted, long ValidEnd, object?[]? LastRow, FileState? Files = null,
        int TableIndex = 0, List<OwnerTable>? OwnerCatalog = null, ChunkMapState? ChunkMap = null, List<ShapeTable?>? ShapeTables = null);

    /// <summary>Owner, appending: the table's chunk map so far - the whole one's section, the chunks appended since, and how many chunks they cover.</summary>
    internal sealed record ChunkMapState(SectionRef Base, ChunkMap? Appended, int Chunks);

    /// <summary>The open stream, shared by the readers of a file's tables (<see cref="OpenTable"/>): reads take turns, the last reader closes it.</summary>
    private sealed class SharedStream
    {
        public int Readers = 1;
    }

    private readonly Stream _stream;

    /// <summary>The open file of a reader that was opened from a path, or null: a new version of the file is made from it.</summary>
    internal FileStream? OpenFileStream => _stream as FileStream;
    private readonly bool _leaveOpen;
    private bool _released; // disposed: this reader has let go of the shared stream (set under _io)
    private long _fileBytes; // the file's size when it was opened: Storage measures that version
    private readonly bool _refuseBrotli; // JazminReadOptions.RefuseBrotli
    private readonly StringPool _strings = new();
    private readonly int _readAhead;
    private readonly int _columnsInFlight; // decoded columns a scan keeps in flight at most (memory budget)
    private readonly JazminPriority _priority;

    /// <summary>The priority this reader was opened with (exports that batch use it).</summary>
    internal JazminPriority Priority => _priority;
    private readonly SharedStream _io;
    private readonly HeaderDef _header;
    private readonly TableDef _table;
    private readonly int _tableIndex; // the table read: its number in the file
    private readonly JsonObject _metadata;
    private readonly byte[] _fileId;
    private readonly byte[] _salt;
    private readonly KeySchedule? _keys;
    private readonly AccessState? _access;
    // The columns, built again when a masked column is unlocked (spec 7.6.8): see Reopen.
    private JazminColumn[] _allColumns; // by position; hidden columns are unnamed placeholders
    private JazminType[] _types;
    private GroupInfo[] _groups;
    private int[] _groupOf; // position -> column group index (-1: hidden)
    private int[] _visibleCols;
    private RowShape _visibleShape; // rows with every visible column: one name lookup for all queries
    private IReadOnlyList<JazminColumn> _visibleColumns;
    private readonly Dictionary<string, PartitionInfo> _partitions = new(StringComparer.Ordinal); // looked up so far
    private readonly Dictionary<string, List<SectionRef>> _deltaSegments = new(StringComparer.Ordinal); // added by appends
    private byte[]? _partitionTable; // the partition table's bytes until every partition is listed
    private bool _allListed;
    private int _tableLookups; // partition-table scans so far: repeated lookups decode it once instead
    private readonly List<SegmentInfo> _segments = new();
    // Chunks by ordinal, in arrays (no object per chunk): filled as their partitions' directories load.
    private readonly long[] _rowStart;
    private readonly int[] _rowCount;
    private readonly bool[] _loaded;
    private readonly string?[] _chunkPartition;
    private readonly long[] _partOffset; // ordinal * groups + group
    private readonly int[] _partLength;
    private byte[]? _partDigests; // access-controlled files: 32 bytes per part
    private readonly ColumnStatsByChunk?[] _colStats;
    private readonly Dictionary<string, ColumnStatsByChunk>?[] _leafStats; // nested columns' leaves, by path ("1,0")
    private readonly Func<int, string, ColumnStats?> _leafLookup;
    private readonly HashSet<int> _statCols = new(); // loaded for every loaded segment
    private int _statOrdinal;
    private readonly Func<int, ColumnStats?> _statLookup;
    private readonly Dictionary<string, object?> _indexes = new(StringComparer.Ordinal);
    private int[] _visibleChunks = [];
    private bool _allLoaded;
    private List<OwnerTable>? _ownerCatalog;
    private MapInfo? _map;
    private bool _mapLooked;
    private List<IndexRef>? _indexRefs;
    private bool? _sortStatsComplete;
    private ushort _flags;
    private long[] _deleted = Array.Empty<long>(); // sorted row ids removed by appends
    private long? _deletedVisible;
    private long _validEnd;
    private SectionRef _headerRef = new(0, 0, null); // where the header section is, from the trailer
    private SectionRef? _newestHeaderRef; // the newest version's header, when AsOf opened an earlier one (spec 7.7)
    private int _cachedOrdinal = -1;
    private object?[][]? _cachedRows;
    private bool[]? _cachedWanted; // the columns the cached chunk decoded (null: all)
    private CostCounter? _cost; // while Explain(analyze: true) runs a query: what it reads
    // Opened from a path: the path and the options it was opened with (Refresh opens the new version with them; kept
    // until Dispose), the key derived from a password, the file's size and last 44 bytes when last found to hold this
    // version (when opened, then each Changed that says no) and the header section's envelope (Changed).
    private readonly string? _path;
    private readonly int _bufferSize; // of the FileStream: Refresh opens the new version the same way
    private JazminReadOptions? _openOptions;
    private DerivedKey? _derived;
    private long _checkedSize;
    private byte[] _checkedTail = [];
    private byte[] _headerEnvelope = [];

    /// <summary>A key derived from a password, for the file's salt and iterations: Refresh reuses it for the next version.</summary>
    internal sealed record DerivedKey(byte[] Salt, uint Iterations, byte[] Master);

    /// <summary>Counts what a query reads (see <see cref="JazminQueryCost"/>). Updated on the thread that iterates.</summary>
    private sealed class CostCounter
    {
        public long BytesRead;
        public int ChunksRead;
        public int IndexPagesRead;
        public long ColumnsDecoded;
    }

    /// <summary>Opens the file, or (<paramref name="from"/>, set by <see cref="OpenTable"/>) shares that reader's open file, keys and checks.</summary>
    private JazminReader(Stream stream, JazminReadOptions? options, bool leaveOpen, JazminReader? from = null, string? path = null, int bufferSize = 0)
    {
        _bufferSize = from?._bufferSize ?? bufferSize;
        if (!stream.CanSeek || !stream.CanRead) throw new JazminValidationException("The stream must be readable and seekable");
        _stream = stream;
        _leaveOpen = leaveOpen;
        options ??= new JazminReadOptions();
        _path = from is null ? path : from._path;
        if (from is not null)
        {
            if (from._openOptions is { } opened) _openOptions = opened.Copy(options.Table);
            (_derived, _checkedSize, _checkedTail, _headerEnvelope) = (from._derived, from._checkedSize, from._checkedTail, from._headerEnvelope);
        }
        else if (path is not null)
        {
            _openOptions = options.Copy(options.Table);
        }
        _refuseBrotli = from?._refuseBrotli ?? options.RefuseBrotli;
        _readAhead = Math.Max(1, options.MaxDegreeOfParallelism);
        _priority = options.Priority;
        _columnsInFlight = _priority == JazminPriority.Speed ? 1024 : 128;
        if (from is null)
        {
            _io = new SharedStream();
        }
        else
        {
            _io = from._io;
            lock (_io) _io.Readers++;
        }
        try
        {
            if (from is null)
            {
                (_header, _fileId, _salt, _keys, _access) = Open(options);
                foreach (var feature in _header.ReaderFeatures)
                {
                    if (!FormatConstants.SupportedReaderFeatures.Contains(feature))
                        throw new JazminFormatException($"This file needs the '{feature}' feature, which this JAZMIN reader does not support");
                }
                _metadata = _header.Metadata.Length == 0 ? new JsonObject() : Values.ParseJson(_header.Metadata, "Metadata", uniqueNames: true) as JsonObject ?? throw new JazminFormatException("Metadata is not a JSON object");
                if (_keys is not null) _keys.Keyring = _header.Keyring ?? new Dictionary<string, byte[]>();
            }
            else
            {
                (_header, _fileId, _salt, _keys, _access, _metadata) = (from._header, from._fileId, from._salt, from._keys, from._access, from._metadata);
                (_flags, _validEnd, _fileBytes, Recovered, KdfIterations, _headerRef) = (from._flags, from._validEnd, from._fileBytes, from.Recovered, from.KdfIterations, from._headerRef);
            }
            // One table at a time (spec 6.2): the caller chooses it by name; the first by default.
            _tableIndex = options.Table is null ? 0 : _header.Tables.FindIndex(t => t.Name == options.Table);
            if (_tableIndex < 0)
                throw new JazminValidationException($"This file has no table '{options.Table}' (tables: {string.Join(", ", _header.Tables.Select(t => $"'{t.Name}'"))})");
            _table = _header.Tables.Count > 0 ? _header.Tables[_tableIndex] : throw new JazminFormatException("Catalog: the file lists no tables");
            (_allColumns, _groups, _groupOf) = OpenColumns();
            _access?.Readers.Add(this);
            var n = _table.ChunkCount;
            // Each chunk is stored as sections of at least an envelope: a damaged count cannot size these arrays.
            if (n < 0 || (long)n * FormatConstants.EnvelopeSize > _stream.Length) throw new JazminFormatException("Catalog: the chunk count is larger than the file can hold");
            _rowStart = new long[n];
            _rowCount = new int[n];
            _loaded = new bool[n];
            _chunkPartition = new string?[n];
            _partOffset = new long[n * _groups.Length];
            _partLength = new int[n * _groups.Length];
            _colStats = new ColumnStatsByChunk?[_allColumns.Length];
            _statLookup = col => StatAt(col, _statOrdinal);
            _leafStats = new Dictionary<string, ColumnStatsByChunk>?[_allColumns.Length];
            _leafLookup = (col, path) => LeafStatAt(col, path, _statOrdinal);
            (_types, _visibleCols, _visibleColumns, _visibleShape) = ColumnViews();
            OpenPartitions();
            if (_table.Deletes is { } deletes)
            {
                var sectionId = $"{_tableIndex}/deletes/{_table.DeletedCount}";
                _deleted = RowSet.DecodeSection(ReadSection(deletes, sectionId, CatalogKey(sectionId, _access?.HeaderSecret)), "Deleted rows");
            }
            if (from is null && _access is { Expires: { } expires })
            {
                var store = options.CheckClockRollback
                    ? options.AccessState ?? new JazminDirectoryAccessStateStore(JazminDirectoryAccessStateStore.DefaultDirectory)
                    : null;
#pragma warning disable CS0618 // the clock option is obsolete for callers, still honoured until 2.0
                var now = options.Now ?? DateTimeOffset.UtcNow;
#pragma warning restore CS0618
                // The clock-rollback guard (spec 7.7) judges against the newest version's write time. When AsOf opened
                // an earlier version, decode the newest header (the file-wide header key reads every version) so an
                // expiring key cannot read an old version by winding the clock back past its own expiry.
                var writtenHeader = _newestHeaderRef is { } newestRef && newestRef.Offset != _headerRef.Offset ? VersionHeader(newestRef) : _header;
                ExpiryCheck.Enforce(expires, DateTimeOffset.FromUnixTimeMilliseconds(writtenHeader.Modified != 0 ? writtenHeader.Modified : writtenHeader.Created),
                    now, _fileId, Convert.ToHexString(OwnerSigning.SlotId(_access.KeySecret)).ToLowerInvariant(),
                    _access.KeySecret, store);
            }
        }
        catch
        {
            Release();
            throw;
        }
    }

    /// <summary>Names of the file's tables, in order (spec 6.2).</summary>
    public IReadOnlyList<string> Tables => _header.Tables.Select(t => t.Name).ToList();

    /// <summary>Name of the table this reader reads.</summary>
    public string TableName => _table.Name;

    /// <summary>
    /// Another table of this file, read without opening the file again: the new reader shares this one's open file, keys
    /// and checks (signature, key slot, expiry), so it opens in a fraction of the time. Dispose it too; the file is closed
    /// with the last of them.
    /// </summary>
    public JazminReader OpenTable(string name)
    {
        lock (_io)
            if (_released) throw new ObjectDisposedException(nameof(JazminReader));
        return new JazminReader(_stream, new JazminReadOptions { Table = name, Priority = _priority, MaxDegreeOfParallelism = _readAhead }, _leaveOpen, this);
    }

    /// <summary>
    /// Key rotation (TASKS S-2), for a file encrypted with a key or password: its preamble values, its header and where
    /// it is, and every other section it references.
    /// </summary>
    internal KeyRotationPlan KeyRotation()
    {
        if ((_flags & FormatConstants.FlagEncrypted) == 0) throw new JazminValidationException("The file is not encrypted: it has no key to rotate");
        if (_keys is null || _access is not null) throw new JazminValidationException("Only a file encrypted with a key or password has its key rotated this way");
        var keys = _keys;
        var sections = new List<RotatedSection>();
        void Add(SectionRef at, string sectionId, string group) => sections.Add(new(at.Offset, at.Length, sectionId, keys.SectionKey(group, sectionId), group, null));
        for (var i = 0; i < _header.Deltas.Count; i++) Add(_header.Deltas[i], $"delta/{i}", FormatConstants.KeyringData);
        if (_header.Files is { } files)
        {
            var suffix = files.Segment > 0 ? $"/{files.Segment}" : "";
            foreach (var (_, section) in files.Directories) Add(section, $"files/dir{suffix}", FormatConstants.KeyringFiles);
            foreach (var content in FileIndex().Contents.Values)
            {
                var contentKey = content.Key ?? throw new JazminFormatException($"Embedded content {content.Id} has no key in an encrypted file");
                for (var b = 0; b < content.Blocks.Count; b++)
                {
                    var sectionId = $"file/{content.Id}/{b}";
                    var (offset, length, _) = content.Blocks[b];
                    sections.Add(new(offset, length, sectionId, Crypto.Hkdf(contentKey, _salt, $"JAZMIN/1/{sectionId}"), null, contentKey));
                }
            }
        }
        for (var t = 0; t < _header.Tables.Count; t++)
        {
            var reader = t == _tableIndex ? this : OpenTable(_header.Tables[t].Name);
            try
            {
                reader.TableSections(Add);
            }
            finally
            {
                if (reader != this) reader.Dispose();
            }
        }
        return new KeyRotationPlan(_flags, _fileId, _header, _headerRef, Recovered, sections);
    }

    /// <summary>
    /// The sections of this reader's table, for <see cref="KeyRotation"/>. Without <paramref name="chunks"/>, the chunk
    /// parts are left out (<see cref="Storage"/> sums them from the chunk directories).
    /// </summary>
    private void TableSections(Action<SectionRef, string, string> add, bool chunks = true)
    {
        const string data = FormatConstants.KeyringData, index = FormatConstants.KeyringIndex;
        var t = _tableIndex;
        foreach (var g in _table.ColumnGroups)
        {
            if (g.Definitions is null) continue;
            if (_access is null) throw new JazminFormatException("Catalog: only access-controlled files keep column definitions in their own section");
            add(g.Definitions, $"{t}/columns/{g.Name}", data);
        }
        if (_table.PartitionTable is { } partitionTable) add(partitionTable, $"{t}/partitions", data);
        if (_table.Deletes is { } deletes) add(deletes, $"{t}/deletes/{_table.DeletedCount}", data);
        EnsureAllChunks();
        foreach (var (id, p) in _partitions)
            for (var s = 0; s < p.Segments.Count; s++) add(p.Segments[s], $"{t}/dir/{id}{(s > 0 ? $"/{s}" : "")}", data);
        foreach (var segment in _segments)
            for (var b = 0; b < segment.Statistics.Count; b++) add(segment.Statistics[b].Section, $"{t}/stats/{segment.Partition}/{b}{segment.Suffix}", data);
        for (var o = 0; o < _loaded.Length; o++)
        {
            if (!_loaded[o]) throw new JazminFormatException($"Chunk {o} is in no chunk directory");
            if (chunks)
                for (var g = 0; g < _groups.Length; g++) add(Part(o, g), $"{t}/chunk/{o}/{_groups[g].Name}", data);
        }
        foreach (var ix in IndexList())
        {
            var baseId = $"{t}/index/{ix.Column}/{ix.Kind}{(ix.Segment > 0 ? $"/{ix.Segment}" : "")}";
            add(ix.Section, baseId, index);
            if (ix.Kind != "sorted") continue;
            var directory = Catalog.DecodeIndexDirectory(ReadSection(ix.Section, baseId, CatalogKey(baseId, _access?.Secrets?.Owner, index)));
            for (var n = 0; n < directory.Pages.Count; n++) add(directory.Pages[n].At, $"{baseId}/page/{n}", index);
            if (directory.Nulls is { } nulls) add(nulls, $"{baseId}/nulls", index);
        }
    }

    /// <summary>
    /// How the file's bytes are used, for deciding whether to compact it: the bytes the current version uses, those it
    /// no longer does (headers and sections that appends replaced, embedded files replaced or removed, an interrupted
    /// append), and per table the rows deleted but still stored (with an estimate of their bytes), its chunks and its
    /// index segments (one per index after a full write, and one more per append). <see cref="JazminFile.Compact(string, JazminKey?, string?, DateTimeOffset?)"/>
    /// removes the unused bytes and the deleted rows, and merges the segments; regrouping also merges the small chunks
    /// appends add. Reads directories, not rows. Needs the whole file: an owner key, or the key or password of a file
    /// that isn't shared.
    /// </summary>
    public JazminStorage Storage()
    {
        if (_access is { IsOwner: false }) throw new JazminValidationException("A shared file's storage is measured with its owner key");
        var used = new Dictionary<long, int>(); // offset -> length: each section once, however often it is referenced
        void Add(SectionRef? at)
        {
            if (at is null || at.Length == 0) return;
            used[at.Offset] = Math.Max(used.GetValueOrDefault(at.Offset), at.Length);
        }
        Add(_headerRef);
        if (_access is not null)
        {
            Add(new SectionRef(_access.KeySlots.Offset, _access.KeySlots.Length));
            var list = SectionCodec.DecodeSegment(PlainSection(_access.KeySlots.Section, "keyslots"), null, _fileId, "keyslots");
            foreach (var page in AccessCrypto.KeySlotPages(list)) Add(page);
            Add(_access.Signature);
            Add(_header.Access?.OwnerDirectory);
            Add(_header.Access?.OwnerCatalog);
        }
        foreach (var delta in _header.Deltas) Add(delta);
        if (_header.Files is { } files)
        {
            foreach (var (_, section) in files.Directories) Add(section);
            foreach (var content in FileIndex().Contents.Values)
                foreach (var (offset, length, _) in content.Blocks) Add(new SectionRef(offset, length));
        }
        var tables = new List<JazminTableStorage>();
        long chunkBytes = 0; // chunk parts: many (one per chunk and column group), each used once, so summed, not listed
        for (var t = 0; t < _header.Tables.Count; t++)
        {
            var reader = t == _tableIndex ? this : OpenTable(_header.Tables[t].Name);
            try
            {
                tables.Add(reader.TableStorage(Add, out var bytes));
                chunkBytes += bytes;
            }
            finally
            {
                if (reader != this) reader.Dispose();
            }
        }
        long usedBytes = FormatConstants.PreambleSize + FormatConstants.TrailerSize + chunkBytes;
        foreach (var length in used.Values) usedBytes += length;
        var fileBytes = _fileBytes;
        return new JazminStorage(fileBytes, usedBytes, fileBytes - usedBytes, tables.Sum(t => t.DeletedRows), tables.Sum(t => t.DeletedBytes), _header.AppendCount, tables);
    }

    /// <summary>This table's sections (to <paramref name="add"/>), and its rows, deleted rows, chunks and index segments.</summary>
    private JazminTableStorage TableStorage(Action<SectionRef?> add, out long chunkBytes)
    {
        TableSections((at, _, _) => add(at), chunks: false);
        chunkBytes = 0;
        foreach (var length in _partLength) chunkBytes += length;
        if (_access is not null)
        {
            var entry = OwnerCatalog().FirstOrDefault(e => e.Table == _tableIndex);
            add(entry?.ChunkMap);
            add(entry?.ChunkMapAppended);
        }
        // Deleted rows' bytes, estimated: each chunk's bytes in proportion to the rows of it deleted.
        long deletedBytes = 0;
        var d = 0;
        for (var o = 0; o < _loaded.Length && d < _deleted.Length; o++)
        {
            var start = _rowStart[o];
            var end = start + _rowCount[o];
            var n = 0;
            for (; d < _deleted.Length && _deleted[d] < end; d++)
                if (_deleted[d] >= start) n++;
            if (n == 0) continue;
            long bytes = 0;
            for (int k = o * _groups.Length, last = k + _groups.Length; k < last; k++) bytes += _partLength[k];
            deletedBytes += (long)Math.Round((double)bytes * n / _rowCount[o]);
        }
        var indexes = IndexList().GroupBy(ix => (ix.Column, ix.Kind)).Select(g => new JazminIndexSegments(g.Key.Column, g.Key.Kind, g.Count())).ToList();
        var stored = _table.RowCount;
        var chunks = _table.ChunkCount;
        return new JazminTableStorage(_table.Name, stored - _deleted.Length, _deleted.Length, deletedBytes, chunks,
            chunks > 0 ? (long)Math.Round((double)stored / chunks) : 0, indexes);
    }

    /// <summary>
    /// Checks every section of the file's current version, not only those queries read (issue #275): in a shared file
    /// each section's SHA-256 against the owner's signature, in a file with a key or password each section's CRC-32 and
    /// authentication tag (a change to any section is caught), in a plain file each CRC-32 and its decoding (accidental damage only).
    /// One section at a time. Also the preamble and trailer values no checksum covers, the package settings (that they can
    /// be read), and a publisher signature block (whole, not who signed it). Throws a <see cref="JazminFormatException"/> naming the first section that fails.
    /// Bytes the current version doesn't use (replaced by appends) are counted, not checked: compacting removes them.
    /// Needs the whole file: an owner key, or the key or password of a file that isn't shared.
    /// <paramref name="quick"/> (a plain file only; other files are checked the same either way): each section's CRC-32 and
    /// envelope, without decompressing it, several times faster. The decompressed length a compressed section's envelope
    /// gives isn't in its CRC-32, so a change to it is left to the query that reads the section.
    /// </summary>
    public JazminVerification Verify(bool quick = false)
    {
        try
        {
            return VerifyWhole(quick);
        }
        catch (JazminKeyException e)
        {
            // The file opened with this key, so a section it can't decrypt was changed: say so, as for any other section.
            throw new JazminFormatException($"A section could not be decrypted with the key the file opened with - the file was modified ({e.Message})", e);
        }
    }

    private JazminVerification VerifyWhole(bool quick)
    {
        if (_released) throw new JazminValidationException("This reader is closed");
        if (_access is { IsOwner: false }) throw new JazminValidationException("A shared file is checked whole with its owner key");
        if (Recovered)
        {
            throw new JazminFormatException("The file ends in an append that did not finish, or whose end was changed: this reader opened "
                + "the version before it. Compacting keeps that version and removes the rest");
        }
        var encrypted = (_flags & FormatConstants.FlagEncrypted) != 0;
        var preamble = Read(0, FormatConstants.PreambleSize);
        // Fields no checksum or tag covers (appends change the flags in place), checked for the values the format allows
        // (4.1, 4.2, 7.6, 11.2): reserved bytes; no salt in a plain file; PASSWORD only on a file encrypted with a password,
        // with an iteration count readers accept, and iterations only then; APPENDED on a file that was appended to (a file
        // that wasn't may have it: an append cut short leaves it); the trailer's key-slot and signature fields only in a
        // shared file.
        var iterations = BinaryPrimitives.ReadUInt32LittleEndian(preamble.AsSpan(56));
        var trailer = Read(_validEnd - FormatConstants.TrailerSize, FormatConstants.TrailerSize);
        var valid = BinaryPrimitives.ReadUInt16LittleEndian(preamble.AsSpan(6)) == 0 && BinaryPrimitives.ReadUInt32LittleEndian(preamble.AsSpan(60)) == 0
            && (encrypted || !preamble.AsSpan(24, FormatConstants.SaltSize).ContainsAnyExcept((byte)0))
            && ((_flags & FormatConstants.FlagPassword) != 0
                ? encrypted && _access is null && iterations >= FormatConstants.MinKdfIterations && iterations <= FormatConstants.MaxKdfIterations
                : iterations == 0)
            && (_header.AppendCount == 0 || (_flags & FormatConstants.FlagAppended) != 0)
            && (_access is not null || !trailer.AsSpan(12, 24).ContainsAnyExcept((byte)0));
        if (!valid) throw new JazminFormatException("The preamble or trailer has values the format does not allow - the file was modified");

        var end = _validEnd - FormatConstants.TrailerSize; // sections lie between the preamble and the trailer
        // offset -> the section there: each section once, however often it is referenced. Embedded-file blocks keep their digest as text.
        var sections = new Dictionary<long, (SectionRef At, string SectionId, byte[]? Key, string? DigestText)>();
        void Add(SectionRef? at, string sectionId, byte[]? key = null, string? digestText = null)
        {
            if (at is null || at.Length == 0 || sections.ContainsKey(at.Offset)) return;
            if (!(at.Offset >= FormatConstants.PreambleSize && at.Offset + at.Length <= end)) throw new JazminFormatException($"Section '{sectionId}' lies outside the file");
            sections.Add(at.Offset, (at, sectionId, key, digestText));
        }
        byte[]? KeyOf(string group, string sectionId) => _keys?.SectionKey(group, sectionId);
        long bytes = 0;
        if (_access is not null)
        {
            // The signature covers the header and the key-slot list; the list holds every page's digest (spec 7.6.4).
            var (slotsOffset, slotsLength, _) = _access.KeySlots;
            var signatureAt = _access.Signature!;
            var slotsSection = Read(slotsOffset, slotsLength);
            var signatureSection = Read(signatureAt.Offset, signatureAt.Length);
            // Its envelope's reserved bytes are in neither its CRC nor the signed message.
            if (signatureSection.Length >= 4 && (signatureSection[2] != 0 || signatureSection[3] != 0)) throw new JazminFormatException("Section 'signature' has an invalid envelope");
            var signature = SectionCodec.Decode(PlainSection(signatureSection, "signature"), null, _fileId, "signature");
            AccessCrypto.VerifySignedBy(signature, _fileId, slotsSection, Read(_headerRef.Offset, _headerRef.Length), _access.SignedBy!);
            bytes += slotsLength + signatureAt.Length + _headerRef.Length;
            var pages = AccessCrypto.KeySlotPages(SectionCodec.DecodeSegment(PlainSection(slotsSection, "keyslots"), null, _fileId, "keyslots"));
            for (var n = 0; n < pages.Count; n++) Add(pages[n], $"keyslots/{n}");
            Add(_header.Access?.OwnerDirectory, "owner");
            Add(_header.Access?.OwnerCatalog, "owner/catalog");
        }
        else
        {
            Add(_headerRef, FormatConstants.HeaderSectionId, _keys?.HeaderKey);
        }
        for (var i = 0; i < _header.Deltas.Count; i++) Add(_header.Deltas[i], $"delta/{i}", KeyOf(FormatConstants.KeyringData, $"delta/{i}"));
        if (_header.Files is { } files)
        {
            // The package settings are stored with the header, so the header's own check passes whatever they hold: they
            // are read here, so that settings no reader can use fail the check, as in JavaScript (#339).
            _ = PackageJson;
            var suffix = files.Segment > 0 ? $"/{files.Segment}" : "";
            foreach (var (_, section) in files.Directories) Add(section, $"files/dir{suffix}", KeyOf(FormatConstants.KeyringFiles, $"files/dir{suffix}"));
            foreach (var content in FileIndex().Contents.Values)
            {
                for (var b = 0; b < content.Blocks.Count; b++)
                {
                    var sectionId = $"file/{content.Id}/{b}";
                    var (offset, length, digest) = content.Blocks[b];
                    var key = content.Key is { } contentKey && _access is null ? Crypto.Hkdf(contentKey, _salt, $"JAZMIN/1/{sectionId}") : null;
                    Add(new SectionRef(offset, length), sectionId, key, digest);
                }
            }
        }
        for (var t = 0; t < _header.Tables.Count; t++)
        {
            var reader = t == _tableIndex ? this : OpenTable(_header.Tables[t].Name);
            try
            {
                reader.TableSections((at, sectionId, group) => Add(at, sectionId, KeyOf(group, sectionId)));
                if (_access is not null)
                {
                    var entry = OwnerCatalog().FirstOrDefault(e => e.Table == t);
                    Add(entry?.ChunkMap, $"{t}/chunkmap");
                    Add(entry?.ChunkMapAppended, $"{t}/chunkmap/{entry?.ChunkMapSegment}");
                }
            }
            finally
            {
                if (reader != this) reader.Dispose();
            }
        }

        var scratch = Array.Empty<byte>(); // one section at a time
        var plain = Array.Empty<byte>(); // an encrypted section's payload, decrypted only to check its tag
        Span<byte> hash = stackalloc byte[32];
        foreach (var offset in sections.Keys.Order())
        {
            var (at, sectionId, key, digestText) = sections[offset];
            if (at.Length < FormatConstants.EnvelopeSize) throw new JazminFormatException($"Section '{sectionId}' is truncated");
            if (scratch.Length < at.Length) scratch = GC.AllocateUninitializedArray<byte>(at.Length);
            lock (_io)
            {
                _stream.Position = at.Offset;
                _stream.ReadExactly(scratch, 0, at.Length);
            }
            var section = scratch.AsSpan(0, at.Length);
            if (BinaryPrimitives.ReadUInt32LittleEndian(section[8..]) + (long)FormatConstants.EnvelopeSize != at.Length)
                throw new JazminFormatException($"Section '{sectionId}' length mismatch");
            if (_access is not null)
            {
                if (at.Digest is null && digestText is null) throw new JazminFormatException($"Section '{sectionId}' has no digest");
                SHA256.HashData(section, hash);
                var matches = digestText is not null ? Convert.ToBase64String(hash) == digestText : hash.SequenceEqual(at.Digest!);
                if (!matches) throw new JazminFormatException($"Section '{sectionId}' does not match the owner's signature");
            }
            else if (!encrypted)
            {
                // The CRC-32 covers the payload, not the envelope: check its fixed bytes, and its codec and length by decoding
                // (quick: by the codec and, stored as is, the length; the decompressed length is left to the query that reads it).
                if (section[1] != 0 || section[2] != 0 || section[3] != 0) throw new JazminFormatException($"Section '{sectionId}' has an invalid envelope");
                if (!quick)
                {
                    var (decoded, _) = SectionCodec.DecodePooled(scratch, at.Length, null, _fileId, sectionId);
                    System.Buffers.ArrayPool<byte>.Shared.Return(decoded);
                }
                else if (Crc32.Compute(section[FormatConstants.EnvelopeSize..]) != BinaryPrimitives.ReadUInt32LittleEndian(section[12..]))
                    throw new JazminFormatException($"Section '{sectionId}' failed its CRC-32 check");
                else if (!Enum.IsDefined((JazminCodec)section[0])) throw new JazminFormatException($"Section '{sectionId}' has an unknown codec");
                else if (section[0] == (byte)JazminCodec.None && BinaryPrimitives.ReadUInt32LittleEndian(section[4..]) != BinaryPrimitives.ReadUInt32LittleEndian(section[8..]))
                    throw new JazminFormatException($"Section '{sectionId}' length mismatch");
            }
            else
            {
                var opens = SectionCodec.Authenticate(section, key, _fileId, sectionId, ref plain); // checks the CRC-32 first
                if (opens is null) throw new JazminFormatException($"Section '{sectionId}' is not encrypted but the file is");
                if (opens == false) throw new JazminFormatException($"Section '{sectionId}' failed its authentication check - the file was modified");
            }
            bytes += at.Length;
        }
        var publisherBytes = PublisherBlockBytes();
        var unusedBytes = end - FormatConstants.PreambleSize - bytes - publisherBytes;
        // Only appends leave bytes behind: in a file never appended to, every byte is a section, the trailer or the block.
        if (unusedBytes != 0 && _header.AppendCount == 0)
            throw new JazminFormatException($"{unusedBytes} bytes are not part of the file, which was never appended to - the file was modified");
        return new JazminVerification(_access is not null ? "signature" : encrypted ? "encryption" : "checksum",
            sections.Count + (_access is not null ? 3 : 0), bytes, unusedBytes, publisherBytes);
    }

    /// <summary>
    /// The length of the publisher signature block just before the header (spec 6.9.1), or 0 without one. Verify checks
    /// that it is whole (its footer and CRC); who signed it, and what it covers, is VerifyPublisher's to check.
    /// </summary>
    private long PublisherBlockBytes()
    {
        const int FooterSize = 16;
        var end = _headerRef.Offset;
        if (end < FormatConstants.PreambleSize + FooterSize) return 0;
        var footer = Read(end - FooterSize, FooterSize);
        if (!footer.AsSpan(12).SequenceEqual("JZPS"u8)) return 0;
        var length = BinaryPrimitives.ReadUInt32LittleEndian(footer);
        var start = end - FooterSize - length;
        if (start < FormatConstants.PreambleSize || BinaryPrimitives.ReadUInt16LittleEndian(footer.AsSpan(8)) != 1
            || BinaryPrimitives.ReadUInt16LittleEndian(footer.AsSpan(10)) != 0
            || Crc32.Compute(Read(start, (int)length)) != BinaryPrimitives.ReadUInt32LittleEndian(footer.AsSpan(4)))
            throw new JazminFormatException("The publisher signature block before the header is damaged - the file was modified");
        return FooterSize + length;
    }

    /// <summary>Whether the file's sorted indexes may hold keys as differences (reader feature 'index-deltas'); update keeps them.</summary>
    internal bool CompactIndexes => _header.ReaderFeatures.Contains(FormatConstants.IndexDeltas);

    /// <summary>Lets go of the shared stream, once per reader: the last reader closes it (unless leaveOpen).</summary>
    private void Release()
    {
        lock (_io)
        {
            if (_released) return;
            _released = true;
            if (--_io.Readers == 0 && !_leaveOpen) _stream.Dispose();
        }
    }

    /// <remarks>
    /// The file is opened so that appends (which only add bytes after the version this reader uses)
    /// and updates (which replace the file by renaming) can proceed while it is open. On Windows, a path that is missing
    /// for the instant an update replaces the file is waited for briefly (about 0.1 s).
    /// </remarks>
    public static JazminReader Open(string path, JazminReadOptions? options = null) => OpenFile(path, options, 1 << 16);

    /// <summary>
    /// Open, with a FileStream buffer of <paramref name="bufferSize"/> bytes (0: none). <see cref="JazminReaderCache"/>
    /// opens its readers without one: the 64 KB buffer would be most of what each cached reader holds.
    /// </summary>
    internal static JazminReader OpenFile(string path, JazminReadOptions? options, int bufferSize) =>
        new(OpenRetry.WhenPresent(() => new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete, bufferSize, FileOptions.RandomAccess)), options, false, null, path,
            bufferSize);

    /// <summary>
    /// Whether the file at this reader's path is no longer the version it opened: an append added a version, or an
    /// update, compaction or key rotation replaced the file (a new file id), or a copy of the file with another version
    /// was put in its place. Cheap: the file is opened and its file id, size, last 44 bytes and header section's envelope
    /// compared; only when it grew is the trailer a new reader would use looked for. Bytes left by an interrupted append
    /// are not a change. A file that is gone counts as changed. Only for readers opened from a path.
    /// </summary>
    public bool Changed()
    {
        CheckPath();
        // Waits briefly on Windows while the file is replaced; a file that is gone has changed.
        using var file = OpenRetry.WhenPresentOrNull(() => new FileStream(_path!, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete, 1, FileOptions.None));
        if (file is null) return true;
        var size = file.Length;
        if (size < FormatConstants.PreambleSize + FormatConstants.TrailerSize) return true;
        byte[] ReadAt(long position, int length)
        {
            if (position < 0 || length < 0 || position + length > size) throw new JazminFormatException("Unexpected end of file");
            var buffer = new byte[length];
            file.Position = position;
            file.ReadExactly(buffer);
            return buffer;
        }
        try
        {
            if (!ReadAt(8, 16).AsSpan().SequenceEqual(_fileId)) return true;
            var tail = ReadAt(size - FormatConstants.TrailerSize, FormatConstants.TrailerSize);
            if (size != _checkedSize || !tail.AsSpan().SequenceEqual(_checkedTail))
            {
                // Grown (or rewritten at the end): changed unless a new reader would open the same version (an interrupted or
                // unfinished append). While the bytes checked last time are still there (their last 44 are), they hold no
                // newer trailer: only the bytes added since are searched, not all those after this version on every call.
                var flags = BinaryPrimitives.ReadUInt16LittleEndian(ReadAt(FormatConstants.FlagsOffset, 2));
                var grown = size > _checkedSize && ReadAt(_checkedSize - FormatConstants.TrailerSize, FormatConstants.TrailerSize).AsSpan().SequenceEqual(_checkedTail);
                var header = FindTrailer(ReadAt, size, flags, grown ? _checkedSize : 0).Trailer?.Header ?? _headerRef;
                if (header.Offset != _headerRef.Offset || header.Length != _headerRef.Length) return true;
            }
            // The same file id, size and trailer can still be another version: a copy of the file, appended to alike, put
            // in its place. Its header section differs, and so does the envelope's CRC-32 of it (encrypted: with a random nonce).
            if (!ReadAt(_headerRef.Offset, FormatConstants.EnvelopeSize).AsSpan().SequenceEqual(_headerEnvelope)) return true;
            (_checkedSize, _checkedTail) = (size, tail);
            return false;
        }
        catch (Exception e) when (e is JazminFormatException or EndOfStreamException)
        {
            return true; // damaged, or cut short while read: opening it again reports what is wrong
        }
    }

    /// <summary>
    /// This reader when the file is unchanged (see <see cref="Changed"/>); otherwise a new reader of the new version,
    /// opened from the same path with the same options. This reader stays open and keeps reading its version until you
    /// dispose it. If the new version can't be opened (key revoked or expired, file damaged), this throws as Open would
    /// and this reader is untouched. A password file whose salt and iterations are unchanged (an append) reuses the key
    /// derived from the password.
    /// </summary>
    public JazminReader Refresh()
    {
        CheckPath();
        if (!Changed()) return this;
        var options = _openOptions!.Copy(_openOptions.Table);
        options.Derived = _derived;
        return OpenFile(_path!, options, _bufferSize);
    }

    private void CheckPath()
    {
        ObjectDisposedException.ThrowIf(_released, this);
        if (_path is null) throw new JazminValidationException("Changed and Refresh need a reader opened from a file path, not from bytes or a stream");
    }

    /// <summary>Decodes the header whose section is <paramref name="href"/>, with the file's header key (the key, salt and
    /// file id are the same across versions, spec 11.2).</summary>
    private HeaderDef VersionHeader(SectionRef href)
    {
        var section = Read(href.Offset, href.Length);
        RefuseBrotli(section, FormatConstants.HeaderSectionId);
        var key = _access is not null ? AccessCrypto.HeaderKey(_access.HeaderSecret, _salt) : _keys?.HeaderKey;
        return Catalog.DecodeHeader(SectionCodec.Decode(section, key, _fileId, FormatConstants.HeaderSectionId, plainFile: _access is null && _keys is null));
    }

    /// <summary>
    /// The versions this file holds (spec 11.3), newest first. Version 0 is the full write; version k is the file after
    /// k appends. Open an earlier version with <see cref="JazminReadOptions.AsOf"/>. The walk follows each header's
    /// <c>previous</c>, falling back to the backward trailer scan for a version written without it, so every file -
    /// including those from formats 1.0 to 1.7.x - enumerates. For an access-controlled file this needs the owner key,
    /// because each version's header is the owner's (spec 7.6).
    /// </summary>
    public IReadOnlyList<JazminVersion> Versions()
    {
        if (_access is { IsOwner: false })
            throw new JazminKeyException("Listing versions needs the owner key for an access-controlled file");
        var size = _fileBytes;
        var output = new List<JazminVersion>();
        var href = _headerRef;
        var header = VersionHeader(href);
        while (true)
        {
            var version = header.AppendCount;
            var rows = header.Tables.Select(t => new JazminVersionTable(t.Name, Math.Max(0, t.RowCount - t.DeletedCount))).ToList();
            output.Add(new JazminVersion(version, DateTimeOffset.FromUnixTimeMilliseconds(version == 0 ? header.Created : header.Modified),
                header.Note.Length == 0 ? null : header.Note, rows));
            if (version == 0) break; // version 0 is the full write: the chain ends here
            // Find version k-1. Follow `previous` only when it points to an earlier valid trailer whose header really
            // is version k-1: a writer that preserves unknown header fields copies `previous` (and `note`) across an
            // append (spec 11.3), so a stale pointer would skip a version and mis-attribute its note. When `previous`
            // is absent or does not check out, fall back to the backward scan, which always reaches the adjacent
            // version (and is how files written before versions, formats 1.0 to 1.7.x, enumerate). The candidate
            // header decoded for the check is reused as the next step's, so each version's header is decoded once.
            var want = version - 1;
            SectionRef? nextHref = null;
            HeaderDef? nextHeader = null;
            if (header.Previous != 0 && TrailerAt(Read, (long)header.Previous, size) is { } candidate && candidate.Header.Offset < href.Offset)
            {
                try
                {
                    var candidateHeader = VersionHeader(candidate.Header);
                    if (candidateHeader.AppendCount == want) { nextHref = candidate.Header; nextHeader = candidateHeader; }
                }
                catch (JazminException) { nextHref = null; }
            }
            if (nextHref is null)
            {
                nextHref = ScanTrailerBelow(Read, size, href.Offset)?.Trailer.Header
                    ?? throw new JazminFormatException("Version chain: the version before an appended version could not be found");
                nextHeader = VersionHeader(nextHref);
            }
            href = nextHref;
            header = nextHeader!;
        }
        return output;
    }

    /// <summary>Internal (tests): the key derived from the password, or null.</summary>
    internal byte[]? DerivedKeyBytes => _derived?.Master;

    /// <summary>Internal (<see cref="JazminReaderCache"/>): when this reader's access key expires, or null.</summary>
    internal DateTimeOffset? AccessExpires => _access?.Expires;

    /// <summary>
    /// Internal (<see cref="JazminReaderCache"/>): whether <see cref="Unlock"/> opened a lock of this reader (or of a
    /// reader sharing its file): such a reader is not given to another request.
    /// </summary>
    internal bool LocksOpened => _access is { Unlocked.Count: > 0 };

    /// <summary>Internal (<see cref="JazminReaderCache"/>): no query is running; the last decoded chunk is let go.</summary>
    internal void Idle()
    {
        _cachedOrdinal = -1;
        _cachedRows = null;
        _cachedWanted = null;
    }

    public static JazminReader Open(byte[] data, JazminReadOptions? options = null) =>
        new(new MemoryStream(data, writable: false), options, false);

    public static JazminReader Open(Stream stream, JazminReadOptions? options = null, bool leaveOpen = false) =>
        new(stream, options, leaveOpen);

    /// <summary>Open for async code: the file is opened and its header read on a thread-pool thread.</summary>
    public static Task<JazminReader> OpenAsync(string path, JazminReadOptions? options = null, CancellationToken cancellationToken = default) =>
        Task.Run(() => Open(path, options), cancellationToken);

    /// <summary>Open for async code: the header is read on a thread-pool thread.</summary>
    public static Task<JazminReader> OpenAsync(Stream stream, JazminReadOptions? options = null, bool leaveOpen = false, CancellationToken cancellationToken = default) =>
        Task.Run(() => Open(stream, options, leaveOpen), cancellationToken);

    /// <summary>Columns visible to this reader (all columns unless an access key limits them).</summary>
    public IReadOnlyList<JazminColumn> Columns => _visibleColumns;

    /// <summary>
    /// A JSON Schema (draft 2020-12) describing one row of this reader's table: a property per visible column, nested
    /// lists and objects walked (spec 5.4), non-nullable columns in <c>required</c>. For a multi-table file it describes
    /// the table this reader reads; open another with <see cref="OpenTable"/>. The JavaScript library's
    /// reader.jsonSchema() gives the same.
    /// </summary>
    public JsonObject JsonSchema() => Formats.JazminShape.RowSchema(Columns);

    /// <summary>Internal: which of <see cref="JazminReadOptions.CandidateKeys"/> opened the file (-1 when none were given).</summary>
    internal int KeyIndex { get; private set; } = -1;

    // ---- opening (spec 4, 6, 7.6.6) --------------------------------------------------------------

    private byte[] Read(long position, int length)
    {
        if (position < 0 || length < 0 || position + length > _stream.Length) throw new JazminFormatException("Unexpected end of file");
        var buffer = new byte[length];
        lock (_io)
        {
            _stream.Position = position;
            _stream.ReadExactly(buffer);
        }
        return buffer;
    }

    private sealed record Trailer(SectionRef Header, SectionRef KeySlots, SectionRef Signature);

    /// <summary>What <see cref="JazminFile.RotateKey"/> needs: the preamble values, the header and where it is, and every other section.</summary>
    internal sealed record KeyRotationPlan(ushort Flags, byte[] FileId, HeaderDef Header, SectionRef HeaderRef, bool Recovered, List<RotatedSection> Sections);

    /// <summary>
    /// A section to encrypt again: <see cref="Key"/> decrypts it now. Under new keys it is keyed by its keyring
    /// <see cref="Group"/>, or (an embedded-file block) by its <see cref="ContentKey"/> with the new salt.
    /// </summary>
    internal sealed record RotatedSection(long Offset, int Length, string SectionId, byte[] Key, string? Group, byte[]? ContentKey);

    private (HeaderDef, byte[], byte[], KeySchedule?, AccessState?) Open(JazminReadOptions options)
    {
        var size = _fileBytes = _stream.Length;
        if (size < FormatConstants.PreambleSize + FormatConstants.TrailerSize) throw new JazminFormatException("File is too small to be JAZMIN");
        var preamble = Read(0, FormatConstants.PreambleSize);
        if (preamble.AsSpan(0, 4).SequenceEqual(FormatConstants.DraftMagic))
            throw new JazminFormatException("This file uses a pre-release JAZMIN draft format. Write it again from its source data.");
        if (!preamble.AsSpan(0, 4).SequenceEqual(FormatConstants.Magic)) throw new JazminFormatException("Not a JAZMIN file (bad magic)");
        var flags = BinaryPrimitives.ReadUInt16LittleEndian(preamble.AsSpan(FormatConstants.FlagsOffset));
        if ((flags & ~FormatConstants.KnownFlags) != 0) throw new JazminFormatException($"Unsupported file features (flags 0x{flags:x})");
        _flags = flags;
        var fileId = preamble[8..24];
        var salt = preamble[24..56];
        var iterations = BinaryPrimitives.ReadUInt32LittleEndian(preamble.AsSpan(56));
        KdfIterations = iterations == 0 ? null : (int)Math.Min(iterations, int.MaxValue);

        var trailer = LocateTrailer(size, flags);
        // Open as of an earlier version (spec 11.3): walk the version trailers newest-first by scanning (no header decode,
        // so it works for every key), then use version k's trailer as the file's.
        if (options.AsOf is { } k)
        {
            var chain = new List<(Trailer Trailer, long ValidEnd)> { (trailer, _validEnd) };
            while (ScanTrailerBelow(Read, size, chain[^1].Trailer.Header.Offset) is { } step) chain.Add(step);
            var newest = chain.Count - 1;
            if (k > newest || k < 0) throw new JazminValidationException($"No version {k}: the newest version is {newest}");
            // The newest version's header, kept so the expiring-key clock-rollback guard (spec 7.7) judges against the
            // newest write time, not the opened version's.
            _newestHeaderRef = chain[0].Trailer.Header;
            (trailer, _validEnd) = chain[newest - k];
        }
        _headerRef = trailer.Header;
        var headerSection = Read(trailer.Header.Offset, trailer.Header.Length);
        _headerEnvelope = headerSection[..Math.Min(headerSection.Length, FormatConstants.EnvelopeSize)]; // Changed: a copy of its own

        if ((flags & FormatConstants.FlagAccess) != 0)
        {
            var (access, headerKey) = OpenAccess(options, fileId, salt, headerSection, trailer);
            RefuseBrotli(headerSection, FormatConstants.HeaderSectionId);
            return (Catalog.DecodeHeader(SectionCodec.Decode(headerSection, headerKey, fileId, FormatConstants.HeaderSectionId)), fileId, salt, null, access);
        }

        if (options.AccessKey is not null) throw new JazminKeyException("This file is not access-controlled - use its master key");
        if (options.CandidateKeys is { } candidates)
        {
            // Each key tried on the header alone: deriving its header key and checking the tag, not a whole open.
            if ((flags & FormatConstants.FlagEncrypted) == 0 || (flags & FormatConstants.FlagPassword) != 0)
                throw new JazminKeyException("The file isn't encrypted with a key");
            var opens = SectionCodec.KeyCheck(headerSection, fileId, FormatConstants.HeaderSectionId)
                ?? throw new JazminFormatException("The header is not encrypted but the file is");
            for (var i = 0; i < candidates.Count && KeyIndex < 0; i++)
                if (opens(Crypto.Hkdf(candidates[i], salt, "JAZMIN/1/header"))) KeyIndex = i;
            if (KeyIndex < 0) throw new JazminKeyException("Decryption failed - wrong key/password or the data was tampered with");
            options = new JazminReadOptions { Key = new JazminKey(candidates[KeyIndex]) };
        }
        KeySchedule? keys = null;
        if ((flags & FormatConstants.FlagEncrypted) != 0)
        {
            if (options.Key is null && options.Password is null) throw new JazminKeyException("This file is encrypted - supply a key or password");
            if (options.Password is not null && (flags & FormatConstants.FlagPassword) == 0)
                throw new JazminKeyException("This file was encrypted with a key, not a password");
            if (options.Password is not null && iterations is < FormatConstants.MinKdfIterations or > FormatConstants.MaxKdfIterations)
                throw new JazminFormatException($"The file asks for {iterations} password iterations; readers accept {FormatConstants.MinKdfIterations} to {FormatConstants.MaxKdfIterations}");
            // Refresh: a new version with the same salt and iterations (an append) reuses the key derived for the last one.
            var derived = options.Derived is { } d && d.Iterations == iterations && d.Salt.AsSpan().SequenceEqual(salt) ? d.Master : null;
            var master = options.Password is not null ? derived ?? Crypto.DeriveFromPassword(options.Password, salt, (int)iterations) : options.Key!.ToBytes();
            if (options.Password is not null && _path is not null) _derived = new DerivedKey(salt, iterations, master);
            keys = new KeySchedule(master, salt);
        }
        else if (options.Key is not null || options.Password is not null)
        {
            throw new JazminKeyException("A key was supplied but the file is not encrypted");
        }
        RefuseBrotli(headerSection, FormatConstants.HeaderSectionId);
        return (Catalog.DecodeHeader(SectionCodec.Decode(headerSection, keys?.HeaderKey, fileId, FormatConstants.HeaderSectionId, plainFile: keys is null)), fileId, salt, keys, null);
    }

    /// <summary><see cref="JazminReadOptions.RefuseBrotli"/>: a Brotli section is refused before it is decompressed.</summary>
    private void RefuseBrotli(ReadOnlySpan<byte> section, string sectionId)
    {
        if (_refuseBrotli && section.Length > 0 && section[0] == (byte)JazminCodec.Brotli)
            throw new JazminFormatException($"Section '{sectionId}' is compressed with Brotli, which change files and submissions never use: "
                + "the file was not written by JAZMIN as it should be, and is refused (CVE-2026-111497)");
    }

    /// <summary>Verifies the owner signature, unseals this key's slot (found by binary search) and returns the header key.</summary>
    private (AccessState, byte[] HeaderKey) OpenAccess(JazminReadOptions options, byte[] fileId, byte[] salt, byte[] headerSection, Trailer trailer)
    {
        if (options.Password is not null || (options.Key is null && options.AccessKey is null))
            throw new JazminKeyException("This file is access-controlled - supply an owner key or access key");
        if (trailer.KeySlots.Length == 0 || trailer.Signature.Length == 0) throw new JazminFormatException("Key-slot or signature section is missing");
        var slotsSection = Read(trailer.KeySlots.Offset, trailer.KeySlots.Length);
        var signature = SectionCodec.Decode(PlainSection(Read(trailer.Signature.Offset, trailer.Signature.Length), "signature"), null, fileId, "signature");
        AccessCrypto.VerifyOwner(signature, fileId, slotsSection, headerSection, options.AccessKey is null ? options.Key : null, options.AccessKey);
        var secret = options.AccessKey is not null ? options.AccessKey.Secret : options.Key!.Bytes;
        // The signed page list gives each page's digest: read and check only the page that can hold this key's slot.
        var list = SectionCodec.DecodeSegment(PlainSection(slotsSection, "keyslots"), null, fileId, "keyslots");
        var (index, offset, length, digest) = AccessCrypto.FindKeySlotPage(list, OwnerSigning.SlotId(secret))
            ?? throw new JazminKeyException("This key has not been granted access to this file");
        var pageSection = Read(offset, length);
        if (!AccessCrypto.Digest(pageSection).AsSpan().SequenceEqual(digest))
            throw new JazminFormatException("Key-slot page does not match the owner's signature");
        var keySlots = AccessCrypto.ParseKeySlots(SectionCodec.DecodeSegment(PlainSection(pageSection, $"keyslots/{index}"), null, fileId, $"keyslots/{index}"));
        var share = options.UnlockToken is null ? null : UnlockTokens.Parse(options.UnlockToken);
        var bundle = AccessCrypto.UnsealSlot(keySlots, secret, salt, fileId, share)
            ?? throw new JazminKeyException("This key has not been granted access to this file");

        static Dictionary<string, byte[]> Secrets(JsonNode? node) =>
            (node?.AsObject() ?? new JsonObject()).ToDictionary(p => p.Key, p => Convert.FromBase64String((string)p.Value!), StringComparer.Ordinal);

        var headerSecret = Convert.FromBase64String((string)bundle["header"]!);
        var isOwner = bundle["owner"] is not null;
        var state = new AccessState
        {
            IsOwner = isOwner,
            Secrets = isOwner ? new FileSecrets(salt, headerSecret, Convert.FromBase64String((string)bundle["owner"]!)) : null,
            Partitions = Secrets(bundle["partitions"]),
            PartitionNames = (bundle["partitionNames"]?.AsObject() ?? new JsonObject()).ToDictionary(p => p.Key, p => (string)p.Value!, StringComparer.Ordinal),
            ColumnSecrets = Secrets(bundle["columns"]),
            HeaderSecret = headerSecret,
            KeySecret = secret.ToArray(),
            KeySlots = (trailer.KeySlots.Offset, trailer.KeySlots.Length, slotsSection),
            Signature = trailer.Signature,
            SignedBy = signature[..AccessCrypto.PublicKeySize],
            Expires = bundle["expires"] is { } expires ? DateTimeOffset.Parse((string)expires!, CultureInfo.InvariantCulture) : null,
            Online = (bool?)bundle["online"] ?? false,
            FileSecrets = Secrets(bundle["files"]),
            Submission = bundle["submission"] is { } submission ? Convert.FromBase64String((string)submission!) : null,
            EditLimit = bundle["edit"]?.DeepClone(),
        };
        ReadBundleMasks(bundle["masks"], state);
        return (state, AccessCrypto.HeaderKey(headerSecret, salt));
    }

    /// <summary>
    /// Finds the trailer of the latest complete version: normally the last 44 bytes. In an appended file, an append
    /// interrupted before its trailer was written leaves extra bytes at the end; the previous version is then found by
    /// scanning back for a valid trailer whose last section ends exactly where the trailer begins (spec 4.2).
    /// </summary>
    private Trailer LocateTrailer(long size, ushort flags)
    {
        var (trailer, validEnd, recovered, last) = FindTrailer(Read, size, flags);
        (_validEnd, _checkedSize, _checkedTail) = (validEnd, size, last); // the size and last 44 bytes: see Changed
        if (recovered) Recovered = true;
        return trailer!;
    }

    private static Trailer ParseTrailer(byte[] t) => new(
        new SectionRef((long)BinaryPrimitives.ReadUInt64LittleEndian(t), (int)BinaryPrimitives.ReadUInt32LittleEndian(t.AsSpan(8))),
        new SectionRef((long)BinaryPrimitives.ReadUInt64LittleEndian(t.AsSpan(12)), (int)BinaryPrimitives.ReadUInt32LittleEndian(t.AsSpan(20))),
        new SectionRef((long)BinaryPrimitives.ReadUInt64LittleEndian(t.AsSpan(24)), (int)BinaryPrimitives.ReadUInt32LittleEndian(t.AsSpan(32))));

    /// <summary>Whether the 44 bytes <paramref name="t"/> are a valid trailer ending at <paramref name="at"/> + 44 (spec 4.2).</summary>
    private static bool ValidTrailer(byte[] t, long at)
    {
        if (!t.AsSpan(40, 4).SequenceEqual(FormatConstants.Magic) || Crc32.Compute(t.AsSpan(0, 36)) != BinaryPrimitives.ReadUInt32LittleEndian(t.AsSpan(36))) return false;
        var p = ParseTrailer(t);
        bool Inside(SectionRef r) => r.Offset >= FormatConstants.PreambleSize && r.Length >= 0 && r.Offset + r.Length <= at;
        if (!Inside(p.Header) || (p.KeySlots.Length > 0 && !Inside(p.KeySlots)) || (p.Signature.Length > 0 && !Inside(p.Signature))) return false;
        return Math.Max(p.Header.Offset + p.Header.Length, p.Signature.Length > 0 ? p.Signature.Offset + p.Signature.Length : 0) == at;
    }

    /// <summary>The valid trailer whose 44 bytes start at <paramref name="at"/>, or null: follows a header's <c>previous</c> (spec 11.3).</summary>
    private static Trailer? TrailerAt(Func<long, int, byte[]> read, long at, long size)
    {
        if (at < FormatConstants.PreambleSize || at + FormatConstants.TrailerSize > size) return null;
        var buf = read(at, FormatConstants.TrailerSize);
        return ValidTrailer(buf, at) ? ParseTrailer(buf) : null;
    }

    /// <summary>The most recent valid trailer whose version ends at or before <paramref name="ceiling"/>, by the backward scan
    /// of spec 11.2. Used to reach an earlier version when a header has no <c>previous</c> (spec 11.3) and to enumerate every
    /// version. Returns the trailer and where its version ends (<c>at + 44</c>), or null when there is none down to the preamble.</summary>
    private static (Trailer Trailer, long ValidEnd)? ScanTrailerBelow(Func<long, int, byte[]> read, long size, long ceiling)
    {
        const int block = 1 << 20;
        var low = (long)FormatConstants.PreambleSize;
        for (var end = Math.Min(ceiling, size); end > low + FormatConstants.TrailerSize; end -= block - FormatConstants.TrailerSize)
        {
            var start = Math.Max(low, end - block);
            var bytes = read(start, (int)(end - start));
            for (var i = bytes.AsSpan().LastIndexOf(FormatConstants.Magic); i >= 0; i = i > 0 ? bytes.AsSpan(0, i).LastIndexOf(FormatConstants.Magic) : -1)
            {
                var at = start + i - 40; // trailer start
                if (at < low || at + FormatConstants.TrailerSize > ceiling) continue;
                var candidate = read(at, FormatConstants.TrailerSize);
                if (ValidTrailer(candidate, at)) return (ParseTrailer(candidate), at + FormatConstants.TrailerSize);
            }
            if (start == low) break;
        }
        return null;
    }

    /// <summary>
    /// See <see cref="LocateTrailer"/>: <paramref name="read"/> reads the file. Also returns the last 44 bytes. With
    /// <paramref name="floor"/> (<see cref="Changed"/>), the scan stops at the trailers that end there: a null trailer
    /// when none ends after it.
    /// </summary>
    private static (Trailer? Trailer, long ValidEnd, bool Recovered, byte[] Last) FindTrailer(Func<long, int, byte[]> read, long size, ushort flags, long floor = 0)
    {
        static Trailer Parse(byte[] t) => ParseTrailer(t);
        static bool Valid(byte[] t, long at) => ValidTrailer(t, at);

        var last = read(size - FormatConstants.TrailerSize, FormatConstants.TrailerSize);
        if (Valid(last, size - FormatConstants.TrailerSize) || (flags & FormatConstants.FlagAppended) == 0)
        {
            if (!last.AsSpan(40, 4).SequenceEqual(FormatConstants.Magic)) throw new JazminFormatException("Missing trailer - file is truncated or incomplete");
            if (Crc32.Compute(last.AsSpan(0, 36)) != BinaryPrimitives.ReadUInt32LittleEndian(last.AsSpan(36)))
                throw new JazminFormatException("Trailer failed its CRC-32 check");
            if (!Valid(last, size - FormatConstants.TrailerSize)) throw new JazminFormatException("Trailer points outside the file");
            return (Parse(last), size, false, last);
        }

        const int block = 1 << 20;
        var low = Math.Max(FormatConstants.PreambleSize, floor - FormatConstants.TrailerSize);
        for (var end = size; end > low + FormatConstants.TrailerSize; end -= block - FormatConstants.TrailerSize)
        {
            var start = Math.Max(low, end - block);
            var bytes = read(start, (int)(end - start));
            for (var i = bytes.AsSpan().LastIndexOf(FormatConstants.Magic); i >= 0; i = i > 0 ? bytes.AsSpan(0, i).LastIndexOf(FormatConstants.Magic) : -1)
            {
                var at = start + i - 40; // trailer start
                if (at < FormatConstants.PreambleSize || at + FormatConstants.TrailerSize > size) continue;
                var candidate = read(at, FormatConstants.TrailerSize);
                if (!Valid(candidate, at)) continue;
                return (Parse(candidate), at + FormatConstants.TrailerSize, true, last);
            }
            if (start == low) break;
        }
        if (floor > 0) return (null, 0, false, last);
        throw new JazminFormatException("Missing trailer - file is truncated or incomplete");
    }

    /// <summary>
    /// A key slot's masked columns (spec 7.6.8): their locks and groups, into <paramref name="state"/>. A member that isn't
    /// well-formed is refused.
    /// </summary>
    private static void ReadBundleMasks(JsonNode? masks, AccessState state)
    {
        if (masks is null) return;
        static void Ok(bool test)
        {
            if (!test) throw new JazminFormatException("The key slot's masked columns are malformed");
        }
        Ok(masks is JsonObject && masks["locks"] is JsonObject && masks["groups"] is JsonObject);
        try
        {
            foreach (var (id, node) in masks["locks"]!.AsObject())
            {
                var kind = Jazmin.Locks.KindFrom((string?)node?["kind"]);
                Ok(node is JsonObject && kind is not null && node["salt"] is JsonValue);
                state.MaskLocks[id] = new DirectoryLock(id, kind!.Value, Convert.FromBase64String((string)node!["salt"]!), (int?)node["iterations"], [],
                    EmbeddedFiles.KeyServiceAddress(node["keyService"]));
            }
            foreach (var (group, node) in masks["groups"]!.AsObject())
            {
                var column = node?["column"] as JsonObject;
                Ok(node is JsonObject && node["lock"] is JsonValue && state.MaskLocks.ContainsKey((string)node["lock"]!) && node["sealed"] is JsonValue
                    && column is not null && column["table"] is JsonValue && column["position"] is JsonValue && column["name"] is JsonValue && column["type"] is JsonValue);
                state.MaskGroups[group] = ((string)node!["lock"]!, Convert.FromBase64String((string)node["sealed"]!), column!);
            }
        }
        catch (Exception e) when (e is FormatException or InvalidOperationException)
        {
            throw new JazminFormatException("The key slot's masked columns are malformed", e);
        }
    }

    private byte[]? PartitionSecret(string id) =>
        _access!.IsOwner ? _access.Secrets!.PartitionSecret(id) : _access.Partitions.GetValueOrDefault(id);

    private byte[]? ColumnSecret(string name) =>
        _access!.IsOwner ? _access.Secrets!.ColumnSecret(name) : _access.ColumnSecrets.GetValueOrDefault(name);

    /// <summary>Key of a catalog section: keyring <paramref name="group"/> (key/password files) or derived from <paramref name="secret"/>.</summary>
    private byte[]? CatalogKey(string sectionId, byte[]? secret, string group = FormatConstants.KeyringData) =>
        _access is not null ? AccessCrypto.SectionKey(secret!, _salt, sectionId) : _keys?.SectionKey(group, sectionId);

    private static string IdText(byte[] id) => id.Length > 0 ? Base64Url.Encode(id) : FormatConstants.WholeTable;

    /// <summary>The column types, and the visible columns: positions, definitions and the row shape.</summary>
    private (JazminType[], int[], IReadOnlyList<JazminColumn>, RowShape) ColumnViews()
    {
        var visible = Enumerable.Range(0, _allColumns.Length).Where(i => _groupOf[i] >= 0).ToArray();
        return (_allColumns.Select(c => c.Type).ToArray(), visible, visible.Select(i => _allColumns[i]).ToList(), new RowShape(_allColumns, visible));
    }

    /// <summary>Builds the columns again, a masked column unlocked (spec 7.6.8): it becomes one of <see cref="Columns"/>.</summary>
    private void Reopen()
    {
        (_allColumns, _groups, _groupOf) = OpenColumns();
        (_types, _visibleCols, _visibleColumns, _visibleShape) = ColumnViews();
        _cachedOrdinal = -1;
        _cachedRows = null;
        _cachedWanted = null;
        _shapeList = null;
    }

    /// <summary>Column groups and definitions; restricted groups only when this key may open them (spec 7.6.5).</summary>
    private (JazminColumn[], GroupInfo[], int[]) OpenColumns()
    {
        var count = _table.ColumnCount;
        // Every column is in exactly one group; a damaged count fails here instead of sizing the arrays below.
        var counted = _table.ColumnGroups.Sum(g => g.Definitions is null ? (long)g.Columns.Count : g.ColumnCount);
        if (counted != count || count < 0 || count > _stream.Length) throw new JazminFormatException("Catalog: the column count does not match the column groups");
        var columns = new JazminColumn?[count];
        var groupOf = Enumerable.Repeat(-1, count).ToArray();
        var groups = new GroupInfo[_table.ColumnGroups.Count];
        for (var gi = 0; gi < groups.Length; gi++)
        {
            var g = _table.ColumnGroups[gi];
            var defs = g.Columns;
            var visible = true;
            if (g.Definitions is not null)
            {
                var secret = _access is null ? null : ColumnSecret(g.Name);
                visible = secret is not null;
                if (secret is not null)
                {
                    var sectionId = $"{_tableIndex}/columns/{g.Name}";
                    defs = Catalog.DecodeColumnDefinitions(ReadSection(g.Definitions, sectionId, AccessCrypto.SectionKey(secret, _salt, sectionId)));
                }
            }
            else if (_access is { IsOwner: false })
            {
                visible = _access.ColumnSecrets.ContainsKey(g.Name);
            }
            foreach (var c in visible ? defs : new List<ColumnDef>())
            {
                if (c.Position < 0 || c.Position >= count || columns[c.Position] is not null) throw new JazminFormatException("Column positions are inconsistent");
                columns[c.Position] = c.ToColumn();
                groupOf[c.Position] = gi;
            }
            groups[gi] = new GroupInfo(g.Name, visible ? defs.Select(c => c.Position).Order().ToArray() : [], visible);
        }
        // Spec 6.2: column names are unique. A damaged catalog that repeats one would give one column's values as the
        // other's.
        var names = new HashSet<string>(StringComparer.Ordinal);
        foreach (var c in columns)
        {
            if (c is not null && !names.Add(c.Name)) throw new JazminFormatException($"Catalog: two columns are named '{c.Name}'");
        }
        // Hidden columns keep their position with a placeholder no filter or selection can name.
        var all = columns.Select((c, i) => c ?? new JazminColumn($"\0{i}", JazminType.Binary)).ToArray();
        return (all, groups, groupOf);
    }

    /// <summary>
    /// Partitions (spec 6.3) are listed as they are needed: a key holder looks up only its own in the partition table,
    /// and the owner lists them all only for queries that do not pin the partition column. Appends' deltas are small
    /// and read now. Chunk directories are read by the first query that needs them (Plan, EnsureAllChunks), so a file
    /// opens as fast after many appends as after none; only an access key reads its own now, for RowCount.
    /// </summary>
    private void OpenPartitions()
    {
        if (_table.PartitionTable is { } partitionTable)
        {
            var sectionId = $"{_tableIndex}/partitions";
            _partitionTable = ReadSection(partitionTable, sectionId, CatalogKey(sectionId, _access?.HeaderSecret));
        }
        for (var i = 0; i < _header.Deltas.Count; i++)
        {
            var sectionId = $"delta/{i}";
            foreach (var (table, partitions) in Catalog.DecodeDelta(ReadSection(_header.Deltas[i], sectionId, CatalogKey(sectionId, _access?.HeaderSecret))))
            {
                if (table != _tableIndex) continue;
                foreach (var p in partitions)
                {
                    var id = IdText(p.Id);
                    if (!_deltaSegments.TryGetValue(id, out var list)) _deltaSegments[id] = list = new List<SectionRef>();
                    list.AddRange(p.Segments);
                }
            }
        }
        if (_access is { IsOwner: false }) EnsureAllChunks(); // only this key's own: RowCount needs them
    }

    private PartitionInfo NewPartition(string id, IEnumerable<SectionRef> segments)
    {
        var p = new PartitionInfo(id)
        {
            Visible = _access is null or { IsOwner: true } || (_access.Partitions.ContainsKey(id) && _groups.Any(g => g.Visible)),
        };
        p.Segments.AddRange(segments);
        if (_deltaSegments.TryGetValue(id, out var added)) p.Segments.AddRange(added);
        return p;
    }

    /// <summary>Lists these partitions (id texts), looking them up in the partition table without decoding the others.</summary>
    private void LookupPartitions(IReadOnlyCollection<string> ids)
    {
        var missing = _allListed ? [] : ids.Where(id => !_partitions.ContainsKey(id)).Distinct().ToList();
        if (missing.Count == 0) return;
        // One lookup (open, read a section) scans the table; a reader that keeps looking up partitions decodes it once.
        if (_partitionTable is not null && ++_tableLookups > 2)
        {
            ListAllPartitions();
            return;
        }
        var listed = _partitionTable is not null
            ? Catalog.FindPartitions(_partitionTable, missing.Where(id => id != FormatConstants.WholeTable).Select(Base64Url.Decode).ToList())
            : _table.Partitions;
        var found = listed.ToDictionary(p => IdText(p.Id), p => p.Segments, StringComparer.Ordinal);
        foreach (var id in missing)
            if (found.ContainsKey(id) || _deltaSegments.ContainsKey(id)) _partitions[id] = NewPartition(id, found.GetValueOrDefault(id) ?? []);
    }

    /// <summary>Lists every partition (owner queries that do not pin the partition column).</summary>
    private void ListAllPartitions()
    {
        if (_allListed) return;
        foreach (var p in _partitionTable is not null ? Catalog.DecodePartitionTable(_partitionTable) : _table.Partitions)
        {
            var id = IdText(p.Id);
            if (!_partitions.ContainsKey(id)) _partitions[id] = NewPartition(id, p.Segments);
        }
        foreach (var id in _deltaSegments.Keys)
            if (!_partitions.ContainsKey(id)) _partitions[id] = NewPartition(id, []);
        _allListed = true;
        _partitionTable = null; // decoded: no longer needed
    }

    /// <summary>Loads the chunk directories of these partitions (id texts).</summary>
    private void EnsurePartitions(IReadOnlyCollection<string> ids)
    {
        LookupPartitions(ids);
        var g = _groups.Length;
        var added = new List<SegmentInfo>();
        foreach (var id in ids)
        {
            if (!_partitions.TryGetValue(id, out var p) || !p.Visible || p.Loaded == p.Segments.Count) continue;
            var secret = _access is null ? null : PartitionSecret(id);
            for (var s = p.Loaded; s < p.Segments.Count; s++)
            {
                var suffix = s > 0 ? $"/{s}" : ""; // segment s > 0 was written by an append
                var sectionId = $"{_tableIndex}/dir/{id}{suffix}";
                var d = Catalog.DecodeChunkDirectoryLists(ReadSection(p.Segments[s], sectionId, CatalogKey(sectionId, secret)), g);
                for (var i = 0; i < d.Ordinals.Length; i++)
                {
                    var o = d.Ordinals[i];
                    if (o >= _loaded.Length || _loaded[o]) throw new JazminFormatException("Chunk ordinals are inconsistent");
                    _loaded[o] = true;
                    _rowStart[o] = d.RowStarts[i];
                    _rowCount[o] = d.RowCounts[i];
                    _chunkPartition[o] = id;
                    Array.Copy(d.Offsets, i * g, _partOffset, o * g, g);
                    Array.Copy(d.Lengths, i * g, _partLength, o * g, g);
                    if (d.Digests is not null)
                    {
                        _partDigests ??= new byte[_loaded.Length * g * 32];
                        Array.Copy(d.Digests, i * g * 32, _partDigests, o * g * 32, g * 32);
                    }
                    if (_access is not null) p.Ordinals.Add(o);
                }
                var segment = new SegmentInfo { Partition = id, Suffix = suffix, Statistics = d.Statistics };
                segment.Ordinals.AddRange(d.Ordinals);
                _segments.Add(segment);
                added.Add(segment);
            }
            p.Loaded = p.Segments.Count;
        }
        if (added.Count == 0) return;
        _visibleChunks = Enumerable.Range(0, _loaded.Length).Where(o => _loaded[o]).ToArray();
        _sortStatsComplete = null;
        if (_statCols.Count > 0) LoadStats(_statCols, added);
    }

    /// <summary>Loads every partition this reader may see (a key holder: its own).</summary>
    private void EnsureAllChunks()
    {
        if (_allLoaded) return;
        if (_access is { IsOwner: false }) LookupPartitions(_access.Partitions.Keys.ToList());
        else ListAllPartitions();
        EnsurePartitions(_partitions.Keys.ToList());
        _allLoaded = true;
    }

    /// <summary>A chunk part's reference.</summary>
    private SectionRef Part(int ordinal, int group)
    {
        var k = ordinal * _groups.Length + group;
        return new SectionRef(_partOffset[k], _partLength[k], _partDigests?[(k * 32)..((k + 1) * 32)]);
    }

    /// <summary>A column's statistics in a chunk, or null when not loaded or not kept.</summary>
    private ColumnStats? StatAt(int col, int ordinal)
    {
        if (_colStats[col] is not { } s || !s.Has[ordinal]) return null;
        var view = s.View;
        view.Nulls = s.Nulls[ordinal];
        view.Min = s.Min[ordinal];
        view.Max = s.Max[ordinal];
        return view;
    }

    /// <summary>A nested column's leaf's statistics in a chunk (path: field positions, as "1,0"), or null when not kept.</summary>
    private ColumnStats? LeafStatAt(int col, string path, int ordinal)
    {
        if (_leafStats[col] is not { } leaves || !leaves.TryGetValue(path, out var s) || !s.Has[ordinal]) return null;
        var view = s.View;
        view.Count = s.Counts![ordinal];
        view.Nulls = s.Nulls[ordinal];
        view.Min = s.Min[ordinal];
        view.Max = s.Max[ordinal];
        return view;
    }

    private bool MayMatch(BoundFilter plan, int ordinal)
    {
        _statOrdinal = ordinal;
        return FilterEngine.MayMatch(plan, _statLookup, _rowCount[ordinal], _leafLookup);
    }

    /// <summary>A nested column's leaf statistics for one segment (spec 6.4): each leaf named once, with an entry per chunk.</summary>
    private void LoadLeafStats(int col, LeafStatsEntry[] leaves, IReadOnlyList<int> ordinals)
    {
        if (!TypeNames.IsNested(_allColumns[col].Type)) throw new JazminFormatException("Statistics list fields of a column that has none");
        var byPath = _leafStats[col] ??= new Dictionary<string, ColumnStatsByChunk>(StringComparer.Ordinal);
        var seen = new HashSet<string>(StringComparer.Ordinal);
        var n = ordinals.Count;
        foreach (var leaf in leaves)
        {
            var type = LeafType(_allColumns[col], leaf.Path) ?? throw new JazminFormatException("Statistics name a field that does not exist");
            var key = string.Join(',', leaf.Path);
            if (!seen.Add(key)) throw new JazminFormatException("Statistics name a field twice");
            if (leaf.Counts.Length != n || leaf.NullCounts.Length != n || leaf.Min.Length != n || leaf.Max.Length != n)
                throw new JazminFormatException("Statistics do not match the chunk directory");
            var stats = byPath.TryGetValue(key, out var s) ? s : byPath[key] = new ColumnStatsByChunk(_loaded.Length, leaf: true);
            for (var i = 0; i < n; i++)
            {
                if (leaf.NullCounts[i] < 0 || leaf.NullCounts[i] > leaf.Counts[i]) throw new JazminFormatException("Statistics count more nulls than values");
                var o = ordinals[i];
                stats.Has[o] = true;
                stats.Counts![o] = leaf.Counts[i];
                stats.Nulls[o] = leaf.NullCounts[i];
                stats.Min[o] = Bounds.Decode(type, leaf.Min[i]);
                stats.Max[o] = Bounds.Decode(type, leaf.Max[i]);
            }
        }
    }

    /// <summary>The type of the leaf at <paramref name="path"/> (field positions; a list's item adds none), or null when there is none.</summary>
    private static JazminType? LeafType(JazminColumn column, int[] path)
    {
        var node = column;
        foreach (var step in path)
        {
            while (node.Type == JazminType.List) node = node.Item!;
            if (node.Type != JazminType.Object || step >= node.Fields!.Count) return null;
            node = node.Fields[step];
        }
        while (node.Type == JazminType.List) node = node.Item!;
        return TypeNames.IsNested(node.Type) ? null : node.Type;
    }

    /// <summary>Loads the statistics of these columns for every loaded segment (spec 6.4), one array set per column.</summary>
    private void EnsureStats(IEnumerable<int> columns)
    {
        var missing = columns.Where(c => c >= 0 && !_statCols.Contains(c)).ToHashSet();
        if (missing.Count == 0) return; // segments loaded later get these columns' statistics as they load
        _statCols.UnionWith(missing);
        LoadStats(missing, _segments);
    }

    private void LoadStats(IReadOnlySet<int> wanted, IEnumerable<SegmentInfo> segments)
    {
        _sortStatsComplete = null; // the leading sort column's statistics may be complete now
        foreach (var segment in segments)
        {
            for (var b = 0; b < segment.Statistics.Count; b++)
            {
                var block = segment.Statistics[b];
                if (segment.StatsLoaded.Contains(b) || !block.Columns.Any(wanted.Contains)) continue;
                if (block.Columns.Length == 0 || block.Columns.Any(c => c < 0 || c >= _allColumns.Length)) throw new JazminFormatException("Statistics block lists unknown columns");
                var group = _groupOf[block.Columns[0]];
                if (group < 0) continue; // a column group this key cannot see (yet: a masked one may be unlocked)
                segment.StatsLoaded.Add(b);
                var sectionId = $"{_tableIndex}/stats/{segment.Partition}/{b}{segment.Suffix}";
                var key = _access is not null
                    ? AccessCrypto.PartKey(PartitionSecret(segment.Partition)!, ColumnSecret(_groups[group].Name)!, _salt, sectionId)
                    : _keys?.SectionKey(FormatConstants.KeyringData, sectionId);
                var entries = Catalog.DecodeStatistics(ReadSection(block.Section, sectionId, key));
                if (entries.Count != block.Columns.Length) throw new JazminFormatException("Statistics block does not match its columns");
                for (var k = 0; k < entries.Count; k++)
                {
                    var (col, e, n) = (block.Columns[k], entries[k], segment.Ordinals.Count);
                    if (e.NullCounts.Length != n || e.Min.Length != n || e.Max.Length != n) throw new JazminFormatException("Statistics do not match the chunk directory");
                    var type = _types[col];
                    var stats = _colStats[col] ??= new ColumnStatsByChunk(_loaded.Length);
                    for (var i = 0; i < n; i++)
                    {
                        var o = segment.Ordinals[i];
                        stats.Has[o] = true;
                        stats.Nulls[o] = e.NullCounts[i];
                        stats.Min[o] = Bounds.Decode(type, e.Min[i]);
                        stats.Max[o] = Bounds.Decode(type, e.Max[i]);
                    }
                    if (e.Leaves.Length > 0) LoadLeafStats(col, e.Leaves, segment.Ordinals);
                }
            }
        }
    }

    /// <summary>Owner only: partition names and grants, loaded on first use (clients never read it).</summary>
    private JsonObject OwnerDirectory()
    {
        if (_access!.Directory is null)
        {
            var at = _header.Access?.OwnerDirectory ?? throw new JazminFormatException("Owner directory is missing");
            var text = Encoding.UTF8.GetString(ReadSection(at, "owner", AccessCrypto.OwnerDirectoryKey(_access.Secrets!.Owner, _salt)));
            _access.DirectoryText = text;
            _access.Directory = Values.ParseJson(text, "The owner directory", uniqueNames: true) as JsonObject ?? throw new JazminFormatException("The owner directory is not a JSON object");
        }
        return _access.Directory;
    }

    /// <summary>The key-slot and signature sections are stored unencrypted and uncompressed (spec 7.6.4); anything else is refused.</summary>
    internal static byte[] PlainSection(byte[] section, string sectionId) =>
        section.Length >= FormatConstants.EnvelopeSize && section[0] == (byte)JazminCodec.None && section[1] == 0
            ? section
            : throw new JazminFormatException($"Section '{sectionId}' must be stored as is");

    /// <summary>
    /// Reads and decodes a section by reference, checking its digest (spec 7.6.5). Access-controlled files list every
    /// section with its digest: one without is refused.
    /// </summary>
    private byte[] ReadSection(SectionRef at, string sectionId, byte[]? key)
    {
        var section = Read(at.Offset, at.Length);
        if (_cost is not null) _cost.BytesRead += at.Length;
        if (at.Digest is null)
        {
            if (_access is not null) throw new JazminFormatException($"Section '{sectionId}' has no digest");
        }
        else if (!SHA256.HashData(section).AsSpan().SequenceEqual(at.Digest))
            throw new JazminFormatException($"Section '{sectionId}' does not match the owner's signature");
        RefuseBrotli(section, sectionId);
        return SectionCodec.Decode(section, key, _fileId, sectionId, plainFile: !IsEncrypted);
    }

    /// <summary>
    /// <see cref="ReadSection"/> into a buffer rented from the shared pool (its first Length bytes), for a large section
    /// the reader keeps: the caller gives it back.
    /// </summary>
    private (byte[] Buffer, int Length) ReadSectionPooled(SectionRef at, string sectionId, byte[]? key)
    {
        var (section, length) = ReadRawPooled(at);
        try
        {
            if (_cost is not null) _cost.BytesRead += at.Length;
            if (at.Digest is null)
            {
                if (_access is not null) throw new JazminFormatException($"Section '{sectionId}' has no digest");
            }
            else if (!SHA256.HashData(section.AsSpan(0, length)).AsSpan().SequenceEqual(at.Digest))
                throw new JazminFormatException($"Section '{sectionId}' does not match the owner's signature");
            RefuseBrotli(section.AsSpan(0, length), sectionId);
            return SectionCodec.DecodePooled(section, length, key, _fileId, sectionId, plainFile: !IsEncrypted);
        }
        finally
        {
            System.Buffers.ArrayPool<byte>.Shared.Return(section);
        }
    }

    // ---- embedded files (spec 6.8) ---------------------------------------------------------------

    private (Dictionary<string, FileEntry> Entries, Dictionary<int, StoredContent> Contents, Dictionary<string, SavedShape> Shapes)? _fileIndex;
    private readonly Dictionary<string, DirectoryLock> _fileLocks = new(StringComparer.Ordinal); // locks the directories list (spec 6.8.1)
    private readonly Dictionary<int, byte[]> _contentKeys = new(); // locked contents' keys, once opened
    private List<SavedShape>? _shapeList; // saved shapes this key can use, worked out once

    /// <summary>Loads the file directories this key can open, merged by path (once), with their saved shapes merged by name.</summary>
    private (Dictionary<string, FileEntry> Entries, Dictionary<int, StoredContent> Contents, Dictionary<string, SavedShape> Shapes) FileIndex()
    {
        if (_fileIndex is { } cached) return cached;
        var entries = new Dictionary<string, FileEntry>(StringComparer.Ordinal);
        var contents = new Dictionary<int, StoredContent>();
        var shapes = new Dictionary<string, SavedShape>(StringComparer.Ordinal);
        if (_header.Files is { } member)
        {
            var suffix = member.Segment > 0 ? $"/{member.Segment}" : "";
            var ownerNames = _access is { IsOwner: true }
                ? (OwnerDirectory()["fileGroups"]?.AsArray() ?? new JsonArray()).Select(n => (string)n!)
                    .ToDictionary(n => _access.Secrets!.PartitionId(n), n => n, StringComparer.Ordinal)
                : null;
            foreach (var (group, section) in member.Directories)
            {
                string sectionId;
                byte[]? key;
                if (_access is null)
                {
                    sectionId = $"files/dir{suffix}";
                    key = _keys?.SectionKey(FormatConstants.KeyringFiles, sectionId);
                }
                else
                {
                    var secret = _access.IsOwner ? _access.Secrets!.FileGroupSecret(group) : _access.FileSecrets.GetValueOrDefault(group);
                    if (secret is null) continue; // a group this key does not see
                    sectionId = $"files/dir/{group}{suffix}";
                    key = Crypto.Hkdf(secret, _salt, $"JAZMIN/1/{sectionId}");
                }
                var json = StoredContent.CheckDirectory(Encoding.UTF8.GetString(ReadSection(section, sectionId, key)));
                foreach (var c in json["contents"]!.AsArray())
                {
                    var content = StoredContent.FromJson(c!);
                    contents[content.Id] = content;
                }
                foreach (var l in json["locks"]?.AsArray() ?? [])
                {
                    var id = (string)l!["id"]!;
                    if (!_fileLocks.TryGetValue(id, out var known))
                    {
                        _fileLocks[id] = known = new DirectoryLock(id, Jazmin.Locks.KindFrom((string?)l["kind"])!.Value, Convert.FromBase64String((string)l["salt"]!),
                            (int?)l["iterations"], new Dictionary<string, string>(StringComparer.Ordinal), EmbeddedFiles.KeyServiceAddress(l["keyService"]));
                    }
                    foreach (var (contentId, sealedKey) in l["keys"]!.AsObject()) known.Keys.TryAdd(contentId, (string)sealedKey!);
                }
                foreach (var f in json["files"]!.AsArray())
                {
                    var path = (string)f!["path"]!;
                    List<string>? groups = f["groups"] is JsonArray g ? g.Select(x => (string)x!).ToList()
                        : ownerNames is not null && ownerNames.TryGetValue(group, out var name) ? [name] : null;
                    // Actions as this library knows them (later ones, and wrong types, left out), as update keeps them.
                    var actions = EmbeddedFiles.ActionsFrom(f["actions"]) is { } a ? EmbeddedFiles.ActionsJson(a, path) : null;
                    // The owner keeps each group's actions, so rewrites and appends write them back as they were.
                    var ownerGroup = ownerNames is not null && ownerNames.TryGetValue(group, out var ownName) ? ownName : null;
                    // The file's page in this directory (spec 6.8), read leniently; every directory listing the file has the same.
                    var page = EmbeddedFiles.PageFrom(f["page"], directory: true);
                    if (!entries.TryGetValue(path, out var known))
                    {
                        entries[path] = new FileEntry(path, (string)f["type"]!, (int)f["content"]!, groups, actions,
                            ownerGroup is null ? null : new Dictionary<string, JsonObject?>(StringComparer.Ordinal) { [ownerGroup] = actions }, page);
                    }
                    else
                    {
                        // Seen through several groups: an action is allowed when any of them allows it.
                        var merged = known with { Actions = EmbeddedFiles.MergeActions(known.Actions, actions), Page = known.Page ?? page };
                        if (known.Groups is not null && groups is not null) merged = merged with { Groups = known.Groups.Union(groups).Order(StringComparer.Ordinal).ToList() };
                        if (ownerGroup is not null) merged = merged with { GroupActions = new(known.GroupActions ?? new(StringComparer.Ordinal), StringComparer.Ordinal) { [ownerGroup] = actions } };
                        entries[path] = merged;
                    }
                }
                foreach (var (shape, hasGroups) in SavedShapes.FromDirectory(json))
                {
                    // Groups as for files: stored in files that aren't shared, the directory's own for the owner; else unknown (empty).
                    List<string> groups = hasGroups ? shape.Groups : ownerNames is not null && ownerNames.TryGetValue(group, out var name) ? [name] : [];
                    if (!shapes.TryGetValue(shape.Name, out var known)) shapes[shape.Name] = shape with { Groups = groups };
                    else if (known.Groups.Count > 0 && groups.Count > 0) shapes[shape.Name] = known with { Groups = known.Groups.Union(groups).Order(StringComparer.Ordinal).ToList() };
                }
            }
            foreach (var (path, e) in entries.ToList())
            {
                if (!contents.ContainsKey(e.Content)) throw new JazminFormatException($"Embedded file '{path}' refers to missing content");
                if (e.Groups?.Contains(EmbeddedFiles.Everyone) == true) entries[path] = e with { Groups = [EmbeddedFiles.Everyone] };
            }
            foreach (var (name, s) in shapes.ToList())
                if (s.Groups.Contains(EmbeddedFiles.Everyone)) shapes[name] = s with { Groups = [EmbeddedFiles.Everyone] };
        }
        _fileIndex = (entries, contents, shapes);
        return _fileIndex.Value;
    }

    /// <summary>Embedded files this key can see (groups are known to the owner and in single-key files).</summary>
    public IReadOnlyList<JazminEmbeddedFile> Files
    {
        get
        {
            var (entries, contents, _) = FileIndex();
            return entries.Values.Select(e => new JazminEmbeddedFile(e.Path, e.Type, contents[e.Content].Size, contents[e.Content].Sha256, e.Groups?.ToList())
            {
                Actions = EmbeddedFiles.ActionsFrom(e.Actions),
                Lock = contents[e.Content].Lock is { } lockId ? LockInfo(lockId) : null,
                Page = e.Page,
                // The owner sees each group's actions when they differ.
                GroupActions = e.GroupActions is { } byGroup && byGroup.Values.Select(a => a?.ToJsonString() ?? "{}").Distinct().Count() > 1
                    ? byGroup.ToDictionary(p => p.Key, p => EmbeddedFiles.ActionsFrom(p.Value), StringComparer.Ordinal)
                    : null,
            }).ToList();
        }
    }

    /// <summary>The package settings as the file holds them. Spec 6.8: a JSON object; any other JSON value is damage.</summary>
    private JsonObject? PackageJson => _header.Files is not { Package.Length: > 0 } files ? null
        : Values.ParseJson(files.Package, "Package settings", uniqueNames: true) as JsonObject ?? throw new JazminFormatException("Package settings are not a JSON object");

    /// <summary>Settings for viewers that render the embedded files, or null.</summary>
    public JazminPackage? Package => EmbeddedFiles.PackageFrom(PackageJson);

    /// <summary>Whether the file's grants limit what keys send back (spec 7.9.1): its writer feature, or editByKey.</summary>
    internal bool LimitsFile => _hasLimits ??= _header.WriterFeatures.Contains(Changes.EditLimitsFeature) || PackageJson?["editByKey"] is not null;

    private bool? _hasLimits;

    /// <summary>
    /// What this key may send back through the document now (spec 7.9.1): the document's edit settings narrowed by the
    /// key's limit and the columns it sees; null when the document takes no changes. A key whose limit was lost may
    /// send nothing.
    /// </summary>
    public JazminEditSettings? Edit
    {
        get
        {
            if (Package?.Edit is not { } edit) return null;
            if (_access is null || _access.IsOwner) return edit;
            var (limit, lost, _) = Changes.EditLimitFrom(_access.EditLimit, LimitsFile);
            var name = edit.Table ?? Tables[0];
            var table = name == TableName ? this : OpenTable(name);
            try
            {
                return Changes.Effective(edit, limit, table.Columns.Select(c => c.Name).ToHashSet(StringComparer.Ordinal), lost);
            }
            finally
            {
                if (!ReferenceEquals(table, this)) table.Dispose();
            }
        }
    }

    /// <summary>
    /// Saved export shapes this key can use, by name (groups for the owner and in files that aren't shared). Shapes that
    /// use a column this key can't see are left out. Run one with <see cref="Formats.JazminShape.FromFile"/>.
    /// </summary>
    public IReadOnlyList<JazminSavedShape> Shapes
    {
        get
        {
            if (_shapeList is null)
            {
                var tables = new Dictionary<string, IReadOnlyList<JazminColumn>>(StringComparer.Ordinal) { [TableName] = Columns };
                IReadOnlyList<JazminColumn>? ColumnsOf(string name)
                {
                    if (tables.TryGetValue(name, out var known)) return known;
                    if (!Tables.Contains(name)) return null;
                    using var table = OpenTable(name);
                    return tables[name] = table.Columns;
                }
                _shapeList = FileIndex().Shapes.Values.Where(s => SavedShapes.Fits(s, Tables[0], ColumnsOf)).OrderBy(s => s.Name, StringComparer.Ordinal).ToList();
            }
            return _shapeList.Select(s => s.ToPublic(withGroups: s.Groups.Count > 0)).ToList();
        }
    }

    /// <summary>
    /// Locks of the stored files this key can see (spec 6.8.1). <see cref="Unlock"/> opens one; the owner key opens every lock.
    /// </summary>
    public IReadOnlyList<JazminLockInfo> Locks
    {
        get
        {
            FileIndex();
            // The owner sees every lock of the file: also those only masked columns use (spec 7.6.8).
            var owned = _access is { IsOwner: true } ? OwnerLockStates()!.Keys : Enumerable.Empty<string>();
            return _fileLocks.Keys.Union(_access?.MaskLocks.Keys ?? Enumerable.Empty<string>()).Union(owned).Order(StringComparer.Ordinal).Select(LockInfo).ToList();
        }
    }

    /// <summary>
    /// Masked columns of this table (1.7, spec 7.6.8), by position. Until its lock is unlocked (<see cref="Unlock"/>) a
    /// masked column isn't in <see cref="Columns"/>: rows don't have it. <see cref="JazminMaskedColumn.Shown"/> names the
    /// column with what its values show; <see cref="JazminMaskedColumn.Unmasked"/>, the column with its values in the
    /// rows that aren't masked.
    /// </summary>
    public IReadOnlyList<JazminMaskedColumn> Masked
    {
        get
        {
            if (_access is null) return [];
            int At(int position) => _visibleCols.Count(i => i < position);
            if (_access.IsOwner)
            {
                return OwnerMasks().Where(m => (int?)m["table"] == _tableIndex).OrderBy(m => (int)m["position"]!)
                    .Select(m => new JazminMaskedColumn((string)m["column"]!, TypeNames.Parse((string)m["type"]!), (string)m["group"]!, LockInfo((string)m["lock"]!),
                        (string?)m["shown"], (string?)m["unmasked"], At((int)m["position"]!), Masks.ShowFrom(m["show"]), RowsFilter(m["rows"]))).ToList();
            }
            return _access.MaskGroups.Where(g => (int?)g.Value.Column["table"] == _tableIndex).OrderBy(g => (int)g.Value.Column["position"]!)
                .Select(g => new JazminMaskedColumn((string)g.Value.Column["name"]!, TypeNames.Parse((string)g.Value.Column["type"]!), g.Key, LockInfo(g.Value.Lock),
                    (string?)g.Value.Column["shown"], (string?)g.Value.Column["unmasked"], At((int)g.Value.Column["position"]!))).ToList();
        }
    }

    /// <summary>A masked column's rows filter as the owner directory keeps it (JSON), or null for every row.</summary>
    private static JazminFilter? RowsFilter(JsonNode? rows)
    {
        if (rows is null) return null;
        using var doc = System.Text.Json.JsonDocument.Parse(rows.ToJsonString());
        return JazminFilter.FromJson(doc.RootElement);
    }

    /// <summary>
    /// The rows of <paramref name="filter"/> and <paramref name="options"/> with each masked column (spec 7.6.8) as one
    /// column, as viewers show it, for exports (<see cref="Formats.CsvFormat"/>, <see cref="Formats.JsonFormat"/>,
    /// <see cref="Formats.XmlFormat"/>; <see cref="Formats.JazminJsonStream"/> uses it): a row's value is its unmasked
    /// value when it has one, else its value when the column is unlocked and revealed, else what it shows (its shown
    /// column, or •••• when it has none). <paramref name="revealMasked"/> false shows what values show even when unlocked;
    /// <paramref name="revealOnly"/> reveals only those columns. A column that may hold what values show is text.
    /// <see cref="JazminQueryOptions.Select"/> names the columns as they come out. Without masked columns: the rows as found.
    /// </summary>
    public (IReadOnlyList<JazminColumn> Columns, IEnumerable<JazminRow> Rows) ExportView(JazminFilter? filter = null, JazminQueryOptions? options = null,
        bool revealMasked = true, IReadOnlyCollection<string>? revealOnly = null)
    {
        var masks = Masked;
        if (masks.Count == 0) return (Formats.JsonFormat.ColumnsOf(this, options), Find(filter, options));
        bool Revealed(JazminMaskedColumn m) => m.Lock.Unlocked && revealMasked && (revealOnly is null || revealOnly.Contains(m.Column));
        var apart = masks.SelectMany(m => new[] { m.Column, m.Shown, m.Unmasked }).OfType<string>().ToHashSet(StringComparer.Ordinal);
        JazminColumn Merged(JazminMaskedColumn m) => Revealed(m) && Columns.FirstOrDefault(c => c.Name == m.Column) is { } own
            ? own : new JazminColumn(m.Column, Revealed(m) ? m.Type : JazminType.String);
        var all = new List<JazminColumn>();
        for (var i = 0; i < Columns.Count; i++)
        {
            foreach (var m in masks) if (m.At == i) all.Add(Merged(m));
            if (!apart.Contains(Columns[i].Name)) all.Add(Columns[i]);
        }
        foreach (var m in masks) if (m.At >= Columns.Count) all.Add(Merged(m));
        var columns = options?.Select is { } select
            ? select.Select(name => all.FirstOrDefault(c => c.Name == name) ?? throw new JazminValidationException($"Unknown column '{name}'")).ToList()
            : all;
        if (options?.Select is { } named) SelectedOnce(named);
        var shown = masks.Where(m => columns.Any(c => c.Name == m.Column)).ToList();
        var read = columns.SelectMany(c => shown.FirstOrDefault(m => m.Column == c.Name) is { } m
            ? new[] { m.Lock.Unlocked ? m.Column : null, m.Shown, m.Unmasked }.OfType<string>() : [c.Name]).Distinct().ToList();
        var shape = new RowShape(columns, Enumerable.Range(0, columns.Count).ToArray());
        // Each column's mask and whether it is revealed, worked out once, not for every row.
        var maskOf = columns.Select(c => shown.FirstOrDefault(m => m.Column == c.Name)).ToArray();
        var revealedAt = maskOf.Select(m => m is not null && Revealed(m)).ToArray();
        var found = Find(filter, new JazminQueryOptions
        {
            Select = read, Offset = options?.Offset ?? 0, Limit = options?.Limit, Reverse = options?.Reverse ?? false,
            Progress = options?.Progress, CancellationToken = options?.CancellationToken ?? default,
        });
        return (columns, found.Select(row =>
        {
            var values = new object?[columns.Count];
            for (var i = 0; i < columns.Count; i++)
            {
                var m = maskOf[i];
                if (m is null)
                {
                    values[i] = row.TryGetValue(columns[i].Name, out var plain) ? plain : null;
                    continue;
                }
                var open = m.Unmasked is { } u && row.TryGetValue(u, out var o) ? o : null;
                var value = m.Lock.Unlocked && row.TryGetValue(m.Column, out var v) ? v : null;
                values[i] = open is not null ? (revealedAt[i] ? open : Formats.TextValues.ToText(m.Type, open)) // a row that isn't masked
                    : revealedAt[i] ? value
                    : m.Lock.Unlocked && value is null ? null // unlocked: an empty value is empty
                    : m.Shown is { } s ? (row.TryGetValue(s, out var t) ? t : null)
                    : "••••";
            }
            return new JazminRow(row.RowId, shape, values);
        }));
    }

    /// <summary>Internal: the owner directory's masked columns (owner key only), as it keeps them; else empty.</summary>
    internal List<JsonObject> OwnerMasks() => _access is { IsOwner: true } && OwnerDirectory()["masks"] is JsonArray masks
        ? masks.Select(m => m as JsonObject ?? throw new JazminFormatException("The owner directory's masked columns are malformed")).ToList()
        : [];

    /// <summary>A lock, from the file directories (stored files) or the key slot's masked columns (spec 7.6.8).</summary>
    private DirectoryLock? LockRecord(string id) => _fileLocks.GetValueOrDefault(id) ?? _access?.MaskLocks.GetValueOrDefault(id);

    private JazminLockInfo LockInfo(string id)
    {
        var l = LockRecord(id);
        if (l is null && OwnerLockStates()?.GetValueOrDefault(id) is { } owned) l = new DirectoryLock(id, owned.Kind, owned.Salt, owned.Iterations, [], owned.KeyService);
        // Where an online lock's unlock token comes from (spec 6.8.2): the lock's own key service, else the file's.
        var keyService = l is null || l.Kind == JazminLockKind.Password ? null : l.KeyService ?? (_fileKeyService ??= EmbeddedFiles.KeyServiceAddress(PackageJson?["keyService"]) ?? "");
        return new(id, l?.Kind, LockKeyOf(id) is not null, keyService is { Length: > 0 } ? keyService : null);
    }

    private string? _fileKeyService; // the package's key service, worked out once ("" when it has none)

    /// <summary>The key of a lock this reader has opened (or, for the owner, the owner directory's), else null.</summary>
    private byte[]? LockKeyOf(string id) => _access switch
    {
        null => null,
        { IsOwner: true } => OwnerLockStates()!.GetValueOrDefault(id)?.Key,
        _ => _access.Unlocked.GetValueOrDefault(id),
    };

    /// <summary>Internal: the owner directory's locks (owner key only), else null.</summary>
    internal Dictionary<string, LockState>? OwnerLockStates() =>
        _access is { IsOwner: true } ? _access.OwnerLocks ??= Jazmin.Locks.ReadOwner(OwnerDirectory()["locks"]) : null;

    /// <summary>
    /// Opens a lock of the stored files (spec 6.8.1) for as long as the file is open (with every table of this reader):
    /// the password for a password lock, the unlock token (jzf1-..., from the file owner's key service) for an online one,
    /// both for one of both kinds. Throws <see cref="JazminKeyException"/> when they are wrong.
    /// </summary>
    public void Unlock(string lockId, string? password = null, string? unlockToken = null)
    {
        FileIndex();
        var l = LockRecord(lockId);
        // The owner key sees every lock of the file, also one that only masked columns use: all are open to it.
        if (l is null && OwnerLockStates()?.GetValueOrDefault(lockId) is { } owned) l = new DirectoryLock(lockId, owned.Kind, owned.Salt, owned.Iterations, [], owned.KeyService);
        if (l is null) throw new JazminValidationException($"No lock '{lockId}' is visible with this key");
        if ((Jazmin.Locks.NeedsPassword(l.Kind) && password is null) || (Jazmin.Locks.NeedsSecret(l.Kind) && unlockToken is null))
            throw new JazminValidationException($"Lock '{lockId}' needs {Jazmin.Locks.Needs(l.Kind)}");
        if (LockKeyOf(lockId) is not null) return;
        Jazmin.Locks.CheckIterations(lockId, l.Kind, l.Iterations);
        var secret = Jazmin.Locks.NeedsSecret(l.Kind) ? Jazmin.Locks.ParseToken(unlockToken!) : null;
        var key = Jazmin.Locks.LockKey(lockId, l.Kind, l.Salt, l.Iterations, password, secret);
        // Checked by opening what it seals: a stored file's key, or a masked column group's secret (spec 7.6.8).
        var masked = _access!.MaskGroups.Where(g => g.Value.Lock == lockId).ToList();
        var (contentId, sealedKey) = l.Keys.FirstOrDefault();
        if (sealedKey is null && masked.Count == 0) throw new JazminFormatException($"Lock '{lockId}' has no sealed keys");
        var opened = new Dictionary<string, byte[]>(StringComparer.Ordinal);
        try
        {
            if (sealedKey is not null) Jazmin.Locks.Open(key, lockId, int.Parse(contentId, System.Globalization.CultureInfo.InvariantCulture), Convert.FromBase64String(sealedKey));
            foreach (var (group, entry) in masked) opened[group] = Masks.OpenGroup(key, lockId, group, entry.Sealed);
        }
        catch (Exception e) when (e is JazminKeyException or FormatException or OverflowException)
        {
            var what = l.Kind switch { JazminLockKind.Password => "password", JazminLockKind.Online => "unlock token", _ => "password or unlock token" };
            throw new JazminKeyException($"Wrong {what} for lock '{lockId}'");
        }
        _access.Unlocked[lockId] = key;
        if (opened.Count == 0) return;
        // The masked columns become columns the key sees, in every reader of the file's tables.
        foreach (var (group, groupSecret) in opened) _access.ColumnSecrets[group] = groupSecret;
        foreach (var reader in _access.Readers.ToList()) reader.Reopen();
    }

    private StoredContent FileContent(string path)
    {
        var (entries, contents, _) = FileIndex();
        if (!entries.TryGetValue(path, out var entry)) throw new JazminValidationException($"No file '{path}' is visible with this key");
        return contents[entry.Content];
    }

    /// <summary>A stored content's key: from its directory, or (locked) unsealed with its lock's key; throws while locked.</summary>
    private byte[]? ContentKey(StoredContent content, string path)
    {
        if (content.Lock is not { } lockId)
        {
            if (content.Key is null && (_keys is not null || _access is not null)) throw new JazminFormatException($"Embedded content {content.Id} has no key in an encrypted file");
            return content.Key;
        }
        if (_contentKeys.TryGetValue(content.Id, out var known)) return known;
        if (!_fileLocks.TryGetValue(lockId, out var l))
        {
            // Libraries before 1.7 don't check writer features: one that appended to the file wrote it without its locks.
            throw new JazminFormatException($"File '{path}' names lock '{lockId}', which the file no longer has: its key is lost "
                + "(a JAZMIN library older than 1.7 may have appended to the file)");
        }
        var lockKey = LockKeyOf(lockId)
            ?? throw new JazminFileLockedException($"File '{path}' is locked (lock '{lockId}'): unlock it with {Jazmin.Locks.Needs(l.Kind)}", path, lockId, l.Kind);
        if (!l.Keys.TryGetValue(content.Id.ToString(System.Globalization.CultureInfo.InvariantCulture), out var sealedKey))
            throw new JazminFormatException($"Embedded content {content.Id} has no key for lock '{lockId}'");
        return _contentKeys[content.Id] = Jazmin.Locks.Open(lockKey, lockId, content.Id, Convert.FromBase64String(sealedKey));
    }

    internal byte[] FileBlock(StoredContent content, int b, byte[]? contentKey)
    {
        var block = content.Blocks[b];
        var sectionId = $"file/{content.Id}/{b}";
        var key = contentKey is null ? null : Crypto.Hkdf(contentKey, _salt, $"JAZMIN/1/{sectionId}");
        var bytes = ReadSection(new SectionRef(block.Offset, block.Length, block.Digest is null ? null : Convert.FromBase64String(block.Digest)), sectionId, key);
        if (bytes.Length != Math.Min(content.BlockSize, content.Size - (long)b * content.BlockSize))
            throw new JazminFormatException($"Section '{sectionId}' has the wrong length for its embedded file");
        return bytes;
    }

    /// <summary>Reads a whole embedded file (checked against its SHA-256).</summary>
    public byte[] ReadFile(string path)
    {
        var content = FileContent(path);
        var key = ContentKey(content, path);
        if (content.Size > Array.MaxLength) throw new JazminValidationException($"File '{path}' is too large to read into one array - use OpenFile");
        var bytes = new byte[content.Size];
        for (var b = 0; b < content.Blocks.Count; b++) FileBlock(content, b, key).CopyTo(bytes, (long)b * content.BlockSize);
        if (Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant() != content.Sha256)
            throw new JazminFormatException($"File '{path}' does not match its SHA-256");
        return bytes;
    }

    /// <summary>Reads bytes [start, end) of an embedded file, decoding only the blocks involved.</summary>
    public byte[] ReadFileRange(string path, long start, long? end = null)
    {
        var content = FileContent(path);
        var key = ContentKey(content, path);
        var stop = Math.Min(end ?? content.Size, content.Size);
        if (start < 0 || start > stop) throw new JazminValidationException("Invalid file range");
        var result = new byte[stop - start];
        for (var b = (int)(start / content.BlockSize); (long)b * content.BlockSize < stop; b++)
        {
            var block = FileBlock(content, b, key);
            var blockStart = (long)b * content.BlockSize;
            var from = (int)Math.Max(0, start - blockStart);
            var to = (int)Math.Min(block.Length, stop - blockStart);
            block.AsSpan(from, to - from).CopyTo(result.AsSpan((int)(blockStart + from - start)));
        }
        return result;
    }

    /// <summary>
    /// Opens an embedded file as a read-only, seekable stream that decodes one block at a time. Each block is
    /// verified as it is read (authenticated encryption or signed digest); <see cref="ReadFile"/> also checks the SHA-256.
    /// </summary>
    public Stream OpenFile(string path)
    {
        var content = FileContent(path);
        return new EmbeddedFileStream(this, content, ContentKey(content, path));
    }

    /// <summary>Internal: what update/append need to carry the files over (owner / single key only).</summary>
    internal FileState? FileState()
    {
        if (_header.Files is not { } member) return null;
        var (entries, contents, shapes) = FileIndex();
        // The owner's locked contents with their keys, which the writer seals again (spec 6.8.1). One whose lock is lost
        // keeps none: an append refuses it, a rewrite can remove it.
        var ownerLocks = OwnerLockStates();
        Dictionary<int, string>? paths = null;
        StoredContent Carried(StoredContent c)
        {
            if (ownerLocks is null || c.Lock is not { } lockId || !_fileLocks.ContainsKey(lockId) || !ownerLocks.ContainsKey(lockId)) return c;
            paths ??= entries.Values.GroupBy(e => e.Content).ToDictionary(g => g.Key, g => g.First().Path);
            return new StoredContent { Id = c.Id, Size = c.Size, Sha256 = c.Sha256, BlockSize = c.BlockSize, Key = ContentKey(c, paths[c.Id]), Lock = lockId, Blocks = c.Blocks };
        }
        return new FileState(entries.Values.Select(e => e with { Groups = e.Groups ?? [EmbeddedFiles.Everyone] }).ToList(), contents.Values.Select(Carried).ToList(),
            member.NextContent, PackageJson, shapes.Values.Select(s => s.Groups.Count > 0 ? s : s with { Groups = [EmbeddedFiles.Everyone] }).ToList(),
            ownerLocks?.Values.ToList() ?? []);
    }

    // ---- file properties -------------------------------------------------------------------------

    /// <summary>A copy of the user metadata.</summary>
    public JsonObject Metadata => (JsonObject)_metadata.DeepClone();

    /// <summary>The links the file declares between its tables (metadata <c>jazmin.links</c>).</summary>
    public IReadOnlyList<JazminLink> Links => Jazmin.Links.Read(_metadata);

    /// <summary>
    /// Each declared link checked against the rows this key sees: rows whose link finds nothing, and target keys that
    /// repeat. Reads only the link columns; tables sorted by their link columns are walked side by side.
    /// <paramref name="links"/>: other links to check instead (for example ones not saved yet); null checks the file's.
    /// </summary>
    public IReadOnlyList<JazminLinkCheck> CheckLinks(int limit = 10, IReadOnlyList<JazminLink>? links = null) => Jazmin.Links.Check(this, links ?? Links, limit);

    /// <summary>Rows visible to this reader (excluding deleted rows, and rows an access key may not see).</summary>
    public long RowCount =>
        (_access is null or { IsOwner: true } ? _table.RowCount : _visibleChunks.Sum(i => (long)_rowCount[i])) - DeletedRowCount;

    /// <summary>Live rows in the file that this key may not see.</summary>
    public long HiddenRowCount => _table.RowCount - _deleted.Length - RowCount;

    /// <summary>Rows deleted by appends and not yet removed by compaction (only those visible to this key).</summary>
    public long DeletedRowCount => _access is null or { IsOwner: true }
        ? _deleted.Length
        : _deletedVisible ??= _deleted.LongCount(id => ChunkOrdinalFor(id) >= 0);

    /// <summary>Number of appends since the file was last written in full (compaction resets it to 0).</summary>
    public int AppendCount => _header.AppendCount;

    /// <summary>The file's id (hex), as <see cref="JazminFile.Inspect"/> gives it. A rewrite (Update, Compact) gives the file a new one.</summary>
    public string FileId => Convert.ToHexString(_fileId).ToLowerInvariant();

    /// <summary>
    /// When the file was last written: its last append or, without one, when it was created. It comes from the writer's
    /// clock, so it is what the writer claims, not when the file reached you.
    /// </summary>
    public DateTimeOffset WrittenAt => DateTimeOffset.FromUnixTimeMilliseconds(_header.Modified != 0 ? _header.Modified : _header.Created);

    /// <summary>
    /// The reader features the file needs (spec 3.2), such as <c>index-deltas</c> (compact indexes) or
    /// <c>nested-columns</c>: a reader that doesn't know one refuses the file. Empty for files every 1.x release reads.
    /// </summary>
    public IReadOnlyList<string> ReaderFeatures => _header.ReaderFeatures.ToList();

    /// <summary>
    /// The writer features of the file (spec 12), such as "file-locks": a library that doesn't know one refuses to modify
    /// the file (Append, Update, Compact), and still reads it.
    /// </summary>
    public IReadOnlyList<string> WriterFeatures => _header.WriterFeatures.ToList();

    /// <summary>Refuses a file with a writer feature this library does not support (spec 12): called before modifying it.</summary>
    internal void CheckWriterFeatures()
    {
        foreach (var feature in _header.WriterFeatures)
            if (!FormatConstants.SupportedWriterFeatures.Contains(feature) && !FormatConstants.SupportedReaderFeatures.Contains(feature))
                throw new JazminFormatException($"This file needs the writer feature '{feature}' to be modified, which this JAZMIN library does not support");
    }

    /// <summary>
    /// The submission key (spec 7.8): lock the files you send back to the owner with it, such as records captured
    /// offline. Only an access key that opened this file has it (with its unlock token, for an online grant); the owner
    /// derives anyone's with <see cref="JazminKey.SubmissionKey(string)"/>. Null for the owner, and for files written
    /// before submission keys existed, until the owner's next rewrite or compaction adds them.
    /// </summary>
    public JazminKey? SubmissionKey => _access?.Submission is { } bytes ? new JazminKey(bytes) : null;

    /// <summary>True when the end of the file held an interrupted append, and the previous version was used.</summary>
    public bool Recovered { get; private set; }

    public int ChunkCount => _table.ChunkCount;

    public bool IsEncrypted => _keys is not null || _access is not null;

    /// <summary>PBKDF2 iterations of a password-protected file, otherwise null.</summary>
    public int? KdfIterations { get; private set; }

    /// <summary>Columns the writer declared the rows to be ordered by (null if none): the order's leading plain keys, those every reader relies on.</summary>
    public IReadOnlyList<string>? SortedBy => _table.SortedBy.Count > 0 ? _table.SortedBy : null;

    /// <summary>
    /// The table's whole order when a key compares text another way (1.7, spec 6.7); else null (the order is SortedBy).
    /// </summary>
    public IReadOnlyList<JazminSortKey>? Sort => _table.Sort.Count > 0 ? _table.Sort : null;

    /// <summary>The table's whole order: Sort, or SortedBy as plain keys (null: none).</summary>
    internal IReadOnlyList<JazminSortKey>? Order => Sort ?? SortedBy?.Select(n => new JazminSortKey(n)).ToList();

    /// <summary>Index refs this reader may use: the table's, or (access-controlled files, owner only) the owner catalog's.</summary>
    private List<IndexRef> IndexList()
    {
        if (_indexRefs is not null) return _indexRefs;
        if (_access is null) _indexRefs = _table.Indexes;
        else if (!_access.IsOwner) _indexRefs = new List<IndexRef>(); // indexes reveal every partition's values
        else
        {
            _indexRefs = OwnerCatalog().FirstOrDefault(t => t.Table == _tableIndex)?.Indexes ?? new List<IndexRef>();
        }
        return _indexRefs;
    }

    /// <summary>Owner only: the indexes and chunk maps of every table (spec 7.6.5), read once.</summary>
    private List<OwnerTable> OwnerCatalog()
    {
        if (_ownerCatalog is not null) return _ownerCatalog;
        const string sectionId = "owner/catalog";
        var at = _header.Access?.OwnerCatalog ?? throw new JazminFormatException("Owner catalog is missing");
        return _ownerCatalog = Catalog.DecodeOwnerCatalog(ReadSection(at, sectionId, AccessCrypto.SectionKey(_access!.Secrets!.Owner, _salt, sectionId)));
    }

    /// <summary>A table's chunk map, with each chunk's first row id.</summary>
    private sealed record MapInfo(long[] RowStarts, List<long> RowCounts, List<long> PartitionOf, List<string> Partitions);

    /// <summary>
    /// Owner: this table's chunk map (spec 7.6.5), or null when the file has none or it does not cover the table's
    /// chunks. It only says where to look: the chunk directories, read after it, are checked against it.
    /// </summary>
    private MapInfo? ChunkMapInfo()
    {
        if (_mapLooked) return _map;
        _mapLooked = true;
        var parts = ChunkMapParts();
        var map = parts is null ? null : parts.Value.Appended is null ? parts.Value.Base : Catalog.JoinChunkMaps(parts.Value.Base, parts.Value.Appended);
        var n = _table.ChunkCount;
        if (map is null || map.RowCounts.Count != n || map.PartitionOf.Count != n || map.PartitionOf.Any(p => p >= map.Partitions.Count)) return null;
        var rowStarts = new long[n];
        long total = 0;
        for (var o = 0; o < n; o++)
        {
            rowStarts[o] = total;
            total += map.RowCounts[o];
        }
        if (total != _table.RowCount) return null;
        return _map = new MapInfo(rowStarts, map.RowCounts, map.PartitionOf, map.Partitions);
    }

    /// <summary>Owner: this table's chunk map sections (spec 7.6.5), read, or null when it has none.</summary>
    private (ChunkMap Base, SectionRef BaseRef, ChunkMap? Appended)? ChunkMapParts()
    {
        var entry = OwnerCatalog().FirstOrDefault(t => t.Table == _tableIndex);
        if (entry?.ChunkMap is not { } baseRef) return null;
        ChunkMap Read(SectionRef at, string sectionId) =>
            Catalog.DecodeChunkMap(ReadSection(at, sectionId, AccessCrypto.SectionKey(_access!.Secrets!.Owner, _salt, sectionId)));
        var baseMap = Read(baseRef, $"{_tableIndex}/chunkmap");
        // The appended chunks' section is named after the append that wrote it.
        var appended = entry.ChunkMapAppended is { } at ? Read(at, $"{_tableIndex}/chunkmap/{entry.ChunkMapSegment}") : null;
        return (baseMap, baseRef, appended);
    }

    /// <summary>Owner, appending: the chunk map so far, or null when the file has none.</summary>
    private ChunkMapState? ChunkMapStateOf()
    {
        if (ChunkMapParts() is not { } parts) return null;
        return new ChunkMapState(parts.BaseRef, parts.Appended, parts.Base.RowCounts.Count + (parts.Appended?.RowCounts.Count ?? 0));
    }

    /// <summary>
    /// Owner: loads only the partitions the chunk map puts these rows in, and checks their chunk directories agree with
    /// it. False when there is no map or a row is not in it, or the directories disagree: the caller then loads every
    /// partition.
    /// </summary>
    private bool LoadPartitionsOf(IEnumerable<long> rowIds)
    {
        if (ChunkMapInfo() is not { } map || map.RowStarts.Length == 0) return false;
        var ordinals = new HashSet<int>();
        foreach (var rowId in rowIds)
        {
            int lo = 0, hi = map.RowStarts.Length - 1;
            while (lo < hi)
            {
                var mid = (lo + hi + 1) >>> 1;
                if (map.RowStarts[mid] <= rowId) lo = mid;
                else hi = mid - 1;
            }
            if (rowId < map.RowStarts[lo] || rowId >= map.RowStarts[lo] + map.RowCounts[lo]) return false;
            ordinals.Add(lo);
        }
        EnsurePartitions(ordinals.Select(o => map.Partitions[(int)map.PartitionOf[o]]).Distinct(StringComparer.Ordinal).ToList());
        return ordinals.All(o => _loaded[o] && _rowStart[o] == map.RowStarts[o] && _rowCount[o] == map.RowCounts[o]);
    }

    /// <summary>Indexes this reader may use (none for access keys: indexes reveal every partition's values).</summary>
    public IReadOnlyList<(string Column, JazminIndexKind Kind)> Indexes =>
        IndexList().Select(i => (i.Column, Kind: TypeNames.ParseIndex(i.Kind)))
            .Where(i => i.Kind is not null)
            .Select(i => (i.Column, i.Kind!.Value)).Distinct().ToList(); // appended files have one segment per append

    /// <summary>Access-control details, or null for ordinary files. Grants are listed for the owner only.</summary>
    public JazminAccessInfo? Access
    {
        get
        {
            if (_access is null) return null;
            var partitionBy = _table.PartitionBy.Length > 0 ? _table.PartitionBy : null;
            var columnGroups = _groups.Select(g => g.Name).ToList();
            if (!_access.IsOwner)
            {
                var (edit, lost, _) = Changes.EditLimitFrom(_access.EditLimit, LimitsFile);
                return new JazminAccessInfo(false, partitionBy, columnGroups, _access.PartitionNames.Values.ToList(), _groups.Where(g => g.Visible).Select(g => g.Name).ToList(), null)
                {
                    KeyId = Convert.ToHexString(OwnerSigning.SlotId(_access.KeySecret)).ToLowerInvariant(),
                    Online = _access.Online,
                    Expires = _access.Expires,
                    Edit = edit,
                    EditLost = lost,
                };
            }
            // The owner's view never changes while the file is open: built once (each grant's key is parsed for its id, which
            // costs most of it), so readers such as ApplyChanges that look at it several times don't pay again.
            if (_ownerAccess is not null) return _ownerAccess;
            var limitsFile = LimitsFile;
            var directory = OwnerDirectory();
            return _ownerAccess = new JazminAccessInfo(true, partitionBy, columnGroups,
                directory["partitions"]!.AsArray().Select(n => (string)n!).ToList(),
                columnGroups,
                directory["grants"]!.AsArray().Select(g =>
                {
                    var (edit, lost, unreadable) = Changes.EditLimitFrom(g!["edit"], limitsFile);
                    return new JazminGrantInfo(JazminAccessKey.FromOwnerDirectory((string)g["key"]!).Id, ListOrAll(g["rows"]), GrantColumns(g), (string?)g["label"])
                    {
                        Mode = (string?)g["mode"] == "online" ? JazminGrantMode.Online : JazminGrantMode.Offline,
                        Expires = g["expires"] is { } e ? DateTimeOffset.Parse((string)e!, CultureInfo.InvariantCulture) : null,
                        Files = g["files"] is null ? [] : ListOrAll(g["files"]),
                        Edit = edit,
                        EditLost = lost,
                        EditUnreadable = unreadable,
                    };
                }).ToList())
            {
                GroupColumns = _groups.ToDictionary(g => g.Name, g => (IReadOnlyList<string>)g.Cols.Select(i => _allColumns[i].Name).ToList()),
            };
        }
    }

    private JazminAccessInfo? _ownerAccess; // the owner's Access, once built

    /// <summary>Owner only: grants including access keys, used by <see cref="JazminFile.Update"/> to re-issue them.</summary>
    internal JsonArray? OwnerGrants => _access is { IsOwner: true } ? OwnerDirectory()["grants"]!.AsArray() : null;

    /// <summary>Owner only: the partition column and the restricted column groups with their column names (for rewrites).</summary>
    internal (string? PartitionBy, List<(string Name, List<string> Columns)> ColumnGroups) AccessLayout =>
        (_table.PartitionBy.Length > 0 ? _table.PartitionBy : null,
            _groups.Select(g => (g.Name, g.Cols.Select(i => _allColumns[i].Name).ToList())).ToList());

    internal static IReadOnlyList<string>? ListOrAll(JsonNode? node) =>
        node is JsonArray array ? array.Select(n => (string)n!).ToList() : null; // "*" (or missing) means all

    /// <summary>
    /// An owner directory grant's column groups (null: all): masked groups are listed apart, and a grant of every group
    /// says so (spec 7.6.8).
    /// </summary>
    internal static IReadOnlyList<string>? GrantColumns(JsonNode grant) =>
        (bool?)grant["allColumns"] == true ? null
        : grant["maskedColumns"] is JsonArray masked && ListOrAll(grant["columns"]) is { } columns ? [.. columns, .. masked.Select(n => (string)n!)]
        : ListOrAll(grant["columns"]);

    // ---- chunks ----------------------------------------------------------------------------------

    [ThreadStatic]
    private static StringPool? _workerStrings; // string pools are per thread when chunks decode in parallel

    /// <summary>Reads a section's bytes into a rented buffer.</summary>
    private (byte[] Buffer, int Length) ReadRawPooled(SectionRef at)
    {
        if (at.Offset < 0 || at.Length < 0 || at.Offset + at.Length > _stream.Length) throw new JazminFormatException("Unexpected end of file");
        var section = System.Buffers.ArrayPool<byte>.Shared.Rent(Math.Max(at.Length, 1));
        try
        {
            lock (_io)
            {
                _stream.Position = at.Offset;
                _stream.ReadExactly(section, 0, at.Length);
            }
            return (section, at.Length);
        }
        catch
        {
            System.Buffers.ArrayPool<byte>.Shared.Return(section);
            throw;
        }
    }

    /// <summary>
    /// Decodes the columns of these chunks (files that are not access-controlled: one part per chunk), up to
    /// <see cref="JazminReadOptions.MaxDegreeOfParallelism"/> ahead on worker threads: the file is read in order here,
    /// while decryption, decompression and decoding run in parallel.
    /// </summary>
    private IEnumerable<DecodedChunk> DecodeAhead(IEnumerable<int> ordinals, JazminType[] types, bool[]? wanted, bool rampUp = false, ChunkFilter? filter = null,
        JazminColumn[]? schema = null)
    {
        var columns = schema ?? _allColumns; // nested columns may be trimmed to the fields a query reads
        var (fileId, keys, group, plainFile) = (_fileId, _keys, _groups[0].Name, !IsEncrypted);
        var decodedColumns = wanted is null ? types.Length : wanted.Count(w => w);
        DecodedChunk Decode(int ordinal, byte[] section, int length, StringPool? strings)
        {
            var sectionId = FormatConstants.ChunkSectionId(_tableIndex, ordinal, group);
            try
            {
                RefuseBrotli(section.AsSpan(0, length), sectionId);
                var (raw, rawLength) = SectionCodec.DecodePooled(section, length, keys?.SectionKey(FormatConstants.KeyringData, sectionId), fileId, sectionId, plainFile);
                try
                {
                    var pool = strings ?? (_workerStrings ??= new StringPool());
                    return filter is null
                        ? new DecodedChunk(ordinal, Columnar.DecodeTyped(raw, rawLength, types, _rowCount[ordinal], ordinal, wanted, pool, schema: columns), null, decodedColumns)
                        : filter.Decode(raw, rawLength, types, _rowCount[ordinal], ordinal, pool, columns);
                }
                finally
                {
                    System.Buffers.ArrayPool<byte>.Shared.Return(raw); // decoded columns hold copies, not views
                }
            }
            finally
            {
                System.Buffers.ArrayPool<byte>.Shared.Return(section);
            }
        }

        // Memory first: about 128 decoded columns in flight (Speed: 1,024). Narrow queries read far ahead; full reads
        // of wide files (where read-ahead gains little) stay sequential unless speed was asked for.
        DecodedChunk Counted(DecodedChunk chunk)
        {
            if (_cost is not null) _cost.ColumnsDecoded += chunk.Decoded; // here: the thread that iterates
            return chunk;
        }
        var ahead = Math.Clamp(_columnsInFlight / Math.Max(1, decodedColumns), 1, _readAhead);
        (byte[] Section, int Length) ReadChunk(int ordinal)
        {
            var at = Part(ordinal, 0);
            var read = ReadRawPooled(at);
            if (_cost is not null)
            {
                _cost.BytesRead += at.Length;
                _cost.ChunksRead++;
            }
            return read;
        }
        // One chunk (a lookup, or the first chunk of a scan): decoded here, without a task to hand it to.
        if (ahead <= 1 || ordinals.TryGetNonEnumeratedCount(out var count) && count <= 1)
        {
            foreach (var ordinal in ordinals)
            {
                var (section, length) = ReadChunk(ordinal);
                yield return Counted(Decode(ordinal, section, length, _strings));
            }
            yield break;
        }

        var queue = new Queue<(int Ordinal, Task<DecodedChunk> Work)>();
        using var next = ordinals.GetEnumerator();
        var window = rampUp ? 1 : ahead; // rampUp: read ahead 1, 2, 4... chunks, so a query that stops early reads little more
        try
        {
            while (true)
            {
                while (queue.Count < window && next.MoveNext())
                {
                    var ordinal = next.Current;
                    var (section, length) = ReadChunk(ordinal);
                    queue.Enqueue((ordinal, Task.Run(() => Decode(ordinal, section, length, null))));
                }
                if (queue.Count == 0) yield break;
                var (_, work) = queue.Dequeue();
                window = Math.Min(window * 2, ahead);
                yield return Counted(work.GetAwaiter().GetResult());
            }
        }
        finally
        {
            foreach (var (_, work) in queue)
            {
                try
                {
                    work.Wait(); // stopped early: let workers finish (they return their buffers)
                }
                catch (AggregateException)
                {
                    // the scan was abandoned
                }
            }
        }
    }

    /// <summary>
    /// A decoded chunk: with a scan's filter, the rows that match it (null: not checked), and the number of columns
    /// decoded (for the query cost).
    /// </summary>
    private readonly record struct DecodedChunk(int Ordinal, DecodedColumn?[] Columns, bool[]? Matches, int Decoded)
    {
        public void Deconstruct(out int ordinal, out DecodedColumn?[] columns) => (ordinal, columns) = (Ordinal, Columns);
    }

    /// <summary>
    /// A scan's filter, checked as each chunk is decoded (on the worker that decodes it): the filter's columns first, then
    /// the other wanted columns only when rows match, and of those only the matching rows' text, decimal, json and binary
    /// values. A selective scan makes few values it would throw away. With index candidates, only their rows are checked.
    /// </summary>
    private sealed class ChunkFilter
    {
        private readonly BoundFilter _plan;
        private readonly int[] _planColumns;
        private readonly bool[] _filterColumns;
        private readonly bool[]? _rest;
        private readonly int _restCount;
        private readonly long[]? _rowIds;
        private readonly Dictionary<int, (int From, int To)>? _runs;
        private readonly long[] _rowStart;

        public ChunkFilter(BoundFilter plan, bool[] wanted, long[]? rowIds, Dictionary<int, (int From, int To)>? runs, long[] rowStart)
        {
            var used = new HashSet<int>();
            CollectColumns(plan, used);
            _plan = plan;
            _planColumns = [.. used];
            _filterColumns = new bool[wanted.Length];
            foreach (var c in used) _filterColumns[c] = true;
            _rest = new bool[wanted.Length];
            for (var c = 0; c < wanted.Length; c++)
                if (wanted[c] && !_filterColumns[c]) (_rest[c], _restCount) = (true, _restCount + 1);
            if (_restCount == 0) _rest = null;
            (_rowIds, _runs, _rowStart) = (rowIds, runs, rowStart);
        }

        public DecodedChunk Decode(byte[] raw, int rawLength, JazminType[] types, int rowCount, int ordinal, StringPool strings, IReadOnlyList<JazminColumn> schema)
        {
            // With index candidates, the filter's columns are read only as far as the last candidate.
            bool[]? candidates = null;
            if (_rowIds is not null && _runs!.TryGetValue(ordinal, out var candidateRun))
            {
                candidates = new bool[rowCount];
                for (var k = candidateRun.From; k < candidateRun.To; k++) candidates[(int)(_rowIds[k] - _rowStart[ordinal])] = true;
            }
            var columns = Columnar.DecodeTyped(raw, rawLength, types, rowCount, ordinal, _filterColumns, strings, candidates, schema: schema);
            var matches = new bool[rowCount];
            var any = false;
            void Check(int r)
            {
                if (FilterEngine.Evaluate(_plan, columns, r)) any = matches[r] = true;
            }
            if (_rowIds is null)
            {
                for (var r = 0; r < rowCount; r++) Check(r);
            }
            else if (_runs!.TryGetValue(ordinal, out var run))
            {
                for (var k = run.From; k < run.To; k++) Check((int)(_rowIds[k] - _rowStart[ordinal]));
            }
            if (!any || _rest is null) return new DecodedChunk(ordinal, columns, matches, _planColumns.Length);
            var rest = Columnar.DecodeTyped(raw, rawLength, types, rowCount, ordinal, _rest, strings, matches, schema: schema);
            for (var c = 0; c < rest.Length; c++)
                if (rest[c] is { } column) columns[c] = column;
            return new DecodedChunk(ordinal, columns, matches, _planColumns.Length + _restCount);
        }
    }

    /// <summary>Whether a chunk decoded with the columns <paramref name="have"/> (null: all) holds every column <paramref name="need"/> asks for.</summary>
    private static bool DecodedAll(bool[]? have, bool[]? need)
    {
        if (have is null) return true;
        if (need is null) return false;
        for (var c = 0; c < need.Length; c++)
            if (need[c] && !have[c]) return false;
        return true;
    }

    /// <summary>
    /// A chunk's rows as arrays by column position; deleted rows are null. <paramref name="wanted"/> (by column position)
    /// limits the columns decoded - the others stay null - and a column group none of whose columns is wanted is not
    /// read at all.
    /// </summary>
    private object?[][] ChunkRows(int ordinal, bool[]? wanted = null)
    {
        if (_cachedOrdinal == ordinal && DecodedAll(_cachedWanted, wanted)) return _cachedRows!;
        var width = _allColumns.Length;
        var rowCount = _rowCount[ordinal];
        object?[][]? rows = null; // made after a part is decoded: Columnar checks the directory's row count against the part's size
        object?[][] NewRows()
        {
            var made = new object?[rowCount][];
            for (var r = 0; r < made.Length; r++) made[r] = new object?[width];
            return made;
        }
        var partitionSecret = _access is null ? null : PartitionSecret(_chunkPartition[ordinal]!) ?? throw new JazminKeyException($"Chunk {ordinal} is not visible with this key");
        for (var g = 0; g < _groups.Length; g++)
        {
            var group = _groups[g];
            if (!group.Visible) continue; // column group not granted: its columns stay hidden
            var groupWanted = wanted is null ? null : Array.ConvertAll(group.Cols, c => wanted[c]);
            if (groupWanted is not null && !groupWanted.Contains(true)) continue; // none of its columns is needed: not read
            var sectionId = FormatConstants.ChunkSectionId(_tableIndex, ordinal, group.Name);
            var key = _access is not null
                ? AccessCrypto.PartKey(partitionSecret!, ColumnSecret(group.Name)!, _salt, sectionId)
                : _keys?.SectionKey(FormatConstants.KeyringData, sectionId);
            var decoded = Columnar.Decode(ReadSection(Part(ordinal, g), sectionId, key), group.Cols.Select(c => _types[c]).ToArray(), rowCount, ordinal, groupWanted, _strings,
                group.Cols.Select(c => _allColumns[c]).ToArray());
            if (_cost is not null) _cost.ColumnsDecoded += groupWanted?.Count(w => w) ?? group.Cols.Length;
            rows ??= NewRows();
            for (var j = 0; j < group.Cols.Length; j++)
            {
                if (decoded[j] is not { } values) continue; // not wanted
                var col = group.Cols[j];
                for (var r = 0; r < rowCount; r++) rows[r][col] = values[r];
            }
        }
        rows ??= NewRows();
        // Deleted rows become null and are skipped by every read path.
        var start = _rowStart[ordinal];
        var first = Array.BinarySearch(_deleted, start);
        for (var i = first >= 0 ? first : ~first; i < _deleted.Length && _deleted[i] < start + rows.Length; i++)
            rows[_deleted[i] - start] = null!;
        _cachedOrdinal = ordinal;
        _cachedRows = rows;
        _cachedWanted = wanted;
        if (_cost is not null) _cost.ChunksRead++;
        return rows;
    }

    /// <summary>
    /// Fast path for reading every row into objects: decodes only the columns the type maps (with read-ahead) and
    /// builds each instance from the typed column arrays. Only for files without access control; null otherwise.
    /// </summary>
    internal IEnumerable<object>? DirectColumnRows(
        Func<IReadOnlyList<JazminColumn>, (Func<DecodedColumn?[], int, JazminSerializerSettings?, object> Read, bool[] Wanted)?> readerFor,
        JazminSerializerSettings? settings)
    {
        if (_access is not null) return null;
        return readerFor(_allColumns) is { } reader ? DirectColumnRowsIterator(reader.Read, reader.Wanted, settings) : null;
    }

    private IEnumerable<object> DirectColumnRowsIterator(Func<DecodedColumn?[], int, JazminSerializerSettings?, object> read, bool[] wanted,
        JazminSerializerSettings? settings)
    {
        EnsureAllChunks();
        var deleted = 0;
        foreach (var (ordinal, columns) in DecodeAhead(_visibleChunks, _types, wanted))
        {
            for (var r = 0; r < _rowCount[ordinal]; r++)
            {
                var rowId = _rowStart[ordinal] + r;
                while (deleted < _deleted.Length && _deleted[deleted] < rowId) deleted++;
                if (deleted < _deleted.Length && _deleted[deleted] == rowId) continue; // removed by an append
                yield return read(columns, r, settings);
            }
        }
    }

    // ---- indexes ---------------------------------------------------------------------------------

    private object? LoadIndex(string column, string kind)
    {
        var cacheKey = $"{column}/{kind}";
        if (_indexes.TryGetValue(cacheKey, out var cached)) return cached;
        object? index = null;
        // On the leading SortedBy column, chunk statistics already locate matches exactly, so loading the (large)
        // index would only cost time.
        var leadingSort = kind == "sorted" && _table.SortedBy.Count > 0 && _table.SortedBy[0] == column;
        var infos = leadingSort ? new List<IndexRef>() : IndexList().Where(i => i.Column == column && i.Kind == kind).ToList();
        if (infos.Count > 0)
        {
            var type = _allColumns.First(c => c.Name == column).Type;
            byte[] Read(string sectionId, SectionRef at)
            {
                if (_cost is not null) _cost.IndexPagesRead++;
                return ReadSection(at, sectionId, CatalogKey(sectionId, _access?.Secrets?.Owner, FormatConstants.KeyringIndex));
            }
            static IIndex Combine(List<IIndex> parts) => parts.Count == 1 ? parts[0] : new CompositeIndex(parts);
            // One segment for the original rows plus one per append.
            if (kind == "sorted")
            {
                // Only the directory is read now; pages are read (and a few kept) as lookups need them.
                index = Combine(infos.Select(info =>
                {
                    var baseId = FormatConstants.IndexSectionId(_tableIndex, column, kind, info.Segment);
                    return (IIndex)new PagedSortedIndex(Catalog.DecodeIndexDirectory(Read(baseId, info.Section)), type, (part, page) => Read($"{baseId}/{part}", page),
                        CompactIndexes);
                }).ToList());
            }
            else
            {
                // Read only when a lookup is made: until then the planner knows its size, and may prefer a scan.
                index = new LazyTrigramIndex(infos.Sum(info => (long)info.Section.Length), () => infos.Select(info =>
                {
                    var sectionId = FormatConstants.IndexSectionId(_tableIndex, column, kind, info.Segment);
                    if (_cost is not null) _cost.IndexPagesRead++;
                    var (raw, length) = ReadSectionPooled(info.Section, sectionId, CatalogKey(sectionId, _access?.Secrets?.Owner, FormatConstants.KeyringIndex));
                    try
                    {
                        return TrigramIndex.Decode(raw, length, pooled: true); // given back when the reader is closed
                    }
                    catch
                    {
                        System.Buffers.ArrayPool<byte>.Shared.Return(raw);
                        throw;
                    }
                }).ToList());
            }
        }
        _indexes[cacheKey] = index;
        return index;
    }

    IIndex? IIndexProvider.Index(string column, string kind) => LoadIndex(column, kind) as IIndex;

    private const int SmallLookupBytes = 8 * 1024; // index lookups this small are always made: the bytes are negligible, and rows are not decoded

    /// <summary>
    /// What an owner's index lookup may cost (bytes of index pages) to be made before reading every partition: the
    /// alternative reads at least a section per partition (chunk directories, statistics).
    /// </summary>
    private static long OwnerLookupBudget(int partitions) => (long)SmallLookupBytes * Math.Max(1, partitions);

    /// <summary>The chunks a scan reads for a filter: those its partition, sort range and statistics leave.</summary>
    private int[] ScanList(BoundFilter? plan) => ScanChunks(plan).Where(o => plan is null || MayMatch(plan, o)).ToArray();

    /// <summary>Bytes of a chunk's parts (every column group).</summary>
    private long ChunkBytes(int ordinal)
    {
        var first = ordinal * _groups.Length;
        var last = first + _groups.Length - 1;
        return _partOffset[last] + _partLength[last] - _partOffset[first];
    }

    /// <summary>
    /// Row ids indexes narrow a filter to (sorted), or null to scan. Index lookups are planned against what a scan would
    /// read: small lookups (<see cref="SmallLookupBytes"/>) are always made, and costlier ones only while they read less
    /// than the scan's chunks, less one chunk (an index answer still reads at least one). A text search scans when its
    /// text is common (<see cref="LazyTrigramIndex"/>). Rows are kept only in the chunks a scan would read (a sort
    /// range, a pinned partition, chunk statistics): nowhere else can a row match.
    /// </summary>
    private long[]? Candidates(BoundFilter? plan)
    {
        if (plan is null) return null;
        var scan = ScanList(plan);
        long scanBytes = 0, scanRows = 0, smallest = long.MaxValue;
        foreach (var ordinal in scan)
        {
            var bytes = ChunkBytes(ordinal);
            scanBytes += bytes;
            scanRows += _rowCount[ordinal];
            smallest = Math.Min(smallest, bytes);
        }
        if (FilterEngine.IndexPlan(plan, this, Math.Max(scan.Length > 0 ? scanBytes - smallest : 0, SmallLookupBytes), scanRows) is not { } lookup
            || lookup.Rows() is not { } rows) return null;
        var inScan = new bool[_rowCount.Length];
        foreach (var ordinal in scan) inScan[ordinal] = true;
        return rows.Where(rowId => ChunkOrdinalFor(rowId) is var o && o >= 0 && inScan[o]).ToArray();
    }

    // ---- queries ---------------------------------------------------------------------------------

    /// <summary>Ordinal of the loaded, visible chunk holding a row id, or -1.</summary>
    private int ChunkOrdinalFor(long rowId)
    {
        var list = _visibleChunks;
        if (list.Length == 0) return -1;
        int lo = 0, hi = list.Length - 1;
        while (lo < hi)
        {
            var mid = (lo + hi + 1) >>> 1;
            if (_rowStart[list[mid]] <= rowId) lo = mid;
            else hi = mid - 1;
        }
        var o = list[lo];
        return rowId >= _rowStart[o] && rowId < _rowStart[o] + _rowCount[o] ? o : -1;
    }

    private int VisibleIndex(string name, string where)
    {
        var i = Array.FindIndex(_allColumns, c => c.Name == name);
        if (i < 0 || _groupOf[i] < 0) throw new JazminValidationException($"Unknown column '{name}' in {where}");
        return i;
    }

    private int[] Selection(IReadOnlyList<string> select)
    {
        var chosen = select.Select(name => VisibleIndex(name, "select")).ToArray();
        SelectedOnce(select);
        return chosen;
    }

    /// <summary>
    /// <c>select</c> names a column once (spec 9.5). Named twice, a row would hold the column twice, and an export
    /// would write it twice: CSV with a header that no library reads again.
    /// </summary>
    internal static void SelectedOnce(IReadOnlyList<string> select)
    {
        if (select.Count < 2) return;
        var seen = new HashSet<string>(select.Count, StringComparer.Ordinal);
        foreach (var name in select)
            if (!seen.Add(name)) throw new JazminValidationException($"Column '{name}' is in select more than once");
    }

    private int PartitionCol() => _table.PartitionBy.Length == 0 ? -1 : Array.FindIndex(_allColumns, c => c.Name == _table.PartitionBy);

    private static void CollectColumns(BoundFilter? node, HashSet<int> into)
    {
        switch (node)
        {
            case BoundFilter.Leaf leaf: into.Add(leaf.Col); break;
            case BoundFilter.Nested nested: into.Add(nested.Col); break;
            case BoundFilter.Not not: CollectColumns(not.Item, into); break;
            case BoundFilter.And and: foreach (var item in and.Items) CollectColumns(item, into); break;
            case BoundFilter.Or or: foreach (var item in or.Items) CollectColumns(item, into); break;
        }
    }

    private BoundFilter? Plan(JazminFilter? filter)
    {
        var plan = BoundFilter.Bind(filter, _allColumns);
        if (plan is null)
        {
            EnsureAllChunks();
            return null;
        }
        // In access-controlled files a filter that pins the partition column selects whole partitions: the owner loads
        // only those, and the partition column's statistics are not needed.
        var partitionCol = _access is null ? -1 : PartitionCol();
        var names = partitionCol >= 0 ? PartitionLookup(plan, partitionCol) : null;
        if (names is not null && _access is { IsOwner: true } && !_allLoaded)
        {
            EnsurePartitions(names.Select(n => _access.Secrets!.PartitionId(n)).ToList());
        }
        else if (names is null && _access is { IsOwner: true } && !_allLoaded)
        {
            // An index lookup: the chunk map says which partitions hold its rows, so only those are loaded.
            var map = ChunkMapInfo();
            if (map is not null && FilterEngine.IndexPlan(plan, this, OwnerLookupBudget(map.Partitions.Count)) is { } lookup && lookup.Rows() is { } rowIds && LoadPartitionsOf(rowIds)) return plan;
            EnsureAllChunks();
        }
        else EnsureAllChunks();
        // An owner's statistics are one section per partition and column. An index lookup that costs less already narrows
        // the rows to check, so statistics would not narrow them further: they are not read.
        if (names is null && _access is { IsOwner: true } && _partitions.Count > 1 && FilterEngine.IndexPlan(plan, this, OwnerLookupBudget(_partitions.Count)) is not null) return plan;
        var used = new HashSet<int>();
        CollectColumns(plan, used);
        if (_table.SortedBy.Count > 0) used.Add(Array.FindIndex(_allColumns, c => c.Name == _table.SortedBy[0]));
        if (names is not null) used.Remove(partitionCol);
        EnsureStats(used);
        return plan;
    }

    /// <summary>The top-level AND condition (eq / in / isNull: true) that pins the partition column to exact values, or null.</summary>
    private static BoundFilter.Leaf? PartitionLeaf(BoundFilter plan, int col)
    {
        if (col < 0) return null;
        var leaves = plan is BoundFilter.And and ? and.Items : [plan];
        return leaves.OfType<BoundFilter.Leaf>().FirstOrDefault(l => l.Col == col && (l.Op is "eq" or "in" || (l.Op == "isNull" && (bool)l.Value!)));
    }

    /// <summary>Partition names a filter pins the partition column to, else null.</summary>
    private static List<string>? PartitionLookup(BoundFilter plan, int col) => PartitionLeaf(plan, col) switch
    {
        { Op: "eq" } leaf => [AccessCrypto.PartitionName(leaf.Value)],
        { Op: "in" } leaf => ((object?[])leaf.Value!).Select(AccessCrypto.PartitionName).ToList(),
        { } => [""],
        null => null,
    };

    /// <summary>Rows of a chunk that appends have not deleted.</summary>
    private int LiveRows(int ordinal)
    {
        var count = _rowCount[ordinal];
        if (_deleted.Length == 0) return count;
        var start = _rowStart[ordinal];
        static int LowerBound(long[] sorted, long value)
        {
            var i = Array.BinarySearch(sorted, value);
            return i >= 0 ? i : ~i;
        }
        return count - (LowerBound(_deleted, start + count) - LowerBound(_deleted, start));
    }

    /// <summary>
    /// A test for chunks every row of which matches the filter: proven by chunk statistics or, in access-controlled
    /// files, by the partition the filter pins (all its rows hold the one value, or null, that names it). An offset
    /// skips such chunks by their row count, without reading them.
    /// </summary>
    private Func<int, bool> WholeChunkTest(BoundFilter? plan)
    {
        if (plan is null) return _ => true;
        var partitionCol = _access is null ? -1 : PartitionCol();
        var pinned = partitionCol >= 0 ? PartitionLeaf(plan, partitionCol) : null;
        if (pinned?.Op == "in") pinned = null; // the partitions of an `in` hold different values
        return ordinal =>
        {
            var rowCount = _rowCount[ordinal];
            ColumnStats? StatOf(int col) => pinned is not null && col == partitionCol
                ? (pinned.Op == "eq" ? new ColumnStats { Nulls = 0, Min = pinned.Value, Max = pinned.Value } : new ColumnStats { Nulls = rowCount })
                : StatAt(col, ordinal);
            return FilterEngine.MustMatch(plan, StatOf, rowCount);
        };
    }

    /// <summary>Access-controlled files: chunks of the partitions a filter pins, found by id (no statistics scan).</summary>
    private IReadOnlyList<int>? ChunksForPartitions(BoundFilter plan)
    {
        var names = PartitionLookup(plan, PartitionCol());
        if (names is null) return null;
        var ids = _access!.IsOwner
            ? names.Select(n => _access.Secrets!.PartitionId(n))
            : _access.PartitionNames.Where(p => names.Contains(p.Value)).Select(p => p.Key);
        return ids.Distinct()
            .SelectMany(id => _partitions.TryGetValue(id, out var p) ? p.Ordinals : Enumerable.Empty<int>())
            .Where(o => _loaded[o]).Order().ToArray();
    }

    /// <summary>
    /// Chunks a scan must consider. A filter that pins the partition column selects whole partitions; in a file sorted by
    /// SortedBy, chunk min/max values of the leading sort column are non-decreasing, so a filter bounding that column is
    /// answered by binary search.
    /// </summary>
    private IReadOnlyList<int> ScanChunks(BoundFilter? plan)
    {
        if (plan is null) return _visibleChunks;
        if (_access is not null && ChunksForPartitions(plan) is { } byPartition) return byPartition;
        if (_table.SortedBy.Count == 0) return _visibleChunks;
        var col = Array.FindIndex(_allColumns, c => c.Name == _table.SortedBy[0]);
        var bounds = SortBounds(plan, col);
        if (bounds is null) return _visibleChunks;
        _sortStatsComplete ??= _visibleChunks.All(i => StatAt(col, i) is { Min: not null, Max: not null, Nulls: 0 });
        if (_sortStatsComplete != true) return _visibleChunks;

        ColumnStats Stat(int i) => StatAt(col, _visibleChunks[i])!;
        int FirstWhere(Func<ColumnStats, bool> test)
        {
            int lo = 0, hi = _visibleChunks.Length;
            while (lo < hi)
            {
                var mid = (lo + hi) >>> 1;
                if (test(Stat(mid))) hi = mid;
                else lo = mid + 1;
            }
            return lo;
        }
        var (low, lowInclusive, high, highInclusive) = bounds.Value;
        var from = low is null ? 0 : FirstWhere(s => lowInclusive ? Values.Compare(s.Max!, low) >= 0 : Values.Compare(s.Max!, low) > 0);
        var to = high is null ? _visibleChunks.Length : FirstWhere(s => highInclusive ? Values.Compare(s.Min!, high) > 0 : Values.Compare(s.Min!, high) >= 0);
        return to <= from ? Array.Empty<int>() : _visibleChunks[from..to];
    }

    /// <summary>Bounds on one column implied by the top-level AND conditions of a filter, or null.</summary>
    private static (object? Low, bool LowInclusive, object? High, bool HighInclusive)? SortBounds(BoundFilter plan, int col)
    {
        var leaves = plan is BoundFilter.And and ? and.Items : [plan];
        (object? Low, bool LowInclusive, object? High, bool HighInclusive)? bounds = null;
        void Tighten(object? low, bool lowInclusive, object? high, bool highInclusive)
        {
            var b = bounds ?? (null, false, null, false);
            if (low is not null && (b.Low is null || Values.Compare(low, b.Low) > 0)) (b.Low, b.LowInclusive) = (low, lowInclusive);
            if (high is not null && (b.High is null || Values.Compare(high, b.High) < 0)) (b.High, b.HighInclusive) = (high, highInclusive);
            bounds = b;
        }
        foreach (var leaf in leaves.OfType<BoundFilter.Leaf>().Where(l => l.Col == col && l.Value is not null && !Values.IsNaN(l.Value)))
        {
            switch (leaf.Op)
            {
                case "eq": Tighten(leaf.Value, true, leaf.Value, true); break;
                case "gt": Tighten(leaf.Value, false, null, false); break;
                case "gte": Tighten(leaf.Value, true, null, false); break;
                case "lt": Tighten(null, false, leaf.Value, false); break;
                case "lte": Tighten(null, false, leaf.Value, true); break;
            }
        }
        return bounds;
    }

    /// <summary>Reads one row by its zero-based row id.</summary>
    public JazminRow Get(long rowId)
    {
        if (rowId < 0 || rowId >= _table.RowCount) throw new JazminValidationException($"Row {rowId} is out of range");
        if (!(_access is { IsOwner: true } && !_allLoaded && LoadPartitionsOf([rowId]))) EnsureAllChunks();
        var ordinal = ChunkOrdinalFor(rowId);
        if (ordinal < 0 || _visibleCols.Length == 0) throw new JazminKeyException($"Row {rowId} is not visible with this key");
        var values = ChunkRows(ordinal)[rowId - _rowStart[ordinal]]
            ?? throw new JazminValidationException($"Row {rowId} was deleted");
        return new JazminRow(rowId, _visibleShape, values);
    }

    /// <summary>Streams all visible rows.</summary>
    public IEnumerable<JazminRow> Rows(JazminQueryOptions? options = null) => Find((JazminFilter?)null, options);

    /// <summary>
    /// Find for async code: rows are read and decoded on a thread-pool thread, a batch at a time, while you await,
    /// so a request thread is never blocked by a long scan. Same rows, same order as Find.
    /// </summary>
    public IAsyncEnumerable<JazminRow> FindAsync(JazminFilter? filter, JazminQueryOptions? options = null, CancellationToken cancellationToken = default) =>
        AsyncRows.Of(Find(filter, WithToken(options, cancellationToken)), cancellationToken); // Find validates the filter now

    /// <summary>The options with the async method's token, so it also stops the read inside a batch.</summary>
    private static JazminQueryOptions? WithToken(JazminQueryOptions? options, CancellationToken cancellationToken)
    {
        if (!cancellationToken.CanBeCanceled || options?.CancellationToken.CanBeCanceled == true) return options;
        return new JazminQueryOptions
        {
            Select = options?.Select, Offset = options?.Offset ?? 0, Limit = options?.Limit, Reverse = options?.Reverse ?? false, Progress = options?.Progress,
            CancellationToken = cancellationToken, Trimmed = options?.Trimmed,
        };
    }

    /// <summary>FindAsync with a filter in JSON ("where") form.</summary>
    public IAsyncEnumerable<JazminRow> FindAsync(string whereJson, JazminQueryOptions? options = null, CancellationToken cancellationToken = default) =>
        FindAsync(JazminFilter.Parse(whereJson), options, cancellationToken);

    /// <summary>Rows for async code (see FindAsync).</summary>
    public IAsyncEnumerable<JazminRow> RowsAsync(JazminQueryOptions? options = null, CancellationToken cancellationToken = default) =>
        FindAsync((JazminFilter?)null, options, cancellationToken);

    /// <summary>Streams rows matching a filter given in JSON ("where") form.</summary>
    public IEnumerable<JazminRow> Find(string whereJson, JazminQueryOptions? options = null) => Find(JazminFilter.Parse(whereJson), options);

    /// <summary>
    /// Streams visible rows matching a filter, in row order, or the last row first with
    /// <see cref="JazminQueryOptions.Reverse"/>. Uses indexes to read only candidate chunks; otherwise scans, skipping
    /// chunks whose statistics prove they cannot match.
    /// </summary>
    public IEnumerable<JazminRow> Find(JazminFilter? filter, JazminQueryOptions? options = null)
    {
        // Validate eagerly so errors surface at the call, not on first enumeration.
        RowBounds(options?.Offset ?? 0, options?.Limit);
        var plan = Plan(filter);
        var shape = options?.Select is { } select ? new RowShape(_allColumns, Selection(select)) : _visibleShape;
        // LINQ: nested columns trimmed to the fields the query reads (their other streams are passed over).
        var schema = options?.Trimmed is { Count: > 0 } trimmed
            ? _allColumns.Select(c => trimmed.TryGetValue(c.Name, out var t) ? t : c).ToArray()
            : null;
        return options?.Reverse == true
            ? ReverseIterator(plan, shape, options.Offset, options.Limit ?? long.MaxValue, schema, options)
            : FindIterator(plan, shape, options?.Offset ?? 0, options?.Limit ?? long.MaxValue, schema, options);
    }

    /// <summary>
    /// The rows a query is bounded to (spec 9.6): an offset and a limit are whole numbers that are not negative. A
    /// negative one is refused, where it used to be read as no offset, and as no rows.
    /// </summary>
    private static void RowBounds(long offset, long? limit)
    {
        if (offset < 0) throw new JazminValidationException("offset must be a whole number that is not negative");
        if (limit < 0) throw new JazminValidationException("limit must be a whole number that is not negative");
    }

    /// <summary>
    /// Rows last first: the chunks the query reads, from the last, a few at a time (1, 2, 4, then 8, decoded in parallel
    /// as a forward read decodes them); each chunk's matching rows given last first, so memory is a few chunks' rows.
    /// Chunks an offset passes over whole are counted, not read; until the offset is reached chunks are read one at a time.
    /// </summary>
    private IEnumerable<JazminRow> ReverseIterator(BoundFilter? plan, RowShape shape, long offset, long limit, JazminColumn[]? schema, JazminQueryOptions options)
    {
        var rowIds = Candidates(plan);
        var runs = ChunkRuns(plan, rowIds);
        var whole = WholeChunkTest(plan);
        var watch = ReadWatch.For(options.Progress, options.CancellationToken, () => runs.Count);
        var inner = new JazminQueryOptions { CancellationToken = options.CancellationToken, Trimmed = options.Trimmed };
        long skipped = 0, yielded = 0;
        var batch = 1;
        for (var i = runs.Count - 1; i >= 0 && yielded < limit;)
        {
            var ordinal = runs[i].Ordinal;
            if (rowIds is null && skipped < offset && offset - skipped >= LiveRows(ordinal) && whole(ordinal))
            {
                skipped += LiveRows(ordinal);
                i--;
                continue;
            }
            var take = new List<(int Ordinal, int From, int To)>();
            for (var size = skipped < offset ? 1 : batch; i >= 0 && take.Count < size; i--) take.Add(runs[i]);
            if (skipped >= offset) batch = Math.Min(batch * 2, 8);
            foreach (var _ in take) watch?.ChunkStarts(yielded);
            // Chunk by chunk in that order, each one's rows first first: a lower row id starts the next chunk.
            var rows = FindIterator(plan, shape, 0, long.MaxValue, schema, inner, rowIds, take).ToList();
            for (var begin = 0; begin < rows.Count && yielded < limit;)
            {
                var end = begin + 1;
                while (end < rows.Count && rows[end].RowId > rows[end - 1].RowId) end++;
                for (var k = end - 1; k >= begin && yielded < limit; k--)
                {
                    if (skipped < offset)
                    {
                        skipped++;
                        continue;
                    }
                    yielded++;
                    yield return rows[k];
                }
                begin = end;
            }
        }
        watch?.Done(yielded);
    }

    // only (ReverseIterator): the chunk runs to read, with the query's candidates (`candidates`) worked out already.
    private IEnumerable<JazminRow> FindIterator(BoundFilter? plan, RowShape shape, long offset, long limit, JazminColumn[]? schema = null,
        JazminQueryOptions? options = null, long[]? candidates = null, List<(int Ordinal, int From, int To)>? only = null)
    {
        long skipped = 0, yielded = 0;
        var rowIds = only is not null ? candidates : Candidates(plan);
        var watch = ReadWatch.For(options?.Progress, options?.CancellationToken ?? default, () => PlannedChunks(plan, rowIds, offset));
        if (_access is null)
        {
            // Decode only the filter's and the selected columns, of the chunks the index candidates (or the scan) name.
            foreach (var row in ScanColumns(plan, shape, offset, limit, rowIds, schema, watch, only)) yield return row;
            yield break;
        }
        var wanted = WantedColumns(plan, shape.Selection); // only the filter's and the selected columns are decoded

        bool Accept(object?[]? row)
        {
            if (row is null) return false; // deleted
            if (plan is not null && !FilterEngine.Evaluate(plan, row)) return false;
            if (skipped < offset)
            {
                skipped++;
                return false;
            }
            return true;
        }

        var whole = WholeChunkTest(plan);
        foreach (var (ordinal, from, to) in only ?? ChunkRuns(plan, rowIds))
        {
            if (yielded >= limit) break;
            if (rowIds is null && skipped < offset && offset - skipped >= LiveRows(ordinal) && whole(ordinal))
            {
                skipped += LiveRows(ordinal); // every row matches and lies before the offset: no need to read it
                continue;
            }
            watch?.ChunkStarts(yielded);
            var rows = ChunkRows(ordinal, wanted);
            var start = _rowStart[ordinal];
            var count = rowIds is null ? rows.Length : to - from;
            for (var k = 0; k < count && yielded < limit; k++)
            {
                var r = rowIds is null ? k : (int)(rowIds[from + k] - start);
                if (!Accept(rows[r])) continue;
                yielded++;
                yield return new JazminRow(start + r, shape, rows[r]);
            }
        }
        watch?.Done(yielded);
    }

    /// <summary>
    /// The chunks a query plans to read, for progress: its chunk runs, less the leading chunks an offset skips whole
    /// (every row matching, all before the offset).
    /// </summary>
    private long PlannedChunks(BoundFilter? plan, long[]? rowIds, long offset)
    {
        var runs = ChunkRuns(plan, rowIds);
        if (offset <= 0 || rowIds is not null) return runs.Count;
        var whole = WholeChunkTest(plan);
        long skipped = 0;
        var i = 0;
        for (; i < runs.Count && offset - skipped >= LiveRows(runs[i].Ordinal) && whole(runs[i].Ordinal); i++) skipped += LiveRows(runs[i].Ordinal);
        return runs.Count - i;
    }

    /// <summary>
    /// The chunks a filtered query reads, in order, each with its index candidates: From to To (exclusive) in
    /// <paramref name="rowIds"/> (see <see cref="Candidates"/>). Without candidates, the chunks a scan reads (every row
    /// checked).
    /// </summary>
    private List<(int Ordinal, int From, int To)> ChunkRuns(BoundFilter? plan, long[]? rowIds)
    {
        var runs = new List<(int, int, int)>();
        if (rowIds is null)
        {
            foreach (var ordinal in ScanChunks(plan))
                if (plan is null || MayMatch(plan, ordinal)) runs.Add((ordinal, 0, 0));
            return runs;
        }
        for (var i = 0; i < rowIds.Length;)
        {
            var ordinal = ChunkOrdinalFor(rowIds[i]);
            var end = _rowStart[ordinal] + _rowCount[ordinal];
            var j = i + 1;
            while (j < rowIds.Length && rowIds[j] < end) j++;
            runs.Add((ordinal, i, j));
            i = j;
        }
        return runs;
    }

    /// <summary>
    /// The definitions a query's columns are decoded with: nested columns its filter checks with the fields the filter
    /// reads, and with those they are returned with when they are returned (every field, or those a LINQ query reads:
    /// <paramref name="schema"/>). The other fields' streams are passed over. Null: every column whole.
    /// </summary>
    private JazminColumn[]? DecodeSchema(BoundFilter? plan, int[] selection, JazminColumn[]? schema)
    {
        if (plan is null) return schema;
        var used = new HashSet<int>();
        CollectColumns(plan, used);
        var result = schema;
        foreach (var c in used)
        {
            if (!TypeNames.IsNested(_allColumns[c].Type)) continue;
            var read = NestedReads.Checked(_allColumns[c], c, plan);
            if (Array.IndexOf(selection, c) >= 0) read = NestedReads.Merge(schema?[c] ?? _allColumns[c], read);
            if (ReferenceEquals(read, (result ?? _allColumns)[c])) continue;
            if (ReferenceEquals(result, schema)) result = [.. schema ?? _allColumns];
            result![c] = read;
        }
        return result;
    }

    /// <summary>By column position: the columns a query decodes - those its filter reads and those it returns.</summary>
    private bool[] WantedColumns(BoundFilter? plan, int[] selection)
    {
        var used = new HashSet<int>(selection);
        CollectColumns(plan, used);
        return Enumerable.Range(0, _types.Length).Select(used.Contains).ToArray();
    }

    /// <summary>
    /// A query on a file with one column group: only the columns the filter and the selection use are decoded, and with
    /// index candidates (<paramref name="rowIds"/>) only their chunks are read and only their rows checked.
    /// </summary>
    private IEnumerable<JazminRow> ScanColumns(BoundFilter? plan, RowShape shape, long offset, long limit, long[]? rowIds = null, JazminColumn[]? schema = null,
        ReadWatch? watch = null, List<(int Ordinal, int From, int To)>? only = null)
    {
        var wanted = WantedColumns(plan, shape.Selection);
        schema = DecodeSchema(plan, shape.Selection, schema);
        var all = !wanted.Contains(false);
        long skipped = 0, yielded = 0;
        var deleted = 0;
        var runs = only ?? ChunkRuns(plan, rowIds);
        var ordinals = runs.Select(run => run.Ordinal).ToArray();
        var whole = WholeChunkTest(plan);
        var filter = plan is null ? null : new ChunkFilter(plan, wanted, rowIds, rowIds is null ? null : runs.ToDictionary(run => run.Ordinal, run => (run.From, run.To)), _rowStart);
        var next = 0; // the run of the chunk being read (chunks come in order; some are skipped)
        foreach (var (ordinal, columns, matches, _) in Chunks())
        {
            if (yielded >= limit) break;
            watch?.ChunkStarts(yielded);
            while (runs[next].Ordinal != ordinal) next++;
            var (_, from, to) = runs[next];
            var start = _rowStart[ordinal];
            if (only is not null) deleted = FirstDeletedAtOrAfter(start); // chunks given in any order (ReverseIterator)
            var count = rowIds is null ? _rowCount[ordinal] : to - from;
            for (var k = 0; k < count && yielded < limit; k++)
            {
                var r = rowIds is null ? k : (int)(rowIds[from + k] - start);
                var rowId = start + r;
                while (deleted < _deleted.Length && _deleted[deleted] < rowId) deleted++;
                if (deleted < _deleted.Length && _deleted[deleted] == rowId) continue; // removed by an append
                if (matches is not null && !matches[r]) continue; // the filter, checked as the chunk was decoded
                if (skipped < offset)
                {
                    skipped++;
                    continue;
                }
                yielded++;
                yield return new JazminRow(rowId, shape, columns, r); // points into the chunk: no copy per row
            }
        }
        watch?.Done(yielded);

        // Chunks wholly before the offset are counted, not read. Until the offset is reached chunks are read one at a
        // time, since each one read decides whether the next can be skipped; then they are read ahead and decoded in
        // parallel. Without a filter a limit says exactly which chunks are needed; with one, a limited query reads
        // ahead gradually (1, 2, 4... chunks), so a small page reads little more than it uses.
        IEnumerable<DecodedChunk> Chunks()
        {
            var i = 0;
            for (; i < ordinals.Length && skipped < offset && yielded < limit; i++)
            {
                var ordinal = ordinals[i];
                if (rowIds is null && offset - skipped >= LiveRows(ordinal) && whole(ordinal))
                {
                    skipped += LiveRows(ordinal);
                    continue;
                }
                foreach (var chunk in DecodeAhead([ordinal], _types, all ? null : wanted, filter: filter, schema: schema)) yield return chunk;
            }
            if (i >= ordinals.Length || yielded >= limit) yield break;
            var rest = ordinals[i..];
            var limited = limit != long.MaxValue;
            if (limited && plan is null) rest = rest[..NeededChunks(rest, limit - yielded + Math.Max(0, offset - skipped))];
            // One chunk left (a lookup) is passed as it is: DecodeAhead then knows its count, and decodes it here without
            // a read-ahead task (TakeWhile would hide the count).
            var remaining = rest.Length == 1 ? rest : rest.TakeWhile(_ => yielded < limit);
            foreach (var chunk in DecodeAhead(remaining, _types, all ? null : wanted, rampUp: limited, filter: filter, schema: schema)) yield return chunk;
        }
    }

    /// <summary>Where row ids from <paramref name="rowId"/> start in the deleted rows (sorted).</summary>
    private int FirstDeletedAtOrAfter(long rowId)
    {
        var at = Array.BinarySearch(_deleted, rowId);
        return at >= 0 ? at : ~at;
    }

    /// <summary>How many of these chunks (in order, every row matching) hold the next <paramref name="rows"/> live rows.</summary>
    private int NeededChunks(int[] ordinals, long rows)
    {
        var n = 0;
        for (long seen = 0; n < ordinals.Length && seen < rows; n++) seen += LiveRows(ordinals[n]);
        return n;
    }

    /// <summary>
    /// Counts matching visible rows. Without a filter this reads only the header. When sorted indexes answer the filter
    /// exactly (one condition, or a range on one column), their row count is the answer and no rows are read. Otherwise
    /// chunks whose statistics prove every row matches are counted by their row counts without being read, and in the
    /// others only the filter's columns are decoded.
    /// </summary>
    public long Count(JazminFilter? filter = null) => Count(filter, null);

    /// <summary>
    /// <see cref="Count(JazminFilter?)"/>, reporting each chunk it reads to <paramref name="progress"/> and stopping before
    /// the next chunk when <paramref name="cancellationToken"/> is cancelled. A count that statistics or indexes answer
    /// reads no chunk and reports nothing.
    /// </summary>
    public long Count(JazminFilter? filter, IProgress<JazminReadProgress>? progress, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        if (filter is null) return RowCount; // the header's: no chunk directory is read (as in JavaScript)
        var plan = Plan(filter);
        if (plan is null) return RowCount;
        var rowIds = Candidates(plan);
        if (rowIds is not null && FilterEngine.AnsweredExactly(plan)) return rowIds.Length - DeletedAmong(rowIds);
        var whole = WholeChunkTest(plan);
        var all = ChunkRuns(plan, rowIds);
        var watch = ReadWatch.For(progress, cancellationToken, () => all.Count);
        long n = 0;
        var runs = new List<(int Ordinal, int From, int To)>();
        foreach (var run in all)
        {
            if (rowIds is null && whole(run.Ordinal))
            {
                watch?.ChunkStarts(n); // counted from its row count, without reading it
                n += LiveRows(run.Ordinal);
            }
            else runs.Add(run);
        }
        n += CountMatches(plan, runs, rowIds, watch, n);
        watch?.Done(n);
        return n;
    }

    /// <summary>
    /// Count for async code: the count runs on a thread-pool thread while you await, and stops before its next chunk when
    /// the token is cancelled.
    /// </summary>
    public Task<long> CountAsync(JazminFilter? filter = null, IProgress<JazminReadProgress>? progress = null, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        return Task.Run(() => Count(filter, progress, cancellationToken), cancellationToken);
    }

    /// <summary>How many of these row ids (ascending) appends have deleted.</summary>
    private long DeletedAmong(long[] rowIds)
    {
        long n = 0;
        for (int i = 0, d = 0; i < rowIds.Length && d < _deleted.Length; i++)
        {
            while (d < _deleted.Length && _deleted[d] < rowIds[i]) d++;
            if (d < _deleted.Length && _deleted[d] == rowIds[i]) n++;
        }
        return n;
    }

    /// <summary>
    /// Rows matching a filter in these chunk runs (see <see cref="ChunkRuns"/>), decoding only the filter's columns: read
    /// ahead and in parallel, as a scan reads them, in files without access control.
    /// </summary>
    private long CountMatches(BoundFilter plan, List<(int Ordinal, int From, int To)> runs, long[]? rowIds, ReadWatch? watch = null, long before = 0)
    {
        var wanted = WantedColumns(plan, []);
        long n = 0;
        if (_access is not null)
        {
            foreach (var (ordinal, from, to) in runs)
            {
                watch?.ChunkStarts(before + n);
                var rows = ChunkRows(ordinal, wanted);
                var start = _rowStart[ordinal];
                var count = rowIds is null ? rows.Length : to - from;
                for (var k = 0; k < count; k++)
                    if (rows[rowIds is null ? k : (int)(rowIds[from + k] - start)] is { } row && FilterEngine.Evaluate(plan, row)) n++;
            }
            return n;
        }
        var deleted = 0;
        var next = 0; // the run of the chunk being counted (chunks come in run order)
        foreach (var (ordinal, columns) in DecodeAhead(runs.Select(run => run.Ordinal), _types, wanted, schema: DecodeSchema(plan, [], null)))
        {
            watch?.ChunkStarts(before + n);
            while (runs[next].Ordinal != ordinal) next++;
            var (_, from, to) = runs[next];
            var start = _rowStart[ordinal];
            var count = rowIds is null ? _rowCount[ordinal] : to - from;
            for (var k = 0; k < count; k++)
            {
                var r = rowIds is null ? k : (int)(rowIds[from + k] - start);
                var rowId = start + r;
                while (deleted < _deleted.Length && _deleted[deleted] < rowId) deleted++;
                if (deleted < _deleted.Length && _deleted[deleted] == rowId) continue; // removed by an append
                if (FilterEngine.Evaluate(plan, columns, r)) n++;
            }
        }
        return n;
    }

    /// <summary>Describes how a filter executes: "index" (with the candidate row count) or "scan" (with chunks skipped).</summary>
    /// <summary>
    /// What a read would cost, known before it starts: from directories, chunk statistics and indexes only, no rows read
    /// (see <see cref="JazminReadEstimate"/>). Bytes are the chunks' stored bytes, before decompressing.
    /// </summary>
    public JazminReadEstimate Estimate(JazminFilter? filter, long offset = 0)
    {
        RowBounds(offset, null);
        var plan = Plan(filter);
        var rowIds = Candidates(plan);
        var whole = WholeChunkTest(plan);
        var counted = plan is null || (rowIds is not null && FilterEngine.AnsweredExactly(plan)); // Count needs no chunk
        int chunks = 0, countChunks = 0;
        long rows = 0, bytes = 0, countRows = 0, countBytes = 0, skipped = 0;
        foreach (var (ordinal, from, to) in ChunkRuns(plan, rowIds))
        {
            var live = LiveRows(ordinal);
            long runRows = rowIds is null ? live : to - from;
            var length = ChunkBytes(ordinal);
            // As a read plans it: leading chunks an offset skips whole are counted, not read.
            if (chunks == 0 && rowIds is null && offset - skipped >= live && whole(ordinal)) skipped += live;
            else
            {
                chunks++;
                rows += runRows;
                bytes += length;
            }
            if (!counted && !(rowIds is null && whole(ordinal)))
            {
                countChunks++;
                countRows += runRows;
                countBytes += length;
            }
        }
        return new JazminReadEstimate(chunks, rows, bytes, countChunks, countRows, countBytes);
    }

    /// <summary><see cref="Estimate(JazminFilter?, long)"/> with a filter in JSON ("where") form.</summary>
    public JazminReadEstimate Estimate(string whereJson, long offset = 0) => Estimate(JazminFilter.Parse(whereJson), offset);

    public JazminPlan Explain(JazminFilter? filter)
    {
        var plan = Plan(filter);
        var ids = Candidates(plan);
        if (ids is not null) return new JazminPlan("index", ids.Length, ChunkCount, 0);
        var scanned = ScanChunks(plan);
        var matching = plan is null ? scanned.Count : scanned.Count(i => MayMatch(plan, i));
        return new JazminPlan("scan", RowCount, _visibleChunks.Length, _visibleChunks.Length - matching);
    }

    /// <summary>
    /// <see cref="Explain(JazminFilter?)"/>; with <paramref name="analyze"/> it also runs the query (with any
    /// <paramref name="options"/>) and reports what it read in <see cref="JazminPlan.Cost"/>. Indexes and the last chunk
    /// this reader already holds are not read again, so analyze a query on a freshly opened reader to see its full cost.
    /// </summary>
    public JazminPlan Explain(JazminFilter? filter, bool analyze, JazminQueryOptions? options = null)
    {
        if (!analyze) return Explain(filter);
        var cost = new CostCounter();
        long rows = 0;
        var watch = System.Diagnostics.Stopwatch.StartNew();
        _cost = cost;
        try
        {
            foreach (var _ in Find(filter, options)) rows++;
        }
        finally
        {
            _cost = null;
        }
        watch.Stop();
        return Explain(filter) with { Cost = new JazminQueryCost(rows, cost.BytesRead, cost.ChunksRead, cost.IndexPagesRead, cost.ColumnsDecoded, watch.Elapsed) };
    }

    /// <summary>Streams all visible rows mapped to <typeparamref name="T"/>.</summary>
    public IEnumerable<T> Rows<T>(JazminSerializerSettings? settings = null) => Query<T>(null, settings);

    /// <summary>Typed rows for async code: objects are built on a thread-pool thread, a batch at a time, while you await.</summary>
    public IAsyncEnumerable<T> RowsAsync<T>(JazminSerializerSettings? settings = null, CancellationToken cancellationToken = default) =>
        QueryAsync<T>(null, settings, cancellationToken);

    /// <summary>Query for async code (see Query).</summary>
    public IAsyncEnumerable<T> QueryAsync<T>(Expression<Func<T, bool>>? predicate, JazminSerializerSettings? settings = null, CancellationToken cancellationToken = default) =>
        AsyncRows.Of(Query(predicate, settings), cancellationToken);

    /// <summary>
    /// LINQ query: the predicate is translated to an index-aware filter where possible
    /// (==, !=, &lt;, &gt;, &amp;&amp;, ||, !, Contains, StartsWith(Ordinal), list.Contains), then applied exactly.
    /// </summary>
    public IEnumerable<T> Query<T>(Expression<Func<T, bool>>? predicate, JazminSerializerSettings? settings = null)
    {
        var map = TypeMap.For(typeof(T), settings);
        if (predicate is not null) predicate = Jazmin.Query.SpanContains.Rewrite(predicate); // C# 14's array.Contains
        // Rows that refer to objects earlier rows define store no values of their own: every row is read, in order, and
        // checked as an object.
        var translation = predicate is null ? null : map.PreservesReferences ? new Translation(null, false) : Translate(predicate, map);
        // An exact translation already selects precisely the predicate's rows: skip compiling it.
        var check = predicate is null || translation!.Exact ? null : Jazmin.Query.CompiledQueries.Predicate(predicate); // compiled once per shape
        return TypedRows(map, settings, translation?.Filter, check);
    }

    /// <summary>
    /// The rows as a LINQ query: <c>reader.AsQueryable&lt;T&gt;().Where(...).Skip(...).Take(...)</c> runs as one query on
    /// the file. Conditions become a filter that uses indexes and chunk statistics (as in <see cref="Query{T}"/>), Skip
    /// and Take its offset and limit, and Count, LongCount and Any are answered without building objects when the
    /// conditions translate exactly. OrderBy/ThenBy along the file's <see cref="SortedBy"/> columns cost nothing. When
    /// the objects never leave the query (a Select, or Count, Sum, Average, Min or Max with a selector), only the columns
    /// it uses are read. Operators after the first one the reader cannot do run in memory, with LINQ to Objects' results.
    /// Like the reader, a query is not thread-safe, and is read while the reader is open.
    /// </summary>
    public IQueryable<T> AsQueryable<T>(JazminSerializerSettings? settings = null) =>
        new JazminQueryProvider<T>(this, TypeMap.For(typeof(T), settings), settings).Root;

    /// <summary>A LINQ predicate of a mapped type as an index-aware filter.</summary>
    internal Translation Translate(LambdaExpression predicate, TypeMap map) =>
        ExpressionTranslator.Translate(predicate, member => FileColumn(map.ColumnFor(member)),
            (type, member) => Format.Nested.MapOf(type, map.Settings)?.ColumnFor(member)?.Name); // fields of nested objects, stored as C# sees them

    /// <summary>The file's visible column a mapped member is stored in, when its values are the member's (see FileColumn).</summary>
    internal JazminColumn? FileColumn(TypeMap map, System.Reflection.MemberInfo member) => FileColumn(map.ColumnFor(member));

    /// <summary>The visible column objects read a mapped column from: exact name first, then case-insensitive.</summary>
    internal string? VisibleColumnName(string name) =>
        (_visibleColumns.FirstOrDefault(c => c.Name == name)
         ?? _visibleColumns.FirstOrDefault(c => string.Equals(c.Name, name, StringComparison.OrdinalIgnoreCase)))?.Name;

    /// <summary>
    /// Rows matching a filter as <typeparamref name="T"/>, kept when <paramref name="check"/> (the parts of a LINQ
    /// predicate the filter cannot express) accepts them. Only the columns the type maps are read; with
    /// <paramref name="select"/>, only those, and only their members are set. Rows of a columnar scan are built straight
    /// from the chunk's decoded columns, with no row array.
    /// </summary>
    internal IEnumerable<T> TypedRows<T>(TypeMap map, JazminSerializerSettings? settings, JazminFilter? filter, Func<T, bool>? check = null,
        long offset = 0, long? limit = null, IReadOnlyList<string>? select = null, IReadOnlyDictionary<string, JazminColumn>? trimmed = null, bool reverse = false)
    {
        bool[]? only = null;
        if (select is not null)
        {
            only = new bool[_allColumns.Length];
            foreach (var name in select) only[VisibleIndex(name, "select")] = true;
        }
        // The file's other columns would only be decoded to be ignored.
        select ??= map.Columns.Select(c => VisibleColumnName(c.Name)).OfType<string>().Distinct().ToList();
        var rows = Find(filter, new JazminQueryOptions { Offset = offset, Limit = limit, Select = select, Trimmed = trimmed, Reverse = reverse });
        var direct = _access is null ? map.ColumnReader(_allColumns, only) : null;
        return Iterate();

        IEnumerable<T> Iterate()
        {
            var references = new ReferenceResolver();
            foreach (var row in rows)
            {
                var item = (T)(direct is { } reader && row.ChunkColumns is { } columns
                    ? reader.Read(columns, row.ChunkIndex, settings)
                    : map.FromRow(row, settings, references));
                if (check is null || check(item)) yield return item;
            }
        }
    }

    /// <summary>
    /// The file's own visible column for a mapped property: exact name first, then case-insensitive
    /// (matching how rows are materialized). Null when there is no such visible column or its type
    /// differs from the property's: that part of a LINQ predicate is then evaluated in memory only.
    /// </summary>
    private JazminColumn? FileColumn(JazminColumn? mapped)
    {
        if (mapped is null) return null;
        var column = _visibleColumns.FirstOrDefault(c => c.Name == mapped.Name)
            ?? _visibleColumns.FirstOrDefault(c => string.Equals(c.Name, mapped.Name, StringComparison.OrdinalIgnoreCase));
        // A list or class the settings would store as JSON is read from the file's list or object column all the same
        // (reading needs no settings: the file says how each column is stored).
        return column is not null && (column.Type == mapped.Type || mapped.Type == JazminType.Json && TypeNames.IsNested(column.Type)) ? column : null;
    }

    /// <summary>Internal: (rowId, row) for visible, non-deleted rows matching a filter (used by Append).</summary>
    internal IEnumerable<JazminRow> RowsWithIds(JazminFilter? filter) => Find(filter);

    /// <summary>
    /// Every visible row, partition by partition (in directory order) and in file order within each, a chunk at a time:
    /// a compaction with regroup writes each partition's rows together.
    /// </summary>
    internal IEnumerable<JazminRow> RowsByPartition()
    {
        EnsureAllChunks();
        foreach (var partition in _partitions.Values.ToList())
        {
            foreach (var ordinal in partition.Ordinals.Order().ToList())
            {
                var rows = ChunkRows(ordinal);
                var start = _rowStart[ordinal];
                for (var r = 0; r < rows.Length; r++)
                    if (rows[r] is { } values) yield return new JazminRow(start + r, _visibleShape, values);
            }
        }
    }

    /// <summary>Internal: what <see cref="JazminFile.Append"/> needs to continue this file (owner / single key only).</summary>
    internal AppendStateInfo AppendState()
    {
        // An append needs every partition listed (for their segment counts), not every chunk directory read: with many
        // partitions, reading them all would cost more than the append. In a sorted table it also needs the last chunk's
        // last row, which bounds the sort order: only that chunk's partition is read when the chunk map names it.
        ListAllPartitions();
        object?[]? lastRow = null;
        var lastOrdinal = _table.ChunkCount - 1;
        var ordered = _table.SortedBy.Count > 0 || _table.Sort.Count > 0;
        if (ordered && lastOrdinal >= 0)
        {
            var map = _access is { IsOwner: true } && !_allLoaded ? ChunkMapInfo() : null;
            if (!(map is not null && LoadPartitionsOf([map.RowStarts[lastOrdinal]]))) EnsureAllChunks();
        }
        if (lastOrdinal >= 0 && ordered && _loaded[lastOrdinal])
        {
            var saved = _deleted;
            _deleted = Array.Empty<long>(); // the physically last row, even if deleted, bounds the sort order
            _cachedOrdinal = -1;
            try
            {
                var rows = ChunkRows(lastOrdinal);
                lastRow = rows.Length > 0 ? rows[^1] : null;
            }
            finally
            {
                _deleted = saved;
                _cachedOrdinal = -1;
            }
        }
        var isOwner = _access is { IsOwner: true };
        return new AppendStateInfo(_header, _table, _fileId, _salt, _flags, _keys, _access?.Secrets,
            isOwner ? OwnerDirectory() : null, isOwner ? _access!.DirectoryText : null, isOwner ? _header.Access?.OwnerDirectory : null,
            isOwner ? _access!.KeySlots : null, IndexList(), _partitions.Values.ToDictionary(p => p.Id, p => p.Segments.Count, StringComparer.Ordinal),
            _deleted, _validEnd, lastRow, FileState(), _tableIndex, isOwner ? OwnerCatalog() : null, isOwner ? ChunkMapStateOf() : null);
    }

    public void Dispose()
    {
        _openOptions = null; // the key or password it was opened with
        _derived = null;
        _access?.Readers.Remove(this);
        _cachedRows = null;
        foreach (var index in _indexes.Values) (index as LazyTrigramIndex)?.Release(); // their buffers go back to the pool
        _indexes.Clear();
        Release();
    }
}
