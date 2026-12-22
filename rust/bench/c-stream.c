/* Times the C interface: opens a file and reads its first table as an Arrow stream, a piece at a time, keeping none.
 *   gcc -O2 -I../jazmin-c/include c-stream.c -o c-stream -L../target/release -ljazmin_c -Wl,-rpath,../target/release
 *   ./c-stream <file.jzm> [times] [query_json]      (Linux: the most memory the process had is asked of the system)
 * The key is taken from JAZMIN_KEY. A lock is opened first when JAZMIN_LOCK names one, with the password in
 * JAZMIN_LOCK_PASSWORD: for a query that asks for each masked column as one column, {"masked":"merge"}. */
#define _GNU_SOURCE
#include "jazmin.h"

#include <stdio.h>
#include <stdlib.h>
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
    long before = peak_kb();
    int times = count > 2 ? atoi(arguments[2]) : 5;
    const char *query = count > 3 ? arguments[3] : NULL;
    for (int i = 0; i < times; i++) {
        jazmin_reader *reader;
        jazmin_stream *stream;
        jazmin_buffer piece;
        jazmin_error *error;
        unsigned long long bytes = 0, pieces = 0;
        double start = now();
        check(jazmin_open_path(arguments[1], getenv("JAZMIN_KEY"), NULL, NULL, NULL, &reader, &error), &error);
        if (getenv("JAZMIN_LOCK")) {
            check(jazmin_unlock(reader, getenv("JAZMIN_LOCK"), getenv("JAZMIN_LOCK_PASSWORD"), NULL, &error), &error);
        }
        check(jazmin_query(reader, NULL, query, &stream, &error), &error);
        for (;;) {
            check(jazmin_stream_next(stream, &piece, &error), &error);
            if (piece.len == 0) {
                break;
            }
            bytes += piece.len;
            pieces++;
            jazmin_buffer_free(&piece);
        }
        jazmin_stream_free(stream);
        jazmin_reader_free(reader);
        printf("%.0f ms, %llu bytes in %llu pieces, peak +%.1f MB\n", now() - start, bytes, pieces, (peak_kb() - before) / 1024.0);
    }
    return 0;
}
