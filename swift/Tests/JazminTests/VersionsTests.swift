import XCTest
import Foundation
@testable import Jazmin

/// File versions (spec 11.3), read through the binding: the history newest first with notes and live row counts, and
/// opening the file as of an earlier version. The same results as the Rust core and the other libraries, proven
/// against the cross-language fixtures (`spec/fixtures`, made-up keys).
final class VersionsTests: XCTestCase {
    private func fixture(_ name: String) -> String {
        let base = ProcessInfo.processInfo.environment["JAZMIN_FIXTURES"] ?? "../spec/fixtures"
        return "\(base)/\(name)"
    }

    private func liveRows(_ version: JazminVersion) -> UInt64 {
        version.rows.reduce(0) { $0 + $1.rows }
    }

    func testVersionsNewestFirstWithNotes() throws {
        for name in ["js-versioned.jzm", "dotnet-versioned.jzm"] {
            let reader = try JazminReader(path: fixture(name))
            let versions = try reader.versions()
            XCTAssertEqual(versions.count, 3, name)
            XCTAssertEqual(versions.map { $0.version }, [2, 1, 0], name)
            XCTAssertEqual(
                versions.map { $0.note },
                ["added NA, dropped 1", "added east africa", "first write"], name)
            XCTAssertEqual(versions.map { liveRows($0) }, [5, 5, 3], name)
            for version in versions {
                XCTAssertFalse(version.writtenAt.isEmpty, name)
            }
        }
    }

    func testOpenAsOfAnEarlierVersion() throws {
        let name = "js-versioned.jzm"
        XCTAssertEqual(try JazminReader(path: fixture(name)).count(), 5)
        var options = OpenOptions()
        options.asOf = 0
        XCTAssertEqual(try JazminReader(path: fixture(name), options: options).count(), 3)
    }

    func testAsOfPastTheNewestIsValidationError() {
        var options = OpenOptions()
        options.asOf = 9
        XCTAssertThrowsError(try JazminReader(path: fixture("js-versioned.jzm"), options: options)) { error in
            XCTAssertEqual((error as? JazminError)?.kind, .validation)
        }
    }

    // A file written before versions (format 1.0-1.7.x) carries no version chain, so versions() falls back to the
    // backward trailer scan (spec 11.2): js-appended.jzm is two versions, 400 then 490 live rows, neither with a note.
    func testOldAppendedFileEnumeratesByScanning() throws {
        let reader = try JazminReader(path: fixture("js-appended.jzm"))
        let versions = try reader.versions()
        XCTAssertEqual(versions.map { $0.version }, [1, 0])
        for version in versions {
            XCTAssertNil(version.note)
        }
        XCTAssertEqual(versions.map { liveRows($0) }, [490, 400])
    }
}
