package za.co.smithsoft.jazmin;

/**
 * What a file is written again with under another key ({@link Jazmin#rotateKey}): what opens it now, and what will.
 * One of {@link #newKey} and {@link #newPassword}.
 */
public final class RotateOptions {
    String key;
    String password;
    String newKey;
    String newPassword;
    private Integer kdfIterations;

    public RotateOptions() {
    }

    /** The key that opens the file now. */
    public RotateOptions key(String key) {
        this.key = key;
        return this;
    }

    /** The password that opens the file now. */
    public RotateOptions password(String password) {
        this.password = password;
        return this;
    }

    /** The key that will open the file ("jzk1-...", from {@link Jazmin#newKey}). */
    public RotateOptions newKey(String newKey) {
        this.newKey = newKey;
        return this;
    }

    /** The password that will open the file. */
    public RotateOptions newPassword(String newPassword) {
        this.newPassword = newPassword;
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
        return "RotateOptions[key=" + given(key) + ", password=" + given(password) + ", newKey=" + given(newKey) + ", newPassword=" + given(newPassword)
                + (kdfIterations == null ? "" : ", kdfIterations=" + kdfIterations) + "]";
    }

    private static String given(String secret) {
        return secret == null ? "none" : "given";
    }
}
