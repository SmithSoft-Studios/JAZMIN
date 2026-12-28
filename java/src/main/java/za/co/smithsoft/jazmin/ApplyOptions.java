package za.co.smithsoft.jazmin;

import java.time.Instant;
import java.util.LinkedHashMap;
import java.util.Map;

/** What a change file is applied with ({@link Jazmin#applyChanges}): the file's key or password, and how. */
public final class ApplyOptions {
    Secret key = Secret.NONE;
    Secret password = Secret.NONE;
    private boolean overwrite;
    private boolean dryRun;
    private String keyId;
    private Instant receivedAt;

    public ApplyOptions() {
    }

    /** The file's key: of a file shared with access keys, its owner key. */
    public ApplyOptions key(String key) {
        this.key = Secret.of(key);
        return this;
    }

    /**
     * The file's key as a {@code char[]}, which can be wiped. The array is consumed: its contents are zeroed once the
     * change file is applied (whether that succeeds or fails), so do not reuse it or these options afterwards.
     */
    public ApplyOptions key(char[] key) {
        this.key = Secret.of(key);
        return this;
    }

    public ApplyOptions password(String password) {
        this.password = Secret.of(password);
        return this;
    }

    /** The file's password as a {@code char[]}, which can be wiped. The array is consumed and zeroed once the change file is applied (see {@link #key(char[])}). */
    public ApplyOptions password(char[] password) {
        this.password = Secret.of(password);
        return this;
    }

    /** Applies the changes that would be held too: the sender's values win. */
    public ApplyOptions overwrite(boolean overwrite) {
        this.overwrite = overwrite;
        return this;
    }

    /** Works out what would be done, and writes nothing. */
    public ApplyOptions dryRun(boolean dryRun) {
        this.dryRun = dryRun;
        return this;
    }

    /** The sender's access key id, when it is known: 16 hexadecimal digits. */
    public ApplyOptions keyId(String keyId) {
        this.keyId = keyId;
        return this;
    }

    /** When the change file arrived: now, when not said. */
    public ApplyOptions receivedAt(Instant at) {
        this.receivedAt = at;
        return this;
    }

    String json() {
        Map<String, Object> members = new LinkedHashMap<>();
        if (overwrite) {
            members.put("overwrite", Boolean.TRUE);
        }
        if (dryRun) {
            members.put("dryRun", Boolean.TRUE);
        }
        if (keyId != null) {
            members.put("keyId", keyId);
        }
        if (receivedAt != null) {
            members.put("receivedAt", receivedAt.toEpochMilli());
        }
        return members.isEmpty() ? null : Json.write(members);
    }

    /** Says which secrets were given, and never what they are. */
    @Override
    public String toString() {
        return "ApplyOptions[key=" + key + ", password=" + password + ", overwrite=" + overwrite + ", dryRun=" + dryRun + "]";
    }
}
