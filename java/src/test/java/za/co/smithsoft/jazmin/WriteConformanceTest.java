package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.time.Instant;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Base64;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.stream.Stream;

import org.junit.jupiter.api.Test;

/**
 * The writing levels of the conformance suite (spec/conformance, "Writing" and "Sequences") through the Java
 * library: each case is written with the library's own option classes and Arrow data from Apache Arrow, changed step
 * by step where the case says so, and read back as its checks say.
 *
 * <p>With JAZMIN_WRITTEN set to a folder, the files are kept in its folder java/, where the JavaScript and .NET
 * libraries read them in CI.
 */
class WriteConformanceTest {
    static final Path SPEC = ConformanceTest.SPEC;

    /** A step or a file that is refused, with the kind of error the suite names. */
    static String kindOf(Throwable error) {
        String kind = ConformanceTest.kindOf(error);
        if (kind == null) {
            throw new AssertionError("an exception that is not JAZMIN's", error);
        }
        return kind;
    }

    static Grant grant(Map<String, Object> given) {
        Grant grant = Grant.key((String) given.get("key"));
        // A case's grant that names no rows, or no columns, opens them all (spec 7.6): the library has that said.
        if (given.get("rows") instanceof List<?>) {
            grant.rows(Json.texts(given.get("rows")).toArray(new String[0]));
        } else {
            grant.allRows();
        }
        if (given.get("columns") instanceof List<?>) {
            grant.columns(Json.texts(given.get("columns")).toArray(new String[0]));
        } else {
            grant.allColumns();
        }
        if (given.get("files") instanceof List<?>) {
            grant.files(Json.texts(given.get("files")).toArray(new String[0]));
        } else if ("*".equals(given.get("files"))) {
            grant.allFiles();
        }
        if (given.containsKey("label")) {
            grant.label((String) given.get("label"));
        }
        if (given.containsKey("expires")) {
            // A time as text, as the suite writes times, or in milliseconds.
            grant.expires(given.get("expires") instanceof String time ? Instant.parse(time) : Instant.ofEpochMilli(Json.whole(given.get("expires"))));
        }
        if (given.containsKey("edit")) {
            Map<String, Object> edit = Json.object(given.get("edit"));
            grant.noEditLimit(); // an empty limit narrows nothing, and takes the place of one the key had
            if (edit.containsKey("columns")) {
                grant.editColumns(Json.texts(edit.get("columns")).toArray(new String[0]));
            }
            if (edit.containsKey("add")) {
                grant.editAdd(Json.flag(edit.get("add")));
            }
            if (edit.containsKey("delete")) {
                grant.editDelete(Json.flag(edit.get("delete")));
            }
        }
        for (String member : given.keySet()) {
            assertTrue(List.of("key", "rows", "columns", "files", "label", "expires", "edit").contains(member), "a grant's " + member);
        }
        return grant;
    }

    static List<ColumnSpec> columns(Object given) {
        return Json.list(given).stream().map(column -> {
            Map<String, Object> members = Json.object(column);
            ColumnSpec spec = ColumnSpec.from(members);
            return members.get("mask") == null ? spec : spec.mask(mask(Json.object(members.get("mask"))));
        }).toList();
    }

    /** A column's mask as a case gives it (README, "Sequences"): its lock, what a masked value shows, the rows masked. */
    static Mask mask(Map<String, Object> given) {
        Mask mask = Mask.lock((String) given.get("lock"));
        for (String member : given.keySet()) {
            assertTrue(List.of("lock", "show", "rows").contains(member), "a mask's " + member);
        }
        if (given.get("show") instanceof Map<?, ?>) {
            Map<String, Object> show = Json.object(given.get("show"));
            for (String member : show.keySet()) {
                assertTrue(List.of("column", "keepFormat", "first", "last").contains(member), "a mask shows " + member);
            }
            if (show.containsKey("column")) {
                mask.showColumn((String) show.get("column"));
            }
            if (show.containsKey("keepFormat")) {
                mask.keepFormat();
            }
            if (show.containsKey("first")) {
                mask.showFirst((int) Json.whole(show.get("first")));
            }
            if (show.containsKey("last")) {
                mask.showLast((int) Json.whole(show.get("last")));
            }
        }
        if (given.containsKey("rows")) {
            mask.rows(Filter.json(Json.write(given.get("rows"))));
        }
        return mask;
    }

