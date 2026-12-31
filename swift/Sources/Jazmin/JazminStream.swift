import CJazmin

/// A stream of bytes from the C library, read a piece at a time.
///
/// `jazmin_query` and `jazmin_export_csv` hand back one of these. For a query the pieces, one after another, are a
/// whole Arrow IPC stream — the schema, then a batch of rows each time, then the end; Arrow's libraries read it. For a
/// CSV export each piece is whole records of CSV text. The stream frees itself (`deinit`), and may be freed before its
/// end.
///
/// A `final class` because it owns a C resource that must be freed exactly once; it is not copyable.
public final class JazminStream {
    private var handle: OpaquePointer?

    /// Wraps a non-nil `jazmin_stream *`. Internal: streams come from the reader.
    init(_ handle: OpaquePointer) {
        self.handle = handle
    }

    /// The next piece, or `nil` at the end of the stream. Throws a ``JazminError`` if the stream failed (after which it
    /// gives only errors).
    public func next() throws -> [UInt8]? {
        guard let handle else { return nil }
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = jazmin_stream_next(handle, &buffer, &error)
        guard status == Int32(JAZMIN_OK) else {
            throw JazminError.take(status: status, error: error)
        }
        defer { jazmin_buffer_free(&buffer) }
        // len 0 is the end-of-stream mark; after it, len stays 0.
        guard buffer.len > 0, let data = buffer.data else { return nil }
        return Array(UnsafeBufferPointer(start: data, count: buffer.len))
    }

    /// Reads the whole stream into one array of bytes. For a query that is the complete Arrow IPC stream; for a CSV
    /// export, the whole CSV document. Holds it all in memory — for a large result, read `next()` a piece at a time.
    public func readAll() throws -> [UInt8] {
        var all: [UInt8] = []
        while let piece = try next() {
            all.append(contentsOf: piece)
        }
        return all
    }

    /// Frees the stream. Safe to call more than once; `deinit` calls it too.
    public func close() {
        if let handle {
            jazmin_stream_free(handle)
            self.handle = nil
        }
    }

    deinit {
        close()
    }
}
