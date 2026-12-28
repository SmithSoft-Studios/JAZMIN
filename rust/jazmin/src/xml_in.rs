//! XML import (spec 10.3). The canonical shape is `<jazmin><row><name>Ann</name>...</row>...</jazmin>`: a root
//! element, a row element for each row, and under it one element for each column that is there (a null is omitted).
//! A column whose name is not an XML name is written `<field name="...">`. Text is read as a value of its column's
//! type, as CSV reads one (10.2); types are worked out from every value, as CSV does, unless they are given.
//!
//! This is a small parser for tabular XML, not a general XML parser. It enforces XML 1.0 well-formedness so that a
//! file that is not XML is refused, never read as other rows than it holds. The answers are those of the JavaScript
//! and .NET libraries, held to them by `spec/conformance/xml.json`.

use std::collections::HashMap;
use std::io::Read;

use crate::csv::{text_type, value};
use crate::error::{Error, Result};
use crate::value::{Column, Type, Value};

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

fn not_well_formed(what: &str) -> Error {
    invalid(format!("XML is not well-formed ({what})"))
}

fn malformed() -> Error {
    invalid("Malformed XML")
}

fn not_xml_character() -> Error {
    not_well_formed("a character XML 1.0 has not")
}

fn name_not_read(name: &str) -> Error {
    invalid(format!(
        "XML name '{name}' is not read: a name has the letters A-Z and a-z, digits, '_', '.' and '-', and no prefix (a column of another name is <field name=\"...\">)"
    ))
}

const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

/// A character XML 1.0 has (its production Char), by its code point.
fn is_xml_char(code: u32) -> bool {
    code == 0x9 || code == 0xA || code == 0xD || (0x20..=0xD7FF).contains(&code) || (0xE000..=0xFFFD).contains(&code) || (0x10000..=0x10FFFF).contains(&code)
}

/// A character that XML 1.0 has not as it stands in text (the regex `[\x00-\x08\x0B\x0C\x0E-\x1F\uFFFE\uFFFF]`).
fn is_not_xml(c: char) -> bool {
    matches!(c as u32, 0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0xFFFE | 0xFFFF)
}

fn has_not_xml(text: &str) -> bool {
    text.chars().any(is_not_xml)
}

// Name characters, as a name that is read has them: `[A-Za-z_]` to start, `[A-Za-z0-9_.-]` after.
fn name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-'
}

/// What the reference `&inside;` stands for (its text between & and ;).
fn reference_of(inside: &str) -> Result<char> {
    match inside {
        "amp" => return Ok('&'),
        "lt" => return Ok('<'),
        "gt" => return Ok('>'),
        "quot" => return Ok('"'),
        "apos" => return Ok('\''),
        _ => {}
    }
    let bytes = inside.as_bytes();
    // A character reference: #( x[0-9a-fA-F]+ | [0-9]+ ).
    if bytes.first() == Some(&b'#') {
        let (radix, digits) = if bytes.get(1) == Some(&b'x') {
            (16, &inside[2..])
        } else {
            (10, &inside[1..])
        };
        let valid = !digits.is_empty() && digits.bytes().all(|b| if radix == 16 { b.is_ascii_hexdigit() } else { b.is_ascii_digit() });
        if valid {
            let code = u32::from_str_radix(digits, radix).unwrap_or(u32::MAX);
            if !is_xml_char(code) {
                return Err(not_well_formed(&format!("a reference to a character XML 1.0 has not: &{inside};")));
            }
            return Ok(char::from_u32(code).unwrap());
        }
    }
    // An entity name (`[A-Za-z_:][\w.:-]*`) that is not one of the five: known of, but not known.
    if entity_name(inside) {
        return Err(invalid(format!("Unknown XML entity &{inside};")));
    }
    Err(not_well_formed("an & that does not begin a reference"))
}

/// Whether `name` is `[A-Za-z_:][\w.:-]*`.
fn entity_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    match bytes.first() {
        Some(b) if b.is_ascii_alphabetic() || *b == b'_' || *b == b':' => {}
        _ => return false,
    }
    bytes[1..].iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// Text with its references resolved. An `&` that does not begin a reference, or a reference to a character XML has
