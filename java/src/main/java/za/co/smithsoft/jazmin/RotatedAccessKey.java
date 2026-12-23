package za.co.smithsoft.jazmin;

import java.time.Instant;

/**
 * The new access key of one grant, after its file got a new owner key ({@link Jazmin#rotateOwnerKey}). Hand
 * {@link #key} (and {@link #unlockToken}) to the person who had the key that {@link #previous} names.
 *
 * @param previous the id of the access key the grant had, 16 hexadecimal digits ({@link AccessGrant#keyId})
 * @param keyId the id of the new access key
 * @param key the new access key ("jza1-...")
 * @param label the grant's label, or null
 * @param online whether it is an online key, which opens the file only with an unlock token
 * @param expires when the key expires, as the old one did, or null
 * @param unlockToken the new unlock token of an online key ("jzu1-..."), or null
 */
public record RotatedAccessKey(String previous, String keyId, String key, String label, boolean online, Instant expires, String unlockToken) {
    /** Says which key this is, and never the key or the token. */
    @Override
    public String toString() {
        return "RotatedAccessKey[previous=" + previous + ", keyId=" + keyId + ", label=" + label + ", online=" + online + ", expires=" + expires + "]";
    }
}
