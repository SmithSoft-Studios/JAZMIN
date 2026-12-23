package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.time.temporal.ChronoUnit;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.stream.Stream;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/** New keys for a file: {@link Jazmin#rotateKey} and {@link Jazmin#rotateOwnerKey}. */
class RotateTest {
    @TempDir
    Path folder;

    static final List<Object> WARDS = WriterTest.columnsJson("[{\"name\": \"id\", \"type\": \"int\", \"nullable\": false},"
            + " {\"name\": \"ward\", \"type\": \"string\"}, {\"name\": \"note\", \"type\": \"string\"}]");
    static final List<Object> ROWS = List.of(WriterTest.row("id", "1", "ward", "A", "note", "note 1"), WriterTest.row("id", "2", "ward", "B", "note", "note 2"),
            WriterTest.row("id", "3", "ward", "C", "note", "note 3"));

    CreateOptions wards() {
        return new CreateOptions().columns(WriterTest.specs(WARDS));
    }

    Path written(String name, CreateOptions options) throws IOException {
        Path path = folder.resolve(name);
        try (JazminWriter writer = Jazmin.create(path, options)) {
            writer.rows(ArrowData.stream(WARDS, ROWS)).finish();
        }
        return path;
    }

    static List<Object> ids(Path path, OpenOptions options) throws IOException {
        try (JazminReader reader = Jazmin.open(path, options.withoutAccessState())) {
            return WriterTest.values(WriterTest.rows(reader, null, null), "id");
        }
    }

    List<String> left() throws IOException {
        try (Stream<Path> files = Files.list(folder)) {
            return files.map(file -> file.getFileName().toString()).sorted().toList();
        }
    }

    @Test
    void aFilesKeyIsChangedForAnotherOrAPassword() throws IOException {
        String first = Jazmin.newKey();
        String second = Jazmin.newKey();
        Path path = written("wards.jzm", wards().key(first));
        byte[] before = Files.readAllBytes(path);

        long bytes = Jazmin.rotateKey(path, new RotateOptions().key(first).newKey(second));
        assertEquals(Files.size(path), bytes);
        assertEquals(List.of("1", "2", "3"), ids(path, OpenOptions.key(second)));
        assertThrows(JazminKeyException.class, () -> ids(path, OpenOptions.key(first)));
        // The new version has an id and a salt of its own.
        assertFalse(Arrays.equals(Arrays.copyOfRange(before, 8, 56), Arrays.copyOfRange(Files.readAllBytes(path), 8, 56)));

        Jazmin.rotateKey(path, new RotateOptions().key(second).newPassword("correct horse").kdfIterations(1000));
        assertEquals(List.of("1", "2", "3"), ids(path, OpenOptions.password("correct horse")));
        assertThrows(JazminKeyException.class, () -> ids(path, OpenOptions.key(second)));
        assertThrows(JazminKeyException.class, () -> ids(path, OpenOptions.password("wrong")));
        Jazmin.rotateKey(path, new RotateOptions().password("correct horse").newPassword("battery staple").kdfIterations(1000));
        assertEquals(List.of("1", "2", "3"), ids(path, OpenOptions.password("battery staple")));
        assertThrows(JazminKeyException.class, () -> ids(path, OpenOptions.password("correct horse")));
        Jazmin.rotateKey(path, new RotateOptions().password("battery staple").newKey(first));
        assertEquals(List.of("1", "2", "3"), ids(path, OpenOptions.key(first)));
        assertEquals(List.of("wards.jzm"), left());
    }

