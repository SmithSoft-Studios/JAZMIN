// Command writing is a quickstart for the JAZMIN Go binding's writing surface: it makes a new encrypted file, writes
// rows to it (as an Apache Arrow IPC stream) and stores a file inside it, then reopens the file and shows what it
// holds.
//
// A released build of the binding embeds the C library and loads it on its own, so run it with just an optional path
// for the file to make (a temporary file by default). From a checkout of the repository (no library embedded), name
// the C library you built from rust/jazmin-c with JAZMIN_LIBRARY:
//
//	go run .
//	JAZMIN_LIBRARY=/path/to/libjazmin_c.so go run .
//	JAZMIN_LIBRARY=/path/to/libjazmin_c.so go run . people.jzm
//
// The binding takes rows as an Apache Arrow IPC stream; this example builds one with Apache Arrow for Go. The library
// itself depends only on purego — Arrow is a choice of this example, as it is of the conformance runner. Rows can also
// be given as a whole CSV, JSON or XML document with RowsCSV/RowsJSON/RowsXML, which need no Arrow library.
package main

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"

	"github.com/apache/arrow-go/v18/arrow"
	"github.com/apache/arrow-go/v18/arrow/array"
	"github.com/apache/arrow-go/v18/arrow/ipc"
	"github.com/apache/arrow-go/v18/arrow/memory"

	jazmin "go.smithsoft.co.za/jazmin"
)

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, "error:", err)
		os.Exit(1)
	}
}

func run(args []string) error {
	path := filepath.Join(os.TempDir(), "jazmin-go-writing.jzm")
	if len(args) > 0 {
		path = args[0]
	}

	if version, err := jazmin.Version(); err == nil {
		fmt.Printf("JAZMIN C library %s\n\n", version)
	}

	// A new file key. Keep it: a file's key cannot be recovered from the file.
	key, err := jazmin.GenerateKey()
	if err != nil {
		return err
	}

	// 1) Start a new encrypted file with one table. Nothing is at the path until Finish.
	writer, err := jazmin.Create(path, jazmin.WriteOptions{
		Key:         key,
		OptionsJSON: `{"columns":[{"name":"id","type":"int"},{"name":"name","type":"string"},{"name":"active","type":"bool"}]}`,
	})
	if err != nil {
		return err
	}
	defer writer.Close()

	// 2) Give it rows as an Arrow IPC stream.
	stream, err := rows()
	if err != nil {
		return err
	}
	if err := writer.Rows("", jazmin.Insert, stream); err != nil {
		return err
	}

	// 3) Store a file inside it (section 19). A stored file can be read back with reader.ReadFile.
	if err := writer.File(`{"path":"README.txt","type":"text/plain"}`, []byte("People, written by the Go binding.\n")); err != nil {
		return err
	}

	// 4) Do the work. Finish reports a row per table.
	written, err := writer.Finish()
	if err != nil {
		return err
	}
	for _, t := range written.Tables {
		fmt.Printf("wrote %d rows to the table (inserted %d)\n", t.RowCount, t.Inserted)
	}

	// 5) Reopen the file with its key and show what it holds.
	reader, err := jazmin.Open(path, jazmin.WithKey(key))
	if err != nil {
		return err
	}
	defer reader.Close()
	count, err := reader.Count()
	if err != nil {
		return err
	}
	readme, err := reader.ReadFile("README.txt", 0, jazmin.ReadWhole)
	if err != nil {
		return err
	}
	fmt.Printf("\nreopened %s: %d rows, stored file README.txt = %q\n", path, count, string(readme))
	return nil
}

// rows builds a small Arrow IPC stream for the id/name/active table.
func rows() ([]byte, error) {
	schema := arrow.NewSchema([]arrow.Field{
		{Name: "id", Type: arrow.PrimitiveTypes.Int64},
		{Name: "name", Type: arrow.BinaryTypes.String},
		{Name: "active", Type: arrow.FixedWidthTypes.Boolean},
	}, nil)

	b := array.NewRecordBuilder(memory.NewGoAllocator(), schema)
	defer b.Release()
	b.Field(0).(*array.Int64Builder).AppendValues([]int64{1, 2, 3}, nil)
	b.Field(1).(*array.StringBuilder).AppendValues([]string{"Ann", "Bo", "Cy"}, nil)
	b.Field(2).(*array.BooleanBuilder).AppendValues([]bool{true, false, true}, nil)
	record := b.NewRecord()
	defer record.Release()

	var buf bytes.Buffer
	w := ipc.NewWriter(&buf, ipc.WithSchema(schema), ipc.WithAllocator(memory.NewGoAllocator()))
	if err := w.Write(record); err != nil {
		return nil, err
	}
	if err := w.Close(); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}
