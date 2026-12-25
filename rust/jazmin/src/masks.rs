//! Masked columns as a writer makes them (spec 7.6.8): the masked column in a column group of its own, which keys
//! open with a lock (6.8.1); the column of what a masked value shows, made by a rule; and the column of the values
//! of the rows that are not masked. What a value shows is made as the JavaScript and .NET libraries make it.

use crate::filter::Filter;
use crate::{Column, Error, Json, Result, Type, Value};
use std::borrow::Cow;

/// What a masked value shows to a key that has not opened its lock (spec 7.6.8), in a column of its own beside the
/// masked one (`<column>_shown`, text). Counts are of characters (code points), 0 to 64.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MaskShow {
    /// Nothing: viewers show `••••`.
    #[default]
    None,
    /// The last characters: `••••4821`. A value no longer than that shows `••••` alone.
    Last(u32),
    /// The first and the last characters: `P••••th`.
    FirstLast { first: u32, last: u32 },
    /// The value's form, with the last letters and digits kept and every other letter and digit masked:
    /// `••••-••••-••••-4821`. An email address keeps its first character and its domain: `t••••@example.com`.
    KeepFormat { last: u32 },
    /// The values of another column of the table, which the owner fills: no column is made.
    Column(String),
}

/// A column of a shared file shown masked until a lock opens it (spec 7.6.8), for [`Access::masks`] and
/// [`WriteTable::masks`].
///
/// [`Access::masks`]: crate::Access::masks
/// [`WriteTable::masks`]: crate::WriteTable::masks
#[derive(Debug, Clone, Default)]
pub struct Mask {
    /// The column masked: a `string`, `int`, `float`, `decimal`, `datetime` or `bool` column of the table,
    /// not its partition column or one it is sorted by. It goes into a column group of its own, `mask.<column>`,
    /// which grants name to give it (masked) to their keys.
    pub column: String,
    /// The id of the lock (one of [`WriteOptions::locks`](crate::WriteOptions::locks)) that opens it.
    pub lock: String,
    /// What a masked value shows.
    pub show: MaskShow,
    /// The rows that are masked, as a filter (spec 9) on the table's columns. `None`: every row. With a filter, the
    /// values of the other rows go to a column of their own, `<column>_unmasked`, which keys granted the column
    /// read without opening the lock.
    pub rows: Option<Json>,
}

impl Mask {
    /// The column masked under this lock, showing nothing, in every row.
    pub fn new(column: &str, lock: &str) -> Mask {
        Mask {
            column: column.to_owned(),
            lock: lock.to_owned(),
            ..Mask::default()
        }
    }
}

/// A mask as the writer keeps it: checked, with the places of its columns in the table.
pub(crate) struct TableMask {
    pub column: String,
    pub at: usize,
    pub type_name: &'static str,
    pub group: String,
    pub lock: String,
    pub show: MaskShow,
    /// The column of what masked values show, and whether the writer makes its values.
    pub shown: Option<(String, usize)>,
    pub made: bool,
    pub unmasked: Option<(String, usize)>,
    pub rows: Option<(Json, Filter)>,
}

/// A table's masks: the number of columns its rows come with (the masked columns' added ones not among them).
#[derive(Default)]
pub(crate) struct Masking {
    pub given: usize,
    /// The table's columns, those the masks add among them.
    pub all: usize,
    pub masks: Vec<TableMask>,
}

const DOTS: &str = "••••";

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

fn group_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

fn hashed(text: &str) -> String {
    crate::files::hex(&crate::crypto::sha256(&[text.as_bytes()]))[..16].to_owned()
}

/// A masked column's group: `mask.` and its name, or a name made from it when that isn't a valid group name.
pub(crate) fn group_name(column: &str) -> String {
    let plain = format!("mask.{column}");
    if group_name_ok(&plain) {
        plain
    } else {
        format!("mask.{}", hashed(column))
    }
}

/// The group of a masked column's shown and unmasked columns, granted with it: `<group>.open`, or a name made from
/// it when that isn't a valid group name.
pub(crate) fn open_group_name(group: &str) -> String {
    let plain = format!("{group}.open");
    if group_name_ok(&plain) {
        plain
    } else {
        format!("mask.{}.open", hashed(group))
    }
}

/// Checks a table's masks and adds what they need to it: the shown and unmasked columns (at its end, in the order of
/// the masked columns) and the column groups. `locks`: the ids of the file's locks.
pub(crate) fn table_masks(columns: &mut Vec<Column>, groups: &mut Vec<crate::ColumnGroup>, given: &[Mask], locks: &[&str]) -> Result<Masking> {
    let count = columns.len();
    let mut order: Vec<(usize, &Mask)> = Vec::with_capacity(given.len());
    for mask in given {
        let place = format!("Column '{}': mask", mask.column);
        let at = columns
            .iter()
            .position(|column| column.name == mask.column)
            .ok_or_else(|| invalid(format!("{place}: no column '{}'", mask.column)))?;
        if order.iter().any(|(other, _)| *other == at) {
            return Err(invalid(format!("Column '{}' is masked twice", mask.column)));
        }
        order.push((at, mask));
    }
    // In the order of the columns, as the other libraries take masks: the columns they add come in that order.
    order.sort_by_key(|(at, _)| *at);
    let mut masks = Vec::with_capacity(order.len());
    for (at, mask) in order {
        let place = format!("Column '{}': mask", mask.column);
        let column_type = columns[at].column_type;
        if !matches!(
            column_type,
            Type::String | Type::Int | Type::Float | Type::Decimal | Type::DateTime | Type::Bool
        ) {
            return Err(invalid(format!("{place}: a {} column can't be masked", column_type.name())));
        }
        if mask.lock.is_empty() {
            return Err(invalid(format!("{place} needs the lock that opens it (one of locks)")));
        }
        if !locks.contains(&mask.lock.as_str()) {
            let known = if locks.is_empty() {
                "no locks given".to_owned()
            } else {
                format!("locks: {}", locks.join(", "))
            };
            return Err(invalid(format!("{place}: no lock '{}' ({known})", mask.lock)));
        }
        let count_ok = |n: u32, name: &str| {
            if n > 64 {
                Err(invalid(format!("{place}: show.{name} must be a whole number from 0 to 64")))
            } else {
                Ok(())
            }
        };
        match &mask.show {
            MaskShow::Last(last) | MaskShow::KeepFormat { last } => count_ok(*last, "last")?,
            MaskShow::FirstLast { first, last } => {
                count_ok(*first, "first")?;
                count_ok(*last, "last")?;
            }
            MaskShow::None | MaskShow::Column(_) => {}
        }
        let has = |columns: &[Column], name: &str| columns.iter().any(|column| column.name == name);
        let (shown, made) = match &mask.show {
            MaskShow::None => (None, false),
            MaskShow::Column(name) => {
                if !has(columns, name) {
                    return Err(invalid(format!("{place}: show.column '{name}' is not a column")));
                }
                (Some(name.clone()), false)
            }
            _ => {
                let name = format!("{}_shown", mask.column);
                if has(columns, &name) {
                    return Err(invalid(format!(
                        "{place}: a column '{name}' is there already; name the column the shown values are made in with MaskShow::Column, or rename it"
                    )));
                }
                columns.push(Column {
                    name: name.clone(),
                    column_type: Type::String,
                    nullable: true,
                    description: Some(format!("What a masked '{}' value shows", mask.column)),
                    attributes: None,
                    item: None,
                    fields: Vec::new(),
                });
                (Some(name), true)
            }
        };
        let unmasked = match &mask.rows {
            None => None,
            Some(_) => {
                let name = format!("{}_unmasked", mask.column);
                if has(columns, &name) {
                    return Err(invalid(format!(
                        "{place}: a column '{name}' is there already, for the rows that aren't masked: rename it"
                    )));
                }
                columns.push(Column {
                    name: name.clone(),
                    column_type,
                    nullable: true,
                    description: Some(format!("'{}' in the rows that aren't masked", mask.column)),
                    attributes: None,
                    item: None,
                    fields: Vec::new(),
                });
                Some(name)
            }
        };
        let group = group_name(&mask.column);
        groups.push(crate::ColumnGroup {
            name: group.clone(),
            columns: vec![mask.column.clone()],
        });
        // The shown column the writer makes and the unmasked column go with the masked one: a group of their own,
        // granted with it. A shown column the owner fills stays where the owner put it.
        let open: Vec<String> = shown.iter().filter(|_| made).chain(unmasked.iter()).cloned().collect();
        if !open.is_empty() {
            groups.push(crate::ColumnGroup {
                name: open_group_name(&group),
                columns: open,
            });
        }
        masks.push((at, mask, column_type, group, shown, made, unmasked));
    }
    // The places of the columns, and the rows filters, once every column is there.
    let place_of = |name: &str| columns.iter().position(|column| column.name == name).expect("a mask's column is there");
    let mut checked = Vec::with_capacity(masks.len());
    for (at, mask, column_type, group, shown, made, unmasked) in masks {
        let rows = match &mask.rows {
            None => None,
            Some(filter) => {
                let compiled = Filter::compile(filter, columns).map_err(|error| match error {
                    Error::Validation(message) => invalid(format!("Column '{}': mask: rows: {message}", mask.column)),
                    other => other,
                })?;
                Some((filter.clone(), compiled))
            }
        };
        checked.push(TableMask {
            column: mask.column.clone(),
            at,
            type_name: column_type.name(),
            group,
            lock: mask.lock.clone(),
            show: mask.show.clone(),
            shown: shown.map(|name| {
                let at = place_of(&name);
                (name, at)
            }),
            made,
            unmasked: unmasked.map(|name| {
                let at = place_of(&name);
                (name, at)
            }),
            rows,
        });
    }
    Ok(Masking {
        given: count,
        all: columns.len(),
        masks: checked,
    })
}

