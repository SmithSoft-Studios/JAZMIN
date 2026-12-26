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
 * XML (the canonical tabular shape) through the Java library, against the shared vectors (spec/conformance/xml.json),
 * which hold the JavaScript library's answers: the columns and rows that XML gives, what is refused (a wording the
 * parser chooses), and the exact errors the format gives. The XML is given as bytes, read whole from a stream, or
 * streamed from a file on disk a block at a time.
 */
class XmlTest {
    static final Path SPEC = ConformanceTest.SPEC;

    @TempDir
    Path folder;

    static Map<String, Object> vectors() throws IOException {
        return Json.object(ConformanceTest.readJson(SPEC.resolve("conformance").resolve("xml.json")));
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
     * its XML makes, and that file as CSV; or the error. The XML is given as bytes, read whole from a stream, or
     * streamed from a file on disk ({@code mode} "bytes", "stream" or "file").
     */
    Map<String, Object> answer(Map<String, Object> entry, Path path, Path source, String mode) throws IOException {
        // An entry of bytes holds the bytes of a file as hex, which need not be UTF-8.
        byte[] xml = entry.containsKey("hex") ? HexFormat.of().parseHex((String) entry.get("hex")) : utf8((String) entry.get("xml"));
        if (mode.equals("file")) {
            Files.write(source, xml);
        }
        Map<String, Object> answer = new LinkedHashMap<>();
        long rows;
        try {
            List<ColumnSpec> columns;
            if (((String) entry.get("name")).startsWith("columns given")) {
                columns = new ArrayList<>();
                for (Object each : Json.list(entry.get("columns"))) {
                    Map<String, Object> column = Json.object(each);
                    // The XML vectors give each column's nullability, and the answer's columns are the ones given.
                    columns.add(ColumnSpec.of((String) column.get("name"), (String) column.get("type")).nullable(Json.flag(column.get("nullable"))));
                }
            } else {
                XmlOptions options = entry.containsKey("inferTypes") ? new XmlOptions().inferTypes(Json.flag(entry.get("inferTypes"))) : null;
                columns = mode.equals("file") ? Jazmin.xmlColumns(source, options) : Jazmin.xmlColumns(xml, options);
            }
            try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(columns))) {
                switch (mode) {
                    case "stream" -> writer.xml(new ByteArrayInputStream(xml));
                    case "file" -> writer.xml(source);
                    default -> writer.xml(xml);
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
    void xmlGivesTheColumnsAndRowsTheOtherLibrariesReadOrIsRefused() throws IOException {
        Map<String, Object> vectors = vectors();
        List<Object> reads = new ArrayList<>(Json.list(vectors.get("reads")));
        // The bytes of files: a file is UTF-8 text, and one with bytes that are not is refused.
        List<Object> bytes = Json.list(vectors.get("bytes"));
        assertTrue(reads.size() >= 487 && bytes.size() >= 98, "the vectors were read");
        assertTrue(bytes.stream().filter(each -> "XML is not UTF-8 text".equals(Json.object(each).get("error"))).count() >= 83, "the files that are not UTF-8");
        reads.addAll(bytes);
        List<String> differ = new ArrayList<>();
        for (int n = 0; n < reads.size(); n++) {
            Map<String, Object> entry = Json.object(reads.get(n));
            String name = (String) entry.get("name");
            for (String mode : new String[] {"bytes", "stream", "file"}) { // as bytes, whole from a stream, streamed from a file
                Path path = folder.resolve("read-" + n + "-" + mode + ".jzm");
                Path source = folder.resolve("src-" + n + "-" + mode + ".xml");
                Map<String, Object> answer = answer(entry, path, source, mode);
                boolean threw = answer.containsKey("error");
                if (entry.containsKey("refused") && Json.flag(entry.get("refused"))) {
                    // A refusal: any validation error is right, its wording the parser's own.
                    if (!threw) {
                        differ.add(name + " (" + mode + "): expected a refusal, got " + answer);
                    }
                } else if (entry.containsKey("error")) {
                    if (!entry.get("error").equals(answer.get("error"))) {
                        differ.add(name + " (" + mode + "): " + answer.get("error") + ", expected error " + entry.get("error"));
                    }
                } else {
                    Map<String, Object> expected = new LinkedHashMap<>();
                    expected.put("columns", entry.get("columns"));
                    expected.put("rows", Json.whole(entry.get("rows")));
                    expected.put("written", entry.get("written"));
                    if (!expected.equals(answer)) {
                        differ.add(name + " (" + mode + "): " + answer + ", expected " + expected);
                    }
                }
                assertEquals(!threw, Files.exists(path), "a file is left only of XML that was read: " + name + " (" + mode + ")");
            }
        }
        assertEquals(List.of(), differ);
    }

    @Test
    void xmlComesFromBytesAStreamOrAFileAndIsInsertedUpsertedAndGivenToTheTablesOfAnUpdate() throws IOException {
        byte[] data = utf8("<jazmin><row><id>1</id><score>2.5</score><active>true</active><name>Ann</name></row>"
                + "<row><id>2</id><score>3</score><active>false</active><name>Bob</name></row></jazmin>");

        // The columns, from the bytes and from the file on disk: the same.
        List<ColumnSpec> columns = Jazmin.xmlColumns(data);
        assertEquals("[{\"name\":\"id\",\"type\":\"int\",\"nullable\":false},{\"name\":\"score\",\"type\":\"float\",\"nullable\":false},"
                + "{\"name\":\"active\",\"type\":\"bool\",\"nullable\":false},{\"name\":\"name\",\"type\":\"string\",\"nullable\":false}]", Json.write(ColumnSpec.all(columns)));
        Path xmlFile = folder.resolve("rows.xml");
        Files.write(xmlFile, data);
        assertEquals(Json.write(ColumnSpec.all(columns)), Json.write(ColumnSpec.all(Jazmin.xmlColumns(xmlFile))));

        // A new file from the bytes, from the bytes read whole as a stream, and from the file streamed a block at a
        // time: the same two rows and the same CSV back from all three.
        String csv = null;
        for (String mode : new String[] {"bytes", "stream", "file"}) {
            Path at = folder.resolve("rows-" + mode + ".jzm");
            try (JazminWriter writer = Jazmin.create(at, new CreateOptions().columns(columns))) {
                JazminWriter given = switch (mode) {
                    case "stream" -> writer.xml(new ByteArrayInputStream(data));
                    case "file" -> writer.xml(xmlFile);
                    default -> writer.xml(data);
                };
                assertEquals(2, given.finish().tables().get(0).rowCount());
            }
            try (JazminReader reader = Jazmin.open(at)) {
                String back = text(reader.exportCsv());
                if (csv == null) {
                    csv = back;
                } else {
                    assertEquals(csv, back, "the three forms give the same CSV");
                }
            }
        }
        assertEquals("id,score,active,name\r\n1,2.5,true,Ann\r\n2,3,false,Bob\r\n", csv);

        // An append to the file from the bytes: a row inserted, and a row upserted by the key column.
        Path path = folder.resolve("rows-bytes.jzm");
        try (JazminWriter writer = Jazmin.append(path, new AppendOptions().keyColumns("id"))) {
            writer.xml(utf8("<jazmin><row><id>3</id><score>1</score><active>true</active><name>Cy</name></row></jazmin>"))
                    .upsertXml(null, utf8("<jazmin><row><id>1</id><score>2.5</score><active>true</active><name>Ann</name></row></jazmin>"));
            Written.TableWritten done = writer.finish().tables().get(0);
            assertEquals(List.of(3L, 1L, 1L), List.of(done.rowCount(), done.inserted(), done.updated()));
        }

        // An update: rows upserted into a table of the file (unnamed, so named first), and a new table from XML.
        UpdateOptions update = new UpdateOptions().renameTable("", "people").table("", new TableChange().keyColumns("id"))
                .addTable(TableSpec.of("notes", ColumnSpec.of("n", "int"), ColumnSpec.of("note", "string")));
        try (JazminWriter writer = Jazmin.update(path, update)) {
            writer.upsertXml("", utf8("<jazmin><row><id>2</id><score>9.5</score><active>false</active><name>Bo</name></row></jazmin>"))
                    .xml("notes", utf8("<jazmin><row><n>1</n><note>first</note></row></jazmin>"));
            assertEquals(1, writer.finish().table("notes").rowCount());
        }
    }

    @Test
    void inferTypesOffKeepsEveryColumnAStringAndTheOptionsAreTheJsonTheCHeaderSays() throws IOException {
        byte[] data = utf8("<jazmin><row><n>42</n></row></jazmin>");
        assertEquals("int", Jazmin.xmlColumns(data).get(0).type());
        assertEquals("string", Jazmin.xmlColumns(data, new XmlOptions().inferTypes(false)).get(0).type());
        assertEquals("{\"inferTypes\":true}", new XmlOptions().inferTypes(true).columnsJson());
        assertEquals("{\"inferTypes\":false}", new XmlOptions().inferTypes(false).columnsJson());
        assertNull(new XmlOptions().columnsJson());
    }

    @Test
    void whatIsWrongWithXmlIsRefusedAndNoFileIsLeft() throws IOException {
        Path path = folder.resolve("refused.jzm");
        CreateOptions create = new CreateOptions().columns(ColumnSpec.of("id", "int"), ColumnSpec.of("name", "string").nullable(true));
        // A value that is not of its column's type is refused, and nothing is left of the file.
        try (JazminWriter writer = Jazmin.create(path, create)) {
            byte[] xml = utf8("<jazmin><row><id>1</id></row><row><id>x</id></row></jazmin>");
            assertThrows(JazminValidationException.class, () -> writer.xml(xml));
        }
        assertFalse(Files.exists(path), "nothing is left of a file that was given up");
        // XML that is not well formed is refused.
        assertThrows(JazminValidationException.class, () -> Jazmin.xmlColumns(utf8("<jazmin><row><id>1</id></jazmin>")));
        // Bytes that are not UTF-8 are refused when the columns are worked out, as bytes and from a file.
        byte[] other = "<jazmin><row><name>Zo\u00eb</name></row></jazmin>".getBytes(StandardCharsets.ISO_8859_1);
        assertEquals("XML is not UTF-8 text", assertThrows(JazminValidationException.class, () -> Jazmin.xmlColumns(other)).getMessage());
        assertEquals("XML is not UTF-8 text",
                assertThrows(JazminValidationException.class, () -> Jazmin.xmlColumns(Files.write(folder.resolve("latin1.xml"), other))).getMessage());
        assertThrows(NullPointerException.class, () -> Jazmin.xmlColumns((byte[]) null));
        assertThrows(NullPointerException.class, () -> Jazmin.xmlColumns((Path) null));
        assertThrows(IOException.class, () -> Jazmin.xmlColumns(folder.resolve("none.xml")));
    }
}
