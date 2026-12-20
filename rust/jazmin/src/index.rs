//! Sorted indexes (spec 8.1): the distinct values of a column in order, each with the ids of its rows, cut into
//! pages. A lookup reads the index's directory once, then only the pages that can hold its values, and keeps none
//! of them: a page is walked once, and only the row ids of the values asked for are kept.
//!
//! Trigram indexes (spec 8.2): for every three characters in a row that some text of a column holds, the ids of the
//! rows that hold them. A search for text inside a value asks for the rows that hold every three characters of the
//! text. The index is one section: a lookup walks it once and keeps only the row ids it needs.
//!
//! An index gives the rows that may match. The reader still checks the filter on every row it reads (spec 9.4).

use std::cmp::Ordering;

use crate::bytes::{ByteReader, MAX_SAFE};
use crate::catalog::{IndexDirectory, SectionRef};
use crate::decimal;
use crate::error::{bad, Result};
use crate::filter::{bound, compare, Key};
use crate::value::Type;

/// What a sorted index can be asked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Lookup {
    /// A value that equals nothing (a NaN): no row.
    Nothing,
    Eq(Key),
    /// Any of these values, in order.
    In(Vec<Key>),
    /// Between two values; each with whether the value itself is included.
    Range {
        low: Option<(Key, bool)>,
        high: Option<(Key, bool)>,
    },
    /// Text that starts with this.
    Prefix(String),
    /// The rows whose cell is null.
    Nulls,
}

impl Lookup {
    fn holds(&self, key: &Key) -> bool {
        match self {
            Lookup::Eq(value) => compare(key, value) == Some(Ordering::Equal),
            Lookup::In(values) => values.binary_search_by(|value| compare(value, key).unwrap_or(Ordering::Less)).is_ok(),
            Lookup::Range { low, high } => {
                let above = low.as_ref().is_none_or(|(low, inclusive)| match compare(key, low) {
                    Some(Ordering::Greater) => true,
                    Some(Ordering::Equal) => *inclusive,
                    _ => false,
                });
                above
                    && high.as_ref().is_none_or(|(high, inclusive)| match compare(key, high) {
                        Some(Ordering::Less) => true,
                        Some(Ordering::Equal) => *inclusive,
                        _ => false,
                    })
            }
            Lookup::Prefix(text) => matches!(key, Key::Text(key) if key.starts_with(text.as_str())),
            Lookup::Nothing | Lookup::Nulls => false,
        }
    }
}

#[derive(Debug)]
struct Page {
    /// The page's lowest value.
    first: Key,
    entries: u64,
    section: SectionRef,
}

/// The index of the rows one write added: the file's own rows, or those of one append (spec 8.3).
#[derive(Debug)]
struct Segment {
    /// The section id of its directory; a page's is `<id>/page/<n>`, the null rows' `<id>/nulls`.
    id: String,
    pages: Vec<Page>,
    nulls: Option<SectionRef>,
}

/// A column's sorted index: every segment of it.
#[derive(Debug)]
pub(crate) struct SortedIndex {
    column_type: Type,
    /// Whether the file may hold pages in encoding 1 (reader feature `index-deltas`).
    deltas: bool,
    segments: Vec<Segment>,
}

impl SortedIndex {
    pub(crate) fn new(column_type: Type, deltas: bool) -> SortedIndex {
        SortedIndex {
            column_type,
            deltas,
            segments: Vec::new(),
        }
    }

    /// Adds a segment from its directory, whose section id is `id`.
    pub(crate) fn add(&mut self, id: String, directory: IndexDirectory) -> Result<()> {
        let mut pages = Vec::with_capacity(directory.pages.len());
        for ((section, first), entries) in directory.pages.iter().zip(&directory.first_keys).zip(&directory.entry_counts) {
            // Every page has a first key: for text, no bytes are the empty text (in statistics they mean "no bound").
            let first = if self.column_type == Type::String {
                Key::Text(std::str::from_utf8(first).map_err(|_| bad("Text is not valid UTF-8"))?.to_string())
            } else {
                bound(self.column_type, first)?.ok_or_else(|| bad("Index page has no first key"))?
            };
            pages.push(Page {
                first,
                entries: *entries,
                section: *section,
            });
        }
        self.segments.push(Segment {
            id,
            pages,
            nulls: directory.nulls,
        });
        Ok(())
    }