/// A table's masks as the owner directory of a file written again lists them (`kept`, spec 7.6.8): its columns and
/// column groups have all they need already. What cannot be read, or does not fit the table, is refused: a column
/// written again without its mask would be open to every key that was given it masked.
pub(crate) fn kept_masks(columns: &[Column], groups: &[crate::ColumnGroup], kept: &[&Json], locks: &[&str]) -> Result<Masking> {
    let mut masks: Vec<TableMask> = Vec::with_capacity(kept.len());
    for mask in kept {
        let text = |name: &str| mask.get(name).and_then(Json::as_str);
        let malformed = || Error::Format("The owner directory's masked columns are malformed".into());
        let (column, group, lock) = (
            text("column").ok_or_else(malformed)?,
            text("group").ok_or_else(malformed)?,
            text("lock").ok_or_else(malformed)?,
        );
        let damaged = |what: &str| Error::Format(format!("Masked column '{column}': {what}"));
        let place = |name: &str| columns.iter().position(|column| column.name == name);
        let at = place(column).ok_or_else(|| damaged("the table does not have it"))?;
        // Its group holds it and nothing else, or the mask would not cover what the group gives.
        if !groups.iter().any(|known| known.name == group && known.columns == [column]) {
            return Err(damaged(&format!("the column group '{group}' is not its own")));
        }
        if !locks.contains(&lock) {
            return Err(damaged(&format!("the file has no lock '{lock}'")));
        }
        if masks.iter().any(|known| known.at == at) {
            return Err(damaged("it is masked twice"));
        }
        let added = |name: &str| -> Result<Option<(String, usize)>> {
            let Some(value) = mask.get(name) else { return Ok(None) };
            let name = value.as_str().ok_or_else(malformed)?;
            let at = place(name).ok_or_else(|| damaged(&format!("the table has no column '{name}'")))?;
            Ok(Some((name.to_owned(), at)))
        };
        let shown = added("shown")?;
        let show = kept_show(mask.get("show"), shown.as_ref().map(|(name, _)| name.as_str())).ok_or_else(malformed)?;
        let made = shown.is_some() && !matches!(show, MaskShow::Column(_));
        if !made && !matches!(show, MaskShow::None | MaskShow::Column(_)) {
            return Err(malformed());
        }
        let rows = match mask.get("rows") {
            None => None,
            Some(filter) => Some((filter.clone(), Filter::compile(filter, columns)?)),
        };
        masks.push(TableMask {
            column: column.to_owned(),
            at,
            type_name: columns[at].column_type.name(),
            group: group.to_owned(),
            lock: lock.to_owned(),
            show,
            shown,
            made,
            unmasked: added("unmasked")?,
            rows,
        });
    }
    masks.sort_by_key(|mask| mask.at);
    Ok(Masking {
        given: columns.len(),
        all: columns.len(),
        masks,
    })
}

/// The rule of a mask's shown column as the owner directory has it. One with no rule keeps the shown values it has.
fn kept_show(show: Option<&Json>, shown: Option<&str>) -> Option<MaskShow> {
    let Some(show) = show else {
        return Some(shown.map_or(MaskShow::None, |name| MaskShow::Column(name.to_owned())));
    };
    if let Some(text) = show.as_str() {
        return (text == "none" && shown.is_none()).then_some(MaskShow::None);
    }
    let members = show.as_object()?;
    let count = |name: &str| show.get(name).and_then(Json::as_count).and_then(|n| u32::try_from(n).ok()).filter(|n| *n <= 64);
    let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
    let only = |known: &[&str]| names.len() == known.len() && known.iter().all(|name| names.contains(name));
    if only(&["column"]) {
        let name = show.get("column")?.as_str()?;
        (shown == Some(name)).then(|| MaskShow::Column(name.to_owned()))
    } else if only(&["last"]) {
        Some(MaskShow::Last(count("last")?))
    } else if only(&["first", "last"]) {
        Some(MaskShow::FirstLast {
            first: count("first")?,
            last: count("last")?,
        })
    } else if only(&["keepFormat", "last"]) && show.get("keepFormat")?.as_bool()? {
        Some(MaskShow::KeepFormat { last: count("last")? })
    } else {
        None
    }
}

