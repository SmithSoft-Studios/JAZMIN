/* Times CSV through the C interface: a CSV file made into a JAZMIN file (its columns worked out, then its text given
 * 64 KiB at a time), and that file's rows written as CSV text again, a piece at a time. Nothing is held whole.
 *   gcc -O2 -I../jazmin-c/include c-csv.c -o c-csv -L../target/release -ljazmin_c -Wl,-rpath,../target/release
 *   ./c-csv <rows.csv> <out.jzm> <back.csv> [times]   (Linux: the most memory the process had is asked of the system) */
#define _GNU_SOURCE
#include "jazmin.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <time.h>

static double now(void) {
    struct timespec at;
    clock_gettime(CLOCK_MONOTONIC, &at);
    return at.tv_sec * 1e3 + at.tv_nsec / 1e6;
}

static long peak_kb(void) {
    struct rusage usage;
    getrusage(RUSAGE_SELF, &usage);
    return usage.ru_maxrss;
}

static void check(jazmin_status status, jazmin_error **error) {
    if (status != JAZMIN_OK) {
        fprintf(stderr, "Error %d: %s\n", (int)status, jazmin_error_message(*error));
        exit(1);
    }
}

int main(int count, char **arguments) {
    static unsigned char block[64 * 1024];
    if (count < 4) {
        fprintf(stderr, "usage: c-csv <rows.csv> <out.jzm> <back.csv> [times]\n");
        return 2;
    }
    long before = peak_kb();
    int times = count > 4 ? atoi(arguments[4]) : 5;
    for (int i = 0; i < times; i++) {
        jazmin_error *error;
        jazmin_buffer columns, done, piece;
        jazmin_writer *writer;
        jazmin_reader *reader;
        jazmin_stream *stream;
        unsigned long long bytes = 0;
        size_t length;

        double start = now();
        check(jazmin_csv_columns(NULL, 0, arguments[1], NULL, &columns, &error), &error);
        char *options = malloc(columns.len + 32);
        snprintf(options, columns.len + 32, "{\"columns\": %.*s}", (int)columns.len, (const char *)columns.data);
        jazmin_buffer_free(&columns);
        check(jazmin_create(arguments[2], NULL, NULL, NULL, options, &writer, &error), &error);
        free(options);
        FILE *in = fopen(arguments[1], "rb");
        while ((length = fread(block, 1, sizeof block, in)) > 0) {
            check(jazmin_writer_csv(writer, NULL, "insert", block, length, NULL, &error), &error);
        }
        fclose(in);
        check(jazmin_writer_csv(writer, NULL, "insert", NULL, 0, NULL, &error), &error);
        check(jazmin_writer_finish(writer, &done, &error), &error);
        jazmin_buffer_free(&done);
        jazmin_writer_free(writer);
        double read = now() - start;
        long after_read = peak_kb();

        start = now();
        check(jazmin_open_path(arguments[2], NULL, NULL, NULL, NULL, &reader, &error), &error);
        check(jazmin_export_csv(reader, NULL, NULL, NULL, &stream, &error), &error);
        FILE *out = fopen(arguments[3], "wb");
        for (;;) {
            check(jazmin_stream_next(stream, &piece, &error), &error);
            if (piece.len == 0) {
                break;
            }
            bytes += fwrite(piece.data, 1, piece.len, out);
            jazmin_buffer_free(&piece);
        }
        fclose(out);
        jazmin_stream_free(stream);
        jazmin_reader_free(reader);
        printf("from CSV %.0f ms (peak +%.1f MB), to CSV %.0f ms and %llu bytes (peak +%.1f MB)\n", read, (after_read - before) / 1024.0, now() - start, bytes,
               (peak_kb() - before) / 1024.0);
    }
    return 0;
}
