package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * CSV (spec 10.2) through the Java library, against the shared vectors (spec/conformance/csv.json), which hold the
 * JavaScript library's answers: the columns and rows that CSV text gives, what is refused, and the CSV text that
 * files give.
 */
class CsvTest {
    static final Path SPEC = ConformanceTest.SPEC;

    @TempDir
    Path folder;

    static Map<String, Object> vectors() throws IOException {
        return Json.object(ConformanceTest.readJson(SPEC.resolve("conformance").resolve("csv.json")));
    }

    static byte[] utf8(String text) {
        return text.getBytes(StandardCharsets.UTF_8);
    }

    static String text(RowStream csv) throws IOException {
        try (csv) {
            return new String(csv.readAllBytes(), StandardCharsets.UTF_8);
        }
    }

    /** A stream that gives at most {@code cut} bytes at a time, wherever that falls. */
    static InputStream cut(byte[] bytes, int cut) {
        return new ByteArrayInputStream(bytes) {
            @Override
            public synchronized int read(byte[] into, int offset, int length) {
                return super.read(into, offset, Math.min(length, cut));
            }
        };
    }

    /**
     * Whether an entry's delimiter cannot be given to this library: its delimiter is a {@code char}, which holds one
     * UTF-16 unit, so one of no character, of several or of a character above U+FFFF is refused by the type.
     */
    static boolean delimiterIsNoChar(Map<String, Object> entry) {
        return entry.containsKey("delimiter") && ((String) entry.get("delimiter")).length() != 1;
    }

    static CsvOptions options(Map<String, Object> entry) {
        CsvOptions options = new CsvOptions();
        if (entry.containsKey("delimiter")) {
            options.delimiter(((String) entry.get("delimiter")).charAt(0));
        }
        if (entry.containsKey("inferTypes")) {
            options.inferTypes(Json.flag(entry.get("inferTypes")));
        }
        return options;
    }

