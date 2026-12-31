import CJazmin

/// An error from the JAZMIN C library. Its `kind` is the library's status; `message` is the library's own text.
public struct JazminError: Error, CustomStringConvertible, Sendable {
    /// The kind of error, mirroring the C `jazmin_status` values. A struct of static members, not an enum, so a status
    /// from a newer core that this build doesn't name still round-trips through `rawValue` rather than trapping.
    public struct Kind: Equatable, Sendable {
        public let rawValue: Int32
        public init(rawValue: Int32) { self.rawValue = rawValue }

        public static let format = Kind(rawValue: Int32(JAZMIN_FORMAT))
        public static let key = Kind(rawValue: Int32(JAZMIN_KEY))
        public static let unlockRequired = Kind(rawValue: Int32(JAZMIN_UNLOCK_REQUIRED))
        public static let accessExpired = Kind(rawValue: Int32(JAZMIN_ACCESS_EXPIRED))
        public static let fileLocked = Kind(rawValue: Int32(JAZMIN_FILE_LOCKED))
        public static let validation = Kind(rawValue: Int32(JAZMIN_VALIDATION))
        public static let unsupported = Kind(rawValue: Int32(JAZMIN_UNSUPPORTED))
        public static let io = Kind(rawValue: Int32(JAZMIN_IO))
        public static let `internal` = Kind(rawValue: Int32(JAZMIN_INTERNAL))
        /// A call made on a reader (or other handle) that was already closed. The binding's own status, not the C
        /// library's; it has no C equivalent.
        public static let closed = Kind(rawValue: -1)
    }

    /// The kind of error.
    public let kind: Kind
    /// The library's message. May be empty if the library gave none.
    public let message: String

    public init(kind: Kind, message: String) {
        self.kind = kind
        self.message = message
    }

    /// Whether the file could not be opened for a key, password, lock or expiry reason, rather than a format or I/O one.
    public var isKeyError: Bool {
        kind == .key || kind == .unlockRequired || kind == .accessExpired || kind == .fileLocked
    }

    public var description: String {
        message.isEmpty ? "JAZMIN error \(kind.rawValue)" : "JAZMIN error \(kind.rawValue): \(message)"
    }
}

extension JazminError {
    /// Builds an error from a failed call's status and its `jazmin_error`, reading the message and freeing the error.
    /// Pass the status the call returned and the `error` out-parameter (which may be NULL).
    static func take(status: jazmin_status, error: OpaquePointer?) -> JazminError {
        var message = ""
        if let error {
            if let text = jazmin_error_message(error) {
                message = String(cString: text)
            }
            jazmin_error_free(error)
        }
        return JazminError(kind: Kind(rawValue: Int32(status)), message: message)
    }
}
