package za.co.smithsoft.jazmin;

import java.util.List;
import java.util.Map;

/**
 * What applying a change file did ({@link Jazmin#applyChanges}).
 *
 * @param sender the sender's access key id, or null in a file that is not shared
 * @param fileChanged whether the change file was made on another version of the file
 * @param updated rows updated
 * @param added rows added
 * @param deleted rows deleted
 * @param conflicts changes that were held, not applied: the row changed since the sender's copy, an added row's key
 *        is there already, or the row is gone. Each has op, key, kind and, for a changed row, columns (name, before,
 *        wanted, now)
 * @param refused changes the document or the sender's grant does not allow: op, key and reason
 * @param json the whole answer of the C library
 */
public record Applied(String sender, boolean fileChanged, long updated, long added, long deleted, List<Map<String, Object>> conflicts,
        List<Map<String, Object>> refused, Map<String, Object> json) {
    static Applied from(Object parsed) {
        Map<String, Object> m = Json.object(parsed);
        return new Applied(Json.text(m.get("sender")), Json.flag(m.get("fileChanged")), Json.whole(m.get("updated")), Json.whole(m.get("added")),
                Json.whole(m.get("deleted")), Json.list(m.get("conflicts")).stream().map(Json::object).toList(),
                Json.list(m.get("refused")).stream().map(Json::object).toList(), m);
    }
}
