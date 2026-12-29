package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.file.Path;

/**
 * Where reading a JAZMIN file starts.
 *
 * <pre>{@code
 * try (JazminReader reader = Jazmin.open(Path.of("people.jzm"))) {
 *     long southAfricans = reader.count(Filter.json("{\"country\": \"ZA\"}"));
 * }
 * }</pre>
 *
 * <p>The work is done by JAZMIN's C library, which Java calls through {@code java.lang.foreign}: start the program
 * with {@code --enable-native-access=ALL-UNNAMED} (or the module's name). The system property {@code jazmin.library}
 * names the C library to load, when the one in the jar is not to be used.
 */
public final class Jazmin {
    private Jazmin() {
    }

    /** The version of the C library that does the work, such as "0.6.0". */
    public static String version() {
        return Native.version();
    }

    /** Opens a file that has no key. */
    public static JazminReader open(Path path) throws IOException {
        return open(path, null);
    }

    /**
     * Opens a file. Rows that are added to the file later are seen by opening it again.
     *
     * @throws IOException when the file cannot be read from storage
     * @throws JazminFormatException when it is not a JAZMIN file, or is damaged
     * @throws JazminKeyException when the key or password does not open it (also its three kinds)
     */
    public static JazminReader open(Path path, OpenOptions options) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        return opened(options, (arena, key, password, token, json, out, error) ->
                (int) Native.OPEN_PATH.invokeExact(Native.text(arena, path.toString()), key, password, token, json, out, error));
    }

    /** Opens a file from its bytes, which are copied, with no key. */
    public static JazminReader open(byte[] file) throws IOException {
        return open(file, null);
    }

    /** Opens a file from its bytes, which are copied. */
    public static JazminReader open(byte[] file, OpenOptions options) throws IOException {
        java.util.Objects.requireNonNull(file, "file");
        return opened(options, (arena, key, password, token, json, out, error) -> {
            MemorySegment data = file.length == 0 ? arena.allocate(1) : arena.allocateFrom(ValueLayout.JAVA_BYTE, file);
            return (int) Native.OPEN_MEMORY.invokeExact(data, (long) file.length, key, password, token, json, out, error);
        });
    }

    /** Opens a file from a stream, which is read fully into memory, with no key. See {@link #open(InputStream, OpenOptions)}. */
    public static JazminReader open(InputStream stream) throws IOException {
        return open(stream, null);
    }

    /**
     * Opens a file from a stream, which is read fully into memory and then opened as {@link #open(byte[], OpenOptions)}
     * opens those bytes: the whole file is held, so prefer {@link #open(Path, OpenOptions)} for a file on disk, which
     * reads it as it goes. The stream is read to its end but not closed: close it yourself.
     *
     * @throws IOException when the stream cannot be read
     * @throws JazminFormatException when it is not a JAZMIN file, or is damaged
     * @throws JazminKeyException when the key or password does not open it (also its three kinds)
     */
    public static JazminReader open(InputStream stream, OpenOptions options) throws IOException {
        java.util.Objects.requireNonNull(stream, "stream");
        return open(stream.readAllBytes(), options);
    }

    private interface Opening {
        int open(Arena arena, MemorySegment key, MemorySegment password, MemorySegment token, MemorySegment json, MemorySegment out,
                MemorySegment error) throws Throwable;
    }

    private static JazminReader opened(OpenOptions given, Opening opening) throws IOException {
        OpenOptions options = given == null ? new OpenOptions() : given;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment key = options.key.toNative(arena);
            MemorySegment password = options.password.toNative(arena);
            MemorySegment token = options.unlockToken.toNative(arena);
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = opening.open(arena, key, password, token, Native.text(arena, options.json()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password, token);
                options.key.wipe();
                options.password.wipe();
                options.unlockToken.wipe();
            }
            Native.check(status, error);
            return new JazminReader(out.get(ValueLayout.ADDRESS, 0));
        }
    }

    /** A new key for a file ("jzk1-..."): keep it, the file cannot be read without it. */
    public static String newKey() {
        return generated("key", null);
    }

    /** A new access key ("jza1-...") of a shared file's owner key, to grant with {@link Grant#key}. */
    public static String newAccessKey(String ownerKey) {
        return generated("accessKey", java.util.Objects.requireNonNull(ownerKey, "ownerKey"));
    }

    /** A new unlock token ("jzu1-...") for an online grant ({@link Grant#unlockToken}). */
    public static String newUnlockToken() {
        return generated("unlockToken", null);
    }

    /** A new unlock token ("jzf1-...") for a lock ({@link LockSpec#unlockToken}). */
    public static String newFileUnlockToken() {
        return generated("fileUnlockToken", null);
    }

    private static String generated(String what, String ownerKey) {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment key = Native.secret(arena, ownerKey);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.GENERATE.invokeExact(Native.text(arena, what), key, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key);
            }
            Native.check(status, error);
            return Native.takenText(out);
        } catch (IOException failed) {
            throw new JazminException(failed.getMessage());
        }
    }

    /**
     * The columns of a table made for Arrow data, from the start of an Arrow IPC stream (its schema; more may
     * follow). Change them before giving them to {@link CreateOptions#columns}: a description, an index.
     *
     * @throws JazminValidationException for an Arrow type that JAZMIN has none for, by its name
     */
    public static java.util.List<ColumnSpec> arrowColumns(byte[] arrow) {
        java.util.Objects.requireNonNull(arrow, "arrow");
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arrow.length == 0 ? arena.allocate(1) : arena.allocateFrom(ValueLayout.JAVA_BYTE, arrow);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.ARROW_COLUMNS.invokeExact(data, (long) arrow.length, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            return Json.list(Json.parse(Native.takenText(out))).stream().map(column -> ColumnSpec.from(Json.object(column))).toList();
        } catch (IOException failed) {
            throw new JazminException(failed.getMessage());
        }
    }

    /** The columns of a table made for CSV text, with a comma between its fields: see {@link #csvColumns(byte[], CsvOptions)}. */
    public static java.util.List<ColumnSpec> csvColumns(byte[] csv) {
        return csvColumns(csv, null);
    }

    /**
     * The columns of a table made for CSV text (RFC 4180, UTF-8), worked out from every record. The first record is
     * the header, the names of the columns; a name left out is column1, column2 and so on, by its place. A column is
     * an int, a float or a bool when every value in it is one, and else a string; it is nullable when a record has
     * no value in it. With {@link CsvOptions#inferTypes} false every column is a string, which keeps a value such as
     * 0042 as it is. Change the columns before giving them to {@link CreateOptions#columns}: a decimal, a datetime,
     * an index. The rows are given with {@link JazminWriter#csv}.
     *
     * @throws JazminValidationException for text with no header, or a record with more fields than the header
     */
    public static java.util.List<ColumnSpec> csvColumns(byte[] csv, CsvOptions options) {
        java.util.Objects.requireNonNull(csv, "csv");
        try {
            return csvColumns(csv, null, options);
        } catch (IOException failed) {
            throw new JazminException(failed.getMessage());
        }
    }

    /** The columns of a table made for a file of CSV text, with a comma between its fields. */
    public static java.util.List<ColumnSpec> csvColumns(Path csv) throws IOException {
        return csvColumns(csv, null);
    }

    /**
     * As {@link #csvColumns(byte[], CsvOptions)}, for a file of CSV text on disk, which is read a block at a time: a
     * file of any size is never held.
     *
     * @throws IOException when the file can't be read
     */
    public static java.util.List<ColumnSpec> csvColumns(Path csv, CsvOptions options) throws IOException {
        java.util.Objects.requireNonNull(csv, "csv");
        return csvColumns(null, csv, options);
    }

    private static java.util.List<ColumnSpec> csvColumns(byte[] csv, Path from, CsvOptions options) throws IOException {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = csv == null || csv.length == 0 ? MemorySegment.NULL : arena.allocateFrom(ValueLayout.JAVA_BYTE, csv);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Csv.COLUMNS.invokeExact(data, csv == null ? 0L : (long) csv.length, Native.text(arena, from == null ? null : from.toString()),
                        Native.text(arena, options == null ? null : options.columnsJson()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            return Json.list(Json.parse(Native.takenText(out))).stream().map(column -> ColumnSpec.from(Json.object(column))).toList();
        }
    }

    /** The columns of a table made for JSON (an array of objects, JSON Lines, or one object): see {@link #jsonColumns(byte[], JsonOptions)}. */
    public static java.util.List<ColumnSpec> jsonColumns(byte[] json) {
        return jsonColumns(json, null);
    }

    /**
     * The columns of a table made for JSON (spec 10.1, UTF-8): an array of objects, JSON Lines (one object a line), or
     * a single object. A member's name is a column; its type is an int, a float, a bool or a string when every value
     * in it is one, a nested array or object is json, and a mix that no scalar type holds is json. The columns are in
     * the order the objects first show them, and one is nullable when an object leaves it out or gives it null. With
     * {@link JsonOptions#detectDates} true a string that is an ISO 8601 datetime is a datetime. Change the columns
     * before giving them to {@link CreateOptions#columns}: a decimal, a datetime, an index. The rows are given with
     * {@link JazminWriter#json}.
     *
     * @throws JazminValidationException for JSON that is not an object or an array of them, or that has no object
     */
    public static java.util.List<ColumnSpec> jsonColumns(byte[] json, JsonOptions options) {
        java.util.Objects.requireNonNull(json, "json");
        try {
            return jsonColumns(json, null, options);
        } catch (IOException failed) {
            throw new JazminException(failed.getMessage());
        }
    }

    /** The columns of a table made for a file of JSON on disk. */
    public static java.util.List<ColumnSpec> jsonColumns(Path json) throws IOException {
        return jsonColumns(json, null);
    }

    /**
     * As {@link #jsonColumns(byte[], JsonOptions)}, for a file of JSON on disk, which is read a block at a time: a file
     * of any size is never held, so the columns of a large file are found with bounded memory.
     *
     * @throws IOException when the file can't be read
     */
    public static java.util.List<ColumnSpec> jsonColumns(Path json, JsonOptions options) throws IOException {
        java.util.Objects.requireNonNull(json, "json");
        return jsonColumns(null, json, options);
    }

    private static java.util.List<ColumnSpec> jsonColumns(byte[] json, Path from, JsonOptions options) throws IOException {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = json == null || json.length == 0 ? MemorySegment.NULL : arena.allocateFrom(ValueLayout.JAVA_BYTE, json);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Json.COLUMNS.invokeExact(data, json == null ? 0L : (long) json.length, Native.text(arena, from == null ? null : from.toString()),
                        Native.text(arena, options == null ? null : options.columnsJson()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            return Json.list(Json.parse(Native.takenText(out))).stream().map(column -> ColumnSpec.from(Json.object(column))).toList();
        }
    }

    /** The columns of a table made for XML (the canonical tabular shape): see {@link #xmlColumns(byte[], XmlOptions)}. */
    public static java.util.List<ColumnSpec> xmlColumns(byte[] xml) {
        return xmlColumns(xml, null);
    }

    /**
     * The columns of a table made for XML: a root element whose children are rows, each row's child elements the fields
     * of a row ({@code <jazmin><row><id>1</id><name>Ann</name></row></jazmin>}). An element's name is a column; its type
     * is inferred from its values (a whole number is an int, a decimal a float, {@code true}/{@code false} a bool, the
     * rest a string), unless {@link XmlOptions#inferTypes} is false, which keeps every column a string. The columns are
     * in the order the rows first show them, and one is nullable when a row leaves it out or gives it empty. Change the
     * columns before giving them to {@link CreateOptions#columns}: a decimal, a datetime, an index. The rows are given
     * with {@link JazminWriter#xml}.
     *
     * @throws JazminValidationException for XML that is not well formed, has a DOCTYPE, or whose bytes are not UTF-8
     */
    public static java.util.List<ColumnSpec> xmlColumns(byte[] xml, XmlOptions options) {
        java.util.Objects.requireNonNull(xml, "xml");
        try {
            return xmlColumns(xml, null, options);
        } catch (IOException failed) {
            throw new JazminException(failed.getMessage());
        }
    }

    /** The columns of a table made for a file of XML on disk. */
    public static java.util.List<ColumnSpec> xmlColumns(Path xml) throws IOException {
        return xmlColumns(xml, null);
    }

    /**
     * As {@link #xmlColumns(byte[], XmlOptions)}, for a file of XML on disk, which is read a block at a time: a file of
     * any size is never held.
     *
     * @throws IOException when the file can't be read
     */
    public static java.util.List<ColumnSpec> xmlColumns(Path xml, XmlOptions options) throws IOException {
        java.util.Objects.requireNonNull(xml, "xml");
        return xmlColumns(null, xml, options);
    }

    private static java.util.List<ColumnSpec> xmlColumns(byte[] xml, Path from, XmlOptions options) throws IOException {
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = xml == null || xml.length == 0 ? MemorySegment.NULL : arena.allocateFrom(ValueLayout.JAVA_BYTE, xml);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Xml.COLUMNS.invokeExact(data, xml == null ? 0L : (long) xml.length, Native.text(arena, from == null ? null : from.toString()),
                        Native.text(arena, options == null ? null : options.columnsJson()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            return Json.list(Json.parse(Native.takenText(out))).stream().map(column -> ColumnSpec.from(Json.object(column))).toList();
        }
    }

    /**
     * Starts a new file at a path. Nothing is at the path until {@link JazminWriter#finish}; a file that was there is
     * there, as it was, until then, and if the writer is given up.
     *
     * @throws JazminValidationException when the options are not right: no columns, a type that is not one
     */
    public static JazminWriter create(Path path, CreateOptions options) throws IOException {
        return started(Native.CREATE, path, java.util.Objects.requireNonNull(options, "options"), true);
    }

    /**
     * Starts an append: rows added to the file at a path, after its last version, without writing it again. The
     * file's lock (the file path + ".lock") is held until the writer is finished or closed.
     */
    public static JazminWriter append(Path path, AppendOptions options) throws IOException {
        return started(Native.APPEND, path, options == null ? new AppendOptions() : options, false);
    }

    /** Starts a transaction on the file at a path, with no options: see {@link #beginAppend(Path, AppendOptions)}. */
    public static JazminTransaction beginAppend(Path path) throws IOException {
        return beginAppend(path, null);
    }

    /**
     * Starts a transaction: several calls ({@link JazminTransaction#insert}, {@link JazminTransaction#upsert},
     * {@link JazminTransaction#delete}) collected in memory and written by {@link JazminTransaction#commit} as one
     * append, all of them or none. Unlike {@link #append}, this opens no file and takes no lock here: the file is
     * opened and its lock taken only by {@code commit}, so another writer may work on the file until then. A committed
     * batch is byte-for-byte the file a single {@link #append} of the merged rows writes — parity, not a format change.
     *
     * <p>{@code options} are {@link #append}'s that apply to the whole append (key, password, keyColumns, table,
     * metadata, grants, columns, now, codec, level, chunkRows, chunkBytes); the rows to insert, upsert and delete come
     * through the transaction's calls, so a {@code delete} given as an option is refused (it is a call of its own).
     */
    public static JazminTransaction beginAppend(Path path, AppendOptions given) throws IOException {
        return beginAppend(path, given, true);
    }

    /**
     * Starts a transaction, wiping the options' secrets afterwards unless {@code keepSecrets}. A group writer
     * ({@link #openWriter}) keeps them: it opens a transaction per batch from the one options object, and wipes the
     * secrets itself when it is closed.
     */
    static JazminTransaction beginAppend(Path path, AppendOptions given, boolean wipeSecrets) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        AppendOptions options = given == null ? new AppendOptions() : given;
        SecretSet named = new SecretSet();
        java.util.Map<String, Object> members = options.members(named);
        String json = members.isEmpty() ? null : Json.write(members);
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment secrets = named.make(arena);
            MemorySegment key = options.key.toNative(arena);
            MemorySegment password = options.password.toNative(arena);
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Transactions.BEGIN_APPEND.invokeExact(Native.text(arena, path.toString()), key, password, secrets,
                        Native.text(arena, json), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password);
                if (wipeSecrets) {
                    options.key.wipe();
                    options.password.wipe();
                }
                SecretSet.free(secrets);
            }
            Native.check(status, error);
            return new JazminTransaction(out.get(ValueLayout.ADDRESS, 0));
        }
    }

    /** Opens a group writer on the file at a path, with no options: see {@link #openWriter(Path, AppendOptions, java.time.Duration, int)}. */
    public static JazminAppendWriter openWriter(Path path) {
        return openWriter(path, null);
    }

    /** Opens a group writer with the given options, a batch written as soon as the writer drains and up to 10,000 rows. */
    public static JazminAppendWriter openWriter(Path path, AppendOptions options) {
        return openWriter(path, options, java.time.Duration.ZERO, 10_000);
    }

    /**
     * Opens a group writer: many threads' {@link JazminAppendWriter#insert}, {@link JazminAppendWriter#upsert} and
     * {@link JazminAppendWriter#delete} calls merged into few appends (group commit), each call returning a
     * {@link java.util.concurrent.CompletableFuture} of the result of the append that wrote it. Fewer appends mean
     * fewer pairs of flushes to disk (spec 11.2), so many callers get far more rows per second than one append a call.
     * A merged batch is byte-for-byte a single {@link #append} of the same calls — parity, not a format change.
     *
     * <p>A background thread drains a queue: a batch starts as soon as the writer is idle (or {@code maxDelay} after
     * its first call) and takes queued calls up to {@code maxRows} rows (at least one). {@code options} are
     * {@link #append}'s that apply to every batch (key, password, keyColumns, table, codec, level, chunkRows,
     * chunkBytes, now); those that change the file as a whole (metadata, removeFiles, grants, columns) and a
     * {@code delete} given as an option are refused — use {@link #append} or {@link #beginAppend} for those.
     *
     * @param maxDelay how long to wait for more calls before writing a batch, or {@link java.time.Duration#ZERO} to
     *        write as soon as the writer drains
     * @param maxRows the most rows one batch (one append) writes, 1 or more (default 10,000)
     * @throws JazminValidationException when maxRows is less than 1, maxDelay is negative, or an option every batch
     *         would write again is set
     */
    public static JazminAppendWriter openWriter(Path path, AppendOptions options, java.time.Duration maxDelay, int maxRows) {
        java.util.Objects.requireNonNull(path, "path");
        return new JazminAppendWriter(path, options == null ? new AppendOptions() : options, maxDelay, maxRows);
    }

    /** Starts an update: the file at a path written again, with changes. Its lock is held as for an append. */
    public static JazminWriter update(Path path, UpdateOptions options) throws IOException {
        return started(Native.UPDATE, path, options == null ? new UpdateOptions() : options, false);
    }

    private static JazminWriter started(java.lang.invoke.MethodHandle function, Path path, WriteOptions<?> options, boolean always) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        SecretSet named = new SecretSet();
        java.util.Map<String, Object> members = options.members(named);
        String json = members.isEmpty() && !always ? null : Json.write(members);
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment secrets = named.make(arena);
            MemorySegment key = options.key.toNative(arena);
            MemorySegment password = options.password.toNative(arena);
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) function.invokeExact(Native.text(arena, path.toString()), key, password, secrets, Native.text(arena, json), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password);
                options.key.wipe();
                options.password.wipe();
                SecretSet.free(secrets);
            }
            Native.check(status, error);
            return new JazminWriter(out.get(ValueLayout.ADDRESS, 0));
        }
    }

    /**
     * Applies a change file ({@link JazminReader#writeChanges}) to the file at a path, as the file's document allows
     * changes now. The changes that can be applied are written; those held and those refused are in the answer.
     */
    public static Applied applyChanges(Path path, byte[] changeFile, ApplyOptions given) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        java.util.Objects.requireNonNull(changeFile, "changeFile");
        ApplyOptions options = given == null ? new ApplyOptions() : given;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment change = changeFile.length == 0 ? arena.allocate(1) : arena.allocateFrom(ValueLayout.JAVA_BYTE, changeFile);
            MemorySegment key = options.key.toNative(arena);
            MemorySegment password = options.password.toNative(arena);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.APPLY_CHANGES.invokeExact(Native.text(arena, path.toString()), change, (long) changeFile.length, key, password,
                        Native.text(arena, options.json()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password);
                options.key.wipe();
                options.password.wipe();
            }
            Native.check(status, error);
            return Applied.from(Json.parse(Native.takenText(out)));
        }
    }

    /**
     * Writes the file at a path again under another key, or a password: only the new one opens the result. Nothing of
     * the file's earlier versions is left under the old key, and the new version has an id of its own; copies of the
     * old version stay readable with the old key. One writer at a time, as for {@link #update}; if anything fails, the
     * file is as it was.
     *
     * <p>A file with no key has none to change, and a file shared with access keys has an owner key:
     * {@link #rotateOwnerKey(Path, String)} gives it a new one.
     *
     * @return the new file's size in bytes
     * @throws JazminKeyException when what was given does not open the file
     * @throws JazminValidationException when neither a new key nor a new password is given, or both
     */
    public static long rotateKey(Path path, RotateOptions given) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        RotateOptions options = given == null ? new RotateOptions() : given;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment key = options.key.toNative(arena);
            MemorySegment password = options.password.toNative(arena);
            MemorySegment newKey = options.newKey.toNative(arena);
            MemorySegment newPassword = options.newPassword.toNative(arena);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Keys.ROTATE.invokeExact(Native.text(arena, path.toString()), key, password, newKey, newPassword,
                        Native.text(arena, options.json()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password, newKey, newPassword);
                options.key.wipe();
                options.password.wipe();
                options.newKey.wipe();
                options.newPassword.wipe();
            }
            checkNewKey(status, error);
            return Json.whole(Json.object(Json.parse(Native.takenText(out))).get("bytes"));
        }
    }

    /** Gives a shared file a new owner key, which is made here. See {@link #rotateOwnerKey(Path, String, String)}. */
    public static OwnerKeyRotation rotateOwnerKey(Path path, String ownerKey) throws IOException {
        return rotateOwnerKey(path, ownerKey, null);
    }

    /**
     * Gives a file shared with access keys a new owner key, for when the old one may be known to someone else. Every
     * access key is replaced too, since each says which owner it is of: a grant keeps its rows, columns, file groups,
     * label, the time it expires and its limit, under a new access key, and an online grant gets a new unlock token.
     * A grant whose time has passed is left out. The old owner key, the old access keys and the old unlock tokens open
     * nothing of the new version; copies of the old version stay readable with them. One writer at a time, as for
     * {@link #update}; if anything fails, the file is as it was.
     *
     * <p>The answer is the only record of the new keys: keep the owner key, and hand each person theirs.
     *
     * @param ownerKey the owner key now
     * @param newOwnerKey the new owner key ("jzk1-...", from {@link #newKey}), or null for one that is made here
     * @throws JazminKeyException when ownerKey is not the file's owner key
     * @throws JazminValidationException when the file is not shared with access keys ({@link #rotateKey} changes the
     *         key of such a file), or newOwnerKey is not a file's key
     */
    public static OwnerKeyRotation rotateOwnerKey(Path path, String ownerKey, String newOwnerKey) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        java.util.Objects.requireNonNull(ownerKey, "ownerKey");
        try (Arena arena = Arena.ofConfined()) {
            // The C library puts the new keys in this set and names them in its answer: no key is in the JSON.
            MemorySegment made = SecretSet.empty(arena);
            try {
                MemorySegment key = Native.secret(arena, ownerKey);
                MemorySegment newKey = Native.secret(arena, newOwnerKey);
                MemorySegment out = Native.bufferPlace(arena);
                MemorySegment error = Native.errorPlace(arena);
                int status;
                try {
                    status = (int) Native.Keys.ROTATE_OWNER.invokeExact(Native.text(arena, path.toString()), key, newKey, made, out, error);
                } catch (Throwable failed) {
                    throw Native.unexpected(failed);
                } finally {
                    Native.wipe(key, newKey);
                }
                checkNewKey(status, error);
                java.util.Map<String, Object> answer = Json.object(Json.parse(Native.takenText(out)));
                java.util.List<RotatedAccessKey> keys = new java.util.ArrayList<>();
                for (Object entry : Json.list(answer.get("accessKeys"))) {
                    java.util.Map<String, Object> one = Json.object(entry);
                    keys.add(new RotatedAccessKey(Json.text(one.get("previous")), (String) one.get("keyId"), SecretSet.made(arena, made, one.get("key")),
                            (String) one.get("label"), "online".equals(one.get("mode")), FileAccess.time(one.get("expires")),
                            SecretSet.made(arena, made, one.get("unlockToken"))));
                }
                return new OwnerKeyRotation(SecretSet.made(arena, made, answer.get("ownerKey")), keys);
            } finally {
                SecretSet.free(made);
            }
        }
    }

    /** As {@link Native#check}, with the two functions for new keys named as this library names them. */
    private static void checkNewKey(int status, MemorySegment error) throws IOException {
        try {
            Native.check(status, error);
        } catch (JazminValidationException refused) {
            String message = refused.getMessage().replace("jazmin_rotate_owner_key", "rotateOwnerKey").replace("jazmin_rotate_key", "rotateKey");
            throw message.equals(refused.getMessage()) ? refused : new JazminValidationException(message);
        }
    }

    /** Checks who published a file, with no key. */
    public static PublisherResult verifyPublisher(Path path) throws IOException {
        return verifyPublisher(path, null);
    }

    /**
     * Checks who published a file: its publisher signature, against the roots the C library trusts. An unsigned file, a
     * bad signature and a damaged file are answers, not exceptions.
     */
    public static PublisherResult verifyPublisher(Path path, PublisherOptions given) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        PublisherOptions options = given == null ? new PublisherOptions() : given;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment key = options.key.toNative(arena);
            MemorySegment password = options.password.toNative(arena);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.VERIFY_PUBLISHER.invokeExact(Native.text(arena, path.toString()), key, password,
                        Native.text(arena, options.json()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password);
                options.key.wipe();
                options.password.wipe();
            }
            Native.check(status, error);
            return PublisherResult.from(Json.parse(Native.takenText(out)));
        }
    }

    // The owner-side key service (#568) and the dedicated compaction (spec 11.1). A key or a token is never put in
    // JSON: the list functions hand their tokens back through a set of secrets the C library fills.

    /**
     * What a file says of itself with no key (spec 5.1): its id and what it uses, read from the first 64 bytes. A key
     * service can see what a file is before it is asked for anything; nothing it gives is a secret.
     *
     * @throws JazminFormatException when it is not a JAZMIN file, or its first bytes are damaged
     * @throws IOException when the file cannot be read from storage
     */
    public static FileInfo inspect(Path path) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.KeyService.INSPECT.invokeExact(Native.text(arena, path.toString()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            return FileInfo.from(Native.takenText(out));
        }
    }

    /**
     * The id of an access key ("jza1-..."), 16 hexadecimal digits: what names the key to a key service, where the key
     * itself is not given. An id is not a secret, and is derived from the key alone, so it is stable.
     *
     * @throws JazminValidationException when it is not an access key
     */
    public static String accessKeyId(String accessKey) {
        java.util.Objects.requireNonNull(accessKey, "accessKey");
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment key = Native.secret(arena, accessKey);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.KeyService.ACCESS_KEY_ID.invokeExact(key, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key);
            }
            Native.check(status, error);
            return Native.takenText(out);
        } catch (IOException failed) {
            throw new JazminException(failed.getMessage());
        }
    }

    /** The unlock token of an online grant, checked against the clock. See {@link #issueUnlockToken(Path, String, String, java.time.Instant)}. */
    public static String issueUnlockToken(Path path, String ownerKey, String accessKey) throws IOException {
        return issueUnlockToken(path, ownerKey, accessKey, null);
    }

    /**
     * The unlock token ("jzu1-...") of an online grant (spec 7.7), for a key service to hand to the person who holds
     * the key, after its own checks. The owner key is required. The grant is found by its access key or the key's id
     * ({@link #accessKeyId}).
     *
     * @param now the time the grant's expiry is checked against, or null for the clock
     * @throws JazminValidationException when the key is offline, or has no grant in this file
     * @throws JazminAccessExpiredException when the grant's time has passed
     */
    public static String issueUnlockToken(Path path, String ownerKey, String accessKey, java.time.Instant now) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        java.util.Objects.requireNonNull(ownerKey, "ownerKey");
        java.util.Objects.requireNonNull(accessKey, "accessKey");
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment owner = Native.secret(arena, ownerKey);
            MemorySegment access = Native.secret(arena, accessKey);
            String options = now == null ? null : Json.write(java.util.Map.of("now", now.toEpochMilli()));
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.KeyService.ISSUE_UNLOCK_TOKEN.invokeExact(Native.text(arena, path.toString()), owner, access,
                        Native.text(arena, options), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(owner, access);
            }
            Native.check(status, error);
            return Native.takenText(out);
        }
    }

    /**
     * The unlock tokens of a file's online grants (spec 7.7), in the file's order, for a key service that stores them
     * instead of the owner key. Each entry carries the token itself. The owner key is required.
     */
    public static java.util.List<UnlockTokenInfo> listUnlockTokens(Path path, String ownerKey) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        java.util.Objects.requireNonNull(ownerKey, "ownerKey");
        try (Arena arena = Arena.ofConfined()) {
            // The C library puts the tokens in this set, named in its answer: no token is in the JSON.
            MemorySegment made = SecretSet.empty(arena);
            try {
                MemorySegment owner = Native.secret(arena, ownerKey);
                MemorySegment out = Native.bufferPlace(arena);
                MemorySegment error = Native.errorPlace(arena);
                int status;
                try {
                    status = (int) Native.KeyService.LIST_UNLOCK_TOKENS.invokeExact(Native.text(arena, path.toString()), owner, made, out, error);
                } catch (Throwable failed) {
                    throw Native.unexpected(failed);
                } finally {
                    Native.wipe(owner);
                }
                Native.check(status, error);
                java.util.List<UnlockTokenInfo> tokens = new java.util.ArrayList<>();
                for (Object entry : Json.list(Json.parse(Native.takenText(out)))) {
                    java.util.Map<String, Object> m = Json.object(entry);
                    tokens.add(new UnlockTokenInfo((String) m.get("keyId"), (String) m.get("label"), FileAccess.time(m.get("expires")),
                            SecretSet.made(arena, made, m.get("token"))));
                }
                return java.util.Collections.unmodifiableList(tokens);
            } finally {
                SecretSet.free(made);
            }
        }
    }

    /**
     * The access key a shared file grants, found in its grant list by the key or the key's id ({@link #accessKeyId}):
     * for example to see whose grant sent a change file back (spec 7.8). The owner key is required.
     *
     * @throws JazminValidationException when the file is not shared, or no grant has that key
     */
    public static String accessKeyOf(Path path, String ownerKey, String accessKey) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        java.util.Objects.requireNonNull(ownerKey, "ownerKey");
        java.util.Objects.requireNonNull(accessKey, "accessKey");
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment owner = Native.secret(arena, ownerKey);
            MemorySegment access = Native.secret(arena, accessKey);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.KeyService.ACCESS_KEY_OF.invokeExact(Native.text(arena, path.toString()), owner, access, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(owner, access);
            }
            Native.check(status, error);
            return Native.takenText(out);
        }
    }

    /**
     * The unlock tokens of a file's online locks (spec 6.8.1), by lock id, for a key service that stores them instead
     * of the owner key. A password lock has none, so it is not listed. Each entry carries the token itself. The owner
     * key is required.
     */
    public static java.util.List<FileUnlockTokenInfo> listFileUnlockTokens(Path path, String ownerKey) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        java.util.Objects.requireNonNull(ownerKey, "ownerKey");
        try (Arena arena = Arena.ofConfined()) {
            // The C library puts the tokens in this set, named in its answer: no token is in the JSON.
            MemorySegment made = SecretSet.empty(arena);
            try {
                MemorySegment owner = Native.secret(arena, ownerKey);
                MemorySegment out = Native.bufferPlace(arena);
                MemorySegment error = Native.errorPlace(arena);
                int status;
                try {
                    status = (int) Native.KeyService.LIST_FILE_UNLOCK_TOKENS.invokeExact(Native.text(arena, path.toString()), owner, made, out, error);
                } catch (Throwable failed) {
                    throw Native.unexpected(failed);
                } finally {
                    Native.wipe(owner);
                }
                Native.check(status, error);
                java.util.List<FileUnlockTokenInfo> tokens = new java.util.ArrayList<>();
                for (Object entry : Json.list(Json.parse(Native.takenText(out)))) {
                    java.util.Map<String, Object> m = Json.object(entry);
                    tokens.add(new FileUnlockTokenInfo((String) m.get("lockId"), (String) m.get("kind"), (String) m.get("keyService"),
                            SecretSet.made(arena, made, m.get("token"))));
                }
                return java.util.Collections.unmodifiableList(tokens);
            } finally {
                SecretSet.free(made);
            }
        }
    }

    /**
     * The unlock token ("jzf1-...") of one online lock (spec 6.8.1), which a key service hands to a person who passed
     * its checks; {@link JazminReader#unlock} opens the lock with it. The owner key is required. The token stays the
     * same across updates and appends.
     *
     * @throws JazminValidationException when the lock is a password lock, or is not in the file
     */
    public static String issueFileUnlockToken(Path path, String ownerKey, String lockId) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        java.util.Objects.requireNonNull(ownerKey, "ownerKey");
        java.util.Objects.requireNonNull(lockId, "lockId");
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment owner = Native.secret(arena, ownerKey);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.KeyService.ISSUE_FILE_UNLOCK_TOKEN.invokeExact(Native.text(arena, path.toString()), owner,
                        Native.text(arena, lockId), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(owner);
            }
            Native.check(status, error);
            return Native.takenText(out);
        }
    }

    /** Writes a file at a path again in full, with no options. See {@link #compact(Path, CompactOptions)}. */
    public static CompactResult compact(Path path) throws IOException {
        return compact(path, null);
    }

    /**
     * Writes the file at a path again in full (spec 11.1): the rows that appends deleted or replaced are left out, the
     * versions before the last are gone, and each index is one piece again. It is an update with no changes, with the
     * size of the file before and after, read while the file's lock is held. A file shared with access keys is written
     * again with fresh secrets, and a grant whose time has passed is left out.
     *
     * @throws JazminKeyException when the key or password does not open the file
     * @throws JazminFileLockedException when another writer holds the file's lock
     * @throws JazminValidationException when the options ask for a change a compaction does not make
     */
    public static CompactResult compact(Path path, CompactOptions given) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        CompactOptions options = given == null ? new CompactOptions() : given;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment key = options.key.toNative(arena);
            MemorySegment password = options.password.toNative(arena);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.KeyService.COMPACT.invokeExact(Native.text(arena, path.toString()), key, password,
                        Native.text(arena, options.json()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password);
                options.key.wipe();
                options.password.wipe();
            }
            Native.check(status, error);
            return CompactResult.from(Native.takenText(out));
        }
    }
}
