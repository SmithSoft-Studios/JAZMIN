package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.Cleaner;
import java.nio.file.Path;
import java.util.Objects;

/**
 * Writes a file: a new one ({@link Jazmin#create}), rows added to one ({@link Jazmin#append}), or one written again
 * with changes ({@link Jazmin#update}). Rows are given as Arrow IPC data, which an Arrow library makes (Apache
 * Arrow's {@code ArrowStreamWriter}, for one), as CSV text ({@link #csv}), or as a whole JSON document
 * ({@link #json}); nothing is done to the file until {@link #finish}.
 *
 * <pre>{@code
 * try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(columns))) {
 *     writer.rows(arrowStream);        // an InputStream, or bytes: all at once or a piece at a time
 *     Written done = writer.finish();
 * }
 * }</pre>
 *
 * <p>A writer that is closed without {@link #finish} is given up: a new file is not there, and a file that was being
 * changed is as it was. One writer is for one thread at a time. After an exception from {@link #rows},
 * {@link #csv} or {@link #json} the writer takes nothing more: close it.
 *
 * <p>A long write can report its progress and be stopped: see {@link #onProgress}.
 */
public final class JazminWriter implements AutoCloseable {
    /** How much of a stream, or of text, is given to the C library at a time. */
    private static final int PIECE = 64 * 1024;

    private final Handle handle;
    private final Cleaner.Cleanable cleanable;
    /** Set by {@link #onProgress}; holds the upcall stub and any exception its listener threw. */
    private Progressing progressing;

    JazminWriter(MemorySegment writer) {
        this.handle = new Handle(writer, Native.WRITER_FREE);
        this.cleanable = handle.freedWith(this);
    }

    /**
     * Reports how far a long write has got to {@code listener}, and lets it stop the write by throwing (see
     * {@link ProgressListener}). Set it after {@link Jazmin#create} (before the first rows, so the whole write is
     * reported), {@link Jazmin#append} or {@link Jazmin#update}, and before {@link #finish}. Setting it again replaces
     * it.
     */
    public synchronized JazminWriter onProgress(ProgressListener listener) throws IOException {
        Objects.requireNonNull(listener, "listener");
        MemorySegment writer = open();
        Progressing next = new Progressing(listener);
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_ON_PROGRESS.invokeExact(writer, next.stub, MemorySegment.NULL, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            Native.check(status, error);
        }
        this.progressing = next;
        return this;
    }

    /**
     * Checks a write call's status, but first re-throws what the progress listener threw, when it did: the write was
     * stopped by it, so the listener's own exception comes out, not the validation error the stop became in C.
     */
    private void checked(int status, MemorySegment error) throws IOException {
        Progressing p = progressing;
        if (p != null && p.thrown != null) {
            Throwable thrown = p.thrown;
            p.thrown = null;
            if (thrown instanceof RuntimeException runtime) {
                throw runtime;
            }
            if (thrown instanceof Error fault) {
                throw fault;
            }
            // A ProgressListener throws only unchecked exceptions, so this is unreachable; keep the cause all the same.
            throw new RuntimeException("The progress listener failed", thrown);
        }
        Native.check(status, error);
    }

    /** A progress listener and its C function pointer, with the exception the listener threw to stop the write. */
    private static final class Progressing {
        private static final MethodHandle INVOKE;

        static {
            try {
                INVOKE = MethodHandles.lookup().findVirtual(Progressing.class, "invoke",
                        MethodType.methodType(int.class, MemorySegment.class, MemorySegment.class, long.class, MemorySegment.class));
            } catch (ReflectiveOperationException error) {
                throw new ExceptionInInitializerError(error);
            }
        }

        private final ProgressListener listener;
        final MemorySegment stub;
        Throwable thrown;

        Progressing(ProgressListener listener) {
            this.listener = listener;
            this.stub = Native.upcall(INVOKE.bindTo(this));
        }

        /** Called from C for each step: a thrown exception is kept and turned into a non-zero return, which stops the write. */
        @SuppressWarnings("unused") // called through INVOKE
        int invoke(MemorySegment ctx, MemorySegment stage, long done, MemorySegment total) {
            try {
                listener.onProgress(new Progress(Native.stringAt(stage), done, Native.longAt(total)));
                return 0;
            } catch (Throwable error) {
                thrown = error;
                return 1;
            }
        }
    }

