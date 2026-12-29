package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.List;
import java.util.Map;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * Transactions through the Java library: several calls committed as one append, byte-for-byte a single append of the
 * merged rows (parity, not a format change). The reference values mirror the .NET and JavaScript transaction tests,
 * since every binding writes through the same Rust core.
 */
class TransactionTest {
    @TempDir
    Path folder;

    static final List<Object> COLUMNS = WriterTest.columnsJson(
            "[{\"name\": \"id\", \"type\": \"int\", \"nullable\": false}, {\"name\": \"v\", \"type\": \"string\"}]");
    static final Instant NOW = Instant.parse("2026-10-01T00:00:00Z");

    static Map<String, Object> row(long id, String v) {
        return WriterTest.row("id", String.valueOf(id), "v", v);
    }

    @SafeVarargs
    static byte[] arrow(Map<String, Object>... rows) throws IOException {
        return ArrowData.stream(COLUMNS, List.of((Object[]) rows));
    }

    /** A plain file with three rows (id 1, 2, 3), the start every test appends to. */
    Path base(String name) throws IOException {
        return base(name, false);
    }

    Path base(String name, boolean sorted) throws IOException {
        Path path = folder.resolve(name);
        CreateOptions options = new CreateOptions().columns(WriterTest.specs(COLUMNS));
        if (sorted) {
            options.sortedBy("id");
        }
        try (JazminWriter writer = Jazmin.create(path, options)) {
            writer.rows(arrow(row(1, "a"), row(2, "b"), row(3, "c"))).finish();
        }
        return path;
    }

    static List<Long> ids(JazminReader reader) throws IOException {
        return WriterTest.values(WriterTest.rows(reader, null, null), "id").stream().map(v -> Long.parseLong(String.valueOf(v))).toList();
    }

    @Test
    void aCommittedTransactionIsByteForByteASingleAppendOfTheMergedRows() throws IOException {
        Path base = base("base.jzm");
        Path append = folder.resolve("append.jzm");
        Path transaction = folder.resolve("transaction.jzm");
        Files.copy(base, append);       // a file id of its own each time a file is written: copy the base, then write both
        Files.copy(base, transaction);
        // One append of the merged rows, at a fixed time.
        try (JazminWriter writer = Jazmin.append(append, new AppendOptions().delete(Filter.json("{\"id\": 2}")).now(NOW))) {
            writer.rows(arrow(row(10, "x"), row(11, "y"), row(12, "z"))).finish();
        }
        // The same calls as a transaction, split across calls, at the same time: all of them or none.
        try (JazminTransaction tx = Jazmin.beginAppend(transaction, new AppendOptions().now(NOW))) {
            tx.insert(arrow(row(10, "x")));
            tx.delete(Filter.json("{\"id\": 2}"));
            tx.insert(arrow(row(11, "y"), row(12, "z")));
            Written done = tx.commit();
            assertEquals(5, done.table("").rowCount());
            assertEquals(3, done.table("").inserted());
            assertEquals(1, done.table("").deleted());
            assertEquals(1L, done.table("").json().get("appendCount"));
        }
        assertArrayEquals(Files.readAllBytes(append), Files.readAllBytes(transaction));
        try (JazminReader reader = Jazmin.open(transaction)) {
            assertEquals(List.of(1L, 3L, 10L, 11L, 12L), ids(reader));
        }
    }

    @Test
    void aClashIsRefusedAtCommitAndTheFileIsLeftByteForByte_ThenTheTransactionHasEnded() throws IOException {
        List<String> messages = List.of(
                "call 2 (delete) matches a row that call 1 (insert) adds",
                "call 2 (upsert) has the key of a row that call 1 (insert) adds",
                "call 2 (upsert) has the key of a row that call 1 (upsert) adds");
        for (int kind = 0; kind < 3; kind++) {
            Path path = base("clash-" + kind + ".jzm");
            byte[] before = Files.readAllBytes(path);
            try (JazminTransaction tx = Jazmin.beginAppend(path, new AppendOptions().keyColumns("id"))) {
                switch (kind) {
                    case 0 -> {
                        tx.insert(arrow(row(10, "x")));
                        tx.delete(Filter.json("{\"id\": 10}"));
                    }
                    case 1 -> {
                        tx.insert(arrow(row(10, "x")));
                        tx.upsert(arrow(row(10, "y")));
                    }
                    default -> {
                        tx.upsert(arrow(row(10, "x")));
                        tx.upsert(arrow(row(10, "y")));
                    }
                }
                JazminValidationException refused = assertThrows(JazminValidationException.class, tx::commit);
                assertTrue(refused.getMessage().contains(messages.get(kind)), refused.getMessage());
                // A commit that failed ends the transaction: it refuses further calls.
                assertTrue(assertThrows(JazminValidationException.class, () -> tx.insert(arrow(row(99, "z")))).getMessage().contains("failed"));
            }
            assertArrayEquals(before, Files.readAllBytes(path));
            assertFalse(Files.exists(Path.of(path + ".lock")), "the lock is not held after a failed commit");
        }
    }

