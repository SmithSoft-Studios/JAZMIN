import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import za.co.smithsoft.jazmin.Column;
import za.co.smithsoft.jazmin.ColumnSpec;
import za.co.smithsoft.jazmin.ExportOptions;
import za.co.smithsoft.jazmin.FileDescription;
import za.co.smithsoft.jazmin.Filter;
import za.co.smithsoft.jazmin.Jazmin;
import za.co.smithsoft.jazmin.JazminKeyException;
import za.co.smithsoft.jazmin.JazminReader;
import za.co.smithsoft.jazmin.OpenOptions;
import za.co.smithsoft.jazmin.Query;
import za.co.smithsoft.jazmin.RowStream;
import za.co.smithsoft.jazmin.StoredFile;
import za.co.smithsoft.jazmin.Table;

/**
 * A tour of reading JAZMIN files from Java. It reads the repository's test files; run it from the folder java/:
 *
 * <pre>
 * mvn -q compile
 * java --enable-native-access=ALL-UNNAMED -Djazmin.library=/path/to/libjazmin_c.so -cp target/classes examples/Quickstart.java
 * </pre>
 */
public final class Quickstart {
    public static void main(String[] arguments) throws Exception {
        Path fixtures = Path.of(arguments.length > 0 ? arguments[0] : "../spec/fixtures");
        System.out.println("1. The C library is version " + Jazmin.version());

        // A reader is closed when you are done with it: try-with-resources does that.
        try (JazminReader reader = Jazmin.open(fixtures.resolve("js-plain.jzm"))) {
            FileDescription file = reader.describe();
            Table table = file.tables().get(0);
            System.out.println("2. " + table.rowCount() + " rows, written " + file.writtenAt() + ", title: " + file.metadata().get("title"));
            for (Column column : table.columns()) {
                System.out.println("   " + column.name() + ": " + column.type() + (column.nullable() ? ", may be empty" : ""));
            }

            // Filters are JSON text, the same as in the other libraries (user guide, section 8).
            Filter southAfrica = Filter.json("{\"country\": \"ZA\"}");
            System.out.println("3. " + reader.count(southAfrica) + " rows have country ZA");

            // Rows as JSON text, in the shape you ask for: no other library is needed.
            String shape = "{\"$rows\": {\"id\": \"id\", \"name\": \"name\"}, \"$limit\": 3}";
            String json = reader.export(shape, new ExportOptions().filter(southAfrica));
            System.out.println("4. The first three: " + json);

            // Describe a shape's JSON output as a standard JSON Schema (draft 2020-12), without reading a row.
            System.out.println("   JSON Schema of that shape: " + reader.shapeSchema(shape));

            // Rows as an Arrow stream, a piece at a time: give the stream to Apache Arrow's ArrowStreamReader.
            long bytes = 0;
            try (RowStream rows = reader.query(new Query().filter(southAfrica).select("id", "name").limit(100))) {
                byte[] piece = new byte[8192];
                for (int count = rows.read(piece); count >= 0; count = rows.read(piece)) {
                    bytes += count;
                }
            }
            System.out.println("5. 100 rows of two columns are an Arrow stream of " + bytes + " bytes");

            // A window of live rows by position: getRows(start, count) is a convenience for a query with an offset
            // and a limit, and gives exactly its bytes (logical live-row positions, so deleted rows are skipped).
            byte[] window = reader.getRows(10, 5);
            byte[] sameByQuery;
            try (RowStream rows = reader.query(new Query().offset(10).limit(5))) {
                sameByQuery = rows.readAllBytes();
            }
            System.out.println("5b. getRows(10, 5) is a windowed query (" + window.length + " bytes), "
                    + "same as query offset/limit: " + Arrays.equals(window, sameByQuery));

            System.out.println("6. The whole file checks out: " + reader.verify().checkedBy());
            // A quick check of a plain file: each section's checksum and envelope, without decompressing it.
            System.out.println("   quick check agrees: " + reader.verify(true).equals(reader.verify()));
        }

        // An encrypted file needs its key. The test keys of the repository are made up and published on purpose.
        Path encrypted = fixtures.resolve("js-files-key.jzm");
        try (JazminReader refused = Jazmin.open(encrypted)) {
            throw new IllegalStateException("opened without its key");
        } catch (JazminKeyException error) {
            System.out.println("7. Without its key: " + error.getMessage());
        }
        Matcher key = Pattern.compile("\"key\"\\s*:\\s*\"([^\"]+)\"").matcher(Files.readString(fixtures.resolve("keys.json")));
        if (!key.find()) {
            throw new IllegalStateException("no test key");
        }
        try (JazminReader reader = Jazmin.open(encrypted, OpenOptions.key(key.group(1)))) {
            for (StoredFile stored : reader.files()) {
                System.out.println("8. Stored file " + stored.path() + " (" + stored.type() + ", " + stored.size() + " bytes)");
            }
            System.out.println("9. index.html starts: " + new String(reader.readFile("index.html", 0, 15), StandardCharsets.UTF_8));
            // A large stored file can be streamed block by block, about one block in memory at a time, rather than
            // read whole with readFile. The blocks join back to exactly what readFile gives.
            try (InputStream file = reader.openFile("docs/za.bin")) {
                long total = 0;
                int blocks = 0;
                byte[] buffer = new byte[64 * 1024];
                for (int read; (read = file.read(buffer)) >= 0; total += read) {
                    if (read > 0) {
                        blocks++;
                    }
                }
                System.out.println("9b. docs/za.bin streamed: " + total + " bytes in " + blocks + " read(s), block by block");
            }
        }
        // A file can be opened from an InputStream (read fully into memory) instead of a Path, and a key or password
        // can be a wipeable char[] instead of a String: the overload zeroes the array once the file is opened.
        char[] keyChars = key.group(1).toCharArray();
        try (InputStream stream = Files.newInputStream(encrypted);
                JazminReader reader = Jazmin.open(stream, OpenOptions.key(keyChars))) {
            System.out.println("9c. Opened from a stream with a char[] key: " + reader.count() + " rows; key array wiped afterwards: " + (keyChars[0] == '\0'));
        }

        System.out.println("10. Who published js-plain.jzm: " + Jazmin.verifyPublisher(fixtures.resolve("js-plain.jzm")).status());

        // A masked column is stored as two or three columns: what it shows, what is not masked, and the column itself
        // once its lock is open. A query can ask for each as one column, as viewers show it.
        Matcher bob = Pattern.compile("\"bob\"\\s*:\\s*\"([^\"]+)\"").matcher(Files.readString(fixtures.resolve("keys.json")));
        if (!bob.find()) {
            throw new IllegalStateException("no test access key");
        }
        try (JazminReader reader = Jazmin.open(fixtures.resolve("js-masks-access.jzm"), OpenOptions.key(bob.group(1)))) {
            System.out.println("11. Masked columns as stored: " + names(reader, new Query().limit(1)));
            System.out.println("    and each as one column: " + names(reader, new Query().limit(1).maskedAsOne()));
        }
    }

    /** The names of the columns of the Arrow stream a query gives. */
    private static List<String> names(JazminReader reader, Query query) throws IOException {
        try (RowStream rows = reader.query(query)) {
            return Jazmin.arrowColumns(rows.readAllBytes()).stream().map(ColumnSpec::name).toList();
        }
    }
}
