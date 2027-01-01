import XCTest
import Foundation
import CJazminTestRoots
@testable import Jazmin

// The shared conformance suite (spec/conformance), through the Swift package. A case names a file, how to open it, one
// thing to do, and the result that must come back; the suite is language-neutral JSON, so this runs the same cases the
// Rust core, the C interface, Java, Go and the others run. Rows come back as Arrow IPC bytes and are decoded by the
// test-only reader in ArrowIPC.swift, then read as the suite writes them (README, "Values").
//
// This step covers reading: open, count, describe, find/rows, get, verify, read-all, the access-control views
// (access, locks, masked), opening a lock (unlock), reading a masked column as one column (merged), the stored files
// (files, actions, read-file, read-file-range, package, saved shapes), running an export shape (shape, to JSON and to
// XML) and checking publisher signatures (verify-publisher). The plain, query, encrypted, shared, merged, files and
// signed levels all pass in full — every reading level the suite has. Only send (a write) waits for a later slice and
// is recorded as deferred. An operation the suite grows that is neither supported nor deferred fails the run, so
// nothing slips through.
final class ConformanceTests: XCTestCase {
    // Operations this slice performs.
    static let supported: Set<String> = [
        "open", "count", "describe", "find", "rows", "get", "verify", "read-all",
        "access", "locks", "masked", "merged", "versions",
        "files", "actions", "package", "shapes", "shape", "read-file", "read-file-range",
        "verify-publisher", "send",
    ]
    // Every check op the suite has is now supported.
    static let deferred: Set<String> = []

    func testPlainLevel() throws { try runLevel("plain") }
    func testQueryLevel() throws { try runLevel("query") }
    func testEncryptedLevel() throws { try runLevel("encrypted") }
    func testSharedLevel() throws { try runLevel("shared") }
    func testMergedLevel() throws { try runLevel("merged") }
    func testFilesLevel() throws { try runLevel("files") }
    func testSignedLevel() throws { try runLevel("signed") }
    func testVersionsLevel() throws { try runLevel("versions") }
    func testWriteLevel() throws { try runWriteLevel() }
    func testSequencesLevel() throws { try runSequencesLevel() }

    // MARK: - Running a level

    private func runLevel(_ level: String) throws {
        let dir = specRoot() + "/conformance/cases/" + level
        let files = try FileManager.default.contentsOfDirectory(atPath: dir)
            .filter { $0.hasSuffix(".json") }.sorted()
        XCTAssertFalse(files.isEmpty, "no case files in \(dir)")

        var ran = 0, deferredCount = 0
        var failures: [String] = []
        for file in files {
            let doc = try JSONValue.parse(readText(dir + "/" + file))
            for rawCase in doc.member("cases")?.array ?? [] {
                let c = try resolve(rawCase)
                let id = c.member("id")?.string ?? "?"
                let op = c.member("do")?.member("op")?.string ?? "open"
                if Self.deferred.contains(op) {
                    deferredCount += 1
                    continue
                }
                guard Self.supported.contains(op) else {
                    failures.append("\(id): unknown op \(op)")
                    continue
                }
                let fixtures = c.member("files")?.array?.compactMap { $0.string } ?? []
                for (i, fixture) in fixtures.enumerated() {
                    ran += 1
                    // Each file is opened by path and from memory in turn; both must give the same result.
                    if let why = check(c, fixture: fixture, fromMemory: i % 2 == 1) {
                        failures.append("\(id) [\(fixture)]: \(why)")
                    }
                }
            }
        }
        print("Swift conformance level \(level): \(ran) checks run, \(deferredCount) deferred, \(failures.count) failed")
        XCTAssertTrue(failures.isEmpty, "level \(level):\n" + failures.joined(separator: "\n"))
    }

    /// Why a case fails for one file under spec/fixtures, or nil when it passes.
    private func check(_ c: JSONValue, fixture: String, fromMemory: Bool) -> String? {
        checkPath(c, path: specRoot() + "/fixtures/" + fixture, fromMemory: fromMemory)
    }

    /// Why a case fails for the file at an absolute path (a fixture, or a file the write level just wrote), or nil.
    private func checkPath(_ c: JSONValue, path: String, fromMemory: Bool) -> String? {
        let expect = c.member("expect") ?? .object([])
        let wantError = expect.member("error")?.string
        let errorIfAny = expect.member("errorIfAny")?.string
        do {
            let actual = try perform(c, path: path, fromMemory: fromMemory)
            if errorIfAny != nil { return nil } // the file was sound this time, which is allowed
            if let want = wantError { return "expected a \(want) error, got \(actual.serialized())" }
            if let describe = expect.member("describe") {
                // Compared only on the members the case lists.
                guard case .object(let wanted) = describe, let got = actual.member("describe") else {
                    return "describe shape"
                }
                for (name, value) in wanted where !same(value, got.member(name) ?? .null) {
                    return "describe.\(name): expected \(value.serialized()), got \((got.member(name) ?? .null).serialized())"
                }
                return nil
            }
            return same(expect, actual) ? nil : "expected \(expect.serialized()), got \(actual.serialized())"
        } catch let e as JazminError {
            let got = kindName(e)
            if let want = wantError ?? errorIfAny {
                return got == want ? nil : "\(got) error: \(e) (expected a \(want) error)"
            }
            return "\(got) error: \(e)"
        } catch {
            return "\(error)"
        }
    }

    // MARK: - One operation

    private func perform(_ c: JSONValue, path: String, fromMemory: Bool) throws -> JSONValue {
        let doIt = c.member("do") ?? .object([])
        let op = doIt.member("op")?.string ?? "open"
        let name = c.member("table")?.string ?? doIt.member("table")?.string

        // verify-publisher checks a file's signatures on the C interface directly; it opens no reader (the path is
        // used whether the case runs by path or from memory).
        if op == "verify-publisher" {
            return try verifyPublisher(doIt, open: c.member("open") ?? .object([]), path: path)
        }

        let options = try openOptions(c.member("open") ?? .object([]))

        let reader: JazminReader
        if fromMemory {
            reader = try JazminReader(data: fixtureBytes(path), options: options)
        } else {
            reader = try JazminReader(path: path, options: options)
        }
        defer { reader.close() }

        // Open each lock the case lists, after the reader is open (spec 7.6, 6.8.1).
        for entry in c.member("open")?.member("unlock")?.array ?? [] {
            try reader.unlock(entry.member("lock")?.string ?? "",
                              password: entry.member("password")?.string,
                              unlockToken: entry.member("unlockToken")?.string)
        }

        switch op {
        case "open":
            return .object([])
        case "send":
            // Can this key send these changes? {} when the file lets it, else the refusal (spec 7.9). The reader was
            // opened with the key, so the change file is sealed with it: no key/password given.
            _ = try reader.writeChanges(changeSet(doIt))
            return .object([])
        case "count":
            let filter = doIt.member("filter")?.serialized()
            let n = try reader.count(table: name, filter: filter)
            return .object([("count", .int(Int64(n)))])
        case "describe":
            _ = try reader.count(table: name) // a named table that is not there is a validation error, as for a query
            return .object([("describe", try describe(reader, table: name))])
        case "find", "rows":
            let stream = try reader.query(query(doIt), table: name)
            defer { stream.close() }
            let rows = try canonicalRows(reader, table: name, bytes: try stream.readAll())
            return .object([("rows", .array(rows))])
        case "get":
            let row = doIt.member("row")?.intValue ?? 0
            let rows = try canonicalRows(reader, table: name, bytes: try reader.row(at: UInt64(row), table: name))
            return .object([("row", rows.first ?? .null)])
        case "verify":
            let result = try JSONValue.parse(reader.verify())
            return .object([("verify", .object([("checkedBy", result.member("checkedBy") ?? .null)]))])
        case "versions":
            // The versions a file holds (spec 11.3), newest first. writtenAt is left out: it differs per fixture and
            // is a number in JavaScript but a string here, so the cases compare only version, note and rows.
            let entries = try reader.versions().map { v -> JSONValue in
                let rows = v.rows.map { t in JSONValue.object([("table", .string(t.table)), ("rows", .int(Int64(t.rows)))]) }
                return .object([
                    ("version", .int(Int64(v.version))),
                    ("note", v.note.map { JSONValue.string($0) } ?? .null),
                    ("rows", .array(rows)),
                ])
            }
            return .object([("versions", .array(entries))])
        case "read-all":
            let file = try JSONValue.parse(reader.describe(.file))
            for table in file.member("tables")?.array ?? [] {
                let stream = try reader.query(Query(), table: table.member("name")?.string)
                _ = try stream.readAll()
                stream.close()
            }
            _ = try reader.verify()
            return .object([])
        case "locks":
            return .object([("locks", try view(reader, .locks))])
        case "access":
            return .object([("access", try accessView(reader, table: name))])
        case "masked":
            let tableName = try resolvedTableName(reader, table: name)
            let masked = (try view(reader, .masked)).array?.filter { $0.member("table")?.string == tableName } ?? []
            let trimmed = masked.map { entry -> JSONValue in
                guard case .object(let pairs) = entry else { return entry }
                return .object(pairs.filter { $0.0 != "table" })
            }
            return .object([("masked", .array(trimmed))])
        case "merged":
            return .object([("merged", try merged(reader, doIt, table: name))])
        case "package":
            return .object([("package", try JSONValue.parse(reader.describe(.package)))])
        case "shapes":
            return .object([("shapes", try view(reader, .shapes))])
        case "files":
            let files = (try view(reader, .files)).array ?? []
            let projected = files.map { file -> JSONValue in
                var pairs: [(String, JSONValue)] = []
                for key in ["path", "type", "size", "sha256", "lock"] where file.member(key) != nil {
                    pairs.append((key, file.member(key)!))
                }
                return .object(pairs)
            }
            return .object([("files", .array(projected))])
        case "actions":
            let path = doIt.member("path")?.string ?? ""
            let files = (try view(reader, .files)).array ?? []
            guard let file = files.first(where: { $0.member("path")?.string == path }) else {
                throw JazminError(kind: .validation, message: "no such file: \(path)") // the caller's mistake, as the C library reports
            }
            return .object([("actions", file.member("actions") ?? .null)])
        case "shape":
            return try shape(reader, doIt, table: name)
        case "read-file":
            let bytes = try reader.readFile(doIt.member("path")?.string ?? "")
            return .object([("file", .object([("size", .int(Int64(bytes.count))), ("sha256", .string(SHA256.hex(bytes)))]))])
        case "read-file-range":
            let start = UInt64(doIt.member("start")?.intValue ?? 0)
            let end = doIt.member("end")?.intValue.map { UInt64($0) } ?? .max
            let bytes = try reader.readFile(doIt.member("path")?.string ?? "", start: start, end: end)
            return .object([("bytes", .string(Data(bytes).base64EncodedString()))])
        default:
            throw ConformanceError.unsupported(op)
        }
    }

