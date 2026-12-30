package jazmin

import (
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"os"
	"runtime"
)

// errWriterDone is returned when a Writer is used after Finish or Close.
var errWriterDone = errors.New("jazmin: the writer is finished or closed")

// Insert and Upsert are the ways rows are given to a writer (jazmin_writer_rows "how"). Insert adds the rows; Upsert
// (an append or an update only) replaces the rows that match on the options' key columns, or adds them when there are
// none.
const (
	Insert = "insert"
	Upsert = "upsert"
)

// WriteOptions configures Create, Append and Update. Key, Password and the secrets are passed straight to the C call,
// never placed in OptionsJSON.
//
// OptionsJSON carries the options the C interface documents for each kind of write (for a new file: columns or tables,
// metadata, codec, chunkRows, sortedBy, access and its grants, locks; for an append or an update: the table, grants,
// revoke, removeFiles, the tables' changes, and so on) as JSON text. Never put a key, password or unlock token in it:
// a grant's "key", a lock's "password" and the like hold the name a secret was given in Secrets.
//
// Secrets maps those names to the secret values. It is needed only when OptionsJSON refers to a secret by name (for a
// shared file's grants, or a lock's password); leave it nil otherwise. The values are copied by the C library as the
// writer is made, and are not kept by the Writer.
type WriteOptions struct {
	Key         string
	Password    string
	OptionsJSON string
	Secrets     map[string]string
}

// Writer builds a new file (Create), adds to one (Append) or rewrites one (Update). Give rows with Rows and stored
// files with File, then call Finish to do the work. Close frees the writer and, when Finish has not run, leaves the
// file as it was (an append or an update gives back the file's lock). A writer is for one goroutine at a time; a
// finalizer frees one that is dropped without Close as a backstop.
type Writer struct {
	n      *native
	handle uintptr
}

type writeStart func(path, key, password *byte, secrets uintptr, options *byte, out *uintptr, errOut *uintptr) int32

// Create starts a new file at path, written when Finish is called. See WriteOptions for the options.
func Create(path string, o WriteOptions) (*Writer, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	return n.startWriter(n.create, path, o)
}

// Append starts an append: rows added to the file at path after its last version, without writing the whole file
// again. The file's lock is held until Finish or Close.
func Append(path string, o WriteOptions) (*Writer, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	return n.startWriter(n.appendFile, path, o)
}

// Update starts an update: the file at path written again, with changes. The file's lock is held until Finish or
// Close.
func Update(path string, o WriteOptions) (*Writer, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	return n.startWriter(n.updateFile, path, o)
}

func (n *native) startWriter(fn writeStart, path string, o WriteOptions) (*Writer, error) {
	secrets, err := n.buildSecrets(o.Secrets)
	if err != nil {
		return nil, err
	}
	if secrets != 0 {
		defer n.secretsFree(secrets)
	}
	cs := &cstrings{}
	var handle, errPtr uintptr
	status := fn(
		cs.str(path),
		cs.opt(o.Key, o.Key != ""),
		cs.opt(o.Password, o.Password != ""),
		secrets,
		cs.opt(o.OptionsJSON, o.OptionsJSON != ""),
		&handle, &errPtr)
	cs.keepAlive()
	if err := n.check(status, errPtr); err != nil {
		return nil, err
	}
	return newWriter(n, handle), nil
}

// buildSecrets makes a C secret set from name→value pairs, or returns 0 (NULL) for none.
func (n *native) buildSecrets(m map[string]string) (uintptr, error) {
	if len(m) == 0 {
		return 0, nil
	}
	var set, errPtr uintptr
	if err := n.check(n.secretsNew(&set, &errPtr), errPtr); err != nil {
		return 0, err
	}
	for name, value := range m {
		cs := &cstrings{}
		var e uintptr
		status := n.secretsSet(set, cs.str(name), cs.str(value), &e)
		cs.keepAlive()
		if err := n.check(status, e); err != nil {
			n.secretsFree(set)
			return 0, err
		}
	}
	return set, nil
}

