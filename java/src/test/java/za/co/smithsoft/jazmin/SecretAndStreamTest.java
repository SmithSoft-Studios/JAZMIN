package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * The Java conveniences of roadmap item 9: {@link Jazmin#open(InputStream)} and the wipeable {@code char[]} forms of
 * keys, passwords and tokens. Each {@code char[]} overload is proven to open or write the same as its {@code String}
 * form, and to zero the caller's array once the native call is done.
 */
class SecretAndStreamTest {
    @TempDir
    Path folder;

    private static final Path FIXTURES = ReaderTest.FIXTURES;

    private static boolean allZero(char[] array) {
        for (char c : array) {
            if (c != '\0') {
                return false;
            }
        }
        return true;
    }

    @Test
    void openFromAStreamReadsTheSameAsFromAPath() throws IOException {
        Path plain = FIXTURES.resolve("js-plain.jzm");
        long rows;
        FileDescription fromPath;
        try (JazminReader reader = Jazmin.open(plain)) {
            rows = reader.count();
            fromPath = reader.describe();
        }
        // A ByteArrayInputStream (the whole file already in memory).
        try (JazminReader reader = Jazmin.open(new ByteArrayInputStream(Files.readAllBytes(plain)))) {
            assertEquals(rows, reader.count());
            assertEquals(fromPath.tables().get(0).rowCount(), reader.describe().tables().get(0).rowCount());
        }
        // A FileInputStream (read fully into memory, then opened). The stream is read to its end, not closed by open.
        try (InputStream stream = Files.newInputStream(plain); JazminReader reader = Jazmin.open(stream)) {
            assertEquals(rows, reader.count());
        }
        assertThrows(NullPointerException.class, () -> Jazmin.open((InputStream) null));
    }

    @Test
    void openFromAStreamTakesTheSameOptionsAndKey() throws IOException {
        Path encrypted = FIXTURES.resolve("js-files-key.jzm");
        byte[] bytes = Files.readAllBytes(encrypted);
        // Without the key the stream open fails exactly as the path open does.
        assertThrows(JazminKeyException.class, () -> Jazmin.open(new ByteArrayInputStream(bytes)));
        try (JazminReader reader = Jazmin.open(new ByteArrayInputStream(bytes), OpenOptions.key(ReaderTest.key("key")).withoutAccessState())) {
            assertTrue(reader.count() > 0);
        }
    }

    @Test
    void aCharArrayKeyOpensAnEncryptedFileAndIsWipedAfterwards() throws IOException {
        Path encrypted = FIXTURES.resolve("js-files-key.jzm");
        long fromString;
        try (JazminReader reader = Jazmin.open(encrypted, OpenOptions.key(ReaderTest.key("key")).withoutAccessState())) {
            fromString = reader.count();
        }
        char[] key = ReaderTest.key("key").toCharArray();
        try (JazminReader reader = Jazmin.open(encrypted, OpenOptions.key(key).withoutAccessState())) {
            assertEquals(fromString, reader.count());
        }
        assertTrue(allZero(key), "the caller's key array is zeroed once the file is opened");
    }

    @Test
    void aCharArrayPasswordOpensAFileAndIsWipedAfterwards() throws IOException {
        Path password = FIXTURES.resolve("js-password.jzm");
        long fromString;
        try (JazminReader reader = Jazmin.open(password, OpenOptions.password(ReaderTest.key("password")).withoutAccessState())) {
            fromString = reader.count();
        }
        char[] word = ReaderTest.key("password").toCharArray();
        try (JazminReader reader = Jazmin.open(password, OpenOptions.password(word).withoutAccessState())) {
            assertEquals(fromString, reader.count());
        }
        assertTrue(allZero(word), "the caller's password array is zeroed once the file is opened");
        // A wrong password still fails, and its array is wiped all the same.
        char[] wrong = "not the password".toCharArray();
        assertThrows(JazminKeyException.class, () -> Jazmin.open(password, OpenOptions.password(wrong).withoutAccessState()));
        assertTrue(allZero(wrong), "the array is zeroed even when the open fails");
    }

    @Test
    void aCharArrayKeyWritesAndReadsBackAndBothArraysAreWiped() throws IOException {
        String keyText = Jazmin.newKey();
        char[] writeKey = keyText.toCharArray();
        char[] readKey = keyText.toCharArray();
        Path path = folder.resolve("char-key.jzm");
        try (JazminWriter writer = Jazmin.create(path, new CreateOptions().columns(WriterTest.specs(WriterTest.PEOPLE)).key(writeKey))) {
            writer.rows(ArrowData.stream(WriterTest.PEOPLE, WriterTest.people(1, 3))).finish();
        }
        assertTrue(allZero(writeKey), "the key array given to create is zeroed once the write is done");
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(readKey).withoutAccessState())) {
            assertEquals(List.of("1", "2", "3"), WriterTest.values(WriterTest.rows(reader, null, null), "id"));
        }
        assertTrue(allZero(readKey), "the key array given to open is zeroed once the file is opened");
    }

    @Test
    void aCharArrayPasswordWritesAndReadsBackAndBothArraysAreWiped() throws IOException {
        char[] writeWord = "a password nobody else has 7731".toCharArray();
        char[] readWord = "a password nobody else has 7731".toCharArray();
        Path path = folder.resolve("char-password.jzm");
        try (JazminWriter writer = Jazmin.create(path,
                new CreateOptions().columns(WriterTest.specs(WriterTest.PEOPLE)).password(writeWord).kdfIterations(1000))) {
            writer.rows(ArrowData.stream(WriterTest.PEOPLE, WriterTest.people(1, 2))).finish();
        }
        assertTrue(allZero(writeWord), "the password array given to create is zeroed once the write is done");
        try (JazminReader reader = Jazmin.open(path, OpenOptions.password(readWord).withoutAccessState())) {
            assertEquals(2, reader.count());
        }
        assertTrue(allZero(readWord), "the password array given to open is zeroed once the file is opened");
    }

    @Test
    void charArrayGrantAccessKeyLockPasswordAndUnlock() throws IOException {
        String owner = Jazmin.newKey();
        String aliceText = Jazmin.newAccessKey(owner);
        char[] grantKey = aliceText.toCharArray();
        char[] lockPassword = "open sesame".toCharArray();
        Path path = folder.resolve("char-shared.jzm");
        CreateOptions create = new CreateOptions().key(owner)
                .columns(ColumnSpec.of("id", "int"), ColumnSpec.of("card", "string").mask(Mask.lock("cards").showLast(4)))
                .grant(Grant.key(grantKey).allRows().columns("*", "mask.card"))
                .lock(LockSpec.id("cards").password(lockPassword).iterations(1000));
        try (JazminWriter writer = Jazmin.create(path, create)) {
            writer.csv("id,card\n1,4111111111111111\n".getBytes(StandardCharsets.UTF_8)).finish();
        }
        assertTrue(allZero(grantKey), "the access key array given to the grant is zeroed once the write is done");
        assertTrue(allZero(lockPassword), "the lock password array is zeroed once the write is done");
        char[] openKey = aliceText.toCharArray();
        char[] unlockPassword = "open sesame".toCharArray();
        try (JazminReader reader = Jazmin.open(path, OpenOptions.key(openKey).withoutAccessState())) {
            assertTrue(allZero(openKey), "the access key array given to open is zeroed once the file is opened");
            assertArrayEquals("id,card\r\n1,\u2022\u2022\u2022\u20221111\r\n".getBytes(StandardCharsets.UTF_8), exportCsv(reader));
            reader.unlock("cards", unlockPassword, null);
            assertTrue(allZero(unlockPassword), "the unlock password array is zeroed once the call is done");
            assertArrayEquals("id,card\r\n1,4111111111111111\r\n".getBytes(StandardCharsets.UTF_8), exportCsv(reader));
        }
    }

    private static byte[] exportCsv(JazminReader reader) throws IOException {
        try (RowStream csv = reader.exportCsv()) {
            return csv.readAllBytes();
        }
    }
}