    // MARK: - An export shape (spec 10.4)

    private func shape(_ reader: JazminReader, _ doIt: JSONValue, table name: String?) throws -> JSONValue {
        let shapeValue = doIt.member("shape") ?? .null
        let isXML = doIt.member("format")?.string == "xml"
        var options = ExportOptions()
        if let filter = doIt.member("filter") { options.filter = filter.serialized() }
        if let format = doIt.member("format")?.string { options.format = format == "xml" ? .xml : .json }
        if !isXML, case .bool(true)? = doIt.member("pretty") { options.pretty = true }
        if let root = doIt.member("root")?.string { options.root = root }
        // A saved shape (a string) reads the table it was saved for, so no table is given.
        let table: String? = shapeValue.string != nil ? nil : name
        let out = try reader.export(table: table, shape: shapeValue.serialized(), options: options)
        if isXML { return .object([("xml", .string(comparableXML(out)))]) }
        return .object([("json", .string(compactJSON(out)))])
    }

    // MARK: - Masked columns as one column (spec 7.6.8)

    private func merged(_ reader: JazminReader, _ doIt: JSONValue, table name: String?) throws -> JSONValue {
        var q = query(doIt)
        q.maskedMerge = true
        if let reveal = doIt.member("reveal") {
            switch reveal {
            case .bool(true): q.reveal = .all
            case .bool(false): q.reveal = .none
            case .array(let items): q.reveal = .columns(items.compactMap { $0.string })
            default: q.reveal = .all
            }
        }
        let stream = try reader.query(q, table: name)
        defer { stream.close() }
        let bytes = try stream.readAll()
        // The columns the stream declares (a masked column merged to one is a single column); decode each with its own
        // type when the table has one, else as a flat column (a merged masked column comes back as text).
        let specs = try JSONValue.parse(Jazmin.arrowColumns(bytes)).array ?? []
        let tableCols = try tableColumns(reader, table: name)
        var columns: [JSONValue] = []
        var decodeCols: [String: JZColumn] = [:]
        for spec in specs {
            let specName = spec.member("name")?.string ?? ""
            let specType = spec.member("type")?.string ?? "string"
            columns.append(.object([("name", .string(specName)), ("type", .string(specType))]))
            if let own = tableCols[specName], own.type == specType {
                decodeCols[specName] = own
            } else {
                decodeCols[specName] = JZColumn(.object([("name", .string(specName)), ("type", .string(specType))]))
            }
        }
        let (names, rows) = try decodeArrow(bytes)
        let decoded = try rows.map { row -> JSONValue in
            var pairs: [(String, JSONValue)] = []
            for (i, nm) in names.enumerated() {
                guard let col = decodeCols[nm] else { throw ConformanceError.decode("no column \(nm)") }
                pairs.append((nm, try canonical(row[i], col)))
            }
            return .object(pairs)
        }
        return .object([("columns", .array(columns)), ("rows", .array(decoded))])
    }

    // MARK: - describe views (access, locks, masked)

    private func view(_ reader: JazminReader, _ what: DescribeWhat) throws -> JSONValue {
        let parsed = try JSONValue.parse(reader.describe(what))
        if parsed.isNull { return .array([]) }
        return parsed
    }

    /// The `access` view reshaped flat, as the suite compares it (spec 7.6.5): the file-wide members and the asked
    /// table's members at one level, the partitions in name order.
    private func accessView(_ reader: JazminReader, table name: String?) throws -> JSONValue {
        let info = try JSONValue.parse(reader.describe(.access))
        if info.isNull { return .null }
        let tableName = try resolvedTableName(reader, table: name)
        let ofTable = info.member("tables")?.array?.first { $0.member("table")?.string == tableName } ?? .object([])
        var members: [(String, JSONValue)] = []
        if case .object(let pairs) = info {
            for (key, value) in pairs where key != "tables" {
                members.append((key, key == "visiblePartitions" ? sortedStrings(value) : value))
            }
        }
        if case .object(let pairs) = ofTable {
            for (key, value) in pairs where key != "table" { members.append((key, value)) }
        }
        return .object(members)
    }

    private func resolvedTableName(_ reader: JazminReader, table name: String?) throws -> String {
        if let name { return name }
        let file = try JSONValue.parse(reader.describe(.file))
        return file.member("tables")?.array?.first?.member("name")?.string ?? ""
    }

    // MARK: - Rows

    private func canonicalRows(_ reader: JazminReader, table: String?, bytes: [UInt8]) throws -> [JSONValue] {
        let columns = try tableColumns(reader, table: table)
        let (names, rows) = try decodeArrow(bytes)
        return try rows.map { row in
            var pairs: [(String, JSONValue)] = []
            for (i, name) in names.enumerated() {
                guard let column = columns[name] else { throw ConformanceError.decode("no column \(name)") }
                pairs.append((name, try canonical(row[i], column)))
            }
            return .object(pairs)
        }
    }

    /// A value as the suite writes it (spec 10.1, README "Values"), read as its JAZMIN column type.
    private func canonical(_ value: Physical, _ column: JZColumn) throws -> JSONValue {
        if case .null = value { return .null }
        switch column.type {
        case "int":
            if case .int(let v) = value { return .string(String(v)) }
        case "float":
            if case .double(let d) = value {
                if d.isNaN { return .string("NaN") }
                if d.isInfinite { return .string(d < 0 ? "-Infinity" : "Infinity") }
                return .double(d)
            }
        case "bool":
            if case .bool(let b) = value { return .bool(b) }
        case "string", "decimal":
            if case .text(let t) = value { return .string(t) }
        case "datetime":
            if case .timestamp(let ms) = value { return .string(momentText(ms)) }
        case "binary":
            if case .binary(let bytes) = value { return .string(Data(bytes).base64EncodedString()) }
        case "json":
            if case .text(let t) = value { return try JSONValue.parse(t) }
        case "list":
            if case .list(let items) = value, let item = column.item {
                return .array(try items.map { try canonical($0, item) })
            }
        case "object":
            if case .object(let dict) = value, let fields = column.fields {
                return .object(try fields.map { ($0.name, try canonical(dict[$0.name] ?? .null, $0)) })
            }
        default:
            break
        }
        throw ConformanceError.decode("a \(column.type) column held the wrong kind of value")
    }

    // MARK: - describe

