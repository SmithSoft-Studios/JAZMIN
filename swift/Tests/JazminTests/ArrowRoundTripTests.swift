import XCTest
@testable import Jazmin

/// The test-only Arrow IPC writer (ArrowIPCWriter.swift) and reader (ArrowIPC.swift) must agree: what the writer
/// encodes, the reader decodes back to the same values. This holds the pair in step without the C library, before the
/// write conformance uses the writer against it.
final class ArrowRoundTripTests: XCTestCase {
    private func describe(_ v: Physical) -> String {
        switch v {
        case .null: return "null"
        case .int(let n): return "int(\(n))"
        case .double(let d): return d.isNaN ? "double(nan)" : "double(\(d))"
        case .bool(let b): return "bool(\(b))"
        case .text(let s): return "text(\(s))"
        case .binary(let b): return "binary(\(b))"
        case .timestamp(let n): return "timestamp(\(n))"
        case .list(let items): return "list[\(items.map(describe).joined(separator: ","))]"
        case .object(let m): return "object{\(m.keys.sorted().map { "\($0):\(describe(m[$0]!))" }.joined(separator: ","))}"
        }
    }

    private func assertSame(_ a: Physical, _ b: Physical, _ message: String = "") {
        XCTAssertEqual(describe(a), describe(b), message)
    }

    func testRoundTripEveryType() throws {
        let fields: [AField] = [
            AField(name: "i", kind: .int, children: []),
            AField(name: "f", kind: .float, children: []),
            AField(name: "b", kind: .bool, children: []),
            AField(name: "s", kind: .utf8, children: []),
            AField(name: "d", kind: .binary, children: []),
            AField(name: "t", kind: .timestamp, children: []),
            AField(name: "l", kind: .list, children: [AField(name: "item", kind: .int, children: [])]),
            AField(name: "o", kind: .object, children: [
                AField(name: "x", kind: .int, children: []),
                AField(name: "y", kind: .utf8, children: []),
            ]),
        ]
        let rows: [[Physical]] = [
            [.int(1), .double(1.5), .bool(true), .text("Ann"), .binary([1, 2, 3]), .timestamp(1_700_000_000_000),
             .list([.int(7), .int(8)]), .object(["x": .int(9), "y": .text("hi")])],
            [.int(-2), .double(-0.25), .bool(false), .text("Zoë"), .binary([]), .timestamp(0),
             .list([]), .object(["x": .int(0), "y": .text("")])],
            [.null, .null, .null, .null, .null, .null, .null, .null],
            [.int(1000), .double(.infinity), .bool(true), .text("café ☕"), .binary([255, 0, 128]),
             .timestamp(-5000), .list([.int(1), .int(2), .int(3)]), .object(["x": .int(-1), "y": .text("z")])],
        ]

        let (names, decoded) = try decodeArrow(encodeArrow(fields: fields, rows: rows))
        XCTAssertEqual(names, ["i", "f", "b", "s", "d", "t", "l", "o"])
        XCTAssertEqual(decoded.count, rows.count)
        for (row, expected) in zip(decoded, rows) {
            XCTAssertEqual(row.count, expected.count)
            for (got, want) in zip(row, expected) { assertSame(got, want) }
        }
    }

    func testRoundTripNoRows() throws {
        let fields = [AField(name: "id", kind: .int, children: [])]
        let (names, decoded) = try decodeArrow(encodeArrow(fields: fields, rows: []))
        XCTAssertEqual(names, ["id"])
        XCTAssertTrue(decoded.isEmpty)
    }

    func testRoundTripCrossesBatches() throws {
        let fields = [AField(name: "id", kind: .int, children: [])]
        let rows = (0..<10).map { [Physical.int(Int64($0))] } // batch size is 3, so this spans several batches
        let (_, decoded) = try decodeArrow(encodeArrow(fields: fields, rows: rows))
        XCTAssertEqual(decoded.map { if case .int(let n) = $0[0] { return n } else { return -1 } }, Array(0..<10).map(Int64.init))
    }
}
