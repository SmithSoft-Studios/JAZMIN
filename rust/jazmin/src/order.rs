//! A table's order with other text comparisons (spec 6.7): text ignoring case and accents (`nocase`), with the
//! numbers inside it by value (`natural`), or both.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::unicode_tables::{COMBINING_CLASSES, DECOMPOSITIONS, NONSPACING_MARKS};
use crate::value::Value;
use crate::write_index::sort_order;
use crate::writer::text_order;

/// One key of a table's order (spec 6.7): a column compared as its values are, as in
/// [`WriteOptions::sorted_by`](crate::WriteOptions::sorted_by), or a string column compared ignoring case and accents
/// (`nocase`), with the numbers inside it by value (`natural`), or both. Nulls come first.
///
/// ```
/// let order = vec![jazmin::SortKey::new("region"), jazmin::SortKey::new("name").nocase().natural()];
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SortKey {
    pub column: String,
    /// Compares the column's text as its folded form: decomposed (NFD), without its nonspacing marks, lowercased.
    /// So `apple`, `Banana` and `Émile` are in order.
    pub nocase: bool,
    /// Compares the runs of digits in the column's text by their value: `A2` before `A10`.
    pub natural: bool,
}

impl SortKey {
    /// The column, compared as its values are.
    pub fn new(column: impl Into<String>) -> SortKey {
        SortKey {
            column: column.into(),
            nocase: false,
            natural: false,
        }
    }

    /// The same key, ignoring case and accents.
    #[must_use]
    pub fn nocase(mut self) -> SortKey {
        self.nocase = true;
        self
    }

    /// The same key, with the numbers inside the text by value.
    #[must_use]
    pub fn natural(mut self) -> SortKey {
        self.natural = true;
        self
    }

    /// Whether it compares as `sorted_by` does.
    pub(crate) fn is_plain(&self) -> bool {
        !self.nocase && !self.natural
    }

    pub(crate) fn comparison(&self) -> Comparison {
        Comparison {
            nocase: self.nocase,
            natural: self.natural,
        }
    }
}

/// How an order's keys are named in messages: `region, name (nocase, natural)`.
pub(crate) fn describe(keys: &[SortKey]) -> String {
    let named: Vec<String> = keys
        .iter()
        .map(|key| match (key.nocase, key.natural) {
            (false, false) => key.column.clone(),
            (true, false) => format!("{} (nocase)", key.column),
            (false, true) => format!("{} (natural)", key.column),
            (true, true) => format!("{} (nocase, natural)", key.column),
        })
        .collect();
    named.join(", ")
}

/// How one key compares two values of its column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Comparison {
    nocase: bool,
    natural: bool,
}

impl Comparison {
    /// Two values of the column, nulls first. Values other than text compare as they do in `sorted_by`.
    pub(crate) fn is_plain(self) -> bool {
        !self.nocase && !self.natural
    }

    /// Whether it compares text as its folded form ([`fold`]).
    pub(crate) fn folds(self) -> bool {
        self.nocase
    }

    /// Two texts folded already, for a comparison that folds.
    pub(crate) fn compare_folded(self, a: &str, b: &str) -> Ordering {
        if self.natural {
            natural_order(a, b)
        } else {
            text_order(a, b)
        }
    }

    pub(crate) fn compare(self, a: &Value, b: &Value) -> Ordering {
        match (a, b) {
            (Value::String(a), Value::String(b)) if self.nocase || self.natural => self.compare_text(a, b),
            _ => sort_order(a, b),
        }
    }

    fn compare_text(self, a: &str, b: &str) -> Ordering {
        if !self.natural && a.is_ascii() && b.is_ascii() {
            // Folding ASCII text lowercases it, and its bytes are in the order of its UTF-16 code units.
            return a.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.bytes().map(|c| c.to_ascii_lowercase()));
        }
        let (a, b): (Cow<str>, Cow<str>) = if self.nocase {
            (fold(a).into(), fold(b).into())
        } else {
            (a.into(), b.into())
        };
        if self.natural {
            natural_order(&a, &b)
        } else {
            text_order(&a, &b)
        }
    }
}

