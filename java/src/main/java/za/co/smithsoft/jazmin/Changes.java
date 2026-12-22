package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

/**
 * Rows that the holder of a key wants changed in a file, for {@link JazminReader#writeChanges}: the owner applies
 * them with {@link Jazmin#applyChanges}.
 *
 * <pre>{@code
 * new Changes().update(Map.of("id", 7, "status", "closed")).add(Map.of("id", 9, "status", "new")).delete(Map.of("id", 3));
 * }</pre>
 *
 * <p>A row is its values by column name. A value is as filters have it: a decimal as text, an int as a number or as
 * text, a datetime as ISO 8601 text, binary as Base64.
 */
public final class Changes {
    private final List<Map<String, Object>> update = new ArrayList<>();
    private final List<Map<String, Object>> add = new ArrayList<>();
    private final List<Map<String, Object>> delete = new ArrayList<>();

    public Changes() {
    }

    /** A row to update: its key and the columns that change. */
    public Changes update(Map<String, Object> row) {
        update.add(Objects.requireNonNull(row, "row"));
        return this;
    }

    /** A row to add: its key and the columns it sets. */
    public Changes add(Map<String, Object> row) {
        add.add(Objects.requireNonNull(row, "row"));
        return this;
    }

    /** A row to delete: its key alone. */
    public Changes delete(Map<String, Object> key) {
        delete.add(Objects.requireNonNull(key, "key"));
        return this;
    }

    String json() {
        Map<String, Object> members = new LinkedHashMap<>();
        if (!update.isEmpty()) {
            members.put("update", update);
        }
        if (!add.isEmpty()) {
            members.put("add", add);
        }
        if (!delete.isEmpty()) {
            members.put("delete", delete);
        }
        return Json.write(members);
    }
}
