/* Change files, from C: what the holder of a key wants changed in a JAZMIN file, written to a small file of its own
 * that the file's owner applies. The file's document must let rows change: its settings ("package") have "edit".
 *
 *   changes make  <file.jzm> <changes as JSON> <change file to write>
 *   changes apply <file.jzm> <change file> [<options as JSON>]
 *
 * A key for the file, if it has one, is in the variable JAZMIN_KEY: to make a change file of a shared file, the
 * sender's access key; to apply one, the owner key.
 *
 *   changes make  claims.jzm '{"update": [{"id": 7, "status": "closed"}], "delete": [{"id": 3}]}' mine.jzc
 *   changes apply claims.jzm mine.jzc '{"dryRun": true}'
 *
 * rust/jazmin-c/README.md says how to build it, and what applying gives. */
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

int main(int count, char **arguments) {
    const char *key = getenv("JAZMIN_KEY");
    jazmin_buffer buffer;
    jazmin_error *error;
    FILE *file;

    if (count == 5 && strcmp(arguments[1], "make") == 0) {
        jazmin_reader *reader;
        check(jazmin_open_path(arguments[2], key, NULL, NULL, NULL, &reader, &error), &error);
        /* The values the sender saw are taken from the reader: the owner sees which rows changed since. A file with a
         * key of its own gives that key to seal the change file with; a shared file's access key needs none here. */
        check(jazmin_write_changes(reader, arguments[3], key, NULL, &buffer, &error), &error);
        jazmin_reader_free(reader);
        file = fopen(arguments[4], "wb");
        if (file == NULL || fwrite(buffer.data, 1, buffer.len, file) != buffer.len || fclose(file) != 0) {
            fprintf(stderr, "Could not write %s\n", arguments[4]);
            return 1;
        }
        printf("%lu bytes\n", (unsigned long)buffer.len);
        jazmin_buffer_free(&buffer);
        return 0;
    }
    if ((count == 4 || count == 5) && strcmp(arguments[1], "apply") == 0) {
        static uint8_t change[1 << 20];
        size_t len;
        file = fopen(arguments[3], "rb");
        if (file == NULL) {
            fprintf(stderr, "Could not read %s\n", arguments[3]);
            return 1;
        }
        len = fread(change, 1, sizeof change, file);
        fclose(file);
        /* What was applied, what was held because the row changed meanwhile ("conflicts"), and what the document or
         * the sender's grant does not allow ("refused"). */
        check(jazmin_apply_changes(arguments[2], change, len, key, NULL, count == 5 ? arguments[4] : NULL, &buffer, &error), &error);
        printf("%s\n", (const char *)buffer.data);
        jazmin_buffer_free(&buffer);
        return 0;
    }
    fprintf(stderr, "usage: changes make <file.jzm> <changes as JSON> <change file>\n"
                    "       changes apply <file.jzm> <change file> [<options as JSON>]\n");
    return 2;
}
