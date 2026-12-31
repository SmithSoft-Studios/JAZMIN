// A small JSON value, parser and serialiser, for the test target only.
//
// The conformance runner compares what the library reads against values written in the case files, and the suite
// distinguishes a boolean from a number and an integer from a float (README, "Values"). Foundation's JSONSerialization
// blurs those on Linux (every number becomes an NSNumber), so the tests carry their own JSON value with explicit cases
// and their own equality, which matches the suite's `same` rule.

indirect enum JSONValue: Equatable {
    case null
    case bool(Bool)
    case int(Int64)
    case double(Double)
    case string(String)
    case array([JSONValue])
    case object([(String, JSONValue)]) // key order kept, for serialising filters back to text

    static func == (a: JSONValue, b: JSONValue) -> Bool { same(a, b) }
}

enum JSONError: Error, CustomStringConvertible {
    case bad(String)
    var description: String { if case .bad(let why) = self { return "bad JSON: \(why)" }; return "bad JSON" }
}

extension JSONValue {
    /// Looks a member up in an object (nil for anything else, or a missing member).
    func member(_ name: String) -> JSONValue? {
        if case .object(let pairs) = self { return pairs.first(where: { $0.0 == name })?.1 }
        return nil
    }

    var array: [JSONValue]? { if case .array(let items) = self { return items }; return nil }
    var string: String? { if case .string(let s) = self { return s }; return nil }
    var intValue: Int64? {
        switch self {
        case .int(let v): return v
        case .double(let v): return Int64(v)
        default: return nil
        }
    }
    var isNull: Bool { if case .null = self { return true }; return false }
}

/// The suite's rule for whether two values are the same (spec 10.1, the C runner's `same`): a boolean is never a
/// number, numbers compare by value, objects by their members regardless of order.
func same(_ a: JSONValue, _ b: JSONValue) -> Bool {
    switch (a, b) {
    case (.null, .null): return true
    case (.bool(let x), .bool(let y)): return x == y
    case (.string(let x), .string(let y)): return x == y
    case (.array(let x), .array(let y)):
        return x.count == y.count && zip(x, y).allSatisfy { same($0, $1) }
    case (.object(let x), .object(let y)):
        guard x.count == y.count else { return false }
        let ym = Dictionary(y.map { ($0.0, $0.1) }, uniquingKeysWith: { first, _ in first })
        return x.allSatisfy { pair in ym[pair.0].map { same(pair.1, $0) } ?? false }
    case (.int(let x), .int(let y)): return x == y
    case (.double(let x), .double(let y)): return x == y
    case (.int(let x), .double(let y)): return Double(x) == y
    case (.double(let x), .int(let y)): return x == Double(y)
    default: return false
    }
}

// MARK: - Parsing

extension JSONValue {
    static func parse(_ text: String) throws -> JSONValue {
        var parser = JSONParser(Array(text.utf8))
        let value = try parser.value()
        parser.skipSpace()
        guard parser.done else { throw JSONError.bad("trailing text") }
        return value
    }
}

private struct JSONParser {
    let bytes: [UInt8]
    var at = 0
    init(_ bytes: [UInt8]) { self.bytes = bytes }

    var done: Bool { at >= bytes.count }
    mutating func skipSpace() {
        while at < bytes.count, bytes[at] == 0x20 || bytes[at] == 0x09 || bytes[at] == 0x0A || bytes[at] == 0x0D { at += 1 }
    }

    mutating func value() throws -> JSONValue {
        skipSpace()
        guard at < bytes.count else { throw JSONError.bad("empty") }
        switch bytes[at] {
        case 0x7B: return try object()
        case 0x5B: return try array()
        case 0x22: return .string(try string())
        case 0x74: try literal("true"); return .bool(true)
        case 0x66: try literal("false"); return .bool(false)
        case 0x6E: try literal("null"); return .null
        default: return try number()
        }
    }

    mutating func literal(_ word: String) throws {
        for b in word.utf8 {
            guard at < bytes.count, bytes[at] == b else { throw JSONError.bad("expected \(word)") }
            at += 1
        }
    }

    mutating func object() throws -> JSONValue {
        at += 1 // {
        var pairs: [(String, JSONValue)] = []
        skipSpace()
        if at < bytes.count, bytes[at] == 0x7D { at += 1; return .object(pairs) }
        while true {
            skipSpace()
            guard at < bytes.count, bytes[at] == 0x22 else { throw JSONError.bad("expected a key") }
            let key = try string()
            skipSpace()
            guard at < bytes.count, bytes[at] == 0x3A else { throw JSONError.bad("expected ':'") }
            at += 1
            pairs.append((key, try value()))
            skipSpace()
            guard at < bytes.count else { throw JSONError.bad("unterminated object") }
            if bytes[at] == 0x2C { at += 1; continue }
            if bytes[at] == 0x7D { at += 1; break }
            throw JSONError.bad("expected ',' or '}'")
        }
        return .object(pairs)
    }

