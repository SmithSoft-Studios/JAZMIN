//go:build !windows

package jazmin

import "github.com/ebitengine/purego"

// openLibrary loads the shared library at path with dlopen (through purego, so no cgo) and returns its handle.
func openLibrary(path string) (uintptr, error) {
	return purego.Dlopen(path, purego.RTLD_NOW|purego.RTLD_GLOBAL)
}
