import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import za.co.smithsoft.jazmin.CompactOptions;
import za.co.smithsoft.jazmin.CompactResult;
import za.co.smithsoft.jazmin.FileInfo;
import za.co.smithsoft.jazmin.FileUnlockTokenInfo;
import za.co.smithsoft.jazmin.Jazmin;
import za.co.smithsoft.jazmin.JazminReader;
import za.co.smithsoft.jazmin.UnlockTokenInfo;

/**
 * The owner's side of a shared file: a key service, and a compaction. The owner holds the owner key; this is what it
 * runs to tell a reader what a file is, to issue the unlock token an online key or lock needs, to find whose grant
 * sent a change file back, and to tidy a file up. A key or a token is never printed: the service hands them to the
 * people who hold the keys.
 *
 * <p>It runs over the shared interop fixtures in spec/fixtures, whose owner key is in keys.json (made up, and published
 * on purpose). Run it from the folder java/:
 *
 * <pre>
 * mvn -q compile
 * java --enable-native-access=ALL-UNNAMED -Djazmin.library=/path/to/libjazmin_c.so -cp target/classes examples/KeyService.java
 * </pre>
 */
public final class KeyService {
    public static void main(String[] arguments) throws Exception {
        Path fixtures = Path.of(arguments.length > 0 ? arguments[0] : "../spec/fixtures");
        String keysJson = Files.readString(fixtures.resolve("keys.json"));
        String ownerKey = member(keysJson, "key");       // the fixtures' owner key (published on purpose)
        String bobsKey = member(keysJson, "bob");         // one of the access keys the fixtures grant

        // 1. What anyone can see with no key: send the file id, with a key's id, to the service.
        FileInfo info = Jazmin.inspect(fixtures.resolve("js-access.jzm"));
        System.out.println("1. inspect(js-access): file id " + info.fileId().length() + " hex digits, encrypted " + info.encrypted()
                + ", access-controlled " + info.accessControlled());

        // 2. A key's id names it to the service, where the key itself is never sent. It is derived from the key alone.
        String bobsId = Jazmin.accessKeyId(bobsKey);
        System.out.println("2. accessKeyId(Bob): " + bobsId + " (" + bobsId.length() + " hex digits)");

        // 3. The online grants' unlock tokens, for a service that stores them. The token itself is not printed.
        Path shared = fixtures.resolve("js-access.jzm");
        List<UnlockTokenInfo> tokens = Jazmin.listUnlockTokens(shared, ownerKey);
        UnlockTokenInfo carol = tokens.get(0);
        System.out.println("3. listUnlockTokens(js-access): " + tokens.size() + " online grant(s); first is " + carol.label()
                + ", expires " + carol.expires() + ", token starts jzu1-: " + carol.token().startsWith("jzu1-"));

        // 4. One token on request, by the key's id, checked against the grant's expiry. It matches the stored one.
        String issued = Jazmin.issueUnlockToken(shared, ownerKey, carol.keyId());
        System.out.println("4. issueUnlockToken(" + carol.label() + "): matches the stored token: " + issued.equals(carol.token()));

        // 5. The access key behind an id, to see whose grant sent a change file back (its id round-trips).
        String carolsKey = Jazmin.accessKeyOf(shared, ownerKey, carol.keyId());
        System.out.println("5. accessKeyOf(" + carol.keyId() + "): gives a jza1- key whose id round-trips: "
                + carol.keyId().equals(Jazmin.accessKeyId(carolsKey)));

        // 6. The online locks' tokens (a password lock has none), and one on request for reader.unlock().
        Path locked = fixtures.resolve("js-locks-access.jzm");
        List<FileUnlockTokenInfo> locks = Jazmin.listFileUnlockTokens(locked, ownerKey);
        System.out.println("6. listFileUnlockTokens(js-locks-access): " + locks.size() + " online lock(s)");
        for (FileUnlockTokenInfo lock : locks) {
            String token = Jazmin.issueFileUnlockToken(locked, ownerKey, lock.lockId());
            System.out.println("     " + lock.lockId() + " (" + lock.kind() + ", at " + lock.keyService() + "); issued token matches: "
                    + token.equals(lock.token()));
        }

        // 7. Tidy a file up: a copy written again in full, with its size before and after. Still readable afterwards.
        Path copy = Files.createTempFile("jazmin-keyservice-", ".jzm");
        Files.copy(fixtures.resolve("js-plain.jzm"), copy, java.nio.file.StandardCopyOption.REPLACE_EXISTING);
        long before = Files.size(copy);
        CompactResult done = Jazmin.compact(copy, new CompactOptions().compactIndexes(true));
        try (JazminReader reader = Jazmin.open(copy)) {
            System.out.println("7. compact(js-plain copy): " + done.rowCount() + " rows, " + before + " -> " + done.bytesAfter()
                    + " bytes; reads " + reader.count() + " rows afterwards");
        }
        Files.delete(copy);
    }

    /** The string value of a top-level member of a flat JSON object, for reading the fixtures' keys.json. */
    private static String member(String json, String name) {
        Matcher matcher = Pattern.compile("\"" + Pattern.quote(name) + "\"\\s*:\\s*\"([^\"]*)\"").matcher(json);
        if (!matcher.find()) {
            throw new IllegalArgumentException("keys.json has no \"" + name + "\"");
        }
        return matcher.group(1);
    }
}
