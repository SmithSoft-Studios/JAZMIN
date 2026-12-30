package jazmin

import (
	"encoding/json"
	"errors"
	"runtime"
)

// errClosed is returned when a Reader is used after Close.
var errClosed = errors.New("jazmin: the reader is closed")

// Reader is an open JAZMIN file. It is safe to use from several goroutines at once (as the C interface allows), but
// Close must not run while another call on the same reader is in flight. Close it with Close, or let it be collected:
// a finalizer frees the underlying file as a backstop.
type Reader struct {
	n      *native
	handle uintptr
}

// options collects what Open was given. Secrets are passed straight to the C open call, never placed in JSON.
type options struct {
	key         string
	password    string
	unlockToken string
	optionsJSON string
}

// Option configures Open.
type Option func(*options)

// WithKey opens the file with its key ("jzk1-…") or an access key ("jza1-…").
func WithKey(key string) Option { return func(o *options) { o.key = key } }

// WithPassword opens a password-protected file.
func WithPassword(password string) Option { return func(o *options) { o.password = password } }

// WithUnlockToken supplies the unlock token an online key needs.
func WithUnlockToken(token string) Option { return func(o *options) { o.unlockToken = token } }

// WithOpenOptions passes the open options JSON (spec: {"now":…,"accessState":…}); never put a key or password in it.
func WithOpenOptions(optionsJSON string) Option {
	return func(o *options) { o.optionsJSON = optionsJSON }
}

func collect(opts []Option) options {
	var o options
	for _, opt := range opts {
		opt(&o)
	}
	return o
}

// Open opens the file at path. key, password and unlock token are given with WithKey, WithPassword and
// WithUnlockToken; give what the file was written with.
func Open(path string, opts ...Option) (*Reader, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	o := collect(opts)
	cs := &cstrings{}
	var handle, errPtr uintptr
	status := n.openPath(
		cs.str(path),
		cs.opt(o.key, o.key != ""),
		cs.opt(o.password, o.password != ""),
		cs.opt(o.unlockToken, o.unlockToken != ""),
		cs.opt(o.optionsJSON, o.optionsJSON != ""),
		&handle, &errPtr)
	cs.keepAlive()
	if err := n.check(status, errPtr); err != nil {
		return nil, err
	}
	return newReader(n, handle), nil
}

// OpenBytes opens a file from its bytes, which are copied. See Open for the options.
func OpenBytes(data []byte, opts ...Option) (*Reader, error) {
	n, err := lib()
	if err != nil {
		return nil, err
	}
	o := collect(opts)
	cs := &cstrings{}
	var handle, errPtr uintptr
	status := n.openMemory(
		data, uint64(len(data)),
		cs.opt(o.key, o.key != ""),
		cs.opt(o.password, o.password != ""),
		cs.opt(o.unlockToken, o.unlockToken != ""),
		cs.opt(o.optionsJSON, o.optionsJSON != ""),
		&handle, &errPtr)
	cs.keepAlive()
	runtime.KeepAlive(data)
	if err := n.check(status, errPtr); err != nil {
		return nil, err
	}
	return newReader(n, handle), nil
}

func newReader(n *native, handle uintptr) *Reader {
	r := &Reader{n: n, handle: handle}
	runtime.SetFinalizer(r, (*Reader).Close)
	return r
}

// Close frees the underlying file. It is safe to call more than once. Streams of this reader's rows keep working and
// are freed on their own.
func (r *Reader) Close() error {
	if r.handle != 0 {
		r.n.readerFree(r.handle)
		r.handle = 0
		runtime.SetFinalizer(r, nil)
	}
	return nil
}

