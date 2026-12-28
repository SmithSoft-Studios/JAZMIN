package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.ref.Cleaner;
import java.nio.file.Path;
import java.util.concurrent.locks.ReentrantReadWriteLock;

/**
 * A cache of open JAZMIN readers: a server that keeps one file per tenant keeps the readers open across requests
 * instead of opening a file each time. Make one per process, then {@link #open} a lease for each request.
 *
 * <p>Opening a file that needs a password or a key derives that key, which is slow on purpose (see the user guide,
 * section 7.2); a cache does it once and keeps the reader, so later requests for the same file skip it. The cache
 * follows each file to its new versions with {@link JazminReader#changed()} and {@link JazminReader#refresh()}: an
 * idle reader whose file changed is refreshed on the next {@link #open}, so a lease never reads a stale version. At
 * most the number given to the constructor are kept open; the least recently used is dropped when another is needed.
 *
 * <p>Several threads may use one cache at once. A key that cannot open a file is refused exactly as {@link Jazmin#open}
 * refuses it, and never cached. A reader whose lock was opened ({@link JazminReader#unlock}) through a lease is not
 * handed to the next request.
 *
 * <pre>{@code
 * JazminReaderCache cache = new JazminReaderCache(100);   // one per process
 * // per request:
 * try (JazminReaderLease lease = cache.open(path, OpenOptions.key(key))) {
 *     long rows = lease.reader().count();
 * }   // the reader stays open in the cache for the next request
 * // on shutdown: cache.close();
 * }</pre>
 */
public final class JazminReaderCache implements AutoCloseable {
    private final Handle handle;
    private final Cleaner.Cleanable cleanable;
    // Calls share the cache; close() waits for those under way.
    private final ReentrantReadWriteLock use = new ReentrantReadWriteLock();

    /** A cache keeping at most 100 readers open. */
    public JazminReaderCache() throws IOException {
        this(100);
    }

    /**
     * A cache keeping at most {@code max} readers open (the least recently used dropped first).
     *
     * @throws JazminValidationException when {@code max} is less than 1
     */
    public JazminReaderCache(int max) throws IOException {
        if (max < 1) {
            throw new JazminValidationException("A reader cache keeps at least one reader open (max was " + max + ")");
        }
        MemorySegment cache;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.READER_CACHE_NEW.invokeExact((long) max, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
            cache = out.get(ValueLayout.ADDRESS, 0);
        }
        this.handle = new Handle(cache, Native.READER_CACHE_FREE);
        this.cleanable = handle.freedWith(this);
    }

    /** Leases a reader of the file at {@code path}, opened with no key. */
    public JazminReaderLease open(Path path) throws IOException {
        return open(path, null);
    }

    /**
     * Leases a reader of the file at {@code path}, opened as {@link Jazmin#open} opens it with the same options, and
     * the same errors. On a cache hit the reader is checked and refreshed if its file changed; on a miss the file is
     * opened and cached. Read through {@link JazminReaderLease#reader()}, and close the lease to return the reader to
     * the cache for the next request.
     *
     * @throws JazminKeyException when the key or password does not open the file (also its three kinds)
     */
    public JazminReaderLease open(Path path, OpenOptions options) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        OpenOptions o = options == null ? new OpenOptions() : options;
        use.readLock().lock();
        try (Arena arena = Arena.ofConfined()) {
            if (handle.isFreed()) {
                throw new IllegalStateException("The reader cache is closed");
            }
            MemorySegment key = o.key.toNative(arena);
            MemorySegment password = o.password.toNative(arena);
            MemorySegment token = o.unlockToken.toNative(arena);
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.READER_CACHE_OPEN.invokeExact(handle.address, Native.text(arena, path.toString()),
                        key, password, token, Native.text(arena, o.json()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password, token);
                o.key.wipe();
                o.password.wipe();
                o.unlockToken.wipe();
            }
            Native.check(status, error);
            return new JazminReaderLease(out.get(ValueLayout.ADDRESS, 0));
        } finally {
            use.readLock().unlock();
        }
    }

    /**
     * Drops every reader the cache holds; one a lease still holds is dropped when its lease is released. The cache
     * stays usable.
     */
    public void clear() {
        use.readLock().lock();
        try {
            if (handle.isFreed()) {
                return;
            }
            Native.READER_CACHE_CLEAR.invokeExact(handle.address);
        } catch (Throwable failed) {
            throw Native.unexpected(failed);
        } finally {
            use.readLock().unlock();
        }
    }

    public boolean isClosed() {
        return handle.isFreed();
    }

    /**
     * Closes the cache and drops the readers it holds, after calls that are under way. A lease still open goes on
     * working and is freed on its own. Closing it again does nothing.
     */
    @Override
    public void close() {
        use.writeLock().lock();
        try {
            cleanable.clean();
        } finally {
            use.writeLock().unlock();
        }
    }
}
