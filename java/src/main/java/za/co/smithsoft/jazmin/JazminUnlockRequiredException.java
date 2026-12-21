package za.co.smithsoft.jazmin;

/** The access key is an online key: it opens the file only with an unlock token from the owner's key service. */
public class JazminUnlockRequiredException extends JazminKeyException {
    private static final long serialVersionUID = 1L;

    public JazminUnlockRequiredException(String message) {
        super(message);
    }
}
