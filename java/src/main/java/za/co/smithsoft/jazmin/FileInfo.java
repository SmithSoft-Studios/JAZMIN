package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * What a file says of itself with no key ({@link Jazmin#inspect}, spec 5.1): its id and what it uses, read from the
 * first 64 bytes. A key service can see what a file is before it is asked for anything. Nothing here is a secret.
 *
 * @param fileId the file's id, 32 hexadecimal digits (send it with a key's id to a key service); a rewrite gives a new one
 * @param version the file format's major version, such as "1.0"
 * @param encrypted whether the file is encrypted (with a key, a password or access keys)
 * @param passwordProtected whether a password opens it
 * @param accessControlled whether it is shared with access keys (an owner key and grants)
 * @param appended whether rows were appended after it was last written whole
 */
public record FileInfo(String fileId, String version, boolean encrypted, boolean passwordProtected, boolean accessControlled, boolean appended) {
    static FileInfo from(String json) {
        Map<String, Object> m = Json.object(Json.parse(json));
        return new FileInfo(Json.text(m.get("fileId")), Json.text(m.get("version")), Json.flag(m.get("encrypted")),
                Json.flag(m.get("passwordProtected")), Json.flag(m.get("accessControlled")), Json.flag(m.get("appended")));
    }
}
