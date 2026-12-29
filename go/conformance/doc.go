// Package conformance runs the shared conformance suite (spec/conformance) through the Go library. It is a test-only
// module: the rows the C interface returns as Arrow IPC are decoded with Apache Arrow for Go, which proves an Arrow
// library for Go reads them, and the decoded values are compared with the suite's expected results.
package conformance