    @Test
    void whatANewKeyRefusesLeavesTheFileAsItWasAndNoMessageRepeatsASecret() throws IOException {
        String first = Jazmin.newKey();
        String second = Jazmin.newKey();
        String access = Jazmin.newAccessKey(second);
        Path path = written("wards.jzm", wards().key(first));
        byte[] before = Files.readAllBytes(path);
        Map<RotateOptions, Class<? extends JazminException>> refused = new java.util.LinkedHashMap<>();
        refused.put(new RotateOptions().key(second).newKey(second), JazminKeyException.class);
        refused.put(new RotateOptions().newKey(second), JazminKeyException.class);
        refused.put(new RotateOptions().password("words 7731").newKey(second), JazminKeyException.class);
        refused.put(new RotateOptions().key(first), JazminValidationException.class);
        refused.put(new RotateOptions().key(first).newKey(second).newPassword("words 7731"), JazminValidationException.class);
        refused.put(new RotateOptions().key(first).newKey(access), JazminValidationException.class);
        refused.put(new RotateOptions().key(first).newKey("oops 7731"), JazminKeyException.class); // not a key at all
        refused.put(new RotateOptions().key(first).newPassword("words 7731").kdfIterations(10), JazminValidationException.class);
        refused.put(new RotateOptions().key(first).newPassword("words 7731").kdfIterations(-1), JazminValidationException.class);
        refused.put(null, JazminValidationException.class);
        for (Map.Entry<RotateOptions, Class<? extends JazminException>> entry : refused.entrySet()) {
            JazminException error = assertThrows(entry.getValue(), () -> Jazmin.rotateKey(path, entry.getKey()), String.valueOf(entry.getKey()));
            for (String secret : List.of(first, second, access, "7731")) {
                assertFalse(error.getMessage().contains(secret), error.getMessage());
            }
            assertArrayEquals(before, Files.readAllBytes(path), String.valueOf(entry.getKey()));
        }
        assertEquals("kdfIterations must be from 1000 to 10000000",
                assertThrows(JazminValidationException.class, () -> Jazmin.rotateKey(path, new RotateOptions().key(first).newPassword("w").kdfIterations(10)))
                        .getMessage());
        assertThrows(NullPointerException.class, () -> Jazmin.rotateKey(null, new RotateOptions().key(first).newKey(second)));

        // A file with no key has none to change.
        Path plain = written("plain.jzm", wards());
        assertEquals("The file is not encrypted: it has no key to change",
                assertThrows(JazminValidationException.class, () -> Jazmin.rotateKey(plain, new RotateOptions().newKey(second))).getMessage());
        assertThrows(JazminKeyException.class, () -> Jazmin.rotateOwnerKey(plain, first)); // and is not opened with one

        // Each of the two names the other, as this library names it.
        String owner = Jazmin.newKey();
        Path shared = written("shared.jzm", wards().key(owner).partitionBy("ward").regroup(true));
        assertEquals("A file shared with access keys has an owner key: rotateOwnerKey gives it a new one",
                assertThrows(JazminValidationException.class, () -> Jazmin.rotateKey(shared, new RotateOptions().key(owner).newKey(second))).getMessage());
        assertEquals("The file is not shared with access keys: rotateKey changes its key",
                assertThrows(JazminValidationException.class, () -> Jazmin.rotateOwnerKey(path, first)).getMessage());
        assertArrayEquals(before, Files.readAllBytes(path));
        assertThrows(NullPointerException.class, () -> Jazmin.rotateOwnerKey(shared, null));
        assertThrows(NullPointerException.class, () -> Jazmin.rotateOwnerKey(null, owner));
        assertEquals(List.of("plain.jzm", "shared.jzm", "wards.jzm"), left());

        // What is given is said, and never what it is.
        String said = new RotateOptions().key(first).newPassword("words 7731").kdfIterations(1000).toString();
        assertEquals("RotateOptions[key=given, password=none, newKey=none, newPassword=given, kdfIterations=1000]", said);
    }

