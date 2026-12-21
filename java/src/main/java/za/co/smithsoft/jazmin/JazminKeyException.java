package za.co.smithsoft.jazmin;

/** No key, the wrong key or password, or something this key was not granted. */
public class JazminKeyException extends JazminException {
    private static final long serialVersionUID = 1L;

    public JazminKeyException(String message) {
        super(message);
    }
}
