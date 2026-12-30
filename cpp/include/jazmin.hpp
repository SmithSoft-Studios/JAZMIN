// JAZMIN for C++: a header-only layer over the C interface (jazmin.h), with RAII and C++ errors.
// https://jazmin.smithsoft.co.za/    MIT license
//
// This header has no C++ code that knows the file format: the Rust core does the work, through the C interface, so C++
// reads and writes exactly what the other libraries do and passes the same conformance suite. It depends on nothing but
// the C++ standard library and the C library (jazmin.h). See docs/design/cpp.md.
//
// This is step 2 of the C++ binding: the reading surface. Writing (create/append/update) follows in jazmin.hpp's later
// steps, and Arrow C++ support lives in the separate, optional jazmin_arrow.hpp.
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

    // The JSON of the time-and-folder options (never a secret), or an empty string for none.
    std::string options_json() const {
        if (!has_now_ && !no_access_state_) {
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
    bool has_key_ = false;
    bool has_password_ = false;
    bool has_unlock_token_ = false;
    bool has_now_ = false;
    bool no_access_state_ = false;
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
    query& offset(std::uint64_t value) {
        offset_ = value;
        has_offset_ = true;
        return *this;
    }
    query& limit(std::uint64_t value) {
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
            w.key("offset").number_u(offset_);
        }
        if (has_limit_) {
            w.key("limit").number_u(limit_);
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
    std::uint64_t offset_ = 0;
    std::uint64_t limit_ = 0;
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
    csv_options& delimiter(char value) {
        delimiter_ = value;
        has_delimiter_ = true;
        return *this;
    }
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
            w.key("delimiter").string(std::string(1, delimiter_));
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
    char delimiter_ = ',';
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

}  // namespace jazmin

namespace std {
template <>
struct is_error_code_enum<jazmin::kind> : true_type {};
}  // namespace std

#endif  // JAZMIN_HPP
