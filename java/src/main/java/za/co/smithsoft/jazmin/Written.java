package za.co.smithsoft.jazmin;

import java.util.List;
import java.util.Map;

/**
 * What {@link JazminWriter#finish} did, table by table: for a new file and an append the tables written to, for an
 * update every table of the file as it is afterwards. {@code json} is the whole answer of the C library.
 */
public record Written(List<TableWritten> tables, String json) {
    /**
     * One table: the rows it has now, and the rows that were inserted, updated and deleted. {@code json} has every
     * member, also those an append adds: appendCount, deletedRowCount and expiredGrantsRemoved.
     */
    public record TableWritten(String table, long rowCount, long inserted, long updated, long deleted, Map<String, Object> json) {
    }

    static Written from(String json) {
        List<TableWritten> tables = Json.list(Json.parse(json)).stream().map(Json::object)
                .map(m -> new TableWritten(Json.text(m.get("table")), Json.whole(m.get("rowCount")), Json.whole(m.get("inserted")), Json.whole(m.get("updated")),
                        Json.whole(m.get("deleted")), m))
                .toList();
        return new Written(tables, json);
    }

    /** The table with this name ("" for a table with no name), or null. */
    public TableWritten table(String name) {
        return tables.stream().filter(table -> table.table().equals(name)).findFirst().orElse(null);
    }
}
