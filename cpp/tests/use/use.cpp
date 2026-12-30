// Uses the C++ header jazmin.hpp from a built archive alone (find_package -> jazmin::jazmin), to prove the header
// ships in the archive and links against the C library. It opens no file: it touches a C++ type from the header and
// calls the library's interface-version function, then checks it matches the header the program was built against.
#include <jazmin.hpp>

#include <iostream>

int main() {
    jazmin::error_info info;  // a type that only the C++ header defines
    std::cout << "JAZMIN C++ header, interface version " << jazmin_abi_version() << ", error ok "
              << (info.failed() ? "no" : "yes") << "\n";
    return jazmin_abi_version() == JAZMIN_ABI_VERSION ? 0 : 1;
}
