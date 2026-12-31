// A small Arrow IPC stream reader, for the test target only.
//
// The `Jazmin` package gives a query's rows as the Arrow IPC bytes the C interface produces and depends on no Arrow
// library (design decision 7). The conformance suite, though, compares decoded cell values, so the tests need to turn
// those bytes into values. Apache Arrow's Swift library does not read the types JAZMIN writes — the Arrow v27.0.0
// implementation-status matrix leaves Swift's Timestamp, List and Struct cells blank, and JAZMIN uses all three — so
// this reader, scoped to exactly the physical types JAZMIN emits (Int64, Float64, Bool, Utf8, Binary, Timestamp(ms),
// List and Struct), stands in for it here. It is test code: it is not part of the shipped package.
//
// The reader parses only what it needs of the Arrow IPC stream and its FlatBuffers metadata (Message, Schema, Field
// and RecordBatch), drives the buffer walk from each field's physical type, and produces `Physical` values. Mapping a
// `Physical` to the value the suite writes (an int as a string, a datetime as ISO text, and so on) is JAZMIN's doing
// and lives in the conformance runner, which knows each column's JAZMIN type.

/// A value as Arrow stores it physically, before it is read as its JAZMIN type.
indirect enum Physical {
    case null
    case int(Int64)
    case double(Double)
    case bool(Bool)
    case text(String)
    case binary([UInt8])
    case timestamp(Int64) // milliseconds since 1970
    case list([Physical])
    case object([String: Physical])
}

enum ArrowError: Error, CustomStringConvertible {
    case malformed(String)
    var description: String {
        switch self {
        case .malformed(let why): return "malformed Arrow IPC stream: \(why)"
        }
    }
}

/// Reads a whole Arrow IPC stream (a schema, then record batches, then the end) and returns the field names in order
/// and every row, each row a `Physical` per field in that order.
func decodeArrow(_ bytes: [UInt8]) throws -> (names: [String], rows: [[Physical]]) {
    var cursor = 0
    var schema: [AField]?
    var names: [String] = []
    var rows: [[Physical]] = []

    func i32(_ at: Int) -> Int32 {
        var v: UInt32 = 0
        for i in 0..<4 { v |= UInt32(bytes[at + i]) << (8 * UInt32(i)) }
        return Int32(bitPattern: v)
    }

    while cursor + 4 <= bytes.count {
        let first = i32(cursor)
        cursor += 4
        var metaLen: Int
        if first == -1 { // the continuation marker; the real length follows
            guard cursor + 4 <= bytes.count else { throw ArrowError.malformed("truncated length") }
            metaLen = Int(i32(cursor))
            cursor += 4
        } else {
            metaLen = Int(first)
        }
        if metaLen == 0 { break } // the end of the stream
        guard cursor + metaLen <= bytes.count else { throw ArrowError.malformed("truncated metadata") }
        let message = Flat(bytes: bytes, base: cursor)
        cursor += metaLen
        let root = message.root()
        let headerType = message.byte(root, 1) ?? 0 // MessageHeader union tag: Schema = 1, RecordBatch = 3
        let bodyLength = Int(message.long(root, 3) ?? 0)
        let bodyStart = cursor
        guard cursor + bodyLength <= bytes.count else { throw ArrowError.malformed("truncated body") }
        cursor += bodyLength

        guard let header = message.table(root, 2) else { throw ArrowError.malformed("a message with no header") }
        switch headerType {
        case 1:
            let fields = try parseSchema(message, header)
            schema = fields
            names = fields.map { $0.name }
        case 3:
            guard let fields = schema else { throw ArrowError.malformed("a record batch before the schema") }
            rows.append(contentsOf: try decodeBatch(bytes: bytes, bodyStart: bodyStart, message: message, batch: header, fields: fields))
        default:
            break // a dictionary batch or anything else: JAZMIN writes none
        }
    }
    guard schema != nil else { throw ArrowError.malformed("no schema") }
    return (names, rows)
}

// MARK: - The schema

/// A field of the Arrow schema: its name, its physical kind, and, for a list or a struct, its children.
struct AField {
    enum Kind { case int, float, bool, utf8, binary, timestamp, list, object, other }
    let name: String
    let kind: Kind
    let children: [AField]
}

