package za.co.smithsoft.jazmin;

import java.time.Instant;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;

/**
 * How a file is shared with access keys, as the key that opened it is told. With the owner key: every grant, by its
 * key's id. With an access key: what that key is. No key, and nothing a key can be made from, is in it, so it can be
 * shown and logged.
 *
 * @param isOwner whether the file was opened with its owner key
 * @param visiblePartitions the names of the partitions the key opens: every one for the owner
 * @param keyId with an access key, its id, as the owner's grants list it; else null
 * @param online with an access key, whether it is an online key
 * @param expires with an access key, when it expires, or null
 * @param edit with an access key, its limit on what it sends back, or null when it has none
 * @param editLost with an access key, that its limit was lost or cannot be read: it may send nothing
 * @param grants with the owner key, the file's grants in its order; else empty
 * @param tables each table's partition column and column groups
 * @param json all of it, as the JSON text the C library gives
 */
public record FileAccess(boolean isOwner, List<String> visiblePartitions, String keyId, boolean online, Instant expires, EditLimit edit, boolean editLost,
        List<AccessGrant> grants, List<TableAccess> tables, String json) {
    static FileAccess from(String json) {
        Object parsed = Json.parse(json);
        if (parsed == null) {
            return null;
        }
        Map<String, Object> m = Json.object(parsed);
        List<AccessGrant> grants = new ArrayList<>();
        if (m.get("grants") != null) {
            for (Object grant : Json.list(m.get("grants"))) {
                grants.add(AccessGrant.from(grant));
            }
        }
        List<TableAccess> tables = new ArrayList<>();
        for (Object table : Json.list(m.get("tables"))) {
            tables.add(TableAccess.from(table));
        }
        return new FileAccess(Json.flag(m.get("isOwner")), Json.texts(m.get("visiblePartitions")), (String) m.get("keyId"),
                Boolean.TRUE.equals(m.get("online")), time(m.get("expires")), EditLimit.from(m.get("edit")), Boolean.TRUE.equals(m.get("editLost")),
                Collections.unmodifiableList(grants), Collections.unmodifiableList(tables), json);
    }

    /** The table of this name. */
    public TableAccess table(String name) {
        for (TableAccess table : tables) {
            if (table.table().equals(name)) {
                return table;
            }
        }
        throw new JazminValidationException("No table '" + name + "' in this file");
    }

    static Instant time(Object json) {
        return json == null ? null : Instant.parse(Json.text(json));
    }
}
