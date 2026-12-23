//! The core's messages name an option as the core has it (`remove_tables`). Through C the options have the JavaScript
//! library's names (`removeTables`), and a message that refuses one names it as the caller wrote it.

/// The core's names that its messages use, each with the name the option has in the JSON this interface takes.
const NAMES: [(&str, &str); 21] = [
    ("add_files", "addFiles"),
    ("add_shapes", "addShapes"),
    ("add_tables", "addTables"),
    ("chunk_bytes", "chunkBytes"),
    ("chunk_rows", "chunkRows"),
    ("column_groups", "columnGroups"),
    ("compact_indexes", "compactIndexes"),
    ("kdf_iterations", "kdfIterations"),
    ("key_columns", "keyColumns"),
    ("key_service", "keyService"),
    ("partition_by", "partitionBy"),
    ("remove_files", "removeFiles"),
    ("remove_locks", "removeLocks"),
    ("remove_shapes", "removeShapes"),
    ("remove_tables", "removeTables"),
    ("rename_tables", "renameTables"),
    ("rotate_key", "jazmin_rotate_key"),
    ("rotate_owner_key", "jazmin_rotate_owner_key"),
    ("set_where", "where"),
    ("sorted_by", "sortedBy"),
    ("unlock_token", "unlockToken"),
];

fn of_a_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// A message with the options named as this interface names them. What stands between quotes is a name from the file
/// or from the caller (a table, a column, a lock), and stays as it is.
pub(crate) fn as_given(message: String) -> String {
    if !message.contains('_') {
        return message;
    }
    let mut out = String::with_capacity(message.len());
    for (at, part) in message.split('\'').enumerate() {
        if at > 0 {
            out.push('\'');
        }
        if at % 2 == 1 {
            out.push_str(part);
            continue;
        }
        let bytes = part.as_bytes();
        let mut from = 0;
        while from < bytes.len() {
            // A run of the bytes of a name, or of the others: each ends where the other begins, on a character's edge.
            let named = of_a_name(bytes[from]);
            let len = bytes[from..].iter().take_while(|byte| of_a_name(**byte) == named).count();
            let word = &part[from..from + len];
            out.push_str(NAMES.iter().find(|(core, _)| named && *core == word).map_or(word, |(_, given)| given));
            from += len;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::as_given;

    #[test]
    fn options_are_named_as_given_and_names_between_quotes_stay() {
        for (core, given) in [
            (
                "remove_tables: the file has no table 'remove_tables'",
                "removeTables: the file has no table 'remove_tables'",
            ),
            (
                "tables[0]: upsert needs key_columns, the columns",
                "tables[0]: upsert needs keyColumns, the columns",
            ),
            ("remove the shape too (remove_shapes)", "remove the shape too (removeShapes)"),
            ("set and set_where go together", "set and where go together"),
            ("partition_by and column_groups need", "partitionBy and columnGroups need"),
            // Part of a longer word is not an option, and text with no option is as it was.
            ("not_sorted_by, sorted_by_x, résumé_sorted_by", "not_sorted_by, sorted_by_x, résumé_sorted_by"),
            ("Column 'a_b' — is of type string", "Column 'a_b' — is of type string"),
            ("", ""),
            ("sorted_by", "sortedBy"),
        ] {
            assert_eq!(as_given(core.to_owned()), given);
        }
    }
}
