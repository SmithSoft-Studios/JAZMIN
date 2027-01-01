// JAZMIN for C++: a header-only layer over the C interface (jazmin.h), with RAII and C++ errors.
// https://jazmin.smithsoft.co.za/    MIT license
//
// This header has no C++ code that knows the file format: the Rust core does the work, through the C interface, so C++
// reads and writes exactly what the other libraries do and passes the same conformance suite. It depends on nothing but
// the C++ standard library and the C library (jazmin.h). See docs/design/cpp.md.
//
// This header is the reading and writing surface of the C++ binding. Rows pass as Arrow IPC bytes; Arrow C++ itself is
// not needed here, and the optional jazmin_arrow.hpp adds helpers for programs that have it (docs/design/cpp.md).
//
// Errors are C++ exceptions by default (jazmin::error and a class per kind). Define JAZMIN_NO_EXCEPTIONS before
// including this header (as -fno-exceptions builds must) to drop the throwing forms and keep only the error_info&
// overloads, which report failure through a last argument and never throw.

#ifndef JAZMIN_HPP
#define JAZMIN_HPP

#include <jazmin.h>

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <string>
#include <system_error>
#include <utility>
#include <vector>

#if !defined(JAZMIN_NO_EXCEPTIONS)
#include <stdexcept>
#endif

#if defined(__cpp_lib_string_view) && __cpp_lib_string_view >= 201606L
#include <string_view>
#define JAZMIN_HAS_STRING_VIEW 1
#endif

// The interface version this header was written for. The C library that runs is checked against it, at compile time
// here and once at run time on the first open (jazmin::detail::check_abi).
#ifndef JAZMIN_HPP_ABI
#define JAZMIN_HPP_ABI 1
#endif
static_assert(JAZMIN_ABI_VERSION == JAZMIN_HPP_ABI,
              "jazmin.hpp was written for a different JAZMIN_ABI_VERSION of jazmin.h");

namespace jazmin {

// What went wrong, as the C interface's statuses (jazmin.h). ok is success.
enum class kind : std::int32_t {
    ok = JAZMIN_OK,
    format = JAZMIN_FORMAT,
    key = JAZMIN_KEY,
    unlock_required = JAZMIN_UNLOCK_REQUIRED,
    access_expired = JAZMIN_ACCESS_EXPIRED,
    file_locked = JAZMIN_FILE_LOCKED,
    validation = JAZMIN_VALIDATION,
    unsupported = JAZMIN_UNSUPPORTED,
    io = JAZMIN_IO,
    internal = JAZMIN_INTERNAL,
};

// A failure: its kind and its message, for the error_info& overloads. Empty (kind::ok) means no error.
class error_info {
public:
    error_info() = default;

    kind code() const noexcept { return kind_; }
    const std::string& message() const noexcept { return message_; }
    bool failed() const noexcept { return kind_ != kind::ok; }
    explicit operator bool() const noexcept { return failed(); }

    void clear() noexcept {
        kind_ = kind::ok;
        message_.clear();
    }
    void assign(kind k, std::string message) {
        kind_ = k;
        message_ = std::move(message);
    }

private:
    kind kind_ = kind::ok;
    std::string message_;
};

// A std::error_category for JAZMIN kinds, so a kind becomes a std::error_code (decision 3).
inline const std::error_category& error_category() noexcept {
    static const struct category_impl : std::error_category {
        const char* name() const noexcept override { return "jazmin"; }
        std::string message(int value) const override {
            switch (static_cast<kind>(value)) {
                case kind::ok: return "ok";
                case kind::format: return "format";
                case kind::key: return "key";
                case kind::unlock_required: return "unlock required";
                case kind::access_expired: return "access expired";
                case kind::file_locked: return "file locked";
                case kind::validation: return "validation";
                case kind::unsupported: return "unsupported";
                case kind::io: return "io";
                case kind::internal: return "internal";
            }
            return "unknown";
        }
    } instance;
    return instance;
}

inline std::error_code make_error_code(kind k) noexcept {
    return {static_cast<int>(k), error_category()};
}

#if !defined(JAZMIN_NO_EXCEPTIONS)
// The base of every JAZMIN exception: carries the kind and the message the C library gave.
class error : public std::runtime_error {
public:
    error(kind k, const std::string& message) : std::runtime_error(message), kind_(k) {}
    kind code() const noexcept { return kind_; }
    std::error_code error_code() const noexcept { return make_error_code(kind_); }

private:
    kind kind_;
};

// One class per kind, mapped from the C statuses as Java maps them (docs/design/cpp.md, decision 3).
class format_error : public error {
public:
    explicit format_error(const std::string& m) : error(kind::format, m) {}
};
class key_error : public error {
public:
    explicit key_error(const std::string& m) : error(kind::key, m) {}

protected:
    key_error(kind k, const std::string& m) : error(k, m) {}
};
class unlock_required_error : public key_error {
public:
    explicit unlock_required_error(const std::string& m) : key_error(kind::unlock_required, m) {}
};
class access_expired_error : public key_error {
public:
    explicit access_expired_error(const std::string& m) : key_error(kind::access_expired, m) {}
};
class file_locked_error : public key_error {
public:
    explicit file_locked_error(const std::string& m) : key_error(kind::file_locked, m) {}
};
class validation_error : public error {
public:
    explicit validation_error(const std::string& m) : error(kind::validation, m) {}
};
class unsupported_error : public error {
public:
    explicit unsupported_error(const std::string& m) : error(kind::unsupported, m) {}
};
class io_error : public error {
public:
    explicit io_error(const std::string& m) : error(kind::io, m) {}
};
#endif  // !JAZMIN_NO_EXCEPTIONS

namespace detail {

#if !defined(JAZMIN_NO_EXCEPTIONS)
// Throws the class that matches a failure's kind.
[[noreturn]] inline void raise(const error_info& e) {
    const std::string& m = e.message();
    switch (e.code()) {
        case kind::format: throw format_error(m);
        case kind::key: throw key_error(m);
        case kind::unlock_required: throw unlock_required_error(m);
        case kind::access_expired: throw access_expired_error(m);
        case kind::file_locked: throw file_locked_error(m);
        case kind::validation: throw validation_error(m);
        case kind::unsupported: throw unsupported_error(m);
        case kind::io: throw io_error(m);
        case kind::ok:
        case kind::internal:
        default: throw error(e.code() == kind::ok ? kind::internal : e.code(), m);
    }
}

// Runs a block that fills an error_info and throws on failure; returns what the block returned.
template <class Fn>
auto checked(Fn&& fn) -> decltype(fn(std::declval<error_info&>())) {
    error_info e;
    auto result = fn(e);
    if (e) {
        raise(e);
    }
    return result;
}

// The void form.
template <class Fn>
void checked_void(Fn&& fn) {
    error_info e;
    fn(e);
    if (e) {
        raise(e);
    }
}
#endif  // !JAZMIN_NO_EXCEPTIONS

// Turns a non-OK status and the C error it set into an error_info, freeing the C error. Returns true on OK.
inline bool take_status(jazmin_status status, jazmin_error* c_error, error_info& out) {
    if (status == JAZMIN_OK) {
        out.clear();
        return true;
    }
    const char* message = jazmin_error_message(c_error);
    out.assign(static_cast<kind>(status), message != nullptr ? std::string(message) : std::string());
    jazmin_error_free(c_error);
    return false;
}

// A small JSON text writer, for options only (decision 5): the header builds the JSON the C interface takes, so a
// caller never writes a member name by hand and a secret cannot reach the text by mistake. Filters and export shapes
// are JSON text the caller gives, added with raw().
class json_writer {
public:
    json_writer& begin_object() {
        sep();
        out_.push_back('{');
        first_ = true;
        return *this;
    }
    json_writer& end_object() {
        out_.push_back('}');
        first_ = false;
        return *this;
    }
    json_writer& begin_array() {
        sep();
        out_.push_back('[');
        first_ = true;
        return *this;
    }
    json_writer& end_array() {
        out_.push_back(']');
        first_ = false;
        return *this;
    }
    json_writer& key(const char* name) {
        sep();
        string_value(name);
        out_.push_back(':');
        first_ = true;  // the value is the first thing after the colon
        return *this;
    }
    json_writer& string(const std::string& value) {
        sep();
        string_value(value.c_str());
        return *this;
    }
    json_writer& boolean(bool value) {
        sep();
        out_ += value ? "true" : "false";
        return *this;
    }
    json_writer& number(std::int64_t value) {
        sep();
        out_ += std::to_string(value);
        return *this;
    }
    json_writer& number_u(std::uint64_t value) {
        sep();
        out_ += std::to_string(value);
        return *this;
    }
    // Raw JSON text (a filter or a shape), inserted as-is.
    json_writer& raw(const std::string& json) {
        sep();
        out_ += json;
        return *this;
    }
    bool empty() const { return out_.empty(); }
    const std::string& str() const { return out_; }

private:
    void sep() {
        if (!first_ && !out_.empty()) {
            char last = out_.back();
            if (last != '{' && last != '[' && last != ':') {
                out_.push_back(',');
            }
        }
        first_ = false;
    }
    void string_value(const char* s) {
        out_.push_back('"');
        for (const char* p = s; *p != '\0'; ++p) {
            unsigned char c = static_cast<unsigned char>(*p);
            switch (c) {
                case '"': out_ += "\\\""; break;
                case '\\': out_ += "\\\\"; break;
                case '\b': out_ += "\\b"; break;
                case '\f': out_ += "\\f"; break;
                case '\n': out_ += "\\n"; break;
                case '\r': out_ += "\\r"; break;
                case '\t': out_ += "\\t"; break;
                default:
                    if (c < 0x20) {
                        static const char* hex = "0123456789abcdef";
                        out_ += "\\u00";
                        out_.push_back(hex[(c >> 4) & 0xF]);
                        out_.push_back(hex[c & 0xF]);
                    } else {
                        out_.push_back(static_cast<char>(c));
                    }
            }
        }
        out_.push_back('"');
    }

