import CJazmin
import Foundation

/// How a stream of rows is applied (spec 8): `insert` always; `upsert` and `delete` in an append or an update.
public enum How: String, Sendable {
    case insert, upsert, delete
}

/// A sort key: a column, and whether to compare it case-insensitively (`nocase`) or in natural order (`natural`).
public struct SortKey: Sendable {
    public var column: String
    public var nocase: Bool
    public var natural: Bool

    public init(_ column: String, nocase: Bool = false, natural: Bool = false) {
        self.column = column
        self.nocase = nocase
        self.natural = natural
    }

    func json() -> Any {
        guard nocase || natural else { return column } // the plain form is just the column name
        var object: [String: Any] = ["column": column]
        if nocase { object["nocase"] = true }
        if natural { object["natural"] = true }
        return object
    }
}

/// One table of a multi-table new file: its name, its columns, and an optional sort order.
public struct TableSpec: Sendable {
    public var name: String?
    public var columns: [JazminColumn]
    public var sortedBy: [SortKey]?

    public init(name: String? = nil, columns: [JazminColumn], sortedBy: [SortKey]? = nil) {
        self.name = name
        self.columns = columns
        self.sortedBy = sortedBy
    }

    func json() throws -> [String: Any] {
        var object: [String: Any] = ["columns": try columns.map { try $0.json() }]
        if let name { object["name"] = name }
        if let sortedBy { object["sortedBy"] = sortedBy.map { $0.json() } }
        return object
    }
}

/// A file stored in the document (spec 6.8): its path, and optionally its media type, the file groups that see it,
/// what viewers may do with it, and the id of a lock that must be opened before it is read.
public struct FileSpec: Sendable {
    public var path: String
    public var type: String?
    public var groups: [String]?
    public var actions: JazminValue?
    public var lock: String?

    public init(path: String, type: String? = nil, groups: [String]? = nil, actions: JazminValue? = nil, lock: String? = nil) {
        self.path = path
        self.type = type
        self.groups = groups
        self.actions = actions
        self.lock = lock
    }

    func json() -> [String: Any] {
        var object: [String: Any] = ["path": path]
        if let type { object["type"] = type }
        if let groups { object["groups"] = groups }
        if let actions { object["actions"] = actions.foundationObject() }
        if let lock { object["lock"] = lock }
        return object
    }
}

/// What a new file is written with. The one-table form takes `columns` (and an optional `sortedBy`); the many-table
/// form takes `tables` instead. `key` or `password` encrypts it; neither leaves it plain.
public struct CreateOptions: Sendable {
    public var columns: [JazminColumn]
    public var sortedBy: [SortKey]?
    public var tables: [TableSpec]?
    public var metadata: [String: JazminValue]?
    public var chunkRows: Int?
    public var codec: String?
    public var kdfIterations: Int?
    /// Makes this a shared file with access keys (spec 6.9); `key` is then its owner key.
    public var access: AccessOptions?
    /// Locks over stored files and masked columns (spec 6.8.1).
    public var locks: [LockSpec]?
    /// The document's settings (`package`), as JSON.
    public var package: JazminValue?
    public var key: String?
    public var password: String?

    public init(columns: [JazminColumn] = [], sortedBy: [SortKey]? = nil, tables: [TableSpec]? = nil,
                metadata: [String: JazminValue]? = nil, chunkRows: Int? = nil, codec: String? = nil,
                kdfIterations: Int? = nil, access: AccessOptions? = nil, locks: [LockSpec]? = nil,
                package: JazminValue? = nil, key: String? = nil, password: String? = nil) {
        self.columns = columns
        self.sortedBy = sortedBy
        self.tables = tables
        self.metadata = metadata
        self.chunkRows = chunkRows
        self.codec = codec
        self.kdfIterations = kdfIterations
        self.access = access
        self.locks = locks
        self.package = package
        self.key = key
        self.password = password
    }

    func optionsJSON(_ secrets: SecretCollector) throws -> String? {
        var object: [String: Any] = [:]
        if let tables {
            object["tables"] = try tables.map { try $0.json() }
        } else {
            object["columns"] = try columns.map { try $0.json() }
            if let sortedBy { object["sortedBy"] = sortedBy.map { $0.json() } }
        }
        if let metadata { object["metadata"] = metadata.mapValues { $0.foundationObject() } }
        if let chunkRows { object["chunkRows"] = chunkRows }
        if let codec { object["codec"] = codec }
        if let kdfIterations { object["kdfIterations"] = kdfIterations }
        if let access { object["access"] = access.json(secrets) }
        if let locks { object["locks"] = locks.map { $0.json(secrets) } }
        if let package { object["package"] = package.foundationObject() }
        return try optionsJSONText(object)
    }
}

