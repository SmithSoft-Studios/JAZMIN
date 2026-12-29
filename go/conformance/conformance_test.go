package conformance

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/apache/arrow-go/v18/arrow"
	"github.com/apache/arrow-go/v18/arrow/array"
	"github.com/apache/arrow-go/v18/arrow/ipc"
	"github.com/apache/arrow-go/v18/arrow/memory"

	"go.smithsoft.co.za/jazmin"
)

// spec is the spec/ directory, relative to this module (go/conformance).
var spec = filepath.Join("..", "..", "spec")

// readingLevels are the levels this runner covers so far. shared, files, signed and merged need masks, locks, shapes
// and signatures, and come in a later change.
var readingLevels = []string{"plain", "query", "encrypted"}

// TestConformance runs every case of the covered reading levels, each file opened by its path.
func TestConformance(t *testing.T) {
	if os.Getenv("JAZMIN_LIBRARY") == "" {
		t.Skip("set JAZMIN_LIBRARY to the JAZMIN C library to run the conformance suite")
	}
	for _, level := range readingLevels {
		dir := filepath.Join(spec, "conformance", "cases", level)
		files, err := filepath.Glob(filepath.Join(dir, "*.json"))
		if err != nil || len(files) == 0 {
			t.Fatalf("no case files in %s: %v", dir, err)
		}
		for _, file := range files {
			for _, c := range loadCases(t, file) {
				c := c
				t.Run(c.id, func(t *testing.T) {
					for _, fixture := range c.files {
						runCase(t, fixture, c)
					}
				})
			}
		}
	}
}

// aCase is one case after $ref resolution.
type aCase struct {
	id     string
	files  []string
	table  string
	open   map[string]any
	do     map[string]any
	expect map[string]any
}

func loadCases(t *testing.T, path string) []aCase {
	t.Helper()
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("reading %s: %v", path, err)
	}
	var file struct {
		Cases []map[string]any `json:"cases"`
	}
	if err := json.Unmarshal(raw, &file); err != nil {
		t.Fatalf("parsing %s: %v", path, err)
	}
	var out []aCase
	for _, one := range file.Cases {
		resolved := resolve(t, one).(map[string]any)
		out = append(out, aCase{
			id:     str(resolved["id"]),
			files:  strList(resolved["files"]),
			table:  str(resolved["table"]),
			open:   asMap(resolved["open"]),
			do:     asMap(resolved["do"]),
			expect: asMap(resolved["expect"]),
		})
	}
	return out
}

// resolve replaces {"$ref": "<file>#<json-pointer>"} by the value it points to (RFC 6901), reading files under spec/.
func resolve(t *testing.T, value any) any {
	switch v := value.(type) {
	case map[string]any:
		if ref, ok := v["$ref"].(string); ok && len(v) == 1 {
			parts := strings.SplitN(ref, "#", 2)
			raw, err := os.ReadFile(filepath.Join(spec, filepath.FromSlash(parts[0])))
			if err != nil {
				t.Fatalf("reading $ref %s: %v", ref, err)
			}
			var doc any
			if err := json.Unmarshal(raw, &doc); err != nil {
				t.Fatalf("parsing $ref %s: %v", ref, err)
			}
			if len(parts) > 1 {
				for _, token := range strings.Split(strings.TrimPrefix(parts[1], "/"), "/") {
					if token == "" {
						continue
					}
					token = strings.ReplaceAll(strings.ReplaceAll(token, "~1", "/"), "~0", "~")
					switch node := doc.(type) {
					case map[string]any:
						doc = node[token]
					case []any:
						i, _ := strconv.Atoi(token)
						doc = node[i]
					}
				}
			}
			return doc
		}
		out := make(map[string]any, len(v))
		for k, item := range v {
			out[k] = resolve(t, item)
		}
		return out
	case []any:
		out := make([]any, len(v))
		for i, item := range v {
			out[i] = resolve(t, item)
		}
		return out
	default:
		return value
	}
}