    std::string out_;
    bool first_ = true;
};

}  // namespace detail

// The library's version, such as "0.1.0".
inline std::string version() { return std::string(jazmin_version()); }

// The JAZMIN_ABI_VERSION of the C library that runs (which may differ from the one this header was built against).
inline std::uint32_t abi_version() noexcept { return jazmin_abi_version(); }

namespace detail {
// Checks, once, that the running C library's ABI is the one this header was built for. Fills err on a mismatch.
inline void check_abi(error_info& err) {
    static const bool ok = [] { return jazmin_abi_version() == static_cast<std::uint32_t>(JAZMIN_HPP_ABI); }();
    if (!ok) {
        err.assign(kind::unsupported,
                   "the JAZMIN C library is interface version " + std::to_string(jazmin_abi_version()) +
                       ", but this program was built for version " + std::to_string(JAZMIN_HPP_ABI));
    } else {
        err.clear();
    }
}
}  // namespace detail

// A secret (a key, a password or a token): its bytes are overwritten with zeros when it is destroyed. It has no
// conversion to text and no operator<<, so it does not reach a log or a JSON by mistake. It goes to the C interface as
// a parameter of its own, never in JSON.
class secret {
public:
    secret() = default;
    secret(const char* value) : bytes_(value != nullptr ? value : "") {}  // NOLINT: implicit is convenient here
    secret(const std::string& value) : bytes_(value) {}
#if defined(JAZMIN_HAS_STRING_VIEW)
    secret(std::string_view value) : bytes_(value) {}
#endif
    secret(const secret& other) : bytes_(other.bytes_) {}
    secret(secret&& other) noexcept : bytes_(std::move(other.bytes_)) { other.wipe(); }
    secret& operator=(const secret& other) {
        if (this != &other) {
            wipe();
            bytes_ = other.bytes_;
        }
        return *this;
    }
    secret& operator=(secret&& other) noexcept {
        if (this != &other) {
            wipe();
            bytes_ = std::move(other.bytes_);
            other.wipe();
        }
        return *this;
    }
    ~secret() { wipe(); }

    bool empty() const noexcept { return bytes_.empty(); }

    // For the header's own use: the bytes as a C string, to pass to the C interface. Not for printing.
    const char* c_str() const noexcept { return bytes_.c_str(); }

private:
    void wipe() noexcept {
        if (!bytes_.empty()) {
            volatile char* p = const_cast<volatile char*>(bytes_.data());
            for (std::size_t i = 0; i < bytes_.size(); ++i) {
                p[i] = 0;
            }
        }
        bytes_.clear();
    }

    std::string bytes_;
};

// Bytes the C library gave (an Arrow IPC stream piece, a stored file's bytes): freed when the buffer is destroyed.
// Move-only. data()/size() are the bytes; str() copies them to a std::string; a zero byte follows them, which size()
// does not count.
class buffer {
public:
    buffer() { raw_ = jazmin_buffer{nullptr, 0, nullptr}; }
    explicit buffer(jazmin_buffer raw) : raw_(raw) {}
    buffer(const buffer&) = delete;
    buffer& operator=(const buffer&) = delete;
    buffer(buffer&& other) noexcept : raw_(other.raw_) { other.raw_ = jazmin_buffer{nullptr, 0, nullptr}; }
    buffer& operator=(buffer&& other) noexcept {
        if (this != &other) {
            free();
            raw_ = other.raw_;
            other.raw_ = jazmin_buffer{nullptr, 0, nullptr};
        }
        return *this;
    }
    ~buffer() { free(); }

    const std::uint8_t* data() const noexcept { return raw_.data; }
    std::size_t size() const noexcept { return raw_.len; }
    bool empty() const noexcept { return raw_.len == 0; }

    std::string str() const {
        return raw_.data != nullptr ? std::string(reinterpret_cast<const char*>(raw_.data), raw_.len) : std::string();
    }
    std::vector<std::uint8_t> bytes() const {
        return raw_.data != nullptr ? std::vector<std::uint8_t>(raw_.data, raw_.data + raw_.len)
                                    : std::vector<std::uint8_t>();
    }

