package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

import org.junit.jupiter.api.Assumptions;
import org.junit.jupiter.api.Test;

/**
 * How the C library is found, and what is said when it is not. Each case starts a Java program of its own, because a
 * program loads the library once.
 */
class LibraryTest {
    /** What the program printed last when it asked for the library's version: the version or the error. */
    static String asked(String library) throws IOException, InterruptedException {
        List<String> command = new ArrayList<>(List.of(Path.of(System.getProperty("java.home"), "bin", "java").toString(),
                "--enable-native-access=ALL-UNNAMED", "-cp", System.getProperty("java.class.path")));
        if (library != null) {
            command.add("-Djazmin.library=" + library);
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

    @Test
    void aJarWithNoLibraryForThisSystemSaysWhatToDo() throws Exception {
        String said = asked(null);
        assertTrue(said.startsWith("refused: This jar has no JAZMIN C library for this system (" + Native.bundledName()[0] + ")"), said);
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
        // Any library of the system that is not JAZMIN's: the C library on Linux. Where none is known, nothing is checked.
        for (String other : List.of("/lib/x86_64-linux-gnu/libc.so.6", "/lib/aarch64-linux-gnu/libc.so.6", "/usr/lib/libSystem.B.dylib",
                "C:\\Windows\\System32\\kernel32.dll")) {
            if (Files.exists(Path.of(other)) || other.endsWith(".dylib") && System.getProperty("os.name").toLowerCase().contains("mac")) {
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
        String[] name = Native.bundledName();
        assertTrue(List.of("linux-x64", "linux-arm64", "macos-x64", "macos-arm64", "windows-x64", "windows-arm64").contains(name[0]), name[0]);
        assertTrue(name[1].contains("jazmin_c"), name[1]);
    }
}
