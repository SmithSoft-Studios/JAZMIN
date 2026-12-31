// A small Arrow IPC stream writer, for the test target only — the mirror of ArrowIPC.swift's reader.
//
// The `Jazmin` package takes a writer's rows as the Arrow IPC bytes the C interface expects and depends on no Arrow
// library (design decision 7, the write side of it). The conformance suite gives rows as values, so the write tests
// must turn values into an Arrow IPC stream. Apache Arrow's Swift library does not write the types JAZMIN needs
// (Timestamp, List, Struct — see ArrowIPC.swift), so this writer, scoped to exactly the physical types JAZMIN uses,
// stands in for it here. It is test code: it is not part of the shipped package.
//
// It builds the FlatBuffers metadata (Message, Schema, Field, RecordBatch) by hand, back-to-front as FlatBuffers are
// built, and lays each batch's buffers in the body in the preorder ArrowIPC.swift's reader walks them. A round-trip
// test (encode then decode) holds the two in step.

// MARK: - Encoding values to a stream

/// The whole Arrow IPC stream for `fields` and `rows` (each row one `Physical` per field, in order): a schema message,
/// then a record batch for every `batch` rows, then the end-of-stream mark. Only the given fields are written.
func encodeArrow(fields: [AField], rows: [[Physical]], batch: Int = 3) -> [UInt8] {
    var stream: [UInt8] = []
    appendMessage(&stream, metadata: schemaMessage(fields), body: [])
    var start = 0
    while start < rows.count {
        let slice = Array(rows[start..<min(start + batch, rows.count)])
        let (metadata, body) = recordBatchMessage(fields: fields, rows: slice)
        appendMessage(&stream, metadata: metadata, body: body)
        start += batch
    }
    if rows.isEmpty { // a table with no rows still gets one empty batch, as an Arrow writer emits
        let (metadata, body) = recordBatchMessage(fields: fields, rows: [])
        appendMessage(&stream, metadata: metadata, body: body)
    }
    // End of stream: a continuation marker then a zero length.
    stream.append(contentsOf: [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0])
    return stream
}

/// One encapsulated message: the continuation marker, the metadata length, the metadata (padded to 8), then the body.
private func appendMessage(_ stream: inout [UInt8], metadata: [UInt8], body: [UInt8]) {
    var meta = metadata
    while (meta.count + 8) % 8 != 0 { meta.append(0) } // the 8 counts the marker+length prefix that precede it
    stream.append(contentsOf: [0xFF, 0xFF, 0xFF, 0xFF])
    stream.append(contentsOf: i32le(Int32(meta.count)))
    stream.append(contentsOf: meta)
    stream.append(contentsOf: body)
}

// MARK: - The schema message

private func schemaMessage(_ fields: [AField]) -> [UInt8] {
    let b = FB()
    let fieldOffsets = fields.map { buildField(b, $0) }
    let fieldsVector = b.offsetVector(fieldOffsets)
    b.startTable()
    b.addOffset(1, fieldsVector) // Schema.fields
    let schema = b.endTable()
    return messageBytes(b, headerType: 1, header: schema, bodyLength: 0)
}

private func buildField(_ b: FB, _ field: AField) -> Int {
    let name = b.string(field.name)
    let childOffsets = field.children.map { buildField(b, $0) }
    let children = field.children.isEmpty ? nil : b.offsetVector(childOffsets)
    let type = buildType(b, field.kind)
    b.startTable()
    b.addOffset(0, name) // Field.name
    b.addBool(1, true) // Field.nullable
    b.addByte(2, typeId(field.kind)) // Field.type_type
    b.addOffset(3, type) // Field.type
    if let children { b.addOffset(5, children) } // Field.children
    return b.endTable()
}

/// The Type table for a kind, and its union id (org.apache.arrow.flatbuf.Type).
private func typeId(_ kind: AField.Kind) -> UInt8 {
    switch kind {
    case .int: return 2
    case .float: return 3
    case .binary: return 4
    case .utf8: return 5
    case .bool: return 6
    case .timestamp: return 10
    case .list: return 12
    case .object: return 13
    case .other: return 0
    }
}

private func buildType(_ b: FB, _ kind: AField.Kind) -> Int {
    switch kind {
    case .int: // Int { bitWidth: 64, is_signed: true }
        b.startTable()
        b.addI32(0, 64)
        b.addBool(1, true)
        return b.endTable()
    case .float: // FloatingPoint { precision: DOUBLE = 2 }
        b.startTable()
        b.addI16(0, 2)
        return b.endTable()
    case .timestamp: // Timestamp { unit: MILLISECOND = 1, timezone: "UTC" }
        let tz = b.string("UTC")
        b.startTable()
        b.addI16(0, 1)
        b.addOffset(1, tz)
        return b.endTable()
    case .bool, .utf8, .binary, .list, .object, .other: // empty tables
        b.startTable()
        return b.endTable()
    }
}

// MARK: - A record batch message

