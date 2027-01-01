/* Every function of jazmin.h, from C and (the same file) from C++, with the fixtures of the repository:
 *   every_function <path of spec/fixtures>
 * CI also runs it under a memory checker: nothing may be read that was freed, and nothing may be left unfreed. */
#include "jazmin.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failures = 0;

#define CHECK(condition)                                                       \
    do {                                                                       \
        if (!(condition)) {                                                    \
            printf("line %d: %s\n", __LINE__, #condition);                     \
            failures++;                                                        \
        }                                                                      \
    } while (0)

static const char *folder;
static char path[2048];

static const char *fixture(const char *name) {
    snprintf(path, sizeof path, "%s/%s", folder, name);
    return path;
}

/* A call that has to work: its message, when it does not. (The address of the error: C may read an argument before the
 * call in another one is made.) */
static int good(jazmin_status status, jazmin_error **error, int line) {
    if (status != JAZMIN_OK) {
        printf("line %d: status %d: %s\n", line, (int)status, jazmin_error_message(*error));
        jazmin_error_free(*error);
        failures++;
    }
    return status == JAZMIN_OK;
}
#define GOOD(call) good((call), &error, __LINE__)

/* Whether a buffer's text holds some other text (a zero byte follows every buffer); the buffer is freed. */
static int holds(jazmin_buffer *buffer, const char *text) {
    int found = buffer->data != NULL && strstr((const char *)buffer->data, text) != NULL;
    if (!found) {
        printf("not in it: %s\n", text);
    }
    jazmin_buffer_free(buffer);
    return found;
}

/* Progress (jazmin_writer_on_progress): counts the reports through ctx, and checks each stage is one of the names.
 * The return type and arguments match the jazmin_progress typedef exactly, so its address fits it in C and C++. */
static int32_t on_progress_count(void *ctx, const char *stage, uint64_t done, const uint64_t *total) {
    (void)done;
    (void)total;
    CHECK(strcmp(stage, "sort") == 0 || strcmp(stage, "write") == 0 || strcmp(stage, "indexes") == 0);
    if (ctx != NULL) {
        *(int *)ctx += 1;
    }
    return 0;
}

/* A test key of keys.json, by name. */
static void key_of(const char *name, char *key, size_t size) {
    char text[4096], wanted[64];
    size_t length;
    const char *at, *end;
    FILE *file = fopen(fixture("keys.json"), "rb");
    key[0] = 0;
    if (file == NULL) {
        failures++;
        return;
    }
    length = fread(text, 1, sizeof text - 1, file);
    text[length] = 0;
    fclose(file);
    snprintf(wanted, sizeof wanted, "\"%s\": \"", name);
    at = strstr(text, wanted);
    end = at == NULL ? NULL : strchr(at + strlen(wanted), '"');
    CHECK(end != NULL);
    if (end != NULL) {
        snprintf(key, size, "%.*s", (int)(end - at - (long)strlen(wanted)), at + strlen(wanted));
    }
}

static jazmin_reader *open_file(const char *name, const char *key) {
    jazmin_reader *reader = NULL;
    jazmin_error *error = NULL;
    GOOD(jazmin_open_path(fixture(name), key, NULL, NULL, "{\"accessState\": false}", &reader, &error));
    return reader;
}

/* Reads a stream to its end and frees it: how many pieces it had. */
static int pieces_of(jazmin_stream *stream) {
    int pieces = 0;
    jazmin_error *error = NULL;
    for (;;) {
        jazmin_buffer piece;
        if (!GOOD(jazmin_stream_next(stream, &piece, &error)) || piece.len == 0) {
            break;
        }
        CHECK(piece.len % 8 == 0 && piece.data[0] == 0xff); /* an Arrow message */
        jazmin_buffer_free(&piece);
        pieces++;
    }
    jazmin_stream_free(stream);
    return pieces;
}

static void rows(void) {
    jazmin_reader *reader = open_file("js-plain.jzm", NULL);
    jazmin_stream *stream = NULL;
    jazmin_buffer buffer;
    jazmin_error *error = NULL;
    uint64_t count = 0;

    CHECK(GOOD(jazmin_describe(reader, "file", &buffer, &error)) && holds(&buffer, "\"rowCount\":500"));
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 500);
    CHECK(GOOD(jazmin_count(reader, NULL, "{\"id\": {\"lt\": 7}}", &count, &error)) && count < 500);
    if (GOOD(jazmin_query(reader, NULL, "{\"filter\": {\"id\": {\"lt\": 7}}, \"select\": [\"id\"]}", &stream, &error))) {
        CHECK(pieces_of(stream) == 3); /* the schema, one batch, the end */
    }
    CHECK(GOOD(jazmin_get_row(reader, NULL, 3, &buffer, &error)) && buffer.len > 0);
    jazmin_buffer_free(&buffer);
    /* A window of live rows by its position: a valid Arrow stream (messages of eight bytes beginning with 0xff),
     * and the same bytes as a query with the same offset and limit (here no rows are deleted). */
    CHECK(GOOD(jazmin_get_rows(reader, NULL, 10, 5, &buffer, &error)) && buffer.len % 8 == 0 && buffer.data[0] == 0xff);
    if (GOOD(jazmin_query(reader, NULL, "{\"offset\": 10, \"limit\": 5}", &stream, &error))) {
        size_t at = 0;
        jazmin_buffer piece;
        while (GOOD(jazmin_stream_next(stream, &piece, &error)) && piece.len > 0) {
            CHECK(at + piece.len <= buffer.len && memcmp(buffer.data + at, piece.data, piece.len) == 0);
            at += piece.len;
            jazmin_buffer_free(&piece);
        }
        CHECK(at == buffer.len); /* the query stream's pieces joined are the window's bytes */
        jazmin_stream_free(stream);
    }
    jazmin_buffer_free(&buffer);
    /* Past the end: a valid empty stream (the schema and the end), not an error. */
    CHECK(GOOD(jazmin_get_rows(reader, NULL, 500, 5, &buffer, &error)) && buffer.len > 0);
    jazmin_buffer_free(&buffer);
    CHECK(GOOD(jazmin_export(reader, NULL, "{\"$rows\": {\"id\": \"id\"}, \"$limit\": 2}", NULL, &buffer, &error)) && holds(&buffer, "[{\"id\":"));
    CHECK(GOOD(jazmin_export(reader, NULL, "{\"$rows\": {\"id\": \"id\"}, \"$limit\": 2}", "{\"format\": \"xml\", \"root\": \"people\"}", &buffer, &error)) &&
          holds(&buffer, "</people>"));
    CHECK(GOOD(jazmin_verify(reader, &buffer, &error)) && holds(&buffer, "\"checkedBy\":\"checksum\""));
    /* The quick whole-file check gives the same shape without decompressing the sections. */
    CHECK(GOOD(jazmin_verify_quick(reader, &buffer, &error)) && holds(&buffer, "\"checkedBy\":\"checksum\""));

    /* The file has not changed since it was opened, so refresh() gives no new reader. */
    uint8_t changed_flag = 1;
    jazmin_reader *fresh = NULL;
    CHECK(GOOD(jazmin_reader_changed(reader, &changed_flag, &error)) && changed_flag == 0);
    CHECK(GOOD(jazmin_reader_refresh(reader, &fresh, &error)) && fresh == NULL);

    /* A stream works on after its reader is freed, and may be freed before its end. */
    if (GOOD(jazmin_query(reader, NULL, NULL, &stream, &error))) {
        jazmin_stream *left = NULL;
        CHECK(GOOD(jazmin_query(reader, "", NULL, &left, &error)));
        CHECK(GOOD(jazmin_stream_next(left, &buffer, &error)));
        jazmin_reader_free(reader);
        CHECK(pieces_of(stream) == 3);
        jazmin_stream_free(left);
        jazmin_buffer_free(&buffer);
    }
}

