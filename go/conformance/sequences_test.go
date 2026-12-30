package conformance

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"go.smithsoft.co.za/jazmin"
)

// TestSequencesConformance writes each sequences-level case's file, runs its steps in order (hold/release a lock as
// another writer would, make and apply change files, append and update), then runs its reading checks. The library's
// writing surface and the change-file functions must give, after every step, exactly what the checks expect.
func TestSequencesConformance(t *testing.T) {
	if os.Getenv("JAZMIN_LIBRARY") == "" {
		t.Skip("set JAZMIN_LIBRARY to the JAZMIN C library to run the conformance suite")
	}
	dir := filepath.Join(spec, "conformance", "cases", "sequences")
	files, err := filepath.Glob(filepath.Join(dir, "*.json"))
	if err != nil || len(files) == 0 {
		t.Fatalf("no case files in %s: %v", dir, err)
	}
	for _, file := range files {
		for _, wc := range loadWriteCases(t, file) {
			wc := wc
			t.Run(wc.id, func(t *testing.T) {
				path := filepath.Join(t.TempDir(), "file.jzm")
				if err := writeCase(wc.write, path); err != nil {
					t.Fatalf("[%s] initial write: %v", wc.id, err)
				}
				runSteps(t, wc, path)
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

func runSteps(t *testing.T, wc aWriteCase, path string) {
	lockPath := path + ".lock"
	changeFiles := map[string][]byte{}
	held := ""
	holding := false
	for _, step := range wc.steps {
		for kind, raw := range step { // a step is a single-key object
			s := asMap(raw)
			switch kind {
			case "hold":
				held = str(s["text"])
				holding = true
				if err := os.WriteFile(lockPath, []byte(held), 0o644); err != nil {
					t.Fatalf("[%s] hold: %v", wc.id, err)
				}
			case "release":
				current, _ := os.ReadFile(lockPath)
				if string(current) != held {
					t.Errorf("[%s] the lock file changed before release", wc.id)
				}
				_ = os.Remove(lockPath)
				holding = false
				held = ""
			case "change":
				changeFiles[str(s["id"])] = changeFileStep(t, wc, s, path)
			case "apply":
				applyStep(t, wc, s, changeFiles, path, holding, lockPath)
			case "append", "update":
				appendOrUpdate(t, wc, kind, s, path, holding, lockPath)
			default:
				t.Fatalf("[%s] unknown step %q", wc.id, kind)
			}
		}
	}
}

// changeFileStep makes a change file with the sender's key, from the file as it is now.
func changeFileStep(t *testing.T, wc aWriteCase, s map[string]any, path string) []byte {
	key := str(s["key"])
	reader, err := jazmin.Open(path, jazmin.WithKey(key), jazmin.WithOpenOptions(`{"accessState":false}`))
	if err != nil {
		t.Fatalf("[%s] change: open: %v", wc.id, err)
	}
	defer reader.Close()
	changes := map[string]any{}
	for _, member := range []string{"update", "add", "delete"} {
		if v, ok := s[member]; ok {
			changes[member] = v
		}
	}
	encoded, _ := json.Marshal(changes)
	// A shared file seals the change file with the open access key's submission key (no key here); a file with a key
	// of its own seals it with that key.
	var sealOpts []jazmin.Option
	if wc.write["access"] == nil {
		sealOpts = append(sealOpts, jazmin.WithKey(key))
	}
	change, err := reader.WriteChanges(string(encoded), sealOpts...)
	if err != nil {
		t.Fatalf("[%s] change %s: %v", wc.id, s["id"], err)
	}
	return change
}

func applyStep(t *testing.T, wc aWriteCase, s map[string]any, changeFiles map[string][]byte, path string, holding bool, lockPath string) {
	change := changeFiles[str(s["change"])]
	ownerKey := str(wc.write["key"])
	ownerPassword := str(wc.write["password"])
	expect := asMap(s["expect"])
	refusedAnother := str(expect["refused"]) == "another-writer"
	overwrite := boolVal(s["overwrite"])

	before := readFileBytes(t, path)
	var applied *jazmin.Applied
	_, err := jazmin.ApplyChanges(path, change, jazmin.ApplyOptions{Key: ownerKey, Password: ownerPassword, OptionsJSON: applyOptionsJSON(overwrite, true)})
	if err == nil {
		if !bytes.Equal(before, readFileBytes(t, path)) {
			t.Errorf("[%s] a dry run changed the file", wc.id)
		}
		applied, err = jazmin.ApplyChanges(path, change, jazmin.ApplyOptions{Key: ownerKey, Password: ownerPassword, OptionsJSON: applyOptionsJSON(overwrite, false)})
	}
	if err != nil {
		if !bytes.Equal(before, readFileBytes(t, path)) {
			t.Errorf("[%s] a refused apply changed the file", wc.id)
		}
		if refusedAnother {
			return
		}
		equal(t, wc.id, project(map[string]any{"error": kindOf(err)}, expect), expect)
		return
	}
	if refusedAnother {
		t.Errorf("[%s] applying %s was not refused", wc.id, s["change"])
		return
	}
	if !holding {
		if _, statErr := os.Stat(lockPath); statErr == nil {
			t.Errorf("[%s] a lock file is left after apply", wc.id)
		}
	}
	got := map[string]any{
		"updated":   float64(applied.Updated),
		"added":     float64(applied.Added),
		"deleted":   float64(applied.Deleted),
		"conflicts": float64(len(applied.Conflicts)),
		"refused":   float64(len(applied.Refused)),
	}
	equal(t, wc.id, project(got, expect), expect)
}

func appendOrUpdate(t *testing.T, wc aWriteCase, kind string, s map[string]any, path string, holding bool, lockPath string) {
	expect := asMap(s["expect"])
	_, mustRefuse := s["expect"]
	refusedAnother := str(expect["refused"]) == "another-writer"
	var before []byte
	if mustRefuse {
		before = readFileBytes(t, path)
	}

	var err error
	if kind == "append" {
		err = runAppend(wc.write, s, path)
	} else {
		err = runUpdate(wc.write, s, path)
	}
	if err != nil {
		if !mustRefuse {
			t.Fatalf("[%s] %s: %v", wc.id, kind, err)
		}
		if !bytes.Equal(before, readFileBytes(t, path)) {
			t.Errorf("[%s] a refused %s changed the file", wc.id, kind)
		}
		if !refusedAnother {
			equal(t, wc.id, project(map[string]any{"error": kindOf(err)}, expect), expect)
		}
		return
	}
	if mustRefuse {
		t.Errorf("[%s] %s was not refused, expected %v", wc.id, kind, expect)
	}
}

func runAppend(write, s map[string]any, path string) error {
	options := map[string]any{}
	for _, member := range []string{"grants", "removeFiles", "table", "keyColumns", "now"} {
		if v, ok := s[member]; ok {
			options[member] = v
		}
	}
	secrets := secretize(options)
	encoded, _ := json.Marshal(options)
	writer, err := jazmin.Append(path, jazmin.WriteOptions{Key: str(write["key"]), Password: str(write["password"]), OptionsJSON: string(encoded), Secrets: secrets})
	if err != nil {
		return err
	}
	defer writer.Close()
	if err := giveInsert(writer, write, s, str(s["table"])); err != nil {
		return err
	}
	if err := addFiles(writer, s); err != nil {
		return err
	}
	_, err = writer.Finish()
	return err
}

func runUpdate(write, s map[string]any, path string) error {
	options := map[string]any{}
	change := map[string]any{}
	if v, ok := s["delete"]; ok {
		change["delete"] = v
	}
	if v, ok := s["masks"]; ok {
		change["masks"] = v
	}
	if len(change) > 0 {
		options["tables"] = map[string]any{"": change}
	}
	for _, member := range []string{"grants", "revoke", "locks", "removeFiles", "now"} {
		if v, ok := s[member]; ok {
			options[member] = v
		}
	}
	if v, present := s["edit"]; present {
		if v == nil {
			options["package"] = map[string]any{}
		} else {
			options["package"] = map[string]any{"edit": v}
		}
	}
	secrets := secretize(options)
	encoded, _ := json.Marshal(options)
	writer, err := jazmin.Update(path, jazmin.WriteOptions{Key: str(write["key"]), Password: str(write["password"]), OptionsJSON: string(encoded), Secrets: secrets})
	if err != nil {
		return err
	}
	defer writer.Close()
	if err := giveInsert(writer, write, s, ""); err != nil {
		return err
	}
	if err := addFiles(writer, s); err != nil {
		return err
	}
	_, err = writer.Finish()
	return err
}

// giveInsert streams a step's "insert" rows to the writer for a table (its rows typed by the file's columns).
func giveInsert(writer *jazmin.Writer, write, s map[string]any, table string) error {
	rows, err := toRaws(s["insert"])
	if err != nil {
		return err
	}
	stream, err := arrowStream(fileColumns(write, table), rows, 3)
	if err != nil {
		return err
	}
	return writer.Rows(table, jazmin.Insert, stream)
}

func addFiles(writer *jazmin.Writer, s map[string]any) error {
	for _, each := range asSlice(s["addFiles"]) {
		stored := asMap(each)
		if err := writer.File(fileJSON(stored), storedBytes(asMap(stored["content"]))); err != nil {
			return err
		}
	}
	return nil
}

// fileColumns are the columns of the file's table (the single table, or the named one), to type a step's rows.
func fileColumns(write map[string]any, table string) []colSpec {
	if cols, ok := write["columns"]; ok {
		specs, _ := toColSpecs(cols)
		return specs
	}
	all := asSlice(write["tables"])
	for _, each := range all {
		spec := asMap(each)
		if str(spec["name"]) == table {
			specs, _ := toColSpecs(spec["columns"])
			return specs
		}
	}
	if len(all) > 0 {
		specs, _ := toColSpecs(asMap(all[0])["columns"])
		return specs
	}
	return nil
}

func applyOptionsJSON(overwrite, dryRun bool) string {
	options := map[string]any{}
	if overwrite {
		options["overwrite"] = true
	}
	if dryRun {
		options["dryRun"] = true
	}
	encoded, _ := json.Marshal(options)
	return string(encoded)
}

func readFileBytes(t *testing.T, path string) []byte {
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("reading %s: %v", path, err)
	}
	return data
}

func boolVal(v any) bool {
	b, _ := v.(bool)
	return b
}
