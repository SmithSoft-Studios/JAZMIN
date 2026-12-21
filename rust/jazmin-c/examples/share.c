/* Writes a JAZMIN file that is shared with an access key, from C: the rows of an Arrow stream in a file (as
 * examples/read.c writes one), divided by one of its columns. The access key reads the rows of one value of that
 * column, and a note that is stored in the file; the owner key reads everything.
 *
 *   share <rows.arrows> <file.jzm> <column> <value>      for example: share rows.arrows shared.jzm country ZA
 *
 * It prints the two keys, which are new each time. rust/jazmin-c/README.md says how to build it. */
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
    static char options[65536];
    const char *note = "Shared from C";
    jazmin_buffer owner, reader_key, columns, done;
    jazmin_secrets *secrets;
    jazmin_writer *writer;
    jazmin_error *error;
    size_t length;
    FILE *in;

    if (count < 5) {
        fprintf(stderr, "usage: share <rows.arrows> <file.jzm> <column> <value>\n");
        return 2;
    }
    in = fopen(arguments[1], "rb");
    if (in == NULL) {
        perror(arguments[1]);
        return 1;
    }

    /* The file's owner key, and an access key that is made with it. */
    check(jazmin_generate("key", NULL, &owner, &error), &error);
    check(jazmin_generate("accessKey", (const char *)owner.data, &reader_key, &error), &error);

    /* No key goes into the options: the access key is given under a name, and its grant has the name. */
    check(jazmin_secrets_new(&secrets, &error), &error);
    check(jazmin_secrets_set(secrets, "reader", (const char *)reader_key.data, &error), &error);

    length = fread(piece, 1, sizeof piece, in);
    check(jazmin_arrow_columns(piece, length, &columns, &error), &error);
    /* The column and the value are put into JSON as they are: an example, for names without quotes or backslashes.
     * "regroup" stores the rows grouped by the column's values, in whatever order they come. */
    if (snprintf(options, sizeof options,
                 "{\"columns\": %s, \"regroup\": true, \"access\": {\"partitionBy\": \"%s\", "
                 "\"grants\": [{\"key\": \"reader\", \"rows\": [\"%s\"], \"label\": \"Reader\"}]}}",
                 (const char *)columns.data, arguments[3], arguments[4]) >= (int)sizeof options) {
        fprintf(stderr, "The table has too many columns for this example\n");
        return 1;
    }
    jazmin_buffer_free(&columns);

    check(jazmin_create(arguments[2], (const char *)owner.data, NULL, secrets, options, &writer, &error), &error);
    jazmin_secrets_free(secrets); /* the writer copied what it needs */

    /* A file stored in the file, for everyone who opens it. */
    check(jazmin_writer_file(writer, "{\"path\": \"note.txt\"}", (const uint8_t *)note, 13, NULL, &error), &error);

    while (length > 0) {
        check(jazmin_writer_rows(writer, NULL, "insert", piece, length, &error), &error);
        length = fread(piece, 1, sizeof piece, in);
    }
    fclose(in);

    check(jazmin_writer_finish(writer, &done, &error), &error);
    jazmin_writer_free(writer);
    printf("%s\nOwner key:  %s\nAccess key: %s\n", (const char *)done.data, (const char *)owner.data, (const char *)reader_key.data);
    jazmin_buffer_free(&done);
    jazmin_buffer_free(&owner);
    jazmin_buffer_free(&reader_key);
    return 0;
}
