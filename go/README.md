# JAZMIN for Go

Reads and writes JAZMIN files from Go by calling the C interface on the Rust core
([rust/jazmin-c](../rust/jazmin-c/README.md)). No Go code knows the file format, so Go reads and writes exactly what
JavaScript, .NET, Python, C and Java do, and passes the same conformance suite. It is **pure Go**: it loads the C
library with [purego](https://github.com/ebitengine/purego), so it builds with `CGO_ENABLED=0` and needs no C
toolchain. The design is in [docs/design/go.md](../docs/design/go.md), and the user guide sections are
[docs/USER-GUIDE.md §30 (reading)](../docs/USER-GUIDE.md#30-go-reading) and [§31 (writing)](../docs/USER-GUIDE.md#31-go-writing).

> **Work in progress.** Reading and writing are both here and pass the shared conformance suite; the step left is an
> embedded C library per system (so no `JAZMIN_LIBRARY` is needed). Until then: build the C library from
> [rust/jazmin-c](../rust/jazmin-c/README.md) and name it with the `JAZMIN_LIBRARY` environment variable. Until 1.0 the
> API may still change.

## What you need

- Go 1.21 or later. It is tested on the two most recent Go releases, on Linux, macOS and Windows.
- The module's only dependency is purego. Apache Arrow for Go is used only by the conformance runner and the example,
  which are their own modules, so it is not pulled into a program that only `go get`s the library.

```go
module go.smithsoft.co.za/jazmin
```

## A first read

```go
package main

import (
	"errors"
	"fmt"

	"github.com/apache/arrow-go/v18/arrow/ipc"
	"github.com/apache/arrow-go/v18/arrow/memory"

	jazmin "go.smithsoft.co.za/jazmin"
)

func main() {
	reader, err := jazmin.Open("people.jzm", jazmin.WithKey("jzk1-..."))
	if err != nil {
		if errors.Is(err, jazmin.ErrKey) {
			fmt.Println("the wrong key or password")
		}
		return
	}
	defer reader.Close()

	file, _ := reader.Describe()                 // tables, columns, row counts, indexes
	count, _ := reader.Count()                   // rows in the first table
	fmt.Println(len(file.Tables), "table(s),", count, "rows")

	// Rows are an Arrow IPC stream; the stream is an io.Reader, so decode it a batch at a time.
	stream, _ := reader.Query(jazmin.NewQuery().FilterJSON(`{"country": "ZA"}`).Limit(10))
	defer stream.Close()
	rows, _ := ipc.NewReader(stream, ipc.WithAllocator(memory.DefaultAllocator))
	defer rows.Release()
	for rows.Next() {
		fmt.Println(rows.Record())
	}
}
```

Run the quickstart against a fixture (from this directory):

```sh
JAZMIN_LIBRARY=../rust/target/release/libjazmin_c.so \
	go run ./examples/reading ../spec/fixtures/js-plain.jzm
```

See [docs/USER-GUIDE.md §30](../docs/USER-GUIDE.md#30-go-reading) for the full reading surface (`DescribeJSON` views,
`Export`, `GetRow`, `ReadFile`, `Unlock`, `Verify`, the `Query` builder and the typed `errors.Is` sentinels), and
[examples/reading](examples/reading/main.go) for a runnable tour.

## A first write

```go
key, _ := jazmin.GenerateKey()
w, _ := jazmin.Create("people.jzm", jazmin.WriteOptions{
	Key:         key,
	OptionsJSON: `{"columns":[{"name":"id","type":"int"},{"name":"name","type":"string"}]}`,
})
defer w.Close()
w.RowsCSV("", jazmin.Insert, []byte("id,name\n1,Ann\n2,Bo\n"), "") // or Rows(...) with an Arrow IPC stream
w.Finish()
```

See [docs/USER-GUIDE.md §31](../docs/USER-GUIDE.md#31-go-writing) for the full writing surface (`Create`/`Append`/`Update`,
Arrow and CSV/JSON/XML rows, stored files, change files, `Compact`, `RotateKey`/`RotateOwnerKey`, key generation and
the `Secrets` map), and [examples/writing](examples/writing/main.go) for a runnable tour.

## Building and testing from the repository

```sh
# 1. Build the C library (from the repository's rust/ directory):
cargo build --release --locked --package jazmin-c            # add --features test-roots for the signed conformance level

# 2. Point the library at it and run the tests (from this directory):
export JAZMIN_LIBRARY="$PWD/../rust/target/release/libjazmin_c.so"   # .dylib on macOS, jazmin_c.dll on Windows
go test ./...
( cd conformance && go test ./... )                          # the shared conformance suite, every reading and writing level
```
