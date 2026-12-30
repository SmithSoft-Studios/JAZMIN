package jazmin

import (
	"embed"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

// embeddedLibraries holds one JAZMIN C library per system, at natives/<system>/<file>, put there when the module is
// built for release: CI builds rust/jazmin-c for each system and fills the folder before it builds and tests the
// module (.github/workflows/go-package.yml), and the owner's release does the same. A plain checkout of the repository
// has none — only natives/README.md, so the embed still compiles — and the library is then found through the
// JAZMIN_LIBRARY environment variable instead (load, native.go). The embedded file for the running system is copied
// out to a folder of the user's own and loaded from there, so a user needs no C compiler and sets nothing, exactly as
// the Java jar does (docs/design/go.md, option A).
//
//go:embed natives
var embeddedLibraries embed.FS

// errNoBundle means this build carries no embedded library for the running system. load turns it into a message that
// names the system and points at JAZMIN_LIBRARY.
var errNoBundle = errors.New("jazmin: no embedded C library for this system")

// folderPrefix starts the name of each folder a copy of the library is put in. A later run clears the folders an
// earlier one left (clearOld); the shared prefix is how it finds them.
const folderPrefix = "jazmin-native-"

// staleAfter marks a copy no longer on its way to being loaded, so a later run may remove it: ten minutes, as in Java.
const staleAfter = 10 * time.Minute

// libraryFiles is every name the C library goes by, across systems: used to clear an old copy without first knowing
// which system left it.
var libraryFiles = []string{"libjazmin_c.so", "libjazmin_c.dylib", "jazmin_c.dll"}

// bundledName gives the folder and file name of the embedded library for a GOOS/GOARCH, in the <system>/<file> scheme
// the libraries are stored under (the same as the Java jar). ok is false for a system the scheme has no name for, so
// no library is ever embedded for it.
func bundledName(goos, goarch string) (system, file string, ok bool) {
	var cpu string
	switch goarch {
	case "amd64":
		cpu = "x64"
	case "arm64":
		cpu = "arm64"
	default:
		return "", "", false
	}
	switch goos {
	case "windows":
		return "windows-" + cpu, "jazmin_c.dll", true
	case "darwin":
		return "macos-" + cpu, "libjazmin_c.dylib", true
	case "linux":
		return "linux-" + cpu, "libjazmin_c.so", true
	default:
		return "", "", false
	}
}

// copyOutBundled writes the embedded library for the running system to a new folder of the temporary folder and
// returns its path and a function to remove it. The caller loads the library and then calls the function, whether the
// load worked or not: on Linux and macOS the file goes at once (a loaded library keeps its inode); on Windows, which
// holds a loaded library's file, the removal does nothing and a later run clears the folder (clearOld). It returns
// errNoBundle when this build has no library for the running system.
func copyOutBundled() (path string, cleanup func(), err error) {
	system, file, ok := bundledName(runtime.GOOS, runtime.GOARCH)
	if !ok {
		return "", nil, errNoBundle
	}
	data, err := embeddedLibraries.ReadFile("natives/" + system + "/" + file)
	if err != nil {
		return "", nil, errNoBundle
	}
	temporary := os.TempDir()
	clearOld(temporary, staleAfter)
	// A new folder with a name nobody can know beforehand, so no other user can place a file of their own where the
	// library is loaded from.
	folder, err := os.MkdirTemp(temporary, folderPrefix)
	if err != nil {
		return "", nil, fmt.Errorf("jazmin: no folder to copy the C library out to: %w", err)
	}
	library := filepath.Join(folder, file)
	if err := os.WriteFile(library, data, 0o755); err != nil {
		removeCopy(library)
		return "", nil, fmt.Errorf("jazmin: the C library could not be written to %q: %w", library, err)
	}
	return library, func() { removeCopy(library) }, nil
}

// removeCopy deletes a copied library and its folder, ignoring the error where the system still holds the file
// (Windows, once loaded): a later run clears it (clearOld).
func removeCopy(library string) {
	_ = os.Remove(library)
	_ = os.Remove(filepath.Dir(library))
}

// clearOld removes the folders that earlier runs left in the temporary folder, where a folder is older than olderThan
// and holds only a copy of the library. A folder whose library a running program still holds (Windows) cannot be
// removed and is left. It returns how many folders it removed.
func clearOld(temporary string, olderThan time.Duration) int {
	entries, err := os.ReadDir(temporary)
	if err != nil {
		return 0
	}
	cutoff := time.Now().Add(-olderThan)
	removed := 0
	for _, entry := range entries {
		if !entry.IsDir() || !strings.HasPrefix(entry.Name(), folderPrefix) {
			continue
		}
		info, err := entry.Info()
		if err != nil || info.ModTime().After(cutoff) {
			continue
		}
		folder := filepath.Join(temporary, entry.Name())
		for _, file := range libraryFiles {
			_ = os.Remove(filepath.Join(folder, file))
		}
		if os.Remove(folder) == nil { // refused when anything else is in it
			removed++
		}
	}
	return removed
}
