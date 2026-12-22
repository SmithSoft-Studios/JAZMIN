package za.co.smithsoft.jazmin;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;

/**
 * The keys, passwords and tokens of one call that have no parameter of their own: each gets a name of this library's
 * making, the options' JSON has the name, and the C library is given the secret under it. So no secret is in JSON.
 */
final class SecretSet {
    private final List<String> values = new ArrayList<>();

    /** The name the secret goes under. */
    String name(String secret) {
        Objects.requireNonNull(secret, "a key, a password or a token");
        values.add(secret);
        return "secret " + values.size();
    }

    /** A jazmin_secrets with them, or NULL when there are none. Give it to {@link #free} when the call is done. */
    MemorySegment make(Arena arena) throws IOException {
        if (values.isEmpty()) {
            return MemorySegment.NULL;
        }
        MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
        out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
        MemorySegment error = Native.errorPlace(arena);
        MemorySegment set;
        try {
            Native.check((int) Native.SECRETS_NEW.invokeExact(out, error), error);
            set = out.get(ValueLayout.ADDRESS, 0);
        } catch (IOException | RuntimeException failed) {
            throw failed;
        } catch (Throwable failed) {
            throw Native.unexpected(failed);
        }
        try {
            for (int i = 0; i < values.size(); i++) {
                MemorySegment value = Native.secret(arena, values.get(i));
                int status;
                try {
                    status = (int) Native.SECRETS_SET.invokeExact(set, Native.text(arena, "secret " + (i + 1)), value, error);
                } finally {
                    Native.wipe(value);
                }
                Native.check(status, error);
            }
            return set;
        } catch (IOException | RuntimeException failed) {
            free(set);
            throw failed;
        } catch (Throwable failed) {
            free(set);
            throw Native.unexpected(failed);
        }
    }

    static void free(MemorySegment set) {
        if (!set.equals(MemorySegment.NULL)) {
            try {
                Native.SECRETS_FREE.invokeExact(set);
            } catch (Throwable failed) {
                throw Native.unexpected(failed);
            }
        }
    }
}
