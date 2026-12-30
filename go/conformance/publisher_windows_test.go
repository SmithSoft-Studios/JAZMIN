//go:build windows

package conformance

import "syscall"

// openTestLibrary loads the DLL at path with LoadLibrary. Loading the same library again returns a handle to the
// module the jazmin library already loaded, so the test-only symbol resolves in it.
func openTestLibrary(path string) (uintptr, error) {
	handle, err := syscall.LoadLibrary(path)
	if err != nil {
		return 0, err
	}
	return uintptr(handle), nil
}