    @Test
    void inASortedFileACallWhoseRowsSortBeforeAnEarlierCallsIsRefused() throws IOException {
        Path path = base("sorted.jzm", true);
        byte[] before = Files.readAllBytes(path);
        try (JazminTransaction tx = Jazmin.beginAppend(path)) {
            tx.insert(arrow(row(20, "x")));
            tx.insert(arrow(row(10, "y")));
            JazminValidationException refused = assertThrows(JazminValidationException.class, tx::commit);
            assertTrue(refused.getMessage().contains("call 2 (insert) has rows that sort before those call 1 (insert) adds"), refused.getMessage());
        }
        assertArrayEquals(before, Files.readAllBytes(path));
        // Within one call the rows are sorted, as an append does; two calls in order are fine.
        try (JazminTransaction tx = Jazmin.beginAppend(path)) {
            tx.insert(arrow(row(11, "y"), row(10, "x")));
            tx.insert(arrow(row(20, "z")));
            tx.commit();
        }
        try (JazminReader reader = Jazmin.open(path)) {
            assertEquals(List.of(1L, 2L, 3L, 10L, 11L, 20L), ids(reader));
        }
    }

    @Test
    void rollbackDiscardsCloseRollsBackAndASpentTransactionThrows() throws IOException {
        Path path = base("life.jzm");
        byte[] before = Files.readAllBytes(path);

        // rollback() discards the calls: nothing is written, and the transaction refuses further calls.
        JazminTransaction rolled = Jazmin.beginAppend(path);
        rolled.insert(arrow(row(10, "x")));
        rolled.rollback();
        assertArrayEquals(before, Files.readAllBytes(path));
        assertTrue(assertThrows(JazminValidationException.class, () -> rolled.insert(arrow(row(11, "y")))).getMessage().contains("rolled back"));
        assertTrue(assertThrows(JazminValidationException.class, rolled::commit).getMessage().contains("rolled back"));
        rolled.close();

        // close() without commit rolls back.
        try (JazminTransaction tx = Jazmin.beginAppend(path)) {
            tx.insert(arrow(row(10, "x")));
        }
        assertArrayEquals(before, Files.readAllBytes(path));

        // A committed transaction refuses further calls.
        JazminTransaction done = Jazmin.beginAppend(path);
        done.insert(arrow(row(10, "x")));
        assertEquals(1, done.commit().table("").inserted());
        assertTrue(assertThrows(JazminValidationException.class, () -> done.delete(Filter.json("{\"id\": 1}"))).getMessage().contains("committed"));
        assertTrue(assertThrows(JazminValidationException.class, done::rollback).getMessage().contains("committed"));
        done.close(); // nothing to roll back
        done.close(); // closing again does nothing
        assertTrue(done.isClosed());
        assertThrows(IllegalStateException.class, () -> done.insert(arrow(row(1, "x"))));
        try (JazminReader reader = Jazmin.open(path)) {
            assertEquals(List.of(1L, 2L, 3L, 10L), ids(reader));
        }
    }

    @Test
    void noLockIsHeldUntilCommitSoAnotherWriterMayWorkOnTheFile() throws IOException {
        Path path = base("nolock.jzm");
        try (JazminTransaction tx = Jazmin.beginAppend(path)) {
            tx.insert(arrow(row(10, "x")));
            assertFalse(Files.exists(Path.of(path + ".lock")), "no lock while the calls are collected");
            // Another writer may work on the file in the meantime.
            try (JazminWriter writer = Jazmin.append(path, new AppendOptions())) {
                writer.rows(arrow(row(20, "other"))).finish();
            }
            tx.commit();
        }
        try (JazminReader reader = Jazmin.open(path)) {
            assertEquals(List.of(1L, 2L, 3L, 20L, 10L), ids(reader));
        }
    }

    @Test
    void beginAppendRefusesADeleteOptionAndUpsertNeedsKeyColumns() throws IOException {
        Path path = base("options.jzm");
        // A delete is a call of its own, not a whole-batch option.
        assertThrows(JazminValidationException.class, () -> Jazmin.beginAppend(path, new AppendOptions().delete(Filter.json("{\"id\": 1}"))));
        // Upsert needs the key columns, checked when upsert is called.
        try (JazminTransaction tx = Jazmin.beginAppend(path)) {
            assertTrue(assertThrows(JazminValidationException.class, () -> tx.upsert(arrow(row(1, "x")))).getMessage().contains("keyColumns"));
        }
        // A plain file is unchanged.
        try (JazminReader reader = Jazmin.open(path)) {
            assertEquals(List.of(1L, 2L, 3L), ids(reader));
        }
    }
}
