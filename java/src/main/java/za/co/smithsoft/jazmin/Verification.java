package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * The result of reading and checking every part of a file.
 *
 * @param checkedBy what the parts were checked with: "checksum", "encryption" or "signature"
 * @param sections how many parts were read
 * @param bytes how many bytes they hold
 * @param unusedBytes bytes of the file that no part uses (versions that appends left behind)
 * @param publisherBytes bytes of a publisher signature
 * @param json everything the library said, as JSON values
 */
public record Verification(String checkedBy, long sections, long bytes, long unusedBytes, long publisherBytes, Map<String, Object> json) {
    static Verification from(Object json) {
        Map<String, Object> m = Json.object(json);
        return new Verification(Json.text(m.get("checkedBy")), Json.whole(m.get("sections")), Json.whole(m.get("bytes")),
                Json.whole(m.get("unusedBytes")), Json.whole(m.get("publisherBytes")), m);
    }
}
