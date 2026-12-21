package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * A file stored inside a JAZMIN file.
 *
 * @param path its path inside the file, with "/" between the parts
 * @param type its media type, such as "text/html"
 * @param size its size in bytes
 * @param sha256 the SHA-256 of its bytes, as hexadecimal text
 * @param lock the id of the lock it is behind, or null
 * @param actions what viewers may do with it, as JSON values (empty when the file says nothing)
 */
public record StoredFile(String path, String type, long size, String sha256, String lock, Map<String, Object> actions) {
    static StoredFile from(Object json) {
        Map<String, Object> m = Json.object(json);
        return new StoredFile(Json.text(m.get("path")), Json.text(m.get("type")), Json.whole(m.get("size")), Json.text(m.get("sha256")),
                Json.text(m.get("lock")), Json.object(m.get("actions")));
    }
}