    private func describe(_ reader: JazminReader, table name: String?) throws -> JSONValue {
        let file = try JSONValue.parse(reader.describe(.file))
        let tables = file.member("tables")?.array ?? []
        guard let table = (name == nil ? tables.first : tables.first { $0.member("name")?.string == name }) else {
            throw ConformanceError.decode("no table")
        }
        let indexes = (table.member("indexes")?.array ?? [])
            .map { "\($0.member("column")?.string ?? ""):\($0.member("kind")?.string ?? "")" }
            .sorted().map { JSONValue.string($0) }
        var pairs: [(String, JSONValue)] = [
            ("tables", .array(tables.map { .string($0.member("name")?.string ?? "") })),
            ("table", .string(table.member("name")?.string ?? "")),
            ("columns", .array((table.member("columns")?.array ?? []).map { columnOf($0) })),
            ("indexes", .array(indexes)),
            ("sortedBy", table.member("sortedBy") ?? .array([])),
        ]
        if let sort = table.member("sort")?.array, !sort.isEmpty {
            pairs.append(("sort", .array(sort.map { key in
                .object([
                    ("column", key.member("column") ?? .null),
                    ("nocase", key.member("nocase") ?? .bool(false)),
                    ("natural", key.member("natural") ?? .bool(false)),
                ])
            })))
        }
        pairs.append(("rowCount", table.member("rowCount") ?? .int(0)))
        pairs.append(("metadata", file.member("metadata") ?? .object([])))
        pairs.append(("readerFeatures", sortedStrings(file.member("readerFeatures"))))
        pairs.append(("writerFeatures", sortedStrings(file.member("writerFeatures"))))
        pairs.append(("encrypted", file.member("encrypted") ?? .bool(false)))
        if let kdf = file.member("kdfIterations") { pairs.append(("kdfIterations", kdf)) }
        return .object(pairs)
    }

    private func columnOf(_ column: JSONValue) -> JSONValue {
        var pairs: [(String, JSONValue)] = [
            ("name", column.member("name") ?? .null),
            ("type", column.member("type") ?? .null),
            ("nullable", column.member("nullable") ?? .bool(false)),
        ]
        if let item = column.member("item") { pairs.append(("item", columnOf(item))) }
        if let fields = column.member("fields")?.array { pairs.append(("fields", .array(fields.map { columnOf($0) }))) }
        return .object(pairs)
    }

    private func sortedStrings(_ value: JSONValue?) -> JSONValue {
        .array((value?.array ?? []).compactMap { $0.string }.sorted().map { JSONValue.string($0) })
    }

    // MARK: - The table's columns, as JAZMIN types

    private func tableColumns(_ reader: JazminReader, table name: String?) throws -> [String: JZColumn] {
        _ = try reader.count(table: name) // a named table that is not there is a validation error
        let file = try JSONValue.parse(reader.describe(.file))
        let tables = file.member("tables")?.array ?? []
        guard let table = (name == nil ? tables.first : tables.first { $0.member("name")?.string == name }),
              let columns = table.member("columns")?.array else {
            throw ConformanceError.decode("no columns")
        }
        var map: [String: JZColumn] = [:]
        for column in columns {
            let jz = JZColumn(column)
            map[jz.name] = jz
        }
        return map
    }

    // MARK: - A query from a case's "do"

    private func query(_ doIt: JSONValue) -> Query {
        var q = Query()
        if let filter = doIt.member("filter") { q.filter = filter.serialized() }
        if let select = doIt.member("select")?.array { q.select = select.compactMap { $0.string } }
        if let offset = doIt.member("offset")?.intValue { q.offset = Int(offset) }
        if let limit = doIt.member("limit")?.intValue { q.limit = Int(limit) }
        if case .bool(true)? = doIt.member("reverse") { q.reverse = true }
        return q
    }

    // MARK: - Open options from a case's "open"

    private func openOptions(_ open: JSONValue) throws -> OpenOptions {
        var options = OpenOptions()
        options.key = open.member("key")?.string
        options.password = open.member("password")?.string
        options.unlockToken = open.member("unlockToken")?.string
        // The suite only reads, so it keeps no record of a key's last use (README, "The clock").
        options.accessState = .none
        if let now = open.member("now")?.string {
            options.now = Date(timeIntervalSince1970: Double(isoToMillis(now)) / 1000.0)
        }
        if let asOf = open.member("asOf")?.intValue {  // open the file as of an earlier version (spec 11.3)
            options.asOf = UInt64(asOf)
        }
        return options
    }

    // MARK: - The write level (write a file, then read it back as the checks say)

    private func runWriteLevel() throws {
        let dir = specRoot() + "/conformance/cases/write"
        let files = try FileManager.default.contentsOfDirectory(atPath: dir)
            .filter { $0.hasSuffix(".json") }.sorted()
        XCTAssertFalse(files.isEmpty, "no case files in \(dir)")

        let (tempRoot, persist) = writtenRoot("write")
        defer { if !persist { try? FileManager.default.removeItem(atPath: tempRoot) } }

        var ran = 0
        var failures: [String] = []
        for file in files {
            let doc = try JSONValue.parse(readText(dir + "/" + file))
            for rawCase in doc.member("cases")?.array ?? [] {
                let c = try resolve(rawCase)
                let id = c.member("id")?.string ?? "?"
                let path = tempRoot + "/" + writtenName(id)
                let wantError = c.member("expect")?.member("error")?.string
                do {
                    try writeCase(c.member("write") ?? .object([]), to: path)
                } catch let error as JazminError {
                    if let want = wantError {
                        if kindName(error) != want { failures.append("\(id): refused with \(kindName(error)) (expected \(want))") }
                    } else {
                        failures.append("\(id): refused: \(error)")
                    }
                    continue
                }
                if wantError != nil {
                    failures.append("\(id): written, and should have been refused")
                    continue
                }
                for check in c.member("checks")?.array ?? [] {
                    ran += 1
                    if let why = checkPath(check, path: path, fromMemory: false) {
                        failures.append("\(id) \((check.member("do") ?? .null).serialized()): \(why)")
                    }
                }
            }
        }
        print("Swift conformance level write: \(ran) checks run, 0 deferred, \(failures.count) failed")
        XCTAssertTrue(failures.isEmpty, "level write:\n" + failures.joined(separator: "\n"))
    }

    /// Writes one case's file: a writer per the `write` spec, each table's rows as an Arrow IPC stream, its stored
    /// files, then finish. Throws (and gives the writer up) if the library refuses it.
    private func writeCase(_ write: JSONValue, to path: String) throws {
        let writer = try JazminWriter.create(path: path, options: createOptions(write))
        do {
            let tables: [(name: String?, columns: [JSONValue], rows: [JSONValue])]
            if let specs = write.member("tables")?.array {
                tables = specs.map { (name: $0.member("name")?.string,
                                      columns: $0.member("columns")?.array ?? [],
                                      rows: $0.member("rows")?.array ?? []) }
            } else {
                tables = [(name: nil, columns: write.member("columns")?.array ?? [], rows: write.member("rows")?.array ?? [])]
            }
            for table in tables {
                // Only the columns some row gives a value for (the Arrow writer's rule); the first column if none do.
                let given = table.columns.filter { column in
                    let name = column.member("name")?.string ?? ""
                    return table.rows.contains { $0.member(name) != nil }
                }
                let columns = given.isEmpty ? Array(table.columns.prefix(1)) : given
                let fields = columns.map { arrowField($0) }
                let rows = try table.rows.map { row in
                    try columns.map { column in
                        try physical(row.member(column.member("name")?.string ?? "") ?? .null,
                                     type: column.member("type")?.string ?? "string", column: column)
                    }
                }
                try writer.rows(encodeArrow(fields: fields, rows: rows), table: table.name)
            }
            for stored in write.member("files")?.array ?? [] {
                try writer.file(fileSpec(stored), bytes: try storedBytes(stored.member("content") ?? .object([])))
            }
            try writer.finish()
        } catch {
            writer.close() // give the writer up; the path is left untouched
            throw error
        }
    }

    // MARK: Building write options and Arrow fields from a case

    private func createOptions(_ write: JSONValue) -> CreateOptions {
        var options = CreateOptions()
        if let specs = write.member("tables")?.array {
            options.tables = specs.map {
                TableSpec(name: $0.member("name")?.string,
                          columns: jazminColumns($0.member("columns")?.array ?? []),
                          sortedBy: sortKeys($0.member("sortedBy")))
            }
        } else {
            options.columns = jazminColumns(write.member("columns")?.array ?? [])
            options.sortedBy = sortKeys(write.member("sortedBy"))
        }
        if case .object(let pairs)? = write.member("metadata") {
            var metadata: [String: JazminValue] = [:]
            for (key, value) in pairs { metadata[key] = jazminValue(value) }
            options.metadata = metadata
        }
        options.chunkRows = write.member("chunkRows")?.intValue.map(Int.init)
        options.codec = write.member("codec")?.string
        options.kdfIterations = write.member("kdfIterations")?.intValue.map(Int.init)
        if let access = write.member("access") { options.access = accessOptions(access) }
        options.locks = lockSpecs(write.member("locks"))
        // The write spec's `edit` becomes the document's package { edit } (even when edit is null).
        if let edit = write.member("edit") { options.package = .object(["edit": jazminValue(edit)]) }
        options.key = write.member("key")?.string
        options.password = write.member("password")?.string
        return options
    }

