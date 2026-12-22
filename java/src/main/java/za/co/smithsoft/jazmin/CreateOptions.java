package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * What a new file is written with: its columns (or its tables), and when wanted a key or a password, metadata, the
 * keys it is shared with, locks, document settings and saved shapes.
 *
 * <pre>{@code
 * new CreateOptions().columns(ColumnSpec.of("id", "int"), ColumnSpec.of("name", "string"));
 * new CreateOptions().columns(columns).key(ownerKey).partitionBy("country").grant(Grant.key(bobsKey).rows("ZA").allColumns());
 * }</pre>
 */
public final class CreateOptions extends WriteOptions<CreateOptions> {
    private List<ColumnSpec> columns;
    private List<TableSpec> tables;
    private List<Object> sortedBy;
    private List<Map<String, Object>> links;
    private Integer kdfIterations;
    private Boolean compactIndexes;
    private String partitionBy;
    private Map<String, List<String>> columnGroups;
    private final List<Grant> grants = new ArrayList<>();
    private boolean shared;
    private Boolean regroup;
    private final List<LockSpec> locks = new ArrayList<>();
    private Map<String, Object> packageSettings;
    private final List<ShapeSpec> shapes = new ArrayList<>();

    public CreateOptions() {
    }

    /** The columns of a file with one table, which has no name. */
    public CreateOptions columns(ColumnSpec... columns) {
        return columns(List.of(columns));
    }

    public CreateOptions columns(List<ColumnSpec> columns) {
        this.columns = List.copyOf(columns);
        return this;
    }

    /** The tables of a file with several, in place of {@link #columns}. */
    public CreateOptions tables(TableSpec... tables) {
        this.tables = List.of(tables);
        return this;
    }

    /** With {@link #columns}: the columns the rows are given sorted by. */
    public CreateOptions sortedBy(String... columns) {
        this.sortedBy = new ArrayList<>(List.of(columns));
        return this;
    }

    /** As {@link #sortedBy}, with text compared without case, or with numbers in it by their value. */
    public CreateOptions sort(SortKey... keys) {
        this.sortedBy = TableSpec.sortKeys(List.of(keys));
        return this;
    }

    /** The links between tables, each as {@link FileDescription#links()} gives it: name, from and to. */
    public CreateOptions links(List<Map<String, Object>> links) {
        this.links = links;
        return this;
    }

    /** With a password: how much work a guess costs. The library's own number, when not said. */
    public CreateOptions kdfIterations(int iterations) {
        this.kdfIterations = iterations;
        return this;
    }

    /** Stores sorted indexes in their smaller form. */
    public CreateOptions compactIndexes(boolean compact) {
        this.compactIndexes = compact;
        return this;
    }

    /** Shares the file ({@link #key} is then its owner key): the column whose values are the partitions grants open. */
    public CreateOptions partitionBy(String column) {
        this.partitionBy = column;
        this.shared = true;
        return this;
    }

    /** Shares the file: a group of columns that grants open by its name. */
    public CreateOptions columnGroup(String group, String... columns) {
        if (columnGroups == null) {
            columnGroups = new LinkedHashMap<>();
        }
        columnGroups.put(group, List.of(columns));
        this.shared = true;
        return this;
    }

    /** Shares the file: an access key and what it opens. */
    public CreateOptions grant(Grant grant) {
        grants.add(java.util.Objects.requireNonNull(grant, "grant"));
        this.shared = true;
        return this;
    }

    /** Shares the file with no key yet: grants can be added by an append or an update. */
    public CreateOptions shared() {
        this.shared = true;
        return this;
    }

    /** In a shared file: stores rows that come with their partitions mixed grouped by partition. */
    public CreateOptions regroup(boolean regroup) {
        this.regroup = regroup;
        return this;
    }

    /** A lock, for stored files and masked columns to name. */
    public CreateOptions lock(LockSpec lock) {
        locks.add(java.util.Objects.requireNonNull(lock, "lock"));
        return this;
    }

    /** The document's settings, as {@link JazminReader#packageSettings()} gives them. */
    public CreateOptions packageSettings(Map<String, Object> settings) {
        this.packageSettings = settings;
        return this;
    }

    /** An export shape for the file to keep by name. */
    public CreateOptions shape(ShapeSpec shape) {
        shapes.add(java.util.Objects.requireNonNull(shape, "shape"));
        return this;
    }

    @Override
    Map<String, Object> members(SecretSet secrets) {
        Map<String, Object> members = new LinkedHashMap<>();
        if (columns != null) {
            members.put("columns", ColumnSpec.all(columns));
        }
        if (tables != null) {
            List<Object> all = new ArrayList<>();
            for (TableSpec table : tables) {
                all.add(table.members());
            }
            members.put("tables", all);
        }
        if (sortedBy != null) {
            members.put("sortedBy", sortedBy);
        }
        if (links != null) {
            members.put("links", links);
        }
        shared(members);
        if (kdfIterations != null) {
            members.put("kdfIterations", kdfIterations);
        }
        if (compactIndexes != null) {
            members.put("compactIndexes", compactIndexes);
        }
        if (shared) {
            Map<String, Object> access = new LinkedHashMap<>();
            if (partitionBy != null) {
                access.put("partitionBy", partitionBy);
            }
            if (columnGroups != null) {
                access.put("columnGroups", columnGroups);
            }
            access.put("grants", Grant.all(grants, secrets));
            members.put("access", access);
        }
        if (regroup != null) {
            members.put("regroup", regroup);
        }
        if (!locks.isEmpty()) {
            members.put("locks", LockSpec.all(locks, secrets));
        }
        if (packageSettings != null) {
            members.put("package", packageSettings);
        }
        if (!shapes.isEmpty()) {
            members.put("shapes", ShapeSpec.all(shapes));
        }
        return members;
    }
}