    /// The bytes of the file a lookup reads, from the directories alone.
    pub(crate) fn cost(&self, lookup: &Lookup) -> u64 {
        self.segments
            .iter()
            .map(|segment| match lookup {
                Lookup::Nulls => segment.nulls.map_or(0, |r| u64::from(r.length)),
                _ => segment.pages_for(lookup).iter().map(|i| u64::from(segment.pages[*i].section.length)).sum(),
            })
            .sum()
    }

    /// The ids of the rows a lookup selects, in order, each once. `load` reads a section by its id and place.
    pub(crate) fn rows(&self, lookup: &Lookup, load: &dyn Fn(&str, SectionRef) -> Result<Vec<u8>>) -> Result<Vec<u64>> {
        let mut ids = Vec::new();
        for segment in &self.segments {
            if *lookup == Lookup::Nulls {
                if let Some(r) = segment.nulls {
                    ids.extend(decode_postings(&load(&format!("{}/nulls", segment.id), r)?, "Index null postings")?);
                }
                continue;
            }
            for i in segment.pages_for(lookup) {
                let page = &segment.pages[i];
                let raw = load(&format!("{}/page/{i}", segment.id), page.section)?;
                read_page(&raw, self.column_type, self.deltas, page.entries, |key| lookup.holds(key), &mut ids)?;
            }
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }
}

impl Segment {
    /// The last page whose first value is at or below `value`: the only page that can hold it.
    fn page_for(&self, value: &Key) -> Option<usize> {
        self.pages
            .partition_point(|page| compare(&page.first, value) != Some(Ordering::Greater))
            .checked_sub(1)
    }

