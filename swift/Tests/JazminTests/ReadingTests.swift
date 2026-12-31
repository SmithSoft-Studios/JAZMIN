import XCTest
import Foundation
@testable import Jazmin

/// Reads the published interop fixtures (`spec/fixtures`, made-up keys) through the binding. Row values are proven
/// here through CSV export and `describe`/`count` (text and numbers); decoding the query's Arrow IPC stream into typed
/// values, and the shared conformance suite, come in the next slice.
final class ReadingTests: XCTestCase {
    /// Path to a fixture. Tests run from the package directory (`swift/`); override with JAZMIN_FIXTURES if needed.
    private func fixture(_ name: String) -> String {
        let base = ProcessInfo.processInfo.environment["JAZMIN_FIXTURES"] ?? "../spec/fixtures"
        return "\(base)/\(name)"
    }

    private func describeObject(_ reader: JazminReader) throws -> [String: Any] {
        let json = try reader.describe(.file)
        let object = try JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any]
        return try XCTUnwrap(object, "describe(.file) should be a JSON object")
    }

    func testDescribePlainFile() throws {
        let reader = try JazminReader(path: fixture("js-plain.jzm"))
        let file = try describeObject(reader)
        let tables = try XCTUnwrap(file["tables"] as? [[String: Any]])
        XCTAssertEqual(tables.count, 1)
        XCTAssertEqual(tables[0]["name"] as? String, "")
        XCTAssertEqual(tables[0]["rowCount"] as? Int, 500)
        let columns = try XCTUnwrap(tables[0]["columns"] as? [[String: Any]])
        XCTAssertEqual(columns.map { $0["name"] as? String },
                       ["id", "name", "country", "score", "balance", "joined", "active", "blob", "extra"])
        // A plain file reports that it is not encrypted.
        XCTAssertEqual(file["encrypted"] as? Bool, false)
    }

    func testCount() throws {
        let reader = try JazminReader(path: fixture("js-plain.jzm"))
        XCTAssertEqual(try reader.count(), 500)
        let za = try reader.count(filter: #"{"country":"ZA"}"#)
        XCTAssertGreaterThan(za, 0)
        XCTAssertLessThan(za, 500)
    }

    func testQueryProducesAnArrowStream() throws {
        let reader = try JazminReader(path: fixture("js-plain.jzm"))
        let bytes = try reader.query().readAll()
        // The schema and the row batches, as one Arrow IPC stream.
        XCTAssertGreaterThan(bytes.count, 0)
        // A selective query returns fewer bytes than the whole table.
        let two = try reader.query(Query(select: ["id"], limit: 2)).readAll()
        XCTAssertGreaterThan(two.count, 0)
        XCTAssertLessThan(two.count, bytes.count)
    }

    func testExportCSVHeaderAndSize() throws {
        let reader = try JazminReader(path: fixture("js-plain.jzm"))
        let bytes = try reader.exportCSV().readAll()
        let text = String(decoding: bytes, as: UTF8.self)
        // The first record is the header, the columns' names (robust to the record separator).
        XCTAssertTrue(text.hasPrefix("id,name,country,score,balance,joined,active,blob,extra"),
                      "CSV should begin with the column header, got: \(text.prefix(80))")
        XCTAssertGreaterThan(text.count, 500) // 500 rows of CSV, not just a header
    }

    func testGetRowAndRows() throws {
        let reader = try JazminReader(path: fixture("js-plain.jzm"))
        XCTAssertGreaterThan(try reader.row(at: 0).count, 0)
        XCTAssertGreaterThan(try reader.rows(start: 0, count: 3).count, 0)
        // A window past the end is a valid, empty-of-rows stream (still carries the schema).
        XCTAssertGreaterThan(try reader.rows(start: 100_000, count: 3).count, 0)
    }

    func testOpenWithKey() throws {
        let key = "jzk1-VXPWyw_by-nd5ZetTtzL4CmAjurRr_JU2M1CHKFSLPsbAVr5"
        let reader = try JazminReader(path: fixture("js-key.jzm"), options: OpenOptions(key: key))
        XCTAssertEqual(try reader.count(), 500)
        XCTAssertEqual(try describeObject(reader)["encrypted"] as? Bool, true)
    }

    func testOpenWithPassword() throws {
        let reader = try JazminReader(path: fixture("js-password.jzm"),
                                      options: OpenOptions(password: "jazmin-interop"))
        let file = try describeObject(reader)
        XCTAssertEqual(file["encrypted"] as? Bool, true)
        XCTAssertEqual(file["kdfIterations"] as? Int, 1000)
        XCTAssertEqual(try reader.count(), 500)
    }

    func testOpeningEncryptedWithoutAKeyIsAKeyError() throws {
        XCTAssertThrowsError(try JazminReader(path: fixture("js-key.jzm"))) { error in
            guard let jazmin = error as? JazminError else { return XCTFail("not a JazminError: \(error)") }
            XCTAssertTrue(jazmin.isKeyError, "expected a key error, got \(jazmin)")
        }
    }

    func testCallsOnAClosedReaderThrow() throws {
        let reader = try JazminReader(path: fixture("js-plain.jzm"))
        reader.close()
        XCTAssertThrowsError(try reader.count()) { error in
            XCTAssertEqual((error as? JazminError)?.kind, .closed)
        }
    }
}