static void memory(void) {
    FILE *file = fopen(fixture("js-password.jzm"), "rb");
    unsigned char *bytes = (unsigned char *)malloc(1 << 20);
    size_t length = file == NULL || bytes == NULL ? 0 : fread(bytes, 1, 1 << 20, file);
    jazmin_reader *reader = NULL;
    jazmin_error *error = NULL;
    uint64_t count = 0;
    if (file != NULL) {
        fclose(file);
    }
    CHECK(GOOD(jazmin_open_memory(bytes, length, NULL, "jazmin-interop", NULL, NULL, &reader, &error)));
    free(bytes); /* the reader has a copy */
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count > 0);
    jazmin_reader_free(reader);
}

/* The owner-side key service: inspect, key ids, and the unlock tokens of a file's online keys and locks. */
static void owner_side(void) {
    char owner[256];
    key_of("key", owner, sizeof owner);
    jazmin_error *error = NULL;
    jazmin_buffer info;
    CHECK(GOOD(jazmin_inspect(fixture("js-plain.jzm"), &info, &error)) && info.len > 0);
    jazmin_buffer_free(&info);

    jazmin_buffer id;
    const char *bob = "jza1-WBqAjJn-XZIHbsq2p7LwpjfRqOdCaHQk3xo3rCNEEh90TCWaGwd2phoAYcM";
    CHECK(GOOD(jazmin_access_key_id(bob, &id, &error)) && id.len == 16);
    jazmin_buffer_free(&id);

    /* Online keys and locks on the shared fixtures, with the owner key. The tokens go into a secrets set. */
    jazmin_secrets *made = NULL;
    CHECK(GOOD(jazmin_secrets_new(&made, &error)));
    jazmin_buffer keys;
    CHECK(GOOD(jazmin_list_unlock_tokens(fixture("js-access.jzm"), owner, made, &keys, &error)) && keys.len > 0);
    jazmin_buffer_free(&keys);
    jazmin_buffer token;
    const char *carol = "7885e28aafacc91a";
    CHECK(GOOD(jazmin_issue_unlock_token(fixture("js-access.jzm"), owner, carol, NULL, &token, &error)) && token.len > 0);
    jazmin_buffer_free(&token);
    jazmin_buffer akey;
    CHECK(GOOD(jazmin_access_key_of(fixture("js-access.jzm"), owner, carol, &akey, &error)) && akey.len > 0);
    jazmin_buffer_free(&akey);
    jazmin_secrets_free(made);

    jazmin_secrets *locks = NULL;
    CHECK(GOOD(jazmin_secrets_new(&locks, &error)));
    jazmin_buffer lock_list;
    CHECK(GOOD(jazmin_list_file_unlock_tokens(fixture("js-locks-access.jzm"), owner, locks, &lock_list, &error)) && lock_list.len > 0);
    jazmin_buffer_free(&lock_list);
    jazmin_buffer lock_token;
    CHECK(GOOD(jazmin_issue_file_unlock_token(fixture("js-locks-access.jzm"), owner, "payroll", &lock_token, &error)) && lock_token.len > 0);
    jazmin_buffer_free(&lock_token);
    jazmin_secrets_free(locks);
}

static void cache(void) {
    jazmin_reader_cache *readers = NULL;
    jazmin_reader_lease *lease = NULL;
    jazmin_error *error = NULL;
    uint64_t count = 0;
    CHECK(GOOD(jazmin_reader_cache_new(16, &readers, &error)));
    CHECK(GOOD(jazmin_reader_cache_open(readers, fixture("js-plain.jzm"), NULL, NULL, NULL, "{\"accessState\": false}", &lease, &error)));
    const jazmin_reader *reader = jazmin_reader_cache_lease_reader(lease);
    CHECK(reader != NULL && GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 500);
    jazmin_reader_cache_lease_free(lease); /* the reader goes back to the cache */
    jazmin_reader_cache_clear(readers);
    jazmin_reader_cache_free(readers);
}

static void stored_files_and_locks(void) {
    char key[256];
    jazmin_reader *reader;
    jazmin_buffer buffer;
    jazmin_error *error = NULL;

    key_of("key", key, sizeof key);
    reader = open_file("js-files-key.jzm", key);
    CHECK(GOOD(jazmin_describe(reader, "files", &buffer, &error)) && holds(&buffer, "\"path\":\"index.html\""));
    CHECK(GOOD(jazmin_describe(reader, "package", &buffer, &error)) && holds(&buffer, "\"entry\":\"index.html\""));
    CHECK(GOOD(jazmin_read_file(reader, "index.html", 0, UINT64_MAX, &buffer, &error)) && buffer.len > 4);
    jazmin_buffer_free(&buffer);
    CHECK(GOOD(jazmin_read_file(reader, "index.html", 1, 4, &buffer, &error)) && buffer.len == 3);
    jazmin_buffer_free(&buffer);

    /* The same file streamed block by block (jazmin_open_file): more than one block for docs/za.bin (600,000 bytes),
       no block over 256 KiB, the blocks joined equal jazmin_read_file, and the end is an empty buffer. */
    {
        jazmin_file_stream *stream = NULL;
        jazmin_buffer whole;
        size_t joined = 0, blocks = 0, over = 0;
        int ok = 1;
        CHECK(GOOD(jazmin_read_file(reader, "docs/za.bin", 0, UINT64_MAX, &whole, &error)));
        if (GOOD(jazmin_open_file(reader, "docs/za.bin", &stream, &error))) {
            for (;;) {
                jazmin_buffer block;
                if (!GOOD(jazmin_file_next(stream, &block, &error))) {
                    ok = 0;
                    break;
                }
                if (block.len == 0) {
                    jazmin_buffer_free(&block);
                    break; /* the empty buffer that ends the stream */
                }
                if (block.len > 256 * 1024) {
                    over++;
                }
                if (whole.data != NULL && (block.len > whole.len - joined || memcmp(block.data, whole.data + joined, block.len) != 0)) {
                    ok = 0;
                }
                joined += block.len;
                blocks++;
                jazmin_buffer_free(&block);
            }
            jazmin_file_free(stream);
        }
        CHECK(ok && over == 0 && blocks > 1 && joined == whole.len);
        jazmin_buffer_free(&whole);
    }
    /* A path this key does not see is refused up front, before any block. */
    {
        jazmin_file_stream *stream = NULL;
        CHECK(jazmin_open_file(reader, "docs/none.bin", &stream, &error) == JAZMIN_VALIDATION);
        jazmin_error_free(error);
        error = NULL;
    }
    jazmin_reader_free(reader);

    reader = open_file("js-shapes-key.jzm", key);
    CHECK(GOOD(jazmin_describe(reader, "shapes", &buffer, &error)) && holds(&buffer, "\"name\":\"Countries\""));
    CHECK(GOOD(jazmin_export(reader, NULL, "\"Countries\"", "{\"pretty\": true}", &buffer, &error)) && holds(&buffer, "\"code\": "));
    CHECK(GOOD(jazmin_shape_schema(reader, "{\"$rows\": {\"id\": \"id\"}}", &buffer, &error)) && holds(&buffer, "\"type\":\"array\""));
    CHECK(GOOD(jazmin_saved_shape_schema(reader, "Countries", &buffer, &error)) &&
          holds(&buffer, "\"$schema\":\"https://json-schema.org/draft/2020-12/schema\""));
    jazmin_reader_free(reader);

    key_of("bob", key, sizeof key);
    reader = open_file("js-masks-access.jzm", key);
    CHECK(GOOD(jazmin_describe(reader, "locks", &buffer, &error)) && holds(&buffer, "\"id\":\"scores\",\"kind\":\"password\",\"unlocked\":false"));
    CHECK(GOOD(jazmin_describe(reader, "masked", &buffer, &error)) && holds(&buffer, "\"column\":\"score\""));
    CHECK(GOOD(jazmin_unlock(reader, "scores", "see-scores", NULL, &error)));
    CHECK(GOOD(jazmin_describe(reader, "file", &buffer, &error)) && holds(&buffer, "{\"name\":\"score\",\"type\":\"float\""));
    jazmin_reader_free(reader);
}

