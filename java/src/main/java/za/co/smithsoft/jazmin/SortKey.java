package za.co.smithsoft.jazmin;

/**
 * One key of a table's order.
 *
 * @param column the column the rows are ordered by
 * @param nocase whether text is compared ignoring case and accents
 * @param natural whether numbers inside text are compared by value
 */
public record SortKey(String column, boolean nocase, boolean natural) {
}
