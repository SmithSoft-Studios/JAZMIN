package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.math.BigDecimal;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.time.Instant;
import java.time.OffsetDateTime;
import java.time.ZoneOffset;
import java.time.format.DateTimeFormatter;
import java.util.ArrayList;
import java.util.Base64;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.stream.Stream;

import org.apache.arrow.memory.BufferAllocator;
import org.apache.arrow.memory.RootAllocator;
import org.apache.arrow.vector.FieldVector;
import org.apache.arrow.vector.VectorSchemaRoot;
import org.apache.arrow.vector.ipc.ArrowStreamReader;
import org.apache.arrow.vector.types.TimeUnit;
import org.apache.arrow.vector.types.pojo.ArrowType;
import org.apache.arrow.vector.types.pojo.Field;
import org.junit.jupiter.api.Test;

/**
 * The conformance suite (spec/conformance) through the Java library: every reading level, with each file opened by
 * its path and from memory in turn. The rows are read from the Arrow streams by Apache Arrow, so it also shows that an
 * Arrow library for Java reads them.
 *
 * <p>The C library must be built with the feature {@code test-roots}: it adds the one function for the suite's test
 * certificates, which no header has.
 */
class ConformanceTest {
    static final Path SPEC = Path.of("..", "spec").toAbsolutePath().normalize();
    static final List<String> LEVELS = List.of("plain", "query", "encrypted", "shared", "files", "signed", "merged", "versions");
    /** The levels the Java library does not claim: none. */
    static final List<String> NOT_YET = List.of();
    /** The levels that write: WriteConformanceTest runs them. */
    static final List<String> WRITING = List.of("write", "sequences");
    private static final BufferAllocator ALLOCATOR = new RootAllocator();

    /** A refusal that is the runner's own conclusion, with the kind the suite names. */
    static final class Refused extends RuntimeException {
        private static final long serialVersionUID = 1L;
        final String kind;

        Refused(String kind, String message) {
            super(message);
            this.kind = kind;
        }
    }

    static String kindOf(Throwable error) {
        if (error instanceof Refused refused) {
            return refused.kind;
        }
        if (error instanceof JazminUnlockRequiredException) {
            return "unlock-required";
        }
        if (error instanceof JazminAccessExpiredException) {
            return "access-expired";
        }
        if (error instanceof JazminFileLockedException) {
            return "file-locked";
        }
        if (error instanceof JazminKeyException) {
            return "key";
        }
        if (error instanceof JazminFormatException) {
            return "format";
        }
        if (error instanceof JazminValidationException) {
            return "validation";
        }
        if (error instanceof JazminUnsupportedException) {
            return "unsupported";
        }
        if (error instanceof IOException) {
            return "io";
        }
        return error instanceof JazminException ? "internal" : null;
    }

    static Object readJson(Path path) throws IOException {
        return Json.parse(Files.readString(path, StandardCharsets.UTF_8));
    }

    /** Replaces {"$ref": "<file>#<pointer>"} by the value it stands for (RFC 6901). */
    static Object resolve(Object value) throws IOException {
        if (value instanceof Map<?, ?> map) {
            if (map.size() == 1 && map.containsKey("$ref")) {
                String[] parts = ((String) map.get("$ref")).split("#", 2);
                Object found = readJson(SPEC.resolve(parts[0]));
                String[] tokens = parts.length > 1 ? parts[1].split("/") : new String[0];
                for (int i = 1; i < tokens.length; i++) {
                    String token = tokens[i].replace("~1", "/").replace("~0", "~");
                    found = found instanceof List<?> list ? list.get(Integer.parseInt(token)) : Json.object(found).get(token);
                }
                return found;
            }
            Map<String, Object> out = new LinkedHashMap<>();
            for (Map.Entry<?, ?> member : map.entrySet()) {
                out.put((String) member.getKey(), resolve(member.getValue()));
            }
            return out;
        }
        if (value instanceof List<?> list) {
            List<Object> out = new ArrayList<>();
            for (Object item : list) {
                out.add(resolve(item));
            }
            return out;
        }
        return value;
    }

    static String momentText(long milliseconds) {
        return DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'").withZone(ZoneOffset.UTC).format(Instant.ofEpochMilli(milliseconds));
    }

