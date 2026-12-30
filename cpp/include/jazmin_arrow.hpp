// JAZMIN for C++, the optional Arrow C++ header: turn an Arrow table into the rows a writer takes, and a query's rows
// into an Arrow table. https://jazmin.smithsoft.co.za/    MIT license
//
// jazmin.hpp needs no Arrow library: rows cross the C interface as Arrow IPC *stream* bytes, and a program may encode
// or decode them however it likes. This header is for a program that already uses Apache Arrow C++ and would rather
// hand jazmin an arrow::Table and get one back, or read a query a record batch at a time (record_batch_reader, which
// decodes the stream as it arrives and holds no more than a batch). Include it in addition to jazmin.hpp, and link
// Arrow C++ (the CMake target jazmin::arrow, or `pkg-config --libs arrow`). See docs/design/cpp.md, decision 6.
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

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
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

// An arrow::io::InputStream that pulls a jazmin query stream piece by piece, so a RecordBatchStreamReader decodes the
// batches as they arrive and the whole result need not be held in memory at once. It borrows the jazmin::stream, which
// must outlive the Arrow reader built on it. Sequential only (JAZMIN gives an IPC stream, never a seekable file).
class stream_input : public ::arrow::io::InputStream {
public:
    explicit stream_input(stream& source) : source_(&source) {}

    ::arrow::Status Close() override {
        closed_ = true;
        return ::arrow::Status::OK();
    }
    bool closed() const override { return closed_; }
    ::arrow::Result<std::int64_t> Tell() const override { return position_; }

    ::arrow::Result<std::int64_t> Read(std::int64_t nbytes, void* out) override {
        std::uint8_t* dst = static_cast<std::uint8_t*>(out);
        std::int64_t copied = 0;
        while (copied < nbytes) {
            if (offset_ >= piece_.size()) {
                if (done_) {
                    break;  // the stream's end mark was seen; nothing more to read
                }
                error_info err;
                piece_ = source_->next(err);
                if (err) {
                    return ::arrow::Status::IOError("jazmin: " + err.message());
                }
                offset_ = 0;
                if (piece_.empty()) {
                    done_ = true;
                    break;
                }
            }
            const std::int64_t available = static_cast<std::int64_t>(piece_.size() - offset_);
            const std::int64_t take = std::min(nbytes - copied, available);
            std::memcpy(dst + copied, piece_.data() + offset_, static_cast<std::size_t>(take));
            offset_ += static_cast<std::size_t>(take);
            copied += take;
        }
        position_ += copied;
        return copied;
    }

    ::arrow::Result<std::shared_ptr<::arrow::Buffer>> Read(std::int64_t nbytes) override {
        ::arrow::Result<std::unique_ptr<::arrow::ResizableBuffer>> allocated =
            ::arrow::AllocateResizableBuffer(nbytes);
        if (!allocated.ok()) {
            return allocated.status();
        }
        std::shared_ptr<::arrow::ResizableBuffer> buffer = *std::move(allocated);
        ::arrow::Result<std::int64_t> got = Read(nbytes, buffer->mutable_data());
        if (!got.ok()) {
            return got.status();
        }
        const ::arrow::Status resized = buffer->Resize(*got, /*shrink_to_fit=*/false);
        if (!resized.ok()) {
            return resized;
        }
        return buffer;
    }

private:
    stream* source_;
    jazmin::buffer piece_;
    std::size_t offset_ = 0;
    std::int64_t position_ = 0;
    bool done_ = false;
    bool closed_ = false;
};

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

// A streaming reader over a query's rows: it decodes record batches as they arrive from the jazmin stream, so the
// whole result is not held in memory at once. The jazmin::stream given must outlive the returned reader (the reader
// reads from it on demand).
inline std::shared_ptr<::arrow::RecordBatchReader> record_batch_reader(stream& source, error_info& err) {
    err.clear();
    std::shared_ptr<detail::stream_input> input = std::make_shared<detail::stream_input>(source);
    ::arrow::Result<std::shared_ptr<::arrow::ipc::RecordBatchStreamReader>> reader =
        ::arrow::ipc::RecordBatchStreamReader::Open(input);
    if (!detail::take_arrow(reader.status(), err)) {
        return nullptr;
    }
    return *reader;
}

// Decodes a whole query stream into an Arrow table, reading its batches as they arrive (no second copy of the raw
// bytes). The table still holds every row; for a result too large to hold, iterate record_batch_reader instead.
inline std::shared_ptr<::arrow::Table> read_table(stream& source, error_info& err) {
    std::shared_ptr<::arrow::RecordBatchReader> reader = record_batch_reader(source, err);
    if (err) {
        return nullptr;
    }
    ::arrow::Result<std::shared_ptr<::arrow::Table>> table = reader->ToTable();
    if (!detail::take_arrow(table.status(), err)) {
        return nullptr;
    }
    return *table;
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
inline std::shared_ptr<::arrow::RecordBatchReader> record_batch_reader(stream& source) {
    return jazmin::detail::checked([&](error_info& e) { return record_batch_reader(source, e); });
}
inline std::shared_ptr<::arrow::Table> read_table(stream& source) {
    return jazmin::detail::checked([&](error_info& e) { return read_table(source, e); });
}

#endif  // !JAZMIN_NO_EXCEPTIONS

}  // namespace arrow
}  // namespace jazmin

#endif  // JAZMIN_ARROW_HPP