func runCase(t *testing.T, fixture string, c aCase) {
	path := filepath.Join(spec, "fixtures", filepath.FromSlash(fixture))
	op := str(c.do["op"])

	// read-all opens, reads every row, and either must fail with a kind (error), may fail with a kind (errorIfAny),
	// or returns rows. It never hangs or crashes (spec 11).
	if op == "read-all" {
		err := readAll(path, c)
		if want, ok := c.expect["error"].(string); ok {
			requireKind(t, fixture, err, want)
			return
		}
		if want, ok := c.expect["errorIfAny"].(string); ok {
			if err != nil {
				requireKind(t, fixture, err, want)
			}
			return
		}
		if err != nil {
			t.Errorf("[%s] read-all: %v", fixture, err)
		}
		return
	}

	wantErr, hasErr := c.expect["error"].(string)

	reader, err := jazmin.Open(path, openOptions(c.open)...)
	if err != nil {
		if hasErr {
			requireKind(t, fixture, err, wantErr)
			return
		}
		t.Fatalf("[%s] Open: %v", fixture, err)
	}
	defer reader.Close()

	table := c.table
	if table == "" {
		table = str(c.do["table"])
	}

	// Each op produces a value and an error; a case that expects an error is held to its kind, else the value is
	// compared with what the case says.
	var got, want any
	var opErr error
	switch op {
	case "open":
		// Opened without error, as the case expects.
	case "count":
		var n int64
		n, opErr = reader.CountWhere(query(c.do, table))
		got, want = float64(n), c.expect["count"]
	case "describe":
		var result map[string]any
		result, opErr = describe(reader, table)
		want = c.expect["describe"]
		got = project(result, asMap(want)) // compared on the members the case lists
	case "find", "rows":
		got, opErr = rows(reader, query(c.do, table))
		want = c.expect["rows"]
	case "get":
		got, opErr = getRow(reader, table, int64(number(c.do["row"])))
		want = c.expect["row"]
	case "verify":
		var result map[string]any
		result, opErr = reader.Verify()
		got, want = project(result, asMap(c.expect["verify"])), c.expect["verify"]
	default:
		t.Fatalf("[%s] %s: unsupported op %q", fixture, c.id, op)
	}

	if hasErr {
		requireKind(t, fixture, opErr, wantErr)
		return
	}
	if opErr != nil {
		t.Fatalf("[%s] %s: %v", fixture, op, opErr)
	}
	if op != "open" {
		equal(t, fixture, got, want)
	}
}

// readAll opens the file, reads every row of every table and then verifies the whole file, returning the first error.
// This touches every part, so damage in any section (not only the rows) is found (spec 11).
func readAll(path string, c aCase) error {
	reader, err := jazmin.Open(path, openOptions(c.open)...)
	if err != nil {
		return err
	}
	defer reader.Close()
	file, err := reader.Describe()
	if err != nil {
		return err
	}
	for _, table := range file.Tables {
		stream, err := reader.Query(jazmin.NewQuery().Table(table.Name))
		if err != nil {
			return err
		}
		_, err = io.Copy(io.Discard, stream)
		stream.Close()
		if err != nil {
			return err
		}
	}
	_, err = reader.Verify()
	return err
}

// query builds a jazmin.Query from a case's table and its "do" fields.
func query(do map[string]any, table string) *jazmin.Query {
	q := jazmin.NewQuery().Table(table)
	if filter, ok := do["filter"]; ok {
		raw, _ := json.Marshal(filter)
		q.FilterJSON(string(raw))
	}
	if sel, ok := do["select"]; ok {
		q.Select(strList(sel)...)
	}
	if offset, ok := do["offset"]; ok {
		q.Offset(int64(number(offset)))
	}
	if limit, ok := do["limit"]; ok {
		q.Limit(int64(number(limit)))
	}
	if reverse, _ := do["reverse"].(bool); reverse {
		q.Reverse()
	}
	return q
}

// columnsOf returns the table's columns by name, for decoding rows.
func columnsOf(reader *jazmin.Reader, table string) (map[string]jazmin.Column, error) {
	file, err := reader.Describe()
	if err != nil {
		return nil, err
	}
	t := tableOf(file, table)
	cols := make(map[string]jazmin.Column, len(t.Columns))
	for _, col := range t.Columns {
		cols[col.Name] = col
	}
	return cols, nil
}

func tableOf(file *jazmin.FileDescription, name string) jazmin.Table {
	if name == "" {
		return file.Tables[0]
	}
	for _, t := range file.Tables {
		if t.Name == name {
			return t
		}
	}
	return jazmin.Table{}
}

// rows runs a query and returns its rows canonicalised as the suite writes them.
func rows(reader *jazmin.Reader, q *jazmin.Query) ([]any, error) {
	cols, err := columnsOf(reader, q.TableName())
	if err != nil {
		return nil, err
	}
	stream, err := reader.Query(q)
	if err != nil {
		return nil, err
	}
	defer stream.Close()
	whole, err := io.ReadAll(stream)
	if err != nil {
		return nil, err
	}
	return decode(cols, whole)
}

