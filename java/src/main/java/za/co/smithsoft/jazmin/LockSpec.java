package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

/**
 * A lock of a file that is written: stored files and masked columns name it, and are read once it is opened. It is
 * opened with a password, with an unlock token from the owner's key service, or with both.
 *
 * <pre>{@code
 * LockSpec.id("board").password("correct horse");
 * LockSpec.id("pay").unlockToken(Jazmin.newFileUnlockToken()).keyService("https://keys.example.com");
 * }</pre>
 */
public final class LockSpec {
    private final String id;
    private String password;
    private String unlockToken;
    private boolean online;
    private Integer iterations;
    private String keyService;

    private LockSpec(String id) {
        this.id = Objects.requireNonNull(id, "id");
    }

    public static LockSpec id(String id) {
        return new LockSpec(id);
    }

    public LockSpec password(String password) {
        this.password = password;
        return this;
    }

    /** The unlock token ("jzf1-...") the lock is opened with: the owner's key service gives it out. */
    public LockSpec unlockToken(String unlockToken) {
        this.unlockToken = unlockToken;
        return this;
    }

    /** In an update: the lock goes on with the unlock token it has. */
    public LockSpec online() {
        this.online = true;
        return this;
    }

    /** How much work a password guess costs: the library's own number, when not said. */
    public LockSpec iterations(int iterations) {
        this.iterations = iterations;
        return this;
    }

    /** Where a viewer asks for the lock's unlock token. */
    public LockSpec keyService(String url) {
        this.keyService = url;
        return this;
    }

    Map<String, Object> members(SecretSet secrets) {
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("id", id);
        if (password != null) {
            members.put("password", secrets.name(password));
        }
        if (unlockToken != null) {
            members.put("unlockToken", secrets.name(unlockToken));
        }
        if (online) {
            members.put("online", Boolean.TRUE);
        }
        if (iterations != null) {
            members.put("iterations", iterations);
        }
        if (keyService != null) {
            members.put("keyService", keyService);
        }
        return members;
    }

    static List<Object> all(List<LockSpec> locks, SecretSet secrets) {
        List<Object> out = new java.util.ArrayList<>();
        for (LockSpec lock : locks) {
            out.add(lock.members(secrets));
        }
        return out;
    }

    /** Says the lock's id, and never its password or its token. */
    @Override
    public String toString() {
        return "LockSpec[id=" + id + ", password=" + (password == null ? "none" : "given") + ", unlockToken=" + (unlockToken == null ? "none" : "given") + "]";
    }
}
