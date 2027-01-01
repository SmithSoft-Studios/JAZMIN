import CJazmin
import Foundation

/// What a `describe(_:)` call asks the file about.
public enum DescribeWhat: String, Sendable {
    /// The tables, their columns, row counts, indexes and the file's metadata.
    case file
    /// The stored files.
    case files
    /// The locks on stored files and masked columns.
    case locks
    /// The masked columns.
    case masked
    /// The viewer settings.
    case `package`
    /// How the file is shared with access keys.
    case access
    /// The saved export shapes.
    case shapes
}

/// An open JAZMIN file.
///
/// A `final class` so `deinit` frees the C reader exactly once. Reading methods throw ``JazminError`` on failure, and
/// ``JazminError/Kind/closed`` if called after `close()`.
public final class JazminReader {
    var handle: OpaquePointer?

    /// Opens the file at `path`. Credentials and options come from `options`.
    public init(path: String, options: OpenOptions = OpenOptions()) throws {
        let optionsJSON = try options.optionsJSON()
        var reader: OpaquePointer?
        var error: OpaquePointer?
        let status = try withCStrings([path, options.key, options.password, options.unlockToken, optionsJSON]) { c in
            jazmin_open_path(c[0], c[1], c[2], c[3], c[4], &reader, &error)
        }
        guard status == Int32(JAZMIN_OK), let reader else {
            throw JazminError.take(status: status, error: error)
        }
        handle = reader
    }

    /// Opens a file from its bytes, which are copied. Credentials and options come from `options`.
    public init(data: [UInt8], options: OpenOptions = OpenOptions()) throws {
        let optionsJSON = try options.optionsJSON()
        var reader: OpaquePointer?
        var error: OpaquePointer?
        let status = try withCStrings([options.key, options.password, options.unlockToken, optionsJSON]) { c in
            data.withUnsafeBufferPointer { bytes in
                jazmin_open_memory(bytes.baseAddress, bytes.count, c[0], c[1], c[2], c[3], &reader, &error)
            }
        }
        guard status == Int32(JAZMIN_OK), let reader else {
            throw JazminError.take(status: status, error: error)
        }
        handle = reader
    }

    private func live() throws -> OpaquePointer {
        guard let handle else { throw JazminError(kind: .closed, message: "the reader is closed") }
        return handle
    }

    // MARK: Reading