    private func accessOptions(_ access: JSONValue) -> AccessOptions {
        var options = AccessOptions()
        options.partitionBy = access.member("partitionBy")?.string
        if case .object(let pairs)? = access.member("columnGroups") {
            var groups: [String: [String]] = [:]
            for (name, cols) in pairs { groups[name] = (cols.array ?? []).compactMap { $0.string } }
            options.columnGroups = groups
        }
        if let grants = access.member("grants")?.array { options.grants = grants.map { grant($0) } }
        if case .bool(let b)? = access.member("regroup") { options.regroup = b }
        return options
    }

    private func grant(_ g: JSONValue) -> Grant {
        var grant = Grant(key: g.member("key")?.string ?? "")
        grant.rows = accessValue(g.member("rows"))
        grant.columns = accessValue(g.member("columns"))
        grant.files = accessValue(g.member("files"))
        grant.label = g.member("label")?.string
        if let expires = g.member("expires")?.string { grant.expires = Date(timeIntervalSince1970: Double(isoToMillis(expires)) / 1000.0) }
        grant.unlockToken = g.member("unlockToken")?.string
        if let edit = g.member("edit") {
            var grantEdit = GrantEdit()
            grantEdit.columns = accessValue(edit.member("columns"))
            if case .bool(let b)? = edit.member("add") { grantEdit.add = b }
            if case .bool(let b)? = edit.member("delete") { grantEdit.delete = b }
            grant.edit = grantEdit
        }
        return grant
    }

    private func accessValue(_ value: JSONValue?) -> Access? {
        guard let value else { return nil }
        if value.string == "*" { return .all }
        if let names = value.array { return .names(names.compactMap { $0.string }) }
        return nil
    }

    private func lockSpecs(_ value: JSONValue?) -> [LockSpec]? {
        guard let locks = value?.array else { return nil }
        return locks.map { lock in
            var spec = LockSpec(id: lock.member("id")?.string ?? "")
            spec.password = lock.member("password")?.string
            spec.unlockToken = lock.member("unlockToken")?.string
            spec.iterations = lock.member("iterations")?.intValue.map(Int.init)
            spec.keyService = lock.member("keyService")?.string
            if case .bool(let b)? = lock.member("online") { spec.online = b }
            return spec
        }
    }

    private func jazminColumns(_ columns: [JSONValue]) -> [JazminColumn] {
        columns.map { column in
            let type = JazminColumn.Kind(rawValue: column.member("type")?.string ?? "string") ?? .string
            var children: [JazminColumn] = []
            if type == .list, let item = column.member("item") { children = jazminColumns([item]) }
            if type == .object { children = jazminColumns(column.member("fields")?.array ?? []) }
            var nullable = true
            if case .bool(let b)? = column.member("nullable") { nullable = b }
            return JazminColumn(
                name: column.member("name")?.string ?? "item",
                type: type,
                nullable: nullable,
                description: column.member("description")?.string,
                index: (column.member("index")?.array ?? []).compactMap { $0.string },
                children: children,
                mask: columnMask(column.member("mask"))
            )
        }
    }

    private func columnMask(_ value: JSONValue?) -> Mask? {
        guard let value else { return nil }
        return Mask(lock: value.member("lock")?.string ?? "",
                    show: value.member("show").map { jazminValue($0) },
                    rows: value.member("rows").map { $0.serialized() })
    }

    private func sortKeys(_ value: JSONValue?) -> [SortKey]? {
        guard let items = value?.array else { return nil }
        return items.map { entry in
            if let column = entry.string { return SortKey(column) }
            var nocase = false, natural = false
            if case .bool(let b)? = entry.member("nocase") { nocase = b }
            if case .bool(let b)? = entry.member("natural") { natural = b }
            return SortKey(entry.member("column")?.string ?? "", nocase: nocase, natural: natural)
        }
    }

    private func fileSpec(_ stored: JSONValue) -> FileSpec {
        FileSpec(
            path: stored.member("path")?.string ?? "",
            type: stored.member("type")?.string,
            groups: (stored.member("groups")?.array)?.compactMap { $0.string },
            actions: stored.member("actions").map { jazminValue($0) },
            lock: stored.member("lock")?.string
        )
    }

    private func storedBytes(_ content: JSONValue) throws -> [UInt8] {
        if let text = content.member("text")?.string { return [UInt8](text.utf8) }
        if let base64 = content.member("base64")?.string { return [UInt8](Data(base64Encoded: base64) ?? Data()) }
        if let repeated = content.member("repeat")?.string, let size = content.member("size")?.intValue.map(Int.init) {
            let unit = [UInt8](Data(base64Encoded: repeated) ?? Data())
            guard !unit.isEmpty else { return [] }
            var out = [UInt8]()
            out.reserveCapacity(size)
            while out.count < size { out.append(contentsOf: unit) }
            return Array(out.prefix(size))
        }
        return []
    }

    // MARK: Values to physical Arrow

    private func arrowField(_ column: JSONValue) -> AField {
        let type = column.member("type")?.string ?? "string"
        var children: [AField] = []
        if type == "list", let item = column.member("item") { children = [arrowField(item)] }
        if type == "object" { children = (column.member("fields")?.array ?? []).map { arrowField($0) } }
        return AField(name: column.member("name")?.string ?? "item", kind: arrowKind(type), children: children)
    }

    private func arrowKind(_ type: String) -> AField.Kind {
        switch type {
        case "int": return .int
        case "float": return .float
        case "bool": return .bool
        case "datetime": return .timestamp
        case "binary": return .binary
        case "list": return .list
        case "object": return .object
        default: return .utf8 // string, decimal, json all travel as Arrow Utf8
        }
    }

    private func physical(_ value: JSONValue, type: String, column: JSONValue) throws -> Physical {
        if value.isNull { return .null }
        switch type {
        case "int": return .int(int64(value))
        case "float": return .double(doubleValue(value))
        case "bool": if case .bool(let b) = value { return .bool(b) }; return .null
        case "string", "decimal": return .text(value.string ?? "")
        case "datetime": return .timestamp(isoToMillis(value.string ?? ""))
        case "binary": return .binary([UInt8](Data(base64Encoded: value.string ?? "") ?? Data()))
        case "json": return .text(value.serialized()) // the json column stores the value's JSON text
        case "list":
            let item = column.member("item") ?? .object([])
            let itemType = item.member("type")?.string ?? "string"
            return .list(try (value.array ?? []).map { try physical($0, type: itemType, column: item) })
        case "object":
            var members: [String: Physical] = [:]
            for field in column.member("fields")?.array ?? [] {
                let name = field.member("name")?.string ?? ""
                members[name] = try physical(value.member(name) ?? .null, type: field.member("type")?.string ?? "string", column: field)
            }
            return .object(members)
        default:
            return .null
        }
    }

    private func int64(_ value: JSONValue) -> Int64 {
        switch value {
        case .int(let n): return n
        case .double(let d): return Int64(d)
        case .string(let s): return Int64(s) ?? 0
        default: return 0
        }
    }

    private func doubleValue(_ value: JSONValue) -> Double {
        switch value {
        case .double(let d): return d
        case .int(let n): return Double(n)
        case .string(let s):
            switch s {
            case "NaN": return .nan
            case "Infinity": return .infinity
            case "-Infinity": return -.infinity
            default: return Double(s) ?? 0
            }
        default: return 0
        }
    }

    private func jazminValue(_ value: JSONValue) -> JazminValue {
        switch value {
        case .null: return .null
        case .bool(let b): return .bool(b)
        case .int(let n): return .int(n)
        case .double(let d): return .double(d)
        case .string(let s): return .string(s)
        case .array(let items): return .array(items.map { jazminValue($0) })
        case .object(let pairs):
            var members: [String: JazminValue] = [:]
            for (key, value) in pairs { members[key] = jazminValue(value) }
            return .object(members)
        }
    }

    // MARK: - The sequences level (write a shared file, apply append/update steps, read it back)

