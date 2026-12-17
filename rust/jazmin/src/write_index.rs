//! Building a table's indexes while its rows are written (spec 8): a sorted index, its entries cut into pages, and
//! a trigram index.
//!
//! A sorted index keeps a pair for every row that is not null, the key and the row's number, and sorts them when
//! the file is finished: 16 bytes a row for numbers, dates and booleans, and for text 12 bytes a row beside each
//! distinct text once, all of them in one run of bytes. Nothing is written to a temporary file: the pairs of a
//! table are in memory until then.

use std::cmp::Ordering;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;

use crate::decimal::compare_text;
use crate::value::{Type, Value};
use crate::writer::{put_blob, put_decimal_key, put_var_int, put_var_uint, text_order};

/// A page of a sorted index is ended once its entries are this many bytes (spec 8.1, informative).
pub(crate) const PAGE_BYTES: usize = 64 * 1024;

/// Ascending row numbers as they are written (spec 8): the first, then each one's difference from the one before.
#[derive(Default)]
pub(crate) struct Postings {
    bytes: Vec<u8>,
    count: u64,
    last: u64,
}

impl Postings {
    /// Adds a row, at or after the last one added; the same row again is passed over.
    pub(crate) fn add(&mut self, row: u64) {
        if self.count > 0 && row == self.last {
            return;
        }
        put_var_uint(&mut self.bytes, row - self.last);
        self.count += 1;
        self.last = row;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn write(&self, out: &mut Vec<u8>) {
        put_var_uint(out, self.count);
        out.extend_from_slice(&self.bytes);
    }

    /// A section of these rows alone (the null cells of a sorted index): the encoding byte, then the rows.
    pub(crate) fn section(&self) -> Vec<u8> {
        let mut out = vec![0];
        self.write(&mut out);
        out
    }
}

/// A float as an integer in the same order, negative zero as zero. What is not a number has no place in it.
fn float_key(v: f64) -> i64 {
    let bits = (if v == 0.0 { 0.0 } else { v }).to_bits() as i64;
    if bits < 0 {
        bits ^ i64::MAX
    } else {
        bits
    }
}

fn key_float(key: i64) -> f64 {
    f64::from_bits((if key < 0 { key ^ i64::MAX } else { key }) as u64)
}

/// A decimal with one text for each value (spec 5.2): no zeros that lead or that end the fraction, zero unsigned.
fn put_decimal_text(key: &mut Vec<u8>, text: &str) {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let (whole, fraction) = (whole.trim_start_matches('0'), fraction.trim_end_matches('0'));
    if text.starts_with('-') && !(whole.is_empty() && fraction.is_empty()) {
        key.push(b'-');
    }
    key.extend_from_slice(if whole.is_empty() { "0" } else { whole }.as_bytes());
    if !fraction.is_empty() {
        key.push(b'.');
        key.extend_from_slice(fraction.as_bytes());
    }
}

/// Distinct texts, numbered from 0 as they are first seen. They are kept end to end in one run of bytes, found
/// again through a table of their numbers: a text costs its bytes and some 16 more, with no memory of its own.
struct Texts {
    bytes: Vec<u8>,
    /// Where each text ends in `bytes`; it starts where the one before it ends.
    ends: Vec<usize>,
    /// Open addressing: a text's number and one, at the first free place from its hash on; 0 is free. Its length
    /// is a power of two and it is never more than three quarters full.
    table: Vec<u32>,
    /// With keys of this builder alone, so that nobody can choose texts that all land in one place.
    hasher: RandomState,
}

impl Texts {
    fn new() -> Texts {
        Texts {
            bytes: Vec::new(),
            ends: Vec::new(),
            table: vec![0; 64],
            hasher: RandomState::new(),
        }
    }

    fn get(&self, id: usize) -> &[u8] {
        &self.bytes[if id == 0 { 0 } else { self.ends[id - 1] }..self.ends[id]]
    }

