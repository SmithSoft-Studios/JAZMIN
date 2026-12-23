package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * The rows to read: every row and column of the first table, unless told otherwise.
 *
 * <pre>{@code
 * new Query().filter("{\"country\": \"ZA\"}").select("id", "name").limit(10)
 * }</pre>
 */
public final class Query {
    String table;
    private Filter filter;
    private List<String> select;
    private Long offset;
    private Long limit;
    private boolean reverse;
    private boolean asOne;
    private Object reveal;

    public Query() {
    }

    /** The table to read: the file's first, when not given. */
    public Query table(String table) {
        this.table = table;
        return this;
    }

    public Query filter(Filter filter) {
        this.filter = filter;
        return this;
    }

    /** The filter as JSON text: see {@link Filter}. */
    public Query filter(String json) {
        this.filter = json == null ? null : Filter.json(json);
        return this;
    }

    /** The columns to give, in this order: every column, when not given. */
    public Query select(String... columns) {
        this.select = columns == null ? null : List.of(columns);
        return this;
    }

    public Query select(List<String> columns) {
        this.select = columns == null ? null : List.copyOf(columns);
        return this;
    }

    /** How many of the selected rows to pass over first. */
    public Query offset(long offset) {
        this.offset = offset;
        return this;
    }

    /** The most rows to give. */
    public Query limit(long limit) {
        this.limit = limit;
        return this;
    }

    /** The last row first; offset and limit then count from the end. */
    public Query reverse(boolean reverse) {
        this.reverse = reverse;
        return this;
    }

    /**
     * For {@link JazminReader#query}: each masked column as one column, as viewers show it and
     * {@link JazminReader#exportCsv} writes it. A row gives its value when it is not masked there, or when the
     * column's lock is open ({@link JazminReader#unlock}), and else what its mask shows; a column that may hold what
     * a mask shows is text. {@link #select} then names columns of that view; a filter names the columns as the file
     * stores them, as always. When not given, masked columns come as the file stores them: for each, the columns
     * that hold what it shows and what is not masked, and the column itself once its lock is open.
     */
    public Query maskedAsOne() {
        this.asOne = true;
        return this;
    }

    /**
     * With {@link #maskedAsOne}: false gives what a mask shows also when its lock is open. When not given, a masked
     * column whose lock is open gives its values.
     */
    public Query revealMasked(boolean reveal) {
        this.reveal = reveal;
        return this;
    }

    /** With {@link #maskedAsOne}: the masked columns that give their values when their locks are open; the others give what their masks show. */
    public Query revealMasked(String... columns) {
        this.reveal = List.of(columns);
        return this;
    }

    /** The query of jazmin_export_csv, where the options say how masked columns are written. */
    String csvJson() {
        if (asOne || reveal != null) {
            throw new JazminValidationException("For CSV the options say how masked columns are written (CsvOptions.revealMasked, maskedAsStored), not the query");
        }
        return json();
    }

    String json() {
        if (reveal != null && !asOne) {
            throw new JazminValidationException("revealMasked is for a query with maskedAsOne()");
        }
        Map<String, Object> members = new LinkedHashMap<>();
        if (filter != null) {
            members.put("filter", new Json.Raw(filter.json));
        }
        if (select != null) {
            members.put("select", select);
        }
        if (offset != null) {
            members.put("offset", offset);
        }
        if (limit != null) {
            members.put("limit", limit);
        }
        if (reverse) {
            members.put("reverse", Boolean.TRUE);
        }
        if (asOne) {
            members.put("masked", "merge");
        }
        if (reveal != null) {
            members.put("reveal", reveal);
        }
        return members.isEmpty() ? null : Json.write(members);
    }
}