/// What an append adds (spec 11.1): rows (given with the writer's `rows`), stored files (`file`), and the file-wide
/// options here. In a shared file, `grants` grant more access keys.
public struct AppendOptions: Sendable {
    public var table: String?
    public var keyColumns: [String]?
    /// A filter (as JSON text) for rows to delete.
    public var delete: String?
    public var metadata: [String: JazminValue]?
    public var removeFiles: [String]?
    public var grants: [Grant]?
    public var codec: String?
    public var chunkRows: Int?
    /// The append's time in milliseconds since 1970 (for a reproducible file).
    public var now: Date?
    public var key: String?
    public var password: String?

    public init(table: String? = nil, keyColumns: [String]? = nil, delete: String? = nil,
                metadata: [String: JazminValue]? = nil, removeFiles: [String]? = nil, grants: [Grant]? = nil,
                codec: String? = nil, chunkRows: Int? = nil, now: Date? = nil, key: String? = nil, password: String? = nil) {
        self.table = table
        self.keyColumns = keyColumns
        self.delete = delete
        self.metadata = metadata
        self.removeFiles = removeFiles
        self.grants = grants
        self.codec = codec
        self.chunkRows = chunkRows
        self.now = now
        self.key = key
        self.password = password
    }

    func optionsJSON(_ secrets: SecretCollector) throws -> String? {
        var object: [String: Any] = [:]
        if let table { object["table"] = table }
        if let keyColumns { object["keyColumns"] = keyColumns }
        if let delete { object["delete"] = try JSONSerialization.jsonObject(with: Data(delete.utf8)) }
        if let metadata { object["metadata"] = metadata.mapValues { $0.foundationObject() } }
        if let removeFiles { object["removeFiles"] = removeFiles }
        if let grants { object["grants"] = grants.map { $0.json(secrets) } }
        if let codec { object["codec"] = codec }
        if let chunkRows { object["chunkRows"] = chunkRows }
        if let now { object["now"] = Int64(now.timeIntervalSince1970 * 1000) }
        return try optionsJSONText(object)
    }
}

/// The changes to one table in an update (spec 11.1): rows to delete, masks to set or take away.
public struct TableChange: Sendable {
    /// A filter (as JSON text) for rows to delete.
    public var delete: String?
    /// Masks by column; a nil value takes the mask away.
    public var masks: [String: Mask?]?

    public init(delete: String? = nil, masks: [String: Mask?]? = nil) {
        self.delete = delete
        self.masks = masks
    }

    func json() throws -> [String: Any] {
        var object: [String: Any] = [:]
        if let delete { object["delete"] = try JSONSerialization.jsonObject(with: Data(delete.utf8)) }
        if let masks {
            var out: [String: Any] = [:]
            for (column, mask) in masks { out[column] = try mask?.json() ?? NSNull() }
            object["masks"] = out
        }
        return object
    }
}

/// What an update writes anew (spec 11.1): per-table changes, grants and revocations, locks, the document's settings,
/// and rows (given with the writer's `rows`). `revoke` lists the access keys to revoke (passed as named secrets).
public struct UpdateOptions: Sendable {
    public var tables: [String: TableChange]?
    public var metadata: [String: JazminValue]?
    public var removeFiles: [String]?
    public var grants: [Grant]?
    public var revoke: [String]?
    public var locks: [LockSpec]?
    public var removeLocks: [String]?
    /// The document's settings (`package`), as JSON.
    public var package: JazminValue?
    public var codec: String?
    public var now: Date?
    public var key: String?
    public var password: String?

    public init(tables: [String: TableChange]? = nil, metadata: [String: JazminValue]? = nil,
                removeFiles: [String]? = nil, grants: [Grant]? = nil, revoke: [String]? = nil,
                locks: [LockSpec]? = nil, removeLocks: [String]? = nil, package: JazminValue? = nil,
                codec: String? = nil, now: Date? = nil, key: String? = nil, password: String? = nil) {
        self.tables = tables
        self.metadata = metadata
        self.removeFiles = removeFiles
        self.grants = grants
        self.revoke = revoke
        self.locks = locks
        self.removeLocks = removeLocks
        self.package = package
        self.codec = codec
        self.now = now
        self.key = key
        self.password = password
    }