/// A text's folded form (spec 6.7, `nocase`): decomposed (Unicode NFD), without its nonspacing marks (General
/// Category Mn), each code point lowercased by its simple lowercase mapping.
pub(crate) fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut chars = Vec::with_capacity(text.len());
    for c in text.chars() {
        decompose(c, &mut chars);
    }
    // Canonical ordering: the marks of each run of them that have a combining class, by class (a stable sort).
    let mut start = 0;
    while start < chars.len() {
        if combining_class(chars[start]) == 0 {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < chars.len() && combining_class(chars[end]) != 0 {
            end += 1;
        }
        if end - start > 1 {
            chars[start..end].sort_by_key(|c| combining_class(*c));
        }
        start = end;
    }
    let mut folded = String::with_capacity(text.len());
    for c in chars {
        if !is_nonspacing_mark(c) {
            // Decomposed text has no U+0130, the one code point whose full lowercase mapping is not its simple one.
            folded.extend(c.to_lowercase());
        }
    }
    folded
}

/// Hangul syllables decompose by the algorithm of Unicode's chapter 3.12.
const HANGUL_FIRST: u32 = 0xAC00;
const HANGUL_COUNT: u32 = 11172;
const LEADING_FIRST: u32 = 0x1100;
const VOWEL_FIRST: u32 = 0x1161;
const TRAILING_FIRST: u32 = 0x11A7;
const VOWEL_COUNT: u32 = 21;
const TRAILING_COUNT: u32 = 28;

/// Puts a code point's full canonical decomposition in `into`.
fn decompose(c: char, into: &mut Vec<char>) {
    let code = u32::from(c);
    if code < 0xC0 {
        // Nothing below U+00C0 decomposes.
        into.push(c);
        return;
    }
    if (HANGUL_FIRST..HANGUL_FIRST + HANGUL_COUNT).contains(&code) {
        let s = code - HANGUL_FIRST;
        let jamo = |code| char::from_u32(code).expect("a Hangul jamo");
        into.push(jamo(LEADING_FIRST + s / (VOWEL_COUNT * TRAILING_COUNT)));
        into.push(jamo(VOWEL_FIRST + s % (VOWEL_COUNT * TRAILING_COUNT) / TRAILING_COUNT));
        if !s.is_multiple_of(TRAILING_COUNT) {
            into.push(jamo(TRAILING_FIRST + s % TRAILING_COUNT));
        }
        return;
    }
    match DECOMPOSITIONS.binary_search_by_key(&code, |(from, _, _)| *from) {
        Ok(at) => {
            let (_, first, second) = DECOMPOSITIONS[at];
            for part in [first, second] {
                if let Some(part) = char::from_u32(part).filter(|_| part != 0) {
                    decompose(part, into);
                }
            }
        }
        Err(_) => into.push(c),
    }
}

/// Where a code point is in ranges of them, first and last.
fn find_range<T>(ranges: &[T], code: u32, bounds: impl Fn(&T) -> (u32, u32)) -> Option<usize> {
    ranges
        .binary_search_by(|range| {
            let (first, last) = bounds(range);
            if last < code {
                Ordering::Less
            } else if first > code {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        })
        .ok()
}

/// A code point's canonical combining class: 0 for most.
fn combining_class(c: char) -> u8 {
    let code = u32::from(c);
    // No code point below U+0300 has a class or is a nonspacing mark.
    if code < 0x300 {
        return 0;
    }
    find_range(&COMBINING_CLASSES, code, |(first, last, _)| (*first, *last)).map_or(0, |at| COMBINING_CLASSES[at].2)
}

fn is_nonspacing_mark(c: char) -> bool {
    let code = u32::from(c);
    code >= 0x300 && find_range(&NONSPACING_MARKS, code, |range| *range).is_some()
}

/// Two texts in natural order (spec 6.7): split into runs of ASCII digits and runs of other characters, compared
/// in turn: two digit runs by value (leading zeros aside; of equal values the shorter run first), two other runs as
/// text, and a digit run before another run. A text that runs out first comes first.
pub(crate) fn natural_order(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let (x, y) = match (run(a), run(b)) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => (x, y),
        };
        let digits = (x.0.as_bytes()[0].is_ascii_digit(), y.0.as_bytes()[0].is_ascii_digit());
        let order = match digits {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (true, true) => {
                let (u, v) = (x.0.trim_start_matches('0'), y.0.trim_start_matches('0'));
                u.len().cmp(&v.len()).then_with(|| u.cmp(v)).then_with(|| x.0.len().cmp(&y.0.len()))
            }
            (false, false) => text_order(x.0, y.0),
        };
        if order.is_ne() {
            return order;
        }
        (a, b) = (x.1, y.1);
    }
}

