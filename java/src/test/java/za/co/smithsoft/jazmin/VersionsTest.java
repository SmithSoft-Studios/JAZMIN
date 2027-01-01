package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * Versions from Java (spec 11.3): a file's history enumerated newest first, each version's note and live row count,
 * and opening the file as of an earlier version. The same results as the Rust core and the other libraries, proven
 * against the cross-language fixtures.
 */
class VersionsTest {
    @TempDir
    Path folder;

    private static final Path FIXTURES = ReaderTest.FIXTURES;
    private static final List<Object> PEOPLE = WriterTest.PEOPLE;

    /** A file with three versions: the full write (3 rows, "first write"), +2 ("added east africa"), +1 and a delete
     * ("added NA, dropped 1"). Live row counts: 3, then 5, then 5. */
    private Path threeVersions() throws IOException {
        Path path = folder.resolve("people.jzm");
        try (JazminWriter w = Jazmin.create(path, new CreateOptions().columns(WriterTest.specs(PEOPLE)).sortedBy("id").note("first write"))) {
            w.rows(ArrowData.stream(PEOPLE, WriterTest.people(1, 3)));
            w.finish();
        }
        try (JazminWriter w = Jazmin.append(path, new AppendOptions().note("added east africa"))) {
            w.rows(ArrowData.stream(PEOPLE, WriterTest.people(4, 2)));
            w.finish();
        }
        try (JazminWriter w = Jazmin.append(path, new AppendOptions().delete(Filter.json("{\"id\": 1}")).note("added NA, dropped 1"))) {
            w.rows(ArrowData.stream(PEOPLE, WriterTest.people(6, 1)));
            w.finish();
        }
        return path;
    }

    private static List<Long> rowsOf(Version version) {
        List<Long> out = new ArrayList<>();
        for (Version.TableRows table : version.rows()) {
            out.add(table.rows());
        }
        return out;
    }

    @Test
    void aNewFileIsOneVersionWithNoNote() throws IOException {
        Path path = folder.resolve("one.jzm");
        try (JazminWriter w = Jazmin.create(path, new CreateOptions().columns(WriterTest.specs(PEOPLE)))) {
            w.rows(ArrowData.stream(PEOPLE, WriterTest.people(1, 1)));
            w.finish();
        }
        try (JazminReader reader = Jazmin.open(path)) {
            List<Version> versions = reader.versions();
            assertEquals(1, versions.size());
            assertEquals(0, versions.get(0).version());
            assertNull(versions.get(0).note());
            assertNotNull(versions.get(0).writtenAt());
            assertEquals(List.of(1L), rowsOf(versions.get(0)));
        }
    }

    @Test
    void versionsAreNewestFirstWithNotesAndLiveRows() throws IOException {
        try (JazminReader reader = Jazmin.open(threeVersions())) {
            List<Version> versions = reader.versions();
            assertEquals(List.of(2L, 1L, 0L), versions.stream().map(Version::version).toList());
            assertEquals(List.of("added NA, dropped 1", "added east africa", "first write"),
                    versions.stream().map(Version::note).toList());
            assertEquals(List.of(5L, 5L, 3L), versions.stream().mapToLong(v -> rowsOf(v).stream().mapToLong(Long::longValue).sum()).boxed().toList());
            for (Version version : versions) {
                assertNotNull(version.writtenAt());
            }
        }
    }

    @Test
    void opensAsOfAnEarlierVersion() throws IOException {
        Path path = threeVersions();
        try (JazminReader reader = Jazmin.open(path)) {
            assertEquals(5, reader.count());
        }
        assertEquals(3, countAsOf(path, 0));
        assertEquals(5, countAsOf(path, 1));
        assertEquals(5, countAsOf(path, 2));
    }

    private static long countAsOf(Path path, long version) throws IOException {
        try (JazminReader reader = Jazmin.open(path, new OpenOptions().asOf(version))) {
            return reader.count();
        }
    }

    @Test
    void aVersionPastTheNewestIsRefused() throws IOException {
        Path path = threeVersions();
        assertThrows(JazminException.class, () -> Jazmin.open(path, new OpenOptions().asOf(3)));
    }

    @Test
    void compactionCollapsesTheHistoryAndTakesItsOwnNote() throws IOException {
        Path path = threeVersions();
        Jazmin.compact(path, new CompactOptions().note("compacted"));
        try (JazminReader reader = Jazmin.open(path)) {
            List<Version> versions = reader.versions();
            assertEquals(1, versions.size());
            assertEquals(0, versions.get(0).version());
            assertEquals("compacted", versions.get(0).note());
            assertEquals(5, reader.count());
        }
    }

    @Test
    void readsTheCrossLanguageFixtures() throws IOException {
        Map<String, Object> expected = Json.object(ConformanceTest.readJson(FIXTURES.resolve("versioned-expected.json")));
        List<Object> wantVersions = Json.list(expected.get("versions"));
        Map<String, Object> wantAsOf = Json.object(expected.get("asOf"));
        for (String name : List.of("js-versioned.jzm", "dotnet-versioned.jzm")) {
            Path path = FIXTURES.resolve(name);
            try (JazminReader reader = Jazmin.open(path)) {
                List<Version> versions = reader.versions();
                assertEquals(wantVersions.size(), versions.size(), name);
                for (int i = 0; i < versions.size(); i++) {
                    Map<String, Object> want = Json.object(wantVersions.get(i));
                    Version got = versions.get(i);
                    assertEquals(Json.whole(want.get("version")), got.version(), name);
                    assertEquals(Json.text(want.get("note")), got.note(), name);
                    assertEquals(Json.whole(want.get("rows")), rowsOf(got).stream().mapToLong(Long::longValue).sum(), name);
                }
            }
            for (Map.Entry<String, Object> entry : wantAsOf.entrySet()) {
                long want = Json.list(entry.getValue()).size();
                assertEquals(want, countAsOf(path, Long.parseLong(entry.getKey())), name + " as of " + entry.getKey());
            }
        }
    }

    @Test
    void anOldAppendedFixtureEnumeratesByScanning() throws IOException {
        // Files written before versions (format 1.0-1.7.x) carry no version chain, so versions() falls back to the
        // backward trailer scan (spec 11.2). js-appended.jzm is two versions, 400 then 490 live rows, no notes.
        try (JazminReader reader = Jazmin.open(FIXTURES.resolve("js-appended.jzm"))) {
            List<Version> versions = reader.versions();
            assertEquals(List.of(1L, 0L), versions.stream().map(Version::version).toList());
            for (Version version : versions) {
                assertNull(version.note());
            }
            assertEquals(List.of(490L, 400L), versions.stream().mapToLong(v -> rowsOf(v).stream().mapToLong(Long::longValue).sum()).boxed().toList());
        }
    }
}
