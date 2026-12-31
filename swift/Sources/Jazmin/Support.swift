import CJazmin

/// Calls `body` with a C string for each element, NULL where the element is nil. The pointers are valid only for the
/// call — do not let them escape. Used to pass JAZMIN's optional `const char *` arguments (keys, option JSON, a table
/// name) without leaking or double-freeing.
func withCStrings<R>(_ strings: [String?], _ body: ([UnsafePointer<CChar>?]) throws -> R) throws -> R {
    func recurse(_ index: Int, _ pointers: [UnsafePointer<CChar>?]) throws -> R {
        if index == strings.count { return try body(pointers) }
        if let string = strings[index] {
            return try string.withCString { try recurse(index + 1, pointers + [$0]) }
        }
        return try recurse(index + 1, pointers + [nil])
    }
    return try recurse(0, [])
}

/// Reads an out-buffer a call filled, as a UTF-8 string, then frees it. For the JSON and text the C library returns.
func takeString(_ buffer: inout jazmin_buffer) -> String {
    defer { jazmin_buffer_free(&buffer) }
    guard buffer.len > 0, let data = buffer.data else { return "" }
    return String(decoding: UnsafeBufferPointer(start: data, count: buffer.len), as: UTF8.self)
}

/// Reads an out-buffer a call filled, as bytes, then frees it. For the Arrow IPC a single-row/window call returns.
func takeBytes(_ buffer: inout jazmin_buffer) -> [UInt8] {
    defer { jazmin_buffer_free(&buffer) }
    guard buffer.len > 0, let data = buffer.data else { return [] }
    return Array(UnsafeBufferPointer(start: data, count: buffer.len))
}
