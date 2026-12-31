import XCTest
import Foundation
@testable import Jazmin

/// `JazminReader.openFile` streams a stored file block by block, holding about one block rather than the whole file.
/// The blocks join back to exactly what `readFile` gives. `js-files-key.jzm` holds `docs/za.bin` (600,000 bytes, more
/// than one block) and an empty file, opened with the owner key from the published `keys.json`.
final class FileStreamTests: XCTestCase {
    private func spec() -> String { ProcessInfo.processInfo.environment["JAZMIN_SPEC"] ?? "../spec" }

    private func ownerKey() throws -> String {
        let text = try String(contentsOfFile: spec() + "/fixtures/keys.json", encoding: .utf8)
        return try JSONValue.parse(text).member("key")?.string ?? ""
    }

    func testStreamingAStoredFileJoinsBackToReadFile() throws {
        let reader = try JazminReader(path: spec() + "/fixtures/js-files-key.jzm", options: OpenOptions(key: try ownerKey()))
        defer { reader.close() }

        var blocks: [[UInt8]] = []
        let stream = try reader.openFile("docs/za.bin")
        while let block = try stream.next() { blocks.append(block) }
        stream.close()

        XCTAssertGreaterThan(blocks.count, 1, "a 600 KB file should come in more than one block")
        XCTAssertEqual(blocks.flatMap { $0 }, try reader.readFile("docs/za.bin"), "the blocks joined equal readFile")

        // An empty stored file yields no block.
        XCTAssertTrue(try reader.openFile("empty.txt").readAll().isEmpty)

        // A path the key cannot see is refused up front, as readFile is.
        XCTAssertThrowsError(try reader.openFile("docs/none.bin")) { error in
            XCTAssertEqual((error as? JazminError)?.kind, .validation)
        }
    }
}
