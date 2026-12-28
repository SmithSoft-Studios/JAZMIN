package za.co.smithsoft.jazmin;

import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

/**
 * A key, password or token on its way to the C library, held either as a {@link String} or as a {@code char[]}.
 *
 * <p>A {@code char[]} is the wipeable form: it is encoded to UTF-8 for C through a {@link CharBuffer}, so the secret
 * never becomes a {@code String} (which is immutable and lingers on the heap until garbage collection), and the
 * intermediate bytes are zeroed at once. The {@code char[]} itself is owned by this {@code Secret}: the overload that
 * took it zeroes it with {@link #wipe()} once the native call is done. A {@code String} cannot be wiped. A null of
 * either kind is "no secret" ({@link #NONE}).
 */
final class Secret {
    /** No secret: a NULL pointer for C, nothing to wipe. */
    static final Secret NONE = new Secret(null, null);

    private final String text;   // immutable; cannot be wiped
    private final char[] chars;  // owned; wiped by wipe()

    private Secret(String text, char[] chars) {
        this.text = text;
        this.chars = chars;
    }

    /** A secret given as text, or {@link #NONE} for null. The text cannot be wiped. */
    static Secret of(String text) {
        return text == null ? NONE : new Secret(text, null);
    }

    /** A secret given as a {@code char[]}, or {@link #NONE} for null. The array is consumed: {@link #wipe()} zeroes it. */
    static Secret of(char[] chars) {
        return chars == null ? NONE : new Secret(null, chars);
    }

    /** Whether a secret was given, true, or not, false (the null forms and {@link #NONE}). */
    boolean given() {
        return text != null || chars != null;
    }

    /**
     * The secret as a zero-ended UTF-8 string in the arena, or NULL when none was given. A {@code char[]} is encoded
     * through a {@link CharBuffer} and the intermediate bytes are zeroed at once, so the secret is never copied into a
     * {@code String} or left in a stray array. Wipe the returned segment with {@link Native#wipe} when the call is
     * done, and this {@code Secret}'s own {@code char[]} with {@link #wipe()}.
     */
    MemorySegment toNative(Arena arena) {
        if (chars == null) {
            return Native.text(arena, text);
        }
        ByteBuffer utf8 = StandardCharsets.UTF_8.encode(CharBuffer.wrap(chars));
        try {
            int length = utf8.remaining();
            MemorySegment segment = arena.allocate((long) length + 1);
            MemorySegment.copy(utf8.array(), utf8.arrayOffset() + utf8.position(), segment, ValueLayout.JAVA_BYTE, 0, length);
            segment.set(ValueLayout.JAVA_BYTE, length, (byte) 0);
            return segment;
        } finally {
            Arrays.fill(utf8.array(), (byte) 0); // the intermediate UTF-8 bytes, now in the arena
        }
    }

    /** Zeroes the {@code char[]} this holds, if the {@code char[]} form was used. A {@code String} cannot be wiped. Safe to call more than once. */
    void wipe() {
        if (chars != null) {
            Arrays.fill(chars, '\0');
        }
    }

    /** "given" or "none": never the secret itself, for the toString of the options. */
    @Override
    public String toString() {
        return given() ? "given" : "none";
    }
}