    /**
     * What the library makes of a {@code reads} entry, in the entry's own form: the columns and the rows of the file
     * its text makes, and that file as CSV again; or the error.
     */
    Map<String, Object> answer(Map<String, Object> entry, Path path, int cut) throws IOException {
        // An entry of bytes holds the bytes of a file as hex, which need not be UTF-8.
        byte[] csv = entry.containsKey("hex") ? HexFormat.of().parseHex((String) entry.get("hex")) : utf8((String) entry.get("csv"));
        CsvOptions options = options(entry);
        Map<String, Object> answer = new LinkedHashMap<>();
        long rows;
        try {
            List<ColumnSpec> columns;
            if (((String) entry.get("name")).startsWith("columns given")) {
                columns = new ArrayList<>();
                for (Object each : Json.list(entry.get("columns"))) {
                    Map<String, Object> column = Json.object(each);
                    ColumnSpec spec = ColumnSpec.of((String) column.get("name"), (String) column.get("type"));
                    // With an answer, the entry's columns are the answer's: the ones given are each nullable.
                    columns.add(entry.containsKey("written") ? spec : spec.nullable(Json.flag(column.get("nullable"))));
                }
            } else {
                columns = Jazmin.csvColumns(csv, options);
            }
            try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(columns))) {
                writer.csv(null, cut(csv, cut), options);
                rows = writer.finish().tables().get(0).rowCount();
            }
        } catch (JazminValidationException refused) {
            answer.put("error", refused.getMessage());
            return answer;
        }
        try (JazminReader reader = Jazmin.open(path)) {
            List<Object> columns = new ArrayList<>();
            for (Column column : reader.describe().tables().get(0).columns()) {
                Map<String, Object> one = new LinkedHashMap<>();
                one.put("name", column.name());
                one.put("type", column.type());
                one.put("nullable", column.nullable());
                columns.add(one);
            }
            answer.put("columns", columns);
            answer.put("rows", rows);
            answer.put("written", text(reader.exportCsv()));
        }
        return answer;
    }

    @Test
    void csvTextGivesTheColumnsAndRowsTheOtherLibrariesRead() throws IOException {
        Map<String, Object> vectors = vectors();
        List<Object> reads = new ArrayList<>(Json.list(vectors.get("reads")));
        // The bytes of files: a file is UTF-8 text, and one with bytes that are not is refused, wherever they stand.
        List<Object> bytes = Json.list(vectors.get("bytes"));
        assertTrue(reads.size() >= 161 && bytes.size() >= 109, "the vectors were read");
        assertTrue(bytes.stream().filter(each -> "CSV is not UTF-8 text".equals(Json.object(each).get("error"))).count() >= 94, "the files that are not UTF-8");
        reads.addAll(bytes);
        List<String> differ = new ArrayList<>();
        int byTheType = 0;
        for (int n = 0; n < reads.size(); n++) {
            Map<String, Object> entry = Json.object(reads.get(n));
            if (delimiterIsNoChar(entry)) {
                byTheType++;
                continue;
            }
            Map<String, Object> expected = new LinkedHashMap<>();
            if (entry.containsKey("error")) {
                expected.put("error", entry.get("error"));
            } else {
                expected.put("columns", entry.get("columns"));
                expected.put("rows", Json.whole(entry.get("rows")));
                expected.put("written", entry.get("written"));
            }
            for (int cut : new int[] {1 << 20, new int[] {1, 2, 3, 7}[n % 4]}) { // whole, and cut small in turn
                Path path = folder.resolve("read-" + n + "-" + cut + ".jzm");
                Map<String, Object> answer = answer(entry, path, cut);
                if (!expected.equals(answer)) {
                    differ.add(entry.get("name") + " (" + cut + " bytes at a time): " + answer + ", expected " + expected);
                }
                assertEquals(!answer.containsKey("error"), Files.exists(path), "a file is left only of text that was read: " + entry.get("name"));
            }
        }
        assertEquals(List.of(), differ);
        assertTrue(byTheType >= 4, byTheType + " delimiters that are not one char");
    }

    @Test
    void filesGiveTheCsvTextTheOtherLibrariesWrite() throws IOException {
        List<Object> writes = Json.list(vectors().get("writes"));
        assertTrue(writes.size() >= 29, "the vectors were read");
        // What is wrong with a limit or an offset, the C library says in its own words, which name the JSON member it
        // was given in. The vectors have the JavaScript library's words, which a library may use but need not.
        Map<String, String> ownWords = Map.of(
                "limit must be a whole number that is not negative", "query_json: limit is not a whole number from 0",
                "offset must be a whole number that is not negative", "query_json: offset is not a whole number from 0");
        int refused = 0;
        int byTheType = 0;
        for (Object each : writes) {
            Map<String, Object> entry = Json.object(each);
            if (delimiterIsNoChar(entry)) {
                byTheType++;
                continue;
            }
            Query query = new Query().table((String) entry.get("table"));
            if (entry.containsKey("select")) {
                query.select(Json.texts(entry.get("select")));
            }
            if (entry.containsKey("filter")) {
                query.filter(Json.write(entry.get("filter")));
            }
            if (entry.containsKey("offset")) {
                query.offset(Json.whole(entry.get("offset")));
            }
            if (entry.containsKey("limit")) {
                query.limit(Json.whole(entry.get("limit")));
            }
            if (entry.containsKey("reverse")) {
                query.reverse(Json.flag(entry.get("reverse")));
            }
            for (String member : entry.keySet()) {
                assertTrue(List.of("fixture", "table", "select", "filter", "offset", "limit", "reverse", "delimiter", "newline", "csv", "error").contains(member), member);
            }
            // A delimiter or a line end with no meaning, and a negative limit or offset (spec 10.2, 9.6), are refused:
            // where the option is set, or when the text is asked for.
            String csv = null;
            String error = null;
            try (JazminReader reader = Jazmin.open(SPEC.resolve("fixtures").resolve((String) entry.get("fixture")))) {
                CsvOptions options = options(entry);
                if (entry.containsKey("newline")) {
                    options.newline((String) entry.get("newline"));
                }
                csv = text(reader.exportCsv(query, options));
            } catch (JazminValidationException invalid) {
                error = invalid.getMessage();
            }
            String expected = (String) entry.get("error");
            if (expected == null) {
                assertEquals(entry.get("csv"), csv, entry.toString() + (error == null ? "" : ": " + error));
            } else {
                assertEquals(ownWords.getOrDefault(expected, expected), error, entry.toString());
                refused++;
            }
        }
        assertTrue(refused >= 12 && byTheType >= 3, refused + " refused, " + byTheType + " by the type");
    }

    @Test
    void csvComesFromBytesAStreamOrAFileAndIsInsertedUpsertedAndGivenToTheTablesOfAnUpdate() throws IOException {
        Path csvFile = folder.resolve("people.csv");
        Path path = folder.resolve("people.jzm");
        String people = "id;name;score\r\n1;Ann;2.5\r\n2;\"Bo;b\";\r\n3;;-1\r\n";
        Files.writeString(csvFile, people);
        CsvOptions semicolon = new CsvOptions().delimiter(';');

        // The columns, from the bytes and from the file on disk: the same.
        List<ColumnSpec> columns = Jazmin.csvColumns(csvFile, semicolon);
        assertEquals("[{\"name\":\"id\",\"type\":\"int\",\"nullable\":false},{\"name\":\"name\",\"type\":\"string\",\"nullable\":true},"
                + "{\"name\":\"score\",\"type\":\"float\",\"nullable\":true}]", Json.write(ColumnSpec.all(columns)));
        assertEquals(Json.write(ColumnSpec.all(columns)), Json.write(ColumnSpec.all(Jazmin.csvColumns(utf8(people), semicolon))));
        assertEquals("[id string, name string, score string]",
                Jazmin.csvColumns(utf8(people), new CsvOptions().delimiter(';').inferTypes(false)).stream().map(c -> c.name() + " " + c.type()).toList().toString());
        assertEquals("[id;name;score string]", Jazmin.csvColumns(utf8(people)).stream().map(c -> c.name() + " " + c.type()).toList().toString());

        // A new file from the file on disk, read as a stream; then bytes, each call a whole text with its own header.
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(columns)); InputStream in = Files.newInputStream(csvFile)) {
            writer.csv(null, in, semicolon).csv(utf8("name,id\nDee,4\n")).csv(new ByteArrayInputStream(utf8("id\n5")));
            assertEquals(5, writer.finish().tables().get(0).rowCount());
        }
        try (JazminReader reader = Jazmin.open(path)) {
            assertEquals("id,name,score\n1,Ann,2.5\n2,Bo;b,\n3,,-1\n4,Dee,\n5,,\n", text(reader.exportCsv(null, new CsvOptions().newline("\n"))));
            assertEquals("name|id\r\nDee|4\r\n", text(reader.exportCsv(new Query().select("name", "id").filter("{\"id\": 4}"), new CsvOptions().delimiter('|'))));
        }

        // Text of many pieces, as bytes and as a stream: what the file gives back is the text it was made from.
        StringBuilder many = new StringBuilder("id,note\r\n");
        for (int id = 0; id < 9000; id++) {
            many.append(id).append(id % 3 == 0 ? ",\"said \"\"" + id + "\"\", then\r\nleft\"\r\n" : ",note " + id + " Zo\u00eb\r\n");
        }
        byte[] large = utf8(many.toString());
        assertTrue(large.length > 3 * 64 * 1024, large.length + " bytes");
        for (boolean stream : new boolean[] {false, true}) {
            Path big = folder.resolve("big-" + stream + ".jzm");
            try (JazminWriter writer = Jazmin.create(big, new CreateOptions().columns(Jazmin.csvColumns(large)))) {
                assertEquals(9000, (stream ? writer.csv(new ByteArrayInputStream(large)) : writer.csv(large)).finish().tables().get(0).rowCount());
            }
            try (JazminReader reader = Jazmin.open(big)) {
                assertEquals(many.toString(), text(reader.exportCsv()));
            }
        }

        // An append: rows inserted, and rows upserted by the key column.
        try (JazminWriter writer = Jazmin.append(path, new AppendOptions().keyColumns("id"))) {
            writer.csv(utf8("id,name\n6,Eve\n")).upsertCsv(null, utf8("id,name\n1,Anna\n7,Flo\n"), null);
            Written.TableWritten done = writer.finish().tables().get(0);
            assertEquals(List.of(7L, 2L, 1L), List.of(done.rowCount(), done.inserted(), done.updated()));
        }
        // An update: rows for a table of the file, upserted from a stream, and rows for a table it adds.
        UpdateOptions update = new UpdateOptions().renameTable("", "people").table("", new TableChange().keyColumns("id"))
                .addTable(TableSpec.of("notes", ColumnSpec.of("n", "int"), ColumnSpec.of("note", "string")));
        try (JazminWriter writer = Jazmin.update(path, update)) {
            writer.upsertCsv("", cut(utf8("id,score\n2,9.5\n"), 3), null).csv("notes", utf8("n\tnote\n1\t\"a\tb\"\n"), new CsvOptions().delimiter('\t'));
            assertEquals(1, writer.finish().table("notes").rowCount());
        }
        try (JazminReader reader = Jazmin.open(path)) {
            // A row that is upserted takes the place of the whole row: a column its text leaves out is null.
            Query two = new Query().table("people").filter("{\"id\": {\"in\": [1, 2]}}").select("name", "score", "id");
            assertEquals(List.of(",9.5,2", "Anna,,1", "name,score,id"), text(reader.exportCsv(two, new CsvOptions().newline("\n"))).lines().sorted().toList());
            assertEquals("n,note\r\n1,a\tb\r\n", text(reader.exportCsv(new Query().table("notes"))));
            assertEquals("n\tnote\r\n1\t\"a\tb\"\r\n", text(reader.exportCsv(new Query().table("notes"), new CsvOptions().delimiter('\t'))));
        }
    }

    @Test
    void whatIsWrongWithCsvIsRefusedByItsLineAndNoFileIsLeft() throws IOException {
        Path path = folder.resolve("refused.jzm");
        CreateOptions create = new CreateOptions().columns(ColumnSpec.of("id", "int"), ColumnSpec.of("name", "string").nullable(true));
        Map<String, String> refused = new LinkedHashMap<>();
        refused.put("id,name\n1,Ann\nx,Bob\n", "CSV line 3, column 'id': not a whole number that an int holds");
        refused.put("id,other\n1,Ann\n", "CSV column 'other' is not one of the columns given");
        refused.put("id,name,id\n1,Ann,2\n", "CSV column 'id' is in the header more than once");
        refused.put("id,name\n1,Ann,9\n", "CSV line 2 has more fields than the header");
        refused.put("id,name\n1,\"Ann\n", "CSV ends inside a quoted field");
        refused.put("", "CSV has no header row");
        for (Map.Entry<String, String> each : refused.entrySet()) {
            for (boolean stream : new boolean[] {false, true}) {
                try (JazminWriter writer = Jazmin.create(path, create)) {
                    byte[] csv = utf8(each.getKey());
                    JazminValidationException error = assertThrows(JazminValidationException.class, () -> {
                        if (stream) {
                            writer.csv(cut(csv, 5));
                        } else {
                            writer.csv(csv);
                        }
                    }, each.getKey());
                    assertEquals(each.getValue(), error.getMessage());
                }
                assertFalse(Files.exists(path), "nothing is left of a file that was given up");
            }
        }
        // A stream that fails leaves the text not ended: the file is not finished with what came of it.
        try (JazminWriter writer = Jazmin.create(path, create)) {
            InputStream failing = new InputStream() {
                private int given;

                @Override
                public int read() throws IOException {
                    if (given >= 12) {
                        throw new IOException("the disk went away");
                    }
                    return "id,name\n1,Ann\n".charAt(given++);
                }
            };
            assertEquals("the disk went away", assertThrows(IOException.class, () -> writer.csv(failing)).getMessage());
            assertTrue(assertThrows(JazminValidationException.class, writer::finish).getMessage().startsWith("The CSV text was not ended"));
        }
        assertFalse(Files.exists(path));
        // Options that are not right, and what may not be null.
        assertEquals("The CSV delimiter can't be a quote or a line end",
                assertThrows(JazminValidationException.class, () -> Jazmin.csvColumns(utf8("a\n1\n"), new CsvOptions().delimiter('"'))).getMessage());
        // Bytes that are not UTF-8 are refused when the columns are worked out, in any field.
        byte[] other = "name\nZo\u00eb\n".getBytes(java.nio.charset.StandardCharsets.ISO_8859_1);
        assertEquals("CSV is not UTF-8 text", assertThrows(JazminValidationException.class, () -> Jazmin.csvColumns(other)).getMessage());
        assertEquals("CSV is not UTF-8 text",
                assertThrows(JazminValidationException.class, () -> Jazmin.csvColumns(Files.write(folder.resolve("latin1.csv"), other))).getMessage());
        assertThrows(JazminValidationException.class, () -> new CsvOptions().delimiter('\ud83d'));
        assertThrows(JazminValidationException.class, () -> new CsvOptions().newline("|"));
        assertThrows(NullPointerException.class, () -> Jazmin.csvColumns((byte[]) null));
        assertThrows(NullPointerException.class, () -> Jazmin.csvColumns((Path) null));
        assertThrows(IOException.class, () -> Jazmin.csvColumns(folder.resolve("none.csv")));
        try (JazminReader reader = Jazmin.open(SPEC.resolve("fixtures").resolve("js-plain.jzm"))) {
            assertEquals("Unknown column 'nothing'", assertThrows(JazminValidationException.class, () -> reader.exportCsv(new Query().select("nothing"))).getMessage());
        }
    }

    @Test
    void theOptionsAreTheJsonTheCHeaderSays() {
        CsvOptions all = new CsvOptions().delimiter(';').inferTypes(false).newline("\n").revealMasked("card", "iban");
        assertEquals("{\"delimiter\":\";\",\"inferTypes\":false}", all.columnsJson());
        assertEquals("{\"delimiter\":\";\"}", all.writerJson());
        assertEquals("{\"delimiter\":\";\",\"newline\":\"\\n\",\"reveal\":[\"card\",\"iban\"]}", all.exportJson());
        assertEquals("{\"masked\":\"raw\"}", new CsvOptions().maskedAsStored().exportJson());
        assertEquals("{\"reveal\":false}", new CsvOptions().revealMasked(false).exportJson());
        assertEquals("{\"delimiter\":\"\\t\"}", new CsvOptions().delimiter('\t').columnsJson());
        CsvOptions none = new CsvOptions();
        assertEquals(List.of("null", "null", "null"), List.of(String.valueOf(none.columnsJson()), String.valueOf(none.writerJson()), String.valueOf(none.exportJson())));
        assertThrows(JazminValidationException.class, () -> new CsvOptions().maskedAsStored().revealMasked(true).exportJson());
    }

    @Test
    void aMaskedColumnIsOneColumnInCsvWithItsValuesOnceItsLockIsOpen() throws IOException {
        Path path = folder.resolve("masked.jzm");
        String owner = Jazmin.newKey();
        String alice = Jazmin.newAccessKey(owner);
        CreateOptions create = new CreateOptions().key(owner)
                .columns(ColumnSpec.of("id", "int"), ColumnSpec.of("card", "string").mask(Mask.lock("cards").showLast(4)))
                .grant(Grant.key(alice).allRows().columns("*", "mask.card")).lock(LockSpec.id("cards").password("open sesame").iterations(1000));
        try (JazminWriter writer = Jazmin.create(path, create)) {
            writer.csv(utf8("id,card\n1,4111111111111111\n")).finish();
        }
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(alice))) {
            String shut = text(reader.exportCsv());
            assertEquals("id,card\r\n1,\u2022\u2022\u2022\u20221111\r\n", shut);
            reader.unlock("cards", "open sesame", null);
            assertEquals("id,card\r\n1,4111111111111111\r\n", text(reader.exportCsv()));
            assertEquals(shut, text(reader.exportCsv(null, new CsvOptions().revealMasked(false))));
            assertEquals("id,card\r\n1,4111111111111111\r\n", text(reader.exportCsv(null, new CsvOptions().revealMasked("card"))));
            assertTrue(text(reader.exportCsv(null, new CsvOptions().maskedAsStored())).lines().findFirst().orElseThrow().split(",").length > 2);
        }
    }

    /** The names and types of an Arrow stream's columns, and its rows as the suite writes them. */
    private static String seen(JazminReader reader, Query query) throws IOException {
        byte[] whole;
        try (RowStream stream = reader.query(query)) {
            whole = stream.readAllBytes();
        }
        List<String> columns = Jazmin.arrowColumns(whole).stream().map(column -> column.name() + ":" + column.type()).toList();
        return columns + " " + Json.write(ConformanceTest.canonical(ConformanceTest.columnsOf(reader, null, whole), new ByteArrayInputStream(whole)));
    }

    @Test
    void aMaskedColumnIsOneColumnOfAnArrowStreamWhenTheQueryAsksForIt() throws IOException {
        Path path = folder.resolve("masked-arrow.jzm");
        String owner = Jazmin.newKey();
        String alice = Jazmin.newAccessKey(owner);
        CreateOptions create = new CreateOptions().key(owner)
                .columns(ColumnSpec.of("id", "int"), ColumnSpec.of("card", "string").mask(Mask.lock("cards").showLast(4)))
                .grant(Grant.key(alice).allRows().columns("*", "mask.card")).lock(LockSpec.id("cards").password("open sesame").iterations(1000));
        try (JazminWriter writer = Jazmin.create(path, create)) {
            writer.csv(utf8("id,card\n1,4111111111111111\n2,5500005555555559\n")).finish();
        }
        String dots = "\u2022\u2022\u2022\u2022";
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(alice))) {
            // Nothing asked: the columns as the file stores them, as before.
            String stored = seen(reader, new Query());
            assertEquals("[id:int, card_shown:string] [{\"id\":\"1\",\"card_shown\":\"" + dots + "1111\"},{\"id\":\"2\",\"card_shown\":\"" + dots + "5559\"}]", stored);
            // Asked for: one column, with what the mask shows while the lock is shut.
            String shut = seen(reader, new Query().maskedAsOne());
            assertEquals("[id:int, card:string] [{\"id\":\"1\",\"card\":\"" + dots + "1111\"},{\"id\":\"2\",\"card\":\"" + dots + "5559\"}]", shut);
            assertEquals(shut, seen(reader, new Query().maskedAsOne().revealMasked(true)));
            // select names the view's columns; a filter names the columns as stored.
            assertEquals("[card:string, id:int] [{\"card\":\"" + dots + "5559\",\"id\":\"2\"}]",
                    seen(reader, new Query().maskedAsOne().select("card", "id").filter("{\"card_shown\": \"" + dots + "5559\"}")));
            assertThrows(JazminValidationException.class, () -> reader.query(new Query().maskedAsOne().select("card_shown")));

            reader.unlock("cards", "open sesame", null);
            String open = seen(reader, new Query().maskedAsOne());
            assertEquals("[id:int, card:string] [{\"id\":\"1\",\"card\":\"4111111111111111\"},{\"id\":\"2\",\"card\":\"5500005555555559\"}]", open);
            assertEquals(open, seen(reader, new Query().maskedAsOne().revealMasked("card")));
            assertEquals(shut, seen(reader, new Query().maskedAsOne().revealMasked(false)));
            assertEquals(shut, seen(reader, new Query().maskedAsOne().revealMasked()));

            // What a query says as JSON, and what is refused before the library is asked.
            assertEquals("{\"limit\":2,\"masked\":\"merge\"}", new Query().maskedAsOne().limit(2).json());
            assertEquals("{\"masked\":\"merge\",\"reveal\":false}", new Query().revealMasked(false).maskedAsOne().json());
            assertEquals("{\"masked\":\"merge\",\"reveal\":[\"card\",\"iban\"]}", new Query().maskedAsOne().revealMasked("card", "iban").json());
            assertEquals("revealMasked is for a query with maskedAsOne()",
                    assertThrows(JazminValidationException.class, () -> reader.query(new Query().revealMasked(true))).getMessage());
            // In CSV the options say it, where one column is what is written unless asked: a query that says it is refused.
            String csv = "For CSV the options say how masked columns are written (CsvOptions.revealMasked, maskedAsStored), not the query";
            assertEquals(csv, assertThrows(JazminValidationException.class, () -> reader.exportCsv(new Query().maskedAsOne())).getMessage());
            assertEquals(csv, assertThrows(JazminValidationException.class, () -> reader.exportCsv(new Query().revealMasked(false), null)).getMessage());
        }
    }
}
