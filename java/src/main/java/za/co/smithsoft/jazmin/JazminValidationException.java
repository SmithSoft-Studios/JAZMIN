package za.co.smithsoft.jazmin;

/** The request is wrong: an unknown table or column, a filter that is not one, a row number past the end. */
public class JazminValidationException extends JazminException {
    private static final long serialVersionUID = 1L;

    public JazminValidationException(String message) {
        super(message);
    }
}