    /** A value of an Arrow vector as the suite writes it (README, "Values"). */
    static Object cell(Column column, Object value) {
        if (value == null) {
            return null;
        }
        switch (column.type()) {
            case "datetime":
                return momentText((Long) value);
            case "list": {
                List<Object> out = new ArrayList<>();
                for (Object item : (List<?>) value) {
                    out.add(cell(column.item(), item));
                }
                return out;
            }
            case "object": {
                Map<String, Object> out = new LinkedHashMap<>();
                Map<?, ?> fields = (Map<?, ?>) value;
                for (Column field : column.fields()) {
                    out.put(field.name(), cell(field, fields.get(field.name())));
                }
                return out;
            }
            case "json":
                return Json.parse(value.toString());
            case "int":
                return String.valueOf((Long) value);
            case "float": {
                double number = (Double) value;
                if (Double.isNaN(number)) {
                    return "NaN";
                }
                if (Double.isInfinite(number)) {
                    return number > 0 ? "Infinity" : "-Infinity";
                }
                return number;
            }
            case "binary":
                return Base64.getEncoder().encodeToString((byte[]) value);
            case "bool":
                return (Boolean) value;
            default:
                return value.toString(); // string, and a decimal, which is its text
        }
    }

    /** The rows of a whole Arrow IPC stream as the suite writes them. */
    static List<Object> canonical(Table table, InputStream stream) throws IOException {
        return canonical(table::column, stream);
    }

    /**
     * The columns of an Arrow stream that has each masked column as one column: the table's own where the stream has
     * it with its type, and else a column of the type the stream says (text, for what a mask shows).
     */
    static java.util.function.Function<String, Column> columnsOf(JazminReader reader, String name, byte[] stream) throws IOException {
        Table table = table(reader, name);
        Map<String, Column> columns = new LinkedHashMap<>();
        for (ColumnSpec spec : Jazmin.arrowColumns(stream)) {
            Column own = table.column(spec.name());
            boolean same = own != null && own.type().equals(spec.type());
            columns.put(spec.name(), same ? own : new Column(spec.name(), spec.type(), true, null, Map.of(), null, List.of()));
        }
        return columns::get;
    }

    /** The rows of a whole Arrow IPC stream as the suite writes them. `known`: a column of the stream by its name. */
    static List<Object> canonical(java.util.function.Function<String, Column> known, InputStream stream) throws IOException {
        List<Object> rows = new ArrayList<>();
        try (ArrowStreamReader reader = new ArrowStreamReader(stream, ALLOCATOR)) {
            VectorSchemaRoot root = reader.getVectorSchemaRoot();
            List<Column> columns = new ArrayList<>();
            for (Field field : root.getSchema().getFields()) {
                Column column = known.apply(field.getName());
                assertTrue(column != null, "a column the table does not have: " + field.getName());
                if (column.type().equals("int")) {
                    assertEquals(new ArrowType.Int(64, true), field.getType(), field.getName());
                }
                if (column.type().equals("datetime")) {
                    assertEquals(new ArrowType.Timestamp(TimeUnit.MILLISECOND, "UTC"), field.getType(), field.getName());
                }
                columns.add(column);
            }
            while (reader.loadNextBatch()) {
                List<FieldVector> vectors = root.getFieldVectors();
                for (int row = 0; row < root.getRowCount(); row++) {
                    Map<String, Object> out = new LinkedHashMap<>();
                    for (int i = 0; i < vectors.size(); i++) {
                        out.put(columns.get(i).name(), cell(columns.get(i), vectors.get(i).getObject(row)));
                    }
                    rows.add(out);
                }
            }
            if (columns.isEmpty()) {
                rows.clear();
            }
        }
        return rows;
    }

    /** The table a case names; the library is asked first, so that it says when there is no such table. */
    static Table table(JazminReader reader, String name) throws IOException {
        reader.count(name, null);
        FileDescription file = reader.describe();
        return name == null ? file.tables().get(0) : file.table(name);
    }

    static List<Object> rows(JazminReader reader, String name, Query query) throws IOException {
        byte[] whole;
        try (RowStream stream = reader.query(query.table(name))) {
            whole = stream.readAllBytes();
            assertEquals(-1, stream.read(), "nothing after the end");
        }
        return canonical(table(reader, name), new ByteArrayInputStream(whole));
    }

    /** The table with each masked column as one column (spec 7.6.8): its columns, which the stream's schema says, and its rows. */
    static Map<String, Object> merged(JazminReader reader, String name, Query query) throws IOException {
        table(reader, name);
        byte[] whole;
        try (RowStream stream = reader.query(query.table(name).maskedAsOne())) {
            whole = stream.readAllBytes();
        }
        List<Object> columns = new ArrayList<>();
        for (ColumnSpec spec : Jazmin.arrowColumns(whole)) {
            Map<String, Object> column = new LinkedHashMap<>();
            column.put("name", spec.name());
            column.put("type", spec.type());
            columns.add(column);
        }
        Map<String, Object> out = new LinkedHashMap<>();
        out.put("columns", columns);
        out.put("rows", canonical(columnsOf(reader, name, whole), new ByteArrayInputStream(whole)));
        return out;
    }

