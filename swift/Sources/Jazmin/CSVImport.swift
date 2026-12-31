import CJazmin
import Foundation

public extension Jazmin {
    /// Works out the columns of a CSV document (spec 10.2), to pass to ``JazminWriter/create(path:options:)`` before
    /// adding the rows with ``JazminWriter/csv(_:table:how:delimiter:more:)``. `delimiter` is one character (comma by
    /// default). With `inferTypes` the types are read from the values; otherwise every column is text.
    static func csvColumns(_ data: [UInt8], delimiter: Character? = nil, inferTypes: Bool? = nil) throws -> [JazminColumn] {
        var object: [String: Any] = [:]
        if let delimiter { object["delimiter"] = String(delimiter) }
        if let inferTypes { object["inferTypes"] = inferTypes }
        let optionsJSON = try optionsJSONText(object)
        var buffer = jazmin_buffer()
        var error: OpaquePointer?
        let status = try withCStrings([optionsJSON]) { c in
            data.withUnsafeBufferPointer { bytes in
                jazmin_csv_columns(bytes.baseAddress, bytes.count, nil, c[0], &buffer, &error)
            }
        }
        guard status == Int32(JAZMIN_OK) else { throw JazminError.take(status: status, error: error) }
        let json = takeBytes(&buffer)
        let array = ((try? JSONSerialization.jsonObject(with: Data(json))) as? [[String: Any]]) ?? []
        return array.compactMap { JazminColumn(json: $0) }
    }
}

public extension JazminColumn {
    /// Builds a column from the JSON the C interface produces (the inverse of the options JSON), e.g. a member of
    /// ``Jazmin/csvColumns(_:delimiter:inferTypes:)``.
    init?(json: [String: Any]) {
        guard let name = json["name"] as? String,
              let typeString = json["type"] as? String,
              let type = Kind(rawValue: typeString) else { return nil }
        var children: [JazminColumn] = []
        if type == .list, let item = json["item"] as? [String: Any], let column = JazminColumn(json: item) {
            children = [column]
        }
        if type == .object, let fields = json["fields"] as? [[String: Any]] {
            children = fields.compactMap { JazminColumn(json: $0) }
        }
        self.init(
            name: name,
            type: type,
            nullable: (json["nullable"] as? Bool) ?? true,
            description: json["description"] as? String,
            index: (json["index"] as? [String]) ?? [],
            children: children
        )
    }
}
