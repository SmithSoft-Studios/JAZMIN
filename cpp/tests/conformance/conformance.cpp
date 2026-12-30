// Runs the JAZMIN conformance suite's reading levels through jazmin.hpp (the C++ header), the same cases the other
// libraries run (spec/conformance). It opens each fixture by its path and from its bytes in turn, does the case's one
// operation through the wrapper, and compares the result with what the case expects, in the suite's canonical "Values"
// form (spec/conformance/README.md). Modelled on rust/jazmin-c/tests/conformance.py.
//
// The rows of a query come back as an Arrow IPC stream, which this runner decodes with nanoarrow (a small, pinned,
// test-only dependency); the cases are parsed with nlohmann/json (test-only). Neither is needed by a user of jazmin.hpp.
//
// Usage: conformance <spec dir> [level ...]   (default levels: the reading levels this runner implements)

#include <jazmin.hpp>

#include <nanoarrow/nanoarrow.h>
#include <nanoarrow/nanoarrow_ipc.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <map>
#include <optional>
#include <stdexcept>
#include <string>
#include <vector>

namespace fs = std::filesystem;
using json = nlohmann::json;

namespace {

fs::path g_spec;

// A failure in the runner itself (bad Arrow, bad fixture) — distinct from a jazmin::error, which is an expected outcome.
struct runner_error : std::runtime_error {
    using std::runtime_error::runtime_error;
};

std::string read_text(const fs::path& path) {
    std::ifstream in(path, std::ios::binary);
    if (!in) {
        throw runner_error("cannot read " + path.string());
    }
    return std::string((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
}

std::vector<std::uint8_t> read_bytes(const fs::path& path) {
    std::string text = read_text(path);
    return std::vector<std::uint8_t>(text.begin(), text.end());
}

json read_json_file(const fs::path& path) { return json::parse(read_text(path)); }

// Replaces {"$ref": "<file>#<pointer>"} by the value it stands for (RFC 6901), everywhere in a value.
json resolve(const json& value) {
    if (value.is_object()) {
        if (value.size() == 1 && value.contains("$ref")) {
            const std::string ref = value["$ref"].get<std::string>();
            const auto hash = ref.find('#');
            const std::string file = ref.substr(0, hash);
            const std::string pointer = hash == std::string::npos ? "" : ref.substr(hash + 1);
            json found = read_json_file(g_spec / file);
            std::size_t start = 0;
            while (start < pointer.size()) {
                if (pointer[start] == '/') {
                    ++start;
                }
                std::size_t next = pointer.find('/', start);
                std::string token = pointer.substr(start, next == std::string::npos ? std::string::npos : next - start);
                std::string key;
                for (std::size_t i = 0; i < token.size(); ++i) {
                    if (token[i] == '~' && i + 1 < token.size()) {
                        key.push_back(token[i + 1] == '1' ? '/' : '~');
                        ++i;
                    } else {
                        key.push_back(token[i]);
                    }
                }
                if (found.is_array()) {
                    found = found.at(static_cast<std::size_t>(std::stoul(key)));
                } else {
                    found = found.at(key);
                }
                start = next == std::string::npos ? pointer.size() : next;
            }
            return found;
        }
        json out = json::object();
        for (auto it = value.begin(); it != value.end(); ++it) {
            out[it.key()] = resolve(it.value());
        }
        return out;
    }
    if (value.is_array()) {
        json out = json::array();
        for (const json& item : value) {
            out.push_back(resolve(item));
        }
        return out;
    }
    return value;
}

std::int64_t floordiv(std::int64_t a, std::int64_t b) {
    std::int64_t q = a / b;
    if ((a % b != 0) && ((a < 0) != (b < 0))) {
        --q;
    }
    return q;
}

// Milliseconds since 1970 as "YYYY-MM-DDTHH:mm:ss.sssZ" (spec 10.1), UTC.
std::string moment_text(std::int64_t ms) {
    std::int64_t days = floordiv(ms, 86400000);
    std::int64_t rem = ms - days * 86400000;
    int hh = static_cast<int>(rem / 3600000);
    int mm = static_cast<int>((rem / 60000) % 60);
    int ss = static_cast<int>((rem / 1000) % 60);
    int mmm = static_cast<int>(rem % 1000);
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    std::int64_t z = days + 719468;
    std::int64_t era = (z >= 0 ? z : z - 146096) / 146097;
    std::int64_t doe = z - era * 146097;
    std::int64_t yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    std::int64_t y = yoe + era * 400;
    std::int64_t doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    std::int64_t mp = (5 * doy + 2) / 153;
    std::int64_t d = doy - (153 * mp + 2) / 5 + 1;
    std::int64_t m = mp + (mp < 10 ? 3 : -9);
    y += (m <= 2);
    char buffer[96];  // generous: the year is an int64, so GCC cannot prove a 4-digit width
    std::snprintf(buffer, sizeof(buffer), "%04lld-%02lld-%02lldT%02d:%02d:%02d.%03dZ", static_cast<long long>(y),
                  static_cast<long long>(m), static_cast<long long>(d), hh, mm, ss, mmm);
    return std::string(buffer);
}

// Parses "YYYY-MM-DDTHH:MM:SS.sss" with a trailing Z or +HH:MM/-HH:MM to milliseconds since 1970.
std::int64_t parse_moment(const std::string& text) {
    int y = 0, mo = 0, d = 0, hh = 0, mm = 0, ss = 0, frac = 0;
    char dummy = 0;
    // The date and time; the fraction and zone are read from the rest.
    if (std::sscanf(text.c_str(), "%d-%d-%dT%d:%d:%d%c", &y, &mo, &d, &hh, &mm, &ss, &dummy) < 6) {
        throw runner_error("bad datetime " + text);
    }
    std::size_t dot = text.find('.');
    if (dot != std::string::npos) {
        std::string digits;
        for (std::size_t i = dot + 1; i < text.size() && std::isdigit(static_cast<unsigned char>(text[i])); ++i) {
            digits.push_back(text[i]);
        }
        digits.resize(3, '0');
        frac = std::stoi(digits);
    }
    int zone_minutes = 0;
    std::size_t zpos = text.find_first_of("Zz+", 10);
    // A '+' or '-' zone after the seconds (not the date's '-').
    std::size_t sign = text.find_first_of("+-", 19);
    if (sign != std::string::npos) {
        int zh = 0, zm = 0;
        if (std::sscanf(text.c_str() + sign + 1, "%d:%d", &zh, &zm) >= 1) {
            zone_minutes = (text[sign] == '-' ? -1 : 1) * (zh * 60 + zm);
        }
    }
    (void)zpos;
    // Days from civil (Howard Hinnant).
    std::int64_t yy = y - (mo <= 2);
    std::int64_t era = (yy >= 0 ? yy : yy - 399) / 400;
    std::int64_t yoe = yy - era * 400;
    std::int64_t doy = (153 * (mo + (mo > 2 ? -3 : 9)) + 2) / 5 + d - 1;
    std::int64_t doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    std::int64_t days = era * 146097 + doe - 719468;
    std::int64_t total_minutes = days * 24 * 60 + hh * 60 + mm - zone_minutes;
    return total_minutes * 60000 + ss * 1000 + frac;
}

std::string base64(const std::uint8_t* data, std::size_t len) {
    static const char* table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string out;
    out.reserve((len + 2) / 3 * 4);
    std::size_t i = 0;
    for (; i + 3 <= len; i += 3) {
        std::uint32_t n = (static_cast<std::uint32_t>(data[i]) << 16) | (static_cast<std::uint32_t>(data[i + 1]) << 8) |
                          data[i + 2];
        out.push_back(table[(n >> 18) & 63]);
        out.push_back(table[(n >> 12) & 63]);
        out.push_back(table[(n >> 6) & 63]);
        out.push_back(table[n & 63]);
    }
    if (len - i == 1) {
        std::uint32_t n = static_cast<std::uint32_t>(data[i]) << 16;
        out.push_back(table[(n >> 18) & 63]);
        out.push_back(table[(n >> 12) & 63]);
        out += "==";
    } else if (len - i == 2) {
        std::uint32_t n = (static_cast<std::uint32_t>(data[i]) << 16) | (static_cast<std::uint32_t>(data[i + 1]) << 8);
        out.push_back(table[(n >> 18) & 63]);
        out.push_back(table[(n >> 12) & 63]);
        out.push_back(table[(n >> 6) & 63]);
        out.push_back('=');
    }
    return out;
}

// One Arrow value as the suite writes it (README, "Values"). `column` is the JAZMIN column definition (its type, and
// for a list its "item", for an object its "fields").
json cell(const json& column, ArrowArrayView* view, std::int64_t row) {
    if (ArrowArrayViewIsNull(view, row)) {
        return nullptr;
    }
    const std::string type = column.at("type").get<std::string>();
    if (type == "datetime") {
        return moment_text(ArrowArrayViewGetIntUnsafe(view, row));
    }
    if (type == "list") {
        std::int64_t start = ArrowArrayViewListChildOffset(view, row);
        std::int64_t end = ArrowArrayViewListChildOffset(view, row + 1);
        json out = json::array();
        for (std::int64_t k = start; k < end; ++k) {
            out.push_back(cell(column.at("item"), view->children[0], k));
        }
        return out;
    }
    if (type == "object") {
        json out = json::object();
        const json& fields = column.at("fields");
        for (std::int64_t i = 0; i < static_cast<std::int64_t>(fields.size()); ++i) {
            out[fields[i].at("name").get<std::string>()] = cell(fields[i], view->children[i], row);
        }
        return out;
    }
    if (type == "json") {
        ArrowStringView s = ArrowArrayViewGetStringUnsafe(view, row);
        return json::parse(std::string(s.data, static_cast<std::size_t>(s.size_bytes)));
    }
    if (type == "int") {
        return std::to_string(ArrowArrayViewGetIntUnsafe(view, row));
    }
    if (type == "float") {
        double value = ArrowArrayViewGetDoubleUnsafe(view, row);
        if (std::isnan(value)) {
            return "NaN";
        }
        if (std::isinf(value)) {
            return value > 0 ? "Infinity" : "-Infinity";
        }
        return value;
    }
    if (type == "binary") {
        ArrowBufferView b = ArrowArrayViewGetBytesUnsafe(view, row);
        return base64(b.data.as_uint8, static_cast<std::size_t>(b.size_bytes));
    }
    if (type == "bool") {
        return ArrowArrayViewGetIntUnsafe(view, row) != 0;
    }
    // string, and a decimal, which is its text.
    ArrowStringView s = ArrowArrayViewGetStringUnsafe(view, row);
    return std::string(s.data, static_cast<std::size_t>(s.size_bytes));
}

// Decodes an Arrow IPC stream (the whole thing, in `bytes`) to rows as the suite writes them. `columns` maps a column
// name to its JAZMIN definition.
json decode_rows(const std::vector<std::uint8_t>& bytes, const std::map<std::string, json>& columns) {
    ArrowBuffer buffer;
    ArrowBufferInit(&buffer);
    if (ArrowBufferAppend(&buffer, bytes.data(), static_cast<std::int64_t>(bytes.size())) != NANOARROW_OK) {
        ArrowBufferReset(&buffer);
        throw runner_error("out of memory buffering the IPC stream");
    }
    ArrowIpcInputStream input;
    ArrowIpcInputStreamInitBuffer(&input, &buffer);  // takes ownership of buffer
    ArrowArrayStream stream;
    if (ArrowIpcArrayStreamReaderInit(&stream, &input, nullptr) != NANOARROW_OK) {
        throw runner_error("cannot start the IPC reader");
    }

    json rows = json::array();
    ArrowSchema schema{};
    ArrowError error{};
    ArrowArrayView view{};
    bool view_ready = false;
    try {
        if (stream.get_schema(&stream, &schema) != 0) {
            throw runner_error(std::string("IPC schema: ") + stream.get_last_error(&stream));
        }
        std::vector<std::string> names;
        for (std::int64_t c = 0; c < schema.n_children; ++c) {
            names.emplace_back(schema.children[c]->name != nullptr ? schema.children[c]->name : "");
        }
        if (ArrowArrayViewInitFromSchema(&view, &schema, &error) != NANOARROW_OK) {
            throw runner_error(std::string("array view: ") + error.message);
        }
        view_ready = true;
        for (;;) {
            ArrowArray array{};
            if (stream.get_next(&stream, &array) != 0) {
                throw runner_error(std::string("IPC next: ") + stream.get_last_error(&stream));
            }
            if (array.release == nullptr) {
                break;
            }
            if (ArrowArrayViewSetArray(&view, &array, &error) != NANOARROW_OK) {
                array.release(&array);
                throw runner_error(std::string("set array: ") + error.message);
            }
            for (std::int64_t r = 0; r < view.length; ++r) {
                json row = json::object();
                for (std::int64_t c = 0; c < static_cast<std::int64_t>(names.size()); ++c) {
                    auto it = columns.find(names[c]);
                    if (it == columns.end()) {
                        array.release(&array);
                        throw runner_error("stream has a column the table does not: " + names[c]);
                    }
                    row[names[c]] = cell(it->second, view.children[c], r);
                }
                rows.push_back(std::move(row));
            }
            array.release(&array);
        }
    } catch (...) {
        if (view_ready) {
            ArrowArrayViewReset(&view);
        }
        if (schema.release != nullptr) {
            schema.release(&schema);
        }
        if (stream.release != nullptr) {
            stream.release(&stream);
        }
        throw;
    }
    ArrowArrayViewReset(&view);
    if (schema.release != nullptr) {
        schema.release(&schema);
    }
    if (stream.release != nullptr) {
        stream.release(&stream);
    }
    return rows;
}

// The columns of an Arrow IPC stream as JAZMIN column definitions (name/type and, for nested columns, item/fields),
// which jazmin_arrow_columns reads from the stream's own schema. Used for a merged query, whose masked columns are
// not the table's. Called on the C interface directly: it interprets the stream, it is not the reading surface.
json arrow_columns_of(const std::vector<std::uint8_t>& bytes) {
    jazmin_buffer out{};
    jazmin_error* err = nullptr;
    jazmin_status status = jazmin_arrow_columns(bytes.data(), bytes.size(), &out, &err);
    if (status != JAZMIN_OK) {
        std::string message = err != nullptr ? jazmin_error_message(err) : "arrow_columns failed";
        jazmin_error_free(err);
        throw runner_error("arrow_columns: " + message);
    }
    json columns = json::parse(std::string(reinterpret_cast<const char*>(out.data), out.len));
    jazmin_buffer_free(&out);
    return columns;
}

// Opens a fixture through the wrapper, with the case's open options, by path or from its bytes.
jazmin::reader open_fixture(const fs::path& path, const json& open, bool from_memory, std::vector<std::uint8_t>& held) {
    jazmin::open_options options;
    options.no_access_state();  // the suite only reads
    if (open.contains("key")) {
        options.key(jazmin::secret(open.at("key").get<std::string>()));
    }
    if (open.contains("password")) {
        options.password(jazmin::secret(open.at("password").get<std::string>()));
    }
    if (open.contains("unlockToken")) {
        options.unlock_token(jazmin::secret(open.at("unlockToken").get<std::string>()));
    }
    if (open.contains("now")) {
        options.now(parse_moment(open.at("now").get<std::string>()));
    }
    if (from_memory) {
        held = read_bytes(path);
        return jazmin::open(held.data(), held.size(), options);
    }
    return jazmin::open(path.string(), options);
}

// A query built from a case's operation members.
jazmin::query query_of(const json& action, const std::optional<std::string>& table) {
    jazmin::query q;
    if (table) {
        q.table(*table);
    }
    if (action.contains("filter")) {
        q.filter(action.at("filter").dump());
    }
    if (action.contains("select")) {
        q.select(action.at("select").get<std::vector<std::string>>());
    }
    if (action.contains("offset")) {
        q.offset(action.at("offset").get<std::int64_t>());
    }
    if (action.contains("limit")) {
        q.limit(action.at("limit").get<std::int64_t>());
    }
    if (action.contains("reverse")) {
        q.reverse(action.at("reverse").get<bool>());
    }
    return q;
}

// The file's description and a chosen table, with the no-such-table error coming from the library (as in conformance.py
// Reader.table): a count is asked first so a bad table name is the library's validation error, not this runner's.
struct table_view {
    json file;
    json table;
};

table_view load_table(jazmin::reader& reader, const std::optional<std::string>& name) {
    jazmin::query probe;
    if (name) {
        probe.table(*name);
    }
    reader.count(probe);  // throws jazmin::validation_error for a table this key does not see
    json file = json::parse(reader.describe_json("file"));
    json chosen;
    if (!name) {
        chosen = file.at("tables").at(0);
    } else {
        for (const json& t : file.at("tables")) {
            if (t.at("name") == *name) {
                chosen = t;
                break;
            }
        }
    }
    return table_view{std::move(file), std::move(chosen)};
}

std::map<std::string, json> columns_by_name(const json& table) {
    std::map<std::string, json> out;
    for (const json& column : table.at("columns")) {
        out[column.at("name").get<std::string>()] = column;
    }
    return out;
}

// column_of in conformance.py: name, type, nullable, and item/fields for nested columns.
json column_of(const json& column) {
    json out = json::object();
    out["name"] = column.at("name");
    out["type"] = column.at("type");
    out["nullable"] = column.at("nullable");
    if (column.contains("item")) {
        out["item"] = column_of(column.at("item"));
    }
    if (column.contains("fields")) {
        json fields = json::array();
        for (const json& f : column.at("fields")) {
            fields.push_back(column_of(f));
        }
        out["fields"] = fields;
    }
    return out;
}

// The normalized describe result the suite compares (conformance.py describe()).
json describe_result(jazmin::reader& reader, const std::optional<std::string>& name) {
    table_view tv = load_table(reader, name);
    const json& file = tv.file;
    const json& table = tv.table;
    json tables = json::array();
    for (const json& t : file.at("tables")) {
        tables.push_back(t.at("name"));
    }
    json columns = json::array();
    for (const json& c : table.at("columns")) {
        columns.push_back(column_of(c));
    }
    std::vector<std::string> indexes;
    for (const json& index : table.at("indexes")) {
        indexes.push_back(index.at("column").get<std::string>() + ":" + index.at("kind").get<std::string>());
    }
    std::sort(indexes.begin(), indexes.end());
    std::vector<std::string> reader_features = file.at("readerFeatures").get<std::vector<std::string>>();
    std::vector<std::string> writer_features = file.at("writerFeatures").get<std::vector<std::string>>();
    std::sort(reader_features.begin(), reader_features.end());
    std::sort(writer_features.begin(), writer_features.end());

    json out = json::object();
    out["tables"] = tables;
    out["table"] = table.at("name");
    out["columns"] = columns;
    out["indexes"] = indexes;
    out["sortedBy"] = table.at("sortedBy");
    if (table.contains("sort") && !table.at("sort").empty()) {
        json sort = json::array();
        for (const json& k : table.at("sort")) {
            json entry = json::object();
            entry["column"] = k.at("column");
            entry["nocase"] = k.value("nocase", false);
            entry["natural"] = k.value("natural", false);
            sort.push_back(entry);
        }
        out["sort"] = sort;
    }
    out["rowCount"] = table.at("rowCount");
    out["metadata"] = file.at("metadata");
    out["readerFeatures"] = reader_features;
    out["writerFeatures"] = writer_features;
    out["encrypted"] = file.at("encrypted");
    if (file.contains("kdfIterations")) {
        out["kdfIterations"] = file.at("kdfIterations");
    }
    return out;
}

std::optional<std::string> table_name(const json& test_case) {
    if (test_case.contains("table") && !test_case.at("table").is_null()) {
        return test_case.at("table").get<std::string>();
    }
    return std::nullopt;
}

// Does the case's one operation and gives the result as the suite writes it.
json perform(const json& test_case, const fs::path& path, bool from_memory) {
    const json& action = test_case.at("do");
    const std::string op = action.at("op").get<std::string>();
    const std::optional<std::string> name = table_name(test_case);
    const json open = test_case.contains("open") ? resolve(test_case.at("open")) : json::object();

    std::vector<std::uint8_t> held;
    jazmin::reader reader = open_fixture(path, open, from_memory, held);
    if (open.contains("unlock")) {
        for (const json& u : open.at("unlock")) {
            jazmin::secret password = u.contains("password") ? jazmin::secret(u.at("password").get<std::string>())
                                                             : jazmin::secret();
            jazmin::secret token = u.contains("unlockToken")
                                       ? jazmin::secret(u.at("unlockToken").get<std::string>())
                                       : jazmin::secret();
            reader.unlock(u.at("lock").get<std::string>().c_str(), password, token);
        }
    }

    json result = json::object();
    if (op == "open") {
        return result;
    }
    if (op == "describe") {
        result["describe"] = describe_result(reader, name);
        return result;
    }
    if (op == "rows" || op == "find") {
        table_view tv = load_table(reader, name);
        std::map<std::string, json> columns = columns_by_name(tv.table);
        jazmin::stream rows = reader.query(query_of(action, name));
        result["rows"] = decode_rows(rows.read_all(), columns);
        return result;
    }
    if (op == "count") {
        jazmin::query q;
        if (name) {
            q.table(*name);
        }
        if (action.contains("filter")) {
            q.filter(action.at("filter").dump());
        }
        result["count"] = reader.count(q);
        return result;
    }
    if (op == "get") {
        table_view tv = load_table(reader, name);
        std::map<std::string, json> columns = columns_by_name(tv.table);
        jazmin::buffer row = reader.get_row(name ? name->c_str() : nullptr, action.at("row").get<std::uint64_t>());
        json decoded = decode_rows(row.bytes(), columns);
        result["row"] = decoded.at(0);
        return result;
    }
    if (op == "verify") {
        json verification = json::parse(reader.verify());
        result["verify"] = {{"checkedBy", verification.at("checkedBy")}};
        return result;
    }
    if (op == "locks" || op == "shapes" || op == "package") {
        result[op] = json::parse(reader.describe_json(op.c_str()));
        return result;
    }
    if (op == "masked") {
        table_view tv = load_table(reader, name);
        const std::string tname = tv.table.at("name").get<std::string>();
        json out = json::array();
        for (const json& m : json::parse(reader.describe_json("masked"))) {
            if (m.at("table") == tname) {
                json entry = json::object();
                for (auto it = m.begin(); it != m.end(); ++it) {
                    if (it.key() != "table") {
                        entry[it.key()] = it.value();
                    }
                }
                out.push_back(entry);
            }
        }
        result["masked"] = out;
        return result;
    }
    if (op == "access") {
        json info = json::parse(reader.describe_json("access"));
        if (info.is_null()) {
            result["access"] = nullptr;
            return result;
        }
        table_view tv = load_table(reader, name);
        const std::string tname = tv.table.at("name").get<std::string>();
        json of_table;
        for (const json& t : info.at("tables")) {
            if (t.at("table") == tname) {
                of_table = t;
                break;
            }
        }
        json merged = json::object();
        for (auto it = info.begin(); it != info.end(); ++it) {
            if (it.key() != "tables") {
                merged[it.key()] = it.value();
            }
        }
        for (auto it = of_table.begin(); it != of_table.end(); ++it) {
            if (it.key() != "table") {
                merged[it.key()] = it.value();
            }
        }
        if (merged.contains("visiblePartitions")) {
            auto parts = merged.at("visiblePartitions").get<std::vector<std::string>>();
            std::sort(parts.begin(), parts.end());
            merged["visiblePartitions"] = parts;
        }
        static const char* const order[] = {"isOwner",   "partitionBy",         "columnGroups",
                                            "visiblePartitions", "visibleColumnGroups", "keyId",
                                            "online",    "expires",             "edit",
                                            "editLost",  "grants",              "groupColumns"};
        json out = json::object();
        for (const char* key : order) {
            if (merged.contains(key)) {
                out[key] = merged.at(key);
            }
        }
        result["access"] = out;
        return result;
    }
    if (op == "merged") {
        load_table(reader, name);  // validates the table name through the library
        jazmin::query q = query_of(action, name);
        q.masked_as_one();
        if (action.contains("reveal")) {
            const json& rv = action.at("reveal");
            if (rv.is_boolean()) {
                q.reveal_all(rv.get<bool>());
            } else {
                q.reveal(rv.get<std::vector<std::string>>());
            }
        }
        std::vector<std::uint8_t> bytes = reader.query(q).read_all();
        json columns = arrow_columns_of(bytes);
        std::map<std::string, json> by_name;
        json out_columns = json::array();
        for (const json& c : columns) {
            by_name[c.at("name").get<std::string>()] = c;
            json entry = json::object();
            entry["name"] = c.at("name");
            entry["type"] = c.at("type");
            out_columns.push_back(entry);
        }
        json merged = json::object();
        merged["columns"] = out_columns;
        merged["rows"] = decode_rows(bytes, by_name);
        result["merged"] = merged;
        return result;
    }
    if (op == "read-all") {
        json file = json::parse(reader.describe_json("file"));
        for (const json& t : file.at("tables")) {
            std::optional<std::string> tn = t.at("name").get<std::string>();
            table_view tv = load_table(reader, tn);
            std::map<std::string, json> columns = columns_by_name(tv.table);
            jazmin::stream rows = reader.query(jazmin::query().table(*tn));
            (void)decode_rows(rows.read_all(), columns);
        }
        (void)reader.verify();
        return result;
    }
    throw runner_error("this runner does not implement op " + op);
}

// The kind string the suite uses for a jazmin::error.
std::string kind_of(const jazmin::error& e) {
    switch (e.code()) {
        case jazmin::kind::format: return "format";
        case jazmin::kind::key: return "key";
        case jazmin::kind::unlock_required: return "unlock-required";
        case jazmin::kind::access_expired: return "access-expired";
        case jazmin::kind::file_locked: return "file-locked";
        case jazmin::kind::validation: return "validation";
        case jazmin::kind::unsupported: return "unsupported";
        case jazmin::kind::io: return "io";
        case jazmin::kind::ok:
        case jazmin::kind::internal:
        default: return "internal";
    }
}

std::string shorten(const json& value) {
    std::string text = value.dump();
    return text.size() > 600 ? text.substr(0, 600) : text;
}

// Why a case fails for one file, or empty when it passes.
std::string failure(const json& test_case, const std::string& file, bool from_memory) {
    const json expected = resolve(test_case.at("expect"));
    const bool error_if_any = expected.contains("errorIfAny");
    std::string kind;
    if (expected.contains("error")) {
        kind = expected.at("error").get<std::string>();
    } else if (error_if_any) {
        kind = expected.at("errorIfAny").get<std::string>();
    }
    json actual;
    try {
        actual = perform(test_case, g_spec / "fixtures" / file, from_memory);
    } catch (const jazmin::error& e) {
        const std::string got = kind_of(e);
        if (got == kind) {
            return "";
        }
        return got + " error: " + e.what() + (kind.empty() ? "" : " (expected a " + kind + " error)");
    }
    if (error_if_any) {
        return "";
    }
    if (!kind.empty()) {
        return "expected a " + kind + " error, got " + shorten(actual);
    }
    if (expected.contains("describe")) {
        for (auto it = expected.at("describe").begin(); it != expected.at("describe").end(); ++it) {
            if (!actual.at("describe").contains(it.key()) || actual.at("describe").at(it.key()) != it.value()) {
                return "describe mismatch at " + it.key() + ": expected " + shorten(it.value()) + ", got " +
                       (actual.at("describe").contains(it.key()) ? shorten(actual.at("describe").at(it.key()))
                                                                 : std::string("(absent)"));
            }
        }
        return "";
    }
    return expected == actual ? "" : "expected " + shorten(expected) + ", got " + shorten(actual);
}

std::vector<fs::path> case_files(const std::string& level) {
    std::vector<fs::path> files;
    const fs::path dir = g_spec / "conformance" / "cases" / level;
    for (const fs::directory_entry& entry : fs::directory_iterator(dir)) {
        if (entry.path().extension() == ".json") {
            files.push_back(entry.path());
        }
    }
    std::sort(files.begin(), files.end());
    return files;
}

}  // namespace

int main(int argc, char** argv) {
    if (argc < 2) {
        std::fprintf(stderr, "usage: conformance <spec dir> [level ...]\n");
        return 2;
    }
    g_spec = fs::path(argv[1]);

    std::vector<std::string> levels;
    for (int i = 2; i < argc; ++i) {
        levels.emplace_back(argv[i]);
    }
    if (levels.empty()) {
        levels = {"plain", "query", "encrypted", "shared", "merged"};  // the levels this slice implements
    }

    int failures = 0;
    for (const std::string& level : levels) {
        int cases = 0;
        int wrong = 0;
        for (const fs::path& file : case_files(level)) {
            json group = read_json_file(file);
            for (const json& test_case : group.at("cases")) {
                ++cases;
                bool failed = false;
                const json& fixtures = test_case.at("files");
                for (std::size_t i = 0; i < fixtures.size(); ++i) {
                    const std::string fixture = fixtures[i].get<std::string>();
                    std::string why;
                    try {
                        why = failure(test_case, fixture, i % 2 == 1);
                    } catch (const std::exception& e) {
                        why = std::string("runner error: ") + e.what();
                    }
                    if (!why.empty()) {
                        std::fprintf(stderr, "%s [%s]: %s\n", test_case.at("id").get<std::string>().c_str(),
                                     fixture.c_str(), why.c_str());
                        failed = true;
                    }
                }
                if (failed) {
                    ++wrong;
                }
            }
        }
        std::fprintf(stdout, "level %s: %d of %d cases pass\n", level.c_str(), cases - wrong, cases);
        failures += wrong;
    }
    if (failures == 0) {
        std::fprintf(stdout, "CONFORMANCE OK\n");
        return 0;
    }
    std::fprintf(stderr, "CONFORMANCE FAILED (%d cases)\n", failures);
    return 1;
}
