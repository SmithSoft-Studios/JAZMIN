//! Embedded files (spec 6.8): the directories that list them, and the files a key sees.

use std::collections::BTreeMap;

use crate::catalog::SectionRef;
use crate::error::{bad, Result};
use crate::json::Json;
use crate::keys;
use crate::locks::{self, Lock};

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
    /// that sees the file from reading it. A file seen through several groups may do what any of them allows.
    pub actions: Json,
    /// The groups that may see the file (spec 6.8): `Some` for the owner of a shared file and for files that are
    /// not shared, with `*` for everyone; `None` for a file seen through an access key, which is not told them.
    pub groups: Option<Vec<String>>,
    /// The owner of a shared file only: each group's actions as a JSON object (group name to its actions object),
    /// when the groups' actions differ (spec 6.8). `None` when they are the same, or for any key but the owner.
    pub group_actions: Option<Json>,
    /// A page of the document that only the file's groups' keys know of (spec 6.8), as the group's directory has
    /// it, a JSON object. `None` for a file that is not a page, and for a file that is not shared.
    pub page: Option<Json>,
    /// The id of the lock the file is behind (spec 6.8.1), in an access-controlled file: its bytes are read once
    /// `Reader::unlock` has opened that lock. `None` for a file with no lock.
    pub lock: Option<String>,
}

/// A saved export shape (spec 6.8): a named shape that a file keeps, for viewers and tools to offer by name.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedShape {
    /// Its name: unique in the file.
    pub name: String,
    pub description: Option<String>,
    /// Whether it is the one to offer first.
    pub default: bool,
    /// The table the shape reads. `None`: the file's first table.
    pub table: Option<String>,
    /// The export shape (spec 10.4), a JSON object.
    pub shape: Json,
}

/// The order of names as text that every JAZMIN library gives: by UTF-16 code unit. It differs from the order
/// of the UTF-8 bytes only where a character outside the Basic Multilingual Plane meets one from U+E000 on.
pub(crate) fn text_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// A directory's saved shapes: its well-formed entries. A reader ignores the others (spec 6.8).
fn directory_shapes(directory: &Json) -> Vec<SavedShape> {
    let entries = directory.get("shapes").and_then(Json::as_array).unwrap_or_default();
    entries.iter().filter_map(saved_shape).collect()
}

/// A saved shape as a directory lists it; `None` when it is not well formed.
fn saved_shape(entry: &Json) -> Option<SavedShape> {
    let text_or_absent = |name: &str| entry.get(name).is_none_or(|value| value.as_str().is_some());
    let (name, shape) = (entry.get("name").and_then(Json::as_str)?, entry.get("shape")?);
    let groups = entry.get("groups");
    let well_formed = entry.as_object().is_some()
        && !name.is_empty()
        && shape.as_object().is_some()
        && text_or_absent("description")
        && text_or_absent("table")
        && entry.get("default").is_none_or(|value| value.as_bool().is_some())
        && groups.is_none_or(|g| g.as_array().is_some_and(|g| g.iter().all(|name| name.as_str().is_some())));
    well_formed.then(|| SavedShape {
        name: name.to_owned(),
        description: entry
            .get("description")
            .and_then(Json::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
        default: entry.get("default").and_then(Json::as_bool).unwrap_or(false),
        table: entry.get("table").and_then(Json::as_str).map(str::to_owned),
        shape: shape.clone(),
    })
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
    /// The groups the entry names, in a file that is not shared (spec 6.8); `None` when it names none (a shared
    /// file's per-group directory, whose group is known only to the owner, from the owner directory).
    pub groups: Option<Vec<String>>,
    /// The page of the document this directory says the file is (spec 6.8), as the directory has it; `None` for a
    /// file that is not a page.
    pub page: Option<Json>,
    /// The owner's view of each group's actions (spec 6.8): for every file group this key is the owner of and
    /// opened, the group's name with its actions as stored. Built in [`FileIndex::add`], empty for any other key.
    pub group_actions: Vec<(String, Vec<(String, Json)>)>,
}

/// One file directory, checked.
pub(crate) struct Directory {
    pub files: Vec<(String, Entry)>,
    pub contents: Vec<Content>,
    pub shapes: Vec<SavedShape>,
    pub locks: Vec<Lock>,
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
        // The groups the entry names (a file that is not shared); a shared file's per-group directory names none.
        let groups = f
            .get("groups")
            .and_then(Json::as_array)
            .map(|names| names.iter().filter_map(Json::as_str).map(str::to_owned).collect());
        let entry = Entry {
            media_type: media_type.to_owned(),
            content,
            actions: read_actions(f.get("actions")),
            groups,
            // The page is surfaced as the directory stores it (a JSON object); any other JSON value is ignored.
            page: f.get("page").filter(|page| page.as_object().is_some()).cloned(),
            group_actions: Vec::new(),
        };
        files.push((path.to_owned(), entry));
    }
    let locks = locks::directory_locks(&directory).ok_or_else(malformed)?;
    let shapes = directory_shapes(&directory);
    Ok(Directory {
        files,
        contents,
        shapes,
        locks,
    })
}

