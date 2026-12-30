package conformance

import (
	"encoding/base64"
	"encoding/json"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"go.smithsoft.co.za/jazmin"
)

// writingLevels are the conformance levels that write a file and then read it back. (sequences is added in a later
// step.)
var writingLevels = []string{"write"}

// aWriteCase is one write-level case after $ref resolution: the file to write, the reading checks run against it, and
// the error kind the case expects when the write must be refused.
type aWriteCase struct {
	id        string
	write     map[string]any
	steps     []map[string]any // each a single-key step object (sequences level); nil for the write level
	checks    []map[string]any
	expectErr string
}

func loadWriteCases(t *testing.T, path string) []aWriteCase {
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
	var out []aWriteCase
	for _, rawCase := range file.Cases {
		var one map[string]any
		if err := json.Unmarshal(rawCase, &one); err != nil {
			t.Fatalf("parsing a case in %s: %v", path, err)
		}
		resolved := resolve(t, one).(map[string]any)
		wc := aWriteCase{
			id:        str(resolved["id"]),
			write:     asMap(resolved["write"]),
			expectErr: str(asMap(resolved["expect"])["error"]),
		}
		for _, st := range asSlice(resolved["steps"]) {
			wc.steps = append(wc.steps, asMap(st))
		}
		for _, ch := range asSlice(resolved["checks"]) {
			wc.checks = append(wc.checks, asMap(ch))
		}
		out = append(out, wc)
	}
	return out
}

// TestWriteConformance writes each write-level case through the library (rows built as Arrow IPC with Apache Arrow, as
// a user would), then runs the case's reading checks against the file it wrote; a case that must be refused is held to
// its error kind and must leave nothing behind.
func TestWriteConformance(t *testing.T) {
	if os.Getenv("JAZMIN_LIBRARY") == "" {
		t.Skip("set JAZMIN_LIBRARY to the JAZMIN C library to run the conformance suite")
	}
	for _, level := range writingLevels {
		dir := filepath.Join(spec, "conformance", "cases", level)
		files, err := filepath.Glob(filepath.Join(dir, "*.json"))
		if err != nil || len(files) == 0 {
			t.Fatalf("no case files in %s: %v", dir, err)
		}
		for _, file := range files {
			for _, wc := range loadWriteCases(t, file) {
				wc := wc
				t.Run(wc.id, func(t *testing.T) {
					path := filepath.Join(t.TempDir(), strings.ReplaceAll(wc.id, "/", "--")+".jzm")
					err := writeCase(wc.write, path)
					if wc.expectErr != "" {
						requireKind(t, wc.id, err, wc.expectErr)
						if _, statErr := os.Stat(path); statErr == nil {
							t.Errorf("[%s] a refused file is left", wc.id)
						}
						return
					}
					if err != nil {
						t.Fatalf("[%s] write: %v", wc.id, err)
					}
					for _, check := range wc.checks {
						runAt(t, wc.id, path, aCase{
							id:     wc.id,
							open:   asMap(check["open"]),
							do:     asMap(check["do"]),
							expect: asMap(check["expect"]),
							table:  str(check["table"]),
						})
					}
				})
			}
		}
	}
}

// tableData is the rows a case writes for one table, with the columns that describe them.
type tableData struct {
	name    string
	columns []colSpec
	rows    []json.RawMessage
}

// writeCase writes a case's file through the library: Create with the options the case gives, each table's rows as an
// Arrow IPC stream, then the stored files, then Finish. An error (a refusal) is returned for the caller to check.
func writeCase(write map[string]any, path string) error {
	tables, optionsJSON, key, password, secrets, err := buildCreate(write)
	if err != nil {
		return err
	}
	writer, err := jazmin.Create(path, jazmin.WriteOptions{Key: key, Password: password, OptionsJSON: optionsJSON, Secrets: secrets})
	if err != nil {
		return err
	}
	defer writer.Close()
	for _, td := range tables {
		stream, err := arrowStream(td.columns, td.rows, 3)
		if err != nil {
			return err
		}
		if err := writer.Rows(td.name, jazmin.Insert, stream); err != nil {
			return err
		}
	}
	for _, each := range asSlice(write["files"]) {
		stored := asMap(each)
		if err := writer.File(fileJSON(stored), storedBytes(asMap(stored["content"]))); err != nil {
			return err
		}
	}
	_, err = writer.Finish()
	return err
}

