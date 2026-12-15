//! Embedded files (spec 6.8): the directories that list them, and the files a key sees.

use std::collections::BTreeMap;

use crate::catalog::SectionRef;
use crate::error::{bad, Result};
use crate::json::Json;
use crate::keys;

/// An embedded file that the key can see (spec 6.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedFile {
    /// Its path in the file: relative, with `/` between its parts.
    pub path: String,
    /// Its media type, such as `text/html`.
    pub media_type: String,
    /// Its length in bytes.
    pub size: u64,
    /// The SHA-256 of its bytes, as lower-case hex.
    pub sha256: String,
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
            self.entries.entry(path).or_insert(entry);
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

    #[test]
    fn hex_is_lower_case() {
        assert_eq!(hex(&[0, 0x0f, 0xa0, 0xff]), "000fa0ff");
    }
}
