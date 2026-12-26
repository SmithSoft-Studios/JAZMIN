using System.Globalization;
using System.Security.Cryptography;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Jazmin.Format;

namespace Jazmin;

/// <summary>
/// A file to embed in a JAZMIN file (spec 6.8). Give <see cref="Content"/> (bytes) or
/// <see cref="FilePath"/> (a file on disk, read in blocks).
/// </summary>
public sealed class JazminFileInput
{
    public JazminFileInput(string path, byte[] content)
    {
        Path = path;
        Content = content ?? throw new ArgumentNullException(nameof(content));
    }

    private JazminFileInput(string path, string filePath)
    {
        Path = path;
        FilePath = filePath;
    }

    /// <summary>
    /// A file read from disk (block by block, so it is never fully in memory), with any of the settings below:
    /// <c>new JazminFileInput("contract.pdf", new FileInfo("./contract.pdf")) { Lock = "contracts" }</c>.
    /// </summary>
    public JazminFileInput(string path, FileInfo file)
        : this(path, (file ?? throw new ArgumentNullException(nameof(file))).FullName)
    {
    }

    /// <summary>A file read from disk (block by block, so it is never fully in memory).</summary>
    public static JazminFileInput FromFile(string path, string filePath, IReadOnlyList<string>? groups = null, string? type = null) =>
        new(path, filePath) { Groups = groups, Type = type };

    /// <summary>A file read from disk, with what viewers may do with it.</summary>
    public static JazminFileInput FromFile(string path, string filePath, IReadOnlyList<string>? groups, string? type, JazminFileActions? actions) =>
        new(path, filePath) { Groups = groups, Type = type, Actions = actions };

    /// <summary>Relative path with '/' separators, e.g. "img/logo.png".</summary>
    public string Path { get; }

    public byte[]? Content { get; }

    public string? FilePath { get; }

    /// <summary>Media type (default: from the extension).</summary>
    public string? Type { get; init; }

    /// <summary>Groups that may see the file: null or ["*"] for everyone with a key, or partition / named file-group names.</summary>
    public IReadOnlyList<string>? Groups { get; init; }

    /// <summary>What viewers may do with the file (format 1.4): null allows everything.</summary>
    public JazminFileActions? Actions { get; init; }

    /// <summary>
    /// Access-controlled files: actions for some of the file's groups, instead of <see cref="Actions"/> (1.7). A key that
    /// sees the file through several groups may do what any of them allows.
    /// </summary>
    public IReadOnlyDictionary<string, JazminFileActions>? GroupActions { get; init; }

    /// <summary>
    /// Shared files: the id of the lock (one of <see cref="JazminWriteOptions.Locks"/>) that must be opened before the
    /// file is (1.7, spec 6.8.1).
    /// </summary>
    public string? Lock { get; init; }

    /// <summary>
    /// Access-controlled files: the file is one of the document's pages, which only keys that see the file know of (1.7,
    /// spec 6.8), written in each of its groups' directories. Leave <see cref="JazminPage.Path"/> out: the page is this
    /// file. A page every key may know of goes in <see cref="JazminPackage.Pages"/> instead.
    /// </summary>
    public JazminPage? Page { get; init; }
}

/// <summary>An embedded file visible to the current key.</summary>
public sealed record JazminEmbeddedFile(string Path, string Type, long Size, string Sha256, IReadOnlyList<string>? Groups)
{
    /// <summary>
    /// What viewers may do with the file, when its writer set it (format 1.4); null allows everything. Seen through
    /// several groups, what any of them allows.
    /// </summary>
    public JazminFileActions? Actions { get; init; }

    /// <summary>The owner of an access-controlled file: each group's actions, when they differ (1.7); else null.</summary>
    public IReadOnlyDictionary<string, JazminFileActions?>? GroupActions { get; init; }

    /// <summary>
    /// The file's lock, when it has one (1.7): reading it throws <see cref="JazminFileLockedException"/> until
    /// <see cref="JazminReader.Unlock"/> opens the lock.
    /// </summary>
    public JazminLockInfo? Lock { get; init; }

    /// <summary>The file's page in its group's directory (1.7, spec 6.8), when it has one; <see cref="JazminPage.Path"/> is null.</summary>
    public JazminPage? Page { get; init; }
}

/// <summary>
/// What viewers may do with an embedded file (spec 6.8, format 1.4). Each is allowed when null. These steer viewers
/// (the JAZMIN viewer, editor extensions): a key that sees a file can always read it with the library.
/// </summary>
public sealed record JazminFileActions
{
    /// <summary>Open (show) the file in a viewer.</summary>
    public bool? Open { get; init; }

    /// <summary>Save (download) the file as it is.</summary>
    public bool? Save { get; init; }

    /// <summary>Print the page.</summary>
    public bool? Print { get; init; }

    /// <summary>Save the page as PDF; false refuses it. <see cref="PdfSettings"/> allows it with those page settings.</summary>
    public bool? Pdf { get; init; }

    /// <summary>The page settings for the page's PDFs, over the package's (stored as pdf: { ... }).</summary>
    public JazminPdfSettings? PdfSettings { get; init; }

    /// <summary>Save the page as an image.</summary>
    public bool? Image { get; init; }

    /// <summary>List the file among the file's files; false keeps out of viewers' lists one the document page uses (1.7).</summary>
    public bool? List { get; init; }
}

