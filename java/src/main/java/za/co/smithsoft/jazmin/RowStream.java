package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.ref.Cleaner;

/**
 * The rows a query selects, as an Arrow IPC stream: the schema, then a batch of rows at a time, then the mark that
 * ends the stream. An Arrow library reads it (Apache Arrow's {@code ArrowStreamReader}, for one). Rows are read from
 * the file as the stream is read, so a large table is never whole in memory.
 *
 * <p>In the stream an int is a 64-bit integer, a float a double, a datetime a timestamp in milliseconds (UTC), a list
 * a list and an object a struct. A decimal is its text ("12.50"), and a json value its JSON text.
 *
 * <p>One thread at a time. It goes on working after its reader is closed. Close it, at its end or before.
 */
public final class RowStream extends InputStream {
    private final Handle handle;
    private final Cleaner.Cleanable cleanable;
    private byte[] piece = new byte[0];
    private int at;
    private boolean ended;

    RowStream(MemorySegment stream) {
        this.handle = new Handle(stream, Native.STREAM_FREE);
        this.cleanable = handle.freedWith(this);
    }

    /** The next piece of the stream, or false at its end. */
    private boolean next() throws IOException {
        if (handle.isFreed()) {
            throw new IOException("The stream of rows is closed");
        }
        if (ended) {
            return false;
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.STREAM_NEXT.invokeExact(handle.address, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            piece = Native.taken(out);
            at = 0;
        }
        if (piece.length == 0) {
            ended = true;
            return false;
        }
        return true;
    }

    @Override
    public synchronized int read() throws IOException {
        while (at >= piece.length) {
            if (!next()) {
                return -1;
            }
        }
        return piece[at++] & 0xff;
    }

    @Override
    public synchronized int read(byte[] into, int offset, int length) throws IOException {
        java.util.Objects.checkFromIndexSize(offset, length, into.length);
        if (length == 0) {
            return 0;
        }
        while (at >= piece.length) {
            if (!next()) {
                return -1;
            }
        }
        int count = Math.min(length, piece.length - at);
        System.arraycopy(piece, at, into, offset, count);
        at += count;
        return count;
    }

    @Override
    public synchronized int available() {
        return piece.length - at;
    }

    /** Frees the stream. Closing it again does nothing. */
    @Override
    public synchronized void close() {
        cleanable.clean();
        piece = new byte[0];
        at = 0;
    }
}