    // Step kinds this slice applies; change/apply (change files) and hold/release (concurrency) come in a later slice.
    private func runSequencesLevel() throws {
        let dir = specRoot() + "/conformance/cases/sequences"
        let files = try FileManager.default.contentsOfDirectory(atPath: dir)
            .filter { $0.hasSuffix(".json") }.sorted()
        XCTAssertFalse(files.isEmpty, "no case files in \(dir)")

        let (tempRoot, persist) = writtenRoot("sequences")
        defer { if !persist { try? FileManager.default.removeItem(atPath: tempRoot) } }

        var ran = 0
        var failures: [String] = []
        for file in files {
            let doc = try JSONValue.parse(readText(dir + "/" + file))
            for rawCase in doc.member("cases")?.array ?? [] {
                let c = try resolve(rawCase)
                let id = c.member("id")?.string ?? "?"
                let steps = c.member("steps")?.array ?? []
                let path = tempRoot + "/" + writtenName(id)
                let write = c.member("write") ?? .object([])
                var stopped: String?
                do {
                    try writeCase(write, to: path)
                    stopped = try applySteps(steps, write: write, path: path)
                } catch let error as JazminError {
                    failures.append("\(id): a step was refused: \(error)")
                    continue
                }
                if let stopped {
                    failures.append("\(id): \(stopped)")
                    continue
                }
                for check in c.member("checks")?.array ?? [] {
                    ran += 1
                    if let why = checkPath(check, path: path, fromMemory: false) {
                        failures.append("\(id) \((check.member("do") ?? .null).serialized()): \(why)")
                    }
                }
            }
        }
        print("Swift conformance level sequences: \(ran) checks run, 0 deferred, \(failures.count) failed")
        XCTAssertTrue(failures.isEmpty, "level sequences:\n" + failures.joined(separator: "\n"))
    }

    /// Applies a case's steps in order (spec 11.1): appends and updates, change files made with a key (`change`) and
    /// applied by the owner (`apply`), and the lock another writer holds (`hold`/`release`, the runner's own lock file
    /// standing in for a writer on another machine). Returns why a step went wrong, or nil.
    private func applySteps(_ steps: [JSONValue], write: JSONValue, path: String) throws -> String? {
        var changeFiles: [String: [UInt8]] = [:]
        let lockPath = path + ".lock"
        var held: String? // the text a hold wrote into the lock file; nil when no hold is in force
        for raw in steps {
            guard let (op, body) = stepOpAndBody(raw) else { continue }
            switch op {
            case "hold":
                let text = body.member("text")?.string ?? ""
                guard !FileManager.default.fileExists(atPath: lockPath) else { return "hold found a lock already there" }
                try Data(text.utf8).write(to: URL(fileURLWithPath: lockPath))
                held = text
            case "release":
                let now = try? Data(contentsOf: URL(fileURLWithPath: lockPath))
                guard now == Data((held ?? "").utf8) else { return "the lock file changed before release" }
                try? FileManager.default.removeItem(atPath: lockPath)
                held = nil
            case "change":
                // Made with a key, from the file as it is now, and kept until a later step applies it.
                let reader = try JazminReader(path: path, options: OpenOptions(key: body.member("key")?.string))
                defer { reader.close() }
                changeFiles[body.member("id")?.string ?? ""] = try reader.writeChanges(changeSet(body))
            case "apply":
                if let stopped = try applyChangeStep(body, write: write, path: path,
                                                     changeFiles: changeFiles, lockPath: lockPath, held: held) {
                    return stopped
                }
            default: // append or update
                let expect = body.member("expect")
                let before = expect != nil ? try? Data(contentsOf: URL(fileURLWithPath: path)) : nil
                do {
                    try applyStep(op: op, body: body, write: write, path: path)
                } catch let error as JazminError {
                    guard expect != nil else { throw error } // an unexpected refusal
                    // refused: another-writer passes on any error (decision 2); otherwise the kind must match.
                    if expect?.member("refused")?.string != "another-writer",
                       let want = expect?.member("error")?.string, kindName(error) != want {
                        return "\(op) refused with \(kindName(error)), expected \(want)"
                    }
                    if let kept = refusalKept(path: path, before: before, lockPath: lockPath, held: held) { return kept }
                    continue // refused as the case expects
                }
                if expect != nil { return "\(op) was not refused" }
            }
        }
        return nil
    }

    /// An `apply` step (spec 7.9): a dry run first (which must leave the file as it was), then the real apply, its
    /// result matched against the step's `expect`. A lock another writer holds refuses it (refused: another-writer).
    private func applyChangeStep(_ body: JSONValue, write: JSONValue, path: String,
                                 changeFiles: [String: [UInt8]], lockPath: String, held: String?) throws -> String? {
        let expect = body.member("expect")
        let refusedAnother = expect?.member("refused")?.string == "another-writer"
        guard let change = changeFiles[body.member("change")?.string ?? ""] else {
            return "no change file \(body.member("change")?.string ?? "?")"
        }
        let key = write.member("key")?.string
        var options = ApplyOptions()
        if case .bool(let overwrite)? = body.member("overwrite") { options.overwrite = overwrite }
        let before = try? Data(contentsOf: URL(fileURLWithPath: path))
        let done: AppliedChanges
        do {
            var dry = options
            dry.dryRun = true
            _ = try JazminWriter.applyChanges(path: path, change: change, key: key, options: dry)
            if (try? Data(contentsOf: URL(fileURLWithPath: path))) != before { return "a dry run changed the file" }
            done = try JazminWriter.applyChanges(path: path, change: change, key: key, options: options)
        } catch let error as JazminError {
            if (try? Data(contentsOf: URL(fileURLWithPath: path))) != before { return "a refused change changed the file" }
            if refusedAnother { return refusalKept(path: path, before: before, lockPath: lockPath, held: held) }
            if let want = expect?.member("error")?.string, kindName(error) == want { return nil }
            return "applying gave a \(kindName(error)) error, expected \(expect?.serialized() ?? "?")"
        }
        if refusedAnother { return "applying was not refused" }
        if expect?.member("error") != nil { return "applying was not refused, expected an error" }
        let got: [String: Int] = ["updated": done.updated, "added": done.added, "deleted": done.deleted,
                                  "conflicts": done.conflicts.count, "refused": done.refused.count]
        for name in ["updated", "added", "deleted", "conflicts", "refused"] {
            let want = Int(expect?.member(name)?.intValue ?? 0)
            if (got[name] ?? 0) != want { return "apply \(name) was \(got[name] ?? 0), expected \(want)" }
        }
        return nil
    }

    private func changeSet(_ source: JSONValue) -> ChangeSet {
        func rows(_ name: String) -> [[String: JazminValue]] {
            (source.member(name)?.array ?? []).map { row in
                var out: [String: JazminValue] = [:]
                if case .object(let pairs) = row { for (key, value) in pairs { out[key] = jazminValue(value) } }
                return out
            }
        }
        return ChangeSet(update: rows("update"), add: rows("add"), delete: rows("delete"))
    }

    private func stepOpAndBody(_ step: JSONValue) -> (op: String, body: JSONValue)? {
        if case .object(let pairs) = step, let first = pairs.first { return (first.0, first.1) }
        return nil
    }

    /// After a step the case says must be refused (spec 11, 11.2): the file is byte-identical to before, nothing of a
    /// writer's own is left beside it, and the lock is a held one kept untouched (its bytes) or, with no hold, absent.
    /// Returns why not, or nil when all is well.
    private func refusalKept(path: String, before: Data?, lockPath: String, held: String?) -> String? {
        if (try? Data(contentsOf: URL(fileURLWithPath: path))) != before { return "the file changed after a refused step" }
        let directory = (path as NSString).deletingLastPathComponent
        let name = (path as NSString).lastPathComponent
        if let entries = try? FileManager.default.contentsOfDirectory(atPath: directory) {
            for entry in entries where entry.hasPrefix(name) && entry != name && entry != name + ".lock" {
                return "a refused step left \(entry) beside the file"
            }
        }
        if let held {
            if (try? Data(contentsOf: URL(fileURLWithPath: lockPath))) != Data(held.utf8) {
                return "a refused step changed the lock file"
            }
        } else if FileManager.default.fileExists(atPath: lockPath) {
            return "a refused step left a lock file"
        }
        return nil
    }

    private func applyStep(op: String, body: JSONValue, write: JSONValue, path: String) throws {
        let columns = write.member("columns")?.array ?? []
        let inserts = body.member("insert")?.array ?? []
        let writer: JazminWriter
        let table: String?
        if op == "append" {
            writer = try JazminWriter.append(path: path, options: appendOptions(body, write: write))
            table = nil
        } else {
            writer = try JazminWriter.update(path: path, options: try updateOptions(body, write: write))
            table = "" // an update gives rows by the table's name; "" is the table with no name
        }
        do {
            try writer.rows(try encodeInsert(columns: columns, rows: inserts), table: table)
            for stored in body.member("addFiles")?.array ?? [] {
                try writer.file(fileSpec(stored), bytes: try storedBytes(stored.member("content") ?? .object([])))
            }
            try writer.finish()
        } catch {
            writer.close()
            throw error
        }
    }