    // For passing on to the C interface (jazmin_buffer by value), still owned here.
    const jazmin_buffer& raw() const noexcept { return raw_; }

private:
    void free() noexcept {
        if (raw_.owner != nullptr || raw_.data != nullptr) {
            jazmin_buffer_free(&raw_);
        }
    }
    jazmin_buffer raw_;
};

namespace detail {
// A fresh, empty jazmin_buffer for an out parameter.
inline jazmin_buffer empty_buffer() { return jazmin_buffer{nullptr, 0, nullptr}; }
}  // namespace detail

// How to open a file. key/password/unlock_token are secrets, passed to C on their own, never in JSON. now is the time a
// key that expires is checked against (milliseconds since 1970); no_access_state() keeps no record of the key's last
// use (what the conformance suite and a read-only server want).
class open_options {
public:
    open_options& key(secret value) {
        key_ = std::move(value);
        has_key_ = true;
        return *this;
    }
    open_options& password(secret value) {
        password_ = std::move(value);
        has_password_ = true;
        return *this;
    }
    open_options& unlock_token(secret value) {
        unlock_token_ = std::move(value);
        has_unlock_token_ = true;
        return *this;
    }
    open_options& now(std::int64_t milliseconds) {
        now_ = milliseconds;
        has_now_ = true;
        return *this;
    }
    open_options& no_access_state() {
        no_access_state_ = true;
        return *this;
    }
    // Open the file as of an earlier version (spec 11.3): 0 is the full write, k the file after k appends (see
    // reader::versions_json). A version past the newest is a validation error.
    open_options& as_of(std::uint64_t version) {
        as_of_ = version;
        has_as_of_ = true;
        return *this;
    }

    // The JSON of the time-and-folder options (never a secret), or an empty string for none.
    std::string options_json() const {
        if (!has_now_ && !no_access_state_ && !has_as_of_) {
            return std::string();
        }
        detail::json_writer w;
        w.begin_object();
        if (has_now_) {
            w.key("now").number(now_);
        }
        if (no_access_state_) {
            w.key("accessState").boolean(false);
        }
        if (has_as_of_) {
            w.key("asOf").number(static_cast<std::int64_t>(as_of_));
        }
        w.end_object();
        return w.str();
    }

    const char* key_c() const { return has_key_ ? key_.c_str() : nullptr; }
    const char* password_c() const { return has_password_ ? password_.c_str() : nullptr; }
    const char* unlock_token_c() const { return has_unlock_token_ ? unlock_token_.c_str() : nullptr; }

private:
    secret key_;
    secret password_;
    secret unlock_token_;
    std::int64_t now_ = 0;
    std::uint64_t as_of_ = 0;
    bool has_key_ = false;
    bool has_password_ = false;
    bool has_unlock_token_ = false;
    bool has_now_ = false;
    bool no_access_state_ = false;
    bool has_as_of_ = false;
};

// A query: which rows and columns to read. The filter is JAZMIN's filter language as JSON text, the same text in every
// library. masked_as_one() gives each masked column as one column (as viewers show it), with reveal() saying which
// unlocked columns give their values.
class query {
public:
    query& table(std::string name) {
        table_ = std::move(name);
        has_table_ = true;
        return *this;
    }
    query& filter(std::string filter_json) {
        filter_ = std::move(filter_json);
        has_filter_ = true;
        return *this;
    }
    query& select(std::vector<std::string> columns) {
        select_ = std::move(columns);
        has_select_ = true;
        return *this;
    }
    query& offset(std::int64_t value) {
        offset_ = value;
        has_offset_ = true;
        return *this;
    }
    query& limit(std::int64_t value) {
        limit_ = value;
        has_limit_ = true;
        return *this;
    }
    query& reverse(bool value = true) {
        reverse_ = value;
        has_reverse_ = true;
        return *this;
    }
    query& masked_as_one(bool value = true) {
        masked_as_one_ = value;
        return *this;
    }
    query& reveal_all(bool value = true) {
        reveal_mode_ = value ? reveal_mode::all_true : reveal_mode::all_false;
        return *this;
    }
    query& reveal(std::vector<std::string> columns) {
        reveal_columns_ = std::move(columns);
        reveal_mode_ = reveal_mode::columns;
        return *this;
    }

    bool has_table() const { return has_table_; }
    const std::string& table_name() const { return table_; }

    // The query JSON jazmin_query takes (with masked/reveal), or an empty string for "every row and column".
    std::string query_json() const { return build(true); }

    // The query JSON jazmin_export_csv takes: as query_json but without masked/reveal, which are CSV options there.
    std::string csv_query_json() const { return build(false); }

    // Just the filter object as JSON text (what jazmin_count takes), or an empty string for "every row".
    std::string query_filter_json() const { return has_filter_ ? filter_ : std::string(); }

private:
    enum class reveal_mode { none, all_true, all_false, columns };

    std::string build(bool include_masked) const {
        bool masked = include_masked && (masked_as_one_ || reveal_mode_ != reveal_mode::none);
        if (!has_filter_ && !has_select_ && !has_offset_ && !has_limit_ && !has_reverse_ && !masked) {
            return std::string();
        }
        detail::json_writer w;
        w.begin_object();
        if (has_filter_) {
            w.key("filter").raw(filter_);
        }
        if (has_select_) {
            w.key("select").begin_array();
            for (const std::string& c : select_) {
                w.string(c);
            }
            w.end_array();
        }
        if (has_offset_) {
            w.key("offset").number(offset_);
        }
        if (has_limit_) {
            w.key("limit").number(limit_);
        }
        if (has_reverse_) {
            w.key("reverse").boolean(reverse_);
        }
        if (masked && masked_as_one_) {
            w.key("masked").string("merge");
            write_reveal(w);
        }
        w.end_object();
        return w.str();
    }
    void write_reveal(detail::json_writer& w) const {
        switch (reveal_mode_) {
            case reveal_mode::none: break;
            case reveal_mode::all_true: w.key("reveal").boolean(true); break;
            case reveal_mode::all_false: w.key("reveal").boolean(false); break;
            case reveal_mode::columns:
                w.key("reveal").begin_array();
                for (const std::string& c : reveal_columns_) {
                    w.string(c);
                }
                w.end_array();
                break;
        }
    }

    std::string table_;
    std::string filter_;
    std::vector<std::string> select_;
    std::vector<std::string> reveal_columns_;
    std::int64_t offset_ = 0;
    std::int64_t limit_ = 0;
    reveal_mode reveal_mode_ = reveal_mode::none;
    bool reverse_ = false;
    bool masked_as_one_ = false;
    bool has_table_ = false;
    bool has_filter_ = false;
    bool has_select_ = false;
    bool has_offset_ = false;
    bool has_limit_ = false;
    bool has_reverse_ = false;
};

// Options for export_csv: the delimiter and newline, and how masked columns are written.
class csv_options {
public:
    // The delimiter, as one character (which may be several bytes in UTF-8). A value that is not one character is kept
    // and passed on, so the library reports it (it is a validation error).
    csv_options& delimiter(std::string value) {
        delimiter_ = std::move(value);
        has_delimiter_ = true;
        return *this;
    }
    csv_options& delimiter(char value) { return delimiter(std::string(1, value)); }
    csv_options& newline(std::string value) {
        newline_ = std::move(value);
        has_newline_ = true;
        return *this;
    }
    csv_options& masked_as_stored(bool value = true) {
        masked_raw_ = value;
        return *this;
    }
    csv_options& reveal_masked(bool value) {
        has_reveal_ = true;
        reveal_ = value;
        return *this;
    }