static void links_and_publisher(void) {
    jazmin_reader *reader = open_file("links/js-links.jzm", NULL);
    jazmin_buffer buffer;
    jazmin_error *error = NULL;
    CHECK(GOOD(jazmin_check_links(reader, 10, &buffer, &error)) && holds(&buffer, "\"name\":\"client\""));
    jazmin_reader_free(reader);
    CHECK(GOOD(jazmin_verify_publisher(fixture("js-plain.jzm"), NULL, NULL, NULL, &buffer, &error)) && holds(&buffer, "\"status\":\"none\""));
}

/* A file made from the rows of another, shared with an access key that was made here, with a file stored in it; and
   one that is given up. */
static void writing(void) {
    static char options[16384];
    const char *out = "written-by-every-function.jzm";
    jazmin_reader *reader = open_file("js-plain.jzm", NULL);
    jazmin_stream *stream = NULL;
    jazmin_secrets *secrets = NULL;
    jazmin_writer *writer = NULL, *other = NULL;
    jazmin_buffer buffer = {NULL, 0, NULL}, columns;
    jazmin_error *error = NULL;
    static uint8_t held[65536];
    char key[256], access[256];
    size_t held_len = 0;
    uint64_t count = 0;
    int reports = 0;
    FILE *left;

    key[0] = 0;
    if (GOOD(jazmin_generate("key", NULL, &buffer, &error)) && buffer.len < sizeof key) {
        snprintf(key, sizeof key, "%s", (const char *)buffer.data);
    }
    jazmin_buffer_free(&buffer);
    CHECK(strncmp(key, "jzk1-", 5) == 0);
    access[0] = 0;
    if (GOOD(jazmin_generate("accessKey", key, &buffer, &error)) && buffer.len < sizeof access) {
        snprintf(access, sizeof access, "%s", (const char *)buffer.data);
    }
    jazmin_buffer_free(&buffer);
    CHECK(strncmp(access, "jza1-", 5) == 0);
    CHECK(GOOD(jazmin_generate("unlockToken", NULL, &buffer, &error)) && holds(&buffer, "jzu1-"));
    CHECK(GOOD(jazmin_generate("fileUnlockToken", NULL, &buffer, &error)) && holds(&buffer, "jzf1-"));
    CHECK(GOOD(jazmin_secrets_new(&secrets, &error)));
    CHECK(GOOD(jazmin_secrets_set(secrets, "doctor", access, &error)));
    CHECK(jazmin_secrets_set(secrets, "doctor", "under a name that is there", NULL) == JAZMIN_VALIDATION);

    CHECK(GOOD(jazmin_query(reader, NULL, NULL, &stream, &error)));
    while (GOOD(jazmin_stream_next(stream, &buffer, &error)) && buffer.len > 0) {
        if (writer == NULL) { /* the first piece of a stream is its schema */
            CHECK(GOOD(jazmin_arrow_columns(buffer.data, buffer.len, &columns, &error)));
            CHECK(snprintf(options, sizeof options, "{\"columns\": %s, \"metadata\": {\"from\": \"C\"}, \"access\": {\"partitionBy\": \"country\", \"grants\": [{\"key\": \"doctor\", \"rows\": [\"ZA\"]}]}, \"regroup\": true}", (const char *)columns.data) < (int)sizeof options);
            jazmin_buffer_free(&columns);
            CHECK(GOOD(jazmin_create(out, key, NULL, secrets, options, &writer, &error)));
            /* Progress, set before the rows so the whole write is reported; checked after finish. */
            CHECK(GOOD(jazmin_writer_on_progress(writer, on_progress_count, &reports, &error)));
            CHECK(GOOD(jazmin_writer_file(writer, "{\"path\": \"notes.txt\"}", (const uint8_t *)"From C", 6, NULL, &error)));
            /* A file that is refused is not stored, and the writer goes on. */
            CHECK(jazmin_writer_file(writer, "{\"path\": \"notes.txt\"}", NULL, 0, NULL, NULL) == JAZMIN_VALIDATION);
        }
        CHECK(GOOD(jazmin_writer_rows(writer, NULL, "insert", buffer.data, buffer.len, &error)));
        jazmin_buffer_free(&buffer);
    }
    jazmin_stream_free(stream);
    jazmin_reader_free(reader);
    jazmin_secrets_free(secrets);
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":500"));
    CHECK(reports > 0); /* the write reported its progress */
    CHECK(jazmin_writer_rows(writer, NULL, "insert", NULL, 0, NULL) == JAZMIN_VALIDATION);
    jazmin_writer_free(writer);

    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, key, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 500);
    CHECK(GOOD(jazmin_describe(reader, "file", &buffer, &error)) && holds(&buffer, "\"from\":\"C\""));
    jazmin_reader_free(reader);
    CHECK(jazmin_open_path(out, NULL, NULL, NULL, NULL, &reader, NULL) == JAZMIN_KEY);
    /* The access key reads the rows of its grant, and the stored file. */
    CHECK(GOOD(jazmin_open_path(out, access, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 80);
    CHECK(GOOD(jazmin_read_file(reader, "notes.txt", 0, UINT64_MAX, &buffer, &error)) && buffer.len == 6 && holds(&buffer, "From C"));
    jazmin_reader_free(reader);

    /* Three rows appended by the owner, with a file to store; while it has the file, another append is refused. */
    reader = open_file("js-plain.jzm", NULL);
    stream = NULL;
    CHECK(GOOD(jazmin_query(reader, NULL, "{\"limit\": 3}", &stream, &error)));
    while (GOOD(jazmin_stream_next(stream, &buffer, &error)) && buffer.len > 0) {
        if (held_len + buffer.len <= sizeof held) {
            memcpy(held + held_len, buffer.data, buffer.len);
            held_len += buffer.len;
        }
        jazmin_buffer_free(&buffer);
    }
    jazmin_stream_free(stream);
    jazmin_reader_free(reader);
    writer = NULL;
    CHECK(GOOD(jazmin_append(out, key, NULL, NULL, "{\"metadata\": {\"appended\": true}}", &writer, &error)));
    CHECK(jazmin_append(out, key, NULL, NULL, NULL, &other, NULL) == JAZMIN_IO && other == NULL);
    CHECK(GOOD(jazmin_writer_rows(writer, NULL, "insert", held, held_len, &error)));
    CHECK(GOOD(jazmin_writer_file(writer, "{\"path\": \"later.txt\"}", (const uint8_t *)"Later", 5, NULL, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":503,\"inserted\":3,\"updated\":0,\"deleted\":0,\"appendCount\":1"));
    jazmin_writer_free(writer);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, key, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 503);
    CHECK(GOOD(jazmin_read_file(reader, "later.txt", 0, UINT64_MAX, &buffer, &error)) && holds(&buffer, "Later"));
    jazmin_reader_free(reader);
    /* An append that is freed before it is finished leaves the file as it was, and gives the lock back. */
    writer = NULL;
    CHECK(GOOD(jazmin_append(out, key, NULL, NULL, NULL, &writer, &error)));
    CHECK(GOOD(jazmin_writer_rows(writer, NULL, "insert", held, held_len, &error)));
    jazmin_writer_free(writer);
    CHECK(GOOD(jazmin_append(out, key, NULL, NULL, NULL, &writer, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":503,\"inserted\":0"));
    jazmin_writer_free(writer);

    /* The file written again with changes: a value set in every row, and three rows more. Neither another update nor
     * an append gets the file meanwhile. */
    writer = NULL;
    CHECK(GOOD(jazmin_update(out, key, NULL, NULL, "{\"tables\": {\"\": {\"set\": {\"score\": 2.5}, \"where\": {}}}, \"removeFiles\": [\"later.txt\"]}", &writer, &error)));
    CHECK(jazmin_update(out, key, NULL, NULL, NULL, &other, NULL) == JAZMIN_IO && other == NULL);
    CHECK(jazmin_append(out, key, NULL, NULL, NULL, &other, NULL) == JAZMIN_IO && other == NULL);
    CHECK(GOOD(jazmin_writer_rows(writer, "", "insert", held, held_len, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":506,\"inserted\":3,\"updated\":503,\"deleted\":0"));
    jazmin_writer_free(writer);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, key, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, "{\"score\": 2.5}", &count, &error)) && count == 503);
    CHECK(jazmin_read_file(reader, "later.txt", 0, UINT64_MAX, &buffer, NULL) == JAZMIN_VALIDATION);
    jazmin_reader_free(reader);
    /* An update that is freed before it is finished leaves the file as it was, and gives the lock back. */
    writer = NULL;
    CHECK(GOOD(jazmin_update(out, key, NULL, NULL, "{\"tables\": {\"\": {\"delete\": {}}}}", &writer, &error)));
    jazmin_writer_free(writer);
    CHECK(GOOD(jazmin_update(out, key, NULL, NULL, NULL, &writer, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":506,\"inserted\":0"));
    jazmin_writer_free(writer);

    /* A change file: the owner lets the score change, the access key asks for one row's to, and the owner applies it. */
    writer = NULL;
    CHECK(GOOD(jazmin_update(out, key, NULL, NULL, "{\"package\": {\"edit\": {\"key\": [\"id\"], \"columns\": [\"score\"]}}}", &writer, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":506"));
    jazmin_writer_free(writer);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, access, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_export(reader, NULL, "{\"$rows\": \"id\", \"$limit\": 1}", NULL, &buffer, &error)));
    {
        /* One row of the access key's own: its id comes as [7]. */
        char asked[100];
        long id = -1;
        jazmin_buffer change;
        CHECK(sscanf((const char *)buffer.data, "[%ld]", &id) == 1);
        snprintf(asked, sizeof asked, "{\"update\": [{\"id\": %ld, \"score\": 7.5}]}", id);
        jazmin_buffer_free(&buffer);
        CHECK(jazmin_write_changes(reader, "{\"update\": [{\"id\": 1, \"country\": \"BW\"}]}", NULL, NULL, &change, NULL) == JAZMIN_VALIDATION && change.data == NULL);
        CHECK(GOOD(jazmin_write_changes(reader, asked, NULL, NULL, &change, &error)) && change.len > 0);
        jazmin_reader_free(reader);
        CHECK(jazmin_apply_changes(out, change.data, change.len, access, NULL, NULL, &buffer, NULL) == JAZMIN_VALIDATION);
        CHECK(jazmin_apply_changes(out, change.data, change.len, key, NULL, "{\"dryRun\": 1}", &buffer, NULL) == JAZMIN_VALIDATION);
        CHECK(GOOD(jazmin_apply_changes(out, change.data, change.len, key, NULL, "{\"dryRun\": true}", &buffer, &error)) && holds(&buffer, "\"updated\":1,\"added\":0,\"deleted\":0,\"conflicts\":[],\"refused\":[]"));
        CHECK(GOOD(jazmin_apply_changes(out, change.data, change.len, key, NULL, NULL, &buffer, &error)) && holds(&buffer, "\"updated\":1,\"added\":0,\"deleted\":0,\"conflicts\":[],\"refused\":[]"));
        /* Applied again, it finds the row changed since the sender's copy: held, not applied. */
        CHECK(GOOD(jazmin_apply_changes(out, change.data, change.len, key, NULL, NULL, &buffer, &error)) && holds(&buffer, "\"updated\":0,\"added\":0,\"deleted\":0,\"conflicts\":[{\"op\":\"update\""));
        jazmin_buffer_free(&change);
    }
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, key, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, "{\"score\": 7.5}", &count, &error)) && count == 1);
    jazmin_reader_free(reader);

    /* A compaction: the shared file written again in full with its owner key, with the sizes and what it did. One
     * holds() frees the buffer, so the several things to find are checked at once, on the live buffer. */
    CHECK(GOOD(jazmin_compact(out, key, NULL, "{\"compactIndexes\": true}", &buffer, &error)));
    CHECK(buffer.data != NULL && strstr((const char *)buffer.data, "\"bytesBefore\":") != NULL &&
          strstr((const char *)buffer.data, "\"bytesAfter\":") != NULL &&
          strstr((const char *)buffer.data, "\"inserted\":0,\"updated\":0,\"deleted\":0") != NULL);
    jazmin_buffer_free(&buffer);
    remove(out);

    /* A writer that is freed before it is finished leaves nothing. */
    writer = NULL;
    CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, "{\"columns\": [{\"name\": \"id\", \"type\": \"int\"}]}", &writer, &error)));
    jazmin_writer_free(writer);
    left = fopen(out, "rb");
    CHECK(left == NULL);
    if (left != NULL) {
        fclose(left);
    }
    jazmin_writer_free(NULL);
    jazmin_secrets_free(NULL);
}

