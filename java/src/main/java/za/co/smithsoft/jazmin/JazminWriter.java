package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.ref.Cleaner;
import java.nio.file.Path;
import java.util.Objects;

/**
 * Writes a file: a new one ({@link Jazmin#create}), rows added to one ({@link Jazmin#append}), or one written again
 * with changes ({@link Jazmin#update}). Rows are given as Arrow IPC data, which an Arrow library makes (Apache
 * Arrow's {@code ArrowStreamWriter}, for one); nothing is done to the file until {@link #finish}.
 *
 * <pre>{@code
 * try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(columns))) {
 *     writer.rows(arrowStream);        // an InputStream, or bytes: all at once or a piece at a time
 *     Written done = writer.finish();
 * }
 * }</pre>
 *
 * <p>A writer that is closed without {@link #finish} is given up: a new file is not there, and a file that was being
 * changed is as it was. One writer is for one thread at a time. After an exception from {@link #rows} the writer
 * takes nothing more: close it.
 */
public final class JazminWriter implements AutoCloseable {
    private final Handle handle;
    private final Cleaner.Cleanable cleanable;

    JazminWriter(MemorySegment writer) {
        this.handle = new Handle(writer, Native.WRITER_FREE);
        this.cleanable = handle.freedWith(this);
    }

    private MemorySegment open() {
        if (handle.isFreed()) {
            throw new IllegalStateException("The writer is closed");
        }
        return handle.address;
    }

    /** Rows for the first table, or the only one: a piece of an Arrow IPC stream, or a whole one. */
    public JazminWriter rows(byte[] arrow) throws IOException {
        return rows(null, arrow);
    }

    /**
     * Rows for a table. The pieces of a stream may be cut anywhere, and another stream for the same table may follow
     * one that has ended. In a new file, rows go to one table after another.
     */
    public JazminWriter rows(String table, byte[] arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        return given(table, "insert", arrow, 0, arrow.length);
    }

    /** Rows for a table, from a part of an array. */
    public JazminWriter rows(String table, byte[] arrow, int offset, int length) throws IOException {
        return given(table, "insert", arrow, offset, length);
    }

    /** Rows for the first table, read from a stream of Arrow IPC data to its end. The stream is not closed. */
    public JazminWriter rows(InputStream arrow) throws IOException {
        return rows(null, arrow);
    }

    /** Rows for a table, read from a stream of Arrow IPC data to its end, a piece at a time. The stream is not closed. */
    public JazminWriter rows(String table, InputStream arrow) throws IOException {
        return read(table, "insert", arrow);
    }

    /**
     * In an append or an update: rows that replace the rows with the same values in the key columns of the options,
     * or are added when there are none. For the first table.
     */
    public JazminWriter upsert(byte[] arrow) throws IOException {
        return upsert(null, arrow);
    }

    /** As {@link #upsert(byte[])}, for a table. */
    public JazminWriter upsert(String table, byte[] arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        return given(table, "upsert", arrow, 0, arrow.length);
    }

    /** As {@link #upsert(byte[])}, read from a stream to its end. The stream is not closed. */
    public JazminWriter upsert(String table, InputStream arrow) throws IOException {
        return read(table, "upsert", arrow);
    }

    private JazminWriter read(String table, String how, InputStream arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        byte[] piece = new byte[64 * 1024];
        for (int count = arrow.read(piece); count >= 0; count = arrow.read(piece)) {
            given(table, how, piece, 0, count);
        }
        return this;
    }

    private synchronized JazminWriter given(String table, String how, byte[] arrow, int offset, int length) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        Objects.checkFromIndexSize(offset, length, arrow.length);
        MemorySegment writer = open();
        if (length == 0) {
            return this;
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocate(length);
            MemorySegment.copy(arrow, offset, data, ValueLayout.JAVA_BYTE, 0, length);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_ROWS.invokeExact(writer, Native.text(arena, table), Native.text(arena, how), data, (long) length, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
        return this;
    }

    /** Stores a file inside the file, from its bytes. A file whose path is stored already takes its place. */
    public synchronized JazminWriter file(FileSpec file, byte[] content) throws IOException {
        Objects.requireNonNull(file, "file");
        Objects.requireNonNull(content, "content");
        MemorySegment writer = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = content.length == 0 ? arena.allocate(1) : arena.allocateFrom(ValueLayout.JAVA_BYTE, content);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_FILE.invokeExact(writer, Native.text(arena, file.json()), data, (long) content.length, MemorySegment.NULL, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
        return this;
    }

    /** Stores a file inside the file, from a file on disk, which is read a block at a time. */
    public synchronized JazminWriter file(FileSpec file, Path from) throws IOException {
        Objects.requireNonNull(file, "file");
        Objects.requireNonNull(from, "from");
        MemorySegment writer = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_FILE.invokeExact(writer, Native.text(arena, file.json()), MemorySegment.NULL, 0L,
                        Native.text(arena, from.toString()), error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
        return this;
    }

    /**
     * Does the work: a new file is ended and put at its path, an append is added to its file, an update writes its
     * file again. The writer takes nothing more, also after an exception; close it.
     */
    public synchronized Written finish() throws IOException {
        MemorySegment writer = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_FINISH.invokeExact(writer, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            return Written.from(Native.takenText(out));
        }
    }

    public boolean isClosed() {
        return handle.isFreed();
    }

    /** Frees the writer. One that was not finished is given up. Closing it again does nothing. */
    @Override
    public synchronized void close() {
        cleanable.clean();
    }
}
