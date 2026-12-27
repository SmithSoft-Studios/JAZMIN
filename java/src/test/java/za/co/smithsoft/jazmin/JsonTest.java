package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.ByteArrayInputStream;
import java.io.IOException;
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
 * JSON (spec 10.1) through the Java library, against the shared vectors (spec/conformance/json.json), which hold the
 * JavaScript library's answers: the columns and rows that JSON gives (an array of objects, JSON Lines, or a single
 * object), and what is refused. The JSON is given as bytes, read whole from a stream, or streamed from a file on disk.
 */
class JsonTest {
    static final Path SPEC = ConformanceTest.SPEC;

    @TempDir
    Path folder;

    static Map<String, Object> vectors() throws IOException {
        return Json.object(ConformanceTest.readJson(SPEC.resolve("conformance").resolve("json.json")));
    }

    static byte[] utf8(String text) {
        return text.getBytes(StandardCharsets.UTF_8);
    }

    static String text(RowStream csv) throws IOException {
        try (csv) {
            return new String(csv.readAllBytes(), StandardCharsets.UTF_8);
        }
    }

    /**
     * What the library makes of a {@code reads} entry, in the entry's own form: the columns and the rows of the file
     * its JSON makes, and that file as CSV; or the error. The JSON is given as bytes, read whole from a stream, or
     * streamed from a file on disk ({@code mode} "bytes", "stream" or "file").
     */
    Map<String, Object> answer(Map<String, Object> entry, Path path, Path source, String mode) throws IOException {
        // An entry of bytes holds the bytes of a file as hex, which need not be UTF-8.
        byte[] json = entry.containsKey("hex") ? HexFormat.of().parseHex((String) entry.get("hex")) : utf8((String) entry.get("json"));
        if (mode.equals("file")) {
            Files.write(source, json);
        }
        Map<String, Object> answer = new LinkedHashMap<>();
        long rows;
        try {
            List<ColumnSpec> columns;
            if (((String) entry.get("name")).startsWith("columns given")) {
                columns = new ArrayList<>();
                for (Object each : Json.list(entry.get("columns"))) {
                    Map<String, Object> column = Json.object(each);
                    // The JSON vectors give each column's nullability, and the answer's columns are the ones given.
                    columns.add(ColumnSpec.of((String) column.get("name"), (String) column.get("type")).nullable(Json.flag(column.get("nullable"))));
                }
            } else {
                columns = mode.equals("file") ? Jazmin.jsonColumns(source) : Jazmin.jsonColumns(json);
            }
            try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(columns))) {
                switch (mode) {
                    case "stream" -> writer.json(new ByteArrayInputStream(json));
                    case "file" -> writer.json(source);
                    default -> writer.json(json);
                }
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
    void jsonGivesTheColumnsAndRowsTheOtherLibrariesRead() throws IOException {
        Map<String, Object> vectors = vectors();
        List<Object> reads = new ArrayList<>(Json.list(vectors.get("reads")));
        // The bytes of files: a file is UTF-8 text, and one with bytes that are not is refused.
        List<Object> bytes = Json.list(vectors.get("bytes"));
        assertTrue(reads.size() >= 17 && bytes.size() >= 184, "the vectors were read");
        assertTrue(bytes.stream().filter(each -> "JSON is not UTF-8 text".equals(Json.object(each).get("error"))).count() >= 150, "the files that are not UTF-8");
        reads.addAll(bytes);
        List<String> differ = new ArrayList<>();
        for (int n = 0; n < reads.size(); n++) {
            Map<String, Object> entry = Json.object(reads.get(n));
            Map<String, Object> expected = new LinkedHashMap<>();
            if (entry.containsKey("error")) {
                expected.put("error", entry.get("error"));
            } else {
                expected.put("columns", entry.get("columns"));
                expected.put("rows", Json.whole(entry.get("rows")));
                expected.put("written", entry.get("written"));
            }
            for (String mode : new String[] {"bytes", "stream", "file"}) { // as bytes, whole from a stream, streamed from a file
                Path path = folder.resolve("read-" + n + "-" + mode + ".jzm");
                Path source = folder.resolve("src-" + n + "-" + mode + ".json");
                Map<String, Object> answer = answer(entry, path, source, mode);
                if (!expected.equals(answer)) {
                    differ.add(entry.get("name") + " (" + mode + "): " + answer + ", expected " + expected);
                }
                assertEquals(!answer.containsKey("error"), Files.exists(path), "a file is left only of JSON that was read: " + entry.get("name"));
            }
        }
        assertEquals(List.of(), differ);
    }

    @Test
    void jsonComesFromBytesAStreamOrAFileAndIsInsertedUpsertedAndGivenToTheTablesOfAnUpdate() throws IOException {
        byte[] data = utf8("[{\"id\":1,\"score\":2.5,\"active\":true,\"name\":\"Ann\"},{\"id\":2,\"score\":3,\"active\":false,\"name\":\"Bob\"}]");

        // The columns, from the bytes and from the file on disk: the same.
        List<ColumnSpec> columns = Jazmin.jsonColumns(data);
        assertEquals("[{\"name\":\"id\",\"type\":\"int\",\"nullable\":false},{\"name\":\"score\",\"type\":\"float\",\"nullable\":false},"
                + "{\"name\":\"active\",\"type\":\"bool\",\"nullable\":false},{\"name\":\"name\",\"type\":\"string\",\"nullable\":false}]", Json.write(ColumnSpec.all(columns)));
        Path jsonFile = folder.resolve("rows.json");
        Files.write(jsonFile, data);
        assertEquals(Json.write(ColumnSpec.all(columns)), Json.write(ColumnSpec.all(Jazmin.jsonColumns(jsonFile))));

        // A new file from the bytes, from the bytes read whole as a stream, and streamed from the file on disk a block
        // at a time: the same two rows and the same CSV back each way.
        Path path = folder.resolve("rows.jzm");
        for (String mode : new String[] {"bytes", "stream", "file"}) {
            Path at = mode.equals("bytes") ? path : folder.resolve("rows-" + mode + ".jzm");
            try (JazminWriter writer = Jazmin.create(at, new CreateOptions().columns(columns))) {
                JazminWriter after = switch (mode) {
                    case "stream" -> writer.json(new ByteArrayInputStream(data));
                    case "file" -> writer.json(jsonFile);
                    default -> writer.json(data);
                };
                assertEquals(2, after.finish().tables().get(0).rowCount());
            }
            try (JazminReader reader = Jazmin.open(at)) {
                assertEquals("id,score,active,name\r\n1,2.5,true,Ann\r\n2,3,false,Bob\r\n", text(reader.exportCsv()));
            }
        }

        // JSON Lines (one object a line), and a single object, are read too.
        Path lines = folder.resolve("lines.jzm");
        try (JazminWriter writer = Jazmin.create(lines, new CreateOptions().columns(Jazmin.jsonColumns(utf8("{\"a\":1}\n{\"a\":2}\n"))))) {
            assertEquals(2, writer.json(utf8("{\"a\":1}\n{\"a\":2}\n")).finish().tables().get(0).rowCount());
        }
        Path one = folder.resolve("one.jzm");
        try (JazminWriter writer = Jazmin.create(one, new CreateOptions().columns(Jazmin.jsonColumns(utf8("{\"a\":1,\"b\":\"x\"}"))))) {
            assertEquals(1, writer.json(utf8("{\"a\":1,\"b\":\"x\"}")).finish().tables().get(0).rowCount());
        }

        // An append: a row inserted, and a row upserted by the key column.
        try (JazminWriter writer = Jazmin.append(path, new AppendOptions().keyColumns("id"))) {
            writer.json(utf8("[{\"id\":3,\"score\":1,\"active\":true,\"name\":\"Cy\"}]"))
                    .upsertJson(null, utf8("[{\"id\":1,\"score\":2.5,\"active\":true,\"name\":\"Ann\"}]"));
            Written.TableWritten done = writer.finish().tables().get(0);
            assertEquals(List.of(3L, 1L, 1L), List.of(done.rowCount(), done.inserted(), done.updated()));
        }

        // An update: rows upserted into a table of the file (unnamed, so named first), and a new table from JSON.
        UpdateOptions update = new UpdateOptions().renameTable("", "people").table("", new TableChange().keyColumns("id"))
                .addTable(TableSpec.of("notes", ColumnSpec.of("n", "int"), ColumnSpec.of("note", "string")));
        try (JazminWriter writer = Jazmin.update(path, update)) {
            writer.upsertJson("", utf8("[{\"id\":2,\"score\":9.5,\"active\":false,\"name\":\"Bo\"}]"))
                    .json("notes", utf8("[{\"n\":1,\"note\":\"first\"}]"));
            assertEquals(1, writer.finish().table("notes").rowCount());
        }
    }

    @Test
    void detectDatesReadsAnIso8601StringAsADatetimeAndTheOptionsAreTheJsonTheCHeaderSays() throws IOException {
        byte[] data = utf8("[{\"when\":\"2026-01-02T03:04:05Z\"}]");
        assertEquals("datetime", Jazmin.jsonColumns(data, new JsonOptions().detectDates(true)).get(0).type());
        assertEquals("string", Jazmin.jsonColumns(data).get(0).type());
        assertEquals("{\"detectDates\":true}", new JsonOptions().detectDates(true).columnsJson());
        assertEquals("{\"detectDates\":false}", new JsonOptions().detectDates(false).columnsJson());
        assertNull(new JsonOptions().columnsJson());
    }

    @Test
    void whatIsWrongWithJsonIsRefusedAndNoFileIsLeft() throws IOException {
        Path path = folder.resolve("refused.jzm");
        CreateOptions create = new CreateOptions().columns(ColumnSpec.of("id", "int"), ColumnSpec.of("name", "string").nullable(true));
        Map<String, String> refused = new LinkedHashMap<>();
        refused.put("[{\"id\":1},{\"id\":\"x\"}]", "Row 1, column 'id': expected a whole number");
        refused.put("[{\"id\":1,\"name\":{\"a\":1}}]", "Row 0, column 'name': expected a string");
        for (Map.Entry<String, String> each : refused.entrySet()) {
            try (JazminWriter writer = Jazmin.create(path, create)) {
                byte[] json = utf8(each.getKey());
                JazminValidationException error = assertThrows(JazminValidationException.class, () -> writer.json(json), each.getKey());
                assertEquals(each.getValue(), error.getMessage());
            }
            assertFalse(Files.exists(path), "nothing is left of a file that was given up: " + each.getKey());
        }
        // An empty array has no object: at least one column is required.
        assertEquals("At least one column is required", assertThrows(JazminValidationException.class, () -> Jazmin.jsonColumns(utf8("[]"))).getMessage());
        // Bytes that are not UTF-8 are refused when the columns are worked out.
        byte[] other = "[{\"name\":\"Zo\u00eb\"}]".getBytes(StandardCharsets.ISO_8859_1);
        assertEquals("JSON is not UTF-8 text", assertThrows(JazminValidationException.class, () -> Jazmin.jsonColumns(other)).getMessage());
        assertEquals("JSON is not UTF-8 text",
                assertThrows(JazminValidationException.class, () -> Jazmin.jsonColumns(Files.write(folder.resolve("latin1.json"), other))).getMessage());
        assertThrows(NullPointerException.class, () -> Jazmin.jsonColumns((byte[]) null));
        assertThrows(NullPointerException.class, () -> Jazmin.jsonColumns((Path) null));
        assertThrows(IOException.class, () -> Jazmin.jsonColumns(folder.resolve("none.json")));
    }
}