    /// The pages a lookup reads, in order.
    fn pages_for(&self, lookup: &Lookup) -> Vec<usize> {
        let Some(last) = self.pages.len().checked_sub(1) else { return Vec::new() };
        match lookup {
            Lookup::Eq(value) => self.page_for(value).into_iter().collect(),
            Lookup::In(values) => {
                // The values are in order, and so are their pages.
                let mut pages: Vec<usize> = values.iter().filter_map(|value| self.page_for(value)).collect();
                pages.dedup();
                pages
            }
            Lookup::Range { low, high } => {
                let from = low.as_ref().map_or(0, |(low, _)| self.page_for(low).unwrap_or(0));
                match high {
                    None => (from..=last).collect(),
                    Some((high, _)) => self.page_for(high).map_or(Vec::new(), |to| (from..=to).collect()),
                }
            }
            Lookup::Prefix(text) => {
                // Values that start with the text follow one another: while the next page may still start with it.
                let from = self.page_for(&Key::Text(text.clone())).unwrap_or(0);
                let mut to = from;
                while to < last && matches!(&self.pages[to + 1].first, Key::Text(first) if first.starts_with(text.as_str())) {
                    to += 1;
                }
                (from..=to).collect()
            }
            Lookup::Nothing | Lookup::Nulls => Vec::new(),
        }
    }
}

/// A section that lists row ids (deleted rows, an index's null rows): an encoding byte, a count, then the ids as
/// differences.
pub(crate) fn decode_postings(raw: &[u8], what: &str) -> Result<Vec<u64>> {
    let mut r = ByteReader::new(raw);
    let encoding = r.byte()?;
    if encoding != 0 {
        return Err(bad(format!("{what} uses encoding {encoding}, which this reader does not support")));
    }
    let mut ids = Vec::new();
    read_postings(&mut r, None, Some(&mut ids))?;
    if !r.eof() {
        return Err(bad(format!("{what} has trailing bytes")));
    }
    Ok(ids)
}

/// Reads one entry's row ids, and returns the first of them. With `previous_first` (a page in encoding 1) there is
/// at least one id, and the first is a difference from the entry before. The ids are added to `keep`, or only passed
/// over without it.
fn read_postings(r: &mut ByteReader, previous_first: Option<u64>, mut keep: Option<&mut Vec<u64>>) -> Result<u64> {
    let count = r.var_uint()?;
    // Each id takes at least one byte: a larger count is damage, caught before making room for it.
    if count > r.remaining() as u64 || (previous_first.is_some() && count == 0) {
        return Err(bad("Postings are truncated"));
    }
    let out_of_range = || bad("A row id is out of range");
    if let Some(keep) = keep.as_deref_mut() {
        keep.reserve(count as usize);
    }
    let mut first = 0;
    let mut previous: u64 = 0;
    for k in 0..count {
        previous = match previous_first {
            Some(before) if k == 0 => before.checked_add_signed(r.var_int()?),
            _ => previous.checked_add(r.var_uint()?),
        }
        .filter(|id| *id <= MAX_SAFE)
        .ok_or_else(out_of_range)?;
        if k == 0 {
            first = previous;
        }
        if let Some(keep) = keep.as_deref_mut() {
            keep.push(previous);
        }
    }
    Ok(first)
}

/// Walks a page of a sorted index and adds to `ids` the row ids of every value `wanted` accepts. The whole page is
/// read, so that damage anywhere in it is found: it must hold `entries` values and nothing after them.
fn read_page(raw: &[u8], column_type: Type, deltas: bool, entries: u64, wanted: impl Fn(&Key) -> bool, ids: &mut Vec<u64>) -> Result<()> {
    let mut r = ByteReader::new(raw);
    let encoding = r.byte()?;
    let compact = deltas && encoding == 1;
    if encoding != 0 && !compact {
        return Err(bad(format!("Index page uses encoding {encoding}, which this reader does not support")));
    }
    let count = r.var_uint()?;
    if count > r.remaining() as u64 {
        return Err(bad("Index page is truncated"));
    }
    if count != entries {
        return Err(bad("Index page does not match its directory"));
    }
    // One value is in memory at a time; a text's bytes are kept for the next, which may share its start.
    let mut key = Key::Text(String::new());
    let mut text: Vec<u8> = Vec::new();
    let mut previous_first = 0;
    for k in 0..count {
        match column_type {
            Type::Int | Type::DateTime => {
                let value = match &key {
                    Key::Int(previous) | Key::DateTime(previous) if compact && k > 0 => {
                        let step = r.var_uint()?;
                        if step == 0 {
                            return Err(bad("Index page keys are not ascending"));
                        }
                        previous.checked_add_unsigned(step).ok_or_else(|| bad("An index key is out of range"))?
                    }
                    _ => r.var_int()?,
                };
                key = if column_type == Type::Int { Key::Int(value) } else { Key::DateTime(value) };
            }
            Type::String => {
                // What it shares is in the text before, not in the bytes still to read: it may be more than those.
                let shared = if compact { r.var_uint()? } else { 0 };
                let rest = r.var_len()?;
                if shared > text.len() as u64 {
                    return Err(bad("Index page is truncated"));
                }
                text.truncate(shared as usize);
                text.extend_from_slice(r.bytes(rest)?);
                let value = std::str::from_utf8(&text).map_err(|_| bad("Text is not valid UTF-8"))?;
                if let Key::Text(held) = &mut key {
                    held.clear();
                    held.push_str(value);
                }
            }
            Type::Bool => key = Key::Bool(r.byte()? != 0),
            Type::Float => key = Key::Float(r.f64()?),
            Type::Decimal => key = Key::Decimal(decimal::read_decimal(&mut r)?),
            Type::Binary | Type::Json | Type::List | Type::Object => return Err(bad("A sorted index on a column that has no order")),
        }
        let keep = wanted(&key).then_some(&mut *ids);
        previous_first = read_postings(&mut r, compact.then_some(previous_first), keep)?;
    }
    if !r.eof() {
        return Err(bad("Index page has trailing bytes"));
    }
    Ok(())
}

/// The distinct runs of three UTF-16 code units of a text, in order (spec 8.2): `A` to `Z` are taken as `a` to `z`
/// and nothing else is changed, so that every library makes the same index. A run is held as one number, whose
/// order is the order of the code units. Empty for a text of fewer than three code units.
pub(crate) fn trigrams(text: &str) -> Vec<u64> {
    let units: Vec<u64> = text
        .encode_utf16()
        .map(|unit| u64::from(if (0x41..=0x5a).contains(&unit) { unit + 32 } else { unit }))
        .collect();
    let mut grams: Vec<u64> = units.windows(3).map(|w| (w[0] << 32) | (w[1] << 16) | w[2]).collect();
    grams.sort_unstable();
    grams.dedup();
    grams
}

/// What one segment of a trigram index says about a search.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Found {
    /// The ids of the rows that hold every one of the runs, in order: every row that may hold the text.
    pub rows: Vec<u64>,
    /// How many rows hold the rarest of the runs: `rows` is no longer than this.
    pub rarest: u64,
    /// From the first of those rows to the last, both counted.
    pub span: u64,
}

