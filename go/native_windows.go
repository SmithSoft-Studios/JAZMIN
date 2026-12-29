//go:build windows

package jazmin

import "syscall"

// openLibrary loads the DLL at path with LoadLibrary (the Windows standard library, no cgo) and returns its handle.
// purego.RegisterLibFunc resolves symbols in it with GetProcAddress.
func openLibrary(path string) (uintptr, error) {
	handle, err := syscall.LoadLibrary(path)
	if err != nil {
		return 0, err
	}
	return uintptr(handle), nil
}
