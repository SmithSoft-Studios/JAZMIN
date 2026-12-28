package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import org.junit.jupiter.api.Assumptions;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * A shared file's per-group actions and page (spec 6.8, format 1.7): the owner reads the groups, each group's actions
 * (surfaced only when they differ) and the page; a key that sees the file through several groups reads what any of
 * them allows and the page, but is told neither the groups nor the owner's per-group actions. Mirrors the JavaScript
 * and .NET interop tests, and reads the same cross-library fixtures.
 *
 * <p>These are surfaced through the C interface: authoring passes {@code groupActions} and {@code page} in a file's
 * options, and reading takes them from {@code jazmin_describe}. The native-level tests here are skipped when the loaded
 * C library does not yet carry those members (the C binding is a sibling change); the serialization of the Java options
 * is proven without the native library in {@link OptionsJsonTest} (FILE3).
 */
class FilesEnrichedTest {
    @TempDir
    Path folder;

    private static final Path FIXTURES = ReaderTest.FIXTURES;
    private static final List<Object> COLUMNS = WriterTest.PEOPLE;
    private static final String SKIP = "the loaded C library does not surface group_actions/page yet (C binding PR pending)";

    /** Whether the loaded native library surfaces per-group actions and a page. Probed once, from a known fixture. */
    private static Boolean enrichment;

    private static synchronized boolean enrichmentSupported() {
        if (enrichment == null) {
            enrichment = false;
            // report.html of rust-files-enriched.jzm is a page (spec 6.8); the describe JSON carries it only when the
            // loaded C library has been taught these members. Independent of the author path tested below.
            try (JazminReader reader = Jazmin.open(FIXTURES.resolve("rust-files-enriched.jzm"), ReaderTest.with("key"))) {
                enrichment = report(reader).page() != null;
            } catch (Exception ignored) {
                enrichment = false;
            }
        }
        return enrichment;
    }

    /** Writes a shared file whose report.html is seen through two file groups with differing actions, and is a page. */
    private static void writeReport(Path path, String owner, String access) throws IOException {
        CreateOptions options = new CreateOptions().columns(WriterTest.specs(COLUMNS)).key(owner)
                .grant(Grant.key(access).allRows().allColumns().files("staff", "board"));
        try (JazminWriter writer = Jazmin.create(path, options)) {
            writer.rows(ArrowData.stream(COLUMNS, WriterTest.people(1, 3)));
            writer.file(FileSpec.path("index.html").type("text/html"), "<h1>Home</h1>".getBytes(StandardCharsets.UTF_8));
            writer.file(FileSpec.path("report.html").type("text/html").groups("staff", "board")
                    .groupActions(Map.of("staff", Map.of("print", false, "pdf", false), "board", Map.of("print", true)))
                    .page(GroupPage.title("Report").order(2)), "<h1>Report</h1>".getBytes(StandardCharsets.UTF_8));
            writer.finish();
        }
    }

    private static StoredFile report(JazminReader reader) throws IOException {
        return reader.files().stream().filter(file -> file.path().equals("report.html")).findFirst().orElseThrow();
    }

    private static List<String> sorted(List<String> names) {
        List<String> out = new ArrayList<>(names);
        out.sort(null);
        return out;
    }

    @Test
    void authorsAndReadsBackGroupActionsGroupsAndPage() throws IOException {
        Assumptions.assumeTrue(enrichmentSupported(), SKIP);
        String owner = Jazmin.newKey();
        String bob = Jazmin.newAccessKey(owner);
        Path path = folder.resolve("enriched.jzm");
        writeReport(path, owner, bob);
        // The owner reads the groups, each group's actions (they differ, so surfaced) and the page.
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(owner).withoutAccessState())) {
            StoredFile report = report(reader);
            assertEquals(List.of("board", "staff"), sorted(report.groups()));
            assertEquals(Map.of("staff", Map.of("print", false, "pdf", false), "board", Map.of("print", true)), report.groupActions());
            assertEquals(Map.of("title", "Report", "order", 2L), report.page());
            assertEquals(Map.of("print", true), report.actions()); // through both groups: what either allows
        }
        // A key that sees the file through several groups reads what any of them allows and the page, not the owner's view.
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(bob).withoutAccessState())) {
            StoredFile report = report(reader);
            assertEquals(Map.of("print", true), report.actions());
            assertEquals(Map.of("title", "Report", "order", 2L), report.page());
            assertNull(report.groupActions(), "only the owner sees each group's actions");
            assertNull(report.groups(), "an access key is not told the groups");
        }
    }

    @Test
    void interopEnrichedFixturesSurfaceGroupActionsGroupsAndPage() throws IOException {
        Assumptions.assumeTrue(enrichmentSupported(), SKIP);
        for (String writer : List.of("rust", "js")) {
            Path file = FIXTURES.resolve(writer + "-files-enriched.jzm");
            try (JazminReader reader = Jazmin.open(file, ReaderTest.with("key"))) {
                StoredFile report = report(reader);
                assertEquals(List.of("ZA", "template"), sorted(report.groups()), writer);
                assertEquals(Map.of("ZA", Map.of("print", false, "pdf", false), "template", Map.of("print", true)), report.groupActions(), writer);
                assertEquals(Map.of("title", "Report", "order", 2L), report.page(), writer);
                assertEquals(Map.of("print", true), report.actions(), writer);
            }
            try (JazminReader reader = Jazmin.open(file, OpenOptions.key(ReaderTest.key("bob")).withoutAccessState())) {
                StoredFile report = report(reader);
                assertEquals(Map.of("print", true), report.actions(), writer);
                assertEquals(Map.of("title", "Report", "order", 2L), report.page(), writer);
                assertNull(report.groupActions(), writer);
                assertNull(report.groups(), writer);
            }
        }
    }

    @Test
    void groupActionsOrPageOnANonSharedFileIsRefused() {
        Assumptions.assumeTrue(enrichmentSupported(), SKIP);
        // Per-group actions and a page belong to a shared (access-controlled) file: a file that is not shared refuses them.
        assertThrows(JazminException.class, () -> {
            try (JazminWriter writer = Jazmin.create(folder.resolve("not-shared-actions.jzm"), new CreateOptions().columns(WriterTest.specs(COLUMNS)))) {
                writer.rows(ArrowData.stream(COLUMNS, WriterTest.people(1, 2)));
                writer.file(FileSpec.path("a.html").type("text/html").groups("staff").groupActions(Map.of("staff", Map.of("print", false))),
                        "a".getBytes(StandardCharsets.UTF_8));
                writer.finish();
            }
        });
        assertThrows(JazminException.class, () -> {
            try (JazminWriter writer = Jazmin.create(folder.resolve("not-shared-page.jzm"), new CreateOptions().columns(WriterTest.specs(COLUMNS)))) {
                writer.rows(ArrowData.stream(COLUMNS, WriterTest.people(1, 2)));
                writer.file(FileSpec.path("b.html").type("text/html").page(GroupPage.title("Page")), "b".getBytes(StandardCharsets.UTF_8));
                writer.finish();
            }
        });
    }
}