private func recordBatchMessage(fields: [AField], rows: [[Physical]]) -> (metadata: [UInt8], body: [UInt8]) {
    var body: [UInt8] = []
    var nodes: [(length: Int64, nullCount: Int64)] = []
    var buffers: [(offset: Int64, length: Int64)] = []

    func addBuffer(_ data: [UInt8]) {
        while body.count % 8 != 0 { body.append(0) } // Arrow aligns each buffer to 8 bytes
        buffers.append((Int64(body.count), Int64(data.count)))
        body.append(contentsOf: data)
    }

    func encode(_ field: AField, _ values: [Physical]) {
        var nullCount = 0
        var validity = [UInt8](repeating: 0, count: (values.count + 7) / 8)
        for (i, value) in values.enumerated() {
            if case .null = value { nullCount += 1 } else { validity[i / 8] |= UInt8(1 << (i % 8)) }
        }
        nodes.append((Int64(values.count), Int64(nullCount)))
        addBuffer(nullCount == 0 ? [] : validity) // when nothing is null the validity buffer is empty

        switch field.kind {
        case .int, .timestamp:
            var data: [UInt8] = []
            for value in values { data.append(contentsOf: i64le(longOf(value))) }
            addBuffer(data)
        case .float:
            var data: [UInt8] = []
            for value in values { data.append(contentsOf: u64le(doubleOf(value).bitPattern)) }
            addBuffer(data)
        case .bool:
            var bits = [UInt8](repeating: 0, count: (values.count + 7) / 8)
            for (i, value) in values.enumerated() { if case .bool(true) = value { bits[i / 8] |= UInt8(1 << (i % 8)) } }
            addBuffer(bits)
        case .utf8, .binary:
            var offsets: [UInt8] = []
            var data: [UInt8] = []
            var position: Int32 = 0
            offsets.append(contentsOf: i32le(0))
            for value in values {
                let bytes = bytesOf(value)
                data.append(contentsOf: bytes)
                position += Int32(bytes.count)
                offsets.append(contentsOf: i32le(position))
            }
            addBuffer(offsets)
            addBuffer(data)
        case .list:
            var offsets: [UInt8] = []
            var position: Int32 = 0
            var childValues: [Physical] = []
            offsets.append(contentsOf: i32le(0))
            for value in values {
                if case .list(let items) = value { childValues.append(contentsOf: items); position += Int32(items.count) }
                offsets.append(contentsOf: i32le(position))
            }
            addBuffer(offsets)
            encode(field.children[0], childValues)
        case .object:
            for child in field.children {
                let childValues = values.map { value -> Physical in
                    if case .object(let members) = value { return members[child.name] ?? .null }
                    return .null
                }
                encode(child, childValues)
            }
        case .other:
            break
        }
    }

    for (field, index) in zip(fields, fields.indices) {
        encode(field, rows.map { $0[index] })
    }

    let b = FB()
    let nodesVector = b.structVector(nodes.map { ($0.length, $0.nullCount) })
    let buffersVector = b.structVector(buffers.map { ($0.offset, $0.length) })
    b.startTable()
    b.addI64(0, Int64(rows.count)) // RecordBatch.length
    b.addOffset(1, nodesVector) // RecordBatch.nodes
    b.addOffset(2, buffersVector) // RecordBatch.buffers
    let batch = b.endTable()
    return (messageBytes(b, headerType: 3, header: batch, bodyLength: Int64(body.count)), body)
}

// MARK: - The Message envelope

private func messageBytes(_ b: FB, headerType: UInt8, header: Int, bodyLength: Int64) -> [UInt8] {
    b.startTable()
    b.addI16(0, 4) // Message.version: MetadataVersion.V5 = 4
    b.addByte(1, headerType) // Message.header_type (union tag)
    b.addOffset(2, header) // Message.header
    b.addI64(3, bodyLength) // Message.bodyLength
    let message = b.endTable()
    return b.finish(message)
}

// MARK: - Pulling a physical value apart (the value was built to match its field's kind)

private func longOf(_ v: Physical) -> Int64 {
    switch v {
    case .int(let n): return n
    case .timestamp(let n): return n
    default: return 0
    }
}

private func doubleOf(_ v: Physical) -> Double {
    if case .double(let d) = v { return d }
    return 0
}

private func bytesOf(_ v: Physical) -> [UInt8] {
    switch v {
    case .text(let s): return Array(s.utf8)
    case .binary(let bytes): return bytes
    default: return []
    }
}

// MARK: - Little-endian bytes

private func i32le(_ v: Int32) -> [UInt8] { u32le(UInt32(bitPattern: v)) }
private func u32le(_ v: UInt32) -> [UInt8] { (0..<4).map { UInt8((v >> (8 * UInt32($0))) & 0xff) } }
private func i64le(_ v: Int64) -> [UInt8] { u64le(UInt64(bitPattern: v)) }
private func u64le(_ v: UInt64) -> [UInt8] { (0..<8).map { UInt8((v >> (8 * UInt64($0))) & 0xff) } }

// MARK: - A very small FlatBuffers builder (back-to-front, the mirror of ArrowIPC.swift's Flat reader)

