//! A new version of a file takes the file's place (spec 11, 11.1), and the file keeps what protects it (TASKS H-108):
//! on Linux and macOS its permissions, its owner and its group, and on Linux its extended access list.
//!
//! A new file is its maker's, with its maker's group and the access list its folder gives. Put in the place as it is,
//! it can shut out the file's owner, or let in people the file did not. So the new file is given what protects the
//! old one first, and then takes the place in one step. Where it cannot be given, the new version's bytes are written
//! into the file that is there, which stays the same file.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// A name beside `path` that no other file has: in the same folder, so that the file can take the place of `path`.
fn beside(path: &Path, ending: &str) -> Result<PathBuf> {
    let random: [u8; 6] = crate::crypto::random_bytes()?;
    let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let mut name = path
        .file_name()
        .ok_or_else(|| Error::Validation("The path names no file".into()))?
        .to_os_string();
    name.push(format!(".{hex}.{ending}"));
    Ok(path.with_file_name(name))
}

/// A path beside `path` for a file that is to take its place once it is whole (see [`put_in_place`]): in the same
/// folder, with a name no other file has. [`create_beside`] makes the file too, for its writer alone.
pub fn path_beside(path: &Path) -> Result<PathBuf> {
    beside(path, "tmp")
}

/// Makes the file beside `path` that the new version of `path` is written to (see [`put_in_place`]), and gives its
/// path. Where a file is at `path`, the new one will hold its whole new version: so it is its writer's alone while it
/// is written (mode 600), and is given that file's permissions, owner and group when it takes the place.
pub fn create_beside(path: &Path) -> Result<(PathBuf, File)> {
    let temp = beside(path, "tmp")?;
    let mut options = fs::OpenOptions::new();
    // A new file only: one of that name that is there already is not ours to overwrite, or to remove on an error.
    options.write(true).create_new(true);
    #[cfg(unix)]
    if path.exists() {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&temp)?;
    Ok((temp, file))
}

/// Puts the file at `temp`, made beside `path` (see [`create_beside`]), in the place of `path` in one step: a reader
/// sees the file that was there or the new one, never half of one. A file that was there gives the new one its
/// permissions, its owner and its group, and on Linux its extended access list; where the new file cannot be given
/// them, its bytes are written into the file that is there.
pub fn put_in_place(temp: &Path, path: &Path) -> Result<()> {
    if path.exists() {
        replace_file(temp, path)
    } else {
        Ok(fs::rename(temp, path)?)
    }
}

/// Puts `temp` in the place of `path` in one step, with what protects the file: readers never see half a file.
pub(crate) fn replace_file(temp: &Path, path: &Path) -> Result<()> {
    #[cfg(unix)]
    if !unix::given_what_protects(temp, path)? {
        return unix::write_into(temp, path);
    }
    // Windows: the read-only flag, as before. The access list of the file is not kept there yet (TASKS H-108).
    #[cfg(not(unix))]
    fs::set_permissions(temp, fs::metadata(path)?.permissions())?;
    match fs::rename(temp, path) {
        Ok(()) => Ok(()),
        // Windows refuses to replace a file another program has open, unless that program allows it to be renamed:
        // the open file is moved aside, and the new version takes its place (spec 11.1, W-1).
        Err(error) if cfg!(windows) && error.kind() == std::io::ErrorKind::PermissionDenied => {
            let aside = beside(path, "old")?;
            fs::rename(path, &aside).map_err(|_| {
                Error::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "Cannot replace {}: another program has it open and does not allow it to be renamed",
                        path.display()
                    ),
                ))
            })?;
            if let Err(error) = fs::rename(temp, path) {
                let _ = fs::rename(&aside, path);
                return Err(error.into());
            }
            // The old version goes once its readers close it; a leftover is harmless.
            let _ = fs::remove_file(&aside);
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
mod unix {
    use std::fs::{self, File};
    use std::io::{self, Read, Write};
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use super::beside;
    use crate::error::{Error, Result};

    /// The system's error for what is not this user's to do (`EPERM`), on Linux and on macOS.
    const NOT_PERMITTED: i32 = 1;

