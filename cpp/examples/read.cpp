// JAZMIN for C++ with Arrow: open a .jzm file, query its first table, and decode the rows into an arrow::Table.
//
// This needs Apache Arrow C++. Build it the way cpp/examples/write.cpp documents (the jazmin includes plus Arrow's
// pkg-config flags, or the package's jazmin::arrow CMake target), then run, for example:
//   LD_LIBRARY_PATH=rust/target/release ./read people.jzm
// It expects the file cpp/examples/write.cpp produces (three people, two in ZA).

#include <jazmin_arrow.hpp>

#include <arrow/api.h>

#include <iostream>
#include <memory>
#include <string>

int main(int argc, char** argv) {
    if (argc < 2) {
        std::cerr << "usage: read <path.jzm>\n";
        return 2;
    }

    try {
        jazmin::reader reader = jazmin::open(argv[1]);
        jazmin::stream rows = reader.query(jazmin::query());
        std::shared_ptr<arrow::Table> table = jazmin::arrow::read_table(rows);

        // Count the ZA rows across every chunk (a decoded table may hold more than one record batch).
        std::shared_ptr<arrow::ChunkedArray> country = table->GetColumnByName("country");
        int za = 0;
        for (int c = 0; c < country->num_chunks(); ++c) {
            auto chunk = std::static_pointer_cast<arrow::StringArray>(country->chunk(c));
            for (int64_t i = 0; i < chunk->length(); ++i) {
                if (chunk->GetString(i) == "ZA") {
                    ++za;
                }
            }
        }

        auto id = std::static_pointer_cast<arrow::Int64Array>(table->GetColumnByName("id")->chunk(0));
        auto name = std::static_pointer_cast<arrow::StringArray>(table->GetColumnByName("name")->chunk(0));
        auto first_country = std::static_pointer_cast<arrow::StringArray>(country->chunk(0));

        std::cout << "rows=" << table->num_rows() << " za=" << za << " first=" << id->Value(0) << ","
                  << name->GetString(0) << "," << first_country->GetString(0) << "\n";

        // Streaming: read the same rows again a record batch at a time, without decoding the whole table at once.
        jazmin::stream again = reader.query(jazmin::query());
        std::shared_ptr<arrow::RecordBatchReader> batches = jazmin::arrow::record_batch_reader(again);
        int batch_count = 0;
        int64_t streamed = 0;
        std::shared_ptr<arrow::RecordBatch> batch;
        while (true) {
            arrow::Status status = batches->ReadNext(&batch);
            if (!status.ok()) {
                std::cerr << "stream: " << status.ToString() << "\n";
                return 1;
            }
            if (!batch) {
                break;
            }
            ++batch_count;
            streamed += batch->num_rows();
        }
        std::cout << "stream batches=" << batch_count << " rows=" << streamed << "\n";
        return 0;
    } catch (const jazmin::error& e) {
        std::cerr << "jazmin error (" << static_cast<int>(e.code()) << "): " << e.what() << "\n";
        return 1;
    }
}
