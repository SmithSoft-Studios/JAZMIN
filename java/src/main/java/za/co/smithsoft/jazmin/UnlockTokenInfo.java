package za.co.smithsoft.jazmin;

import java.time.Instant;

/**
 * An online grant's unlock token ({@link Jazmin#listUnlockTokens}, spec 7.7), for a key service that stores them
 * instead of the owner key. {@link #token} is the token itself ("jzu1-..."): hand it to the person who holds the key,
 * after the service's own checks.
 *
 * @param keyId the access key's id, 16 hexadecimal digits ({@link Jazmin#accessKeyId})
 * @param label the grant's label, or null
 * @param expires when the grant expires, or null
 * @param token the unlock token ("jzu1-...")
 */
public record UnlockTokenInfo(String keyId, String label, Instant expires, String token) {
    /** Says which key the token is for, and never the token itself. */
    @Override
    public String toString() {
        return "UnlockTokenInfo[keyId=" + keyId + ", label=" + label + ", expires=" + expires + "]";
    }
}
