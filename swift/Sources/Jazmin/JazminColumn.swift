/// A column of a table being written: its name, its JAZMIN type, whether it may be null, an optional description, and
/// which indexes to build on it. A `list` column carries its item as its one child; an `object` column carries its
/// fields as its children. (Children are held in an array, which keeps the type non-recursive.)
public struct JazminColumn: Sendable {
    /// A JAZMIN column type (spec 5.1).
    public enum Kind: String, Sendable {
        case int, float, bool, string, decimal, datetime, binary, json, list, object
    }

    public var name: String
    public var type: Kind
    public var nullable: Bool
    public var description: String?
    /// Index kinds to build, e.g. `["sorted"]` or `["sorted", "trigram"]`.
    public var index: [String]
    /// A `list`'s item (one child) or an `object`'s fields; empty otherwise.
    public var children: [JazminColumn]

    public init(name: String, type: Kind, nullable: Bool = true, description: String? = nil,
                index: [String] = [], children: [JazminColumn] = []) {
        self.name = name
        self.type = type
        self.nullable = nullable
        self.description = description
        self.index = index
        self.children = children
    }

    /// The column as the JSON object the C interface's options expect.
    func json() -> [String: Any] {
        var object: [String: Any] = ["name": name, "type": type.rawValue, "nullable": nullable]
        if let description { object["description"] = description }
        if !index.isEmpty { object["index"] = index }
        switch type {
        case .list:
            if let item = children.first { object["item"] = item.json() }
        case .object:
            object["fields"] = children.map { $0.json() }
        default:
            break
        }
        return object
    }
}
