package za.co.smithsoft.jazmin;

/**
 * An index of a table.
 *
 * @param column the column it is on
 * @param kind "sorted", "trigram" or another kind the file names
 */
public record Index(String column, String kind) {
}
