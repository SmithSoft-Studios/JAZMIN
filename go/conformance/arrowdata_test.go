package conformance

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"math"
	"strconv"
	"strings"
	"time"

	"github.com/apache/arrow-go/v18/arrow"
	"github.com/apache/arrow-go/v18/arrow/array"
	"github.com/apache/arrow-go/v18/arrow/ipc"
	"github.com/apache/arrow-go/v18/arrow/memory"
)

// colSpec is a column as a case gives it, enough to build its Arrow field and read its values.
type colSpec struct {
	Name   string    `json:"name"`
	Type   string    `json:"type"`
	Item   *colSpec  `json:"item"`
	Fields []colSpec `json:"fields"`
}

// dataType is the plain Arrow type for a column type, as a user of the library would choose it (README, "Values").
func dataType(col colSpec) arrow.DataType {
	switch col.Type {
	case "list":
		return arrow.ListOf(dataType(*col.Item))
	case "object":
		fields := make([]arrow.Field, len(col.Fields))
		for i, f := range col.Fields {
			fields[i] = arrowField(f.Name, f)
		}
		return arrow.StructOf(fields...)
	case "bool":
		return arrow.FixedWidthTypes.Boolean
	case "int":
		return arrow.PrimitiveTypes.Int64
	case "float":
		return arrow.PrimitiveTypes.Float64
	case "datetime":
		return &arrow.TimestampType{Unit: arrow.Millisecond, TimeZone: "UTC"}
	case "binary":
		return arrow.BinaryTypes.Binary
	default: // string; a decimal as its text and a json value as its JSON text
		return arrow.BinaryTypes.String
	}
}

func arrowField(name string, col colSpec) arrow.Field {
	return arrow.Field{Name: name, Type: dataType(col), Nullable: true}
}

// arrowStream builds the rows as a whole Arrow IPC stream, `batch` rows to a record, with only the columns some row
// gives (and the first column when none do), exactly as the Java suite does.
func arrowStream(columns []colSpec, rows []json.RawMessage, batch int) ([]byte, error) {
	parsed := make([]map[string]json.RawMessage, len(rows))
	for i, row := range rows {
		if err := json.Unmarshal(row, &parsed[i]); err != nil {
			return nil, fmt.Errorf("row %d: %w", i, err)
		}
	}
	var given []colSpec
	for _, col := range columns {
		for _, row := range parsed {
			if _, ok := row[col.Name]; ok {
				given = append(given, col)
				break
			}
		}
	}
	if len(given) == 0 && len(columns) > 0 {
		given = columns[:1]
	}
	fields := make([]arrow.Field, len(given))
	for i, col := range given {
		fields[i] = arrowField(col.Name, col)
	}
	schema := arrow.NewSchema(fields, nil)

	mem := memory.NewGoAllocator()
	var buf bytes.Buffer
	writer := ipc.NewWriter(&buf, ipc.WithSchema(schema), ipc.WithAllocator(mem))
	writeBatch := func(from, to int) error {
		b := array.NewRecordBuilder(mem, schema)
		defer b.Release()
		for r := from; r < to; r++ {
			for i, col := range given {
				value, present := parsed[r][col.Name]
				if err := appendValue(b.Field(i), col, value, present); err != nil {
					return fmt.Errorf("row %d column %q: %w", r, col.Name, err)
				}
			}
		}
		rec := b.NewRecord()
		defer rec.Release()
		return writer.Write(rec)
	}
	if len(rows) == 0 {
		if err := writeBatch(0, 0); err != nil { // an empty batch, so the stream still carries the schema
			return nil, err
		}
	}
	for start := 0; start < len(rows); start += batch {
		end := start + batch
		if end > len(rows) {
			end = len(rows)
		}
		if err := writeBatch(start, end); err != nil {
			return nil, err
		}
	}
	if err := writer.Close(); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

// appendValue puts a value, as a case gives it, into a builder; a missing or null value is appended as null.
func appendValue(b array.Builder, col colSpec, raw json.RawMessage, present bool) error {
	if !present || isJSONNull(raw) {
		b.AppendNull() // for a struct, arrow-go's AppendNull nulls each child too
		return nil
	}
	switch col.Type {
	case "int":
		n, err := strconv.ParseInt(unquote(raw), 10, 64)
		if err != nil {
			return err
		}
		b.(*array.Int64Builder).Append(n)
	case "float":
		f, err := parseFloat(raw)
		if err != nil {
			return err
		}
		b.(*array.Float64Builder).Append(f)
	case "bool":
		var v bool
		if err := json.Unmarshal(raw, &v); err != nil {
			return err
		}
		b.(*array.BooleanBuilder).Append(v)
	case "datetime":
		var s string
		if err := json.Unmarshal(raw, &s); err != nil {
			return err
		}
		when, err := time.Parse(time.RFC3339, s)
		if err != nil {
			return err
		}
		b.(*array.TimestampBuilder).Append(arrow.Timestamp(when.UnixMilli()))
	case "binary":
		var s string
		if err := json.Unmarshal(raw, &s); err != nil {
			return err
		}
		data, err := base64.StdEncoding.DecodeString(s)
		if err != nil {
			return err
		}
		b.(*array.BinaryBuilder).Append(data)
	case "json":
		var compact bytes.Buffer
		if err := json.Compact(&compact, raw); err != nil {
			return err
		}
		b.(*array.StringBuilder).Append(compact.String())
	case "list":
		lb := b.(*array.ListBuilder)
		lb.Append(true)
		var items []json.RawMessage
		if err := json.Unmarshal(raw, &items); err != nil {
			return err
		}
		for _, item := range items {
			if err := appendValue(lb.ValueBuilder(), *col.Item, item, true); err != nil {
				return err
			}
		}
	case "object":
		sb := b.(*array.StructBuilder)
		sb.Append(true)
		var members map[string]json.RawMessage
		if err := json.Unmarshal(raw, &members); err != nil {
			return err
		}
		for i, f := range col.Fields {
			value, ok := members[f.Name]
			if err := appendValue(sb.FieldBuilder(i), f, value, ok); err != nil {
				return err
			}
		}
	default: // string, decimal
		var s string
		if err := json.Unmarshal(raw, &s); err != nil {
			return err
		}
		b.(*array.StringBuilder).Append(s)
	}
	return nil
}

func isJSONNull(raw json.RawMessage) bool {
	return string(bytes.TrimSpace(raw)) == "null"
}

// unquote drops surrounding quotes, so an int given as "123" or as 123 reads the same.
func unquote(raw json.RawMessage) string {
	return strings.Trim(string(bytes.TrimSpace(raw)), `"`)
}

// parseFloat reads a float given as a JSON number, or as text for the values JSON cannot hold (README, "Values").
func parseFloat(raw json.RawMessage) (float64, error) {
	text := string(bytes.TrimSpace(raw))
	if strings.HasPrefix(text, `"`) {
		inner := strings.Trim(text, `"`)
		switch inner {
		case "NaN":
			return math.NaN(), nil
		case "Infinity", "+Infinity", "Inf", "+Inf":
			return math.Inf(1), nil
		case "-Infinity", "-Inf":
			return math.Inf(-1), nil
		default:
			return strconv.ParseFloat(inner, 64)
		}
	}
	return strconv.ParseFloat(text, 64)
}