    std::string options_json() const {
        if (!has_delimiter_ && !has_newline_ && !masked_raw_ && !has_reveal_) {
            return std::string();
        }
        detail::json_writer w;
        w.begin_object();
        if (has_delimiter_) {
            w.key("delimiter").string(delimiter_);
        }
        if (has_newline_) {
            w.key("newline").string(newline_);
        }
        if (masked_raw_) {
            w.key("masked").string("raw");
        }
        if (has_reveal_) {
            w.key("reveal").boolean(reveal_);
        }
        w.end_object();
        return w.str();
    }

private:
    std::string newline_;
    std::string delimiter_ = ",";
    bool has_delimiter_ = false;
    bool has_newline_ = false;
    bool masked_raw_ = false;
    bool has_reveal_ = false;
    bool reveal_ = true;
};

// Options for export: the table, a filter, the format (json or xml) and its look.
class export_options {
public:
    export_options& table(std::string name) {
        table_ = std::move(name);
        has_table_ = true;
        return *this;
    }
    export_options& filter(std::string filter_json) {
        filter_ = std::move(filter_json);
        has_filter_ = true;
        return *this;
    }
    export_options& as_xml(bool value = true) {
        xml_ = value;
        has_format_ = true;
        return *this;
    }
    export_options& pretty(bool value = true) {
        pretty_ = value;
        has_pretty_ = true;
        return *this;
    }
    export_options& root(std::string name) {
        root_ = std::move(name);
        has_root_ = true;
        return *this;
    }

    bool has_table() const { return has_table_; }
    const std::string& table_name() const { return table_; }

    std::string options_json() const {
        if (!has_filter_ && !has_format_ && !has_pretty_ && !has_root_) {
            return std::string();
        }
        detail::json_writer w;
        w.begin_object();
        if (has_filter_) {
            w.key("filter").raw(filter_);
        }
        if (has_format_) {
            w.key("format").string(xml_ ? "xml" : "json");
        }
        if (has_pretty_) {
            w.key("pretty").boolean(pretty_);
        }
        if (has_root_) {
            w.key("root").string(root_);
        }
        w.end_object();
        return w.str();
    }

private:
    std::string table_;
    std::string filter_;
    std::string root_;
    bool xml_ = false;
    bool pretty_ = false;
    bool has_table_ = false;
    bool has_filter_ = false;
    bool has_format_ = false;
    bool has_pretty_ = false;
    bool has_root_ = false;
};

// A stream of query rows (an Arrow IPC stream) or CSV text, read a piece at a time with next(). Move-only; freed when
// destroyed. It goes on working after its reader is destroyed, as in C.
class stream {
public:
    stream() = default;
    explicit stream(jazmin_stream* handle) : handle_(handle) {}
    stream(const stream&) = delete;
    stream& operator=(const stream&) = delete;
    stream(stream&& other) noexcept : handle_(other.handle_) { other.handle_ = nullptr; }
    stream& operator=(stream&& other) noexcept {
        if (this != &other) {
            close();
            handle_ = other.handle_;
            other.handle_ = nullptr;
        }
        return *this;
    }
    ~stream() { close(); }

    void close() noexcept {
        if (handle_ != nullptr) {
            jazmin_stream_free(handle_);
            handle_ = nullptr;
        }
    }
    bool is_closed() const noexcept { return handle_ == nullptr; }

    // The next piece: the Arrow IPC schema, then a batch each time, then the end (an empty buffer). After the end, each
    // call gives an empty buffer. The pieces one after another are a whole Arrow IPC stream.
    buffer next(error_info& err) noexcept {
        if (handle_ == nullptr) {
            err.assign(kind::validation, "the stream is closed");
            return buffer();
        }
        jazmin_buffer out = detail::empty_buffer();
        jazmin_error* c_error = nullptr;
        jazmin_status status = jazmin_stream_next(handle_, &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return buffer();
        }
        return buffer(out);
    }

    // Reads the whole stream into one byte vector (the schema and every batch; the end mark is left out). Useful for a
    // query whose rows fit in memory, as the conformance suite reads them.
    std::vector<std::uint8_t> read_all(error_info& err) {
        std::vector<std::uint8_t> all;
        for (;;) {
            buffer piece = next(err);
            if (err) {
                return all;
            }
            if (piece.empty()) {
                return all;
            }
            all.insert(all.end(), piece.data(), piece.data() + piece.size());
        }
    }

#if !defined(JAZMIN_NO_EXCEPTIONS)
    buffer next() { return detail::checked([&](error_info& e) { return next(e); }); }
    std::vector<std::uint8_t> read_all() {
        return detail::checked([&](error_info& e) { return read_all(e); });
    }
#endif

private:
    jazmin_stream* handle_ = nullptr;
};

// A stored file streamed block by block with next() (jazmin_file_stream). Move-only; freed when destroyed.
class file_stream {
public:
    file_stream() = default;
    explicit file_stream(jazmin_file_stream* handle) : handle_(handle) {}
    file_stream(const file_stream&) = delete;
    file_stream& operator=(const file_stream&) = delete;
    file_stream(file_stream&& other) noexcept : handle_(other.handle_) { other.handle_ = nullptr; }
    file_stream& operator=(file_stream&& other) noexcept {
        if (this != &other) {
            close();
            handle_ = other.handle_;
            other.handle_ = nullptr;
        }
        return *this;
    }
    ~file_stream() { close(); }

    void close() noexcept {
        if (handle_ != nullptr) {
            jazmin_file_free(handle_);
            handle_ = nullptr;
        }
    }
    bool is_closed() const noexcept { return handle_ == nullptr; }

    // The next block; an empty buffer at the end. The file's SHA-256 is checked on the last block.
    buffer next(error_info& err) noexcept {
        if (handle_ == nullptr) {
            err.assign(kind::validation, "the file stream is closed");
            return buffer();
        }
        jazmin_buffer out = detail::empty_buffer();
        jazmin_error* c_error = nullptr;
        jazmin_status status = jazmin_file_next(handle_, &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return buffer();
        }
        return buffer(out);
    }

#if !defined(JAZMIN_NO_EXCEPTIONS)
    buffer next() { return detail::checked([&](error_info& e) { return next(e); }); }
#endif

private:
    jazmin_file_stream* handle_ = nullptr;
};

// An open JAZMIN file: what it says of itself, its rows, its stored files. Get one from jazmin::open. Several threads
// may use one const reader at once; close() frees sooner. A reader leased from a reader_cache is a borrowed view that
// does not free the file.
class reader {
public:
    reader() = default;
    explicit reader(jazmin_reader* handle, bool owned = true) : handle_(handle), owned_(owned) {}
    reader(const reader&) = delete;
    reader& operator=(const reader&) = delete;
    reader(reader&& other) noexcept : handle_(other.handle_), owned_(other.owned_) {
        other.handle_ = nullptr;
        other.owned_ = false;
    }
    reader& operator=(reader&& other) noexcept {
        if (this != &other) {
            close();
            handle_ = other.handle_;
            owned_ = other.owned_;
            other.handle_ = nullptr;
            other.owned_ = false;
        }
        return *this;
    }
    ~reader() { close(); }

    void close() noexcept {
        if (handle_ != nullptr && owned_) {
            jazmin_reader_free(handle_);
        }
        handle_ = nullptr;
    }
    bool is_closed() const noexcept { return handle_ == nullptr; }

    // The handle, for passing to the C interface. Null for a closed reader.
    const jazmin_reader* c_handle() const noexcept { return handle_; }

    // --- error_info& overloads (never throw) -------------------------------------------------------------------

