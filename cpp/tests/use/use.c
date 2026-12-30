/* A smallest program that uses the JAZMIN C library from a built archive alone, to prove the archive links and runs.
 * It calls the two functions that need no file: the library's version string and its interface version, and checks the
 * interface version is the one the header it was built against declares. Built in CI with CMake (find_package) and with
 * pkg-config, against an archive and nothing else (.github/workflows/c-package.yml). */
#include <jazmin.h>

#include <stdio.h>

int main(void) {
    const char *version = jazmin_version();
    uint32_t abi = jazmin_abi_version();
    printf("JAZMIN C library %s, interface version %u\n", version ? version : "(none)", abi);
    if (abi != JAZMIN_ABI_VERSION) {
        fprintf(stderr, "interface version %u is not the %u this program was built for\n", abi, JAZMIN_ABI_VERSION);
        return 1;
    }
    return 0;
}
