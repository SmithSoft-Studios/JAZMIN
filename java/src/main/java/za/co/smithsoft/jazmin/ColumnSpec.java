package za.co.smithsoft.jazmin;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

/**
 * A column of a table that is written: its name and type, and what else it is given.
 *
 * <pre>{@code
 * ColumnSpec.of("id", "int").nullable(false).index("sorted");
 * ColumnSpec.of("tags", "list").item(ColumnSpec.of(null, "string"));
 * ColumnSpec.of("who", "object").fields(ColumnSpec.of("name", "string"), ColumnSpec.of("age", "int"));
 * }</pre>
 *
 * <p>The types are bool, int, float, decimal, string, datetime, binary, json, list and object.
 */
public final class ColumnSpec {
    private final String name;
    private final String type;
    private Boolean nullable;
    private String description;
    private Map<String, Object> attributes;
    private ColumnSpec item;
    private List<ColumnSpec> fields;
    private List<String> index;
    private Mask mask;

    private ColumnSpec(String name, String type) {
        this.name = name;
        this.type = Objects.requireNonNull(type, "type");
    }

    /** A column with this name and type. A list's item has no name: give null. */
    public static ColumnSpec of(String name, String type) {
        return new ColumnSpec(name, type);
    }

    /** A column as a file describes it ({@link Table#columns()}): to write a table like one that was read. */
    public static ColumnSpec from(Column column) {
        ColumnSpec spec = new ColumnSpec(column.name(), column.type()).nullable(column.nullable());
        spec.description = column.description();
        if (!column.attributes().isEmpty()) {
            spec.attributes = column.attributes();
        }
        if (column.item() != null) {
            spec.item = from(column.item());
        }
        if (!column.fields().isEmpty() || column.type().equals("object")) {
            spec.fields = column.fields().stream().map(ColumnSpec::from).toList();
        }
        return spec;
    }

    /** A column from the C library's JSON, or a case's. */
    static ColumnSpec from(Map<String, Object> m) {
        ColumnSpec spec = new ColumnSpec(Json.text(m.get("name")), Json.text(m.get("type")));
        if (m.get("nullable") != null) {
            spec.nullable = Json.flag(m.get("nullable"));
        }
        spec.description = Json.text(m.get("description"));
        if (m.get("attributes") != null) {
            spec.attributes = Json.object(m.get("attributes"));
        }
        if (m.get("item") != null) {
            spec.item = from(Json.object(m.get("item")));
        }
        if (m.get("fields") != null) {
            spec.fields = Json.list(m.get("fields")).stream().map(field -> from(Json.object(field))).toList();
        }
        if (m.get("index") != null) {
            spec.index = Json.texts(m.get("index"));
        }
        return spec;
    }

    public String name() {
        return name;
    }

    public String type() {
        return type;
    }

    /** Whether a value may be missing. */
    public ColumnSpec nullable(boolean nullable) {
        this.nullable = nullable;
        return this;
    }

    public ColumnSpec description(String description) {
        this.description = description;
        return this;
    }

    /** Attributes of the caller's own, kept with the column: values that JSON has. */
    public ColumnSpec attributes(Map<String, Object> attributes) {
        this.attributes = attributes;
        return this;
    }

    /** What a list holds. */
    public ColumnSpec item(ColumnSpec item) {
        this.item = item;
        return this;
    }

    /** The fields of an object. */
    public ColumnSpec fields(ColumnSpec... fields) {
        this.fields = List.of(fields);
        return this;
    }

    /** The indexes the column gets: "sorted", "trigram". */
    public ColumnSpec index(String... kinds) {
        this.index = List.of(kinds);
        return this;
    }

    /** Hides the column's values until a lock is opened. */
    public ColumnSpec mask(Mask mask) {
        this.mask = mask;
        return this;
    }

    Map<String, Object> members() {
        Map<String, Object> members = new LinkedHashMap<>();
        if (name != null) {
            members.put("name", name);
        }
        members.put("type", type);
        if (nullable != null) {
            members.put("nullable", nullable);
        }
        if (description != null) {
            members.put("description", description);
        }
        if (attributes != null) {
            members.put("attributes", attributes);
        }
        if (item != null) {
            members.put("item", item.members());
        }
        if (fields != null) {
            members.put("fields", all(fields));
        }
        if (index != null) {
            members.put("index", index);
        }
        if (mask != null) {
            members.put("mask", mask.members());
        }
        return members;
    }

    static List<Object> all(List<ColumnSpec> columns) {
        List<Object> out = new ArrayList<>();
        for (ColumnSpec column : columns) {
            out.add(column.members());
        }
        return out;
    }
}
