package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.attribute.FileTime;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.stream.Stream;

import org.junit.jupiter.api.Assumptions;
import org.junit.jupiter.api.Test;

/**
 * How the C library is found, and what is said when it is not. Each case starts a Java program of its own, because a
 * program loads the library once.
 */
class LibraryTest {
    /** What the program printed last when it asked for the library's version: the version or the error. */
    static String asked(String library) throws IOException, InterruptedException {
        return asked(library, null, null);
    }

    /** The same, with one more folder of classes (what a jar with the C library inside has) and a temporary folder of its own. */
    static String asked(String library, Path moreClasses, Path temporary) throws IOException, InterruptedException {
        String classes = System.getProperty("java.class.path") + (moreClasses == null ? "" : java.io.File.pathSeparator + moreClasses);
        List<String> command = new ArrayList<>(List.of(Path.of(System.getProperty("java.home"), "bin", "java").toString(),
                "--enable-native-access=ALL-UNNAMED", "-cp", classes));
        if (library != null) {
            command.add("-Djazmin.library=" + library);
        }
        if (temporary != null) {
            command.add("-Djava.io.tmpdir=" + temporary);
        }
        command.add(Probe.class.getName());
        Process process = new ProcessBuilder(command).redirectErrorStream(true).start();
        String said = new String(process.getInputStream().readAllBytes(), StandardCharsets.UTF_8).strip();
        assertEquals(0, process.waitFor(), said);
        return said.substring(said.lastIndexOf('\n') + 1).strip(); // Java itself may print a warning about the library first
    }

    /** The program each case runs. */
    public static final class Probe {
        public static void main(String[] arguments) {
            try {
                System.out.println("version " + Jazmin.version());
            } catch (UnsatisfiedLinkError error) {
                System.out.println("refused: " + error.getMessage());
            }
        }
    }

    @Test
    void theLibraryNamedByTheSystemPropertyIsLoaded() throws Exception {
        assertEquals("version " + Jazmin.version(), asked(System.getProperty("jazmin.library")));
    }

    /** The classes under test are as the repository builds them: with no C library inside (the folder java/natives is empty). */
    private static void noLibraryInside() {
        Assumptions.assumeTrue(Bundled.class.getResource("native/" + Bundled.name()[0] + "/" + Bundled.name()[1]) == null, "these classes have the library inside");
    }

    @Test
    void aJarWithNoLibraryForThisSystemSaysWhatToDo() throws Exception {
        noLibraryInside();
        String said = asked(null);
        assertTrue(said.startsWith("refused: This jar has no JAZMIN C library for this system (" + Bundled.name()[0] + ")"), said);
        assertTrue(said.contains("jazmin.library"), said);
    }

    @Test
    void aFileThatIsNotALibraryIsRefusedByName() throws Exception {
        Path notOne = Files.createTempFile("not-a-library", ".so");
        try {
            Files.writeString(notOne, "not a library");
            String said = asked(notOne.toString());
            assertTrue(said.startsWith("refused: The JAZMIN C library " + notOne + " could not be loaded"), said);
        } finally {
            Files.delete(notOne);
        }
    }

    @Test
    void anotherLibraryIsRefusedByName() throws Exception {
        // Any library of the system that is not JAZMIN's: the C library on Linux, kernel32 on Windows. Where none is
        // known nothing is checked: macOS keeps its own libraries where Java does not open them as files.
        for (String other : List.of("/lib/x86_64-linux-gnu/libc.so.6", "/lib/aarch64-linux-gnu/libc.so.6", "C:\\Windows\\System32\\kernel32.dll")) {
            if (Files.exists(Path.of(other))) {
                String said = asked(other);
                assertEquals("refused: " + other + " is not the JAZMIN C library: it has no jazmin_abi_version", said);
                return;
            }
        }
    }