    static SortKey[] sortKeys(Object given) {
        List<SortKey> keys = new ArrayList<>();
        for (Object each : Json.list(given)) {
            if (each instanceof String name) {
                keys.add(new SortKey(name, false, false));
            } else {
                Map<String, Object> key = Json.object(each);
                keys.add(new SortKey((String) key.get("column"), Json.flag(key.get("nocase")), Json.flag(key.get("natural"))));
            }
        }
        return keys.toArray(new SortKey[0]);
    }

    /** The tables a case writes: {"name", "columns", "rows", "sortedBy"}, the name null for a file of one table. */
    static List<Map<String, Object>> tables(Map<String, Object> write) throws IOException {
        if (write.containsKey("tables")) {
            return Json.list(ConformanceTest.resolve(write.get("tables"))).stream().map(Json::object).toList();
        }
        Map<String, Object> only = new LinkedHashMap<>();
        for (String member : List.of("columns", "rows", "sortedBy")) {
            if (write.containsKey(member)) {
                only.put(member, ConformanceTest.resolve(write.get(member)));
            }
        }
        return List.of(only);
    }

    /** A case's "write" as the options of the library. */
    static CreateOptions options(Map<String, Object> write) throws IOException {
        for (String member : write.keySet()) {
            assertTrue(List.of("columns", "rows", "sortedBy", "tables", "metadata", "chunkRows", "codec", "key", "password", "kdfIterations", "files", "access", "edit", "locks").contains(member), member);
        }
        CreateOptions options = new CreateOptions();
        List<Map<String, Object>> tables = tables(write);
        if (write.containsKey("tables")) {
            List<TableSpec> specs = new ArrayList<>();
            for (Map<String, Object> table : tables) {
                TableSpec spec = TableSpec.of((String) table.get("name"), columns(table.get("columns")));
                if (table.containsKey("sortedBy")) {
                    spec.sort(sortKeys(table.get("sortedBy")));
                }
                specs.add(spec);
            }
            options.tables(specs.toArray(new TableSpec[0]));
        } else {
            if (tables.get(0).containsKey("columns")) {
                options.columns(columns(tables.get(0).get("columns")));
            }
            if (tables.get(0).containsKey("sortedBy")) {
                Object sortedBy = tables.get(0).get("sortedBy");
                if (Json.list(sortedBy).stream().allMatch(String.class::isInstance)) {
                    options.sortedBy(Json.texts(sortedBy).toArray(new String[0]));
                } else {
                    options.sort(sortKeys(sortedBy));
                }
            }
        }
        if (write.containsKey("metadata")) {
            options.metadata(Json.object(ConformanceTest.resolve(write.get("metadata"))));
        }
        if (write.containsKey("chunkRows")) {
            options.chunkRows(Json.whole(write.get("chunkRows")));
        }
        if (write.containsKey("codec")) {
            options.codec((String) write.get("codec"));
        }
        if (write.containsKey("key")) {
            options.key((String) ConformanceTest.resolve(write.get("key")));
        }
        // A file encrypted with a password (spec 7.2, 7.3), and the KDF count it is written with, resolved or given.
        if (write.containsKey("password")) {
            options.password((String) ConformanceTest.resolve(write.get("password")));
        }
        if (write.containsKey("kdfIterations")) {
            options.kdfIterations((int) Json.whole(ConformanceTest.resolve(write.get("kdfIterations"))));
        }
        if (write.containsKey("access")) {
            // A shared file (README, "Sequences"): its owner key, its grants, and what its document lets keys send back.
            Map<String, Object> access = Json.object(ConformanceTest.resolve(write.get("access")));
            options.shared();
            if (access.containsKey("partitionBy")) {
                options.partitionBy((String) access.get("partitionBy"));
            }
            for (Map.Entry<String, Object> group : Json.object(access.get("columnGroups")).entrySet()) {
                options.columnGroup(group.getKey(), Json.texts(group.getValue()).toArray(new String[0]));
            }
            for (Object each : Json.list(access.get("grants"))) {
                options.grant(grant(Json.object(each)));
            }
        }
        if (write.containsKey("edit")) {
            options.packageSettings(Map.of("edit", write.get("edit")));
        }
        // The locks of masked columns, each opened by a password.
        for (Object each : Json.list(write.get("locks"))) {
            Map<String, Object> lock = Json.object(each);
            LockSpec spec = LockSpec.id((String) lock.get("id")).password((String) lock.get("password"));
            options.lock(lock.containsKey("iterations") ? spec.iterations((int) Json.whole(lock.get("iterations"))) : spec);
        }
        return options;
    }

