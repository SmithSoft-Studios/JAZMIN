package za.co.smithsoft.jazmin;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * How CSV text (RFC 4180, UTF-8) is read and written: for {@link Jazmin#csvColumns}, {@link JazminWriter#csv} and
 * {@link JazminReader#exportCsv}. One set of options may be given to all three: each takes what is its own.
 *
 * <pre>{@code
 * CsvOptions semicolons = new CsvOptions().delimiter(';');
 * List<ColumnSpec> columns = Jazmin.csvColumns(path, semicolons);
 * }</pre>
 */
public final class CsvOptions {
    private Character delimiter;
    private Boolean inferTypes;
    private String newline;
    private boolean asStored;
    private Object reveal;

    public CsvOptions() {
    }

    /** The character between the fields of a record: a comma, when not given. Not a quote or a line end. */
    public CsvOptions delimiter(char delimiter) {
        if (Character.isSurrogate(delimiter)) {
            throw new JazminValidationException("The CSV delimiter is one character, and this is half of one");
        }
        this.delimiter = delimiter;
        return this;
    }

    /**
     * For {@link Jazmin#csvColumns}: false makes every column a string, which keeps a value such as 0042 as it is.
     * When not given, a column is an int, a float or a bool when every value in it is one.
     */
    public CsvOptions inferTypes(boolean inferTypes) {
        this.inferTypes = inferTypes;
        return this;
    }

    /** For {@link JazminReader#exportCsv}: what ends each record, "\r\n" (when not given), "\n" or "\r". */
    public CsvOptions newline(String newline) {
        if (newline != null && !List.of("\r\n", "\n", "\r").contains(newline)) {
            throw new JazminValidationException("The line end of CSV is \"\\r\\n\", \"\\n\" or \"\\r\"");
        }
        this.newline = newline;
        return this;
    }

    /**
     * For {@link JazminReader#exportCsv}: masked columns as the file stores them, as {@link JazminReader#query}
     * gives them. When not given, a masked column is one column, as viewers show it.
     */
    public CsvOptions maskedAsStored() {
        this.asStored = true;
        return this;
    }

    /**
     * For {@link JazminReader#exportCsv}: false writes what a mask shows also when its lock is open. When not given,
     * a masked column whose lock is open is written with its values.
     */
    public CsvOptions revealMasked(boolean reveal) {
        this.reveal = reveal;
        return this;
    }

    /** For {@link JazminReader#exportCsv}: the masked columns to write with their values when their locks are open; the others with what their masks show. */
    public CsvOptions revealMasked(String... columns) {
        this.reveal = List.of(columns);
        return this;
    }

    private Map<String, Object> members() {
        Map<String, Object> members = new LinkedHashMap<>();
        if (delimiter != null) {
            members.put("delimiter", String.valueOf(delimiter));
        }
        return members;
    }

    /** The options of jazmin_csv_columns; null when there are none. */
    String columnsJson() {
        Map<String, Object> members = members();
        if (inferTypes != null) {
            members.put("inferTypes", inferTypes);
        }
        return members.isEmpty() ? null : Json.write(members);
    }

    /** The options of jazmin_writer_csv; null when there are none. */
    String writerJson() {
        Map<String, Object> members = members();
        return members.isEmpty() ? null : Json.write(members);
    }

    /** The options of jazmin_export_csv; null when there are none. */
    String exportJson() {
        Map<String, Object> members = members();
        if (newline != null) {
            members.put("newline", newline);
        }
        if (asStored && reveal != null) {
            throw new JazminValidationException("Masked columns are revealed as one column each, or given as they are stored: not both");
        }
        if (asStored) {
            members.put("masked", "raw");
        }
        if (reveal != null) {
            members.put("reveal", reveal);
        }
        return members.isEmpty() ? null : Json.write(members);
    }
}
