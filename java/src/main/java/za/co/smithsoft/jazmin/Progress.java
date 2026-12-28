package za.co.smithsoft.jazmin;

import java.util.OptionalLong;

/**
 * How far a long write has got, reported to a {@link ProgressListener} set with {@link JazminWriter#onProgress}: the
 * same {@code {stage, done, total}} the other libraries report (USER-GUIDE section 16).
 *
 * @param stage "sort" (rows put into a new sort order, only when the order changes), "write" (rows written into the new
 *        file, after each chunk) or "indexes" (a table's indexes, built at the end)
 * @param done the rows sorted or written so far, of all tables, or the table's indexes built so far
 * @param total the rows the stage will reach, or the table's indexes; empty when it is not known (a new file, and an
 *        append, do not know how many rows are to come, nor does an update that adds tables)
 */
public record Progress(String stage, long done, OptionalLong total) {
}
