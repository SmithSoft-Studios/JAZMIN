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
#include <cstdlib>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <limits>
#include <map>
#include <optional>
#include <stdexcept>
#include <string>
#include <vector>

// jazmin_test_verify_publisher is the test-roots-only entry for `verify-publisher` (spec 4.4). It is deliberately not
// in the public header (it trusts caller-supplied roots), so the runner declares it; the conformance job builds the C
// library with --features test-roots. Signature from rust/jazmin-c/src/lib.rs.
extern "C" jazmin_status jazmin_test_verify_publisher(const char* path, const char* key, const char* password,
                                                      const char* options_json, const jazmin_buffer* roots,
                                                      std::size_t roots_len, const char* arc, std::int64_t at,
                                                      jazmin_buffer* out, jazmin_error** error);

namespace fs = std::filesystem;
// ordered_json preserves object key order, which a shape's definition needs: the order of a shape's members is the
// order of the exported elements. Equality is then order-sensitive, so objects are compared with same() below.
using json = nlohmann::ordered_json;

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

std::string sha256_hex(const std::uint8_t* data, std::size_t len) {
    static const std::uint32_t K[64] = {
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2};
    auto rotr = [](std::uint32_t x, int n) { return (x >> n) | (x << (32 - n)); };
    std::uint32_t h[8] = {0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                          0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};
    std::vector<std::uint8_t> msg(data, data + len);
    std::uint64_t bits = static_cast<std::uint64_t>(len) * 8;
    msg.push_back(0x80);
    while (msg.size() % 64 != 56) {
        msg.push_back(0);
    }
    for (int i = 7; i >= 0; --i) {
        msg.push_back(static_cast<std::uint8_t>(bits >> (i * 8)));
    }
    for (std::size_t off = 0; off < msg.size(); off += 64) {
        std::uint32_t w[64];
        for (int i = 0; i < 16; ++i) {
            w[i] = (static_cast<std::uint32_t>(msg[off + i * 4]) << 24) |
                   (static_cast<std::uint32_t>(msg[off + i * 4 + 1]) << 16) |
                   (static_cast<std::uint32_t>(msg[off + i * 4 + 2]) << 8) |
                   static_cast<std::uint32_t>(msg[off + i * 4 + 3]);
        }
        for (int i = 16; i < 64; ++i) {
            std::uint32_t s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >> 3);
            std::uint32_t s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16] + s0 + w[i - 7] + s1;
        }
        std::uint32_t a = h[0], b = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], hh = h[7];
        for (int i = 0; i < 64; ++i) {
            std::uint32_t S1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
            std::uint32_t ch = (e & f) ^ (~e & g);
            std::uint32_t t1 = hh + S1 + ch + K[i] + w[i];
            std::uint32_t S0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
            std::uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
            std::uint32_t t2 = S0 + maj;
            hh = g;
            g = f;
            f = e;
            e = d + t1;
            d = c;
            c = b;
            b = a;
            a = t1 + t2;
        }
        h[0] += a;
        h[1] += b;
        h[2] += c;
        h[3] += d;
        h[4] += e;
        h[5] += f;
        h[6] += g;
        h[7] += hh;
    }
    char hex[65];
    for (int i = 0; i < 8; ++i) {
        std::snprintf(hex + i * 8, 9, "%08x", static_cast<unsigned>(h[i]));
    }
    return std::string(hex, 64);
}

// Removes whitespace outside strings, the form a shape's JSON is compared in (conformance.py).
std::string strip_json_ws(const std::string& s) {
    std::string out;
    out.reserve(s.size());
    bool in_string = false;
    bool escaped = false;
    for (char c : s) {
        if (in_string) {
            out.push_back(c);
            if (escaped) {
                escaped = false;
            } else if (c == '\\') {
                escaped = true;
            } else if (c == '"') {
                in_string = false;
            }
        } else if (c == '"') {
            in_string = true;
            out.push_back(c);
        } else if (c != ' ' && c != '\t' && c != '\n' && c != '\r') {
            out.push_back(c);
        }
    }
    return out;
}

