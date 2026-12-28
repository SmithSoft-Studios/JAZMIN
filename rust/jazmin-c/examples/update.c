/* Writes a JAZMIN file again with changes, from C: rows deleted or set, tables renamed or removed, metadata added,
 * and in a shared file locks and masks changed. What a file's first version cannot be given by an append.
 *
 *   update <file.jzm> [<options as JSON>]      a key for the file, if it has one, in the variable JAZMIN_KEY
 *
 *   update people.jzm '{"tables": {"": {"delete": {"country": "ZW"}, "set": {"active": false}, "where": {"score": {"lt": 0}}}}}'
 *
 * With no options the file is written again as it is, which also leaves out the rows its appends deleted.
 * rust/jazmin-c/README.md says how to build it, and what the options are. */
#include "jazmin.h"

#include <stdio.h>
#include <stdlib.h>

static void check(jazmin_status status, jazmin_error **error) {
    if (status != JAZMIN_OK) {
        fprintf(stderr, "Error %d: %s\n", (int)status, jazmin_error_message(*error));
        jazmin_error_free(*error);
        exit(1);
    }
}

/* Printed as the rewrite goes: the stage ("sort", "write" or "indexes"), how far it is, and the rows to reach when
 * that is known (an update knows them, unless it adds tables). Returning non-zero would stop the update and leave the
 * file as it was; returning 0 goes on. */
static int32_t report(void *ctx, const char *stage, uint64_t done, const uint64_t *total) {
    (void)ctx;
    if (total != NULL) {
        fprintf(stderr, "  %s: %llu of %llu\n", stage, (unsigned long long)done, (unsigned long long)*total);
    } else {
        fprintf(stderr, "  %s: %llu\n", stage, (unsigned long long)done);
    }
    return 0;
}

int main(int count, char **arguments) {
    jazmin_writer *writer;
    jazmin_buffer done;
    jazmin_error *error;

    if (count < 2) {
        fprintf(stderr, "usage: update <file.jzm> [<options as JSON>]\n");
        return 2;
    }
    /* The file is locked from here until the update is finished, or the writer freed: no other program changes it
     * meanwhile. Rows to add would be given here with jazmin_writer_rows, as examples/append.c gives them. */
    check(jazmin_update(arguments[1], getenv("JAZMIN_KEY"), NULL, NULL, count > 2 ? arguments[2] : NULL, &writer, &error), &error);
    /* How far the rewrite is, and a way to stop it, printed to stderr: set before finish, which does the writing. */
    check(jazmin_writer_on_progress(writer, report, NULL, &error), &error);
    /* The new version is written beside the file and put in its place: the file is whole at every moment. */
    check(jazmin_writer_finish(writer, &done, &error), &error);
    printf("%s\n", (const char *)done.data);
    jazmin_buffer_free(&done);
    jazmin_writer_free(writer);
    return 0;
}
