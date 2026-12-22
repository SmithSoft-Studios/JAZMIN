package za.co.smithsoft.jazmin;

import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * How one table of a shared file is shared.
 *
 * @param table the table's name
 * @param partitionBy the column whose value is a row's partition, or null
 * @param columnGroups the table's column groups, in its order; "*" holds the columns of no named group
 * @param visibleColumnGroups the column groups the key opens
 * @param groupColumns with the owner key, the columns of each column group; else empty
 */
public record TableAccess(String table, String partitionBy, List<String> columnGroups, List<String> visibleColumnGroups, Map<String, List<String>> groupColumns) {
    static TableAccess from(Object json) {
        Map<String, Object> m = Json.object(json);
        Map<String, List<String>> groups = new LinkedHashMap<>();
        if (m.get("groupColumns") != null) {
            for (Map.Entry<String, Object> group : Json.object(m.get("groupColumns")).entrySet()) {
                groups.put(group.getKey(), Json.texts(group.getValue()));
            }
        }
        return new TableAccess(Json.text(m.get("table")), (String) m.get("partitionBy"), Json.texts(m.get("columnGroups")),
                Json.texts(m.get("visibleColumnGroups")), Collections.unmodifiableMap(groups));
    }
}
