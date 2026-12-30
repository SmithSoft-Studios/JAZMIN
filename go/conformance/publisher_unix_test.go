//go:build !windows

package conformance

import "github.com/ebitengine/purego"

// openTestLibrary loads the shared library at path with dlopen. Loading the same library a second time returns a
// handle to the module the jazmin library already loaded, so the test-only symbol resolves in it.
func openTestLibrary(path string) (uintptr, error) {
	return purego.Dlopen(path, purego.RTLD_NOW|purego.RTLD_GLOBAL)
}
