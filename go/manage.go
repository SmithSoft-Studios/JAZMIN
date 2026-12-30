package jazmin

import (
	"encoding/json"
	"runtime"
)

// Compacted is what Compact reports: a row per table of the file as it is afterwards, the file's size before and after
// (read while the file is held, so both are of the versions read and written), and the raw JSON the C interface gave.
type Compacted struct {
	Tables      []TableWritten `json:"tables"`
	BytesBefore int64          `json:"bytesBefore"`
	BytesAfter  int64          `json:"bytesAfter"`
	Raw         json.RawMessage
}

// Compact writes the file at path again in full (spec 11.1): the rows that appends deleted or replaced are left out,
// the versions before the last are gone, and each index is one piece again. key or password is what opens the file
// (both "" for a file with neither; a shared file takes its owner key as key). optionsJSON is "" or the file-wide
// options to write with ({"codec","level","chunkRows","chunkBytes","compactIndexes","regroup"}); "regroup":true stores
// each partition's rows together, merging the many small chunks that appends from different keys leave behind.
func Compact(path, key, password, optionsJSON string) (*Compacted, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := n.compact(
		cs.str(path),
		cs.opt(key, key != ""),
		cs.opt(password, password != ""),
		cs.opt(optionsJSON, optionsJSON != ""),
		&buf, &errPtr)
	cs.keepAlive()
	if err := n.check(status, errPtr); err != nil {
		return nil, err
	}
	raw := n.takeBytes(&buf)
	out := &Compacted{Raw: append(json.RawMessage(nil), raw...)}
	if err := json.Unmarshal(raw, out); err != nil {
		return nil, &Error{Code: statusInternal, Message: "jazmin: cannot read the compact result: " + err.Error()}
	}
	return out, nil
}

// RotateKey writes the file at path again under another key or a password (spec 11.1): only the new one opens the
// result. key or password is what opens the file now ("" for the one that does not apply); exactly one of newKey
// ("jzk1-…", from GenerateKey) or newPassword is the new secret, the other "". optionsJSON is "" or
// {"kdfIterations": the rounds that make a new password into its key}. Copies of the old version stay readable with
// the old secret; a file with no key has none to change, and a shared file's owner key is changed with RotateOwnerKey.
// It returns the new file's size in bytes.
func RotateKey(path, key, password, newKey, newPassword, optionsJSON string) (int64, error) {
	n, err := lib()
	if err != nil {
		return 0, err
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := n.rotateKey(
		cs.str(path),
		cs.opt(key, key != ""),
		cs.opt(password, password != ""),
		cs.opt(newKey, newKey != ""),
		cs.opt(newPassword, newPassword != ""),
		cs.opt(optionsJSON, optionsJSON != ""),
		&buf, &errPtr)
	cs.keepAlive()
	if err := n.check(status, errPtr); err != nil {
		return 0, err
	}
	var doc struct {
		Bytes int64 `json:"bytes"`
	}
	if err := json.Unmarshal(n.takeBytes(&buf), &doc); err != nil {
		return 0, &Error{Code: statusInternal, Message: "jazmin: cannot read the rotate-key result: " + err.Error()}
	}
	return doc.Bytes, nil
}

// RotatedAccessKey is the new access key a RotateOwnerKey made for one surviving grant. Previous is the id of the key
// the grant had (16 hexadecimal digits, as the "access" view of DescribeJSON gives it); KeyID is the new key's id. Key
// is the new access key ("jza1-…") and UnlockToken ("jzu1-…", "" for an offline grant) its new unlock token, both
// resolved to their values. Label, Mode ("offline" or "online") and Expires (a datetime, "" when the grant does not
// expire) are the grant's, as a grant's are described.
type RotatedAccessKey struct {
	Previous    string
	KeyID       string
	Key         string
	UnlockToken string
	Label       string
	Mode        string
	Expires     string
}

// RotatedOwner is what RotateOwnerKey reports: the new owner key ("jzk1-…"), resolved to its value, and a new access
// key for each surviving grant (in the file's order). Raw is the C interface's JSON, in which the keys and tokens are
// the names they were given in the set, not the secrets themselves.
type RotatedOwner struct {
	OwnerKey   string
	AccessKeys []RotatedAccessKey
	Raw        json.RawMessage
}

// RotateOwnerKey gives a file shared with access keys a new owner key, for when the old one may be known to someone
// else. ownerKey is the owner key now; newOwnerKey is the new one ("jzk1-…", from GenerateKey), or "" for one made
// here. Every access key is replaced too (a grant keeps its partitions, column groups, file groups, label, expiry and
// limit under a new access key, and an online grant gets a new unlock token); a grant whose time has passed is left
// out. The old owner key, access keys and unlock tokens open nothing of the new version; copies of the old version
// stay readable with them. Hand each person their new key: this result is the only record of them.
func RotateOwnerKey(path, ownerKey, newOwnerKey string) (*RotatedOwner, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	var made, errPtr uintptr
	if err := n.check(n.secretsNew(&made, &errPtr), errPtr); err != nil {
		return nil, err
	}
	defer n.secretsFree(made)

	cs := &cstrings{}
	var buf cBuffer
	errPtr = 0
	status := n.rotateOwnerKey(
		cs.str(path),
		cs.str(ownerKey),
		cs.opt(newOwnerKey, newOwnerKey != ""),
		made,
		&buf, &errPtr)
	cs.keepAlive()
	if err := n.check(status, errPtr); err != nil {
		return nil, err
	}
	return n.resolveRotatedOwner(made, n.takeBytes(&buf))
}

// resolveRotatedOwner reads the rotate-owner-key JSON (which carries secret names, not secrets) and resolves each name
// to its value through the set the call filled.
func (n *native) resolveRotatedOwner(made uintptr, raw []byte) (*RotatedOwner, error) {
	var doc struct {
		OwnerKey   string `json:"ownerKey"`
		AccessKeys []struct {
			Previous    string `json:"previous"`
			KeyID       string `json:"keyId"`
			Key         string `json:"key"`
			UnlockToken string `json:"unlockToken"`
			Label       string `json:"label"`
			Mode        string `json:"mode"`
			Expires     string `json:"expires"`
		} `json:"accessKeys"`
	}
	if err := json.Unmarshal(raw, &doc); err != nil {
		return nil, &Error{Code: statusInternal, Message: "jazmin: cannot read the rotate-owner-key result: " + err.Error()}
	}
	out := &RotatedOwner{Raw: append(json.RawMessage(nil), raw...)}
	ownerKey, err := n.secretGet(made, doc.OwnerKey)
	if err != nil {
		return nil, err
	}
	out.OwnerKey = ownerKey
	for _, g := range doc.AccessKeys {
		key, err := n.secretGet(made, g.Key)
		if err != nil {
			return nil, err
		}
		token := ""
		if g.UnlockToken != "" {
			if token, err = n.secretGet(made, g.UnlockToken); err != nil {
				return nil, err
			}
		}
		out.AccessKeys = append(out.AccessKeys, RotatedAccessKey{
			Previous:    g.Previous,
			KeyID:       g.KeyID,
			Key:         key,
			UnlockToken: token,
			Label:       g.Label,
			Mode:        g.Mode,
			Expires:     g.Expires,
		})
	}
	return out, nil
}

// secretGet reads one secret of a set by its name, as text.
func (n *native) secretGet(set uintptr, name string) (string, error) {
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := n.secretsGet(set, cs.str(name), &buf, &errPtr)
	cs.keepAlive()
	runtime.KeepAlive(set)
	if err := n.check(status, errPtr); err != nil {
		return "", err
	}
	return string(n.takeBytes(&buf)), nil
}
