/* Reads a JAZMIN file from C: what is in it, some rows as JSON, and all rows as an Arrow stream in a file, which every
 * Arrow library reads (in Python: pyarrow.ipc.open_stream("rows.arrows").read_all()).
 *
 *   read <file.jzm> [<rows.arrows> [<query as JSON>]]
 *
 * A key, if the file has one, is taken from the environment variable JAZMIN_KEY. The query chooses the rows and the
 * columns, and how masked columns are given: read pay.jzm rows.arrows '{"masked": "merge"}' gives each as one column,
 * as viewers show it, where the file stores it as two or three.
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
    jazmin_stream *stream;
    jazmin_buffer buffer;
    jazmin_error *error;
    uint64_t rows;

    if (count < 2) {
        fprintf(stderr, "usage: read <file.jzm> [<rows.arrows> [<query as JSON>]]\n");
        return 2;
    }
    check(jazmin_open_path(arguments[1], getenv("JAZMIN_KEY"), NULL, NULL, NULL, &reader, &error), &error);

    /* What is in the file, as JSON. */
    check(jazmin_describe(reader, "file", &buffer, &error), &error);
    printf("%s\n", (const char *)buffer.data);
    jazmin_buffer_free(&buffer);

    check(jazmin_count(reader, NULL, NULL, &rows, &error), &error);
    printf("%llu rows in the first table\n", (unsigned long long)rows);

    /* Rows as an Arrow stream, a piece at a time: however large the table, one piece is in memory. A query can give
     * a filter, columns and a limit: {"filter": {"country": "ZA"}, "select": ["id", "name"], "limit": 10}, and ask
     * for each masked column as one column: {"masked": "merge"}. */
    if (count > 2) {
        FILE *out = fopen(arguments[2], "wb");
        size_t written = 0;
        if (out == NULL) {
            perror(arguments[2]);
            return 1;
        }
        check(jazmin_query(reader, NULL, count > 3 ? arguments[3] : NULL, &stream, &error), &error);
        for (;;) {
            check(jazmin_stream_next(stream, &buffer, &error), &error);
            if (buffer.len == 0) {
                break;
            }
            written += fwrite(buffer.data, 1, buffer.len, out);
            jazmin_buffer_free(&buffer);
        }
        jazmin_stream_free(stream);
        fclose(out);
        printf("%llu bytes of Arrow stream in %s\n", (unsigned long long)written, arguments[2]);
    }
    jazmin_reader_free(reader);
    return 0;
}