impl Masking {
    /// A row as it is stored: the columns the masks add, null when the row comes without them; each row's value in
    /// the masked or the unmasked column, whichever it came in (masked when the row, with every value in its own
    /// column, matches `rows`; a row with a value in both keeps the masked one); and what each masked value shows, made.
    pub fn apply(&self, row: &mut Vec<Value>) {
        if row.len() == self.given {
            row.resize(self.all, Value::Null);
        }
        if row.len() != self.all {
            return; // refused by the writer, which counts the values
        }
        for mask in &self.masks {
            let Some((_, unmasked)) = &mask.unmasked else { continue };
            // Without `rows` (another writer's mask) which rows are masked is not known: a value that is not stays.
            if mask.rows.is_some() || !matches!(row[mask.at], Value::Null) {
                let open = std::mem::replace(&mut row[*unmasked], Value::Null);
                if matches!(row[mask.at], Value::Null) {
                    row[mask.at] = open;
                }
            }
        }
        // Every filter sees the whole row, before any value moves: it may name a masked column.
        let open = |mask: &TableMask| mask.rows.as_ref().is_some_and(|(_, filter)| !filter.matches(|i| &row[i]));
        let open: Vec<bool> = self.masks.iter().map(open).collect();
        for (mask, _) in self.masks.iter().zip(open).filter(|(_, open)| *open) {
            if let Some((_, unmasked)) = &mask.unmasked {
                row[*unmasked] = std::mem::replace(&mut row[mask.at], Value::Null);
            }
        }
        for mask in &self.masks {
            if let (Some((_, shown)), true) = (&mask.shown, mask.made) {
                row[*shown] = match shown_text(&mask.show, &row[mask.at]) {
                    Some(text) => Value::String(text),
                    None => Value::Null,
                };
            }
        }
    }
}

/// A value as text, as the other libraries make what it shows: text is borrowed, not copied.
fn value_text(value: &Value) -> Option<Cow<'_, str>> {
    Some(match value {
        Value::String(text) | Value::Decimal(text) => Cow::Borrowed(text.as_str()),
        Value::Int(n) => Cow::Owned(n.to_string()),
        Value::Float(f) => Cow::Owned(crate::export::js_number(*f)),
        Value::DateTime(ms) => Cow::Owned(crate::value::datetime_text(*ms)),
        Value::Bool(b) => Cow::Owned(b.to_string()),
        _ => return None,
    })
}

/// Where the character numbered `n` (from 0) starts in `text`, which has `count` characters: its length when
/// `n` is `count`. Text of ASCII alone (`count` is its length) is not walked.
fn char_start(text: &str, count: usize, n: usize) -> usize {
    if n >= count {
        return text.len();
    }
    if count == text.len() {
        return n;
    }
    text.char_indices().nth(n).map_or(text.len(), |(at, _)| at)
}

/// What a masked value shows by its rule (`None` for none), by code points so a character is never split.
pub(crate) fn shown_text(show: &MaskShow, value: &Value) -> Option<String> {
    if matches!(show, MaskShow::None | MaskShow::Column(_)) {
        return None;
    }
    let text = value_text(value)?;
    let text = text.as_ref();
    let count = if text.is_ascii() { text.len() } else { text.chars().count() };
    Some(match show {
        MaskShow::Last(last) => {
            let last = *last as usize;
            if count > last {
                let mut out = String::with_capacity(DOTS.len() + text.len());
                out.push_str(DOTS);
                out.push_str(&text[char_start(text, count, count - last)..]);
                out
            } else {
                DOTS.to_owned()
            }
        }
        MaskShow::FirstLast { first, last } => {
            let (first, last) = (*first as usize, *last as usize);
            if count > first + last {
                let mut out = String::with_capacity(DOTS.len() + text.len());
                out.push_str(&text[..char_start(text, count, first)]);
                out.push_str(DOTS);
                out.push_str(&text[char_start(text, count, count - last)..]);
                out
            } else {
                DOTS.to_owned()
            }
        }
        MaskShow::KeepFormat { last } => match text.rfind('@') {
            // An email address: its first character and its domain kept.
            Some(at) if at > 0 => {
                let first = text.chars().next().expect("text before the @");
                let between = text[first.len_utf8()..at].chars().count();
                let mut out = String::with_capacity(text.len() + 2 * between);
                out.push(first);
                out.extend(std::iter::repeat_n('•', between));
                out.push_str(&text[at..]);
                out
            }
            _ => {
                // The last letters and digits stay; other letters and digits before them are masked. `kept` is
                // where the kept part starts: the last `last` letters and digits, and what is between them.
                let mut kept = text.len();
                if *last > 0 {
                    let mut found = 0;
                    kept = 0;
                    for (at, c) in text.char_indices().rev() {
                        if is_word(c) {
                            found += 1;
                            if found == *last {
                                kept = at;
                                break;
                            }
                        }
                    }
                }
                let mut out = String::with_capacity(text.len() + 2 * kept);
                out.extend(text[..kept].chars().map(|c| if is_word(c) { '•' } else { c }));
                out.push_str(&text[kept..]);
                out
            }
        },
        MaskShow::None | MaskShow::Column(_) => unreachable!("left before"),
    })
}

/// A letter or a digit (Unicode `L` or `N`), as the other libraries' masks tell them apart.
fn is_word(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    let code = c as u32;
    // The first and last code point of each run of letters and digits above ASCII.
    let at = WORDS.partition_point(|bound| *bound <= code);
    at % 2 == 1 || (at > 0 && WORDS[at - 1] == code)
}

