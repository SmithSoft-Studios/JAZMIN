package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.Map;

/**
 * How JSON (spec 10.1, UTF-8) is read into a table: for {@link Jazmin#jsonColumns}. The JSON is an array of objects,
 * JSON Lines (one object a line), or a single object. The rows are given whole with {@link JazminWriter#json}, which
 * reads no options.
 *
 * <pre>{@code
 * JsonOptions dates = new JsonOptions().detectDates(true);
 * List<ColumnSpec> columns = Jazmin.jsonColumns(path, dates);
 * }</pre>
 */
public final class JsonOptions {
    private Boolean detectDates;

    public JsonOptions() {
    }

    /**
     * For {@link Jazmin#jsonColumns}: true reads a string that is an ISO 8601 datetime as a datetime column. When not
     * given, such a string is a string column. Change the columns before giving them to {@link CreateOptions#columns}
     * either way: a decimal, a datetime, an index.
     */
    public JsonOptions detectDates(boolean detectDates) {
        this.detectDates = detectDates;
        return this;
    }

    /** The options of jazmin_json_columns; null when there are none. */
    String columnsJson() {
        if (detectDates == null) {
            return null;
        }
        Map<String, Object> members = new LinkedHashMap<>();
        members.put("detectDates", detectDates);
        return Json.write(members);
    }
}
