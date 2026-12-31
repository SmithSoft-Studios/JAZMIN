import CJazmin

/// A stored file (spec 6.8) streamed block by block.
///
/// ``JazminReader/openFile(_:)`` hands one back. The blocks one after another are the whole file — the same bytes
/// ``JazminReader/readFile(_:start:end:)`` gives — and the file's SHA-256 is checked once the last block is read, so a
/// file that does not match throws on the final `next()`. The stream frees itself (`deinit`) and may be freed before
/// its end; it keeps working after its reader is closed.
///
/// A `final class` because it owns a C resource that must be freed exactly once; it is not copyable.
public final class JazminFileStream {
    private var handle: OpaquePointer?

    /// Wraps a non-nil `jazmin_file_stream *`. Internal: file streams come from the reader.
    init(_ handle: OpaquePointer) {
        self.handle = handle
    }

    /// The next block, or `nil` at the end of the file. Throws a ``JazminError`` if a block failed (for a whole read,
    /// a SHA-256 mismatch throws here, on the final step).
    public func next() throws -> [UInt8]? {
        guard let handle else { return nil }
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = jazmin_file_next(handle, &buffer, &error)
        guard status == Int32(JAZMIN_OK) else {
            throw JazminError.take(status: status, error: error)
        }
        defer { jazmin_buffer_free(&buffer) }
        guard buffer.len > 0, let data = buffer.data else { return nil } // the empty buffer that ends the stream
        return Array(UnsafeBufferPointer(start: data, count: buffer.len))
    }

    /// Reads the whole file into one array of bytes. Holds it all in memory — for a large file, read `next()` a block
    /// at a time.
    public func readAll() throws -> [UInt8] {
        var all: [UInt8] = []
        while let block = try next() {
            all.append(contentsOf: block)
        }
        return all
    }

    /// Frees the stream. Safe to call more than once; `deinit` calls it too.
    public func close() {
        if let handle {
            jazmin_file_free(handle)
            self.handle = nil
        }
    }

    deinit {
        close()
    }
}
