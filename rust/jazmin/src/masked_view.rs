//! Each masked column of a table as one column (spec 7.6.8), as viewers show it and exports give it.

use crate::error::{Error, Result};
use crate::reader::{ArrowCursor, Query, Table};
use crate::value::{Column, Type, Value};

/// What a masked value shows when its column has no shown column.
const DOTS: &str = "••••";

/// Which unlocked masked columns give their values in a [`MaskedView`]. A column whose lock is not open gives what
/// its values show, whatever is asked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RevealMasked {
    /// Every one.
    #[default]
    All,
    /// None: every masked value is given as what it shows.
    Nothing,
    /// The columns named.
    Only(Vec<String>),
}

/// Where a column of the view gets a row's value from, as places in the row that was read.
#[derive(Debug, Clone)]
enum Place {
    /// A column that is not masked.
    Plain(usize),
    Masked {
        /// The unmasked column: a value there is the row's, and the row is not masked.
        unmasked: Option<(usize, Column)>,
        /// The masked column itself, read once its lock is open.
        own: Option<usize>,
        /// The column that holds what a masked value shows.
        shown: Option<usize>,
        revealed: bool,
    },
}

/// A table's rows with each masked column as one column (spec 7.6.8): [`Table::masked_view`]. A row's value in a
/// masked column is its unmasked value when it has one, else its value when the column's lock is open and the
/// column is revealed, else what it shows (its shown column, or `••••` when it has none). A column that may hold
/// what values show is text.
#[derive(Debug, Clone)]
pub struct MaskedView {
    columns: Vec<Column>,
    read: Vec<String>,
    /// For each column read, whether more than one place takes its value.
    shared: Vec<bool>,
    places: Vec<Place>,
}

impl Table {
    /// The table's rows with each masked column as one column (spec 7.6.8), as viewers show it and exports give
    /// it: `None` when the key was granted none of the table's masked columns. `select`: the columns of the view,
    /// by name, in this order (`None`: every column, a masked column where it was defined); the shown and unmasked
    /// columns are not columns of the view. `reveal`: which unlocked masked columns give their values. Read the
    /// rows with [`MaskedView::query`] and give each to [`MaskedView::row`]. A lock opened after the table was
    /// taken is not open here: take the table again.
    pub fn masked_view(&self, select: Option<&[String]>, reveal: &RevealMasked) -> Result<Option<MaskedView>> {
        MaskedView::of(self, select, reveal)
    }

    /// As [`Table::arrow_cursor`], with each masked column as one column (spec 7.6.8): the Arrow IPC stream of the
    /// rows [`Table::masked_view`] gives, read a piece at a time with [`Table::next_arrow`]. The query's `select`
    /// names columns of the view, in the order wanted; its filter names the columns as the file stores them.
    /// `reveal`: which unlocked masked columns give their values. A column that may hold what values show is text
    /// in the stream. A table of which the key was granted no masked column gives the stream of
    /// [`Table::arrow_cursor`].
    pub fn arrow_cursor_merged(&self, query: &Query, reveal: &RevealMasked) -> Result<ArrowCursor> {
        let view = self.masked_view(query.select.as_deref(), reveal)?;
        let cursor = match &view {
            Some(view) => self.cursor(&view.query(query))?,
            None => self.cursor(query)?,
        };
        Ok(ArrowCursor::of(cursor, view))
    }

    /// The rows a query selects as an Arrow IPC stream, in memory, with each masked column as one column: see
    /// [`Table::arrow_cursor_merged`].
    pub fn arrow_merged(&self, query: &Query, reveal: &RevealMasked) -> Result<Vec<u8>> {
        let mut cursor = self.arrow_cursor_merged(query, reveal)?;
        let mut out = Vec::new();
        while self.arrow_piece(&mut cursor, &mut out)? {}
        Ok(out)
    }
}

