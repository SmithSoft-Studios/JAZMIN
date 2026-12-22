import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;

import za.co.smithsoft.jazmin.ColumnSpec;
import za.co.smithsoft.jazmin.CreateOptions;
import za.co.smithsoft.jazmin.Jazmin;
import za.co.smithsoft.jazmin.JazminWriter;

/**
 * Times writing through the Java library: the rows of an Arrow IPC stream in a file (id int, name string, score
 * float), read 64 KiB at a time, written to a new file. From java/, after `mvn -q compile`:
 *
 * <pre>
 * java --enable-native-access=ALL-UNNAMED -Djazmin.library=... -cp target/classes bench/WriteStream.java rows.arrows [times]
 * </pre>
 *
 * The first two runs are not counted. On Linux the most memory the process had, the Java machine with it, is asked
 * of the system.
 */
public final class WriteStream {
    public static void main(String[] arguments) throws Exception {
        Path source = Path.of(arguments[0]);
        int times = arguments.length > 1 ? Integer.parseInt(arguments[1]) : 5;
        Path out = Files.createTempDirectory("jazmin-java-bench-").resolve("out.jzm");
        long before = peakKb();
        for (int i = -2; i < times; i++) {
            long start = System.nanoTime();
            CreateOptions options = new CreateOptions().columns(ColumnSpec.of("id", "int"), ColumnSpec.of("name", "string"), ColumnSpec.of("score", "float"));
            try (InputStream rows = Files.newInputStream(source); JazminWriter writer = Jazmin.create(out, options)) {
                writer.rows(rows).finish();
            }
            if (i >= 0) {
                System.out.printf("%.0f ms, file %d bytes, most memory %.1f MB (%.1f MB before the first run)%n", (System.nanoTime() - start) / 1e6, Files.size(out),
                        peakKb() / 1024.0, before / 1024.0);
            }
        }
        Files.delete(out);
        Files.delete(out.getParent());
    }

    private static long peakKb() throws Exception {
        Path status = Path.of("/proc/self/status");
        if (!Files.exists(status)) {
            return 0;
        }
        for (String line : Files.readAllLines(status)) {
            if (line.startsWith("VmHWM:")) {
                return Long.parseLong(line.replaceAll("[^0-9]", ""));
            }
        }
        return 0;
    }
}
