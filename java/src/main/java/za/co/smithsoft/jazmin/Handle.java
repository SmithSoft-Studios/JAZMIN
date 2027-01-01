package za.co.smithsoft.jazmin;

import java.lang.foreign.MemorySegment;
import java.lang.invoke.MethodHandle;
import java.lang.ref.Cleaner;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Something of the C library that must be freed once: by close(), or when Java collects the object that held it. It
 * holds no reference to that object.
 */
final class Handle implements Runnable {
    private static final Cleaner CLEANER = Cleaner.create();

    final MemorySegment address;
    private final MethodHandle free;
    private final AtomicBoolean freed = new AtomicBoolean();

    Handle(MemorySegment address, MethodHandle free) {
        this.address = address;
        this.free = free;
    }

    /** Frees the handle when owner is collected, if it was not freed before. */
    Cleaner.Cleanable freedWith(Object owner) {
        return CLEANER.register(owner, this);
    }

    boolean isFreed() {
        return freed.get();
    }

    /**
     * Marks the handle freed without calling the free function, so a borrowed view ({@link JazminReader} of a
     * {@link JazminReaderLease}) can be shut off when its owner frees the underlying object. Calling it more than once
     * does nothing further.
     */
    void markFreed() {
        freed.set(true);
    }

    @Override
    public void run() {
        if (freed.compareAndSet(false, true)) {
            try {
                free.invokeExact(address);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
        }
    }
}