func newWriter(n *native, handle uintptr) *Writer {
	w := &Writer{n: n, handle: handle}
	runtime.SetFinalizer(w, (*Writer).Close)
	return w
}

// Rows gives a piece of an Arrow IPC stream with rows for a table (Insert, or in an append or an update Upsert). Pass
// "" for table to mean the first, or the only, table. The pieces may be cut anywhere; another stream for the same
// table may follow one that has ended.
func (w *Writer) Rows(table, how string, data []byte) error {
	if w.handle == 0 {
		return errWriterDone
	}
	cs := &cstrings{}
	var errPtr uintptr
	status := w.n.writerRows(w.handle, cs.opt(table, table != ""), cs.str(how), data, uint64(len(data)), &errPtr)
	cs.keepAlive()
	runtime.KeepAlive(data)
	return w.n.check(status, errPtr)
}

// File stores a file in the file (spec 6.8). fileJSON describes it ({"path","type","groups","actions","lock",…}); data
// is its bytes. It may be called at any time before Finish.
func (w *Writer) File(fileJSON string, data []byte) error {
	if w.handle == 0 {
		return errWriterDone
	}
	cs := &cstrings{}
	var errPtr uintptr
	status := w.n.writerFile(w.handle, cs.str(fileJSON), data, uint64(len(data)), nil, &errPtr)
	cs.keepAlive()
	runtime.KeepAlive(data)
	return w.n.check(status, errPtr)
}

// csvChunk is one piece of CSV given to the writer; nil data (len 0) ends the text.
func (w *Writer) csvChunk(table, how string, data []byte, optionsJSON string) error {
	cs := &cstrings{}
	var errPtr uintptr
	status := w.n.writerCSV(w.handle, cs.opt(table, table != ""), cs.str(how), data, uint64(len(data)), cs.opt(optionsJSON, optionsJSON != ""), &errPtr)
	cs.keepAlive()
	runtime.KeepAlive(data)
	return w.n.check(status, errPtr)
}

// RowsCSV adds the rows of a whole CSV document (RFC 4180, UTF-8) to a table (Insert, or in an append or an update
// Upsert), the same as Rows does for Arrow data. table "" means the first, or the only, table. The first record is the
// header, naming the columns the fields are of; a column it leaves out is null. optionsJSON is "" for a comma
// delimiter or {"delimiter":","} for another single character. List and object columns are not read from CSV. For a
// file too large to hold in memory, use RowsCSVFile. After an error the writer takes nothing more: Close it.
func (w *Writer) RowsCSV(table, how string, data []byte, optionsJSON string) error {
	if w.handle == 0 {
		return errWriterDone
	}
	if err := w.csvChunk(table, how, data, optionsJSON); err != nil {
		return err
	}
	return w.csvChunk(table, how, nil, optionsJSON) // CSV has no end marker: a nil piece ends the text.
}

// RowsCSVFile is RowsCSV reading the CSV from the file at path, a block at a time, so a file of any size is never held
// in memory at once.
func (w *Writer) RowsCSVFile(table, how, path, optionsJSON string) error {
	if w.handle == 0 {
		return errWriterDone
	}
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	buf := make([]byte, 64*1024)
	for {
		read, rerr := f.Read(buf)
		if read > 0 {
			if err := w.csvChunk(table, how, buf[:read], optionsJSON); err != nil {
				return err
			}
		}
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			return rerr
		}
	}
	return w.csvChunk(table, how, nil, optionsJSON)
}

// rowsText is the shape of jazmin_writer_json and jazmin_writer_xml: whole bytes (data, fromPath ""), or a file to
// stream (fromPath, data nil).
type rowsText func(writer uintptr, table, how, fromPath *byte, data []byte, length uint64, errOut *uintptr) int32

func (w *Writer) textRows(fn rowsText, table, how, fromPath string, data []byte) error {
	if w.handle == 0 {
		return errWriterDone
	}
	cs := &cstrings{}
	var errPtr uintptr
	status := fn(w.handle, cs.opt(table, table != ""), cs.str(how), cs.opt(fromPath, fromPath != ""), data, uint64(len(data)), &errPtr)
	cs.keepAlive()
	runtime.KeepAlive(data)
	return w.n.check(status, errPtr)
}

