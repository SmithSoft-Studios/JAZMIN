/* CSV text to and from a JAZMIN file, from C, a block at a time: neither is ever held whole.
 *
 *   csv from <rows.csv> <file.jzm> [<delimiter>]     a new file from CSV text (UTF-8), whose first record names the columns
 *   csv to <file.jzm> <rows.csv> [<delimiter>]       the rows of a file's first table as CSV text
 *
 * A key for the file, if it has one or is to have one, in the variable JAZMIN_KEY. rust/jazmin-c/README.md says how to
 * build it. */
#include "jazmin.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void check(jazmin_status status, jazmin_error **error) {
    if (status != JAZMIN_OK) {
        fprintf(stderr, "Error %d: %s\n", (int)status, jazmin_error_message(*error));
        jazmin_error_free(*error);
        exit(1);
    }
}

/* A new file from CSV text. The text is read twice: once for its columns, which are worked out from every record,
 * and once for its rows. */
static void from_csv(const char *csv, const char *file, const char *options) {
    static unsigned char piece[65536];
    static char create[65536];
    jazmin_writer *writer;
    jazmin_buffer columns, done;
    jazmin_error *error;
    size_t length;
    FILE *in;

    check(jazmin_csv_columns(NULL, 0, csv, options, &columns, &error), &error);
    if (snprintf(create, sizeof create, "{\"columns\": %s}", (const char *)columns.data) >= (int)sizeof create) {
        fprintf(stderr, "The CSV text has more columns than this example has room for\n");
        exit(1);
    }
    jazmin_buffer_free(&columns);

    in = fopen(csv, "rb");
    if (in == NULL) {
        perror(csv);
        exit(1);
    }
    /* Nothing is at the file's path until jazmin_writer_finish. */
    check(jazmin_create(file, getenv("JAZMIN_KEY"), NULL, NULL, create, &writer, &error), &error);
    while ((length = fread(piece, 1, sizeof piece, in)) > 0) {
        check(jazmin_writer_csv(writer, NULL, "insert", piece, length, options, &error), &error);
    }
    fclose(in);
    /* CSV has no mark for its end: data NULL says that this was all of the text. */
    check(jazmin_writer_csv(writer, NULL, "insert", NULL, 0, options, &error), &error);
    check(jazmin_writer_finish(writer, &done, &error), &error);
    printf("%s\n", (const char *)done.data);
    jazmin_buffer_free(&done);
    jazmin_writer_free(writer);
}

/* The rows of a file's first table as CSV text. */
static void to_csv(const char *file, const char *csv, const char *options) {
    jazmin_reader *reader;
    jazmin_stream *stream;
    jazmin_buffer piece;
    jazmin_error *error;
    FILE *out;

    check(jazmin_open_path(file, getenv("JAZMIN_KEY"), NULL, NULL, NULL, &reader, &error), &error);
    check(jazmin_export_csv(reader, NULL, NULL, options, &stream, &error), &error);
    out = fopen(csv, "wb");
    if (out == NULL) {
        perror(csv);
        exit(1);
    }
    /* The header and the first records, then more records each time, until a piece has no bytes. */
    for (;;) {
        check(jazmin_stream_next(stream, &piece, &error), &error);
        if (piece.len == 0) {
            break;
        }
        fwrite(piece.data, 1, piece.len, out);
        jazmin_buffer_free(&piece);
    }
    if (fclose(out) != 0) {
        perror(csv);
        exit(1);
    }
    jazmin_stream_free(stream);
    jazmin_reader_free(reader);
}

int main(int count, char **arguments) {
    char options[64];
    const char *given = NULL;

    if (count < 4 || (strcmp(arguments[1], "from") != 0 && strcmp(arguments[1], "to") != 0)) {
        fprintf(stderr, "usage: csv from <rows.csv> <file.jzm> [<delimiter>]\n       csv to <file.jzm> <rows.csv> [<delimiter>]\n");
        return 2;
    }
    /* The delimiter is put into JSON as it is: an example, for one that is not a quote or a backslash. */
    if (count > 4) {
        snprintf(options, sizeof options, "{\"delimiter\": \"%.8s\"}", arguments[4]);
        given = options;
    }
    if (strcmp(arguments[1], "from") == 0) {
        from_csv(arguments[2], arguments[3], given);
    } else {
        to_csv(arguments[2], arguments[3], given);
    }
    return 0;
}