    std::string describe_json(const char* what, error_info& err) noexcept {
        return text_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_describe(handle_, what, out, e);
        });
    }

    // The file's versions, newest first (spec 11.3), as a JSON array: each {"version", "writtenAt", "note" (null when
    // none), "rows": [{"table", "rows"}]}. The same JSON every binding returns. Open an earlier version with
    // open_options::as_of. An access-controlled file needs the owner key.
    std::string versions_json(error_info& err) noexcept {
        return text_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_versions(handle_, out, e);
        });
    }

    std::uint64_t count(error_info& err) noexcept { return count(nullptr, nullptr, err); }
    std::uint64_t count(const jazmin::query& q, error_info& err) noexcept {
        std::string filter = q.query_filter_json();
        return count(q.has_table() ? q.table_name().c_str() : nullptr, filter.empty() ? nullptr : filter.c_str(), err);
    }

    stream query(const jazmin::query& q, error_info& err) noexcept {
        if (!valid(err)) {
            return stream();
        }
        std::string json = q.query_json();
        jazmin_stream* out = nullptr;
        jazmin_error* c_error = nullptr;
        jazmin_status status = jazmin_query(handle_, q.has_table() ? q.table_name().c_str() : nullptr,
                                            json.empty() ? nullptr : json.c_str(), &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return stream();
        }
        return stream(out);
    }

    stream export_csv(const jazmin::query& q, const csv_options& options, error_info& err) noexcept {
        if (!valid(err)) {
            return stream();
        }
        std::string json = q.csv_query_json();
        std::string opts = options.options_json();
        jazmin_stream* out = nullptr;
        jazmin_error* c_error = nullptr;
        jazmin_status status =
            jazmin_export_csv(handle_, q.has_table() ? q.table_name().c_str() : nullptr,
                              json.empty() ? nullptr : json.c_str(), opts.empty() ? nullptr : opts.c_str(), &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return stream();
        }
        return stream(out);
    }

    buffer get_row(const char* table, std::uint64_t row, error_info& err) noexcept {
        return buffer_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_get_row(handle_, table, row, out, e);
        });
    }
    buffer get_rows(const char* table, std::uint64_t start, std::uint64_t count_rows, error_info& err) noexcept {
        return buffer_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_get_rows(handle_, table, start, count_rows, out, e);
        });
    }

    std::string export_shape(const char* table, const std::string& shape_json, const export_options& options,
                             error_info& err) noexcept {
        std::string opts = options.options_json();
        return text_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_export(handle_, table, shape_json.c_str(), opts.empty() ? nullptr : opts.c_str(), out, e);
        });
    }

    std::string shape_schema(const std::string& shape_json, error_info& err) noexcept {
        return text_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_shape_schema(handle_, shape_json.c_str(), out, e);
        });
    }
    std::string json_schema(const char* table, error_info& err) noexcept {
        return text_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_json_schema(handle_, table, out, e);
        });
    }
    std::string saved_shape_schema(const char* name, error_info& err) noexcept {
        return text_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_saved_shape_schema(handle_, name, out, e);
        });
    }

    buffer read_file(const char* path, std::uint64_t start, std::uint64_t end, error_info& err) noexcept {
        return buffer_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_read_file(handle_, path, start, end, out, e);
        });
    }

    // A change file (spec 7.9) the holder of this reader's key wants applied, for the owner to apply with
    // apply_changes. changes_json has optional update/add/delete; key or password seals it (both null for a file with
    // neither, and for a shared file opened with an access key). Returns the change file's bytes.
    buffer write_changes(const char* changes_json, const char* key, const char* password, error_info& err) noexcept {
        return buffer_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_write_changes(handle_, changes_json, key, password, out, e);
        });
    }

    file_stream open_file(const char* path, error_info& err) noexcept {
        if (!valid(err)) {
            return file_stream();
        }
        jazmin_file_stream* out = nullptr;
        jazmin_error* c_error = nullptr;
        jazmin_status status = jazmin_open_file(handle_, path, &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return file_stream();
        }
        return file_stream(out);
    }

    void unlock(const char* lock, const secret& password, const secret& unlock_token, error_info& err) noexcept {
        if (!valid(err)) {
            return;
        }
        jazmin_error* c_error = nullptr;
        jazmin_status status = jazmin_unlock(handle_, lock, password.empty() ? nullptr : password.c_str(),
                                             unlock_token.empty() ? nullptr : unlock_token.c_str(), &c_error);
        detail::take_status(status, c_error, err);
    }

    std::string verify(bool quick, error_info& err) noexcept {
        return text_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return quick ? jazmin_verify_quick(handle_, out, e) : jazmin_verify(handle_, out, e);
        });
    }
    std::string check_links(std::uint64_t limit, error_info& err) noexcept {
        return text_out(err, [&](jazmin_buffer* out, jazmin_error** e) {
            return jazmin_check_links(handle_, limit, out, e);
        });
    }

    bool changed(error_info& err) noexcept {
        if (!valid(err)) {
            return false;
        }
        std::uint8_t out = 0;
        jazmin_error* c_error = nullptr;
        jazmin_status status = jazmin_reader_changed(handle_, &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return false;
        }
        return out != 0;
    }

    // A reader of the file's new version if there is one; a closed reader (is_closed()) when nothing changed.
    reader refresh(error_info& err) noexcept {
        if (!valid(err)) {
            return reader();
        }
        jazmin_reader* out = nullptr;
        jazmin_error* c_error = nullptr;
        jazmin_status status = jazmin_reader_refresh(handle_, &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return reader();
        }
        return reader(out, true);  // out is NULL when nothing changed: a closed reader
    }

    // --- throwing forms ----------------------------------------------------------------------------------------
#if !defined(JAZMIN_NO_EXCEPTIONS)
    std::string describe_json(const char* what) {
        return detail::checked([&](error_info& e) { return describe_json(what, e); });
    }
    std::string versions_json() {
        return detail::checked([&](error_info& e) { return versions_json(e); });
    }
    std::uint64_t count() { return detail::checked([&](error_info& e) { return count(e); }); }
    std::uint64_t count(const jazmin::query& q) {
        return detail::checked([&](error_info& e) { return count(q, e); });
    }
    stream query(const jazmin::query& q) {
        return detail::checked([&](error_info& e) { return query(q, e); });
    }
    stream export_csv(const jazmin::query& q, const csv_options& options = csv_options()) {
        return detail::checked([&](error_info& e) { return export_csv(q, options, e); });
    }
    buffer get_row(const char* table, std::uint64_t row) {
        return detail::checked([&](error_info& e) { return get_row(table, row, e); });
    }
    buffer get_rows(const char* table, std::uint64_t start, std::uint64_t count_rows) {
        return detail::checked([&](error_info& e) { return get_rows(table, start, count_rows, e); });
    }
    std::string export_shape(const char* table, const std::string& shape_json,
                             const export_options& options = export_options()) {
        return detail::checked([&](error_info& e) { return export_shape(table, shape_json, options, e); });
    }
    std::string shape_schema(const std::string& shape_json) {
        return detail::checked([&](error_info& e) { return shape_schema(shape_json, e); });
    }
    std::string json_schema(const char* table) {
        return detail::checked([&](error_info& e) { return json_schema(table, e); });
    }
    std::string saved_shape_schema(const char* name) {
        return detail::checked([&](error_info& e) { return saved_shape_schema(name, e); });
    }
    buffer read_file(const char* path, std::uint64_t start = 0, std::uint64_t end = UINT64_MAX) {
        return detail::checked([&](error_info& e) { return read_file(path, start, end, e); });
    }
    buffer write_changes(const char* changes_json, const char* key = nullptr, const char* password = nullptr) {
        return detail::checked([&](error_info& e) { return write_changes(changes_json, key, password, e); });
    }
    file_stream open_file(const char* path) {
        return detail::checked([&](error_info& e) { return open_file(path, e); });
    }
    void unlock(const char* lock, const secret& password = secret(), const secret& unlock_token = secret()) {
        detail::checked_void([&](error_info& e) { unlock(lock, password, unlock_token, e); });
    }
    std::string verify(bool quick = false) {
        return detail::checked([&](error_info& e) { return verify(quick, e); });
    }
    std::string check_links(std::uint64_t limit) {
        return detail::checked([&](error_info& e) { return check_links(limit, e); });
    }
    bool changed() { return detail::checked([&](error_info& e) { return changed(e); }); }
    reader refresh() { return detail::checked([&](error_info& e) { return refresh(e); }); }
