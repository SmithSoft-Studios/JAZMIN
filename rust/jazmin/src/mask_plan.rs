//! Masks an update gives a table's columns, changes or takes away (spec 7.6.8, "Changing masks"). The mask the file
//! has is folded back first: the columns made from it go, and the values of the rows it did not mask return to the
//! column. The writer then masks the column anew, as given. No key comes to read more than it did.

use std::collections::HashSet;

use crate::error::{Error, Result};
use crate::json::Json;
use crate::masks::{group_name, open_group_name, Mask};
use crate::reader::Table;
use crate::value::{Column, Value};
use crate::writer::{mask_table, ColumnGroup, Grant, Granted, WriteTable};

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

/// What the masks given and taken away do to one table's columns and rows.
#[derive(Default)]
pub(crate) struct MaskPlan {
    /// The places in the file of the columns made from the masks folded back, in order.
    gone: Vec<usize>,
    /// Columns masked in some rows only, each with the column of its other values: their places in the file.
    split: Vec<(usize, usize)>,
    /// The open groups of the masks folded back, which go from the grants.
    open_groups: Vec<String>,
}

impl MaskPlan {
    pub(crate) fn new(table: &Table, given: &[Mask], unmask: &[String]) -> Result<MaskPlan> {
        let mut plan = MaskPlan::default();
        if given.is_empty() && unmask.is_empty() {
            return Ok(plan);
        }
        if let Some(mask) = given.iter().find(|mask| unmask.contains(&mask.column)) {
            return Err(invalid(format!("masks: column '{}' is both masked and unmasked", mask.column)));
        }
        let columns = table.columns();
        let known: Vec<_> = table.named_mask_groups()?.collect();
        if let Some(name) = unmask.iter().find(|name| !known.iter().any(|(_, mask)| mask.column == **name)) {
            return Err(invalid(format!("unmask: column '{name}' is not masked")));
        }
        let place = |name: &str| {
            let at = columns.iter().position(|column| column.name == name);
            at.ok_or_else(|| Error::Format(format!("The masked columns name a column the table does not have: '{name}'")))
        };
        for (group, mask) in known.into_iter().filter(|(_, mask)| replaces(given, unmask, &mask.column)) {
            plan.open_groups.push(open_group_name(group));
            // Shown values that the owner fills are the owner's: their column stays.
            if let Some(shown) = mask.shown.as_ref().filter(|_| mask.made) {
                plan.gone.push(place(shown)?);
            }
            if let Some(open) = &mask.unmasked {
                plan.split.push((place(&mask.column)?, place(open)?));
                plan.gone.push(place(open)?);
            }
        }
        plan.gone.sort_unstable();
        Ok(plan)
    }

    /// The table's columns without those that go.
    pub(crate) fn columns(&self, columns: Vec<Column>) -> Vec<Column> {
        let kept = |at: &usize| !self.gone.contains(at);
        columns.into_iter().enumerate().filter(|(at, _)| kept(at)).map(|(_, column)| column).collect()
    }

    /// Where a column of the file is afterwards; `None` when it goes.
    pub(crate) fn after(&self, at: usize) -> Option<usize> {
        (!self.gone.contains(&at)).then(|| at - self.gone.iter().filter(|gone| **gone < at).count())
    }

    /// Whether the values of a column come from two: the file's own filters see only those of one.
    pub(crate) fn joins_values(&self) -> bool {
        !self.split.is_empty()
    }

    /// A row of the table as the file has it, with every value in its own column and without the columns that go.
    pub(crate) fn fold(&self, row: &mut Vec<Value>) {
        if self.gone.is_empty() {
            return;
        }
        for (column, open) in &self.split {
            let open = std::mem::replace(&mut row[*open], Value::Null);
            if matches!(row[*column], Value::Null) {
                row[*column] = open;
            }
        }
        let mut at = 0;
        row.retain(|_| {
            at += 1;
            !self.gone.contains(&(at - 1))
        });
    }
}

/// Whether the mask the file has on a column goes, for another or for none.
pub(crate) fn replaces(given: &[Mask], unmask: &[String], column: &str) -> bool {
    unmask.iter().any(|name| name == column) || given.iter().any(|mask| mask.column == column)
}

/// The column groups after masks change (spec 7.6.8), and what the grants that named the old ones name then.
#[derive(Default)]
pub(crate) struct Regrouping {
    /// The groups columns masked now were in, each with the masked group of the column.
    moves: Vec<(String, String)>,
    /// The groups of the tables whose masks change, as the file has them.
    before: HashSet<String>,
    /// The open groups of the masks folded back: keys may have them by the mask only, so they go from every grant, also
    /// when another table has a group of that name (which files of earlier releases can have).
    open: HashSet<String>,
}

