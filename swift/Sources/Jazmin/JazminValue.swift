import Foundation

/// A JSON value, for the places the C interface takes arbitrary JSON: a file's metadata, and (later) the values an
/// update sets. A small, `Sendable` tree so an options struct that carries one stays `Sendable`. Filters and export
/// shapes are *not* this — they stay JSON text, as in the other bindings.
public enum JazminValue: Sendable, Equatable {
    case null
    case bool(Bool)
    case int(Int64)
    case double(Double)
    case string(String)
    case array([JazminValue])
    case object([String: JazminValue])

    /// As a Foundation object for `JSONSerialization`.
    func foundationObject() -> Any {
        switch self {
        case .null: return NSNull()
        case .bool(let b): return b
        case .int(let n): return NSNumber(value: n)
        case .double(let d): return NSNumber(value: d)
        case .string(let s): return s
        case .array(let items): return items.map { $0.foundationObject() }
        case .object(let members): return members.mapValues { $0.foundationObject() }
        }
    }
}