    private func encodeInsert(columns: [JSONValue], rows: [JSONValue]) throws -> [UInt8] {
        let given = columns.filter { column in
            let name = column.member("name")?.string ?? ""
            return rows.contains { $0.member(name) != nil }
        }
        let used = given.isEmpty ? Array(columns.prefix(1)) : given
        let fields = used.map { arrowField($0) }
        let physicalRows = try rows.map { row in
            try used.map { column in
                try physical(row.member(column.member("name")?.string ?? "") ?? .null,
                             type: column.member("type")?.string ?? "string", column: column)
            }
        }
        return encodeArrow(fields: fields, rows: physicalRows)
    }

    private func appendOptions(_ body: JSONValue, write: JSONValue) -> AppendOptions {
        var options = AppendOptions()
        if let grants = body.member("grants")?.array { options.grants = grants.map { grant($0) } }
        options.removeFiles = (body.member("removeFiles")?.array)?.compactMap { $0.string }
        options.key = write.member("key")?.string
        options.password = write.member("password")?.string
        return options
    }

    private func updateOptions(_ body: JSONValue, write: JSONValue) throws -> UpdateOptions {
        var options = UpdateOptions()
        if let grants = body.member("grants")?.array { options.grants = grants.map { grant($0) } }
        options.revoke = (body.member("revoke")?.array)?.compactMap { $0.string }
        var change = TableChange()
        if let delete = body.member("delete") { change.delete = delete.serialized() }
        if case .object(let pairs)? = body.member("masks") {
            var masks: [String: Mask?] = [:]
            for (column, mask) in pairs {
                if mask.isNull {
                    masks.updateValue(nil, forKey: column) // null takes the mask away
                } else {
                    masks[column] = Mask(lock: mask.member("lock")?.string ?? "",
                                         show: mask.member("show").map { jazminValue($0) },
                                         rows: mask.member("rows").map { $0.serialized() })
                }
            }
            change.masks = masks
        }
        if change.delete != nil || change.masks != nil { options.tables = ["": change] }
        if let edit = body.member("edit") { options.package = .object(["edit": jazminValue(edit)]) }
        options.removeFiles = (body.member("removeFiles")?.array)?.compactMap { $0.string }
        options.locks = lockSpecs(body.member("locks"))
        options.key = write.member("key")?.string
        options.password = write.member("password")?.string
        return options
    }

    // MARK: - CSV vectors (spec 10.2): CSV text into a file, and files out as CSV

    func testCSVVectors() throws { try runCSVVectors() }

    private func runCSVVectors() throws {
        let vectors = try JSONValue.parse(readText(specRoot() + "/conformance/csv.json"))
        var failures: [String] = []
        let tempRoot = NSTemporaryDirectory() + "jazmin-swift-csv-" + UUID().uuidString
        try FileManager.default.createDirectory(atPath: tempRoot, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: tempRoot) }

        // Reading CSV text (and raw bytes) into a file.
        let reads = (vectors.member("reads")?.array ?? []) + (vectors.member("bytes")?.array ?? [])
        for (n, entry) in reads.enumerated() {
            let name = entry.member("name")?.string ?? "?"
            // A delimiter that is not one character is unrepresentable in the typed API (Character); the suite's own
            // "delimiter is one character" refusals are prevented at compile time here, so there is nothing to run.
            if let d = entry.member("delimiter")?.string, d.count != 1 { continue }
            let isError = entry.member("error") != nil
            for cut in Set([1 << 20, [1, 2, 3, 7][n % 4]]) {
                let path = tempRoot + "/read-\(n)-\(cut).jzm"
                let answer = csvReadAnswer(entry, path: path, cut: cut)
                let gotError = answer.member("error") != nil
                if isError {
                    if !gotError { failures.append("csv read '\(name)' (\(cut)B): expected a refusal, got \(answer.serialized())") }
                    if FileManager.default.fileExists(atPath: path) {
                        failures.append("csv read '\(name)': a file is left of text that was refused")
                    }
                } else if gotError {
                    failures.append("csv read '\(name)' (\(cut)B): \(answer.serialized())")
                } else {
                    let want = JSONValue.object([
                        ("columns", entry.member("columns") ?? .array([])),
                        ("rows", entry.member("rows") ?? .null),
                        ("written", entry.member("written") ?? .null),
                    ])
                    if !same(want, answer) {
                        failures.append("csv read '\(name)' (\(cut)B): got \(answer.serialized()), expected \(want.serialized())")
                    }
                }
            }
        }

        // Writing a file out as CSV.
        for entry in vectors.member("writes")?.array ?? [] {
            var options = CSVOptions()
            var representable = true
            if let d = entry.member("delimiter")?.string {
                if d.count == 1 { options.delimiter = Character(d) } else { representable = false }
            }
            if let nl = entry.member("newline")?.string {
                if let newline = CSVOptions.Newline(rawValue: nl) { options.newline = newline } else { representable = false }
            }
            if !representable { continue } // a bad delimiter/newline cannot be expressed through the typed API
            let fixture = specRoot() + "/fixtures/" + (entry.member("fixture")?.string ?? "")
            let table = entry.member("table")?.string
            let answer: JSONValue
            do {
                let reader = try JazminReader(path: fixture, options: OpenOptions(accessState: .none))
                defer { reader.close() }
                let stream = try reader.exportCSV(table: table, query: query(entry), options: options)
                defer { stream.close() }
                answer = .string(String(decoding: try stream.readAll(), as: UTF8.self))
            } catch let error as JazminError {
                answer = .object([("error", .string(kindName(error)))])
            }
            if entry.member("error") != nil {
                if answer.member("error") == nil {
                    failures.append("csv write \(entry.serialized()): expected a refusal, got CSV")
                }
            } else if answer.string != entry.member("csv")?.string {
                failures.append("csv write \(entry.member("fixture")?.string ?? "?"): CSV did not match")
            }
        }