    func optionsJSON(_ secrets: SecretCollector) throws -> String? {
        var object: [String: Any] = [:]
        if let tables {
            var out: [String: Any] = [:]
            for (name, change) in tables { out[name] = try change.json() }
            object["tables"] = out
        }
        if let metadata { object["metadata"] = metadata.mapValues { $0.foundationObject() } }
        if let removeFiles { object["removeFiles"] = removeFiles }
        if let grants { object["grants"] = grants.map { $0.json(secrets) } }
        if let revoke { object["revoke"] = revoke.map { secrets.add($0) } }
        if let locks { object["locks"] = locks.map { $0.json(secrets) } }
        if let removeLocks { object["removeLocks"] = removeLocks }
        if let package { object["package"] = package.foundationObject() }
        if let codec { object["codec"] = codec }
        if let now { object["now"] = Int64(now.timeIntervalSince1970 * 1000) }
        return try optionsJSONText(object)
    }
}

/// What a finished write did to one table (spec: `jazmin_writer_finish`): rows written, and for each table how many
/// were inserted, updated and deleted. An append also fills `appendCount`/`deletedRowCount`.
public struct Written: Sendable {
    public let table: String
    public let rowCount: Int
    public let inserted: Int
    public let updated: Int
    public let deleted: Int
    public let appendCount: Int?
    public let deletedRowCount: Int?

    static func decode(_ json: String) throws -> [Written] {
        guard let array = try JSONSerialization.jsonObject(with: Data(json.utf8)) as? [[String: Any]] else {
            throw JazminError(kind: .internal, message: "the writer's result was not a JSON array")
        }
        return array.map { entry in
            func int(_ name: String) -> Int { (entry[name] as? NSNumber)?.intValue ?? 0 }
            return Written(
                table: entry["table"] as? String ?? "",
                rowCount: int("rowCount"), inserted: int("inserted"), updated: int("updated"), deleted: int("deleted"),
                appendCount: (entry["appendCount"] as? NSNumber)?.intValue,
                deletedRowCount: (entry["deletedRowCount"] as? NSNumber)?.intValue
            )
        }
    }
}

/// Writes a JAZMIN file. ``create(path:options:)`` begins a new file; give its rows table by table with ``rows(_:table:how:)``
/// (the bytes of an Arrow IPC stream — the package depends on no Arrow library, so the caller's Arrow library makes
/// them), store files with ``file(_:bytes:)``, then ``finish()``. Nothing is at the path until `finish`; giving the
/// writer up (closing it, or letting it go) leaves the path untouched.
///
/// A `final class` because it owns a C writer that must be freed exactly once; it is not copyable or `Sendable`.
public final class JazminWriter {
    private var handle: OpaquePointer?

    init(_ handle: OpaquePointer) { self.handle = handle }

    /// Begins a new file at `path`. The file appears only once ``finish()`` is called.
    public static func create(path: String, options: CreateOptions) throws -> JazminWriter {
        let secrets = SecretCollector()
        let optionsJSON = try options.optionsJSON(secrets)
        return try open(jazmin_create, path: path, key: options.key, password: options.password,
                        optionsJSON: optionsJSON, secrets: secrets)
    }

    /// Begins an append to the file at `path` (spec 11.1): rows added after its last version. Give the rows with
    /// ``rows(_:table:how:)``, then ``finish()``. The file's lock is held until `finish` (or the writer is given up).
    public static func append(path: String, options: AppendOptions = AppendOptions()) throws -> JazminWriter {
        let secrets = SecretCollector()
        let optionsJSON = try options.optionsJSON(secrets)
        return try open(jazmin_append, path: path, key: options.key, password: options.password,
                        optionsJSON: optionsJSON, secrets: secrets)
    }

    /// Begins an update of the file at `path` (spec 11.1): the file written again, with changes. The file's lock is
    /// held until ``finish()`` (or the writer is given up).
    public static func update(path: String, options: UpdateOptions = UpdateOptions()) throws -> JazminWriter {
        let secrets = SecretCollector()
        let optionsJSON = try options.optionsJSON(secrets)
        return try open(jazmin_update, path: path, key: options.key, password: options.password,
                        optionsJSON: optionsJSON, secrets: secrets)
    }

    /// Shared by create/append/update: builds the secrets set and opens a writer through the given C entry.
    private static func open(
        _ entry: (UnsafePointer<CChar>?, UnsafePointer<CChar>?, UnsafePointer<CChar>?, OpaquePointer?,
                  UnsafePointer<CChar>?, UnsafeMutablePointer<OpaquePointer?>?, UnsafeMutablePointer<OpaquePointer?>?) -> jazmin_status,
        path: String, key: String?, password: String?, optionsJSON: String?, secrets: SecretCollector
    ) throws -> JazminWriter {
        try withSecrets(secrets) { secretsPtr in
            var writer: OpaquePointer?
            var error: OpaquePointer?
            let status = try withCStrings([path, key, password, optionsJSON]) { c in
                entry(c[0], c[1], c[2], secretsPtr, c[3], &writer, &error)
            }
            guard status == Int32(JAZMIN_OK), let writer else { throw JazminError.take(status: status, error: error) }
            return JazminWriter(writer)
        }
    }

