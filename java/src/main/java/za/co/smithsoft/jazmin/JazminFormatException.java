package za.co.smithsoft.jazmin;

/** The file is not a JAZMIN file, or it was changed or damaged. */
public class JazminFormatException extends JazminException {
    private static final long serialVersionUID = 1L;

    public JazminFormatException(String message) {
        super(message);
    }
}
