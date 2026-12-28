package za.co.smithsoft.jazmin;

/**
 * What a file is written again with under another key ({@link Jazmin#rotateKey}): what opens it now, and what will.
 * One of {@link #newKey} and {@link #newPassword}.
 */
public final class RotateOptions {
    Secret key = Secret.NONE;
    Secret password = Secret.NONE;
    Secret newKey = Secret.NONE;
    Secret newPassword = Secret.NONE;
    private Integer kdfIterations;

    public RotateOptions() {
    }

    /** The key that opens the file now. */
    public RotateOptions key(String key) {
        this.key = Secret.of(key);
        return this;
    }

    /**
     * The key that opens the file now, as a {@code char[]} that can be wiped. Every {@code char[]} given to these
     * options is consumed: it is zeroed once the rotation is attempted (whether it succeeds or fails), so do not reuse
     * it or these options afterwards.
     */
    public RotateOptions key(char[] key) {
        this.key = Secret.of(key);
        return this;
    }

    /** The password that opens the file now. */
    public RotateOptions password(String password) {
        this.password = Secret.of(password);
        return this;
    }

    /** The password that opens the file now, as a {@code char[]} that can be wiped and is consumed (see {@link #key(char[])}). */
    public RotateOptions password(char[] password) {
        this.password = Secret.of(password);
        return this;
    }

    /** The key that will open the file ("jzk1-...", from {@link Jazmin#newKey}). */
    public RotateOptions newKey(String newKey) {
        this.newKey = Secret.of(newKey);
        return this;
    }

    /** The key that will open the file, as a {@code char[]} that can be wiped and is consumed (see {@link #key(char[])}). */
    public RotateOptions newKey(char[] newKey) {
        this.newKey = Secret.of(newKey);
        return this;
    }

    /** The password that will open the file. */
    public RotateOptions newPassword(String newPassword) {
        this.newPassword = Secret.of(newPassword);
        return this;
    }

    /** The password that will open the file, as a {@code char[]} that can be wiped and is consumed (see {@link #key(char[])}). */
    public RotateOptions newPassword(char[] newPassword) {
        this.newPassword = Secret.of(newPassword);
        return this;
    }

    /** The rounds that make a new password into its key: 600,000 when not said; 1,000 to 10,000,000. */
    public RotateOptions kdfIterations(int iterations) {
        this.kdfIterations = iterations;
        return this;
    }

    String json() {
        return kdfIterations == null ? null : "{\"kdfIterations\":" + kdfIterations + "}";
    }

    /** Says which secrets were given, and never what they are. */
    @Override
    public String toString() {
        return "RotateOptions[key=" + key + ", password=" + password + ", newKey=" + newKey + ", newPassword=" + newPassword
                + (kdfIterations == null ? "" : ", kdfIterations=" + kdfIterations) + "]";
    }
}
