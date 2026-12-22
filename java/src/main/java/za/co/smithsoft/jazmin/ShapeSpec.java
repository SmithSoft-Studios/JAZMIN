package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

/** An export shape for the file to keep by name: readers export with it ({@link JazminReader#exportSaved}). */
public final class ShapeSpec {
    private final String name;
    private final String shape;
    private String description;
    private boolean isDefault;
    private String table;
    private List<String> groups;
    private boolean allGroups;

    private ShapeSpec(String name, String shape) {
        this.name = Objects.requireNonNull(name, "name");
        this.shape = Json.checked(shape, "A shape", '{');
    }

    /** A shape under a name. The shape is JSON text, as the user guide has it (section 21). */
    public static ShapeSpec of(String name, String shape) {
        return new ShapeSpec(name, shape);
    }

    /** A shape as a file gives it ({@link JazminReader#shapes()}). */
    public static ShapeSpec from(SavedShape saved) {
        ShapeSpec spec = new ShapeSpec(saved.name(), saved.shape());
        spec.description = saved.description();
        spec.isDefault = saved.isDefault();
        spec.table = saved.table();
        return spec;
    }

    public ShapeSpec description(String description) {
        this.description = description;
        return this;
    }

    /** The shape a viewer exports with when none is named. */
    public ShapeSpec makeDefault() {
        this.isDefault = true;
        return this;
    }

    /** The table whose rows the shape is of: the first, when not said. */
    public ShapeSpec table(String table) {
        this.table = table;
        return this;
    }

    /** The file groups whose keys see the shape. */
    public ShapeSpec groups(String... groups) {
        this.groups = List.of(groups);
        this.allGroups = false;
        return this;
    }

    /** Every key sees the shape. */
    public ShapeSpec allGroups() {
        this.groups = null;
        this.allGroups = true;
        return this;
    }

    Map<String, Object> members() {
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("name", name);
        members.put("shape", new Json.Raw(shape));
        if (description != null) {
            members.put("description", description);
        }
        if (isDefault) {
            members.put("default", Boolean.TRUE);
        }
        if (table != null) {
            members.put("table", table);
        }
        if (allGroups) {
            members.put("groups", "*");
        } else if (groups != null) {
            members.put("groups", groups);
        }
        return members;
    }

    static List<Object> all(List<ShapeSpec> shapes) {
        List<Object> out = new java.util.ArrayList<>();
        for (ShapeSpec shape : shapes) {
            out.add(shape.members());
        }
        return out;
    }
}