    /// Adds a piece of an Arrow IPC stream of rows for a table (`nil` for the first or only table). A whole stream may
    /// be given in one call, or cut across calls. In a new file, give one table's rows fully before the next.
    public func rows(_ arrowIPC: [UInt8], table: String? = nil, how: How = .insert) throws {
        let handle = try live()
        var error: OpaquePointer?
        let status = try withCStrings([table, how.rawValue]) { c in
            arrowIPC.withUnsafeBufferPointer { buffer in
                jazmin_writer_rows(handle, c[0], c[1], buffer.baseAddress, buffer.count, &error)
            }
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
    }

    /// Adds rows from CSV text (spec 10.2), the columns matched to the file's by name. A whole CSV document may be
    /// given in one call, or cut across calls: pass `more: true` for every piece but the last. The file's columns must
    /// already be set (at `create`, or inferred with ``Jazmin/csvColumns(_:delimiter:inferTypes:)``). `delimiter` is
    /// one character (comma by default).
    public func csv(_ data: [UInt8], table: String? = nil, how: How = .insert,
                    delimiter: Character? = nil, more: Bool = false) throws {
        let handle = try live()
        var object: [String: Any] = [:]
        if let delimiter { object["delimiter"] = String(delimiter) }
        let optionsJSON = try optionsJSONText(object)
        try withCStrings([table, how.rawValue, optionsJSON]) { c in
            var error: OpaquePointer?
            let status = data.withUnsafeBufferPointer { buffer in
                jazmin_writer_csv(handle, c[0], c[1], buffer.baseAddress, buffer.count, c[2], &error)
            }
            guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        }
        // A final empty call marks the end of the CSV, flushing a last record with no trailing newline.
        if !more {
            var error: OpaquePointer?
            let status = try withCStrings([table, how.rawValue, optionsJSON]) { c in
                jazmin_writer_csv(handle, c[0], c[1], nil, 0, c[2], &error)
            }
            guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        }
    }

    /// Stores a file in the document, from bytes held in memory.
    public func file(_ spec: FileSpec, bytes: [UInt8]) throws {
        let handle = try live()
        let specJSON = String(decoding: try JSONSerialization.data(withJSONObject: spec.json()), as: UTF8.self)
        var error: OpaquePointer?
        let status = try withCStrings([specJSON]) { c in
            bytes.withUnsafeBufferPointer { buffer in
                jazmin_writer_file(handle, c[0], buffer.baseAddress, buffer.count, nil, &error)
            }
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
    }

    /// Does the work: ends the new file, flushes it and puts it at its path. Returns what was written per table. The
    /// writer takes nothing more afterwards and is freed.
    @discardableResult
    public func finish() throws -> [Written] {
        guard let handle else { throw JazminError(kind: .closed, message: "the writer is closed") }
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = jazmin_writer_finish(handle, &buffer, &error)
        jazmin_writer_free(handle) // finish does not free; the writer is done either way
        self.handle = nil
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return try Written.decode(takeString(&buffer))
    }

    /// Gives the writer up without finishing: the path is left untouched. Safe to call more than once.
    public func close() {
        if let handle {
            jazmin_writer_free(handle)
            self.handle = nil
        }
    }

    deinit { close() }

    private func live() throws -> OpaquePointer {
        guard let handle else { throw JazminError(kind: .closed, message: "the writer is closed") }
        return handle
    }
}

public extension Jazmin {
    /// Begins a new file at `path`; see ``JazminWriter/create(path:options:)``.
    static func create(path: String, options: CreateOptions) throws -> JazminWriter {
        try JazminWriter.create(path: path, options: options)
    }

    /// Begins an append to the file at `path`; see ``JazminWriter/append(path:options:)``.
    static func append(path: String, options: AppendOptions = AppendOptions()) throws -> JazminWriter {
        try JazminWriter.append(path: path, options: options)
    }

    /// Begins an update of the file at `path`; see ``JazminWriter/update(path:options:)``.
    static func update(path: String, options: UpdateOptions = UpdateOptions()) throws -> JazminWriter {
        try JazminWriter.update(path: path, options: options)
    }
}
