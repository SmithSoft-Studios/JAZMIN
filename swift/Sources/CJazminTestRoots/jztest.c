#include "jztest.h"

#include <stdlib.h>
#include <string.h>

#include "jazmin.h" // the real C interface (copied in beside this file at build time, like Sources/CJazmin/jazmin.h)

// jazmin_test_verify_publisher is not in jazmin.h (it trusts caller-supplied roots and is built only with
// --features test-roots), so declare it here, matching rust/jazmin-c/src/lib.rs.
jazmin_status jazmin_test_verify_publisher(const char *path, const char *key, const char *password,
                                           const char *options_json, const jazmin_buffer *roots, size_t roots_len,
                                           const char *arc, int64_t at, jazmin_buffer *out, jazmin_error **error);

int32_t jztest_verify_publisher(const char *path, const char *key, const char *password, const char *options_json,
                                const uint8_t *roots_blob, const size_t *roots_lens, size_t roots_count,
                                const char *arc, int64_t at, uint8_t **out, size_t *out_len, char **err) {
    *out = NULL;
    *out_len = 0;
    *err = NULL;

    jazmin_buffer *roots = NULL;
    if (roots_count > 0) {
        roots = (jazmin_buffer *)calloc(roots_count, sizeof(jazmin_buffer));
        size_t offset = 0;
        for (size_t i = 0; i < roots_count; i++) {
            roots[i].data = roots_blob + offset;
            roots[i].len = roots_lens[i];
            roots[i].owner = NULL;
            offset += roots_lens[i];
        }
    }

    jazmin_buffer result;
    memset(&result, 0, sizeof(result));
    jazmin_error *error = NULL;
    jazmin_status status = jazmin_test_verify_publisher(path, key, password, options_json, roots, roots_count, arc, at,
                                                        &result, &error);
    free(roots);

    if (status == JAZMIN_OK) {
        *out_len = result.len;
        *out = (uint8_t *)malloc(result.len > 0 ? result.len : 1);
        if (result.len > 0) {
            memcpy(*out, result.data, result.len);
        }
        jazmin_buffer_free(&result);
    } else {
        const char *message = error != NULL ? jazmin_error_message(error) : "failed";
        if (message == NULL) {
            message = "failed";
        }
        size_t length = strlen(message);
        *err = (char *)malloc(length + 1);
        memcpy(*err, message, length + 1);
        jazmin_error_free(error);
    }
    return status;
}

void jztest_free(void *p) { free(p); }