// buildCreate turns a case's "write" into the tables' data, the options JSON for jazmin_create (everything but the
// data, the key and the password), and the key and password themselves.
func buildCreate(write map[string]any) (tables []tableData, optionsJSON, key, password string, secrets map[string]string, err error) {
	options := map[string]any{}
	for _, member := range []string{"metadata", "chunkRows", "chunkBytes", "codec", "level", "kdfIterations", "sortedBy", "links", "compactIndexes"} {
		if v, ok := write[member]; ok {
			options[member] = v
		}
	}
	if list, ok := write["tables"]; ok {
		specs := make([]any, 0)
		for _, each := range asSlice(list) {
			table := asMap(each)
			spec := map[string]any{}
			for k, v := range table {
				if k != "rows" { // the rows are data, given to the writer, not create options
					spec[k] = v
				}
			}
			specs = append(specs, spec)
			columns, convErr := toColSpecs(table["columns"])
			if convErr != nil {
				return nil, "", "", "", nil, convErr
			}
			rows, convErr := toRaws(table["rows"])
			if convErr != nil {
				return nil, "", "", "", nil, convErr
			}
			tables = append(tables, tableData{name: str(table["name"]), columns: columns, rows: rows})
		}
		options["tables"] = specs
	} else {
		if cols, ok := write["columns"]; ok {
			options["columns"] = cols
		}
		columns, convErr := toColSpecs(write["columns"])
		if convErr != nil {
			return nil, "", "", "", nil, convErr
		}
		rows, convErr := toRaws(write["rows"])
		if convErr != nil {
			return nil, "", "", "", nil, convErr
		}
		tables = append(tables, tableData{name: "", columns: columns, rows: rows})
	}
	// A new file's document settings and locks (not used by the write level; here for later steps).
	if edit, ok := write["edit"]; ok {
		options["package"] = map[string]any{"edit": edit}
	}
	for _, member := range []string{"access", "locks"} {
		if v, ok := write[member]; ok {
			options[member] = v
		}
	}
	secrets = secretize(options)
	encoded, err := json.Marshal(options)
	if err != nil {
		return nil, "", "", "", nil, err
	}
	return tables, string(encoded), str(write["key"]), str(write["password"]), secrets, nil
}

// secretize moves every secret an options object names by value — the keys of grants (in "access" or at the top
// level), the passwords and tokens of locks, and the access keys of "revoke" — into a secret set under generated
// names, and puts those names in their place, as jazmin_create and the other writers require. It returns nil when
// there are none, so a plain file is still written with no secrets.
func secretize(options map[string]any) map[string]string {
	secrets := map[string]string{}
	add := func(value string) string {
		name := "s" + strconv.Itoa(len(secrets))
		secrets[name] = value
		return name
	}
	grantsIn := func(container map[string]any) {
		for _, each := range asSlice(container["grants"]) {
			grant := asMap(each)
			if key, ok := grant["key"].(string); ok {
				grant["key"] = add(key)
			}
			if token, ok := grant["unlockToken"].(string); ok {
				grant["unlockToken"] = add(token)
			}
			// A grant's expiry, which the suite writes as a time, is given to the C interface as milliseconds.
			if when, ok := grant["expires"].(string); ok {
				if moment, err := time.Parse(time.RFC3339, when); err == nil {
					grant["expires"] = float64(moment.UnixMilli())
				}
			}
		}
	}
	grantsIn(options)
	if access := asMap(options["access"]); access != nil {
		grantsIn(access)
	}
	for _, each := range asSlice(options["locks"]) {
		lock := asMap(each)
		if password, ok := lock["password"].(string); ok {
			lock["password"] = add(password)
		}
		if token, ok := lock["unlockToken"].(string); ok {
			lock["unlockToken"] = add(token)
		}
	}
	if revoke := asSlice(options["revoke"]); revoke != nil {
		names := make([]any, len(revoke))
		for i, key := range revoke {
			names[i] = add(str(key))
		}
		options["revoke"] = names
	}
	if len(secrets) == 0 {
		return nil
	}
	return secrets
}

func toColSpecs(v any) ([]colSpec, error) {
	if v == nil {
		return nil, nil
	}
	encoded, err := json.Marshal(v)
	if err != nil {
		return nil, err
	}
	var specs []colSpec
	return specs, json.Unmarshal(encoded, &specs)
}

func toRaws(v any) ([]json.RawMessage, error) {
	list := asSlice(v)
	out := make([]json.RawMessage, len(list))
	for i, each := range list {
		encoded, err := json.Marshal(each)
		if err != nil {
			return nil, err
		}
		out[i] = encoded
	}
	return out, nil
}

// fileJSON is a stored file's description for jazmin_writer_file: everything the case gives but its content bytes.
func fileJSON(stored map[string]any) string {
	description := map[string]any{}
	for k, v := range stored {
		if k != "content" {
			description[k] = v
		}
	}
	encoded, _ := json.Marshal(description)
	return string(encoded)
}

// storedBytes is a stored file's bytes (spec 6.8): its text as UTF-8, its base64, or a unit repeated to a size.
func storedBytes(content map[string]any) []byte {
	if text, ok := content["text"].(string); ok {
		return []byte(text)
	}
	if encoded, ok := content["base64"].(string); ok {
		data, _ := base64.StdEncoding.DecodeString(encoded)
		return data
	}
	unit, _ := base64.StdEncoding.DecodeString(str(content["repeat"]))
	size := int(number(content["size"]))
	out := make([]byte, size)
	for i := range out {
		if len(unit) > 0 {
			out[i] = unit[i%len(unit)]
		}
	}
	return out
}
