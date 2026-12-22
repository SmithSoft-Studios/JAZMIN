package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/** Writing through the Java library: what the conformance suite's writing levels do not reach, and the classes' own behaviour. */
class WriterTest {
    @TempDir
    Path folder;

    static final List<Object> PEOPLE = columnsJson("[{\"name\": \"id\", \"type\": \"int\", \"nullable\": false}, {\"name\": \"name\", \"type\": \"string\"},"
            + " {\"name\": \"country\", \"type\": \"string\"}, {\"name\": \"card\", \"type\": \"string\"}]");

    static List<Object> columnsJson(String json) {
        return Json.list(Json.parse(json));
    }

    static Map<String, Object> row(Object... namesAndValues) {
        Map<String, Object> row = new LinkedHashMap<>();
        for (int i = 0; i < namesAndValues.length; i += 2) {
            row.put((String) namesAndValues[i], namesAndValues[i + 1]);
        }
        return row;
    }

    static List<Object> people(int from, int count) {
        List<Object> rows = new ArrayList<>();
        for (int id = from; id < from + count; id++) {
            rows.add(row("id", String.valueOf(id), "name", "Person " + id, "country", id % 2 == 0 ? "ZA" : "NA", "card", "4000-0000-0000-" + (1000 + id)));
        }
        return rows;
    }

    static List<ColumnSpec> specs(List<Object> columns) {
        return WriteConformanceTest.columns(columns);
    }

    static List<Object> rows(JazminReader reader, String table, Query query) throws IOException {
        return ConformanceTest.rows(reader, table, query == null ? new Query() : query);
    }

    static List<Object> values(List<Object> rows, String column) {
        return rows.stream().map(row -> Json.object(row).get(column)).toList();
    }

    Path written(String name, CreateOptions options, List<Object> columns, List<Object> rows) throws IOException {
        Path path = folder.resolve(name);
        try (JazminWriter writer = Jazmin.create(path, options)) {
            writer.rows(ArrowData.stream(columns, rows));
            writer.finish();
        }
        return path;
    }

    @Test
    void newKeysAndTokens() {
        String key = Jazmin.newKey();
        assertTrue(key.startsWith("jzk1-"), "a file's key");
        assertNotEquals(key, Jazmin.newKey());
        assertTrue(Jazmin.newAccessKey(key).startsWith("jza1-"));
        assertNotEquals(Jazmin.newAccessKey(key), Jazmin.newAccessKey(key));
        assertTrue(Jazmin.newUnlockToken().startsWith("jzu1-"));
        assertTrue(Jazmin.newFileUnlockToken().startsWith("jzf1-"));
        // An access key is made of a file's key: anything else is refused, and the message does not repeat it.
        JazminException refused = assertThrows(JazminException.class, () -> Jazmin.newAccessKey("not a key 7731"));
        assertFalse(refused.getMessage().contains("7731"), refused.getMessage());
        assertThrows(NullPointerException.class, () -> Jazmin.newAccessKey(null));
    }

    @Test
    void aPlainFileWithAKeyAPasswordOrNeither() throws IOException {
        List<Object> rows = people(1, 10);
        Path plain = written("plain.jzm", new CreateOptions().columns(specs(PEOPLE)).metadata(Map.of("title", "People", "version", 3)).level(9).chunkRows(4)
                .chunkBytes(1 << 16).sortedBy("id"), PEOPLE, rows);
        try (JazminReader reader = Jazmin.open(plain)) {
            FileDescription file = reader.describe();
            assertFalse(file.encrypted());
            assertEquals("People", file.metadata().get("title"));
            assertEquals(3L, file.metadata().get("version"));
            assertEquals(List.of("id"), file.tables().get(0).sortedBy());
            assertEquals(rows, rows(reader, null, null));
        }
        String key = Jazmin.newKey();
        Path keyed = written("key.jzm", new CreateOptions().columns(specs(PEOPLE)).key(key).codec("none"), PEOPLE, rows);
        assertThrows(JazminKeyException.class, () -> Jazmin.open(keyed));
        try (JazminReader reader = Jazmin.open(keyed, OpenOptions.key(key))) {
            assertTrue(reader.describe().encrypted());
            assertEquals(10, reader.count());
        }
        Path word = written("password.jzm", new CreateOptions().columns(specs(PEOPLE)).password("correct horse").kdfIterations(1000), PEOPLE, rows);
        assertThrows(JazminKeyException.class, () -> Jazmin.open(word, OpenOptions.password("wrong horse")));
        try (JazminReader reader = Jazmin.open(word, OpenOptions.password("correct horse"))) {
            assertEquals(rows, rows(reader, null, null));
        }
    }

