package za.co.smithsoft.jazmin;

import java.nio.file.Path;
import java.time.Instant;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * What a file is opened with: give what it was written with. A file with no key needs none of it.
 *
 * <pre>{@code
 * Jazmin.open(path);                                              // no key
 * Jazmin.open(path, OpenOptions.key("jzk1-..."));                 // the file's key, or an access key ("jza1-...")
 * Jazmin.open(path, OpenOptions.password("correct horse"));
 * Jazmin.open(path, OpenOptions.key(accessKey).unlockToken(token));   // an online key
 * }</pre>
 */
public final class OpenOptions {
    Secret key = Secret.NONE;
    Secret password = Secret.NONE;
    Secret unlockToken = Secret.NONE;
    Instant now;
    Path accessState;
    boolean noAccessState;
    Long asOf;

    public OpenOptions() {
    }

    /** Options with the file's key ("jzk1-...") or an access key ("jza1-..."). */
    public static OpenOptions key(String key) {
        return new OpenOptions().withKey(key);
    }

    /** Options with the file's key or an access key as a {@code char[]}, which is zeroed once the file is opened (see {@link #withKey(char[])}). */
    public static OpenOptions key(char[] key) {
        return new OpenOptions().withKey(key);
    }

    /** Options with the password the file was written with. */
    public static OpenOptions password(String password) {
        return new OpenOptions().withPassword(password);
    }

    /** Options with the password as a {@code char[]}, which is zeroed once the file is opened (see {@link #withPassword(char[])}). */
    public static OpenOptions password(char[] password) {
        return new OpenOptions().withPassword(password);
    }

    public OpenOptions withKey(String key) {
        this.key = Secret.of(key);
        return this;
    }

    /**
     * The file's key or an access key as a {@code char[]}, which can be wiped. The array is consumed: its contents are
     * zeroed once the file is opened (whether the open succeeds or fails), so do not reuse it or these options for a
     * second open.
     */
    public OpenOptions withKey(char[] key) {
        this.key = Secret.of(key);
        return this;
    }

    public OpenOptions withPassword(String password) {
        this.password = Secret.of(password);
        return this;
    }

    /** The password as a {@code char[]}, which can be wiped. The array is consumed and zeroed once the file is opened (see {@link #withKey(char[])}). */
    public OpenOptions withPassword(char[] password) {
        this.password = Secret.of(password);
        return this;
    }

    /** The unlock token ("jzu1-...") an online key needs, from the owner's key service. */
    public OpenOptions unlockToken(String unlockToken) {
        this.unlockToken = Secret.of(unlockToken);
        return this;
    }

    /** The unlock token as a {@code char[]}, which can be wiped. The array is consumed and zeroed once the file is opened (see {@link #withKey(char[])}). */
    public OpenOptions unlockToken(char[] unlockToken) {
        this.unlockToken = Secret.of(unlockToken);
        return this;
    }

    /** The time a key that expires is checked against: the clock, when not given. */
    public OpenOptions now(Instant now) {
        this.now = now;
        return this;
    }

    /**
     * Opens the file as of an earlier version (spec 11.3): the version number from {@link JazminReader#versions()} —
     * 0 is the full write, <i>k</i> the file after <i>k</i> appends. A version past the newest is refused. Without
     * this, the newest version is opened.
     */
    public OpenOptions asOf(long version) {
        this.asOf = version;
        return this;
    }

    /** The folder for the record of when a key that expires last opened the file: one of the user's own, when not given. */
    public OpenOptions accessState(Path folder) {
        this.accessState = folder;
        this.noAccessState = false;
        return this;
    }

    /** Keeps no record of when a key last opened the file, so a clock that was set back is not caught. */
    public OpenOptions withoutAccessState() {
        this.accessState = null;
        this.noAccessState = true;
        return this;
    }

    /** The options the C library takes as JSON. No secret is among them. */
    String json() {
        Map<String, Object> members = new LinkedHashMap<>();
        if (now != null) {
            members.put("now", now.toEpochMilli());
        }
        if (noAccessState) {
            members.put("accessState", Boolean.FALSE);
        } else if (accessState != null) {
            members.put("accessState", accessState.toString());
        }
        if (asOf != null) {
            members.put("asOf", asOf);
        }
        return members.isEmpty() ? null : Json.write(members);
    }

    /** Says which secrets were given, and never what they are. */
    @Override
    public String toString() {
        return "OpenOptions[key=" + key + ", password=" + password + ", unlockToken=" + unlockToken + ", now=" + now
                + ", accessState=" + (noAccessState ? "none" : accessState) + ", asOf=" + asOf + "]";
    }
}