    @Test
    void aLibraryOfAnotherInterfaceVersionIsRefusedByName() throws Exception {
        // A library that says it is interface version 2, built here with the C compiler. Where there is none the
        // test is skipped, unless JAZMIN_REQUIRE_CC says it must run (CI on Linux).
        Path folder = Files.createTempDirectory("jazmin-other-version");
        Path source = folder.resolve("other.c");
        Path library = folder.resolve("libother.so");
        try {
            Files.writeString(source, "unsigned int jazmin_abi_version(void) { return 2; }\n");
            boolean built;
            try {
                Process compiler = new ProcessBuilder("cc", "-shared", "-fPIC", "-o", library.toString(), source.toString()).redirectErrorStream(true).start();
                compiler.getInputStream().readAllBytes();
                built = compiler.waitFor() == 0;
            } catch (IOException noCompiler) {
                built = false;
            }
            if (!built) {
                assertTrue(!"true".equals(System.getenv("JAZMIN_REQUIRE_CC")), "no C compiler to build the other library with");
                Assumptions.abort("no C compiler here");
            }
            assertEquals("refused: The JAZMIN C library " + library + " has interface version 2, and this Java library was built for version 1", asked(library.toString()));
        } finally {
            Files.deleteIfExists(library);
            Files.deleteIfExists(source);
            Files.delete(folder);
        }
    }

    @Test
    void theNameOfTheBundledLibraryFollowsTheSystem() {
        String[] name = Bundled.name();
        assertTrue(List.of("linux-x64", "linux-arm64", "macos-x64", "macos-arm64", "windows-x64", "windows-arm64").contains(name[0]), name[0]);
        assertTrue(name[1].contains("jazmin_c"), name[1]);
        assertEquals("linux-x64/libjazmin_c.so", String.join("/", Bundled.name("Linux", "amd64")));
        assertEquals("linux-arm64/libjazmin_c.so", String.join("/", Bundled.name("Linux", "aarch64")));
        assertEquals("macos-arm64/libjazmin_c.dylib", String.join("/", Bundled.name("Mac OS X", "aarch64")));
        assertEquals("macos-x64/libjazmin_c.dylib", String.join("/", Bundled.name("Mac OS X", "x86_64")));
        assertEquals("windows-x64/jazmin_c.dll", String.join("/", Bundled.name("Windows 11", "amd64")));
        assertEquals("windows-arm64/jazmin_c.dll", String.join("/", Bundled.name("Windows 11", "aarch64")));
        assertEquals("linux-riscv64/libjazmin_c.so", String.join("/", Bundled.name("Linux", "riscv64"))); // not in any jar: the message names it
    }

    /** A folder of classes with a file in the place where a jar has the C library for this system. */
    private static Path classesWith(Path folder, Path library) throws IOException {
        Path classes = folder.resolve("classes");
        Path inside = classes.resolve("za/co/smithsoft/jazmin/native").resolve(Bundled.name()[0]).resolve(Bundled.name()[1]);
        Files.createDirectories(inside.getParent());
        Files.copy(library, inside);
        return classes;
    }

    private static List<String> names(Path folder) throws IOException {
        try (Stream<Path> entries = Files.list(folder)) {
            return entries.map(entry -> entry.getFileName().toString()).sorted().toList();
        }
    }

    private static void remove(Path folder) throws IOException {
        try (Stream<Path> entries = Files.walk(folder)) {
            for (Path entry : entries.sorted(Comparator.reverseOrder()).toList()) {
                Files.deleteIfExists(entry);
            }
        }
    }

    @Test
    void theLibraryInsideTheJarIsCopiedOutLoadedAndCleared() throws Exception {
        Path folder = Files.createTempDirectory("jazmin-inside-test");
        Path temporary = Files.createDirectory(folder.resolve("tmp"));
        try {
            Path classes = classesWith(folder, Path.of(System.getProperty("jazmin.library")));
            // What an earlier program left an hour ago (on Windows, or when it was stopped half way) is cleared too.
            Path left = Files.createDirectory(temporary.resolve("jazmin-native-left"));
            Files.writeString(left.resolve(Bundled.name()[1]), "an old copy");
            Files.setLastModifiedTime(left, FileTime.fromMillis(System.currentTimeMillis() - 3_600_000));
            assertEquals("version " + Jazmin.version(), asked(null, classes, temporary));
            assertFalse(Files.exists(left));
            // Linux and macOS: the copy is gone as soon as it is loaded. Windows keeps a loaded library's file, so
            // the copy stays until a later program clears it.
            if (java.io.File.separatorChar == '\\') {
                assertEquals(0, Bundled.clearOld(temporary, 600_000));
                Bundled.clearOld(temporary, -1);
            }
            assertEquals(List.of(), names(temporary));
        } finally {
            remove(folder);
        }
    }