    private MemorySegment open() {
        if (handle.isFreed()) {
            throw new IllegalStateException("The writer is closed");
        }
        return handle.address;
    }

    /** Rows for the first table, or the only one: a piece of an Arrow IPC stream, or a whole one. */
    public JazminWriter rows(byte[] arrow) throws IOException {
        return rows(null, arrow);
    }

    /**
     * Rows for a table. The pieces of a stream may be cut anywhere, and another stream for the same table may follow
     * one that has ended. In a new file, rows go to one table after another.
     */
    public JazminWriter rows(String table, byte[] arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        return given(table, "insert", arrow, 0, arrow.length);
    }

    /** Rows for a table, from a part of an array. */
    public JazminWriter rows(String table, byte[] arrow, int offset, int length) throws IOException {
        return given(table, "insert", arrow, offset, length);
    }

    /** Rows for the first table, read from a stream of Arrow IPC data to its end. The stream is not closed. */
    public JazminWriter rows(InputStream arrow) throws IOException {
        return rows(null, arrow);
    }

    /** Rows for a table, read from a stream of Arrow IPC data to its end, a piece at a time. The stream is not closed. */
    public JazminWriter rows(String table, InputStream arrow) throws IOException {
        return read(table, "insert", arrow);
    }

    /**
     * In an append or an update: rows that replace the rows with the same values in the key columns of the options,
     * or are added when there are none. For the first table.
     */
    public JazminWriter upsert(byte[] arrow) throws IOException {
        return upsert(null, arrow);
    }

    /** As {@link #upsert(byte[])}, for a table. */
    public JazminWriter upsert(String table, byte[] arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        return given(table, "upsert", arrow, 0, arrow.length);
    }

    /** As {@link #upsert(byte[])}, read from a stream to its end. The stream is not closed. */
    public JazminWriter upsert(InputStream arrow) throws IOException {
        return upsert(null, arrow);
    }

    /** As {@link #upsert(byte[])}, for a table, read from a stream to its end. The stream is not closed. */
    public JazminWriter upsert(String table, InputStream arrow) throws IOException {
        return read(table, "upsert", arrow);
    }

    /** Rows for the first table, or the only one, from CSV text with a comma between its fields: see {@link #csv(String, byte[], CsvOptions)}. */
    public JazminWriter csv(byte[] csv) throws IOException {
        return csv(null, csv, null);
    }

    /**
     * Rows for a table from CSV text (RFC 4180, UTF-8): the whole text, with its header. Another text may follow, with
     * a header of its own. The table is the first when null, and the options may be null.
     *
     * <p>The header names the table's columns its fields are of, in any order, and a column it leaves out is null. An
     * unquoted empty field is null, and {@code ""} is the empty text. A value is read as its column's type: an int,
     * a float, true or false, a decimal as its digits, a datetime as ISO 8601 with Z or an offset, binary as Base64,
     * json as JSON text. List and object columns are not read from CSV. The columns a text would make are
     * {@link Jazmin#csvColumns}.
     *
     * @throws JazminValidationException for a value that is not of its column's type, with its line and its column;
     *         for a column the table has not; for text that ends inside quotes
     */
    public JazminWriter csv(String table, byte[] csv, CsvOptions options) throws IOException {
        return text(table, "insert", csv, options);
    }

    /** Rows for the first table from CSV text, read from a stream to its end. The stream is not closed. */
    public JazminWriter csv(InputStream csv) throws IOException {
        return csv(null, csv, null);
    }

    /**
     * As {@link #csv(String, byte[], CsvOptions)}, read from a stream to its end, a piece at a time: text of any size
     * is never held. The stream is not closed. When the stream fails, the text is not whole, and the writer is not
     * finished with what came of it: close it.
     */
    public JazminWriter csv(String table, InputStream csv, CsvOptions options) throws IOException {
        return text(table, "insert", csv, options);
    }

    /**
     * In an append or an update: rows from CSV text that replace the rows with the same values in the key columns
     * of the options, or are added when there are none. As {@link #csv(String, byte[], CsvOptions)}.
     */
    public JazminWriter upsertCsv(String table, byte[] csv, CsvOptions options) throws IOException {
        return text(table, "upsert", csv, options);
    }

