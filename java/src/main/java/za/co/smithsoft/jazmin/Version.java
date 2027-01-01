package za.co.smithsoft.jazmin;

import java.time.Instant;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;

/**
 * One version a file holds (spec 11.3), as {@link JazminReader#versions()} gives it, newest first.
 *
 * @param version the version number: 0 is the full write, <i>k</i> the file after <i>k</i> appends
 * @param writtenAt when this version was written
 * @param note the note given for this version, or null when it has none
 * @param rows each table's live row count at this version (deleted rows excluded), in the file's table order
 */
public record Version(long version, Instant writtenAt, String note, List<TableRows> rows) {
    static Version from(Object json) {
        Map<String, Object> m = Json.object(json);
        List<TableRows> rows = new ArrayList<>();
        for (Object row : Json.list(m.get("rows"))) {
            Map<String, Object> r = Json.object(row);
            rows.add(new TableRows(Json.text(r.get("table")), Json.whole(r.get("rows"))));
        }
        return new Version(Json.whole(m.get("version")), FileDescription.moment(m.get("writtenAt")),
                Json.text(m.get("note")), Collections.unmodifiableList(rows));
    }

    /**
     * A table's live row count at a version.
     *
     * @param table the table's name
     * @param rows the number of live rows (deleted rows excluded)
     */
    public record TableRows(String table, long rows) {}
}
