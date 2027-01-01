package jazmin

import (
	"errors"
	"strings"
	"testing"
)

// liveRows sums a version's per-table live row counts.
func liveRows(v FileVersion) uint64 {
	var n uint64
	for _, t := range v.Rows {
		n += t.Rows
	}
	return n
}

// When WithAsOf is combined with WithOpenOptions, the raw JSON is merged into one object. That merge must validate
// the input as the C library would, rather than panic (a JSON null nils the map) or silently drop part of it.
func TestOpenJSONWithAsOfRejectsBadOpenOptions(t *testing.T) {
	for _, raw := range []string{"null", "[1]", `{"now":1}{"now":2}`} {
		o := collect([]Option{WithOpenOptions(raw), WithAsOf(1)})
		if _, err := o.openJSON(); err == nil {
			t.Errorf("WithOpenOptions(%q) with WithAsOf should be refused, got no error", raw)
		}
	}
	// A single well-formed object merges cleanly and carries asOf.
	o := collect([]Option{WithOpenOptions(`{"now":5}`), WithAsOf(2)})
	got, err := o.openJSON()
	if err != nil {
		t.Fatalf("a valid object should merge: %v", err)
	}
	if !strings.Contains(got, `"asOf":2`) || !strings.Contains(got, `"now":5`) {
		t.Errorf("merged options missing fields: %s", got)
	}
}

// The cross-library fixtures carry three versions (spec 11.3): v0 "first write" {1,2,3}, +"added east africa" {4,5},
// +"added NA, dropped 1" ({6}, drop 1). Live row counts 5, 5, 3. Read by every implementation.
func TestVersionsNewestFirstWithNotes(t *testing.T) {
	requireLibrary(t)
	for _, name := range []string{"js-versioned.jzm", "dotnet-versioned.jzm"} {
		r, err := Open(fixture(name))
		if err != nil {
			t.Fatalf("%s Open: %v", name, err)
		}
		versions, err := r.Versions()
		r.Close()
		if err != nil {
			t.Fatalf("%s Versions: %v", name, err)
		}
		if len(versions) != 3 {
			t.Fatalf("%s len(versions) = %d, want 3", name, len(versions))
		}
		wantNum := []uint64{2, 1, 0}
		wantNote := []string{"added NA, dropped 1", "added east africa", "first write"}
		wantRows := []uint64{5, 5, 3}
		for i, v := range versions {
			if v.Version != wantNum[i] {
				t.Errorf("%s versions[%d].Version = %d, want %d", name, i, v.Version, wantNum[i])
			}
			if v.Note == nil || *v.Note != wantNote[i] {
				t.Errorf("%s versions[%d].Note = %v, want %q", name, i, v.Note, wantNote[i])
			}
			if got := liveRows(v); got != wantRows[i] {
				t.Errorf("%s versions[%d] live rows = %d, want %d", name, i, got, wantRows[i])
			}
			if v.WrittenAt == "" {
				t.Errorf("%s versions[%d].WrittenAt is empty", name, i)
			}
		}
	}
}

// WithAsOf opens the file as it was at an earlier version: newest it has five live rows, as of version 0 it had three.
func TestOpenAsOf(t *testing.T) {
	requireLibrary(t)
	name := "js-versioned.jzm"
	r, err := Open(fixture(name))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	now, err := r.Count()
	r.Close()
	if err != nil {
		t.Fatalf("Count: %v", err)
	}
	if now != 5 {
		t.Fatalf("newest Count = %d, want 5", now)
	}

	r0, err := Open(fixture(name), WithAsOf(0))
	if err != nil {
		t.Fatalf("Open as of 0: %v", err)
	}
	then, err := r0.Count()
	r0.Close()
	if err != nil {
		t.Fatalf("Count: %v", err)
	}
	if then != 3 {
		t.Fatalf("as-of-0 Count = %d, want 3", then)
	}
}

func TestAsOfPastNewestIsValidationError(t *testing.T) {
	requireLibrary(t)
	_, err := Open(fixture("js-versioned.jzm"), WithAsOf(9))
	if !errors.Is(err, ErrValidation) {
		t.Fatalf("Open as of 9 error = %v, want ErrValidation", err)
	}
}

// A file written before versions (format 1.0-1.7.x) carries no version chain, so Versions falls back to the backward
// trailer scan (spec 11.2): js-appended.jzm is two versions, 400 then 490 live rows, neither with a note.
func TestOldAppendedFileEnumeratesByScanning(t *testing.T) {
	requireLibrary(t)
	r, err := Open(fixture("js-appended.jzm"))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	versions, err := r.Versions()
	r.Close()
	if err != nil {
		t.Fatalf("Versions: %v", err)
	}
	if len(versions) != 2 {
		t.Fatalf("len(versions) = %d, want 2", len(versions))
	}
	if versions[0].Version != 1 || versions[1].Version != 0 {
		t.Fatalf("version numbers = %d,%d, want 1,0", versions[0].Version, versions[1].Version)
	}
	for i, v := range versions {
		if v.Note != nil {
			t.Errorf("versions[%d].Note = %q, want nil (pre-versions file)", i, *v.Note)
		}
	}
	if liveRows(versions[0]) != 490 || liveRows(versions[1]) != 400 {
		t.Fatalf("live rows = [%d %d], want [490 400]", liveRows(versions[0]), liveRows(versions[1]))
	}
}
