package za.co.smithsoft.jazmin;

import java.math.BigDecimal;
import java.math.BigInteger;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * The little JSON this library needs: it reads what the C library says of a file, and writes the options it gives.
 * Values are plain Java: {@code Map<String, Object>} (in the order written), {@code List<Object>}, {@code String},
 * {@code Long} for a whole number that fits one, {@code BigInteger} for a larger one, {@code Double} for any other
 * number, {@code Boolean} and {@code null}. Maps and lists that are read cannot be changed.
 */
final class Json {
    private final String text;
    private int at;

    private Json(String text) {
        this.text = text;
    }

    /** Reads one JSON value: the whole text and nothing after it. */
    static Object parse(String text) {
        Json reader = new Json(text);
        reader.space();
        Object value = reader.value(0);
        reader.space();
        if (reader.at != text.length()) {
            throw reader.wrong("something follows the value");
        }
        return value;
    }

    /** The text, when it is one JSON value of the kind asked for ('{' an object, '[' a list, 0 any); else refused. */
    static String checked(String text, String what, char kind) {
        if (text == null) {
            throw new NullPointerException(what);
        }
        Object value;
        try {
            value = parse(text);
        } catch (IllegalArgumentException error) {
            throw new JazminValidationException(what + " is not JSON: " + error.getMessage());
        }
        if ((kind == '{' && !(value instanceof Map)) || (kind == '[' && !(value instanceof List))) {
            throw new JazminValidationException(what + " must be a JSON " + (kind == '{' ? "object" : "list"));
        }
        return text;
    }

    private IllegalArgumentException wrong(String why) {
        return new IllegalArgumentException(why + " at character " + at);
    }

    private void space() {
        while (at < text.length()) {
            char c = text.charAt(at);
            if (c != ' ' && c != '\t' && c != '\n' && c != '\r') {
                return;
            }
            at++;
        }
    }

    private Object value(int depth) {
        if (depth > 512) {
            throw wrong("nested too deep");
        }
        if (at >= text.length()) {
            throw wrong("the text ends early");
        }
        char c = text.charAt(at);
        switch (c) {
            case '{':
                return object(depth);
            case '[':
                return list(depth);
            case '"':
                return string();
            case 't':
                return word("true", Boolean.TRUE);
            case 'f':
                return word("false", Boolean.FALSE);
            case 'n':
                return word("null", null);
            default:
                if (c == '-' || (c >= '0' && c <= '9')) {
                    return number();
                }
                throw wrong("a value was expected");
        }
    }

    private Object word(String word, Object value) {
        if (!text.startsWith(word, at)) {
            throw wrong("a value was expected");
        }
        at += word.length();
        return value;
    }

    private Map<String, Object> object(int depth) {
        Map<String, Object> members = new LinkedHashMap<>();
        at++;
        space();
        if (at < text.length() && text.charAt(at) == '}') {
            at++;
            return Collections.unmodifiableMap(members);
        }
        while (true) {
            space();
            if (at >= text.length() || text.charAt(at) != '"') {
                throw wrong("a member's name was expected");
            }
            String name = string();
            space();
            expect(':');
            space();
            members.put(name, value(depth + 1));
            space();
            if (at < text.length() && text.charAt(at) == ',') {
                at++;
                continue;
            }
            expect('}');
            return Collections.unmodifiableMap(members);
        }
    }

    private List<Object> list(int depth) {
        List<Object> items = new ArrayList<>();
        at++;
        space();
        if (at < text.length() && text.charAt(at) == ']') {
            at++;
            return Collections.unmodifiableList(items);
        }
        while (true) {
            space();
            items.add(value(depth + 1));
            space();
            if (at < text.length() && text.charAt(at) == ',') {
                at++;
                continue;
            }
            expect(']');
            return Collections.unmodifiableList(items);
        }
    }

    private void expect(char c) {
        if (at >= text.length() || text.charAt(at) != c) {
            throw wrong("'" + c + "' was expected");
        }
        at++;
    }

    private String string() {
        at++;
        StringBuilder out = new StringBuilder();
        while (true) {
            if (at >= text.length()) {
                throw wrong("the text ends inside a string");
            }
            char c = text.charAt(at++);
            if (c == '"') {
                return out.toString();
            }
            if (c < 0x20) {
                throw wrong("a control character in a string");
            }
            if (c != '\\') {
                out.append(c);
                continue;
            }
            if (at >= text.length()) {
                throw wrong("the text ends inside a string");
            }
            char escaped = text.charAt(at++);
            switch (escaped) {
                case '"':
                case '\\':
                case '/':
                    out.append(escaped);
                    break;
                case 'b':
                    out.append('\b');
                    break;
                case 'f':
                    out.append('\f');
                    break;
                case 'n':
                    out.append('\n');
                    break;
                case 'r':
                    out.append('\r');
                    break;
                case 't':
                    out.append('\t');
                    break;
                case 'u':
                    if (at + 4 > text.length()) {
                        throw wrong("the text ends inside a string");
                    }
                    int code = 0;
                    for (int i = 0; i < 4; i++) {
                        int digit = Character.digit(text.charAt(at++), 16);
                        if (digit < 0) {
                            throw wrong("four hexadecimal digits were expected");
                        }
                        code = code * 16 + digit;
                    }
                    out.append((char) code);
                    break;
                default:
                    throw wrong("an escape that JSON does not have");
            }
        }
    }

