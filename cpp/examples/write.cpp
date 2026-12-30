// JAZMIN for C++ with Arrow: build an arrow::Table and write it to a .jzm file through jazmin_arrow.hpp.
//
// This needs Apache Arrow C++ (unlike quickstart.cpp, which uses no Arrow library). With CMake, link the package's
// jazmin::arrow target. By hand, add the jazmin includes and Arrow's flags from pkg-config, for example:
//   c++ -std=c++17 -I cpp/include -I rust/jazmin-c/include $(pkg-config --cflags arrow) cpp/examples/write.cpp
//       -o write -L rust/target/release -ljazmin_c $(pkg-config --libs arrow)
// then run it with the C library on the loader path:
//   LD_LIBRARY_PATH=rust/target/release ./write people.jzm

#include <jazmin_arrow.hpp>

#include <arrow/api.h>

#include <cstdlib>
#include <iostream>
#include <memory>
#include <string>
#include <vector>

namespace {

void check(const arrow::Status& status, const char* what) {
    if (!status.ok()) {
        std::cerr << what << ": " << status.ToString() << "\n";
        std::exit(1);
    }
}

// Three people: an int id, and two string columns.
std::shared_ptr<arrow::Table> people() {
    arrow::Int64Builder id;
    arrow::StringBuilder name;
    arrow::StringBuilder country;
    check(id.AppendValues(std::vector<int64_t>{1, 2, 3}), "append id");
    check(name.AppendValues(std::vector<std::string>{"Ann", "Bo", "Cy"}), "append name");
    check(country.AppendValues(std::vector<std::string>{"ZA", "NL", "ZA"}), "append country");

    std::shared_ptr<arrow::Array> id_array;
    std::shared_ptr<arrow::Array> name_array;
    std::shared_ptr<arrow::Array> country_array;
    check(id.Finish(&id_array), "finish id");
    check(name.Finish(&name_array), "finish name");
    check(country.Finish(&country_array), "finish country");

    std::shared_ptr<arrow::Schema> schema = arrow::schema({
        arrow::field("id", arrow::int64()),
        arrow::field("name", arrow::utf8()),
        arrow::field("country", arrow::utf8()),
    });
    return arrow::Table::Make(schema, {id_array, name_array, country_array});
}

}  // namespace

int main(int argc, char** argv) {
    if (argc < 2) {
        std::cerr << "usage: write <path.jzm>\n";
        return 2;
    }
    const char* path = argv[1];

    try {
        std::shared_ptr<arrow::Table> table = people();

        // The columns a JAZMIN table needs for this Arrow data, read from the schema, then the file's options.
        const std::string columns = jazmin::arrow::columns(*table);
        const std::string options = "{\"columns\":" + columns + "}";

        jazmin::writer writer = jazmin::create(path, jazmin::write_options{}.options(options));
        jazmin::arrow::rows(writer, nullptr, "insert", *table);
        const std::string result = writer.finish();

        std::cout << "wrote " << table->num_rows() << " rows to " << path << "\n";
        std::cout << "result " << result << "\n";
        return 0;
    } catch (const jazmin::error& e) {
        std::cerr << "jazmin error (" << static_cast<int>(e.code()) << "): " << e.what() << "\n";
        return 1;
    }
}
