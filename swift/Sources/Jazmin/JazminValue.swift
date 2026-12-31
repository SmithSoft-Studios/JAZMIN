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

    /// Builds a value from a `JSONSerialization` object: the inverse of ``foundationObject()``.
    public init(foundation value: Any) {
        switch value {
        case is NSNull:
            self = .null
        case let number as NSNumber:
            // objCType tells a JSON boolean ("c") from a real ("d"/"f") from an integer, on both Apple and Linux
            // Foundation, without CoreFoundation (CFBooleanGetTypeID is not in scope on Linux).
            switch String(cString: number.objCType) {
            case "c", "B": self = .bool(number.boolValue)
            case "d", "f": self = .double(number.doubleValue)
            default: self = .int(number.int64Value)
            }
        case let string as String:
            self = .string(string)
        case let items as [Any]:
            self = .array(items.map { JazminValue(foundation: $0) })
        case let members as [String: Any]:
            self = .object(members.mapValues { JazminValue(foundation: $0) })
        default:
            self = .null
        }
    }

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