/* A buffer's text, copied where it fits; the buffer is freed. */
static void kept(jazmin_buffer *buffer, char *into, size_t size) {
    into[0] = 0;
    if (buffer->data != NULL && buffer->len < size) {
        snprintf(into, size, "%s", (const char *)buffer->data);
    }
    jazmin_buffer_free(buffer);
}

/* Whether a file opens with a key or a password: the status. */
static jazmin_status opens(const char *file, const char *key, const char *password) {
    jazmin_reader *reader = NULL;
    jazmin_status status = jazmin_open_path(file, key, password, NULL, "{\"accessState\": false}", &reader, NULL);
    jazmin_reader_free(reader);
    return status;
}

/* New keys: a file under another key and under a password, and a shared file under a new owner key, with a new access
 * key for its grant. The new keys of a shared file are put in a set of secrets, and read from it by name. */
static void new_keys(void) {
    const char *out = "rekeyed-by-every-function.jzm";
    const char *columns = "{\"columns\": [{\"name\": \"id\", \"type\": \"int\"}]}";
    const char *shared = "{\"columns\": [{\"name\": \"id\", \"type\": \"int\"}],"
                         " \"access\": {\"grants\": [{\"key\": \"doctor\", \"rows\": \"*\", \"columns\": \"*\", \"label\": \"Doctor\"}]}}";
    jazmin_secrets *secrets = NULL, *made = NULL;
    jazmin_writer *writer = NULL;
    jazmin_buffer buffer = {NULL, 0, NULL};
    jazmin_error *error = NULL;
    char first[256], second[256], access[256], owner[256], doctor[256];

    CHECK(GOOD(jazmin_generate("key", NULL, &buffer, &error)));
    kept(&buffer, first, sizeof first);
    CHECK(GOOD(jazmin_generate("key", NULL, &buffer, &error)));
    kept(&buffer, second, sizeof second);
    CHECK(GOOD(jazmin_create(out, first, NULL, NULL, columns, &writer, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)));
    jazmin_buffer_free(&buffer);
    jazmin_writer_free(writer);

    /* Another key, then a password: only the new one opens the file. */
    CHECK(GOOD(jazmin_rotate_key(out, first, NULL, second, NULL, NULL, &buffer, &error)) && holds(&buffer, "{\"bytes\":"));
    CHECK(opens(out, second, NULL) == JAZMIN_OK && opens(out, first, NULL) == JAZMIN_KEY);
    CHECK(GOOD(jazmin_rotate_key(out, second, NULL, NULL, "correct horse", "{\"kdfIterations\": 1000}", &buffer, &error)) && holds(&buffer, "{\"bytes\":"));
    CHECK(opens(out, NULL, "correct horse") == JAZMIN_OK && opens(out, second, NULL) == JAZMIN_KEY);
    /* Neither a new key nor a new password: refused, and the file is as it was. */
    CHECK(jazmin_rotate_key(out, NULL, "correct horse", NULL, NULL, NULL, &buffer, NULL) == JAZMIN_VALIDATION && buffer.data == NULL);
    CHECK(opens(out, NULL, "correct horse") == JAZMIN_OK);
    remove(out);

    /* A shared file: a new owner key, and a new access key for the doctor's grant. */
    CHECK(GOOD(jazmin_generate("accessKey", first, &buffer, &error)));
    kept(&buffer, access, sizeof access);
    CHECK(GOOD(jazmin_secrets_new(&secrets, &error)));
    CHECK(GOOD(jazmin_secrets_set(secrets, "doctor", access, &error)));
    CHECK(GOOD(jazmin_secrets_get(secrets, "doctor", &buffer, &error)) && buffer.len == strlen(access) && holds(&buffer, access));
    CHECK(jazmin_secrets_get(secrets, "nurse", &buffer, NULL) == JAZMIN_VALIDATION && buffer.data == NULL);
    writer = NULL;
    CHECK(GOOD(jazmin_create(out, first, NULL, secrets, shared, &writer, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)));
    jazmin_buffer_free(&buffer);
    jazmin_writer_free(writer);
    /* The new keys go in a set that is empty: one that holds anything is refused, and the file is as it was. */
    CHECK(jazmin_rotate_owner_key(out, first, NULL, secrets, &buffer, NULL) == JAZMIN_VALIDATION && buffer.data == NULL);
    jazmin_secrets_free(secrets);
    CHECK(opens(out, first, NULL) == JAZMIN_OK && opens(out, access, NULL) == JAZMIN_OK);
    CHECK(GOOD(jazmin_secrets_new(&made, &error)));
    CHECK(GOOD(jazmin_rotate_owner_key(out, first, NULL, made, &buffer, &error)));
    CHECK(buffer.data != NULL && strstr((const char *)buffer.data, "jzk1-") == NULL && strstr((const char *)buffer.data, "jza1-") == NULL); /* names, not keys */
    CHECK(holds(&buffer, "{\"ownerKey\":\"ownerKey\",\"accessKeys\":[{\"previous\":\""));
    CHECK(GOOD(jazmin_secrets_get(made, "ownerKey", &buffer, &error)));
    kept(&buffer, owner, sizeof owner);
    CHECK(GOOD(jazmin_secrets_get(made, "accessKey.0", &buffer, &error)));
    kept(&buffer, doctor, sizeof doctor);
    jazmin_secrets_free(made);
    CHECK(strncmp(owner, "jzk1-", 5) == 0 && strcmp(owner, first) != 0);
    CHECK(strncmp(doctor, "jza1-", 5) == 0 && strcmp(doctor, access) != 0);
    CHECK(opens(out, owner, NULL) == JAZMIN_OK && opens(out, doctor, NULL) == JAZMIN_OK);
    CHECK(opens(out, first, NULL) == JAZMIN_KEY && opens(out, access, NULL) != JAZMIN_OK);
    remove(out);
}