    /// The first free place for a hash.
    fn free(table: &[u32], hash: u64) -> usize {
        let mask = table.len() - 1;
        let mut at = hash as usize & mask;
        while table[at] != 0 {
            at = (at + 1) & mask;
        }
        at
    }

    /// The number of the text that `put` writes: the one it had, or the next.
    fn intern(&mut self, put: impl FnOnce(&mut Vec<u8>)) -> u32 {
        let start = self.bytes.len();
        put(&mut self.bytes);
        let hash = self.hasher.hash_one(&self.bytes[start..]);
        let mask = self.table.len() - 1;
        let mut at = hash as usize & mask;
        while self.table[at] != 0 {
            let id = self.table[at] - 1;
            if self.get(id as usize) == &self.bytes[start..] {
                self.bytes.truncate(start);
                return id;
            }
            at = (at + 1) & mask;
        }
        let id = self.ends.len() as u32;
        self.ends.push(self.bytes.len());
        self.table[at] = id + 1;
        if self.ends.len() * 4 > self.table.len() * 3 {
            let mut table = vec![0u32; self.table.len() * 2];
            for known in 0..self.ends.len() {
                let at = Texts::free(&table, self.hasher.hash_one(self.get(known)));
                table[at] = known as u32 + 1;
            }
            self.table = table;
        }
        id
    }
}

enum Keys {
    /// `bool`, `int`, `datetime` and `float`: the key as an integer in the keys' order, and the row.
    Fixed(Vec<(i64, u64)>),
    /// `string` and `decimal`: each distinct text once, and its number with the row.
    Text { texts: Texts, pairs: Vec<(u32, u64)> },
}

/// A sorted index being built (spec 8.1).
pub(crate) struct SortedBuilder {
    column_type: Type,
    keys: Keys,
    pub(crate) nulls: Postings,
}

/// A page of a sorted index: its first key in key form (spec 6.5), how many entries it holds, and its bytes.
pub(crate) struct Page {
    pub(crate) first: Vec<u8>,
    pub(crate) count: u64,
    pub(crate) raw: Vec<u8>,
}

impl SortedBuilder {
    pub(crate) fn new(column_type: Type) -> SortedBuilder {
        SortedBuilder {
            column_type,
            keys: match column_type {
                Type::String | Type::Decimal => Keys::Text {
                    texts: Texts::new(),
                    pairs: Vec::new(),
                },
                _ => Keys::Fixed(Vec::new()),
            },
            nulls: Postings::default(),
        }
    }

    /// Adds a row's value, which the writer has checked is of the column's type. Rows come in rising order.
    pub(crate) fn add(&mut self, row: u64, value: &Value) {
        match (value, &mut self.keys) {
            (Value::Null, _) => self.nulls.add(row),
            (Value::Bool(v), Keys::Fixed(pairs)) => pairs.push((i64::from(*v), row)),
            (Value::Int(v) | Value::DateTime(v), Keys::Fixed(pairs)) => pairs.push((*v, row)),
            // What is not a number is equal to nothing, and is not indexed.
            (Value::Float(v), Keys::Fixed(pairs)) if !v.is_nan() => pairs.push((float_key(*v), row)),
            (Value::String(v), Keys::Text { texts, pairs }) => pairs.push((texts.intern(|key| key.extend_from_slice(v.as_bytes())), row)),
            (Value::Decimal(v), Keys::Text { texts, pairs }) => pairs.push((texts.intern(|key| put_decimal_text(key, v)), row)),
            _ => {}
        }
    }

