import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;

import za.co.smithsoft.jazmin.CreateOptions;
import za.co.smithsoft.jazmin.Jazmin;
import za.co.smithsoft.jazmin.JazminReader;
import za.co.smithsoft.jazmin.JazminWriter;
import za.co.smithsoft.jazmin.RowStream;

/**
 * Times CSV through the Java library: a CSV file made into a JAZMIN file (its columns worked out, then its text read
 * from a stream), and that file's rows written as CSV text again. From java/, after `mvn -q compile`:
 *
 * <pre>
 * java --enable-native-access=ALL-UNNAMED -Djazmin.library=... -cp target/classes bench/Csv.java rows.csv out.jzm back.csv [times]
 * </pre>
 *
 * The first two runs are not counted. On Linux the most memory the process had, the Java machine with it, is asked
 * of the system.
 */
public final class Csv {
    public static void main(String[] arguments) throws Exception {
        Path source = Path.of(arguments[0]);
        Path file = Path.of(arguments[1]);
        Path back = Path.of(arguments[2]);
        int times = arguments.length > 3 ? Integer.parseInt(arguments[3]) : 5;
        long before = peakKb();
        for (int i = -2; i < times; i++) {
            long start = System.nanoTime();
            try (InputStream text = Files.newInputStream(source);
                    JazminWriter writer = Jazmin.create(file, new CreateOptions().columns(Jazmin.csvColumns(source)))) {
                writer.csv(text).finish();
            }
            double read = (System.nanoTime() - start) / 1e6;
            start = System.nanoTime();
            try (JazminReader reader = Jazmin.open(file); RowStream csv = reader.exportCsv(); OutputStream out = Files.newOutputStream(back)) {
                csv.transferTo(out);
            }
            if (i >= 0) {
                System.out.printf("from CSV %.0f ms, to CSV %.0f ms and %d bytes, most memory %.1f MB (%.1f MB before the first run)%n", read,
                        (System.nanoTime() - start) / 1e6, Files.size(back), peakKb() / 1024.0, before / 1024.0);
            }
        }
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