/// <summary>Page settings for a document's PDFs (spec 6.8): each optional, checked when written.</summary>
public sealed record JazminPdfSettings
{
    /// <summary>A0 to A6, Letter, Legal, Tabloid or Ledger (default A4).</summary>
    public string? Format { get; init; }

    public bool? Landscape { get; init; }

    public JazminPdfMargin? Margin { get; init; }

    /// <summary>0.1 to 2 (default 1).</summary>
    public double? Scale { get; init; }

    /// <summary>Print background colours and images (default true).</summary>
    public bool? PrintBackground { get; init; }

    /// <summary>The page's CSS @page size wins over <see cref="Format"/> (stored as preferCSSPageSize).</summary>
    public bool? PreferCssPageSize { get; init; }
}

/// <summary>Page margins: lengths such as "12mm", "1cm", "0.5in" or "20px".</summary>
public sealed record JazminPdfMargin
{
    public string? Top { get; init; }

    public string? Right { get; init; }

    public string? Bottom { get; init; }

    public string? Left { get; init; }
}

/// <summary>Settings for viewers that render a file's embedded website.</summary>
public sealed class JazminPackage
{
    public string? Entry { get; init; }

    public string? Title { get; init; }

    /// <summary>https origins the rendered page may contact.</summary>
    public IReadOnlyList<string>? AllowedOrigins { get; init; }

    public bool? AllowWasm { get; init; }

    /// <summary>The document's page settings for PDFs (format 1.4).</summary>
    public JazminPdfSettings? Pdf { get; init; }

    /// <summary>What the document may change (format 1.4, spec 7.9).</summary>
    public JazminEditSettings? Edit { get; init; }

    /// <summary>The owner's key service for the file's online locks (1.7, spec 6.8.2): an https address viewers sign in at.</summary>
    public string? KeyService { get; init; }

    /// <summary>
    /// How viewers show masked columns' revealed values (1.7, spec 7.6.8), by masked column name: one value or the whole
    /// column, for how long, and when they are masked again.
    /// </summary>
    public IReadOnlyDictionary<string, JazminMaskView>? Masks { get; init; }

    /// <summary>
    /// The document needs the network (1.7, spec 6.8): viewers say it needs to be online. Needs <see cref="AllowedOrigins"/>,
    /// the sites it loads from. Null: not said.
    /// </summary>
    public JazminOnline? Online { get; init; }

    /// <summary>
    /// The document's pages, in order (1.7, spec 6.8): viewers show each as a tab. <see cref="Entry"/>, the page that
    /// opens first (and the one older viewers show), must be one of them; writers set it to the first when it is left
    /// out. Every key reads these settings: a page whose name only some keys may know goes in its file group's directory
    /// (<see cref="JazminFileInput.Page"/>).
    /// </summary>
    public IReadOnlyList<JazminPage>? Pages { get; init; }

    /// <summary>
    /// The document's own files (1.7, spec 6.8): stored paths, or folders ending in '/', of the scripts, styles, fonts
    /// and images its pages load. Viewers leave them, and the pages, out of their lists of the file's files.
    /// </summary>
    public IReadOnlyList<string>? Files { get; init; }
}

/// <summary>
/// One of a document's pages (1.7, spec 6.8): a stored HTML page shown as a tab, with its own settings over the
/// package's. In <see cref="JazminPackage.Pages"/> give <see cref="Path"/>; as a file's page in its group's directory
/// (<see cref="JazminFileInput.Page"/>) leave it out, and <see cref="Order"/> places it among the tabs.
/// </summary>
public sealed record JazminPage
{
    /// <summary>The page's stored path (package pages only).</summary>
    public string? Path { get; init; }

    /// <summary>The tab's name (required).</summary>
    public string? Title { get; init; }

    /// <summary>Whether this page needs the network, over the package's <see cref="JazminPackage.Online"/>; needs <see cref="JazminPackage.AllowedOrigins"/>.</summary>
    public JazminOnline? Online { get; init; }

    /// <summary>The table the page's queries read when they name none (else the file's first table).</summary>
    public string? Table { get; init; }

    /// <summary>Page settings for this page's PDFs, over the package's <see cref="JazminPackage.Pdf"/>.</summary>
    public JazminPdfSettings? Pdf { get; init; }

    /// <summary>
    /// The page's buttons, over the page file's own actions: only <see cref="JazminFileActions.Print"/>,
    /// <see cref="JazminFileActions.Pdf"/> and <see cref="JazminFileActions.Image"/> (the page's PDF settings go in
    /// <see cref="Pdf"/>).
    /// </summary>
    public JazminFileActions? Actions { get; init; }

    /// <summary>A page in a file group's directory only: its place among the tabs, after the package's pages (those without one last, then by path).</summary>
    public int? Order { get; init; }
}

/// <summary>How much a document needs the network (spec 6.8).</summary>
public enum JazminOnline
{
    /// <summary>It works offline with less, such as a font that falls back.</summary>
    Optional,

    /// <summary>It doesn't work offline: it loads what it needs from its allowed origins.</summary>
    Required,
}

/// <summary>Validation, media types and the stored-content model for embedded files (spec 6.8).</summary>
internal static class EmbeddedFiles
{
    public const int BlockSize = 256 * 1024;
    public const string Everyone = "*";

