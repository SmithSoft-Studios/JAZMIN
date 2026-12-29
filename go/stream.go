package jazmin

import (
	"io"
	"runtime"
)

// RowStream is the rows a query selects, as an Arrow IPC stream. It is an io.Reader: read the whole of it with an
// Arrow library (the schema message first, then record batches). Close it when done, or before the end; a finalizer
// frees it as a backstop. One RowStream is for one goroutine at a time.
type RowStream struct {
	n      *native
	handle uintptr
	reader *Reader // kept alive so its file is not finalized while the stream is read
	buf    []byte
	off    int
	done   bool
	static bool // a stream over bytes already in hand (GetRow), with no C handle
}

// newStaticStream wraps bytes already in hand (a whole Arrow IPC stream) as a RowStream, so GetRow and Query return
// the same type.
func newStaticStream(data []byte) *RowStream {
	return &RowStream{buf: data, static: true}
}

// Query returns the rows that q selects as an Arrow IPC stream. A nil q means every row and column of the first table.
func (r *Reader) Query(q *Query) (*RowStream, error) {
	if r.handle == 0 {
		return nil, errClosed
	}
	if q == nil {
		q = NewQuery()
	}
	queryJSON, err := q.marshal()
	if err != nil {
		return nil, &Error{Code: statusValidation, Message: "jazmin: the query could not be encoded: " + err.Error()}
	}
	cs := &cstrings{}
	var handle, errPtr uintptr
	status := r.n.query(r.handle, cs.opt(q.tableName, q.tableName != ""), cs.opt(queryJSON, queryJSON != ""), &handle, &errPtr)
	cs.keepAlive()
	if err := r.n.check(status, errPtr); err != nil {
		return nil, err
	}
	s := &RowStream{n: r.n, handle: handle, reader: r}
	runtime.SetFinalizer(s, (*RowStream).Close)
	return s, nil
}

// Read fills p with the next bytes of the Arrow IPC stream, returning io.EOF at the end.
func (s *RowStream) Read(p []byte) (int, error) {
	for s.off >= len(s.buf) {
		if s.done {
			return 0, io.EOF
		}
		piece, err := s.next()
		if err != nil {
			return 0, err
		}
		if len(piece) == 0 {
			s.done = true
			return 0, io.EOF
		}
		s.buf = piece
		s.off = 0
	}
	n := copy(p, s.buf[s.off:])
	s.off += n
	return n, nil
}

// next returns the next piece of the stream (a schema message, a batch, or empty at the end).
func (s *RowStream) next() ([]byte, error) {
	if s.static {
		return nil, nil // the one piece was given as the initial buffer; nothing follows
	}
	if s.handle == 0 {
		return nil, errClosed
	}
	var buf cBuffer
	var errPtr uintptr
	status := s.n.streamNext(s.handle, &buf, &errPtr)
	if err := s.n.check(status, errPtr); err != nil {
		return nil, err
	}
	return s.n.takeBytes(&buf), nil
}

// Close frees the stream. It is safe to call more than once.
func (s *RowStream) Close() error {
	if s.handle != 0 {
		s.n.streamFree(s.handle)
		s.handle = 0
		runtime.SetFinalizer(s, nil)
	}
	return nil
}
