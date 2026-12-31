import Foundation

/// Options for ``JazminReader/exportCSV(table:query:options:)`` (RFC 4180 CSV). A null is an empty field; text, dates,
/// binary (Base64) and JSON/list/object values follow the C library's rules.
public struct CSVOptions: Sendable {
    /// The record separator.
    public enum Newline: String, Sendable {
        case crlf = "\r\n"
        case lf = "\n"
        case cr = "\r"
    }

    /// One character; comma by default.
    public var delimiter: Character?
    public var newline: Newline?
    /// Write each masked column as the one column viewers show. Off by default (raw columns).
    public var maskedMerge: Bool
    public var reveal: Query.Reveal

    public init(
        delimiter: Character? = nil,
        newline: Newline? = nil,
        maskedMerge: Bool = false,
        reveal: Query.Reveal = .all
    ) {
        self.delimiter = delimiter
        self.newline = newline
        self.maskedMerge = maskedMerge
        self.reveal = reveal
    }

    func json() throws -> String? {
        var object: [String: Any] = [:]
        if let delimiter { object["delimiter"] = String(delimiter) }
        if let newline { object["newline"] = newline.rawValue }
        if maskedMerge {
            object["masked"] = "merge"
            switch reveal {
            case .all: break
            case .none: object["reveal"] = false
            case .columns(let names): object["reveal"] = names
            }
        }
        guard !object.isEmpty else { return nil }
        let data = try JSONSerialization.data(withJSONObject: object)
        return String(decoding: data, as: UTF8.self)
    }
}

/// Options for ``JazminReader/export(table:shape:options:)``.
public struct ExportOptions: Sendable {
    public enum Format: String, Sendable {
        case json
        case xml
    }

    /// A filter (JAZMIN's filter language as JSON text) over the rows the shape reads.
    public var filter: String?
    public var format: Format?
    /// Pretty-print (JSON only).
    public var pretty: Bool
    /// The name of the outermost XML element.
    public var root: String?

    public init(filter: String? = nil, format: Format? = nil, pretty: Bool = false, root: String? = nil) {
        self.filter = filter
        self.format = format
        self.pretty = pretty
        self.root = root
    }

    func json() throws -> String? {
        var object: [String: Any] = [:]
        if let filter {
            object["filter"] = try JSONSerialization.jsonObject(with: Data(filter.utf8))
        }
        if let format { object["format"] = format.rawValue }
        if pretty { object["pretty"] = true }
        if let root { object["root"] = root }
        guard !object.isEmpty else { return nil }
        let data = try JSONSerialization.data(withJSONObject: object)
        return String(decoding: data, as: UTF8.self)
    }
}