    /** As {@link #upsertCsv(String, byte[], CsvOptions)}, read from a stream to its end. The stream is not closed. */
    public JazminWriter upsertCsv(String table, InputStream csv, CsvOptions options) throws IOException {
        return text(table, "upsert", csv, options);
    }

    /** Rows for the first table, or the only one, from a whole JSON document: see {@link #json(String, byte[])}. */
    public JazminWriter json(byte[] json) throws IOException {
        return json(null, json);
    }

    /**
     * Rows for a table from a whole JSON document (spec 10.1, UTF-8): an array of objects, JSON Lines (one object a
     * line), or a single object. The whole document is given in one call, as the core reads JSON whole. The table is
     * the first when null.
     *
     * <p>Each object is a row; a member is a column by its name, read as its column's type, and a member that is no
     * column is left out. A column an object leaves out, or gives null, is null. The columns a JSON document would make
     * are {@link Jazmin#jsonColumns}.
     *
     * @throws JazminValidationException for a value that is not of its column's type, with its row and its column; for
     *         JSON whose bytes are not UTF-8
     */
    public JazminWriter json(String table, byte[] json) throws IOException {
        return json(table, "insert", json, null);
    }

    /** Rows for the first table from a whole JSON document, read from a stream to its end. The stream is not closed. */
    public JazminWriter json(InputStream json) throws IOException {
        return json(null, json);
    }

    /**
     * As {@link #json(String, byte[])}, read from a stream to its end and given whole: the core reads JSON whole, so
     * the whole document is held for the one call. The stream is not closed.
     */
    public JazminWriter json(String table, InputStream json) throws IOException {
        Objects.requireNonNull(json, "json");
        return json(table, "insert", json.readAllBytes(), null);
    }

    /** Rows for the first table from a file of JSON on disk: see {@link #json(String, Path)}. */
    public JazminWriter json(Path json) throws IOException {
        return json(null, json);
    }

    /**
     * As {@link #json(String, byte[])}, for a file of JSON on disk, which is read a block at a time: a file of any size
     * is never held, so the rows of a large file are added with bounded memory.
     *
     * @throws IOException when the file can't be read
     */
    public JazminWriter json(String table, Path json) throws IOException {
        Objects.requireNonNull(json, "json");
        return json(table, "insert", null, json);
    }

    /**
     * In an append or an update: rows from a whole JSON document that replace the rows with the same values in the key
     * columns of the options, or are added when there are none. As {@link #json(String, byte[])}.
     */
    public JazminWriter upsertJson(String table, byte[] json) throws IOException {
        return json(table, "upsert", json, null);
    }

    /** As {@link #upsertJson(String, byte[])}, read from a stream to its end and given whole. The stream is not closed. */
    public JazminWriter upsertJson(String table, InputStream json) throws IOException {
        Objects.requireNonNull(json, "json");
        return json(table, "upsert", json.readAllBytes(), null);
    }

    /** As {@link #upsertJson(String, byte[])}, for a file of JSON on disk, read a block at a time. */
    public JazminWriter upsertJson(String table, Path json) throws IOException {
        Objects.requireNonNull(json, "json");
        return json(table, "upsert", null, json);
    }

    /** Rows for the first table, or the only one, from whole XML bytes: see {@link #xml(String, byte[])}. */
    public JazminWriter xml(byte[] xml) throws IOException {
        return xml(null, xml);
    }

    /**
     * Rows for a table from XML (the canonical tabular shape, UTF-8): a root element whose children are rows, each
     * row's child elements the fields ({@code <jazmin><row><id>1</id><name>Ann</name></row></jazmin>}). The table is
     * the first when null.
     *
     * <p>Each child of the root is a row; a field is a column by its name, read as its column's type, and a field that
     * is no column is left out. A column a row leaves out, or gives empty, is null. The columns XML would make are
     * {@link Jazmin#xmlColumns}.
     *
     * @throws JazminValidationException for a value that is not of its column's type; for XML that is not well formed,
     *         has a DOCTYPE, or whose bytes are not UTF-8
     */
    public JazminWriter xml(String table, byte[] xml) throws IOException {
        return xml(table, "insert", xml, null);
    }

