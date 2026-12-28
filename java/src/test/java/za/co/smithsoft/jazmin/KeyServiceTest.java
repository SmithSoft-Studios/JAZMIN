package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * The owner-side key service (#568) and the dedicated compaction (spec 11.1) through the Java library, over the shared
 * fixtures: what a file says of itself with no key ({@link Jazmin#inspect}), a key's id ({@link Jazmin#accessKeyId}),
 * the unlock tokens of a file's online keys and locks (list/issue), the access key a file grants by its id
 * ({@link Jazmin#accessKeyOf}), and {@link Jazmin#compact}. The fixtures' owner key is spec/fixtures/keys.json#/key,
 * which is published on purpose.
 */
class KeyServiceTest {
    @TempDir
    Path folder;

    static final Path FIXTURES = ConformanceTest.SPEC.resolve("fixtures");

    static Map<String, Object> keys() throws IOException {
        return Json.object(Json.parse(Files.readString(FIXTURES.resolve("keys.json"))));
    }

    static String ownerKey() throws IOException {
        return (String) keys().get("key");
    }

    @Test
    void inspectSaysWhatAFileIsWithNoKey() throws IOException {
        FileInfo plain = Jazmin.inspect(FIXTURES.resolve("js-plain.jzm"));
        assertEquals(32, plain.fileId().length());
        assertTrue(plain.fileId().chars().allMatch(c -> "0123456789abcdef".indexOf(c) >= 0), plain.fileId());
        assertEquals("1.0", plain.version());
        assertFalse(plain.encrypted() || plain.passwordProtected() || plain.accessControlled() || plain.appended());

        FileInfo password = Jazmin.inspect(FIXTURES.resolve("js-password.jzm"));
        assertTrue(password.encrypted() && password.passwordProtected());
        assertFalse(password.accessControlled());

        FileInfo access = Jazmin.inspect(FIXTURES.resolve("js-access.jzm"));
        assertTrue(access.encrypted() && access.accessControlled());
        assertFalse(access.passwordProtected());
    }

    @Test
    void anAccessKeysIdIs16StableHexDigits() throws IOException {
        String bob = (String) keys().get("bob");
        assertEquals("b0c526483f3bd767", Jazmin.accessKeyId(bob));
        assertEquals(Jazmin.accessKeyId(bob), Jazmin.accessKeyId(bob));
        // A key that is not an access key is refused, and no message repeats the input.
        JazminValidationException refused = assertThrows(JazminValidationException.class, () -> Jazmin.accessKeyId("jzk1-not-an-access-key"));
        assertFalse(refused.getMessage().contains("jzk1-not-an-access-key"), refused.getMessage());
        assertThrows(NullPointerException.class, () -> Jazmin.accessKeyId(null));
    }

    @Test
    void theOwnerIssuesAndListsTheUnlockTokensOfOnlineKeys() throws IOException {
        Path access = FIXTURES.resolve("js-access.jzm");
        String owner = ownerKey();
        String carol = "7885e28aafacc91a"; // js-access.jzm grants Carol an online key, label "Carol", expires 2099

        List<UnlockTokenInfo> listed = Jazmin.listUnlockTokens(access, owner);
        UnlockTokenInfo entry = listed.stream().filter(t -> t.keyId().equals(carol)).findFirst().orElse(null);
        assertNotNull(entry, "Carol's online key was not listed");
        assertEquals("Carol", entry.label());
        assertNotNull(entry.expires());
        assertEquals(2099, entry.expires().atZone(java.time.ZoneOffset.UTC).getYear());
        assertTrue(entry.token().startsWith("jzu1-"));

        // The listed token and the one issued on its own agree; the token is not in the record's toString.
        String issued = Jazmin.issueUnlockToken(access, owner, carol);
        assertEquals(entry.token(), issued);
        assertFalse(entry.toString().contains(entry.token()), entry.toString());
        assertTrue(entry.toString().contains(carol));

        // By the key itself, not only its id, gives the same token.
        String carolKey = Jazmin.accessKeyOf(access, owner, carol);
        assertTrue(carolKey.startsWith("jza1-"));
        assertEquals(carol, Jazmin.accessKeyId(carolKey));
        assertEquals(issued, Jazmin.issueUnlockToken(access, owner, carolKey));

        // The owner key is required, and a key with no grant here is refused.
        assertThrows(JazminException.class, () -> Jazmin.listUnlockTokens(access, Jazmin.newKey()));
        assertThrows(JazminValidationException.class, () -> Jazmin.issueUnlockToken(access, owner, Jazmin.newAccessKey(owner)));
    }

    @Test
    void theOwnerIssuesAndListsTheUnlockTokensOfOnlineLocks() throws IOException {
        Path locked = FIXTURES.resolve("js-locks-access.jzm"); // board (both), payroll (online), contracts (password)
        String owner = ownerKey();

        List<FileUnlockTokenInfo> listed = Jazmin.listFileUnlockTokens(locked, owner);
        Map<String, FileUnlockTokenInfo> byId = new java.util.HashMap<>();
        for (FileUnlockTokenInfo lock : listed) {
            byId.put(lock.lockId(), lock);
        }
        assertEquals(java.util.Set.of("board", "payroll"), byId.keySet()); // a password lock (contracts) has no token

        assertEquals("online", byId.get("payroll").kind());
        assertEquals("https://pay.example/unlock", byId.get("payroll").keyService());
        assertEquals("both", byId.get("board").kind());
        assertTrue(byId.get("payroll").token().startsWith("jzf1-"));

        String issued = Jazmin.issueFileUnlockToken(locked, owner, "payroll");
        assertEquals(byId.get("payroll").token(), issued);
        assertFalse(byId.get("payroll").toString().contains(issued), byId.get("payroll").toString());

        // A password lock has no token, and a lock that is not there is refused.
        assertThrows(JazminValidationException.class, () -> Jazmin.issueFileUnlockToken(locked, owner, "contracts"));
        assertThrows(JazminValidationException.class, () -> Jazmin.issueFileUnlockToken(locked, owner, "no-such-lock"));
    }

    @Test
    void compactWritesAFileAgainInFullAndItStaysReadable() throws IOException {
        // A plain file: no key, no options. The size is read while the lock is held, and the rows are kept.
        Path plain = folder.resolve("plain.jzm");
        Files.copy(FIXTURES.resolve("js-plain.jzm"), plain);
        long before = Files.size(plain);
        CompactResult done = Jazmin.compact(plain);
        assertEquals(List.of(""), done.tables().stream().map(Written.TableWritten::table).toList());
        assertEquals(500, done.rowCount());
        assertEquals(before, done.bytesBefore());
        assertEquals(Files.size(plain), done.bytesAfter());
        try (JazminReader reader = Jazmin.open(plain)) {
            assertEquals(500, reader.count());
        }

        // A password file, with a write option: opened by its password and read back by it.
        String password = (String) keys().get("password");
        Path secret = folder.resolve("pw.jzm");
        Files.copy(FIXTURES.resolve("js-password.jzm"), secret);
        CompactResult pw = Jazmin.compact(secret, new CompactOptions().password(password).compactIndexes(true));
        assertEquals(500, pw.rowCount());
        assertTrue(pw.bytesAfter() > 0);
        try (JazminReader reader = Jazmin.open(secret, OpenOptions.password(password).withoutAccessState())) {
            assertEquals(500, reader.count());
        }

        // A shared file compacts with its owner key, and the owner reads the same rows afterwards.
        String owner = ownerKey();
        Path shared = folder.resolve("access.jzm");
        Files.copy(FIXTURES.resolve("js-access.jzm"), shared);
        long rowsBefore;
        try (JazminReader reader = Jazmin.open(shared, OpenOptions.key(owner).withoutAccessState())) {
            rowsBefore = reader.count();
        }
        CompactResult sharedDone = Jazmin.compact(shared, new CompactOptions().key(owner));
        assertEquals(rowsBefore, sharedDone.rowCount());
        assertTrue(sharedDone.bytesAfter() > 0);
        try (JazminReader reader = Jazmin.open(shared, OpenOptions.key(owner).withoutAccessState())) {
            assertEquals(rowsBefore, reader.count());
        }
    }
}
