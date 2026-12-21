package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * A masked column: its values are behind a lock, and until the lock is open the reader gives what the file shows in
 * their place.
 *
 * @param table the table it is in
 * @param column the column's name
 * @param type the type of its values
 * @param group the column group that holds the values
 * @param lock the lock they are behind
 * @param shown the column that holds what is shown in their place, or null when nothing is shown
 * @param unmasked the column that holds the values of rows that are not masked, or null when every row is
 * @param at where the column stands among the table's columns, from 0
 */
public record MaskedColumn(String table, String column, String type, String group, Lock lock, String shown, String unmasked, int at) {
    static MaskedColumn from(Object json) {
        Map<String, Object> m = Json.object(json);
        String table = Json.text(m.get("table"));
        return new MaskedColumn(table == null ? "" : table, Json.text(m.get("column")), Json.text(m.get("type")), Json.text(m.get("group")),
                Lock.from(m.get("lock")), Json.text(m.get("shown")), Json.text(m.get("unmasked")), (int) Json.whole(m.get("at")));
    }
}
