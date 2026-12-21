/* Writes a JAZMIN file from C: the rows of an Arrow stream in a file, as every Arrow library writes one (in Python:
 * pyarrow.ipc.new_stream("rows.arrows", table.schema)), and as examples/read.c writes one.
 *
 *   write <rows.arrows> <file.jzm>        a key to encrypt the file with, if wanted, in the variable JAZMIN_KEY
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
    static unsigned char piece[65536];
    static char options[65536];
    jazmin_writer *writer;
    jazmin_buffer buffer;
    jazmin_error *error;
    size_t length;
    FILE *in;

    if (count < 3) {
        fprintf(stderr, "usage: write <rows.arrows> <file.jzm>\n");
        return 2;
    }
    in = fopen(arguments[1], "rb");
    if (in == NULL) {
        perror(arguments[1]);
        return 1;
    }

    /* The columns of the table, from the start of the stream: its schema. They are JSON, so a program can change them
     * before it gives them: {"name": "name", "type": "string", "index": ["trigram"]} adds an index. */
    length = fread(piece, 1, sizeof piece, in);
    check(jazmin_arrow_columns(piece, length, &buffer, &error), &error);
    if (snprintf(options, sizeof options, "{\"columns\": %s}", (const char *)buffer.data) >= (int)sizeof options) {
        fprintf(stderr, "The table has too many columns for this example\n");
        return 1;
    }
    jazmin_buffer_free(&buffer);

    /* Nothing is at the file's path until it is finished: a file that is there stays as it is until then. */
    check(jazmin_create(arguments[2], getenv("JAZMIN_KEY"), NULL, NULL, options, &writer, &error), &error);

    /* The stream, a piece at a time, cut wherever the reading cuts it: however large it is, one piece and about one
     * chunk of rows are in memory. */
    while (length > 0) {
        check(jazmin_writer_rows(writer, NULL, "insert", piece, length, &error), &error);
        length = fread(piece, 1, sizeof piece, in);
    }
    fclose(in);

    check(jazmin_writer_finish(writer, &buffer, &error), &error);
    printf("%s\n", (const char *)buffer.data);
    jazmin_buffer_free(&buffer);
    jazmin_writer_free(writer);
    return 0;
}
