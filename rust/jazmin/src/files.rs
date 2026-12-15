//! Embedded files (spec 6.8): the directories that list them, and the files a key sees.

use std::collections::BTreeMap;

use crate::catalog::SectionRef;
use crate::error::{bad, Result};
use crate::json::Json;
use crate::keys;

/// An embedded file that the key can see (spec 6.8).
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedFile {
    /// Its path in the file: relative, with `/` between its parts.
    pub path: String,
    /// Its media type, such as `text/html`.
    pub media_type: String,
    /// Its length in bytes.
    pub size: u64,
    /// The SHA-256 of its bytes, as lower-case hex.
    pub sha256: String,
    /// What viewers may do with the file (spec 6.8), a JSON object: `open`, `save`, `print`, `image` and `list`,
    /// each `true` or `false`, and `pdf`, `true`, `false` or the page settings for its PDFs. An action that is
    /// not there is allowed, so an empty object allows everything. These steer viewers: they do not stop a key
    /// that sees the file from reading it.
    pub actions: Json,
}

/// The actions that are `true` or `false`, in the order a reader gives them; `pdf` follows.
const FLAGS: [&str; 5] = ["open", "save", "print", "image", "list"];
const PDF_FORMATS: [&str; 11] = ["A0", "A1", "A2", "A3", "A4", "A5", "A6", "Letter", "Legal", "Tabloid", "Ledger"];

/// A length as page settings take one: `0`, or a number followed by `px`, `in`, `cm` or `mm`.
fn css_length(text: &str) -> bool {
    if text == "0" {
        return true;
    }
    let Some(number) = ["px", "in", "cm", "mm"].iter().find_map(|unit| text.strip_suffix(unit)) else {
        return false;
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    match number.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(number),
    }
}

/// Page settings for PDFs (spec 6.8) when every member is one a reader knows, with a value it allows.
fn page_settings(settings: &[(String, Json)]) -> bool {
    settings.iter().all(|(name, value)| match name.as_str() {
        "format" => value.as_str().is_some_and(|format| PDF_FORMATS.contains(&format)),
        "landscape" | "printBackground" | "preferCSSPageSize" => value.as_bool().is_some(),
        "scale" => matches!(value, Json::Number(_)) && value.as_f64().is_some_and(|scale| (0.1..=2.0).contains(&scale)),
        "margin" => value.as_object().is_some_and(|sides| {
            sides
                .iter()
                .all(|(side, length)| ["top", "right", "bottom", "left"].contains(&side.as_str()) && length.as_str().is_some_and(css_length))
        }),
        _ => false,
    })
}

/// A file's actions as a reader takes them (spec 6.8): the ones it knows, of the right types; the others are left
/// out. Page settings it does not know are taken as `true`: saving as PDF is allowed, with the viewer's own.
pub(crate) fn read_actions(actions: Option<&Json>) -> Vec<(String, Json)> {
    let Some(given) = actions.and_then(Json::as_object) else { return Vec::new() };
    // The last of a name, as a JSON object read into a map keeps it. A directory never repeats one.
    let member = |name: &str| given.iter().rev().find(|(n, _)| n == name).map(|(_, value)| value);
    let mut out = Vec::new();
    for name in FLAGS {
        if let Some(Json::Bool(allowed)) = member(name) {
            out.push((name.to_owned(), Json::Bool(*allowed)));
        }
    }
    match member("pdf") {
        Some(Json::Bool(allowed)) => out.push(("pdf".into(), Json::Bool(*allowed))),
        Some(Json::Object(settings)) if page_settings(settings) => out.push(("pdf".into(), Json::Object(settings.clone()))),
        Some(Json::Object(_)) => out.push(("pdf".into(), Json::Bool(true))),
        _ => {}
    }
    out
}

/// The actions of a file seen through two file groups, as one (spec 6.8): an action is allowed when either allows
/// it, and one that either leaves out is allowed; page settings for PDFs are the first's that allows them.
pub(crate) fn merge_actions(a: &[(String, Json)], b: &[(String, Json)]) -> Vec<(String, Json)> {
    let of = |actions: &[(String, Json)], name: &str| actions.iter().find(|(n, _)| n == name).map(|(_, value)| value.clone());
    let mut out = Vec::new();
    for name in FLAGS {
        if let (Some(Json::Bool(x)), Some(Json::Bool(y))) = (of(a, name), of(b, name)) {
            out.push((name.to_owned(), Json::Bool(x || y)));
        }
    }
    if let (Some(x), Some(y)) = (of(a, "pdf"), of(b, "pdf")) {
        out.push(("pdf".into(), if x == Json::Bool(false) { y } else { x }));
    }
    out
}