private func kindOf(_ typeType: UInt8) -> AField.Kind {
    switch typeType { // org.apache.arrow.flatbuf.Type
    case 2: return .int
    case 3: return .float
    case 4: return .binary
    case 5: return .utf8
    case 6: return .bool
    case 10: return .timestamp
    case 12: return .list
    case 13: return .object
    default: return .other
    }
}

private func parseSchema(_ flat: Flat, _ schema: Int) throws -> [AField] {
    guard let fields = flat.vector(schema, 1) else { return [] } // Schema.fields
    return try (0..<fields.count).map { try parseField(flat, fields.element($0)) }
}

private func parseField(_ flat: Flat, _ field: Int) throws -> AField {
    let name = flat.string(field, 0) ?? "" // Field.name
    let kind = kindOf(flat.byte(field, 2) ?? 0) // Field.type_type
    var children: [AField] = []
    if let kids = flat.vector(field, 5) { // Field.children
        children = try (0..<kids.count).map { try parseField(flat, kids.element($0)) }
    }
    return AField(name: name, kind: kind, children: children)
}

// MARK: - A record batch

/// Decodes one record batch into rows. Walks the field tree in the same preorder the stream lays its field nodes and
/// buffers in, builds a reader per top-level field, then reads each row across them.
private func decodeBatch(bytes: [UInt8], bodyStart: Int, message: Flat, batch: Int, fields: [AField]) throws -> [[Physical]] {
    let length = Int(message.long(batch, 0) ?? 0) // RecordBatch.length
    guard let nodes = message.vector(batch, 1), let buffers = message.vector(batch, 2) else {
        throw ArrowError.malformed("a record batch with no nodes or buffers")
    }
    if message.table(batch, 3) != nil { throw ArrowError.malformed("a compressed batch is not supported") }

    var nodeIndex = 0
    var bufferIndex = 0

    func node() throws -> (length: Int, nullCount: Int) {
        guard nodeIndex < nodes.count else { throw ArrowError.malformed("too few field nodes") }
        let at = nodes.structAt(nodeIndex, stride: 16)
        nodeIndex += 1
        return (Int(message.longAt(at)), Int(message.longAt(at + 8)))
    }

    func buffer() throws -> (offset: Int, length: Int) {
        guard bufferIndex < buffers.count else { throw ArrowError.malformed("too few buffers") }
        let at = buffers.structAt(bufferIndex, stride: 16)
        bufferIndex += 1
        return (bodyStart + Int(message.longAt(at)), Int(message.longAt(at + 8)))
    }

    func readColumn(_ field: AField) throws -> Column {
        let info = try node()
        let validity = try buffer()
        func valid(_ i: Int) -> Bool {
            if info.nullCount == 0 { return true }
            let byte = Int(bytes[validity.offset + i / 8])
            return (byte >> (i % 8)) & 1 == 1
        }
        switch field.kind {
        case .int, .float, .bool, .timestamp:
            let data = try buffer()
            return Column(length: info.length) { i in
                guard valid(i) else { return .null }
                switch field.kind {
                case .int: return .int(readI64(bytes, data.offset + i * 8))
                case .float: return .double(Double(bitPattern: readU64(bytes, data.offset + i * 8)))
                case .timestamp: return .timestamp(readI64(bytes, data.offset + i * 8))
                default: return .bool((Int(bytes[data.offset + i / 8]) >> (i % 8)) & 1 == 1)
                }
            }
        case .utf8, .binary:
            let offsets = try buffer()
            let data = try buffer()
            let isText = field.kind == .utf8
            return Column(length: info.length) { i in
                guard valid(i) else { return .null }
                let start = Int(readI32(bytes, offsets.offset + i * 4))
                let end = Int(readI32(bytes, offsets.offset + (i + 1) * 4))
                let slice = Array(bytes[(data.offset + start)..<(data.offset + end)])
                return isText ? .text(String(decoding: slice, as: UTF8.self)) : .binary(slice)
            }
        case .list:
            let offsets = try buffer()
            let child = try readColumn(field.children[0])
            return Column(length: info.length) { i in
                guard valid(i) else { return .null }
                let start = Int(readI32(bytes, offsets.offset + i * 4))
                let end = Int(readI32(bytes, offsets.offset + (i + 1) * 4))
                return .list((start..<end).map { child.value($0) })
            }
        case .object:
            let children = try field.children.map { (child: $0, column: try readColumn($0)) }
            return Column(length: info.length) { i in
                guard valid(i) else { return .null }
                var out: [String: Physical] = [:]
                for pair in children { out[pair.child.name] = pair.column.value(i) }
                return .object(out)
            }
        case .other:
            throw ArrowError.malformed("an Arrow type JAZMIN does not write")
        }
    }

    let columns = try fields.map { try readColumn($0) }
    guard nodeIndex == nodes.count, bufferIndex == buffers.count else {
        throw ArrowError.malformed("field nodes or buffers left over")
    }
    return (0..<length).map { row in columns.map { $0.value(row) } }
}

