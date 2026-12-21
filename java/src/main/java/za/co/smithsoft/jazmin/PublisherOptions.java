package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.Map;

/**
 * What a publisher check is given beside the file: a key or a password, only to read the signed facts of an encrypted
 * file, and what the reader holds about withdrawn certificates.
 */
public final class PublisherOptions {
    String key;
    String password;
    private String revocationList;
    private String statusAnswer;
    private String statusNonce;

    public PublisherOptions() {
    }

    public PublisherOptions key(String key) {
        this.key = key;
        return this;
    }

    public PublisherOptions password(String password) {
        this.password = password;
        return this;
    }

    /** A revocation list, as its text. */
    public PublisherOptions revocationList(String revocationList) {
        this.revocationList = revocationList;
        return this;
    }

    /** An online status answer, as its text, and the nonce it was asked with. */
    public PublisherOptions statusAnswer(String answer, String nonce) {
        this.statusAnswer = answer;
        this.statusNonce = nonce;
        return this;
    }

    String json() {
        Map<String, Object> members = new LinkedHashMap<>();
        if (revocationList != null) {
            members.put("revocationList", revocationList);
        }
        if (statusAnswer != null) {
            Map<String, Object> answer = new LinkedHashMap<>();
            answer.put("answer", statusAnswer);
            answer.put("nonce", statusNonce);
            members.put("statusAnswer", answer);
        }
        return members.isEmpty() ? null : Json.write(members);
    }

    @Override
    public String toString() {
        return "PublisherOptions[key=" + (key == null ? "none" : "given") + ", password=" + (password == null ? "none" : "given") + "]";
    }
}