    /** Gives a stream of rows to a writer in pieces of `cut` bytes, wherever that falls; as a Java stream when cut is 0. */
    static void give(JazminWriter writer, String table, byte[] stream, int cut) throws IOException {
        if (cut == 0) {
            writer.rows(table, new ByteArrayInputStream(stream));
            return;
        }
        for (int start = 0; start < stream.length; start += cut) {
            writer.rows(table, stream, start, Math.min(cut, stream.length - start));
        }
    }

    /** A stored file's bytes (spec 6.8): its text as UTF-8, its base64, or a unit repeated to a size. */
    static byte[] storedBytes(Map<String, Object> content) {
        if (content.containsKey("text")) {
            return ((String) content.get("text")).getBytes(StandardCharsets.UTF_8);
        }
        if (content.containsKey("base64")) {
            return Base64.getDecoder().decode((String) content.get("base64"));
        }
        byte[] unit = Base64.getDecoder().decode((String) content.get("repeat"));
        byte[] bytes = new byte[(int) Json.whole(content.get("size"))];
        for (int i = 0; i < bytes.length; i++) {
            bytes[i] = unit[i % unit.length];
        }
        return bytes;
    }

    /** A stored file as the writer takes it (spec 6.8): its path, with its type, groups, actions and lock. */
    static FileSpec fileSpec(Map<String, Object> stored) {
        FileSpec spec = FileSpec.path((String) stored.get("path"));
        if (stored.containsKey("type")) {
            spec.type((String) stored.get("type"));
        }
        if (stored.get("groups") instanceof List<?>) {
            spec.groups(Json.texts(stored.get("groups")).toArray(new String[0]));
        } else if ("*".equals(stored.get("groups"))) {
            spec.allGroups();
        }
        if (stored.get("actions") instanceof Map<?, ?>) {
            Map<String, Boolean> actions = new LinkedHashMap<>();
            for (Map.Entry<String, Object> action : Json.object(stored.get("actions")).entrySet()) {
                if (action.getValue() instanceof Boolean allowed) {
                    actions.put(action.getKey(), allowed);
                }
            }
            spec.actions(actions);
        }
        if (stored.containsKey("lock")) {
            spec.lock((String) stored.get("lock"));
        }
        return spec;
    }

    /** Writes a case's file through the library. An exception when it is refused. */
    static void writeCase(Map<String, Object> write, Path path, int cut) throws IOException {
        List<Map<String, Object>> tables = tables(write);
        try (JazminWriter writer = Jazmin.create(path, options(write))) {
            assertFalse(Files.exists(path), "nothing is at the path before the file is finished");
            for (Map<String, Object> table : tables) {
                give(writer, (String) table.get("name"), ArrowData.stream(Json.list(table.get("columns")), Json.list(table.get("rows"))), cut);
            }
            // Files stored in the document (spec 6.8): each given as text, base64 or a repeated unit.
            for (Object each : Json.list(write.get("files"))) {
                Map<String, Object> stored = Json.object(each);
                writer.file(fileSpec(stored), storedBytes(Json.object(ConformanceTest.resolve(stored.get("content")))));
            }
            Written done = writer.finish();
            assertEquals(tables.stream().map(table -> (long) Json.list(table.get("rows")).size()).toList(),
                    done.tables().stream().map(Written.TableWritten::rowCount).toList(), done.json());
        }
    }