#endif  // !JAZMIN_NO_EXCEPTIONS

private:
    bool valid(error_info& err) noexcept {
        if (handle_ == nullptr) {
            err.assign(kind::validation, "the reader is closed");
            return false;
        }
        return true;
    }

    std::uint64_t count(const char* table, const char* filter, error_info& err) noexcept {
        if (!valid(err)) {
            return 0;
        }
        std::uint64_t out = 0;
        jazmin_error* c_error = nullptr;
        jazmin_status status = jazmin_count(handle_, table, filter, &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return 0;
        }
        return out;
    }

    template <class Call>
    std::string text_out(error_info& err, Call&& call) noexcept {
        if (!valid(err)) {
            return std::string();
        }
        jazmin_buffer out = detail::empty_buffer();
        jazmin_error* c_error = nullptr;
        jazmin_status status = call(&out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return std::string();
        }
        buffer held(out);
        return held.str();
    }

    template <class Call>
    buffer buffer_out(error_info& err, Call&& call) noexcept {
        if (!valid(err)) {
            return buffer();
        }
        jazmin_buffer out = detail::empty_buffer();
        jazmin_error* c_error = nullptr;
        jazmin_status status = call(&out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return buffer();
        }
        return buffer(out);
    }

    jazmin_reader* handle_ = nullptr;
    bool owned_ = true;
};

// --- Opening -----------------------------------------------------------------------------------------------------

inline reader open(const char* path, const open_options& options, error_info& err) noexcept {
    detail::check_abi(err);
    if (err) {
        return reader();
    }
    std::string opts = options.options_json();
    jazmin_reader* out = nullptr;
    jazmin_error* c_error = nullptr;
    jazmin_status status = jazmin_open_path(path, options.key_c(), options.password_c(), options.unlock_token_c(),
                                            opts.empty() ? nullptr : opts.c_str(), &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return reader();
    }
    return reader(out, true);
}

inline reader open(const std::uint8_t* data, std::size_t len, const open_options& options, error_info& err) noexcept {
    detail::check_abi(err);
    if (err) {
        return reader();
    }
    std::string opts = options.options_json();
    jazmin_reader* out = nullptr;
    jazmin_error* c_error = nullptr;
    jazmin_status status = jazmin_open_memory(data, len, options.key_c(), options.password_c(),
                                              options.unlock_token_c(), opts.empty() ? nullptr : opts.c_str(), &out,
                                              &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return reader();
    }
    return reader(out, true);
}