    @Test
    void columnsFromArrowDataAndFromAFileThatWasRead() throws IOException {
        List<Object> columns = columnsJson("[{\"name\": \"id\", \"type\": \"int\"}, {\"name\": \"score\", \"type\": \"float\"}, {\"name\": \"ok\", \"type\": \"bool\"},"
                + " {\"name\": \"at\", \"type\": \"datetime\"}, {\"name\": \"blob\", \"type\": \"binary\"}, {\"name\": \"tags\", \"type\": \"list\", \"item\": {\"type\": \"string\"}},"
                + " {\"name\": \"who\", \"type\": \"object\", \"fields\": [{\"name\": \"name\", \"type\": \"string\"}, {\"name\": \"age\", \"type\": \"int\"}]}]");
        List<Object> rows = List.of(
                row("id", "1", "score", 1.5, "ok", true, "at", "2026-01-02T03:04:05.006Z", "blob", "AAEC", "tags", List.of("a", "b"), "who", row("name", "Zoë", "age", "41")),
                row("id", "2", "score", null, "ok", false, "at", null, "blob", null, "tags", List.of(), "who", null),
                row("id", "3", "score", -0.25, "ok", null, "at", "1999-12-31T23:59:59.999Z", "blob", "", "tags", null, "who", row("name", null, "age", "7")));
        byte[] stream = ArrowData.stream(columns, rows);
        // The columns the library makes for the Arrow data are those the rows were made from.
        List<ColumnSpec> made = Jazmin.arrowColumns(stream);
        assertEquals(List.of("id", "score", "ok", "at", "blob", "tags", "who"), made.stream().map(ColumnSpec::name).toList());
        assertEquals(List.of("int", "float", "bool", "datetime", "binary", "list", "object"), made.stream().map(ColumnSpec::type).toList());
        assertThrows(JazminException.class, () -> Jazmin.arrowColumns("not Arrow data at all".getBytes(StandardCharsets.UTF_8)));
        made.get(0).description("Row number").index("sorted");
        Path path = folder.resolve("arrow.jzm");
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(made))) {
            writer.rows(new ByteArrayInputStream(stream)).finish();
        }
        Table table;
        try (JazminReader reader = Jazmin.open(path)) {
            table = reader.describe().tables().get(0);
            assertEquals("Row number", table.column("id").description());
            assertEquals(List.of(new Index("id", "sorted")), table.indexes());
            assertEquals(rows, rows(reader, null, null));
        }
        // A table like one that was read: its columns, and its rows as the stream the reader gives.
        Path copy = folder.resolve("copy.jzm");
        try (JazminReader reader = Jazmin.open(path); RowStream all = reader.query();
                JazminWriter writer = Jazmin.create(copy, new CreateOptions().columns(table.columns().stream().map(ColumnSpec::from).toList()))) {
            Written done = writer.rows(all).finish();
            assertEquals(3, done.table("").rowCount());
            assertEquals(3, done.table("").inserted());
            assertNull(done.table("nobody"));
        }
        try (JazminReader reader = Jazmin.open(copy)) {
            assertEquals(rows, rows(reader, null, null));
            assertEquals("Row number", reader.describe().tables().get(0).column("id").description());
        }
    }

    @Test
    void severalTablesWithALinkAndSortOrders() throws IOException {
        List<Object> countries = columnsJson("[{\"name\": \"code\", \"type\": \"string\", \"nullable\": false}, {\"name\": \"name\", \"type\": \"string\"}]");
        Path path = folder.resolve("tables.jzm");
        Map<String, Object> link = row("name", "lives in", "from", row("table", "people", "columns", List.of("country")), "to",
                row("table", "countries", "columns", List.of("code")));
        CreateOptions options = new CreateOptions()
                .tables(TableSpec.of("people", specs(PEOPLE)).sortedBy("id"),
                        TableSpec.of("countries", specs(countries)).sort(new SortKey("name", true, false)))
                .links(List.of(link));
        try (JazminWriter writer = Jazmin.create(path, options)) {
            writer.rows("people", ArrowData.stream(PEOPLE, people(1, 4)));
            writer.rows("countries", ArrowData.stream(countries, List.of(row("code", "NA", "name", "namibia"), row("code", "ZA", "name", "South Africa"))));
            Written done = writer.finish();
            assertEquals(List.of("people", "countries"), done.tables().stream().map(Written.TableWritten::table).toList());
        }
        try (JazminReader reader = Jazmin.open(path)) {
            FileDescription file = reader.describe();
            assertEquals(List.of(link), file.links());
            assertEquals(List.of(new SortKey("name", true, false)), file.table("countries").sort());
            // A table like one that was read: its name, columns and order.
            assertEquals("{\"name\":\"countries\",\"columns\":[{\"name\":\"code\",\"type\":\"string\",\"nullable\":false},"
                    + "{\"name\":\"name\",\"type\":\"string\",\"nullable\":true}],\"sortedBy\":[{\"column\":\"name\",\"nocase\":true}]}",
                    Json.write(TableSpec.from(file.table("countries")).members()));
            LinkCheck check = reader.checkLinks(5).get(0);
            assertEquals("lives in", check.name());
            assertEquals(4, check.rows());
            assertEquals(0, check.missing());
        }
    }

    @Test
    void locksMasksStoredFilesSettingsAndShapes() throws IOException {
        String token = Jazmin.newFileUnlockToken();
        List<ColumnSpec> columns = new ArrayList<>(specs(PEOPLE));
        columns.set(3, ColumnSpec.of("card", "string").mask(Mask.lock("cards").showLast(4)));
        Path attachment = folder.resolve("note.txt");
        Files.writeString(attachment, "read from disk");
        Path path = folder.resolve("document.jzm");
        // Locks and masks are for a file shared with access keys: its owner key then opens it whole.
        String owner = Jazmin.newKey();
        String holder = Jazmin.newAccessKey(owner);
        CreateOptions options = new CreateOptions().columns(columns).key(owner).grant(Grant.key(holder).allRows().allColumns().allFiles())
                .lock(LockSpec.id("cards").password("open sesame").iterations(1000))
                .lock(LockSpec.id("board").unlockToken(token).keyService("https://keys.example.com"))
                .packageSettings(Map.of("entry", "index.html", "title", "People"))
                .shape(ShapeSpec.of("By country", "{\"$rows\": {\"name\": \"name\", \"country\": \"country\"}}").description("Names by country").makeDefault())
                .shape(ShapeSpec.of("Ids", "{\"$rows\": \"id\"}"));
        String key = options.key;
        try (JazminWriter writer = Jazmin.create(path, options)) {
            writer.rows(ArrowData.stream(PEOPLE, people(1, 4)));
            writer.file(FileSpec.path("index.html").type("text/html").actions(Map.of("save", false)), "<h1>People</h1>".getBytes(StandardCharsets.UTF_8));
            writer.file(FileSpec.path("minutes.txt").type("text/plain").lock("board").pdf(Map.of("format", "A4", "landscape", true)),
                    "secret minutes".getBytes(StandardCharsets.UTF_8));
            writer.file(FileSpec.path("note.txt"), attachment);
            writer.file(FileSpec.path("empty.bin"), new byte[0]);
            // A file that is not on disk is refused, and the writer goes on.
            assertThrows(IOException.class, () -> writer.file(FileSpec.path("gone.txt"), folder.resolve("nobody.txt")));
            writer.finish();
        }
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(key))) {
            assertEquals(List.of("empty.bin", "index.html", "minutes.txt", "note.txt"), reader.files().stream().map(StoredFile::path).sorted().toList());
            StoredFile page = reader.files().stream().filter(file -> file.path().equals("index.html")).findFirst().orElseThrow();
            assertEquals("text/html", page.type());
            assertEquals(Map.of("save", false), page.actions());
            assertEquals("read from disk", new String(reader.readFile("note.txt"), StandardCharsets.UTF_8));
            assertEquals(0, reader.readFile("empty.bin").length);
            assertEquals("index.html", reader.packageSettings().get("entry"));
            assertEquals(List.of("By country", "Ids"), reader.shapes().stream().map(SavedShape::name).toList());
            assertTrue(reader.shapes().get(0).isDefault());
            // A shape like one that was read: to keep it in another file.
            assertEquals("{\"name\":\"By country\",\"shape\":" + reader.shapes().get(0).shape() + ",\"description\":\"Names by country\",\"default\":true}",
                    Json.write(ShapeSpec.from(reader.shapes().get(0)).members()));
            assertEquals("[1,2,3,4]", reader.exportSaved("Ids"));
        }
        // The locks, for the holder of an access key: one with a password, one with a token.
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(holder).withoutAccessState())) {
            Map<String, Lock> locks = new LinkedHashMap<>();
            reader.locks().forEach(lock -> locks.put(lock.id(), lock));
            assertEquals("password", locks.get("cards").kind());
            assertEquals("online", locks.get("board").kind());
            assertEquals("https://keys.example.com", locks.get("board").keyService());
            assertThrows(JazminFileLockedException.class, () -> reader.readFile("minutes.txt"));
            reader.unlock("board", null, token);
            assertEquals("secret minutes", new String(reader.readFile("minutes.txt"), StandardCharsets.UTF_8));
            // The masked column: what is shown, then the values.
            MaskedColumn masked = reader.maskedColumns().get(0);
            assertEquals("card", masked.column());
            assertEquals("cards", masked.lock().id());
            assertFalse(masked.lock().unlocked());
            reader.unlock("cards", "open sesame", null);
            assertTrue(reader.maskedColumns().get(0).lock().unlocked());
        }
    }

    @Test
    void aGrantSaysWhatItOpens() {
        // Least privilege: a grant that does not say which rows, or which columns, is refused before anything is written.
        Path path = folder.resolve("grants.jzm");
        String owner = Jazmin.newKey();
        String key = Jazmin.newAccessKey(owner);
        for (Grant grant : List.of(Grant.key(key), Grant.key(key).rows("ZA"), Grant.key(key).columns("*"), Grant.key(key).allFiles().label("Bob"),
                Grant.key(key).allRows(), Grant.key(key).allColumns())) {
            JazminValidationException refused = assertThrows(JazminValidationException.class,
                    () -> Jazmin.create(path, new CreateOptions().columns(specs(PEOPLE)).key(owner).partitionBy("country").grant(grant)));
            assertTrue(refused.getMessage().contains("does not say which"), refused.getMessage());
            assertFalse(refused.getMessage().contains(key), refused.getMessage());
            assertThrows(JazminValidationException.class, () -> Jazmin.append(path, new AppendOptions().key(owner).grant(grant)));
            assertThrows(JazminValidationException.class, () -> Jazmin.update(path, new UpdateOptions().key(owner).grant(grant)));
        }
        assertFalse(Files.exists(path));
        assertTrue(assertThrows(JazminValidationException.class, () -> Grant.key(key).label("Bob").allRows().members(new SecretSet())).getMessage()
                .startsWith("A grant (Bob) does not say which columns"));
        assertEquals("{\"key\":\"secret 1\",\"rows\":\"*\",\"columns\":\"*\"}", Json.write(Grant.key(key).allRows().allColumns().members(new SecretSet())));
        assertEquals("{\"key\":\"secret 1\",\"rows\":[\"ZA\"],\"columns\":[\"pay\"]}",
                Json.write(Grant.key(key).allRows().allColumns().rows("ZA").columns("pay").members(new SecretSet())));
        assertEquals("{\"key\":\"secret 1\",\"rows\":\"*\",\"columns\":\"*\"}",
                Json.write(Grant.key(key).rows("ZA").columns("pay").allRows().allColumns().members(new SecretSet())));
        assertEquals("Grant[label=null, rows=all, columns=[pay], expires=null, online=false]", Grant.key(key).allRows().columns("pay").toString());
    }

    @Test
    void whatAMaskShows() {
        assertEquals("{\"lock\":\"l\"}", Json.write(Mask.lock("l").members()));
        assertEquals("{\"lock\":\"l\",\"show\":\"none\"}", Json.write(Mask.lock("l").showNone().members()));
        assertEquals("{\"lock\":\"l\",\"show\":{\"last\":4}}", Json.write(Mask.lock("l").showLast(4).members()));
        assertEquals("{\"lock\":\"l\",\"show\":{\"first\":1,\"last\":2}}", Json.write(Mask.lock("l").showFirst(1).showLast(2).members()));
        assertEquals("{\"lock\":\"l\",\"show\":{\"keepFormat\":true,\"last\":3}}", Json.write(Mask.lock("l").keepFormat().showLast(3).members()));
        assertEquals("{\"lock\":\"l\",\"show\":{\"column\":\"shown\"},\"rows\":{\"country\": \"ZA\"}}",
                Json.write(Mask.lock("l").showColumn("shown").rows(Filter.json("{\"country\": \"ZA\"}")).members()));
        assertThrows(NullPointerException.class, () -> Mask.lock(null));
    }

    @Test
    void appendsWithUpsertsDeletesAndFiles() throws IOException {
        String key = Jazmin.newKey();
        Path path = folder.resolve("grown.jzm");
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(specs(PEOPLE)).key(key))) {
            writer.rows(ArrowData.stream(PEOPLE, people(1, 6)));
            writer.file(FileSpec.path("old.txt"), "old".getBytes(StandardCharsets.UTF_8));
            writer.finish();
        }
        AppendOptions options = new AppendOptions().key(key).keyColumns("id").delete(Filter.json("{\"id\": 2}")).removeFiles("old.txt")
                .metadata(Map.of("edited", true));
        try (JazminWriter writer = Jazmin.append(path, options)) {
            assertTrue(Files.exists(Path.of(path + ".lock")), "the file's lock is held");
            // Another writer of the same file is refused meanwhile.
            assertThrows(Exception.class, () -> Jazmin.append(path, new AppendOptions().key(key)).close());
            writer.rows(ArrowData.stream(PEOPLE, people(7, 2)));
            // By the key column, from bytes and from a stream: a row that is there is replaced, and one that is not is added.
            writer.upsert(ArrowData.stream(PEOPLE, List.of(row("id", "1", "name", "Changed", "country", "ZA", "card", "x"))));
            writer.upsert(new ByteArrayInputStream(ArrowData.stream(PEOPLE, List.of(row("id", "20", "name", "New", "country", "BW", "card", "y")))));
            writer.file(FileSpec.path("new.txt"), "new".getBytes(StandardCharsets.UTF_8));
            Written done = writer.finish();
            Written.TableWritten table = done.tables().get(0);
            assertEquals(8, table.rowCount());
            assertEquals(3, table.inserted());
            assertEquals(1, table.updated());
            assertEquals(1, table.deleted());
            assertEquals(1L, table.json().get("appendCount"));
        }
        assertFalse(Files.exists(Path.of(path + ".lock")), "the lock is given back");
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(key))) {
            assertEquals(8, reader.count());
            assertEquals(0, reader.count(Filter.json("{\"id\": 2}")));
            assertEquals(List.of("Changed"), values(rows(reader, null, new Query().filter("{\"id\": 1}")), "name"));
            assertEquals(List.of("new.txt"), reader.files().stream().map(StoredFile::path).toList());
            assertEquals(true, reader.describe().metadata().get("edited"));
        }
        // An append with no options adds rows to the first table; with a wrong key it is refused and nothing changes.
        byte[] before = Files.readAllBytes(path);
        assertThrows(JazminKeyException.class, () -> Jazmin.append(path, new AppendOptions().key(Jazmin.newKey())));
        assertThrows(JazminKeyException.class, () -> Jazmin.append(path, null));
        assertArrayEquals(before, Files.readAllBytes(path));
    }

    @Test
    void anAppendGivesAColumnANewField() throws IOException {
        List<Object> before = columnsJson("[{\"name\": \"id\", \"type\": \"int\"}, {\"name\": \"who\", \"type\": \"object\", \"fields\": [{\"name\": \"name\", \"type\": \"string\"}]}]");
        List<Object> after = columnsJson("[{\"name\": \"id\", \"type\": \"int\"}, {\"name\": \"who\", \"type\": \"object\", \"fields\": [{\"name\": \"name\", \"type\": \"string\"},"
                + " {\"name\": \"age\", \"type\": \"int\"}]}]");
        Path path = written("fields.jzm", new CreateOptions().columns(specs(before)), before, List.of(row("id", "1", "who", row("name", "Thabo"))));
        try (JazminWriter writer = Jazmin.append(path, new AppendOptions().columns(specs(after).get(1)).keyColumns("id").table(""))) {
            writer.rows(ArrowData.stream(after, List.of(row("id", "2", "who", row("name", "Zoë", "age", "41")))));
            writer.upsert("", new ByteArrayInputStream(ArrowData.stream(after, List.of(row("id", "3", "who", row("name", "Sipho", "age", "7"))))));
            Written.TableWritten done = writer.finish().tables().get(0);
            assertEquals(3, done.rowCount());
            assertEquals(2, done.inserted());
        }
        try (JazminReader reader = Jazmin.open(path)) {
            assertEquals(List.of(row("id", "1", "who", row("name", "Thabo", "age", null)), row("id", "2", "who", row("name", "Zoë", "age", "41")),
                    row("id", "3", "who", row("name", "Sipho", "age", "7"))), rows(reader, null, null));
        }
    }

    @Test
    void anUpdateChangesRowsTablesAndTheDocument() throws IOException {
        String key = Jazmin.newKey();
        List<Object> notes = columnsJson("[{\"name\": \"id\", \"type\": \"int\"}, {\"name\": \"text\", \"type\": \"string\"}]");
        Path path = folder.resolve("update.jzm");
        String holder = Jazmin.newAccessKey(key);
        CreateOptions create = new CreateOptions().key(key).grant(Grant.key(holder).allRows().allColumns())
                .tables(TableSpec.of("people", specs(PEOPLE)), TableSpec.of("old", specs(notes)), TableSpec.of("notes", specs(notes)))
                .lock(LockSpec.id("cards").password("first")).lock(LockSpec.id("gone").password("x"))
                .shape(ShapeSpec.of("Ids", "{\"$rows\": \"id\"}").table("people")).shape(ShapeSpec.of("Names", "{\"$rows\": \"name\"}").table("people"));
        try (JazminWriter writer = Jazmin.create(path, create)) {
            writer.rows("people", ArrowData.stream(PEOPLE, people(1, 6)));
            writer.rows("notes", ArrowData.stream(notes, List.of(row("id", "1", "text", "a note"))));
            writer.file(FileSpec.path("old.txt"), "old".getBytes(StandardCharsets.UTF_8));
            writer.finish();
        }
        UpdateOptions update = new UpdateOptions().key(key)
                .table("people", new TableChange().delete(Filter.json("{\"id\": 6}")).set(Map.of("country", "BW")).where(Filter.json("{\"id\": {\"lte\": 2}}"))
                        .keyColumns("id").sort(new SortKey("name", false, true)).index("name", "sorted", "trigram").mask("card", Mask.lock("cards").showNone()))
                .addTable(TableSpec.of("extra", specs(notes)))
                .removeTables("old").renameTable("notes", "remarks")
                .removeFiles("old.txt").packageSettings(Map.of("title", "Updated"))
                .addShape(ShapeSpec.of("Countries", "{\"$rows\": \"country\"}").table("people")).removeShapes("Names")
                .lock(LockSpec.id("cards").password("second")).removeLocks("gone").compactIndexes(true).metadata(Map.of("updated", 1));
        try (JazminWriter writer = Jazmin.update(path, update)) {
            writer.upsert("people", new ByteArrayInputStream(ArrowData.stream(PEOPLE, List.of(row("id", "3", "name", "Person 30", "country", "ZA", "card", "c")))));
            writer.rows("people", ArrowData.stream(PEOPLE, people(10, 1)));
            writer.rows("extra", ArrowData.stream(notes, List.of(row("id", "9", "text", "added"))));
            Written done = writer.finish();
            assertEquals(List.of("people", "remarks", "extra"), done.tables().stream().map(Written.TableWritten::table).toList());
            assertEquals(6, done.table("people").rowCount());
            assertEquals(1, done.table("people").deleted());
        }
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(key))) {
            FileDescription file = reader.describe();
            assertEquals(List.of("people", "remarks", "extra"), file.tables().stream().map(Table::name).toList());
            assertEquals(List.of(new SortKey("name", false, true)), file.table("people").sort());
            assertTrue(file.table("people").indexes().contains(new Index("name", "trigram")));
            assertEquals(1L, file.metadata().get("updated"));
            assertEquals(2, reader.count("people", Filter.json("{\"country\": \"BW\"}")));
            assertEquals(1, reader.count("people", Filter.json("{\"name\": \"Person 30\"}")));
            assertEquals(1, reader.count("remarks", null));
            assertEquals(List.of(), reader.files());
            assertEquals("Updated", reader.packageSettings().get("title"));
            assertEquals(List.of("Countries", "Ids"), reader.shapes().stream().map(SavedShape::name).sorted().toList());
            assertEquals(List.of("cards"), reader.locks().stream().map(Lock::id).toList());
            assertEquals("card", reader.maskedColumns().get(0).column());
        }
        // The lock has its new password: the holder of an access key opens it with that one only.
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(holder).withoutAccessState())) {
            assertFalse(reader.maskedColumns().get(0).lock().unlocked());
            assertThrows(JazminKeyException.class, () -> reader.unlock("cards", "first", null));
            reader.unlock("cards", "second", null);
            assertTrue(reader.maskedColumns().get(0).lock().unlocked());
        }
        // The mask taken away again, and the file written again as it is.
        try (JazminWriter writer = Jazmin.update(path, new UpdateOptions().key(key).table("people", new TableChange().unmask("card")))) {
            writer.finish();
        }
        try (JazminWriter writer = Jazmin.update(path, new UpdateOptions().key(key))) {
            assertEquals(6, writer.finish().table("people").rowCount());
        }
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(key))) {
            assertEquals(List.of(), reader.maskedColumns());
        }
    }

    @Test
    void aSharedFileItsGrantsAndAChangeFile() throws IOException {
        String owner = Jazmin.newKey();
        String bob = Jazmin.newAccessKey(owner);
        String carol = Jazmin.newAccessKey(owner);
        String token = Jazmin.newUnlockToken();
        Path path = folder.resolve("shared.jzm");
        CreateOptions create = new CreateOptions().columns(specs(PEOPLE)).key(owner).partitionBy("country").columnGroup("pay", "card").regroup(true)
                .grant(Grant.key(bob).rows("ZA").columns("*").label("Bob").editColumns("name").editAdd(false).editDelete(false))
                .grant(Grant.key(carol).allRows().allColumns().label("Carol").expires(Instant.parse("2099-01-01T00:00:00Z")).unlockToken(token).allFiles())
                .packageSettings(Map.of("edit", Map.of("key", List.of("id"), "columns", List.of("name", "country"), "add", true, "delete", true)));
        try (JazminWriter writer = Jazmin.create(path, create)) {
            writer.rows(ArrowData.stream(PEOPLE, people(1, 6))).finish();
        }
        // Who the file is shared with, for its owner: each grant by its key's id, and no key anywhere in it.
        String bobsId;
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(owner))) {
            FileAccess access = reader.access();
            assertTrue(access.isOwner());
            assertEquals(List.of("Bob", "Carol"), access.grants().stream().map(AccessGrant::label).toList());
            AccessGrant bobs = access.grants().get(0);
            AccessGrant carols = access.grants().get(1);
            bobsId = bobs.keyId();
            assertEquals(16, bobsId.length());
            assertEquals(List.of("ZA"), bobs.rows());
            assertEquals(List.of("*"), bobs.columns());
            assertEquals(new EditLimit(List.of("name"), false, false), bobs.edit());
            assertFalse(bobs.online() || bobs.allFiles() || bobs.editLost() || bobs.editUnreadable());
            assertNull(bobs.expires());
            assertNull(carols.rows());
            assertNull(carols.columns());
            assertTrue(carols.online() && carols.allFiles());
            assertEquals(Instant.parse("2099-01-01T00:00:00Z"), carols.expires());
            assertEquals("country", access.table("").partitionBy());
            assertEquals(List.of("*", "pay"), access.table("").columnGroups());
            assertEquals(List.of("card"), access.table("").groupColumns().get("pay"));
            assertThrows(JazminValidationException.class, () -> access.table("nope"));
            for (String secret : List.of(owner, bob, carol, token)) {
                assertFalse(access.json().contains(secret) || access.toString().contains(secret));
            }
        }
        byte[] change;
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(bob).withoutAccessState())) {
            // What an access key is told of itself: its id as the owner's list has it, and its limit.
            FileAccess mine = reader.access();
            assertFalse(mine.isOwner());
            assertEquals(bobsId, mine.keyId());
            assertEquals(List.of("ZA"), mine.visiblePartitions());
            assertEquals(List.of("*"), mine.table("").visibleColumnGroups());
            assertEquals(new EditLimit(List.of("name"), false, false), mine.edit());
            assertEquals(List.of(), mine.grants());
            assertEquals(3, reader.count());
            assertNull(reader.describe().tables().get(0).column("card"), "bob is not granted the group pay");
            change = reader.writeChanges(new Changes().update(row("id", 2, "name", "Renamed")));
            // What bob's limit does not allow is refused when the change file is made.
            assertThrows(JazminException.class, () -> reader.writeChanges(new Changes().delete(row("id", 2))));
            assertThrows(JazminException.class, () -> reader.writeChanges(new Changes().update(row("id", 2, "country", "NA"))));
        }
        assertThrows(JazminUnlockRequiredException.class, () -> Jazmin.open(path, OpenOptions.key(carol).withoutAccessState()));
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(carol).unlockToken(token).withoutAccessState())) {
            assertEquals(6, reader.count());
        }
        Applied tried = Jazmin.applyChanges(path, change, new ApplyOptions().key(owner).dryRun(true).receivedAt(Instant.parse("2026-12-22T00:00:00Z")));
        assertEquals(1, tried.updated());
        Applied done = Jazmin.applyChanges(path, change, new ApplyOptions().key(owner));
        assertEquals(1, done.updated());
        assertEquals(0, done.added() + done.deleted());
        assertEquals(List.of(), done.conflicts());
        assertEquals(List.of(), done.refused());
        assertEquals(16, done.sender().length());
        assertFalse(done.fileChanged());
        assertThrows(JazminKeyException.class, () -> Jazmin.applyChanges(path, change, new ApplyOptions().key(Jazmin.newKey())));
        assertThrows(JazminException.class, () -> Jazmin.applyChanges(path, new byte[0], new ApplyOptions().key(owner)));
        // The owner revokes bob and grants a new key by an update; carol is given a new grant by an append.
        String dave = Jazmin.newAccessKey(owner);
        try (JazminWriter writer = Jazmin.update(path, new UpdateOptions().key(owner).revoke(bob).grant(Grant.key(dave).rows("NA").allColumns()))) {
            writer.finish();
        }
        String erin = Jazmin.newAccessKey(owner);
        try (JazminWriter writer = Jazmin.append(path, new AppendOptions().key(owner).grant(Grant.key(erin).rows("ZA").allColumns().label("Erin")))) {
            writer.finish();
        }
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(erin).withoutAccessState())) {
            assertEquals(3, reader.count());
        }
        // An append cannot narrow a grant: the key could still read what is added. The message names the key by its id only.
        JazminValidationException narrower = assertThrows(JazminValidationException.class, () -> {
            try (JazminWriter writer = Jazmin.append(path, new AppendOptions().key(owner).grant(Grant.key(carol).rows("ZA").allColumns()))) {
                writer.finish();
            }
        });
        assertFalse(narrower.getMessage().contains(carol), narrower.getMessage());
        // The list shows what was done: bob is gone, dave and erin are there.
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(owner))) {
            List<AccessGrant> grants = reader.access().grants();
            assertEquals(3, grants.size());
            assertTrue(grants.stream().noneMatch(grant -> grant.keyId().equals(bobsId)));
            assertEquals(List.of("NA"), grants.stream().filter(grant -> grant.label() == null).findFirst().orElseThrow().rows());
            assertEquals(List.of("ZA"), grants.stream().filter(grant -> "Erin".equals(grant.label())).findFirst().orElseThrow().rows());
        }
        // A file that is not shared has nothing to say.
        Path plain = folder.resolve("not-shared.jzm");
        try (JazminWriter writer = Jazmin.create(plain, new CreateOptions().columns(specs(PEOPLE)).key(owner))) {
            writer.rows(ArrowData.stream(PEOPLE, people(1, 2))).finish();
        }
        try (JazminReader reader = Jazmin.open(plain, OpenOptions.key(owner))) {
            assertNull(reader.access());
        }
        assertThrows(JazminKeyException.class, () -> Jazmin.open(path, OpenOptions.key(bob).withoutAccessState()));
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(dave).withoutAccessState())) {
            assertEquals(3, reader.count());
        }
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(owner))) {
            assertEquals(List.of("Renamed"), values(rows(reader, null, new Query().filter("{\"id\": 2}")), "name"));
        }
    }

    @Test
    void aChangeFileForAFileWithAKeyOfItsOwn() throws IOException {
        String key = Jazmin.newKey();
        Path path = written("edit.jzm", new CreateOptions().columns(specs(PEOPLE)).key(key)
                .packageSettings(Map.of("edit", Map.of("key", List.of("id"), "columns", List.of("name"), "add", true, "delete", true))), PEOPLE, people(1, 3));
        byte[] change;
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(key))) {
            change = reader.writeChanges(new Changes().update(row("id", 1, "name", "One")).add(row("id", 9, "name", "Nine")).delete(row("id", 3)), OpenOptions.key(key));
        }
        Applied done = Jazmin.applyChanges(path, change, new ApplyOptions().key(key));
        assertEquals(List.of(1L, 1L, 1L), List.of(done.updated(), done.added(), done.deleted()));
        assertNull(done.sender());
        // Applied again: the row is changed already, added already, and gone. Each is held, and overwrite applies what it can.
        Applied again = Jazmin.applyChanges(path, change, new ApplyOptions().key(key));
        assertEquals(0, again.updated() + again.added() + again.deleted());
        assertFalse(again.conflicts().isEmpty());
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(key))) {
            assertEquals(List.of("Nine", "One", "Person 2"), values(rows(reader, null, null), "name").stream().map(String::valueOf).sorted().toList());
        }
    }

    @Test
    void aWriterThatIsClosedGivenUpOrLeftBehind() throws Exception {
        byte[] stream = ArrowData.stream(PEOPLE, people(1, 3));
        Path path = folder.resolve("lifetime.jzm");
        // Given up: nothing is at the path, and nothing beside it.
        JazminWriter given = Jazmin.create(path, new CreateOptions().columns(specs(PEOPLE)));
        given.rows(stream);
        assertFalse(given.isClosed());
        given.close();
        given.close();
        assertTrue(given.isClosed());
        try (java.util.stream.Stream<Path> files = Files.list(folder)) {
            assertEquals(List.of(), files.toList());
        }
        assertEquals("The writer is closed", assertThrows(IllegalStateException.class, () -> given.rows(stream)).getMessage());
        assertThrows(IllegalStateException.class, given::finish);
        assertThrows(IllegalStateException.class, () -> given.file(FileSpec.path("a.txt"), new byte[1]));
        assertThrows(IllegalStateException.class, () -> given.file(FileSpec.path("a.txt"), path));
        // Finished: it takes nothing more, and says so; a file that was at the path stays until another is whole.
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(specs(PEOPLE)))) {
            writer.rows(stream).finish();
            assertThrows(JazminValidationException.class, () -> writer.rows(stream));
            assertThrows(JazminValidationException.class, writer::finish);
        }
        byte[] first = Files.readAllBytes(path);
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(specs(PEOPLE)))) {
            writer.rows(ArrowData.stream(PEOPLE, people(1, 30)));
            assertArrayEquals(first, Files.readAllBytes(path));
        }
        assertArrayEquals(first, Files.readAllBytes(path));
        // Rows that are not Arrow data, and rows for a table the file has not: refused, and the writer takes nothing more.
        try (JazminWriter writer = Jazmin.create(folder.resolve("bad.jzm"), new CreateOptions().columns(specs(PEOPLE)))) {
            assertThrows(JazminException.class, () -> writer.rows("this is not an Arrow stream, not at all".getBytes(StandardCharsets.UTF_8)));
            assertThrows(JazminException.class, () -> writer.rows(stream));
        }
        try (JazminWriter writer = Jazmin.create(folder.resolve("bad.jzm"), new CreateOptions().columns(specs(PEOPLE)))) {
            assertThrows(JazminValidationException.class, () -> writer.rows("nobody", stream));
            writer.rows(null, stream, 0, 0);
            assertThrows(IndexOutOfBoundsException.class, () -> writer.rows(null, stream, 1, stream.length));
            assertThrows(NullPointerException.class, () -> writer.rows((byte[]) null));
        }
        assertFalse(Files.exists(folder.resolve("bad.jzm")));
        // Never closed: Java collects the writers, the cleaner gives them up, and the file's lock is given back.
        for (int i = 0; i < 50; i++) {
            Jazmin.create(folder.resolve("left-" + i + ".jzm"), new CreateOptions().columns(specs(PEOPLE))).rows(stream);
        }
        Jazmin.append(path, new AppendOptions()).rows(stream);
        for (int round = 0; round < 100 && Files.exists(Path.of(path + ".lock")); round++) {
            System.gc();
            Thread.sleep(50);
        }
        assertFalse(Files.exists(Path.of(path + ".lock")), "the lock of a writer that was never closed is given back");
        assertArrayEquals(first, Files.readAllBytes(path));
    }

    @Test
    void optionsThatAreNotRightAreRefused() {
        Path path = folder.resolve("refused.jzm");
        assertThrows(JazminValidationException.class, () -> Jazmin.create(path, new CreateOptions()));
        assertThrows(JazminValidationException.class, () -> Jazmin.create(path, new CreateOptions().columns(ColumnSpec.of("id", "integer"))));
        assertThrows(JazminValidationException.class, () -> Jazmin.create(path, new CreateOptions().columns(ColumnSpec.of("id", "int")).codec("zip")));
        assertThrows(JazminValidationException.class,
                () -> Jazmin.create(path, new CreateOptions().columns(ColumnSpec.of("card", "string").mask(Mask.lock("nobody")))).finish());
        assertThrows(NullPointerException.class, () -> Jazmin.create(path, null));
        assertThrows(NullPointerException.class, () -> Jazmin.create(null, new CreateOptions()));
        assertThrows(NullPointerException.class, () -> ColumnSpec.of("id", null));
        assertThrows(JazminValidationException.class, () -> ShapeSpec.of("s", "[1]"));
        assertThrows(IOException.class, () -> Jazmin.append(folder.resolve("nobody.jzm"), new AppendOptions()));
        assertThrows(IOException.class, () -> Jazmin.update(folder.resolve("nobody.jzm"), null));
        // A value that JSON has not is the caller's mistake, said before the C library is asked.
        assertThrows(IllegalArgumentException.class, () -> Jazmin.create(path, new CreateOptions().columns(ColumnSpec.of("id", "int")).metadata(Map.of("at", Instant.EPOCH))));
        assertFalse(Files.exists(path));
    }

    @Test
    void noSecretIsInTheOptionsJsonOrInAMessage() throws IOException {
        List<String> secrets = List.of("owner-key-7731", "pass-word-7732", "grant-key-7733", "unlock-token-7734", "lock-password-7735", "lock-token-7736",
                "revoked-key-7737");
        Grant grant = Grant.key(secrets.get(2)).allRows().allColumns().unlockToken(secrets.get(3)).label("Bob");
        LockSpec lock = LockSpec.id("board").password(secrets.get(4)).unlockToken(secrets.get(5));
        CreateOptions create = new CreateOptions().columns(specs(PEOPLE)).key(secrets.get(0)).password(secrets.get(1)).grant(grant).lock(lock);
        AppendOptions append = new AppendOptions().key(secrets.get(0)).password(secrets.get(1)).grant(grant);
        UpdateOptions update = new UpdateOptions().key(secrets.get(0)).password(secrets.get(1)).grant(grant).lock(lock).revoke(secrets.get(6));
        ApplyOptions apply = new ApplyOptions().key(secrets.get(0)).password(secrets.get(1)).keyId("0123456789abcdef");
        List<String> said = new ArrayList<>();
        for (WriteOptions<?> options : List.of(create, append, update)) {
            SecretSet named = new SecretSet();
            String json = Json.write(options.members(named));
            assertTrue(json.contains("\"secret 1\""), json);
            said.add(json);
            said.add(options.toString());
        }
        said.add(apply.json());
        said.add(apply.toString());
        said.add(grant.toString());
        said.add(lock.toString());
        // What the C library says of them, when it refuses each call.
        Path path = folder.resolve("secrets.jzm");
        for (WriteOptions<?> options : List.of(create, append, update)) {
            try {
                (options instanceof CreateOptions c ? Jazmin.create(path, c) : options instanceof AppendOptions a ? Jazmin.append(path, a) : Jazmin.update(path, (UpdateOptions) options))
                        .close();
                throw new AssertionError("made with a key and a password at once");
            } catch (JazminException | IOException refused) {
                said.add(refused.toString());
            }
        }
        try {
            Jazmin.applyChanges(written("plain.jzm", new CreateOptions().columns(specs(PEOPLE)), PEOPLE, people(1, 2)), new byte[] {1, 2, 3}, apply);
            throw new AssertionError("applied what is not a change file");
        } catch (JazminException refused) {
            said.add(refused.toString());
        }
        assertEquals(14, said.size());
        for (String text : said) {
            for (String secret : secrets) {
                assertFalse(text.contains(secret), text);
            }
        }
        assertEquals("CreateOptions[key=given, password=given]", create.toString());
        assertEquals("UpdateOptions[key=none, password=none]", new UpdateOptions().toString());
    }
}