    static List<Map<String, Object>> casesOf(String level) throws IOException {
        return ConformanceTest.casesOf(level);
    }

    /** The folder a level's files are written to: JAZMIN_WRITTEN/java when that is set, else one that is removed. */
    private static Path folder(String kept, String prefix) throws IOException {
        if (kept == null || kept.isEmpty()) {
            return Files.createTempDirectory(prefix);
        }
        return Files.createDirectories(Path.of(kept, "java"));
    }

    private static void remove(Path folder) throws IOException {
        try (Stream<Path> files = Files.list(folder)) {
            for (Path file : files.toList()) {
                Files.delete(file);
            }
        }
        Files.delete(folder);
    }

    static Path fileOf(Path folder, Map<String, Object> testCase) throws IOException {
        Path path = folder.resolve(((String) testCase.get("id")).replace("/", "--") + ".jzm");
        Files.deleteIfExists(path); // a kept folder may have the file of an earlier run
        return path;
    }

    static List<String> checks(Map<String, Object> testCase, Path path) throws IOException {
        List<String> wrong = new ArrayList<>();
        for (Object each : Json.list(testCase.get("checks"))) {
            Map<String, Object> check = new LinkedHashMap<>(Json.object(each));
            check.put("files", List.of());
            String why = ConformanceTest.failure(check, path, false);
            if (why != null) {
                wrong.add(testCase.get("id") + " " + Json.write(Json.object(each).get("do")) + ": " + why);
            }
        }
        return wrong;
    }

    @Test
    void theWriteLevel() throws IOException {
        List<Map<String, Object>> cases = casesOf("write");
        assertTrue(cases.size() >= 25, cases.size() + " cases");
        String kept = System.getenv("JAZMIN_WRITTEN");
        Path folder = folder(kept, "jazmin-java-write-");
        List<String> wrong = new ArrayList<>();
        int written = 0;
        try {
            for (int n = 0; n < cases.size(); n++) {
                Map<String, Object> testCase = cases.get(n);
                Path path = fileOf(folder, testCase);
                int cut = new int[] {1 << 20, 1, 7, 64, 0}[n % 5]; // whole, cut small, and as a Java stream, in turn
                String refused = null;
                try {
                    writeCase(Json.object(testCase.get("write")), path, cut);
                } catch (IOException | JazminException error) {
                    refused = kindOf(error);
                    String expected = (String) Json.object(testCase.get("expect")).get("error");
                    if (!refused.equals(expected)) {
                        wrong.add(testCase.get("id") + ": refused with a " + refused + " error: " + error.getMessage());
                    }
                    if (Files.exists(path)) {
                        wrong.add(testCase.get("id") + ": a refused file is left");
                    }
                }
                try (Stream<Path> files = Files.list(folder)) {
                    List<String> left = files.map(file -> file.getFileName().toString()).filter(name -> !name.endsWith(".jzm")).toList();
                    if (!left.isEmpty()) {
                        wrong.add(testCase.get("id") + ": left beside the file: " + left);
                    }
                }
                if (refused != null) {
                    continue;
                }
                if (testCase.containsKey("expect")) {
                    wrong.add(testCase.get("id") + ": written, and should have been refused");
                    continue;
                }
                written++;
                wrong.addAll(checks(testCase, path));
            }
        } finally {
            if (kept == null || kept.isEmpty()) {
                remove(folder);
            }
        }
        System.out.println("level write: " + cases.size() + " cases, " + written + " files written, " + wrong.size() + " wrong");
        assertEquals(List.of(), wrong, String.join("\n", wrong));
    }