// What a file says of itself with no key (spec 5.1), as JSON text.
inline std::string inspect(const char* path, error_info& err) noexcept {
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    jazmin_status status = jazmin_inspect(path, &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    buffer held(out);
    return held.str();
}

// The id of an access key (jza1-...), 16 hexadecimal digits. An id is not a secret.
inline std::string access_key_id(const char* access_key, error_info& err) noexcept {
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    jazmin_status status = jazmin_access_key_id(access_key, &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    buffer held(out);
    return held.str();
}

#if !defined(JAZMIN_NO_EXCEPTIONS)
inline reader open(const char* path, const open_options& options = open_options()) {
    return detail::checked([&](error_info& e) { return open(path, options, e); });
}
inline reader open(const std::string& path, const open_options& options = open_options()) {
    return open(path.c_str(), options);
}
inline reader open(const std::uint8_t* data, std::size_t len, const open_options& options = open_options()) {
    return detail::checked([&](error_info& e) { return open(data, len, options, e); });
}
inline reader open(const std::vector<std::uint8_t>& bytes, const open_options& options = open_options()) {
    return open(bytes.data(), bytes.size(), options);
}
inline std::string inspect(const char* path) {
    return detail::checked([&](error_info& e) { return inspect(path, e); });
}
inline std::string access_key_id(const char* access_key) {
    return detail::checked([&](error_info& e) { return access_key_id(access_key, e); });
}
#endif  // !JAZMIN_NO_EXCEPTIONS

// =============================== Writing ===============================

// A set of named secrets (keys, passwords, unlock tokens) that create/append/update and the rotations take for grants
// and locks, and that rotate_owner_key fills with the new keys it makes. The options JSON names each secret; the value
// itself never goes in the JSON. Move-only; freed when destroyed. A writer copies what it needs, so the set may be
// destroyed once the writer is made. One thread at a time.
class secrets {
public:
    secrets() = default;
    secrets(const secrets&) = delete;
    secrets& operator=(const secrets&) = delete;
    secrets(secrets&& other) noexcept : handle_(other.handle_) { other.handle_ = nullptr; }
    secrets& operator=(secrets&& other) noexcept {
        if (this != &other) {
            close();
            handle_ = other.handle_;
            other.handle_ = nullptr;
        }
        return *this;
    }
    ~secrets() { close(); }

    void close() noexcept {
        if (handle_ != nullptr) {
            jazmin_secrets_free(handle_);
            handle_ = nullptr;
        }
    }

    // Puts a secret in the set under a name of your choosing. A name already there, or an empty one, is refused.
    bool set(const char* name, const secret& value, error_info& err) noexcept {
        if (!ensure(err)) {
            return false;
        }
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_secrets_set(handle_, name, value.c_str(), &c_error);
        return detail::take_status(status, c_error, err);
    }

    // The secret of a name, as text (for the new keys a rotation puts here). A name the set has not is an error.
    buffer get(const char* name, error_info& err) noexcept {
        if (handle_ == nullptr) {
            err.assign(kind::validation, "the secrets set is empty");
            return buffer();
        }
        jazmin_buffer out = detail::empty_buffer();
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_secrets_get(handle_, name, &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return buffer();
        }
        return buffer(out);
    }

#if !defined(JAZMIN_NO_EXCEPTIONS)
    void set(const char* name, const secret& value) {
        detail::checked_void([&](error_info& e) { set(name, value, e); });
    }
    buffer get(const char* name) {
        return detail::checked([&](error_info& e) { return get(name, e); });
    }
#endif

    // For passing to the C interface; null until something is set (C takes a null set as an empty one).
    const jazmin_secrets* raw() const noexcept { return handle_; }
    jazmin_secrets* raw() noexcept { return handle_; }

    // Makes the underlying set the first time it is needed, so an unused set calls nothing.
    bool ensure(error_info& err) noexcept {
        if (handle_ != nullptr) {
            return true;
        }
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_secrets_new(&handle_, &c_error);
        return detail::take_status(status, c_error, err);
    }

private:
    jazmin_secrets* handle_ = nullptr;
};

// How to write a file, as the C interface takes it (and as Go's WriteOptions does): key/password are secrets passed on
// their own, never in JSON; with_secrets names the grant/lock keys; options is the options JSON the C interface
// documents for each kind of write ({"columns": [...]} and the rest for a new file, the append or update members
// otherwise). A filter, an access block or a column list stay JSON text, the same text every library documents. A
// referenced secrets set must outlive the create/append/update call; the C library copies what it needs.
class write_options {
public:
    write_options& key(secret value) {
        key_ = std::move(value);
        has_key_ = true;
        return *this;
    }
    write_options& password(secret value) {
        password_ = std::move(value);
        has_password_ = true;
        return *this;
    }
    write_options& with_secrets(const secrets& s) {
        secrets_ = s.raw();
        return *this;
    }
    write_options& options(std::string options_json) {
        options_ = std::move(options_json);
        return *this;
    }

    const char* key_c() const { return has_key_ ? key_.c_str() : nullptr; }
    const char* password_c() const { return has_password_ ? password_.c_str() : nullptr; }
    const jazmin_secrets* secrets_raw() const { return secrets_; }
    const char* options_c() const { return options_.empty() ? nullptr : options_.c_str(); }

private:
    secret key_;
    secret password_;
    bool has_key_ = false;
    bool has_password_ = false;
    const jazmin_secrets* secrets_ = nullptr;
    std::string options_;
};

// A writer of a new file, an append or an update: get one from create/append/update, give it rows and stored files,
// then finish(). Move-only. A writer destroyed before finish() gives the file up — a file that was at the path is left
// as it was (the C interface's rule). One thread at a time.
class writer {
public:
    writer() = default;
    explicit writer(jazmin_writer* handle) : handle_(handle) {}
    writer(const writer&) = delete;
    writer& operator=(const writer&) = delete;
    writer(writer&& other) noexcept : handle_(other.handle_) { other.handle_ = nullptr; }
    writer& operator=(writer&& other) noexcept {
        if (this != &other) {
            close();
            handle_ = other.handle_;
            other.handle_ = nullptr;
        }
        return *this;
    }
    ~writer() { close(); }

    // Gives the writer up: a writer not yet finished leaves the file as it was. Finishing already freed the handle.
    void close() noexcept {
        if (handle_ != nullptr) {
            jazmin_writer_free(handle_);
            handle_ = nullptr;
        }
    }
    bool is_closed() const noexcept { return handle_ == nullptr; }

    // Rows for a table as Arrow IPC bytes (null table = the first or only one); how is "insert", or in an append or
    // update "upsert". The bytes may be cut anywhere across calls.
    bool rows(const char* table, const char* how, const std::uint8_t* data, std::size_t len, error_info& err) noexcept {
        if (!live(err)) {
            return false;
        }
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_writer_rows(handle_, table, how, data, len, &c_error);
        return detail::take_status(status, c_error, err);
    }
    bool rows(const char* table, const char* how, const std::vector<std::uint8_t>& data, error_info& err) noexcept {
        return rows(table, how, data.data(), data.size(), err);
    }

    // Rows as CSV text (jazmin_writer_csv); options_json may be null.
    bool csv(const char* table, const char* how, const std::uint8_t* data, std::size_t len, const char* options_json,
             error_info& err) noexcept {
        if (!live(err)) {
            return false;
        }
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_writer_csv(handle_, table, how, data, len, options_json, &c_error);
        return detail::take_status(status, c_error, err);
    }

    // Rows as JSON text (spec 10.1); from_path streams the file (data null, len 0), else the bytes are given whole.
    bool json(const char* table, const char* how, const char* from_path, const std::uint8_t* data, std::size_t len,
              error_info& err) noexcept {
        if (!live(err)) {
            return false;
        }
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_writer_json(handle_, table, how, from_path, data, len, &c_error);
        return detail::take_status(status, c_error, err);
    }

    // Rows as XML text (spec 10.3); from_path streams the file (data null, len 0), else the bytes are given whole.
    bool xml(const char* table, const char* how, const char* from_path, const std::uint8_t* data, std::size_t len,
             error_info& err) noexcept {
        if (!live(err)) {
            return false;
        }
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_writer_xml(handle_, table, how, from_path, data, len, &c_error);
        return detail::take_status(status, c_error, err);
    }

    // A stored file (spec 6.8): file_json describes it ({"path", "type", "groups", "actions", "lock"} or a page);
    // from_path reads the content from a file (data null, len 0), else the bytes are given whole.
    bool file(const char* file_json, const std::uint8_t* data, std::size_t len, const char* from_path,
              error_info& err) noexcept {
        if (!live(err)) {
            return false;
        }
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_writer_file(handle_, file_json, data, len, from_path, &c_error);
        return detail::take_status(status, c_error, err);
    }

    // Writes the file and returns the result JSON (an array of {"table", "rowCount", "inserted", "updated", "deleted",
    // ...}; for an update every table of the file afterwards). The writer takes nothing more; it is still freed.
    std::string finish(error_info& err) noexcept {
        if (!live(err)) {
            return std::string();
        }
        jazmin_buffer out = detail::empty_buffer();
        jazmin_error* c_error = nullptr;
        const jazmin_status status = jazmin_writer_finish(handle_, &out, &c_error);
        if (!detail::take_status(status, c_error, err)) {
            return std::string();
        }
        return buffer(out).str();
    }

#if !defined(JAZMIN_NO_EXCEPTIONS)
    void rows(const char* table, const char* how, const std::uint8_t* data, std::size_t len) {
        detail::checked_void([&](error_info& e) { rows(table, how, data, len, e); });
    }
    void rows(const char* table, const char* how, const std::vector<std::uint8_t>& data) {
        detail::checked_void([&](error_info& e) { rows(table, how, data, e); });
    }
    void csv(const char* table, const char* how, const std::uint8_t* data, std::size_t len, const char* options_json) {
        detail::checked_void([&](error_info& e) { csv(table, how, data, len, options_json, e); });
    }
    void json(const char* table, const char* how, const char* from_path, const std::uint8_t* data, std::size_t len) {
        detail::checked_void([&](error_info& e) { json(table, how, from_path, data, len, e); });
    }
    void xml(const char* table, const char* how, const char* from_path, const std::uint8_t* data, std::size_t len) {
        detail::checked_void([&](error_info& e) { xml(table, how, from_path, data, len, e); });
    }
    void file(const char* file_json, const std::uint8_t* data, std::size_t len, const char* from_path) {
        detail::checked_void([&](error_info& e) { file(file_json, data, len, from_path, e); });
    }
    std::string finish() {
        return detail::checked([&](error_info& e) { return finish(e); });
    }
#endif

private:
    bool live(error_info& err) noexcept {
        if (handle_ == nullptr) {
            err.assign(kind::validation, "the writer is closed");
            return false;
        }
        return true;
    }
    jazmin_writer* handle_ = nullptr;
};

namespace detail {
// Shared body of create/append/update: each calls its own C function with the same argument shape.
template <class Fn>
writer start_write(Fn c_call, const write_options& o, error_info& err) noexcept {
    jazmin_writer* handle = nullptr;
    jazmin_error* c_error = nullptr;
    jazmin_status status =
        c_call(o.key_c(), o.password_c(), o.secrets_raw(), o.options_c(), &handle, &c_error);
    if (!take_status(status, c_error, err)) {
        return writer();
    }
    return writer(handle);
}
}  // namespace detail

// Starts a new file at path (jazmin_create). options must give the columns (or tables).
inline writer create(const char* path, const write_options& options, error_info& err) noexcept {
    return detail::start_write(
        [&](const char* k, const char* p, const jazmin_secrets* s, const char* o, jazmin_writer** w,
            jazmin_error** e) { return jazmin_create(path, k, p, s, o, w, e); },
        options, err);
}

// Starts an append to the file at path (jazmin_append). options may be default (no members) for a plain insert.
inline writer append(const char* path, const write_options& options, error_info& err) noexcept {
    return detail::start_write(
        [&](const char* k, const char* p, const jazmin_secrets* s, const char* o, jazmin_writer** w,
            jazmin_error** e) { return jazmin_append(path, k, p, s, o, w, e); },
        options, err);
}

// Starts an update of the file at path (jazmin_update). options may be default to write the file again as it is.
inline writer update(const char* path, const write_options& options, error_info& err) noexcept {
    return detail::start_write(
        [&](const char* k, const char* p, const jazmin_secrets* s, const char* o, jazmin_writer** w,
            jazmin_error** e) { return jazmin_update(path, k, p, s, o, w, e); },
        options, err);
}

// A new secret as text (jazmin_generate): what is "key", "accessKey" (owner_key then the file's key), "unlockToken" or
// "fileUnlockToken" (owner_key null for those).
inline std::string generate(const char* what, const char* owner_key, error_info& err) noexcept {
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    const jazmin_status status = jazmin_generate(what, owner_key, &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    return buffer(out).str();
}

// Infers the columns of CSV (jazmin_csv_columns, spec 10.2) from the bytes, or from a file at from_path (data null,
// len 0). Returns the columns JSON. options_json may be null ({"delimiter", "inferTypes"}).
inline std::string csv_columns(const std::uint8_t* data, std::size_t len, const char* from_path,
                               const char* options_json, error_info& err) noexcept {
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    const jazmin_status status = jazmin_csv_columns(data, len, from_path, options_json, &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    return buffer(out).str();
}

// Infers the columns a table would need for some Arrow data (jazmin_arrow_columns): reads the schema from the start of
// an Arrow IPC stream and returns the columns JSON jazmin_create takes for "columns". The caller may edit it (add a
// description or an index) before giving it. Needs no Arrow C++ (jazmin_arrow.hpp does); it reads the bytes' schema.
inline std::string arrow_columns(const std::uint8_t* data, std::size_t len, error_info& err) noexcept {
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    const jazmin_status status = jazmin_arrow_columns(data, len, &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    return buffer(out).str();
}

// Rewrites the file at path in full (jazmin_compact, spec 11.1), dropping replaced/deleted rows and old versions;
// returns the result JSON ({"tables", "bytesBefore", "bytesAfter"}). options_json may be null.
inline std::string compact(const char* path, const char* key, const char* password, const char* options_json,
                           error_info& err) noexcept {
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    const jazmin_status status = jazmin_compact(path, key, password, options_json, &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    return buffer(out).str();
}

// Applies a change file (jazmin_apply_changes, spec 7.9) — its `len` bytes at `change` — to the file at path; returns
// the result JSON ({"sender", "fileChanged", "updated", "added", "deleted", "conflicts", "refused"}). key/password open
// the file (a shared file takes its owner key); both null for a file with neither. options_json may be null
// ({"overwrite", "dryRun", "keyId", "receivedAt"}).
inline std::string apply_changes(const char* path, const std::uint8_t* change, std::size_t len, const char* key,
                                 const char* password, const char* options_json, error_info& err) noexcept {
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    const jazmin_status status = jazmin_apply_changes(path, change, len, key, password, options_json, &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    return buffer(out).str();
}

// Rotates a file's key or password (jazmin_rotate_key): new_key/new_password are the new secrets (either may be null to
// keep that one). Returns the result JSON. options_json may be null.
inline std::string rotate_key(const char* path, const char* key, const char* password, const char* new_key,
                              const char* new_password, const char* options_json, error_info& err) noexcept {
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    const jazmin_status status =
        jazmin_rotate_key(path, key, password, new_key, new_password, options_json, &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    return buffer(out).str();
}

// Rotates the owner key of a shared file (jazmin_rotate_owner_key): the new access keys and tokens are put in `made`
// (read each with made.get(name)); the returned JSON names them, never the secrets themselves.
inline std::string rotate_owner_key(const char* path, const char* owner_key, const char* new_owner_key, secrets& made,
                                    error_info& err) noexcept {
    if (!made.ensure(err)) {
        return std::string();
    }
    jazmin_buffer out = detail::empty_buffer();
    jazmin_error* c_error = nullptr;
    const jazmin_status status = jazmin_rotate_owner_key(path, owner_key, new_owner_key, made.raw(), &out, &c_error);
    if (!detail::take_status(status, c_error, err)) {
        return std::string();
    }
    return buffer(out).str();
}

#if !defined(JAZMIN_NO_EXCEPTIONS)
inline writer create(const char* path, const write_options& options) {
    return detail::checked([&](error_info& e) { return create(path, options, e); });
}
inline writer append(const char* path, const write_options& options) {
    return detail::checked([&](error_info& e) { return append(path, options, e); });
}
inline writer update(const char* path, const write_options& options) {
    return detail::checked([&](error_info& e) { return update(path, options, e); });
}
inline std::string generate(const char* what, const char* owner_key = nullptr) {
    return detail::checked([&](error_info& e) { return generate(what, owner_key, e); });
}
inline std::string csv_columns(const std::uint8_t* data, std::size_t len, const char* from_path = nullptr,
                               const char* options_json = nullptr) {
    return detail::checked([&](error_info& e) { return csv_columns(data, len, from_path, options_json, e); });
}
inline std::string arrow_columns(const std::uint8_t* data, std::size_t len) {
    return detail::checked([&](error_info& e) { return arrow_columns(data, len, e); });
}
inline std::string compact(const char* path, const char* key = nullptr, const char* password = nullptr,
                           const char* options_json = nullptr) {
    return detail::checked([&](error_info& e) { return compact(path, key, password, options_json, e); });
}
inline std::string apply_changes(const char* path, const std::uint8_t* change, std::size_t len,
                                 const char* key = nullptr, const char* password = nullptr,
                                 const char* options_json = nullptr) {
    return detail::checked(
        [&](error_info& e) { return apply_changes(path, change, len, key, password, options_json, e); });
}
inline std::string rotate_key(const char* path, const char* key, const char* password, const char* new_key,
                              const char* new_password, const char* options_json = nullptr) {
    return detail::checked(
        [&](error_info& e) { return rotate_key(path, key, password, new_key, new_password, options_json, e); });
}
inline std::string rotate_owner_key(const char* path, const char* owner_key, const char* new_owner_key,
                                    secrets& made) {
    return detail::checked([&](error_info& e) { return rotate_owner_key(path, owner_key, new_owner_key, made, e); });
}
#endif  // !JAZMIN_NO_EXCEPTIONS

}  // namespace jazmin

namespace std {
template <>
struct is_error_code_enum<jazmin::kind> : true_type {};
}  // namespace std

#endif  // JAZMIN_HPP