func getRow(reader *jazmin.Reader, table string, row int64) (any, error) {
	cols, err := columnsOf(reader, table)
	if err != nil {
		return nil, err
	}
	stream, err := reader.GetRow(table, row)
	if err != nil {
		return nil, err
	}
	defer stream.Close()
	whole, err := io.ReadAll(stream)
	if err != nil {
		return nil, err
	}
	rows, err := decode(cols, whole)
	if err != nil {
		return nil, err
	}
	if len(rows) == 0 {
		return nil, nil
	}
	return rows[0], nil
}

// decode reads a whole Arrow IPC stream and returns its rows as the suite writes them, keyed by the JAZMIN column type.
func decode(cols map[string]jazmin.Column, stream []byte) ([]any, error) {
	reader, err := ipc.NewReader(bytes.NewReader(stream), ipc.WithAllocator(memory.DefaultAllocator))
	if err != nil {
		return nil, err
	}
	defer reader.Release()
	out := []any{}
	for reader.Next() {
		rec := reader.Record()
		for i := 0; i < int(rec.NumRows()); i++ {
			row := map[string]any{}
			for c := 0; c < int(rec.NumCols()); c++ {
				name := rec.ColumnName(c)
				row[name] = cell(cols[name], rec.Column(c), i)
			}
			out = append(out, row)
		}
	}
	if err := reader.Err(); err != nil {
		return nil, err
	}
	return out, nil
}

// cell turns one Arrow value into the form the suite writes (spec 10.1, README "Values"), using the JAZMIN column type.
func cell(col jazmin.Column, arr arrow.Array, i int) any {
	if arr.IsNull(i) {
		return nil
	}
	switch col.Type {
	case "int":
		return strconv.FormatInt(arr.(*array.Int64).Value(i), 10)
	case "float":
		f := arr.(*array.Float64).Value(i)
		switch {
		case math.IsNaN(f):
			return "NaN"
		case math.IsInf(f, 1):
			return "Infinity"
		case math.IsInf(f, -1):
			return "-Infinity"
		default:
			return f
		}
	case "bool":
		return arr.(*array.Boolean).Value(i)
	case "string":
		return arr.(*array.String).Value(i)
	case "decimal":
		return arr.(*array.String).Value(i)
	case "datetime":
		return momentText(int64(arr.(*array.Timestamp).Value(i)))
	case "binary":
		return base64.StdEncoding.EncodeToString(arr.(*array.Binary).Value(i))
	case "json":
		var v any
		_ = json.Unmarshal([]byte(arr.(*array.String).Value(i)), &v)
		return v
	case "list":
		la := arr.(*array.List)
		start, end := la.ValueOffsets(i)
		child := la.ListValues()
		items := []any{}
		for k := start; k < end; k++ {
			items = append(items, cell(*col.Item, child, int(k)))
		}
		return items
	case "object":
		sa := arr.(*array.Struct)
		fields := map[string]any{}
		for k, field := range col.Fields {
			fields[field.Name] = cell(field, sa.Field(k), i)
		}
		return fields
	default:
		return arr.(*array.String).Value(i)
	}
}

func momentText(ms int64) string {
	return time.UnixMilli(ms).UTC().Format("2006-01-02T15:04:05.000Z07:00")
}

// describe builds the describe map the suite compares against (README, the "describe" operation).
func describe(reader *jazmin.Reader, name string) (map[string]any, error) {
	// A named table that does not exist is a validation error, as the library reports for a count or a query.
	if _, err := reader.CountTable(name); err != nil {
		return nil, err
	}
	file, err := reader.Describe()
	if err != nil {
		return nil, err
	}
	t := tableOf(file, name)
	tableNames := []any{}
	for _, one := range file.Tables {
		tableNames = append(tableNames, one.Name)
	}
	columns := []any{}
	for _, col := range t.Columns {
		columns = append(columns, columnOf(col))
	}
	indexSet := map[string]bool{}
	for _, idx := range t.Indexes {
		indexSet[idx.Column+":"+idx.Kind] = true
	}
	indexes := []any{}
	for key := range indexSet {
		indexes = append(indexes, key)
	}
	sort.Slice(indexes, func(a, b int) bool { return indexes[a].(string) < indexes[b].(string) })
	out := map[string]any{
		"tables":         tableNames,
		"table":          t.Name,
		"columns":        columns,
		"indexes":        indexes,
		"sortedBy":       asAnySlice(t.SortedBy),
		"rowCount":       t.RowCount,
		"metadata":       file.Metadata,
		"readerFeatures": sortedAny(file.ReaderFeatures),
		"writerFeatures": sortedAny(file.WriterFeatures),
		"encrypted":      file.Encrypted,
	}
	for _, key := range t.Sort {
		if key.Nocase || key.Natural {
			sortKeys := []any{}
			for _, k := range t.Sort {
				sortKeys = append(sortKeys, map[string]any{"column": k.Column, "nocase": k.Nocase, "natural": k.Natural})
			}
			out["sort"] = sortKeys
			break
		}
	}
	if file.KDFIterations != nil {
		out["kdfIterations"] = *file.KDFIterations
	}
	return out, nil
}

