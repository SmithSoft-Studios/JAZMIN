package za.co.smithsoft.jazmin;

/** The access key has expired, or the clock is behind the time the file was written. */
public class JazminAccessExpiredException extends JazminKeyException {
    private static final long serialVersionUID = 1L;

    public JazminAccessExpiredException(String message) {
        super(message);
    }
}