/* CSV: a table's rows written as CSV text, a new file made from that text a block at a time, and its rows as CSV
 * again, which are the text that was read. */
static void csv(void) {
    const char *text = "csv-by-every-function.csv", *out = "csv-by-every-function.jzm";
    const char *semicolon = "{\"delimiter\": \";\"}", *as_written = "{\"delimiter\": \";\", \"newline\": \"\\n\"}";
    static char options[8192];
    static uint8_t block[4096];
    jazmin_reader *reader = open_file("js-plain.jzm", NULL);
    jazmin_stream *stream = NULL;
    jazmin_writer *writer = NULL;
    jazmin_buffer buffer = {NULL, 0, NULL}, columns;
    jazmin_error *error = NULL;
    size_t length, written = 0, again = 0;
    FILE *file = fopen(text, "wb");

    CHECK(file != NULL);
    if (file == NULL) {
        jazmin_reader_free(reader);
        return;
    }
    CHECK(GOOD(jazmin_export_csv(reader, NULL, "{\"select\": [\"id\", \"name\", \"score\", \"active\"]}", as_written, &stream, &error)));
    while (GOOD(jazmin_stream_next(stream, &buffer, &error)) && buffer.len > 0) {
        /* A piece is whole records. */
        CHECK(buffer.data[buffer.len - 1] == '\n');
        written += fwrite(buffer.data, 1, buffer.len, file);
        jazmin_buffer_free(&buffer);
    }
    jazmin_stream_free(stream);
    jazmin_reader_free(reader);
    fclose(file);
    stream = NULL;
    CHECK(jazmin_export_csv(NULL, NULL, NULL, NULL, &stream, NULL) == JAZMIN_VALIDATION && stream == NULL);

    /* The columns the text makes, from the file on disk and from memory. */
    CHECK(GOOD(jazmin_csv_columns(NULL, 0, text, semicolon, &columns, &error)));
    CHECK(strstr((const char *)columns.data, "{\"name\":\"score\",\"type\":\"float\",\"nullable\":true}") != NULL);
    CHECK(snprintf(options, sizeof options, "{\"columns\": %s}", (const char *)columns.data) < (int)sizeof options);
    jazmin_buffer_free(&columns);
    CHECK(GOOD(jazmin_csv_columns((const uint8_t *)"a,b\n1,x\n", 8, NULL, NULL, &columns, &error)));
    CHECK(holds(&columns, "{\"name\":\"a\",\"type\":\"int\",\"nullable\":false}"));
    CHECK(jazmin_csv_columns(NULL, 0, NULL, NULL, &columns, NULL) == JAZMIN_VALIDATION && columns.data == NULL);

    /* A file of those columns, from the text a block at a time. A call with data NULL ends the text. */
    CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, options, &writer, &error)));
    file = fopen(text, "rb");
    CHECK(file != NULL);
    while (file != NULL && (length = fread(block, 1, sizeof block, file)) > 0) {
        CHECK(GOOD(jazmin_writer_csv(writer, NULL, "insert", block, length, semicolon, &error)));
    }
    if (file != NULL) {
        fclose(file);
    }
    CHECK(jazmin_writer_csv(writer, NULL, "insert", NULL, 1, NULL, NULL) == JAZMIN_VALIDATION);
    CHECK(GOOD(jazmin_writer_csv(writer, NULL, "insert", NULL, 0, NULL, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":500"));
    jazmin_writer_free(writer);

    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, NULL, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_export_csv(reader, NULL, NULL, as_written, &stream, &error)));
    while (GOOD(jazmin_stream_next(stream, &buffer, &error)) && buffer.len > 0) {
        again += buffer.len;
        jazmin_buffer_free(&buffer);
    }
    jazmin_stream_free(stream);
    jazmin_reader_free(reader);
    CHECK(written > 10000 && again == written);

    /* The columns JSON makes, from memory and streamed from a file on disk, and a file of them, the JSON given whole
     * in one call and then streamed from the file a block at a time (data NULL, len 0). */
    {
        const char *doc = "[{\"a\":1,\"b\":\"x\"},{\"a\":2,\"b\":\"y\"}]";
        const char *js = "json-by-every-function.json";
        FILE *on_disk = fopen(js, "wb");
        CHECK(on_disk != NULL);
        if (on_disk != NULL) {
            CHECK(fwrite(doc, 1, strlen(doc), on_disk) == strlen(doc));
            fclose(on_disk);
        }
        CHECK(GOOD(jazmin_json_columns((const uint8_t *)doc, strlen(doc), NULL, NULL, &columns, &error)));
        CHECK(columns.data != NULL && strstr((const char *)columns.data,
            "{\"name\":\"a\",\"type\":\"int\",\"nullable\":false}") != NULL);
        jazmin_buffer_free(&columns);
        /* The same columns, streamed from the file on disk (data NULL, len 0). */
        CHECK(GOOD(jazmin_json_columns(NULL, 0, js, NULL, &columns, &error)));
        CHECK(columns.data != NULL && strstr((const char *)columns.data,
            "{\"name\":\"a\",\"type\":\"int\",\"nullable\":false}") != NULL);
        CHECK(snprintf(options, sizeof options, "{\"columns\": %s}", (const char *)columns.data) < (int)sizeof options);
        jazmin_buffer_free(&columns);
        CHECK(jazmin_json_columns(NULL, 0, NULL, NULL, &columns, NULL) == JAZMIN_VALIDATION && columns.data == NULL);
        /* A file of those columns from the JSON given whole in one call. */
        CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, options, &writer, &error)));
        CHECK(GOOD(jazmin_writer_json(writer, NULL, "insert", NULL, (const uint8_t *)doc, strlen(doc), &error)));
        CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":2"));
        jazmin_writer_free(writer);
        remove(out);
        /* And a file made by streaming the JSON from disk; giving both the bytes and from_path is refused, and the
         * writer goes on to be finished. */
        CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, options, &writer, &error)));
        CHECK(jazmin_writer_json(writer, NULL, "insert", js, (const uint8_t *)doc, strlen(doc), NULL) == JAZMIN_VALIDATION);
        CHECK(GOOD(jazmin_writer_json(writer, NULL, "insert", js, NULL, 0, &error)));
        CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":2"));
        jazmin_writer_free(writer);
        remove(js);
    }

    /* The columns XML makes, from memory and streamed from a file on disk, and a file of them, the XML given whole in
     * one call and then streamed from the file a block at a time (data NULL, len 0). */
    {
        const char *doc = "<jazmin><row><a>1</a><b>x</b></row><row><a>2</a><b>y</b></row></jazmin>";
        const char *xml = "xml-by-every-function.xml";
        FILE *on_disk = fopen(xml, "wb");
        CHECK(on_disk != NULL);
        if (on_disk != NULL) {
            CHECK(fwrite(doc, 1, strlen(doc), on_disk) == strlen(doc));
            fclose(on_disk);
        }
        /* From memory the types are worked out; streamed from the file, "inferTypes": false makes every column text. */
        CHECK(GOOD(jazmin_xml_columns((const uint8_t *)doc, strlen(doc), NULL, NULL, &columns, &error)));
        CHECK(columns.data != NULL && strstr((const char *)columns.data, "{\"name\":\"a\",\"type\":\"int\",\"nullable\":false}") != NULL);
        jazmin_buffer_free(&columns);
        CHECK(GOOD(jazmin_xml_columns(NULL, 0, xml, "{\"inferTypes\": false}", &columns, &error)));
        CHECK(columns.data != NULL && strstr((const char *)columns.data, "{\"name\":\"a\",\"type\":\"string\",\"nullable\":false}") != NULL);
        CHECK(snprintf(options, sizeof options, "{\"columns\": %s}", (const char *)columns.data) < (int)sizeof options);
        jazmin_buffer_free(&columns);
        CHECK(jazmin_xml_columns(NULL, 0, NULL, NULL, &columns, NULL) == JAZMIN_VALIDATION && columns.data == NULL);
        /* A file of those columns from the XML given whole in one call. */
        CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, options, &writer, &error)));
        CHECK(GOOD(jazmin_writer_xml(writer, NULL, "insert", NULL, (const uint8_t *)doc, strlen(doc), &error)));
        CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":2"));
        jazmin_writer_free(writer);
        remove(out);
        /* And a file made by streaming the XML from disk; giving both the bytes and from_path is refused, and the
         * writer goes on to be finished. */
        CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, options, &writer, &error)));
        CHECK(jazmin_writer_xml(writer, NULL, "insert", xml, (const uint8_t *)doc, strlen(doc), NULL) == JAZMIN_VALIDATION);
        CHECK(GOOD(jazmin_writer_xml(writer, NULL, "insert", xml, NULL, 0, &error)));
        CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":2"));
        jazmin_writer_free(writer);
        remove(xml);
    }
    remove(out);
    remove(text);
}

