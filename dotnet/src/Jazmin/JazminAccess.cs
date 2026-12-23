namespace Jazmin;

/// <summary>
/// Who may see what in an access-controlled file. A grant opens the listed partitions
/// (values of <see cref="JazminAccessOptions.PartitionBy"/>) and column groups, or all of them:
/// <c>new JazminGrant(key) { Rows = ["ZA"], AllColumns = true }</c>. Say both the rows and the columns. A grant that
/// leaves one out opens all of them too (spec 7.6), with a trace warning once in a process: the next major version
/// refuses it. To refuse it now, set the AppContext switch <c>Jazmin.RequireGrantRowsAndColumns</c>.
/// </summary>
public sealed class JazminGrant(JazminAccessKey key)
{
    public JazminAccessKey Key { get; } = key ?? throw new ArgumentNullException(nameof(key));

    /// <summary>Partition names this key may see. For every row, say <see cref="AllRows"/>.</summary>
    public IReadOnlyList<string>? Rows { get; init; }

    /// <summary>true: this key may see every row, also of partitions added later. Then <see cref="Rows"/> is not given.</summary>
    public bool AllRows { get; init; }

    /// <summary>Column group names this key may see ("*" is the default group). For every column, say <see cref="AllColumns"/>.</summary>
    public IReadOnlyList<string>? Columns { get; init; }

    /// <summary>true: this key may see every column group, also the masked columns'. Then <see cref="Columns"/> is not given.</summary>
    public bool AllColumns { get; init; }

    public string? Label { get; init; }

    /// <summary>Absolute end of access (null: never expires). For calendar periods use e.g. now.AddYears(5).</summary>
    public DateTimeOffset? Expires { get; init; }

    /// <summary>End of access relative to when the file is written, e.g. TimeSpan.FromHours(2). Ignored when <see cref="Expires"/> is set.</summary>
    public TimeSpan? ExpiresIn { get; init; }

    /// <summary>
    /// Offline (default): enforced by the library. Online: opening also needs an unlock token from your key service. An
    /// online key granted again by an append keeps its token; an update gives it a new one.
    /// </summary>
    public JazminGrantMode Mode { get; init; } = JazminGrantMode.Offline;

    /// <summary>Extra file groups this key may see (embedded files), besides "*" and groups named like its partitions. ["*"] = all.</summary>
    public IReadOnlyList<string>? Files { get; init; }

    /// <summary>Internal: an online grant's server-held share, carried across rewrites so tokens stay valid.</summary>
    internal byte[]? Share { get; init; }

    /// <summary>
    /// What this key may send back through the document (spec 7.9.1, 1.8): narrower than package.edit, never wider.
    /// Given again for a key already granted: null keeps its limit, <see cref="JazminEditLimit.None"/> removes it.
    /// </summary>
    public JazminEditLimit? Edit { get; init; }

    /// <summary>Internal: an older release lost this key's limit, so it may send nothing until granted again with one.</summary>
    internal bool EditLost { get; init; }

    /// <summary>Internal: the limit is the file's, kept from before, so it isn't checked against the document again.</summary>
    internal bool EditCarried { get; init; }

    /// <summary>
    /// A copy of a grant, for its own key or another: every member is carried. A grant that is written again keeps
    /// everything it had (spec 11.1), so each place that writes one again starts from this copy and says only what
    /// differs. This is the one list of a grant's members: a member added to the class is added here, and
    /// GrantCopyTests fails until it is.
    /// </summary>
    internal JazminGrant(JazminGrant from, JazminAccessKey key) : this(key)
    {
        Rows = from.Rows; AllRows = from.AllRows; Columns = from.Columns; AllColumns = from.AllColumns;
        Label = from.Label; Expires = from.Expires; ExpiresIn = from.ExpiresIn; Mode = from.Mode; Files = from.Files; Share = from.Share;
        Edit = from.Edit; EditLost = from.EditLost; EditCarried = from.EditCarried;
    }