// RowsJSON adds the rows of a whole JSON document (spec 10.1, UTF-8) to a table (Insert or Upsert): an array of
// objects, JSON Lines, or a single object. A member is a column by its name; a member that is no column is left out,
// and a column an object leaves out is null. For a file too large to hold in memory, use RowsJSONFile. After an error
// the writer takes nothing more: Close it.
func (w *Writer) RowsJSON(table, how string, data []byte) error {
	return w.textRows(w.n.writerJSON, table, how, "", data)
}

// RowsJSONFile is RowsJSON reading the JSON from the file at path, a block at a time, so a file of any size is never
// held in memory at once.
func (w *Writer) RowsJSONFile(table, how, path string) error {
	return w.textRows(w.n.writerJSON, table, how, path, nil)
}

// RowsXML adds the rows of a whole XML document (spec 10.3) to a table (Insert or Upsert): a root element with one
// element per row, and in a row one element per value, the element's name the column it is of. A value that is no
// column is left out, a column no row has is null, and list and object columns are not read from XML. For a file too
// large to hold in memory, use RowsXMLFile. After an error the writer takes nothing more: Close it.
func (w *Writer) RowsXML(table, how string, data []byte) error {
	return w.textRows(w.n.writerXML, table, how, "", data)
}

// RowsXMLFile is RowsXML reading the XML from the file at path, a block at a time, so a file of any size is never held
// in memory at once.
func (w *Writer) RowsXMLFile(table, how, path string) error {
	return w.textRows(w.n.writerXML, table, how, path, nil)
}

// Finish does the work and reports what was written. A new file is flushed to its path; an append is added to its
// file; an update writes its file again; an append or an update gives back the file's lock. The writer takes nothing
// more afterwards (call Close to free it).
func (w *Writer) Finish() (*Written, error) {
	if w.handle == 0 {
		return nil, errWriterDone
	}
	var buf cBuffer
	var errPtr uintptr
	status := w.n.writerFinish(w.handle, &buf, &errPtr)
	if err := w.n.check(status, errPtr); err != nil {
		return nil, err
	}
	return parseWritten(w.n.takeBytes(&buf))
}

// Close frees the writer. When Finish has not run it leaves the file as it was. It is safe to call more than once.
func (w *Writer) Close() error {
	if w.handle != 0 {
		w.n.writerFree(w.handle)
		w.handle = 0
		runtime.SetFinalizer(w, nil)
	}
	return nil
}

// TableWritten is what a write did to one table, as Finish reports it (a table with no name is ""). RowCount is the
// table's rows after the write; Inserted, Updated and Deleted count the rows an append or an update changed.
type TableWritten struct {
	Table    string `json:"table"`
	RowCount int64  `json:"rowCount"`
	Inserted int64  `json:"inserted"`
	Updated  int64  `json:"updated"`
	Deleted  int64  `json:"deleted"`
}

// Written is what Finish reports: a row per table, and the raw JSON the C interface gave (which carries the extra
// facts an append or an update reports, such as "appendCount").
type Written struct {
	Tables []TableWritten
	Raw    json.RawMessage
}

func parseWritten(raw []byte) (*Written, error) {
	w := &Written{Raw: append(json.RawMessage(nil), raw...)}
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 {
		return w, nil
	}
	if trimmed[0] == '[' {
		if err := json.Unmarshal(raw, &w.Tables); err != nil {
			return nil, &Error{Code: statusInternal, Message: "jazmin: cannot read what was written: " + err.Error()}
		}
		return w, nil
	}
	// An append or an update reports an object; its tables are under "tables".
	var obj struct {
		Tables []TableWritten `json:"tables"`
	}
	if err := json.Unmarshal(raw, &obj); err != nil {
		return nil, &Error{Code: statusInternal, Message: "jazmin: cannot read what was written: " + err.Error()}
	}
	w.Tables = obj.Tables
	return w, nil
}
