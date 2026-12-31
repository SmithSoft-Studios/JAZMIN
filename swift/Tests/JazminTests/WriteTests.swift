import XCTest
import Foundation
@testable import Jazmin

/// The public write API, on its own (the conformance suite exercises it broadly; this is a direct round-trip through
/// `create` → `rows` → `finish`, read back with `JazminReader`). Rows are encoded with the test-only Arrow IPC writer,
/// exactly as a caller would hand the package Arrow IPC bytes.
final class WriteTests: XCTestCase {
    private func tempPath() -> String {
        NSTemporaryDirectory() + "jazmin-swift-write-unit-" + UUID().uuidString + ".jzm"
    }

    func testCreateThenReadBack() throws {
        let path = tempPath()
        defer { try? FileManager.default.removeItem(atPath: path) }

        let options = CreateOptions(
            columns: [
                JazminColumn(name: "id", type: .int, nullable: false, index: ["sorted"]),
                JazminColumn(name: "name", type: .string),
            ],
            metadata: ["title": .string("units"), "version": .int(2)]
        )
        let writer = try JazminWriter.create(path: path, options: options)
        let fields = [AField(name: "id", kind: .int, children: []), AField(name: "name", kind: .utf8, children: [])]
        let rows: [[Physical]] = [
            [.int(1), .text("Ann")],
            [.int(2), .text("Bo")],
            [.int(3), .text("Cy")],
        ]
        try writer.rows(encodeArrow(fields: fields, rows: rows))
        let written = try writer.finish()
        XCTAssertEqual(written.first?.rowCount, 3)

        XCTAssertTrue(FileManager.default.fileExists(atPath: path), "finish puts the file at its path")

        let reader = try JazminReader(path: path)
        defer { reader.close() }
        XCTAssertEqual(try reader.count(), 3)
        let describe = try JSONValue.parse(try reader.describe(.file))
        XCTAssertEqual(describe.member("tables")?.array?.first?.member("rowCount")?.intValue, 3)
    }

    func testNothingAtPathUntilFinish() throws {
        let path = tempPath()
        defer { try? FileManager.default.removeItem(atPath: path) }

        let writer = try JazminWriter.create(path: path, options: CreateOptions(columns: [JazminColumn(name: "id", type: .int)]))
        try writer.rows(encodeArrow(fields: [AField(name: "id", kind: .int, children: [])], rows: [[.int(7)]]))
        XCTAssertFalse(FileManager.default.fileExists(atPath: path), "the file appears only on finish")
        writer.close() // give it up
        XCTAssertFalse(FileManager.default.fileExists(atPath: path), "giving the writer up leaves the path untouched")
    }

    func testAppendAddsRows() throws {
        let path = tempPath()
        defer { try? FileManager.default.removeItem(atPath: path) }
        let fields = [AField(name: "id", kind: .int, children: [])]

        let create = try JazminWriter.create(path: path, options: CreateOptions(columns: [JazminColumn(name: "id", type: .int)]))
        try create.rows(encodeArrow(fields: fields, rows: [[.int(1)], [.int(2)]]))
        try create.finish()

        let append = try JazminWriter.append(path: path)
        try append.rows(encodeArrow(fields: fields, rows: [[.int(3)], [.int(4)], [.int(5)]]))
        let written = try append.finish()
        XCTAssertEqual(written.first?.inserted, 3)

        let reader = try JazminReader(path: path)
        defer { reader.close() }
        XCTAssertEqual(try reader.count(), 5)
    }

    func testCallsOnAFinishedWriterThrow() throws {
        let path = tempPath()
        defer { try? FileManager.default.removeItem(atPath: path) }
        let writer = try JazminWriter.create(path: path, options: CreateOptions(columns: [JazminColumn(name: "id", type: .int)]))
        try writer.finish()
        XCTAssertThrowsError(try writer.rows(encodeArrow(fields: [AField(name: "id", kind: .int, children: [])], rows: []))) { error in
            XCTAssertEqual((error as? JazminError)?.kind, .closed)
        }
    }
}