/// The letters and digits above ASCII (Unicode 17: `[\p{L}\p{N}]`), as runs: each run's first and last code point.
/// Made with Node.js from the regular expression the JavaScript library uses.
#[rustfmt::skip]
static WORDS: [u32; 1550] = [0xAA, 0xAA, 0xB2, 0xB3, 0xB5, 0xB5, 0xB9, 0xBA, 0xBC, 0xBE, 0xC0, 0xD6, 0xD8, 0xF6, 0xF8, 0x2C1, 0x2C6, 0x2D1, 0x2E0, 0x2E4, 0x2EC, 0x2EC, 0x2EE, 0x2EE, 0x370, 0x374, 0x376, 0x377, 0x37A, 0x37D, 0x37F, 0x37F, 0x386, 0x386, 0x388, 0x38A, 0x38C, 0x38C, 0x38E, 0x3A1, 0x3A3, 0x3F5, 0x3F7, 0x481, 0x48A, 0x52F, 0x531, 0x556, 0x559, 0x559, 0x560, 0x588, 0x5D0, 0x5EA, 0x5EF, 0x5F2, 0x620, 0x64A, 0x660, 0x669, 0x66E, 0x66F, 0x671, 0x6D3, 0x6D5, 0x6D5, 0x6E5, 0x6E6, 0x6EE, 0x6FC, 0x6FF, 0x6FF, 0x710, 0x710, 0x712, 0x72F, 0x74D, 0x7A5, 0x7B1, 0x7B1, 0x7C0, 0x7EA, 0x7F4, 0x7F5, 0x7FA, 0x7FA, 0x800, 0x815, 0x81A, 0x81A, 0x824, 0x824, 0x828, 0x828, 0x840, 0x858, 0x860, 0x86A, 0x870, 0x887, 0x889, 0x88F, 0x8A0, 0x8C9, 0x904, 0x939, 0x93D, 0x93D, 0x950, 0x950, 0x958, 0x961, 0x966, 0x96F, 0x971, 0x980, 0x985, 0x98C, 0x98F, 0x990, 0x993, 0x9A8, 0x9AA, 0x9B0, 0x9B2, 0x9B2, 0x9B6, 0x9B9, 0x9BD, 0x9BD, 0x9CE, 0x9CE, 0x9DC, 0x9DD, 0x9DF, 0x9E1, 0x9E6, 0x9F1, 0x9F4, 0x9F9, 0x9FC, 0x9FC, 0xA05, 0xA0A, 0xA0F, 0xA10, 0xA13, 0xA28, 0xA2A, 0xA30, 0xA32, 0xA33, 0xA35, 0xA36, 0xA38, 0xA39, 0xA59, 0xA5C, 0xA5E, 0xA5E, 0xA66, 0xA6F, 0xA72, 0xA74, 0xA85, 0xA8D, 0xA8F, 0xA91, 0xA93, 0xAA8, 0xAAA, 0xAB0, 0xAB2, 0xAB3, 0xAB5, 0xAB9, 0xABD, 0xABD, 0xAD0, 0xAD0, 0xAE0, 0xAE1, 0xAE6, 0xAEF, 0xAF9, 0xAF9, 0xB05, 0xB0C, 0xB0F, 0xB10, 0xB13, 0xB28, 0xB2A, 0xB30, 0xB32, 0xB33, 0xB35, 0xB39, 0xB3D, 0xB3D, 0xB5C, 0xB5D, 0xB5F, 0xB61, 0xB66, 0xB6F, 0xB71, 0xB77, 0xB83, 0xB83, 0xB85, 0xB8A, 0xB8E, 0xB90, 0xB92, 0xB95, 0xB99, 0xB9A, 0xB9C, 0xB9C, 0xB9E, 0xB9F, 0xBA3, 0xBA4, 0xBA8, 0xBAA, 0xBAE, 0xBB9, 0xBD0, 0xBD0, 0xBE6, 0xBF2, 0xC05, 0xC0C, 0xC0E, 0xC10, 0xC12, 0xC28, 0xC2A, 0xC39, 0xC3D, 0xC3D, 0xC58, 0xC5A, 0xC5C, 0xC5D, 0xC60, 0xC61, 0xC66, 0xC6F, 0xC78, 0xC7E, 0xC80, 0xC80, 0xC85, 0xC8C, 0xC8E, 0xC90, 0xC92, 0xCA8, 0xCAA, 0xCB3, 0xCB5, 0xCB9, 0xCBD, 0xCBD, 0xCDC, 0xCDE, 0xCE0, 0xCE1, 0xCE6, 0xCEF, 0xCF1, 0xCF2, 0xD04, 0xD0C, 0xD0E, 0xD10, 0xD12, 0xD3A, 0xD3D, 0xD3D, 0xD4E, 0xD4E, 0xD54, 0xD56, 0xD58, 0xD61, 0xD66, 0xD78, 0xD7A, 0xD7F, 0xD85, 0xD96, 0xD9A, 0xDB1, 0xDB3, 0xDBB, 0xDBD, 0xDBD, 0xDC0, 0xDC6, 0xDE6, 0xDEF, 0xE01, 0xE30, 0xE32, 0xE33, 0xE40, 0xE46, 0xE50, 0xE59, 0xE81, 0xE82, 0xE84, 0xE84, 0xE86, 0xE8A, 0xE8C, 0xEA3, 0xEA5, 0xEA5, 0xEA7, 0xEB0, 0xEB2, 0xEB3, 0xEBD, 0xEBD, 0xEC0, 0xEC4, 0xEC6, 0xEC6, 0xED0, 0xED9, 0xEDC, 0xEDF, 0xF00, 0xF00, 0xF20, 0xF33, 0xF40, 0xF47, 0xF49, 0xF6C, 0xF88, 0xF8C, 0x1000, 0x102A, 0x103F, 0x1049, 0x1050, 0x1055, 0x105A, 0x105D, 0x1061, 0x1061, 0x1065, 0x1066, 0x106E, 0x1070, 0x1075, 0x1081, 0x108E, 0x108E, 0x1090, 0x1099, 0x10A0, 0x10C5, 0x10C7, 0x10C7, 0x10CD, 0x10CD, 0x10D0, 0x10FA, 0x10FC, 0x1248, 0x124A, 0x124D, 0x1250, 0x1256, 0x1258, 0x1258, 0x125A, 0x125D, 0x1260, 0x1288, 0x128A, 0x128D, 0x1290, 0x12B0, 0x12B2, 0x12B5, 0x12B8, 0x12BE, 0x12C0, 0x12C0, 0x12C2, 0x12C5, 0x12C8, 0x12D6, 0x12D8, 0x1310, 0x1312, 0x1315, 0x1318, 0x135A, 0x1369, 0x137C, 0x1380, 0x138F, 0x13A0, 0x13F5, 0x13F8, 0x13FD, 0x1401, 0x166C, 0x166F, 0x167F, 0x1681, 0x169A, 0x16A0, 0x16EA, 0x16EE, 0x16F8, 0x1700, 0x1711, 0x171F, 0x1731, 0x1740, 0x1751, 0x1760, 0x176C, 0x176E, 0x1770, 0x1780, 0x17B3, 0x17D7, 0x17D7, 0x17DC, 0x17DC, 0x17E0, 0x17E9, 0x17F0, 0x17F9, 0x1810, 0x1819, 0x1820, 0x1878, 0x1880, 0x1884, 0x1887, 0x18A8, 0x18AA, 0x18AA, 0x18B0, 0x18F5, 0x1900, 0x191E, 0x1946, 0x196D, 0x1970, 0x1974, 0x1980, 0x19AB, 0x19B0, 0x19C9, 0x19D0, 0x19DA, 0x1A00, 0x1A16, 0x1A20, 0x1A54, 0x1A80, 0x1A89, 0x1A90, 0x1A99, 0x1AA7, 0x1AA7, 0x1B05, 0x1B33, 0x1B45, 0x1B4C, 0x1B50, 0x1B59, 0x1B83, 0x1BA0, 0x1BAE, 0x1BE5, 0x1C00, 0x1C23, 0x1C40, 0x1C49, 0x1C4D, 0x1C7D, 0x1C80, 0x1C8A, 0x1C90, 0x1CBA, 0x1CBD, 0x1CBF, 0x1CE9, 0x1CEC, 0x1CEE, 0x1CF3, 0x1CF5, 0x1CF6, 0x1CFA, 0x1CFA, 0x1D00, 0x1DBF, 0x1E00, 0x1F15, 0x1F18, 0x1F1D, 0x1F20, 0x1F45, 0x1F48, 0x1F4D, 0x1F50, 0x1F57, 0x1F59, 0x1F59, 0x1F5B, 0x1F5B, 0x1F5D, 0x1F5D, 0x1F5F, 0x1F7D, 0x1F80, 0x1FB4, 0x1FB6, 0x1FBC, 0x1FBE, 0x1FBE, 0x1FC2, 0x1FC4, 0x1FC6, 0x1FCC, 0x1FD0, 0x1FD3, 0x1FD6, 0x1FDB, 0x1FE0, 0x1FEC, 0x1FF2, 0x1FF4, 0x1FF6, 0x1FFC, 0x2070, 0x2071, 0x2074, 0x2079, 0x207F, 0x2089, 0x2090, 0x209C, 0x2102, 0x2102, 0x2107, 0x2107, 0x210A, 0x2113, 0x2115, 0x2115, 0x2119, 0x211D, 0x2124, 0x2124, 0x2126, 0x2126, 0x2128, 0x2128, 0x212A, 0x212D, 0x212F, 0x2139, 0x213C, 0x213F, 0x2145, 0x2149, 0x214E, 0x214E, 0x2150, 0x2189, 0x2460, 0x249B, 0x24EA, 0x24FF, 0x2776, 0x2793, 0x2C00, 0x2CE4, 0x2CEB, 0x2CEE, 0x2CF2, 0x2CF3, 0x2CFD, 0x2CFD, 0x2D00, 0x2D25, 0x2D27, 0x2D27, 0x2D2D, 0x2D2D, 0x2D30, 0x2D67, 0x2D6F, 0x2D6F, 0x2D80, 0x2D96, 0x2DA0, 0x2DA6, 0x2DA8, 0x2DAE, 0x2DB0, 0x2DB6, 0x2DB8, 0x2DBE, 0x2DC0, 0x2DC6, 0x2DC8, 0x2DCE, 0x2DD0, 0x2DD6, 0x2DD8, 0x2DDE, 0x2E2F, 0x2E2F, 0x3005, 0x3007, 0x3021, 0x3029, 0x3031, 0x3035, 0x3038, 0x303C, 0x3041, 0x3096, 0x309D, 0x309F, 0x30A1, 0x30FA, 0x30FC, 0x30FF, 0x3105, 0x312F, 0x3131, 0x318E, 0x3192, 0x3195, 0x31A0, 0x31BF, 0x31F0, 0x31FF, 0x3220, 0x3229, 0x3248, 0x324F, 0x3251, 0x325F, 0x3280, 0x3289, 0x32B1, 0x32BF, 0x3400, 0x4DBF, 0x4E00, 0xA48C, 0xA4D0, 0xA4FD, 0xA500, 0xA60C, 0xA610, 0xA62B, 0xA640, 0xA66E, 0xA67F, 0xA69D, 0xA6A0, 0xA6EF, 0xA717, 0xA71F, 0xA722, 0xA788, 0xA78B, 0xA7DC, 0xA7F1, 0xA801, 0xA803, 0xA805, 0xA807, 0xA80A, 0xA80C, 0xA822, 0xA830, 0xA835, 0xA840, 0xA873, 0xA882, 0xA8B3, 0xA8D0, 0xA8D9, 0xA8F2, 0xA8F7, 0xA8FB, 0xA8FB, 0xA8FD, 0xA8FE, 0xA900, 0xA925, 0xA930, 0xA946, 0xA960, 0xA97C, 0xA984, 0xA9B2, 0xA9CF, 0xA9D9, 0xA9E0, 0xA9E4, 0xA9E6, 0xA9FE, 0xAA00, 0xAA28, 0xAA40, 0xAA42, 0xAA44, 0xAA4B, 0xAA50, 0xAA59, 0xAA60, 0xAA76, 0xAA7A, 0xAA7A, 0xAA7E, 0xAAAF, 0xAAB1, 0xAAB1, 0xAAB5, 0xAAB6, 0xAAB9, 0xAABD, 0xAAC0, 0xAAC0, 0xAAC2, 0xAAC2, 0xAADB, 0xAADD, 0xAAE0, 0xAAEA, 0xAAF2, 0xAAF4, 0xAB01, 0xAB06, 0xAB09, 0xAB0E, 0xAB11, 0xAB16, 0xAB20, 0xAB26, 0xAB28, 0xAB2E, 0xAB30, 0xAB5A, 0xAB5C, 0xAB69, 0xAB70, 0xABE2, 0xABF0, 0xABF9, 0xAC00, 0xD7A3, 0xD7B0, 0xD7C6, 0xD7CB, 0xD7FB, 0xF900, 0xFA6D, 0xFA70, 0xFAD9, 0xFB00, 0xFB06, 0xFB13, 0xFB17, 0xFB1D, 0xFB1D, 0xFB1F, 0xFB28, 0xFB2A, 0xFB36, 0xFB38, 0xFB3C, 0xFB3E, 0xFB3E, 0xFB40, 0xFB41, 0xFB43, 0xFB44, 0xFB46, 0xFBB1, 0xFBD3, 0xFD3D, 0xFD50, 0xFD8F, 0xFD92, 0xFDC7, 0xFDF0, 0xFDFB, 0xFE70, 0xFE74, 0xFE76, 0xFEFC, 0xFF10, 0xFF19, 0xFF21, 0xFF3A, 0xFF41, 0xFF5A, 0xFF66, 0xFFBE, 0xFFC2, 0xFFC7, 0xFFCA, 0xFFCF, 0xFFD2, 0xFFD7, 0xFFDA, 0xFFDC, 0x10000, 0x1000B, 0x1000D, 0x10026, 0x10028, 0x1003A, 0x1003C, 0x1003D, 0x1003F, 0x1004D, 0x10050, 0x1005D, 0x10080, 0x100FA, 0x10107, 0x10133, 0x10140, 0x10178, 0x1018A, 0x1018B, 0x10280, 0x1029C, 0x102A0, 0x102D0, 0x102E1, 0x102FB, 0x10300, 0x10323, 0x1032D, 0x1034A, 0x10350, 0x10375, 0x10380, 0x1039D, 0x103A0, 0x103C3, 0x103C8, 0x103CF, 0x103D1, 0x103D5, 0x10400, 0x1049D, 0x104A0, 0x104A9, 0x104B0, 0x104D3, 0x104D8, 0x104FB, 0x10500, 0x10527, 0x10530, 0x10563, 0x10570, 0x1057A, 0x1057C, 0x1058A, 0x1058C, 0x10592, 0x10594, 0x10595, 0x10597, 0x105A1, 0x105A3, 0x105B1, 0x105B3, 0x105B9, 0x105BB, 0x105BC, 0x105C0, 0x105F3, 0x10600, 0x10736, 0x10740, 0x10755, 0x10760, 0x10767, 0x10780, 0x10785, 0x10787, 0x107B0, 0x107B2, 0x107BA, 0x10800, 0x10805, 0x10808, 0x10808, 0x1080A, 0x10835, 0x10837, 0x10838, 0x1083C, 0x1083C, 0x1083F, 0x10855, 0x10858, 0x10876, 0x10879, 0x1089E, 0x108A7, 0x108AF, 0x108E0, 0x108F2, 0x108F4, 0x108F5, 0x108FB, 0x1091B, 0x10920, 0x10939, 0x10940, 0x10959, 0x10980, 0x109B7, 0x109BC, 0x109CF, 0x109D2, 0x10A00, 0x10A10, 0x10A13, 0x10A15, 0x10A17, 0x10A19, 0x10A35, 0x10A40, 0x10A48, 0x10A60, 0x10A7E, 0x10A80, 0x10A9F, 0x10AC0, 0x10AC7, 0x10AC9, 0x10AE4, 0x10AEB, 0x10AEF, 0x10B00, 0x10B35, 0x10B40, 0x10B55, 0x10B58, 0x10B72, 0x10B78, 0x10B91, 0x10BA9, 0x10BAF, 0x10C00, 0x10C48, 0x10C80, 0x10CB2, 0x10CC0, 0x10CF2, 0x10CFA, 0x10D23, 0x10D30, 0x10D39, 0x10D40, 0x10D65, 0x10D6F, 0x10D85, 0x10E60, 0x10E7E, 0x10E80, 0x10EA9, 0x10EB0, 0x10EB1, 0x10EC2, 0x10EC7, 0x10F00, 0x10F27, 0x10F30, 0x10F45, 0x10F51, 0x10F54, 0x10F70, 0x10F81, 0x10FB0, 0x10FCB, 0x10FE0, 0x10FF6, 0x11003, 0x11037, 0x11052, 0x1106F, 0x11071, 0x11072, 0x11075, 0x11075, 0x11083, 0x110AF, 0x110D0, 0x110E8, 0x110F0, 0x110F9, 0x11103, 0x11126, 0x11136, 0x1113F, 0x11144, 0x11144, 0x11147, 0x11147, 0x11150, 0x11172, 0x11176, 0x11176, 0x11183, 0x111B2, 0x111C1, 0x111C4, 0x111D0, 0x111DA, 0x111DC, 0x111DC, 0x111E1, 0x111F4, 0x11200, 0x11211, 0x11213, 0x1122B, 0x1123F, 0x11240, 0x11280, 0x11286, 0x11288, 0x11288, 0x1128A, 0x1128D, 0x1128F, 0x1129D, 0x1129F, 0x112A8, 0x112B0, 0x112DE, 0x112F0, 0x112F9, 0x11305, 0x1130C, 0x1130F, 0x11310, 0x11313, 0x11328, 0x1132A, 0x11330, 0x11332, 0x11333, 0x11335, 0x11339, 0x1133D, 0x1133D, 0x11350, 0x11350, 0x1135D, 0x11361, 0x11380, 0x11389, 0x1138B, 0x1138B, 0x1138E, 0x1138E, 0x11390, 0x113B5, 0x113B7, 0x113B7, 0x113D1, 0x113D1, 0x113D3, 0x113D3, 0x11400, 0x11434, 0x11447, 0x1144A, 0x11450, 0x11459, 0x1145F, 0x11461, 0x11480, 0x114AF, 0x114C4, 0x114C5, 0x114C7, 0x114C7, 0x114D0, 0x114D9, 0x11580, 0x115AE, 0x115D8, 0x115DB, 0x11600, 0x1162F, 0x11644, 0x11644, 0x11650, 0x11659, 0x11680, 0x116AA, 0x116B8, 0x116B8, 0x116C0, 0x116C9, 0x116D0, 0x116E3, 0x11700, 0x1171A, 0x11730, 0x1173B, 0x11740, 0x11746, 0x11800, 0x1182B, 0x118A0, 0x118F2, 0x118FF, 0x11906, 0x11909, 0x11909, 0x1190C, 0x11913, 0x11915, 0x11916, 0x11918, 0x1192F, 0x1193F, 0x1193F, 0x11941, 0x11941, 0x11950, 0x11959, 0x119A0, 0x119A7, 0x119AA, 0x119D0, 0x119E1, 0x119E1, 0x119E3, 0x119E3, 0x11A00, 0x11A00, 0x11A0B, 0x11A32, 0x11A3A, 0x11A3A, 0x11A50, 0x11A50, 0x11A5C, 0x11A89, 0x11A9D, 0x11A9D, 0x11AB0, 0x11AF8, 0x11BC0, 0x11BE0, 0x11BF0, 0x11BF9, 0x11C00, 0x11C08, 0x11C0A, 0x11C2E, 0x11C40, 0x11C40, 0x11C50, 0x11C6C, 0x11C72, 0x11C8F, 0x11D00, 0x11D06, 0x11D08, 0x11D09, 0x11D0B, 0x11D30, 0x11D46, 0x11D46, 0x11D50, 0x11D59, 0x11D60, 0x11D65, 0x11D67, 0x11D68, 0x11D6A, 0x11D89, 0x11D98, 0x11D98, 0x11DA0, 0x11DA9, 0x11DB0, 0x11DDB, 0x11DE0, 0x11DE9, 0x11EE0, 0x11EF2, 0x11F02, 0x11F02, 0x11F04, 0x11F10, 0x11F12, 0x11F33, 0x11F50, 0x11F59, 0x11FB0, 0x11FB0, 0x11FC0, 0x11FD4, 0x12000, 0x12399, 0x12400, 0x1246E, 0x12480, 0x12543, 0x12F90, 0x12FF0, 0x13000, 0x1342F, 0x13441, 0x13446, 0x13460, 0x143FA, 0x14400, 0x14646, 0x16100, 0x1611D, 0x16130, 0x16139, 0x16800, 0x16A38, 0x16A40, 0x16A5E, 0x16A60, 0x16A69, 0x16A70, 0x16ABE, 0x16AC0, 0x16AC9, 0x16AD0, 0x16AED, 0x16B00, 0x16B2F, 0x16B40, 0x16B43, 0x16B50, 0x16B59, 0x16B5B, 0x16B61, 0x16B63, 0x16B77, 0x16B7D, 0x16B8F, 0x16D40, 0x16D6C, 0x16D70, 0x16D79, 0x16E40, 0x16E96, 0x16EA0, 0x16EB8, 0x16EBB, 0x16ED3, 0x16F00, 0x16F4A, 0x16F50, 0x16F50, 0x16F93, 0x16F9F, 0x16FE0, 0x16FE1, 0x16FE3, 0x16FE3, 0x16FF2, 0x16FF6, 0x17000, 0x18CD5, 0x18CFF, 0x18D1E, 0x18D80, 0x18DF2, 0x1AFF0, 0x1AFF3, 0x1AFF5, 0x1AFFB, 0x1AFFD, 0x1AFFE, 0x1B000, 0x1B122, 0x1B132, 0x1B132, 0x1B150, 0x1B152, 0x1B155, 0x1B155, 0x1B164, 0x1B167, 0x1B170, 0x1B2FB, 0x1BC00, 0x1BC6A, 0x1BC70, 0x1BC7C, 0x1BC80, 0x1BC88, 0x1BC90, 0x1BC99, 0x1CCF0, 0x1CCF9, 0x1D2C0, 0x1D2D3, 0x1D2E0, 0x1D2F3, 0x1D360, 0x1D378, 0x1D400, 0x1D454, 0x1D456, 0x1D49C, 0x1D49E, 0x1D49F, 0x1D4A2, 0x1D4A2, 0x1D4A5, 0x1D4A6, 0x1D4A9, 0x1D4AC, 0x1D4AE, 0x1D4B9, 0x1D4BB, 0x1D4BB, 0x1D4BD, 0x1D4C3, 0x1D4C5, 0x1D505, 0x1D507, 0x1D50A, 0x1D50D, 0x1D514, 0x1D516, 0x1D51C, 0x1D51E, 0x1D539, 0x1D53B, 0x1D53E, 0x1D540, 0x1D544, 0x1D546, 0x1D546, 0x1D54A, 0x1D550, 0x1D552, 0x1D6A5, 0x1D6A8, 0x1D6C0, 0x1D6C2, 0x1D6DA, 0x1D6DC, 0x1D6FA, 0x1D6FC, 0x1D714, 0x1D716, 0x1D734, 0x1D736, 0x1D74E, 0x1D750, 0x1D76E, 0x1D770, 0x1D788, 0x1D78A, 0x1D7A8, 0x1D7AA, 0x1D7C2, 0x1D7C4, 0x1D7CB, 0x1D7CE, 0x1D7FF, 0x1DF00, 0x1DF1E, 0x1DF25, 0x1DF2A, 0x1E030, 0x1E06D, 0x1E100, 0x1E12C, 0x1E137, 0x1E13D, 0x1E140, 0x1E149, 0x1E14E, 0x1E14E, 0x1E290, 0x1E2AD, 0x1E2C0, 0x1E2EB, 0x1E2F0, 0x1E2F9, 0x1E4D0, 0x1E4EB, 0x1E4F0, 0x1E4F9, 0x1E5D0, 0x1E5ED, 0x1E5F0, 0x1E5FA, 0x1E6C0, 0x1E6DE, 0x1E6E0, 0x1E6E2, 0x1E6E4, 0x1E6E5, 0x1E6E7, 0x1E6ED, 0x1E6F0, 0x1E6F4, 0x1E6FE, 0x1E6FF, 0x1E7E0, 0x1E7E6, 0x1E7E8, 0x1E7EB, 0x1E7ED, 0x1E7EE, 0x1E7F0, 0x1E7FE, 0x1E800, 0x1E8C4, 0x1E8C7, 0x1E8CF, 0x1E900, 0x1E943, 0x1E94B, 0x1E94B, 0x1E950, 0x1E959, 0x1EC71, 0x1ECAB, 0x1ECAD, 0x1ECAF, 0x1ECB1, 0x1ECB4, 0x1ED01, 0x1ED2D, 0x1ED2F, 0x1ED3D, 0x1EE00, 0x1EE03, 0x1EE05, 0x1EE1F, 0x1EE21, 0x1EE22, 0x1EE24, 0x1EE24, 0x1EE27, 0x1EE27, 0x1EE29, 0x1EE32, 0x1EE34, 0x1EE37, 0x1EE39, 0x1EE39, 0x1EE3B, 0x1EE3B, 0x1EE42, 0x1EE42, 0x1EE47, 0x1EE47, 0x1EE49, 0x1EE49, 0x1EE4B, 0x1EE4B, 0x1EE4D, 0x1EE4F, 0x1EE51, 0x1EE52, 0x1EE54, 0x1EE54, 0x1EE57, 0x1EE57, 0x1EE59, 0x1EE59, 0x1EE5B, 0x1EE5B, 0x1EE5D, 0x1EE5D, 0x1EE5F, 0x1EE5F, 0x1EE61, 0x1EE62, 0x1EE64, 0x1EE64, 0x1EE67, 0x1EE6A, 0x1EE6C, 0x1EE72, 0x1EE74, 0x1EE77, 0x1EE79, 0x1EE7C, 0x1EE7E, 0x1EE7E, 0x1EE80, 0x1EE89, 0x1EE8B, 0x1EE9B, 0x1EEA1, 0x1EEA3, 0x1EEA5, 0x1EEA9, 0x1EEAB, 0x1EEBB, 0x1F100, 0x1F10C, 0x1FBF0, 0x1FBF9, 0x20000, 0x2A6DF, 0x2A700, 0x2B81D, 0x2B820, 0x2CEAD, 0x2CEB0, 0x2EBE0, 0x2EBF0, 0x2EE5D, 0x2F800, 0x2FA1D, 0x30000, 0x3134A, 0x31350, 0x33479];

