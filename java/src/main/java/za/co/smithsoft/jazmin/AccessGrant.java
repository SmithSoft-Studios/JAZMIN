package za.co.smithsoft.jazmin;

import java.time.Instant;
import java.util.List;
import java.util.Map;

/**
 * One grant of a shared file, as its owner reads it. The grant is named by its key's id: the key itself is never
 * given, and nothing here opens the file.
 *
 * @param keyId the id of the grant's access key, 16 hexadecimal digits
 * @param rows the partitions whose rows the key opens, or null for every one
 * @param columns the column groups the key opens, the groups of its masked columns among them, or null for every one
 * @param label the grant's label, or null
 * @param online whether it is an online key, which opens the file only with an unlock token
 * @param expires when the key expires, or null
 * @param allFiles whether the key opens every file group
 * @param files the file groups the key opens besides those every key does; empty when it names none or all
 * @param edit the key's limit on what it sends back, or null when it has none
 * @param editLost the file's grants have limits and this one's was lost: the key may send nothing until granted again
 * @param editUnreadable the grant has a limit this library cannot read: the key may send nothing
 */
public record AccessGrant(String keyId, List<String> rows, List<String> columns, String label, boolean online, Instant expires, boolean allFiles,
        List<String> files, EditLimit edit, boolean editLost, boolean editUnreadable) {
    static AccessGrant from(Object json) {
        Map<String, Object> m = Json.object(json);
        Object files = m.get("files");
        return new AccessGrant(Json.text(m.get("keyId")), names(m.get("rows")), names(m.get("columns")), (String) m.get("label"),
                "online".equals(m.get("mode")), FileAccess.time(m.get("expires")), "*".equals(files),
                files == null || "*".equals(files) ? List.of() : Json.texts(files), EditLimit.from(m.get("edit")),
                Boolean.TRUE.equals(m.get("editLost")), Boolean.TRUE.equals(m.get("editUnreadable")));
    }

    /** "*" is every one: null. */
    private static List<String> names(Object json) {
        return "*".equals(json) ? null : Json.texts(json);
    }
}