    static Map<String, Object> columnOf(Column column) {
        Map<String, Object> out = new LinkedHashMap<>();
        out.put("name", column.name());
        out.put("type", column.type());
        out.put("nullable", column.nullable());
        if (column.item() != null) {
            out.put("item", columnOf(column.item()));
        }
        if (!column.fields().isEmpty() || column.type().equals("object")) {
            List<Object> fields = new ArrayList<>();
            for (Column field : column.fields()) {
                fields.add(columnOf(field));
            }
            out.put("fields", fields);
        }
        return out;
    }

    static Map<String, Object> describe(JazminReader reader, String name) throws IOException {
        Table table = table(reader, name);
        FileDescription file = reader.describe();
        Map<String, Object> out = new LinkedHashMap<>();
        out.put("tables", file.tables().stream().map(Table::name).toList());
        out.put("table", table.name());
        out.put("columns", table.columns().stream().map(ConformanceTest::columnOf).toList());
        out.put("indexes", new ArrayList<>(new TreeSet<>(table.indexes().stream().map(i -> i.column() + ":" + i.kind()).toList())));
        out.put("sortedBy", table.sortedBy());
        if (table.sort().stream().anyMatch(key -> key.nocase() || key.natural())) {
            List<Object> sort = new ArrayList<>();
            for (SortKey key : table.sort()) {
                Map<String, Object> one = new LinkedHashMap<>();
                one.put("column", key.column());
                one.put("nocase", key.nocase());
                one.put("natural", key.natural());
                sort.add(one);
            }
            out.put("sort", sort);
        }
        out.put("rowCount", table.rowCount());
        out.put("metadata", file.metadata());
        out.put("readerFeatures", file.readerFeatures().stream().sorted().toList());
        out.put("writerFeatures", file.writerFeatures().stream().sorted().toList());
        out.put("encrypted", file.encrypted());
        // The PBKDF2 rounds of a password file (spec 7.2); left out for any other file.
        if (file.kdfIterations() != null) {
            out.put("kdfIterations", file.kdfIterations());
        }
        return out;
    }

    private static final Pattern XML_TOKEN = Pattern.compile("<\\?[^>]*\\?>|<[^>\"]*(?:\"[^\"]*\"[^>\"]*)*>|[^<]+");
    private static final Pattern XML_REFERENCE = Pattern.compile("&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);");
    private static final Pattern XML_ATTRIBUTE = Pattern.compile("[ \\t\\r\\n]([^ \\t\\r\\n=]+)[ \\t\\r\\n]*=[ \\t\\r\\n]*\"([^\"]*)\"");
    private static final Map<String, String> XML_NAMED = Map.of("amp", "&", "lt", "<", "gt", ">", "quot", "\"", "apos", "'");

