package za.co.smithsoft.jazmin;

import java.lang.foreign.MemorySegment;
import java.lang.ref.Cleaner;

/**
 * A reader leased from a {@link JazminReaderCache}. Read through {@link #reader()} while the lease is open, then close
 * the lease (or call {@link #release()}) to return the reader to the cache for the next request.
 *
 * <p>Use it with try-with-resources, one lease per request:
 *
 * <pre>{@code
 * try (JazminReaderLease lease = cache.open(path, OpenOptions.key(key))) {
 *     long rows = lease.reader().count();
 * }
 * }</pre>
 *
 * <p>The reader {@link #reader()} gives is valid only until the lease is released; do not use it, or keep a reference
 * to it, past the end of the block. Closing the lease does not close that reader, which the cache owns.
 */
public final class JazminReaderLease implements AutoCloseable {
    private final Handle handle;
    private final Cleaner.Cleanable cleanable;
    private final JazminReader reader;

    JazminReaderLease(MemorySegment lease) {
        this.handle = new Handle(lease, Native.READER_CACHE_LEASE_FREE);
        this.cleanable = handle.freedWith(this);
        MemorySegment borrowed;
        try {
            borrowed = (MemorySegment) Native.READER_CACHE_LEASE_READER.invokeExact(lease);
        } catch (Throwable failed) {
            throw Native.unexpected(failed);
        }
        this.reader = new JazminReader(borrowed, false);
    }

    /**
     * The leased reader, for its read methods ({@link JazminReader#count()}, {@link JazminReader#query()} and the
     * rest). Valid until the lease is released; do not use it afterwards. Do not close it; releasing the lease returns
     * it to the cache.
     */
    public JazminReader reader() {
        return reader;
    }

    /** Whether the lease has been released. */
    public boolean isReleased() {
        return handle.isFreed();
    }

    /** Returns the reader to the cache for the next request; the same as {@link #close()}. */
    public void release() {
        close();
    }

    /** Returns the reader to the cache for the next request. Closing it again does nothing. */
    @Override
    public void close() {
        // Shut off the borrowed reader first: once the lease is returned the cache may free or reuse it, so a held
        // reference to reader() must refuse to read rather than reach freed memory.
        reader.invalidateView();
        cleanable.clean();
    }
}
