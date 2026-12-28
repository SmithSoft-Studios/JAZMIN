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
    private final List<Secret> values = new ArrayList<>();

    /** The name a text secret goes under. */
    String name(String secret) {
        return name(Secret.of(Objects.requireNonNull(secret, "a key, a password or a token")));
    }

    /** The name a secret goes under; a {@code char[]} secret is consumed and zeroed by {@link #make}. */
    String name(Secret secret) {
        if (!secret.given()) {
            throw new NullPointerException("a key, a password or a token");
        }
        values.add(secret);
        return "secret " + values.size();
    }

    /** A jazmin_secrets with them, or NULL when there are none. Give it to {@link #free} when the call is done. */
    MemorySegment make(Arena arena) throws IOException {
        if (values.isEmpty()) {
            return MemorySegment.NULL;
        }
        MemorySegment error = Native.errorPlace(arena);
        MemorySegment set = empty(arena);
        try {
            for (int i = 0; i < values.size(); i++) {
                Secret secret = values.get(i);
                MemorySegment value = secret.toNative(arena);
                int status;
                try {
                    status = (int) Native.SECRETS_SET.invokeExact(set, Native.text(arena, "secret " + (i + 1)), value, error);
                } finally {
                    Native.wipe(value);
                    secret.wipe();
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

    /** A jazmin_secrets with nothing in it, for the secrets a call makes. Give it to {@link #free} when they are read. */
    static MemorySegment empty(Arena arena) throws IOException {
        MemorySegment out = arena.allocate(ValueLayout.ADDRESS);
        out.set(ValueLayout.ADDRESS, 0, MemorySegment.NULL);
        MemorySegment error = Native.errorPlace(arena);
        try {
            Native.check((int) Native.SECRETS_NEW.invokeExact(out, error), error);
            return out.get(ValueLayout.ADDRESS, 0);
        } catch (IOException | RuntimeException failed) {
            throw failed;
        } catch (Throwable failed) {
            throw Native.unexpected(failed);
        }
    }

    /** A secret that a call put in a set, by the name the call's answer gives; null for no name. */
    static String made(Arena arena, MemorySegment set, Object name) throws IOException {
        if (name == null) {
            return null;
        }
        MemorySegment out = Native.bufferPlace(arena);
        MemorySegment error = Native.errorPlace(arena);
        int status;
        try {
            status = (int) Native.Keys.SECRETS_GET.invokeExact(set, Native.text(arena, Json.text(name)), out, error);
        } catch (Throwable failed) {
            throw Native.unexpected(failed);
        }
        Native.check(status, error);
        return Native.takenText(out);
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
