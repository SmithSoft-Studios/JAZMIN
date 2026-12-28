package za.co.smithsoft.jazmin;

/**
 * Hears how far a long write has got, set on a writer with {@link JazminWriter#onProgress}. To stop the write, throw
 * from {@link #onProgress}: the write is given up (a new file is not left at its path, a file being appended to or
 * updated is left as it was), and the exception comes back out of the call that was writing ({@link JazminWriter#rows},
 * {@link JazminWriter#csv} and the rest while a new file is written, {@link JazminWriter#finish} for an append or an
 * update). This matches the other libraries: JavaScript cancels with an {@code AbortSignal}, .NET with a
 * {@code CancellationToken}, and Python stops when its {@code progress} callback raises, as this one does.
 */
@FunctionalInterface
public interface ProgressListener {
    /** Called after each step of the write; throw to stop it. */
    void onProgress(Progress progress);
}
