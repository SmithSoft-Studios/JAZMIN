package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

/**
 * A table of a file that is written with several: its name, its columns, and the order its rows come in.
 *
 * <pre>{@code
 * TableSpec.of("people", ColumnSpec.of("id", "int"), ColumnSpec.of("country", "string")).sortedBy("id");
 * }</pre>
 */
public final class TableSpec {
    private final String name;
    private final List<ColumnSpec> columns;
    private List<Object> sortedBy;
    private String partitionBy;
    private Map<String, List<String>> columnGroups;

    private TableSpec(String name, List<ColumnSpec> columns) {
        this.name = Objects.requireNonNull(name, "name");
        this.columns = List.copyOf(columns);
    }

    public static TableSpec of(String name, ColumnSpec... columns) {
        return new TableSpec(name, List.of(columns));
    }

    public static TableSpec of(String name, List<ColumnSpec> columns) {
        return new TableSpec(name, columns);
    }

    /** A table as a file describes it: its name, columns and order. Indexes are not taken over. */
    public static TableSpec from(Table table) {
        TableSpec spec = new TableSpec(table.name(), table.columns().stream().map(ColumnSpec::from).toList());
        if (!table.sort().isEmpty()) {
            spec.sort(table.sort().toArray(new SortKey[0]));
        }
        return spec;
    }

    /** The columns the rows are given sorted by. The library checks that they are. */
    public TableSpec sortedBy(String... columns) {
        this.sortedBy = new ArrayList<>(List.of(columns));
        return this;
    }

    /** As {@link #sortedBy}, with text compared without case, or with numbers in it by their value. */
    public TableSpec sort(SortKey... keys) {
        this.sortedBy = sortKeys(List.of(keys));
        return this;
    }

    /** In a shared file: the column whose values are the table's partitions, which grants open by name. */
    public TableSpec partitionBy(String column) {
        this.partitionBy = column;
        return this;
    }

    /** In a shared file: a group of columns that grants open by its name. */
    public TableSpec columnGroup(String group, String... columns) {
        if (columnGroups == null) {
            columnGroups = new LinkedHashMap<>();
        }
        columnGroups.put(group, List.of(columns));
        return this;
    }

    static List<Object> sortKeys(List<SortKey> keys) {
        List<Object> out = new ArrayList<>();
        for (SortKey key : keys) {
            if (!key.nocase() && !key.natural()) {
                out.add(key.column());
                continue;
            }
            Map<String, Object> one = new LinkedHashMap<>();
            one.put("column", key.column());
            if (key.nocase()) {
                one.put("nocase", Boolean.TRUE);
            }
            if (key.natural()) {
                one.put("natural", Boolean.TRUE);
            }
            out.add(one);
        }
        return out;
    }

    Map<String, Object> members() {
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("name", name);
        members.put("columns", ColumnSpec.all(columns));
        if (sortedBy != null) {
            members.put("sortedBy", sortedBy);
        }
        if (partitionBy != null) {
            members.put("partitionBy", partitionBy);
        }
        if (columnGroups != null) {
            members.put("columnGroups", columnGroups);
        }
        return members;
    }
}
