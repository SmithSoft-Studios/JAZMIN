package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.Map;

/** How an export shape is run: over which table and rows, and as JSON (the default) or XML. */
public final class ExportOptions {
    String table;
    private Filter filter;
    private boolean xml;
    private boolean pretty;
    private String root;

    public ExportOptions() {
    }

    /** The table whose rows the shape reads: the file's first, when not given. A saved shape reads its own. */
    public ExportOptions table(String table) {
        this.table = table;
        return this;
    }

    public ExportOptions filter(Filter filter) {
        this.filter = filter;
        return this;
    }

    /** The filter as JSON text: see {@link Filter}. */
    public ExportOptions filter(String json) {
        this.filter = json == null ? null : Filter.json(json);
        return this;
    }

    /** XML in place of JSON. */
    public ExportOptions xml() {
        this.xml = true;
        return this;
    }

    /** JSON over several lines. */
    public ExportOptions pretty(boolean pretty) {
        this.pretty = pretty;
        return this;
    }

    /** The name of the outermost XML element: "export", when not given. */
    public ExportOptions root(String root) {
        this.root = root;
        return this;
    }

    String json() {
        Map<String, Object> members = new LinkedHashMap<>();
        if (filter != null) {
            members.put("filter", new Json.Raw(filter.json));
        }
        if (xml) {
            members.put("format", "xml");
        } else if (pretty) {
            members.put("pretty", Boolean.TRUE);
        }
        if (root != null) {
            members.put("root", root);
        }
        return members.isEmpty() ? null : Json.write(members);
    }
}
