import CJazmin
import Foundation

/// The rows a change file updates, adds and deletes (spec 7.9). Values are as filters have them: a decimal as text,
/// an int as a number or text, a datetime as ISO 8601 text, binary as Base64 — so each row is a `[String: JazminValue]`.
public struct ChangeSet: Sendable {
    /// A row to update: its key columns and the columns that change.
    public var update: [[String: JazminValue]]
    /// A row to add: its key and the columns it sets.
    public var add: [[String: JazminValue]]
    /// A row to delete: its key alone.
    public var delete: [[String: JazminValue]]

    public init(update: [[String: JazminValue]] = [], add: [[String: JazminValue]] = [],
                delete: [[String: JazminValue]] = []) {
        self.update = update
        self.add = add
        self.delete = delete
    }

    func json() throws -> String {
        var object: [String: Any] = [:]
        if !update.isEmpty { object["update"] = update.map { $0.mapValues { $0.foundationObject() } } }
        if !add.isEmpty { object["add"] = add.map { $0.mapValues { $0.foundationObject() } } }
        if !delete.isEmpty { object["delete"] = delete.map { $0.mapValues { $0.foundationObject() } } }
        let data = try JSONSerialization.data(withJSONObject: object)
        return String(decoding: data, as: UTF8.self)
    }
}

/// How a change file is applied (spec 7.9), for ``JazminWriter/applyChanges(path:change:key:password:options:)``.
public struct ApplyOptions: Sendable {
    /// Apply the changes a conflict held back too.
    public var overwrite: Bool?
    /// Work out what would be done and write nothing (no lock taken).
    public var dryRun: Bool?
    /// The sender's access key id (16 hex digits), when known.
    public var keyId: String?
    /// When the change file arrived (now when not given).
    public var receivedAt: Date?

    public init(overwrite: Bool? = nil, dryRun: Bool? = nil, keyId: String? = nil, receivedAt: Date? = nil) {
        self.overwrite = overwrite
        self.dryRun = dryRun
        self.keyId = keyId
        self.receivedAt = receivedAt
    }

    func json() throws -> String? {
        var object: [String: Any] = [:]
        if let overwrite { object["overwrite"] = overwrite }
        if let dryRun { object["dryRun"] = dryRun }
        if let keyId { object["keyId"] = keyId }
        if let receivedAt { object["receivedAt"] = Int64(receivedAt.timeIntervalSince1970 * 1000) }
        return try optionsJSONText(object)
    }
}

/// What applying a change file did (spec 7.9). A conflict is a change held back (the row changed since the sender's
/// copy, an added row's key is there already, or the row is gone); a refusal is one the document or the sender's grant
/// does not allow. The other changes were written. `conflicts` and `refused` keep the full detail as `JazminValue`.
public struct AppliedChanges: Sendable {
    public var sender: String?
    public var fileChanged: Bool
    public var updated: Int
    public var added: Int
    public var deleted: Int
    public var conflicts: [JazminValue]
    public var refused: [JazminValue]
}

public extension JazminReader {
    /// Writes a change file (spec 7.9): the changes this reader's key wants, for the owner to apply with
    /// ``JazminWriter/applyChanges(path:change:key:password:options:)``. On a shared file the reader's access key
    /// seals it, so `key`/`password` stay nil; on a file with a key or a password, give the one it was opened with.
    func writeChanges(_ changes: ChangeSet, key: String? = nil, password: String? = nil) throws -> [UInt8] {
        let reader = try handleForChanges()
        let changesJSON = try changes.json()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = try withCStrings([changesJSON, key, password]) { c in
            jazmin_write_changes(reader, c[0], c[1], c[2], &buffer, &error)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeBytes(&buffer)
    }

    private func handleForChanges() throws -> OpaquePointer {
        guard let handle else { throw JazminError(kind: .closed, message: "the reader is closed") }
        return handle
    }
}

public extension JazminWriter {
    /// Applies a change file to the file at `path` (spec 7.9). `key`/`password` is the file's (both nil for a file
    /// with neither); a file shared with access keys takes its owner key. `options.dryRun` works out what would be
    /// done and writes nothing.
    static func applyChanges(path: String, change: [UInt8], key: String? = nil,
                             password: String? = nil, options: ApplyOptions = ApplyOptions()) throws -> AppliedChanges {
        let optionsJSON = try options.json()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = try change.withUnsafeBufferPointer { bytes in
            try withCStrings([path, key, password, optionsJSON]) { c in
                jazmin_apply_changes(c[0], bytes.baseAddress, bytes.count, c[1], c[2], c[3], &buffer, &error)
            }
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        let bytes = takeBytes(&buffer)
        let object = ((try? JSONSerialization.jsonObject(with: Data(bytes))) as? [String: Any]) ?? [:]
        func count(_ name: String) -> Int { (object[name] as? NSNumber)?.intValue ?? 0 }
        return AppliedChanges(
            sender: object["sender"] as? String,
            fileChanged: (object["fileChanged"] as? NSNumber)?.boolValue ?? false,
            updated: count("updated"),
            added: count("added"),
            deleted: count("deleted"),
            conflicts: (object["conflicts"] as? [Any] ?? []).map { JazminValue(foundation: $0) },
            refused: (object["refused"] as? [Any] ?? []).map { JazminValue(foundation: $0) }
        )
    }
}
