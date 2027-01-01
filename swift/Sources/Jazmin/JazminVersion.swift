/// One version a file holds (spec 11.3), as `JazminReader.versions()` reports it, newest first.
public struct JazminVersion: Sendable, Decodable {
    /// The version number: 0 is the full write, *k* the file after *k* appends.
    public let version: UInt64
    /// When this version was written, as ISO 8601 text (the same form `describe` uses).
    public let writtenAt: String
    /// The note given for this version, or nil when it has none.
    public let note: String?
    /// Each table's live row count at this version (deleted rows excluded), in the file's table order.
    public let rows: [TableRows]

    /// A table's live row count at a version.
    public struct TableRows: Sendable, Decodable {
        public let table: String
        public let rows: UInt64
    }
}
