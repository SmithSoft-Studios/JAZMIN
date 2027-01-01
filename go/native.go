// Package jazmin reads and writes JAZMIN files (a compact, indexed, optionally encrypted format for tables of data)
// by calling the Rust core's C interface (rust/jazmin-c). No Go code here knows the file format: the core does the
// work, as it does for Python, C and Java, so Go reads and writes exactly what they do.
package jazmin

import (
	"errors"
	"fmt"
	"os"
	"runtime"
	"sync"
	"unsafe"

	"github.com/ebitengine/purego"
)

// abiVersion is the version of the C interface this library was written for (JAZMIN_ABI_VERSION in jazmin.h).
const abiVersion = 1

// cBuffer mirrors jazmin_buffer: {const uint8_t *data; size_t len; void *owner}. The library fills it; its bytes are
// freed with jazmin_buffer_free.
type cBuffer struct {
	data  unsafe.Pointer
	len   uintptr
	owner unsafe.Pointer
}

// native holds the loaded C library and the functions this library calls. It is loaded once, on first use. Pointer
// in-arguments that may be NULL are *byte (nil for NULL); a place a call writes to is passed by pointer.
type native struct {
	abiVersion   func() uint32
	version      func() string
	errorMessage func(err uintptr) string
	errorFree    func(err uintptr)
	bufferFree   func(buf *cBuffer)
	openPath     func(path, key, password, unlockToken, options *byte, out, errOut *uintptr) int32
	openMemory   func(data []byte, length uint64, key, password, unlockToken, options *byte, out, errOut *uintptr) int32
	readerFree   func(reader uintptr)
	describe     func(reader uintptr, what *byte, out *cBuffer, errOut *uintptr) int32
	versions     func(reader uintptr, out *cBuffer, errOut *uintptr) int32
	count        func(reader uintptr, table, filterJSON *byte, out *uint64, errOut *uintptr) int32
	query        func(reader uintptr, table, queryJSON *byte, out, errOut *uintptr) int32
	streamNext   func(stream uintptr, out *cBuffer, errOut *uintptr) int32
	streamFree   func(stream uintptr)
	getRow       func(reader uintptr, table *byte, row uint64, out *cBuffer, errOut *uintptr) int32
	verify       func(reader uintptr, out *cBuffer, errOut *uintptr) int32
	export       func(reader uintptr, table, shapeJSON, optionsJSON *byte, out *cBuffer, errOut *uintptr) int32
	readFile     func(reader uintptr, path *byte, start, end uint64, out *cBuffer, errOut *uintptr) int32
	arrowColumns func(data []byte, length uint64, out *cBuffer, errOut *uintptr) int32
	unlock       func(reader uintptr, lock, password, unlockToken *byte, errOut *uintptr) int32

	// Writing (step 2). A writer handle is a uintptr; secrets 0 means NULL.
	secretsNew   func(out *uintptr, errOut *uintptr) int32
	secretsSet   func(secrets uintptr, name, value *byte, errOut *uintptr) int32
	secretsFree  func(secrets uintptr)
	create       func(path, key, password *byte, secrets uintptr, options *byte, out *uintptr, errOut *uintptr) int32
	appendFile   func(path, key, password *byte, secrets uintptr, options *byte, out *uintptr, errOut *uintptr) int32
	updateFile   func(path, key, password *byte, secrets uintptr, options *byte, out *uintptr, errOut *uintptr) int32
	writerRows   func(writer uintptr, table, how *byte, data []byte, length uint64, errOut *uintptr) int32
	writerFile   func(writer uintptr, fileJSON *byte, data []byte, length uint64, fromPath *byte, errOut *uintptr) int32
	writerCSV    func(writer uintptr, table, how *byte, data []byte, length uint64, options *byte, errOut *uintptr) int32
	writerJSON   func(writer uintptr, table, how, fromPath *byte, data []byte, length uint64, errOut *uintptr) int32
	writerXML    func(writer uintptr, table, how, fromPath *byte, data []byte, length uint64, errOut *uintptr) int32
	writerFinish func(writer uintptr, out *cBuffer, errOut *uintptr) int32
	writerFree   func(writer uintptr)
	writeChanges func(reader uintptr, changesJSON, key, password *byte, out *cBuffer, errOut *uintptr) int32
	applyChanges func(path *byte, change []byte, length uint64, key, password, options *byte, out *cBuffer, errOut *uintptr) int32

	generate       func(what, ownerKey *byte, out *cBuffer, errOut *uintptr) int32
	secretsGet     func(secrets uintptr, name *byte, out *cBuffer, errOut *uintptr) int32
	compact        func(path, key, password, options *byte, out *cBuffer, errOut *uintptr) int32
	rotateKey      func(path, key, password, newKey, newPassword, options *byte, out *cBuffer, errOut *uintptr) int32
	rotateOwnerKey func(path, ownerKey, newOwnerKey *byte, made uintptr, out *cBuffer, errOut *uintptr) int32
}