/// A stored content: the bytes of one or more paths, in blocks.
#[derive(Debug)]
pub(crate) struct Content {
    pub id: u64,
    pub size: u64,
    pub sha256: String,
    pub block_size: u64,
    /// The content's key `K`, in an encrypted file. A content behind a lock has none.
    pub key: Option<Vec<u8>>,
    /// The lock a locked content names (spec 6.8.1).
    pub lock: Option<String>,
    /// The blocks' sections, each with its digest when the directory gives one.
    pub blocks: Vec<SectionRef>,
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub media_type: String,
    pub content: u64,
    /// What viewers may do with the file: see [`read_actions`]. Empty: everything.
    pub actions: Vec<(String, Json)>,
}

/// One file directory, checked.
pub(crate) struct Directory {
    pub files: Vec<(String, Entry)>,
    pub contents: Vec<Content>,
}

/// Reads and checks a file directory, a JSON section.
pub(crate) fn decode_directory(raw: &[u8]) -> Result<Directory> {
    let malformed = || bad("An embedded-file directory is malformed");
    let text = std::str::from_utf8(raw).map_err(|_| malformed())?;
    let directory = Json::parse_unique(text).ok_or_else(|| bad("An embedded-file directory is not valid JSON, or repeats a name in one object"))?;
    let text_or_absent = |v: Option<&Json>| v.is_none_or(|v| v.as_str().is_some());
    let mut contents = Vec::new();
    for c in directory.get("contents").and_then(Json::as_array).ok_or_else(malformed)? {
        let id = c.get("id").and_then(Json::as_count).ok_or_else(malformed)?;
        let size = c.get("size").and_then(Json::as_count).ok_or_else(malformed)?;
        let block_size = c.get("blockSize").and_then(Json::as_count).filter(|b| *b > 0).ok_or_else(malformed)?;
        let blocks = c.get("blocks").and_then(Json::as_array).ok_or_else(malformed)?;
        let sha256 = c.get("sha256").and_then(Json::as_str).ok_or_else(malformed)?;
        let key = c.get("key");
        if blocks.len() as u64 != size.div_ceil(block_size) || !text_or_absent(key) {
            return Err(malformed());
        }
        let lock = match c.get("lock") {
            None => None,
            Some(lock) => Some(lock.as_str().filter(|_| key.is_none()).ok_or_else(malformed)?.to_owned()),
        };
        let mut refs = Vec::with_capacity(blocks.len());
        for b in blocks {
            let offset = b.get("offset").and_then(Json::as_count).ok_or_else(malformed)?;
            let length = b
                .get("length")
                .and_then(Json::as_count)
                .and_then(|l| u32::try_from(l).ok())
                .ok_or_else(malformed)?;
            let digest = match b.get("digest") {
                None => None,
                Some(digest) => Some(
                    digest
                        .as_str()
                        .and_then(keys::base64)
                        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
                        .ok_or_else(malformed)?,
                ),
            };
            refs.push(SectionRef { offset, length, digest });
        }
        let key = match key.and_then(Json::as_str) {
            Some(text) => Some(keys::base64(text).ok_or_else(malformed)?),
            None => None,
        };
        contents.push(Content {
            id,
            size,
            sha256: sha256.to_owned(),
            block_size,
            key,
            lock,
            blocks: refs,
        });
    }
    let mut files = Vec::new();
    for f in directory.get("files").and_then(Json::as_array).ok_or_else(malformed)? {
        let content = f.get("content").and_then(Json::as_count).ok_or_else(malformed)?;
        let path = f.get("path").and_then(Json::as_str).ok_or_else(malformed)?;
        let media_type = f.get("type").and_then(Json::as_str).ok_or_else(malformed)?;
        if f.get("groups")
            .is_some_and(|g| g.as_array().is_none_or(|g| g.iter().any(|name| name.as_str().is_none())))
        {
            return Err(malformed());
        }
        let entry = Entry {
            media_type: media_type.to_owned(),
            content,
            actions: read_actions(f.get("actions")),
        };
        files.push((path.to_owned(), entry));
    }
    if let Some(locks) = directory.get("locks") {
        for l in locks.as_array().ok_or_else(malformed)? {
            let texts = ["id", "kind", "salt"].iter().all(|name| l.get(name).and_then(Json::as_str).is_some());
            let keys = l
                .get("keys")
                .and_then(Json::as_object)
                .is_some_and(|keys| keys.iter().all(|(_, k)| k.as_str().is_some()));
            if !texts || !keys {
                return Err(malformed());
            }
        }
    }
    Ok(Directory { files, contents })
}

