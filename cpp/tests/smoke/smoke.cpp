// A small smoke test of jazmin.hpp's reading surface over the C library: it opens a plain fixture by its path and from
// its bytes, counts rows, describes the file, reads a query as an Arrow IPC stream, reads one row, verifies the file,
// and checks that a missing file reports an error. It uses only the error_info& overloads, so it compiles and runs both
// with exceptions and with JAZMIN_NO_EXCEPTIONS. The full conformance suite is a separate test.
//
// Usage: smoke <spec/fixtures directory>

#include <jazmin.hpp>

#include <cstdint>
#include <cstdio>
#include <fstream>
#include <iterator>
#include <string>
#include <vector>

namespace {
int failures = 0;

void check(bool ok, const char* what) {
    if (ok) {
        std::fprintf(stdout, "ok:   %s\n", what);
    } else {
        std::fprintf(stderr, "FAIL: %s\n", what);
        ++failures;
    }
}

std::vector<std::uint8_t> read_bytes(const std::string& path) {
    std::ifstream in(path, std::ios::binary);
    return std::vector<std::uint8_t>((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
}
}  // namespace

int main(int argc, char** argv) {
    if (argc < 2) {
        std::fprintf(stderr, "usage: smoke <fixtures-dir>\n");
        return 2;
    }
    const std::string dir = argv[1];
    const std::string path = dir + "/js-plain.jzm";

    std::fprintf(stdout, "jazmin version %s, interface version %u\n", jazmin::version().c_str(),
                 jazmin::abi_version());
    check(jazmin::abi_version() == static_cast<std::uint32_t>(JAZMIN_ABI_VERSION), "interface version matches header");

    jazmin::error_info e;
    jazmin::reader r = jazmin::open(path.c_str(), jazmin::open_options().no_access_state(), e);
    check(!e, "open js-plain.jzm by path");
    if (e) {
        std::fprintf(stderr, "  open error (kind %d): %s\n", static_cast<int>(e.code()), e.message().c_str());
        return 1;
    }

    const std::uint64_t n = r.count(e);
    check(!e && n > 0, "count > 0");
    std::fprintf(stdout, "  rows: %llu\n", static_cast<unsigned long long>(n));

    const std::string file_json = r.describe_json("file", e);
    check(!e && !file_json.empty(), "describe(\"file\") gives JSON");

    jazmin::stream s = r.query(jazmin::query(), e);
    check(!e, "open a query over every row");
    const std::vector<std::uint8_t> ipc = s.read_all(e);
    check(!e && !ipc.empty(), "query read_all gives Arrow IPC bytes");

    jazmin::buffer row = r.get_row(nullptr, 0, e);
    check(!e && row.size() > 0, "get_row(0) gives bytes");

    const std::string verification = r.verify(false, e);
    check(!e && !verification.empty(), "verify gives JSON");

    const std::vector<std::uint8_t> bytes = read_bytes(path);
    check(!bytes.empty(), "read the fixture's bytes from disk");
    jazmin::reader rb = jazmin::open(bytes.data(), bytes.size(), jazmin::open_options().no_access_state(), e);
    check(!e, "open the same file from memory");
    const std::uint64_t n_bytes = rb.count(e);
    check(!e && n_bytes == n, "count from memory equals count from path");

    jazmin::error_info missing;
    jazmin::reader bad = jazmin::open((dir + "/does-not-exist.jzm").c_str(), jazmin::open_options(), missing);
    check(missing.failed(), "a missing file reports an error, not a crash");
    std::fprintf(stdout, "  missing-file kind=%d msg=%s\n", static_cast<int>(missing.code()),
                 missing.message().c_str());

    // Versions (spec 11.3): the cross-library fixture js-versioned.jzm holds three versions, newest first, with their
    // notes; opening it as of version 0 sees that version's three rows; a version past the newest is refused.
    {
        const std::string versioned = dir + "/js-versioned.jzm";
        jazmin::error_info ve;
        jazmin::reader rv = jazmin::open(versioned.c_str(), jazmin::open_options(), ve);
        check(!ve, "open js-versioned.jzm");
        const std::string versions = rv.versions_json(ve);
        check(!ve && versions.find("\"note\":\"first write\"") != std::string::npos, "versions_json lists the notes");
        const std::string::size_type newest = versions.find("\"version\":2,");
        const std::string::size_type oldest = versions.find("\"version\":0,");
        check(newest != std::string::npos && oldest != std::string::npos && newest < oldest,
              "versions are newest first");

        jazmin::error_info ae;
        jazmin::reader r0 = jazmin::open(versioned.c_str(), jazmin::open_options().as_of(0), ae);
        check(!ae, "open js-versioned.jzm as of version 0");
        check(!ae && r0.count(ae) == 3, "as of version 0 the file had three rows");

        jazmin::error_info pe;
        jazmin::reader rp = jazmin::open(versioned.c_str(), jazmin::open_options().as_of(9), pe);
        check(pe.failed() && pe.code() == jazmin::kind::validation, "a version past the newest is a validation error");
    }

    // Writing: create a small file with the writer, give it rows as CSV (no Arrow needed here), and read it back.
    // A distinct name per build so the two smoke variants do not race for one path.
#if defined(JAZMIN_NO_EXCEPTIONS)
    const std::string out_path = "smoke-write-noexc.jzm";
#else
    const std::string out_path = "smoke-write.jzm";
#endif
    std::remove(out_path.c_str());
    {
        jazmin::error_info we;
        jazmin::write_options wo;
        wo.options(R"({"columns":[{"name":"id","type":"int"},{"name":"name","type":"string"}]})");
        jazmin::writer w = jazmin::create(out_path.c_str(), wo, we);
        check(!we, "create a new file");
        const std::string csv = "id,name\n1,Ann\n2,Bob\n3,Thabo\n";
        const auto* csv_bytes = reinterpret_cast<const std::uint8_t*>(csv.data());
        w.csv(nullptr, "insert", csv_bytes, csv.size(), nullptr, we);
        check(!we, "write three rows as CSV");
        w.csv(nullptr, "insert", nullptr, 0, nullptr, we);  // a NULL, zero-length piece ends the text
        check(!we, "end the CSV text");
        const std::string done = w.finish(we);
        check(!we && !done.empty(), "finish gives the result JSON");
    }
    {
        jazmin::error_info re;
        jazmin::reader rw = jazmin::open(out_path.c_str(), jazmin::open_options(), re);
        check(!re, "open the file just written");
        const std::uint64_t written_rows = rw.count(re);
        check(!re && written_rows == 3, "the written file has three rows");
        std::fprintf(stdout, "  written rows: %llu\n", static_cast<unsigned long long>(written_rows));
    }
    std::remove(out_path.c_str());

    jazmin::error_info ge;
    const std::string new_key = jazmin::generate("key", nullptr, ge);
    check(!ge && new_key.rfind("jzk1-", 0) == 0, "generate(\"key\") gives a jzk1- key");

    if (failures == 0) {
        std::fprintf(stdout, "SMOKE OK\n");
        return 0;
    }
    std::fprintf(stderr, "SMOKE FAILED (%d checks)\n", failures);
    return 1;
}
