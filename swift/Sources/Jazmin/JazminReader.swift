import CJazmin

/// An open JAZMIN file.
///
/// This slice establishes opening, closing and lifetime (a `final class` so `deinit` frees the C reader exactly once).
/// Keys, passwords and the reading surface — querying rows, counting, describing, exporting — are added in the next
/// slice; the initializer already carries the shape they will use.
public final class JazminReader {
    /// The C `jazmin_reader *`, or nil once closed.
    private var handle: OpaquePointer?

    /// Opens the file at `path`. Throws a ``JazminError`` if it cannot be opened.
    ///
    /// Key, password and unlock-token parameters, and open options, come in the reading slice; a plain, unencrypted
    /// file opens with this.
    public init(path: String) throws {
        var reader: OpaquePointer?
        var error: OpaquePointer?
        let status = jazmin_open_path(path, nil, nil, nil, nil, &reader, &error)
        guard status == Int32(JAZMIN_OK), let reader else {
            throw JazminError.take(status: status, error: error)
        }
        handle = reader
    }

    /// Closes the file and frees the C reader. Safe to call more than once; `deinit` calls it too. Streams already
    /// opened from this reader keep working and free themselves.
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
