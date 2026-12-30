// JAZMIN for C++, the optional Arrow C++ header: turn an Arrow table into the rows a writer takes, and a query's rows
// into an Arrow table. https://jazmin.smithsoft.co.za/    MIT license
//
// jazmin.hpp needs no Arrow library: rows cross the C interface as Arrow IPC *stream* bytes, and a program may encode
// or decode them however it likes. This header is for a program that already uses Apache Arrow C++ and would rather
// hand jazmin an arrow::Table and get one back. Include it in addition to jazmin.hpp, and link Arrow C++ (the CMake
// target jazmin::arrow, or `pkg-config --libs arrow`). See docs/design/cpp.md, decision 6.
//
// The bytes are an Arrow IPC stream, not Arrow's C data interface, so the reader is arrow::ipc::RecordBatchStreamReader
// (not ImportRecordBatchReader). Errors follow jazmin.hpp: a throwing form and an error_info& form, and under
// JAZMIN_NO_EXCEPTIONS only the error_info& form. An Arrow failure is reported as kind::internal with Arrow's message.

#ifndef JAZMIN_ARROW_HPP
#define JAZMIN_ARROW_HPP

#include "jazmin.hpp"

#include <arrow/api.h>
#include <arrow/io/api.h>
#include <arrow/ipc/api.h>

#include <cstddef>
#include <cstdint>
#include <memory>
#include <string>
#include <utility>
#include <vector>

namespace jazmin {
namespace arrow {

namespace detail {

// Turns an Arrow Status into a jazmin error_info (kind::internal, Arrow's own message). Returns true on ok.
inline bool take_arrow(const ::arrow::Status& status, error_info& err) {
    if (status.ok()) {
        err.clear();
        return true;
    }
    err.assign(kind::internal, "arrow: " + status.ToString());
    return false;
}

}  // namespace detail

// --- Encoding: an Arrow table to the Arrow IPC stream bytes a writer takes --------------------------------------

// Serialises an Arrow table to the bytes of an Arrow IPC stream (schema then batches), as jazmin::writer::rows takes.
inline std::vector<std::uint8_t> to_ipc(const ::arrow::Table& table, error_info& err) {
    err.clear();
    ::arrow::Result<std::shared_ptr<::arrow::io::BufferOutputStream>> sink = ::arrow::io::BufferOutputStream::Create();
    if (!detail::take_arrow(sink.status(), err)) {
        return {};
    }
    ::arrow::Result<std::shared_ptr<::arrow::ipc::RecordBatchWriter>> writer =
        ::arrow::ipc::MakeStreamWriter(*sink, table.schema());
    if (!detail::take_arrow(writer.status(), err)) {
        return {};
    }
    if (!detail::take_arrow((*writer)->WriteTable(table), err)) {
        return {};
    }
    if (!detail::take_arrow((*writer)->Close(), err)) {
        return {};
    }
    ::arrow::Result<std::shared_ptr<::arrow::Buffer>> bytes = (*sink)->Finish();
    if (!detail::take_arrow(bytes.status(), err)) {
        return {};
    }
    const std::shared_ptr<::arrow::Buffer>& b = *bytes;
    return std::vector<std::uint8_t>(b->data(), b->data() + b->size());
}

// The columns JSON (jazmin::arrow_columns) for the table's schema, ready for write_options::options as {"columns": ...}.
inline std::string columns(const ::arrow::Table& table, error_info& err) {
    std::vector<std::uint8_t> ipc = to_ipc(table, err);
    if (err) {
        return std::string();
    }
    return jazmin::arrow_columns(ipc.data(), ipc.size(), err);
}

// Gives a writer a whole Arrow table as rows (null table name = the first or only table); how is "insert", or "upsert"
// in an append or update.
inline bool rows(writer& w, const char* table_name, const char* how, const ::arrow::Table& table, error_info& err) {
    std::vector<std::uint8_t> ipc = to_ipc(table, err);
    if (err) {
        return false;
    }
    return w.rows(table_name, how, ipc, err);
}

// --- Decoding: a query's rows to an Arrow table -----------------------------------------------------------------

// Decodes the bytes of an Arrow IPC stream (as a query gives them) into an Arrow table.
inline std::shared_ptr<::arrow::Table> read_table(const std::uint8_t* data, std::size_t len, error_info& err) {
    err.clear();
    std::shared_ptr<::arrow::Buffer> buffer =
        ::arrow::Buffer::FromString(std::string(reinterpret_cast<const char*>(data), len));
    std::shared_ptr<::arrow::io::InputStream> input = std::make_shared<::arrow::io::BufferReader>(buffer);
    ::arrow::Result<std::shared_ptr<::arrow::ipc::RecordBatchStreamReader>> reader =
        ::arrow::ipc::RecordBatchStreamReader::Open(input);
    if (!detail::take_arrow(reader.status(), err)) {
        return nullptr;
    }
    ::arrow::Result<std::shared_ptr<::arrow::Table>> table = (*reader)->ToTable();
    if (!detail::take_arrow(table.status(), err)) {
        return nullptr;
    }
    return *table;
}

inline std::shared_ptr<::arrow::Table> read_table(const std::vector<std::uint8_t>& ipc, error_info& err) {
    return read_table(ipc.data(), ipc.size(), err);
}

// Drains a query stream and decodes it into an Arrow table. The whole result is held in memory; for a large result,
// read the stream a piece at a time through jazmin.hpp instead.
inline std::shared_ptr<::arrow::Table> read_table(stream& source, error_info& err) {
    std::vector<std::uint8_t> ipc = source.read_all(err);
    if (err) {
        return nullptr;
    }
    return read_table(ipc, err);
}

#if !defined(JAZMIN_NO_EXCEPTIONS)

inline std::vector<std::uint8_t> to_ipc(const ::arrow::Table& table) {
    return jazmin::detail::checked([&](error_info& e) { return to_ipc(table, e); });
}
inline std::string columns(const ::arrow::Table& table) {
    return jazmin::detail::checked([&](error_info& e) { return columns(table, e); });
}
inline void rows(writer& w, const char* table_name, const char* how, const ::arrow::Table& table) {
    jazmin::detail::checked_void([&](error_info& e) { rows(w, table_name, how, table, e); });
}
inline std::shared_ptr<::arrow::Table> read_table(const std::uint8_t* data, std::size_t len) {
    return jazmin::detail::checked([&](error_info& e) { return read_table(data, len, e); });
}
inline std::shared_ptr<::arrow::Table> read_table(const std::vector<std::uint8_t>& ipc) {
    return jazmin::detail::checked([&](error_info& e) { return read_table(ipc, e); });
}
inline std::shared_ptr<::arrow::Table> read_table(stream& source) {
    return jazmin::detail::checked([&](error_info& e) { return read_table(source, e); });
}

#endif  // !JAZMIN_NO_EXCEPTIONS

}  // namespace arrow
}  // namespace jazmin

#endif  // JAZMIN_ARROW_HPP
