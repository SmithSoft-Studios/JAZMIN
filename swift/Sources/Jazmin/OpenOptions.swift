import Foundation

/// How to open a file: the credentials, and the open-time options.
///
/// Credentials (`key`, `password`, `unlockToken`) are passed to the C library as their own arguments and never put in
/// any JSON. `key` is the file's key (`jzk1-…`) or an access key (`jza1-…`); `unlockToken` (`jzu1-…`) is for an online
/// access key.
public struct OpenOptions: Sendable {
    /// Where a key's last use is recorded (spec 7.7). The library's own folder by default.
    public enum AccessState: Sendable {
        /// The library's own folder (nothing is sent to the C library, which uses its default).
        case `default`
        /// Keep no record of a key's last use.
        case none
        /// A folder of your own.
        case folder(String)
    }

    public var key: String?
    public var password: String?
    public var unlockToken: String?
    /// The time an expiring key is checked against. The clock when nil.
    public var now: Date?
    public var accessState: AccessState
    /// Open the file as of an earlier version (spec 11.3): 0 is the full write, *k* the file after *k* appends (see
    /// `JazminReader.versions()`). nil opens the newest version; a version past the newest is a validation error.
    public var asOf: UInt64?

    public init(
        key: String? = nil,
        password: String? = nil,
        unlockToken: String? = nil,
        now: Date? = nil,
        accessState: AccessState = .default,
        asOf: UInt64? = nil
    ) {
        self.key = key
        self.password = password
        self.unlockToken = unlockToken
        self.now = now
        self.accessState = accessState
        self.asOf = asOf
    }

    /// The `options_json` for `jazmin_open_*`, or nil when there is nothing to send (pass NULL). Carries only `now`
    /// (epoch milliseconds) and `accessState`; never a credential.
    func optionsJSON() throws -> String? {
        var object: [String: Any] = [:]
        if let now {
            object["now"] = Int64((now.timeIntervalSince1970 * 1000).rounded())
        }
        switch accessState {
        case .default: break
        case .none: object["accessState"] = false
        case .folder(let path): object["accessState"] = path
        }
        if let asOf {
            object["asOf"] = asOf
        }
        guard !object.isEmpty else { return nil }
        let data = try JSONSerialization.data(withJSONObject: object)
        return String(decoding: data, as: UTF8.self)
    }
}
