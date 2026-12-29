package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Duration;
import java.time.Instant;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
import java.util.concurrent.ExecutionException;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * The group writer through the Java library: many callers' calls merged into few appends, each a normal append and a
 * merged batch byte-for-byte a single append of the same calls (parity, not a format change). The reference values
 * mirror the .NET and JavaScript group-writer tests, since every binding writes through the same Rust core (here via a
 * new split-mode C ABI primitive, jazmin_transaction_commit_splitting).
 */
class GroupWriterTest {
    @TempDir
    Path folder;

    static final List<Object> COLUMNS = WriterTest.columnsJson(
            "[{\"name\": \"id\", \"type\": \"int\", \"nullable\": false}, {\"name\": \"v\", \"type\": \"string\"}]");
    static final Instant NOW = Instant.parse("2026-10-01T00:00:00Z");

    /** A row as a column-to-value map (as the group writer takes them), id as a number. */
    static Map<String, Object> row(long id, Object v) {
        Map<String, Object> row = new LinkedHashMap<>();
        row.put("id", id);
        row.put("v", v);
        return row;
    }

    /** A row as an Arrow stream, for the single-append reference (the base writer takes Arrow). */
    static byte[] arrow(Object... rows) throws IOException {
        return ArrowData.stream(COLUMNS, java.util.Arrays.asList(rows));
    }

    static Map<String, Object> arrowRow(long id, String v) {
        return WriterTest.row("id", String.valueOf(id), "v", v);
    }

