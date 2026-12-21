import java.nio.file.Files;
import java.nio.file.Path;

import za.co.smithsoft.jazmin.Jazmin;
import za.co.smithsoft.jazmin.JazminReader;
import za.co.smithsoft.jazmin.RowStream;

/**
 * Times the Java library as rust/bench/c-stream.c times the C interface: opens a file and reads its first table as an
 * Arrow stream, a piece at a time, keeping none. From java/, after `mvn -q compile`:
 *
 * <pre>
 * java --enable-native-access=ALL-UNNAMED -Djazmin.library=... -cp target/classes bench/Stream.java file.jzm [times]
 * </pre>
 *
 * The first two runs are not counted: Java compiles what it runs often. On Linux the most memory the process had,
 * the Java machine with it, is asked of the system.
 */
public final class Stream {
    public static void main(String[] arguments) throws Exception {
        Path file = Path.of(arguments[0]);
        int times = arguments.length > 1 ? Integer.parseInt(arguments[1]) : 5;
        long before = peakKb();
        byte[] piece = new byte[64 * 1024];
        for (int i = -2; i < times; i++) {
            long start = System.nanoTime();
            long bytes = 0;
            try (JazminReader reader = Jazmin.open(file); RowStream rows = reader.query()) {
                for (int count = rows.read(piece); count >= 0; count = rows.read(piece)) {
                    bytes += count;
                }
            }
            if (i >= 0) {
                System.out.printf("%.1f ms, %d bytes, most memory %.1f MB (%.1f MB before the first run)%n", (System.nanoTime() - start) / 1e6, bytes,
                        peakKb() / 1024.0, before / 1024.0);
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