std::string utf8_of(long cp) {
    std::string out;
    if (cp < 0) {
        return out;
    }
    if (cp < 0x80) {
        out.push_back(static_cast<char>(cp));
    } else if (cp < 0x800) {
        out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
        out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else if (cp < 0x10000) {
        out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
        out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
        out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else {
        out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
        out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
        out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
        out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    }
    return out;
}

// The text an XML reader gives, re-escaped to the four named escapes (conformance.py comparable_xml encode()).
std::string xml_encode(const std::string& part, bool attribute) {
    std::string a;
    for (std::size_t i = 0; i < part.size(); ++i) {
        if (part[i] == '\r' && i + 1 < part.size() && part[i + 1] == '\n') {
            a.push_back(attribute ? ' ' : '\n');
            ++i;
        } else if (part[i] == '\r' || (attribute && (part[i] == '\t' || part[i] == '\n'))) {
            a.push_back(attribute ? ' ' : '\n');
        } else {
            a.push_back(part[i]);
        }
    }
    std::string b;
    for (std::size_t i = 0; i < a.size();) {
        if (a[i] == '&') {
            std::size_t semi = a.find(';', i + 1);
            if (semi != std::string::npos) {
                std::string ent = a.substr(i + 1, semi - i - 1);
                std::string rep;
                bool ok = true;
                if (ent == "amp") {
                    rep = "&";
                } else if (ent == "lt") {
                    rep = "<";
                } else if (ent == "gt") {
                    rep = ">";
                } else if (ent == "quot") {
                    rep = "\"";
                } else if (ent == "apos") {
                    rep = "'";
                } else if (!ent.empty() && ent[0] == '#') {
                    const bool hex = ent.size() > 1 && (ent[1] == 'x' || ent[1] == 'X');
                    const std::string digits = ent.substr(hex ? 2 : 1);
                    const bool valid = !digits.empty() &&
                                       digits.find_first_not_of(hex ? "0123456789abcdefABCDEF" : "0123456789") ==
                                           std::string::npos;
                    if (valid) {
                        rep = utf8_of(std::strtol(digits.c_str(), nullptr, hex ? 16 : 10));
                    } else {
                        ok = false;
                    }
                } else {
                    ok = false;
                }
                if (ok) {
                    b += rep;
                    i = semi + 1;
                    continue;
                }
            }
            b.push_back('&');
            ++i;
        } else {
            b.push_back(a[i]);
            ++i;
        }
    }
    std::string out;
    for (char c : b) {
        if (c == '&') {
            out += "&amp;";
        } else if (c == '<') {
            out += "&lt;";
        } else if (c == '>') {
            out += "&gt;";
        } else if (c == '"') {
            out += "&quot;";
        } else {
            out.push_back(c);
        }
    }
    return out;
}

bool only_ws(const std::string& s) {
    return s.find_first_not_of(" \t\r\n") == std::string::npos;
}

std::string trim_ws(const std::string& s) {
    std::size_t a = s.find_first_not_of(" \t\r\n");
    if (a == std::string::npos) {
        return "";
    }
    std::size_t b = s.find_last_not_of(" \t\r\n");
    return s.substr(a, b - a + 1);
}

// XML in the form cases compare (README, "The XML of a shape"): no declaration, no whitespace between elements, an
// empty element as a start tag and an end tag, and no character reference but the four escapes. conformance.py.
std::string comparable_xml(const std::string& xml) {
    std::string out;
    std::size_t i = 0;
    const std::size_t n = xml.size();
    while (i < n) {
        if (xml[i] == '<') {
            std::size_t j = i + 1;
            bool in_quote = false;
            while (j < n) {
                if (xml[j] == '"') {
                    in_quote = !in_quote;
                } else if (xml[j] == '>' && !in_quote) {
                    break;
                }
                ++j;
            }
            std::string token = xml.substr(i, j - i + 1);  // includes '>'
            i = j + 1;
            if (token.size() >= 2 && token[1] == '?') {
                continue;  // a processing instruction
            }
            if (token.size() >= 2 && token[1] == '/') {
                out += "</" + trim_ws(token.substr(2, token.size() - 3)) + ">";
                continue;
            }
            const bool empty = token.size() >= 3 && token[token.size() - 2] == '/';
            std::string inner = token.substr(1, token.size() - (empty ? 3 : 2));
            std::size_t name_end = inner.find_first_of(" \t\r\n");
            std::string name = inner.substr(0, name_end);
            std::string attributes;
            std::size_t p = name_end == std::string::npos ? inner.size() : name_end;
            while (p < inner.size()) {
                while (p < inner.size() && (inner[p] == ' ' || inner[p] == '\t' || inner[p] == '\r' || inner[p] == '\n')) {
                    ++p;
                }
                if (p >= inner.size()) {
                    break;
                }
                std::size_t aname_start = p;
                while (p < inner.size() && inner[p] != '=' && inner[p] != ' ' && inner[p] != '\t' && inner[p] != '\r' &&
                       inner[p] != '\n') {
                    ++p;
                }
                std::string aname = inner.substr(aname_start, p - aname_start);
                while (p < inner.size() && (inner[p] == ' ' || inner[p] == '\t' || inner[p] == '\r' || inner[p] == '\n')) {
                    ++p;
                }
                if (p >= inner.size() || inner[p] != '=') {
                    break;
                }
                ++p;  // '='
                while (p < inner.size() && (inner[p] == ' ' || inner[p] == '\t' || inner[p] == '\r' || inner[p] == '\n')) {
                    ++p;
                }
                if (p >= inner.size() || inner[p] != '"') {
                    break;
                }
                ++p;  // opening quote
                std::size_t aval_start = p;
                while (p < inner.size() && inner[p] != '"') {
                    ++p;
                }
                std::string aval = inner.substr(aval_start, p - aval_start);
                if (p < inner.size()) {
                    ++p;  // closing quote
                }
                attributes += " " + aname + "=\"" + xml_encode(aval, true) + "\"";
            }
            out += "<" + name + attributes + ">";
            if (empty) {
                out += "</" + name + ">";
            }
        } else {
            std::size_t j = i;
            while (j < n && xml[j] != '<') {
                ++j;
            }
            std::string text = xml.substr(i, j - i);
            i = j;
            if (!only_ws(text)) {
                out += xml_encode(text, false);
            }
        }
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
    if (open.contains("asOf")) {  // open the file as of an earlier version (spec 11.3)
        options.as_of(open.at("asOf").get<std::uint64_t>());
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

#if !defined(JAZMIN_NO_EXCEPTIONS)
// Throws the jazmin exception a non-OK C status stands for (verify-publisher is called on the C interface directly).
[[noreturn]] void throw_status(jazmin_status status, const std::string& message) {
    switch (status) {
        case JAZMIN_FORMAT: throw jazmin::format_error(message);
        case JAZMIN_KEY: throw jazmin::key_error(message);
        case JAZMIN_UNLOCK_REQUIRED: throw jazmin::unlock_required_error(message);
        case JAZMIN_ACCESS_EXPIRED: throw jazmin::access_expired_error(message);
        case JAZMIN_FILE_LOCKED: throw jazmin::file_locked_error(message);
        case JAZMIN_VALIDATION: throw jazmin::validation_error(message);
        case JAZMIN_UNSUPPORTED: throw jazmin::unsupported_error(message);
        case JAZMIN_IO: throw jazmin::io_error(message);
        default: throw runner_error("verify-publisher: " + message);
    }
}
#endif

// The identity fields of a publisher or cosigner, with absent ones written as null (the suite writes what is not there).
json who(const json& p) {
    json out = json::object();
    for (const char* key : {"name", "organization", "registration", "country", "domain", "kind"}) {
        out[key] = p.contains(key) ? p.at(key) : json(nullptr);
    }
    return out;
}

// `verify-publisher` (README, "Publisher signatures"), trusting the roots the case names. Called on the C interface
// directly (test-roots): it is not part of the reading surface the binding wraps.
json verify_publisher(const json& test_case, const fs::path& path) {
    const json& action = test_case.at("do");
    const json open = test_case.contains("open") ? resolve(test_case.at("open")) : json::object();

    json options = json::object();
    if (action.contains("revocationList")) {
        options["revocationList"] = trim_ws(read_text(g_spec / action.at("revocationList").get<std::string>()));
    }
    if (action.contains("statusAnswer")) {
        const json& sa = action.at("statusAnswer");
        json answer = json::object();
        answer["answer"] = trim_ws(read_text(g_spec / sa.at("file").get<std::string>()));
        answer["nonce"] = sa.at("nonce");
        options["statusAnswer"] = answer;
    }

    std::vector<std::vector<std::uint8_t>> held;
    for (const json& root : action.at("roots")) {
        held.push_back(read_bytes(g_spec / root.get<std::string>()));
    }
    std::vector<jazmin_buffer> roots(held.size());
    for (std::size_t i = 0; i < held.size(); ++i) {
        roots[i].data = held[i].data();
        roots[i].len = held[i].size();
        roots[i].owner = nullptr;
    }

    const std::string key = open.contains("key") ? open.at("key").get<std::string>() : std::string();
    const std::string password = open.contains("password") ? open.at("password").get<std::string>() : std::string();
    const std::string options_json = options.empty() ? std::string() : options.dump();
    const std::string arc = action.at("arc").get<std::string>();
    const std::int64_t at = parse_moment(action.at("at").get<std::string>());
    const std::string path_str = path.string();

    jazmin_buffer out{};
    jazmin_error* err = nullptr;
    jazmin_status status = jazmin_test_verify_publisher(
        path_str.c_str(), open.contains("key") ? key.c_str() : nullptr,
        open.contains("password") ? password.c_str() : nullptr, options_json.empty() ? nullptr : options_json.c_str(),
        roots.empty() ? nullptr : roots.data(), roots.size(), arc.c_str(), at, &out, &err);
    if (status != JAZMIN_OK) {
        std::string message = err != nullptr ? jazmin_error_message(err) : "failed";
        jazmin_error_free(err);
        throw_status(status, message);
    }
    json r = json::parse(std::string(reinterpret_cast<const char*>(out.data), out.len));
    jazmin_buffer_free(&out);

    json publisher = json::object();
    for (const char* key_name : {"status", "reason", "code", "documentKind", "credential", "signedAt", "timestamp",
                                 "facts", "checkedAt"}) {
        publisher[key_name] = r.contains(key_name) ? r.at(key_name) : json(nullptr);
    }
    json pub_who = who(r.contains("publisher") ? r.at("publisher") : json::object());
    for (auto it = pub_who.begin(); it != pub_who.end(); ++it) {
        publisher[it.key()] = it.value();
    }
    json cosigners = json::array();
    for (const json& c : r.at("cosigners")) {
        cosigners.push_back(who(c));
    }
    publisher["cosigners"] = cosigners;
    publisher["factsNeedKey"] = r.at("factsNeedKey");
    if (r.contains("statusAnswer") && !r.at("statusAnswer").is_null()) {
        const json& stored = r.at("statusAnswer");
        json sa = json::object();
        sa["status"] = stored.at("status");
        sa["from"] = stored.contains("from") ? stored.at("from") : json(nullptr);
        publisher["statusAnswer"] = sa;
    } else {
        publisher["statusAnswer"] = nullptr;
    }

    json result = json::object();
    result["publisher"] = publisher;
    return result;
}

// Does the case's one operation and gives the result as the suite writes it.
json perform(const json& test_case, const fs::path& path, bool from_memory) {
    const json& action = test_case.at("do");
    const std::string op = action.at("op").get<std::string>();
    if (op == "verify-publisher") {
        return verify_publisher(test_case, path);  // opens no reader; uses the path either way
    }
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
    if (op == "send") {
        // A change file made with this key (spec 7.9): {} when the key may send these changes, else the refusal.
        json asked = json::object();
        for (const char* member : {"update", "add", "delete"}) {
            if (action.contains(member)) {
                asked[member] = action.at(member);
            }
        }
        reader.write_changes(asked.dump().c_str(), nullptr, nullptr);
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
    if (op == "versions") {
        // The versions a file holds (spec 11.3), newest first. writtenAt is left out: it differs per fixture and is a
        // number in JavaScript but a string here, so the cases compare only version, note and rows.
        json versions = json::array();
        for (const json& v : json::parse(reader.versions_json())) {
            versions.push_back({{"version", v.at("version")}, {"note", v.at("note")}, {"rows", v.at("rows")}});
        }
        result["versions"] = versions;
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
    if (op == "files") {
        json out = json::array();
        for (const json& f : json::parse(reader.describe_json("files"))) {
            json entry = json::object();
            for (const char* key : {"path", "type", "size", "sha256", "lock"}) {
                if (f.contains(key)) {
                    entry[key] = f.at(key);
                }
            }
            out.push_back(entry);
        }
        result["files"] = out;
        return result;
    }
    if (op == "actions") {
        for (const json& f : json::parse(reader.describe_json("files"))) {
            if (f.at("path") == action.at("path")) {
                result["actions"] = f.at("actions");
                return result;
            }
        }
        throw jazmin::validation_error("no such file");  // a path not in the list is the caller's mistake
    }
    if (op == "read-file") {
        jazmin::buffer data = reader.read_file(action.at("path").get<std::string>().c_str());
        json f = json::object();
        f["size"] = data.size();
        f["sha256"] = sha256_hex(data.data(), data.size());
        result["file"] = f;
        return result;
    }
    if (op == "read-file-range") {
        const std::uint64_t start = action.contains("start") ? action.at("start").get<std::uint64_t>() : 0;
        const std::uint64_t end = action.contains("end") && !action.at("end").is_null()
                                      ? action.at("end").get<std::uint64_t>()
                                      : UINT64_MAX;
        jazmin::buffer data = reader.read_file(action.at("path").get<std::string>().c_str(), start, end);
        result["bytes"] = base64(data.data(), data.size());
        return result;
    }
    if (op == "shape") {
        const bool xml = action.contains("format") && action.at("format") == "xml";
        jazmin::export_options opts;
        if (action.contains("filter")) {
            opts.filter(action.at("filter").dump());
        }
        if (action.contains("format")) {
            opts.as_xml(xml);
        }
        if (action.contains("root")) {
            opts.root(action.at("root").get<std::string>());
        }
        if (action.contains("pretty") && !xml) {
            opts.pretty(action.at("pretty").get<bool>());
        }
        const json& shape = action.at("shape");
        const char* table_arg = shape.is_string() ? nullptr : (name ? name->c_str() : nullptr);
        std::string exported = reader.export_shape(table_arg, shape.dump(), opts);
        if (xml) {
            result["xml"] = comparable_xml(exported);
        } else {
            result["json"] = strip_json_ws(exported);
        }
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

// Whether two values are the same as the suite compares them (conformance.py same): objects by name (order ignored),
// arrays in order, numbers by value, and never a bool for a number or null for anything else.
bool same(const json& expected, const json& actual) {
    if (expected.is_boolean() || actual.is_boolean() || expected.is_null() || actual.is_null()) {
        return expected == actual;
    }
    if (expected.is_object()) {
        if (!actual.is_object() || expected.size() != actual.size()) {
            return false;
        }
        for (auto it = expected.begin(); it != expected.end(); ++it) {
            if (!actual.contains(it.key()) || !same(it.value(), actual.at(it.key()))) {
                return false;
            }
        }
        return true;
    }
    if (expected.is_array()) {
        if (!actual.is_array() || expected.size() != actual.size()) {
            return false;
        }
        for (std::size_t i = 0; i < expected.size(); ++i) {
            if (!same(expected[i], actual[i])) {
                return false;
            }
        }
        return true;
    }
    if (expected.is_number()) {
        return actual.is_number() && expected == actual;
    }
    return expected.is_string() && actual.is_string() && expected == actual;
}

// Why a case fails for one file, or empty when it passes.
std::string failure(const json& test_case, const fs::path& path, bool from_memory) {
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
        actual = perform(test_case, path, from_memory);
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
            if (!actual.at("describe").contains(it.key()) || !same(it.value(), actual.at("describe").at(it.key()))) {
                return "describe mismatch at " + it.key() + ": expected " + shorten(it.value()) + ", got " +
                       (actual.at("describe").contains(it.key()) ? shorten(actual.at("describe").at(it.key()))
                                                                 : std::string("(absent)"));
            }
        }
        return "";
    }
    return same(expected, actual) ? "" : "expected " + shorten(expected) + ", got " + shorten(actual);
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

// =============================== Writing (the write and sequences levels) ===============================
//
// The runner writes a case's rows through jazmin.hpp's writer as an Arrow IPC stream, which it builds here with
// nanoarrow — the encoding side of the decoder the reading levels use. It mirrors rust/jazmin-c/tests/conformance.py:
// arrow_type / arrow_value / arrow_stream (the value forms are the suite's "Values", spec/conformance/README.md).

void na_ok(int code, const char* what) {
    if (code != NANOARROW_OK) {
        throw runner_error(std::string("nanoarrow: ") + what + " failed (" + std::to_string(code) + ")");
    }
}
void na_ok(int code, ArrowError* error, const char* what) {
    if (code != NANOARROW_OK) {
        throw runner_error(std::string("nanoarrow: ") + what + ": " + error->message);
    }
}

std::vector<std::uint8_t> base64_decode(const std::string& text) {
    auto sextet = [](char c) -> int {
        if (c >= 'A' && c <= 'Z') return c - 'A';
        if (c >= 'a' && c <= 'z') return c - 'a' + 26;
        if (c >= '0' && c <= '9') return c - '0' + 52;
        if (c == '+') return 62;
        if (c == '/') return 63;
        return -1;
    };
    std::vector<std::uint8_t> out;
    unsigned buffer = 0;  // only the pending low bits are kept, so it never overflows
    int bits = 0;
    for (char c : text) {
        if (c == '=') {
            break;
        }
        const int value = sextet(c);
        if (value < 0) {
            continue;  // skip whitespace and the like
        }
        buffer = (buffer << 6) | static_cast<unsigned>(value);
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            out.push_back(static_cast<std::uint8_t>((buffer >> bits) & 0xFF));
            buffer &= (1u << bits) - 1;
        }
    }
    return out;
}

// A stored file's bytes (spec 6.8): its text as UTF-8, its base64, or a unit repeated to a size.
std::vector<std::uint8_t> stored_bytes(const json& content) {
    if (content.contains("text")) {
        const std::string text = content.at("text").get<std::string>();
        return std::vector<std::uint8_t>(text.begin(), text.end());
    }
    if (content.contains("base64")) {
        return base64_decode(content.at("base64").get<std::string>());
    }
    const std::vector<std::uint8_t> unit = base64_decode(content.at("repeat").get<std::string>());
    const std::size_t size = content.at("size").get<std::size_t>();
    std::vector<std::uint8_t> out(size);
    for (std::size_t i = 0; i < size && !unit.empty(); ++i) {
        out[i] = unit[i % unit.size()];
    }
    return out;
}

std::int64_t to_int(const json& value) {
    return value.is_string() ? std::stoll(value.get<std::string>()) : value.get<std::int64_t>();
}
double to_float(const json& value) {
    if (value.is_string()) {
        const std::string s = value.get<std::string>();
        if (s == "Infinity") return std::numeric_limits<double>::infinity();
        if (s == "-Infinity") return -std::numeric_limits<double>::infinity();
        if (s == "NaN") return std::numeric_limits<double>::quiet_NaN();
        return std::stod(s);
    }
    return value.get<double>();
}

// The nanoarrow type of a column (plain types an Arrow library makes; a decimal as text and a json value as JSON text).
void build_schema(ArrowSchema* schema, const json& column) {
    // Each node is initialized with ArrowSchemaInitFromType, as nanoarrow's own writer tests build a schema: a child
    // allocated by ArrowSchemaAllocateChildren is re-initialized here before its type is set.
    const std::string type = column.at("type").get<std::string>();
    if (type == "list") {
        na_ok(ArrowSchemaInitFromType(schema, NANOARROW_TYPE_LIST), "init list");  // allocates the one child
        build_schema(schema->children[0], column.at("item"));
        na_ok(ArrowSchemaSetName(schema->children[0], "item"), "name list item");
    } else if (type == "object") {
        const json& fields = column.at("fields");
        na_ok(ArrowSchemaInitFromType(schema, NANOARROW_TYPE_STRUCT), "init struct");
        na_ok(ArrowSchemaAllocateChildren(schema, static_cast<std::int64_t>(fields.size())), "allocate fields");
        for (std::size_t i = 0; i < fields.size(); ++i) {
            build_schema(schema->children[i], fields[i]);
            na_ok(ArrowSchemaSetName(schema->children[i], fields[i].at("name").get<std::string>().c_str()),
                  "name field");
        }
    } else if (type == "datetime") {
        ArrowSchemaInit(schema);
        na_ok(ArrowSchemaSetTypeDateTime(schema, NANOARROW_TYPE_TIMESTAMP, NANOARROW_TIME_UNIT_MILLI, "UTC"),
              "set timestamp");
    } else {
        ArrowType t = NANOARROW_TYPE_STRING;  // string, and a decimal or json value as text
        if (type == "bool") {
            t = NANOARROW_TYPE_BOOL;
        } else if (type == "int") {
            t = NANOARROW_TYPE_INT64;
        } else if (type == "float") {
            t = NANOARROW_TYPE_DOUBLE;
        } else if (type == "binary") {
            t = NANOARROW_TYPE_BINARY;
        }
        na_ok(ArrowSchemaInitFromType(schema, t), "init scalar");
    }
}

// Appends one value (the suite's "Values" form) to the array built for a column, recursing for lists and objects.
void append_value(ArrowArray* array, const json& column, const json& value) {
    if (value.is_null()) {
        na_ok(ArrowArrayAppendNull(array, 1), "append null");
        return;
    }
    const std::string type = column.at("type").get<std::string>();
    if (type == "int") {
        na_ok(ArrowArrayAppendInt(array, to_int(value)), "append int");
    } else if (type == "bool") {
        na_ok(ArrowArrayAppendInt(array, value.get<bool>() ? 1 : 0), "append bool");
    } else if (type == "float") {
        na_ok(ArrowArrayAppendDouble(array, to_float(value)), "append float");
    } else if (type == "datetime") {
        na_ok(ArrowArrayAppendInt(array, parse_moment(value.get<std::string>())), "append datetime");
    } else if (type == "binary") {
        const std::vector<std::uint8_t> bytes = base64_decode(value.get<std::string>());
        ArrowBufferView view;
        view.data.as_uint8 = bytes.data();
        view.size_bytes = static_cast<std::int64_t>(bytes.size());
        na_ok(ArrowArrayAppendBytes(array, view), "append binary");
    } else if (type == "list") {
        const json& item = column.at("item");
        for (const json& element : value) {
            append_value(array->children[0], item, element);
        }
        na_ok(ArrowArrayFinishElement(array), "finish list");
    } else if (type == "object") {
        const json& fields = column.at("fields");
        for (std::size_t i = 0; i < fields.size(); ++i) {
            const std::string name = fields[i].at("name").get<std::string>();
            append_value(array->children[i], fields[i], value.contains(name) ? value.at(name) : json(nullptr));
        }
        na_ok(ArrowArrayFinishElement(array), "finish object");
    } else {
        const std::string text = type == "json" ? value.dump() : value.get<std::string>();
        ArrowStringView view;
        view.data = text.data();
        view.size_bytes = static_cast<std::int64_t>(text.size());
        na_ok(ArrowArrayAppendString(array, view), "append string");
    }
}

// The rows of a table as a whole Arrow IPC stream, with only the columns that some row gives (as arrow_stream does).
std::vector<std::uint8_t> arrow_stream(const json& all_columns, const json& rows) {
    std::vector<json> columns;
    for (const json& column : all_columns) {
        const std::string name = column.at("name").get<std::string>();
        bool used = false;
        for (const json& row : rows) {
            if (row.contains(name)) {
                used = true;
                break;
            }
        }
        if (used) {
            columns.push_back(column);
        }
    }
    if (columns.empty() && !all_columns.empty()) {
        columns.push_back(all_columns[0]);
    }

    ArrowSchema schema;
    na_ok(ArrowSchemaInitFromType(&schema, NANOARROW_TYPE_STRUCT), "init row schema");
    na_ok(ArrowSchemaAllocateChildren(&schema, static_cast<std::int64_t>(columns.size())), "allocate columns");
    for (std::size_t i = 0; i < columns.size(); ++i) {
        build_schema(schema.children[i], columns[i]);
        na_ok(ArrowSchemaSetName(schema.children[i], columns[i].at("name").get<std::string>().c_str()), "name column");
    }

    ArrowArray array;
    ArrowError error;
    na_ok(ArrowArrayInitFromSchema(&array, &schema, &error), &error, "init array");
    na_ok(ArrowArrayStartAppending(&array), "start appending");
    for (const json& row : rows) {
        for (std::size_t i = 0; i < columns.size(); ++i) {
            const std::string name = columns[i].at("name").get<std::string>();
            append_value(array.children[i], columns[i], row.contains(name) ? row.at(name) : json(nullptr));
        }
        na_ok(ArrowArrayFinishElement(&array), "finish row");
    }
    na_ok(ArrowArrayFinishBuildingDefault(&array, &error), &error, "finish array");

    // Wrap schema + the one array as a stream (both are moved in), and write the IPC bytes to a buffer.
    ArrowArrayStream stream;
    na_ok(ArrowBasicArrayStreamInit(&stream, &schema, 1), "init array stream");
    ArrowBasicArrayStreamSetArray(&stream, 0, &array);

    ArrowBuffer out;
    ArrowBufferInit(&out);
    ArrowIpcOutputStream sink;
    na_ok(ArrowIpcOutputStreamInitBuffer(&sink, &out), "init output stream");
    ArrowIpcWriter writer;
    na_ok(ArrowIpcWriterInit(&writer, &sink), "init writer");  // takes ownership of sink
    ArrowError write_error;
    const int code = ArrowIpcWriterWriteArrayStream(&writer, &stream, &write_error);
    std::vector<std::uint8_t> bytes;
    if (code == NANOARROW_OK) {
        bytes.assign(out.data, out.data + out.size_bytes);
    }
    if (stream.release != nullptr) {
        stream.release(&stream);
    }
    ArrowIpcWriterReset(&writer);
    ArrowBufferReset(&out);
    na_ok(code, &write_error, "write array stream");
    return bytes;
}

json timed(json grant);  // defined with the sequences helpers below; used by a shared file's grants here

// Writes one write-level case to path through jazmin.hpp (throwing on a refusal, which write_level catches). The stream
// of each table is cut into pieces of `cut` bytes, as conformance.py cuts it, to exercise the writer's piece handling.
void write_case(const json& given, const fs::path& path, std::size_t cut) {
    // The tables: either an explicit list, or one unnamed table from columns/rows/sortedBy.
    std::vector<json> tables;
    if (given.contains("tables")) {
        for (const json& t : resolve(given.at("tables"))) {
            tables.push_back(resolve(t));
        }
    } else {
        json one = json::object();
        one["name"] = nullptr;
        for (const char* member : {"columns", "rows", "sortedBy"}) {
            if (given.contains(member)) {
                one[member] = resolve(given.at(member));
            }
        }
        tables.push_back(one);
    }

    // The file-wide options the C interface takes (no secret ever goes in here).
    json options = json::object();
    for (const char* member : {"metadata", "chunkRows", "codec", "kdfIterations"}) {
        if (given.contains(member)) {
            options[member] = resolve(given.at(member));
        }
    }
    if (given.contains("tables")) {
        json list = json::array();
        for (const json& t : tables) {
            json o = json::object();
            for (const char* member : {"name", "columns", "sortedBy"}) {
                if (t.contains(member)) {
                    o[member] = t.at(member);
                }
            }
            list.push_back(o);
        }
        options["tables"] = list;
    } else {
        for (const char* member : {"columns", "sortedBy"}) {
            if (tables[0].contains(member)) {
                options[member] = tables[0].at(member);
            }
        }
    }

    // A shared file (README, "Sequences"): its grants, and the locks of masked columns. The access keys and lock
    // passwords go in as secrets the options name; a grant's time is milliseconds.
    jazmin::secrets secrets;
    if (given.contains("access")) {
        json access = resolve(given.at("access"));
        if (access.contains("grants")) {
            for (std::size_t i = 0; i < access.at("grants").size(); ++i) {
                json& grant = access["grants"][i];
                const std::string name = "grant " + std::to_string(i);
                secrets.set(name.c_str(), jazmin::secret(grant.at("key").get<std::string>()));
                grant["key"] = name;
                grant = timed(grant);
            }
        }
        options["access"] = access;
        if (given.contains("locks")) {
            json locks = json::array();
            for (const json& lock : given.at("locks")) {
                const std::string id_text =
                    lock.at("id").is_string() ? lock.at("id").get<std::string>() : lock.at("id").dump();
                const std::string name = "lock " + id_text;
                secrets.set(name.c_str(), jazmin::secret(lock.at("password").get<std::string>()));
                json with_name = lock;
                with_name["password"] = name;
                locks.push_back(with_name);
            }
            options["locks"] = locks;
        }
    }
    if (given.contains("edit")) {
        json package = json::object();
        package["edit"] = given.at("edit");
        options["package"] = package;
    }

    jazmin::write_options write_opts;
    if (given.contains("key")) {
        write_opts.key(jazmin::secret(resolve(given.at("key")).get<std::string>()));
    }
    if (given.contains("password")) {
        write_opts.password(jazmin::secret(resolve(given.at("password")).get<std::string>()));
    }
    write_opts.with_secrets(secrets);
    write_opts.options(options.dump());

    jazmin::writer writer = jazmin::create(path.string().c_str(), write_opts);
    for (const json& t : tables) {
        if (!t.contains("columns")) {
            continue;
        }
        const std::vector<std::uint8_t> stream =
            arrow_stream(t.at("columns"), t.contains("rows") ? t.at("rows") : json::array());
        const bool named = !t.at("name").is_null();
        const std::string table_name = named ? t.at("name").get<std::string>() : std::string();
        const char* table = named ? table_name.c_str() : nullptr;
        for (std::size_t start = 0; start < stream.size(); start += cut) {
            const std::size_t n = std::min(cut, stream.size() - start);
            writer.rows(table, "insert", stream.data() + start, n);
        }
    }
    if (given.contains("files")) {
        for (const json& stored : given.at("files")) {
            const std::vector<std::uint8_t> data = stored_bytes(resolve(stored.at("content")));
            json file_json = json::object();
            for (const char* member : {"path", "type", "groups", "actions", "lock"}) {
                if (stored.contains(member)) {
                    file_json[member] = stored.at(member);
                }
            }
            writer.file(file_json.dump().c_str(), data.data(), data.size(), nullptr);
        }
    }

    const json done = json::parse(writer.finish());
    for (std::size_t i = 0; i < tables.size(); ++i) {
        const std::size_t expected = tables[i].contains("rows") ? tables[i].at("rows").size() : 0;
        const std::size_t got = done.at(i).at("rowCount").get<std::size_t>();
        if (got != expected) {
            throw runner_error("rowCount " + std::to_string(got) + " != " + std::to_string(expected) + " for table " +
                               std::to_string(i));
        }
    }
}

// The write level: each case written through the wrapper, refused when it says so, else read back through the wrapper
// as its checks say. Returns (cases, wrong).
std::pair<int, int> write_level(const std::string& level) {
    int cases = 0;
    int wrong = 0;
    const fs::path folder = fs::temp_directory_path() / ("jazmin-cpp-" + level);
    std::error_code make_ec;
    fs::remove_all(folder, make_ec);  // a clean folder, so the leftover check below is meaningful
    fs::create_directories(folder);
    int n = 0;
    const std::size_t cuts[] = {std::size_t(1) << 20, 1, 7, 64};  // whole, then cut small in turn
    for (const fs::path& file : case_files(level)) {
        const json group = read_json_file(file);
        for (const json& test_case : group.at("cases")) {
            ++cases;
            const std::string id = test_case.at("id").get<std::string>();
            std::string name = id;
            std::replace(name.begin(), name.end(), '/', '-');
            const fs::path path = folder / (name + ".jzm");
            const std::size_t cut = cuts[n++ % 4];
            const std::string expected_error =
                test_case.contains("expect") && test_case.at("expect").contains("error")
                    ? test_case.at("expect").at("error").get<std::string>()
                    : std::string();
            bool bad = false;
            try {
                write_case(test_case.at("write"), path, cut);
            } catch (const jazmin::error& e) {
                const std::string got = kind_of(e);
                if (got != expected_error) {
                    std::fprintf(stderr, "%s: refused with a %s error: %s%s\n", id.c_str(), got.c_str(), e.what(),
                                 expected_error.empty() ? "" : (" (expected " + expected_error + ")").c_str());
                    ++wrong;
                }
                continue;
            } catch (const std::exception& e) {
                std::fprintf(stderr, "%s: runner error: %s\n", id.c_str(), e.what());
                ++wrong;
                continue;
            }
            if (test_case.contains("expect")) {
                std::fprintf(stderr, "%s: written, and should have been refused\n", id.c_str());
                ++wrong;
                continue;
            }
            for (const json& check : test_case.at("checks")) {
                std::string why;
                try {
                    why = failure(check, path, false);
                } catch (const std::exception& e) {
                    why = std::string("runner error: ") + e.what();
                }
                if (!why.empty()) {
                    std::fprintf(stderr, "%s %s: %s\n", id.c_str(), check.at("do").dump().c_str(), why.c_str());
                    bad = true;
                }
            }
            if (bad) {
                ++wrong;
            }
        }
    }
    std::error_code ec;
    fs::remove_all(folder, ec);
    return {cases, wrong};
}

// =============================== The sequences level ===============================
//
// A sequences case writes a file, then a series of steps change it — appends and updates by the owner, change files
// made with an access key and applied by the owner, and holds/releases of the file's lock the runner makes as another
// writer would — and then every check is read back. Mirrors conformance.py sequences_as_written and its helpers.

std::vector<std::uint8_t> to_bytes(const std::string& s) {
    return std::vector<std::uint8_t>(s.begin(), s.end());
}

void write_file_bytes(const fs::path& path, const std::vector<std::uint8_t>& data) {
    std::ofstream out(path, std::ios::binary | std::ios::trunc);
    out.write(reinterpret_cast<const char*>(data.data()), static_cast<std::streamsize>(data.size()));
}

// A grant as the library takes it: the time it ends in milliseconds, where a case gives it as text.
json timed(json grant) {
    if (grant.contains("expires")) {
        grant["expires"] = parse_moment(grant.at("expires").get<std::string>());
    }
    return grant;
}

// Stored files a step adds or replaces (spec 6.8), written through the open writer.
void add_files(jazmin::writer& writer, const json& step) {
    if (!step.contains("addFiles")) {
        return;
    }
    for (const json& stored : step.at("addFiles")) {
        const std::vector<std::uint8_t> data = stored_bytes(resolve(stored.at("content")));
        json file_json = json::object();
        for (const char* member : {"path", "type", "groups", "actions", "lock"}) {
            if (stored.contains(member)) {
                file_json[member] = stored.at(member);
            }
        }
        writer.file(file_json.dump().c_str(), data.data(), data.size(), nullptr);
    }
}

// An `append` step, by the file's owner: rows inserted, keys granted access, stored files added.
void append_step(const json& given_case, const json& step, const fs::path& path) {
    jazmin::secrets secrets;
    json options = json::object();
    if (step.contains("grants")) {
        json grants = resolve(step.at("grants"));
        for (std::size_t i = 0; i < grants.size(); ++i) {
            const std::string name = "grant " + std::to_string(i);
            secrets.set(name.c_str(), jazmin::secret(grants[i].at("key").get<std::string>()));
            grants[i]["key"] = name;
            grants[i] = timed(grants[i]);
        }
        options["grants"] = grants;
    }
    if (step.contains("removeFiles")) {
        options["removeFiles"] = step.at("removeFiles");
    }
    jazmin::write_options wo;
    if (given_case.contains("key")) {
        wo.key(jazmin::secret(resolve(given_case.at("key")).get<std::string>()));
    }
    if (given_case.contains("password")) {
        wo.password(jazmin::secret(resolve(given_case.at("password")).get<std::string>()));
    }
    wo.with_secrets(secrets);
    wo.options(options.dump());
    jazmin::writer writer = jazmin::append(path.string().c_str(), wo);
    const json inserts = step.contains("insert") ? resolve(step.at("insert")) : json::array();
    const std::vector<std::uint8_t> stream = arrow_stream(resolve(given_case.at("columns")), inserts);
    for (std::size_t start = 0; start < stream.size(); start += 11) {
        writer.rows(nullptr, "insert", stream.data() + start, std::min<std::size_t>(11, stream.size() - start));
    }
    add_files(writer, step);
    const json done = json::parse(writer.finish());
    if (done.at(0).at("inserted").get<std::size_t>() != inserts.size()) {
        throw runner_error("append inserted " + done.at(0).at("inserted").dump() + ", not " +
                           std::to_string(inserts.size()));
    }
}

// An `update` step, by the file's owner: rows inserted and deleted, grants added or revoked, masks and locks set, the
// document's settings given anew, stored files removed.
void update_step(const json& given_case, const json& step, const fs::path& path) {
    jazmin::secrets secrets;
    json options = json::object();
    json table = json::object();
    int names = 0;
    for (const char* member : {"grants", "revoke"}) {
        if (!step.contains(member)) {
            continue;
        }
        json entries = resolve(step.at(member));
        const bool is_grants = std::string(member) == "grants";
        for (std::size_t i = 0; i < entries.size(); ++i) {
            const std::string name = "key " + std::to_string(++names);
            const std::string value = is_grants ? entries[i].at("key").get<std::string>() : entries[i].get<std::string>();
            secrets.set(name.c_str(), jazmin::secret(value));
            if (is_grants) {
                entries[i]["key"] = name;
                entries[i] = timed(entries[i]);
            } else {
                entries[i] = name;
            }
        }
        options[member] = entries;
    }
    if (step.contains("delete")) {
        table["delete"] = resolve(step.at("delete"));
    }
    if (step.contains("masks")) {
        table["masks"] = step.at("masks");  // a mask given or changed; null takes it away
    }
    if (!table.empty()) {
        options["tables"] = json::object({{"", table}});
    }
    if (step.contains("edit")) {
        // conformance.py: {"edit": step["edit"]} when step["edit"] is truthy, else {} (edit turned off).
        const json& edit = step.at("edit");
        const bool on = !edit.is_null() && !(edit.is_boolean() && !edit.get<bool>()) &&
                        !(edit.is_object() && edit.empty()) && !(edit.is_array() && edit.empty());
        options["package"] = on ? json::object({{"edit", edit}}) : json::object();
    }
    if (step.contains("removeFiles")) {
        options["removeFiles"] = step.at("removeFiles");
    }
    if (step.contains("locks")) {
        json locks = json::array();
        for (const json& lock : step.at("locks")) {
            if (lock.contains("password")) {
                const std::string id_text =
                    lock.at("id").is_string() ? lock.at("id").get<std::string>() : lock.at("id").dump();
                const std::string name = "lock " + id_text;
                secrets.set(name.c_str(), jazmin::secret(lock.at("password").get<std::string>()));
                json with_name = lock;
                with_name["password"] = name;
                locks.push_back(with_name);
            } else {
                locks.push_back(lock);
            }
        }
        options["locks"] = locks;
    }
    jazmin::write_options wo;
    if (given_case.contains("key")) {
        wo.key(jazmin::secret(resolve(given_case.at("key")).get<std::string>()));
    }
    if (given_case.contains("password")) {
        wo.password(jazmin::secret(resolve(given_case.at("password")).get<std::string>()));
    }
    wo.with_secrets(secrets);
    wo.options(options.dump());
    jazmin::writer writer = jazmin::update(path.string().c_str(), wo);
    const json inserts = step.contains("insert") ? resolve(step.at("insert")) : json::array();
    const std::vector<std::uint8_t> stream = arrow_stream(resolve(given_case.at("columns")), inserts);
    for (std::size_t start = 0; start < stream.size(); start += 13) {
        writer.rows("", "insert", stream.data() + start, std::min<std::size_t>(13, stream.size() - start));
    }
    add_files(writer, step);
    const json done = json::parse(writer.finish());
    if (done.at(0).at("inserted").get<std::size_t>() != inserts.size()) {
        throw runner_error("update inserted " + done.at(0).at("inserted").dump() + ", not " +
                           std::to_string(inserts.size()));
    }
    if (fs::exists(fs::path(path.string() + ".lock"))) {
        throw runner_error("the lock is not given back");
    }
}

// An `apply` step: what applying the change file gave, in the form of the step's expect. A dry run first, which says
// the same and leaves the file as it was.
json apply_step(const json& step, const std::vector<std::uint8_t>& change, const fs::path& path, const char* key) {
    json options = json::object();
    if (step.value("overwrite", false)) {
        options["overwrite"] = true;
    }
    const std::vector<std::uint8_t> before = read_bytes(path);
    json done;
    try {
        json dry = options;
        dry["dryRun"] = true;
        const std::string dry_opts = dry.dump();
        const json tried = json::parse(jazmin::apply_changes(path.string().c_str(), change.data(), change.size(), key,
                                                             nullptr, dry_opts.c_str()));
        if (read_bytes(path) != before) {
            throw runner_error("a dry run changed the file");
        }
        const std::string real_opts = options.empty() ? std::string() : options.dump();
        done = json::parse(jazmin::apply_changes(path.string().c_str(), change.data(), change.size(), key, nullptr,
                                                 real_opts.empty() ? nullptr : real_opts.c_str()));
        if (!same(tried, done)) {
            throw runner_error("a dry run said something other than the real apply");
        }
    } catch (const jazmin::error& e) {
        if (read_bytes(path) != before) {
            throw runner_error("a change file that was refused changed the file");
        }
        return json::object({{"error", kind_of(e)}});
    }
    for (const char* member : {"sender", "fileChanged", "updated", "added", "deleted", "conflicts", "refused"}) {
        if (!done.contains(member)) {
            throw runner_error("apply result is missing " + std::string(member));
        }
    }
    if (fs::exists(fs::path(path.string() + ".lock"))) {
        throw runner_error("the lock is not given back");
    }
    return json::object({{"updated", done.at("updated")},
                         {"added", done.at("added")},
                         {"deleted", done.at("deleted")},
                         {"conflicts", done.at("conflicts").size()},
                         {"refused", done.at("refused").size()}});
}

// A refused step leaves the file as it was and nothing of a writer's own beside it (spec 11, 11.2). Returns a reason it
// did not, or empty.
std::string refusal_kept(const fs::path& path, const fs::path& lock_path, const std::vector<std::uint8_t>& before,
                         const std::optional<std::string>& held, const std::string& label) {
    if (read_bytes(path) != before) {
        return label + " changed the file";
    }
    const std::string base = path.filename().string();
    for (const auto& entry : fs::directory_iterator(path.parent_path())) {
        const std::string name = entry.path().filename().string();
        if (name != base && name != base + ".lock" && name.rfind(base, 0) == 0) {
            return label + " left " + name + " beside the file";
        }
    }
    if (!held.has_value()) {
        if (fs::exists(lock_path)) {
            return label + " left a lock file";
        }
    } else if (read_bytes(lock_path) != to_bytes(held.value())) {
        return label + " changed the lock file";
    }
    return std::string();
}

std::pair<int, int> sequences_level(const std::string& level) {
    int cases = 0;
    int wrong = 0;
    const fs::path folder = fs::temp_directory_path() / ("jazmin-cpp-" + level);
    std::error_code make_ec;
    fs::remove_all(folder, make_ec);
    fs::create_directories(folder);
    int n = 0;
    for (const fs::path& file : case_files(level)) {
        const json group = read_json_file(file);
        for (const json& test_case : group.at("cases")) {
            ++cases;
            const int idx = n++;
            const std::string id = test_case.at("id").get<std::string>();
            const fs::path path = folder / (std::to_string(idx) + ".jzm");
            const fs::path lock_path = fs::path(path.string() + ".lock");
            try {
                write_case(test_case.at("write"), path, idx % 2 == 0 ? (std::size_t(1) << 20) : 5);
            } catch (const jazmin::error& e) {
                std::fprintf(stderr, "%s: refused with a %s error: %s\n", id.c_str(), kind_of(e).c_str(), e.what());
                ++wrong;
                continue;
            } catch (const std::exception& e) {
                std::fprintf(stderr, "%s: runner error: %s\n", id.c_str(), e.what());
                ++wrong;
                continue;
            }

            std::map<std::string, std::vector<std::uint8_t>> change_files;
            std::optional<std::string> held;  // the text a hold step wrote into <path>.lock; empty when none
            std::string stopped;
            try {
                for (const json& entry : test_case.value("steps", json::array())) {
                    for (auto it = entry.begin(); it != entry.end() && stopped.empty(); ++it) {
                        const std::string kind = it.key();
                        const json& step = it.value();
                        if (kind == "hold") {
                            write_file_bytes(lock_path, to_bytes(step.at("text").get<std::string>()));
                            held = step.at("text").get<std::string>();
                        } else if (kind == "release") {
                            if (read_bytes(lock_path) != to_bytes(held.value_or(std::string()))) {
                                stopped = "the lock file changed before release";
                                break;
                            }
                            fs::remove(lock_path);
                            held.reset();
                        } else if (kind == "change") {
                            const json rs = resolve(step);
                            jazmin::open_options oo;
                            oo.no_access_state();
                            oo.key(jazmin::secret(rs.at("key").get<std::string>()));
                            jazmin::reader reader = jazmin::open(path.string(), oo);
                            json asked = json::object();
                            for (const char* member : {"update", "add", "delete"}) {
                                if (rs.contains(member)) {
                                    asked[member] = rs.at(member);
                                }
                            }
                            change_files[step.at("id").dump()] = reader.write_changes(asked.dump().c_str(), nullptr,
                                                                                      nullptr).bytes();
                        } else if (kind == "apply") {
                            // `refused` is a count for a normal apply, and the string "another-writer" for the one case
                            // where another writer holds the lock.
                            const json& expect = step.at("expect");
                            const bool refused_another = expect.contains("refused") &&
                                                         expect.at("refused").is_string() &&
                                                         expect.at("refused").get<std::string>() == "another-writer";
                            const std::vector<std::uint8_t> before = refused_another ? read_bytes(path)
                                                                                     : std::vector<std::uint8_t>();
                            const std::string owner = resolve(test_case.at("write").at("key")).get<std::string>();
                            const json got = apply_step(step, change_files.at(step.at("change").dump()), path,
                                                        owner.c_str());
                            if (refused_another) {
                                stopped = !got.contains("error")
                                              ? ("applying " + step.at("change").dump() + " was not refused")
                                              : refusal_kept(path, lock_path, before, held,
                                                             "applying " + step.at("change").dump());
                            } else if (!same(step.at("expect"), got)) {
                                stopped = "applying " + step.at("change").dump() + " gave " + got.dump() + ", not " +
                                          step.at("expect").dump();
                            }
                        } else {  // append or update
                            const bool refuse = step.contains("expect");
                            const std::vector<std::uint8_t> before = refuse ? read_bytes(path)
                                                                            : std::vector<std::uint8_t>();
                            try {
                                if (kind == "append") {
                                    append_step(test_case.at("write"), step, path);
                                } else {
                                    update_step(test_case.at("write"), step, path);
                                }
                            } catch (const jazmin::error& e) {
                                if (!refuse) {
                                    throw;
                                }
                                const json& expect = step.at("expect");
                                const bool another = expect.contains("refused") && expect.at("refused").is_string() &&
                                                     expect.at("refused").get<std::string>() == "another-writer";
                                if (!another) {
                                    const json got = json::object({{"error", kind_of(e)}});
                                    if (!same(step.at("expect"), got)) {
                                        stopped = kind + " refused with " + got.dump() + ", not " +
                                                  step.at("expect").dump();
                                        break;
                                    }
                                }
                                stopped = refusal_kept(path, lock_path, before, held, kind);
                                continue;
                            }
                            if (refuse) {
                                stopped = kind + " was not refused, expected " + step.at("expect").dump();
                            }
                        }
                    }
                    if (!stopped.empty()) {
                        break;
                    }
                }
            } catch (const jazmin::error& e) {
                stopped = "a step is refused with a " + kind_of(e) + " error: " + e.what();
            } catch (const std::exception& e) {
                stopped = std::string("runner error: ") + e.what();
            }
            if (!stopped.empty()) {
                std::fprintf(stderr, "%s: %s\n", id.c_str(), stopped.c_str());
                ++wrong;
                continue;
            }
            bool bad = false;
            for (const json& check : test_case.at("checks")) {
                std::string why;
                try {
                    why = failure(check, path, false);
                } catch (const std::exception& e) {
                    why = std::string("runner error: ") + e.what();
                }
                if (!why.empty()) {
                    std::fprintf(stderr, "%s %s: %s\n", id.c_str(), check.at("do").dump().c_str(), why.c_str());
                    bad = true;
                }
            }
            if (bad) {
                ++wrong;
            }
        }
    }
    std::error_code ec;
    fs::remove_all(folder, ec);
    return {cases, wrong};
}

// =============================== The CSV vectors (spec/conformance/csv.json) ===============================
//
// What CSV text gives when read into a file, and the CSV text that files give. Mirrors conformance.py csv_read /
// csv_vectors. The reference libraries word a few refusals differently; the vectors carry the JavaScript library's
// words, and own_words gives this library's (the C core's) for the same refusal.

std::string own_words(const std::string& words) {
    static const std::map<std::string, std::string> table = {
        {"The CSV delimiter is one character", "options_json: delimiter is not one character"},
        {"The line end of CSV is \"\\r\\n\", \"\\n\" or \"\\r\"",
         "options_json: newline is not \"\\r\\n\", \"\\n\" or \"\\r\""},
        {"limit must be a whole number that is not negative", "query_json: limit is not a whole number from 0"},
        {"offset must be a whole number that is not negative", "query_json: offset is not a whole number from 0"},
    };
    const auto it = table.find(words);
    return it != table.end() ? it->second : words;
}

std::vector<std::uint8_t> from_hex(const std::string& hex) {
    auto nibble = [](char c) -> int {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'a' && c <= 'f') return c - 'a' + 10;
        if (c >= 'A' && c <= 'F') return c - 'A' + 10;
        return 0;
    };
    std::vector<std::uint8_t> out;
    for (std::size_t i = 0; i + 1 < hex.size(); i += 2) {
        out.push_back(static_cast<std::uint8_t>((nibble(hex[i]) << 4) | nibble(hex[i + 1])));
    }
    return out;
}

// The error of a refusal in the vectors' own form: the message for a validation error, else "a <kind> error: <message>".
json csv_error(const jazmin::error& e) {
    const std::string kind = kind_of(e);
    if (kind == "validation") {
        return json::object({{"error", std::string(e.what())}});
    }
    return json::object({{"error", "a " + kind + " error: " + e.what()}});
}

// What the library makes of a `reads` entry: the columns and rows of the file its text makes, and that file as CSV
// again; or the error. The text is given `cut` bytes at a time.
json csv_read(const json& entry, const fs::path& path, std::size_t cut) {
    const std::vector<std::uint8_t> data = entry.contains("hex") ? from_hex(entry.at("hex").get<std::string>())
                                                                  : to_bytes(entry.at("csv").get<std::string>());
    json options = json::object();
    if (entry.contains("delimiter")) {
        options["delimiter"] = entry.at("delimiter");
    }
    const std::string options_json = options.empty() ? std::string() : options.dump();
    json done;
    try {
        json columns;
        const std::string name = entry.at("name").get<std::string>();
        if (name.rfind("columns given", 0) == 0) {
            columns = entry.at("columns");
            if (entry.contains("written")) {  // the answer's columns are the ones given, each nullable
                json each = json::array();
                for (const json& c : columns) {
                    each.push_back(json::object({{"name", c.at("name")}, {"type", c.at("type")}}));
                }
                columns = each;
            }
        } else {
            json inferred = options;
            if (entry.contains("inferTypes")) {
                inferred["inferTypes"] = entry.at("inferTypes");
            }
            const std::string inferred_json = inferred.empty() ? std::string() : inferred.dump();
            columns = json::parse(jazmin::csv_columns(data.data(), data.size(), nullptr,
                                                      inferred_json.empty() ? nullptr : inferred_json.c_str()));
        }
        json create_opts = json::object();
        create_opts["columns"] = columns;
        jazmin::write_options wo;
        wo.options(create_opts.dump());
        jazmin::writer writer = jazmin::create(path.string().c_str(), wo);
        const char* opts_c = options_json.empty() ? nullptr : options_json.c_str();
        for (std::size_t start = 0; start < data.size(); start += cut) {
            writer.csv(nullptr, "insert", data.data() + start, std::min(cut, data.size() - start), opts_c);
        }
        writer.csv(nullptr, "insert", nullptr, 0, nullptr);  // end the text
        done = json::parse(writer.finish());
    } catch (const jazmin::error& e) {
        return csv_error(e);
    }
    jazmin::reader reader = jazmin::open(path.string());
    const table_view tv = load_table(reader, std::nullopt);
    json columns = json::array();
    for (const json& c : tv.table.at("columns")) {
        columns.push_back(json::object({{"name", c.at("name")}, {"type", c.at("type")}, {"nullable", c.at("nullable")}}));
    }
    const std::vector<std::uint8_t> back = reader.export_csv(jazmin::query(), jazmin::csv_options()).read_all();
    json answer = json::object();
    answer["columns"] = columns;
    answer["rows"] = done.at(0).at("rowCount");
    answer["written"] = std::string(back.begin(), back.end());
    return answer;
}

std::pair<int, int> csv_level(const std::string&) {
    const json vectors = read_json_file(g_spec / "conformance" / "csv.json");
    int cases = 0;
    int wrong = 0;

    json reads = vectors.at("reads");
    for (const json& entry : vectors.at("bytes")) {
        reads.push_back(entry);
    }
    int not_utf8 = 0;
    for (const json& entry : vectors.at("bytes")) {
        if (entry.value("error", std::string()) == "CSV is not UTF-8 text") {
            ++not_utf8;
        }
    }
    if (not_utf8 < 94) {
        std::fprintf(stderr, "csv: the files that are not UTF-8 are not in the vectors (%d)\n", not_utf8);
        ++wrong;
    }

    const fs::path folder = fs::temp_directory_path() / "jazmin-cpp-csv";
    std::error_code make_ec;
    fs::remove_all(folder, make_ec);
    fs::create_directories(folder);
    const std::size_t smalls[] = {1, 2, 3, 7};
    for (std::size_t n = 0; n < reads.size(); ++n) {
        const json& entry = reads[n];
        ++cases;
        json expected = json::object();
        for (const char* member : {"columns", "rows", "written", "error"}) {
            if (entry.contains(member)) {
                expected[member] = entry.at(member);
            }
        }
        if (expected.contains("error")) {
            expected = json::object({{"error", own_words(expected.at("error").get<std::string>())}});
        }
        bool bad = false;
        for (std::size_t cut : {std::size_t(1) << 20, smalls[n % 4]}) {  // whole, and cut small in turn
            const fs::path path = folder / ("read-" + std::to_string(n) + "-" + std::to_string(cut) + ".jzm");
            json answer;
            try {
                answer = csv_read(entry, path, cut);
            } catch (const std::exception& e) {
                answer = json::object({{"error", std::string("runner error: ") + e.what()}});
            }
            if (!same(expected, answer)) {
                std::fprintf(stderr, "csv read '%s' (%zu bytes at a time): %s, expected %s\n",
                             entry.at("name").get<std::string>().c_str(), cut, shorten(answer).c_str(),
                             shorten(expected).c_str());
                bad = true;
            }
            if (answer.contains("error") && fs::exists(path)) {
                std::fprintf(stderr, "csv read '%s': a file is left of text that was refused\n",
                             entry.at("name").get<std::string>().c_str());
                bad = true;
            }
        }
        if (bad) {
            ++wrong;
        }
    }
    for (const auto& dirent : fs::directory_iterator(folder)) {
        if (dirent.path().extension() != ".jzm") {
            std::fprintf(stderr, "csv: left beside the files: %s\n", dirent.path().filename().string().c_str());
            ++wrong;
        }
    }

    int refused = 0;
    for (const json& entry : vectors.at("writes")) {
        ++cases;
        if (entry.contains("error")) {
            ++refused;
        }
        const std::optional<std::string> table =
            entry.contains("table") ? std::optional<std::string>(entry.at("table").get<std::string>()) : std::nullopt;
        jazmin::query q = query_of(entry, table);
        jazmin::csv_options opts;
        if (entry.contains("delimiter")) {
            opts.delimiter(entry.at("delimiter").get<std::string>());
        }
        if (entry.contains("newline")) {
            opts.newline(entry.at("newline").get<std::string>());
        }
        json answer;
        try {
            std::vector<std::uint8_t> held;
            jazmin::reader reader =
                open_fixture(g_spec / "fixtures" / entry.at("fixture").get<std::string>(), json::object(), false, held);
            const std::vector<std::uint8_t> bytes = reader.export_csv(q, opts).read_all();
            answer = json::object({{"csv", std::string(bytes.begin(), bytes.end())}});
        } catch (const jazmin::error& e) {
            answer = csv_error(e);
        }
        const json expected = entry.contains("error")
                                  ? json::object({{"error", own_words(entry.at("error").get<std::string>())}})
                                  : json::object({{"csv", entry.at("csv")}});
        if (!same(expected, answer)) {
            std::fprintf(stderr, "csv write: %s, expected %s\n", shorten(answer).c_str(), shorten(expected).c_str());
            ++wrong;
        }
    }
    if (refused < 15) {
        std::fprintf(stderr, "csv: %d entries of writes are refused: the vectors have at least 15\n", refused);
        ++wrong;
    }

    std::error_code ec;
    fs::remove_all(folder, ec);
    return {cases, wrong};
}

// =============================== rotate and compact (self-checks over copies of the fixtures) ================
//
// These mirror conformance.py new_keys (jazmin_rotate_key / jazmin_rotate_owner_key) and compact (jazmin_compact):
// they run against copies of the fixtures rather than case files, so each is its own "level".

std::uint64_t rows_of(const fs::path& path, const json& open) {
    std::vector<std::uint8_t> held;
    jazmin::reader reader = open_fixture(path, open, false, held);
    return reader.count();
}

// What a key reads of a file: each table's name, column names and rows as the suite writes them; or, if no key opens
// it, the kind of the error (a string).
json seen(const fs::path& path, const json& open) {
    std::vector<std::uint8_t> held;
    try {
        jazmin::reader reader = open_fixture(path, open, false, held);
        const json file = json::parse(reader.describe_json("file"));
        json out = json::array();
        for (const json& t : file.at("tables")) {
            const json raw_name = t.contains("name") ? t.at("name") : json(nullptr);
            const std::optional<std::string> qname =
                raw_name.is_string() && !raw_name.get<std::string>().empty()
                    ? std::optional<std::string>(raw_name.get<std::string>())
                    : std::nullopt;
            json names = json::array();
            for (const json& c : t.at("columns")) {
                names.push_back(c.at("name"));
            }
            const std::map<std::string, json> columns = columns_by_name(t);
            jazmin::stream rows = reader.query(query_of(json::object(), qname));
            out.push_back(json::array({raw_name, names, decode_rows(rows.read_all(), columns)}));
        }
        return out;
    } catch (const jazmin::error& e) {
        return json(kind_of(e));
    }
}

// The id of an access key that opens the file (no unlock token, time not passed); empty if none.
std::string key_id(const fs::path& path, const std::string& key) {
    std::vector<std::uint8_t> held;
    try {
        jazmin::reader reader = open_fixture(path, json::object({{"key", key}}), false, held);
        const json access = json::parse(reader.describe_json("access"));
        return access.is_null() ? std::string() : access.at("keyId").get<std::string>();
    } catch (const jazmin::error&) {
        return std::string();
    }
}

json grants_of(const fs::path& path, const std::string& owner) {
    std::vector<std::uint8_t> held;
    jazmin::reader reader = open_fixture(path, json::object({{"key", owner}}), false, held);
    return json::parse(reader.describe_json("access")).at("grants");
}

std::pair<int, int> compact_level(const std::string&) {
    const json keys = read_json_file(g_spec / "fixtures" / "keys.json");
    int cases = 0;
    int wrong = 0;
    const fs::path folder = fs::temp_directory_path() / "jazmin-cpp-compact";
    std::error_code make_ec;
    fs::remove_all(folder, make_ec);
    fs::create_directories(folder);

    // A plain file: no key, no options. The size is read while the lock is held.
    ++cases;
    const fs::path plain = folder / "plain.jzm";
    fs::copy_file(g_spec / "fixtures" / "js-plain.jzm", plain, fs::copy_options::overwrite_existing);
    const std::uintmax_t before = fs::file_size(plain);
    const json done = json::parse(jazmin::compact(plain.string().c_str()));
    if (done.at("tables").size() != 1 || !done.at("tables")[0].at("table").get<std::string>().empty() ||
        done.at("tables")[0].at("rowCount").get<std::uint64_t>() != 500) {
        std::fprintf(stderr, "compact: a plain file's tables were %s, not one table of 500 rows\n",
                     done.at("tables").dump().c_str());
        ++wrong;
    }
    if (done.at("bytesBefore").get<std::uintmax_t>() != before ||
        done.at("bytesAfter").get<std::uintmax_t>() != fs::file_size(plain)) {
        std::fprintf(stderr, "compact: the sizes are not the file's size before and after\n");
        ++wrong;
    }
    if (rows_of(plain, json::object()) != 500) {
        std::fprintf(stderr, "compact: a plain file did not read 500 rows afterwards\n");
        ++wrong;
    }

    // A password file, with a write option: opened by its password and read back by it.
    ++cases;
    const fs::path secret = folder / "pw.jzm";
    fs::copy_file(g_spec / "fixtures" / "js-password.jzm", secret, fs::copy_options::overwrite_existing);
    const std::string password = keys.at("password").get<std::string>();
    const json done2 =
        json::parse(jazmin::compact(secret.string().c_str(), nullptr, password.c_str(), "{\"compactIndexes\": true}"));
    if (done2.at("tables")[0].at("rowCount").get<std::uint64_t>() != 500 ||
        done2.at("bytesAfter").get<std::uintmax_t>() == 0) {
        std::fprintf(stderr, "compact: a password file gave %s / %s\n", done2.at("tables").dump().c_str(),
                     done2.at("bytesAfter").dump().c_str());
        ++wrong;
    }
    if (rows_of(secret, json::object({{"password", password}})) != 500) {
        std::fprintf(stderr, "compact: a password file did not read 500 rows afterwards\n");
        ++wrong;
    }

    // An option that an update takes but a compaction does not is refused before the lock.
    ++cases;
    try {
        jazmin::compact(plain.string().c_str(), nullptr, nullptr, "{\"removeTables\": [\"x\"]}");
        std::fprintf(stderr, "compact: a row/share option was not refused\n");
        ++wrong;
    } catch (const jazmin::error&) {
    }

    std::error_code ec;
    fs::remove_all(folder, ec);
    return {cases, wrong};
}

std::pair<int, int> rotate_level(const std::string&) {
    const json keys = read_json_file(g_spec / "fixtures" / "keys.json");
    const std::vector<std::string> people = {keys.at("bob").get<std::string>(), keys.at("sally").get<std::string>(),
                                             keys.at("carol").get<std::string>(), keys.at("erin").get<std::string>()};
    const std::string new_key = jazmin::generate("key");
    const std::int64_t now = static_cast<std::int64_t>(std::time(nullptr)) * 1000;
    int rekeyed = 0, owners = 0, followed = 0, wrong = 0;

    const fs::path folder = fs::temp_directory_path() / "jazmin-cpp-keys";
    std::error_code make_ec;
    fs::remove_all(folder, make_ec);
    fs::create_directories(folder);

    std::vector<fs::path> fixtures;
    for (const auto& dirent : fs::directory_iterator(g_spec / "fixtures")) {
        if (dirent.path().extension() == ".jzm") {
            fixtures.push_back(dirent.path());
        }
    }
    std::sort(fixtures.begin(), fixtures.end());

    for (const fs::path& fixture : fixtures) {
        const std::string name = fixture.filename().string();
        const fs::path path = folder / fixture.filename();
        fs::copy_file(fixture, path, fs::copy_options::overwrite_existing);
        json before = seen(path, json::object({{"key", keys.at("key")}}));
        json opened_with = json::object({{"key", keys.at("key")}});
        if (before == json("key")) {
            before = seen(path, json::object({{"password", keys.at("password")}}));
            opened_with = json::object({{"password", keys.at("password")}});
        }
        if (before.is_string()) {
            continue;  // no key opens it (a file with none, or one made to be refused)
        }
        bool shared = false;
        {
            std::vector<std::uint8_t> held;
            jazmin::reader reader = open_fixture(path, opened_with, false, held);
            shared = !json::parse(reader.describe_json("access")).is_null();
        }
        if (!shared) {
            // Another key, then a password, then what opened it at first: the rows are those there were each time.
            const std::vector<json> turns = {json::object({{"key", new_key}}),
                                             json::object({{"password", "battery staple"}}), opened_with};
            for (const json& opens : turns) {
                const char* okey =
                    opens.contains("key") ? opens.at("key").get_ref<const std::string&>().c_str() : nullptr;
                const char* opw =
                    opens.contains("password") ? opens.at("password").get_ref<const std::string&>().c_str() : nullptr;
                const char* wkey =
                    opened_with.contains("key") ? opened_with.at("key").get_ref<const std::string&>().c_str() : nullptr;
                const char* wpw = opened_with.contains("password")
                                      ? opened_with.at("password").get_ref<const std::string&>().c_str()
                                      : nullptr;
                const char* rounds = opens.contains("password") ? "{\"kdfIterations\": 1000}" : nullptr;
                const json done = json::parse(jazmin::rotate_key(path.string().c_str(), wkey, wpw, okey, opw, rounds));
                if (!same(json::object({{"bytes", fs::file_size(path)}}), done)) {
                    std::fprintf(stderr, "new key [%s]: the answer is %s\n", name.c_str(), done.dump().c_str());
                    ++wrong;
                }
                if (!same(before, seen(path, opens))) {
                    std::fprintf(stderr, "new key [%s]: the rows are not those there were, with a new key/password\n",
                                 name.c_str());
                    ++wrong;
                }
                if (seen(path, opened_with) != json("key")) {
                    std::fprintf(stderr, "new key [%s]: what opened the file before still opens it\n", name.c_str());
                    ++wrong;
                }
                opened_with = opens;
            }
            ++rekeyed;
            continue;
        }
        // A shared file: a new owner key, and the access keys and tokens that go with it.
        const json grants = grants_of(path, keys.at("key").get<std::string>());
        json lasting = json::array();
        for (const json& g : grants) {
            if (!g.contains("expires") || parse_moment(g.at("expires").get<std::string>()) > now) {
                lasting.push_back(g);
            }
        }
        // What each person's key read, under its key id.
        std::map<std::string, std::pair<std::string, json>> read_by;
        for (const std::string& key : people) {
            const std::string kid = key_id(path, key);
            if (!kid.empty()) {
                read_by[kid] = {key, seen(path, json::object({{"key", key}}))};
            }
        }
        jazmin::secrets made;
        const std::string raw = jazmin::rotate_owner_key(path.string().c_str(),
                                                         keys.at("key").get<std::string>().c_str(), nullptr, made);
        for (const char* mark : {"jzk1-", "jza1-", "jzu1-"}) {
            if (raw.find(mark) != std::string::npos) {
                std::fprintf(stderr, "new owner key [%s]: a key or a token is in the answer\n", name.c_str());
                ++wrong;
                break;
            }
        }
        const json answer = json::parse(raw);
        const std::string owner = made.get(answer.at("ownerKey").get<std::string>().c_str()).str();
        json previous = json::array();
        json lasting_ids = json::array();
        for (const json& k : answer.at("accessKeys")) {
            previous.push_back(k.at("previous"));
        }
        for (const json& g : lasting) {
            lasting_ids.push_back(g.at("keyId"));
        }
        if (previous != lasting_ids) {
            std::fprintf(stderr, "new owner key [%s]: the keys are not those of the grants whose time has not passed\n",
                         name.c_str());
            ++wrong;
            continue;
        }
        if (!same(before, seen(path, json::object({{"key", owner}}))) ||
            seen(path, json::object({{"key", keys.at("key")}})) != json("key")) {
            std::fprintf(stderr, "new owner key [%s]: the new owner key does not read what the old did, or the old opens it\n",
                         name.c_str());
            ++wrong;
        }
        // The owner's list: each grant as it was, under its new key's id.
        std::map<std::string, std::string> ids;
        for (const json& k : answer.at("accessKeys")) {
            ids[k.at("previous").get<std::string>()] = k.at("keyId").get<std::string>();
        }
        json remapped = json::array();
        for (const json& g : lasting) {
            json copy = g;
            copy["keyId"] = ids.at(g.at("keyId").get<std::string>());
            remapped.push_back(copy);
        }
        if (!same(remapped, grants_of(path, owner))) {
            std::fprintf(stderr, "new owner key [%s]: a grant is not as it was\n", name.c_str());
            ++wrong;
        }
        for (const json& fresh : answer.at("accessKeys")) {
            const std::string prev = fresh.at("previous").get<std::string>();
            const json& grant = *std::find_if(lasting.begin(), lasting.end(), [&](const json& g) {
                return g.at("keyId").get<std::string>() == prev;
            });
            const bool meta_ok = fresh.value("label", json()) == grant.value("label", json()) &&
                                 fresh.at("mode") == grant.at("mode") &&
                                 fresh.value("expires", json()) == grant.value("expires", json());
            if (!meta_ok) {
                std::fprintf(stderr, "new owner key [%s]: a key's label, kind or time is not its grant's\n",
                             name.c_str());
                ++wrong;
            }
            if (fresh.contains("unlockToken") != (fresh.at("mode").get<std::string>() == "online")) {
                std::fprintf(stderr, "new owner key [%s]: an online key has no new token, or another key has one\n",
                             name.c_str());
                ++wrong;
            }
            if (read_by.find(prev) == read_by.end()) {
                continue;  // an online key, or one of no person of keys.json
            }
            const std::string old = read_by.at(prev).first;
            const json& read = read_by.at(prev).second;
            const std::string key = made.get(fresh.at("key").get<std::string>().c_str()).str();
            if (!same(read, seen(path, json::object({{"key", key}}))) ||
                same(read, seen(path, json::object({{"key", old}})))) {
                std::fprintf(stderr, "new owner key [%s]: a new access key does not read what the old did, or the old does\n",
                             name.c_str());
                ++wrong;
            }
            ++followed;
        }
        ++owners;
    }
    for (const auto& dirent : fs::directory_iterator(folder)) {
        if (dirent.path().extension() != ".jzm") {
            std::fprintf(stderr, "new keys: left beside the files: %s\n", dirent.path().filename().string().c_str());
            ++wrong;
        }
    }
    std::fprintf(stdout, "  rotate: %d files rekeyed, %d shared files given a new owner key, %d grants followed\n",
                 rekeyed, owners, followed);
    std::error_code ec;
    fs::remove_all(folder, ec);
    return {rekeyed + owners, wrong};
}

}  // namespace

int main(int argc, char** argv) {
    std::setvbuf(stdout, nullptr, _IONBF, 0);  // so progress survives an abort in a crashing level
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
        // every reading level of the suite
        levels = {"plain", "query", "encrypted", "shared", "merged", "files", "signed", "versions"};
    }

    int failures = 0;
    for (const std::string& level : levels) {
        if (level == "write" || level == "sequences" || level == "csv" || level == "compact" || level == "rotate") {
            const std::pair<int, int> result = level == "write"       ? write_level(level)
                                                : level == "sequences" ? sequences_level(level)
                                                : level == "csv"       ? csv_level(level)
                                                : level == "compact"   ? compact_level(level)
                                                                       : rotate_level(level);
            std::fprintf(stdout, "level %s: %d of %d cases pass\n", level.c_str(), result.first - result.second,
                         result.first);
            failures += result.second;
            continue;
        }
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
                        why = failure(test_case, g_spec / "fixtures" / fixture, i % 2 == 1);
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
