// A short tour of jazmin.hpp (the C++ header): write a JAZMIN file, then read it back. It needs no Arrow library —
// rows go in as CSV text and come out as JSON text. See docs/USER-GUIDE.md section 32.
//
// Build it against a C library built from rust/jazmin-c (a released build embeds one; from a checkout, name it):
//   cargo build --release --package jazmin-c   (in rust/, makes target/release/libjazmin_c.{so,dylib})
//   c++ -std=c++17 -I cpp/include -I rust/jazmin-c/include cpp/examples/quickstart.cpp -o quickstart -L rust/target/release -ljazmin_c
//   LD_LIBRARY_PATH=rust/target/release ./quickstart /tmp/people.jzm
//
// Prints a numbered line for each thing it shows; exits non-zero on any error.

#include <jazmin.hpp>

#include <cstdint>
#include <cstdio>
#include <string>

int main(int argc, char** argv) {
    const std::string path = argc > 1 ? argv[1] : "people.jzm";
    try {
        // 1. Write a new plain file: three columns, three rows, from CSV text (no Arrow library needed). Create makes
        //    the writer; the CSV piece adds the rows (its header names the columns); Finish does the work and reports
        //    it. Give Key or Password in the options to encrypt; here the file is plain.
        jazmin::write_options options;
        options.options(
            R"({"columns":[{"name":"id","type":"int"},{"name":"name","type":"string"},{"name":"country","type":"string"}]})");
        jazmin::writer writer = jazmin::create(path.c_str(), options);
        const std::string csv = "id,name,country\n1,Ann,ZA\n2,Bo,ZA\n3,Cy,GB\n";
        writer.csv(nullptr, "insert", reinterpret_cast<const std::uint8_t*>(csv.data()), csv.size(), nullptr);
        writer.csv(nullptr, "insert", nullptr, 0, nullptr);  // an empty piece ends the CSV text
        const std::string wrote = writer.finish();           // [{"table":"","rowCount":3,"inserted":3,...}]
        std::printf("1. wrote %s -> %s\n", path.c_str(), wrote.c_str());

        // 2. Open it (RAII: the reader frees itself) and describe it: tables, columns, row counts, indexes, encryption.
        jazmin::reader reader = jazmin::open(path);
        std::printf("2. file: %s\n", reader.describe_json("file").c_str());

        // 3. Count every row, and count a filtered set (the filters of section 8, as JSON text).
        const std::uint64_t all = reader.count();
        const std::uint64_t za = reader.count(jazmin::query().filter(R"({"country": "ZA"})"));
        std::printf("3. %llu rows, %llu in ZA\n", static_cast<unsigned long long>(all),
                    static_cast<unsigned long long>(za));

        // 4. Read rows as JSON text in a shape you choose (section 21) — again, no Arrow library needed. For rows as
        //    an Arrow IPC stream, query() gives the bytes and the optional jazmin_arrow.hpp decodes them.
        const std::string rows = reader.export_shape(nullptr, R"({"$rows": {"id": "id", "name": "name"}, "$limit": 2})");
        std::printf("4. first rows: %s\n", rows.c_str());

        return 0;
    } catch (const jazmin::error& e) {
        std::fprintf(stderr, "jazmin error: %s\n", e.what());
        return 1;
    }
}
