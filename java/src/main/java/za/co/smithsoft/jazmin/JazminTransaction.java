package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.ref.Cleaner;
import java.util.Objects;

/**
 * Several calls collected in memory and written by {@link #commit} as one append: all of them or none, with one pair
 * of flushes to disk (GitHub #275). The calls are written in call order, and each call's delete and upsert see the
 * file as the earlier calls leave it: the file ends up as running the calls one after another would. A committed batch
 * is byte-for-byte the file a single {@link Jazmin#append} of the merged rows writes — it is parity, not a change to
 * the format.
 *
 * <pre>{@code
 * try (JazminTransaction tx = Jazmin.beginAppend(path, new AppendOptions().key(key).keyColumns("id"))) {
 *     tx.insert(newRows);                       // an Arrow IPC stream, whole in one call
 *     tx.delete(Filter.json("{\"id\": 2}"));
 *     tx.upsert(changedRows);
 *     Written done = tx.commit();                // the file's lock is taken and given back here
 * }
 * }</pre>
 *
 * <p>No lock is held and no file is opened until {@link #commit}: until then another writer may work on the file. A
 * call that would see a row an earlier call adds (a delete matching it, an upsert with its key, or rows sorting before
 * it in a sorted file) is a clash: the whole batch is refused at commit with {@link JazminValidationException}, and
 * the file is left byte-for-byte as it was. Either way the transaction ends and refuses further calls: begin a new one.
 *
 * <p>{@link #close} rolls back if the transaction was not committed, so nothing is written. A committed, failed or
 * rolled-back transaction throws if used again. One transaction is for one thread at a time.
 */
public final class JazminTransaction implements AutoCloseable {
    /** Rows are given whole in one call (unlike {@link JazminWriter}, which may be cut across calls). */
    private final Handle handle;
    private final Cleaner.Cleanable cleanable;

    JazminTransaction(MemorySegment transaction) {
        this.handle = new Handle(transaction, Native.Transactions.FREE);
        this.cleanable = handle.freedWith(this);
    }

    /** Adds a call that inserts rows into the first table: a whole Arrow IPC stream. */
    public JazminTransaction insert(byte[] arrow) throws IOException {
        return insert(null, arrow);
    }

    /** Adds a call that inserts rows into a table (the first when null): a whole Arrow IPC stream, given in one call. */
    public JazminTransaction insert(String table, byte[] arrow) throws IOException {
        return rows(table, "insert", arrow);
    }

    /** As {@link #insert(byte[])}, read from a stream to its end and given whole in one call. The stream is not closed. */
    public JazminTransaction insert(InputStream arrow) throws IOException {
        return insert(null, arrow);
    }

    /** As {@link #insert(String, byte[])}, read from a stream to its end and given whole in one call. The stream is not closed. */
    public JazminTransaction insert(String table, InputStream arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        return rows(table, "insert", arrow.readAllBytes());
    }

    /**
     * Adds a call that upserts rows into the first table: a whole Arrow IPC stream. Each row replaces the rows with the
     * same values in the key columns given to {@link Jazmin#beginAppend}, or is added when there are none.
     */
    public JazminTransaction upsert(byte[] arrow) throws IOException {
        return upsert(null, arrow);
    }

    /** As {@link #upsert(byte[])}, for a table (the first when null). */
    public JazminTransaction upsert(String table, byte[] arrow) throws IOException {
        return rows(table, "upsert", arrow);
    }

    /** As {@link #upsert(byte[])}, read from a stream to its end and given whole in one call. The stream is not closed. */
    public JazminTransaction upsert(InputStream arrow) throws IOException {
        return upsert(null, arrow);
    }

    /** As {@link #upsert(String, byte[])}, read from a stream to its end and given whole in one call. The stream is not closed. */
    public JazminTransaction upsert(String table, InputStream arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        return rows(table, "upsert", arrow.readAllBytes());
    }

