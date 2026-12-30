package jazmin

// GenerateKey makes a new file key ("jzk1-…"), the secret that encrypts a file and opens it again. Keep it: a file's
// key cannot be recovered from the file.
func GenerateKey() (string, error) {
	return generateSecret("key", "")
}

// GenerateAccessKey makes a new access key ("jza1-…") of the owner key ownerKey, to put in a grant of a file shared
// with access keys (WriteOptions' access grants).
func GenerateAccessKey(ownerKey string) (string, error) {
	return generateSecret("accessKey", ownerKey)
}

// GenerateUnlockToken makes a new unlock token ("jzu1-…"), for an online grant (its "unlockToken").
func GenerateUnlockToken() (string, error) {
	return generateSecret("unlockToken", "")
}

// GenerateFileUnlockToken makes a new file unlock token ("jzf1-…"), for a lock on stored files or masked columns (a
// lock's "unlockToken").
func GenerateFileUnlockToken() (string, error) {
	return generateSecret("fileUnlockToken", "")
}

func generateSecret(what, ownerKey string) (string, error) {
	n, err := lib()
	if err != nil {
		return "", err
	}
	cs := &cstrings{}
	var buf cBuffer
	var errPtr uintptr
	status := n.generate(cs.str(what), cs.opt(ownerKey, ownerKey != ""), &buf, &errPtr)
	cs.keepAlive()
	if err := n.check(status, errPtr); err != nil {
		return "", err
	}
	return string(n.takeBytes(&buf)), nil
}