/* Per-file embedded-file enrichment (spec 6.8, format 1.7): a shared file's per-group actions and a page, authored
 * through jazmin_writer_file and read back through jazmin_describe; the cross-library fixtures read (interop); and the
 * refusal of enrichment on a file that is not shared. The several things to find in one describe are checked on the
 * live buffer and freed once, as holds() would free it. */
static void enriched_files(void) {
    const char *out = "enriched-by-every-function.jzm";
    const char *options =
        "{\"columns\": [{\"name\": \"id\", \"type\": \"int\", \"nullable\": false},"
        " {\"name\": \"country\", \"type\": \"string\", \"nullable\": false}],"
        " \"access\": {\"partitionBy\": \"country\","
        " \"grants\": [{\"key\": \"bob\", \"rows\": [\"ZA\"], \"files\": [\"template\"]}]},"
        " \"package\": {\"entry\": \"index.html\", \"title\": \"Enriched\"}}";
    const char *report =
        "{\"path\": \"report.html\", \"groups\": [\"ZA\", \"template\"],"
        " \"groupActions\": {\"ZA\": {\"print\": false, \"pdf\": false}, \"template\": {\"print\": true}},"
        " \"page\": {\"title\": \"Report\", \"order\": 2}}";
    const char *rows = "[{\"id\":1,\"country\":\"ZA\"},{\"id\":2,\"country\":\"BW\"},{\"id\":3,\"country\":\"NA\"}]";
    const char *fixtures[2];
    char key[256], access[256];
    jazmin_secrets *secrets = NULL;
    jazmin_writer *writer = NULL;
    jazmin_reader *reader = NULL;
    jazmin_buffer buffer = {NULL, 0, NULL};
    jazmin_error *error = NULL;
    const char *text;
    int i;

    key_of("key", key, sizeof key);
    access[0] = 0;
    if (GOOD(jazmin_generate("accessKey", key, &buffer, &error)) && buffer.len < sizeof access) {
        snprintf(access, sizeof access, "%s", (const char *)buffer.data);
    }
    jazmin_buffer_free(&buffer);

    /* (a) Author a shared file with per-group actions and a page; the owner reads all three members back. */
    CHECK(GOOD(jazmin_secrets_new(&secrets, &error)));
    CHECK(GOOD(jazmin_secrets_set(secrets, "bob", access, &error)));
    CHECK(GOOD(jazmin_create(out, key, NULL, secrets, options, &writer, &error)));
    jazmin_secrets_free(secrets);
    CHECK(GOOD(jazmin_writer_file(writer, "{\"path\": \"index.html\"}", (const uint8_t *)"<h1>Enriched</h1>", 17, NULL, &error)));
    CHECK(GOOD(jazmin_writer_file(writer, report, (const uint8_t *)"<h1>Report</h1>", 15, NULL, &error)));
    CHECK(GOOD(jazmin_writer_json(writer, NULL, "insert", NULL, (const uint8_t *)rows, strlen(rows), &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)));
    jazmin_buffer_free(&buffer);
    jazmin_writer_free(writer);

    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, key, NULL, NULL, "{\"accessState\": false}", &reader, &error)));
    if (GOOD(jazmin_describe(reader, "files", &buffer, &error))) {
        text = buffer.data == NULL ? "" : (const char *)buffer.data;
        CHECK(strstr(text, "\"path\":\"report.html\"") != NULL);
        CHECK(strstr(text, "\"groups\":[\"ZA\",\"template\"]") != NULL);
        /* The per-group actions differ, so the owner reads each group's actions (order-independent). */
        CHECK(strstr(text, "\"groupActions\":{") != NULL);
        CHECK(strstr(text, "\"ZA\":{\"print\":false,\"pdf\":false}") != NULL);
        CHECK(strstr(text, "\"template\":{\"print\":true}") != NULL);
        CHECK(strstr(text, "\"page\":{\"title\":\"Report\",\"order\":2}") != NULL);
        /* A file with no enrichment reports its groups ("*" for everyone) but no page. */
        CHECK(strstr(text, "\"path\":\"index.html\"") != NULL);
        jazmin_buffer_free(&buffer);
    }
    jazmin_reader_free(reader);
    remove(out);

    /* (b) The cross-library fixtures carry the same enrichment: read them with the owner key (interop). */
    fixtures[0] = "rust-files-enriched.jzm";
    fixtures[1] = "js-files-enriched.jzm";
    for (i = 0; i < 2; i++) {
        reader = open_file(fixtures[i], key);
        if (GOOD(jazmin_describe(reader, "files", &buffer, &error))) {
            text = buffer.data == NULL ? "" : (const char *)buffer.data;
            CHECK(strstr(text, "\"groups\":[\"ZA\",\"template\"]") != NULL);
            CHECK(strstr(text, "\"ZA\":{\"print\":false,\"pdf\":false}") != NULL);
            CHECK(strstr(text, "\"template\":{\"print\":true}") != NULL);
            CHECK(strstr(text, "\"page\":{\"title\":\"Report\",\"order\":2}") != NULL);
            jazmin_buffer_free(&buffer);
        }
        jazmin_reader_free(reader);
    }

    /* (c) group_actions and a page need an access-controlled file: a file that is not shared refuses each. */
    writer = NULL;
    CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, "{\"columns\": [{\"name\": \"id\", \"type\": \"int\"}]}", &writer, &error)));
    CHECK(jazmin_writer_file(writer, "{\"path\": \"a.html\", \"groupActions\": {\"ZA\": {\"print\": false}}}", (const uint8_t *)"<p/>", 4, NULL, NULL) == JAZMIN_VALIDATION);
    CHECK(jazmin_writer_file(writer, "{\"path\": \"b.html\", \"page\": {\"title\": \"Report\"}}", (const uint8_t *)"<p/>", 4, NULL, NULL) == JAZMIN_VALIDATION);
    jazmin_writer_free(writer);
    remove(out);
}

