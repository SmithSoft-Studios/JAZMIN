package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.ref.Cleaner;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * A single embedded file, streamed block by block (the C library's jazmin_file_stream, over the core's FileBlocks):
 * each block is decoded as it is read, so a large file is never whole in memory. The blocks one after another are the
 * same bytes {@link JazminReader#readFile(String)} gives. The file's SHA-256 is checked once the last block has been
 * read: a file that does not match it ends the stream with an {@link IOException} from {@code read(...)}.
 *
 * <p>Built by {@link JazminReader#openFile(String)}, which hands it back as a plain {@link InputStream}. One thread at
 * a time. It goes on working after its reader is closed. Close it, at its end or before.
 */
final class EmbeddedFileStream extends InputStream {
    private static final Cleaner CLEANER = Cleaner.create();

    /**
     * The file stream and the block the C library gave last: freed once, by close() or when Java collects the
     * EmbeddedFileStream. It holds no reference to the EmbeddedFileStream. Used under the stream's lock, but for run()
     * from the cleaner, which runs when nothing else can.
     */
    private static final class Held implements Runnable {
        private final MemorySegment stream;
        /** A jazmin_buffer: the block being read, which the library frees. Java collects the place itself. */
        private final MemorySegment buffer = Native.bufferPlace(Arena.ofAuto());
        private final AtomicBoolean freed = new AtomicBoolean();

        Held(MemorySegment stream) {
            this.stream = stream;
        }

        /** Gives the block back to the library. */
        void freeBlock() {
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
                freeBlock();
                try {
                    Native.FILE_FREE.invokeExact(stream);
                } catch (Throwable failed) {
                    throw Native.unexpected(failed);
                }
            }
        }
    }

    private final Held held;
    private final Cleaner.Cleanable cleanable;
    /** The block being read, in the library's memory, and how far it has been read. */
    private MemorySegment block = MemorySegment.NULL;
    private long at;
    private boolean ended;

    EmbeddedFileStream(MemorySegment stream) {
        this.held = new Held(stream);
        this.cleanable = CLEANER.register(this, held);
    }

    /** The next block of the file, or false at its end. The block before it is given back first. */
    private boolean next() throws IOException {
        if (held.freed.get()) {
            throw new IOException("The embedded file stream is closed");
        }
        if (ended) {
            return false;
        }
        block = MemorySegment.NULL;
        at = 0;
        held.freeBlock();
        int status;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment error = Native.errorPlace(arena);
            try {
                status = (int) Native.FILE_NEXT.invokeExact(held.stream, held.buffer, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            try {
                Native.check(status, error);
            } catch (JazminException refused) {
                // A block that fails (the end-of-stream SHA-256 mismatch is JAZMIN_FORMAT) is an IOException here, as
                // an InputStream reports a read that cannot go on.
                ended = true;
                throw new IOException(refused.getMessage(), refused);
            }
        }
        block = Native.held(held.buffer);
        if (block.byteSize() == 0) {
            held.freeBlock();
            ended = true;
            return false;
        }
        return true;
    }

    @Override
    public synchronized int read() throws IOException {
        while (at >= block.byteSize()) {
            if (!next()) {
                return -1;
            }
        }
        return block.get(ValueLayout.JAVA_BYTE, at++) & 0xff;
    }

    @Override
    public synchronized int read(byte[] into, int offset, int length) throws IOException {
        java.util.Objects.checkFromIndexSize(offset, length, into.length);
        if (length == 0) {
            return 0;
        }
        while (at >= block.byteSize()) {
            if (!next()) {
                return -1;
            }
        }
        int count = (int) Math.min(length, block.byteSize() - at);
        MemorySegment.copy(block, ValueLayout.JAVA_BYTE, at, into, offset, count);
        at += count;
        return count;
    }

    @Override
    public synchronized int available() {
        return (int) Math.min(Integer.MAX_VALUE, block.byteSize() - at);
    }

    /** Frees the stream. Closing it again does nothing. */
    @Override
    public synchronized void close() {
        block = MemorySegment.NULL;
        at = 0;
        cleanable.clean();
    }
}