var (
	loadOnce sync.Once
	loaded   *native
	loadErr  error
)

// lib loads the C library the first time it is needed and returns the bound functions, or the error that loading
// gave. Every exported call goes through here, so a load failure surfaces as a normal error, not a panic.
func lib() (*native, error) {
	loadOnce.Do(func() {
		loaded, loadErr = load()
	})
	return loaded, loadErr
}

// load finds the C library, checks its interface version and binds the functions.
//
// The JAZMIN_LIBRARY environment variable, if set, names the library to load: the escape hatch for systems that forbid
// copying one out or that are not in the embedded list. Otherwise the module copies out the library embedded for the
// running system and loads that (library.go, docs/design/go.md, option A). A build with no embedded library and no
// JAZMIN_LIBRARY cannot load, and says so.
func load() (*native, error) {
	path := os.Getenv("JAZMIN_LIBRARY")
	cleanup := func() {}
	if path == "" {
		copied, done, err := copyOutBundled()
		if errors.Is(err, errNoBundle) {
			return nil, fmt.Errorf("jazmin: no C library for %s/%s: this build embeds none for this system; set JAZMIN_LIBRARY to the path of the JAZMIN C library (built from rust/jazmin-c)", runtime.GOOS, runtime.GOARCH)
		}
		if err != nil {
			return nil, err
		}
		path, cleanup = copied, done
	}
	// Loaded from a copy of our own: once the library is open (or its loading has failed) the copy is no longer needed,
	// so remove it when load returns. On Windows, which holds a loaded library's file, the removal is a no-op and a
	// later run clears it (clearOld).
	defer cleanup()
	handle, err := openLibrary(path)
	if err != nil {
		return nil, fmt.Errorf("jazmin: the C library %q could not be loaded: %w", path, err)
	}
	n := &native{}
	purego.RegisterLibFunc(&n.abiVersion, handle, "jazmin_abi_version")
	purego.RegisterLibFunc(&n.version, handle, "jazmin_version")
	if got := n.abiVersion(); got != abiVersion {
		return nil, fmt.Errorf("jazmin: the C library %q has interface version %d, and this Go library was built for version %d", path, got, abiVersion)
	}
	purego.RegisterLibFunc(&n.errorMessage, handle, "jazmin_error_message")
	purego.RegisterLibFunc(&n.errorFree, handle, "jazmin_error_free")
	purego.RegisterLibFunc(&n.bufferFree, handle, "jazmin_buffer_free")
	purego.RegisterLibFunc(&n.openPath, handle, "jazmin_open_path")
	purego.RegisterLibFunc(&n.openMemory, handle, "jazmin_open_memory")
	purego.RegisterLibFunc(&n.readerFree, handle, "jazmin_reader_free")
	purego.RegisterLibFunc(&n.describe, handle, "jazmin_describe")
	purego.RegisterLibFunc(&n.versions, handle, "jazmin_versions")
	purego.RegisterLibFunc(&n.count, handle, "jazmin_count")
	purego.RegisterLibFunc(&n.query, handle, "jazmin_query")
	purego.RegisterLibFunc(&n.streamNext, handle, "jazmin_stream_next")
	purego.RegisterLibFunc(&n.streamFree, handle, "jazmin_stream_free")
	purego.RegisterLibFunc(&n.getRow, handle, "jazmin_get_row")
	purego.RegisterLibFunc(&n.verify, handle, "jazmin_verify")
	purego.RegisterLibFunc(&n.export, handle, "jazmin_export")
	purego.RegisterLibFunc(&n.readFile, handle, "jazmin_read_file")
	purego.RegisterLibFunc(&n.arrowColumns, handle, "jazmin_arrow_columns")
	purego.RegisterLibFunc(&n.unlock, handle, "jazmin_unlock")
	purego.RegisterLibFunc(&n.secretsNew, handle, "jazmin_secrets_new")
	purego.RegisterLibFunc(&n.secretsSet, handle, "jazmin_secrets_set")
	purego.RegisterLibFunc(&n.secretsFree, handle, "jazmin_secrets_free")
	purego.RegisterLibFunc(&n.create, handle, "jazmin_create")
	purego.RegisterLibFunc(&n.appendFile, handle, "jazmin_append")
	purego.RegisterLibFunc(&n.updateFile, handle, "jazmin_update")
	purego.RegisterLibFunc(&n.writerRows, handle, "jazmin_writer_rows")
	purego.RegisterLibFunc(&n.writerFile, handle, "jazmin_writer_file")
	purego.RegisterLibFunc(&n.writerCSV, handle, "jazmin_writer_csv")
	purego.RegisterLibFunc(&n.writerJSON, handle, "jazmin_writer_json")
	purego.RegisterLibFunc(&n.writerXML, handle, "jazmin_writer_xml")
	purego.RegisterLibFunc(&n.writerFinish, handle, "jazmin_writer_finish")
	purego.RegisterLibFunc(&n.writerFree, handle, "jazmin_writer_free")
	purego.RegisterLibFunc(&n.writeChanges, handle, "jazmin_write_changes")
	purego.RegisterLibFunc(&n.applyChanges, handle, "jazmin_apply_changes")
	purego.RegisterLibFunc(&n.generate, handle, "jazmin_generate")
	purego.RegisterLibFunc(&n.secretsGet, handle, "jazmin_secrets_get")
	purego.RegisterLibFunc(&n.compact, handle, "jazmin_compact")
	purego.RegisterLibFunc(&n.rotateKey, handle, "jazmin_rotate_key")
	purego.RegisterLibFunc(&n.rotateOwnerKey, handle, "jazmin_rotate_owner_key")
	return n, nil
}

