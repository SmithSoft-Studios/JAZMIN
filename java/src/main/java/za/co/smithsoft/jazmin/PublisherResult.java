package za.co.smithsoft.jazmin;

import java.util.Map;

/**
 * Who published a file. An unsigned file, a bad signature and a damaged file are answers here, not exceptions.
 *
 * @param status "certified", "withdrawn", "superseded", "signed", "none", "invalid", "changed" or "not-verified"
 * @param reason why, for a status that needs one; else null
 * @param publisher who signed, as the certificate says ("name", "organization", "registration", "country", "domain",
 *     "kind"): given for a certified result only, else empty
 * @param factsNeedKey whether the signed facts are encrypted and no key that reads them was given
 * @param json everything the library said, as JSON values: also "code", "documentKind", "credential", "signedAt",
 *     "timestamp", "cosigners", "facts", "statusAnswer" and "checkedAt"
 */
public record PublisherResult(String status, String reason, Map<String, Object> publisher, boolean factsNeedKey, Map<String, Object> json) {
    static PublisherResult from(Object json) {
        Map<String, Object> m = Json.object(json);
        return new PublisherResult(Json.text(m.get("status")), Json.text(m.get("reason")), Json.object(m.get("publisher")),
                Json.flag(m.get("factsNeedKey")), m);
    }

    /** Whether a trusted root vouches for the publisher. */
    public boolean certified() {
        return "certified".equals(status);
    }
}
