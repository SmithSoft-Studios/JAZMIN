package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Objects;

/**
 * A column's mask: its values are hidden until the lock is opened, and what is shown meanwhile.
 *
 * <pre>{@code
 * ColumnSpec.of("card", "string").mask(Mask.lock("cards").showLast(4));
 * }</pre>
 */
public final class Mask {
    private final String lock;
    private boolean none;
    private Integer first;
    private Integer last;
    private boolean keepFormat;
    private String column;
    private Filter rows;

    private Mask(String lock) {
        this.lock = Objects.requireNonNull(lock, "lock");
    }

    /** A mask that the lock with this id opens: one of the file's locks. */
    public static Mask lock(String id) {
        return new Mask(id);
    }

    /** Shows nothing of a masked value. */
    public Mask showNone() {
        this.none = true;
        return this;
    }

    /** Shows the last characters of a value. */
    public Mask showLast(int characters) {
        this.last = characters;
        return this;
    }

    /** Shows the first characters of a value; with {@link #showLast} also the last. */
    public Mask showFirst(int characters) {
        this.first = characters;
        return this;
    }

    /** Keeps a value's form (its spaces and dashes) and shows its last characters: four, or what {@link #showLast} says. */
    public Mask keepFormat() {
        this.keepFormat = true;
        return this;
    }

    /** Shows what another column holds: the owner gives the shown values in it. */
    public Mask showColumn(String name) {
        this.column = Objects.requireNonNull(name, "name");
        return this;
    }

    /** Masks only the rows this filter selects. */
    public Mask rows(Filter filter) {
        this.rows = filter;
        return this;
    }

    Map<String, Object> members() {
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("lock", lock);
        Map<String, Object> show = new LinkedHashMap<>();
        if (column != null) {
            show.put("column", column);
        }
        if (keepFormat) {
            show.put("keepFormat", Boolean.TRUE);
        }
        if (first != null) {
            show.put("first", first);
        }
        if (last != null) {
            show.put("last", last);
        }
        if (!show.isEmpty()) {
            members.put("show", show);
        } else if (none) {
            members.put("show", "none");
        }
        if (rows != null) {
            members.put("rows", new Json.Raw(rows.json));
        }
        return members;
    }
}
