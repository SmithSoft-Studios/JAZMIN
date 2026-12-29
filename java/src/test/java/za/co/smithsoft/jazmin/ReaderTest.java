package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNotSame;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/** What the Java library adds to the C library: its classes, their lifetimes, its exceptions and its own checks. */
class ReaderTest {
    static final Path FIXTURES = ConformanceTest.SPEC.resolve("fixtures");
    static final Map<String, Object> KEYS = keys();

    private static Map<String, Object> keys() {
        try {
            return Json.object(ConformanceTest.readJson(FIXTURES.resolve("keys.json")));
        } catch (IOException error) {
            throw new IllegalStateException(error);
        }
    }

    static String key(String name) {
        return (String) KEYS.get(name);
    }

    static OpenOptions with(String name) {
        return OpenOptions.key(key(name)).withoutAccessState();
    }

    @Test
    void aFileSaysWhatItHolds() throws IOException {
        assertTrue(Jazmin.version().matches("\\d+\\.\\d+\\.\\d+.*"), Jazmin.version());
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-plain.jzm"))) {
            FileDescription file = reader.describe();
            assertEquals(1, file.tables().size());
            Table table = file.tables().get(0);
            assertEquals("", table.name());
            assertEquals(500, table.rowCount());
            assertEquals(List.of("id", "name", "country", "score", "balance", "joined", "active", "blob", "extra"),
                    table.columns().stream().map(Column::name).toList());
            Column id = table.column("id");
            assertEquals("int", id.type());
            assertFalse(id.nullable());
            assertEquals("Row identifier", id.description());
            assertEquals(Map.of("note", "free-form"), table.column("extra").attributes());
            assertNull(table.column("nobody"));
            assertTrue(table.indexes().contains(new Index("name", "trigram")));
            assertEquals("JAZMIN interop dataset", file.metadata().get("title"));
            assertEquals(1L, file.metadata().get("version"));
            assertFalse(file.encrypted());
            assertEquals(Instant.parse("2026-10-03T20:10:06.037Z"), file.created());
            assertEquals(file.created(), file.writtenAt());
            assertEquals(500, reader.count());
            assertEquals(reader.count(), reader.count(null, null));
            assertTrue(reader.count(Filter.json("{\"country\": \"ZA\"}")) > 0);
            assertEquals(List.of(), reader.files());
            assertEquals(List.of(), reader.locks());
            assertEquals(List.of(), reader.maskedColumns());
            assertEquals(List.of(), reader.shapes());
            assertNull(reader.packageSettings());
            assertEquals(List.of(), reader.checkLinks(3));
            Verification verified = reader.verify();
            assertEquals("checksum", verified.checkedBy());
            assertTrue(verified.bytes() > 0 && verified.bytes() <= Files.size(FIXTURES.resolve("js-plain.jzm")), verified.toString());
            assertEquals(0, verified.unusedBytes());
            assertEquals(verified.bytes(), verified.json().get("bytes"));
            assertTrue(verified.sections() > 0);
            // A table's columns cannot be changed by the caller.
            assertThrows(UnsupportedOperationException.class, () -> table.columns().clear());
            assertThrows(UnsupportedOperationException.class, () -> file.metadata().put("x", 1));
        }
    }

    @Test
    void aQuickVerifyAgreesWithTheFullCheck() throws IOException {
        // A quick whole-file check reads each section's CRC-32, envelope and codec without decompressing it. On a
        // clean file it gives the very same result as the full verify (#626, roadmap item 8), for a plain file and
        // for a compressed one.
        for (String file : List.of("js-plain.jzm", "js-brotli.jzm")) {
            try (JazminReader reader = Jazmin.open(FIXTURES.resolve(file))) {
                Verification full = reader.verify();
                Verification quick = reader.verify(true);
                assertEquals(full, quick, file);
            }
        }
    }

    @Test
    void aSecondTableLinksAndSavedShapes() throws IOException {
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-shapes-key.jzm"), with("key"))) {
            FileDescription file = reader.describe();
            assertTrue(file.encrypted());
            assertNotNull(file.table("countries"));
            assertEquals(List.of("country"), file.table("countries").sortedBy());
            assertEquals(List.of(new SortKey("country", false, false)), file.table("countries").sort());
            assertEquals(file.table("countries").rowCount(), reader.count("countries", null));
            // One row of a table by its name: the table's own columns.
            List<Object> country = ConformanceTest.canonical(file.table("countries"), new ByteArrayInputStream(reader.getRow("countries", 0)));
            assertEquals(file.table("countries").columns().stream().map(Column::name).toList(), new ArrayList<>(Json.object(country.get(0)).keySet()));
            List<SavedShape> shapes = reader.shapes();
            SavedShape byCountry = shapes.stream().filter(SavedShape::isDefault).findFirst().orElseThrow();
            assertEquals("People by country", byCountry.name());
            assertEquals("How many people live in each country", byCountry.description());
            SavedShape countries = shapes.stream().filter(shape -> "countries".equals(shape.table())).findFirst().orElseThrow();
            // A saved shape by its name, and the same shape given as text, say the same.
            assertEquals(reader.exportSaved(countries.name()), reader.export(countries.shape(), new ExportOptions().table("countries")));
            String xml = reader.export("{\"$rows\": {\"id\": \"id\"}, \"$limit\": 2}", new ExportOptions().xml().root("people"));
            assertTrue(xml.contains("<people>") && xml.contains("<id>"), xml);
            assertTrue(reader.export("{\"$rows\": \"id\", \"$limit\": 2}", new ExportOptions().pretty(true)).contains("\n"));
        }
    }

    @Test
    void theJsonSchemaOfAShape() throws IOException {
        String draft = "https://json-schema.org/draft/2020-12/schema";
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-shapes-key.jzm"), with("key"))) {
            // A shape with a $one link over the first table: an array whose items hold a nullable object for the link.
            String linked = "{\"$rows\": {\"id\": \"id\", \"country\": {\"$from\": \"countries\", \"$on\": {\"country\": \"country\"}, \"$one\": {\"people\": \"people\"}}}}";
            Map<String, Object> schema = reader.shapeSchema(linked);
            assertEquals(draft, schema.get("$schema"));
            assertEquals("array", schema.get("type"));
            Map<String, Object> items = Json.object(schema.get("items"));
            Map<String, Object> country = Json.object(Json.object(items.get("properties")).get("country"));
            assertEquals(List.of("object", "null"), country.get("type")); // a $one link is the linked object, or null

            // A saved shape by its name carries the draft $schema; the default shape reads the first table, so it says
            // the same as the shape given directly (as JavaScript's shapeSchema(reader, name) does).
            SavedShape byCountry = reader.shapes().stream().filter(SavedShape::isDefault).findFirst().orElseThrow();
            assertEquals("People by country", byCountry.name());
            assertNull(byCountry.table());
            assertEquals(draft, reader.savedShapeSchema(byCountry.name()).get("$schema"));
            assertEquals(reader.savedShapeSchema(byCountry.name()), reader.shapeSchema(byCountry.shape()));

            // A saved shape that is not there is refused, naming it; a shape that is not an object is refused too.
            assertTrue(assertThrows(JazminValidationException.class, () -> reader.savedShapeSchema("Nope")).getMessage().contains("Nope"));
            assertThrows(NullPointerException.class, () -> reader.savedShapeSchema(null));
            assertThrows(JazminValidationException.class, () -> reader.shapeSchema("[\"id\"]"));
        }
    }

    @Test
    void storedFilesAndTheirParts() throws IOException {
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-files-key.jzm"), with("key"))) {
            StoredFile page = reader.files().stream().filter(file -> file.path().equals("index.html")).findFirst().orElseThrow();
            assertEquals("text/html", page.type());
            assertEquals(23, page.size());
            assertNull(page.lock());
            byte[] whole = reader.readFile("index.html");
            assertEquals(page.size(), whole.length);
            assertArrayEquals(java.util.Arrays.copyOfRange(whole, 3, 9), reader.readFile("index.html", 3, 9));
            assertArrayEquals(java.util.Arrays.copyOfRange(whole, 3, whole.length), reader.readFile("index.html", 3, JazminReader.END));
            assertEquals(0, reader.readFile("empty.txt").length);
            assertEquals("index.html", reader.packageSettings().get("entry"));
            assertThrows(JazminValidationException.class, () -> reader.readFile("nobody.txt"));
            assertEquals("The start and the end of a part of a file are 0 or more",
                    assertThrows(JazminValidationException.class, () -> reader.readFile("index.html", -2, 3)).getMessage());
            assertThrows(JazminValidationException.class, () -> reader.readFile("index.html", 0, -2));
            assertThrows(NullPointerException.class, () -> reader.readFile(null));
        }
    }

    @Test
    void anEmbeddedFileStreamsBlockByBlock() throws IOException {
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-files-key.jzm"), with("key"))) {
            byte[] whole = reader.readFile("docs/za.bin");
            assertEquals(600_000, whole.length); // 600,000 bytes: more than one 256 KiB block
            // The blocks join back to exactly what readFile gives, with about one block held at a time.
            try (InputStream file = reader.openFile("docs/za.bin")) {
                assertArrayEquals(whole, file.readAllBytes());
            }
            // A short file is read the same way, and an empty file gives no bytes.
            try (InputStream page = reader.openFile("index.html")) {
                assertArrayEquals(reader.readFile("index.html"), page.readAllBytes());
            }
            try (InputStream empty = reader.openFile("empty.txt")) {
                assertEquals(0, empty.readAllBytes().length);
            }
            // A path this key does not see is refused up front, before any block, as readFile is.
            assertThrows(JazminValidationException.class, () -> reader.openFile("nobody.txt"));
            assertThrows(NullPointerException.class, () -> reader.openFile(null));
            // close() releases the stream: reading it after is refused.
            InputStream closed = reader.openFile("index.html");
            closed.close();
            assertThrows(IOException.class, () -> closed.read());
        }
    }

    @Test
    void rowsAreAnArrowStreamReadAPieceAtATime() throws IOException {
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-plain.jzm"))) {
            Table table = reader.describe().tables().get(0);
            Query some = new Query().filter("{\"id\": {\"lt\": 7}}").select("name", "id").reverse(true).offset(1).limit(3);
            List<Object> rows;
            try (RowStream stream = reader.query(some)) {
                rows = ConformanceTest.canonical(table, stream); // Apache Arrow reads straight from the stream
            }
            assertEquals(3, rows.size());
            assertEquals(List.of("name", "id"), new ArrayList<>(Json.object(rows.get(0)).keySet()));
            assertEquals("5", Json.object(rows.get(0)).get("id"));
            // A byte at a time, and in small pieces, gives the same stream as all at once.
            byte[] whole;
            try (RowStream stream = reader.query()) {
                whole = stream.readAllBytes();
            }
            java.io.ByteArrayOutputStream slowly = new java.io.ByteArrayOutputStream();
            try (RowStream stream = reader.query()) {
                byte[] piece = new byte[7];
                for (int i = 0; i < 100; i++) {
                    int one = stream.read();
                    assertTrue(one >= 0);
                    slowly.write(one);
                }
                assertEquals(0, stream.read(piece, 0, 0));
                for (int count = stream.read(piece, 2, 5); count >= 0; count = stream.read(piece, 2, 5)) {
                    slowly.write(piece, 2, count);
                }
                assertEquals(-1, stream.read());
                assertEquals(-1, stream.read(piece, 0, 7));
                assertEquals(0, stream.read(piece, 0, 0)); // nothing asked for is nothing read, at the end too
            }
            assertArrayEquals(whole, slowly.toByteArray());
            assertEquals(500, ConformanceTest.canonical(table, new ByteArrayInputStream(whole)).size());
            // One row by its number.
            List<Object> first = ConformanceTest.canonical(table, new ByteArrayInputStream(reader.getRow(0)));
            assertEquals(1, first.size());
            assertEquals("0", Json.object(first.get(0)).get("id"));
            assertThrows(JazminValidationException.class, () -> reader.getRow(500));
            assertEquals("A row's number is 0 or more", assertThrows(JazminValidationException.class, () -> reader.getRow(-1)).getMessage());
        }
    }

    /** The whole Arrow IPC stream a windowed query gives, drained at once: what getRows must match byte for byte. */
    private static byte[] windowQuery(JazminReader reader, String table, long offset, long limit) throws IOException {
        try (RowStream stream = reader.query(new Query().table(table).offset(offset).limit(limit))) {
            return stream.readAllBytes();
        }
    }

    @Test
    void getRowsIsAWindowedQueryByItsLivePosition() throws IOException {
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-plain.jzm"))) {
            Table table = reader.describe().tables().get(0);
            // Across several windows and edges, getRows(start, count) is byte-for-byte a query of offset/limit.
            long[][] windows = {
                {0, 10}, {7, 13}, {100, 50}, {250, 250}, {499, 1},
                {495, 10},   // count overruns the 500 rows: clamped to the 5 that are left
                {500, 10},   // start at the live-row count: a valid empty stream
                {900, 5},    // start well past the end: still a valid empty stream
                {0, 0},      // count 0: an empty stream
                {123, 0},
            };
            for (long[] window : windows) {
                long start = window[0];
                long count = window[1];
                byte[] got = reader.getRows(start, count);
                assertArrayEquals(windowQuery(reader, null, start, count), got,
                        "getRows(" + start + ", " + count + ") should match query offset/limit");
                // The no-table overload reads the first table, the same bytes.
                assertArrayEquals(got, reader.getRows(table.name(), start, count));
            }
            // A window really is those rows, in order.
            List<Object> some = ConformanceTest.canonical(table, new ByteArrayInputStream(reader.getRows(100, 50)));
            assertEquals(50, some.size());
            assertEquals("100", Json.object(some.get(0)).get("id"));
            assertEquals("149", Json.object(some.get(49)).get("id"));
            // The overrun is clamped, not an error, and the past-the-end window is empty.
            assertEquals(5, ConformanceTest.canonical(table, new ByteArrayInputStream(reader.getRows(495, 10))).size());
            assertEquals(0, ConformanceTest.canonical(table, new ByteArrayInputStream(reader.getRows(500, 10))).size());
            assertEquals(0, ConformanceTest.canonical(table, new ByteArrayInputStream(reader.getRows(0, 0))).size());
            // Negative arguments are refused before the library is reached.
            assertEquals("A start is 0 or more", assertThrows(JazminValidationException.class, () -> reader.getRows(-1, 5)).getMessage());
            assertEquals("A count is 0 or more", assertThrows(JazminValidationException.class, () -> reader.getRows(0, -1)).getMessage());
        }
    }

    @Test
    void getRowsIsLogicalAndSkipsDeletedRows(@TempDir Path folder) throws IOException {
        List<Object> columns = WriterTest.columnsJson(
                "[{\"name\": \"id\", \"type\": \"int\", \"nullable\": false}, {\"name\": \"v\", \"type\": \"string\"}]");
        Path path = folder.resolve("deletions.jzm");
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(WriterTest.specs(columns)))) {
            List<Object> rows = new ArrayList<>();
            for (int id = 1; id <= 6; id++) {
                rows.add(WriterTest.row("id", String.valueOf(id), "v", "v" + id));
            }
            writer.rows(ArrowData.stream(columns, rows)).finish();
        }
        // Delete id 2 and 4: the stored rows stay, but the live rows are now id 1, 3, 5, 6.
        try (JazminWriter writer = Jazmin.append(path, new AppendOptions().delete(Filter.json("{\"id\": {\"in\": [2, 4]}}")))) {
            writer.finish();
        }
        try (JazminReader reader = Jazmin.open(path)) {
            Table table = reader.describe().tables().get(0);
            assertEquals(4, reader.count());
            // getRows is LOGICAL: it windows the live rows and skips the deletions, matching the offset/limit query.
            for (long start = 0; start <= 5; start++) {
                for (long count = 0; count <= 5; count++) {
                    assertArrayEquals(windowQuery(reader, null, start, count), reader.getRows(start, count),
                            "getRows(" + start + ", " + count + ") should window the LIVE rows");
                }
            }
            List<Object> live = ConformanceTest.canonical(table, new ByteArrayInputStream(reader.getRows(0, 10)));
            assertEquals(List.of("1", "3", "5", "6"),
                    live.stream().map(row -> Json.object(row).get("id")).toList());
            // getRow stays the STORED-index primitive: it still reaches a physical row and is NOT the live window.
            // Live row 1 is id 3 (getRows), but stored row 1 is the original id 2, now a deleted row getRow refuses.
            assertEquals("3", Json.object(ConformanceTest.canonical(table,
                    new ByteArrayInputStream(reader.getRows(1, 1))).get(0)).get("id"));
            assertThrows(JazminException.class, () -> reader.getRow(1));
        }
    }

    @Test
    void aStreamOutlivesItsReaderAndBothCloseTwice() throws IOException {
        JazminReader reader = Jazmin.open(Files.readAllBytes(FIXTURES.resolve("js-plain.jzm")));
        RowStream stream = reader.query(new Query().limit(5));
        assertFalse(reader.isClosed());
        reader.close();
        reader.close();
        assertTrue(reader.isClosed());
        // The reader is closed: every call says so, and none reaches the C library.
        assertEquals("The reader is closed", assertThrows(IllegalStateException.class, reader::count).getMessage());
        assertThrows(IllegalStateException.class, reader::describe);
        assertThrows(IllegalStateException.class, reader::query);
        assertThrows(IllegalStateException.class, reader::verify);
        assertThrows(IllegalStateException.class, () -> reader.readFile("x"));
        assertThrows(IllegalStateException.class, () -> reader.unlock("x", "y", null));
        // The stream it gave goes on.
        Table table;
        try (JazminReader again = Jazmin.open(FIXTURES.resolve("js-plain.jzm"))) {
            table = again.describe().tables().get(0);
        }
        byte[] whole = stream.readAllBytes();
        assertEquals(5, ConformanceTest.canonical(table, new ByteArrayInputStream(whole)).size());
        stream.close();
        stream.close();
        assertEquals("The stream of rows is closed", assertThrows(IOException.class, stream::read).getMessage());
        assertThrows(IOException.class, () -> stream.read(new byte[4], 0, 4));
        assertEquals(0, stream.available());
    }

    @Test
    void readersAndStreamsThatAreNeverClosedAreFreed() throws Exception {
        // Many that are dropped without close(): Java collects them and the cleaner frees them, with no crash.
        for (int round = 0; round < 3; round++) {
            for (int i = 0; i < 200; i++) {
                JazminReader reader = Jazmin.open(FIXTURES.resolve("js-plain.jzm"));
                RowStream stream = reader.query(new Query().limit(1));
                assertTrue(stream.read() >= 0);
            }
            System.gc();
            Thread.sleep(50);
        }
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-plain.jzm"))) {
            assertEquals(500, reader.count());
        }
    }

    @Test
    void oneReaderIsUsedByManyThreads() throws Exception {
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-plain.jzm"))) {
            Table table = reader.describe().tables().get(0);
            long southAfricans = reader.count(Filter.json("{\"country\": \"ZA\"}"));
            ExecutorService threads = Executors.newFixedThreadPool(8);
            try {
                List<Future<Long>> results = new ArrayList<>();
                for (int t = 0; t < 8; t++) {
                    int thread = t;
                    Callable<Long> work = () -> {
                        long total = 0;
                        for (int i = 0; i < 40; i++) {
                            total += reader.count(Filter.json("{\"country\": \"ZA\"}"));
                            try (RowStream stream = reader.query(new Query().filter("{\"id\": " + (thread * 40 + i) + "}"))) {
                                List<Object> rows = ConformanceTest.canonical(table, stream);
                                assertEquals(String.valueOf(thread * 40 + i), Json.object(rows.get(0)).get("id"));
                            }
                            assertEquals(500, reader.describe().tables().get(0).rowCount());
                        }
                        return total;
                    };
                    results.add(threads.submit(work));
                }
                for (Future<Long> result : results) {
                    assertEquals(40 * southAfricans, result.get());
                }
            } finally {
                threads.shutdownNow();
            }
        }
    }

    @Test
    void closingWaitsForCallsUnderWay() throws Exception {
        JazminReader reader = Jazmin.open(FIXTURES.resolve("js-plain.jzm"));
        ExecutorService threads = Executors.newFixedThreadPool(4);
        try {
            List<Future<Integer>> results = new ArrayList<>();
            for (int t = 0; t < 4; t++) {
                results.add(threads.submit(() -> {
                    int done = 0;
                    try {
                        while (true) {
                            reader.verify();
                            done++;
                        }
                    } catch (IllegalStateException closed) {
                        return done; // the only way out: the reader was closed, between calls
                    }
                }));
            }
            Thread.sleep(100);
            reader.close();
            for (Future<Integer> result : results) {
                assertTrue(result.get() >= 0);
            }
        } finally {
            threads.shutdownNow();
        }
    }

    @Test
    void everyRefusalHasItsException() throws IOException {
        Path plain = FIXTURES.resolve("js-plain.jzm");
        // The C library reads the file itself: a file that is not there is an IOException with its message.
        IOException missing = assertThrows(IOException.class, () -> Jazmin.open(FIXTURES.resolve("nobody.jzm")));
        assertTrue(missing.getMessage() != null && !missing.getMessage().isEmpty());
        assertThrows(JazminFormatException.class, () -> Jazmin.open("not a JAZMIN file".getBytes(StandardCharsets.UTF_8)));
        assertThrows(JazminFormatException.class, () -> Jazmin.open(new byte[0]));
        assertThrows(JazminFormatException.class, () -> {
            try (JazminReader damaged = Jazmin.open(FIXTURES.resolve("damaged").resolve("catalog-bytes.jzm"))) {
                damaged.verify();
            }
        });
        JazminKeyException noKey = assertThrows(JazminKeyException.class, () -> Jazmin.open(FIXTURES.resolve("js-key.jzm")));
        assertEquals(JazminKeyException.class, noKey.getClass());
        Path shared = FIXTURES.resolve("js-access.jzm");
        JazminException online = assertThrows(JazminUnlockRequiredException.class, () -> Jazmin.open(shared, with("carol")));
        assertTrue(online instanceof JazminKeyException);
        assertThrows(JazminAccessExpiredException.class, () -> Jazmin.open(shared, with("erin").now(Instant.parse("2099-01-01T00:00:00.001Z"))));
        try (JazminReader erin = Jazmin.open(shared, with("erin").now(Instant.parse("2099-01-01T00:00:00Z")))) {
            assertTrue(erin.count() >= 0);
        }
        try (JazminReader bob = Jazmin.open(FIXTURES.resolve("js-locks-access.jzm"), with("bob"))) {
            assertThrows(JazminFileLockedException.class, () -> bob.readFile("contracts/za.txt"));
            Lock lock = bob.locks().stream().filter(one -> !one.unlocked() && one.kind().equals("password")).findFirst().orElseThrow();
            assertThrows(JazminKeyException.class, () -> bob.unlock(lock.id(), "not the password", null));
            // What a lock needs and was not given is the caller's mistake.
            assertThrows(JazminValidationException.class, () -> bob.unlock(lock.id(), null, null));
            assertThrows(JazminValidationException.class, () -> bob.unlock("nobody", "x", null));
        }
        try (JazminReader reader = Jazmin.open(plain)) {
            // The exception carries what the C library said.
            String said = assertThrows(JazminValidationException.class, () -> reader.count("nobody", null)).getMessage();
            assertTrue(said != null && said.contains("nobody"), said);
            assertThrows(JazminValidationException.class, () -> reader.query(new Query().select("nobody")));
            // A select names a column once (spec 9.5): twice is refused, as rows and as CSV, masked columns as one or not.
            Query twice = new Query().select("id", "name", "id");
            String words = "Column 'id' is in select more than once";
            assertEquals(words, assertThrows(JazminValidationException.class, () -> reader.query(twice)).getMessage());
            assertEquals(words, assertThrows(JazminValidationException.class,
                    () -> reader.query(new Query().select("id", "name", "id").maskedAsOne())).getMessage());
            assertEquals(words, assertThrows(JazminValidationException.class, () -> reader.exportCsv(twice)).getMessage());
            assertEquals(words, assertThrows(JazminValidationException.class,
                    () -> reader.exportCsv(twice, new CsvOptions().maskedAsStored())).getMessage());
            assertThrows(JazminValidationException.class, () -> reader.count(Filter.json("{\"nobody\": 1}")));
            assertThrows(JazminValidationException.class, () -> reader.exportSaved("nobody"));
            assertThrows(JazminValidationException.class, () -> reader.describeJson("nothing"));
            assertThrows(JazminValidationException.class, () -> reader.checkLinks(-1));
        }
        // Every one is a JazminException, and that is not an IOException.
        for (Class<?> kind : List.of(JazminFormatException.class, JazminKeyException.class, JazminUnlockRequiredException.class,
                JazminAccessExpiredException.class, JazminFileLockedException.class, JazminValidationException.class, JazminUnsupportedException.class)) {
            assertTrue(JazminException.class.isAssignableFrom(kind), kind.getName());
        }
        assertTrue(RuntimeException.class.isAssignableFrom(JazminException.class));
    }

    @Test
    void textThatIsNotJsonIsRefusedBeforeTheLibraryIsAsked() throws IOException {
        for (String wrong : List.of("", "{", "{\"a\": 1} x", "[1]", "\"text\"", "{\"a\": 1}, \"limit\": 1", "{'a': 1}", "{\"a\": 01}", "nul")) {
            assertThrows(JazminValidationException.class, () -> Filter.json(wrong), wrong);
            assertThrows(JazminValidationException.class, () -> new Query().filter(wrong), wrong);
            assertThrows(JazminValidationException.class, () -> new ExportOptions().filter(wrong), wrong);
        }
        assertThrows(NullPointerException.class, () -> Filter.json(null));
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-plain.jzm"))) {
            assertThrows(JazminValidationException.class, () -> reader.export("[]"));
            assertThrows(JazminValidationException.class, () -> reader.export("{\"$rows\": \"id\"} {}"));
            // A query's members are written by the library: text in a name or a value cannot add one.
            String odd = "a\"], \"limit\": 1, \"x\": [\"";
            assertThrows(JazminValidationException.class, () -> reader.query(new Query().select(odd)));
            assertEquals("{\"filter\":{\"id\": 1},\"select\":[\"a\\\"b\",\"c\\\\\"],\"offset\":2,\"limit\":3,\"reverse\":true}",
                    new Query().filter("{\"id\": 1}").select("a\"b", "c\\").offset(2).limit(3).reverse(true).json());
            assertNull(new Query().json());
            assertNull(new ExportOptions().json());
            assertEquals("{\"format\":\"xml\",\"root\":\"r\"}", new ExportOptions().xml().pretty(true).root("r").json());
        }
    }

    @Test
    void noMessageRepeatsAKeyAPasswordOrAToken() throws IOException {
        String secretKey = key("key");
        String password = "a password nobody else has 7731";
        String token = "jzu1-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        List<String> said = new ArrayList<>();
        OpenOptions options = OpenOptions.key(secretKey).withPassword(password).unlockToken(token).withoutAccessState();
        said.add(options.toString());
        said.add(new PublisherOptions().key(secretKey).password(password).toString());
        said.add(new OpenOptions().accessState(Path.of("state")).now(Instant.EPOCH).json());
        for (Path file : List.of(FIXTURES.resolve("js-plain.jzm"), FIXTURES.resolve("js-access.jzm"), FIXTURES.resolve("js-password.jzm"))) {
            for (OpenOptions tried : List.of(options, OpenOptions.key(key("bob") + "x"), OpenOptions.password(password), OpenOptions.key("jzk1-" + password),
                    with("carol").unlockToken(token))) {
                try (JazminReader reader = Jazmin.open(file, tried)) {
                    try {
                        reader.unlock("nobody", password, token);
                    } catch (JazminException refused) {
                        said.add(refused.toString());
                    }
                } catch (JazminException | IOException refused) {
                    said.add(refused.toString());
                }
            }
        }
        assertTrue(said.size() > 8, said.toString());
        for (String text : said) {
            for (String secret : List.of(secretKey, password, token, key("bob"), key("carol"))) {
                assertFalse(text.contains(secret), text);
            }
        }
        assertEquals("OpenOptions[key=given, password=given, unlockToken=given, now=null, accessState=none]", options.toString());
        assertEquals("{\"now\":0,\"accessState\":\"state\"}", new OpenOptions().accessState(Path.of("state")).now(Instant.EPOCH).json());
        assertNull(new OpenOptions().json());
        assertEquals("{\"accessState\":false}", new OpenOptions().accessState(Path.of("state")).withoutAccessState().json());
        assertEquals("{\"accessState\":\"state\"}", new OpenOptions().withoutAccessState().accessState(Path.of("state")).json());
    }

    @Test
    void whoPublishedAFile() throws IOException {
        Path folder = FIXTURES.resolve("publisher");
        PublisherResult none = Jazmin.verifyPublisher(FIXTURES.resolve("js-plain.jzm"));
        assertEquals("none", none.status());
        assertFalse(none.certified());
        assertEquals(Map.of(), none.publisher());
        PublisherResult changed = Jazmin.verifyPublisher(folder.resolve("changed-byte.jzm"), new PublisherOptions());
        assertEquals("changed", changed.status());
        assertEquals("digest", changed.reason());
        assertEquals("changed", changed.json().get("status"));
        assertThrows(IOException.class, () -> Jazmin.verifyPublisher(folder.resolve("nobody.jzm")));
        assertNull(new PublisherOptions().key("k").password("p").json());
        assertEquals("{\"revocationList\":\"L\",\"statusAnswer\":{\"answer\":\"A\",\"nonce\":\"N\"}}",
                new PublisherOptions().revocationList("L").statusAnswer("A", "N").json());
    }

    @Test
    void theLittleJsonReaderAndWriter() {
        Object read = Json.parse(" {\"a\": [1, -2.5, 1e3, 12345678901234567890, true, false, null, \"t\\u00e9\\n\\\"\\ud83d\\ude00\"], \"b\": {}, \"c\": []} ");
        Map<String, Object> object = Json.object(read);
        List<Object> list = Json.list(object.get("a"));
        assertEquals(1L, list.get(0));
        assertEquals(-2.5, list.get(1));
        assertEquals(1000.0, list.get(2));
        assertEquals(new java.math.BigInteger("12345678901234567890"), list.get(3));
        assertEquals(Boolean.TRUE, list.get(4));
        assertNull(list.get(6));
        assertEquals("t\u00e9\n\"\ud83d\ude00", list.get(7));
        assertEquals("{\"a\":[1,-2.5,1000.0,12345678901234567890,true,false,null,\"t\u00e9\\n\\\"\ud83d\ude00\"],\"b\":{},\"c\":[]}", Json.write(read));
        assertEquals(read, Json.parse(Json.write(read)));
        assertEquals("\"\\u0001\\t\\\\\"", Json.write("\u0001\t\\"));
        assertEquals("[1000,12.50,7,8]", Json.write(List.of(new java.math.BigDecimal("1E+3"), new java.math.BigDecimal("12.50"), (short) 7, (byte) 8)));
        assertEquals(Long.MIN_VALUE, Json.parse("-9223372036854775808"));
        assertEquals(Long.MAX_VALUE, Json.parse("9223372036854775807"));
        for (String wrong : List.of("", " ", "{\"a\"}", "[1,]", "{,}", "tru", "1.", "-", "\"a", "\"\\x\"", "\"\t\"", "01", "[1] 2", "{\"a\":1,}", "+1", ".5", "\"\\u12g4\"")) {
            assertThrows(IllegalArgumentException.class, () -> Json.parse(wrong), wrong);
        }
        assertThrows(IllegalArgumentException.class, () -> Json.write(Double.NaN));
        assertThrows(IllegalArgumentException.class, () -> Json.parse("[".repeat(600) + "]".repeat(600)));
    }

    @Test
    void aReaderFollowsItsFileToNewVersions(@TempDir Path folder) throws IOException {
        Path path = folder.resolve("f.jzm");
        Files.copy(FIXTURES.resolve("js-plain.jzm"), path);
        try (JazminReader reader = Jazmin.open(path)) {
            // Nothing has touched the file since it was opened.
            assertFalse(reader.changed());
            assertSame(reader, reader.refresh());

            // A new version, with a new file id, put in the file's place: the same bytes a copy or a restore writes.
            // Files.write truncates the file in place (it does not unlink it), so the open reader keeps reading on.
            Files.write(path, Files.readAllBytes(FIXTURES.resolve("js-appended.jzm")));
            assertTrue(reader.changed());
            try (JazminReader latest = reader.refresh()) {
                assertNotSame(reader, latest);
                assertTrue(latest.count() > 0);
            }
            // The old reader still reads its own version, and the check is idempotent.
            assertTrue(reader.changed());
        }

        // A reader opened from bytes has no path: both refuse it with a validation error.
        try (JazminReader bytes = Jazmin.open(Files.readAllBytes(path))) {
            assertThrows(JazminValidationException.class, bytes::changed);
            assertThrows(JazminValidationException.class, bytes::refresh);
        }
    }
}
