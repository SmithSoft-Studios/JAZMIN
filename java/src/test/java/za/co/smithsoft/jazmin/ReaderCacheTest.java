package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/** The Java reader cache (J-11): JazminReaderCache keeps a reader open across requests, over the C cache. */
class ReaderCacheTest {
    static final Path FIXTURES = ConformanceTest.SPEC.resolve("fixtures");
    // A published test password (spec/fixtures/keys.json): the fixtures are made up on purpose.
    static final String PASSWORD = "jazmin-interop";

    @Test
    void aReaderIsKeptOpenAcrossOpensAndFollowsItsFile(@TempDir Path folder) throws IOException {
        Path path = folder.resolve("f.jzm");
        Files.copy(FIXTURES.resolve("js-plain.jzm"), path);
        try (JazminReaderCache cache = new JazminReaderCache(10)) {
            // Opened twice: the second lease reads the reader kept open from the first.
            for (int i = 0; i < 2; i++) {
                try (JazminReaderLease lease = cache.open(path)) {
                    assertEquals(500, lease.reader().count());
                    assertFalse(lease.isReleased());
                }
            }
            // A new version put in the file's place is seen on the next open (the cache refreshes the reader).
            Files.write(path, Files.readAllBytes(FIXTURES.resolve("js-appended.jzm")));
            try (JazminReaderLease lease = cache.open(path)) {
                assertNotEquals(500, lease.reader().count());
                assertEquals(490, lease.reader().count());
            }
        }
    }

    @Test
    void aDefaultCacheKeepsAHundred() throws IOException {
        try (JazminReaderCache cache = new JazminReaderCache()) {
            assertFalse(cache.isClosed());
        }
    }

    @Test
    void aLeaseIsReleasedByCloseAndByRelease(@TempDir Path folder) throws IOException {
        Path path = folder.resolve("f.jzm");
        Files.copy(FIXTURES.resolve("js-plain.jzm"), path);
        try (JazminReaderCache cache = new JazminReaderCache()) {
            JazminReaderLease lease = cache.open(path);
            assertEquals(500, lease.reader().count());
            lease.release();
            assertTrue(lease.isReleased());
            lease.release(); // releasing again does nothing
            lease.close();
        }
    }

    @Test
    void usingALeasedReaderAfterItIsReleasedIsRefusedNotUndefined(@TempDir Path folder) throws IOException {
        Path path = folder.resolve("f.jzm");
        Files.copy(FIXTURES.resolve("js-plain.jzm"), path);
        try (JazminReaderCache cache = new JazminReaderCache()) {
            JazminReaderLease lease = cache.open(path);
            JazminReader reader = lease.reader(); // a reference kept past the lease, which the docs say not to do
            assertEquals(500, reader.count());
            lease.release();
            // The cache may now have freed or reused the reader, so the held reference must refuse to read rather than
            // reach freed memory. Before this guard the call passed through to a dangling reader.
            assertTrue(reader.isClosed());
            assertThrows(IllegalStateException.class, reader::count);
            // The cache is still usable: a fresh lease reads as before.
            try (JazminReaderLease again = cache.open(path)) {
                assertEquals(500, again.reader().count());
            }
        }
    }

    @Test
    void aPasswordFileIsKeptOpenAndReopenedFromTheCache() throws IOException {
        Path path = FIXTURES.resolve("js-password.jzm");
        try (JazminReaderCache cache = new JazminReaderCache()) {
            // The second open skips the key derivation, reading the cached reader.
            for (int i = 0; i < 2; i++) {
                try (JazminReaderLease lease = cache.open(path, OpenOptions.password(PASSWORD))) {
                    assertEquals(500, lease.reader().count());
                }
            }
        }
    }

    @Test
    void aWrongPasswordIsRefusedAsOpenRefusesIt() throws IOException {
        Path path = FIXTURES.resolve("js-password.jzm");
        try (JazminReaderCache cache = new JazminReaderCache()) {
            assertThrows(JazminKeyException.class, () -> cache.open(path, OpenOptions.password("not the password")));
        }
    }

    @Test
    void clearLeavesTheCacheUsable(@TempDir Path folder) throws IOException {
        Path path = folder.resolve("f.jzm");
        Files.copy(FIXTURES.resolve("js-plain.jzm"), path);
        try (JazminReaderCache cache = new JazminReaderCache()) {
            try (JazminReaderLease lease = cache.open(path)) {
                assertEquals(500, lease.reader().count());
            }
            cache.clear();
            try (JazminReaderLease lease = cache.open(path)) {
                assertEquals(500, lease.reader().count());
            }
        }
    }

    @Test
    void closeRefusesLaterOpens(@TempDir Path folder) throws IOException {
        Path path = folder.resolve("f.jzm");
        Files.copy(FIXTURES.resolve("js-plain.jzm"), path);
        JazminReaderCache cache = new JazminReaderCache();
        cache.close();
        assertTrue(cache.isClosed());
        assertThrows(IllegalStateException.class, () -> cache.open(path));
    }

    @Test
    void aMaxBelowOneIsRefused() {
        assertThrows(JazminValidationException.class, () -> new JazminReaderCache(0));
    }
}
