package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;

/**
 * A table of a file, as the key that opened it sees it.
 *
 * @param name the table's name; a file's only table may have none, and its name is then ""
 * @param columns the columns this key sees
 * @param rowCount the rows this key sees
 * @param sortedBy the columns the rows are ordered by (empty when the table has no order)
 * @param sort the same order with how text is compared, key by key
 * @param indexes the table's indexes
 */
public record Table(String name, List<Column> columns, long rowCount, List<String> sortedBy, List<SortKey> sort, List<Index> indexes) {
    static Table from(Object json) {
        Map<String, Object> m = Json.object(json);
        List<String> sortedBy = Json.texts(m.get("sortedBy"));
        List<SortKey> sort = new ArrayList<>();
        for (Object key : Json.list(m.get("sort"))) {
            Map<String, Object> k = Json.object(key);
            sort.add(new SortKey(Json.text(k.get("column")), Json.flag(k.get("nocase")), Json.flag(k.get("natural"))));
        }
        if (sort.isEmpty()) {
            for (String column : sortedBy) {
                sort.add(new SortKey(column, false, false));
            }
        }
        List<Index> indexes = new ArrayList<>();
        for (Object index : Json.list(m.get("indexes"))) {
            Map<String, Object> i = Json.object(index);
            indexes.add(new Index(Json.text(i.get("column")), Json.text(i.get("kind"))));
        }
        String name = Json.text(m.get("name"));
        return new Table(name == null ? "" : name, Column.list(m.get("columns")), Json.whole(m.get("rowCount")), sortedBy,
                Collections.unmodifiableList(sort), Collections.unmodifiableList(indexes));
    }

    /** The column of this name, or null. */
    public Column column(String name) {
        for (Column column : columns) {
            if (column.name().equals(name)) {
                return column;
            }
        }
        return null;
    }
}
