import XCTest
@testable import Jazmin

/// The foundation slice's checks: the package builds, imports the C interface, links the C library, calls into it, and
/// turns a failing call into a `JazminError` without crashing. Reading real rows arrives in the next slice.
final class FoundationTests: XCTestCase {
    func testAbiVersionIsTheOneThisBuildSpeaks() {
        // The C interface this binding is written against. JAZMIN_ABI_VERSION in rust/jazmin-c/include/jazmin.h is 1.
        XCTAssertEqual(Jazmin.abiVersion, 1)
    }

    func testVersionIsReported() {
        XCTAssertFalse(Jazmin.version.isEmpty, "the C library should report a version string")
    }

    func testOpeningAMissingFileThrowsNotCrashes() {
        XCTAssertThrowsError(try JazminReader(path: "does-not-exist.jzm")) { error in
            guard let jazmin = error as? JazminError else {
                return XCTFail("expected a JazminError, got \(type(of: error)): \(error)")
            }
            // The library's own message came back through the C error, and the error was freed (no leak, no crash).
            XCTAssertFalse(jazmin.message.isEmpty, "the C library should give a message for a missing file")
        }
    }
}
