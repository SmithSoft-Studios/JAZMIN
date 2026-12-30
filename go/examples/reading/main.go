// Command reading is a quickstart for the JAZMIN Go binding: it opens a .jzm file and shows what the file says of
// itself, how many rows a table has, and the first few rows.
//
// A released build of the binding embeds the C library and loads it on its own, so run it with just the file to read
// and an optional key or password. From a checkout of the repository (no library embedded), name the C library you
// built from rust/jazmin-c with JAZMIN_LIBRARY:
//
//	go run . ../../../spec/fixtures/js-plain.jzm
//	JAZMIN_LIBRARY=/path/to/libjazmin_c.so go run . ../../../spec/fixtures/js-plain.jzm
//	JAZMIN_LIBRARY=/path/to/libjazmin_c.so go run . secret.jzm --key jzk1-...
//
// The binding reads rows as an Apache Arrow IPC stream; this example decodes a few of them with Apache Arrow for Go.
// The library itself depends only on purego — Arrow is a choice of this example, as it is of the conformance runner.
package main

import (
	"fmt"
	"os"

	"github.com/apache/arrow-go/v18/arrow"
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
	if len(args) == 0 {
		return fmt.Errorf("usage: reading <file.jzm> [--key <key> | --password <password>]")
	}
	path := args[0]
	var opts []jazmin.Option
	for i := 1; i+1 < len(args); i += 2 {
		switch args[i] {
		case "--key":
			opts = append(opts, jazmin.WithKey(args[i+1]))
		case "--password":
			opts = append(opts, jazmin.WithPassword(args[i+1]))
		}
	}

	if version, err := jazmin.Version(); err == nil {
		fmt.Printf("JAZMIN C library %s\n\n", version)
	}

	reader, err := jazmin.Open(path, opts...)
	if err != nil {
		return err
	}
	defer reader.Close()

	// 1) What the file says of itself.
	file, err := reader.Describe()
	if err != nil {
		return err
	}
	fmt.Printf("created by %q, written at %s, encrypted=%t\n", file.Created, file.WrittenAt, file.Encrypted)
	for _, table := range file.Tables {
		name := table.Name
		if name == "" {
			name = "(the one table)"
		}
		fmt.Printf("  table %q: %d rows, %d columns\n", name, table.RowCount, len(table.Columns))
	}

	// 2) How many rows the first table has.
	count, err := reader.Count()
	if err != nil {
		return err
	}
	fmt.Printf("\n%d rows in the first table\n", count)

	// 3) The first few rows, as an Arrow IPC stream. The stream is an io.Reader, so hand it straight to the Arrow
	// reader: it decodes a record batch at a time and never holds the whole stream in memory.
	stream, err := reader.Query(jazmin.NewQuery().Limit(3))
	if err != nil {
		return err
	}
	defer stream.Close()
	ipcReader, err := ipc.NewReader(stream, ipc.WithAllocator(memory.DefaultAllocator))
	if err != nil {
		return err
	}
	defer ipcReader.Release()
	fmt.Println("\nfirst rows:")
	for ipcReader.Next() {
		record := ipcReader.Record()
		for row := 0; row < int(record.NumRows()); row++ {
			fmt.Printf("  row %d:", row)
			for col := 0; col < int(record.NumCols()); col++ {
				fmt.Printf(" %s=%v", record.ColumnName(col), stringAt(record.Column(col), row))
			}
			fmt.Println()
		}
	}
	return ipcReader.Err()
}

// stringAt renders one cell for display; the typed decoding the conformance runner does is more thorough.
func stringAt(column arrow.Array, row int) any {
	if column.IsNull(row) {
		return nil
	}
	return column.ValueStr(row)
}
