package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * Progress and stopping on a long write (roadmap item 4): {@link JazminWriter#onProgress} reports {@link Progress}, and
 * a listener that throws stops the write and leaves the file as it was.
 */
class ProgressTest {
    @TempDir
    Path folder;

    static final List<Object> COLUMNS = Json.list(Json.parse("[{\"name\": \"id\", \"type\": \"int\", \"nullable\": false}, {\"name\": \"name\", \"type\": \"string\"}]"));

    static List<Object> people(int from, int count) {
        List<Object> rows = new ArrayList<>();
        for (int id = from; id < from + count; id++) {
            java.util.Map<String, Object> row = new java.util.LinkedHashMap<>();
            row.put("id", String.valueOf(id));
            row.put("name", "p" + id);
            rows.add(row);
        }
        return rows;
    }

    /** A listener that throws to stop a write. */
    static final class Stop extends RuntimeException {
        private static final long serialVersionUID = 1L;

        Stop() {
            super("stop");
        }
    }

    @Test
    void aNewFileReportsItsWrite() throws IOException {
        Path path = folder.resolve("reported.jzm");
        List<Progress> seen = new ArrayList<>();
        byte[] rows = ArrowData.stream(COLUMNS, people(0, 2000));
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(WriteConformanceTest.columns(COLUMNS)).chunkRows(250))) {
            writer.onProgress(seen::add);
            writer.rows(rows);
            assertEquals(2000, writer.finish().tables().get(0).rowCount());
        }
        assertFalse(seen.isEmpty(), "a long write reported nothing");
        assertTrue(seen.stream().allMatch(p -> List.of("sort", "write", "indexes").contains(p.stage())), seen.toString());
        List<Long> writes = seen.stream().filter(p -> p.stage().equals("write")).map(Progress::done).toList();
        assertFalse(writes.isEmpty(), "no 'write' stage was reported");
        assertEquals(writes.stream().sorted().toList(), writes, "'write' done went backwards");
        assertEquals(2000L, (long) writes.get(writes.size() - 1), "'write' done rose to every row");
        // A new file does not know how many rows are to come: no total.
        assertTrue(seen.stream().noneMatch(p -> p.total().isPresent()), "a new file reported a total it cannot know");
    }

    @Test
    void aListenerThatThrowsStopsANewFileAndLeavesNoFile() throws IOException {
        Path path = folder.resolve("stopped.jzm");
        byte[] rows = ArrowData.stream(COLUMNS, people(0, 2000));
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(WriteConformanceTest.columns(COLUMNS)).chunkRows(250))) {
            writer.onProgress(progress -> {
                throw new Stop();
            });
            // The throw comes back out of the call that was writing (rows while a new file is written, or finish).
            assertThrows(Stop.class, () -> {
                writer.rows(rows);
                writer.finish();
            });
        }
        assertFalse(Files.exists(path), "a stopped new file was left at its path");
    }

    @Test
    void aListenerThatThrowsStopsAnAppendAndLeavesTheFileAsItWas() throws IOException {
        Path path = folder.resolve("appended.jzm");
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(WriteConformanceTest.columns(COLUMNS)).chunkRows(250))) {
            writer.rows(ArrowData.stream(COLUMNS, people(0, 2000)));
            writer.finish();
        }
        byte[] before = Files.readAllBytes(path);
        byte[] more = ArrowData.stream(COLUMNS, people(2000, 500));
        try (JazminWriter writer = Jazmin.append(path, new AppendOptions().chunkRows(100))) {
            writer.onProgress(progress -> {
                throw new Stop();
            });
            writer.rows(more);
            // An append does the write in finish(): the throw comes out of it, and the file is untouched.
            assertThrows(Stop.class, writer::finish);
        }
        assertArrayEquals(before, Files.readAllBytes(path), "a stopped append changed the file");
        try (JazminReader reader = Jazmin.open(path)) {
            assertEquals(2000, reader.count());
        }
    }
}