/// A text's first run, of ASCII digits or of other characters, and the rest of the text.
fn run(text: &str) -> Option<(&str, &str)> {
    let first = *text.as_bytes().first()?;
    let digits = first.is_ascii_digit();
    // An ASCII byte is never part of another character in UTF-8: the text splits at it.
    let end = text.bytes().position(|c| c.is_ascii_digit() != digits).unwrap_or(text.len());
    Some(text.split_at(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_of_the_unicode_version_rust_lowercases_by() {
        // A toolchain with a newer version lowercases by it: make the tables of that version too, from rust/jazmin
        // with `node scripts/unicode-tables.mjs <version>`.
        assert_eq!(crate::unicode_tables::VERSION, char::UNICODE_VERSION);
    }

    #[test]
    fn texts_fold_as_the_shared_vectors_say() {
        // sort-orders.json, which every library checks.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/sort-orders.json");
        let vectors = crate::Json::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        let Some(crate::Json::Array(pairs)) = vectors.get("fold") else {
            panic!("fold")
        };
        for pair in pairs {
            let crate::Json::Array(pair) = pair else { panic!("{pair:?}") };
            let (given, folded) = (pair[0].as_str().unwrap(), pair[1].as_str().unwrap());
            assert_eq!(fold(given), folded, "{given}");
        }
    }

    #[test]
    fn hangul_syllables_and_decompositions_of_several_levels_decompose_whole() {
        let decomposed = |text: &str| {
            let mut chars = Vec::new();
            text.chars().for_each(|c| decompose(c, &mut chars));
            chars.into_iter().map(u32::from).collect::<Vec<_>>()
        };
        // 한: a syllable with a trailing consonant; 하: one without.
        assert_eq!(decomposed("한하"), [0x1112, 0x1161, 0x11AB, 0x1112, 0x1161]);
        // ḉ: c with cedilla and acute, through ç; Ω (ohm sign) to omega.
        assert_eq!(decomposed("\u{1E09}\u{2126}"), [0x63, 0x327, 0x301, 0x3A9]);
    }

    #[test]
    fn marks_are_put_in_canonical_order_before_they_are_dropped() {
        // Two spacing marks with a class: U+1D16D (226) given before U+1D165 (216) moves after it, past the
        // nonspacing U+0301 (230) between them, which is then dropped. A nonspacing mark of class 0 (U+034F) ends
        // the run: the marks on either side of it stay as they are.
        assert_eq!(fold("a\u{1D16D}\u{301}\u{1D165}"), "a\u{1D165}\u{1D16D}");
        assert_eq!(fold("a\u{1D16D}\u{34F}\u{1D165}"), "a\u{1D16D}\u{1D165}");
        assert_eq!((combining_class('\u{1D165}'), combining_class('\u{1D16D}')), (216, 226));
        assert!(!is_nonspacing_mark('\u{1D165}') && !is_nonspacing_mark('\u{1D16D}'));
        assert!(is_nonspacing_mark('\u{34F}') && combining_class('\u{34F}') == 0);
    }

    #[test]
    fn natural_runs_compare_by_value_then_by_length() {
        use Ordering::*;
        for (a, b, order) in [
            ("a2", "a10", Less),
            ("a02", "a2", Greater),
            ("a2", "a2", Equal),
            ("1", "a", Less),
            ("a", "1", Greater),
            ("", "0", Less),
            ("x9y", "x9", Greater),
            ("é1", "e1", Greater),
            ("00", "0", Greater),
            ("10", "9", Greater),
        ] {
            assert_eq!(natural_order(a, b), order, "{a} {b}");
        }
    }

    #[test]
    fn ascii_text_folds_as_any_other() {
        let nocase = Comparison { nocase: true, natural: false };
        for (a, b) in [("Apple", "apple"), ("B", "a"), ("a_", "A["), ("zebra", "Zoë")] {
            let text = |s: &str| Value::String(s.into());
            assert_eq!(nocase.compare(&text(a), &text(b)), text_order(&fold(a), &fold(b)), "{a} {b}");
        }
    }
}
