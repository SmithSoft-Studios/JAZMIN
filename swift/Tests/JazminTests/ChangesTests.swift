import Foundation
import XCTest
@testable import Jazmin

/// A change file written by a reader and applied by the owner (spec 7.9), end to end, on a file whose document lets
/// rows change. The conformance `sequences` level proves this broadly; this is a direct check of the public API.
final class ChangesTests: XCTestCase {
    private func tempPath() -> String {
        NSTemporaryDirectory() + "jazmin-swift-changes-" + UUID().uuidString + ".jzm"
    }

    func testWriteAndApplyAnUpdate() throws {
        let path = tempPath()
        defer { try? FileManager.default.removeItem(atPath: path) }

        // A plain file whose document allows updates to `note`, keyed by `id`.
        var options = CreateOptions(columns: [
            JazminColumn(name: "id", type: .int, nullable: false),
            JazminColumn(name: "note", type: .string),
        ])
        options.package = .object(["edit": .object([
            "key": .array([.string("id")]),
            "columns": .array([.string("note")]),
            "add": .bool(true),
            "delete": .bool(true),
        ])])
        let writer = try JazminWriter.create(path: path, options: options)
        let fields = [AField(name: "id", kind: .int, children: []), AField(name: "note", kind: .utf8, children: [])]
        try writer.rows(encodeArrow(fields: fields, rows: [[.int(1), .null], [.int(2), .null]]))
        try writer.finish()

        // A reader writes a change file: set row 1's note.
        let change: [UInt8]
        do {
            let reader = try JazminReader(path: path)
            defer { reader.close() }
            change = try reader.writeChanges(ChangeSet(update: [["id": .int(1), "note": .string("seen")]]))
        }

        // A dry run writes nothing and matches the real apply.
        let before = try Data(contentsOf: URL(fileURLWithPath: path))
        let dry = try JazminWriter.applyChanges(path: path, change: change, options: ApplyOptions(dryRun: true))
        XCTAssertEqual(dry.updated, 1)
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: path)), before, "a dry run changed the file")

        let applied = try JazminWriter.applyChanges(path: path, change: change)
        XCTAssertEqual(applied.updated, 1)
        XCTAssertEqual(applied.added, 0)
        XCTAssertEqual(applied.deleted, 0)
        XCTAssertTrue(applied.conflicts.isEmpty)
        XCTAssertTrue(applied.refused.isEmpty)
        XCTAssertFalse(FileManager.default.fileExists(atPath: path + ".lock"), "the lock is given back")

        let reader = try JazminReader(path: path)
        defer { reader.close() }
        XCTAssertEqual(try reader.count(), 2)
    }
}
