package jazmin

import "errors"

// The error kinds the C interface reports (jazmin_status in jazmin.h). A call that fails returns an *Error whose Code
// is one of these; the sentinels below let callers test a kind with errors.Is.
const (
	statusOK             int32 = 0
	statusFormat         int32 = 1
	statusKey            int32 = 2
	statusUnlockRequired int32 = 3
	statusAccessExpired  int32 = 4
	statusFileLocked     int32 = 5
	statusValidation     int32 = 6
	statusUnsupported    int32 = 7
	statusIO             int32 = 8
	statusInternal       int32 = 99
)

// The sentinels, one per kind, for errors.Is. They carry no message of their own; a real failure is an *Error whose
// Is reports true for the matching sentinel. These are the kinds the .NET and Java libraries use.
var (
	ErrFormat         = errors.New("jazmin: the file is damaged or is not a JAZMIN file")
	ErrKey            = errors.New("jazmin: no key, the wrong key, or a row the key cannot see")
	ErrUnlockRequired = errors.New("jazmin: the key is an online key and needs an unlock token")
	ErrAccessExpired  = errors.New("jazmin: the key has expired")
	ErrFileLocked     = errors.New("jazmin: the stored file is behind a lock that is not open")
	ErrValidation     = errors.New("jazmin: the request is not valid")
	ErrUnsupported    = errors.New("jazmin: the file needs a feature this version does not read")
	ErrIO             = errors.New("jazmin: the file could not be read from where it is stored")
	ErrInternal       = errors.New("jazmin: a fault in the library")
)

var sentinels = map[int32]error{
	statusFormat:         ErrFormat,
	statusKey:            ErrKey,
	statusUnlockRequired: ErrUnlockRequired,
	statusAccessExpired:  ErrAccessExpired,
	statusFileLocked:     ErrFileLocked,
	statusValidation:     ErrValidation,
	statusUnsupported:    ErrUnsupported,
	statusIO:             ErrIO,
	statusInternal:       ErrInternal,
}

// Error is what a failing C call reports: the status code and the library's message. Its Is matches the sentinel of
// its kind, so errors.Is(err, jazmin.ErrKey) and the like work.
type Error struct {
	Code    int32
	Message string
}

func (e *Error) Error() string {
	if e.Message == "" {
		return "jazmin: error " + kindName(e.Code)
	}
	return e.Message
}

func (e *Error) Is(target error) bool {
	return sentinels[e.Code] == target
}

func kindName(code int32) string {
	if sentinel, ok := sentinels[code]; ok {
		return sentinel.Error()
	}
	return "unknown"
}
