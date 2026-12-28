package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;

/**
 * What {@link Jazmin#compact} did (spec 11.1): what became of each table, and the file's size before and after, read
 * while the file's lock was held so that they are the version read and the version written. {@code json} is the whole
 * answer of the C library.
 *
 * @param tables each table of the file as it is afterwards, as {@link Written} gives them for an update
 * @param bytesBefore the file's size before, in bytes
 * @param bytesAfter the file's size after, in bytes
 * @param json the whole answer, as the C library gives it
 */
public record CompactResult(List<Written.TableWritten> tables, long bytesBefore, long bytesAfter, String json) {
    static CompactResult from(String json) {
        Map<String, Object> m = Json.object(Json.parse(json));
        List<Written.TableWritten> tables = new ArrayList<>();
        for (Object entry : Json.list(m.get("tables"))) {
            Map<String, Object> t = Json.object(entry);
            tables.add(new Written.TableWritten(Json.text(t.get("table")), Json.whole(t.get("rowCount")), Json.whole(t.get("inserted")),
                    Json.whole(t.get("updated")), Json.whole(t.get("deleted")), t));
        }
        return new CompactResult(Collections.unmodifiableList(tables), Json.whole(m.get("bytesBefore")), Json.whole(m.get("bytesAfter")), json);
    }

    /** The rows of the file's table afterwards: of its first table when it has several, or 0 when it has none. */
    public long rowCount() {
        return tables.isEmpty() ? 0 : tables.get(0).rowCount();
    }

    /** The table with this name ("" for a table with no name), or null. */
    public Written.TableWritten table(String name) {
        return tables.stream().filter(table -> table.table().equals(name)).findFirst().orElse(null);
    }
}
