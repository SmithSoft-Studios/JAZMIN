/* Reads a window of live rows from a JAZMIN file by its position, as an Arrow stream, with jazmin_get_rows: a page
 * for a virtualized data grid that scrolls to any row. It is a convenience for jazmin_query with an offset and a
 * limit, and gives the same bytes. Every Arrow library reads the stream (in Python:
 * pyarrow.ipc.open_stream("window.arrows").read_all()).
 *
 *   window <file.jzm> <start> <count> [<window.arrows>]
 *
 * A key, if the file has one, is taken from the environment variable JAZMIN_KEY. These are live-row positions:
 * deleted rows are not counted and not given. A start at or past the live row count gives a valid empty stream (the
 * schema, no rows); count is clamped to the live rows from start on, so an overrun never fails.
 *
 * rust/jazmin-c/README.md says how to build it. */
#include "jazmin.h"

#include <stdio.h>
#include <stdlib.h>

/* Ends the program with the library's message when a call failed. It takes the address of the error: C may work out
 * the arguments in any order, so the error itself could be read before the call has set it. */
static void check(jazmin_status status, jazmin_error **error) {
    if (status != JAZMIN_OK) {
        fprintf(stderr, "Error %d: %s\n", (int)status, jazmin_error_message(*error));
        jazmin_error_free(*error);
        exit(1);
    }
}

int main(int count, char **arguments) {
    jazmin_reader *reader;
    jazmin_buffer buffer;
    jazmin_error *error;
    uint64_t rows, start, window;

    if (count < 4) {
        fprintf(stderr, "usage: window <file.jzm> <start> <count> [<window.arrows>]\n");
        return 2;
    }
    start = strtoull(arguments[2], NULL, 10);
    window = strtoull(arguments[3], NULL, 10);
    check(jazmin_open_path(arguments[1], getenv("JAZMIN_KEY"), NULL, NULL, NULL, &reader, &error), &error);

    check(jazmin_count(reader, NULL, NULL, &rows, &error), &error);
    printf("%llu live rows in the first table; a window of up to %llu from live row %llu\n", (unsigned long long)rows,
           (unsigned long long)window, (unsigned long long)start);

    /* The window as one whole Arrow IPC stream (the schema, a record batch of the window's rows unless it is empty,
     * the end). It is in memory at once, so read a page at a time, not the whole table. */
    check(jazmin_get_rows(reader, NULL, start, window, &buffer, &error), &error);
    printf("%llu bytes of Arrow stream for the window\n", (unsigned long long)buffer.len);
    if (count > 4) {
        FILE *out = fopen(arguments[4], "wb");
        if (out == NULL) {
            perror(arguments[4]);
            jazmin_buffer_free(&buffer);
            jazmin_reader_free(reader);
            return 1;
        }
        fwrite(buffer.data, 1, buffer.len, out);
        fclose(out);
        printf("written to %s\n", arguments[4]);
    }
    jazmin_buffer_free(&buffer);
    jazmin_reader_free(reader);
    return 0;
}