/* Versions (spec 11.3): the cross-library fixtures js-versioned.jzm and dotnet-versioned.jzm enumerate newest-first
 * through jazmin_versions, with their notes and live row counts, and open "asOf" an earlier version (interop); and a
 * file authored here with a note, then appended to with another note, reports both newest first. */
static void versions(void) {
    const char *fixtures[2];
    const char *out = "versioned-by-every-function.jzm";
    const char *options = "{\"columns\": [{\"name\": \"id\", \"type\": \"int\", \"nullable\": false}], \"note\": \"first\"}";
    jazmin_writer *writer = NULL;
    jazmin_reader *reader = NULL;
    jazmin_buffer buffer = {NULL, 0, NULL};
    jazmin_error *error = NULL;
    const char *text;
    uint64_t count = 0;
    int i;

    /* (a) The cross-library fixtures carry three versions (v0 "first write", +east-africa, +NA-dropped-1): newest
     * first, with their notes and live row counts (5, 5, 3); and each opens "asOf" version 0 with its three rows. */
    fixtures[0] = "js-versioned.jzm";
    fixtures[1] = "dotnet-versioned.jzm";
    for (i = 0; i < 2; i++) {
        reader = NULL;
        CHECK(GOOD(jazmin_open_path(fixture(fixtures[i]), NULL, NULL, NULL, NULL, &reader, &error)));
        if (GOOD(jazmin_versions(reader, &buffer, &error))) {
            text = buffer.data == NULL ? "" : (const char *)buffer.data;
            CHECK(strstr(text, "\"version\":0,\"writtenAt\":") != NULL);
            CHECK(strstr(text, "\"note\":\"first write\"") != NULL);
            CHECK(strstr(text, "\"note\":\"added east africa\"") != NULL);
            CHECK(strstr(text, "\"note\":\"added NA, dropped 1\"") != NULL);
            /* Newest first: version 2 comes before version 0 in the array. */
            CHECK(strstr(text, "\"version\":2,") != NULL && strstr(text, "\"version\":2,") < strstr(text, "\"version\":0,"));
            jazmin_buffer_free(&buffer);
        }
        jazmin_reader_free(reader);
        reader = NULL;
        CHECK(GOOD(jazmin_open_path(fixture(fixtures[i]), NULL, NULL, NULL, "{\"asOf\": 0}", &reader, &error)));
        CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 3);
        jazmin_reader_free(reader);
    }

    /* (b) Two rows written here with a note, one more appended with another note: both versions, newest first. */
    CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, options, &writer, &error)));
    CHECK(GOOD(jazmin_writer_json(writer, NULL, "insert", NULL, (const uint8_t *)"[{\"id\":1},{\"id\":2}]", 19, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)));
    jazmin_buffer_free(&buffer);
    jazmin_writer_free(writer);
    writer = NULL;
    CHECK(GOOD(jazmin_append(out, NULL, NULL, NULL, "{\"note\": \"second\"}", &writer, &error)));
    CHECK(GOOD(jazmin_writer_json(writer, NULL, "insert", NULL, (const uint8_t *)"[{\"id\":3}]", 10, &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)));
    jazmin_buffer_free(&buffer);
    jazmin_writer_free(writer);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, NULL, NULL, NULL, NULL, &reader, &error)));
    if (GOOD(jazmin_versions(reader, &buffer, &error))) {
        text = buffer.data == NULL ? "" : (const char *)buffer.data;
        CHECK(strstr(text, "\"version\":1,") != NULL && strstr(text, "\"note\":\"second\"") != NULL);
        CHECK(strstr(text, "\"version\":0,") != NULL && strstr(text, "\"note\":\"first\"") != NULL);
        CHECK(strstr(text, "\"rows\":3") != NULL && strstr(text, "\"rows\":2") != NULL);
        jazmin_buffer_free(&buffer);
    }
    jazmin_reader_free(reader);

    /* (c) A compaction collapses the history to one version, and a note labels the new version 0 (spec 11.3). */
    CHECK(GOOD(jazmin_compact(out, NULL, NULL, "{\"note\": \"compacted\"}", &buffer, &error)));
    jazmin_buffer_free(&buffer);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, NULL, NULL, NULL, NULL, &reader, &error)));
    if (GOOD(jazmin_versions(reader, &buffer, &error))) {
        text = buffer.data == NULL ? "" : (const char *)buffer.data;
        CHECK(strstr(text, "\"version\":0,") != NULL && strstr(text, "\"note\":\"compacted\"") != NULL);
        CHECK(strstr(text, "\"version\":1,") == NULL && strstr(text, "\"note\":\"second\"") == NULL);
        jazmin_buffer_free(&buffer);
    }
    jazmin_reader_free(reader);
    remove(out);
}

/* Transactions (docs/design/transactions.md): several calls collected in memory and written by commit as one append.
 * Every new function is used: begin_append, the four row inputs (Arrow, JSON, CSV, XML), delete, commit, rollback and
 * free. The batch inserts through each input and deletes a pre-existing row; then a clash, a rollback, and spent
 * handles. The rows for the Arrow call are captured from a query of the base, as the append section captures them. */
