package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * What an update takes: the file is written again, with changes. With none it is written again as it is, which
 * also drops what appends left behind.
 *
 * <pre>{@code
 * new UpdateOptions().key(ownerKey)
 *         .table("people", new TableChange().delete(Filter.json("{\"left\": true}")))
 *         .grant(Grant.key(newKey).rows("ZA").allColumns())
 *         .revoke(oldKey);
 * }</pre>
 */
public final class UpdateOptions extends WriteOptions<UpdateOptions> {
    private Map<String, Object> tables;
    private final List<TableSpec> addTables = new ArrayList<>();
    private List<String> removeTables;
    private Map<String, String> renameTables;
    private List<Map<String, Object>> links;
    private List<String> removeFiles;
    private Map<String, Object> packageSettings;
    private final List<ShapeSpec> addShapes = new ArrayList<>();
    private List<String> removeShapes;
    private final List<Grant> grants = new ArrayList<>();
    private final List<String> revoke = new ArrayList<>();
    private final List<LockSpec> locks = new ArrayList<>();
    private List<String> removeLocks;
    private Boolean compactIndexes;

    public UpdateOptions() {
    }

    /** The changes to a table, by the name it has now: "" for a table with no name. */
    public UpdateOptions table(String name, TableChange change) {
        if (tables == null) {
            tables = new LinkedHashMap<>();
        }
        tables.put(java.util.Objects.requireNonNull(name, "name"), java.util.Objects.requireNonNull(change, "change").members());
        return this;
    }

    /** A new table. Its rows are given to the writer by its name. */
    public UpdateOptions addTable(TableSpec table) {
        addTables.add(java.util.Objects.requireNonNull(table, "table"));
        return this;
    }

    public UpdateOptions removeTables(String... names) {
        this.removeTables = List.of(names);
        return this;
    }

    public UpdateOptions renameTable(String from, String to) {
        if (renameTables == null) {
            renameTables = new LinkedHashMap<>();
        }
        renameTables.put(from, to);
        return this;
    }

    /** The links between tables from now on, each as {@link FileDescription#links()} gives it. */
    public UpdateOptions links(List<Map<String, Object>> links) {
        this.links = links;
        return this;
    }

    /** Stored files to leave out, by their paths. */
    public UpdateOptions removeFiles(String... paths) {
        this.removeFiles = List.of(paths);
        return this;
    }

    /** The document's settings from now on, as {@link JazminReader#packageSettings()} gives them. */
    public UpdateOptions packageSettings(Map<String, Object> settings) {
        this.packageSettings = settings;
        return this;
    }

    /** A saved shape to add, or to put in the place of the one with its name. */
    public UpdateOptions addShape(ShapeSpec shape) {
        addShapes.add(java.util.Objects.requireNonNull(shape, "shape"));
        return this;
    }

    public UpdateOptions removeShapes(String... names) {
        this.removeShapes = List.of(names);
        return this;
    }

    /** In a shared file: a key granted access, or its grant changed. */
    public UpdateOptions grant(Grant grant) {
        grants.add(java.util.Objects.requireNonNull(grant, "grant"));
        return this;
    }

    /** In a shared file: access keys that open the file no more. */
    public UpdateOptions revoke(String... accessKeys) {
        for (String key : accessKeys) {
            revoke.add(java.util.Objects.requireNonNull(key, "an access key"));
        }
        return this;
    }

    /** A lock to add, or to give a new password or token. */
    public UpdateOptions lock(LockSpec lock) {
        locks.add(java.util.Objects.requireNonNull(lock, "lock"));
        return this;
    }

    public UpdateOptions removeLocks(String... ids) {
        this.removeLocks = List.of(ids);
        return this;
    }

    /** Stores sorted indexes in their smaller form. */
    public UpdateOptions compactIndexes(boolean compact) {
        this.compactIndexes = compact;
        return this;
    }

    @Override
    Map<String, Object> members(SecretSet secrets) {
        Map<String, Object> members = new LinkedHashMap<>();
        if (tables != null) {
            members.put("tables", tables);
        }
        if (!addTables.isEmpty()) {
            List<Object> all = new ArrayList<>();
            for (TableSpec table : addTables) {
                all.add(table.members());
            }
            members.put("addTables", all);
        }
        if (removeTables != null) {
            members.put("removeTables", removeTables);
        }
        if (renameTables != null) {
            members.put("renameTables", renameTables);
        }
        if (links != null) {
            members.put("links", links);
        }
        if (removeFiles != null) {
            members.put("removeFiles", removeFiles);
        }
        if (packageSettings != null) {
            members.put("package", packageSettings);
        }
        if (!addShapes.isEmpty()) {
            members.put("addShapes", ShapeSpec.all(addShapes));
        }
        if (removeShapes != null) {
            members.put("removeShapes", removeShapes);
        }
        if (!grants.isEmpty()) {
            members.put("grants", Grant.all(grants, secrets));
        }
        if (!revoke.isEmpty()) {
            List<Object> names = new ArrayList<>();
            for (String key : revoke) {
                names.add(secrets.name(key));
            }
            members.put("revoke", names);
        }
        if (!locks.isEmpty()) {
            members.put("locks", LockSpec.all(locks, secrets));
        }
        if (removeLocks != null) {
            members.put("removeLocks", removeLocks);
        }
        if (compactIndexes != null) {
            members.put("compactIndexes", compactIndexes);
        }
        shared(members);
        return members;
    }
}
