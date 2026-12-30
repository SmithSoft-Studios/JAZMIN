package jazmin

import (
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"testing"
	"time"
)

func TestBundledName(t *testing.T) {
	cases := []struct {
		goos, goarch, system, file string
		ok                         bool
	}{
		{"linux", "amd64", "linux-x64", "libjazmin_c.so", true},
		{"linux", "arm64", "linux-arm64", "libjazmin_c.so", true},
		{"darwin", "amd64", "macos-x64", "libjazmin_c.dylib", true},
		{"darwin", "arm64", "macos-arm64", "libjazmin_c.dylib", true},
		{"windows", "amd64", "windows-x64", "jazmin_c.dll", true},
		{"linux", "386", "", "", false},
		{"plan9", "amd64", "", "", false},
	}
	for _, c := range cases {
		system, file, ok := bundledName(c.goos, c.goarch)
		if ok != c.ok || system != c.system || file != c.file {
			t.Errorf("bundledName(%q, %q) = (%q, %q, %v), want (%q, %q, %v)",
				c.goos, c.goarch, system, file, ok, c.system, c.file, c.ok)
		}
	}
}

func TestClearOld(t *testing.T) {
	dir := t.TempDir()
	long := time.Now().Add(-time.Hour)

	// An old copy of the library: clearOld removes it.
	oldFolder := filepath.Join(dir, folderPrefix+"old")
	writeFolder(t, oldFolder, "jazmin_c.dll")
	chtimes(t, oldFolder, long)

	// A fresh copy, still on its way to being loaded: clearOld leaves it.
	freshFolder := filepath.Join(dir, folderPrefix+"fresh")
	writeFolder(t, freshFolder, "jazmin_c.dll")

	// An old folder that is not ours (wrong prefix): left alone.
	otherFolder := filepath.Join(dir, "not-jazmin")
	writeFolder(t, otherFolder, "jazmin_c.dll")
	chtimes(t, otherFolder, long)

	if removed := clearOld(dir, 10*time.Minute); removed != 1 {
		t.Errorf("clearOld removed %d folders, want 1", removed)
	}
	if _, err := os.Stat(oldFolder); !os.IsNotExist(err) {
		t.Errorf("the old copy was not removed")
	}
	if _, err := os.Stat(freshFolder); err != nil {
		t.Errorf("the fresh copy was removed: %v", err)
	}
	if _, err := os.Stat(otherFolder); err != nil {
		t.Errorf("an unrelated folder was removed: %v", err)
	}
}

// TestCopyOutBundled checks the copy-out against whichever libraries this build embeds. A plain checkout embeds none,
// so copyOutBundled reports errNoBundle; a build that CI or a release filled embeds the running system's library, so
// it copies out one that exists and is not empty. Both are correct; the test asserts the case that holds.
func TestCopyOutBundled(t *testing.T) {
	system, file, ok := bundledName(runtime.GOOS, runtime.GOARCH)
	embedded := false
	if ok {
		if _, err := embeddedLibraries.ReadFile("natives/" + system + "/" + file); err == nil {
			embedded = true
		}
	}

	path, cleanup, err := copyOutBundled()
	if !embedded {
		if !errors.Is(err, errNoBundle) {
			t.Fatalf("with no embedded library, copyOutBundled error = %v, want errNoBundle", err)
		}
		return
	}
	if err != nil {
		t.Fatalf("copyOutBundled: %v", err)
	}
	defer cleanup()
	info, err := os.Stat(path)
	if err != nil {
		t.Fatalf("the copied library is not there: %v", err)
	}
	if info.Size() == 0 {
		t.Errorf("the copied library is empty")
	}
	if got := filepath.Base(path); got != file {
		t.Errorf("the copied library is named %q, want %q", got, file)
	}
}

func writeFolder(t *testing.T, folder, file string) {
	t.Helper()
	if err := os.Mkdir(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(folder, file), []byte("not a real library"), 0o644); err != nil {
		t.Fatal(err)
	}
}

func chtimes(t *testing.T, path string, when time.Time) {
	t.Helper()
	if err := os.Chtimes(path, when, when); err != nil {
		t.Fatal(err)
	}
}