// Version is the version of the loaded C library, such as "0.1.0".
func Version() (string, error) {
	n, err := lib()
	if err != nil {
		return "", err
	}
	return n.version(), nil
}

// cstrings builds the NUL-terminated UTF-8 strings a C call needs and keeps their memory alive. Call keepAlive after
// the C call so the garbage collector cannot free a string while the library is reading it.
type cstrings struct {
	keep [][]byte
}

// opt returns a pointer to a NUL-terminated copy of s, or nil (a NULL argument) when present is false.
func (c *cstrings) opt(s string, present bool) *byte {
	if !present {
		return nil
	}
	return c.str(s)
}

// str returns a pointer to a NUL-terminated copy of s (never NULL, even for "").
func (c *cstrings) str(s string) *byte {
	b := make([]byte, len(s)+1)
	copy(b, s)
	c.keep = append(c.keep, b)
	return &b[0]
}

func (c *cstrings) keepAlive() {
	runtime.KeepAlive(c.keep)
}

// check turns a status other than JAZMIN_OK into a typed error, reading the library's message and freeing the error.
func (n *native) check(status int32, errPtr uintptr) error {
	if status == statusOK {
		return nil
	}
	message := ""
	if errPtr != 0 {
		message = n.errorMessage(errPtr)
		n.errorFree(errPtr)
	}
	return &Error{Code: status, Message: message}
}

// takeBytes copies the bytes a call left in buf and frees the library's copy. It returns an empty slice when the
// library gave none.
func (n *native) takeBytes(buf *cBuffer) []byte {
	defer n.bufferFree(buf)
	if buf.data == nil || buf.len == 0 {
		return []byte{}
	}
	out := make([]byte, buf.len)
	copy(out, unsafe.Slice((*byte)(buf.data), int(buf.len)))
	return out
}