    /// The index's pages, in order, each given to `emit` as it is made: the distinct keys in rising order, each with
    /// its rows. An index of no keys has no page.
    pub(crate) fn pages<E>(self, page_bytes: usize, mut emit: impl FnMut(Page) -> Result<(), E>) -> Result<(), E> {
        let column_type = self.column_type;
        let mut body: Vec<u8> = Vec::new();
        let mut first: Vec<u8> = Vec::new();
        let mut count = 0u64;
        // An entry: the key as a page holds it (text with its length), then its rows.
        let mut entry = |key: &dyn Fn(&mut Vec<u8>, bool), rows: &mut dyn Iterator<Item = u64>, emit: &mut dyn FnMut(Page) -> Result<(), E>| {
            if count == 0 {
                first.clear();
                key(&mut first, true);
            }
            key(&mut body, false);
            let mut postings = Postings::default();
            for row in rows {
                postings.add(row);
            }
            postings.write(&mut body);
            count += 1;
            if body.len() >= page_bytes {
                let mut raw = Vec::with_capacity(body.len() + 11);
                raw.push(0);
                put_var_uint(&mut raw, count);
                raw.extend_from_slice(&body);
                let page = Page {
                    first: std::mem::take(&mut first),
                    count,
                    raw,
                };
                body.clear();
                count = 0;
                return emit(page);
            }
            Ok(())
        };
        match self.keys {
            Keys::Fixed(mut pairs) => {
                pairs.sort_unstable();
                let mut at = 0;
                while at < pairs.len() {
                    let key = pairs[at].0;
                    let end = at + pairs[at..].partition_point(|pair| pair.0 == key);
                    let put = |out: &mut Vec<u8>, _bound: bool| match column_type {
                        Type::Bool => out.push(key as u8),
                        Type::Float => out.extend_from_slice(&key_float(key).to_le_bytes()),
                        _ => put_var_int(out, key),
                    };
                    entry(&put, &mut pairs[at..end].iter().map(|pair| pair.1), &mut emit)?;
                    at = end;
                }
            }
            Keys::Text { texts: known, mut pairs } => {
                let decimal = column_type == Type::Decimal;
                // The table that found the texts is done with. They were each text, so together they are text.
                let Texts { bytes, ends, .. } = known;
                let all = String::from_utf8(bytes).unwrap_or_default();
                // Each text's place among them all, then the pairs in that order.
                let mut texts: Vec<(&str, u32)> = Vec::with_capacity(ends.len());
                let mut start = 0;
                for (id, end) in ends.iter().enumerate() {
                    texts.push((&all[start..*end], id as u32));
                    start = *end;
                }
                drop(ends);
                texts.sort_unstable_by(|a, b| if decimal { compare_text(a.0, b.0) } else { text_order(a.0, b.0) });
                let mut rank = vec![0u32; texts.len()];
                for (place, (_, id)) in texts.iter().enumerate() {
                    rank[*id as usize] = place as u32;
                }
                for pair in &mut pairs {
                    pair.0 = rank[pair.0 as usize];
                }
                pairs.sort_unstable();
                let mut at = 0;
                while at < pairs.len() {
                    let place = pairs[at].0;
                    let end = at + pairs[at..].partition_point(|pair| pair.0 == place);
                    let text = texts[place as usize].0;
                    let put = |out: &mut Vec<u8>, bound: bool| {
                        if decimal {
                            put_decimal_key(out, text);
                        } else if bound {
                            out.extend_from_slice(text.as_bytes());
                        } else {
                            put_blob(out, text.as_bytes());
                        }
                    };
                    entry(&put, &mut pairs[at..end].iter().map(|pair| pair.1), &mut emit)?;
                    at = end;
                }
            }
        }
        if count > 0 {
            let mut raw = Vec::with_capacity(body.len() + 11);
            raw.push(0);
            put_var_uint(&mut raw, count);
            raw.extend_from_slice(&body);
            emit(Page { first, count, raw })?;
        }
        Ok(())
    }
}

/// A trigram index being built (spec 8.2): for each run of three UTF-16 code units of a text, with `A` to `Z` as
/// `a` to `z`, the rows whose text holds it.
#[derive(Default)]
pub(crate) struct TrigramBuilder {
    grams: HashMap<u64, Postings>,
    units: Vec<u16>,
}

impl TrigramBuilder {
    pub(crate) fn add(&mut self, row: u64, value: &Value) {
        let Value::String(text) = value else {
            return;
        };
        self.units.clear();
        self.units
            .extend(text.encode_utf16().map(|unit| if (65..=90).contains(&unit) { unit + 32 } else { unit }));
        for gram in self.units.windows(3) {
            let key = (u64::from(gram[0]) << 32) | (u64::from(gram[1]) << 16) | u64::from(gram[2]);
            self.grams.entry(key).or_default().add(row);
        }
    }