impl MaskedView {
    fn of(table: &Table, select: Option<&[String]>, reveal: &RevealMasked) -> Result<Option<MaskedView>> {
        let masks = table.masked()?;
        if masks.is_empty() {
            return Ok(None);
        }
        let stored = table.columns();
        let place = |name: &str| stored.iter().position(|column| column.name == name);
        let apart = |name: &str| {
            masks
                .iter()
                .any(|m| m.column == name || m.shown.as_deref() == Some(name) || m.unmasked.as_deref() == Some(name))
        };
        // A masked column gives its values when its lock is open (the table then has the column) and it is asked for.
        let asked = |name: &str| match reveal {
            RevealMasked::All => true,
            RevealMasked::Nothing => false,
            RevealMasked::Only(names) => names.iter().any(|given| given == name),
        };
        let merged = |m: &crate::locks::MaskedColumn| -> (Column, Place) {
            // The table has the column once its lock is open, and not before.
            let own = place(&m.column);
            let revealed = own.is_some() && asked(&m.column);
            let column = match own.filter(|_| revealed) {
                Some(own) => stored[own].clone(),
                None => Column {
                    name: m.column.clone(),
                    column_type: Type::String,
                    nullable: true,
                    description: None,
                    attributes: None,
                    item: None,
                    fields: Vec::new(),
                },
            };
            let unmasked = m.unmasked.as_deref().and_then(place).map(|at| (at, stored[at].clone()));
            let shown = m.shown.as_deref().and_then(place);
            let place = Place::Masked {
                unmasked,
                own,
                shown,
                revealed,
            };
            (column, place)
        };
        // Every column of the view, with its place among the table's columns for now.
        let mut all: Vec<(Column, Place)> = Vec::with_capacity(stored.len());
        for (at, column) in stored.iter().enumerate() {
            all.extend(masks.iter().filter(|m| m.at == at).map(merged));
            if !apart(&column.name) {
                all.push((column.clone(), Place::Plain(at)));
            }
        }
        all.extend(masks.iter().filter(|m| m.at >= stored.len()).map(merged));
        let chosen = match select {
            None => all,
            Some(names) => {
                let mut chosen = Vec::with_capacity(names.len());
                for name in names {
                    let found = all.iter().find(|(column, _)| &column.name == name);
                    chosen.push(found.cloned().ok_or_else(|| Error::Validation(format!("Unknown column '{name}'")))?);
                }
                crate::reader::select_once(names)?;
                chosen
            }
        };
        // The columns to read, each once (a select names a column once, spec 9.5), and each place as a place among
        // them. A column that two places need (what two masked columns show) is read once and copied for each.
        let mut read: Vec<usize> = Vec::new();
        let mut uses: Vec<usize> = Vec::new();
        let mut among = |at: usize| {
            let place = read.iter().position(|have| *have == at).unwrap_or_else(|| {
                read.push(at);
                uses.push(0);
                read.len() - 1
            });
            uses[place] += 1;
            place
        };
        let mut columns = Vec::with_capacity(chosen.len());
        let mut places = Vec::with_capacity(chosen.len());
        for (column, place) in chosen {
            columns.push(column);
            places.push(match place {
                Place::Plain(at) => Place::Plain(among(at)),
                Place::Masked {
                    unmasked,
                    own,
                    shown,
                    revealed,
                } => Place::Masked {
                    own: own.map(&mut among),
                    shown: shown.map(&mut among),
                    unmasked: unmasked.map(|(at, column)| (among(at), column)),
                    revealed,
                },
            });
        }
        Ok(Some(MaskedView {
            columns,
            read: read.into_iter().map(|at| stored[at].name.clone()).collect(),
            shared: uses.into_iter().map(|places| places > 1).collect(),
            places,
        }))
    }

    /// The columns of the view, in the order of a row's values.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The table's columns to read for the view: what a [`Query`]'s `select` is to be, for [`MaskedView::row`].
    pub fn select(&self) -> &[String] {
        &self.read
    }

    /// `query` as the view reads it: the same rows, with the columns the view needs.
    pub fn query(&self, query: &Query) -> Query {
        Query {
            select: Some(self.read.clone()),
            ..query.clone()
        }
    }

    /// A row read with [`MaskedView::select`], as a row of the view.
    pub fn row(&self, mut row: Vec<Value>) -> Vec<Value> {
        // A value is moved out of the row, or copied when another place takes it too.
        let mut take = |at: Option<usize>| match at.and_then(|at| row.get_mut(at).map(|value| (at, value))) {
            Some((at, value)) if self.shared.get(at) == Some(&true) => value.clone(),
            Some((_, value)) => std::mem::replace(value, Value::Null),
            None => Value::Null,
        };
        self.places
            .iter()
            .map(|place| match place {
                Place::Plain(at) => take(Some(*at)),
                Place::Masked {
                    unmasked,
                    own,
                    shown,
                    revealed,
                } => {
                    let open = take(unmasked.as_ref().map(|(at, _)| *at));
                    let value = take(*own);
                    match (open, *revealed) {
                        // A row that is not masked: its value, as text where the column is text.
                        (Value::Null, true) => value,
                        (open, true) => open,
                        (Value::Null, false) => match (own.is_some() && value == Value::Null, shown) {
                            // Unlocked: an empty value is empty.
                            (true, _) => Value::Null,
                            (false, Some(shown)) => take(Some(*shown)),
                            (false, None) => Value::String(DOTS.into()),
                        },
                        (open, false) => match unmasked {
                            Some((_, column)) => {
                                let mut text = String::new();
                                crate::csv::text(&mut text, column, &open);
                                Value::String(text)
                            }
                            None => open,
                        },
                    }
                }
            })
            .collect()
    }
}