    private static readonly Dictionary<string, string> Mime = new(StringComparer.OrdinalIgnoreCase)
    {
        [".html"] = "text/html", [".htm"] = "text/html", [".css"] = "text/css", [".js"] = "text/javascript", [".mjs"] = "text/javascript",
        [".json"] = "application/json", [".txt"] = "text/plain", [".csv"] = "text/csv", [".xml"] = "application/xml", [".svg"] = "image/svg+xml",
        [".png"] = "image/png", [".jpg"] = "image/jpeg", [".jpeg"] = "image/jpeg", [".gif"] = "image/gif", [".webp"] = "image/webp", [".ico"] = "image/x-icon",
        [".woff2"] = "font/woff2", [".woff"] = "font/woff", [".ttf"] = "font/ttf", [".otf"] = "font/otf", [".pdf"] = "application/pdf",
        [".mp4"] = "video/mp4", [".webm"] = "video/webm", [".mp3"] = "audio/mpeg", [".ogg"] = "audio/ogg", [".wav"] = "audio/wav", [".zip"] = "application/zip",
    };

    public static string MediaType(string path) => Mime.TryGetValue(System.IO.Path.GetExtension(path), out var type) ? type : "application/octet-stream";

    public static string ValidatePath(string? path)
    {
        if (string.IsNullOrEmpty(path) || path.Length > 1024) throw new JazminValidationException("A file path must be 1 to 1024 characters");
        if (path.Contains('\\') || path.Split('/').Any(s => s is "" or "." or ".."))
            throw new JazminValidationException($"Invalid file path '{path}': use relative paths with '/' and no empty, '.' or '..' segments");
        return path;
    }

    public static List<string> NormalizeGroups(IReadOnlyList<string>? groups, string path)
    {
        if (groups is null) return [Everyone];
        if (groups.Count == 0) throw new JazminValidationException($"File '{path}': groups must be null, [\"*\"] or a non-empty list");
        var names = groups.Distinct(StringComparer.Ordinal).ToList();
        foreach (var g in names)
            if (g.Length is 0 or > 256) throw new JazminValidationException($"File '{path}': invalid group name '{g}'");
        if (names.Contains(Everyone)) return [Everyone];
        names.Sort(StringComparer.Ordinal);
        return names;
    }

    /// <summary>Validates package settings against the stored paths; returns the header JSON or null.</summary>
    public static JsonObject? PackageJson(JazminPackage? package, ICollection<string> paths, IReadOnlyCollection<string> tables)
    {
        if (package is null) return null;
        var json = new JsonObject();
        if (package.Entry is not null && !paths.Contains(package.Entry)) throw new JazminValidationException($"package.entry '{package.Entry}' is not one of the stored files");
        var pages = package.Pages is { } given ? PagesJson(given, paths, tables, package.AllowedOrigins is { Count: > 0 }) : null;
        // With pages, the entry is one of them: the first when none is given.
        var entry = package.Entry ?? (pages is { Count: > 0 } ? package.Pages![0].Path : null);
        if (entry is not null)
        {
            if (pages is not null && !package.Pages!.Any(p => p.Path == entry)) throw new JazminValidationException($"package.entry '{entry}' is not one of package.pages");
            json["entry"] = entry;
        }
        if (package.Title is not null) json["title"] = package.Title;
        if (package.AllowedOrigins is not null)
        {
            var origins = new JsonArray();
            foreach (var o in package.AllowedOrigins)
            {
                if (!IsHttpsOrigin(o))
                    throw new JazminValidationException($"package.allowedOrigins: '{o}' must be an https origin such as https://api.example.com");
                origins.Add(o);
            }
            json["allowedOrigins"] = origins;
        }
        if (package.AllowWasm is { } wasm) json["allowWasm"] = wasm;
        if (package.Pdf is { } pdf) json["pdf"] = PdfJson(pdf, "package.pdf");
        if (package.Edit is { } edit) json["edit"] = Changes.EditJson(edit);
        if (package.KeyService is { } keyService) json["keyService"] = CheckKeyService(keyService, "package.keyService");
        if (package.Masks is { } masks) json["masks"] = Jazmin.Masks.PackageJson(masks);
        if (package.Online is { } online)
        {
            if (package.AllowedOrigins is not { Count: > 0 })
                throw new JazminValidationException("package.online needs AllowedOrigins: the https origins the document loads from");
            json["online"] = OnlineText(online);
        }
        if (pages is not null) json["pages"] = pages;
        if (package.Files is { } files)
        {
            var list = new JsonArray();
            var seen = new HashSet<string>(StringComparer.Ordinal);
            foreach (var p in files)
            {
                CheckOwnFile(p, paths);
                if (!seen.Add(p)) throw new JazminValidationException($"package.files: '{p}' is listed twice");
                list.Add(p);
            }
            json["files"] = list;
        }
        return json;
    }

    private static string OnlineText(JazminOnline online) => online == JazminOnline.Required ? "required" : "optional";

    private static JazminOnline? OnlineFrom(JsonNode? node) => TextOf(node) switch { "required" => JazminOnline.Required, "optional" => JazminOnline.Optional, _ => null };

