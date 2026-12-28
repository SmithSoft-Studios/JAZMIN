package za.co.smithsoft.jazmin;

import java.time.Instant;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

/**
 * What one access key opens in a shared file. A grant says which rows and which columns its key opens: one that
 * does not is refused, so that no key is given the whole file by leaving a call out. Stored files are opened only
 * when the grant says so.
 *
 * <pre>{@code
 * Grant.key(bobsKey).rows("ZA").columns("*").label("Bob");          // "*" is the group of the columns in no group
 * Grant.key(carolsKey).allRows().allColumns().expires(Instant.parse("2027-01-01T00:00:00Z")).unlockToken(token);   // an online key
 * }</pre>
 */
public final class Grant {
    private final Secret key;
    private List<String> rows;
    private List<String> columns;
    private boolean allRows;
    private boolean allColumns;
    private List<String> files;
    private boolean allFiles;
    private String label;
    private Instant expires;
    private Secret unlockToken = Secret.NONE;
    private List<String> editColumns;
    private Boolean editAdd;
    private Boolean editDelete;
    private boolean edit;

    private Grant(Secret key) {
        this.key = key;
    }

    /** A grant for this access key ("jza1-..."). */
    public static Grant key(String accessKey) {
        return new Grant(Secret.of(Objects.requireNonNull(accessKey, "key")));
    }

    /**
     * A grant for this access key given as a {@code char[]}, which can be wiped. The array is consumed: it is zeroed
     * once the write that carries the grant is attempted, so do not reuse it afterwards.
     */
    public static Grant key(char[] accessKey) {
        return new Grant(Secret.of(Objects.requireNonNull(accessKey, "key")));
    }

    /** The partitions whose rows the key opens, by name. */
    public Grant rows(String... partitions) {
        this.rows = List.of(partitions);
        this.allRows = false;
        return this;
    }

    /** The key opens the rows of every partition the file has when it is written. */
    public Grant allRows() {
        this.rows = null;
        this.allRows = true;
        return this;
    }

    /** The column groups the key opens, by name: "*" is the group of the columns that are in no group. */
    public Grant columns(String... groups) {
        this.columns = List.of(groups);
        this.allColumns = false;
        return this;
    }

    /** The key opens every column group. */
    public Grant allColumns() {
        this.columns = null;
        this.allColumns = true;
        return this;
    }

    /** The file groups whose stored files the key opens. */
    public Grant files(String... groups) {
        this.files = List.of(groups);
        this.allFiles = false;
        return this;
    }

    /** The key opens every stored file. */
    public Grant allFiles() {
        this.files = null;
        this.allFiles = true;
        return this;
    }

    /** A name for the key's holder, kept in the file. */
    public Grant label(String label) {
        this.label = label;
        return this;
    }

    /** When the key stops opening the file. */
    public Grant expires(Instant at) {
        this.expires = at;
        return this;
    }

    /** Makes the key an online key: it opens the file only with this unlock token ("jzu1-..."). */
    public Grant unlockToken(String unlockToken) {
        this.unlockToken = Secret.of(unlockToken);
        return this;
    }

    /** As {@link #unlockToken(String)}, with the token given as a {@code char[]} that can be wiped and is consumed (see {@link #key(char[])}). */
    public Grant unlockToken(char[] unlockToken) {
        this.unlockToken = Secret.of(unlockToken);
        return this;
    }

    /** Of the columns the document lets keys change, those this key may change. */
    public Grant editColumns(String... columns) {
        this.editColumns = List.of(columns);
        this.edit = true;
        return this;
    }

    /**
     * No limit of this key's own on what it may send back: what the document allows. In an append or an update this
     * takes away a limit the key had; a grant that says nothing of limits leaves it.
     */
    public Grant noEditLimit() {
        this.editColumns = null;
        this.editAdd = null;
        this.editDelete = null;
        this.edit = true;
        return this;
    }

    /** Whether this key may add rows, where the document lets keys add them. */
    public Grant editAdd(boolean allowed) {
        this.editAdd = allowed;
        this.edit = true;
        return this;
    }

    /** Whether this key may delete rows, where the document lets keys delete them. */
    public Grant editDelete(boolean allowed) {
        this.editDelete = allowed;
        this.edit = true;
        return this;
    }

    Map<String, Object> members(SecretSet secrets) {
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("key", secrets.name(key));
        // Least privilege: what a key opens is said, never assumed.
        if (rows == null && !allRows) {
            throw new JazminValidationException("A grant" + (label == null ? "" : " (" + label + ")")
                    + " does not say which rows its key opens: call rows(...) with the partitions, or allRows()");
        }
        if (columns == null && !allColumns) {
            throw new JazminValidationException("A grant" + (label == null ? "" : " (" + label + ")")
                    + " does not say which columns its key opens: call columns(...) with the column groups, or allColumns()");
        }
        members.put("rows", allRows ? "*" : rows);
        members.put("columns", allColumns ? "*" : columns);
        if (allFiles) {
            members.put("files", "*");
        } else if (files != null) {
            members.put("files", files);
        }
        if (label != null) {
            members.put("label", label);
        }
        if (expires != null) {
            members.put("expires", expires.toEpochMilli());
        }
        if (unlockToken.given()) {
            members.put("unlockToken", secrets.name(unlockToken));
        }
        if (edit) {
            Map<String, Object> limit = new LinkedHashMap<>();
            if (editColumns != null) {
                limit.put("columns", editColumns);
            }
            if (editAdd != null) {
                limit.put("add", editAdd);
            }
            if (editDelete != null) {
                limit.put("delete", editDelete);
            }
            members.put("edit", limit);
        }
        return members;
    }

    static List<Object> all(List<Grant> grants, SecretSet secrets) {
        List<Object> out = new java.util.ArrayList<>();
        for (Grant grant : grants) {
            out.add(grant.members(secrets));
        }
        return out;
    }

    /** Says what the grant opens, and never its key or its token. */
    @Override
    public String toString() {
        return "Grant[label=" + label + ", rows=" + (allRows ? "all" : rows) + ", columns=" + (allColumns ? "all" : columns) + ", expires=" + expires
                + ", online=" + unlockToken.given() + "]";
    }
}