        print("Swift CSV vectors: \(reads.count) reads, \(vectors.member("writes")?.array?.count ?? 0) writes, \(failures.count) failed")
        XCTAssertTrue(failures.isEmpty, "csv vectors:\n" + failures.joined(separator: "\n"))
    }

    /// Reads one CSV `reads`/`bytes` entry into a file (its columns given or inferred), feeding the bytes `cut` at a
    /// time, and gives `{columns, rows, written}` read back, or `{error}`.
    private func csvReadAnswer(_ entry: JSONValue, path: String, cut: Int) -> JSONValue {
        let data: [UInt8]
        if let hex = entry.member("hex")?.string {
            data = hexBytes(hex)
        } else {
            data = [UInt8]((entry.member("csv")?.string ?? "").utf8)
        }
        let delimiter: Character? = (entry.member("delimiter")?.string).flatMap { $0.count == 1 ? Character($0) : nil }
        do {
            let columns: [JazminColumn]
            if (entry.member("name")?.string ?? "").hasPrefix("columns given") {
                columns = (entry.member("columns")?.array ?? []).map {
                    JazminColumn(name: $0.member("name")?.string ?? "",
                                 type: JazminColumn.Kind(rawValue: $0.member("type")?.string ?? "string") ?? .string)
                }
            } else {
                var infer: Bool?
                if case .bool(let b)? = entry.member("inferTypes") { infer = b }
                columns = try Jazmin.csvColumns(data, delimiter: delimiter, inferTypes: infer)
            }
            let writer = try JazminWriter.create(path: path, options: CreateOptions(columns: columns))
            let written: [Written]
            do {
                var start = 0
                while start < data.count {
                    try writer.csv(Array(data[start..<min(start + cut, data.count)]), delimiter: delimiter, more: true)
                    start += cut
                }
                try writer.csv([], delimiter: delimiter, more: false) // end of input
                written = try writer.finish()
            } catch {
                writer.close() // give up the unfinished write; nothing is left at the path
                throw error
            }
            let reader = try JazminReader(path: path)
            defer { reader.close() }
            let exported = String(decoding: try reader.exportCSV().readAll(), as: UTF8.self)
            return .object([
                ("columns", try tableColumns(reader)),
                ("rows", .int(Int64(written.first?.rowCount ?? 0))),
                ("written", .string(exported)),
            ])
        } catch let error as JazminError {
            return .object([("error", .string(kindName(error)))])
        } catch {
            return .object([("error", .string("\(error)"))])
        }
    }

    private func tableColumns(_ reader: JazminReader) throws -> JSONValue {
        let file = try JSONValue.parse(reader.describe(.file))
        let columns = file.member("tables")?.array?.first?.member("columns")?.array ?? []
        return .array(columns.map { column in
            .object([
                ("name", column.member("name") ?? .null),
                ("type", column.member("type") ?? .null),
                ("nullable", column.member("nullable") ?? .null),
            ])
        })
    }

    /// A case's written file name (spec/conformance/README.md, "Writing"): its id with `/` turned to `--`.
    private func writtenName(_ id: String) -> String { id.replacingOccurrences(of: "/", with: "--") + ".jzm" }

    /// Where the write and sequences levels put the files they write. With `JAZMIN_WRITTEN` set — the cross-read CI
    /// job (ci.yml `core-writes`) — a persistent `<JAZMIN_WRITTEN>/swift` folder the JavaScript and .NET libraries
    /// then read; otherwise a temporary folder removed at the end (`persist` is false).
    private func writtenRoot(_ kind: String) -> (root: String, persist: Bool) {
        if let base = ProcessInfo.processInfo.environment["JAZMIN_WRITTEN"], !base.isEmpty {
            let root = base + "/swift"
            try? FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
            return (root, true)
        }
        let root = NSTemporaryDirectory() + "jazmin-swift-\(kind)-" + UUID().uuidString
        try? FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
        return (root, false)
    }

    private func hexBytes(_ hex: String) -> [UInt8] {
        var out: [UInt8] = []
        var index = hex.startIndex
        while index < hex.endIndex, let next = hex.index(index, offsetBy: 2, limitedBy: hex.endIndex) {
            if let byte = UInt8(hex[index..<next], radix: 16) { out.append(byte) }
            index = next
        }
        return out
    }

    // MARK: - Publisher signatures (spec 4.4)

    private func verifyPublisher(_ doIt: JSONValue, open: JSONValue, path: String) throws -> JSONValue {
        let secrets = try resolve(open)

        var optionPairs: [(String, JSONValue)] = []
        if let list = doIt.member("revocationList")?.string {
            optionPairs.append(("revocationList", .string(try specText(list))))
        }
        if let answer = doIt.member("statusAnswer") {
            let text = try specText(answer.member("file")?.string ?? "")
            optionPairs.append(("statusAnswer", .object([("answer", .string(text)), ("nonce", answer.member("nonce") ?? .null)])))
        }
        let optionsJSON = optionPairs.isEmpty ? nil : JSONValue.object(optionPairs).serialized()

        // The roots, concatenated into one blob with each length kept, in order.
        var blob: [UInt8] = []
        var lengths: [Int] = []
        for root in doIt.member("roots")?.array ?? [] {
            let bytes = try specBytes(root.string ?? "")
            blob.append(contentsOf: bytes)
            lengths.append(bytes.count)
        }

        let result = try callVerifyPublisher(
            path: path,
            key: secrets.member("key")?.string,
            password: secrets.member("password")?.string,
            optionsJSON: optionsJSON,
            blob: blob,
            lengths: lengths,
            arc: doIt.member("arc")?.string ?? "",
            at: isoToMillis(doIt.member("at")?.string ?? "")
        )
        return .object([("publisher", reshapePublisher(try JSONValue.parse(result)))])
    }

    // The result reshaped the way the suite writes it: the top-level fields and the publisher's own `who` fields in
    // one object, the cosigners each reduced to `who`, and a status answer to {status, from} or null. Absent fields
    // are null (the suite writes what is not there as null).
    private func reshapePublisher(_ r: JSONValue) -> JSONValue {
        func who(_ p: JSONValue) -> [(String, JSONValue)] {
            ["name", "organization", "registration", "country", "domain", "kind"].map { ($0, p.member($0) ?? .null) }
        }
        var pairs: [(String, JSONValue)] = []
        for field in ["status", "reason", "code", "documentKind", "credential", "signedAt", "timestamp", "facts", "checkedAt"] {
            pairs.append((field, r.member(field) ?? .null))
        }
        pairs.append(contentsOf: who(r.member("publisher") ?? .object([])))
        pairs.append(("cosigners", .array((r.member("cosigners")?.array ?? []).map { .object(who($0)) })))
        pairs.append(("factsNeedKey", r.member("factsNeedKey") ?? .null))
        if let stored = r.member("statusAnswer"), !stored.isNull {
            pairs.append(("statusAnswer", .object([("status", stored.member("status") ?? .null), ("from", stored.member("from") ?? .null)])))
        } else {
            pairs.append(("statusAnswer", .null))
        }
        return .object(pairs)
    }

    private func callVerifyPublisher(path: String, key: String?, password: String?, optionsJSON: String?,
                                     blob: [UInt8], lengths: [Int], arc: String, at: Int64) throws -> String {
        var outData: UnsafeMutablePointer<UInt8>?
        var outLen = 0
        var errorText: UnsafeMutablePointer<CChar>?
        let sizes = lengths.map { size_t($0) }
        let status = blob.withUnsafeBufferPointer { body in
            sizes.withUnsafeBufferPointer { sizesPtr in
                withOptionalCString(path) { p in withOptionalCString(key) { k in
                    withOptionalCString(password) { pw in withOptionalCString(optionsJSON) { o in
                        withOptionalCString(arc) { a in
                            jztest_verify_publisher(p, k, pw, o, body.baseAddress, sizesPtr.baseAddress,
                                                    size_t(lengths.count), a, at, &outData, &outLen, &errorText)
                        }
                    }}
                }}
            }
        }
        if status != 0 {
            let message = errorText.map { String(cString: $0) } ?? "failed"
            if let errorText { jztest_free(errorText) }
            throw JazminError(kind: .init(rawValue: status), message: message)
        }
        defer { if let outData { jztest_free(outData) } }
        guard let outData else { return "" }
        return String(decoding: UnsafeBufferPointer(start: outData, count: outLen), as: UTF8.self)
    }

    private func withOptionalCString<R>(_ value: String?, _ body: (UnsafePointer<CChar>?) -> R) -> R {
        if let value { return value.withCString { body($0) } }
        return body(nil)
    }

    private func specText(_ relative: String) throws -> String {
        try readText(specRoot() + "/" + relative).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func specBytes(_ relative: String) throws -> [UInt8] {
        [UInt8](try Data(contentsOf: URL(fileURLWithPath: specRoot() + "/" + relative)))
    }

    // MARK: - $ref resolution

    private func resolve(_ value: JSONValue) throws -> JSONValue {
        switch value {
        case .object(let pairs):
            if pairs.count == 1, pairs[0].0 == "$ref", case .string(let ref) = pairs[0].1 {
                let parts = ref.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false)
                var doc = try JSONValue.parse(readText(specRoot() + "/" + String(parts[0])))
                if parts.count > 1 {
                    for token in parts[1].split(separator: "/", omittingEmptySubsequences: true) {
                        let key = token.replacingOccurrences(of: "~1", with: "/").replacingOccurrences(of: "~0", with: "~")
                        if let i = Int(key), case .array(let items) = doc {
                            doc = items[i]
                        } else {
                            doc = doc.member(key) ?? .null
                        }
                    }
                }
                return doc
            }
            return .object(try pairs.map { ($0.0, try resolve($0.1)) })
        case .array(let items):
            return .array(try items.map { try resolve($0) })
        default:
            return value
        }
    }

    // MARK: - Error kinds

    private func kindName(_ error: JazminError) -> String {
        let names: [(JazminError.Kind, String)] = [
            (.format, "format"), (.key, "key"), (.unlockRequired, "unlock-required"),
            (.accessExpired, "access-expired"), (.fileLocked, "file-locked"), (.validation, "validation"),
            (.unsupported, "unsupported"), (.io, "io"), (.internal, "internal"), (.closed, "closed"),
        ]
        return names.first { $0.0 == error.kind }?.1 ?? "status \(error.kind.rawValue)"
    }

    // MARK: - Files

    private func specRoot() -> String {
        ProcessInfo.processInfo.environment["JAZMIN_SPEC"] ?? "../spec"
    }

    private func readText(_ path: String) throws -> String {
        try String(contentsOfFile: path, encoding: .utf8)
    }

    private func fixtureBytes(_ path: String) throws -> [UInt8] {
        [UInt8](try Data(contentsOf: URL(fileURLWithPath: path)))
    }
}

// MARK: - A JAZMIN column type

/// A column's JAZMIN type, as describe gives it: the type name and, for a list or an object, its parts.
final class JZColumn {
    let name: String
    let type: String
    let item: JZColumn?
    let fields: [JZColumn]?

