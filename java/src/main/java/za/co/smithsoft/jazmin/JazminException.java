package za.co.smithsoft.jazmin;

/**
 * What JAZMIN refuses or cannot do. Each kind of refusal has a class of its own under this one. A file that cannot be
 * read from storage is Java's own {@link java.io.IOException}, not one of these.
 */
public class JazminException extends RuntimeException {
    private static final long serialVersionUID = 1L;

    public JazminException(String message) {
        super(message);
    }
}
