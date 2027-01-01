package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.Map;

/**
 * What a file is compacted with ({@link Jazmin#compact}): what opens it, and how its rows are stored. These are the
 * file-wide write options; the row and sharing changes an {@link UpdateOptions} takes are refused by a compaction.
 *
 * <p>A file with no key needs no {@link #key} or {@link #password}; a file shared with access keys takes its owner key
 * as {@link #key}.
 */
public final class CompactOptions {
    Secret key = Secret.NONE;
    Secret password = Secret.NONE;
    private String codec;
    private Integer level;
    private Long chunkRows;
    private Long chunkBytes;
    private Boolean compactIndexes;
    private Boolean regroup;
    private String note;

    public CompactOptions() {
    }

    /** The file's key ("jzk1-..."); a file shared with access keys takes its owner key. */
    public CompactOptions key(String key) {
        this.key = Secret.of(key);
        return this;
    }

    /**
     * The file's key as a {@code char[]}, which can be wiped. The array is consumed: its contents are zeroed once the
     * compaction is attempted (whether it succeeds or fails), so do not reuse it or these options afterwards.
     */
    public CompactOptions key(char[] key) {
        this.key = Secret.of(key);
        return this;
    }

    /** The file's password, in place of a key. */
    public CompactOptions password(String password) {
        this.password = Secret.of(password);
        return this;
    }

    /** The file's password as a {@code char[]}, which can be wiped. The array is consumed and zeroed once the compaction is attempted (see {@link #key(char[])}). */
    public CompactOptions password(char[] password) {
        this.password = Secret.of(password);
        return this;
    }

    /** How chunks are compressed: "deflate" (when not said) or "none". */
    public CompactOptions codec(String codec) {
        this.codec = codec;
        return this;
    }

    /** How hard deflate works, 0 to 10. */
    public CompactOptions level(int level) {
        this.level = level;
        return this;
    }

    /** The most rows in a chunk. */
    public CompactOptions chunkRows(long rows) {
        this.chunkRows = rows;
        return this;
    }

    /** The size a chunk aims for, in bytes. */
    public CompactOptions chunkBytes(long bytes) {
        this.chunkBytes = bytes;
        return this;
    }

    /** Stores sorted indexes on whole numbers and dates as differences, which is smaller: see the user guide (3.3). */
    public CompactOptions compactIndexes(boolean compact) {
        this.compactIndexes = compact;
        return this;
    }

    /**
     * Writes each partition's rows together, in their file order (a file shared with access keys, with no sort order or
     * sorted by its partition column first): appends from many keys leave one chunk per append, and regrouping merges
     * them.
     */
    public CompactOptions regroup(boolean regroup) {
        this.regroup = regroup;
        return this;
    }

    /**
     * A note for the version this compaction records (spec 11.3): it appears in {@link JazminReader#versions()}. An
     * empty note is left out. (A compaction collapses the history, so the compacted file is one version again.)
     */
    public CompactOptions note(String note) {
        this.note = note;
        return this;
    }

    /** The options as the C library takes them; no secret is among them. */
    String json() {
        Map<String, Object> members = new LinkedHashMap<>();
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
        if (compactIndexes != null) {
            members.put("compactIndexes", compactIndexes);
        }
        if (regroup != null) {
            members.put("regroup", regroup);
        }
        if (note != null && !note.isEmpty()) {
            members.put("note", note);
        }
        return members.isEmpty() ? null : Json.write(members);
    }

    /** Says which secrets were given, and never what they are. */
    @Override
    public String toString() {
        return "CompactOptions[key=" + key + ", password=" + password + "]";
    }
}