#[cfg(test)]
mod tests {
    use super::*;

    /// What a masked value shows, made as it was first made (by a list of characters): the reference the
    /// faster `shown_text` is checked against.
    fn shown_by_chars(show: &MaskShow, value: &Value) -> Option<String> {
        let plain = value_text(value)?.into_owned();
        let text: Vec<char> = plain.chars().collect();
        let n = text.len();
        let join = |part: &[char]| part.iter().collect::<String>();
        Some(match show {
            MaskShow::Last(last) => {
                let last = *last as usize;
                if n > last {
                    format!("{DOTS}{}", join(&text[n - last..]))
                } else {
                    DOTS.to_owned()
                }
            }
            MaskShow::FirstLast { first, last } => {
                let (first, last) = (*first as usize, *last as usize);
                if n > first + last {
                    format!("{}{DOTS}{}", join(&text[..first]), join(&text[n - last..]))
                } else {
                    DOTS.to_owned()
                }
            }
            MaskShow::KeepFormat { last } => match text.iter().rposition(|c| *c == '@') {
                Some(at) if at > 0 => format!("{}{}{}", text[0], "•".repeat(at - 1), join(&text[at..])),
                _ => {
                    let mut keep = *last;
                    let mut out: Vec<char> = text.clone();
                    for c in out.iter_mut().rev() {
                        if is_word(*c) {
                            if keep > 0 {
                                keep -= 1;
                            } else {
                                *c = '•';
                            }
                        }
                    }
                    out.into_iter().collect()
                }
            },
            MaskShow::None | MaskShow::Column(_) => return None,
        })
    }

