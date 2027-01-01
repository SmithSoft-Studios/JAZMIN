package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemoryLayout;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.StructLayout;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.OptionalLong;

import static java.lang.foreign.ValueLayout.ADDRESS;
import static java.lang.foreign.ValueLayout.JAVA_INT;
import static java.lang.foreign.ValueLayout.JAVA_LONG;

/**
 * The C library (rust/jazmin-c, its header is include/jazmin.h), loaded once, and each of its functions that this
 * library calls. Nothing here knows the file format.
 */
@SuppressWarnings("restricted") // calling C is what this class is for; the user allows it with --enable-native-access
final class Native {
    /** The version of the C interface this library was written for (JAZMIN_ABI_VERSION). */
    static final int ABI_VERSION = 1;

    /** jazmin_buffer: {const uint8_t *data; size_t len; void *owner}. */
    static final StructLayout BUFFER = MemoryLayout.structLayout(ADDRESS.withName("data"), JAVA_LONG.withName("len"), ADDRESS.withName("owner"));

    private static final Linker LINKER = Linker.nativeLinker();
    private static final SymbolLookup LIBRARY = load();

    static final MethodHandle VERSION = function("jazmin_version", FunctionDescriptor.of(ADDRESS));
    static final MethodHandle ERROR_MESSAGE = function("jazmin_error_message", FunctionDescriptor.of(ADDRESS, ADDRESS));
    static final MethodHandle ERROR_FREE = function("jazmin_error_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle BUFFER_FREE = function("jazmin_buffer_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle OPEN_PATH = status("jazmin_open_path", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle OPEN_MEMORY = status("jazmin_open_memory", ADDRESS, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle READER_FREE = function("jazmin_reader_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle READER_CHANGED = status("jazmin_reader_changed", ADDRESS, ADDRESS);
    static final MethodHandle READER_REFRESH = status("jazmin_reader_refresh", ADDRESS, ADDRESS);
    static final MethodHandle READER_CACHE_NEW = status("jazmin_reader_cache_new", JAVA_LONG, ADDRESS);
    static final MethodHandle READER_CACHE_OPEN = status("jazmin_reader_cache_open", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle READER_CACHE_LEASE_READER = function("jazmin_reader_cache_lease_reader", FunctionDescriptor.of(ADDRESS, ADDRESS));
    static final MethodHandle READER_CACHE_LEASE_FREE = function("jazmin_reader_cache_lease_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle READER_CACHE_CLEAR = function("jazmin_reader_cache_clear", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle READER_CACHE_FREE = function("jazmin_reader_cache_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle DESCRIBE = status("jazmin_describe", ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle VERSIONS = status("jazmin_versions", ADDRESS, ADDRESS);
    static final MethodHandle QUERY = status("jazmin_query", ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle STREAM_NEXT = status("jazmin_stream_next", ADDRESS, ADDRESS);
    static final MethodHandle STREAM_FREE = function("jazmin_stream_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle OPEN_FILE = status("jazmin_open_file", ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle FILE_NEXT = status("jazmin_file_next", ADDRESS, ADDRESS);
    static final MethodHandle FILE_FREE = function("jazmin_file_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle COUNT = status("jazmin_count", ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle GET_ROW = status("jazmin_get_row", ADDRESS, ADDRESS, JAVA_LONG, ADDRESS);
    static final MethodHandle GET_ROWS = status("jazmin_get_rows", ADDRESS, ADDRESS, JAVA_LONG, JAVA_LONG, ADDRESS);
    static final MethodHandle EXPORT = status("jazmin_export", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle SHAPE_SCHEMA = status("jazmin_shape_schema", ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle SAVED_SHAPE_SCHEMA = status("jazmin_saved_shape_schema", ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle JSON_SCHEMA = status("jazmin_json_schema", ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle READ_FILE = status("jazmin_read_file", ADDRESS, ADDRESS, JAVA_LONG, JAVA_LONG, ADDRESS);
    static final MethodHandle UNLOCK = status("jazmin_unlock", ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle VERIFY = status("jazmin_verify", ADDRESS, ADDRESS);
    static final MethodHandle VERIFY_QUICK = status("jazmin_verify_quick", ADDRESS, ADDRESS);
    static final MethodHandle CHECK_LINKS = status("jazmin_check_links", ADDRESS, JAVA_LONG, ADDRESS);
    static final MethodHandle VERIFY_PUBLISHER = status("jazmin_verify_publisher", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle GENERATE = status("jazmin_generate", ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle SECRETS_NEW = status("jazmin_secrets_new", ADDRESS);
    static final MethodHandle SECRETS_SET = status("jazmin_secrets_set", ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle SECRETS_FREE = function("jazmin_secrets_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle ARROW_COLUMNS = status("jazmin_arrow_columns", ADDRESS, JAVA_LONG, ADDRESS);
    static final MethodHandle CREATE = status("jazmin_create", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle APPEND = status("jazmin_append", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle UPDATE = status("jazmin_update", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle WRITER_ROWS = status("jazmin_writer_rows", ADDRESS, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG);
    static final MethodHandle WRITER_ON_PROGRESS = status("jazmin_writer_on_progress", ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle WRITER_FILE = status("jazmin_writer_file", ADDRESS, ADDRESS, ADDRESS, JAVA_LONG, ADDRESS);
    static final MethodHandle WRITER_FINISH = status("jazmin_writer_finish", ADDRESS, ADDRESS);
    static final MethodHandle WRITER_FREE = function("jazmin_writer_free", FunctionDescriptor.ofVoid(ADDRESS));
    static final MethodHandle WRITE_CHANGES = status("jazmin_write_changes", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle APPLY_CHANGES = status("jazmin_apply_changes", ADDRESS, ADDRESS, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS, ADDRESS);

    /**
     * The functions for CSV, looked up when CSV is first asked for: a C library built before it had them (one named
     * with jazmin.library) still loads, and does all else.
     */
    static final class Csv {
        static final MethodHandle COLUMNS = status("jazmin_csv_columns", ADDRESS, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle WRITER = status("jazmin_writer_csv", ADDRESS, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG, ADDRESS);
        static final MethodHandle EXPORT = status("jazmin_export_csv", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);

        private Csv() {
        }
    }

    /**
     * The functions for JSON, looked up when JSON is first asked for: a C library built before it had them (one named
     * with jazmin.library) still loads, and does all else. The columns and the writer take a from_path: JSON, like CSV
     * and XML, streams from a file a block at a time, so a file of any size is read with bounded memory.
     */
    static final class Json {
        static final MethodHandle COLUMNS = status("jazmin_json_columns", ADDRESS, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle WRITER = status("jazmin_writer_json", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG);

        private Json() {
        }
    }

    /**
     * The functions for XML, looked up when XML is first asked for: a C library built before it had them (one named
     * with jazmin.library) still loads, and does all else. The writer takes a from_path: XML, like CSV, streams from a
     * file a block at a time, so a file of any size is read with bounded memory.
     */
    static final class Xml {
        static final MethodHandle COLUMNS = status("jazmin_xml_columns", ADDRESS, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle WRITER = status("jazmin_writer_xml", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG);

        private Xml() {
        }
    }

    /**
     * The functions for new keys, looked up when a new key is first asked for: a C library built before it had them
     * (one named with jazmin.library) still loads, and does all else.
     */
    static final class Keys {
        static final MethodHandle ROTATE = status("jazmin_rotate_key", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle ROTATE_OWNER = status("jazmin_rotate_owner_key", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle SECRETS_GET = status("jazmin_secrets_get", ADDRESS, ADDRESS, ADDRESS);

        private Keys() {
        }
    }

    /**
     * The owner-side key service (#568) and the dedicated compaction (#5), looked up when first asked for: a C library
     * built before it had them (one named with jazmin.library) still loads, and does all else. None of these writes a
     * key or a token into JSON: the two list functions hand their tokens back through a {@link SecretSet}.
     */
    static final class KeyService {
        static final MethodHandle INSPECT = status("jazmin_inspect", ADDRESS, ADDRESS);
        static final MethodHandle ACCESS_KEY_ID = status("jazmin_access_key_id", ADDRESS, ADDRESS);
        static final MethodHandle ISSUE_UNLOCK_TOKEN = status("jazmin_issue_unlock_token", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle LIST_UNLOCK_TOKENS = status("jazmin_list_unlock_tokens", ADDRESS, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle ACCESS_KEY_OF = status("jazmin_access_key_of", ADDRESS, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle LIST_FILE_UNLOCK_TOKENS = status("jazmin_list_file_unlock_tokens", ADDRESS, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle ISSUE_FILE_UNLOCK_TOKEN = status("jazmin_issue_file_unlock_token", ADDRESS, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle COMPACT = status("jazmin_compact", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);

        private KeyService() {
        }
    }

    /**
     * Transactions (several calls as one append, #275), looked up when first asked for: a C library built before it had
     * them (one named with jazmin.library) still loads, and does all else. The core keeps a transaction's state and
     * refuses a spent one, so this library forwards the calls and lets the C library say what went wrong.
     */
    static final class Transactions {
        static final MethodHandle BEGIN_APPEND = status("jazmin_begin_append", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle ROWS = status("jazmin_transaction_rows", ADDRESS, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG);
        static final MethodHandle JSON = status("jazmin_transaction_json", ADDRESS, ADDRESS, ADDRESS, ADDRESS, ADDRESS, JAVA_LONG);
        static final MethodHandle DELETE = status("jazmin_transaction_delete", ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle COMMIT = status("jazmin_transaction_commit", ADDRESS, ADDRESS);
        static final MethodHandle COMMIT_SPLITTING = status("jazmin_transaction_commit_splitting", ADDRESS, ADDRESS, ADDRESS);
        static final MethodHandle ROLLBACK = status("jazmin_transaction_rollback", ADDRESS);
        static final MethodHandle FREE = function("jazmin_transaction_free", FunctionDescriptor.ofVoid(ADDRESS));

        private Transactions() {
        }
    }

    private Native() {
    }

    /** A function that gives a status and takes a place for an error last, as most of the header's do. */
    private static MethodHandle status(String name, MemoryLayout... arguments) {
        MemoryLayout[] all = new MemoryLayout[arguments.length + 1];
        System.arraycopy(arguments, 0, all, 0, arguments.length);
        all[arguments.length] = ADDRESS;
        return function(name, FunctionDescriptor.of(JAVA_INT, all));
    }

    private static MethodHandle function(String name, FunctionDescriptor descriptor) {
        MemorySegment found = LIBRARY.find(name).orElseThrow(() -> new UnsatisfiedLinkError("The JAZMIN C library has no function " + name));
        return LINKER.downcallHandle(found, descriptor);
    }

    /** A function of the loaded library that this class does not name: for the tests. */
    static MethodHandle other(String name, FunctionDescriptor descriptor) {
        return function(name, descriptor);
    }

    /** jazmin_progress: int (*)(void *ctx, const char *stage, uint64_t done, const uint64_t *total). */
    static final FunctionDescriptor PROGRESS = FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, JAVA_LONG, ADDRESS);

    /**
     * A C function pointer for a Java method, held by an automatic arena: it stays valid while the returned segment is
     * reachable (the whole write, as the writer holds it) and is freed when it is not.
     */
    static MemorySegment upcall(MethodHandle target) {
        return LINKER.upcallStub(target, PROGRESS, Arena.ofAuto());
    }

    private static SymbolLookup load() {
        Path library;
        String named = System.getProperty("jazmin.library");
        boolean inside = named == null || named.isEmpty();
        try {
            library = inside ? Bundled.copyOut() : Path.of(named);
        } catch (IOException error) {
            throw new UnsatisfiedLinkError("The JAZMIN C library could not be copied out of the jar to the temporary folder (java.io.tmpdir): " + error
                    + ". Name another folder with java.io.tmpdir, or a library with the system property jazmin.library");
        }
        SymbolLookup lookup;
        try {
            lookup = SymbolLookup.libraryLookup(library, Arena.global());
        } catch (IllegalArgumentException error) {
            if (inside) {
                throw new UnsatisfiedLinkError("The JAZMIN C library inside this jar (" + Bundled.name()[0] + ") could not be loaded: " + error.getMessage()
                        + ". It is built for Linux with glibc 2.28 or later, macOS and Windows. Where the temporary folder may not hold programs,"
                        + " name another with java.io.tmpdir; on another system (Alpine Linux, for one) build rust/jazmin-c and name the library"
                        + " with the system property jazmin.library");
            }
            throw new UnsatisfiedLinkError("The JAZMIN C library " + library + " could not be loaded: " + error.getMessage());
        } finally {
            if (inside) {
                Bundled.remove(library); // loaded or not, the copy has done its work
            }
        }
        MemorySegment abi = lookup.find("jazmin_abi_version")
                .orElseThrow(() -> new UnsatisfiedLinkError(library + " is not the JAZMIN C library: it has no jazmin_abi_version"));
        int version;
        try {
            version = (int) LINKER.downcallHandle(abi, FunctionDescriptor.of(JAVA_INT)).invokeExact();
        } catch (Throwable error) {
            throw new UnsatisfiedLinkError(library + ": " + error);
        }
        if (version != ABI_VERSION) {
            throw new UnsatisfiedLinkError("The JAZMIN C library " + library + " has interface version " + version
                    + ", and this Java library was built for version " + ABI_VERSION);
        }
        return lookup;
    }

    /** Text for C, in the arena; NULL for null. */
    static MemorySegment text(Arena arena, String value) {
        return value == null ? MemorySegment.NULL : arena.allocateFrom(value, StandardCharsets.UTF_8);
    }

    /** A secret for C, in the arena. Wipe it with {@link #wipe} when the call is done. */
    static MemorySegment secret(Arena arena, String value) {
        return text(arena, value);
    }

    static void wipe(MemorySegment... secrets) {
        for (MemorySegment secret : secrets) {
            if (secret.byteSize() > 0) {
                secret.fill((byte) 0);
            }
        }
    }

    /** A place for the error a call may give. */
    static MemorySegment errorPlace(Arena arena) {
        MemorySegment place = arena.allocate(ADDRESS);
        place.set(ADDRESS, 0, MemorySegment.NULL);
        return place;
    }

    /** Throws what a status other than JAZMIN_OK means, with the library's message, and frees the error. */
    static void check(int status, MemorySegment errorPlace) throws IOException {
        if (status == 0) {
            return;
        }
        String message = "JAZMIN error " + status;
        MemorySegment error = errorPlace.get(ADDRESS, 0);
        if (!error.equals(MemorySegment.NULL)) {
            try {
                MemorySegment text = (MemorySegment) ERROR_MESSAGE.invokeExact(error);
                if (!text.equals(MemorySegment.NULL)) {
                    message = text.reinterpret(Long.MAX_VALUE).getString(0, StandardCharsets.UTF_8);
                }
                ERROR_FREE.invokeExact(error);
            } catch (Throwable failed) {
                throw unexpected(failed);
            }
        }
        switch (status) {
            case 1:
                throw new JazminFormatException(message);
            case 2:
                throw new JazminKeyException(message);
            case 3:
                throw new JazminUnlockRequiredException(message);
            case 4:
                throw new JazminAccessExpiredException(message);
            case 5:
                throw new JazminFileLockedException(message);
            case 6:
                throw new JazminValidationException(message);
            case 7:
                throw new JazminUnsupportedException(message);
            case 8:
                throw new IOException(message);
            default:
                throw new JazminException(message);
        }
    }

    /** A place for the bytes a call gives. */
    static MemorySegment bufferPlace(Arena arena) {
        MemorySegment buffer = arena.allocate(BUFFER);
        buffer.fill((byte) 0);
        return buffer;
    }

    /** The bytes a call gave, where the library holds them: good until the buffer is freed. Empty when it gave none. */
    static MemorySegment held(MemorySegment buffer) {
        MemorySegment data = buffer.get(ADDRESS, 0);
        long length = buffer.get(JAVA_LONG, ADDRESS.byteSize());
        return data.equals(MemorySegment.NULL) || length == 0 ? MemorySegment.NULL : data.reinterpret(length);
    }

    /** The bytes a call gave, copied; the library's copy is then freed. */
    static byte[] taken(MemorySegment buffer) {
        MemorySegment data = buffer.get(ADDRESS, 0);
        long length = buffer.get(JAVA_LONG, ADDRESS.byteSize());
        try {
            if (data.equals(MemorySegment.NULL) || length == 0) {
                return new byte[0];
            }
            if (length > Integer.MAX_VALUE - 8) {
                throw new JazminException("The library gave " + length + " bytes at once, more than a Java array holds");
            }
            return data.reinterpret(length).toArray(ValueLayout.JAVA_BYTE);
        } finally {
            try {
                BUFFER_FREE.invokeExact(buffer);
            } catch (Throwable failed) {
                throw unexpected(failed);
            }
        }
    }

    static String takenText(MemorySegment buffer) {
        return new String(taken(buffer), StandardCharsets.UTF_8);
    }

    /** A zero-ended UTF-8 string the library points to (its own; read in the call). */
    static String stringAt(MemorySegment pointer) {
        return pointer.reinterpret(Long.MAX_VALUE).getString(0, StandardCharsets.UTF_8);
    }

    /** The uint64 a pointer gives, or empty for NULL. */
    static OptionalLong longAt(MemorySegment pointer) {
        return pointer.equals(MemorySegment.NULL) ? OptionalLong.empty() : OptionalLong.of(pointer.reinterpret(Long.BYTES).get(JAVA_LONG, 0));
    }

    /** What a call through a method handle threw, which the C library never does: a fault of this library. */
    static RuntimeException unexpected(Throwable failed) {
        if (failed instanceof RuntimeException runtime) {
            return runtime;
        }
        if (failed instanceof Error error) {
            throw error;
        }
        return new IllegalStateException(failed);
    }

    static String version() {
        try {
            MemorySegment text = (MemorySegment) VERSION.invokeExact();
            return text.reinterpret(Long.MAX_VALUE).getString(0, StandardCharsets.UTF_8);
        } catch (Throwable failed) {
            throw unexpected(failed);
        }
    }
}
