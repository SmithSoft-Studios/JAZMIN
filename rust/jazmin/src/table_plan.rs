//! The tables of a file after an update that adds, removes or renames some (spec 11.1), and what names them: saved
//! shapes, the document's settings, its pages, links and masked columns follow a rename, and a table they read is not
//! removed under them.

use std::collections::HashSet;

use crate::error::{Error, Result};
use crate::files::KeptFiles;
use crate::json::Json;
use crate::links::Link;
use crate::writer::{Package, SaveShape, WriteTable};

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

/// Each table of the file with its name afterwards, or `None` when it is removed.
pub(crate) struct TablePlan {
    tables: Vec<(String, Option<String>)>,
    changed: bool,
}

impl TablePlan {
    /// Checks that the tables named are there, and that those left and added have a name each of their own.
    pub(crate) fn new(existing: &[String], add: &[WriteTable], remove: &[String], rename: &[(String, String)]) -> Result<TablePlan> {
        let mut tables: Vec<(String, Option<String>)> = existing.iter().map(|name| (name.clone(), Some(name.clone()))).collect();
        for name in remove {
            let table = tables.iter_mut().find(|(known, _)| known == name);
            table.ok_or_else(|| invalid(format!("remove_tables: the file has no table '{name}'")))?.1 = None;
        }
        for (n, (from, to)) in rename.iter().enumerate() {
            let table = tables.iter_mut().find(|(known, _)| known == from);
            let table = table.ok_or_else(|| invalid(format!("rename_tables: the file has no table '{from}'")))?;
            if table.1.is_none() {
                return Err(invalid(format!("rename_tables: table '{from}' is being removed")));
            }
            if rename[..n].iter().any(|(other, _)| other == from) {
                return Err(invalid(format!("rename_tables: table '{from}' is given two names")));
            }
            if to.is_empty() {
                return Err(invalid(format!("rename_tables: '{from}' needs a non-empty new name")));
            }
            table.1 = Some(to.clone());
        }
        let plan = TablePlan {
            tables,
            changed: !remove.is_empty() || !rename.is_empty(),
        };
        if add.iter().any(|table| table.name.is_empty()) {
            return Err(invalid("add_tables: each table needs a name"));
        }
        let mut seen = HashSet::new();
        for name in plan.kept().chain(add.iter().map(|table| table.name.as_str())) {
            if name.is_empty() && !add.is_empty() {
                return Err(invalid("The file's table has no name: name it first (rename_tables, from '')"));
            }
            if !seen.insert(name) {
                return Err(invalid(format!("Table '{name}' would be in the file twice")));
            }
        }
        if seen.is_empty() {
            return Err(invalid("A file needs at least one table: add one, or keep one"));
        }
        Ok(plan)
    }

    /// The names afterwards of the tables the file keeps, in its order.
    fn kept(&self) -> impl Iterator<Item = &str> {
        self.tables.iter().filter_map(|(_, after)| after.as_deref())
    }

    /// The name afterwards of the table at this place in the file; `None` when it is removed.
    pub(crate) fn after(&self, at: usize) -> Option<&str> {
        self.tables[at].1.as_deref()
    }

    fn is_removed(&self, name: &str) -> bool {
        self.tables.iter().any(|(known, after)| known == name && after.is_none())
    }

    /// A table's name afterwards. One the file does not have, such as a table being added, keeps its own.
    fn renamed(&self, name: &str) -> String {
        let table = self.tables.iter().find(|(known, _)| known == name);
        table.and_then(|(_, after)| after.clone()).unwrap_or_else(|| name.to_owned())
    }

    /// The saved shapes that stay, and the pages that only a file group's directory tells of (spec 6.8).
    pub(crate) fn follow(&self, kept: &mut KeptFiles) -> Result<()> {
        if !self.changed {
            return Ok(());
        }
        for shape in &mut kept.shapes {
            self.follow_shape(shape)?;
        }
        for file in &mut kept.files {
            for page in file.groups.iter_mut().filter_map(|group| group.page.as_mut()) {
                self.follow_page(page, &format!("File '{}': page", file.path))?;
            }
        }
        Ok(())
    }

    fn follow_shape(&self, shape: &mut SaveShape) -> Result<()> {
        let mut table = shape.table.clone().unwrap_or_else(|| self.tables[0].0.clone());
        let refused = |table: &str| {
            invalid(format!(
                "Saved shape '{}' reads table '{table}', which is being removed: remove the shape too (remove_shapes)",
                shape.name
            ))
        };
        if self.is_removed(&table) {
            return Err(refused(&table));
        }
        table = self.renamed(&table);
        let mut json = shape.shape.clone();
        self.follow_links_in(&mut json).map_err(|table| refused(&table))?;
        (shape.table, shape.shape) = (Some(table), json);
        Ok(())
    }