    private Object number() {
        int start = at;
        boolean whole = true;
        if (text.charAt(at) == '-') {
            at++;
        }
        int digits = digits();
        if (digits == 0 || (digits > 1 && text.charAt(at - digits) == '0')) {
            throw wrong("a number was expected");
        }
        if (at < text.length() && text.charAt(at) == '.') {
            whole = false;
            at++;
            if (digits() == 0) {
                throw wrong("digits were expected after the point");
            }
        }
        if (at < text.length() && (text.charAt(at) == 'e' || text.charAt(at) == 'E')) {
            whole = false;
            at++;
            if (at < text.length() && (text.charAt(at) == '+' || text.charAt(at) == '-')) {
                at++;
            }
            if (digits() == 0) {
                throw wrong("digits were expected in the exponent");
            }
        }
        String number = text.substring(start, at);
        if (!whole) {
            return new BigDecimal(number).doubleValue();
        }
        if (number.length() <= 18) {
            return Long.parseLong(number);
        }
        BigInteger value = new BigInteger(number);
        return value.bitLength() < 64 ? (Object) value.longValue() : value;
    }

    private int digits() {
        int start = at;
        while (at < text.length() && text.charAt(at) >= '0' && text.charAt(at) <= '9') {
            at++;
        }
        return at - start;
    }

    /** A value as JSON text. Takes what {@link #parse} gives, and any other {@code Number}. */
    static String write(Object value) {
        StringBuilder out = new StringBuilder();
        write(out, value);
        return out.toString();
    }

    private static void write(StringBuilder out, Object value) {
        if (value == null || value instanceof Boolean || value instanceof Long || value instanceof Integer || value instanceof BigInteger || value instanceof Short
                || value instanceof Byte) {
            out.append(value);
        } else if (value instanceof BigDecimal decimal) {
            out.append(decimal.toPlainString());
        } else if (value instanceof Double || value instanceof Float) {
            double number = ((Number) value).doubleValue();
            if (Double.isNaN(number) || Double.isInfinite(number)) {
                throw new IllegalArgumentException("JSON has no " + number);
            }
            out.append(new BigDecimal(Double.toString(number)).toPlainString());
        } else if (value instanceof CharSequence) {
            quote(out, value.toString());
        } else if (value instanceof Map<?, ?> members) {
            out.append('{');
            String between = "";
            for (Map.Entry<?, ?> member : members.entrySet()) {
                out.append(between);
                quote(out, String.valueOf(member.getKey()));
                out.append(':');
                write(out, member.getValue());
                between = ",";
            }
            out.append('}');
        } else if (value instanceof Iterable<?> items) {
            out.append('[');
            String between = "";
            for (Object item : items) {
                out.append(between);
                write(out, item);
                between = ",";
            }
            out.append(']');
        } else if (value instanceof Raw raw) {
            out.append(raw.text);
        } else {
            throw new IllegalArgumentException("Not a JSON value: " + value.getClass().getName());
        }
    }

    /** JSON text that was checked already, written as it is. */
    record Raw(String text) {
    }

    private static void quote(StringBuilder out, String text) {
        out.append('"');
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            switch (c) {
                case '"':
                    out.append("\\\"");
                    break;
                case '\\':
                    out.append("\\\\");
                    break;
                case '\n':
                    out.append("\\n");
                    break;
                case '\r':
                    out.append("\\r");
                    break;
                case '\t':
                    out.append("\\t");
                    break;
                default:
                    if (c < 0x20) {
                        out.append(String.format("\\u%04x", (int) c));
                    } else {
                        out.append(c);
                    }
            }
        }
        out.append('"');
    }

    // What the records read from a member.

    @SuppressWarnings("unchecked")
    static Map<String, Object> object(Object value) {
        return value instanceof Map ? (Map<String, Object>) value : Map.of();
    }

    @SuppressWarnings("unchecked")
    static List<Object> list(Object value) {
        return value instanceof List ? (List<Object>) value : List.of();
    }

    static String text(Object value) {
        return value instanceof String ? (String) value : null;
    }

    static long whole(Object value) {
        return value instanceof Number ? ((Number) value).longValue() : 0;
    }

    static boolean flag(Object value) {
        return Boolean.TRUE.equals(value);
    }

    static List<String> texts(Object value) {
        List<String> out = new ArrayList<>();
        for (Object item : list(value)) {
            if (item instanceof String) {
                out.add((String) item);
            }
        }
        return Collections.unmodifiableList(out);
    }
}
