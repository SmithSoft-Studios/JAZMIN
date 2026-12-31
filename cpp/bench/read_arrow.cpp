// Times jazmin_arrow.hpp as python/bench/read_arrow.py times the Python library: it opens a file and reads its first
// table's rows into one in-memory Apache Arrow table. The bytes and the decode are the same in both — pyarrow's
// open_stream + read_all is arrow::ipc::RecordBatchStreamReader + ToTable, which is what read_table does — so the
// figures compare. A streaming line first (record_batch_reader) shows the memory that holding the whole table costs
// over reading a record batch at a time. The key, if any, is taken from JAZMIN_KEY.
//
//   c++ -O2 -std=c++17 -I cpp/include -I rust/jazmin-c/include $(pkg-config --cflags arrow) cpp/bench/read_arrow.cpp
//       -o read_arrow -L rust/target/release -ljazmin_c $(pkg-config --libs arrow)
//   LD_LIBRARY_PATH=rust/target/release ./read_arrow big.jzm [times]
//
// The file: node rust/bench/make-file.mjs big.jzm 200000 (from the repository root). Run it several times.

#include <jazmin_arrow.hpp>

#include <arrow/api.h>

#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <memory>

#if defined(__unix__) || defined(__APPLE__)
#include <sys/resource.h>
#endif

namespace {

double now_ms() {
    using clock = std::chrono::steady_clock;
    return std::chrono::duration<double, std::milli>(clock::now().time_since_epoch()).count();
}

// The most memory the process has held, in kB, or 0 where the system does not say.
long peak_kb() {
#if defined(__unix__) || defined(__APPLE__)
    struct rusage usage;
    getrusage(RUSAGE_SELF, &usage);
#if defined(__APPLE__)
    return usage.ru_maxrss / 1024;  // bytes on macOS
#else
    return usage.ru_maxrss;  // kB on Linux
#endif
#else
    return 0;
#endif
}

jazmin::open_options options() {
    jazmin::open_options o;
    const char* key = std::getenv("JAZMIN_KEY");
    if (key != nullptr) {
        o.key(jazmin::secret(key));
    }
    return o;
}

}  // namespace

int main(int argc, char** argv) {
    if (argc < 2) {
        std::fprintf(stderr, "usage: read_arrow <file.jzm> [times]\n");
        return 2;
    }
    const char* path = argv[1];
    const int times = argc > 2 ? std::atoi(argv[2]) : 5;
    const long before = peak_kb();

    // Streaming first (so its peak is measured before any whole table inflates the high-water mark): read the rows a
    // record batch at a time, keeping none.
    {
        const double start = now_ms();
        jazmin::reader reader = jazmin::open(path, options());
        jazmin::stream stream = reader.query(jazmin::query());
        std::shared_ptr<arrow::RecordBatchReader> batches = jazmin::arrow::record_batch_reader(stream);
        std::int64_t rows = 0;
        std::shared_ptr<arrow::RecordBatch> batch;
        while (batches->ReadNext(&batch).ok() && batch) {
            rows += batch->num_rows();
        }
        std::printf("streaming: %.0f ms, %lld rows a batch at a time, peak +%.1f MB\n", now_ms() - start,
                    static_cast<long long>(rows), (peak_kb() - before) / 1024.0);
    }

    // The whole table, as pyarrow's read_all gives it.
    for (int i = 0; i < times; ++i) {
        const double start = now_ms();
        jazmin::reader reader = jazmin::open(path, options());
        jazmin::stream stream = reader.query(jazmin::query());
        std::shared_ptr<arrow::Table> table = jazmin::arrow::read_table(stream);
        std::printf("whole table: %.0f ms, %lld rows x %d cols, peak +%.1f MB\n", now_ms() - start,
                    static_cast<long long>(table->num_rows()), table->num_columns(),
                    (peak_kb() - before) / 1024.0);
    }
    return 0;
}