    /// <summary>The same grant with an online grant's share (the file's, so tokens stay valid).</summary>
    internal JazminGrant WithShare(byte[] share) => new(this, Key) { Share = share };

    /// <summary>The same grant with another limit (and whether it was lost, or kept from before).</summary>
    internal JazminGrant WithEdit(JazminEditLimit? edit, bool lost, bool carried) => new(this, Key) { Edit = edit, EditLost = lost, EditCarried = carried };

    /// <summary>The same grant with other column groups, as a change of masks gives it (spec 7.6.8).</summary>
    internal JazminGrant WithColumns(IReadOnlyList<string> columns) => new(this, Key) { Columns = columns, AllColumns = false };
}

/// <summary>
/// What is said of a grant that leaves out its rows or its columns (TASKS H-74). Such a grant opens them all (spec
/// 7.6), which a line left out by mistake does too.
/// </summary>
internal static class OpenGrant
{
    /// <summary>The AppContext switch that refuses such a grant now, as the next major version will.</summary>
    internal const string Switch = "Jazmin.RequireGrantRowsAndColumns";

    private const string Message = "A grant did not say its rows, or its columns, and so opens all of them. Say AllRows = true and "
        + "AllColumns = true when that is meant, or list them (Rows, Columns). The next major version of JAZMIN refuses a grant that leaves either out.";

    private static int warned;

    /// <summary>A grant that leaves one out was given: refused when the switch is set, and else warned of, once in a process.</summary>
    internal static void Seen()
    {
        if (AppContext.TryGetSwitch(Switch, out var required) && required)
            throw new JazminValidationException("A grant does not say its rows, or its columns: say AllRows = true and AllColumns = true to open them all, or list them (Rows, Columns)");
        if (Interlocked.Exchange(ref warned, 1) == 0) System.Diagnostics.Trace.TraceWarning(Message);
    }

    /// <summary>For tests: the process as one that has not warned yet.</summary>
    internal static void Reset() => Volatile.Write(ref warned, 0);
}

/// <summary>A grant's limit on what its key may send back (spec 7.9.1): each member left null narrows nothing.</summary>
public sealed class JazminEditLimit
{
    /// <summary>The columns this key may set: some of package.edit's columns.</summary>
    public IReadOnlyList<string>? Columns { get; init; }

    /// <summary>false: this key may not add rows.</summary>
    public bool? Add { get; init; }

    /// <summary>false: this key may not delete rows.</summary>
    public bool? Delete { get; init; }

    /// <summary>Given with a grant for a key already granted: removes its limit.</summary>
    public static JazminEditLimit None { get; } = new() { IsNone = true };

    internal bool IsNone { get; private init; }

    /// <summary>Whether it says nothing (no member given).</summary>
    internal bool IsEmpty => Columns is null && Add is null && Delete is null;
}

public enum JazminGrantMode
{
    /// <summary>Expiry enforced by the library (works without network access).</summary>
    Offline,

    /// <summary>Opening needs an unlock token that the owner's key service issues only before expiry.</summary>
    Online,
}

/// <summary>Where readers keep each expiring key's last-seen time (used to detect a clock set back).</summary>
public interface IJazminAccessStateStore
{
    string? Read(string name);

    void Write(string name, string text);
}

/// <summary>Keeps last-seen records as small files in a directory (default: the user's app-data folder).</summary>
public sealed class JazminDirectoryAccessStateStore(string directory) : IJazminAccessStateStore
{
    /// <summary>%LOCALAPPDATA%\Jazmin\access-state on Windows, ~/.jazmin/access-state elsewhere (same as the JavaScript library).</summary>
    public static string DefaultDirectory => OperatingSystem.IsWindows()
        ? Path.Combine(Environment.GetEnvironmentVariable("LOCALAPPDATA") ?? Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Jazmin", "access-state")
        : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".jazmin", "access-state");

    public string? Read(string name)
    {
        var path = Path.Combine(directory, name);
        return File.Exists(path) ? File.ReadAllText(path) : null;
    }

