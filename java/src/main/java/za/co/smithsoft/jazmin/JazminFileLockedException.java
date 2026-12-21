package za.co.smithsoft.jazmin;

/** The stored file is behind a lock that has not been opened. */
public class JazminFileLockedException extends JazminKeyException {
    private static final long serialVersionUID = 1L;

    public JazminFileLockedException(String message) {
        super(message);
    }
}
