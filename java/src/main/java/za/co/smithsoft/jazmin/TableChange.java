package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * What an update changes in one table: {@link UpdateOptions#table(String, TableChange)}.
 *
 * <pre>{@code
 * new TableChange().set(Map.of("status", "closed")).where(Filter.json("{\"year\": {\"lt\": 2020}}"));
 * new TableChange().delete(Filter.json("{\"status\": \"spam\"}")).index("name", "sorted", "trigram");
 * }</pre>
 */
public final class TableChange {
    private Filter delete;
    private Map<String, Object> set;
    private Filter where;
    private List<String> keyColumns;
    private List<Object> sortedBy;
    private Map<String, List<String>> indexes;
    private List<ColumnSpec> columns;
    private Map<String, Object> masks;
    private List<String> unmask;

    public TableChange() {
    }

    /** The rows to delete. */
    public TableChange delete(Filter filter) {
        this.delete = filter;
        return this;
    }

    /**
     * Values to set, by column name, in the rows {@link #where} selects. A value is as filters have it: a decimal as
     * text, an int as a number or as text, a datetime as ISO 8601 text, binary as Base64.
     */
    public TableChange set(Map<String, Object> values) {
        this.set = values;
        return this;
    }

    /** The rows that {@link #set} changes: {@code Filter.json("{}")} for every row. */
    public TableChange where(Filter filter) {
        this.where = filter;
        return this;
    }

    /** The columns that say which row a row given with {@link JazminWriter#upsert} replaces. */
    public TableChange keyColumns(String... columns) {
        this.keyColumns = List.of(columns);
        return this;
    }

    /** The order the table's rows are stored in from now on. */
    public TableChange sortedBy(String... columns) {
        this.sortedBy = new ArrayList<>(List.of(columns));
        return this;
    }

    /** As {@link #sortedBy}, with text compared without case, or with numbers in it by their value. */
    public TableChange sort(SortKey... keys) {
        this.sortedBy = TableSpec.sortKeys(List.of(keys));
        return this;
    }

    /** The indexes a column has from now on ("sorted", "trigram"): none takes them away. */
    public TableChange index(String column, String... kinds) {
        if (indexes == null) {
            indexes = new LinkedHashMap<>();
        }
        indexes.put(column, List.of(kinds));
        return this;
    }

    /** List and object columns that are given new fields: each column's whole definition. */
    public TableChange columns(ColumnSpec... columns) {
        this.columns = List.of(columns);
        return this;
    }

    /** Masks a column, or changes its mask. */
    public TableChange mask(String column, Mask mask) {
        if (masks == null) {
            masks = new LinkedHashMap<>();
        }
        masks.put(column, java.util.Objects.requireNonNull(mask, "mask").members());
        return this;
    }

    /** Takes a column's mask away. */
    public TableChange unmask(String... columns) {
        this.unmask = List.of(columns);
        return this;
    }

    Map<String, Object> members() {
        Map<String, Object> members = new LinkedHashMap<>();
        if (delete != null) {
            members.put("delete", new Json.Raw(delete.json));
        }
        if (set != null) {
            members.put("set", set);
        }
        if (where != null) {
            members.put("where", new Json.Raw(where.json));
        }
        if (keyColumns != null) {
            members.put("keyColumns", keyColumns);
        }
        if (sortedBy != null) {
            members.put("sortedBy", sortedBy);
        }
        if (indexes != null) {
            members.put("indexes", indexes);
        }
        if (columns != null) {
            members.put("columns", ColumnSpec.all(columns));
        }
        if (masks != null) {
            members.put("masks", masks);
        }
        if (unmask != null) {
            members.put("unmask", unmask);
        }
        return members;
    }
}