    /** An `append` step, by the file's owner: rows inserted, keys granted access, and stored files added or removed. */
    static void append(Map<String, Object> write, Map<String, Object> step, Path path) throws IOException {
        AppendOptions options = new AppendOptions();
        credentials(options, write);
        for (Object each : Json.list(ConformanceTest.resolve(step.get("grants")))) {
            options.grant(grant(Json.object(each)));
        }
        if (step.containsKey("removeFiles")) {
            options.removeFiles(Json.texts(step.get("removeFiles")).toArray(new String[0]));
        }
        List<Object> rows = Json.list(ConformanceTest.resolve(step.get("insert")));
        try (JazminWriter writer = Jazmin.append(path, options)) {
            give(writer, null, ArrowData.stream(Json.list(ConformanceTest.resolve(write.get("columns"))), rows), 11);
            addFiles(writer, step);
            Written done = writer.finish();
            assertEquals(rows.size(), done.tables().get(0).inserted(), done.json());
        }
    }

    /**
     * An `update` step, by the file's owner: rows inserted and deleted, keys granted access or their grants taken
     * away, and the document's settings given anew.
     */
    static void update(Map<String, Object> write, Map<String, Object> step, Path path) throws IOException {
        UpdateOptions options = new UpdateOptions();
        credentials(options, write);
        for (Object each : Json.list(ConformanceTest.resolve(step.get("grants")))) {
            options.grant(grant(Json.object(each)));
        }
        for (Object each : Json.list(ConformanceTest.resolve(step.get("revoke")))) {
            options.revoke((String) each);
        }
        if (step.containsKey("removeFiles")) {
            options.removeFiles(Json.texts(step.get("removeFiles")).toArray(new String[0]));
        }
        // Locks a step adds or changes (spec 6.8.1): a new password for a lock the file has, keeping its KDF count.
        for (Object each : Json.list(step.get("locks"))) {
            Map<String, Object> lock = Json.object(each);
            LockSpec spec = LockSpec.id((String) lock.get("id"));
            if (lock.containsKey("password")) {
                spec.password((String) lock.get("password"));
            }
            if (lock.containsKey("iterations")) {
                spec.iterations((int) Json.whole(lock.get("iterations")));
            }
            options.lock(spec);
        }
        TableChange change = new TableChange();
        if (step.containsKey("delete")) {
            change.delete(Filter.json(Json.write(ConformanceTest.resolve(step.get("delete")))));
        }
        // A mask given or changed; null takes it away.
        for (Map.Entry<String, Object> each : Json.object(step.get("masks")).entrySet()) {
            if (each.getValue() == null) {
                change.unmask(each.getKey());
            } else {
                change.mask(each.getKey(), mask(Json.object(each.getValue())));
            }
        }
        if (step.containsKey("delete") || step.containsKey("masks")) {
            options.table("", change);
        }
        if (step.containsKey("edit")) {
            options.packageSettings(step.get("edit") == null ? Map.of() : Map.of("edit", step.get("edit")));
        }
        List<Object> rows = Json.list(ConformanceTest.resolve(step.get("insert")));
        try (JazminWriter writer = Jazmin.update(path, options)) {
            give(writer, "", ArrowData.stream(Json.list(ConformanceTest.resolve(write.get("columns"))), rows), 13);
            addFiles(writer, step);
            Written done = writer.finish();
            assertEquals(rows.size(), done.tables().get(0).inserted(), done.json());
        }
        assertFalse(Files.exists(Path.of(path + ".lock")), "the lock is given back");
    }

    /** A non-shared file opens and rewrites with its key or password; the new sections keep the file's keys. */
    static void credentials(WriteOptions<?> options, Map<String, Object> write) throws IOException {
        String key = (String) ConformanceTest.resolve(write.get("key"));
        String password = (String) ConformanceTest.resolve(write.get("password"));
        if (key != null) {
            options.key(key);
        }
        if (password != null) {
            options.password(password);
        }
    }

    /** Stored files a step adds or replaces (spec 6.8), written through the open writer: each as text, base64 or a unit. */
    static void addFiles(JazminWriter writer, Map<String, Object> step) throws IOException {
        for (Object each : Json.list(step.get("addFiles"))) {
            Map<String, Object> stored = Json.object(each);
            writer.file(fileSpec(stored), storedBytes(Json.object(ConformanceTest.resolve(stored.get("content")))));
        }
    }