    /// <summary>Checks package.pages (spec 6.8): stored paths, each once, each page's settings; returns their JSON.</summary>
    private static JsonArray PagesJson(IReadOnlyList<JazminPage> pages, ICollection<string> paths, IReadOnlyCollection<string> tables, bool hasOrigins)
    {
        if (pages.Count == 0) throw new JazminValidationException("package.pages must be a non-empty array of pages: { path, title }");
        var json = new JsonArray();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        for (var i = 0; i < pages.Count; i++)
        {
            var page = pages[i] ?? throw new JazminValidationException($"package.pages[{i}] must be a page: {{ path, title }}");
            if (page.Path is null) throw new JazminValidationException($"package.pages[{i}].path is required");
            if (!paths.Contains(page.Path)) throw new JazminValidationException($"package.pages[{i}].path '{page.Path}' is not one of the stored files");
            if (!seen.Add(page.Path)) throw new JazminValidationException($"package.pages: '{page.Path}' is listed twice");
            json.Add(PageJson(page, $"package.pages[{i}]", tables, hasOrigins, directory: false));
        }
        return json;
    }

    /// <summary>Checks a file's page in its groups' directories (spec 6.8) and returns its JSON.</summary>
    public static JsonObject DirectoryPageJson(JazminPage page, string path, IReadOnlyCollection<string> tables, bool hasOrigins) =>
        PageJson(page, $"File '{path}': page", tables, hasOrigins, directory: true);

    /// <summary>A page's settings as stored; <paramref name="where"/> names it in errors.</summary>
    private static JsonObject PageJson(JazminPage page, string where, IReadOnlyCollection<string> tables, bool hasOrigins, bool directory)
    {
        var json = new JsonObject();
        if (directory)
        {
            if (page.Path is not null) throw new JazminValidationException($"{where}.path is not used: the page is the file itself");
        }
        else json["path"] = page.Path;
        if (string.IsNullOrEmpty(page.Title)) throw new JazminValidationException($"{where}.title is required");
        json["title"] = page.Title;
        if (page.Online is { } online)
        {
            if (!hasOrigins) throw new JazminValidationException($"{where}.online needs allowedOrigins");
            json["online"] = OnlineText(online);
        }
        if (page.Table is { } table)
        {
            if (!tables.Contains(table)) throw new JazminValidationException($"{where}.table '{table}' is not a table of the file");
            json["table"] = table;
        }
        if (page.Pdf is { } pdf) json["pdf"] = PdfJson(pdf, $"{where}.pdf");
        if (page.Actions is { } actions)
        {
            foreach (var (name, set) in new[] { ("open", actions.Open is not null), ("save", actions.Save is not null), ("list", actions.List is not null) })
                if (set) throw new JazminValidationException($"{where}.actions: unknown action '{name}' (print, pdf, image)");
            if (actions.PdfSettings is not null) throw new JazminValidationException($"{where}.actions.pdf must be true or false");
            var buttons = new JsonObject();
            if (actions.Print is { } print) buttons["print"] = print;
            if (actions.Pdf is { } asPdf) buttons["pdf"] = asPdf;
            if (actions.Image is { } image) buttons["image"] = image;
            if (buttons.Count > 0) json["actions"] = buttons;
        }
        if (page.Order is { } order)
        {
            if (!directory) throw new JazminValidationException($"{where}.order is only for a page in a file group's directory");
            json["order"] = order;
        }
        return json;
    }

    /// <summary>One of package.files: a stored path, or a folder (ending in '/') some stored file is in.</summary>
    private static void CheckOwnFile(string? p, ICollection<string> paths)
    {
        if (p is { Length: > 0 } && p[^1] == '/')
        {
            if (!paths.Any(stored => stored.StartsWith(p, StringComparison.Ordinal))) throw new JazminValidationException($"package.files: no stored file is in the folder '{p}'");
        }
        else if (p is null || !paths.Contains(p)) throw new JazminValidationException($"package.files: '{p}' is not one of the stored files");
    }

    /// <summary>
    /// Package settings an append keeps as the file has them: the files they name must still be stored (the entry, the
    /// pages, the document's own files).
    /// </summary>
    public static void CheckStored(JsonObject package, ICollection<string> paths)
    {
        if (TextOf(package["entry"]) is { } entry && !paths.Contains(entry))
            throw new JazminValidationException($"package.entry '{entry}' is not one of the stored files");
        if (package["pages"] is JsonArray pages)
        {
            for (var i = 0; i < pages.Count; i++)
                if (TextOf((pages[i] as JsonObject)?["path"]) is { } path && !paths.Contains(path))
                    throw new JazminValidationException($"package.pages[{i}].path '{path}' is not one of the stored files");
        }
        if (package["files"] is JsonArray files)
            foreach (var p in files.Select(TextOf).OfType<string>()) CheckOwnFile(p, paths);
    }

    /// <summary>The paths of package.pages, as stored.</summary>
    public static HashSet<string> PagePaths(JsonObject? package) =>
        package?["pages"] is JsonArray pages ? pages.Select(p => TextOf((p as JsonObject)?["path"])).OfType<string>().ToHashSet(StringComparer.Ordinal) : [];

