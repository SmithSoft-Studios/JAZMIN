package conformance

import (
	"bytes"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"math"
	"os"
	"path/filepath"
	"regexp"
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

// readingLevels are every reading level of the conformance suite.
var readingLevels = []string{"plain", "query", "encrypted", "shared", "files", "signed", "merged", "versions"}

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
	doRaw  map[string]json.RawMessage // the "do" members as written, so an export shape keeps its key order
	expect map[string]any
}

func loadCases(t *testing.T, path string) []aCase {
	t.Helper()
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("reading %s: %v", path, err)
	}
	var file struct {
		Cases []json.RawMessage `json:"cases"`
	}
	if err := json.Unmarshal(raw, &file); err != nil {
		t.Fatalf("parsing %s: %v", path, err)
	}
	var out []aCase
	for _, rawCase := range file.Cases {
		var one map[string]any
		if err := json.Unmarshal(rawCase, &one); err != nil {
			t.Fatalf("parsing a case in %s: %v", path, err)
		}
		resolved := resolve(t, one).(map[string]any)
		// Keep the "do" members as written: json.Unmarshal into a map loses key order, which an export shape needs.
		var rawFields struct {
			Do map[string]json.RawMessage `json:"do"`
		}
		_ = json.Unmarshal(rawCase, &rawFields)
		out = append(out, aCase{
			id:     str(resolved["id"]),
			files:  strList(resolved["files"]),
			table:  str(resolved["table"]),
			open:   asMap(resolved["open"]),
			do:     asMap(resolved["do"]),
			doRaw:  rawFields.Do,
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
	runAt(t, fixture, filepath.Join(spec, "fixtures", filepath.FromSlash(fixture)), c)
}

// runAt runs one case's single op against the file already at path (a fixture, or one the write levels just wrote)
// and checks its result. The write levels reuse it for each of a case's checks.
func runAt(t *testing.T, fixture, path string, c aCase) {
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

	// verify-publisher asks who signed a file (an unsigned, a bad or a damaged file is an answer, not an error), so it
	// takes a path and needs no open reader. It uses the test-only roots the case names.
	if op == "verify-publisher" {
		got, err := verifyPublisherOp(c, path)
		if hasErr {
			requireKind(t, fixture, err, wantErr)
			return
		}
		if err != nil {
			t.Fatalf("[%s] verify-publisher: %v", fixture, err)
		}
		equal(t, fixture, got, c.expect)
		return
	}

	reader, err := jazmin.Open(path, openOptions(c.open)...)
	if err != nil {
		if hasErr {
			requireKind(t, fixture, err, wantErr)
			return
		}
		t.Fatalf("[%s] Open: %v", fixture, err)
	}
	defer reader.Close()
	if err := applyUnlocks(reader, c.open); err != nil {
		if hasErr {
			requireKind(t, fixture, err, wantErr)
			return
		}
		t.Fatalf("[%s] unlock: %v", fixture, err)
	}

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
	case "send":
		// A change file made with this key (spec 7.9): no error when the key may send these changes, else the refusal.
		opErr = sendOp(reader, c.do, c.open)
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
	case "versions":
		// The versions a file holds (spec 11.3), newest first. WrittenAt is left out: it differs per fixture and is
		// a string here but a number in JavaScript, so the cases compare only version, note and rows. Built as maps
		// so the JSON keys sort the same way the decoded expectation does.
		var versions []jazmin.FileVersion
		versions, opErr = reader.Versions()
		if opErr == nil {
			list := make([]any, len(versions))
			for i, v := range versions {
				tables := make([]any, len(v.Rows))
				for j, t := range v.Rows {
					tables[j] = map[string]any{"table": t.Table, "rows": float64(t.Rows)}
				}
				var note any
				if v.Note != nil {
					note = *v.Note
				}
				list[i] = map[string]any{"version": float64(v.Version), "note": note, "rows": tables}
			}
			got = list
		}
		want = c.expect["versions"]
	case "shape":
		got, opErr = shapeOp(reader, table, c.do, c.doRaw["shape"])
		want = c.expect
	case "files":
		got, opErr = filesOp(reader)
		want = c.expect
	case "actions":
		got, opErr = actionsOp(reader, str(c.do["path"]))
		want = c.expect
	case "locks":
		got, opErr = listViewOp(reader, "locks")
		want = c.expect
	case "shapes":
		got, opErr = listViewOp(reader, "shapes")
		want = c.expect
	case "package":
		got, opErr = packageOp(reader)
		want = c.expect
	case "masked":
		got, opErr = maskedOp(reader, table)
		want = c.expect
	case "access":
		got, opErr = accessOp(reader, table)
		want = c.expect
	case "merged":
		got, opErr = mergedOp(reader, c.do, table)
		want = c.expect
	case "read-file":
		got, opErr = readFileWholeOp(reader, str(c.do["path"]))
		want = c.expect
	case "read-file-range":
		end := jazmin.ReadWhole
		if v, ok := c.do["end"]; ok {
			end = uint64(number(v))
		}
		got, opErr = readFileRangeOp(reader, str(c.do["path"]), uint64(number(c.do["start"])), end)
		want = c.expect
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
	if op != "open" && op != "send" {
		equal(t, fixture, got, want)
	}
}

// sendOp makes a change file with the reader's key, to check the key may send a case's changes (spec 7.9). A file
// with a key of its own seals the change file with it; a file shared with access keys (an open key that begins
// "jza1-") seals it with the open key's submission key, so no key is given here.
func sendOp(reader *jazmin.Reader, do, open map[string]any) error {
	changes := map[string]any{}
	for _, member := range []string{"update", "add", "delete"} {
		if v, ok := do[member]; ok {
			changes[member] = v
		}
	}
	encoded, err := json.Marshal(changes)
	if err != nil {
		return err
	}
	var seal []jazmin.Option
	if key := str(open["key"]); !strings.HasPrefix(key, "jza1") {
		if key != "" {
			seal = append(seal, jazmin.WithKey(key))
		}
		if password := str(open["password"]); password != "" {
			seal = append(seal, jazmin.WithPassword(password))
		}
	}
	_, err = reader.WriteChanges(string(encoded), seal...)
	return err
}

// readAll opens the file, reads every row of every table and then verifies the whole file, returning the first error.
// This touches every part, so damage in any section (not only the rows) is found (spec 11).
func readAll(path string, c aCase) error {
	reader, err := jazmin.Open(path, openOptions(c.open)...)
	if err != nil {
		return err
	}
	defer reader.Close()
	if err := applyUnlocks(reader, c.open); err != nil {
		return err
	}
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
	if asOf, ok := open["asOf"].(float64); ok { // open the file as of an earlier version (spec 11.3)
		opts = append(opts, jazmin.WithAsOf(uint64(asOf)))
	}
	// The suite only reads, so it keeps no record of a key's last use (spec, "The clock"); without it the test
	// machine's clock would trip the rollback check against a key whose stored last access is in the future.
	body := map[string]any{"accessState": false}
	if now, ok := open["now"]; ok {
		if text, isText := now.(string); isText {
			if moment, err := time.Parse(time.RFC3339, text); err == nil {
				now = moment.UnixMilli() // the option takes milliseconds since 1970, the case an ISO time
			}
		}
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

// applyUnlocks opens each lock the case's "open" lists, after the reader is open (spec 7.6, 6.8).
func applyUnlocks(reader *jazmin.Reader, open map[string]any) error {
	for _, item := range asSlice(open["unlock"]) {
		lock := asMap(item)
		if err := reader.Unlock(str(lock["lock"]), str(lock["password"]), str(lock["unlockToken"])); err != nil {
			return err
		}
	}
	return nil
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

// shapeOp runs an export shape (spec 10.4) and returns {"json": …} or {"xml": …}, the text the shape produced.
func shapeOp(reader *jazmin.Reader, table string, do map[string]any, raw json.RawMessage) (any, error) {
	shapeValue := do["shape"]
	if len(raw) == 0 {
		raw, _ = json.Marshal(shapeValue) // only when the shape came from a $ref, which keeps no order of its own
	}
	exportTable := table
	if _, isName := shapeValue.(string); isName {
		exportTable = "" // a saved shape reads the table it was saved for
	}
	options := map[string]any{}
	for _, key := range []string{"filter", "format", "pretty", "root"} {
		if value, ok := do[key]; ok {
			options[key] = value
		}
	}
	optionsJSON := ""
	if len(options) > 0 {
		b, _ := json.Marshal(options)
		optionsJSON = string(b)
	}
	out, err := reader.Export(exportTable, string(raw), optionsJSON)
	if err != nil {
		return nil, err
	}
	if format, _ := do["format"].(string); format == "xml" {
		return map[string]any{"xml": comparableXML(string(out))}, nil
	}
	var compact bytes.Buffer
	if err := json.Compact(&compact, out); err != nil {
		return nil, err
	}
	return map[string]any{"json": compact.String()}, nil // compact, but key order kept
}

var (
	xmlToken     = regexp.MustCompile(`<\?[^>]*\?>|<[^>"]*(?:"[^"]*"[^>"]*)*>|[^<]+`)
	xmlReference = regexp.MustCompile(`&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);`)
	xmlAttribute = regexp.MustCompile(`[ \t\r\n]([^ \t\r\n=]+)[ \t\r\n]*=[ \t\r\n]*"([^"]*)"`)
	xmlName      = regexp.MustCompile(`[^ \t\r\n]+`)
	xmlLineEnd   = regexp.MustCompile(`\r\n|[\t\r\n]`)
	xmlNamed     = map[string]string{"amp": "&", "lt": "<", "gt": ">", "quot": "\"", "apos": "'"}
	xmlEscape    = strings.NewReplacer("&", "&amp;", "<", "&lt;", ">", "&gt;", "\"", "&quot;")
)

// comparableXML reduces exported XML to the one form the suite stores (README, "The XML of a shape"): no declaration,
// no whitespace-only text (a pretty printer's indentation), each tag's attributes in place, and every text or
// attribute value made what an XML reader gives for it (references resolved, line ends normalised) then escaped the
// one way. A pretty printer and a compact one then compare equal.
func comparableXML(x string) string {
	var out strings.Builder
	for _, t := range xmlToken.FindAllString(x, -1) {
		switch {
		case strings.HasPrefix(t, "<?"):
			continue
		case t[0] != '<':
			if strings.Trim(t, " \t\r\n") != "" {
				out.WriteString(xmlText(t, false))
			}
		case t[1] == '/':
			out.WriteString("</" + strings.Trim(t[2:len(t)-1], " \t\r\n") + ">")
		default:
			empty := strings.HasSuffix(t, "/>")
			end := len(t) - 1
			if empty {
				end = len(t) - 2
			}
			inner := t[1:end]
			name := xmlName.FindString(inner)
			out.WriteString("<" + name)
			for _, a := range xmlAttribute.FindAllStringSubmatch(inner, -1) {
				out.WriteString(" " + a[1] + `="` + xmlText(a[2], true) + `"`)
			}
			out.WriteString(">")
			if empty {
				out.WriteString("</" + name + ">")
			}
		}
	}
	return out.String()
}

// xmlText makes a text or attribute value what an XML reader gives for it as written (XML 1.0, 2.11 and 3.3.3): a
// line end becomes a line feed, and in an attribute a tab or a line end becomes a space; then references resolve (a
// carriage return meant to survive is written as one, so it comes back here). The result is escaped the one way.
func xmlText(written string, attribute bool) string {
	var part string
	if attribute {
		part = xmlLineEnd.ReplaceAllString(written, " ")
	} else {
		part = strings.ReplaceAll(strings.ReplaceAll(written, "\r\n", "\n"), "\r", "\n")
	}
	decoded := xmlReference.ReplaceAllStringFunc(part, func(match string) string {
		entity := xmlReference.FindStringSubmatch(match)[1]
		if entity[0] != '#' {
			return xmlNamed[entity]
		}
		var code int64
		if entity[1] == 'x' {
			code, _ = strconv.ParseInt(entity[2:], 16, 32)
		} else {
			code, _ = strconv.ParseInt(entity[1:], 10, 32)
		}
		return string(rune(code))
	})
	return xmlEscape.Replace(decoded)
}

// filesOp lists the stored files as the suite writes them: path, type, size, sha256 and lock when there is one.
func filesOp(reader *jazmin.Reader) (any, error) {
	list, err := jsonArray(reader, "files")
	if err != nil {
		return nil, err
	}
	files := []any{}
	for _, item := range list {
		f := item.(map[string]any)
		one := map[string]any{"path": f["path"], "type": f["type"], "size": f["size"], "sha256": f["sha256"]}
		if lock, ok := f["lock"]; ok {
			one["lock"] = lock
		}
		files = append(files, one)
	}
	return map[string]any{"files": files}, nil
}

// actionsOp returns one stored file's actions; a path that is not among the files is a validation error.
func actionsOp(reader *jazmin.Reader, path string) (any, error) {
	list, err := jsonArray(reader, "files")
	if err != nil {
		return nil, err
	}
	for _, item := range list {
		f := item.(map[string]any)
		if str(f["path"]) == path {
			return map[string]any{"actions": f["actions"]}, nil
		}
	}
	return nil, jazmin.ErrValidation
}

// listViewOp returns a whole describe view ("locks" or "shapes") as {what: [...]}.
func listViewOp(reader *jazmin.Reader, what string) (any, error) {
	list, err := jsonArray(reader, what)
	if err != nil {
		return nil, err
	}
	return map[string]any{what: list}, nil
}

// packageOp returns the document's viewer settings, or null.
func packageOp(reader *jazmin.Reader) (any, error) {
	raw, err := reader.DescribeJSON("package")
	if err != nil {
		return nil, err
	}
	var pkg any
	if err := json.Unmarshal(raw, &pkg); err != nil {
		return nil, err
	}
	return map[string]any{"package": pkg}, nil
}

// maskedOp lists the table's masked columns (spec 7.6.8), each without its "table" member.
func maskedOp(reader *jazmin.Reader, table string) (any, error) {
	list, err := jsonArray(reader, "masked")
	if err != nil {
		return nil, err
	}
	masked := []any{}
	for _, item := range list {
		m := item.(map[string]any)
		if str(m["table"]) != table {
			continue
		}
		one := map[string]any{}
		for key, value := range m {
			if key != "table" {
				one[key] = value
			}
		}
		masked = append(masked, one)
	}
	return map[string]any{"masked": masked}, nil
}

// accessOp reshapes the "access" view into the flat form the suite compares (spec 7.6.5): the per-table fields of the
// case's table at the top level, and either the owner's grants and group columns or the access key's own facts.
func accessOp(reader *jazmin.Reader, table string) (any, error) {
	raw, err := reader.DescribeJSON("access")
	if err != nil {
		return nil, err
	}
	var info map[string]any
	if err := json.Unmarshal(raw, &info); err != nil {
		return nil, err
	}
	if info == nil {
		return map[string]any{"access": nil}, nil
	}
	var te map[string]any
	for _, t := range info["tables"].([]any) {
		tm := t.(map[string]any)
		if str(tm["table"]) == table {
			te = tm
		}
	}
	visible := append([]any{}, asSlice(info["visiblePartitions"])...)
	sort.Slice(visible, func(a, b int) bool { return str(visible[a]) < str(visible[b]) })
	access := map[string]any{
		"isOwner":             info["isOwner"],
		"partitionBy":         te["partitionBy"],
		"columnGroups":        te["columnGroups"],
		"visiblePartitions":   visible,
		"visibleColumnGroups": te["visibleColumnGroups"],
	}
	if info["isOwner"] == true {
		access["grants"] = orEmptyArray(info["grants"])
		access["groupColumns"] = orEmptyObject(te["groupColumns"])
	} else {
		access["keyId"] = info["keyId"]
		access["online"] = info["online"]
		if v, ok := info["expires"]; ok {
			access["expires"] = v
		}
		if v, ok := info["edit"]; ok {
			access["edit"] = v
		}
		if v, ok := info["editLost"]; ok && v == true {
			access["editLost"] = true
		}
	}
	return map[string]any{"access": access}, nil
}

// mergedOp reads a table with each masked column as one column (spec 7.6.8): the columns the stream declares, and its
// rows decoded with those columns (a masked column comes back as text).
func mergedOp(reader *jazmin.Reader, do map[string]any, table string) (any, error) {
	merge := query(do, table).MaskedAsOne()
	if reveal, ok := do["reveal"]; ok {
		merge.Reveal(reveal)
	}
	stream, err := reader.Query(merge)
	if err != nil {
		return nil, err
	}
	defer stream.Close()
	whole, err := io.ReadAll(stream)
	if err != nil {
		return nil, err
	}
	specs, err := jazmin.ArrowColumns(whole)
	if err != nil {
		return nil, err
	}
	tableCols, err := columnsOf(reader, table)
	if err != nil {
		return nil, err
	}
	columns := []any{}
	decodeCols := map[string]jazmin.Column{}
	for _, spec := range specs {
		columns = append(columns, map[string]any{"name": spec.Name, "type": spec.Type})
		if own, ok := tableCols[spec.Name]; ok && own.Type == spec.Type {
			decodeCols[spec.Name] = own
		} else {
			decodeCols[spec.Name] = jazmin.Column{Name: spec.Name, Type: spec.Type, Nullable: true}
		}
	}
	decoded, err := decode(decodeCols, whole)
	if err != nil {
		return nil, err
	}
	return map[string]any{"merged": map[string]any{"columns": columns, "rows": decoded}}, nil
}

// readFileWholeOp reads a whole stored file and reports its size and SHA-256 (the whole read also checks the SHA-256).
func readFileWholeOp(reader *jazmin.Reader, path string) (any, error) {
	bytesRead, err := reader.ReadFile(path, 0, jazmin.ReadWhole)
	if err != nil {
		return nil, err
	}
	sum := sha256.Sum256(bytesRead)
	return map[string]any{"file": map[string]any{"size": float64(len(bytesRead)), "sha256": hex.EncodeToString(sum[:])}}, nil
}

// readFileRangeOp reads part of a stored file and returns the bytes, base64-encoded.
func readFileRangeOp(reader *jazmin.Reader, path string, start, end uint64) (any, error) {
	bytesRead, err := reader.ReadFile(path, start, end)
	if err != nil {
		return nil, err
	}
	return map[string]any{"bytes": base64.StdEncoding.EncodeToString(bytesRead)}, nil
}

// jsonArray parses a describe view ("files", "locks", "masked", "shapes") as a JSON array, empty when the view is null.
func jsonArray(reader *jazmin.Reader, what string) ([]any, error) {
	raw, err := reader.DescribeJSON(what)
	if err != nil {
		return nil, err
	}
	var list []any
	if err := json.Unmarshal(raw, &list); err != nil {
		return nil, err
	}
	if list == nil {
		list = []any{}
	}
	return list, nil
}

func asSlice(v any) []any {
	list, _ := v.([]any)
	return list
}

func orEmptyArray(v any) any {
	if v == nil {
		return []any{}
	}
	return v
}

func orEmptyObject(v any) any {
	if v == nil {
		return map[string]any{}
	}
	return v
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
