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

    func json() -> [String: Any] {
        var object: [String: Any] = ["columns": columns.map { $0.json() }]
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
    public var key: String?
    public var password: String?

    public init(columns: [JazminColumn] = [], sortedBy: [SortKey]? = nil, tables: [TableSpec]? = nil,
                metadata: [String: JazminValue]? = nil, chunkRows: Int? = nil, codec: String? = nil,
                kdfIterations: Int? = nil, key: String? = nil, password: String? = nil) {
        self.columns = columns
        self.sortedBy = sortedBy
        self.tables = tables
        self.metadata = metadata
        self.chunkRows = chunkRows
        self.codec = codec
        self.kdfIterations = kdfIterations
        self.key = key
        self.password = password
    }

    func optionsJSON() throws -> String? {
        var object: [String: Any] = [:]
        if let tables {
            object["tables"] = tables.map { $0.json() }
        } else {
            object["columns"] = columns.map { $0.json() }
            if let sortedBy { object["sortedBy"] = sortedBy.map { $0.json() } }
        }
        if let metadata { object["metadata"] = metadata.mapValues { $0.foundationObject() } }
        if let chunkRows { object["chunkRows"] = chunkRows }
        if let codec { object["codec"] = codec }
        if let kdfIterations { object["kdfIterations"] = kdfIterations }
        guard !object.isEmpty else { return nil }
        let data = try JSONSerialization.data(withJSONObject: object)
        return String(decoding: data, as: UTF8.self)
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
        let optionsJSON = try options.optionsJSON()
        var writer: OpaquePointer?
        var error: OpaquePointer?
        let status = try withCStrings([path, options.key, options.password, optionsJSON]) { c in
            jazmin_create(c[0], c[1], c[2], nil, c[3], &writer, &error)
        }
        guard status == Int32(JAZMIN_OK), let writer else { throw JazminError.take(status: status, error: error) }
        return JazminWriter(writer)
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
}