    @Test
    void aSharedFileGetsANewOwnerKeyAndNewAccessKeys() throws IOException {
        String owner = Jazmin.newKey();
        String bob = Jazmin.newAccessKey(owner);
        String sally = Jazmin.newAccessKey(owner);
        String token = Jazmin.newUnlockToken();
        Instant until = Instant.now().plus(1, ChronoUnit.DAYS).truncatedTo(ChronoUnit.SECONDS);
        Path path = written("wards.jzm", wards().key(owner).partitionBy("ward").columnGroup("notes", "note").regroup(true)
                .grant(Grant.key(bob).rows("A").columns("*").label("Bob").expires(until).unlockToken(token).editColumns().editAdd(false).editDelete(false))
                .grant(Grant.key(sally).rows("B", "C").allColumns())
                .packageSettings(Map.of("edit", Map.of("key", List.of("id"), "columns", List.of("note")))));
        List<AccessGrant> grants;
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(owner))) {
            grants = reader.access().grants();
        }

        OwnerKeyRotation done = Jazmin.rotateOwnerKey(path, owner);
        String newOwner = done.ownerKey();
        assertTrue(newOwner.startsWith("jzk1-") && !newOwner.equals(owner));
        assertEquals(2, done.accessKeys().size());
        RotatedAccessKey newBob = done.accessKeys().get(0);
        RotatedAccessKey newSally = done.accessKeys().get(1);
        // Each new key says which key it takes the place of, by that key's id, and has what its grant had.
        assertEquals(grants.stream().map(AccessGrant::keyId).toList(), done.accessKeys().stream().map(RotatedAccessKey::previous).toList());
        assertEquals("Bob", newBob.label());
        assertTrue(newBob.online());
        assertEquals(until, newBob.expires());
        assertTrue(newBob.key().startsWith("jza1-") && !List.of(bob, sally).contains(newBob.key()));
        assertTrue(newBob.unlockToken().startsWith("jzu1-") && !newBob.unlockToken().equals(token));
        assertNull(newSally.label());
        assertFalse(newSally.online());
        assertNull(newSally.expires());
        assertNull(newSally.unlockToken());
        assertTrue(newSally.key().startsWith("jza1-") && !List.of(bob, sally, newBob.key()).contains(newSally.key()));
        assertEquals(16, newBob.keyId().length());
        assertNotEquals(newBob.keyId(), newBob.previous());
        // No key and no token is in what is printed of the answer: the ids and the labels are.
        String printed = done + " " + newBob + " " + newSally;
        for (String secret : List.of(newOwner, newBob.key(), newSally.key(), newBob.unlockToken(), "jzk1-", "jza1-", "jzu1-")) {
            assertFalse(printed.contains(secret), printed);
        }
        assertTrue(printed.contains(newBob.previous()) && printed.contains(newSally.keyId()) && printed.contains("Bob"), printed);

        // The old keys and the old token open nothing of it.
        for (OpenOptions old : List.of(OpenOptions.key(owner), OpenOptions.key(bob).unlockToken(token), OpenOptions.key(sally),
                OpenOptions.key(newBob.key()).unlockToken(token))) {
            assertThrows(JazminException.class, () -> ids(path, old));
        }
        assertThrows(JazminUnlockRequiredException.class, () -> ids(path, OpenOptions.key(newBob.key())));
        // The new ones open what the old ones did, until the time they had.
        assertEquals(List.of("1", "2", "3"), ids(path, OpenOptions.key(newOwner)));
        assertEquals(List.of("1"), ids(path, OpenOptions.key(newBob.key()).unlockToken(newBob.unlockToken())));
        assertEquals(List.of("2", "3"), ids(path, OpenOptions.key(newSally.key())));
        assertThrows(JazminAccessExpiredException.class,
                () -> ids(path, OpenOptions.key(newBob.key()).unlockToken(newBob.unlockToken()).now(until.plusSeconds(1))));
        // The owner's list has each grant as it was, under its new key's id.
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(newOwner))) {
            List<AccessGrant> now = reader.access().grants();
            assertEquals(List.of(newBob.keyId(), newSally.keyId()), now.stream().map(AccessGrant::keyId).toList());
            for (int i = 0; i < 2; i++) {
                AccessGrant was = grants.get(i);
                assertEquals(new AccessGrant(now.get(i).keyId(), was.rows(), was.columns(), was.label(), was.online(), was.expires(), was.allFiles(), was.files(),
                        was.edit(), was.editLost(), was.editUnreadable()), now.get(i));
            }
        }
        try (JazminReader his = Jazmin.open(path, OpenOptions.key(newBob.key()).unlockToken(newBob.unlockToken()).withoutAccessState())) {
            assertEquals(newBob.keyId(), his.access().keyId());
            assertEquals(List.of("id", "ward"), his.describe().tables().get(0).columns().stream().map(Column::name).toList());
            // What a key may send back stays as it was: Bob's limit lets him set nothing, Sally has none.
            assertThrows(JazminValidationException.class, () -> his.writeChanges(new Changes().update(WriterTest.row("id", 1, "note", "seen"))));
        }
        try (JazminReader hers = Jazmin.open(path, OpenOptions.key(newSally.key()).withoutAccessState())) {
            assertTrue(hers.writeChanges(new Changes().update(WriterTest.row("id", 2, "note", "seen"))).length > 0);
        }

        // A key of one's own choosing: the grants are followed from the keys they had.
        String chosen = Jazmin.newKey();
        OwnerKeyRotation again = Jazmin.rotateOwnerKey(path, newOwner, chosen);
        assertEquals(chosen, again.ownerKey());
        assertEquals(List.of("1", "2", "3"), ids(path, OpenOptions.key(chosen)));
        assertEquals(List.of(newBob.keyId(), newSally.keyId()), again.accessKeys().stream().map(RotatedAccessKey::previous).toList());
        assertEquals(List.of("2", "3"), ids(path, OpenOptions.key(again.accessKeys().get(1).key())));
        assertThrows(JazminException.class, () -> ids(path, OpenOptions.key(newSally.key())));

        // What is refused leaves the file as it was, and no message repeats a key.
        byte[] before = Files.readAllBytes(path);
        String hers = again.accessKeys().get(1).key();
        assertThrows(JazminKeyException.class, () -> Jazmin.rotateOwnerKey(path, newOwner));
        assertThrows(JazminKeyException.class, () -> Jazmin.rotateOwnerKey(path, hers));
        JazminValidationException refused = assertThrows(JazminValidationException.class, () -> Jazmin.rotateOwnerKey(path, chosen, hers));
        assertEquals("The new key must be an owner key (jzk1-...)", refused.getMessage());
        assertArrayEquals(before, Files.readAllBytes(path));
        assertEquals(List.of("wards.jzm"), left());
    }

    @Test
    void aFileWithNoGrantsGetsANewOwnerKeyAndNoOthers() throws IOException {
        String owner = Jazmin.newKey();
        Path path = written("wards.jzm", wards().key(owner).partitionBy("ward").regroup(true));
        OwnerKeyRotation done = Jazmin.rotateOwnerKey(path, owner);
        assertEquals(List.of(), done.accessKeys());
        assertEquals(List.of("1", "2", "3"), ids(path, OpenOptions.key(done.ownerKey())));
        assertThrows(JazminKeyException.class, () -> ids(path, OpenOptions.key(owner)));
        assertThrows(UnsupportedOperationException.class, () -> done.accessKeys().add(null));
    }
}