/// A block of a stored content, read: its bytes, and as it was stored.
pub(crate) struct Block {
    /// The codec of `stored` (spec 4.3): 0 when it is the bytes themselves.
    pub codec: u8,
    pub stored: Vec<u8>,
    /// The bytes, when `stored` is them compressed.
    pub unpacked: Option<Vec<u8>>,
}

impl Block {
    pub(crate) fn bytes(&self) -> &[u8] {
        self.unpacked.as_deref().unwrap_or(&self.stored)
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.unpacked.unwrap_or(self.stored)
    }
}

/// A stored content as its directory describes it, for a file written again.
pub(crate) struct ContentFacts<'a> {
    pub size: u64,
    /// As lower-case hex.
    pub sha256: &'a str,
    pub block_size: u64,
    /// The lock it is behind (spec 6.8.1).
    pub lock: Option<&'a str>,
}

/// What one file group's directory says of a file, when the file is written again (spec 11.1).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InGroup {
    pub group: String,
    pub actions: Vec<(String, Json)>,
    /// The file is a page of the document that only this group's keys know of (spec 6.8), as the directory has it.
    pub page: Option<Json>,
}

/// A stored file to be written again: what each group that sees it is told of it.
#[derive(Debug)]
pub(crate) struct KeptFile {
    pub path: String,
    pub media_type: String,
    pub groups: Vec<InGroup>,
}

/// The stored files and saved shapes of a file, to be written again as its directories have them.
#[derive(Debug, Default)]
pub(crate) struct KeptFiles {
    pub files: Vec<KeptFile>,
    pub shapes: Vec<crate::writer::SaveShape>,
}

impl KeptFiles {
    /// Adds a directory that [`decode_directory`] has checked. `group` is the name of the file group whose directory
    /// it is; `None` for the one directory of a file that is not shared, which names the groups of each entry.
    pub(crate) fn add(&mut self, raw: &[u8], group: Option<&str>) -> Result<()> {
        let directory = std::str::from_utf8(raw)
            .ok()
            .and_then(Json::parse_unique)
            .ok_or_else(|| bad("An embedded-file directory is not valid JSON, or repeats a name in one object"))?;
        let groups_of = |entry: &Json| -> Vec<String> {
            if let Some(group) = group {
                return vec![group.to_owned()];
            }
            let named = entry.get("groups").and_then(Json::as_array).unwrap_or_default();
            let named: Vec<String> = named.iter().filter_map(Json::as_str).map(str::to_owned).collect();
            if named.is_empty() {
                vec!["*".to_owned()]
            } else {
                named
            }
        };
        let mut known: std::collections::HashMap<String, usize> = self.files.iter().enumerate().map(|(at, file)| (file.path.clone(), at)).collect();
        for entry in directory.get("files").and_then(Json::as_array).unwrap_or_default() {
            let text = |name: &str| entry.get(name).and_then(Json::as_str).map(str::to_owned);
            let (Some(path), Some(media_type)) = (text("path"), text("type")) else {
                return Err(bad("An embedded-file directory is malformed"));
            };
            let actions = read_actions(entry.get("actions"));
            let at = *known.entry(path.clone()).or_insert_with(|| {
                self.files.push(KeptFile {
                    path,
                    media_type,
                    groups: Vec::new(),
                });
                self.files.len() - 1
            });
            let file = &mut self.files[at];
            for name in groups_of(entry) {
                if !file.groups.iter().any(|known| known.group == name) {
                    file.groups.push(InGroup {
                        group: name,
                        actions: actions.clone(),
                        // Only a shared file's directories say which pages their keys know of.
                        page: group.and_then(|_| entry.get("page").cloned()),
                    });
                }
            }
        }
        for entry in directory.get("shapes").and_then(Json::as_array).unwrap_or_default() {
            let Some(shape) = saved_shape(entry) else { continue };
            let groups = groups_of(entry);
            match self.shapes.iter_mut().find(|known| known.name == shape.name) {
                Some(known) => known.groups.extend(groups),
                None => self.shapes.push(crate::writer::SaveShape {
                    name: shape.name,
                    shape: shape.shape,
                    description: shape.description,
                    default: shape.default,
                    table: shape.table,
                    groups,
                }),
            }
        }
        Ok(())
    }
}

