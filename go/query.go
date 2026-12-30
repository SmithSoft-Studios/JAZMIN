package jazmin

import "encoding/json"

// Query selects rows from a table (spec 9, the filter language shared by every binding). The zero value, or
// NewQuery(), selects every row and column of the first table. Build it with the chained methods; the filter and the
// select list are the same JSON a user has from the other libraries.
type Query struct {
	tableName   string
	filter      json.RawMessage
	selectCols  []string
	offset      *int64
	limit       *int64
	reverse     bool
	maskedMerge bool
	reveal      any
}

// NewQuery returns an empty query (every row and column of the first table).
func NewQuery() *Query { return &Query{} }

// TableName is the table the query reads ("" for the first).
func (q *Query) TableName() string { return q.tableName }

// Table names the table to read (the first when left "").
func (q *Query) Table(name string) *Query {
	q.tableName = name
	return q
}

// FilterJSON sets the filter, as JAZMIN's filter language in JSON (for example {"country":"ZA","score":{"gte":50}}).
func (q *Query) FilterJSON(filter string) *Query {
	q.filter = json.RawMessage(filter)
	return q
}

// Select limits the columns returned, in the given order.
func (q *Query) Select(columns ...string) *Query {
	q.selectCols = columns
	return q
}

// Offset skips the first n rows.
func (q *Query) Offset(n int64) *Query {
	q.offset = &n
	return q
}

// Limit returns at most n rows.
func (q *Query) Limit(n int64) *Query {
	q.limit = &n
	return q
}

// Reverse gives the last row first; offset and limit then count from the end.
func (q *Query) Reverse() *Query {
	q.reverse = true
	return q
}

// MaskedAsOne returns each masked column as one column, as viewers show it (spec 7.6.8): a row's real value where it
// is not masked or its lock is open, else what the mask shows.
func (q *Query) MaskedAsOne() *Query {
	q.maskedMerge = true
	return q
}

// Reveal, with MaskedAsOne, says which unlocked columns give their real values: true (the default), false (every
// masked column shows its mask even where its lock is open), or a list of column names (only those reveal). Pass a
// bool or a []string.
func (q *Query) Reveal(which any) *Query {
	q.reveal = which
	return q
}

// marshal builds the query_json the C interface takes, or "" when the query constrains nothing.
func (q *Query) marshal() (string, error) {
	if q == nil {
		return "", nil
	}
	body := map[string]any{}
	if len(q.filter) > 0 {
		body["filter"] = q.filter
	}
	if q.selectCols != nil {
		body["select"] = q.selectCols
	}
	if q.offset != nil {
		body["offset"] = *q.offset
	}
	if q.limit != nil {
		body["limit"] = *q.limit
	}
	if q.reverse {
		body["reverse"] = true
	}
	if q.maskedMerge {
		body["masked"] = "merge"
	}
	if q.reveal != nil {
		body["reveal"] = q.reveal
	}
	if len(body) == 0 {
		return "", nil
	}
	out, err := json.Marshal(body)
	if err != nil {
		return "", err
	}
	return string(out), nil
}