    /// <summary>
    /// A page read from a file, leniently: members of the wrong type are left out; null without its required ones (a
    /// path in package.pages, a title). A directory page has no path, and may have an order.
    /// </summary>
    public static JazminPage? PageFrom(JsonNode? json, bool directory)
    {
        if (json is not JsonObject o) return null;
        var path = directory ? null : TextOf(o["path"]);
        var title = TextOf(o["title"]);
        if (title is null || (!directory && path is null)) return null;
        return new JazminPage
        {
            Path = path,
            Title = title,
            Online = OnlineFrom(o["online"]),
            Table = TextOf(o["table"]),
            Pdf = o["pdf"] is JsonObject pdf ? PdfFrom(pdf, strict: false) : null,
            Actions = PageActionsFrom(o["actions"]),
            Order = directory && o["order"] is JsonValue v && v.TryGetValue<int>(out var order) ? order : null,
        };
    }

    private static bool? FlagOf(JsonNode? n) => n is JsonValue v && v.TryGetValue<bool>(out var b) ? b : null;

    /// <summary>A page's buttons as a reader takes them: print, pdf and image, each true or false; null when none.</summary>
    private static JazminFileActions? PageActionsFrom(JsonNode? json)
    {
        if (json is not JsonObject o) return null;
        var actions = new JazminFileActions { Print = FlagOf(o["print"]), Pdf = FlagOf(o["pdf"]), Image = FlagOf(o["image"]) };
        return actions == new JazminFileActions() ? null : actions;
    }

    /// <summary>
    /// A key service's address (spec 6.8.2): an https URL (or http on a loopback host, for development) without a user
    /// name, password or fragment; else null.
    /// </summary>
    private static string? TextOf(JsonNode? node) => node is JsonValue v && v.TryGetValue<string>(out var text) ? text : null;

    public static string? KeyServiceAddress(JsonNode? value) =>
        value is JsonValue v && v.TryGetValue<string>(out var text) ? KeyServiceAddress(text) : null;

    public static string? KeyServiceAddress(string? text) =>
        Uri.TryCreate(text, UriKind.Absolute, out var uri) && (uri.Scheme == Uri.UriSchemeHttps || (uri.Scheme == Uri.UriSchemeHttp && uri.Host is "localhost" or "127.0.0.1" or "[::1]"))
            && uri.UserInfo.Length == 0 && uri.Fragment.Length == 0
            && !text!.Contains('#') ? uri.AbsoluteUri : null;

    /// <summary>Checks a key service's address given to a writer; returns it as a URL's text.</summary>
    public static string CheckKeyService(string value, string where) => KeyServiceAddress(value)
        ?? throw new JazminValidationException($"{where} must be an https address without a user name, password or #fragment, such as https://keys.example.com/unlock");

    /// <summary>
    /// Whether <paramref name="o"/> is a clean https origin, the only thing package.allowedOrigins may hold (spec 6.8):
    /// an absolute https URL that is exactly its own origin (no path, query, fragment or userinfo). A document's
    /// Content-Security-Policy is built from these, so anything else (http, a bare word, '*', or a string with a ';'
    /// that would inject a directive) must never reach the policy.
    /// </summary>
    public static bool IsHttpsOrigin(string? o) =>
        o is not null && Uri.TryCreate(o, UriKind.Absolute, out var uri) && uri.Scheme == "https" && $"{uri.Scheme}://{uri.Authority}" == o;

    /// <summary>
    /// The package settings as a file has them, read leniently: a setting of the wrong type (a damaged file's) is left
    /// out, as the JavaScript reader, which gives them as they are, leaves it to whoever uses them. A file written by
    /// another tool may hold allowedOrigins entries a conformant writer refuses; only clean https origins are kept, so
    /// no consumer (a server policy, rendering) can be widened by a crafted file.
    /// </summary>
    public static JazminPackage? PackageFrom(JsonNode? json) => json is not JsonObject o ? null : new JazminPackage
    {
        Entry = TextOf(o["entry"]),
        Title = TextOf(o["title"]),
        AllowedOrigins = o["allowedOrigins"] is JsonArray a ? a.Select(TextOf).OfType<string>().Where(IsHttpsOrigin).ToList() : null,
        AllowWasm = o["allowWasm"] is JsonValue wasm && wasm.TryGetValue<bool>(out var allow) ? allow : null,
        Pdf = o["pdf"] is JsonObject pdf ? PdfFrom(pdf, strict: false) : null,
        Edit = Changes.EditFrom(o["edit"] ?? o["editByKey"]), // a file with limits per key stores it as editByKey (spec 7.9.1)
        KeyService = KeyServiceAddress(o["keyService"]),
        Masks = Jazmin.Masks.PackageFrom(o["masks"]),
        Online = (o["online"] as JsonValue)?.TryGetValue<string>(out var online) == true
            ? online switch { "required" => JazminOnline.Required, "optional" => JazminOnline.Optional, _ => null } : null,
        Pages = o["pages"] is JsonArray pages ? pages.Select(p => PageFrom(p, directory: false)).OfType<JazminPage>().ToList() : null,
        Files = o["files"] is JsonArray files ? files.Select(TextOf).OfType<string>().ToList() : null,
    };