    /** Rows for the first table from XML, read from a stream to its end and given whole. The stream is not closed. */
    public JazminWriter xml(InputStream xml) throws IOException {
        return xml(null, xml);
    }

    /** As {@link #xml(String, byte[])}, read from a stream to its end and given whole. The stream is not closed. */
    public JazminWriter xml(String table, InputStream xml) throws IOException {
        Objects.requireNonNull(xml, "xml");
        return xml(table, "insert", xml.readAllBytes(), null);
    }

    /** Rows for the first table from a file of XML on disk: see {@link #xml(String, Path)}. */
    public JazminWriter xml(Path xml) throws IOException {
        return xml(null, xml);
    }

    /**
     * As {@link #xml(String, byte[])}, for a file of XML on disk, which is read a block at a time: a file of any size
     * is never held, so the rows of a large file are added with bounded memory.
     *
     * @throws IOException when the file can't be read
     */
    public JazminWriter xml(String table, Path xml) throws IOException {
        Objects.requireNonNull(xml, "xml");
        return xml(table, "insert", null, xml);
    }

    /**
     * In an append or an update: rows from XML that replace the rows with the same values in the key columns of the
     * options, or are added when there are none. As {@link #xml(String, byte[])}.
     */
    public JazminWriter upsertXml(String table, byte[] xml) throws IOException {
        return xml(table, "upsert", xml, null);
    }

    /** As {@link #upsertXml(String, byte[])}, read from a stream to its end and given whole. The stream is not closed. */
    public JazminWriter upsertXml(String table, InputStream xml) throws IOException {
        Objects.requireNonNull(xml, "xml");
        return xml(table, "upsert", xml.readAllBytes(), null);
    }

    /** As {@link #upsertXml(String, byte[])}, for a file of XML on disk, read a block at a time. */
    public JazminWriter upsertXml(String table, Path xml) throws IOException {
        Objects.requireNonNull(xml, "xml");
        return xml(table, "upsert", null, xml);
    }

    private JazminWriter text(String table, String how, byte[] csv, CsvOptions options) throws IOException {
        Objects.requireNonNull(csv, "csv");
        String json = options == null ? null : options.writerJson();
        for (int at = 0; at < csv.length; at += PIECE) {
            givenCsv(table, how, csv, at, Math.min(PIECE, csv.length - at), json);
        }
        return givenCsv(table, how, null, 0, 0, json);
    }

    private JazminWriter text(String table, String how, InputStream csv, CsvOptions options) throws IOException {
        Objects.requireNonNull(csv, "csv");
        String json = options == null ? null : options.writerJson();
        byte[] piece = new byte[PIECE];
        for (int count = csv.read(piece); count >= 0; count = csv.read(piece)) {
            givenCsv(table, how, piece, 0, count, json);
        }
        return givenCsv(table, how, null, 0, 0, json);
    }

