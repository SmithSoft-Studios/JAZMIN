package conformance

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"
	"unsafe"

	jazmin "go.smithsoft.co.za/jazmin"

	"github.com/ebitengine/purego"
)

// testBuffer mirrors jazmin_buffer, for the one test-only function the suite needs.
type testBuffer struct {
	data  unsafe.Pointer
	len   uintptr
	owner unsafe.Pointer
}

// testLib binds jazmin_test_verify_publisher, which the shipped library does not expose: it is in the C library only
// when it is built with the feature "test-roots", for this suite. The conformance module loads the library itself (by
// the same JAZMIN_LIBRARY path the library uses) so the function stays out of the public Go API.
type testLib struct {
	verifyPublisher func(path, key, password, options *byte, roots *testBuffer, rootsLen uint64, arc *byte, at int64, out *testBuffer, errOut *uintptr) int32
	errorMessage    func(err uintptr) string
	errorFree       func(err uintptr)
	bufferFree      func(buf *testBuffer)
}

var (
	testOnce  sync.Once
	testBound *testLib
	testErr   error
)

func testLibrary() (*testLib, error) {
	testOnce.Do(func() {
		path := os.Getenv("JAZMIN_LIBRARY")
		if path == "" {
			testErr = fmt.Errorf("set JAZMIN_LIBRARY to the JAZMIN C library built with --features test-roots")
			return
		}
		handle, err := openTestLibrary(path)
		if err != nil {
			testErr = err
			return
		}
		l := &testLib{}
		purego.RegisterLibFunc(&l.verifyPublisher, handle, "jazmin_test_verify_publisher")
		purego.RegisterLibFunc(&l.errorMessage, handle, "jazmin_error_message")
		purego.RegisterLibFunc(&l.errorFree, handle, "jazmin_error_free")
		purego.RegisterLibFunc(&l.bufferFree, handle, "jazmin_buffer_free")
		testBound = l
	})
	return testBound, testErr
}

// verifyPublisherOp runs verify-publisher with the roots the case names (README, "Publisher signatures"), through the
// test-only function, and reshapes the result into the form the suite compares.
func verifyPublisherOp(c aCase, path string) (any, error) {
	lib, err := testLibrary()
	if err != nil {
		return nil, err
	}

	options := map[string]any{}
	if list, ok := c.do["revocationList"].(string); ok {
		data, err := os.ReadFile(filepath.Join(spec, filepath.FromSlash(list)))
		if err != nil {
			return nil, err
		}
		options["revocationList"] = strings.TrimSpace(string(data))
	}
	if asked, ok := c.do["statusAnswer"].(map[string]any); ok {
		data, err := os.ReadFile(filepath.Join(spec, filepath.FromSlash(str(asked["file"]))))
		if err != nil {
			return nil, err
		}
		options["statusAnswer"] = map[string]any{"answer": strings.TrimSpace(string(data)), "nonce": asked["nonce"]}
	}
	optionsJSON, _ := json.Marshal(options)

	// Each root buffer points at its DER bytes; both the bytes and the buffer array must stay alive across the call.
	named := asSlice(c.do["roots"])
	ders := make([][]byte, len(named))
	roots := make([]testBuffer, len(named))
	for i, name := range named {
		der, err := os.ReadFile(filepath.Join(spec, filepath.FromSlash(str(name))))
		if err != nil {
			return nil, err
		}
		ders[i] = der
		if len(der) > 0 {
			roots[i].data = unsafe.Pointer(&der[0])
		}
		roots[i].len = uintptr(len(der))
	}
	var rootsPtr *testBuffer
	if len(roots) > 0 {
		rootsPtr = &roots[0]
	}

	var at int64
	if moment, err := time.Parse(time.RFC3339, str(c.do["at"])); err == nil {
		at = moment.UnixMilli()
	}

	var out testBuffer
	var errPtr uintptr
	status := lib.verifyPublisher(
		cStr(path), optStr(c.open["key"]), optStr(c.open["password"]), cStr(string(optionsJSON)),
		rootsPtr, uint64(len(roots)), optStr(c.do["arc"]), at, &out, &errPtr,
	)
	runtime.KeepAlive(ders)
	runtime.KeepAlive(roots)
	if status != 0 {
		message := ""
		if errPtr != 0 {
			message = lib.errorMessage(errPtr)
			lib.errorFree(errPtr)
		}
		return nil, &jazmin.Error{Code: status, Message: message}
	}

	raw := takeTestBytes(lib, &out)
	var r map[string]any
	if err := json.Unmarshal(raw, &r); err != nil {
		return nil, err
	}
	return map[string]any{"publisher": reshapePublisher(r)}, nil
}

// reshapePublisher turns the C result into the shape the suite stores: the chosen facts, the publisher's identity
// flattened in, cosigners by identity, factsNeedKey (absent means false), and the status answer as {status, from}.
func reshapePublisher(r map[string]any) map[string]any {
	publisher := map[string]any{}
	for _, name := range []string{"status", "reason", "code", "documentKind", "credential", "signedAt", "timestamp", "facts", "checkedAt"} {
		publisher[name] = r[name]
	}
	for key, value := range who(asMap(r["publisher"])) {
		publisher[key] = value
	}
	cosigners := []any{}
	for _, cosigner := range asSlice(r["cosigners"]) {
		cosigners = append(cosigners, who(asMap(cosigner)))
	}
	publisher["cosigners"] = cosigners
	if needsKey, ok := r["factsNeedKey"]; ok {
		publisher["factsNeedKey"] = needsKey
	} else {
		publisher["factsNeedKey"] = false
	}
	if stored, ok := r["statusAnswer"].(map[string]any); ok {
		publisher["statusAnswer"] = map[string]any{"status": stored["status"], "from": stored["from"]}
	} else {
		publisher["statusAnswer"] = nil
	}
	return publisher
}

// who is a party's identity, the members the suite compares.
func who(party map[string]any) map[string]any {
	out := map[string]any{}
	for _, name := range []string{"name", "organization", "registration", "country", "domain", "kind"} {
		out[name] = party[name]
	}
	return out
}

func takeTestBytes(lib *testLib, buf *testBuffer) []byte {
	defer lib.bufferFree(buf)
	if buf.data == nil || buf.len == 0 {
		return []byte{}
	}
	out := make([]byte, buf.len)
	copy(out, unsafe.Slice((*byte)(buf.data), int(buf.len)))
	return out
}

// cStr returns a NUL-terminated copy of s (never NULL).
func cStr(s string) *byte {
	b := make([]byte, len(s)+1)
	copy(b, s)
	return &b[0]
}

// optStr returns a NUL-terminated copy of a string value, or nil (a NULL argument) when it is not a string.
func optStr(v any) *byte {
	if s, ok := v.(string); ok {
		return cStr(s)
	}
	return nil
}
