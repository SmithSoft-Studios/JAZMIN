/* Times new keys through the C interface: a file with a key written again under another key, or a shared file under
 * a new owner key with a new access key for every grant. Each run starts from the keys the run before made.
 *   gcc -O2 -I../jazmin-c/include c-rotate.c -o c-rotate -L../target/release -ljazmin_c -Wl,-rpath,../target/release
 *   ./c-rotate key <file.jzm> <key> [times]
 *   ./c-rotate owner <file.jzm> <owner key> [times]   (Linux: the most memory the process had is asked of the system) */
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
    char key[256];
    if (count < 4 || strlen(arguments[3]) >= sizeof key) {
        fprintf(stderr, "usage: c-rotate key|owner <file.jzm> <key> [times]\n");
        return 2;
    }
    int owner = strcmp(arguments[1], "owner") == 0;
    int times = count > 4 ? atoi(arguments[4]) : 5;
    double least = 1e18, most = 0;
    int grants = 0;
    strcpy(key, arguments[3]);
    long before = peak_kb();
    for (int i = 0; i < times; i++) {
        jazmin_error *error;
        jazmin_buffer answer, next;
        double start;
        if (owner) {
            jazmin_secrets *made;
            check(jazmin_secrets_new(&made, &error), &error);
            start = now();
            check(jazmin_rotate_owner_key(arguments[2], key, NULL, made, &answer, &error), &error);
            check(jazmin_secrets_get(made, "ownerKey", &next, &error), &error);
            double took = now() - start;
            least = took < least ? took : least;
            most = took > most ? took : most;
            grants = 0;
            for (const char *at = (const char *)answer.data; (at = strstr(at, "\"previous\"")) != NULL; at++) {
                grants++;
            }
            jazmin_secrets_free(made);
        } else {
            check(jazmin_generate("key", NULL, &next, &error), &error);
            start = now();
            check(jazmin_rotate_key(arguments[2], key, NULL, (const char *)next.data, NULL, NULL, &answer, &error), &error);
            double took = now() - start;
            least = took < least ? took : least;
            most = took > most ? took : most;
        }
        strcpy(key, (const char *)next.data);
        jazmin_buffer_free(&next);
        jazmin_buffer_free(&answer);
    }
    printf("%s, %d runs: %.0f to %.0f ms; the process had at most %.1f MB before and %.1f MB after", owner ? "a new owner key" : "another key", times,
           least, most, before / 1024.0, peak_kb() / 1024.0);
    if (owner) {
        printf("; %d grants each got a new key", grants);
    }
    printf("\n%s\n", key); /* the key that opens the file now, for the next program */
    return 0;
}