    /// The index's one section: the runs in rising order, each with its rows.
    pub(crate) fn section(self) -> Vec<u8> {
        let mut grams: Vec<(u64, Postings)> = self.grams.into_iter().collect();
        grams.sort_unstable_by_key(|(key, _)| *key);
        let mut out = vec![0];
        put_var_uint(&mut out, grams.len() as u64);
        for (key, postings) in &grams {
            for shift in [32, 16, 0] {
                out.extend_from_slice(&((key >> shift) as u16).to_le_bytes());
            }
            postings.write(&mut out);
        }
        out
    }
}

/// The order of two values of one column in a table's sort order (spec 6.7, 5.2): nulls first; a float that is not
/// a number is in its place wherever it is.
pub(crate) fn sort_order(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Int(a), Value::Int(b)) | (Value::DateTime(a), Value::DateTime(b)) => a.cmp(b),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (Value::String(a), Value::String(b)) => text_order(a, b),
        (Value::Decimal(a), Value::Decimal(b)) => compare_text(a, b),
        _ => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_keep_their_order_as_integers() {
        let floats = [
            f64::NEG_INFINITY,
            -1e300,
            -2.5,
            -f64::MIN_POSITIVE,
            0.0,
            f64::MIN_POSITIVE,
            1.0,
            1.5,
            1e300,
            f64::INFINITY,
        ];
        for pair in floats.windows(2) {
            assert!(float_key(pair[0]) < float_key(pair[1]), "{pair:?}");
        }
        for v in floats {
            assert_eq!(key_float(float_key(v)).to_bits(), v.to_bits());
        }
        assert_eq!(float_key(-0.0), float_key(0.0));
        assert_eq!(key_float(float_key(-0.0)).to_bits(), 0.0f64.to_bits());
    }

    #[test]
    fn a_decimal_has_one_key_for_each_value() {
        for (text, key) in [
            ("12.50", "12.5"),
            ("12.0", "12"),
            ("007", "7"),
            ("-0.00", "0"),
            ("0", "0"),
            ("-0.10", "-0.1"),
            ("0.05", "0.05"),
            ("-3", "-3"),
        ] {
            let mut made = Vec::new();
            put_decimal_text(&mut made, text);
            assert_eq!(String::from_utf8(made).unwrap(), key);
        }
    }

    #[test]
    fn texts_are_numbered_as_first_seen() {
        let mut texts = Texts::new();
        let word = |n: usize| format!("word {}", n * 7 % 5000);
        // More than the table starts with, so that it grows; each word several times; the empty text is a text.
        for n in 0..20_000 {
            let id = texts.intern(|key| key.extend_from_slice(word(n).as_bytes()));
            assert_eq!(id as usize, n % 5000, "{n}");
        }
        assert_eq!(texts.intern(|_| {}), 5000);
        assert_eq!(texts.intern(|_| {}), 5000);
        assert_eq!(texts.intern(|key| key.extend_from_slice(b"word 7")), 1);
        assert_eq!(texts.ends.len(), 5001);
        assert_eq!(texts.get(1), b"word 7");
        assert_eq!(texts.get(5000), b"");
        assert_eq!(texts.bytes.len(), (0..5000).map(|n| word(n).len()).sum::<usize>());
        assert!(texts.table.len() >= 8192 && texts.table.len() <= 16384, "{}", texts.table.len());
    }

