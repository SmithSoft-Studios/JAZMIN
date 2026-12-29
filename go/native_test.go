package jazmin

import (
	"os"
	"testing"
)

// TestLoadAndVersion is the smoke test: the C library named by JAZMIN_LIBRARY loads, its interface version matches,
// and it reports a version string. If JAZMIN_LIBRARY is not set the whole package's tests are skipped.
func TestLoadAndVersion(t *testing.T) {
	if os.Getenv("JAZMIN_LIBRARY") == "" {
		t.Skip("set JAZMIN_LIBRARY to the JAZMIN C library to run the Go tests")
	}
	version, err := Version()
	if err != nil {
		t.Fatalf("loading the C library: %v", err)
	}
	if version == "" {
		t.Fatal("the C library reported an empty version")
	}
	t.Logf("JAZMIN C library version %s, interface version %d", version, abiVersion)
}