    /// Gives the new file what protects the file that is there: its owner and group, then its permissions. False
    /// where it cannot be given: the caller then writes the new version into the file that is there, which keeps
    /// them. Only root gives a file away; another user gives a group they are in.
    pub fn given_what_protects(temp: &Path, path: &Path) -> Result<bool> {
        #[cfg(test)]
        if super::tests::CANNOT_GIVE.get() {
            return Ok(false);
        }
        let was = fs::metadata(path)?;
        let made = fs::metadata(temp)?;
        if (made.uid(), made.gid()) != (was.uid(), was.gid()) {
            match give_owner(temp, was.uid(), was.gid()) {
                Ok(()) => {}
                Err(error) if error.raw_os_error() == Some(NOT_PERMITTED) => return Ok(false),
                Err(error) => return Err(error.into()),
            }
        }
        // After the owner: giving a file away clears some of its permissions.
        fs::set_permissions(temp, was.permissions())?;
        Ok(lists_let(path, temp))
    }

    /// Whether the extended access lists of the two let the new file take the place: not where they differ.
    #[cfg(target_os = "linux")]
    fn lists_let(path: &Path, temp: &Path) -> bool {
        super::lists::extended_lists(path, temp) != super::lists::Lists::Differ
    }

    /// macOS: extended access lists are not looked at yet (TASKS H-108).
    #[cfg(not(target_os = "linux"))]
    fn lists_let(_path: &Path, _temp: &Path) -> bool {
        true
    }

    fn give_owner(temp: &Path, owner: u32, group: u32) -> io::Result<()> {
        #[cfg(test)]
        if let Some(error) = super::tests::OWNER_ERROR.get() {
            return Err(io::Error::from_raw_os_error(error));
        }
        std::os::unix::fs::chown(temp, Some(owner), Some(group))
    }

    /// The new version's bytes written into the file that is there, which stays the file it was: its owner, its
    /// group and its access list are kept. This is not one step. While it is written the file is part old and part
    /// new, so a reader that has it open is given a format error (spec 4.3), and a process that is stopped leaves a
    /// file that is not whole: the whole new version is then still beside it. It is done only where a new file
    /// cannot be given what protects the old one.
    pub fn write_into(temp: &Path, path: &Path) -> Result<()> {
        #[cfg(test)]
        super::tests::WRITTEN_INTO.set(super::tests::WRITTEN_INTO.get() + 1);
        let mut from = File::open(temp)?;
        let mut to = fs::OpenOptions::new().write(true).open(path)?;
        let mut begun = false; // a byte of the file that is there may have been changed
        match copy_into(&mut from, &mut to, &mut begun) {
            Ok(()) => {
                drop(from);
                Ok(fs::remove_file(temp)?)
            }
            Err(error) if !begun => Err(error.into()), // the file is as it was, and the caller removes the new one
            Err(error) => {
                // The file is part written. The whole new version is kept, under a name that its caller does not
                // remove.
                drop(from);
                let kept = beside(path, "new")?;
                fs::rename(temp, &kept)?;
                Err(Error::Io(io::Error::new(
                    error.kind(),
                    format!(
                        "{} could not be written whole ({error}). Its new version is whole in {}: put that file in its place.",
                        path.display(),
                        kept.display()
                    ),
                )))
            }
        }
    }