    Path base(String name) throws IOException {
        Path path = folder.resolve(name);
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(WriterTest.specs(COLUMNS)))) {
            writer.rows(arrow(arrowRow(1, "a"), arrowRow(2, "b"), arrowRow(3, "c"))).finish();
        }
        return path;
    }

    static List<Long> ids(Path path) throws IOException {
        try (JazminReader reader = Jazmin.open(path)) {
            return WriterTest.values(WriterTest.rows(reader, null, null), "id").stream()
                    .map(v -> Long.parseLong(String.valueOf(v))).toList();
        }
    }

    static long appendCount(Written written) {
        return (Long) written.table("").json().get("appendCount");
    }

    @Test
    void manyCallsMergeIntoOneAppendAndEachFutureGetsThatAppendsResult() throws Exception {
        Path path = base("merge.jzm");
        List<CompletableFuture<Written>> futures = new ArrayList<>();
        try (JazminAppendWriter writer = Jazmin.openWriter(path, new AppendOptions().now(NOW), Duration.ofMillis(50), 10_000)) {
            for (int i = 0; i < 50; i++) {
                futures.add(writer.insert(List.of(row(100 + i, "r" + i))));
            }
        }
        Set<Written> distinct = new HashSet<>();
        for (CompletableFuture<Written> future : futures) {
            distinct.add(future.get());
        }
        assertEquals(1, distinct.size(), "the 50 calls joined one append");
        Written one = distinct.iterator().next();
        assertEquals(50, one.table("").inserted());
        assertEquals(1, appendCount(one));
        assertEquals(53, ids(path).size());
    }

    @Test
    void aMergedBatchIsByteForByteASingleAppendOfTheSameCalls() throws Exception {
        Path base = base("base.jzm");
        Path single = folder.resolve("single.jzm");
        Path grouped = folder.resolve("grouped.jzm");
        Files.copy(base, single);   // a file id of its own each time a file is written: copy the base, then write both
        Files.copy(base, grouped);
        // The same calls as one append, a transaction committed in the ordinary (throw) way, at a fixed time. The
        // TransactionTest proves a committed transaction is byte-for-byte a single Jazmin.append of the merged rows.
        try (JazminTransaction tx = Jazmin.beginAppend(single, new AppendOptions().now(NOW))) {
            tx.jsonRows(null, "insert", Json.write(List.of(row(10, "x"))).getBytes(java.nio.charset.StandardCharsets.UTF_8));
            tx.delete(Filter.json("{\"id\": 2}"));
            tx.jsonRows(null, "insert", Json.write(List.of(row(11, "y"), row(12, "z"))).getBytes(java.nio.charset.StandardCharsets.UTF_8));
            tx.commit();
        }
        // The same calls through the group writer, in one batch (maxDelay long, flushed once). Its split-mode commit
        // must write the same bytes as the throw-mode commit above: a merged batch is a normal append.
        try (JazminAppendWriter writer = Jazmin.openWriter(grouped, new AppendOptions().now(NOW), Duration.ofHours(1), 10_000)) {
            CompletableFuture<Written> a = writer.insert(List.of(row(10, "x")));
            CompletableFuture<Written> b = writer.delete(Filter.json("{\"id\": 2}"));
            CompletableFuture<Written> c = writer.insert(List.of(row(11, "y"), row(12, "z")));
            writer.flush();
            assertEquals(a.get(), b.get());        // one append wrote all three
            assertEquals(a.get(), c.get());
            assertEquals(1, appendCount(a.get()));
        }
        assertArrayEquals(Files.readAllBytes(single), Files.readAllBytes(grouped));
        assertEquals(List.of(1L, 3L, 10L, 11L, 12L), ids(grouped));
    }

    @Test
    void aClashSplitsTheBatchAndEachCallerGetsTheAppendThatWroteIt() throws Exception {
        Path path = base("split.jzm");
        List<CompletableFuture<Written>> futures;
        try (JazminAppendWriter writer = Jazmin.openWriter(path, new AppendOptions().keyColumns("id").now(NOW), Duration.ofHours(1), 10_000)) {
            futures = List.of(
                    writer.insert(List.of(row(10, "x"))),
                    writer.delete(Filter.json("{\"id\": 10}")),  // sees the row above: a new append
                    writer.insert(List.of(row(11, "y"))),
                    writer.upsert(List.of(row(11, "Y"))),           // sees the row above: another
                    writer.insert(List.of(row(12, "z"))));
            writer.flush();
        }
        List<Long> appendCounts = new ArrayList<>();
        for (CompletableFuture<Written> future : futures) {
            appendCounts.add(appendCount(future.get()));
        }
        assertEquals(List.of(1L, 2L, 2L, 3L, 3L), appendCounts, "split before each clashing call");
        assertEquals(List.of(1L, 2L, 3L, 11L, 12L), ids(path));
    }

    @Test
    void aBadCallFailsAloneAndTheOthersAreWrittenInOrder() throws Exception {
        Path path = base("errors.jzm");
        List<CompletableFuture<Written>> futures = new ArrayList<>();
        try (JazminAppendWriter writer = Jazmin.openWriter(path, new AppendOptions().now(NOW), Duration.ofHours(1), 10_000)) {
            for (int i = 0; i < 6; i++) {
                // Row 3's id is a nested value, which no int column holds: that one call fails at commit, the rest are written.
                Object id = i == 3 ? Map.of("bad", 1) : Long.valueOf(100 + i);
                Map<String, Object> row = new LinkedHashMap<>();
                row.put("id", id);
                row.put("v", "r" + i);
                futures.add(writer.insert(List.of(row)));
            }
            writer.flush();
        }
        for (int i = 0; i < 6; i++) {
            if (i == 3) {
                ExecutionException failed = assertThrows(ExecutionException.class, () -> futures.get(3).get());
                assertTrue(failed.getCause() instanceof JazminValidationException, String.valueOf(failed.getCause()));
            } else {
                assertTrue(futures.get(i).get().table("").inserted() >= 1, "good call " + i + " was written"); // completes, not exceptionally
            }
        }
        assertEquals(List.of(1L, 2L, 3L, 100L, 101L, 102L, 104L, 105L), ids(path), "every good row but the bad one");
    }

    @Test
    void safeForManyThreadsWithFewerAppendsThanCallsEachCallersOrderKept() throws Exception {
        Path path = base("concurrent.jzm");
        List<CompletableFuture<Written>> all = new ArrayList<>();
        // A short delay lets calls that arrive together join one batch, so the appends are far fewer than the calls.
        try (JazminAppendWriter writer = Jazmin.openWriter(path, new AppendOptions(), Duration.ofMillis(50), 10_000)) {
            List<Thread> threads = new ArrayList<>();
            List<List<CompletableFuture<Written>>> perThread = new ArrayList<>();
            for (int t = 0; t < 8; t++) {
                perThread.add(new ArrayList<>());
            }
            for (int t = 0; t < 8; t++) {
                final int thread = t;
                Thread worker = new Thread(() -> {
                    for (int i = 0; i < 25; i++) {
                        perThread.get(thread).add(writer.insert(List.of(row(1000L * (thread + 1) + i, "t" + thread))));
                    }
                });
                threads.add(worker);
                worker.start();
            }
            for (Thread worker : threads) {
                worker.join();
            }
            perThread.forEach(all::addAll);
        }
        Set<Written> appends = new HashSet<>();
        for (CompletableFuture<Written> future : all) {
            appends.add(future.get());
        }
        assertEquals(200, all.size());
        assertTrue(appends.size() < 200, "fewer appends than calls: " + appends.size());
        List<Long> ids = ids(path);
        assertEquals(203, ids.size());
        // Each thread's ids stay in the order that thread sent them (its calls are never reordered).
        for (long thread = 1; thread <= 8; thread++) {
            long from = 1000 * thread;
            List<Long> mine = ids.stream().filter(id -> id >= from && id < from + 1000).toList();
            assertEquals(mine.stream().sorted().toList(), mine, "thread " + thread + " kept its order");
        }
    }

    @Test
    void maxRowsBoundsABatchFlushAndCloseWaitThenCallsAreRefused() throws Exception {
        Path path = base("batches.jzm");
        JazminAppendWriter writer = Jazmin.openWriter(path, new AppendOptions(), Duration.ofSeconds(30), 10);
        List<CompletableFuture<Written>> first = new ArrayList<>();
        for (int i = 0; i < 25; i++) {
            first.add(writer.insert(List.of(row(100 + i, "x"))));
        }
        writer.flush(); // does not wait the 30 seconds
        Set<Long> appends = new HashSet<>();
        for (CompletableFuture<Written> future : first) {
            appends.add(appendCount(future.get()));
        }
        assertTrue(appends.size() >= 3, "25 rows in batches of at most 10 take at least three appends: " + appends);
        CompletableFuture<Written> late = writer.insert(List.of(row(200, "late")));
        writer.close();
        assertTrue(late.get().table("").inserted() == 1);
        CompletableFuture<Written> refused = writer.insert(List.of(row(300, "closed")));
        CompletionException closed = assertThrows(CompletionException.class, refused::join);
        assertTrue(closed.getCause() instanceof JazminValidationException && closed.getCause().getMessage().contains("closed"),
                String.valueOf(closed.getCause()));
        assertTrue(writer.isClosed());
        assertEquals(29, ids(path).size());
    }

    @Test
    void openWriterRefusesWholeFileOptionsBadBoundsAndUpsertWithoutKeyColumns() throws Exception {
        Path path = base("refuse.jzm");
        assertThrows(JazminValidationException.class, () -> Jazmin.openWriter(path, new AppendOptions().metadata(Map.of("a", 1))));
        assertThrows(JazminValidationException.class, () -> Jazmin.openWriter(path, new AppendOptions().removeFiles("a.txt")));
        assertThrows(JazminValidationException.class, () -> Jazmin.openWriter(path, new AppendOptions().delete(Filter.json("{\"id\": 1}"))));
        assertThrows(JazminValidationException.class, () -> Jazmin.openWriter(path, new AppendOptions(), Duration.ZERO, 0));
        assertThrows(JazminValidationException.class, () -> Jazmin.openWriter(path, new AppendOptions(), Duration.ofMillis(-1), 10));
        try (JazminAppendWriter writer = Jazmin.openWriter(path)) {
            CompletableFuture<Written> needsKeys = writer.upsert(List.of(row(1, "x")));
            CompletionException failed = assertThrows(CompletionException.class, needsKeys::join);
            assertTrue(failed.getCause() instanceof JazminValidationException && failed.getCause().getMessage().contains("keyColumns"),
                    String.valueOf(failed.getCause()));
        }
        assertEquals(List.of(1L, 2L, 3L), ids(path)); // nothing was written
    }
}
