package jazmin

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
)

// writeFileThrough makes a file at path with id:int, name:string columns, runs give against the writer to add rows,
// then finishes. key is "" for a plain file.
func writeFileThrough(t *testing.T, path, key string, give func(w *Writer) error) {
	t.Helper()
	w, err := Create(path, WriteOptions{
		Key:         key,
		OptionsJSON: `{"columns":[{"name":"id","type":"int"},{"name":"name","type":"string"}]}`,
	})
	if err != nil {
		t.Fatalf("Create: %v", err)
	}
	defer w.Close()
	if err := give(w); err != nil {
		t.Fatalf("give rows: %v", err)
	}
	if _, err := w.Finish(); err != nil {
		t.Fatalf("Finish: %v", err)
	}
}

func countOf(t *testing.T, path string, opts ...Option) int64 {
	t.Helper()
	r, err := Open(path, opts...)
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer r.Close()
	n, err := r.Count()
	if err != nil {
		t.Fatalf("Count: %v", err)
	}
	return n
}

func TestImportFromText(t *testing.T) {
	requireLibrary(t)
	dir := t.TempDir()

	csvPath := filepath.Join(dir, "csv.jzm")
	writeFileThrough(t, csvPath, "", func(w *Writer) error {
		return w.RowsCSV("", Insert, []byte("id,name\n1,Ann\n2,Bo\n3,Cy\n"), "")
	})
	if got := countOf(t, csvPath); got != 3 {
		t.Fatalf("CSV import: Count = %d, want 3", got)
	}

	jsonPath := filepath.Join(dir, "json.jzm")
	writeFileThrough(t, jsonPath, "", func(w *Writer) error {
		return w.RowsJSON("", Insert, []byte(`[{"id":1,"name":"Ann"},{"id":2,"name":"Bo"}]`))
	})
	if got := countOf(t, jsonPath); got != 2 {
		t.Fatalf("JSON import: Count = %d, want 2", got)
	}

	xmlPath := filepath.Join(dir, "xml.jzm")
	writeFileThrough(t, xmlPath, "", func(w *Writer) error {
		return w.RowsXML("", Insert, []byte("<jazmin><row><id>1</id><name>Ann</name></row></jazmin>"))
	})
	if got := countOf(t, xmlPath); got != 1 {
		t.Fatalf("XML import: Count = %d, want 1", got)
	}
}