impl Regrouping {
    /// Takes the columns that go, and those masked now, out of a table's `groups`; an emptied one goes. `columns`: the
    /// table's columns afterwards. The writer makes the groups of the masks given. A column unmasked stays in its
    /// group, which is an ordinary one then.
    pub(crate) fn table(&mut self, groups: &mut Vec<ColumnGroup>, columns: &[Column], given: &[Mask], plan: &MaskPlan) {
        self.open.extend(plan.open_groups.iter().cloned());
        self.before.extend(groups.iter().map(|group| group.name.clone()));
        for mask in given {
            let from = groups.iter().find(|group| group.columns.contains(&mask.column));
            let from = from.map_or_else(|| "*".to_owned(), |group| group.name.clone());
            self.moves.push((from, group_name(&mask.column)));
        }
        for group in groups.iter_mut() {
            let stays = |name: &String| columns.iter().any(|column| column.name == *name) && !given.iter().any(|mask| mask.column == *name);
            group.columns.retain(stays);
        }
        groups.retain(|group| !group.columns.is_empty());
    }

    /// Every grant that had the group of a column masked now gets the column, masked; groups that are gone are no
    /// longer named. `tables`: those of the new version.
    pub(crate) fn grants(&self, grants: &mut [Grant], tables: &[WriteTable]) {
        let groups = tables.iter().flat_map(|table| &table.column_groups).map(|group| group.name.as_str());
        let after: HashSet<&str> = groups.chain(self.moves.iter().map(|(_, to)| to.as_str())).collect();
        for grant in grants {
            let Granted::Named(names) = &mut grant.columns else { continue };
            let had = names.clone();
            for (from, to) in &self.moves {
                if had.contains(from) && !names.contains(to) {
                    names.push(to.clone());
                }
            }
            names.retain(|name| !self.open.contains(name) && (!self.before.contains(name) || after.contains(name.as_str())));
        }
    }
}

/// Refuses a mask whose column groups have other columns, of any table (spec 7.6.8): keys would be given those columns
/// with the mask, or they would be locked with it. `tables`: those to write, before the masks' groups are added; the
/// first `from_file` of them are the file's, with the masks in `kept` (as the owner directory lists them). What a file
/// has already stays, so that files of earlier releases can still be changed.
pub(crate) fn check_groups(tables: &[WriteTable], kept: &[Json], from_file: usize) -> Result<()> {
    struct Needs<'a> {
        column: &'a str,
        table: usize,
        names: [String; 2],
        given: bool,
    }
    let needs = |column, table, group: String, given| Needs {
        column,
        table,
        names: [open_group_name(&group), group],
        given,
    };
    let text = |mask: &'_ Json, name| mask.get(name).and_then(Json::as_str).map(str::to_owned);
    let mut all: Vec<Needs> = Vec::new();
    for (at, table) in tables.iter().enumerate() {
        all.extend(table.masks.iter().map(|mask| needs(&mask.column, at, group_name(&mask.column), true)));
    }
    // One that is malformed is refused where the kept masks are read.
    for mask in kept {
        if let (Some(at), Some(group), Some(column)) = (mask_table(mask), text(mask, "group"), mask.get("column").and_then(Json::as_str)) {
            all.push(needs(column, at, group, false));
        }
    }
    for mask in &all {
        let refused = |name: &str, table: usize| {
            let table = match tables.get(table) {
                Some(table) if !table.name.is_empty() => format!(", in table '{}'", table.name),
                _ => String::new(),
            };
            Err(invalid(format!(
                "Column '{}': mask: the column group '{name}' that it needs has other columns{table}: give that group another name",
                mask.column
            )))
        };
        // Beside a mask the file has, only what is new.
        let from = if mask.given { 0 } else { from_file };
        for (at, table) in tables.iter().enumerate().skip(from) {
            if let Some(taken) = table.column_groups.iter().find(|group| mask.names.contains(&group.name)) {
                return refused(&taken.name, at);
            }
        }
        // Another mask's groups: a column 'a.open' would have the group of what 'a' shows. One group for two columns of
        // one name is refused with the masks themselves.
        let others = all.iter().filter(|other| mask.given && other.names != mask.names);
        for other in others {
            if let Some(shared) = mask.names.iter().find(|name| other.names.contains(name)) {
                return refused(shared, other.table);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Columns that go may stand between others, in a file of another writer: the places after them move up.
    #[test]
    fn columns_after_those_that_go_move_up() {
        let plan = MaskPlan {
            gone: vec![1, 3],
            split: vec![(2, 3)],
            ..MaskPlan::default()
        };
        assert_eq!([0, 1, 2, 3, 4].map(|at| plan.after(at)), [Some(0), None, Some(1), None, Some(2)]);
        for (masked, open, kept) in [(0, 7, 7), (7, 0, 7), (7, 8, 7), (0, 0, 0)] {
            let value = |n: i64| if n == 0 { Value::Null } else { Value::Int(n) };
            let mut row = [1, 2, masked, open, 5].map(value).to_vec();
            plan.fold(&mut row);
            assert_eq!(row, [value(1), value(kept), value(5)]);
        }
    }
}