    /// Opens a lock for as long as the reader is open (spec 6.8.1, 7.6.8), with a password, an unlock token
    /// (`jzf1-…`), or both, as the lock's kind in `describe(.locks)` asks. The stored files behind it can then be
    /// read, and its masked columns become columns of their tables. Streams already open keep the columns they started
    /// with.
    public func unlock(_ lock: String, password: String? = nil, unlockToken: String? = nil) throws {
        let reader = try live()
        var error: OpaquePointer?
        let status = try withCStrings([lock, password, unlockToken]) { c in
            jazmin_unlock(reader, c[0], c[1], c[2], &error)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
    }

    /// What the file says about `what`, as JSON text (the shape is documented per `what` in the C header and spec).
    public func describe(_ what: DescribeWhat = .file) throws -> String {
        let reader = try live()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = jazmin_describe(reader, what.rawValue, &buffer, &error)
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeString(&buffer)
    }

    /// The file's versions (spec 11.3), newest first, as JSON text — the same JSON every binding returns. Programs
    /// that want typed values use `versions()`.
    public func versionsJSON() throws -> String {
        let reader = try live()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = jazmin_versions(reader, &buffer, &error)
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeString(&buffer)
    }

    /// The file's versions (spec 11.3), newest first: each with its number (0 is the full write, *k* the file after
    /// *k* appends), when it was written, its note (nil when none) and each table's live row count. Open the file as
    /// it was at an earlier version with `OpenOptions.asOf`. An access-controlled file needs the owner key.
    public func versions() throws -> [JazminVersion] {
        let json = try versionsJSON()
        do {
            return try JSONDecoder().decode([JazminVersion].self, from: Data(json.utf8))
        } catch {
            throw JazminError(kind: .internal, message: "the versions list was not valid JSON: \(error)")
        }
    }

    /// How many rows a filter selects; every row with nil `filter`. `filter` is JAZMIN's filter language as JSON text.
    public func count(table: String? = nil, filter: String? = nil) throws -> UInt64 {
        let reader = try live()
        var out: UInt64 = 0
        var error: OpaquePointer?
        let status = try withCStrings([table, filter]) { c in
            jazmin_count(reader, c[0], c[1], &out, &error)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return out
    }

    /// The rows a query selects, as an Arrow IPC stream (the schema, then batches of rows). `table` nil is the first
    /// table. Decode the stream with an Arrow library.
    public func query(_ query: Query = Query(), table: String? = nil) throws -> JazminStream {
        let reader = try live()
        let queryJSON = try query.json()
        var stream: OpaquePointer?
        var error: OpaquePointer?
        let status = try withCStrings([table, queryJSON]) { c in
            jazmin_query(reader, c[0], c[1], &stream, &error)
        }
        guard status == Int32(JAZMIN_OK), let stream else { throw JazminError.take(status: status, error: error) }
        return JazminStream(stream)
    }

    /// The rows a query selects as CSV text (RFC 4180), as a stream read a piece at a time. `query`'s masking is set
    /// through `options` here, not the query.
    public func exportCSV(table: String? = nil, query: Query = Query(), options: CSVOptions = CSVOptions()) throws -> JazminStream {
        let reader = try live()
        let queryJSON = try query.json()
        let optionsJSON = try options.json()
        var stream: OpaquePointer?
        var error: OpaquePointer?
        let status = try withCStrings([table, queryJSON, optionsJSON]) { c in
            jazmin_export_csv(reader, c[0], c[1], c[2], &stream, &error)
        }
        guard status == Int32(JAZMIN_OK), let stream else { throw JazminError.take(status: status, error: error) }
        return JazminStream(stream)
    }

    /// Runs an export shape over a table's rows and gives its JSON or XML as text. `shape` is the shape as JSON text,
    /// or a saved shape's name as a JSON string (`"\"invoice\""`), which reads the table it was saved for (`table` then
    /// nil).
    public func export(table: String? = nil, shape: String, options: ExportOptions = ExportOptions()) throws -> String {
        let reader = try live()
        let optionsJSON = try options.json()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = try withCStrings([table, shape, optionsJSON]) { c in
            jazmin_export(reader, c[0], c[1], c[2], &buffer, &error)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeString(&buffer)
    }

    /// One row by its stored number (from 0), as a whole Arrow IPC stream of one row. Fails on a deleted row — for a
    /// page by live position use ``rows(start:count:table:)``.
    public func row(at number: UInt64, table: String? = nil) throws -> [UInt8] {
        let reader = try live()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = try withCStrings([table]) { c in
            jazmin_get_row(reader, c[0], number, &buffer, &error)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeBytes(&buffer)
    }

    /// A window of up to `count` live rows starting at the `start`-th live row (from 0), as a whole Arrow IPC stream.
    /// Logical positions: deleted rows are not counted; a start past the end gives an empty stream.
    public func rows(start: UInt64, count: UInt64, table: String? = nil) throws -> [UInt8] {
        let reader = try live()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = try withCStrings([table]) { c in
            jazmin_get_rows(reader, c[0], start, count, &buffer, &error)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeBytes(&buffer)
    }

    /// The bytes of a stored file (spec 6.8), from `start` up to but not including `end`; the whole file by default.
    /// A whole read is checked against the file's SHA-256. A path this key cannot see, or one behind a lock that is
    /// not open, throws ``JazminError``.
    public func readFile(_ path: String, start: UInt64 = 0, end: UInt64 = .max) throws -> [UInt8] {
        let reader = try live()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = try withCStrings([path]) { c in
            jazmin_read_file(reader, c[0], start, end, &buffer, &error)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeBytes(&buffer)
    }

    /// Opens a stored file to stream block by block (holding about one block, not the whole file). A path this key
    /// cannot see, or one behind a closed lock, throws before any block. The stream keeps working after the reader is
    /// closed, and frees itself.
    public func openFile(_ path: String) throws -> JazminFileStream {
        let reader = try live()
        var stream: OpaquePointer?
        var error: OpaquePointer?
        let status = try withCStrings([path]) { c in
            jazmin_open_file(reader, c[0], &stream, &error)
        }
        guard status == Int32(JAZMIN_OK), let stream else { throw JazminError.take(status: status, error: error) }
        return JazminFileStream(stream)
    }

    /// Checks the whole file and reports what it found, as JSON text (`{"checkedBy", "sections", ...}`; the shape is
    /// documented in the C header and spec 6.9). Throws ``JazminError`` with ``JazminError/Kind/validation`` when the
    /// file does not hold together.
    public func verify() throws -> String {
        let reader = try live()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = jazmin_verify(reader, &buffer, &error)
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeString(&buffer)
    }

    /// A JSON Schema (draft 2020-12) for the JSON `export` gives for `shape` over the first table. No row is read.
    public func shapeSchema(_ shape: String) throws -> String {
        let reader = try live()
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = try withCStrings([shape]) { c in
            jazmin_shape_schema(reader, c[0], &buffer, &error)
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        return takeString(&buffer)
    }

    /// Closes the file and frees the C reader. Safe to call more than once; `deinit` calls it too. Streams already
    /// opened keep working and free themselves.
    public func close() {
        if let handle {
            jazmin_reader_free(handle)
            self.handle = nil
        }
    }

    deinit {
        close()
    }
}
