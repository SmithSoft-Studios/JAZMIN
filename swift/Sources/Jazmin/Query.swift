import Foundation

/// Which rows and columns a query selects, mirroring the query every JAZMIN library takes.
///
/// `filter` is JAZMIN's filter language as JSON text (the filter object, for example `{"country":"ZA"}`); nil selects
/// every row. `select` names columns (as the file stores them); nil selects every column. `reverse` gives the last
/// row first, and then `offset` and `limit` count from the end.
///
/// A default `Query` (everything nil, `reverse` false, masking raw) sends no query JSON at all.
public struct Query: Sendable {
    /// Which unlocked masked columns give their real values when `maskedMerge` is on.
    public enum Reveal: Sendable {
        /// All of them (the default).
        case all
        /// None — show what the masks show even where a lock is open.
        case none
        /// Only these columns.
        case columns([String])
    }

    public var filter: String?
    public var select: [String]?
    public var offset: Int?
    public var limit: Int?
    public var reverse: Bool
    /// Present each masked column as the one column viewers show (`"masked":"merge"`). Off by default (raw columns).
    public var maskedMerge: Bool
    public var reveal: Reveal

    public init(
        filter: String? = nil,
        select: [String]? = nil,
        offset: Int? = nil,
        limit: Int? = nil,
        reverse: Bool = false,
        maskedMerge: Bool = false,
        reveal: Reveal = .all
    ) {
        self.filter = filter
        self.select = select
        self.offset = offset
        self.limit = limit
        self.reverse = reverse
        self.maskedMerge = maskedMerge
        self.reveal = reveal
    }

    /// The `query_json` for `jazmin_query` / `jazmin_export_csv`, or nil when the query is entirely default (pass NULL).
    func json() throws -> String? {
        var object: [String: Any] = [:]
        if let filter {
            object["filter"] = try JSONSerialization.jsonObject(with: Data(filter.utf8))
        }
        if let select { object["select"] = select }
        if let offset { object["offset"] = offset }
        if let limit { object["limit"] = limit }
        if reverse { object["reverse"] = true }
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