    private static readonly string[] PdfFormats = ["A0", "A1", "A2", "A3", "A4", "A5", "A6", "Letter", "Legal", "Tabloid", "Ledger"];
    // Digits of ASCII, and \z: in a .NET pattern \d is a digit of any script, and $ also matches before a line feed
    // that ends the text. Neither is a length, and the JavaScript library takes neither.
    private static readonly Regex CssLength = new(@"^(?:0|[0-9]+(?:\.[0-9]+)?(?:px|in|cm|mm))\z", RegexOptions.CultureInvariant);
    private static readonly string[] Sides = ["top", "right", "bottom", "left"];

    /// <summary>Checks page settings and returns their JSON (spec 6.8); <paramref name="where"/> names them in errors.</summary>
    public static JsonObject PdfJson(JazminPdfSettings pdf, string where)
    {
        var json = new JsonObject();
        if (pdf.Format is { } format)
        {
            if (!PdfFormats.Contains(format, StringComparer.Ordinal))
                throw new JazminValidationException($"{where}.format: '{format}' is not one of {string.Join(", ", PdfFormats)}");
            json["format"] = format;
        }
        if (pdf.Landscape is { } landscape) json["landscape"] = landscape;
        if (pdf.Margin is { } margin)
        {
            var sides = new JsonObject();
            foreach (var (side, length) in new[] { ("top", margin.Top), ("right", margin.Right), ("bottom", margin.Bottom), ("left", margin.Left) })
            {
                if (length is null) continue;
                if (!CssLength.IsMatch(length))
                    throw new JazminValidationException($"{where}.margin.{side}: '{length}' must be a length such as 12mm, 1cm, 0.5in or 20px");
                sides[side] = length;
            }
            json["margin"] = sides;
        }
        if (pdf.Scale is { } scale)
        {
            if (!(scale >= 0.1 && scale <= 2)) throw new JazminValidationException($"{where}.scale must be a number from 0.1 to 2");
            json["scale"] = scale;
        }
        if (pdf.PrintBackground is { } background) json["printBackground"] = background;
        if (pdf.PreferCssPageSize is { } css) json["preferCSSPageSize"] = css;
        return json;
    }

    /// <summary>
    /// Page settings read from a file: strict, null when any is unknown or of the wrong type (a file's actions then
    /// allow PDFs with the viewer's own settings, as the JavaScript library); otherwise the ones this library knows.
    /// </summary>
    public static JazminPdfSettings? PdfFrom(JsonObject o, bool strict)
    {
        static bool? Flag(JsonNode? n) => n is JsonValue v && v.TryGetValue<bool>(out var b) ? b : null;
        var bad = false;
        string? format = null;
        bool? landscape = null, background = null, css = null;
        double? scale = null;
        JazminPdfMargin? margin = null;
        foreach (var (name, value) in o)
        {
            switch (name)
            {
                case "format":
                    format = value is JsonValue fv && fv.TryGetValue<string>(out var f) && PdfFormats.Contains(f, StringComparer.Ordinal) ? f : null;
                    bad |= format is null;
                    break;
                case "landscape": landscape = Flag(value); bad |= landscape is null; break;
                case "printBackground": background = Flag(value); bad |= background is null; break;
                case "preferCSSPageSize": css = Flag(value); bad |= css is null; break;
                case "scale":
                    scale = value is JsonValue sv && sv.TryGetValue<double>(out var s) && s >= 0.1 && s <= 2 ? s : null;
                    bad |= scale is null;
                    break;
                case "margin":
                    if (value is not JsonObject m || m.Any(p => !Sides.Contains(p.Key) || p.Value is not JsonValue lv || !lv.TryGetValue<string>(out var l) || !CssLength.IsMatch(l)))
                    {
                        bad = true;
                        break;
                    }
                    margin = new JazminPdfMargin { Top = (string?)m["top"], Right = (string?)m["right"], Bottom = (string?)m["bottom"], Left = (string?)m["left"] };
                    break;
                default:
                    bad = true;
                    break;
            }
        }
        if (bad && strict) return null;
        return new JazminPdfSettings { Format = format, Landscape = landscape, Margin = margin, Scale = scale, PrintBackground = background, PreferCssPageSize = css };
    }

    /// <summary>Checks a file's actions and returns their JSON, or null when none is set (spec 6.8).</summary>
    public static JsonObject? ActionsJson(JazminFileActions? actions, string path)
    {
        if (actions is null) return null;
        var json = new JsonObject();
        if (actions.Open is { } open) json["open"] = open;
        if (actions.Save is { } save) json["save"] = save;
        if (actions.Print is { } print) json["print"] = print;
        if (actions.PdfSettings is { } settings)
        {
            if (actions.Pdf == false) throw new JazminValidationException($"File '{path}': actions.Pdf is false but PdfSettings are given");
            json["pdf"] = PdfJson(settings, $"File '{path}': actions.pdf");
        }
        else if (actions.Pdf is { } pdf) json["pdf"] = pdf;
        if (actions.Image is { } image) json["image"] = image;
        if (actions.List is { } list) json["list"] = list;
        return json.Count > 0 ? json : null;
    }

    private static readonly string[] Flags = ["open", "save", "print", "image", "list"];

