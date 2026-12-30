package jazmin

import (
	"encoding/json"
	"runtime"
)

// ApplyOptions configures ApplyChanges. Key or Password opens the file (both empty for a file with neither; a file
// shared with access keys takes its owner key as Key). OptionsJSON is the apply options the C interface documents
// ({"overwrite","dryRun","keyId","receivedAt"}) as JSON text, or "".
type ApplyOptions struct {
	Key         string
	Password    string
	OptionsJSON string
}

// Applied is what ApplyChanges did, parsed from the JSON the C interface returns (kept whole in Raw). Sender is the
// sender's access key id, or nil in a file that is not shared. Conflicts are changes held back (the row moved on);
// Refused are changes the document or the sender's grant does not allow.
type Applied struct {
	Raw         json.RawMessage
	Sender      *string           `json:"sender"`
	FileChanged bool              `json:"fileChanged"`
	Updated     int64             `json:"updated"`
	Added       int64             `json:"added"`
	Deleted     int64             `json:"deleted"`
	Conflicts   []json.RawMessage `json:"conflicts"`
	Refused     []json.RawMessage `json:"refused"`
}

// ApplyChanges applies a change file (its bytes) to the file at path, as its document allows changes now, and reports
// what was done. A dry run (OptionsJSON {"dryRun":true}) works out the same answer and writes nothing.
func ApplyChanges(path string, change []byte, o ApplyOptions) (*Applied, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := n.applyChanges(
		cs.str(path),
		change, uint64(len(change)),
		cs.opt(o.Key, o.Key != ""),
		cs.opt(o.Password, o.Password != ""),
		cs.opt(o.OptionsJSON, o.OptionsJSON != ""),
		&buf, &errPtr)
	cs.keepAlive()
	runtime.KeepAlive(change)
	if err := n.check(status, errPtr); err != nil {
		return nil, err
	}
	raw := n.takeBytes(&buf)
	applied := &Applied{Raw: append(json.RawMessage(nil), raw...)}
	if err := json.Unmarshal(raw, applied); err != nil {
		return nil, &Error{Code: statusInternal, Message: "jazmin: cannot read what was applied: " + err.Error()}
	}
	return applied, nil
}
