package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * What an append takes: rows are added after the file's last version, without the file being written again.
 *
 * <pre>{@code
 * new AppendOptions().key(key).keyColumns("id").delete(Filter.json("{\"status\": \"closed\"}"));
 * }</pre>
 */
public final class AppendOptions extends WriteOptions<AppendOptions> {
    private String table;
    private List<String> keyColumns;
    private Filter delete;
    private List<String> removeFiles;
    private final List<Grant> grants = new ArrayList<>();
    private List<ColumnSpec> columns;
    private Long now;

    public AppendOptions() {
    }

    /** The table that is added to: the first, when not said. */
    public AppendOptions table(String table) {
        this.table = table;
        return this;
    }

    /** The columns that say which row a row given with {@link JazminWriter#upsert} replaces. */
    public AppendOptions keyColumns(String... columns) {
        this.keyColumns = List.of(columns);
        return this;
    }

    /** The rows to delete. */
    public AppendOptions delete(Filter filter) {
        this.delete = filter;
        return this;
    }

    /** Stored files to leave out, by their paths. */
    public AppendOptions removeFiles(String... paths) {
        this.removeFiles = List.of(paths);
        return this;
    }

    /** In a shared file: a key granted access, or more of it. */
    public AppendOptions grant(Grant grant) {
        grants.add(java.util.Objects.requireNonNull(grant, "grant"));
        return this;
    }

    /** List and object columns that are given new fields: each column's whole definition. */
    public AppendOptions columns(ColumnSpec... columns) {
        this.columns = List.of(columns);
        return this;
    }

    /**
     * The append's time, in place of the clock: the version's modified time, and the moment a key's expiry is measured
     * against. Set it to write a reproducible file — two appends of the same rows at the same time write the same bytes
     * — as the JavaScript and .NET {@code now} option does. It applies to an append ({@link Jazmin#append}) and to a
     * transaction ({@link Jazmin#beginAppend}).
     */
    public AppendOptions now(java.time.Instant now) {
        this.now = now == null ? null : now.toEpochMilli();
        return this;
    }

    /** Whether key columns were given (needed before an upsert): for the group writer, which checks at call time. */
    boolean hasKeyColumns() {
        return keyColumns != null && !keyColumns.isEmpty();
    }

    /**
     * The name of a set option that a group writer refuses, because every batch would write it again (changing the
     * file as a whole), or null when none is set. {@code delete} is a call of its own, not a whole-batch option.
     */
    String batchUnsafeOption() {
        if (delete != null) {
            return "delete";
        }
        if (metadataOrNull() != null) {
            return "metadata";
        }
        if (removeFiles != null) {
            return "removeFiles";
        }
        if (!grants.isEmpty()) {
            return "grant";
        }
        if (columns != null) {
            return "columns";
        }
        return null;
    }

    @Override
    Map<String, Object> members(SecretSet secrets) {
        Map<String, Object> members = new LinkedHashMap<>();
        if (table != null) {
            members.put("table", table);
        }
        if (keyColumns != null) {
            members.put("keyColumns", keyColumns);
        }
        if (delete != null) {
            members.put("delete", new Json.Raw(delete.json));
        }
        if (removeFiles != null) {
            members.put("removeFiles", removeFiles);
        }
        if (!grants.isEmpty()) {
            members.put("grants", Grant.all(grants, secrets));
        }
        if (columns != null) {
            members.put("columns", ColumnSpec.all(columns));
        }
        if (now != null) {
            members.put("now", now);
        }
        shared(members);
        return members;
    }
}
