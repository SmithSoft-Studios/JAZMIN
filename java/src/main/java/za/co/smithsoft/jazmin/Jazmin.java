package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.file.Path;

/**
 * Where reading a JAZMIN file starts.
 *
 * <pre>{@code
 * try (JazminReader reader = Jazmin.open(Path.of("people.jzm"))) {
 *     long southAfricans = reader.count(Filter.json("{\"country\": \"ZA\"}"));
 * }
 * }</pre>
 *
 * <p>The work is done by JAZMIN's C library, which Java calls through {@code java.lang.foreign}: start the program
 * with {@code --enable-native-access=ALL-UNNAMED} (or the module's name). The system property {@code jazmin.library}
 * names the C library to load, when the one in the jar is not to be used.
 */
public final class Jazmin {
    private Jazmin() {
    }

    /** The version of the C library that does the work, such as "0.6.0". */
    public static String version() {
        return Native.version();
    }

    /** Opens a file that has no key. */
    public static JazminReader open(Path path) throws IOException {
        return open(path, null);
    }

    /**
     * Opens a file. Rows that are added to the file later are seen by opening it again.
     *
     * @throws IOException when the file cannot be read from storage
     * @throws JazminFormatException when it is not a JAZMIN file, or is damaged
     * @throws JazminKeyException when the key or password does not open it (also its three kinds)
     */
    public static JazminReader open(Path path, OpenOptions options) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        return opened(options, (arena, key, password, token, json, out, error) ->
                (int) Native.OPEN_PATH.invokeExact(Native.text(arena, path.toString()), key, password, token, json, out, error));
    }

    /** Opens a file from its bytes, which are copied, with no key. */
    public static JazminReader open(byte[] file) throws IOException {
        return open(file, null);
    }

    /** Opens a file from its bytes, which are copied. */
    public static JazminReader open(byte[] file, OpenOptions options) throws IOException {
        java.util.Objects.requireNonNull(file, "file");
        return opened(options, (arena, key, password, token, json, out, error) -> {
            MemorySegment data = file.length == 0 ? arena.allocate(1) : arena.allocateFrom(ValueLayout.JAVA_BYTE, file);
            return (int) Native.OPEN_MEMORY.invokeExact(data, (long) file.length, key, password, token, json, out, error);
        });
    }

    private interface Opening {
        int open(Arena arena, MemorySegment key, MemorySegment password, MemorySegment token, MemorySegment json, MemorySegment out,
                MemorySegment error) throws Throwable;
    }

    private static JazminReader opened(OpenOptions given, Opening opening) throws IOException {
        OpenOptions options = given == null ? new OpenOptions() : given;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment key = Native.secret(arena, options.key);
            MemorySegment password = Native.secret(arena, options.password);
            MemorySegment token = Native.secret(arena, options.unlockToken);
            MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
            out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = opening.open(arena, key, password, token, Native.text(arena, options.json()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password, token);
            }
            Native.check(status, error);
            return new JazminReader(out.get(ValueLayout.ADDRESS, 0));
        }
    }

    /** Checks who published a file, with no key. */
    public static PublisherResult verifyPublisher(Path path) throws IOException {
        return verifyPublisher(path, null);
    }

    /**
     * Checks who published a file: its publisher signature, against the roots the C library trusts. An unsigned file, a
     * bad signature and a damaged file are answers, not exceptions.
     */
    public static PublisherResult verifyPublisher(Path path, PublisherOptions given) throws IOException {
        java.util.Objects.requireNonNull(path, "path");
        PublisherOptions options = given == null ? new PublisherOptions() : given;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment key = Native.secret(arena, options.key);
            MemorySegment password = Native.secret(arena, options.password);
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.VERIFY_PUBLISHER.invokeExact(Native.text(arena, path.toString()), key, password,
                        Native.text(arena, options.json()), out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            } finally {
                Native.wipe(key, password);
            }
            Native.check(status, error);
            return PublisherResult.from(Json.parse(Native.takenText(out)));
        }
    }
}