    /// <summary>
    /// Actions seen through two file groups, as one: an action is allowed when either allows it (an action left out is
    /// allowed); page settings for PDFs are the first's that allows them. Null allows everything.
    /// </summary>
    public static JsonObject? MergeActions(JsonObject? a, JsonObject? b)
    {
        if (a is null || b is null) return null;
        var merged = new JsonObject();
        foreach (var name in Flags)
            if (a[name] is JsonValue x && b[name] is JsonValue y) merged[name] = x.GetValue<bool>() || y.GetValue<bool>();
        if (a["pdf"] is { } pa && b["pdf"] is { } pb) merged["pdf"] = (pa is JsonValue v && v.TryGetValue<bool>(out var off) && !off ? pb : pa).DeepClone();
        return merged.Count > 0 ? merged : null;
    }

    /// <summary>A file's actions as a reader takes them: the ones it knows, of the right types; null when none.</summary>
    public static JazminFileActions? ActionsFrom(JsonNode? json)
    {
        if (json is not JsonObject o) return null;
        static bool? Flag(JsonNode? n) => n is JsonValue v && v.TryGetValue<bool>(out var b) ? b : null;
        bool? pdf = Flag(o["pdf"]);
        JazminPdfSettings? settings = null;
        if (o["pdf"] is JsonObject p)
        {
            settings = PdfFrom(p, strict: true);
            pdf = settings is null ? true : null; // settings it doesn't know: allowed, with the viewer's own
        }
        var actions = new JazminFileActions { Open = Flag(o["open"]), Save = Flag(o["save"]), Print = Flag(o["print"]), Pdf = pdf, PdfSettings = settings, Image = Flag(o["image"]), List = Flag(o["list"]) };
        return actions == new JazminFileActions() ? null : actions;
    }
}

/// <summary>A file to store: metadata, its SHA-256, and a block reader (from bytes, disk, or an older version).</summary>
internal sealed class FileSource
{
    public required string Path { get; init; }
    public required string Type { get; init; }
    public required List<string> Groups { get; init; }
    public JsonObject? Actions { get; init; }
    public Dictionary<string, JsonObject?>? GroupActions { get; init; }
    public string? Lock { get; init; }
    public JazminPage? Page { get; init; }
    public required long Size { get; init; }
    public required string Sha256 { get; init; }
    public required Func<long, int, byte[]> Read { get; init; }

    public static FileSource From(JazminFileInput input)
    {
        var path = EmbeddedFiles.ValidatePath(input.Path);
        var type = input.Type ?? EmbeddedFiles.MediaType(path);
        var groups = EmbeddedFiles.NormalizeGroups(input.Groups, path);
        var actions = EmbeddedFiles.ActionsJson(input.Actions, path);
        Dictionary<string, JsonObject?>? groupActions = null;
        foreach (var (group, given) in input.GroupActions ?? new Dictionary<string, JazminFileActions>())
        {
            if (!groups.Contains(group)) throw new JazminValidationException($"File '{path}': GroupActions: '{group}' is not one of the file's groups ({string.Join(", ", groups)})");
            (groupActions ??= new(StringComparer.Ordinal))[group] = EmbeddedFiles.ActionsJson(given, path);
        }
        if (input.Lock is { Length: < 1 or > 64 }) throw new JazminValidationException($"File '{path}': Lock must be a lock id (1 to 64 characters)");
        var lockId = input.Lock;
        if ((input.Content is null) == (input.FilePath is null)) throw new JazminValidationException($"File '{path}': supply exactly one of content or file");
        if (input.Content is { } bytes)
        {
            return new FileSource
            {
                Path = path, Type = type, Groups = groups, Actions = actions, GroupActions = groupActions, Lock = lockId, Page = input.Page, Size = bytes.Length,
                Sha256 = Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant(),
                Read = (offset, length) => bytes.AsSpan((int)offset, length).ToArray(),
            };
        }
        var disk = input.FilePath!;
        string sha;
        long size;
        using (var stream = File.OpenRead(disk))
        {
            size = stream.Length;
            sha = Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant();
        }
        return new FileSource
        {
            Path = path, Type = type, Groups = groups, Actions = actions, GroupActions = groupActions, Lock = lockId, Page = input.Page, Size = size, Sha256 = sha,
            Read = (offset, length) =>
            {
                using var stream = File.OpenRead(disk);
                stream.Position = offset;
                var buffer = new byte[length];
                stream.ReadExactly(buffer);
                return buffer;
            },
        };
    }
}

/// <summary>A stored content (spec 6.8): one per distinct SHA-256, split into blocks.</summary>
internal sealed class StoredContent
{
    public required int Id { get; init; }
    public required long Size { get; init; }
    public required string Sha256 { get; init; }
    public int BlockSize { get; init; } = EmbeddedFiles.BlockSize;
    public byte[]? Key { get; init; }

    /// <summary>The content's lock (spec 6.8.1): directories then hold its key sealed under the lock's key, not <see cref="Key"/>.</summary>
    public string? Lock { get; init; }

    public required List<(long Offset, int Length, string? Digest)> Blocks { get; init; }

    public JsonObject ToJson()
    {
        var json = new JsonObject { ["id"] = Id, ["size"] = Size, ["sha256"] = Sha256, ["blockSize"] = BlockSize };
        if (Lock is not null) json["lock"] = Lock;
        else if (Key is not null) json["key"] = Convert.ToBase64String(Key);
        json["blocks"] = new JsonArray(Blocks.Select(b =>
        {
            var block = new JsonObject { ["offset"] = b.Offset, ["length"] = b.Length };
            if (b.Digest is not null) block["digest"] = b.Digest;
            return (JsonNode?)block;
        }).ToArray());
        return json;
    }