    fn copy_into(from: &mut File, to: &mut File, begun: &mut bool) -> io::Result<()> {
        let mut block = vec![0u8; from.metadata()?.len().clamp(1, 1 << 20) as usize];
        let mut length = 0u64;
        for _number in 0usize.. {
            let mut filled = 0;
            while filled < block.len() {
                match from.read(&mut block[filled..]) {
                    Ok(0) => break,
                    Ok(read) => filled += read,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
            if filled == 0 {
                break;
            }
            #[cfg(test)]
            if super::tests::FAIL_AT_BLOCK.get() == Some(_number) {
                return Err(io::Error::other("the disk is gone"));
            }
            *begun = true;
            to.write_all(&block[..filled])?;
            length += filled as u64;
        }
        *begun = true;
        to.set_len(length)?; // what is left of a longer old version goes
        to.sync_all()
    }
}

/// Linux: the extended access list of a file (the entries of `setfacl`). The standard library has no call that reads
/// or gives one, so the system's own tools are asked, as the JavaScript library asks them.
#[cfg(target_os = "linux")]
mod lists {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    #[derive(Debug, PartialEq)]
    pub enum Lists {
        /// The two files have the same list (nearly always: none, or the one their folder gives).
        Same,
        /// They differ, or one has a list and it is not known which.
        Differ,
        /// No tool of this system tells.
        Unknown,
    }

    /// Where the tools are looked for: the system's folders, and never a program found by `PATH`.
    fn tool_folders() -> Vec<PathBuf> {
        #[cfg(test)]
        if let Some(folders) = super::tests::TOOL_FOLDERS.with_borrow(Clone::clone) {
            return folders;
        }
        vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")]
    }

    /// What a tool of the system prints, or None where it is not there or fails.
    fn tool_output(name: &str, arguments: &[&OsStr]) -> Option<String> {
        let tool = tool_folders().into_iter().map(|folder| folder.join(name)).find(|tool| tool.is_file())?;
        #[cfg(test)]
        super::tests::TOOLS_RUN.with_borrow_mut(|run| run.push(name.to_owned()));
        let output = Command::new(tool)
            .args(arguments)
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Whether the file and the new file beside it have the same extended access list. `getfacl` gives both lists.
    /// Without it `ls` tells only whether a file has one: where either has, they are taken to differ. Where neither
    /// tool tells (the `ls` of Alpine does not, and an image with no tools has none), nothing is known, and the
    /// file is replaced as before.
    pub fn extended_lists(path: &Path, temp: &Path) -> Lists {
        let files = [OsStr::new("--"), path.as_os_str(), temp.as_os_str()];
        let asked = [&[OsStr::new("-c"), OsStr::new("-n"), OsStr::new("-E")][..], &files[..]].concat();
        if let Some(text) = tool_output("getfacl", &asked) {
            let lists: Vec<&str> = text.split("\n\n").map(|list| list.trim_matches('\n')).filter(|list| !list.is_empty()).collect();
            if lists.len() == 2 {
                return if lists[0] == lists[1] { Lists::Same } else { Lists::Differ };
            }
        }
        // One line for each file, with a name that has a line end in it written on one line (-b): ten characters of
        // its kind and permissions, and then a `+` where it has an extended list.
        let asked = [&[OsStr::new("-ldb")][..], &files[..]].concat();
        let Some(text) = tool_output("ls", &asked) else {
            return Lists::Unknown;
        };
        let lines: Vec<&[u8]> = text.lines().filter(|line| !line.is_empty()).map(str::as_bytes).collect();
        let told = |line: &&[u8]| line.len() > 10 && line[..10].iter().all(|byte| *byte == b'-' || byte.is_ascii_alphabetic());
        if lines.len() != 2 || !lines.iter().all(told) {
            return Lists::Unknown;
        }
        if lines.iter().any(|line| line[10] == b'+') {
            Lists::Differ
        } else {
            Lists::Same
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::reader::{OpenOptions, Reader};
    use crate::update::{compact, rotate_key, update, update_with, TableChanges, Update};
    use crate::value::{Column, Type, Value};
    use crate::writer::{WriteOptions, WriteTable, Writer};
    use crate::Error;

    thread_local! {
        /// A new file cannot be given what protects the old one, as where the system does not let this user.
        pub static CANNOT_GIVE: Cell<bool> = const { Cell::new(false) };
        /// The system's error when the owner is given, in place of the call.
        pub static OWNER_ERROR: Cell<Option<i32>> = const { Cell::new(None) };
        /// The block of a megabyte at which a write into the file fails.
        pub static FAIL_AT_BLOCK: Cell<Option<usize>> = const { Cell::new(None) };
        /// The number of new versions written into the file that was there.
        pub static WRITTEN_INTO: Cell<usize> = const { Cell::new(0) };
        /// The folders the system's tools are looked for in, in place of the system's.
        pub static TOOL_FOLDERS: RefCell<Option<Vec<PathBuf>>> = const { RefCell::new(None) };
        /// The tools that were run.
        pub static TOOLS_RUN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// A folder of its own for each test, removed when it ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Folder {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!("jazmin-replace-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir_all(&path).unwrap();
            Folder(path)
        }

        fn file(&self) -> PathBuf {
            self.0.join("people.jzm")
        }

        /// The names of the other files in the folder: a call leaves none of its own behind.
        fn besides(&self) -> Vec<String> {
            let names = fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned());
            let mut names: Vec<String> = names.filter(|name| name != "people.jzm").collect();
            names.sort();
            names
        }

        fn clear(&self) {
            for entry in fs::read_dir(&self.0).unwrap() {
                fs::remove_file(entry.unwrap().path()).unwrap();
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn columns() -> Vec<Column> {
        let column = |name: &str, column_type| Column {
            name: name.into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        vec![column("id", Type::Int), column("name", Type::String)]
    }

    /// Text that does not compress: 64 characters that differ from row to row.
    fn noise(id: usize) -> String {
        let mut state = (id as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut text = String::with_capacity(64);
        for _ in 0..64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            text.push(char::from(b'!' + (state % 90) as u8));
        }
        text
    }

    /// The bytes of a file of `rows` rows.
    fn bytes(rows: usize, key: Option<&str>, random: bool) -> Vec<u8> {
        let options = WriteOptions {
            key: key.map(Into::into),
            ..WriteOptions::default()
        };
        let mut writer = Writer::new(Vec::new(), columns(), &options).unwrap();
        for id in 0..rows {
            let name = if random { noise(id) } else { format!("name {id}") };
            writer.write_row(vec![Value::Int(id as i64), Value::String(name)]).unwrap();
        }
        writer.finish().unwrap()
    }

    fn rows(path: &Path, key: Option<&str>) -> usize {
        let options = key.map(OpenOptions::key).unwrap_or_default();
        let reader = Reader::open_path_with(path, &options).unwrap();
        reader.table(None).unwrap().row_count() as usize
    }

    fn one_more() -> Update {
        let changes = TableChanges {
            insert: vec![vec![Value::Int(7), Value::String("Gus".into())]],
            ..TableChanges::default()
        };
        Update {
            tables: vec![(String::new(), changes)],
            ..Update::default()
        }
    }

    /// A new version put in the file's place as a writer of a binding does: made beside it, then put in place.
    fn write_over(path: &Path, content: &[u8]) -> crate::Result<()> {
        let (temp, mut file) = super::create_beside(path)?;
        std::io::Write::write_all(&mut file, content)?;
        file.sync_all()?;
        drop(file);
        super::put_in_place(&temp, path).inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
    }

    /// Each call that puts a new version in the file's place: what it is, the file before it, the call, and the rows
    /// after it.
    #[allow(clippy::type_complexity)]
    fn calls() -> Vec<(&'static str, Vec<u8>, Box<dyn Fn(&Path)>, Box<dyn Fn(&Path) -> usize>)> {
        let key = crate::generate_key().unwrap();
        let new_key = crate::generate_key().unwrap();
        let (old, new, opens) = (key.clone(), new_key.clone(), new_key.clone());
        vec![
            (
                "a writer over the file",
                bytes(2, None, false),
                Box::new(|path| write_over(path, &bytes(3, None, false)).unwrap()),
                Box::new(|path| rows(path, None)),
            ),
            (
                "update",
                bytes(2, None, false),
                Box::new(|path| drop(update(path, &one_more()).unwrap())),
                Box::new(|path| rows(path, None)),
            ),
            (
                "compact",
                bytes(3, None, false),
                Box::new(|path| drop(compact(path, &Update::default()).unwrap())),
                Box::new(|path| rows(path, None)),
            ),
            (
                "rotate_key",
                bytes(3, Some(&key), false),
                Box::new(move |path| {
                    rotate_key(path, Some(&old), None, Some(&new), None, None).unwrap();
                }),
                Box::new(move |path| rows(path, Some(&opens))),
            ),
        ]
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    fn owner(path: &Path) -> (u32, u32) {
        let was = fs::metadata(path).unwrap();
        (was.uid(), was.gid())
    }

    fn number(path: &Path) -> u64 {
        fs::metadata(path).unwrap().ino()
    }

    /// The user that runs the tests, and the group of the files they make.
    fn me(folder: &Folder) -> (u32, u32) {
        let probe = folder.0.join("probe");
        fs::write(&probe, "").unwrap();
        let mine = owner(&probe);
        fs::remove_file(&probe).unwrap();
        mine
    }

    /// What a program of the system prints, or None where it is not there or fails.
    fn run(program: &str, arguments: &[&str]) -> Option<String> {
        let output = Command::new(program).args(arguments).output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// A group this user is in that is not the group of the files they make.
    fn another_group(folder: &Folder) -> Option<u32> {
        let (_, mine) = me(folder);
        let groups = run("id", &["-G"])?;
        groups.split_whitespace().filter_map(|group| group.parse().ok()).find(|group| *group != mine)
    }

    /// The file given another owner or group than a new file gets, where this user can.
    fn given_away(folder: &Folder) -> bool {
        let path = folder.file();
        if me(folder).0 == 0 {
            return std::os::unix::fs::chown(&path, Some(1234), Some(2345)).is_ok();
        }
        another_group(folder).is_some_and(|group| std::os::unix::fs::chown(&path, None, Some(group)).is_ok())
    }

    #[test]
    fn a_file_of_another_owner_and_group_keeps_both_and_its_permissions_when_root_puts_a_new_version_in_its_place() {
        let folder = Folder::new();
        if me(&folder).0 != 0 {
            return;
        }
        let path = folder.file();
        for (what, before, call, after) in calls() {
            folder.clear();
            fs::write(&path, before).unwrap();
            std::os::unix::fs::chown(&path, Some(1234), Some(2345)).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
            let was = number(&path);
            WRITTEN_INTO.set(0);
            call(&path);
            assert_eq!((owner(&path), mode(&path)), ((1234, 2345), 0o640), "{what}");
            assert_ne!(number(&path), was, "{what}: a new file took the place, in one step");
            assert_eq!(WRITTEN_INTO.get(), 0, "{what}");
            assert_eq!(after(&path), 3, "{what}");
            assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
        }
    }

    #[test]
    fn a_file_of_ones_own_in_another_of_ones_groups_keeps_that_group() {
        let folder = Folder::new();
        let (user, _) = me(&folder);
        let Some(group) = another_group(&folder).filter(|_| user != 0) else {
            return;
        };
        let path = folder.file();
        for (what, before, call, after) in calls() {
            folder.clear();
            fs::write(&path, before).unwrap();
            std::os::unix::fs::chown(&path, None, Some(group)).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).unwrap();
            let was = number(&path);
            call(&path);
            assert_eq!((owner(&path), mode(&path)), ((user, group), 0o660), "{what}");
            assert_ne!(number(&path), was, "{what}: a new file took the place, in one step");
            assert_eq!(after(&path), 3, "{what}");
            assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
        }
    }

    #[test]
    fn where_a_new_file_cannot_be_given_the_owner_the_new_version_is_written_into_the_file_that_is_there() {
        let folder = Folder::new();
        let path = folder.file();
        fs::write(&path, bytes(2, None, false)).unwrap();
        if !given_away(&folder) {
            return;
        }
        let (was, kept) = (number(&path), owner(&path));
        OWNER_ERROR.set(Some(1)); // not this user's to give
        WRITTEN_INTO.set(0);
        update(&path, &one_more()).unwrap();
        OWNER_ERROR.set(None);
        assert_eq!(WRITTEN_INTO.get(), 1);
        assert_eq!(number(&path), was, "it is the file that was there");
        assert_eq!(owner(&path), kept);
        assert_eq!(rows(&path, None), 3);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }

    #[test]
    fn another_error_of_the_system_when_the_owner_is_given_is_that_error_and_the_file_stays_as_it_was() {
        let folder = Folder::new();
        let path = folder.file();
        fs::write(&path, bytes(2, None, false)).unwrap();
        if !given_away(&folder) {
            return;
        }
        let was = fs::read(&path).unwrap();
        OWNER_ERROR.set(Some(5)); // an error of the disk
        let error = update(&path, &one_more()).unwrap_err();
        OWNER_ERROR.set(None);
        assert!(matches!(&error, Error::Io(error) if error.raw_os_error() == Some(5)), "{error}");
        assert_eq!(fs::read(&path).unwrap(), was);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }

    #[test]
    fn a_new_version_written_into_the_file_is_whole_there_and_nothing_is_left_beside_it() {
        let folder = Folder::new();
        let path = folder.file();
        CANNOT_GIVE.set(true);
        for (what, before, call, after) in calls() {
            folder.clear();
            fs::write(&path, before).unwrap();
            let was = number(&path);
            WRITTEN_INTO.set(0);
            call(&path);
            assert_eq!(WRITTEN_INTO.get(), 1, "{what}");
            assert_eq!(number(&path), was, "{what}: it is the file that was there");
            assert_eq!(after(&path), 3, "{what}");
            assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
        }
        CANNOT_GIVE.set(false);
    }

    #[test]
    fn a_new_version_of_more_than_a_megabyte_is_written_into_the_file_whole_and_a_shorter_one_leaves_none_of_the_old() {
        let folder = Folder::new();
        let path = folder.file();
        fs::write(&path, bytes(2, None, false)).unwrap();
        let (was, small) = (number(&path), fs::metadata(&path).unwrap().len());
        CANNOT_GIVE.set(true);
        write_over(&path, &bytes(40_000, None, true)).unwrap();
        assert!(fs::metadata(&path).unwrap().len() > 1 << 20, "more than one block of a megabyte");
        assert_eq!(rows(&path, None), 40_000);
        write_over(&path, &bytes(2, None, false)).unwrap();
        CANNOT_GIVE.set(false);
        assert_eq!(fs::metadata(&path).unwrap().len(), small);
        assert_eq!(rows(&path, None), 2);
        assert_eq!(number(&path), was);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }

    #[test]
    fn a_write_into_the_file_that_fails_before_a_byte_of_it_is_written_is_that_error_and_the_file_stays_as_it_was() {
        let folder = Folder::new();
        let path = folder.file();
        fs::write(&path, bytes(2, None, false)).unwrap();
        let was = fs::read(&path).unwrap();
        CANNOT_GIVE.set(true);
        FAIL_AT_BLOCK.set(Some(0));
        let error = update(&path, &one_more()).unwrap_err();
        CANNOT_GIVE.set(false);
        FAIL_AT_BLOCK.set(None);
        assert!(matches!(&error, Error::Io(error) if error.to_string() == "the disk is gone"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), was);
        assert!(
            folder.besides().is_empty(),
            "the new version is removed, as after any update that fails: {:?}",
            folder.besides()
        );
    }

    #[test]
    fn a_write_into_the_file_that_fails_part_way_says_where_the_whole_new_version_is_and_leaves_it_there() {
        let folder = Folder::new();
        let path = folder.file();
        fs::write(&path, bytes(2, None, false)).unwrap();
        CANNOT_GIVE.set(true);
        FAIL_AT_BLOCK.set(Some(1));
        let error = write_over(&path, &bytes(40_000, None, true)).unwrap_err();
        CANNOT_GIVE.set(false);
        FAIL_AT_BLOCK.set(None);
        let besides = folder.besides();
        assert_eq!(besides.len(), 1, "{besides:?}");
        let kept = &besides[0];
        let hex = kept
            .strip_prefix("people.jzm.")
            .and_then(|rest| rest.strip_suffix(".new"))
            .unwrap_or_else(|| panic!("{kept}"));
        assert!(
            hex.len() == 12 && hex.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "{kept}"
        );
        let message = error.to_string();
        assert!(message.contains("could not be written whole (the disk is gone)"), "{message}");
        assert!(message.contains(&folder.0.join(kept).display().to_string()), "{message}");
        assert_eq!(rows(&folder.0.join(kept), None), 40_000, "the whole new version");
        // Part old and part new: refused, and not read as a mix.
        assert!(Reader::open_path(&path).is_err());
    }

    #[test]
    fn the_file_beside_is_its_writers_alone_while_it_is_written_and_has_the_files_permissions_after() {
        let folder = Folder::new();
        let path = folder.file();
        fs::write(&path, bytes(2, None, false)).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
        let (temp, file) = super::create_beside(&path).unwrap();
        assert_eq!(mode(&temp), 0o600);
        drop(file);
        fs::write(&temp, bytes(3, None, false)).unwrap();
        super::put_in_place(&temp, &path).unwrap();
        assert_eq!(mode(&path), 0o664);
        assert_eq!(rows(&path, None), 3);

        // In an update: seen when the rows of a table that is added are asked for.
        let mut seen = Vec::new();
        let add = WriteTable {
            name: "more".into(),
            columns: columns(),
            ..WriteTable::default()
        };
        let adding = Update {
            add_tables: vec![add],
            rename_tables: vec![(String::new(), "people".into())],
            ..Update::default()
        };
        update_with(&path, &adding, &mut |_, add| {
            seen.extend(
                folder
                    .besides()
                    .iter()
                    .filter(|name| name.ends_with(".tmp"))
                    .map(|name| mode(&folder.0.join(name))),
            );
            add(vec![Value::Int(1), Value::String("one".into())])
        })
        .unwrap();
        assert_eq!(seen, [0o600]);
        assert_eq!(mode(&path), 0o664);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }

    #[test]
    fn a_file_made_where_none_was_has_the_permissions_of_any_new_file() {
        let folder = Folder::new();
        let fresh = folder.0.join("fresh.jzm");
        fs::write(&fresh, "").unwrap();
        let any = mode(&fresh);
        fs::remove_file(&fresh).unwrap();
        let (temp, file) = super::create_beside(&fresh).unwrap();
        drop(file);
        fs::write(&temp, bytes(2, None, false)).unwrap();
        super::put_in_place(&temp, &fresh).unwrap();
        assert_eq!(mode(&fresh), any);
        assert_eq!(rows(&fresh, None), 2);
    }

    // ---- Linux: the extended access list (the entries of setfacl) ----

    #[cfg(target_os = "linux")]
    mod extended {
        use super::*;

        fn list(path: &Path) -> String {
            run("getfacl", &["-c", "-n", "-E", "--", &path.to_string_lossy()]).unwrap()
        }

        /// Whether the files of the test folder can be given extended access lists, and this system has the tools.
        fn takes_lists(folder: &Folder) -> bool {
            let probe = folder.0.join("probe");
            fs::write(&probe, "").unwrap();
            let can = run("setfacl", &["-m", "u:1234:r", &probe.to_string_lossy()]).is_some()
                && run("getfacl", &["-c", "-n", "-E", "--", &probe.to_string_lossy()]).is_some_and(|list| list.contains("user:1234:r--"));
            fs::remove_file(&probe).unwrap();
            can
        }

        /// The tools of the system that are named, and no others, for the rest of the test.
        fn only(folder: &Folder, tools: &[&str]) {
            let bin = folder.0.join("bin");
            fs::create_dir(&bin).unwrap();
            for tool in tools {
                let found = ["/usr/bin", "/bin"].iter().map(|at| Path::new(at).join(tool)).find(|at| at.is_file()).unwrap();
                std::os::unix::fs::symlink(found, bin.join(tool)).unwrap();
            }
            TOOL_FOLDERS.set(Some(vec![bin]));
            TOOLS_RUN.take();
        }

        fn folder_without_bin(folder: &Folder) -> Vec<String> {
            folder.besides().into_iter().filter(|name| name != "bin").collect()
        }

        #[test]
        fn a_file_with_an_extended_access_list_keeps_it_and_is_written_into() {
            let folder = Folder::new();
            if !takes_lists(&folder) {
                return;
            }
            let path = folder.file();
            for (what, before, call, after) in calls() {
                folder.clear();
                fs::write(&path, before).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
                // One more user may read and write; the file's group may do nothing. Its permissions now read 660.
                run("setfacl", &["-m", "u:1234:rw", "-m", "g::---", &path.to_string_lossy()]).unwrap();
                let (was, kept) = (number(&path), list(&path));
                assert!(kept.contains("user:1234:rw-") && kept.contains("group::---"), "{kept}");
                WRITTEN_INTO.set(0);
                call(&path);
                assert_eq!(list(&path), kept, "{what}");
                assert_eq!(WRITTEN_INTO.get(), 1, "{what}");
                assert_eq!(number(&path), was, "{what}: it is the file that was there");
                assert_eq!(after(&path), 3, "{what}");
                assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
            }
        }

        #[test]
        fn a_file_with_no_extended_list_keeps_having_none_in_a_folder_that_gives_new_files_one() {
            let folder = Folder::new();
            if !takes_lists(&folder) {
                return;
            }
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
            // From now on a new file in the folder lets one more user in.
            run("setfacl", &["-d", "-m", "u:1234:rw", &folder.0.to_string_lossy()]).unwrap();
            let (was, kept) = (number(&path), list(&path));
            assert!(!kept.contains("user:1234"), "{kept}");
            update(&path, &one_more()).unwrap();
            assert_eq!(list(&path), kept);
            assert_eq!(mode(&path), 0o640);
            assert_eq!(number(&path), was, "written into: the new file had a list that the file has not");
            assert_eq!(rows(&path, None), 3);
            assert!(folder.besides().is_empty(), "{:?}", folder.besides());
        }

        #[test]
        fn a_file_with_the_list_its_folder_gives_keeps_it_and_is_replaced_in_one_step() {
            let folder = Folder::new();
            if !takes_lists(&folder) {
                return;
            }
            run("setfacl", &["-d", "-m", "u:1234:rw", &folder.0.to_string_lossy()]).unwrap();
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            let (was, kept) = (number(&path), list(&path));
            assert!(kept.contains("user:1234:rw-"), "{kept}");
            update(&path, &one_more()).unwrap();
            assert_eq!(list(&path), kept);
            assert_ne!(number(&path), was, "a new file took the place: the two had the same list");
            assert_eq!(rows(&path, None), 3);
        }

        #[test]
        fn without_getfacl_the_systems_ls_tells_that_a_file_has_a_list_also_for_a_name_with_a_line_end() {
            let folder = Folder::new();
            if !takes_lists(&folder) {
                return;
            }
            let path = folder.0.join("peo\nple.jzm");
            fs::write(&path, bytes(2, None, false)).unwrap();
            run("setfacl", &["-m", "u:1234:rw", &path.to_string_lossy()]).unwrap();
            let (was, kept) = (number(&path), list(&path));
            only(&folder, &["ls"]);
            update(&path, &one_more()).unwrap();
            TOOL_FOLDERS.set(None);
            assert_eq!(TOOLS_RUN.take(), ["ls"]);
            assert_eq!(list(&path), kept);
            assert_eq!(number(&path), was, "written into");
            assert_eq!(rows(&path, None), 3);

            // A file with no list, and a new file with none: replaced in one step.
            let plain = folder.0.join("plain.jzm");
            fs::write(&plain, bytes(2, None, false)).unwrap();
            let was = number(&plain);
            TOOL_FOLDERS.set(Some(vec![folder.0.join("bin")]));
            update(&plain, &one_more()).unwrap();
            TOOL_FOLDERS.set(None);
            assert_eq!(TOOLS_RUN.take(), ["ls"]);
            assert_ne!(number(&plain), was);
            assert_eq!(rows(&plain, None), 3);
        }

        #[test]
        fn where_no_tool_is_in_the_systems_folders_the_file_is_replaced_in_one_step_and_no_program_is_run() {
            let folder = Folder::new();
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            let was = number(&path);
            // PATH has tools, here as on any system: they are not looked for there.
            only(&folder, &[]);
            update(&path, &one_more()).unwrap();
            TOOL_FOLDERS.set(None);
            assert!(TOOLS_RUN.take().is_empty());
            assert_ne!(number(&path), was);
            assert_eq!(rows(&path, None), 3);
            assert!(folder_without_bin(&folder).is_empty(), "{:?}", folder.besides());
        }
    }
}