    /**
     * Text with its references resolved, then escaped the one way. First it is made what an XML reader gives for the
     * text as written (XML 1.0, 2.11 and 3.3.3): a line end is a line feed, and in an attribute's value a tab and a
     * line end are each a space. A character reference is not text as written: a carriage return that is to come
     * back is written as one.
     */
    private static String xmlText(String written, boolean attribute) {
        String part = attribute ? written.replaceAll("\r\n|[\t\r\n]", " ") : written.replace("\r\n", "\n").replace('\r', '\n');
        Matcher reference = XML_REFERENCE.matcher(part);
        StringBuilder decoded = new StringBuilder();
        while (reference.find()) {
            String entity = reference.group(1);
            String character = entity.charAt(0) != '#' ? XML_NAMED.get(entity)
                    : new String(Character.toChars(entity.charAt(1) == 'x' ? Integer.parseInt(entity.substring(2), 16) : Integer.parseInt(entity.substring(1))));
            reference.appendReplacement(decoded, Matcher.quoteReplacement(character));
        }
        reference.appendTail(decoded);
        return decoded.toString().replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\"", "&quot;");
    }

    /** XML text in the form cases compare (README, "The XML of a shape"). */
    static String comparableXml(String xml) {
        StringBuilder out = new StringBuilder();
        Matcher token = XML_TOKEN.matcher(xml);
        while (token.find()) {
            String t = token.group();
            if (t.startsWith("<?")) {
                continue;
            }
            if (t.charAt(0) != '<') {
                if (!trimXml(t).isEmpty()) {
                    out.append(xmlText(t, false));
                }
            } else if (t.charAt(1) == '/') {
                out.append("</").append(trimXml(t.substring(2, t.length() - 1))).append('>');
            } else {
                boolean empty = t.endsWith("/>");
                String inner = t.substring(1, t.length() - (empty ? 2 : 1));
                Matcher name = Pattern.compile("[^ \\t\\r\\n]+").matcher(inner);
                name.find();
                out.append('<').append(name.group());
                Matcher attribute = XML_ATTRIBUTE.matcher(inner);
                while (attribute.find()) {
                    out.append(' ').append(attribute.group(1)).append("=\"").append(xmlText(attribute.group(2), true)).append('"');
                }
                out.append('>');
                if (empty) {
                    out.append("</").append(name.group()).append('>');
                }
            }
        }
        return out.toString();
    }

    private static String trimXml(String text) {
        int start = 0;
        int end = text.length();
        while (start < end && " \t\r\n".indexOf(text.charAt(start)) >= 0) {
            start++;
        }
        while (end > start && " \t\r\n".indexOf(text.charAt(end - 1)) >= 0) {
            end--;
        }
        return text.substring(start, end);
    }

    /** JSON text with the whitespace between its tokens taken out. */
    static String compactJson(String json) {
        StringBuilder out = new StringBuilder();
        boolean inString = false;
        for (int i = 0; i < json.length(); i++) {
            char c = json.charAt(i);
            if (inString) {
                out.append(c);
                if (c == '\\') {
                    out.append(json.charAt(++i));
                } else if (c == '"') {
                    inString = false;
                }
            } else if (c == '"') {
                inString = true;
                out.append(c);
            } else if (!Character.isWhitespace(c)) {
                out.append(c);
            }
        }
        return out.toString();
    }

    private static final MethodHandle TEST_VERIFY_PUBLISHER = Native.other("jazmin_test_verify_publisher",
            FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.ADDRESS,
                    ValueLayout.JAVA_LONG, ValueLayout.ADDRESS, ValueLayout.JAVA_LONG, ValueLayout.ADDRESS, ValueLayout.ADDRESS));

    private static Map<String, Object> who(Map<String, Object> party) {
        Map<String, Object> out = new LinkedHashMap<>();
        for (String name : List.of("name", "organization", "registration", "country", "domain", "kind")) {
            out.put(name, party.get(name));
        }
        return out;
    }

    /** `verify-publisher` (README, "Publisher signatures"), trusting the roots the case names. */
    static Map<String, Object> verifyPublisher(Map<String, Object> testCase, Path path) throws Throwable {
        Map<String, Object> action = Json.object(testCase.get("do"));
        Map<String, Object> secrets = Json.object(resolve(testCase.getOrDefault("open", Map.of())));
        Map<String, Object> options = new LinkedHashMap<>();
        if (action.containsKey("revocationList")) {
            options.put("revocationList", Files.readString(SPEC.resolve((String) action.get("revocationList"))).strip());
        }
        if (action.containsKey("statusAnswer")) {
            Map<String, Object> asked = Json.object(action.get("statusAnswer"));
            Map<String, Object> answer = new LinkedHashMap<>();
            answer.put("answer", Files.readString(SPEC.resolve((String) asked.get("file"))).strip());
            answer.put("nonce", asked.get("nonce"));
            options.put("statusAnswer", answer);
        }
        Map<String, Object> r;
        try (Arena arena = Arena.ofConfined()) {
            List<Object> named = Json.list(action.get("roots"));
            MemorySegment roots = arena.allocate(Native.BUFFER, Math.max(1, named.size()));
            for (int i = 0; i < named.size(); i++) {
                byte[] root = Files.readAllBytes(SPEC.resolve((String) named.get(i)));
                MemorySegment held = arena.allocateFrom(ValueLayout.JAVA_BYTE, root);
                MemorySegment one = roots.asSlice(i * Native.BUFFER.byteSize(), Native.BUFFER.byteSize());
                one.set(ValueLayout.ADDRESS, 0, held);
                one.set(ValueLayout.JAVA_LONG, ValueLayout.ADDRESS.byteSize(), root.length);
            }
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            long at = OffsetDateTime.parse((String) action.get("at")).toInstant().toEpochMilli();
            int status = (int) TEST_VERIFY_PUBLISHER.invokeExact(Native.text(arena, path.toString()), Native.text(arena, (String) secrets.get("key")),
                    Native.text(arena, (String) secrets.get("password")), Native.text(arena, Json.write(options)), roots, (long) named.size(),
                    Native.text(arena, (String) action.get("arc")), at, out, error);
            Native.check(status, error);
            r = Json.object(Json.parse(Native.takenText(out)));
        }
        PublisherResult result = PublisherResult.from(r);
        assertEquals(r.get("status"), result.status());
        // The suite writes what is not there as null; this interface leaves it out.
        Map<String, Object> publisher = new LinkedHashMap<>();
        for (String name : List.of("status", "reason", "code", "documentKind", "credential", "signedAt", "timestamp", "facts", "checkedAt")) {
            publisher.put(name, r.get(name));
        }
        publisher.putAll(who(result.publisher()));
        List<Object> cosigners = new ArrayList<>();
        for (Object cosigner : Json.list(r.get("cosigners"))) {
            cosigners.add(who(Json.object(cosigner)));
        }
        publisher.put("cosigners", cosigners);
        publisher.put("factsNeedKey", result.factsNeedKey());
        Object stored = r.get("statusAnswer");
        if (stored != null) {
            Map<String, Object> answer = new LinkedHashMap<>();
            answer.put("status", Json.object(stored).get("status"));
            answer.put("from", Json.object(stored).get("from"));
            stored = answer;
        }
        publisher.put("statusAnswer", stored);
        return Map.of("publisher", publisher);
    }

    /** The rows that an action updates, adds and deletes, as the library takes them. */
    static Changes changes(Map<String, Object> action) {
        Changes changes = new Changes();
        for (Object row : Json.list(action.get("update"))) {
            changes.update(Json.object(row));
        }
        for (Object row : Json.list(action.get("add"))) {
            changes.add(Json.object(row));
        }
        for (Object row : Json.list(action.get("delete"))) {
            changes.delete(Json.object(row));
        }
        return changes;
    }

    /** Opens the file and does the case's one operation: the result as the suite writes it. */
    static Map<String, Object> perform(Map<String, Object> testCase, Path path, boolean fromMemory) throws Throwable {
        Map<String, Object> action = Json.object(testCase.get("do"));
        String name = (String) testCase.get("table");
        String op = (String) action.get("op");
        if (op.equals("verify-publisher")) {
            return verifyPublisher(testCase, path);
        }
        Map<String, Object> open = Json.object(resolve(testCase.getOrDefault("open", Map.of())));
        // The suite only reads: no record of a key's last use (README, "The clock").
        OpenOptions options = new OpenOptions().withKey((String) open.get("key")).withPassword((String) open.get("password"))
                .unlockToken((String) open.get("unlockToken")).withoutAccessState();
        if (open.containsKey("now")) {
            options.now(OffsetDateTime.parse((String) open.get("now")).toInstant());
        }
        if (open.containsKey("asOf")) { // open the file as of an earlier version (spec 11.3)
            options.asOf(Json.whole(open.get("asOf")));
        }
        Query query = new Query();
        if (action.containsKey("filter")) {
            query.filter(Json.write(action.get("filter")));
        }
        if (action.containsKey("select")) {
            query.select(Json.texts(action.get("select")));
        }
        if (action.containsKey("offset")) {
            query.offset(Json.whole(action.get("offset")));
        }
        if (action.containsKey("limit")) {
            query.limit(Json.whole(action.get("limit")));
        }
        if (action.containsKey("reverse")) {
            query.reverse(Json.flag(action.get("reverse")));
        }
        try (JazminReader reader = fromMemory ? Jazmin.open(Files.readAllBytes(path), options) : Jazmin.open(path, options)) {
            for (Object unlock : Json.list(open.get("unlock"))) {
                Map<String, Object> lock = Json.object(unlock);
                reader.unlock((String) lock.get("lock"), (String) lock.get("password"), (String) lock.get("unlockToken"));
            }
            switch (op) {
                case "open":
                    return Map.of();
                case "send":
                    // A change file made with this key (spec 7.9): nothing when the key may send these changes, else the refusal.
                    reader.writeChanges(changes(action));
                    return Map.of();
                case "describe":
                    return Map.of("describe", describe(reader, name));
                case "rows":
                case "find":
                    return Map.of("rows", rows(reader, name, query));
                case "merged": {
                    Object reveal = action.get("reveal");
                    if (reveal instanceof Boolean all) {
                        query.revealMasked(all);
                    } else if (reveal != null) {
                        query.revealMasked(Json.texts(reveal).toArray(String[]::new));
                    }
                    return Map.of("merged", merged(reader, name, query));
                }
                case "count": {
                    Object filter = action.get("filter");
                    return Map.of("count", reader.count(name, filter == null ? null : Filter.json(Json.write(filter))));
                }
                case "get":
                    return Map.of("row", canonical(table(reader, name), new ByteArrayInputStream(reader.getRow(name, Json.whole(action.get("row"))))).get(0));
                case "verify":
                    return Map.of("verify", Map.of("checkedBy", reader.verify().checkedBy()));
                case "versions": {
                    // The versions a file holds (spec 11.3), newest first. writtenAt is left out: it differs per
                    // fixture and is text here but a number in JavaScript, so the cases compare only version, note and
                    // rows. A LinkedHashMap holds the entry because a version with no note has note == null.
                    List<Object> out = new ArrayList<>();
                    for (Version v : reader.versions()) {
                        List<Object> tables = new ArrayList<>();
                        for (Version.TableRows t : v.rows()) {
                            tables.add(Map.of("table", t.table(), "rows", t.rows()));
                        }
                        Map<String, Object> entry = new LinkedHashMap<>();
                        entry.put("version", v.version());
                        entry.put("note", v.note());
                        entry.put("rows", tables);
                        out.add(entry);
                    }
                    return Map.of("versions", out);
                }
                case "read-all":
                    for (Table table : reader.describe().tables()) {
                        rows(reader, table.name(), new Query());
                    }
                    reader.verify();
                    return Map.of();
                case "files": {
                    List<Object> files = new ArrayList<>();
                    for (StoredFile file : reader.files()) {
                        Map<String, Object> one = new LinkedHashMap<>();
                        one.put("path", file.path());
                        one.put("type", file.type());
                        one.put("size", file.size());
                        one.put("sha256", file.sha256());
                        if (file.lock() != null) {
                            one.put("lock", file.lock());
                        }
                        files.add(one);
                    }
                    return Map.of("files", files);
                }
                case "actions":
                    for (StoredFile file : reader.files()) {
                        if (file.path().equals(action.get("path"))) {
                            return Map.of("actions", file.actions());
                        }
                    }
                    throw new Refused("validation", "no such file"); // a path that is not in the list is the caller's mistake
                case "masked": {
                    String table = table(reader, name).name();
                    List<Object> masked = new ArrayList<>();
                    List<MaskedColumn> typed = reader.maskedColumns();
                    List<Object> raw = Json.list(Json.parse(reader.describeJson("masked")));
                    for (int i = 0; i < raw.size(); i++) {
                        Map<String, Object> one = new LinkedHashMap<>(Json.object(raw.get(i)));
                        // The records say the same as the JSON they were read from.
                        assertEquals(one.get("column"), typed.get(i).column());
                        assertEquals(Json.object(one.get("lock")).get("id"), typed.get(i).lock().id());
                        assertEquals(Json.object(one.get("lock")).get("unlocked"), typed.get(i).lock().unlocked());
                        assertEquals(one.get("shown"), typed.get(i).shown());
                        assertEquals(one.get("unmasked"), typed.get(i).unmasked());
                        assertEquals(Json.whole(one.get("at")), typed.get(i).at());
                        if (table.equals(one.remove("table"))) {
                            masked.add(one);
                        }
                    }
                    return Map.of("masked", masked);
                }
                case "access": {
                    // Built from the records, so that they are what the suite checks.
                    FileAccess info = reader.access();
                    if (info == null) {
                        return java.util.Collections.singletonMap("access", null);
                    }
                    assertEquals(Json.parse(info.json()), Json.parse(reader.describeJson("access")));
                    TableAccess of = info.table(table(reader, name).name());
                    java.time.format.DateTimeFormatter time = java.time.format.DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'").withZone(java.time.ZoneOffset.UTC);
                    java.util.function.Function<EditLimit, Object> limit = (edit) -> {
                        Map<String, Object> out = new LinkedHashMap<>();
                        if (edit.columns() != null) {
                            out.put("columns", new ArrayList<Object>(edit.columns()));
                        }
                        if (edit.add() != null) {
                            out.put("add", edit.add());
                        }
                        if (edit.delete() != null) {
                            out.put("delete", edit.delete());
                        }
                        return out;
                    };
                    Map<String, Object> access = new LinkedHashMap<>();
                    access.put("isOwner", info.isOwner());
                    access.put("partitionBy", of.partitionBy());
                    access.put("columnGroups", new ArrayList<Object>(of.columnGroups()));
                    access.put("visiblePartitions", new ArrayList<Object>(info.visiblePartitions().stream().sorted().toList()));
                    access.put("visibleColumnGroups", new ArrayList<Object>(of.visibleColumnGroups()));
                    if (!info.isOwner()) {
                        access.put("keyId", info.keyId());
                        access.put("online", info.online());
                        if (info.expires() != null) {
                            access.put("expires", time.format(info.expires()));
                        }
                        if (info.edit() != null) {
                            access.put("edit", limit.apply(info.edit()));
                        }
                        if (info.editLost()) {
                            access.put("editLost", true);
                        }
                        assertTrue(info.grants().isEmpty() && of.groupColumns().isEmpty());
                    } else {
                        List<Object> grants = new ArrayList<>();
                        for (AccessGrant g : info.grants()) {
                            Map<String, Object> grant = new LinkedHashMap<>();
                            grant.put("keyId", g.keyId());
                            grant.put("rows", g.rows() == null ? "*" : new ArrayList<Object>(g.rows()));
                            grant.put("columns", g.columns() == null ? "*" : new ArrayList<Object>(g.columns()));
                            if (g.label() != null) {
                                grant.put("label", g.label());
                            }
                            grant.put("mode", g.online() ? "online" : "offline");
                            if (g.expires() != null) {
                                grant.put("expires", time.format(g.expires()));
                            }
                            if (g.allFiles()) {
                                grant.put("files", "*");
                            } else if (!g.files().isEmpty()) {
                                grant.put("files", new ArrayList<Object>(g.files()));
                            }
                            if (g.edit() != null) {
                                grant.put("edit", limit.apply(g.edit()));
                            }
                            if (g.editLost()) {
                                grant.put("editLost", true);
                            }
                            if (g.editUnreadable()) {
                                grant.put("editUnreadable", true);
                            }
                            grants.add(grant);
                        }
                        access.put("grants", grants);
                        Map<String, Object> groups = new LinkedHashMap<>();
                        of.groupColumns().forEach((group, columns) -> groups.put(group, new ArrayList<Object>(columns)));
                        access.put("groupColumns", groups);
                        assertTrue(info.keyId() == null && info.edit() == null && !info.editLost() && !info.online());
                    }
                    return Map.of("access", access);
                }
                case "locks": {
                    List<Object> raw = Json.list(Json.parse(reader.describeJson("locks")));
                    List<Lock> typed = reader.locks();
                    for (int i = 0; i < raw.size(); i++) {
                        Map<String, Object> one = Json.object(raw.get(i));
                        assertEquals(one.get("id"), typed.get(i).id());
                        assertEquals(one.get("kind"), typed.get(i).kind());
                        assertEquals(one.get("unlocked"), typed.get(i).unlocked());
                    }
                    return Map.of("locks", raw);
                }
                case "shapes": {
                    List<Object> raw = Json.list(Json.parse(reader.describeJson("shapes")));
                    List<SavedShape> typed = reader.shapes();
                    for (int i = 0; i < raw.size(); i++) {
                        Map<String, Object> one = Json.object(raw.get(i));
                        assertEquals(one.get("name"), typed.get(i).name());
                        assertEquals(one.get("table"), typed.get(i).table());
                        assertTrue(same(one.get("shape"), Json.parse(typed.get(i).shape())), "the shape of " + typed.get(i).name());
                    }
                    return Map.of("shapes", raw);
                }
                case "package": {
                    Map<String, Object> settings = reader.packageSettings();
                    Map<String, Object> out = new LinkedHashMap<>();
                    out.put("package", settings);
                    return out;
                }
                case "shape": {
                    boolean xml = "xml".equals(action.get("format"));
                    ExportOptions export = new ExportOptions().table(name);
                    if (action.containsKey("filter")) {
                        export.filter(Json.write(action.get("filter")));
                    }
                    if (xml) {
                        export.xml();
                    } else if (action.containsKey("pretty")) {
                        export.pretty(Json.flag(action.get("pretty")));
                    }
                    if (action.containsKey("root")) {
                        export.root((String) action.get("root"));
                    }
                    Object shape = action.get("shape");
                    String out = shape instanceof String saved ? reader.exportSaved(saved, export) : reader.export(Json.write(shape), export);
                    return xml ? Map.of("xml", comparableXml(out)) : Map.of("json", compactJson(out));
                }
                case "read-file": {
                    byte[] data = reader.readFile((String) action.get("path"));
                    return Map.of("file", Map.of("size", (long) data.length, "sha256", HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(data))));
                }
                case "read-file-range": {
                    Object end = action.get("end");
                    byte[] data = reader.readFile((String) action.get("path"), Json.whole(action.get("start")), end == null ? JazminReader.END : Json.whole(end));
                    return Map.of("bytes", Base64.getEncoder().encodeToString(data));
                }
                default:
                    throw new AssertionError("Unknown op " + op);
            }
        }
    }

    /** Whether two values are the same: numbers by value (never a bool for a number), objects by name. */
    static boolean same(Object expected, Object actual) {
        if (expected == null || actual == null || expected instanceof Boolean || actual instanceof Boolean) {
            return expected == null ? actual == null : expected.equals(actual);
        }
        if (expected instanceof Map<?, ?> e) {
            if (!(actual instanceof Map<?, ?> a) || !e.keySet().equals(a.keySet())) {
                return false;
            }
            for (Map.Entry<?, ?> member : e.entrySet()) {
                if (!same(member.getValue(), a.get(member.getKey()))) {
                    return false;
                }
            }
            return true;
        }
        if (expected instanceof List<?> e) {
            if (!(actual instanceof List<?> a) || e.size() != a.size()) {
                return false;
            }
            for (int i = 0; i < e.size(); i++) {
                if (!same(e.get(i), a.get(i))) {
                    return false;
                }
            }
            return true;
        }
        if (expected instanceof Number e) {
            return actual instanceof Number a && new BigDecimal(e.toString()).compareTo(new BigDecimal(a.toString())) == 0;
        }
        return expected.getClass() == actual.getClass() && expected.equals(actual);
    }

    static String brief(Object value) {
        String text;
        try {
            text = Json.write(value);
        } catch (IllegalArgumentException notJson) {
            text = String.valueOf(value);
        }
        return text.length() > 600 ? text.substring(0, 600) : text;
    }

    /** Why a case fails for one file, or null when it passes. */
    static String failure(Map<String, Object> testCase, String file, boolean fromMemory) throws IOException {
        return failure(testCase, SPEC.resolve("fixtures").resolve(file), fromMemory);
    }

    /** As above, for a file anywhere: one that a test wrote. */
    static String failure(Map<String, Object> testCase, Path path, boolean fromMemory) throws IOException {
        Map<String, Object> expected = Json.object(resolve(testCase.get("expect")));
        String kind = (String) expected.getOrDefault("error", expected.get("errorIfAny"));
        Map<String, Object> actual;
        try {
            actual = perform(testCase, path, fromMemory);
        } catch (AssertionError wrong) {
            return "the runner's own check failed: " + wrong.getMessage();
        } catch (Throwable error) {
            String thrown = kindOf(error);
            if (thrown == null) {
                return "an exception that is not JAZMIN's: " + error;
            }
            return thrown.equals(kind) ? null : thrown + " error: " + error.getMessage() + (kind == null ? "" : " (expected a " + kind + " error)");
        }
        if (expected.containsKey("errorIfAny")) {
            return null;
        }
        if (kind != null) {
            return "expected a " + kind + " error, got " + brief(actual);
        }
        boolean matches;
        if (expected.containsKey("describe")) { // compared on the members the case lists
            matches = true;
            Map<String, Object> described = Json.object(actual.get("describe"));
            for (Map.Entry<String, Object> member : Json.object(expected.get("describe")).entrySet()) {
                matches &= same(member.getValue(), described.get(member.getKey()));
            }
        } else {
            matches = same(expected, actual);
        }
        return matches ? null : "expected " + brief(expected) + ", got " + brief(actual);
    }

    static List<Map<String, Object>> casesOf(String level) throws IOException {
        List<Map<String, Object>> cases = new ArrayList<>();
        try (Stream<Path> files = Files.list(SPEC.resolve("conformance").resolve("cases").resolve(level))) {
            for (Path file : files.filter(f -> f.toString().endsWith(".json")).sorted().toList()) {
                for (Object one : Json.list(Json.object(readJson(file)).get("cases"))) {
                    cases.add(Json.object(one));
                }
            }
        }
        return cases;
    }

    @Test
    void everyLevelOfTheSuiteIsKnown() throws IOException {
        // A new level in the suite must be claimed here or named as not passed yet: none goes unnoticed.
        Set<String> known = new TreeSet<>(LEVELS);
        known.addAll(NOT_YET);
        known.addAll(WRITING);
        try (Stream<Path> levels = Files.list(SPEC.resolve("conformance").resolve("cases"))) {
            assertEquals(known, new TreeSet<>(levels.map(level -> level.getFileName().toString()).toList()));
        }
    }

    @Test
    void theReadingLevels() throws IOException {
        List<String> wrong = new ArrayList<>();
        int total = 0;
        for (String level : LEVELS) {
            List<Map<String, Object>> cases = casesOf(level);
            assertTrue(!cases.isEmpty(), level);
            Set<String> failed = new LinkedHashSet<>();
            for (Map<String, Object> testCase : cases) {
                List<Object> files = Json.list(testCase.get("files"));
                for (int i = 0; i < files.size(); i++) {
                    String why = failure(testCase, (String) files.get(i), i % 2 == 1); // by path, and from memory, in turn
                    if (why != null) {
                        failed.add((String) testCase.get("id"));
                        wrong.add(testCase.get("id") + " [" + files.get(i) + "]: " + why);
                    }
                }
            }
            total += cases.size();
            System.out.println("level " + level + ": " + (cases.size() - failed.size()) + " of " + cases.size() + " cases pass");
        }
        assertTrue(total >= 757, "the reading levels have " + total + " cases");
        assertEquals(List.of(), wrong, wrong.size() + " failures:\n" + String.join("\n", wrong));
    }
}