/// The embedded files of an open file that its key sees: the directories the key opens, joined (spec 6.8).
#[derive(Debug, Default)]
pub(crate) struct FileIndex {
    /// By path. A path that several directories list is the same file in each.
    pub entries: BTreeMap<String, Entry>,
    /// By content id.
    pub contents: BTreeMap<u64, Content>,
}

impl FileIndex {
    pub(crate) fn add(&mut self, directory: Directory) {
        for content in directory.contents {
            self.contents.insert(content.id, content);
        }
        for (path, entry) in directory.files {
            match self.entries.entry(path) {
                std::collections::btree_map::Entry::Vacant(place) => {
                    place.insert(entry);
                }
                // Seen through several file groups: each directory has the file's actions for its group.
                std::collections::btree_map::Entry::Occupied(mut known) => {
                    let merged = merge_actions(&known.get().actions, &entry.actions);
                    known.get_mut().actions = merged;
                }
            }
        }
    }

    /// Every path must have its content.
    pub(crate) fn check(&self) -> Result<()> {
        match self.entries.iter().find(|(_, entry)| !self.contents.contains_key(&entry.content)) {
            Some((path, _)) => Err(bad(format!("Embedded file '{path}' refers to missing content"))),
            None => Ok(()),
        }
    }

    pub(crate) fn list(&self) -> Vec<EmbeddedFile> {
        let file = |(path, entry): (&String, &Entry)| {
            let content = &self.contents[&entry.content];
            EmbeddedFile {
                path: path.clone(),
                media_type: entry.media_type.clone(),
                size: content.size,
                sha256: content.sha256.clone(),
                actions: Json::Object(entry.actions.clone()),
            }
        };
        self.entries.iter().map(file).collect()
    }
}

