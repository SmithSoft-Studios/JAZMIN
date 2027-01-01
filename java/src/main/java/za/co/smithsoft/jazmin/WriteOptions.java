package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * What every way of writing takes: the file's key or password, and how its rows are stored. See
 * {@link CreateOptions}, {@link AppendOptions} and {@link UpdateOptions}.
 *
 * @param <T> the options class itself, so that calls chain
 */
public abstract class WriteOptions<T extends WriteOptions<T>> {
    Secret key = Secret.NONE;
    Secret password = Secret.NONE;
    private String codec;
    private Integer level;
    private Long chunkRows;
    private Long chunkBytes;
    private Map<String, Object> metadata;
    private String note;

    WriteOptions() {
    }

    @SuppressWarnings("unchecked")
    final T self() {
        return (T) this;
    }

    /**
     * The file's key ("jzk1-..."): a new file is encrypted with it, and a file that is changed was written with it. A
     * file shared with access keys takes its owner key.
     */
    public T key(String key) {
        this.key = Secret.of(key);
        return self();
    }

    /**
     * The file's key as a {@code char[]}, which can be wiped. The array is consumed: its contents are zeroed once the
     * write is attempted (whether it succeeds or fails), so do not reuse it or these options afterwards.
     */
    public T key(char[] key) {
        this.key = Secret.of(key);
        return self();
    }

    /** The file's password, in place of a key. */
    public T password(String password) {
        this.password = Secret.of(password);
        return self();
    }

    /** The file's password as a {@code char[]}, which can be wiped. The array is consumed and zeroed once the write is attempted (see {@link #key(char[])}). */
    public T password(char[] password) {
        this.password = Secret.of(password);
        return self();
    }

    /** How chunks are compressed: "deflate" (when not said) or "none". */
    public T codec(String codec) {
        this.codec = codec;
        return self();
    }

    /** How hard deflate works, 0 to 10. */
    public T level(int level) {
        this.level = level;
        return self();
    }

    /** The most rows in a chunk. */
    public T chunkRows(long rows) {
        this.chunkRows = rows;
        return self();
    }

    /** The size a chunk aims for, in bytes. */
    public T chunkBytes(long bytes) {
        this.chunkBytes = bytes;
        return self();
    }

    /**
     * The file's metadata: values that JSON has (text, numbers, booleans, null, lists and maps of them). In an append
     * or an update its members replace the file's, or are added to them.
     */
    public T metadata(Map<String, Object> metadata) {
        this.metadata = metadata;
        return self();
    }

    /** The metadata given, or null. For the group writer, which refuses whole-file options. */
    Map<String, Object> metadataOrNull() {
        return metadata;
    }

    /**
     * A note for the version this write records (spec 11.3): it appears in {@link JazminReader#versions()}. An empty
     * note is left out.
     */
    public T note(String note) {
        this.note = note;
        return self();
    }

    /** The members that every way of writing has. */
    void shared(Map<String, Object> members) {
        if (metadata != null) {
            members.put("metadata", metadata);
        }
        if (note != null && !note.isEmpty()) {
            members.put("note", note);
        }
        if (codec != null) {
            members.put("codec", codec);
        }
        if (level != null) {
            members.put("level", level);
        }
        if (chunkRows != null) {
            members.put("chunkRows", chunkRows);
        }
        if (chunkBytes != null) {
            members.put("chunkBytes", chunkBytes);
        }
    }

    /** The options as the C library takes them, with each secret put in the set and named. */
    abstract Map<String, Object> members(SecretSet secrets);

    /** Says which secrets were given, and never what they are. */
    @Override
    public String toString() {
        return getClass().getSimpleName() + "[key=" + key + ", password=" + password + "]";
    }
}