/// Looks `grams` (from [`trigrams`], not empty) up in a trigram index section. The whole section is walked, so that
/// damage anywhere in it is found, but row ids are made only for the rarest run; the other runs' are compared with
/// them as they are read.
pub(crate) fn search_trigrams(raw: &[u8], grams: &[u64]) -> Result<Found> {
    let mut r = ByteReader::new(raw);
    let encoding = r.byte()?;
    if encoding != 0 {
        return Err(bad(format!("Trigram index uses encoding {encoding}, which this reader does not support")));
    }
    let count = r.var_uint()?;
    // A run takes six bytes and its row ids at least one.
    if count > (r.remaining() / 7) as u64 {
        return Err(bad("Trigram index is truncated"));
    }
    // Where the row ids of each run asked for start, and how many there are.
    let mut lists: Vec<Option<(usize, u64)>> = vec![None; grams.len()];
    for _ in 0..count {
        let b = r.bytes(6)?;
        let unit = |k: usize| u64::from(u16::from_le_bytes([b[k], b[k + 1]]));
        let gram = (unit(0) << 32) | (unit(2) << 16) | unit(4);
        let at = r.pos();
        let ids = r.var_uint()?;
        if ids > r.remaining() as u64 {
            return Err(bad("Postings are truncated"));
        }
        if let Ok(k) = grams.binary_search(&gram) {
            lists[k] = Some((at, ids));
        }
        // Past the ids without making them: each ends at a byte whose high bit is clear.
        let mut left = ids;
        while left > 0 {
            if r.byte()? & 0x80 == 0 {
                left -= 1;
            }
        }
    }
    if !r.eof() {
        return Err(bad("Trigram index has trailing bytes"));
    }
    // A run that no row holds: no row holds the text.
    let Some(mut lists) = lists.into_iter().collect::<Option<Vec<(usize, u64)>>>() else {
        return Ok(Found::default());
    };
    lists.sort_by_key(|(_, ids)| *ids);
    let Some(((at, rarest), others)) = lists.split_first() else {
        return Ok(Found::default());
    };
    // From the rarest run, so the ids kept are fewest; the other runs' ids only narrow them.
    let mut rows = Vec::new();
    read_postings(&mut ByteReader::at(raw, *at), None, Some(&mut rows))?;
    let span = match (rows.first(), rows.last()) {
        (Some(first), Some(last)) => last - first + 1,
        _ => 0,
    };
    for (at, _) in others {
        if rows.is_empty() {
            break;
        }
        let mut r = ByteReader::at(raw, *at);
        let (mut kept, mut j, mut id) = (0, 0, 0u64);
        for _ in 0..r.var_uint()? {
            id = id
                .checked_add(r.var_uint()?)
                .filter(|id| *id <= MAX_SAFE)
                .ok_or_else(|| bad("A row id is out of range"))?;
            while j < rows.len() && rows[j] < id {
                j += 1;
            }
            if j == rows.len() {
                break;
            }
            if rows[j] == id {
                rows[kept] = id;
                kept += 1;
                j += 1;
            }
        }
        rows.truncate(kept);
    }
    Ok(Found { rows, rarest: *rarest, span })
}

