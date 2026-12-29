package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.time.Duration;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.concurrent.CancellationException;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * A group writer: many threads' {@link #insert}, {@link #upsert} and {@link #delete} calls merged into few appends
 * (group commit, GitHub #275). Each call returns a {@link CompletableFuture} of the result of the append that wrote it,
 * shared by the other calls in that batch. Each append flushes to disk twice (spec 11.2) whatever its size, so one
 * append for many callers costs about what one call does: fewer appends mean far more rows per second.
 *
 * <pre>{@code
 * try (JazminAppendWriter writer = Jazmin.openWriter(path, new AppendOptions().keyColumns("id"))) {
 *     CompletableFuture<Written> a = writer.insert(List.of(Map.of("id", 10L, "v", "x")));
 *     CompletableFuture<Written> b = writer.delete(Filter.json("{\"id\": 2}"));
 *     Written wroteA = a.get();   // the append that wrote this call
 * } // close() writes what is waiting, then refuses further calls
 * }</pre>
 *
 * <p>A merged batch is byte-for-byte the file a single {@link Jazmin#append} of the same calls writes — it is parity,
 * not a change to the format. The calls are written in call order, and each call's delete and upsert see the file as
 * the earlier calls leave it. A call that would see a row an earlier call adds (a clash) starts a new append: the calls
 * before it are one append, the rest go on in the next. A batch that fails with a {@link JazminValidationException} (a
 * bad value or filter) is tried again in halves, in order, so the call at fault fails alone and the others are written;
 * any other error (the file locked by another writer, a full disk, a wrong key) fails every call in that batch.
 *
 * <p>Rows are given as column-to-value maps (as the JavaScript and .NET group writers take row objects), not as the
 * whole Arrow streams {@link JazminTransaction} takes: a group writer's calls are many and small. The writer is safe
 * for use from many threads at once; one background thread does the writing.
 */
public final class JazminAppendWriter implements AutoCloseable {
    /** One queued call: insert/upsert rows as JSON bytes, or a delete filter; and the future that call completes. */
    private record Item(String kind, byte[] json, Filter filter, int rows, CompletableFuture<Written> done) {
    }

    private final Path path;
    private final AppendOptions options;
    private final Duration maxDelay;
    private final int maxRows;
    private final Object gate = new Object();
    private final ArrayDeque<Item> queue = new ArrayDeque<>();
    private final ExecutorService worker = Executors.newSingleThreadExecutor(runnable -> {
        Thread thread = new Thread(runnable, "jazmin-group-writer");
        thread.setDaemon(true);
        return thread;
    });
    private int queuedRows;
    private boolean running;
    private boolean closed;
    private boolean wiped;
    private boolean wake; // ends a maxDelay wait early (a flush, close, or the queue reaching maxRows)
    private CompletableFuture<Written> last = CompletableFuture.completedFuture(null);

    JazminAppendWriter(Path path, AppendOptions options, Duration maxDelay, int maxRows) {
        Objects.requireNonNull(path, "path");
        Objects.requireNonNull(options, "options");
        Objects.requireNonNull(maxDelay, "maxDelay");
        String unsafe = options.batchUnsafeOption();
        if (unsafe != null) {
            throw new JazminValidationException("delete".equals(unsafe)
                    ? "openWriter: give the rows to delete with delete(filter), not as the 'delete' option"
                    : "openWriter: '" + unsafe + "' changes the file as a whole, and every batch would write it again; use append() or beginAppend() for it");
        }
        if (maxRows < 1) {
            throw new JazminValidationException("openWriter: maxRows must be 1 or more");
        }
        if (maxDelay.isNegative()) {
            throw new JazminValidationException("openWriter: maxDelay must not be negative");
        }
        this.path = path;
        this.options = options;
        this.maxDelay = maxDelay;
        this.maxRows = maxRows;
    }

    /** Adds rows to insert into the file's table; the future completes with the result of the append that wrote them. */
    public CompletableFuture<Written> insert(List<Map<String, Object>> rows) {
        return call("insert", rows, null);
    }

    /**
     * Adds rows that replace the rows with the same values in the key columns given to {@link Jazmin#openWriter} (or
     * are added when there are none). The future completes with the result of the append that wrote them.
     */
    public CompletableFuture<Written> upsert(List<Map<String, Object>> rows) {
        return call("upsert", rows, null);
    }

    /** Adds a call that deletes the rows a filter matches (spec 9); the future completes with the append that wrote it. */
    public CompletableFuture<Written> delete(Filter filter) {
        return call("delete", null, filter);
    }

    private CompletableFuture<Written> call(String kind, List<Map<String, Object>> rows, Filter filter) {
        CompletableFuture<Written> done = new CompletableFuture<>();
        Item item;
        try {
            if ("delete".equals(kind)) {
                Objects.requireNonNull(filter, "filter");
                item = new Item(kind, null, filter, 0, done);
            } else {
                Objects.requireNonNull(rows, "rows");
                if ("upsert".equals(kind) && !options.hasKeyColumns()) {
                    throw new JazminValidationException("openWriter: upsert needs keyColumns, e.g. new AppendOptions().keyColumns(\"id\")");
                }
                byte[] json = Json.write(rows).getBytes(StandardCharsets.UTF_8);
                item = new Item(kind, json, null, rows.size(), done);
            }
        } catch (RuntimeException bad) {
            done.completeExceptionally(bad);
            return done;
        }
        synchronized (gate) {
            if (closed) {
                done.completeExceptionally(new JazminValidationException("This writer is closed"));
                return done;
            }
            queue.add(item);
            queuedRows += item.rows();
            last = done;
            if (maxDelay.isZero() || queuedRows >= maxRows) {
                wake = true;
                gate.notifyAll();
            }
            if (!running) {
                running = true;
                worker.execute(this::run);
            }
        }
        return done;
    }

    /** Writes what is waiting now, without waiting for maxDelay, and returns once it is written (or has failed). */
    public void flush() {
        synchronized (gate) {
            if (!queue.isEmpty()) {
                wake = true;
                gate.notifyAll();
                if (!running) {
                    running = true;
                    worker.execute(this::run);
                }
            }
        }
        awaitLast();
    }

    /** Writes what is waiting, then refuses further calls. Each call's own error reaches its own future, not here. */
    @Override
    public void close() {
        synchronized (gate) {
            closed = true;
            wake = true;
            gate.notifyAll();
            if (!queue.isEmpty() && !running) {
                running = true;
                worker.execute(this::run);
            }
        }
        awaitLast();
        worker.shutdown();
        synchronized (gate) {
            if (!wiped) {
                wiped = true;
                options.key.wipe();
                options.password.wipe();
            }
        }
    }

    /** Whether {@link #close} has been called. */
    public boolean isClosed() {
        synchronized (gate) {
            return closed;
        }
    }

    private void awaitLast() {
        CompletableFuture<Written> pending;
        synchronized (gate) {
            pending = last;
        }
        try {
            pending.join();
        } catch (CompletionException | CancellationException ignored) {
            // each call's error is delivered to its own caller
        }
    }

    /** The background thread: waits maxDelay (unless woken), then writes batches until nothing is waiting. */
    private void run() {
        if (!maxDelay.isZero()) {
            synchronized (gate) {
                long deadline = System.nanoTime() + maxDelay.toNanos();
                while (!wake && !closed) {
                    long remaining = deadline - System.nanoTime();
                    if (remaining <= 0) {
                        break;
                    }
                    try {
                        gate.wait(remaining / 1_000_000L, (int) (remaining % 1_000_000L));
                    } catch (InterruptedException interrupted) {
                        Thread.currentThread().interrupt();
                        break;
                    }
                }
            }
        }
        while (true) {
            List<Item> batch = new ArrayList<>();
            synchronized (gate) {
                int rows = 0;
                while (!queue.isEmpty() && (batch.isEmpty() || rows + queue.peek().rows() <= maxRows)) {
                    Item item = queue.poll();
                    rows += item.rows();
                    batch.add(item);
                }
                queuedRows -= rows;
                if (batch.isEmpty()) {
                    running = false; // under the gate: a call made after this starts the thread again
                    wake = false;
                    return;
                }
            }
            write(batch);
        }
    }

    /** Writes one batch as one append (split mode); a clash splits it, a validation error halves it, else all fail. */
    private void write(List<Item> items) {
        if (items.isEmpty()) {
            return;
        }
        JazminTransaction transaction = null;
        JazminTransaction.Split split;
        try {
            transaction = Jazmin.beginAppend(path, options, false);
            for (Item item : items) {
                if ("delete".equals(item.kind())) {
                    transaction.delete(item.filter());
                } else {
                    transaction.jsonRows(null, item.kind(), item.json());
                }
            }
            split = transaction.commitSplitting();
        } catch (JazminValidationException bad) {
            // Bad rows or a bad filter fail only their own call: the batch is tried again in halves, in order.
            if (items.size() > 1) {
                int half = (items.size() + 1) / 2;
                write(items.subList(0, half));
                write(items.subList(half, items.size()));
            } else {
                items.get(0).done().completeExceptionally(bad);
            }
            return;
        } catch (IOException | RuntimeException other) {
            // The file locked by another writer, a full disk, a wrong key: every call in the batch fails.
            for (Item item : items) {
                item.done().completeExceptionally(other);
            }
            return;
        } finally {
            if (transaction != null) {
                transaction.close();
            }
        }
        for (int i = 0; i < split.taken(); i++) {
            items.get(i).done().complete(split.written());
        }
        if (split.taken() < items.size()) {
            write(items.subList(split.taken(), items.size())); // a clash: the rest in a new append
        }
    }
}
