package za.co.smithsoft.jazmin;

import java.util.List;

/**
 * The new keys of a shared file ({@link Jazmin#rotateOwnerKey}). This is the only record of them: keep the owner key,
 * and hand each person their new access key.
 *
 * @param ownerKey the new owner key ("jzk1-...")
 * @param accessKeys the new access key of each grant, in the file's order of grants; a grant whose time had passed
 *        has none
 */
public record OwnerKeyRotation(String ownerKey, List<RotatedAccessKey> accessKeys) {
    public OwnerKeyRotation {
        accessKeys = List.copyOf(accessKeys);
    }

    /** Says which keys were replaced, and never a key or a token. */
    @Override
    public String toString() {
        return "OwnerKeyRotation[accessKeys=" + accessKeys + "]";
    }
}