    /// Each `$from` (a linked table) of a shape; a removed table it names is the error.
    fn follow_links_in(&self, json: &mut Json) -> std::result::Result<(), String> {
        match json {
            Json::Array(items) => items.iter_mut().try_for_each(|item| self.follow_links_in(item)),
            Json::Object(members) => members.iter_mut().try_for_each(|(name, value)| match value {
                Json::String(table) if name == "$from" => {
                    if self.is_removed(table) {
                        return Err(table.clone());
                    }
                    *table = self.renamed(table);
                    Ok(())
                }
                value => self.follow_links_in(value),
            }),
            _ => Ok(()),
        }
    }

    fn follow_page(&self, page: &mut Json, place: &str) -> Result<()> {
        let Json::Object(members) = page else { return Ok(()) };
        for (_, value) in members.iter_mut().filter(|(name, _)| name == "table") {
            if let Json::String(table) = value {
                if self.is_removed(table) {
                    return Err(invalid(format!("{place}.table '{table}' is being removed: change the page first")));
                }
                *table = self.renamed(table);
            }
        }
        Ok(())
    }

    /// The table the document's edits change, which is not removed under them.
    fn edited(&self, table: Option<&str>) -> Result<String> {
        // None named: the file's first, which may be another table afterwards.
        let table = table.unwrap_or(&self.tables[0].0);
        if self.is_removed(table) {
            return Err(invalid(format!(
                "The document's edits change table '{table}', which is being removed: change package.edit first"
            )));
        }
        Ok(self.renamed(table))
    }

    /// The document's settings as the file holds them.
    pub(crate) fn follow_settings(&self, settings: &mut Json) -> Result<()> {
        let Json::Object(members) = settings else { return Ok(()) };
        if !self.changed {
            return Ok(());
        }
        for (name, value) in members {
            match (name.as_str(), value) {
                ("edit", Json::Object(edit)) => {
                    let at = edit.iter().position(|(name, _)| name == "table");
                    let table = Json::String(self.edited(at.and_then(|at| edit[at].1.as_str()))?);
                    match at {
                        Some(at) => edit[at].1 = table,
                        None => edit.push(("table".into(), table)),
                    }
                }
                ("pages", Json::Array(pages)) => {
                    for (n, page) in pages.iter_mut().enumerate() {
                        self.follow_page(page, &format!("package.pages[{n}]"))?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Settings given: they may name a table as the file has it, or as it is afterwards.
    pub(crate) fn follow_package(&self, package: &mut Package) -> Result<()> {
        if !self.changed {
            return Ok(());
        }
        if let Some(edit) = &mut package.edit {
            edit.table = Some(self.edited(edit.table.as_deref())?);
        }
        for table in package.pages.iter_mut().filter_map(|page| page.table.as_mut()) {
            // A removed one is refused as a table the file does not have.
            *table = self.renamed(table);
        }
        Ok(())
    }

    /// The links the file declares (spec 6.6); `None` when they stay as they are.
    pub(crate) fn links(&self, links: Vec<Link>) -> Result<Option<Vec<Link>>> {
        if !self.changed || links.is_empty() {
            return Ok(None);
        }
        let mut links = links;
        for link in &mut links {
            for side in [&mut link.from, &mut link.to] {
                if self.is_removed(&side.table) {
                    return Err(invalid(format!(
                        "Link '{}' uses table '{}', which is being removed: change the links too (links)",
                        link.name, side.table
                    )));
                }
                side.table = self.renamed(&side.table);
            }
        }
        Ok(Some(links))
    }

    /// The masked columns of the tables that stay (spec 7.6.8), each with its table's place afterwards.
    pub(crate) fn masks(&self, masks: Vec<Json>) -> Vec<Json> {
        let place = |at: usize| {
            let table = self.tables.get(at)?;
            table.1.as_ref()?;
            Some(self.tables[..at].iter().filter(|(_, after)| after.is_some()).count())
        };
        let moved = |mut mask: Json| {
            let at = crate::writer::mask_table(&mask);
            // One that names no table of the file is left for the writer to refuse.
            let Some(at) = at.filter(|at| *at < self.tables.len()) else {
                return Some(mask);
            };
            let place = place(at)?;
            if let Json::Object(members) = &mut mask {
                for (_, value) in members.iter_mut().filter(|(name, _)| name == "table") {
                    *value = Json::Number(place.to_string());
                }
            }
            Some(mask)
        };
        masks.into_iter().filter_map(moved).collect()
    }
}