/// Builds a FlatBuffers buffer. Bytes are written from the end toward the front; an object's "offset" is its distance
/// from the end, and a reference stores the forward distance to its target. Only what the Arrow metadata needs.
final class FB {
    private var buf: [UInt8] = [UInt8](repeating: 0, count: 1024)
    private var head: Int
    private var fields: [Int] = [] // the field slots of the table under construction: a position from the end, or 0
    private var tableStart = 0

    init() { head = buf.count }

    private var size: Int { buf.count - head }

    private func ensure(_ n: Int) {
        while head < n {
            let grow = buf.count
            buf = [UInt8](repeating: 0, count: grow) + buf
            head += grow
        }
    }

    private func put(_ byte: UInt8) { head -= 1; buf[head] = byte }

    private func pushByte(_ byte: UInt8) { ensure(1); put(byte) }
    private func pad(_ n: Int) { ensure(n); for _ in 0..<n { put(0) } }

    private func pushU16(_ v: UInt16) { ensure(2); put(UInt8(truncatingIfNeeded: v >> 8)); put(UInt8(truncatingIfNeeded: v)) }
    private func pushU32(_ v: UInt32) {
        ensure(4)
        for shift in [24, 16, 8, 0] { put(UInt8(truncatingIfNeeded: v >> UInt32(shift))) }
    }
    private func pushU64(_ v: UInt64) {
        ensure(8)
        for shift in [56, 48, 40, 32, 24, 16, 8, 0] { put(UInt8(truncatingIfNeeded: v >> UInt64(shift))) }
    }

    /// Pad so that, after `additional` more bytes, a field of width `size` lands aligned.
    private func prep(_ width: Int, _ additional: Int) {
        let padBytes = ((~(size + additional)) &+ 1) & (width - 1)
        pad(padBytes)
    }

    // MARK: Scalars inside a table

    func startTable() { fields = []; tableStart = size }

    private func slot(_ index: Int) {
        while fields.count <= index { fields.append(0) }
        fields[index] = size
    }

    func addI16(_ index: Int, _ v: Int16) { prep(2, 0); pushU16(UInt16(bitPattern: v)); slot(index) }
    func addI32(_ index: Int, _ v: Int32) { prep(4, 0); pushU32(UInt32(bitPattern: v)); slot(index) }
    func addI64(_ index: Int, _ v: Int64) { prep(8, 0); pushU64(UInt64(bitPattern: v)); slot(index) }
    func addBool(_ index: Int, _ v: Bool) { prep(1, 0); pushByte(v ? 1 : 0); slot(index) }
    func addByte(_ index: Int, _ v: UInt8) { prep(1, 0); pushByte(v); slot(index) }

    func addOffset(_ index: Int, _ target: Int) {
        prep(4, 0)
        pushU32(UInt32(size - target + 4))
        slot(index)
    }

    func endTable() -> Int {
        pushU32(0) // placeholder for the soffset to the vtable
        let objectEnd = size
        // The vtable: a voffset for each field (its distance from the table start), then the table size, then the
        // vtable size; written back-to-front, so highest field index first.
        for index in stride(from: fields.count - 1, through: 0, by: -1) {
            let location = fields[index]
            pushU16(location == 0 ? 0 : UInt16(objectEnd - location))
        }
        pushU16(UInt16(objectEnd - tableStart)) // the table's inline size
        pushU16(UInt16((fields.count + 2) * 2)) // the vtable's size
        let vtable = size
        patchI32(at: objectEnd, value: Int32(vtable - objectEnd)) // the soffset: vtable is before the table
        return objectEnd
    }

    private func patchI32(at offsetFromEnd: Int, value: Int32) {
        let index = buf.count - offsetFromEnd
        let v = UInt32(bitPattern: value)
        for i in 0..<4 { buf[index + i] = UInt8(truncatingIfNeeded: v >> (8 * UInt32(i))) }
    }

    // MARK: Strings, offset vectors, struct vectors

    func string(_ s: String) -> Int {
        let bytes = Array(s.utf8)
        pushByte(0) // strings are null-terminated (the null is not counted in the length)
        prep(4, bytes.count)
        ensure(bytes.count)
        for byte in bytes.reversed() { put(byte) }
        pushU32(UInt32(bytes.count))
        return size
    }

    func offsetVector(_ targets: [Int]) -> Int {
        prep(4, 4 * targets.count)
        prep(4, 4 * targets.count) // once for the length prefix, once for the elements
        for target in targets.reversed() {
            prep(4, 0)
            pushU32(UInt32(size - target + 4))
        }
        pushU32(UInt32(targets.count))
        return size
    }

    func structVector(_ items: [(Int64, Int64)]) -> Int {
        prep(4, 16 * items.count)
        prep(8, 16 * items.count) // length prefix, then 8-aligned 16-byte structs
        for (a, b) in items.reversed() {
            pushU64(UInt64(bitPattern: b)) // second field at the higher address
            pushU64(UInt64(bitPattern: a)) // first field at the lower address
        }
        pushU32(UInt32(items.count))
        return size
    }

    /// Finishes the buffer with `root` as its root table and returns the bytes, front to back.
    func finish(_ root: Int) -> [UInt8] {
        prep(4, 0)
        pushU32(UInt32(size - root + 4))
        return Array(buf[head..<buf.count])
    }
}
