import CJazmin

/// The JAZMIN library: the version it reports and, as the binding grows, its entry points.
///
/// This is the foundation of the Swift binding (#571). It establishes the package, the C module and the error and
/// lifetime shapes; reading a file's rows, then writing, follow in later slices.
public enum Jazmin {
    /// The C library's own version string, for example `"0.1.0"`.
    public static var version: String {
        guard let s = jazmin_version() else { return "" }
        return String(cString: s)
    }

    /// The version of the C interface this build speaks. A caller that links a different core can check it matches.
    public static var abiVersion: UInt32 {
        jazmin_abi_version()
    }
}