    /// Every rule, with counts from 0 to past the text's length, on text of ASCII, of letters above it, of
    /// characters of four bytes, of emails and of none: the same as the reference.
    #[test]
    fn shown_text_is_what_the_reference_makes() {
        let texts = [
            "",
            "a",
            "ab",
            "4111-1111-1111-4821",
            "4111 1111 1111 4821",
            "Person 3 Zoë 👋",
            "Zoë Ångström",
            "👋👋👋👋👋",
            "thandi@example.com",
            "@example.com",
            "t@",
            "a@b@c.d",
            "Zoë@exämple.com",
            "日本語のテキスト123",
            "--//--",
            "ab-cd",
            "مرحبا ١٢٣",
            "e\u{301}e\u{301}e\u{301}",
        ];
        let long = "x".repeat(70);
        let values = texts.iter().copied().chain([long.as_str()]).map(|text| Value::String(text.to_owned())).chain([
            Value::Int(-9_007_199_254_740_993),
            Value::Float(-1.25),
            Value::DateTime(0),
            Value::Bool(true),
            Value::Decimal("-12.50".into()),
        ]);
        let mut checked = 0;
        for value in values {
            for a in 0..=72u32 {
                let shows = [MaskShow::Last(a), MaskShow::KeepFormat { last: a }]
                    .into_iter()
                    .chain((0..=12u32).map(|b| MaskShow::FirstLast { first: a, last: b }));
                for show in shows {
                    assert_eq!(shown_text(&show, &value), shown_by_chars(&show, &value), "{show:?} of {value:?}");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 26_280);
    }

    fn shown(show: MaskShow, text: &str) -> String {
        shown_text(&show, &Value::String(text.into())).unwrap()
    }

    /// What a masked value shows, as the JavaScript library makes it (`shownText` in js/src/masks.js).
    #[test]
    fn what_a_masked_value_shows() {
        assert_eq!(shown(MaskShow::Last(4), "4111 1111 1111 4821"), "••••4821");
        assert_eq!(shown(MaskShow::Last(4), "4821"), "••••");
        assert_eq!(shown(MaskShow::Last(0), "abc"), "••••");
        assert_eq!(shown(MaskShow::FirstLast { first: 1, last: 2 }, "Person 3 Zoë 👋"), "P•••• 👋");
        assert_eq!(shown(MaskShow::FirstLast { first: 1, last: 2 }, "abc"), "••••");
        assert_eq!(shown(MaskShow::KeepFormat { last: 4 }, "4111-1111-1111-4821"), "••••-••••-••••-4821");
        assert_eq!(shown(MaskShow::KeepFormat { last: 4 }, "thandi@example.com"), "t•••••@example.com");
        assert_eq!(shown(MaskShow::KeepFormat { last: 2 }, "Zoë Ündé 👋 12"), "••• •••• 👋 12");
        assert_eq!(shown(MaskShow::KeepFormat { last: 3 }, "ΑΒΓ-δεζ-٣٤٥"), "•••-•••-٣٤٥");
        assert_eq!(shown_text(&MaskShow::Last(2), &Value::Float(-1.25)).unwrap(), "••••25");
        assert_eq!(shown_text(&MaskShow::Last(4), &Value::Int(9_007_199_254_740_993)).unwrap(), "••••0993");
        assert_eq!(shown_text(&MaskShow::Last(5), &Value::DateTime(0)).unwrap(), "••••.000Z");
        assert_eq!(shown_text(&MaskShow::Last(4), &Value::Null), None);
        assert_eq!(shown_text(&MaskShow::None, &Value::String("x".into())), None);
    }

    #[test]
    fn letters_and_digits_above_ascii() {
        for c in ['é', 'Ω', 'ж', '٣', '中', 'ǅ', 'ª', '²', '𝟘', '𐐀'] {
            assert!(is_word(c), "{c}");
        }
        for c in ['•', '-', '👋', '\u{0301}', '\u{093F}', '©', '\u{00A0}', '€'] {
            assert!(!is_word(c), "{c:?}");
        }
        assert!(WORDS.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn group_names() {
        assert_eq!(group_name("card"), "mask.card");
        assert_eq!(open_group_name("mask.card"), "mask.card.open");
        // A name with a line feed at its end is no group name: the names the JavaScript and .NET tests hold too.
        assert_eq!(group_name("account\n"), "mask.b4c43717363e9ee6");
        assert_eq!(group_name(&format!("{}\n", "c".repeat(58))), "mask.c6ac47d6c54d865f");
        assert_eq!(open_group_name(&group_name("account\n")), "mask.b4c43717363e9ee6.open");
        assert_eq!(open_group_name("pii\n"), "mask.589cc8587a9193c6.open");
        assert_eq!(open_group_name(&group_name(&"c".repeat(59))), "mask.b6d04f3a8ef970c9.open");
        assert_eq!(group_name("card number").len(), 21);
        assert!(group_name("card number").starts_with("mask."));
        let long = "c".repeat(59);
        assert_eq!(group_name(&long), format!("mask.{long}"));
        assert!(open_group_name(&group_name(&long)).ends_with(".open"));
        assert_eq!(open_group_name(&group_name(&long)).len(), 26);
    }

    /// The masks an owner directory lists, as a rewrite takes them: each rule of what a value shows, and none that does
    /// not fit the table.
    #[test]
    fn masks_kept_fit_their_table_or_are_refused() {
        let column = |name: &str, column_type: Type| Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let columns = [
            column("id", Type::Int),
            column("card", Type::String),
            column("card_shown", Type::String),
            column("card_unmasked", Type::String),
        ];
        let group = |name: &str, columns: &[&str]| crate::ColumnGroup {
            name: name.into(),
            columns: columns.iter().map(|name| (*name).to_owned()).collect(),
        };
        let groups = [group("mask.card", &["card"]), group("mask.card.open", &["card_shown", "card_unmasked"])];
        let kept = |masks: &[&str]| {
            let masks: Vec<Json> = masks.iter().map(|mask| Json::parse(mask).unwrap_or_else(|| panic!("{mask}"))).collect();
            kept_masks(&columns, &groups, &masks.iter().collect::<Vec<_>>(), &["cards"])
        };
        let with = |more: &str| format!(r#"{{"column":"card","group":"mask.card","lock":"cards"{more}}}"#);
        for (more, show, made) in [
            (r#","show":"none""#, MaskShow::None, false),
            ("", MaskShow::None, false),
            (r#","shown":"card_shown","show":{"last":4}"#, MaskShow::Last(4), true),
            (
                r#","shown":"card_shown","show":{"first":1,"last":2}"#,
                MaskShow::FirstLast { first: 1, last: 2 },
                true,
            ),
            (
                r#","shown":"card_shown","show":{"keepFormat":true,"last":3}"#,
                MaskShow::KeepFormat { last: 3 },
                true,
            ),
            (
                r#","shown":"card_shown","show":{"column":"card_shown"}"#,
                MaskShow::Column("card_shown".into()),
                false,
            ),
            // With no rule, the shown values stay as they are.
            (r#","shown":"card_shown""#, MaskShow::Column("card_shown".into()), false),
        ] {
            let masking = kept(&[&with(more)]).unwrap_or_else(|error| panic!("{more}: {error}"));
            assert_eq!((&masking.masks[0].show, masking.masks[0].made), (&show, made), "{more}");
        }
        let full = kept(&[&with(r#","unmasked":"card_unmasked","rows":{"id":1}"#)]).unwrap();
        assert_eq!((full.given, full.all), (4, 4));
        assert_eq!(full.masks[0].unmasked, Some(("card_unmasked".to_owned(), 3)));
        assert!(full.masks[0].rows.is_some());

        let good = with("");
        assert!(kept(&[&good, &good]).is_err());
        for damaged in [
            "{}".to_owned(),
            good.replace(r#""column":"card""#, r#""column":"gone""#),
            good.replace("mask.card", "mask.other"),
            good.replace("mask.card", "mask.card.open"),
            good.replace("cards", "other"),
            with(r#","shown":7"#),
            with(r#","shown":"gone","show":{"last":4}"#),
            with(r#","unmasked":"gone""#),
            with(r#","show":{"last":4}"#),
            with(r#","show":{"last":65},"shown":"card_shown""#),
            with(r#","show":{"last":4,"middle":1},"shown":"card_shown""#),
            with(r#","show":{"keepFormat":false,"last":4},"shown":"card_shown""#),
            with(r#","show":{"column":"id"},"shown":"card_shown""#),
            with(r#","show":"none","shown":"card_shown""#),
            with(r#","show":"all""#),
            with(r#","rows":{"gone":1}"#),
        ] {
            assert!(kept(&[&damaged]).is_err(), "{damaged}");
        }
    }

    /// A value goes where the rows filter says, whichever column it came in. The filter sees the whole row: the masked
    /// column itself, and the other masked columns.
    #[test]
    fn a_value_goes_where_the_rows_filter_says() {
        let column = |name: &str| Column {
            name: name.into(),
            column_type: Type::Int,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let rows = Json::parse(r#"{"pay": {"gte": 100}}"#);
        let mask = |name: &str| Mask {
            rows: rows.clone(),
            ..Mask::new(name, "a")
        };
        let mut columns = vec![column("pay"), column("bonus")];
        let mut masking = table_masks(&mut columns, &mut Vec::new(), &[mask("pay"), mask("bonus")], &["a"]).unwrap();
        // pay, bonus, pay_unmasked, bonus_unmasked; 0 for none.
        let written = |masking: &Masking, row: [i64; 4]| {
            let mut row: Vec<Value> = row.iter().map(|n| if *n == 0 { Value::Null } else { Value::Int(*n) }).collect();
            masking.apply(&mut row);
            [0, 1, 2, 3].map(|at| if let Value::Int(n) = row[at] { n } else { 0 })
        };
        assert_eq!(written(&masking, [200, 7, 0, 0]), [200, 7, 0, 0]);
        assert_eq!(written(&masking, [0, 0, 200, 7]), [200, 7, 0, 0]);
        assert_eq!(written(&masking, [50, 7, 0, 0]), [0, 0, 50, 7]);
        assert_eq!(written(&masking, [0, 0, 50, 7]), [0, 0, 50, 7]);
        // A masked value wins.
        assert_eq!(written(&masking, [200, 7, 50, 8]), [200, 7, 0, 0]);
        // The first mask moves a value the second one's filter names: it is matched before the move.
        let mut columns = vec![column("pay"), column("bonus")];
        let mut low = mask("bonus");
        low.rows = Json::parse(r#"{"pay": {"lt": 100}}"#);
        let moved = table_masks(&mut columns, &mut Vec::new(), &[mask("pay"), low], &["a"]).unwrap();
        assert_eq!(written(&moved, [50, 7, 0, 0]), [0, 7, 50, 0]);
        // With no filter, which rows are masked is not known: a value that is not stays.
        for mask in &mut masking.masks {
            mask.rows = None;
        }
        assert_eq!(written(&masking, [0, 5, 200, 7]), [0, 5, 200, 0]);
    }
}
