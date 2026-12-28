package za.co.smithsoft.jazmin;

/**
 * An online lock's unlock token ({@link Jazmin#listFileUnlockTokens}, spec 6.8.1), for a key service that stores them
 * instead of the owner key. {@link #token} is the token itself ("jzf1-..."), for {@link JazminReader#unlock}. A
 * password lock has none, so it is not listed.
 *
 * @param lockId the lock's name
 * @param kind "online" (an unlock token opens it) or "both" (a password or a token)
 * @param keyService where to ask for the token, as the lock names it (spec 6.8.2), or null
 * @param token the unlock token ("jzf1-...")
 */
public record FileUnlockTokenInfo(String lockId, String kind, String keyService, String token) {
    /** Says which lock the token is for, and never the token itself. */
    @Override
    public String toString() {
        return "FileUnlockTokenInfo[lockId=" + lockId + ", kind=" + kind + ", keyService=" + keyService + "]";
    }
}