    /** The change file that a key makes of the rows a `change` step updates, adds and deletes (spec 7.9). */
    static byte[] changeFile(Map<String, Object> step, Path path) throws IOException {
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key((String) step.get("key")).withoutAccessState())) {
            return reader.writeChanges(ConformanceTest.changes(step));
        }
    }

    /** An `apply` step: what applying the change file gave, as the step's expect has it. A dry run first, which says the same and leaves the file as it was. */
    static Map<String, Object> apply(Map<String, Object> step, byte[] change, Path path, String key) throws IOException {
        boolean overwrite = Json.flag(step.get("overwrite"));
        byte[] before = Files.readAllBytes(path);
        Applied tried;
        Applied done;
        try {
            tried = Jazmin.applyChanges(path, change, new ApplyOptions().key(key).overwrite(overwrite).dryRun(true));
            assertTrue(Arrays.equals(before, Files.readAllBytes(path)), "a dry run changed the file");
            done = Jazmin.applyChanges(path, change, new ApplyOptions().key(key).overwrite(overwrite));
        } catch (IOException | JazminException error) {
            // A lock another writer holds (spec 11.2) surfaces as a file (IO) error, not a JazminException.
            assertTrue(Arrays.equals(before, Files.readAllBytes(path)), "a change file that was refused changed the file");
            return Map.of("error", kindOf(error));
        }
        assertEquals(tried.json(), done.json());
        assertEquals(List.of("sender", "fileChanged", "updated", "added", "deleted", "conflicts", "refused"), new ArrayList<>(done.json().keySet()));
        assertFalse(Files.exists(Path.of(path + ".lock")), "the lock is given back");
        Map<String, Object> got = new LinkedHashMap<>();
        got.put("updated", done.updated());
        got.put("added", done.added());
        got.put("deleted", done.deleted());
        got.put("conflicts", (long) done.conflicts().size());
        got.put("refused", (long) done.refused().size());
        return got;
    }

    /**
     * A refused step leaves the file as it was and nothing of a writer's own beside it (spec 11, 11.2): the bytes
     * unchanged, no half-written temp file, and a lock file only if a {@code hold} made it, holding the bytes given it.
     * Returns a reason it did not, or null.
     */
    static String refusalKept(Path path, byte[] before, String held, String label) throws IOException {
        if (!Arrays.equals(before, Files.readAllBytes(path))) return label + " changed the file";
        String base = path.getFileName().toString();
        try (Stream<Path> entries = Files.list(path.getParent())) {
            List<String> stray = entries.map(p -> p.getFileName().toString())
                .filter(name -> !name.equals(base) && !name.equals(base + ".lock") && name.startsWith(base)).toList();
            if (!stray.isEmpty()) return label + " left " + stray + " beside the file";
        }
        Path lockPath = Path.of(path + ".lock");
        if (held == null) {
            if (Files.exists(lockPath)) return label + " left a lock file";
        } else if (!held.equals(Files.readString(lockPath))) {
            return label + " changed the lock file";
        }
        return null;
    }

    @Test
    void theSequencesLevel() throws IOException {
        List<Map<String, Object>> cases = casesOf("sequences");
        assertTrue(cases.size() >= 98, cases.size() + " cases");
        String kept = System.getenv("JAZMIN_WRITTEN");
        Path folder = folder(kept, "jazmin-java-sequences-");
        List<String> wrong = new ArrayList<>();
        int checked = 0;
        try {
            for (int n = 0; n < cases.size(); n++) {
                Map<String, Object> testCase = cases.get(n);
                Map<String, Object> write = Json.object(testCase.get("write"));
                Path path = fileOf(folder, testCase);
                Path lockPath = Path.of(path + ".lock");
                Files.deleteIfExists(lockPath); // a stale lock from an earlier run of the same case (a hold with no release)
                String held = null; // the text a hold step wrote into <path>.lock, as another writer would; null when none
                String stopped = null;
                try {
                    writeCase(write, path, n % 2 == 0 ? 1 << 20 : 5);
                    Map<String, byte[]> changeFiles = new LinkedHashMap<>();
                    for (Object each : Json.list(testCase.get("steps"))) {
                        for (Map.Entry<String, Object> one : Json.object(each).entrySet()) {
                            Map<String, Object> step = Json.object(ConformanceTest.resolve(one.getValue()));
                            switch (one.getKey()) {
                                case "hold":
                                    // The runner makes <path>.lock, failing if it is there, as another writer on another computer would.
                                    Files.writeString(lockPath, (String) step.get("text"), StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE);
                                    held = (String) step.get("text");
                                    break;
                                case "release":
                                    // The runner takes its own lock file back; it must still be there with the bytes it wrote (no library touched it).
                                    if (!(held == null ? "" : held).equals(Files.readString(lockPath))) {
                                        if (stopped == null) stopped = "the lock file changed before release";
                                    } else {
                                        Files.delete(lockPath);
                                        held = null;
                                    }
                                    break;
                                case "change":
                                    // Made with a key, from the file as it is now, and kept until a later step applies it.
                                    changeFiles.put((String) step.get("id"), changeFile(step, path));
                                    break;
                                case "apply": {
                                    // A lock another writer holds refuses it too (refused: another-writer); making the change file only reads.
                                    boolean refusedAnother = "another-writer".equals(Json.object(step.get("expect")).get("refused"));
                                    byte[] before = refusedAnother ? Files.readAllBytes(path) : null;
                                    Map<String, Object> got = apply(step, changeFiles.get(step.get("change")), path, (String) ConformanceTest.resolve(write.get("key")));
                                    if (refusedAnother) {
                                        if (stopped == null && !got.containsKey("error")) stopped = "applying " + step.get("change") + " was not refused";
                                        if (stopped == null) stopped = refusalKept(path, before, held, "applying " + step.get("change"));
                                    } else if (stopped == null && !ConformanceTest.same(step.get("expect"), got)) {
                                        stopped = "applying " + step.get("change") + " gave " + Json.write(got) + ", not " + Json.write(step.get("expect"));
                                    }
                                    break;
                                }
                                case "append":
                                case "update": {
                                    // A step the writer must refuse (spec 11.1, 11.2): the file is left as it was, nothing of its own
                                    // beside it, a held lock kept. refused: another-writer passes on any error (decision 2); else the kind.
                                    Object refuse = step.get("expect");
                                    byte[] before = refuse == null ? null : Files.readAllBytes(path);
                                    try {
                                        if (one.getKey().equals("append")) {
                                            append(write, step, path);
                                        } else {
                                            update(write, step, path);
                                        }
                                    } catch (IOException | JazminException error) {
                                        if (refuse == null) {
                                            throw error;
                                        }
                                        if (!"another-writer".equals(Json.object(refuse).get("refused"))) {
                                            Map<String, Object> got = new LinkedHashMap<>();
                                            got.put("error", kindOf(error));
                                            if (stopped == null && !ConformanceTest.same(refuse, got)) {
                                                stopped = one.getKey() + " refused with " + Json.write(got) + ", not " + Json.write(refuse);
                                            }
                                        }
                                        if (stopped == null) stopped = refusalKept(path, before, held, one.getKey());
                                        break;
                                    }
                                    if (refuse != null && stopped == null) {
                                        stopped = one.getKey() + " was not refused, expected " + Json.write(refuse);
                                    }
                                    break;
                                }
                                default:
                                    throw new AssertionError("Unknown step " + one.getKey());
                            }
                        }
                    }
                } catch (IOException | JazminException error) {
                    stopped = "refused with a " + kindOf(error) + " error: " + error.getMessage();
                }
                if (stopped != null) {
                    wrong.add(testCase.get("id") + ": " + stopped);
                    continue;
                }
                checked++;
                wrong.addAll(checks(testCase, path));
            }
        } finally {
            if (kept == null || kept.isEmpty()) {
                remove(folder);
            }
        }
        System.out.println("level sequences: " + cases.size() + " cases, " + checked + " with every step and check done, " + wrong.size() + " wrong");
        assertEquals(List.of(), wrong, String.join("\n", wrong));
        assertEquals(cases.size(), checked);
    }
}
