package za.co.smithsoft.jazmin;

import java.util.List;
import java.util.Map;

/**
 * A key's limit on what it may send back in a change file. Each part that is null leaves that part as the file's
 * document allows it.
 *
 * @param columns the columns the key may set, or null
 * @param add whether the key may add rows, or null
 * @param delete whether the key may delete rows, or null
 */
public record EditLimit(List<String> columns, Boolean add, Boolean delete) {
    static EditLimit from(Object json) {
        if (json == null) {
            return null;
        }
        Map<String, Object> m = Json.object(json);
        return new EditLimit(m.get("columns") == null ? null : Json.texts(m.get("columns")), (Boolean) m.get("add"), (Boolean) m.get("delete"));
    }
}
