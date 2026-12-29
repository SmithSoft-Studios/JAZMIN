package jazmin

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
)

// fixture is the path to a file in spec/fixtures, relative to this module (go/).
func fixture(name string) string {
	return filepath.Join("..", "spec", "fixtures", name)
}

func requireLibrary(t *testing.T) {
	t.Helper()
	if os.Getenv("JAZMIN_LIBRARY") == "" {
		t.Skip("set JAZMIN_LIBRARY to the JAZMIN C library to run the Go tests")
	}
}

func TestOpenDescribeCount(t *testing.T) {
	requireLibrary(t)
	r, err := Open(fixture("js-plain.jzm"))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer r.Close()

	count, err := r.Count()
	if err != nil {
		t.Fatalf("Count: %v", err)
	}
	if count != 500 {
		t.Fatalf("Count = %d, want 500", count)
	}

	file, err := r.Describe()
	if err != nil {
		t.Fatalf("Describe: %v", err)
	}
	if len(file.Tables) != 1 {
		t.Fatalf("len(Tables) = %d, want 1", len(file.Tables))
	}
	table := file.Tables[0]
	if table.RowCount != 500 {
		t.Fatalf("table.RowCount = %d, want 500", table.RowCount)
	}
	if len(table.Columns) == 0 {
		t.Fatal("table has no columns")
	}
	var hasID bool
	for _, c := range table.Columns {
		if c.Name == "id" && c.Type == "int" {
			hasID = true
		}
	}
	if !hasID {
		t.Fatalf("no int column \"id\" among %+v", table.Columns)
	}
}

func TestUseAfterClose(t *testing.T) {
	requireLibrary(t)
	r, err := Open(fixture("js-plain.jzm"))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	if err := r.Close(); err != nil {
		t.Fatalf("Close: %v", err)
	}
	if err := r.Close(); err != nil {
		t.Fatalf("second Close: %v", err)
	}
	if _, err := r.Count(); !errors.Is(err, errClosed) {
		t.Fatalf("Count after Close = %v, want errClosed", err)
	}
}

func TestWrongKeyIsErrKey(t *testing.T) {
	requireLibrary(t)
	// A key-protected fixture opened with no key reports the "key" kind.
	_, err := Open(fixture("js-key.jzm"))
	if err == nil {
		t.Fatal("opening a key-protected file with no key should fail")
	}
	if !errors.Is(err, ErrKey) {
		t.Fatalf("error = %v, want ErrKey", err)
	}
}