    #[test]
    fn postings_are_the_first_row_and_differences() {
        let mut postings = Postings::default();
        for row in [3, 3, 4, 300] {
            postings.add(row);
        }
        assert_eq!(postings.section(), [0, 3, 3, 1, 0xa8, 0x02]);
        assert!(Postings::default().is_empty());
    }

    #[test]
    fn a_sorted_index_is_cut_into_pages_of_distinct_keys() {
        let pages = |builder: SortedBuilder, page_bytes: usize| {
            let mut pages = Vec::new();
            builder
                .pages(page_bytes, |page| {
                    pages.push((page.first, page.count, page.raw));
                    Ok::<(), ()>(())
                })
                .unwrap();
            pages
        };
        // Keys 5, 5, 7, -1 in rows 0 to 3, and a null: -1 [3], 5 [0, 1], 7 [2], in pages of two entries.
        let mut builder = SortedBuilder::new(Type::Int);
        for (row, value) in [Value::Int(5), Value::Int(5), Value::Int(7), Value::Int(-1), Value::Null].iter().enumerate() {
            builder.add(row as u64, value);
        }
        assert_eq!(builder.nulls.section(), [0, 1, 4]);
        assert_eq!(
            pages(builder, 5),
            [(vec![1], 2, vec![0, 2, 1, 1, 3, 10, 2, 0, 1]), (vec![14], 1, vec![0, 1, 14, 1, 2])]
        );
        // One page when there is room; none for no keys.
        let mut builder = SortedBuilder::new(Type::Int);
        builder.add(0, &Value::Int(2));
        builder.add(1, &Value::Int(1));
        assert_eq!(pages(builder, PAGE_BYTES), [(vec![2], 2, vec![0, 2, 2, 1, 1, 4, 1, 0])]);
        assert!(pages(SortedBuilder::new(Type::String), PAGE_BYTES).is_empty());
        // A float that is not a number is not indexed; zero is one key, and the keys are in the floats' order.
        let mut builder = SortedBuilder::new(Type::Float);
        for (row, v) in [f64::NAN, 0.0, -0.0, -1.0].iter().enumerate() {
            builder.add(row as u64, &Value::Float(*v));
        }
        let mut expected = vec![0, 2];
        expected.extend_from_slice(&(-1.0f64).to_le_bytes());
        expected.extend_from_slice(&[1, 3]);
        expected.extend_from_slice(&0.0f64.to_le_bytes());
        expected.extend_from_slice(&[2, 1, 1]);
        assert_eq!(pages(builder, PAGE_BYTES), [((-1.0f64).to_le_bytes().to_vec(), 2, expected)]);
        // Text: a page holds a key with its length, the directory without; decimals that are equal are one key.
        let mut builder = SortedBuilder::new(Type::String);
        builder.add(0, &Value::String("b".into()));
        builder.add(1, &Value::String("".into()));
        assert_eq!(pages(builder, PAGE_BYTES), [(vec![], 2, vec![0, 2, 0, 1, 1, 1, b'b', 1, 0])]);
        let mut builder = SortedBuilder::new(Type::Decimal);
        for (row, v) in ["1.50", "1.5", "-2"].iter().enumerate() {
            builder.add(row as u64, &Value::Decimal(v.to_string()));
        }
        let pages = pages(builder, PAGE_BYTES);
        assert_eq!((pages.len(), pages[0].1), (1, 2));
    }

    #[test]
    fn a_trigram_index_holds_each_run_once_in_order() {
        let mut builder = TrigramBuilder::default();
        builder.add(0, &Value::String("ABab".into()));
        builder.add(1, &Value::String("ab".into()));
        builder.add(2, &Value::Null);
        builder.add(3, &Value::String("bab".into()));
        // "abab": aba, bab; "bab": bab.
        assert_eq!(builder.section(), [0, 2, 97, 0, 98, 0, 97, 0, 1, 0, 98, 0, 97, 0, 98, 0, 2, 0, 3]);
    }
}
