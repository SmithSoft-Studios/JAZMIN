package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.lang.ref.Cleaner;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.locks.ReentrantReadWriteLock;

/**
 * An open JAZMIN file: what it says of itself, its rows, its stored files. Get one from {@link Jazmin#open}.
 *
 * <p>Several threads may use one reader at once. Close it when done; a reader that is never closed is freed when Java
 * collects it. Streams of rows it gave go on working after it is closed.
 *
 * <p>A table is named where one can be: the file's first is read when none is.
 */
public final class JazminReader implements AutoCloseable {
    /** For {@link #readFile(String, long, long)}: up to the file's end. */
    public static final long END = -1L;

    private final Handle handle;
    // Null for a reader leased from a JazminReaderCache: the lease owns the file and frees it, not this view.
    private final Cleaner.Cleanable cleanable;
    // Calls share the reader; close() waits for those under way.
    private final ReentrantReadWriteLock use = new ReentrantReadWriteLock();

    JazminReader(MemorySegment reader) {
        this(reader, true);
    }

    /**
     * @param owned true for a reader this object frees when closed or collected; false for a borrowed view of a
     *     reader a {@link JazminReaderLease} owns, which this view never frees and must not be used past the lease.
     */
    JazminReader(MemorySegment reader, boolean owned) {
        this.handle = new Handle(reader, Native.READER_FREE);
        this.cleanable = owned ? handle.freedWith(this) : null;
    }

    private interface Call<T> {
        T on(Arena arena, MemorySegment reader, MemorySegment error) throws Throwable;
    }