/// The ids that are in both lists; each list in order.
pub(crate) fn intersect(a: &[u64], b: &[u64]) -> Vec<u64> {
    let (mut i, mut j) = (0, 0);
    let mut both = Vec::new();
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            Ordering::Less => i += 1,
            Ordering::Greater => j += 1,
            Ordering::Equal => {
                both.push(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
    both
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows_of(raw: &[u8], column_type: Type, deltas: bool, entries: u64, lookup: &Lookup) -> Result<Vec<u64>> {
        let mut ids = Vec::new();
        read_page(raw, column_type, deltas, entries, |key| lookup.holds(key), &mut ids)?;
        Ok(ids)
    }

    #[test]
    fn a_page_of_numbers_in_both_encodings() {
        // 5 -> rows 1, 4; 7 -> row 2; 20 -> rows 0, 3.
        let plain = [0, 3, 10, 2, 1, 3, 14, 1, 2, 40, 2, 0, 3];
        // The same, with values and first row ids as differences: 5, +2, +13; rows +1 (then +3), +1, -2 (then +3).
        let compact = [1, 3, 10, 2, 2, 3, 2, 1, 2, 13, 2, 3, 3];
        for (raw, deltas) in [(&plain[..], false), (&plain[..], true), (&compact[..], true)] {
            let rows = |lookup: &Lookup| rows_of(raw, Type::Int, deltas, 3, lookup).unwrap();
            assert_eq!(rows(&Lookup::Eq(Key::Int(5))), [1, 4]);
            assert_eq!(rows(&Lookup::Eq(Key::Int(6))), [0u64; 0]);
            assert_eq!(rows(&Lookup::In(vec![Key::Int(7), Key::Int(20)])), [2, 0, 3]);
            let range = |low, high| Lookup::Range {
                low: Some((Key::Int(5), low)),
                high: Some((Key::Int(20), high)),
            };
            assert_eq!(rows(&range(true, false)), [1, 4, 2]);
            assert_eq!(rows(&range(false, true)), [2, 0, 3]);
            assert_eq!(rows(&Lookup::Range { low: None, high: None }), [1, 4, 2, 0, 3]);
        }
        // Encoding 1 only in a file that lists the feature; and the directory's count must be the page's.
        assert!(rows_of(&compact, Type::Int, false, 3, &Lookup::Nothing).is_err());
        assert!(rows_of(&plain, Type::Int, false, 2, &Lookup::Nothing).is_err());
    }

    #[test]
    fn a_page_of_text_in_both_encodings() {
        // "ab" -> row 0; "abc" -> row 2; "b" -> row 1.
        let plain = [0, 3, 2, b'a', b'b', 1, 0, 3, b'a', b'b', b'c', 1, 2, 1, b'b', 1, 1];
        let compact = [1, 3, 0, 2, b'a', b'b', 1, 0, 2, 1, b'c', 1, 4, 0, 1, b'b', 1, 1];
        for (raw, deltas) in [(&plain[..], false), (&compact[..], true)] {
            let rows = |lookup: &Lookup| rows_of(raw, Type::String, deltas, 3, lookup).unwrap();
            assert_eq!(rows(&Lookup::Prefix("ab".into())), [0, 2]);
            assert_eq!(rows(&Lookup::Eq(Key::Text("abc".into()))), [2]);
            assert_eq!(rows(&Lookup::Prefix(String::new())), [0, 2, 1]);
        }
    }

    /// A text may share more bytes with the one before it than the page has left.
    #[test]
    fn the_last_texts_of_a_compact_page_share_a_long_start() {
        // "account 1" -> row 0; "account 2" -> row 1.
        let page = [&[1, 2, 0, 9][..], b"account 1", &[1, 0, 8, 1, b'2', 1, 2]].concat();
        let rows = |page: &[u8]| rows_of(page, Type::String, true, 2, &Lookup::Eq(Key::Text("account 2".into())));
        assert_eq!(rows(&page).unwrap(), [1]);
        // More than the text before has, and more bytes of its own than are left, are damage.
        for (at, value) in [(15, 10), (16, 4)] {
            let mut damaged = page.clone();
            damaged[at] = value;
            assert!(rows(&damaged).is_err(), "{at}");
        }
    }

    #[test]
    fn a_damaged_page_is_refused() {
        let page = [0, 3, 10, 2, 1, 3, 14, 1, 2, 40, 2, 0, 3];
        let all = Lookup::Range { low: None, high: None };
        assert!(rows_of(&page, Type::Int, false, 3, &all).is_ok());
        for cut in 0..page.len() {
            assert!(rows_of(&page[..cut], Type::Int, false, 3, &all).is_err(), "cut at {cut}");
        }
        let mut longer = page.to_vec();
        longer.push(0);
        assert!(rows_of(&longer, Type::Int, false, 3, &all).is_err());
        // An encoding this reader does not know; values that do not ascend; a row id below zero.
        assert!(rows_of(&[2, 0], Type::Int, true, 0, &all).is_err());
        assert!(rows_of(&[1, 2, 10, 1, 0, 0, 1, 0], Type::Int, true, 2, &all).is_err());
        assert!(rows_of(&[1, 1, 10, 1, 1], Type::Int, true, 1, &all).is_err());
    }

    #[test]
    fn three_characters_at_a_time() {
        let gram = |text: &str| {
            let units: Vec<u64> = text.encode_utf16().map(u64::from).collect();
            (units[0] << 32) | (units[1] << 16) | units[2]
        };
        assert_eq!(trigrams("ab"), [0u64; 0]);
        assert_eq!(trigrams("AbC"), [gram("abc")]);
        // In order, each once; only A to Z are folded, and a character outside the first plane is two units.
        assert_eq!(trigrams("abab"), [gram("aba"), gram("bab")]);
        assert_eq!(trigrams("ÀB1"), [gram("Àb1")]);
        assert_eq!(trigrams("a👋").len(), 1);
    }

    #[test]
    fn a_trigram_index_section() {
        fn entry(out: &mut Vec<u8>, text: &str, count: u8, ids: &[u8]) {
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            out.push(count);
            out.extend_from_slice(ids);
        }
        // "abc" in rows 1, 4, 9; "bcd" in rows 4, 5, 9, 200; "cde" in row 9. Ids are written as differences.
        let mut raw = vec![0, 3];
        entry(&mut raw, "abc", 3, &[1, 3, 5]);
        entry(&mut raw, "bcd", 4, &[4, 1, 4, 0xbf, 0x01]);
        entry(&mut raw, "cde", 1, &[9]);
        let found = |text: &str| search_trigrams(&raw, &trigrams(text)).unwrap();
        assert_eq!(
            found("abc"),
            Found {
                rows: vec![1, 4, 9],
                rarest: 3,
                span: 9
            }
        );
        assert_eq!(found("ABCD").rows, [4, 9]);
        assert_eq!(found("bcd").rows, [4, 5, 9, 200]);
        assert_eq!(
            found("abcde"),
            Found {
                rows: vec![9],
                rarest: 1,
                span: 1
            }
        );
        // Three characters that no row holds.
        assert_eq!(found("abcx"), Found::default());
        // Damage: cut short at every byte, a byte too many, an encoding this reader does not know.
        for cut in 0..raw.len() {
            assert!(search_trigrams(&raw[..cut], &trigrams("abc")).is_err(), "cut at {cut}");
        }
        let mut longer = raw.clone();
        longer.push(0);
        assert!(search_trigrams(&longer, &trigrams("abc")).is_err());
        raw[0] = 1;
        assert!(search_trigrams(&raw, &trigrams("abc")).is_err());
    }

    #[test]
    fn lists_of_row_ids() {
        assert_eq!(decode_postings(&[0, 3, 2, 1, 4], "Rows").unwrap(), [2, 3, 7]);
        assert_eq!(decode_postings(&[0, 0], "Rows").unwrap(), [0u64; 0]);
        assert!(decode_postings(&[1, 0], "Rows").is_err());
        assert!(decode_postings(&[0, 3, 2, 1], "Rows").is_err());
        assert!(decode_postings(&[0, 1, 2, 9], "Rows").is_err());
        assert_eq!(intersect(&[1, 3, 5, 9], &[0, 3, 4, 9, 12]), [3, 9]);
    }
}
