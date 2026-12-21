package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * An export shape saved in the file.
 *
 * @param name its name: give it to {@link JazminReader#exportSaved}
 * @param description what it is for, or null
 * @param isDefault whether it is the one viewers offer first
 * @param table the table it reads, or null for the file's first
 * @param shape the shape, as JSON text
 */
public record SavedShape(String name, String description, boolean isDefault, String table, String shape) {
    static SavedShape from(Object json) {
        Map<String, Object> m = Json.object(json);
        return new SavedShape(Json.text(m.get("name")), Json.text(m.get("description")), Json.flag(m.get("default")), Json.text(m.get("table")),
                Json.write(m.get("shape")));
    }
}
