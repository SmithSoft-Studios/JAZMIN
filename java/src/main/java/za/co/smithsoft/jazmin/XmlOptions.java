package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.Map;

/**
 * How XML (the canonical tabular shape, UTF-8) is read into a table: for {@link Jazmin#xmlColumns}. The XML is a root
 * element whose children are rows, each row's child elements the fields of a row
 * ({@code <jazmin><row><id>1</id><name>Ann</name></row></jazmin>}). The rows are given with {@link JazminWriter#xml},
 * which reads no options.
 *
 * <pre>{@code
 * XmlOptions text = new XmlOptions().inferTypes(false);
 * List<ColumnSpec> columns = Jazmin.xmlColumns(path, text);
 * }</pre>
 */
public final class XmlOptions {
    private Boolean inferTypes;

    public XmlOptions() {
    }

    /**
     * For {@link Jazmin#xmlColumns}: false keeps every column a string, so a value like {@code 0042} or {@code true}
     * is kept as its text. When not given, or true, a column whose every value is a whole number is an int, a decimal
     * a float, {@code true}/{@code false} a bool, and the rest a string. Change the columns before giving them to
     * {@link CreateOptions#columns} either way: a decimal, a datetime, an index.
     */
    public XmlOptions inferTypes(boolean inferTypes) {
        this.inferTypes = inferTypes;
        return this;
    }

    /** The options of jazmin_xml_columns; null when there are none. */
    String columnsJson() {
        if (inferTypes == null) {
            return null;
        }
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("inferTypes", inferTypes);
        return Json.write(members);
    }
}