// describe calls jazmin_describe for one "what" and returns the JSON bytes.
func (r *Reader) describeRaw(what string) ([]byte, error) {
	if r.handle == 0 {
		return nil, errClosed
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := r.n.describe(r.handle, cs.str(what), &buf, &errPtr)
	cs.keepAlive()
	if err := r.n.check(status, errPtr); err != nil {
		return nil, err
	}
	return r.n.takeBytes(&buf), nil
}

// DescribeJSON returns, as raw JSON, one view the file gives of itself: "file", "files", "locks", "masked", "access",
// "package" or "shapes" (jazmin_describe). Programs that want typed values use Describe and the other accessors; this
// is the low-level view, the same JSON every binding returns.
func (r *Reader) DescribeJSON(what string) ([]byte, error) {
	return r.describeRaw(what)
}

// ReadWhole, as the end of ReadFile, reads a stored file to its end.
const ReadWhole = ^uint64(0)

// Unlock opens a lock for as long as the reader is open, with a password, an unlock token ("jzf1-…") or both, as the
// lock's kind requires (see the "locks" view of DescribeJSON). Its stored files can then be read and its masked
// columns become columns of their tables. Pass "" for a password or token that does not apply. Streams already open
// keep the columns they started with.
func (r *Reader) Unlock(lock, password, unlockToken string) error {
	if r.handle == 0 {
		return errClosed
	}
	cs := &cstrings{}
	var errPtr uintptr
	status := r.n.unlock(r.handle, cs.str(lock), cs.opt(password, password != ""), cs.opt(unlockToken, unlockToken != ""), &errPtr)
	cs.keepAlive()
	return r.n.check(status, errPtr)
}

// WriteChanges makes a change file (spec 7.9): what the holder of this reader's key wants changed, for the file's
// owner to apply with ApplyChanges. changesJSON is {"update":[…],"add":[…],"delete":[…]}. Give the key or password the
// reader was opened with (WithKey, WithPassword) for a file that has one; a file shared with access keys takes
// neither (the change file is sealed with the open access key's submission key).
func (r *Reader) WriteChanges(changesJSON string, opts ...Option) ([]byte, error) {
	if r.handle == 0 {
		return nil, errClosed
	}
	o := collect(opts)
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := r.n.writeChanges(r.handle, cs.str(changesJSON), cs.opt(o.key, o.key != ""), cs.opt(o.password, o.password != ""), &buf, &errPtr)
	cs.keepAlive()
	if err := r.n.check(status, errPtr); err != nil {
		return nil, err
	}
	return r.n.takeBytes(&buf), nil
}

// Export runs an export shape over a table's rows and returns its JSON or XML as bytes. shape is the shape object as
// JSON, or the name of a saved shape as a JSON string ("\"invoice\"") — in which case table must be "". optionsJSON
// may be "" or {"filter":…,"format":"json"|"xml","pretty":false,"root":"export"}.
func (r *Reader) Export(table, shape, optionsJSON string) ([]byte, error) {
	if r.handle == 0 {
		return nil, errClosed
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := r.n.export(r.handle, cs.opt(table, table != ""), cs.str(shape), cs.opt(optionsJSON, optionsJSON != ""), &buf, &errPtr)
	cs.keepAlive()
	if err := r.n.check(status, errPtr); err != nil {
		return nil, err
	}
	return r.n.takeBytes(&buf), nil
}

// ReadFile returns the bytes of a stored file from start up to, not including, end (ReadWhole for its end, which also
// checks the whole file against its SHA-256). A path this key cannot see is a validation error; a locked file is
// ErrFileLocked.
func (r *Reader) ReadFile(path string, start, end uint64) ([]byte, error) {
	if r.handle == 0 {
		return nil, errClosed
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := r.n.readFile(r.handle, cs.str(path), start, end, &buf, &errPtr)
	cs.keepAlive()
	if err := r.n.check(status, errPtr); err != nil {
		return nil, err
	}
	return r.n.takeBytes(&buf), nil
}

// Describe returns what the file says of itself: its tables, their columns, metadata and the rest (spec: the "file"
// view of jazmin_describe), as far as this key may see.
func (r *Reader) Describe() (*FileDescription, error) {
	raw, err := r.describeRaw("file")
	if err != nil {
		return nil, err
	}
	var file FileDescription
	if err := json.Unmarshal(raw, &file); err != nil {
		return nil, &Error{Code: statusInternal, Message: "jazmin: the file description was not valid JSON: " + err.Error()}
	}
	return &file, nil
}

// Count is the number of rows in the file's first table.
func (r *Reader) Count() (int64, error) {
	return r.CountTable("")
}

// CountTable is the number of rows in a named table (the first when name is "").
func (r *Reader) CountTable(name string) (int64, error) {
	return r.CountWhere(NewQuery().Table(name))
}

// CountWhere is the number of rows a query's table and filter select (select, offset and limit do not affect a
// count). A nil query counts every row of the first table.
func (r *Reader) CountWhere(q *Query) (int64, error) {
	if r.handle == 0 {
		return 0, errClosed
	}
	if q == nil {
		q = NewQuery()
	}
	cs := &cstrings{}
	var out uint64
	var errPtr uintptr
	filter := string(q.filter)
	status := r.n.count(r.handle, cs.opt(q.tableName, q.tableName != ""), cs.opt(filter, len(q.filter) > 0), &out, &errPtr)
	cs.keepAlive()
	if err := r.n.check(status, errPtr); err != nil {
		return 0, err
	}
	return int64(out), nil
}

// GetRow reads one row by its stored number (from 0), as an Arrow IPC stream of that one row. It fails on a deleted
// row (jazmin_get_row); for a row by its logical position, use Query with Offset and Limit instead.
func (r *Reader) GetRow(table string, row int64) (*RowStream, error) {
	if r.handle == 0 {
		return nil, errClosed
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := r.n.getRow(r.handle, cs.opt(table, table != ""), uint64(row), &buf, &errPtr)
	cs.keepAlive()
	if err := r.n.check(status, errPtr); err != nil {
		return nil, err
	}
	return newStaticStream(r.n.takeBytes(&buf)), nil
}

// Verify reads and checks every part of the file and reports what was checked (jazmin_verify's JSON: "checkedBy" and
// the rest). A file that was changed or damaged fails with ErrFormat.
func (r *Reader) Verify() (map[string]any, error) {
	if r.handle == 0 {
		return nil, errClosed
	}
	var buf cBuffer
	var errPtr uintptr
	status := r.n.verify(r.handle, &buf, &errPtr)
	if err := r.n.check(status, errPtr); err != nil {
		return nil, err
	}
	var out map[string]any
	if err := json.Unmarshal(r.n.takeBytes(&buf), &out); err != nil {
		return nil, &Error{Code: statusInternal, Message: "jazmin: the verify result was not valid JSON: " + err.Error()}
	}
	return out, nil
}

// FileDescription is what the "file" view of jazmin_describe reports. Members the file has nothing to say about are
// left out, so pointers and slices may be nil.
type FileDescription struct {
	Tables         []Table         `json:"tables"`
	Metadata       map[string]any  `json:"metadata,omitempty"`
	Links          json.RawMessage `json:"links,omitempty"`
	Encrypted      bool            `json:"encrypted"`
	KDFIterations  *int64          `json:"kdfIterations,omitempty"`
	ReaderFeatures []string        `json:"readerFeatures,omitempty"`
	WriterFeatures []string        `json:"writerFeatures,omitempty"`
	Created        string          `json:"created,omitempty"`
	WrittenAt      string          `json:"writtenAt,omitempty"`
}

// Table is one table of a file.
type Table struct {
	Name     string    `json:"name"`
	Columns  []Column  `json:"columns"`
	RowCount int64     `json:"rowCount"`
	SortedBy []string  `json:"sortedBy,omitempty"`
	Sort     []SortKey `json:"sort,omitempty"`
	Indexes  []Index   `json:"indexes,omitempty"`
}

// Column is one column; a list has an Item, an object has Fields (spec 5.4, nested columns).
type Column struct {
	Name     string   `json:"name"`
	Type     string   `json:"type"`
	Nullable bool     `json:"nullable"`
	Item     *Column  `json:"item,omitempty"`
	Fields   []Column `json:"fields,omitempty"`
}

// SortKey is one key of a table's sort order.
type SortKey struct {
	Column  string `json:"column"`
	Nocase  bool   `json:"nocase"`
	Natural bool   `json:"natural"`
}

// Index is one stored index: the column it covers and its kind ("sorted" or "trigram").
type Index struct {
	Column string `json:"column"`
	Kind   string `json:"kind"`
}
