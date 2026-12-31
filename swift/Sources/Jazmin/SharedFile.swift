import CJazmin
import Foundation

/// What a grant (or a stored file) may see of a dimension: everything, or named values.
public enum Access: Sendable {
    case all
    case names([String])

    func json() -> Any {
        switch self {
        case .all: return "*"
        case .names(let names): return names
        }
    }
}

/// What a grant's holder may change, when they may edit (spec 6.9): add or delete rows, and which columns.
public struct GrantEdit: Sendable {
    public var columns: Access?
    public var add: Bool?
    public var delete: Bool?

    public init(columns: Access? = nil, add: Bool? = nil, delete: Bool? = nil) {
        self.columns = columns
        self.add = add
        self.delete = delete
    }

    func json() -> [String: Any] {
        var object: [String: Any] = [:]
        if let columns { object["columns"] = columns.json() }
        if let add { object["add"] = add }
        if let delete { object["delete"] = delete }
        return object
    }
}

/// An access key granted to read (and maybe edit) part of a shared file (spec 6.9). `key` is the access key itself;
/// the binding passes it to the C interface as a named secret, never in the options JSON.
public struct Grant: Sendable {
    public var key: String
    public var rows: Access?
    public var columns: Access?
    public var files: Access?
    public var label: String?
    public var expires: Date?
    public var unlockToken: String?
    public var edit: GrantEdit?

    public init(key: String, rows: Access? = nil, columns: Access? = nil, files: Access? = nil,
                label: String? = nil, expires: Date? = nil, unlockToken: String? = nil, edit: GrantEdit? = nil) {
        self.key = key
        self.rows = rows
        self.columns = columns
        self.files = files
        self.label = label
        self.expires = expires
        self.unlockToken = unlockToken
        self.edit = edit
    }

    func json(_ secrets: SecretCollector) -> [String: Any] {
        var object: [String: Any] = ["key": secrets.add(key)]
        if let rows { object["rows"] = rows.json() }
        if let columns { object["columns"] = columns.json() }
        if let files { object["files"] = files.json() }
        if let label { object["label"] = label }
        if let expires { object["expires"] = Int64(expires.timeIntervalSince1970 * 1000) }
        if let unlockToken { object["unlockToken"] = secrets.add(unlockToken) }
        if let edit { object["edit"] = edit.json() }
        return object
    }
}

/// How a new shared file is partitioned and granted (spec 6.9), under `CreateOptions.access`.
public struct AccessOptions: Sendable {
    /// The column rows are partitioned by (a grant's `rows` names partitions).
    public var partitionBy: String?
    /// Named column groups a grant's `columns` can name, e.g. `["pay": ["salary"]]`.
    public var columnGroups: [String: [String]]?
    public var grants: [Grant]?
    /// Store rows that arrive with partitions mixed together grouped by partition.
    public var regroup: Bool?

    public init(partitionBy: String? = nil, columnGroups: [String: [String]]? = nil,
                grants: [Grant]? = nil, regroup: Bool? = nil) {
        self.partitionBy = partitionBy
        self.columnGroups = columnGroups
        self.grants = grants
        self.regroup = regroup
    }

    func json(_ secrets: SecretCollector) -> [String: Any] {
        var object: [String: Any] = [:]
        if let partitionBy { object["partitionBy"] = partitionBy }
        if let columnGroups { object["columnGroups"] = columnGroups }
        if let grants { object["grants"] = grants.map { $0.json(secrets) } }
        if let regroup { object["regroup"] = regroup }
        return object
    }
}

/// A lock over stored files and masked columns (spec 6.8.1): a password and/or an unlock token opens it. The password
/// and token go in as named secrets, never in the options JSON.
public struct LockSpec: Sendable {
    public var id: String
    public var password: String?
    public var unlockToken: String?
    public var iterations: Int?
    public var keyService: String?
    /// For an update: keep the online lock going with the unlock token it has.
    public var online: Bool?

    public init(id: String, password: String? = nil, unlockToken: String? = nil,
                iterations: Int? = nil, keyService: String? = nil, online: Bool? = nil) {
        self.id = id
        self.password = password
        self.unlockToken = unlockToken
        self.iterations = iterations
        self.keyService = keyService
        self.online = online
    }

    func json(_ secrets: SecretCollector) -> [String: Any] {
        var object: [String: Any] = ["id": id]
        if let password { object["password"] = secrets.add(password) }
        if let unlockToken { object["unlockToken"] = secrets.add(unlockToken) }
        if let iterations { object["iterations"] = iterations }
        if let keyService { object["keyService"] = keyService }
        if let online { object["online"] = online }
        return object
    }
}

/// A mask over a column until its lock is open (spec 15.7). `show` is what viewers see while it is masked (`JazminValue`
/// because its shape varies: `"none"`, `["last": 4]`, `["first": 1, "last": 2]`, `["keepFormat": true, "last": 4]` or
/// `["column": "name"]`); `rows` is a filter (as JSON text) for the rows the mask applies to.
public struct Mask: Sendable {
    public var lock: String
    public var show: JazminValue?
    public var rows: String?

    public init(lock: String, show: JazminValue? = nil, rows: String? = nil) {
        self.lock = lock
        self.show = show
        self.rows = rows
    }

    func json() throws -> [String: Any] {
        var object: [String: Any] = ["lock": lock]
        if let show { object["show"] = show.foundationObject() }
        if let rows { object["rows"] = try JSONSerialization.jsonObject(with: Data(rows.utf8)) }
        return object
    }
}

// MARK: - Passing secrets to the C interface

/// Collects the secrets (access keys, lock passwords, unlock tokens) an options tree holds and hands each a name, so
/// the options JSON can reference it by name while the secret itself goes in a `jazmin_secrets` set. The C interface
/// requires this: a key or password is never written in the options JSON.
final class SecretCollector {
    private(set) var items: [(name: String, value: String)] = []

    func add(_ value: String) -> String {
        let name = "secret\(items.count)"
        items.append((name, value))
        return name
    }
}

/// Builds a `jazmin_secrets` from a collector (or none when it is empty), runs `body` with it, then frees it.
func withSecrets<R>(_ collector: SecretCollector, _ body: (OpaquePointer?) throws -> R) throws -> R {
    guard !collector.items.isEmpty else { return try body(nil) }
    var secrets: OpaquePointer?
    var error: OpaquePointer?
    guard jazmin_secrets_new(&secrets, &error) == Int32(JAZMIN_OK), let secrets else {
        throw JazminError.take(status: jazmin_status(JAZMIN_INTERNAL), error: error)
    }
    defer { jazmin_secrets_free(secrets) }
    for item in collector.items {
        var setError: OpaquePointer?
        let status = try withCStrings([item.name, item.value]) { c in
            jazmin_secrets_set(secrets, c[0], c[1], &setError)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: setError) }
    }
    return try body(secrets)
}

/// Serialises an options dictionary to JSON text, or nil when it is empty.
func optionsJSONText(_ object: [String: Any]) throws -> String? {
    guard !object.isEmpty else { return nil }
    return String(decoding: try JSONSerialization.data(withJSONObject: object), as: UTF8.self)
}
