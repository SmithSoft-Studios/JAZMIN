package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.ref.Cleaner;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * The rows a query selects, as an Arrow IPC stream: the schema, then a batch of rows at a time, then the mark that
 * ends the stream. An Arrow library reads it (Apache Arrow's {@code ArrowStreamReader}, for one). Rows are read from
 * the file as the stream is read, so a large table is never whole in memory.
 *
 * <p>From {@link JazminReader#exportCsv} it is CSV text in UTF-8 instead: the header, then records, read from the
 * file in the same way.
 *
 * <p>In the stream an int is a 64-bit integer, a float a double, a datetime a timestamp in milliseconds (UTC), a list
 * a list and an object a struct. A decimal is its text ("12.50"), and a json value its JSON text.
 *
 * <p>One thread at a time. It goes on working after its reader is closed. Close it, at its end or before.
 */
public final class RowStream extends InputStream {
    private static final Cleaner CLEANER = Cleaner.create();

    /**
     * The stream and the piece of it the C library gave last: freed once, by close() or when Java collects the
     * RowStream. It holds no reference to the RowStream. Used under the RowStream's lock, but for run() from the
     * cleaner, which runs when nothing else can.
     */
    private static final class Held implements Runnable {
        private final MemorySegment stream;
        /** A jazmin_buffer: the piece being read, which the library frees. Java collects the place itself. */
        private final MemorySegment buffer = Native.bufferPlace(Arena.ofAuto());
        private final AtomicBoolean freed = new AtomicBoolean();

        Held(MemorySegment stream) {
            this.stream = stream;
        }

        /** Gives the piece back to the library. */
        void freePiece() {
            try {
                Native.BUFFER_FREE.invokeExact(buffer);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            buffer.fill((byte) 0);
        }

        @Override
        public void run() {
            if (freed.compareAndSet(false, true)) {
                freePiece();
                try {
                    Native.STREAM_FREE.invokeExact(stream);
                } catch (Throwable failed) {
                    throw Native.unexpected(failed);
                }
            }
        }
    }

    private final Held held;
    private final Cleaner.Cleanable cleanable;
    /** The piece being read, in the library's memory, and how far it has been read. */
    private MemorySegment piece = MemorySegment.NULL;
    private long at;
    private boolean ended;

    RowStream(MemorySegment stream) {
        this.held = new Held(stream);
        this.cleanable = CLEANER.register(this, held);
    }

    /** The next piece of the stream, or false at its end. The piece before it is given back first. */
    private boolean next() throws IOException {
        if (held.freed.get()) {
            throw new IOException("The stream of rows is closed");
        }
        if (ended) {
            return false;
        }
        piece = MemorySegment.NULL;
        at = 0;
        held.freePiece();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.STREAM_NEXT.invokeExact(held.stream, held.buffer, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
        piece = Native.held(held.buffer);
        if (piece.byteSize() == 0) {
            held.freePiece();
            ended = true;
            return false;
        }
        return true;
    }

    @Override
    public synchronized int read() throws IOException {
        while (at >= piece.byteSize()) {
            if (!next()) {
                return -1;
            }
        }
        return piece.get(ValueLayout.JAVA_BYTE, at++) & 0xff;
    }

    @Override
    public synchronized int read(byte[] into, int offset, int length) throws IOException {
        java.util.Objects.checkFromIndexSize(offset, length, into.length);
        if (length == 0) {
            return 0;
        }
        while (at >= piece.byteSize()) {
            if (!next()) {
                return -1;
            }
        }
        int count = (int) Math.min(length, piece.byteSize() - at);
        MemorySegment.copy(piece, ValueLayout.JAVA_BYTE, at, into, offset, count);
        at += count;
        return count;
    }

    @Override
    public synchronized int available() {
        return (int) Math.min(Integer.MAX_VALUE, piece.byteSize() - at);
    }

    /** Frees the stream. Closing it again does nothing. */
    @Override
    public synchronized void close() {
        piece = MemorySegment.NULL;
        at = 0;
        cleanable.clean();
    }
}