    mutating func array() throws -> JSONValue {
        at += 1 // [
        var items: [JSONValue] = []
        skipSpace()
        if at < bytes.count, bytes[at] == 0x5D { at += 1; return .array(items) }
        while true {
            items.append(try value())
            skipSpace()
            guard at < bytes.count else { throw JSONError.bad("unterminated array") }
            if bytes[at] == 0x2C { at += 1; continue }
            if bytes[at] == 0x5D { at += 1; break }
            throw JSONError.bad("expected ',' or ']'")
        }
        return .array(items)
    }

    mutating func string() throws -> String {
        at += 1 // opening quote
        var scalars: [UInt8] = []
        func appendScalar(_ value: UInt32) {
            if let scalar = Unicode.Scalar(value) { scalars.append(contentsOf: Array(String(scalar).utf8)) }
        }
        while at < bytes.count {
            let b = bytes[at]; at += 1
            if b == 0x22 { return String(decoding: scalars, as: UTF8.self) }
            if b == 0x5C { // backslash
                guard at < bytes.count else { break }
                let e = bytes[at]; at += 1
                switch e {
                case 0x22: scalars.append(0x22)
                case 0x5C: scalars.append(0x5C)
                case 0x2F: scalars.append(0x2F)
                case 0x62: scalars.append(0x08)
                case 0x66: scalars.append(0x0C)
                case 0x6E: scalars.append(0x0A)
                case 0x72: scalars.append(0x0D)
                case 0x74: scalars.append(0x09)
                case 0x75:
                    let high = try hex4()
                    if high >= 0xD800, high <= 0xDBFF, at + 1 < bytes.count, bytes[at] == 0x5C, bytes[at + 1] == 0x75 {
                        at += 2
                        let low = try hex4()
                        let combined = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                        appendScalar(combined)
                    } else {
                        appendScalar(high)
                    }
                default: throw JSONError.bad("bad escape")
                }
            } else {
                scalars.append(b)
            }
        }
        throw JSONError.bad("unterminated string")
    }

    mutating func hex4() throws -> UInt32 {
        var v: UInt32 = 0
        for _ in 0..<4 {
            guard at < bytes.count else { throw JSONError.bad("bad \\u") }
            let c = bytes[at]; at += 1
            let digit: UInt32
            switch c {
            case 0x30...0x39: digit = UInt32(c - 0x30)
            case 0x41...0x46: digit = UInt32(c - 0x41 + 10)
            case 0x61...0x66: digit = UInt32(c - 0x61 + 10)
            default: throw JSONError.bad("bad hex")
            }
            v = v << 4 | digit
        }
        return v
    }

    mutating func number() throws -> JSONValue {
        let start = at
        var isDouble = false
        while at < bytes.count {
            let b = bytes[at]
            if b == 0x2E || b == 0x65 || b == 0x45 { isDouble = true }
            if (b >= 0x30 && b <= 0x39) || b == 0x2D || b == 0x2B || b == 0x2E || b == 0x65 || b == 0x45 {
                at += 1
            } else {
                break
            }
        }
        let text = String(decoding: bytes[start..<at], as: UTF8.self)
        guard !text.isEmpty else { throw JSONError.bad("expected a number") }
        if !isDouble, let i = Int64(text) { return .int(i) }
        guard let d = Double(text) else { throw JSONError.bad("bad number \(text)") }
        return .double(d)
    }
}

// MARK: - Serialising (for the query filter a case gives, passed back to the library as JSON text)

extension JSONValue {
    func serialized() -> String {
        switch self {
        case .null: return "null"
        case .bool(let b): return b ? "true" : "false"
        case .int(let i): return String(i)
        case .double(let d): return d == d.rounded() && abs(d) < 1e15 ? String(Int64(d)) : String(d)
        case .string(let s): return JSONValue.quote(s)
        case .array(let items): return "[" + items.map { $0.serialized() }.joined(separator: ",") + "]"
        case .object(let pairs):
            return "{" + pairs.map { JSONValue.quote($0.0) + ":" + $0.1.serialized() }.joined(separator: ",") + "}"
        }
    }

    private static func quote(_ s: String) -> String {
        var out = "\""
        for scalar in s.unicodeScalars {
            switch scalar {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            case let c where c.value < 0x20:
                let hex = String(c.value, radix: 16)
                out += "\\u" + String(repeating: "0", count: 4 - hex.count) + hex
            default: out.unicodeScalars.append(scalar)
            }
        }
        return out + "\""
    }
}