    @Test
    void aLibraryInsideTheJarThatCannotBeLoadedSaysWhatToDo() throws Exception {
        Path folder = Files.createTempDirectory("jazmin-inside-test");
        Path temporary = Files.createDirectory(folder.resolve("tmp"));
        Path notOne = Files.writeString(folder.resolve("not-one"), "not a library");
        try {
            noLibraryInside();
            String said = asked(null, classesWith(folder, notOne), temporary);
            assertTrue(said.startsWith("refused: The JAZMIN C library inside this jar (" + Bundled.name()[0] + ") could not be loaded"), said);
            assertTrue(said.contains("jazmin.library") && said.contains("java.io.tmpdir"), said);
            assertEquals(List.of(), names(temporary)); // nothing is left behind
        } finally {
            remove(folder);
        }
    }

    @Test
    void aTemporaryFolderThatCannotBeUsedSaysWhatToDo() throws Exception {
        Path folder = Files.createTempDirectory("jazmin-inside-test");
        try {
            Path classes = classesWith(folder, Path.of(System.getProperty("jazmin.library")));
            String said = asked(null, classes, folder.resolve("not-there"));
            assertTrue(said.startsWith("refused: The JAZMIN C library could not be copied out of the jar to the temporary folder (java.io.tmpdir): "), said);
            assertTrue(said.contains("not-there") && said.contains("jazmin.library"), said);
        } finally {
            remove(folder);
        }
    }

    @Test
    void oldCopiesAreClearedAndNothingElse() throws Exception {
        Path temporary = Files.createTempDirectory("jazmin-clear-test");
        FileTime anHourAgo = FileTime.fromMillis(System.currentTimeMillis() - 3_600_000);
        try {
            Path old = Files.createDirectory(temporary.resolve("jazmin-native-1"));
            Files.writeString(old.resolve("jazmin_c.dll"), "x");
            Path withMore = Files.createDirectory(temporary.resolve("jazmin-native-2"));
            Files.writeString(withMore.resolve("libjazmin_c.so"), "x");
            Files.writeString(withMore.resolve("notes.txt"), "someone's");
            Path young = Files.createDirectory(temporary.resolve("jazmin-native-3"));
            Files.writeString(young.resolve("libjazmin_c.dylib"), "x");
            Path other = Files.createDirectory(temporary.resolve("jazmin-other"));
            Files.writeString(other.resolve("libjazmin_c.so"), "x");
            Path deep = Files.createDirectories(temporary.resolve("jazmin-native-4").resolve("sub"));
            Files.writeString(deep.resolve("libjazmin_c.so"), "x");
            Path aFile = Files.writeString(temporary.resolve("jazmin-native-5"), "a file, not a folder");
            for (Path entry : List.of(old, withMore, other, deep.getParent(), aFile)) {
                Files.setLastModifiedTime(entry, anHourAgo);
            }
            assertEquals(1, Bundled.clearOld(temporary, 600_000));
            assertEquals(List.of("jazmin-native-2", "jazmin-native-3", "jazmin-native-4", "jazmin-native-5", "jazmin-other"), names(temporary));
            assertEquals(List.of("notes.txt"), names(withMore)); // the copy is gone; what is not ours stays, and so the folder
            assertEquals(List.of("libjazmin_c.dylib"), names(young));
            assertTrue(Files.exists(deep.resolve("libjazmin_c.so")));
            assertTrue(Files.exists(other.resolve("libjazmin_c.so")));
            assertEquals(1, Bundled.clearOld(temporary, -1)); // of any age
            assertFalse(Files.exists(young));
            assertEquals(0, Bundled.clearOld(temporary.resolve("not-there"), -1));
        } finally {
            remove(temporary);
        }
    }
}