/// not, is refused.
fn unescape(text: &str) -> Result<String> {
    if !text.contains('&') {
        return Ok(text.to_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after.find(';').ok_or_else(|| not_well_formed("an & that does not begin a reference"))?;
        out.push(reference_of(&after[..end])?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// A line end as XML reads it (XML 1.0, 2.11): CR LF and CR in the text are a line feed.
fn line_ends(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

/// The character data between two tags, as an XML reader gives it.
fn character_data(text: &str) -> Result<String> {
    // Text taken as it stands: no reference, no carriage return, nothing that makes it not XML, no `]]>`.
    let plain = !text.contains(['&', '\r']) && !text.chars().any(is_not_xml) && !text.contains("]]>");
    if plain {
        return Ok(text.to_owned());
    }
    if has_not_xml(text) {
        return Err(not_xml_character());
    }
    if text.contains("]]>") {
        return Err(not_well_formed("]]> in text"));
    }
    unescape(&line_ends(text))
}

/// The text of a CDATA section, as an XML reader gives it.
fn cdata_text(text: &str) -> Result<String> {
    if has_not_xml(text) {
        return Err(not_xml_character());
    }
    Ok(line_ends(text))
}

/// The value of an attribute, as an XML reader gives it: a tab and a line end in the text are each a space, and CR LF
/// is one (XML 1.0, 3.3.3).
fn attribute_value(text: &str) -> Result<String> {
    if !text.contains(['&', '\t', '\n', '\r']) && !text.chars().any(is_not_xml) {
        return Ok(text.to_owned());
    }
    if has_not_xml(text) {
        return Err(not_xml_character());
    }
    if !text.contains(['\t', '\n', '\r']) {
        return unescape(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\t' | '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    unescape(&out)
}

/// What XML says of an attribute whose name begins with `xml`: a namespace declaration, or `xml:space`. A reader that
/// knows namespaces refuses a document where it is otherwise, and so does this one.
fn check_reserved(name: &str, value: &str) -> Result<()> {
    if name == "xmlns" || name.starts_with("xmlns:") {
        let prefix = if name == "xmlns" { "" } else { &name[6..] };
        if !prefix.is_empty() && value.is_empty() {
            return Err(not_well_formed(&format!("the namespace prefix {prefix} declared as no name")));
        }
        if prefix == "xmlns" || value == XMLNS_NAMESPACE || (value == XML_NAMESPACE) != (prefix == "xml") {
            return Err(not_well_formed(&format!(
                "the namespace declaration {name}: the prefixes xml and xmlns and their names are XML's own"
            )));
        }
    } else if name == "xml:space" {
        let v = value.trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'));
        if v != "default" && v != "preserve" {
            return Err(not_well_formed("xml:space that says neither default nor preserve"));
        }
    }
    Ok(())
}

/// One attribute read from a start tag's attribute text: its name, the value, and where it ends. `None` at the end.
fn next_attribute(attrs: &[u8], from: usize) -> Option<(String, String, usize)> {
    let mut i = from;
    // [ \t\r\n]+
    let ws_start = i;
    while i < attrs.len() && is_space(attrs[i]) {
        i += 1;
    }
    if i == ws_start {
        return None;
    }
    // (?:xmlns:|xml:)? name
    let name_from = i;
    for prefix in ["xmlns:", "xml:"] {
        if attrs[i..].starts_with(prefix.as_bytes()) {
            i += prefix.len();
            break;
        }
    }
    if i >= attrs.len() || !name_start(attrs[i]) {
        return None;
    }
    i += 1;
    while i < attrs.len() && name_char(attrs[i]) {
        i += 1;
    }
    let name = std::str::from_utf8(&attrs[name_from..i]).ok()?.to_owned();
    while i < attrs.len() && is_space(attrs[i]) {
        i += 1;
    }
    if attrs.get(i) != Some(&b'=') {
        return None;
    }
    i += 1;
    while i < attrs.len() && is_space(attrs[i]) {
        i += 1;
    }
    let quote = *attrs.get(i)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    i += 1;
    let value_from = i;
    while i < attrs.len() && attrs[i] != quote {
        i += 1;
    }
    if i >= attrs.len() {
        return None;
    }
    let value = std::str::from_utf8(&attrs[value_from..i]).ok()?.to_owned();
    Some((name, value, i + 1))
}

/// The value of the attribute `name` among a start tag's attributes (`None` when it has none). Every attribute is
/// looked at: one that is there twice, or whose value is not XML, makes the document not well-formed whatever its name.
fn name_attribute(attrs: &[u8]) -> Result<Option<String>> {
    let mut name = None;
    let mut seen: Vec<String> = Vec::new();
    let mut at = 0;
    while let Some((attr, raw, next)) = next_attribute(attrs, at) {
        at = next;
        let value = attribute_value(&raw)?;
        if seen.contains(&attr) {
            return Err(not_well_formed(&format!("the attribute {attr} twice")));
        }
        seen.push(attr.clone());
        if attr == "name" {
            name = Some(value);
        } else if attr.starts_with("xml") {
            check_reserved(&attr, &value)?;
        }
    }
    Ok(name)
}

/// A tag read into its parts: whether it is an end tag, its name, its attribute text, and whether it is self-closing.
struct Tag {
    closing: bool,
    name: String,
    attrs: Vec<u8>,
    self_closing: bool,
}

/// Reads the element tag `t` (from its `<` to its `>`), as the grammar reads one; `None` when it is not a tag.
fn parse_tag(t: &[u8]) -> Option<Tag> {
    let len = t.len();
    let mut i = 1; // past '<'
    let closing = t.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    if i >= len || !name_start(t[i]) {
        return None;
    }
    let name_from = i;
    i += 1;
    while i < len && name_char(t[i]) {
        i += 1;
    }
    let name = std::str::from_utf8(&t[name_from..i]).ok()?.to_owned();
    let attrs_from = i;
    // Attributes: each is whitespace, then a name, =, and a value in quotes with no '<' in it.
    loop {
        let mut j = i;
        let ws_start = j;
        while j < len && is_space(t[j]) {
            j += 1;
        }
        if j == ws_start {
            break;
        }
        let attr_name_from = j;
        for prefix in ["xmlns:", "xml:"] {
            if t[j..].starts_with(prefix.as_bytes()) {
                j += prefix.len();
                break;
            }
        }
        if j >= len || !name_start(t[j]) {
            break;
        }
        j += 1;
        while j < len && name_char(t[j]) {
            j += 1;
        }
        let _ = attr_name_from;
        while j < len && is_space(t[j]) {
            j += 1;
        }
        if t.get(j) != Some(&b'=') {
            break;
        }
        j += 1;
        while j < len && is_space(t[j]) {
            j += 1;
        }
        let quote = match t.get(j) {
            Some(&q) if q == b'"' || q == b'\'' => q,
            _ => break,
        };
        j += 1;
        let value_from = j;
        while j < len && t[j] != quote && t[j] != b'<' {
            j += 1;
        }
        if t.get(j) != Some(&quote) {
            break;
        }
        let _ = value_from;
        i = j + 1;
    }
    let attrs = t[attrs_from..i].to_vec();
    while i < len && is_space(t[i]) {
        i += 1;
    }
    let self_closing = t.get(i) == Some(&b'/');
    if self_closing {
        i += 1;
    }
    if t.get(i) != Some(&b'>') || i + 1 != len {
        return None;
    }
    Some(Tag {
        closing,
        name,
        attrs,
        self_closing,
    })
}

/// Why the tag `text`, which [`parse_tag`] does not take, is refused: for a name that is not read, or as no XML.
fn refused_tag(text: &str) -> Error {
    // A name as it would be if names had colons and characters outside ASCII, only to say which name is not read.
    fn wide_name_start(c: char) -> bool {
        c.is_ascii_alphabetic() || matches!(c, '_' | ':') || (c as u32) >= 0x80
    }
    fn wide_name_char(c: char) -> bool {
        c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-') || (c as u32) >= 0x80
    }
    // WIDER_TAG: `<`, an optional `/`, a wide name, wide-named attributes (quoted values with no `<`), `/?`, `>`.
    fn matches_wider_tag(text: &str) -> bool {
        let b = text.as_bytes();
        let chars: Vec<char> = text.chars().collect();
        if chars.first() != Some(&'<') {
            return false;
        }
        let mut i = 1;
        if chars.get(i) == Some(&'/') {
            i += 1;
        }
        if !chars.get(i).copied().is_some_and(wide_name_start) {
            return false;
        }
        i += 1;
        while chars.get(i).copied().is_some_and(wide_name_char) {
            i += 1;
        }
        let ws = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
        loop {
            let start = i;
            while chars.get(i).copied().is_some_and(ws) {
                i += 1;
            }
            if i == start {
                break;
            }
            if !chars.get(i).copied().is_some_and(wide_name_start) {
                i = start;
                break;
            }
            i += 1;
            while chars.get(i).copied().is_some_and(wide_name_char) {
                i += 1;
            }
            while chars.get(i).copied().is_some_and(ws) {
                i += 1;
            }
            if chars.get(i) != Some(&'=') {
                return false;
            }
            i += 1;
            while chars.get(i).copied().is_some_and(ws) {
                i += 1;
            }
            let quote = match chars.get(i) {
                Some(&q) if q == '"' || q == '\'' => q,
                _ => return false,
            };
            i += 1;
            while let Some(&c) = chars.get(i) {
                if c == quote || c == '<' {
                    break;
                }
                i += 1;
            }
            if chars.get(i) != Some(&quote) {
                return false;
            }
            i += 1;
        }
        while chars.get(i).copied().is_some_and(ws) {
            i += 1;
        }
        if chars.get(i) == Some(&'/') {
            i += 1;
        }
        let _ = b;
        chars.get(i) == Some(&'>') && i + 1 == chars.len()
    }
    if matches_wider_tag(text) {
        // The names in the tag: the element's, then its attributes' (quoted values blanked out first).
        let mut blanked = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' || c == '\'' {
                blanked.push(c);
                for q in chars.by_ref() {
                    if q == c {
                        break;
                    }
                }
                blanked.push(c);
            } else {
                blanked.push(c);
            }
        }
        // Each maximal run of wide-name characters that starts with a wide-name-start character.
        let names = wide_names(&blanked);
        // An element name is `[A-Za-z_][\w.-]*`; an attribute name may have an `xmlns:`/`xml:` prefix.
        for (i, name) in names.iter().enumerate() {
            let ok = if i == 0 { is_element_name(name) } else { is_read_name(name) };
            if !ok {
                return name_not_read(name);
            }
        }
    }
    malformed()
}

/// The maximal runs of wide-name characters in `text`, each beginning with a wide-name-start character.
fn wide_names(text: &str) -> Vec<String> {
    fn wide_name_start(c: char) -> bool {
        c.is_ascii_alphabetic() || matches!(c, '_' | ':') || (c as u32) >= 0x80
    }
    fn wide_name_char(c: char) -> bool {
        c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-') || (c as u32) >= 0x80
    }
    let chars: Vec<char> = text.chars().collect();
    let mut names = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if wide_name_start(chars[i]) {
            let start = i;
            i += 1;
            while i < chars.len() && wide_name_char(chars[i]) {
                i += 1;
            }
            names.push(chars[start..i].iter().collect());
        } else {
            i += 1;
        }
    }
    names
}

/// Whether `name` is an element name that is read: `[A-Za-z_][\w.-]*`.
fn is_element_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty() && name_start(b[0]) && b[1..].iter().all(|c| name_char(*c))
}

/// Whether `name` is a name that is read, with an optional `xmlns:`/`xml:` prefix.
fn is_read_name(name: &str) -> bool {
    let body = name.strip_prefix("xmlns:").or_else(|| name.strip_prefix("xml:")).unwrap_or(name);
    is_element_name(body)
}

/// Whether the processing instruction's target `inside` begins with a name that is read; gives it.
fn instruction_target(inside: &str) -> Option<&str> {
    let b = inside.as_bytes();
    if b.is_empty() || !name_start(b[0]) {
        return None;
    }
    let mut i = 1;
    while i < b.len() && name_char(b[i]) {
        i += 1;
    }
    if i == b.len() || is_space(b[i]) {
        Some(&inside[..i])
    } else {
        None
    }
}

/// The target of a processing instruction, read with wide names (only to say which name is not read).
fn wider_instruction_target(inside: &str) -> Option<String> {
    let names = wide_names(inside);
    let first = names.into_iter().next()?;
    // It must stand at the very start, and end at white space or the end.
    if !inside.starts_with(&first) {
        return None;
    }
    match inside[first.len()..].chars().next() {
        None => Some(first),
        Some(' ' | '\t' | '\r' | '\n') => Some(first),
        _ => None,
    }
}

/// Whether the processing instruction's content `inside` is an XML declaration of XML 1.0.
fn is_declaration(inside: &str) -> bool {
    let b = inside.as_bytes();
    let mut i = 0;
    let ws = |i: &mut usize| {
        while *i < b.len() && is_space(b[*i]) {
            *i += 1;
        }
    };
    let ws1 = |i: &mut usize| -> bool {
        let start = *i;
        ws(i);
        *i > start
    };
    let literal = |i: &mut usize, word: &str| -> bool {
        if b[*i..].starts_with(word.as_bytes()) {
            *i += word.len();
            true
        } else {
            false
        }
    };
    // xml
    if !literal(&mut i, "xml") {
        return false;
    }
    // [ws]+ version [ws]* = [ws]* ("1.0"|'1.0')
    if !ws1(&mut i) || !literal(&mut i, "version") {
        return false;
    }
    ws(&mut i);
    if !literal(&mut i, "=") {
        return false;
    }
    ws(&mut i);
    if !(literal(&mut i, "\"1.0\"") || literal(&mut i, "'1.0'")) {
        return false;
    }
    // optional encoding
    let after_version = i;
    if ws1(&mut i) && literal(&mut i, "encoding") {
        ws(&mut i);
        if !literal(&mut i, "=") {
            return false;
        }
        ws(&mut i);
        if !quoted_encoding(b, &mut i) {
            return false;
        }
    } else {
        i = after_version;
    }
    // optional standalone
    let after_encoding = i;
    if ws1(&mut i) && literal(&mut i, "standalone") {
        ws(&mut i);
        if !literal(&mut i, "=") {
            return false;
        }
        ws(&mut i);
        if !(literal(&mut i, "\"yes\"") || literal(&mut i, "\"no\"") || literal(&mut i, "'yes'") || literal(&mut i, "'no'")) {
            return false;
        }
    } else {
        i = after_encoding;
    }
    ws(&mut i);
    i == b.len()
}

/// A quoted encoding name (`[A-Za-z][\w.-]*`) at `i`, advanced past it.
fn quoted_encoding(b: &[u8], i: &mut usize) -> bool {
    let quote = match b.get(*i) {
        Some(&q) if q == b'"' || q == b'\'' => q,
        _ => return false,
    };
    let mut j = *i + 1;
    if j >= b.len() || !b[j].is_ascii_alphabetic() {
        return false;
    }
    j += 1;
    while j < b.len() && name_char(b[j]) {
        j += 1;
    }
    if b.get(j) != Some(&quote) {
        return false;
    }
    *i = j + 1;
    true
}

/// Markup that is not an element: its opening and its close.
const MARKUP: [(&[u8], &[u8]); 4] = [(b"<!--", b"-->"), (b"<?", b"?>"), (b"<![CDATA[", b"]]>"), (b"<!DOCTYPE", b">")];

/// Where `needle` first appears in `haystack` from `from`.
fn find_from(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    haystack[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// Whether `bytes` at `at` starts with `prefix`: 1 it does, 0 it does not, -1 they end before that is known.
fn starts_with(bytes: &[u8], at: usize, prefix: &[u8]) -> i8 {
    for (k, want) in prefix.iter().enumerate() {
        match bytes.get(at + k) {
            None => return -1,
            Some(b) if b != want => return 0,
            _ => {}
        }
    }
    1
}

/// A block of the input, read and fed to the parser at a time: the buffer holds at most a block and the row being
/// built, so peak memory does not grow with the file.
const BLOCK: usize = 64 * 1024;

/// What a step of the parser gives: a row (its `</row>` has closed), that more input is needed, or that the input
/// has ended and the whole document is read.
enum Step {
    Row(Vec<Option<String>>),
    NeedMore,
    Done,
}

/// What reading one token gives: where the next token starts, or that the token is not whole in the buffer. The
/// latter comes only while more input may still be fed; once the input has ended, an incomplete token is an error.
enum Tokened {
    Next(usize),
    NeedMore,
}

/// Reads up to `block.len()` bytes, retrying a read a signal cut short; gives how many were read (0 at the end).
fn read_block<R: Read>(input: &mut R, block: &mut [u8]) -> Result<usize> {
    loop {
        match input.read(block) {
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(Error::Io(error)),
        }
    }
}

/// Whether the input from where it was refused to its end is not UTF-8: `remaining` (the bytes read but not yet
/// consumed) and then what is still to be read. The bytes consumed before this were read through [`XmlParser::slice`]
/// (or are ASCII white space), so they are UTF-8; this tells whether the input as a whole is UTF-8, which a file read
/// at once checks up front and which is refused ahead of any other error (spec 10.3). Checked a block at a time, so
/// no more than a block is held even here.
fn rest_is_not_utf8<R: Read>(input: &mut R, remaining: &[u8]) -> bool {
    let mut tail = remaining.to_vec();
    let mut block = [0u8; BLOCK];
    loop {
        match std::str::from_utf8(&tail) {
            Ok(_) => tail.clear(),
            Err(error) if error.error_len().is_some() => return true,
            // The tail ends inside a character that the next block may complete: keep only that unfinished part.
            Err(error) => {
                let valid = error.valid_up_to();
                tail.drain(..valid);
            }
        }
        match input.read(&mut block) {
            Ok(0) => break,
            Ok(read) => tail.extend_from_slice(&block[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    // A character left unfinished at the very end is not UTF-8.
    !tail.is_empty()
}

/// Parses the canonical XML shape one piece of input at a time, so a file of any size is never held. Bytes are fed
/// with [`XmlParser::feed`] (and [`XmlParser::finish`] after the last), and [`XmlParser::step`] gives each row as its
/// `</row>` closes. It keeps the column names (first-seen order) and the row being built (a positional record over
/// those columns, `None` for a column the row has not).
struct XmlParser {
    /// The bytes fed and not read yet; `at` is how far into them the reader has gone.
    buf: Vec<u8>,
    at: usize,
    depth: usize,
    open: [Option<String>; 4],
    first: bool,
    rooted: bool,
    names: Vec<String>,
    index: HashMap<String, usize>,
    record: Vec<Option<String>>,
    field_name: String,
    field_text: String,
    /// The byte order mark at the very start was looked for (and passed over) once there were bytes enough to tell.
    bom_checked: bool,
    /// No more bytes will be fed.
    ended: bool,
    /// The input's end was reached and its well-formedness checked: [`XmlParser::step`] gives `Done` from now on.
    finished: bool,
    /// How many rows have been given.
    n: u64,
    /// A row whose `</row>` has closed, waiting to be given by [`XmlParser::step`].
    pending: Option<Vec<Option<String>>>,
}

impl XmlParser {
    fn new() -> XmlParser {
        XmlParser {
            buf: Vec::new(),
            at: 0,
            depth: 0,
            open: [const { None }; 4],
            first: true,
            rooted: false,
            names: Vec::new(),
            index: HashMap::new(),
            record: Vec::new(),
            field_name: String::new(),
            field_text: String::new(),
            bom_checked: false,
            ended: false,
            finished: false,
            n: 0,
            pending: None,
        }
    }

    /// Adds bytes to be read.
    fn feed(&mut self, more: &[u8]) {
        self.buf.extend_from_slice(more);
    }

    /// Says no more bytes will be fed: what is left is read as the end of the input.
    fn finish(&mut self) {
        self.ended = true;
    }

    /// Drops the bytes already read, so only what is unread (at most a block and the row being built) is held.
    fn compact(&mut self) {
        if self.at > 0 {
            self.buf.drain(..self.at);
            self.at = 0;
        }
    }

    /// The bytes `from..to` as text. The whole-input UTF-8 check of a file read at once, made here byte region by
    /// byte region as they are consumed (every region the tokenizer takes passes through this): a file that is not
    /// UTF-8 is still refused, with the same message, wherever the byte that is not stands.
    fn slice(&self, from: usize, to: usize) -> Result<&str> {
        std::str::from_utf8(&self.buf[from..to]).map_err(|_| invalid("XML is not UTF-8 text"))
    }

    /// Reads from the buffer until a `</row>` closes (its row is given), the buffer is used up (more is needed, or,
    /// once the input has ended, the document is finished and its well-formedness checked), or the text is refused.
    fn step(&mut self) -> Result<Step> {
        // A byte order mark at the very start is passed over, once there are bytes enough to tell it from text.
        if !self.bom_checked {
            if self.buf.len() < 3 && !self.ended {
                return Ok(Step::NeedMore);
            }
            if self.buf.starts_with(&[0xef, 0xbb, 0xbf]) {
                self.at = 3;
            }
            self.bom_checked = true;
        }
        loop {
            if self.at >= self.buf.len() {
                if !self.ended {
                    self.compact();
                    return Ok(Step::NeedMore);
                }
                if self.finished {
                    return Ok(Step::Done);
                }
                self.finished = true;
                if self.depth != 0 {
                    return Err(not_well_formed("unclosed elements"));
                }
                if !self.rooted {
                    return Err(not_well_formed("no root element"));
                }
                return Ok(Step::Done);
            }
            match self.token(self.at)? {
                Tokened::NeedMore => {
                    self.compact();
                    return Ok(Step::NeedMore);
                }
                Tokened::Next(next) => {
                    self.at = next;
                    self.first = false;
                    if let Some(record) = self.pending.take() {
                        return Ok(Step::Row(record));
                    }
                }
            }
        }
    }

    /// Reads the token at `at`; gives where the next one starts, or that it is not whole in the buffer yet.
    fn token(&mut self, at: usize) -> Result<Tokened> {
        let len = self.buf.len();
        if self.buf[at] != b'<' {
            let end = match find_from(&self.buf, b"<", at) {
                Some(end) => end,
                None if !self.ended => return Ok(Tokened::NeedMore),
                None => len,
            };
            // White space between elements (indentation) needs no text.
            let mut k = at;
            if self.depth != 3 {
                while k < end && is_space(self.buf[k]) {
                    k += 1;
                }
            }
            if k < end {
                let text = character_data(self.slice(at, end)?)?;
                self.text(&text)?;
            }
            return Ok(Tokened::Next(end));
        }
        for (open, close) in MARKUP {
            match starts_with(&self.buf, at, open) {
                -1 if !self.ended => return Ok(Tokened::NeedMore),
                -1 => return Err(malformed()),
                0 => continue,
                _ => {}
            }
            // A document type declaration is not read (spec 10.3): the document is refused where it stands.
            if open == b"<!DOCTYPE" {
                return Err(invalid("XML with a document type declaration (DOCTYPE) is not read"));
            }
            let end = match find_from(&self.buf, close, at + open.len()) {
                Some(end) => end,
                None if !self.ended => return Ok(Tokened::NeedMore),
                None => return Err(malformed()),
            };
            if open == b"<![CDATA[" {
                let text = cdata_text(self.slice(at + open.len(), end)?)?;
                self.text(&text)?;
            } else {
                let inside = self.slice(at + open.len(), end)?;
                if has_not_xml(inside) {
                    return Err(not_xml_character());
                } else if open == b"<!--" {
                    if inside.contains("--") || inside.ends_with('-') {
                        return Err(not_well_formed("-- in a comment"));
                    }
                } else if open == b"<?" {
                    match instruction_target(inside) {
                        None => {
                            return Err(match wider_instruction_target(inside) {
                                Some(wider) => name_not_read(&wider),
                                None => not_well_formed("a processing instruction with no name"),
                            });
                        }
                        Some(target) => {
                            if target.eq_ignore_ascii_case("xml") && !(self.first && is_declaration(inside)) {
                                return Err(not_well_formed("an XML declaration that is not the first thing, or not of XML 1.0"));
                            }
                        }
                    }
                }
            }
            return Ok(Tokened::Next(end + close.len()));
        }
        // An element tag: up to the first '>' outside quoted attribute values.
        let mut quote = 0u8;
        let mut end = at + 1;
        while end < len {
            let b = self.buf[end];
            if quote != 0 {
                if b == quote {
                    quote = 0;
                }
            } else if b == b'"' || b == b'\'' {
                quote = b;
            } else if b == b'>' {
                break;
            }
            end += 1;
        }
        if end == len {
            if !self.ended {
                return Ok(Tokened::NeedMore);
            }
            return Err(malformed());
        }
        // Owned, so the tag can be read while the row it changes is borrowed.
        let text = self.slice(at, end + 1)?.to_string();
        let Some(tag) = parse_tag(text.as_bytes()) else {
            return Err(refused_tag(&text));
        };
        if tag.closing && (!tag.attrs.is_empty() || tag.self_closing) {
            return Err(malformed());
        }
        if tag.closing {
            self.end(&tag.name)?;
        } else {
            self.start(tag.name, &tag.attrs, tag.self_closing)?;
        }
        Ok(Tokened::Next(end + 1))
    }

    fn text(&mut self, text: &str) -> Result<()> {
        if self.depth == 3 {
            self.field_text.push_str(text);
            Ok(())
        } else {
            Err(invalid("Unexpected text in XML"))
        }
    }

    fn start(&mut self, tag: String, attrs: &[u8], self_closing: bool) -> Result<()> {
        self.depth += 1;
        if self.depth == 1 {
            if self.rooted {
                return Err(not_well_formed("more than one root element"));
            }
            self.rooted = true;
        }
        if self.depth == 2 {
            self.record = vec![None; self.names.len()];
        }
        let named = name_attribute(attrs)?;
        if self.depth == 3 {
            self.field_name = match named {
                Some(name) if tag == "field" => name,
                _ => tag.clone(),
            };
            self.field_text.clear();
        }
        if self.depth > 3 {
            return Err(invalid("XML is nested deeper than root > row > field"));
        }
        if self_closing {
            self.ended()?;
        } else {
            self.open[self.depth] = Some(tag);
        }
        Ok(())
    }

    fn end(&mut self, tag: &str) -> Result<()> {
        if self.depth == 0 {
            return Err(not_well_formed(&format!("an end tag </{tag}> with no element open")));
        }
        match &self.open[self.depth] {
            Some(open) if open == tag => {}
            open => {
                let open = open.as_deref().unwrap_or("");
                return Err(not_well_formed(&format!("the end tag </{tag}> where </{open}> is due")));
            }
        }
        self.ended()
    }

    fn ended(&mut self) -> Result<()> {
        if self.depth == 3 {
            let at = match self.index.get(&self.field_name) {
                Some(at) => *at,
                None => {
                    let at = self.names.len();
                    self.index.insert(self.field_name.clone(), at);
                    self.names.push(self.field_name.clone());
                    at
                }
            };
            if at >= self.record.len() {
                self.record.resize(at + 1, None);
            }
            // A column has one value in a row: of two elements, neither is the one to drop without a word.
            if self.record[at].is_some() {
                return Err(invalid(format!(
                    "XML row {} has more than one element for column '{}'",
                    self.n + 1,
                    self.field_name
                )));
            }
            self.record[at] = Some(std::mem::take(&mut self.field_text));
        } else if self.depth == 2 {
            self.pending = Some(std::mem::take(&mut self.record));
            self.n += 1;
        }
        self.depth -= 1;
        Ok(())
    }
}

/// A row (a positional record over the column names) widened to `width`: a column it has not is null.
fn widen(record: &[Option<String>], width: usize) -> impl Iterator<Item = Option<&str>> {
    (0..width).map(move |i| record.get(i).and_then(|v| v.as_deref()))
}

/// The columns of XML text, worked out from every value: a column is an int, a float or a bool only when every value
/// that is there is one (whole numbers among other numbers make a float), and else text. Without `infer_types` every
/// column is text. A column is nullable when a row omits it or it is first seen after the first row.
pub fn xml_columns<R: Read>(mut input: R, infer_types: bool) -> Result<Vec<Column>> {
    let mut parser = XmlParser::new();
    let mut block = vec![0u8; BLOCK];
    // Grown as the column names are (first-seen order). A row is worked out positional over the names seen when its
    // `</row>` closes, so this gives the same types and the same nullable columns as a parse of the whole file: a
    // column first seen after the first row, or that a row omits, is nullable.
    let mut types: Vec<Option<Type>> = Vec::new();
    let mut nullable: Vec<bool> = Vec::new();
    let mut rows_done: u64 = 0;
    loop {
        match parser.step() {
            Ok(Step::Row(record)) => {
                let width = parser.names.len();
                while types.len() < width {
                    types.push(None);
                    // A column first seen now was omitted by the rows before it, so it is nullable but for row one.
                    nullable.push(rows_done > 0);
                }
                for (at, value) in widen(&record, width).enumerate() {
                    let Some(text) = value else {
                        nullable[at] = true;
                        continue;
                    };
                    if types[at] == Some(Type::String) {
                        continue; // a column of text stays one
                    }
                    let found = if infer_types { text_type(text.as_bytes()) } else { Type::String };
                    types[at] = Some(match (types[at], found) {
                        (None, found) => found,
                        (Some(before), found) if before == found => found,
                        (Some(Type::Int), Type::Float) | (Some(Type::Float), Type::Int) => Type::Float,
                        _ => Type::String,
                    });
                }
                rows_done += 1;
            }
            Ok(Step::NeedMore) => {
                let read = read_block(&mut input, &mut block)?;
                if read == 0 {
                    parser.finish();
                } else {
                    parser.feed(&block[..read]);
                }
            }
            Ok(Step::Done) => break,
            Err(error) => {
                return Err(if rest_is_not_utf8(&mut input, &parser.buf[parser.at..]) {
                    invalid("XML is not UTF-8 text")
                } else {
                    error
                })
            }
        }
    }
    let width = parser.names.len();
    while types.len() < width {
        types.push(None);
        nullable.push(false);
    }
    Ok(parser
        .names
        .into_iter()
        .zip(types)
        .zip(nullable)
        .map(|((name, found), nullable)| column(name, found.unwrap_or(Type::String), nullable))
        .collect())
}

fn column(name: String, column_type: Type, nullable: bool) -> Column {
    Column {
        name,
        column_type,
        nullable,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    }
}

/// The rows of XML text, each as the values of `columns` in their order, read a block at a time.
pub struct XmlRows<R> {
    parser: XmlParser,
    input: R,
    block: Vec<u8>,
    columns: Vec<Column>,
    /// For each column name found in the XML, by its first-seen place: the column it is of. Grown as names are.
    order: Vec<usize>,
    by_name: bool,
    n: u64,
}

impl<R: Read> XmlRows<R> {
    /// `by_name`: each element names one of `columns` (a column no row has is null in every row). Otherwise the
    /// elements are the columns in their order, as [`xml_columns`] gave them.
    ///
    /// The mapping is worked out as the column names are first seen rather than up front, so an element that is not
    /// one of the columns given is refused when it first appears; the answer is the same either way.
    pub fn new(input: R, columns: Vec<Column>, by_name: bool) -> Result<XmlRows<R>> {
        Ok(XmlRows {
            parser: XmlParser::new(),
            input,
            block: vec![0u8; BLOCK],
            columns,
            order: Vec::new(),
            by_name,
            n: 0,
        })
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Maps each column name that has been seen but not mapped yet to the column it is of, growing `order`.
    fn map_names(&mut self) -> Result<()> {
        while self.order.len() < self.parser.names.len() {
            let at = self.order.len();
            let to = if self.by_name {
                self.columns.iter().position(|c| c.name == self.parser.names[at])
            } else {
                Some(at).filter(|at| *at < self.columns.len())
            };
            match to {
                Some(to) => self.order.push(to),
                None => return Err(invalid(format!("XML element '{}' is not one of the columns given", self.parser.names[at]))),
            }
        }
        Ok(())
    }

    /// Refuses as not UTF-8 ahead of `error` when what is left of the input (spec 10.3), the row read last aside, is
    /// not UTF-8: a file read at once would have been refused so before it was read as rows at all.
    fn or_not_utf8(&mut self, error: Error) -> Error {
        if rest_is_not_utf8(&mut self.input, &self.parser.buf[self.parser.at..]) {
            invalid("XML is not UTF-8 text")
        } else {
            error
        }
    }

    /// The next row; `None` when there are no more.
    pub fn next_row(&mut self) -> Result<Option<Vec<Value>>> {
        let record = loop {
            match self.parser.step() {
                Ok(Step::Row(record)) => break record,
                Ok(Step::Done) => return Ok(None),
                Ok(Step::NeedMore) => {
                    let read = read_block(&mut self.input, &mut self.block)?;
                    if read == 0 {
                        self.parser.finish();
                    } else {
                        self.parser.feed(&self.block[..read]);
                    }
                }
                Err(error) => return Err(self.or_not_utf8(error)),
            }
        };
        if let Err(error) = self.map_names() {
            return Err(self.or_not_utf8(error));
        }
        let width = self.parser.names.len();
        let n = self.n;
        self.n += 1;
        let mut row = vec![Value::Null; self.columns.len()];
        for (at, text) in widen(&record, width).enumerate() {
            if let Some(text) = text {
                let to = self.order[at];
                let result = value(
                    &self.columns[to],
                    text,
                    &|| format!("XML row {}, column '{}'", n + 1, self.columns[to].name),
                    "XML",
                );
                match result {
                    Ok(value) => row[to] = value,
                    Err(error) => return Err(self.or_not_utf8(error)),
                }
            }
        }
        Ok(Some(row))
    }
}
