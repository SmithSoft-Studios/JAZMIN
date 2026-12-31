import Foundation
import XCTest
@testable import Jazmin

/// Reading CSV text into a file through the public API (spec 10.2). The conformance CSV vectors prove this broadly;
/// this is a direct check of `Jazmin.csvColumns` and `JazminWriter.csv`.
final class CSVImportTests: XCTestCase {
    func testInferColumnsAndImportRows() throws {
        let path = NSTemporaryDirectory() + "jazmin-swift-csvimport-" + UUID().uuidString + ".jzm"
        defer { try? FileManager.default.removeItem(atPath: path) }

        let csv = [UInt8]("id,name\n1,Ada\n2,Grace\n".utf8)

        let columns = try Jazmin.csvColumns(csv, inferTypes: true)
        XCTAssertEqual(columns.map(\.name), ["id", "name"])
        XCTAssertEqual(columns.first?.type, .int) // inferred from the values

        let writer = try JazminWriter.create(path: path, options: CreateOptions(columns: columns))
        try writer.csv(csv) // whole document in one call; the terminating empty call is implicit (more: false)
        let written = try writer.finish()
        XCTAssertEqual(written.first?.rowCount, 2)

        let reader = try JazminReader(path: path)
        defer { reader.close() }
        XCTAssertEqual(try reader.count(), 2)
    }
}