    public void Write(string name, string text)
    {
        Directory.CreateDirectory(directory);
        var target = Path.Combine(directory, name);
        var temp = $"{target}.{Environment.ProcessId}.tmp";
        File.WriteAllText(temp, text);
        File.Move(temp, target, overwrite: true);
    }
}

/// <summary>Makes a file access-controlled (requires the owner's <see cref="JazminKey"/>).</summary>
public sealed class JazminAccessOptions
{
    /// <summary>String or int column whose value names each row's partition, e.g. "section".</summary>
    public string? PartitionBy { get; set; }

    /// <summary>Named groups of columns, e.g. { "pii": ["salary", "idNumber"] }. Other columns form group "*".</summary>
    public Dictionary<string, string[]> ColumnGroups { get; set; } = new();

    public List<JazminGrant> Grants { get; set; } = new();
}

/// <summary>A grant as the owner sees it (no secrets).</summary>
public sealed record JazminGrantInfo(string KeyId, IReadOnlyList<string>? Rows, IReadOnlyList<string>? Columns, string? Label)
{
    public JazminGrantMode Mode { get; init; }

    public DateTimeOffset? Expires { get; init; }

    /// <summary>
    /// Extra file groups this key sees (<see cref="JazminGrant.Files"/>): null for every group, empty for none. A new
    /// grant for the key replaces them.
    /// </summary>
    public IReadOnlyList<string>? Files { get; init; } = [];

    /// <summary>The key's limit on what it may send back (spec 7.9.1); null when it has none.</summary>
    public JazminEditLimit? Edit { get; init; }

    /// <summary>An older release lost the key's limit (or it can't be read): it may send nothing until granted again with one.</summary>
    public bool EditLost { get; init; }

    /// <summary>The key's limit is there but this library can't read it: it may send nothing.</summary>
    public bool EditUnreadable { get; init; }
}

/// <summary>Access-control details of an open file.</summary>
public sealed record JazminAccessInfo(
    bool IsOwner,
    string? PartitionBy,
    IReadOnlyList<string> ColumnGroups,
    IReadOnlyList<string> VisiblePartitions,
    IReadOnlyList<string> VisibleColumnGroups,
    IReadOnlyList<JazminGrantInfo>? Grants)
{
    /// <summary>Access keys: this key's id, as the owner's grants list it.</summary>
    public string? KeyId { get; init; }

    /// <summary>Access keys: whether opening needs an unlock token.</summary>
    public bool Online { get; init; }

    /// <summary>Access keys: when access ends (null: never).</summary>
    public DateTimeOffset? Expires { get; init; }

    /// <summary>Access keys: this key's limit on what it may send back (spec 7.9.1); null when it has none.</summary>
    public JazminEditLimit? Edit { get; init; }

    /// <summary>Access keys: an older release lost this key's limit, so it may send nothing until the owner grants it again.</summary>
    public bool EditLost { get; init; }

    /// <summary>Owner only: the columns of each column group ("*" holds the columns of no named group).</summary>
    public IReadOnlyDictionary<string, IReadOnlyList<string>>? GroupColumns { get; init; }
}

/// <summary>What can be read without a key (see <see cref="JazminFile.Inspect"/>).</summary>
public sealed record JazminFileInfo(string FileId, string Version, bool Encrypted, bool PasswordProtected, bool AccessControlled, bool Appended);

/// <summary>An online grant's unlock token, for key services that store them.</summary>
public sealed record JazminUnlockTokenInfo(string KeyId, string? Label, DateTimeOffset? Expires, string Token);

/// <summary>
/// An online lock's unlock token (<see cref="JazminFile.ListFileUnlockTokens"/>), for a key service that stores them:
/// <paramref name="KeyService"/> is the lock's own (spec 6.8.2), when it names one.
/// </summary>
public sealed record JazminFileUnlockTokenInfo(string LockId, JazminLockKind Kind, string? KeyService, string Token);
