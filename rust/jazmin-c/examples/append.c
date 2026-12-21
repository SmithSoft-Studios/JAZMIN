/* Adds rows to a JAZMIN file from C, without writing the file again: the rows of an Arrow stream in a file (as
 * examples/read.c writes one), whose columns are those of the file's first table.
 *
 *   append <rows.arrows> <file.jzm> [<key column>]      a key for the file, if it has one, in the variable JAZMIN_KEY
 *
 * With a key column the rows are upserted: a row replaces the row with the same value in that column, and is added
 * when there is none. rust/jazmin-c/README.md says how to build it. */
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

int main(int count, char **arguments) {
    static unsigned char piece[65536];
    char options[1024];
    const char *how = count > 3 ? "upsert" : "insert";
    jazmin_writer *writer;
    jazmin_buffer done;
    jazmin_error *error;
    size_t length;
    FILE *in;

    if (count < 3) {
        fprintf(stderr, "usage: append <rows.arrows> <file.jzm> [<key column>]\n");
        return 2;
    }
    in = fopen(arguments[1], "rb");
    if (in == NULL) {
        perror(arguments[1]);
        return 1;
    }
    /* The column's name is put into JSON as it is: an example, for names without quotes or backslashes. */
    if (count > 3 && snprintf(options, sizeof options, "{\"keyColumns\": [\"%s\"]}", arguments[3]) >= (int)sizeof options) {
        fprintf(stderr, "The column's name is too long for this example\n");
        return 1;
    }

    /* The file is locked from here until the append is finished, or the writer freed: no other program changes it
     * meanwhile. It stays as it is until jazmin_writer_finish. */
    check(jazmin_append(arguments[2], getenv("JAZMIN_KEY"), NULL, NULL, count > 3 ? options : NULL, &writer, &error), &error);
    while ((length = fread(piece, 1, sizeof piece, in)) > 0) {
        check(jazmin_writer_rows(writer, NULL, how, piece, length, &error), &error);
    }
    fclose(in);
    check(jazmin_writer_finish(writer, &done, &error), &error);
    printf("%s\n", (const char *)done.data);
    jazmin_buffer_free(&done);
    jazmin_writer_free(writer);
    return 0;
}
