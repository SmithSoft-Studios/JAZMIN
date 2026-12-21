package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * A lock on stored files or masked columns: something more than the key is needed to open it.
 *
 * @param id the lock's name
 * @param kind "password", "online" (an unlock token) or "both"
 * @param unlocked whether it is open in this reader
 * @param keyService where to ask for its unlock token, as the file says it, or null
 */
public record Lock(String id, String kind, boolean unlocked, String keyService) {
    static Lock from(Object json) {
        Map<String, Object> m = Json.object(json);
        Object service = m.get("keyService");
        return new Lock(Json.text(m.get("id")), Json.text(m.get("kind")), Json.flag(m.get("unlocked")),
                service == null || service instanceof String ? (String) service : Json.write(service));
    }
}
