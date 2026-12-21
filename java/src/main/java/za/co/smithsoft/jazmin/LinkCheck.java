package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * A link between two tables, checked against the rows this key sees.
 *
 * @param name the link's name
 * @param rows how many rows of the table it starts from were checked
 * @param empty how many of them have no value to follow
 * @param missing how many point at a row that is not there
 * @param duplicateTargets how many values the table it points to holds more than once
 * @param json everything the library said, with "from", "to", "examples", "duplicateExamples" and "method"
 */
public record LinkCheck(String name, long rows, long empty, long missing, long duplicateTargets, Map<String, Object> json) {
    static LinkCheck from(Object json) {
        Map<String, Object> m = Json.object(json);
        return new LinkCheck(Json.text(m.get("name")), Json.whole(m.get("rows")), Json.whole(m.get("empty")), Json.whole(m.get("missing")),
                Json.whole(m.get("duplicateTargets")), m);
    }
}
