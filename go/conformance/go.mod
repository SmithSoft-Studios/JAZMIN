// The conformance runner is its own module so that Apache Arrow for Go (used only to decode the rows the C interface
// returns) is not a dependency of the jazmin library itself: `go get go.smithsoft.co.za/jazmin` pulls purego alone.
module go.smithsoft.co.za/jazmin/conformance

go 1.22.7

require (
	github.com/apache/arrow-go/v18 v18.1.0
	go.smithsoft.co.za/jazmin v0.0.0
)

require (
	github.com/ebitengine/purego v0.8.4 // indirect
	github.com/goccy/go-json v0.10.4 // indirect
	github.com/google/flatbuffers v24.12.23+incompatible // indirect
	github.com/klauspost/compress v1.17.11 // indirect
	github.com/klauspost/cpuid/v2 v2.2.9 // indirect
	github.com/pierrec/lz4/v4 v4.1.22 // indirect
	github.com/zeebo/xxh3 v1.0.2 // indirect
	golang.org/x/exp v0.0.0-20240909161429-701f63a606c0 // indirect
	golang.org/x/mod v0.22.0 // indirect
	golang.org/x/sync v0.10.0 // indirect
	golang.org/x/sys v0.29.0 // indirect
	golang.org/x/tools v0.29.0 // indirect
	golang.org/x/xerrors v0.0.0-20240903120638-7835f813f4da // indirect
)

replace go.smithsoft.co.za/jazmin => ../