/// A decoded column: how many rows it has, and the `Physical` at each row.
private struct Column {
    let length: Int
    let value: (Int) -> Physical
}

// MARK: - Little-endian reads

private func readI32(_ b: [UInt8], _ at: Int) -> Int32 {
    var v: UInt32 = 0
    for i in 0..<4 { v |= UInt32(b[at + i]) << (8 * UInt32(i)) }
    return Int32(bitPattern: v)
}

private func readU64(_ b: [UInt8], _ at: Int) -> UInt64 {
    var v: UInt64 = 0
    for i in 0..<8 { v |= UInt64(b[at + i]) << (8 * UInt64(i)) }
    return v
}

private func readI64(_ b: [UInt8], _ at: Int) -> Int64 {
    Int64(bitPattern: readU64(b, at))
}

// MARK: - A very small FlatBuffers reader

/// Reads the pieces of the Arrow FlatBuffers metadata this decoder needs: a table's scalar and sub-object fields,
/// strings and vectors. `base` is where the message's bytes start in the stream; every offset here is relative to it.
private struct Flat {
    let bytes: [UInt8]
    let base: Int

    private func u16(_ at: Int) -> Int {
        Int(bytes[base + at]) | (Int(bytes[base + at + 1]) << 8)
    }
    private func u32(_ at: Int) -> Int {
        var v: UInt32 = 0
        for i in 0..<4 { v |= UInt32(bytes[base + at + i]) << (8 * UInt32(i)) }
        return Int(v)
    }
    private func i32abs(_ at: Int) -> Int {
        Int(Int32(bitPattern: UInt32(u32(at))))
    }

    func root() -> Int { u32(0) }

    func longAt(_ at: Int) -> Int64 { readI64(bytes, base + at) }

    /// The absolute (within the message) position of a table field's value, or nil when the field is absent.
    private func fieldPos(_ table: Int, _ index: Int) -> Int? {
        let vtable = table - i32abs(table) // the vtable sits before the table
        let vtableSize = u16(vtable)
        let slot = vtable + 4 + index * 2
        if slot - vtable >= vtableSize { return nil }
        let voffset = u16(slot)
        if voffset == 0 { return nil }
        return table + voffset
    }

    /// A one-byte scalar field (a union tag, an enum, a bool).
    func byte(_ table: Int, _ index: Int) -> UInt8? {
        guard let at = fieldPos(table, index) else { return nil }
        return bytes[base + at]
    }

    /// An 8-byte scalar field.
    func long(_ table: Int, _ index: Int) -> Int64? {
        guard let at = fieldPos(table, index) else { return nil }
        return readI64(bytes, base + at)
    }

    /// A sub-table field: its position, following the forward offset stored at the field.
    func table(_ table: Int, _ index: Int) -> Int? {
        guard let at = fieldPos(table, index) else { return nil }
        return at + u32(at)
    }

    /// A string field.
    func string(_ table: Int, _ index: Int) -> String? {
        guard let at = fieldPos(table, index) else { return nil }
        let start = at + u32(at)
        let length = u32(start)
        let from = base + start + 4
        return String(decoding: bytes[from..<(from + length)], as: UTF8.self)
    }

    /// A vector field.
    func vector(_ table: Int, _ index: Int) -> Vector? {
        guard let at = fieldPos(table, index) else { return nil }
        let start = at + u32(at)
        return Vector(flat: self, start: start, count: u32(start))
    }

    /// A vector of sub-tables, strings or inline structs.
    struct Vector {
        let flat: Flat
        let start: Int // where the count is; elements begin 4 bytes on
        let count: Int

        /// The position of the `i`-th element that is a table or a string (it stores a forward offset).
        func element(_ i: Int) -> Int {
            let at = start + 4 + i * 4
            return at + flat.u32(at)
        }

        /// The position of the `i`-th inline struct element of the given stride.
        func structAt(_ i: Int, stride: Int) -> Int {
            start + 4 + i * stride
        }
    }
}