/// Bytes as lower-case hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = r#"{"files":[{"path":"a.txt","type":"text/plain","content":0}],"contents":[{"id":0,"size":5,"sha256":"00","blockSize":4,"blocks":[{"offset":64,"length":20},{"offset":84,"length":17,"digest":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}]}]}"#;

    #[test]
    fn a_directory_is_read_and_checked() {
        let directory = decode_directory(ONE.as_bytes()).unwrap();
        assert_eq!(directory.files[0].0, "a.txt");
        let content = &directory.contents[0];
        assert_eq!((content.size, content.block_size, content.blocks.len()), (5, 4, 2));
        assert_eq!(content.blocks[0].digest, None);
        assert_eq!(content.blocks[1].digest, Some([0; 32]));
        let mut index = FileIndex::default();
        index.add(directory);
        index.check().unwrap();
        assert_eq!(index.list()[0].size, 5);

        // What a damaged directory can say: each is refused.
        for (from, to) in [
            (r#""size":5"#, r#""size":9"#),                                     // more bytes than its blocks hold
            (r#""blockSize":4"#, r#""blockSize":0"#),                           // no block size
            (r#""length":20"#, r#""length":4294967296"#),                       // a length no section has
            (r#"AAAA="#, r#"AAA="#),                                            // a digest that is not 32 bytes
            (r#""sha256":"00","#, ""),                                          // no SHA-256
            (r#""type":"text/plain","#, ""),                                    // no type
            (r#""blockSize":4,"#, r#""blockSize":4,"key":"AAAA","lock":"l","#), // a lock and a key
            (r#"{"files""#, r#"{"files":[],"files""#),                          // a name twice
        ] {
            assert!(ONE.contains(from), "{from}");
            assert!(decode_directory(ONE.replace(from, to).as_bytes()).is_err(), "{to}");
        }
        // A path whose content no directory holds.
        let mut index = FileIndex::default();
        index.add(decode_directory(ONE.replace(r#""content":0"#, r#""content":1"#).as_bytes()).unwrap());
        assert!(index.check().is_err());
    }

    /// Spec 6.8: a reader gives the actions it knows, of the right types, and takes page settings it does not
    /// know as allowed; a file seen through two groups may do what either allows.
    #[test]
    fn actions_are_read_and_joined() {
        let read = |text: &str| Json::Object(read_actions(Json::parse(text).as_ref()));
        let json = |text: &str| Json::parse(text).unwrap();
        assert_eq!(
            read(r#"{"save":false,"open":true,"pdf":false,"list":false}"#),
            json(r#"{"open":true,"save":false,"list":false,"pdf":false}"#)
        );
        // Unknown actions and values of the wrong type are left out; what is not an object gives nothing.
        assert_eq!(
            read(r#"{"open":"no","save":0,"print":null,"share":false,"image":false,"pdf":"A4"}"#),
            json(r#"{"image":false}"#)
        );
        for nothing in ["null", "[]", "true", r#""open""#, "{}"] {
            assert_eq!(read(nothing), json("{}"), "{nothing}");
        }
        assert_eq!(read_actions(None), Vec::new());
        // Page settings: kept when every member is known and allowed, else taken as true.
        let settings = r#"{"format":"A5","landscape":true,"printBackground":false,"preferCSSPageSize":true,"scale":0.1,"margin":{"top":"12mm","left":"0","right":"0.5in","bottom":"20px"}}"#;
        assert_eq!(read(&format!(r#"{{"pdf":{settings}}}"#)), json(&format!(r#"{{"pdf":{settings}}}"#)));
        assert_eq!(read(r#"{"pdf":{}}"#), json(r#"{"pdf":{}}"#));
        for unknown in [
            r#"{"format":"B5"}"#,
            r#"{"format":5}"#,
            r#"{"landscape":"yes"}"#,
            r#"{"scale":2.01}"#,
            r#"{"scale":0.09}"#,
            r#"{"scale":"1"}"#,
            r#"{"margin":{"top":"12"}}"#,
            r#"{"margin":{"top":"1.mm"}}"#,
            r#"{"margin":{"top":".5mm"}}"#,
            r#"{"margin":{"top":"-1mm"}}"#,
            r#"{"margin":{"top":"1em"}}"#,
            r#"{"margin":{"top":12}}"#,
            r#"{"margin":{"inside":"1mm"}}"#,
            r#"{"margin":"1mm"}"#,
            r#"{"duplex":true}"#,
        ] {
            assert_eq!(read(&format!(r#"{{"pdf":{unknown}}}"#)), json(r#"{"pdf":true}"#), "{unknown}");
        }
        // Two groups: allowed when either allows it, and when either says nothing of it.
        let merge = |a: &str, b: &str| Json::Object(merge_actions(&read_actions(Some(&json(a))), &read_actions(Some(&json(b)))));
        assert_eq!(
            merge(r#"{"open":false,"save":false,"print":false}"#, r#"{"open":false,"save":true}"#),
            json(r#"{"open":false,"save":true}"#)
        );
        assert_eq!(merge(r#"{"open":false}"#, "{}"), json("{}"));
        assert_eq!(merge("{}", r#"{"open":false}"#), json("{}"));
        assert_eq!(merge(r#"{"pdf":false}"#, r#"{"pdf":false}"#), json(r#"{"pdf":false}"#));
        assert_eq!(merge(r#"{"pdf":false}"#, r#"{"pdf":{"format":"A5"}}"#), json(r#"{"pdf":{"format":"A5"}}"#));
        assert_eq!(
            merge(r#"{"pdf":{"format":"A4"}}"#, r#"{"pdf":{"format":"A5"}}"#),
            json(r#"{"pdf":{"format":"A4"}}"#)
        );
        assert_eq!(merge(r#"{"pdf":true}"#, r#"{"pdf":false}"#), json(r#"{"pdf":true}"#));
        assert_eq!(merge(r#"{"pdf":false}"#, "{}"), json("{}"));
    }

    /// A file that two directories list, as a key that sees two file groups reads it: one file, which may do what
    /// either group allows (spec 6.8).
    #[test]
    fn a_file_seen_through_two_groups_has_the_actions_of_both() {
        let directory = |actions: &str| {
            let text = format!(
                r#"{{"files":[{{"path":"a.txt","type":"text/plain","content":0,"actions":{actions}}}],"contents":[{{"id":0,"size":0,"sha256":"00","blockSize":4,"blocks":[]}}]}}"#
            );
            decode_directory(text.as_bytes()).unwrap()
        };
        let mut index = FileIndex::default();
        index.add(directory(r#"{"open":false,"save":false,"print":false}"#));
        index.add(directory(r#"{"open":false,"save":true}"#));
        let files = index.list();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].actions, Json::parse(r#"{"open":false,"save":true}"#).unwrap());
        // A third group that says nothing of the file's actions allows everything.
        index.add(directory("{}"));
        assert_eq!(index.list()[0].actions, Json::Object(Vec::new()));
    }

    #[test]
    fn hex_is_lower_case() {
        assert_eq!(hex(&[0, 0x0f, 0xa0, 0xff]), "000fa0ff");
    }
}