    /** Makes one call to the C library with the open reader, and throws what its status means. */
    private <T> T call(Call<T> call) throws IOException {
        use.readLock().lock();
        try (Arena arena = Arena.ofConfined()) {
            if (handle.isFreed()) {
                throw new IllegalStateException("The reader is closed");
            }
            MemorySegment error = Native.errorPlace(arena);
            try {
                return call.on(arena, handle.address, error);
            } catch (IOException | RuntimeException failed) {
                throw failed;
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
        } finally {
            use.readLock().unlock();
        }
    }

    /**
     * What the file says, as the JSON text the C library gives: for a member a later version adds, which the records
     * here do not have yet. {@code what} is "file", "files", "locks", "masked", "package" or "shapes".
     */
    public String describeJson(String what) throws IOException {
        java.util.Objects.requireNonNull(what, "what");
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.DESCRIBE.invokeExact(reader, Native.text(arena, what), out, error), error);
            return Native.takenText(out);
        });
    }

    /** The file's tables, columns, metadata and links, with what this key can see. */
    public FileDescription describe() throws IOException {
        return FileDescription.from(Json.parse(describeJson("file")));
    }

    /** The file's versions as JSON (spec 11.3): the array {@link #versions()} parses. */
    public String versionsJson() throws IOException {
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.VERSIONS.invokeExact(reader, out, error), error);
            return Native.takenText(out);
        });
    }

    /**
     * The file's versions, newest first (spec 11.3): each with its number (0 is the full write, <i>k</i> the file
     * after <i>k</i> appends), when it was written, its note (or null) and each table's live row count. Open an
     * earlier version with {@link OpenOptions#asOf(long)}. For an access-controlled file this needs the owner key.
     */
    public List<Version> versions() throws IOException {
        List<Version> out = new ArrayList<>();
        for (Object version : Json.list(Json.parse(versionsJson()))) {
            out.add(Version.from(version));
        }
        return Collections.unmodifiableList(out);
    }

    /** The files stored in this file that this key sees. */
    public List<StoredFile> files() throws IOException {
        List<StoredFile> out = new ArrayList<>();
        for (Object file : Json.list(Json.parse(describeJson("files")))) {
            out.add(StoredFile.from(file));
        }
        return Collections.unmodifiableList(out);
    }

    /** The file's locks that this key was granted, open or not. */
    public List<Lock> locks() throws IOException {
        List<Lock> out = new ArrayList<>();
        for (Object lock : Json.list(Json.parse(describeJson("locks")))) {
            out.add(Lock.from(lock));
        }
        return Collections.unmodifiableList(out);
    }

    /** The masked columns this key was granted, in every table, whether their locks are open or not. */
    public List<MaskedColumn> maskedColumns() throws IOException {
        List<MaskedColumn> out = new ArrayList<>();
        for (Object column : Json.list(Json.parse(describeJson("masked")))) {
            out.add(MaskedColumn.from(column));
        }
        return Collections.unmodifiableList(out);
    }

    /**
     * How the file is shared with access keys, as this key is told; null for a file that is not shared. With the
     * owner key it lists every grant by its key's id, never by its key.
     */
    public FileAccess access() throws IOException {
        return FileAccess.from(describeJson("access"));
    }

    /** The file's settings for viewers, as JSON values; null when it has none. */
    public Map<String, Object> packageSettings() throws IOException {
        Object settings = Json.parse(describeJson("package"));
        return settings == null ? null : Json.object(settings);
    }

    /** The export shapes saved in the file. */
    public List<SavedShape> shapes() throws IOException {
        List<SavedShape> out = new ArrayList<>();
        for (Object shape : Json.list(Json.parse(describeJson("shapes")))) {
            out.add(SavedShape.from(shape));
        }
        return Collections.unmodifiableList(out);
    }

    /** How many rows the first table has, as this key sees it. */
    public long count() throws IOException {
        return count(null, null);
    }

    /** How many rows of the first table a filter selects. */
    public long count(Filter filter) throws IOException {
        return count(null, filter);
    }

    /** How many rows of a table a filter selects; every row with a null filter, and the first table with a null name. */
    public long count(String table, Filter filter) throws IOException {
        return call((arena, reader, error) -> {
            MemorySegment out = arena.allocate(ValueLayout.JAVA_LONG);
            int status = (int) Native.COUNT.invokeExact(reader, Native.text(arena, table), Native.text(arena, filter == null ? null : filter.json), out, error);
            Native.check(status, error);
            return out.get(ValueLayout.JAVA_LONG, 0);
        });
    }

    /** Every row and column of the first table, as an Arrow IPC stream. */
    public RowStream query() throws IOException {
        return query(null);
    }

    /**
     * The rows a query selects, as an Arrow IPC stream: see {@link RowStream}. Close the stream. Masked columns come
     * as the file stores them, unless the query asks for each as one column ({@link Query#maskedAsOne}).
     *
     * @throws JazminValidationException for a table or a column the key does not see, or a filter the table cannot answer
     */
    public RowStream query(Query query) throws IOException {
        String table = query == null ? null : query.table;
        String json = query == null ? null : query.json();
        return call((arena, reader, error) -> {
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            int status = (int) Native.QUERY.invokeExact(reader, Native.text(arena, table), Native.text(arena, json), out, error);
            Native.check(status, error);
            return new RowStream(out.get(ValueLayout.ADDRESS, 0));
        });
    }

    /** Every row and column of the first table as CSV text: see {@link #exportCsv(Query, CsvOptions)}. */
    public RowStream exportCsv() throws IOException {
        return exportCsv(null, null);
    }

    /** The rows a query selects as CSV text, with a comma between its fields: see {@link #exportCsv(Query, CsvOptions)}. */
    public RowStream exportCsv(Query query) throws IOException {
        return exportCsv(query, null);
    }

    /**
     * The rows a query selects as CSV text (RFC 4180, UTF-8), read a piece at a time, so that a table of any size is
     * never held. Close the stream. The query and the options may be null.
     *
     * <pre>{@code
     * try (RowStream csv = reader.exportCsv(); OutputStream out = Files.newOutputStream(path)) {
     *     csv.transferTo(out);
     * }
     * }</pre>
     *
     * <p>The first record is the header, the columns' names. A null is an empty field, and text that is empty is
     * {@code ""}. A datetime is ISO 8601 in UTC, binary is Base64, and a json, list or object value is its JSON text.
     * A masked column is one column, as viewers show it: with its values when its lock is open ({@link #unlock}),
     * else with what its mask shows; see {@link CsvOptions#revealMasked} and {@link CsvOptions#maskedAsStored}. The
     * options say that, not the query: one with {@link Query#maskedAsOne} or {@link Query#revealMasked} is refused.
     *
     * @throws JazminValidationException for a table or a column the key does not see, or a filter the table cannot answer
     */
    public RowStream exportCsv(Query query, CsvOptions options) throws IOException {
        String table = query == null ? null : query.table;
        String json = query == null ? null : query.csvJson();
        String how = options == null ? null : options.exportJson();
        return call((arena, reader, error) -> {
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            int status = (int) Native.Csv.EXPORT.invokeExact(reader, Native.text(arena, table), Native.text(arena, json), Native.text(arena, how), out, error);
            Native.check(status, error);
            return new RowStream(out.get(ValueLayout.ADDRESS, 0));
        });
    }

    /** One row of the first table by its number, from 0, as a whole Arrow IPC stream of one row. */
    public byte[] getRow(long row) throws IOException {
        return getRow(null, row);
    }

    /** One row of a table by its number, from 0, as a whole Arrow IPC stream of one row. */
    public byte[] getRow(String table, long row) throws IOException {
        if (row < 0) {
            throw new JazminValidationException("A row's number is 0 or more");
        }
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.GET_ROW.invokeExact(reader, Native.text(arena, table), row, out, error), error);
            return Native.taken(out);
        });
    }

    /**
     * A window of the first table's live rows as a whole Arrow IPC stream: the {@code count} rows starting at the
     * {@code start}-th live row. See {@link #getRows(String, long, long)}.
     */
    public byte[] getRows(long start, long count) throws IOException {
        return getRows(null, start, count);
    }

    /**
     * A window of a table's live rows as a whole Arrow IPC stream: the {@code count} rows starting at the
     * {@code start}-th live row (from 0). This is a convenience for reading a page of rows by its position and is
     * identical, byte for byte, to draining a windowed {@link #query(Query) query} of
     * {@code new Query().table(table).offset(start).limit(count)} into one IPC stream.
     *
     * <p><b>These are LOGICAL (live-row) positions, not stored-row numbers.</b> Deleted rows are not counted and not
     * returned, exactly as a query's {@code offset} and {@code limit} skip them. This is the key difference from
     * {@link #getRow(String, long)}, which takes a STORED row number and errors on a deleted or out-of-range stored
     * index. The two are <em>not</em> interchangeable: {@code getRows} addresses the live rows a query sees, while
     * {@code getRow} addresses a single physical row by its stored position.
     *
     * <p>The window is forgiving at its edges: a {@code start} at or past the live-row count gives a valid empty
     * stream (the schema, no rows); {@code count} is clamped to the live rows from {@code start} on, so it never
     * fails on an overrun; and {@code count} 0 gives an empty stream. The {@code table} may be null for the first.
     *
     * @param start the live-row position to start at, from 0
     * @param count how many live rows to return, clamped to those available
     * @throws JazminValidationException if {@code start} or {@code count} is negative
     */
    public byte[] getRows(String table, long start, long count) throws IOException {
        if (start < 0) {
            throw new JazminValidationException("A start is 0 or more");
        }
        if (count < 0) {
            throw new JazminValidationException("A count is 0 or more");
        }
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.GET_ROWS.invokeExact(reader, Native.text(arena, table), start, count, out, error), error);
            return Native.taken(out);
        });
    }

    /** Runs an export shape, given as JSON text, over the first table's rows, and gives its JSON. */
    public String export(String shape) throws IOException {
        return export(shape, null);
    }

    /**
     * Runs an export shape over a table's rows, and gives its JSON or XML as text. The shape is JSON text, an object:
     * {@code {"$rows": {"id": "id", "name": "name"}}}. It is the same in every JAZMIN library.
     */
    public String export(String shape, ExportOptions options) throws IOException {
        String checked = Json.checked(shape, "The shape", '{');
        return exported(options == null ? null : options.table, checked, options);
    }

    /** Runs a shape saved in the file, by its name, over the table it was saved for. */
    public String exportSaved(String name) throws IOException {
        return exportSaved(name, null);
    }

    /** Runs a shape saved in the file, by its name, over the table it was saved for. A table in the options is not used. */
    public String exportSaved(String name, ExportOptions options) throws IOException {
        java.util.Objects.requireNonNull(name, "name");
        return exported(null, Json.write(name), options);
    }

    private String exported(String table, String shape, ExportOptions options) throws IOException {
        String json = options == null ? null : options.json();
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            int status = (int) Native.EXPORT.invokeExact(reader, Native.text(arena, table), Native.text(arena, shape), Native.text(arena, json), out, error);
            Native.check(status, error);
            return Native.takenText(out);
        });
    }

    /**
     * A JSON Schema (draft 2020-12) describing the JSON that {@link #export} gives for a shape over the first table's
     * rows (spec 5.4, 10.4), as JSON values. The shape is JSON text, an object: {@code {"$rows": {"id": "id"}}}. No
     * row is read: the shape is checked as {@link #export} checks it (a mistake is a {@link JazminValidationException}
     * that names its place), then its output is described. Objects list every member as required and allow no others;
     * a column's value has the column's JSON type, plus null when the column is nullable, when it is a float (a value
     * that is not finite is null), or when it is read from a set that may be empty (the root). A link ({@code $from})
     * is described from the linked table. It is the same schema in every JAZMIN library.
     */
    public Map<String, Object> shapeSchema(String shape) throws IOException {
        String checked = Json.checked(shape, "The shape", '{');
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.SHAPE_SCHEMA.invokeExact(reader, Native.text(arena, checked), out, error), error);
            return Json.object(Json.parse(Native.takenText(out)));
        });
    }

    /**
     * A JSON Schema (draft 2020-12) describing one row of a table from its columns (spec 5.4), as JSON values. The
     * {@code table} names a table ({@code null} for the first). A property per column, nested lists and objects walked,
     * every non-nullable column in {@code required}, and a nullable column (or a float, which is null when not finite)
     * with null added to its type. Derived from the columns the key sees: no row is read and no shape is checked. It is
     * the same schema in every JAZMIN library.
     */
    public Map<String, Object> jsonSchema(String table) throws IOException {
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.JSON_SCHEMA.invokeExact(reader, Native.text(arena, table), out, error), error);
            return Json.object(Json.parse(Native.takenText(out)));
        });
    }

    /** The JSON Schema (draft 2020-12) of a shape saved in the file, by its name (see {@link #shapes()} and {@link #shapeSchema}). */
    public Map<String, Object> savedShapeSchema(String name) throws IOException {
        java.util.Objects.requireNonNull(name, "name");
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.SAVED_SHAPE_SCHEMA.invokeExact(reader, Native.text(arena, name), out, error), error);
            return Json.object(Json.parse(Native.takenText(out)));
        });
    }

    /** A stored file, whole, checked against its SHA-256. */
    public byte[] readFile(String path) throws IOException {
        return readFile(path, 0, END);
    }

    /**
     * The bytes of a stored file from start up to, not including, end; {@link #END} for the file's end.
     *
     * @throws JazminValidationException for a path this key does not see
     * @throws JazminFileLockedException when the file is behind a lock that is not open
     */
    public byte[] readFile(String path, long start, long end) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        if (start < 0 || end < END) {
            throw new JazminValidationException("The start and the end of a part of a file are 0 or more");
        }
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.READ_FILE.invokeExact(reader, Native.text(arena, path), start, end, out, error), error);
            return Native.taken(out);
        });
    }

    /**
     * Opens a stored file as an {@link java.io.InputStream} that decodes one block at a time, so a large file is never
     * whole in memory ({@link #readFile(String)} reads it all into one array). The blocks one after another are the
     * same bytes {@code readFile} gives; the file's SHA-256 is checked once the last block has been read, and a file
     * that does not match it fails with an {@link IOException} from {@code read(...)}. A path this key does not see,
     * or a file behind a lock that is not open, fails here, before any block, as {@link #readFile(String)} would.
     * Close the stream, at its end or before; it goes on working after its reader is closed.
     *
     * <pre>{@code
     * try (InputStream file = reader.openFile("docs/report.pdf"); OutputStream out = Files.newOutputStream(path)) {
     *     file.transferTo(out);
     * }
     * }</pre>
     *
     * @throws JazminValidationException for a path this key does not see
     * @throws JazminFileLockedException when the file is behind a lock that is not open
     */
    public java.io.InputStream openFile(String path) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        return call((arena, reader, error) -> {
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            int status = (int) Native.OPEN_FILE.invokeExact(reader, Native.text(arena, path), out, error);
            Native.check(status, error);
            return new EmbeddedFileStream(out.get(ValueLayout.ADDRESS, 0));
        });
    }

    /**
     * Opens a lock, for as long as the reader is open: with a password, an unlock token ("jzf1-..."), or both, as its
     * kind asks; null for the one not needed. The stored files behind it can then be read, and its masked columns are
     * columns of their tables. Streams that were open keep the columns they started with.
     */
    public void unlock(String lock, String password, String unlockToken) throws IOException {
        java.util.Objects.requireNonNull(lock, "lock");
        this.<Void>call((arena, reader, error) -> {
            MemorySegment word = Native.secret(arena, password);
            MemorySegment token = Native.secret(arena, unlockToken);
            try {
                Native.check((int) Native.UNLOCK.invokeExact(reader, Native.text(arena, lock), word, token, error), error);
            } finally {
                Native.wipe(word, token);
            }
            return null;
        });
    }

    /**
     * Reads and checks every part of the file.
     *
     * @throws JazminFormatException when any of it was changed or damaged
     */
    public Verification verify() throws IOException {
        return verify(false);
    }

    /**
     * Reads and checks the file, whole or quick.
     *
     * @param quick a quick whole-file check: each section's CRC-32, envelope and codec without decompressing it (a plain
     *              file; an encrypted or signed file is checked the same way either way). The same result as {@link #verify()}.
     * @throws JazminFormatException when any of it was changed or damaged
     */
    public Verification verify(boolean quick) throws IOException {
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            MethodHandle handle = quick ? Native.VERIFY_QUICK : Native.VERIFY;
            Native.check((int) handle.invokeExact(reader, out, error), error);
            return Verification.from(Json.parse(Native.takenText(out)));
        });
    }

    /** Checks the links between the file's tables against the rows this key sees, with at most limit examples of each kind. */
    public List<LinkCheck> checkLinks(long limit) throws IOException {
        if (limit < 0) {
            throw new JazminValidationException("The number of examples is 0 or more");
        }
        return call((arena, reader, error) -> {
            MemorySegment out = Native.bufferPlace(arena);
            Native.check((int) Native.CHECK_LINKS.invokeExact(reader, limit, out, error), error);
            List<LinkCheck> checks = new ArrayList<>();
            for (Object check : Json.list(Json.parse(Native.takenText(out)))) {
                checks.add(LinkCheck.from(check));
            }
            return Collections.unmodifiableList(checks);
        });
    }

    /**
     * A change file: what the holder of this reader's key wants changed in the file, for its owner to apply with
     * {@link Jazmin#applyChanges}. For a file shared with access keys, opened with the sender's access key, and for a
     * file with no key. The file's document must let rows change.
     */
    public byte[] writeChanges(Changes changes) throws IOException {
        return writeChanges(changes, null);
    }

    /**
     * As {@link #writeChanges(Changes)}, for a file with a key or a password: {@code openedWith} has the one the
     * file was opened with, which the change file is sealed with.
     */
    public byte[] writeChanges(Changes changes, OpenOptions openedWith) throws IOException {
        java.util.Objects.requireNonNull(changes, "changes");
        String json = changes.json();
        Secret keySecret = openedWith == null ? Secret.NONE : openedWith.key;
        Secret passwordSecret = openedWith == null ? Secret.NONE : openedWith.password;
        return call((arena, reader, error) -> {
            MemorySegment key = keySecret.toNative(arena);
            MemorySegment password = passwordSecret.toNative(arena);
            MemorySegment out = Native.bufferPlace(arena);
            int status;
            try {
                status = (int) Native.WRITE_CHANGES.invokeExact(reader, Native.text(arena, json), key, password, out, error);
            } finally {
                Native.wipe(key, password);
                keySecret.wipe();
                passwordSecret.wipe();
            }
            Native.check(status, error);
            return Native.taken(out);
        });
    }

    /**
     * Whether the file this reader opened from a path is no longer the version it read: an append added a version, or
     * {@code update()}, {@code compact()}, {@code rotateKey()} or {@code rotateOwnerKey()} replaced it, or a copy with
     * another version was put in its place. A file that is gone counts as changed; bytes left by an unfinished append
     * do not. The check is cheap: the file's id, size, last 44 bytes and header are compared with what was opened (see
     * the user guide, section 20.10). Ask it, then {@link #refresh()} when it is true, to follow a file that others
     * write.
     *
     * @throws JazminValidationException for a reader opened from bytes, which has no path
     */
    public boolean changed() throws IOException {
        return call((arena, reader, error) -> {
            MemorySegment out = arena.allocate(ValueLayout.JAVA_BYTE);
            out.set(ValueLayout.JAVA_BYTE, 0, (byte) 0);
            Native.check((int) Native.READER_CHANGED.invokeExact(reader, out, error), error);
            return out.get(ValueLayout.JAVA_BYTE, 0) != 0;
        });
    }

    /**
     * A reader of the file's new version, when there is one (see {@link #changed()}), opened from the same path with
     * the same options; this same reader when nothing changed. The new reader is a separate, open reader: close each
     * when done. This reader goes on reading its own version until it is closed, so a stream or a request under way is
     * never disturbed. A new version that cannot be opened (a revoked or expired key, a damaged file) throws as
     * {@link Jazmin#open} would, and this reader is untouched.
     *
     * <pre>{@code
     * JazminReader latest = board.refresh();   // board itself when nothing changed
     * if (latest != board) {
     *     board.close();
     *     board = latest;
     * }
     * }</pre>
     *
     * @throws JazminValidationException for a reader opened from bytes, which has no path
     */
    public JazminReader refresh() throws IOException {
        MemorySegment fresh = call((arena, reader, error) -> {
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            Native.check((int) Native.READER_REFRESH.invokeExact(reader, out, error), error);
            return out.get(ValueLayout.ADDRESS, 0);
        });
        return fresh.equals(MemorySegment.NULL) ? this : new JazminReader(fresh);
    }

    public boolean isClosed() {
        return handle.isFreed();
    }

    /**
     * Closes the file, after calls that are under way. Closing it again does nothing. A reader leased from a
     * {@link JazminReaderCache} is not closed here: its lease owns the file; release the lease instead.
     */
    @Override
    public void close() {
        if (cleanable == null) {
            return; // a leased reader: the lease owns and frees the file
        }
        use.writeLock().lock();
        try {
            cleanable.clean();
        } finally {
            use.writeLock().unlock();
        }
    }

    /**
     * Shuts off this borrowed view when its {@link JazminReaderLease} is released: after calls under way finish, later
     * ones throw "The reader is closed" instead of reaching a reader the cache may have freed or reused. It does not
     * free the reader - the lease owns it.
     */
    void invalidateView() {
        use.writeLock().lock();
        try {
            handle.markFreed();
        } finally {
            use.writeLock().unlock();
        }
    }
}