func TestImportFromFile(t *testing.T) {
	requireLibrary(t)
	dir := t.TempDir()

	csvSrc := filepath.Join(dir, "rows.csv")
	if err := os.WriteFile(csvSrc, []byte("id,name\n1,Ann\n2,Bo\n3,Cy\n4,Di\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	csvPath := filepath.Join(dir, "csv.jzm")
	writeFileThrough(t, csvPath, "", func(w *Writer) error {
		return w.RowsCSVFile("", Insert, csvSrc, "")
	})
	if got := countOf(t, csvPath); got != 4 {
		t.Fatalf("CSV file import: Count = %d, want 4", got)
	}

	jsonSrc := filepath.Join(dir, "rows.json")
	if err := os.WriteFile(jsonSrc, []byte(`[{"id":1,"name":"Ann"},{"id":2,"name":"Bo"},{"id":3,"name":"Cy"}]`), 0o644); err != nil {
		t.Fatal(err)
	}
	jsonPath := filepath.Join(dir, "json.jzm")
	writeFileThrough(t, jsonPath, "", func(w *Writer) error {
		return w.RowsJSONFile("", Insert, jsonSrc)
	})
	if got := countOf(t, jsonPath); got != 3 {
		t.Fatalf("JSON file import: Count = %d, want 3", got)
	}

	xmlSrc := filepath.Join(dir, "rows.xml")
	if err := os.WriteFile(xmlSrc, []byte("<jazmin><row><id>1</id><name>Ann</name></row><row><id>2</id><name>Bo</name></row></jazmin>"), 0o644); err != nil {
		t.Fatal(err)
	}
	xmlPath := filepath.Join(dir, "xml.jzm")
	writeFileThrough(t, xmlPath, "", func(w *Writer) error {
		return w.RowsXMLFile("", Insert, xmlSrc)
	})
	if got := countOf(t, xmlPath); got != 2 {
		t.Fatalf("XML file import: Count = %d, want 2", got)
	}
}

func TestCompact(t *testing.T) {
	requireLibrary(t)
	dir := t.TempDir()
	path := filepath.Join(dir, "c.jzm")
	writeFileThrough(t, path, "", func(w *Writer) error {
		return w.RowsJSON("", Insert, []byte(`[{"id":1,"name":"Ann"},{"id":2,"name":"Bo"},{"id":3,"name":"Cy"}]`))
	})
	// An append that deletes a row leaves the deleted row behind until compaction.
	aw, err := Append(path, WriteOptions{OptionsJSON: `{"keyColumns":["id"],"delete":{"id":1}}`})
	if err != nil {
		t.Fatalf("Append: %v", err)
	}
	if err := aw.RowsJSON("", Insert, []byte(`[{"id":4,"name":"Di"}]`)); err != nil {
		aw.Close()
		t.Fatalf("append rows: %v", err)
	}
	if _, err := aw.Finish(); err != nil {
		t.Fatalf("append Finish: %v", err)
	}

	done, err := Compact(path, "", "", "")
	if err != nil {
		t.Fatalf("Compact: %v", err)
	}
	if done.BytesBefore == 0 || done.BytesAfter == 0 {
		t.Fatalf("Compact sizes = %d/%d, want both > 0", done.BytesBefore, done.BytesAfter)
	}
	if len(done.Tables) != 1 || done.Tables[0].RowCount != 3 {
		t.Fatalf("Compact tables = %+v, want one table with rowCount 3", done.Tables)
	}
	if got := countOf(t, path); got != 3 {
		t.Fatalf("after Compact: Count = %d, want 3 (id 1 deleted, id 4 added)", got)
	}
}

func TestRotateKey(t *testing.T) {
	requireLibrary(t)
	dir := t.TempDir()
	path := filepath.Join(dir, "r.jzm")
	first, err := GenerateKey()
	if err != nil {
		t.Fatalf("GenerateKey: %v", err)
	}
	if first == "" {
		t.Fatal("GenerateKey gave an empty key")
	}
	writeFileThrough(t, path, first, func(w *Writer) error {
		return w.RowsJSON("", Insert, []byte(`[{"id":1,"name":"Ann"},{"id":2,"name":"Bo"}]`))
	})
	second, err := GenerateKey()
	if err != nil {
		t.Fatalf("GenerateKey: %v", err)
	}

	bytes, err := RotateKey(path, first, "", second, "", "")
	if err != nil {
		t.Fatalf("RotateKey: %v", err)
	}
	if bytes <= 0 {
		t.Fatalf("RotateKey bytes = %d, want > 0", bytes)
	}
	if got := countOf(t, path, WithKey(second)); got != 2 {
		t.Fatalf("after rotate: Count with new key = %d, want 2", got)
	}
	if _, err := Open(path, WithKey(first)); !errors.Is(err, ErrKey) {
		t.Fatalf("old key after rotate = %v, want ErrKey", err)
	}

	// To a password, and back to a key.
	if _, err := RotateKey(path, second, "", "", "correct horse", `{"kdfIterations":1000}`); err != nil {
		t.Fatalf("RotateKey to password: %v", err)
	}
	if got := countOf(t, path, WithPassword("correct horse")); got != 2 {
		t.Fatalf("after rotate to password: Count = %d, want 2", got)
	}
}

func TestRotateOwnerKey(t *testing.T) {
	requireLibrary(t)
	dir := t.TempDir()
	path := filepath.Join(dir, "shared.jzm")
	owner, err := GenerateKey()
	if err != nil {
		t.Fatalf("GenerateKey: %v", err)
	}
	access, err := GenerateAccessKey(owner)
	if err != nil {
		t.Fatalf("GenerateAccessKey: %v", err)
	}
	if access == "" {
		t.Fatal("GenerateAccessKey gave an empty key")
	}

	w, err := Create(path, WriteOptions{
		Key:         owner,
		OptionsJSON: `{"columns":[{"name":"id","type":"int"},{"name":"ward","type":"string"}],"access":{"partitionBy":"ward","grants":[{"key":"s0","rows":["A"]}]}}`,
		Secrets:     map[string]string{"s0": access},
	})
	if err != nil {
		t.Fatalf("Create shared: %v", err)
	}
	if err := w.RowsJSON("", Insert, []byte(`[{"id":1,"ward":"A"},{"id":2,"ward":"B"}]`)); err != nil {
		w.Close()
		t.Fatalf("rows: %v", err)
	}
	if _, err := w.Finish(); err != nil {
		t.Fatalf("Finish: %v", err)
	}

	done, err := RotateOwnerKey(path, owner, "")
	if err != nil {
		t.Fatalf("RotateOwnerKey: %v", err)
	}
	if done.OwnerKey == "" || done.OwnerKey == owner {
		t.Fatalf("new owner key = %q, want a fresh jzk1 key", done.OwnerKey)
	}
	if len(done.AccessKeys) != 1 {
		t.Fatalf("access keys = %+v, want one", done.AccessKeys)
	}
	ak := done.AccessKeys[0]
	if ak.Key == "" || ak.Key == access {
		t.Fatalf("new access key = %q, want a fresh jza1 key", ak.Key)
	}
	if len(ak.Previous) != 16 {
		t.Fatalf("previous id = %q, want 16 hex digits", ak.Previous)
	}
	// The new owner key opens the file; the old one no longer does.
	if got := countOf(t, path, WithKey(done.OwnerKey)); got != 2 {
		t.Fatalf("new owner key: Count = %d, want 2", got)
	}
	if _, err := Open(path, WithKey(owner)); err == nil {
		t.Fatal("old owner key should no longer open the file")
	}
}
