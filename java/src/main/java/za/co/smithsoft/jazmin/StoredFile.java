package za.co.smithsoft.jazmin;

import java.util.List;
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
 * @param groups the groups that may see it (spec 6.8), for the owner of a shared file and for files that are not
 *     shared; null for a file seen through an access key, which is not told them
 * @param groupActions the owner of a shared file only: each group's own actions, as a map of group name to its
 *     actions object, surfaced only when the groups' actions differ (spec 6.8); null otherwise
 * @param page a page of the document that only some keys know of (spec 6.8), as its settings object; null when the
 *     file is not a page, and for a file that is not shared
 */
public record StoredFile(String path, String type, long size, String sha256, String lock, Map<String, Object> actions,
        List<String> groups, Map<String, Object> groupActions, Map<String, Object> page) {
    static StoredFile from(Object json) {
        Map<String, Object> m = Json.object(json);
        return new StoredFile(Json.text(m.get("path")), Json.text(m.get("type")), Json.whole(m.get("size")), Json.text(m.get("sha256")),
                Json.text(m.get("lock")), Json.object(m.get("actions")),
                m.containsKey("groups") ? Json.texts(m.get("groups")) : null,
                m.containsKey("groupActions") ? Json.object(m.get("groupActions")) : null,
                m.containsKey("page") ? Json.object(m.get("page")) : null);
    }
}
