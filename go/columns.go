package jazmin

import (
	"encoding/json"
	"runtime"
)

// ColumnSpec is a column of an Arrow IPC stream: its name and its JAZMIN type. ArrowColumns reads these from a stream
// without decoding its rows, which the merged-mask view needs (a masked column comes back as text).
type ColumnSpec struct {
	Name string `json:"name"`
	Type string `json:"type"`
}

// ArrowColumns reads the columns (name and JAZMIN type) of an Arrow IPC stream, such as one Query returned, without
// reading its rows.
func ArrowColumns(stream []byte) ([]ColumnSpec, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := n.arrowColumns(stream, uint64(len(stream)), &buf, &errPtr)
	runtime.KeepAlive(stream)
	cs.keepAlive()
	if err := n.check(status, errPtr); err != nil {
		return nil, err
	}
	var specs []ColumnSpec
	if err := json.Unmarshal(n.takeBytes(&buf), &specs); err != nil {
		return nil, &Error{Code: statusInternal, Message: "jazmin: the Arrow columns were not valid JSON: " + err.Error()}
	}
	return specs, nil
}
