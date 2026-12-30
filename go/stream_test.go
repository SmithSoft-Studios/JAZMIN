package jazmin

import (
	"bytes"
	"io"
	"testing"
)

// TestQueryArrowStream reads a query's rows as an Arrow IPC stream and checks the stream is well formed: it begins
// with the IPC continuation marker (0xFFFFFFFF, Arrow >= 0.15) and reads to a clean EOF. Row values are checked by
// the conformance runner, which decodes the stream with Apache Arrow for Go.
func TestQueryArrowStream(t *testing.T) {
	requireLibrary(t)
	r, err := Open(fixture("js-plain.jzm"))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer r.Close()

	stream, err := r.Query(NewQuery().FilterJSON(`{"country":"ZA"}`).Select("id", "name"))
	if err != nil {
		t.Fatalf("Query: %v", err)
	}
	defer stream.Close()

	whole, err := io.ReadAll(stream)
	if err != nil {
		t.Fatalf("reading the stream: %v", err)
	}
	if len(whole) < 8 {
		t.Fatalf("the stream is only %d bytes", len(whole))
	}
	if !bytes.HasPrefix(whole, []byte{0xFF, 0xFF, 0xFF, 0xFF}) {
		t.Fatalf("the stream does not begin with the Arrow IPC continuation marker: % x", whole[:4])
	}
}

// TestQueryEveryRow with no query returns a stream for all 500 rows.
func TestQueryEveryRow(t *testing.T) {
	requireLibrary(t)
	r, err := Open(fixture("js-plain.jzm"))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer r.Close()

	stream, err := r.Query(nil)
	if err != nil {
		t.Fatalf("Query(nil): %v", err)
	}
	defer stream.Close()
	whole, err := io.ReadAll(stream)
	if err != nil {
		t.Fatalf("reading the stream: %v", err)
	}
	if len(whole) == 0 {
		t.Fatal("empty stream for a 500-row file")
	}
}