    /// <summary>Parses an embedded-file directory read from a file (spec 6.8), checking its shape before it is used.</summary>
    public static JsonObject CheckDirectory(string text)
    {
        static bool Count(JsonNode? n, long max = long.MaxValue) => n is JsonValue v && v.TryGetValue<long>(out var x) && x >= 0 && x <= max;
        static bool Text(JsonNode? n) => n is JsonValue v && v.TryGetValue<string>(out _);
        static bool Base64(JsonNode? n) => Text(n) && Convert.TryFromBase64String((string)n!, new byte[((string)n!).Length], out _);
        static bool Content(JsonNode? c)
        {
            if (c is not JsonObject o || !Count(o["id"], int.MaxValue) || !Count(o["size"]) || !Text(o["sha256"]) || o["blocks"] is not JsonArray blocks) return false;
            if (o["blockSize"] is { } bs && !(Count(bs, int.MaxValue) && (long)bs > 0)) return false;
            var blockSize = (long?)o["blockSize"] ?? EmbeddedFiles.BlockSize;
            return (o["key"] is null || Base64(o["key"]))
                && (o["lock"] is null || Text(o["lock"]) && o["key"] is null)
                && blocks.Count == ((long)o["size"]! + blockSize - 1) / blockSize
                && blocks.All(b => b is JsonObject bo && Count(bo["offset"]) && Count(bo["length"], int.MaxValue) && (bo["digest"] is null || Base64(bo["digest"])));
        }
        static bool Entry(JsonNode? f) => f is JsonObject o && Text(o["path"]) && Text(o["type"]) && Count(o["content"], int.MaxValue)
            && (o["groups"] is null || o["groups"] is JsonArray g && g.All(Text));
        static bool Lock(JsonNode? l) => l is JsonObject o && Text(o["id"]) && Locks.KindFrom(o["kind"] is JsonValue k && k.TryGetValue<string>(out var kind) ? kind : null) is not null
            && Base64(o["salt"]) && (o["iterations"] is null || Count(o["iterations"], int.MaxValue)) && o["keys"] is JsonObject keys && keys.All(p => Base64(p.Value));

        var json = Values.ParseJson(text, "An embedded-file directory", uniqueNames: true) as JsonObject;
        if (json?["contents"] is not JsonArray contents || json["files"] is not JsonArray files || !contents.All(Content) || !files.All(Entry)
            || json["locks"] is not (null or JsonArray) || json["locks"] is JsonArray locks && !locks.All(Lock))
            throw new JazminFormatException("An embedded-file directory is malformed");
        return json;
    }

    public static StoredContent FromJson(JsonNode json) => new()
    {
        Id = (int)json["id"]!,
        Size = (long)json["size"]!,
        Sha256 = (string)json["sha256"]!,
        BlockSize = (int?)json["blockSize"] ?? EmbeddedFiles.BlockSize,
        Key = json["key"] is { } key ? Convert.FromBase64String((string)key!) : null,
        Lock = (string?)json["lock"],
        Blocks = json["blocks"]!.AsArray().Select(b => ((long)b!["offset"]!, (int)b["length"]!, (string?)b["digest"])).ToList(),
    };
}

/// <summary>A directory entry: path -> content id, with its groups where known, its actions (as stored) and its page.</summary>
internal sealed record FileEntry(string Path, string Type, int Content, List<string>? Groups, JsonObject? Actions = null,
    Dictionary<string, JsonObject?>? GroupActions = null, JazminPage? Page = null);

/// <summary>The files and saved shapes carried from one version of a file to the next (append / update).</summary>
internal sealed record FileState(List<FileEntry> Entries, List<StoredContent> Contents, int NextId, JsonObject? Package, List<SavedShape>? Shapes = null,
    List<LockState>? Locks = null);

/// <summary>Read-only, seekable view of an embedded file; decodes one block at a time.</summary>
internal sealed class EmbeddedFileStream(JazminReader reader, StoredContent content, byte[]? contentKey) : Stream
{
    private long _position;
    private int _blockIndex = -1;
    private byte[] _block = [];

    public override bool CanRead => true;
    public override bool CanSeek => true;
    public override bool CanWrite => false;
    public override long Length => content.Size;

    public override long Position
    {
        get => _position;
        set => _position = value is >= 0 ? value : throw new ArgumentOutOfRangeException(nameof(value));
    }

    public override int Read(byte[] buffer, int offset, int count) => Read(buffer.AsSpan(offset, count));

    public override int Read(Span<byte> buffer)
    {
        if (_position >= content.Size || buffer.Length == 0) return 0;
        var b = (int)(_position / content.BlockSize);
        if (b != _blockIndex)
        {
            _block = reader.FileBlock(content, b, contentKey);
            _blockIndex = b;
        }
        var within = (int)(_position - (long)b * content.BlockSize);
        var n = Math.Min(buffer.Length, _block.Length - within);
        _block.AsSpan(within, n).CopyTo(buffer);
        _position += n;
        return n;
    }

    public override long Seek(long offset, SeekOrigin origin) => Position = origin switch
    {
        SeekOrigin.Begin => offset,
        SeekOrigin.Current => _position + offset,
        _ => content.Size + offset,
    };

    public override void Flush() { }
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
}