    private synchronized JazminTransaction rows(String table, String how, byte[] arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        MemorySegment transaction = open();
        try (Arena arena = Arena.ofConfined()) {
            // The bytes are whole in this one call: a non-null place even for no bytes, so the length read is 0.
            MemorySegment data = arena.allocate(Math.max(1, arrow.length));
            if (arrow.length > 0) {
                MemorySegment.copy(arrow, 0, data, ValueLayout.JAVA_BYTE, 0, arrow.length);
            }
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Transactions.ROWS.invokeExact(transaction, Native.text(arena, table), Native.text(arena, how), data, (long) arrow.length, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
        return this;
    }

    /**
     * Adds a call with rows as JSON text (spec 10.1), whole in one call. For the group writer ({@link JazminAppendWriter}),
     * whose calls carry column-to-value rows rather than Arrow streams; package-private.
     */
    synchronized JazminTransaction jsonRows(String table, String how, byte[] json) throws IOException {
        Objects.requireNonNull(json, "json");
        MemorySegment transaction = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocate(Math.max(1, json.length));
            if (json.length > 0) {
                MemorySegment.copy(json, 0, data, ValueLayout.JAVA_BYTE, 0, json.length);
            }
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Transactions.JSON.invokeExact(transaction, Native.text(arena, table), Native.text(arena, how),
                        MemorySegment.NULL, data, (long) json.length, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
        return this;
    }

    /** What a split commit did: the append's result, and how many of the collected calls it wrote (the taken prefix). */
    record Split(Written written, int taken) {
    }

    /**
     * Writes the collected calls as one append in split mode (for the group writer): on a clash the calls before the
     * first clashing call are written and {@link Split#taken()} says how many (1 or more); the rest are not written. The
     * file's lock is taken and given back here. Either way the transaction ends and refuses further calls.
     *
     * @return the append's result and how many of the collected calls it wrote (the taken prefix)
     */
    synchronized Split commitSplitting() throws IOException {
        MemorySegment transaction = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment taken = arena.allocate(ValueLayout.JAVA_LONG); // size_t; zeroed by the arena
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Transactions.COMMIT_SPLITTING.invokeExact(transaction, taken, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            return new Split(Written.from(Native.takenText(out)), (int) taken.get(ValueLayout.JAVA_LONG, 0));
        }
    }

    /** Adds a call that deletes the rows a filter matches (spec 9), from the first table. */
    public JazminTransaction delete(Filter filter) throws IOException {
        return delete(null, filter);
    }

    /** Adds a call that deletes the rows a filter matches (spec 9), from a table (the first when null). */
    public synchronized JazminTransaction delete(String table, Filter filter) throws IOException {
        Objects.requireNonNull(filter, "filter");
        MemorySegment transaction = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Transactions.DELETE.invokeExact(transaction, Native.text(arena, table), Native.text(arena, filter.json), error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
        return this;
    }

    /**
     * Writes the calls as one append and gives what was done (as {@link JazminWriter#finish} does for an append). The
     * file's lock is taken and given back here. If it fails the file is left byte-for-byte as it was; either way the
     * transaction ends and refuses further calls.
     *
     * @throws JazminValidationException on a clash, a bad value or filter; the message names the two calls that clash
     * @throws JazminFileLockedException when another writer holds the file's lock
     */
    public synchronized Written commit() throws IOException {
        MemorySegment transaction = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Transactions.COMMIT.invokeExact(transaction, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            return Written.from(Native.takenText(out));
        }
    }

    /** Discards the calls: nothing was written. The transaction ends and refuses further calls. */
    public synchronized void rollback() throws IOException {
        MemorySegment transaction = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Transactions.ROLLBACK.invokeExact(transaction, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
    }

    private MemorySegment open() {
        if (handle.isFreed()) {
            throw new IllegalStateException("The transaction is closed");
        }
        return handle.address;
    }

    public boolean isClosed() {
        return handle.isFreed();
    }

    /**
     * Frees the transaction, rolling it back if it was not committed: nothing is written then. Closing it again does
     * nothing.
     */
    @Override
    public synchronized void close() {
        cleanable.clean();
    }
}
