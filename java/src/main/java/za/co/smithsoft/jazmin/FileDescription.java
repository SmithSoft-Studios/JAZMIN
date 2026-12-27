package za.co.smithsoft.jazmin;

import java.time.Instant;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;

/**
 * What a file says of itself, as the key that opened it sees it.
 *
 * @param tables the file's tables, in its order
 * @param metadata the file's own notes, as JSON values: a Map of String, Long, Double, Boolean, List, Map and null
 * @param links the links between tables, each a Map with "name", "from" and "to"
 * @param encrypted whether the file is encrypted
 * @param kdfIterations the PBKDF2 rounds of a file encrypted with a password (spec 7.2); null for any other file
 * @param readerFeatures features a reader must know to read the file
 * @param writerFeatures features a writer must know to change the file
 * @param created when the file was written, or null when it does not say
 * @param writtenAt when the file was last appended to; when it was created, if it never was
 */
public record FileDescription(List<Table> tables, Map<String, Object> metadata, List<Map<String, Object>> links, boolean encrypted,
        Long kdfIterations, List<String> readerFeatures, List<String> writerFeatures, Instant created, Instant writtenAt) {
    static FileDescription from(Object json) {
        Map<String, Object> m = Json.object(json);
        List<Table> tables = new ArrayList<>();
        for (Object table : Json.list(m.get("tables"))) {
            tables.add(Table.from(table));
        }
        List<Map<String, Object>> links = new ArrayList<>();
        for (Object link : Json.list(m.get("links"))) {
            links.add(Json.object(link));
        }
        Object kdf = m.get("kdfIterations");
        return new FileDescription(Collections.unmodifiableList(tables), Json.object(m.get("metadata")), Collections.unmodifiableList(links),
                Json.flag(m.get("encrypted")), kdf == null ? null : Json.whole(kdf),
                Json.texts(m.get("readerFeatures")), Json.texts(m.get("writerFeatures")),
                moment(m.get("created")), moment(m.get("writtenAt")));
    }

    static Instant moment(Object json) {
        String text = Json.text(json);
        try {
            return text == null ? null : Instant.parse(text);
        } catch (java.time.format.DateTimeParseException notOne) {
            return null;
        }
    }

    /** The table of this name, or null. */
    public Table table(String name) {
        for (Table table : tables) {
            if (table.name().equals(name)) {
                return table;
            }
        }
        return null;
    }
}