static void transactions(void) {
    const char *out = "tx-by-every-function.jzm", *out2 = "tx2-by-every-function.jzm";
    const char *columns =
        "{\"columns\": [{\"name\": \"id\", \"type\": \"int\", \"nullable\": false},"
        " {\"name\": \"name\", \"type\": \"string\"}, {\"name\": \"country\", \"type\": \"string\"}]}";
    const char *base = "[{\"id\":1,\"name\":\"a\",\"country\":\"ZA\"},{\"id\":2,\"name\":\"b\",\"country\":\"ZA\"},"
                       "{\"id\":3,\"name\":\"c\",\"country\":\"NA\"},{\"id\":4,\"name\":\"d\",\"country\":\"ZA\"},"
                       "{\"id\":5,\"name\":\"e\",\"country\":\"ZA\"}]";
    const char *options = "{\"keyColumns\": [\"id\"], \"now\": 1766232000000}";
    const char *two = "[{\"id\":10,\"name\":\"j\",\"country\":\"ZA\"},{\"id\":11,\"name\":\"k\",\"country\":\"ZA\"}]";
    const char *one = "id,name,country\n12,l,ZA\n";
    const char *xml = "<jazmin><row><id>13</id><name>m</name><country>ZA</country></row></jazmin>";
    const char *up = "[{\"id\":99,\"name\":\"n\",\"country\":\"ZA\"}]"; /* a new key: an insert through upsert */
    const char *clash = "[{\"id\":200,\"name\":\"x\",\"country\":\"ZA\"}]";
    jazmin_reader *reader = NULL;
    jazmin_writer *writer = NULL;
    jazmin_transaction *txn = NULL;
    jazmin_stream *stream = NULL;
    jazmin_buffer buffer = {NULL, 0, NULL};
    jazmin_error *error = NULL;
    static uint8_t held[65536];
    size_t held_len = 0;
    size_t taken = 0;
    uint64_t count = 0;

    /* A base file of five rows (id 3 in country NA). */
    CHECK(GOOD(jazmin_create(out, NULL, NULL, NULL, columns, &writer, &error)));
    CHECK(GOOD(jazmin_writer_json(writer, NULL, "insert", NULL, (const uint8_t *)base, strlen(base), &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)) && holds(&buffer, "\"rowCount\":5"));
    jazmin_writer_free(writer);

    /* Two rows of the base captured as a whole Arrow stream, for the Arrow call. */
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, NULL, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_query(reader, NULL, "{\"limit\": 2}", &stream, &error)));
    while (GOOD(jazmin_stream_next(stream, &buffer, &error)) && buffer.len > 0) {
        if (held_len + buffer.len <= sizeof held) {
            memcpy(held + held_len, buffer.data, buffer.len);
            held_len += buffer.len;
        }
        jazmin_buffer_free(&buffer);
    }
    jazmin_stream_free(stream);
    jazmin_reader_free(reader);

    /* A transaction of six calls through every row input, and a delete of the pre-existing NA row. No lock is held
     * until commit. */
    CHECK(GOOD(jazmin_begin_append(out, NULL, NULL, NULL, options, &txn, &error)));
    CHECK(GOOD(jazmin_transaction_rows(txn, NULL, "insert", held, held_len, &error)));            /* ids 1, 2 again */
    CHECK(GOOD(jazmin_transaction_json(txn, NULL, "insert", NULL, (const uint8_t *)two, strlen(two), &error)));
    CHECK(GOOD(jazmin_transaction_csv(txn, NULL, "insert", (const uint8_t *)one, strlen(one), NULL, &error)));
    CHECK(GOOD(jazmin_transaction_xml(txn, NULL, "insert", NULL, (const uint8_t *)xml, strlen(xml), &error)));
    CHECK(GOOD(jazmin_transaction_json(txn, NULL, "upsert", NULL, (const uint8_t *)up, strlen(up), &error)));
    CHECK(GOOD(jazmin_transaction_delete(txn, NULL, "{\"country\": \"NA\"}", &error)));
    CHECK(GOOD(jazmin_transaction_commit(txn, &buffer, &error)) &&
          holds(&buffer, "\"rowCount\":11,\"inserted\":7,\"updated\":0,\"deleted\":1,\"appendCount\":1"));
    /* A call after a committed transaction is refused; the handle is still freed. */
    CHECK(jazmin_transaction_json(txn, NULL, "insert", NULL, (const uint8_t *)two, strlen(two), NULL) == JAZMIN_VALIDATION);
    jazmin_transaction_free(txn);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out, NULL, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 11);
    jazmin_reader_free(reader);
    remove(out);

    /* A clash: a delete that matches a row an earlier call adds is refused, and the file is left as it was. */
    CHECK(GOOD(jazmin_create(out2, NULL, NULL, NULL, columns, &writer, &error)));
    CHECK(GOOD(jazmin_writer_json(writer, NULL, "insert", NULL, (const uint8_t *)base, strlen(base), &error)));
    CHECK(GOOD(jazmin_writer_finish(writer, &buffer, &error)));
    jazmin_buffer_free(&buffer);
    jazmin_writer_free(writer);
    txn = NULL;
    CHECK(GOOD(jazmin_begin_append(out2, NULL, NULL, NULL, options, &txn, &error)));
    CHECK(GOOD(jazmin_transaction_json(txn, NULL, "insert", NULL, (const uint8_t *)clash, strlen(clash), &error)));
    CHECK(GOOD(jazmin_transaction_delete(txn, NULL, "{\"id\": 200}", &error)));
    CHECK(jazmin_transaction_commit(txn, &buffer, NULL) == JAZMIN_VALIDATION && buffer.data == NULL);
    CHECK(jazmin_transaction_json(txn, NULL, "insert", NULL, (const uint8_t *)clash, strlen(clash), NULL) == JAZMIN_VALIDATION);
    jazmin_transaction_free(txn);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out2, NULL, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 5); /* unchanged */
    jazmin_reader_free(reader);

    /* Rollback discards the calls and writes nothing; a second rollback is refused. */
    txn = NULL;
    CHECK(GOOD(jazmin_begin_append(out2, NULL, NULL, NULL, options, &txn, &error)));
    CHECK(GOOD(jazmin_transaction_json(txn, NULL, "insert", NULL, (const uint8_t *)clash, strlen(clash), &error)));
    CHECK(GOOD(jazmin_transaction_rollback(txn, &error)));
    CHECK(jazmin_transaction_rollback(txn, NULL) == JAZMIN_VALIDATION);
    jazmin_transaction_free(txn);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out2, NULL, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 5); /* still unchanged */
    jazmin_reader_free(reader);

    /* Split commit (the primitive the Java group writer uses): the same clash, but the calls before it are written and
     * taken says how many, instead of the whole batch being refused. The insert is taken (1) and the clashing delete
     * is left for a new append. */
    txn = NULL;
    CHECK(GOOD(jazmin_begin_append(out2, NULL, NULL, NULL, options, &txn, &error)));
    CHECK(GOOD(jazmin_transaction_json(txn, NULL, "insert", NULL, (const uint8_t *)clash, strlen(clash), &error)));
    CHECK(GOOD(jazmin_transaction_delete(txn, NULL, "{\"id\": 200}", &error)));
    CHECK(GOOD(jazmin_transaction_commit_splitting(txn, &taken, &buffer, &error)) && taken == 1 &&
          holds(&buffer, "\"inserted\":1,\"updated\":0,\"deleted\":0,\"appendCount\":1"));
    jazmin_buffer_free(&buffer);
    /* A call after a split commit is refused, as after any commit; taken_out may be NULL. */
    CHECK(jazmin_transaction_commit_splitting(txn, NULL, &buffer, NULL) == JAZMIN_VALIDATION && buffer.data == NULL);
    jazmin_transaction_free(txn);
    reader = NULL;
    CHECK(GOOD(jazmin_open_path(out2, NULL, NULL, NULL, NULL, &reader, &error)));
    CHECK(GOOD(jazmin_count(reader, NULL, NULL, &count, &error)) && count == 6); /* the insert was taken, the delete was not */
    jazmin_reader_free(reader);
    remove(out2);

    /* Nothing to free is freed without harm. */
    jazmin_transaction_free(NULL);
}

static void errors(void) {
    jazmin_reader *reader = NULL;
    jazmin_buffer buffer = {NULL, 0, NULL};
    jazmin_error *error = NULL;
    CHECK(jazmin_open_path(fixture("js-key.jzm"), NULL, NULL, NULL, NULL, &reader, &error) == JAZMIN_KEY);
    CHECK(reader == NULL && error != NULL && strlen(jazmin_error_message(error)) > 0);
    jazmin_error_free(error);
    CHECK(jazmin_open_path(fixture("no-such-file.jzm"), NULL, NULL, NULL, NULL, &reader, NULL) == JAZMIN_IO);
    CHECK(jazmin_describe(NULL, "file", &buffer, NULL) == JAZMIN_VALIDATION);
    /* Nothing to free is freed without harm. */
    jazmin_buffer_free(&buffer);
    jazmin_buffer_free(NULL);
    jazmin_error_free(NULL);
    jazmin_reader_free(NULL);
    jazmin_stream_free(NULL);
    CHECK(strcmp(jazmin_error_message(NULL), "") == 0);
}

int main(int count, char **arguments) {
    folder = count > 1 ? arguments[1] : "../../spec/fixtures";
    CHECK(jazmin_abi_version() == JAZMIN_ABI_VERSION);
    CHECK(strlen(jazmin_version()) >= 5);
    rows();
    memory();
    cache();
    owner_side();
    stored_files_and_locks();
    links_and_publisher();
    writing();
    csv();
    new_keys();
    enriched_files();
    versions();
    transactions();
    errors();
    printf(failures == 0 ? "every function works, version %s\n" : "there are failures, version %s\n", jazmin_version());
    return failures == 0 ? 0 : 1;
}
