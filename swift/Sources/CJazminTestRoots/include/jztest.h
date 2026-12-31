#ifndef JZTEST_H
#define JZTEST_H

#include <stddef.h>
#include <stdint.h>

// A test-only shim over jazmin_test_verify_publisher (spec 4.4), the entry that trusts caller-supplied roots. That
// function is deliberately not in the public header and is present only in a `--features test-roots` build of the C
// library; the conformance tests build the library that way and link this shim. See jztest.c.
//
// The shim's boundary uses only primitive C types so Swift never sees the jazmin_* structs through a second module
// (which would clash with the CJazmin module's own copies). The roots come as one concatenated blob plus the length of
// each, in order.
//
// Returns the C library's jazmin_status (0 is success). On success, *out points at a malloc'd JSON buffer of *out_len
// bytes; on failure, *err points at a malloc'd, NUL-terminated message. Free either with jztest_free.
int32_t jztest_verify_publisher(const char *path, const char *key, const char *password, const char *options_json,
                                const uint8_t *roots_blob, const size_t *roots_lens, size_t roots_count,
                                const char *arc, int64_t at, uint8_t **out, size_t *out_len, char **err);

// Frees a buffer or message jztest_verify_publisher handed back.
void jztest_free(void *p);

#endif