    /** A piece of CSV text for the C library; no bytes at all (null) says that the text has ended, which CSV has no mark for. */
    private synchronized JazminWriter givenCsv(String table, String how, byte[] csv, int offset, int length, String options) throws IOException {
        MemorySegment writer = open();
        if (csv != null && length == 0) {
            return this;
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = MemorySegment.NULL;
            if (csv != null) {
                data = arena.allocate(length);
                MemorySegment.copy(csv, offset, data, ValueLayout.JAVA_BYTE, 0, length);
            }
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Csv.WRITER.invokeExact(writer, Native.text(arena, table), Native.text(arena, how), data, (long) length,
                        Native.text(arena, options), error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            checked(status, error);
        }
        return this;
    }

    /**
     * JSON for the C library, given whole as bytes or streamed from a file: exactly one of {@code json} and {@code from}
     * is non-null. From a file the C library reads it a block at a time, so a file of any size is never held; the core
     * reads given bytes whole.
     */
    private synchronized JazminWriter json(String table, String how, byte[] json, Path from) throws IOException {
        MemorySegment writer = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment fromPath = Native.text(arena, from == null ? null : from.toString());
            MemorySegment data;
            long length;
            if (from != null) {
                data = MemorySegment.NULL;
                length = 0;
            } else {
                Objects.requireNonNull(json, "json");
                // A non-null place even for no bytes, so the length read is 0, not a NULL that jazmin_writer_json refuses.
                data = arena.allocate(Math.max(1, json.length));
                if (json.length > 0) {
                    MemorySegment.copy(json, 0, data, ValueLayout.JAVA_BYTE, 0, json.length);
                }
                length = json.length;
            }
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Json.WRITER.invokeExact(writer, Native.text(arena, table), Native.text(arena, how), fromPath, data, length, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            checked(status, error);
        }
        return this;
    }

    /**
     * XML for the C library, given whole as bytes or streamed from a file: exactly one of {@code xml} and {@code from}
     * is non-null. From a file the C library reads it a block at a time, so a file of any size is never held; the core
     * reads given bytes whole.
     */
    private synchronized JazminWriter xml(String table, String how, byte[] xml, Path from) throws IOException {
        MemorySegment writer = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment fromPath = Native.text(arena, from == null ? null : from.toString());
            MemorySegment data;
            long length;
            if (from != null) {
                data = MemorySegment.NULL;
                length = 0;
            } else {
                Objects.requireNonNull(xml, "xml");
                // A non-null place even for no bytes, so the length read is 0, not a NULL that jazmin_writer_xml refuses.
                data = arena.allocate(Math.max(1, xml.length));
                if (xml.length > 0) {
                    MemorySegment.copy(xml, 0, data, ValueLayout.JAVA_BYTE, 0, xml.length);
                }
                length = xml.length;
            }
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.Xml.WRITER.invokeExact(writer, Native.text(arena, table), Native.text(arena, how), fromPath, data, length, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            checked(status, error);
        }
        return this;
    }

    private JazminWriter read(String table, String how, InputStream arrow) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        byte[] piece = new byte[PIECE];
        for (int count = arrow.read(piece); count >= 0; count = arrow.read(piece)) {
            given(table, how, piece, 0, count);
        }
        return this;
    }

    private synchronized JazminWriter given(String table, String how, byte[] arrow, int offset, int length) throws IOException {
        Objects.requireNonNull(arrow, "arrow");
        Objects.checkFromIndexSize(offset, length, arrow.length);
        MemorySegment writer = open();
        if (length == 0) {
            return this;
        }
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = arena.allocate(length);
            MemorySegment.copy(arrow, offset, data, ValueLayout.JAVA_BYTE, 0, length);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_ROWS.invokeExact(writer, Native.text(arena, table), Native.text(arena, how), data, (long) length, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            checked(status, error);
        }
        return this;
    }

    /** Stores a file inside the file, from its bytes. A file whose path is stored already takes its place. */
    public synchronized JazminWriter file(FileSpec file, byte[] content) throws IOException {
        Objects.requireNonNull(file, "file");
        Objects.requireNonNull(content, "content");
        MemorySegment writer = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment data = content.length == 0 ? arena.allocate(1) : arena.allocateFrom(ValueLayout.JAVA_BYTE, content);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_FILE.invokeExact(writer, Native.text(arena, file.json()), data, (long) content.length, MemorySegment.NULL, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            checked(status, error);
        }
        return this;
    }

    /** Stores a file inside the file, from a file on disk, which is read a block at a time. */
    public synchronized JazminWriter file(FileSpec file, Path from) throws IOException {
        Objects.requireNonNull(file, "file");
        Objects.requireNonNull(from, "from");
        MemorySegment writer = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_FILE.invokeExact(writer, Native.text(arena, file.json()), MemorySegment.NULL, 0L,
                        Native.text(arena, from.toString()), error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            checked(status, error);
        }
        return this;
    }

    /**
     * Does the work: a new file is ended and put at its path, an append is added to its file, an update writes its
     * file again. The writer takes nothing more, also after an exception; close it.
     */
    public synchronized Written finish() throws IOException {
        MemorySegment writer = open();
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = Native.bufferPlace(arena);
            MemorySegment error = Native.errorPlace(arena);
            int status;
            try {
                status = (int) Native.WRITER_FINISH.invokeExact(writer, out, error);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
            checked(status, error);
            return Written.from(Native.takenText(out));
        }
    }

    public boolean isClosed() {
        return handle.isFreed();
    }

    /** Frees the writer. One that was not finished is given up. Closing it again does nothing. */
    @Override
    public synchronized void close() {
        cleanable.clean();
    }
}
