// Times jazmin.hpp as rust/bench/c-stream.c times the C interface and java/bench/Stream.java times Java: it opens a
// file and reads its first table as an Arrow stream, a piece at a time, keeping none. The same workload in every
// language, so the figures compare. The key is taken from JAZMIN_KEY.
//
//   c++ -O2 -std=c++17 -I ../include -I ../../rust/jazmin-c/include read_all.cpp -o read_all \
//       -L ../../rust/target/release -ljazmin_c
//   LD_LIBRARY_PATH=../../rust/target/release ./read_all <file.jzm> [times]
//
// The file: node rust/bench/make-file.mjs big.jzm (from the repository root). Run it several times: one run says
// little. On Linux and macOS the most memory the process held is asked of the system.

#include <jazmin.hpp>

#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>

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

}  // namespace

int main(int argc, char** argv) {
    if (argc < 2) {
        std::fprintf(stderr, "usage: read_all <file.jzm> [times]\n");
        return 2;
    }
    const char* path = argv[1];
    const int times = argc > 2 ? std::atoi(argv[2]) : 5;
    const char* key = std::getenv("JAZMIN_KEY");
    const long before = peak_kb();

    for (int i = 0; i < times; ++i) {
        const double start = now_ms();
        std::uint64_t bytes = 0;
        std::uint64_t pieces = 0;
        jazmin::open_options options;
        if (key != nullptr) {
            options.key(jazmin::secret(key));
        }
        jazmin::reader reader = jazmin::open(path, options);
        jazmin::stream stream = reader.query(jazmin::query());
        for (;;) {
            jazmin::buffer piece = stream.next();  // freed at the end of each turn: nothing is kept
            if (piece.size() == 0) {
                break;
            }
            bytes += piece.size();
            ++pieces;
        }
        std::printf("%.0f ms, %llu bytes in %llu pieces, peak +%.1f MB\n", now_ms() - start,
                    static_cast<unsigned long long>(bytes), static_cast<unsigned long long>(pieces),
                    (peak_kb() - before) / 1024.0);
    }
    return 0;
}