func columnOf(col jazmin.Column) map[string]any {
	out := map[string]any{"name": col.Name, "type": col.Type, "nullable": col.Nullable}
	if col.Item != nil {
		out["item"] = columnOf(*col.Item)
	}
	if len(col.Fields) > 0 || col.Type == "object" {
		fields := []any{}
		for _, field := range col.Fields {
			fields = append(fields, columnOf(field))
		}
		out["fields"] = fields
	}
	return out
}

// openOptions turns a case's "open" object (after $ref resolution) into jazmin.Open options.
func openOptions(open map[string]any) []jazmin.Option {
	var opts []jazmin.Option
	if key, ok := open["key"].(string); ok {
		opts = append(opts, jazmin.WithKey(key))
	}
	if password, ok := open["password"].(string); ok {
		opts = append(opts, jazmin.WithPassword(password))
	}
	if token, ok := open["unlockToken"].(string); ok {
		opts = append(opts, jazmin.WithUnlockToken(token))
	}
	body := map[string]any{}
	if now, ok := open["now"]; ok {
		body["now"] = now
	}
	if state, ok := open["accessState"]; ok {
		body["accessState"] = state
	}
	if len(body) > 0 {
		raw, _ := json.Marshal(body)
		opts = append(opts, jazmin.WithOpenOptions(string(raw)))
	}
	return opts
}

// requireKind checks that err is the suite's kind of error.
func requireKind(t *testing.T, fixture string, err error, want string) {
	t.Helper()
	if err == nil {
		t.Errorf("[%s] expected error kind %q, got nil", fixture, want)
		return
	}
	if got := kindOf(err); got != want {
		t.Errorf("[%s] error kind = %q (%v), want %q", fixture, got, err, want)
	}
}

func kindOf(err error) string {
	for kind, sentinel := range map[string]error{
		"format":          jazmin.ErrFormat,
		"key":             jazmin.ErrKey,
		"unlock-required": jazmin.ErrUnlockRequired,
		"access-expired":  jazmin.ErrAccessExpired,
		"file-locked":     jazmin.ErrFileLocked,
		"validation":      jazmin.ErrValidation,
		"unsupported":     jazmin.ErrUnsupported,
		"io":              jazmin.ErrIO,
		"internal":        jazmin.ErrInternal,
	} {
		if errors.Is(err, sentinel) {
			return kind
		}
	}
	return ""
}

// equal compares got and want by their canonical JSON, so an integer and a float with the same value, and objects
// whose keys differ only in order, are equal, and so NaN/Infinity (written as strings) do not break json.Marshal.
func equal(t *testing.T, fixture string, got, want any) {
	t.Helper()
	gotJSON, err := json.Marshal(got)
	if err != nil {
		t.Errorf("[%s] marshalling the result: %v", fixture, err)
		return
	}
	wantJSON, _ := json.Marshal(want)
	if !bytes.Equal(gotJSON, wantJSON) {
		t.Errorf("[%s]\n got: %s\nwant: %s", fixture, gotJSON, wantJSON)
	}
}

// project keeps only the keys of want, so verify is compared on the fields the case names.
func project(got, want map[string]any) map[string]any {
	out := map[string]any{}
	for key := range want {
		out[key] = got[key]
	}
	return out
}

// Small helpers for reading the generic JSON of a case.

func str(v any) string {
	s, _ := v.(string)
	return s
}

func number(v any) float64 {
	f, _ := v.(float64)
	return f
}

func asMap(v any) map[string]any {
	m, _ := v.(map[string]any)
	return m
}

func strList(v any) []string {
	list, _ := v.([]any)
	out := make([]string, 0, len(list))
	for _, item := range list {
		out = append(out, str(item))
	}
	return out
}

func asAnySlice(list []string) []any {
	out := []any{}
	for _, s := range list {
		out = append(out, s)
	}
	return out
}

func sortedAny(list []string) []any {
	sorted := append([]string(nil), list...)
	sort.Strings(sorted)
	return asAnySlice(sorted)
}