/// The embedded files of an open file that its key sees: the directories the key opens, joined (spec 6.8).
#[derive(Debug, Default)]
pub(crate) struct FileIndex {
    /// By path. A path that several directories list is the same file in each.
    pub entries: BTreeMap<String, Entry>,
    /// By content id.
    pub contents: BTreeMap<u64, Content>,
    /// The saved shapes of the directories the key opens, by name. A shape that several list is the same in each.
    pub shapes: BTreeMap<String, SavedShape>,
    /// The locks of the directories the key opens, by id (spec 6.8.1): each directory has the sealed keys of its
    /// own contents.
    pub locks: BTreeMap<String, Lock>,
}

impl FileIndex {
    /// Adds a directory the key opened. `group` is the file group's real name when the key is the owner (from the
    /// owner directory), so the owner surfaces each file's groups and each group's actions; `None` for any other
    /// key, and for a file that is not shared (whose entries name their own groups). `access`: the file is
    /// access-controlled, so a file's page (spec 6.8), which only such a file has, is surfaced.
    pub(crate) fn add(&mut self, directory: Directory, group: Option<&str>, access: bool) {
        for content in directory.contents {
            self.contents.insert(content.id, content);
        }
        for shape in directory.shapes {
            self.shapes.entry(shape.name.clone()).or_insert(shape);
        }
        for mut lock in directory.locks {
            match self.locks.get_mut(&lock.id) {
                Some(known) => {
                    for (content, sealed) in std::mem::take(&mut lock.sealed) {
                        known.sealed.entry(content).or_insert(sealed);
                    }
                }
                None => {
                    self.locks.insert(lock.id.clone(), lock);
                }
            }
        }
        for (path, mut entry) in directory.files {
            // A page belongs to an access-controlled file: anything a damaged plain file carries is left out.
            if !access {
                entry.page = None;
            }
            // The groups the file is in: those its entry names (a file that is not shared), else, for the owner,
            // the directory's own group. An access key is told neither.
            let groups = entry.groups.take().or_else(|| group.map(|name| vec![name.to_owned()]));
            // The owner keeps each group's actions, keyed by the directory's group name (spec 6.8).
            let own = group.map(|name| (name.to_owned(), entry.actions.clone()));
            match self.entries.entry(path) {
                std::collections::btree_map::Entry::Vacant(place) => {
                    entry.groups = groups;
                    entry.group_actions = own.into_iter().collect();
                    place.insert(entry);
                }
                // Seen through several file groups: an action is allowed when any of them allows it; the groups and
                // each group's actions build up, and the page (the same in each directory) is taken once.
                std::collections::btree_map::Entry::Occupied(mut known) => {
                    let known = known.get_mut();
                    known.actions = merge_actions(&known.actions, &entry.actions);
                    if let (Some(into), Some(more)) = (known.groups.as_mut(), &groups) {
                        for name in more {
                            if !into.contains(name) {
                                into.push(name.clone());
                            }
                        }
                        into.sort_by(|a, b| text_order(a, b));
                    }
                    if let Some(own) = own {
                        known.group_actions.push(own);
                    }
                    if known.page.is_none() {
                        known.page = entry.page;
                    }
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
            // The groups a file lists everyone among are given as everyone (spec 6.8).
            let groups = entry.groups.clone().map(|groups| match groups.iter().any(|name| name == "*") {
                true => vec!["*".to_owned()],
                false => groups,
            });
            // The owner sees each group's actions only when they differ (what any of them allows is in `actions`).
            let differ = entry
                .group_actions
                .iter()
                .map(|(_, actions)| Json::Object(actions.clone()).to_string())
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                > 1;
            let group_actions = differ.then(|| {
                Json::Object(
                    entry
                        .group_actions
                        .iter()
                        .map(|(name, actions)| (name.clone(), Json::Object(actions.clone())))
                        .collect(),
                )
            });
            EmbeddedFile {
                path: path.clone(),
                media_type: entry.media_type.clone(),
                size: content.size,
                sha256: content.sha256.clone(),
                actions: Json::Object(entry.actions.clone()),
                groups,
                group_actions,
                page: entry.page.clone(),
                lock: content.lock.clone(),
            }
        };
        let mut files: Vec<EmbeddedFile> = self.entries.iter().map(file).collect();
        files.sort_by(|a, b| text_order(&a.path, &b.path));
        files
    }
}

/// Bytes as lower-case hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The groups of a file and of a shape: those its entry names in a file that is not shared, and in a shared file
    /// each group whose directory lists it.
    #[test]
    fn what_is_written_again_keeps_its_groups() {
        let directory = |groups: &str| {
            format!(r#"{{"files":[{{"path":"a","type":"t","content":0{groups}}}],"contents":[],"shapes":[{{"name":"s","shape":{{}}{groups}}}]}}"#)
        };
        let groups = |kept: &KeptFiles| {
            let of_file: Vec<String> = kept.files[0].groups.iter().map(|known| known.group.clone()).collect();
            assert_eq!((kept.files.len(), kept.shapes.len()), (1, 1));
            assert_eq!(of_file, kept.shapes[0].groups);
            of_file
        };
        let mut one = KeptFiles::default();
        one.add(directory(r#","groups":["A","B"]"#).as_bytes(), None).unwrap();
        assert_eq!(groups(&one), ["A", "B"]);
        let mut everyone = KeptFiles::default();
        everyone.add(directory("").as_bytes(), None).unwrap();
        assert_eq!(groups(&everyone), ["*"]);
        let mut shared = KeptFiles::default();
        shared.add(directory("").as_bytes(), Some("A")).unwrap();
        shared.add(directory("").as_bytes(), Some("B")).unwrap();
        assert_eq!(groups(&shared), ["A", "B"]);
    }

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
        index.add(directory, None, false);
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
        index.add(
            decode_directory(ONE.replace(r#""content":0"#, r#""content":1"#).as_bytes()).unwrap(),
            None,
            false,
        );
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
        index.add(directory(r#"{"open":false,"save":false,"print":false}"#), None, false);
        index.add(directory(r#"{"open":false,"save":true}"#), None, false);
        let files = index.list();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].actions, Json::parse(r#"{"open":false,"save":true}"#).unwrap());
        // A third group that says nothing of the file's actions allows everything.
        index.add(directory("{}"), None, false);
        assert_eq!(index.list()[0].actions, Json::Object(Vec::new()));
    }

    /// Spec 6.8: a reader takes a directory's well-formed shapes and ignores the others.
    #[test]
    fn saved_shapes_that_are_not_well_formed_are_ignored() {
        let directory = |shapes: &str| {
            let text = format!(r#"{{"files":[],"contents":[],"shapes":{shapes}}}"#);
            decode_directory(text.as_bytes()).unwrap().shapes
        };
        let read = directory(
            r#"[
            {"name":"A","shape":{"$rows":"id"},"description":"","default":false,"groups":["*"]},
            {"name":"B","shape":{},"description":"About B","default":true,"table":"second","more":1},
            {"name":"","shape":{}}, {"name":7,"shape":{}}, {"shape":{}}, {"name":"no shape"},
            {"name":"C","shape":[]}, {"name":"D","shape":"id"}, {"name":"E","shape":{},"description":7},
            {"name":"F","shape":{},"default":"yes"}, {"name":"G","shape":{},"table":7},
            {"name":"H","shape":{},"groups":"*"}, {"name":"I","shape":{},"groups":[7]},
            7, null, "J", ["K"]
        ]"#,
        );
        assert_eq!(read.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        assert_eq!((read[0].description.as_deref(), read[0].default, read[0].table.as_deref()), (None, false, None));
        assert_eq!(
            (read[1].description.as_deref(), read[1].default, read[1].table.as_deref()),
            (Some("About B"), true, Some("second"))
        );
        assert_eq!(read[0].shape, Json::parse(r#"{"$rows":"id"}"#).unwrap());
        for nothing in ["null", "{}", r#""shapes""#, "7"] {
            assert!(directory(nothing).is_empty(), "{nothing}");
        }
        assert!(decode_directory(br#"{"files":[],"contents":[]}"#).unwrap().shapes.is_empty());
    }

    /// Names as text are in the order of their UTF-16 code units, as the JavaScript and .NET libraries give them.
    #[test]
    fn names_are_ordered_as_every_library_orders_them() {
        let mut names = ["b", "\u{1F600}", "a", "\u{FF5E}", "B", "é"];
        names.sort_by(|a, b| text_order(a, b));
        assert_eq!(names, ["B", "a", "b", "é", "\u{1F600}", "\u{FF5E}"]);
        // The UTF-8 bytes order the last two the other way round.
        assert!("\u{1F600}" > "\u{FF5E}");
    }

    #[test]
    fn hex_is_lower_case() {
        assert_eq!(hex(&[0, 0x0f, 0xa0, 0xff]), "000fa0ff");
    }
}
