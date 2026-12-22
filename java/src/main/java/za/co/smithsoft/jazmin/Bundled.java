package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.util.List;
import java.util.Locale;

/**
 * The C library that travels inside the jar: one file for each system, at native/&lt;system&gt;/&lt;file&gt; beside
 * these classes. It is copied to a new folder of the temporary folder that only this user can read (where the system
 * has such rights), loaded from there, and removed: at once on Linux and macOS, and by a later program on Windows,
 * which does not let go of a loaded library's file.
 */
final class Bundled {
    /** The start of the name of each folder a copy is put in. */
    static final String FOLDER = "jazmin-native-";
    private static final List<String> FILES = List.of("libjazmin_c.so", "libjazmin_c.dylib", "jazmin_c.dll");
    /** A copy this old is no longer on its way to being loaded: ten minutes. */
    private static final long OLD = 600_000;

    private Bundled() {
    }

    /** The folder of the jar, and the file name, of the C library for this system. */
    static String[] name() {
        return name(System.getProperty("os.name", ""), System.getProperty("os.arch", ""));
    }

    static String[] name(String osName, String osArch) {
        String os = osName.toLowerCase(Locale.ROOT);
        String arch = osArch.toLowerCase(Locale.ROOT);
        String cpu = arch.equals("amd64") || arch.equals("x86_64") ? "x64" : arch.equals("aarch64") || arch.equals("arm64") ? "arm64" : arch;
        if (os.contains("win")) {
            return new String[] {"windows-" + cpu, "jazmin_c.dll"};
        }
        if (os.contains("mac") || os.contains("darwin")) {
            return new String[] {"macos-" + cpu, "libjazmin_c.dylib"};
        }
        return new String[] {"linux-" + cpu, "libjazmin_c.so"};
    }

    /** The jar's library for this system, copied out to be loaded. Call {@link #remove} when it is loaded, or is not. */
    static Path copyOut() throws IOException {
        String[] name = name();
        try (InputStream in = Bundled.class.getResourceAsStream("native/" + name[0] + "/" + name[1])) {
            if (in == null) {
                throw new UnsatisfiedLinkError("This jar has no JAZMIN C library for this system (" + name[0]
                        + "). Build rust/jazmin-c and name the library with the system property jazmin.library");
            }
            Path temporary = Path.of(System.getProperty("java.io.tmpdir"));
            clearOld(temporary, OLD);
            // A new folder with a name nobody can know before, for this user only where the system has such rights:
            // no other user can put a file of their own where the library is loaded from.
            Path folder = Files.createTempDirectory(temporary, FOLDER);
            Path library = folder.resolve(name[1]);
            try {
                Files.copy(in, library);
            } catch (IOException | RuntimeException error) {
                remove(library);
                throw error;
            }
            return library;
        }
    }

    /** Removes a copy and its folder. Where the system still holds the file (Windows, once loaded) they stay for {@link #clearOld}. */
    static void remove(Path library) {
        try {
            Files.deleteIfExists(library);
            Files.deleteIfExists(library.getParent());
        } catch (IOException | RuntimeException held) {
            // A later program clears it.
        }
    }

    /**
     * Removes the copies that earlier programs left in the temporary folder, where their folder is older than
     * {@code olderThan} milliseconds. Only a folder with this library's name, and in it only a file with the
     * library's name, is touched; a copy that a running program has loaded cannot be removed and is left. Gives the
     * number of folders removed.
     */
    static int clearOld(Path temporary, long olderThan) {
        int removed = 0;
        long before = System.currentTimeMillis() - olderThan;
        try (DirectoryStream<Path> folders = Files.newDirectoryStream(temporary, FOLDER + "*")) {
            for (Path folder : folders) {
                try {
                    if (!Files.isDirectory(folder, LinkOption.NOFOLLOW_LINKS) || Files.getLastModifiedTime(folder, LinkOption.NOFOLLOW_LINKS).toMillis() >= before) {
                        continue;
                    }
                    for (String file : FILES) {
                        Path library = folder.resolve(file);
                        if (Files.isRegularFile(library, LinkOption.NOFOLLOW_LINKS)) {
                            Files.delete(library);
                        }
                    }
                    Files.delete(folder); // refused when anything else is in it
                    removed++;
                } catch (IOException | RuntimeException held) {
                    // In use, not ours to remove, or not empty: left as it is.
                }
            }
        } catch (IOException | RuntimeException unreadable) {
            // No temporary folder to look in.
        }
        return removed;
    }
}