    init(_ value: JSONValue) {
        name = value.member("name")?.string ?? ""
        type = value.member("type")?.string ?? "string"
        item = value.member("item").map { JZColumn($0) }
        fields = value.member("fields")?.array.map { $0.map { JZColumn($0) } }
    }
}

enum ConformanceError: Error, CustomStringConvertible {
    case unsupported(String)
    case decode(String)
    var description: String {
        switch self {
        case .unsupported(let op): return "unsupported op \(op)"
        case .decode(let why): return "decode: \(why)"
        }
    }
}

// MARK: - Times, without a locale or a time zone

/// A moment as the suite writes it: `YYYY-MM-DDTHH:MM:SS.mmmZ` (UTC, milliseconds). Computed from the epoch directly,
/// so it does not depend on Foundation's calendar or the machine's locale or time zone.
func momentText(_ ms: Int64) -> String {
    var days = Int(ms / 86_400_000)
    var rest = Int(ms % 86_400_000)
    if rest < 0 { rest += 86_400_000; days -= 1 }
    let millis = rest % 1000
    let secondOfDay = rest / 1000
    let (year, month, day) = civilFromDays(days)
    func pad(_ n: Int, _ width: Int) -> String {
        let s = String(n)
        return s.count >= width ? s : String(repeating: "0", count: width - s.count) + s
    }
    return "\(pad(year, 4))-\(pad(month, 2))-\(pad(day, 2))T"
        + "\(pad(secondOfDay / 3600, 2)):\(pad((secondOfDay % 3600) / 60, 2)):\(pad(secondOfDay % 60, 2))"
        + ".\(pad(millis, 3))Z"
}

/// Parses `YYYY-MM-DDTHH:MM:SS(.mmm)?Z` to milliseconds since 1970 (the inverse of `momentText`, for a case's `now`).
func isoToMillis(_ text: String) -> Int64 {
    let bytes = Array(text.utf8) // the format is ASCII; read fixed positions
    func number(_ from: Int, _ count: Int) -> Int {
        var v = 0
        for i in 0..<count where from + i < bytes.count { v = v * 10 + Int(bytes[from + i]) - 48 }
        return v
    }
    let year = number(0, 4), month = number(5, 2), day = number(8, 2)
    let hour = number(11, 2), minute = number(14, 2), second = number(17, 2)
    var millis = 0
    if bytes.count > 19, bytes[19] == 0x2E { millis = number(20, 3) }
    let days = daysFromCivil(year, month, day)
    return Int64(days) * 86_400_000 + Int64(hour * 3600 + minute * 60 + second) * 1000 + Int64(millis)
}

// Howard Hinnant's calendar algorithms: days since 1970-01-01 to and from a civil date.
private func civilFromDays(_ days: Int) -> (year: Int, month: Int, day: Int) {
    let z = days + 719468
    let era = (z >= 0 ? z : z - 146096) / 146097
    let doe = z - era * 146097
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365
    let y = yoe + era * 400
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100)
    let mp = (5 * doy + 2) / 153
    let day = doy - (153 * mp + 2) / 5 + 1
    let month = mp < 10 ? mp + 3 : mp - 9
    return (month <= 2 ? y + 1 : y, month, day)
}

private func daysFromCivil(_ year: Int, _ month: Int, _ day: Int) -> Int {
    let y = month <= 2 ? year - 1 : year
    let era = (y >= 0 ? y : y - 399) / 400
    let yoe = y - era * 400
    let doy = (153 * (month > 2 ? month - 3 : month + 9) + 2) / 5 + day - 1
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
    return era * 146097 + doe - 719468
}

// MARK: - Comparing an export shape's output

/// JSON with every whitespace outside a string removed, keeping the key order the exporter wrote (the form the suite
/// stores for a shape, README "The JSON of a shape").
func compactJSON(_ text: String) -> String {
    var out: [UInt8] = []
    let bytes = Array(text.utf8)
    var i = 0
    var inString = false
    while i < bytes.count {
        let c = bytes[i]
        if inString {
            out.append(c)
            if c == 0x5C, i + 1 < bytes.count { // a backslash escape: copy the next byte verbatim
                i += 1
                out.append(bytes[i])
            } else if c == 0x22 {
                inString = false
            }
        } else if c == 0x22 {
            inString = true
            out.append(c)
        } else if c != 0x20 && c != 0x09 && c != 0x0A && c != 0x0D {
            out.append(c)
        }
        i += 1
    }
    return String(decoding: out, as: UTF8.self)
}

private let xmlTokenRE = try! NSRegularExpression(pattern: #"<\?[^>]*\?>|<[^>"]*(?:"[^"]*"[^>"]*)*>|[^<]+"#)
private let xmlAttrRE = try! NSRegularExpression(pattern: #"[ \t\r\n]([^ \t\r\n=]+)[ \t\r\n]*=[ \t\r\n]*"([^"]*)""#)
private let xmlNameRE = try! NSRegularExpression(pattern: #"[^ \t\r\n]+"#)
private let xmlRefRE = try! NSRegularExpression(pattern: #"&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);"#)
private let xmlSpace = CharacterSet(charactersIn: " \t\r\n")

/// XML reduced to the one form the suite stores (README, "The XML of a shape"): no declaration, no whitespace-only
/// text, an empty element as a start tag and an end tag, each value as an XML reader gives it (references resolved,
/// line ends normalised) then escaped the one way. A pretty printer and a compact one then compare equal.
func comparableXML(_ xml: String) -> String {
    var out = ""
    let whole = xml as NSString
    for match in xmlTokenRE.matches(in: xml, range: NSRange(location: 0, length: whole.length)) {
        let token = whole.substring(with: match.range)
        if token.hasPrefix("<?") {
            continue
        } else if !token.hasPrefix("<") {
            if !token.trimmingCharacters(in: xmlSpace).isEmpty { out += xmlText(token, attribute: false) }
        } else if token.hasPrefix("</") {
            out += "</" + String(token.dropFirst(2).dropLast()).trimmingCharacters(in: xmlSpace) + ">"
        } else {
            let empty = token.hasSuffix("/>")
            let inner = String(token.dropFirst().dropLast(empty ? 2 : 1))
            let innerNS = inner as NSString
            let wholeInner = NSRange(location: 0, length: innerNS.length)
            let name = xmlNameRE.firstMatch(in: inner, range: wholeInner).map { innerNS.substring(with: $0.range) } ?? ""
            var attributes = ""
            for attr in xmlAttrRE.matches(in: inner, range: wholeInner) {
                let n = innerNS.substring(with: attr.range(at: 1))
                let v = innerNS.substring(with: attr.range(at: 2))
                attributes += " \(n)=\"\(xmlText(v, attribute: true))\""
            }
            out += "<\(name)\(attributes)>" + (empty ? "</\(name)>" : "")
        }
    }
    return out
}

/// A text or attribute value as an XML reader gives it as written, then escaped the one way.
private func xmlText(_ written: String, attribute: Bool) -> String {
    var part: String
    if attribute {
        part = xmlReplace(written, #"\r\n|[\t\r\n]"#, " ") // a tab or line end in an attribute value becomes a space
    } else {
        part = written.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
    }
    part = xmlDecodeRefs(part)
    return part
        .replacingOccurrences(of: "&", with: "&amp;")
        .replacingOccurrences(of: "<", with: "&lt;")
        .replacingOccurrences(of: ">", with: "&gt;")
        .replacingOccurrences(of: "\"", with: "&quot;")
}

private func xmlReplace(_ text: String, _ pattern: String, _ with: String) -> String {
    let regex = try! NSRegularExpression(pattern: pattern)
    let ns = text as NSString
    return regex.stringByReplacingMatches(in: text, range: NSRange(location: 0, length: ns.length), withTemplate: with)
}

private func xmlDecodeRefs(_ text: String) -> String {
    let ns = text as NSString
    let matches = xmlRefRE.matches(in: text, range: NSRange(location: 0, length: ns.length))
    if matches.isEmpty { return text }
    let named = ["amp": "&", "lt": "<", "gt": ">", "quot": "\"", "apos": "'"]
    var out = ""
    var last = 0
    for match in matches {
        out += ns.substring(with: NSRange(location: last, length: match.range.location - last))
        let entity = ns.substring(with: match.range(at: 1))
        if entity.first == "#" {
            let hex = entity.hasPrefix("#x")
            let digits = String(entity.dropFirst(hex ? 2 : 1))
            if let code = UInt32(digits, radix: hex ? 16 : 10), let scalar = Unicode.Scalar(code) {
                out += String(scalar)
            }
        } else {
            out += named[entity] ?? ""
        }
        last = match.range.location + match.range.length
    }
    out += ns.substring(with: NSRange(location: last, length: ns.length - last))
    return out
}
