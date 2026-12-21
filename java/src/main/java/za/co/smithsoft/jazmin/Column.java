package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;

/**
 * A column of a table, or a field of an object, or the item of a list.
 *
 * @param name the column's name ("" for the item of a list)
 * @param type "bool", "int", "float", "decimal", "string", "datetime", "binary", "json", "list" or "object"
 * @param nullable whether a row may have no value
 * @param description what the file says the column is, or null
 * @param attributes the file's own notes on the column, as JSON values (empty when none)
 * @param item for a list, what each item is; else null
 * @param fields for an object, its fields; else empty
 */
public record Column(String name, String type, boolean nullable, String description, Map<String, Object> attributes, Column item, List<Column> fields) {
    static Column from(Object json) {
        Map<String, Object> m = Json.object(json);
        String name = Json.text(m.get("name"));
        return new Column(name == null ? "" : name, Json.text(m.get("type")), Json.flag(m.get("nullable")), Json.text(m.get("description")),
                Json.object(m.get("attributes")), m.get("item") == null ? null : from(m.get("item")), list(m.get("fields")));
    }

    static List<Column> list(Object json) {
        List<Column> out = new ArrayList<>();
        for (Object item : Json.list(json)) {
            out.add(from(item));
        }
        return Collections.unmodifiableList(out);
    }
}
