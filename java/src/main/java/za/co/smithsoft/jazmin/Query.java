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

    String json() {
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
        return members.isEmpty() ? null : Json.write(members);
    }
}
