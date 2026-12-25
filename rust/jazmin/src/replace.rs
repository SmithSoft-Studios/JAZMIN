//! A new version of a file takes the file's place (spec 11, 11.1), and the file keeps what protects it (TASKS H-108):
//! on Linux and macOS its permissions, its owner and its group, and on Linux its extended access list.
//!
//! A new file is its maker's, with its maker's group and the access list its folder gives. Put in the place as it is,
//! it can shut out the file's owner, or let in people the file did not. So the new file is given what protects the
//! old one first, and then takes the place in one step. Where it cannot be given, the new version's bytes are written
//! into the file that is there, which stays the same file.
//!
//! All of it is given to the open file, and read from an open file, never by a name. A name in a folder leads to
//! whatever is put under it, and the folder may be one that others can write in. So the file beside is made once, for
//! its maker alone, and is one open file until it is in its place; and what it is given is that of the open file its
//! new version was made from or, for a write over a file, of the file that was at the path when the file beside was
//! made.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// A name beside `path` that no other file has: in the same folder, so that the file can take the place of `path`.
fn beside(path: &Path, ending: &str) -> Result<PathBuf> {
    let random: [u8; 6] = crate::crypto::random_bytes()?;
    let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
    #[cfg(all(test, unix))]
    let hex = tests::BESIDE_NAME.with_borrow(Clone::clone).unwrap_or(hex);
    let mut name = path
        .file_name()
        .ok_or_else(|| Error::Validation("The path names no file".into()))?
        .to_os_string();
    name.push(format!(".{hex}.{ending}"));
    Ok(path.with_file_name(name))
}

/// What is kept of the file whose place is taken. Linux and macOS: the file itself, held open to the end, so that what
/// protects it is read when the new version is whole, and a change made to it meanwhile is kept.
#[cfg(unix)]
type Held = File;

/// Windows: the read-only flag the file had when the file beside was made, and the open file (`windows::Old`).
#[cfg(windows)]
type Held = windows::Old;

/// Elsewhere: the read-only flag the file had when the file beside was made.
#[cfg(not(any(unix, windows)))]
type Held = fs::Permissions;

/// The same open file again, whatever is under its name by now.
#[cfg(unix)]
fn hold(file: &File) -> io::Result<Held> {
    file.try_clone()
}

/// The same open file again. Where the new version is written into the file, it goes through this open file, so it
/// is its caller's to open the file so that it can be written (`open_to_update`).
#[cfg(windows)]
fn hold(file: &File) -> io::Result<Held> {
    Ok(windows::Old {
        was: file.metadata()?.permissions(),
        file: Some(file.try_clone()?),
    })
}

#[cfg(not(any(unix, windows)))]
fn hold(file: &File) -> io::Result<Held> {
    Ok(file.metadata()?.permissions())
}

/// Opens the file that a new version is made from. On Windows it is opened to be written as well, where it may be:
/// a new version that cannot be given the file's access list is written into this open file, and into nothing that
/// is opened by a name later. It is held so that it is not moved or removed meanwhile (`windows::open`).
pub(crate) fn open_to_update(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return windows::open(path);
    #[cfg(not(windows))]
    File::open(path)
}

/// What is at a path that is to be written over.
enum There {
    Nothing,
    /// A file (through a symbolic link, the file the link names).
    File(Held),
    /// What is no file: a folder, a pipe, a device.
    #[cfg_attr(not(unix), allow(dead_code))]
    Other,
}

impl There {
    #[cfg(unix)]
    fn at(path: &Path) -> io::Result<There> {
        let Ok(known) = fs::metadata(path) else {
            return Ok(There::Nothing); // or nothing that can be looked at: making the file beside says why
        };
        // Only a file is opened: for a pipe or a device the opening alone does something.
        if !known.is_file() {
            return Ok(There::Other);
        }
        let file = match File::open(path) {
            Ok(file) => file,
            // A file that this user may write to and not read is held open as well. One that this user may do
            // neither with is not replaced: the system's error says so.
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => fs::OpenOptions::new().write(true).open(path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(There::Nothing),
            Err(error) => return Err(error),
        };
        // The name may lead elsewhere by now: what was opened is what counts.
        Ok(if file.metadata()?.is_file() { There::File(file) } else { There::Other })
    }

    /// Windows: the read-only flag, read by the name as before. The file is not opened.
    /// Windows: the file is held open from here on, to be written where it may be, so that its name leads to it
    /// until its new version is in its place. What cannot be opened is replaced as before, where its list allows.
    #[cfg(windows)]
    fn at(path: &Path) -> io::Result<There> {
        let Ok(known) = fs::metadata(path) else {
            return Ok(There::Nothing);
        };
        let old = windows::Old {
            was: known.permissions(),
            file: windows::open(path).ok(),
        };
        Ok(There::File(old))
    }

    #[cfg(not(any(unix, windows)))]
    fn at(path: &Path) -> io::Result<There> {
        Ok(fs::metadata(path).map_or(There::Nothing, |known| There::File(known.permissions())))
    }
}

/// The file beside a path that the new version of the file at the path is written to. It takes the place of that file
/// in one step ([`Beside::put_in_place`]): a reader sees the file that was there or the new one, never half of one.
/// Dropped before that, it is removed, and the file at the path is as it was.
///
/// It is one open file from its making to its place, and what protects the file at the path is given to that open
/// file: its owner and its group, its permissions, and on Linux its extended access list. They are those of the open
/// file the new version was made from. Nothing is given, or read, by the name of either file.
pub struct Beside {
    /// Where the new version is to be.
    path: PathBuf,
    /// The name of the file beside.
    temp: PathBuf,
    /// The open file beside, to read and to write. None once it is closed.
    file: Option<File>,
    /// What is kept of the file whose place it takes. None: nothing was at the path, or what was there is no file.
    old: Option<Held>,
    /// Which file the one beside is: its device and its number.
    #[cfg(unix)]
    this: (u64, u64),
    /// The user it was made by: the one who writes.
    #[cfg(unix)]
    mine: u32,
    /// Windows: the file has an access list that a new file in its folder does not get, or the lists were not told:
    /// the new version is written into the file.
    #[cfg(windows)]
    own: bool,
    /// Nothing is under the name any more that is this file's to remove: it took the place, or it was removed, or its
    /// whole new version is kept.
    gone: bool,
}

impl Beside {
    /// Makes the file beside `path`, and gives it with the open file its writer writes to. `read` is the open file the
    /// new version is made from: what protects it is given to the new version. With none, it is the file that is at
    /// `path` now, where one is.
    ///
    /// Where something is at `path`, the new file will hold its whole new version: so it is its writer's alone while
    /// it is written (mode 600). A file made where nothing was has the permissions of any new file.
    pub fn create(path: &Path, read: Option<&File>) -> Result<(Beside, File)> {
        let (old, alone) = match read {
            Some(read) => (Some(hold(read)?), true),
            None => match There::at(path)? {
                There::Nothing => (None, false),
                There::File(old) => (Some(old), true),
                There::Other => (None, true),
            },
        };
        let temp = beside(path, "tmp")?;
        let mut options = fs::OpenOptions::new();
        // A new file only: one of that name that is there already is not ours to overwrite, or to remove on an error.
        // To read as well: where the new version is written into the file, its bytes are read from this open file.
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        if alone {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        // Windows: shared with no one. No other program opens, moves or removes it while it is written, whatever list
        // its folder gave it.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        #[cfg(not(unix))]
        let _ = alone;
        let file = options.open(&temp)?;
        // Which file it is. Where the system does not say, the file is left: it is not known to be the one under the
        // name.
        #[cfg(unix)]
        let (this, mine) = unix::id_and_owner(&file.metadata()?);
        let made = Beside {
            path: path.to_owned(),
            temp,
            file: Some(file),
            old,
            #[cfg(unix)]
            this,
            #[cfg(unix)]
            mine,
            #[cfg(windows)]
            own: false,
            gone: false,
        };
        // Windows: the lists are read now, before a byte is written. Where the file has one that the file beside did
        // not get, the file beside is closed to all but its owner: it will hold the whole new version.
        #[cfg(windows)]
        let made = {
            let mut made = made;
            if made.old.is_some() && !windows::same_lists(&made.path, &made.temp) {
                made.own = true;
                windows::alone(&made.temp);
            }
            made
        };
        // Its writer writes to the same open file. From here the file is removed when `made` is dropped.
        let writer = made.open()?.try_clone()?;
        Ok((made, writer))
    }

    /// The open file beside.
    fn open(&self) -> Result<&File> {
        self.file.as_ref().ok_or_else(|| Error::Validation("The file is closed".into()))
    }

    /// Whether the file under this file's name is still this file. (On Windows the standard library does not tell
    /// which file is which.)
    fn named(&self) -> bool {
        #[cfg(unix)]
        return fs::symlink_metadata(&self.temp).is_ok_and(|now| unix::id(&now) == self.this);
        #[cfg(not(unix))]
        true
    }

    /// Puts the file, which is whole and on storage, in the place of the file at the path, in one step. The file that
    /// the new version was made from gives the new one its permissions, its owner and its group, and on Linux its
    /// extended access list; where the new file cannot be given them, its bytes are written into that file.
    ///
    /// Where this fails the file at the path is as it was, unless the error says that it could not be written whole.
    /// It is refused where another file was put under the name of the file beside meanwhile, and, when the new
    /// version is written into the file, where another file is at the path by then.
    pub fn put_in_place(mut self) -> Result<()> {
        #[cfg(all(test, unix))]
        tests::before_replace(&self.temp);
        match self.old.take() {
            None => self.rename(),
            #[cfg(unix)]
            Some(old) => {
                if unix::given(self.open()?, &old)? {
                    self.rename()
                } else {
                    // Its writer's alone again: the permissions it was given may open it, through a list its folder
                    // gave it, to people the file does not let in, and it holds the whole new version while that is
                    // written into the file.
                    unix::alone(self.open()?)?;
                    self.write_into(&old)
                }
            }
            // Windows: a new file has the list its folder gives, which is the list of nearly every file: then a
            // rename keeps it, and the read-only flag is given as before. The lists are read again here, so that one
            // given to the file while its new version was written is kept. The owner is not kept there yet.
            #[cfg(windows)]
            Some(old) => {
                if !self.own && windows::same_lists(&self.path, &self.temp) {
                    self.open()?.set_permissions(old.was)?;
                    drop(old.file); // let go before the move: Windows replaces no file that is held so
                    self.rename()
                } else {
                    if !self.own {
                        windows::alone(&self.temp);
                    }
                    self.write_into(old)
                }
            }
            #[cfg(not(any(unix, windows)))]
            Some(was) => {
                self.open()?.set_permissions(was)?;
                self.rename()
            }
        }
    }

    /// The file takes the place, by its name: readers never see half a file.
    fn rename(&mut self) -> Result<()> {
        // The name is all a rename has to go by: it must still be this file's.
        if !self.named() {
            return Err(refused(format!(
                "Cannot replace {}: the file its new version was written to, {}, was replaced by another meanwhile. {} was not changed.",
                self.path.display(),
                self.temp.display(),
                self.path.display()
            )));
        }
        self.file = None; // closed before it is moved: Windows asks that
        let (temp, path) = (&self.temp, &self.path);
        match fs::rename(temp, path) {
            Ok(()) => {}
            // Windows refuses to replace a file another program has open, unless that program allows it to be
            // renamed: the open file is moved aside, and the new version takes its place (spec 11.1, W-1).
            Err(error) if cfg!(windows) && error.kind() == io::ErrorKind::PermissionDenied => {
                let aside = beside(path, "old")?;
                fs::rename(path, &aside).map_err(|_| {
                    Error::Io(io::Error::new(
                        io::ErrorKind::PermissionDenied,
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
            }
            Err(error) => return Err(error.into()),
        }
        self.gone = true;
        Ok(())
    }

    /// The new version's bytes written into the file that is there, which stays the file it was: its owner, its
    /// group and its access list are kept. This is not one step. While it is written the file is part old and part
    /// new, so a reader that has it open is given a format error (spec 4.3), and a process that is stopped leaves a
    /// file that is not whole: the whole new version is then still beside it. It is done only where a new file
    /// cannot be given what protects the old one.
    ///
    /// The bytes are read from the open file beside, and the file written into is the one the new version was made
    /// from: where another is at the path by now, nothing is written. On Linux that file is opened again through the
    /// open file and not by its name, once its name is seen to lead to it still: nothing else is opened, since for
    /// some of what a name can lead to (a device) the opening alone does something.
    #[cfg(unix)]
    fn write_into(&mut self, old: &File) -> Result<()> {
        // A symbolic link at the path is followed only where it is the writer's own: another's link leads where that
        // user chose, and what is written into is not theirs to choose.
        if unix::anothers_link(&self.path, self.mine) {
            return Err(refused(format!(
                "Cannot replace {}: it is a symbolic link made by another user, and the file it leads to is not written into. Give the path of the file itself. It was not changed.",
                self.path.display()
            )));
        }
        let was = unix::id(&old.metadata()?);
        if unix::id(&fs::metadata(&self.path)?) != was {
            return Err(not_the_file(&self.path));
        }
        let mut to = unix::open_again(old, &self.path)?;
        if unix::id(&to.metadata()?) != was {
            return Err(not_the_file(&self.path));
        }
        #[cfg(test)]
        {
            tests::WRITTEN_INTO.set(tests::WRITTEN_INTO.get() + 1);
            tests::MODE_WRITTEN_INTO.set(unix::mode(self.open()?));
        }
        let mut begun = false; // a byte of the file that is there may have been changed
        let failure = match copy_into(self.open()?, &mut to, &mut begun) {
            Ok(()) => None,
            Err(error) if !begun => return Err(error.into()), // the file is as it was, and the new one is removed
            Err(error) => Some(error),
        };
        drop(to);
        self.written_into(failure)
    }

    /// Windows: the new version's bytes written into the open file that was held from the start, which stays the
    /// file it was and so keeps its access list and its owner. Nothing is opened by a name for it. This is not one
    /// step: while it is written the file is part old and part new, and the whole new version is still beside it.
    #[cfg(windows)]
    fn write_into(&mut self, old: windows::Old) -> Result<()> {
        let path = self.path.display().to_string();
        let neither = |why: String| {
            refused(format!(
                "Cannot replace {path}: a new file cannot be given its access list, and the file itself cannot be written ({why}). It was not changed."
            ))
        };
        if old.was.readonly() {
            return Err(neither("it is read-only".into()));
        }
        let Some(mut to) = old.file else {
            return Err(neither("it could not be opened".into()));
        };
        // Whether the open file may be written, before a byte of it is changed: what is not open to be written
        // cannot be put on storage either, and the system says so here.
        if let Err(error) = to.sync_all() {
            return Err(neither(error.to_string()));
        }
        // From its start: the open file is the one its reader read through, and is where that reader left it.
        std::io::Seek::seek(&mut to, io::SeekFrom::Start(0))?;
        #[cfg(test)]
        windows_tests::WRITTEN_INTO.set(windows_tests::WRITTEN_INTO.get() + 1);
        let mut begun = false; // a byte of the file that is there may have been changed
        let failure = match copy_into(self.open()?, &mut to, &mut begun) {
            Ok(()) => None,
            Err(error) if !begun => return Err(error.into()), // the file is as it was, and the new one is removed
            Err(error) => Some(error),
        };
        drop(to);
        self.written_into(failure)
    }

    /// The end of a write into the file: the file beside is closed and removed, or kept where the write failed part
    /// way, under a name that is not removed.
    #[cfg(any(unix, windows))]
    fn written_into(&mut self, failure: Option<io::Error>) -> Result<()> {
        let mine = self.named();
        self.file = None;
        self.gone = true;
        let Some(failure) = failure else {
            if mine {
                fs::remove_file(&self.temp)?;
            }
            return Ok(());
        };
        // The file is part written. The whole new version is kept, under a name that is not removed.
        let path = self.path.display();
        if !mine {
            return Err(Error::Io(io::Error::new(
                failure.kind(),
                format!(
                    "{path} could not be written whole ({failure}), and the file its new version was written to, {}, was replaced by another.",
                    self.temp.display()
                ),
            )));
        }
        let kept = beside(&self.path, "new")?;
        fs::rename(&self.temp, &kept)?;
        Err(Error::Io(io::Error::new(
            failure.kind(),
            format!(
                "{path} could not be written whole ({failure}). Its new version is whole in {}: put that file in its place.",
                kept.display()
            ),
        )))
    }
}

impl Drop for Beside {
    /// Given up: the file is closed, and removed where it is still under its name. What another put there is not this
    /// file, and is left. What cannot be removed is left too.
    fn drop(&mut self) {
        if self.gone {
            return;
        }
        let mine = self.named();
        self.file = None;
        if mine {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

/// A refusal: the file at the path is as it was.
fn refused(text: String) -> Error {
    Error::Io(io::Error::other(text))
}

/// The refusal where the file at a path is no longer the one its new version was made from.
#[cfg(unix)]
fn not_the_file(path: &Path) -> Error {
    refused(format!(
        "Cannot replace {}: the file there now is not the file its new version was made from. It was not changed.",
        path.display()
    ))
}

/// The bytes of the open file `from`, from its start, written over those of `to`.
#[cfg(any(unix, windows))]
fn copy_into(mut from: &File, to: &mut File, begun: &mut bool) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut block = vec![0u8; from.metadata()?.len().clamp(1, 1 << 20) as usize];
    from.seek(SeekFrom::Start(0))?; // its writer wrote through the same open file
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
        #[cfg(all(test, unix))]
        if tests::FAIL_AT_BLOCK.get() == Some(_number) {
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

/// Windows: the access list of a file (TASKS H-108). The standard library has no call that reads or gives one, and
/// none that tells which file an open file is. So the lists are read with the system's `icacls`, and nothing is
/// done through a name that could lead elsewhere meanwhile: the file is held open so that it is not moved or removed,
/// the file beside is shared with no one, and a new version that is written into the file goes through the open file
/// that was held from the start.
#[cfg(windows)]
mod windows {
    use std::ffi::OsString;
    use std::fs::{self, File};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// To read and to write, and not to remove: the file is not moved or removed while it is held.
    const SHARED_TO_READ_AND_WRITE: u32 = 0x1 | 0x2;
    /// The tool is run with no window of its own.
    const NO_WINDOW: u32 = 0x0800_0000;

    /// The file whose place a new version takes: its read-only flag, and the open file where it could be opened.
    pub struct Old {
        pub was: fs::Permissions,
        pub file: Option<File>,
    }

    /// Opens a file to hold it while its new version is made: to read and to write where it may be written (a new
    /// version that cannot be given its list is written through this open file), else to read.
    pub fn open(path: &Path) -> io::Result<File> {
        let mut options = fs::OpenOptions::new();
        options.read(true).share_mode(SHARED_TO_READ_AND_WRITE);
        match options.clone().write(true).open(path) {
            Ok(file) => Ok(file),
            // Read-only, not this user's to write, or held by a program that lets no one write: it is read.
            Err(_) => options.open(path),
        }
    }

    /// The system's own tool, by its full path: never a program found by `PATH`.
    fn icacls(arguments: &[OsString]) -> bool {
        let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir"));
        let tool = PathBuf::from(root.unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("icacls.exe");
        let mut run = Command::new(tool);
        run.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        run.creation_flags(NO_WINDOW);
        run.status().is_ok_and(|status| status.success())
    }

    /// The access lists of the file and of the file beside it, as the tool writes them; None where it does not
    /// tell both. One run reads both. What it writes goes to a file of this user's own temporary folder, under a
    /// name drawn at random, and not into the folder of the file, which others may write in.
    fn lists(path: &Path, temp: &Path) -> Option<(String, String)> {
        let path = std::path::absolute(path).ok()?; // from its drive: the tool finds no other spelling
        let temp = std::path::absolute(temp).ok()?;
        let random: [u8; 12] = crate::crypto::random_bytes().ok()?;
        let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let saved = std::env::temp_dir().join(format!("jazmin-{hex}.acl"));
        let mut both = path.clone().into_os_string();
        both.push("*"); // the file, and the file beside it, whose name starts with the file's
        let ran = icacls(&[both, "/save".into(), saved.clone().into_os_string()]);
        let told = fs::read(&saved);
        let _ = fs::remove_file(&saved);
        if !ran {
            return None;
        }
        // Lines of 16-bit characters, in pairs: a name, then its list.
        let units: Vec<u16> = told.ok()?.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        let text = String::from_utf16(&units).ok()?;
        let lines: Vec<&str> = text.trim_start_matches('\u{feff}').split("\r\n").collect();
        let list = |of: &Path| {
            let name = of.file_name()?.to_str()?.to_lowercase();
            let at = lines.iter().step_by(2).position(|line| line.to_lowercase() == name)?;
            lines.get(2 * at + 1).map(|list| (*list).to_owned())
        };
        Some((list(&path)?, list(&temp)?))
    }

    /// Whether the file and the file beside it have the same access list: then the file beside may take the place.
    /// False where they differ, and where the tool does not tell.
    pub fn same_lists(path: &Path, temp: &Path) -> bool {
        lists(path, temp).is_some_and(|(was, made)| !was.is_empty() && was == made)
    }

    /// Closes the file beside to all but its owner, who is the one writing it: nothing from its folder, and all to
    /// its owner (S-1-3-4, "owner rights"). Where this cannot be done it stays as it is: no other program opens it
    /// while it is written, and it is removed when its bytes are in the file.
    pub fn alone(temp: &Path) {
        if let Ok(temp) = std::path::absolute(temp) {
            icacls(&[temp.into_os_string(), "/inheritance:r".into(), "/grant:r".into(), "*S-1-3-4:F".into()]);
        }
    }
}

#[cfg(unix)]
mod unix {
    use std::fs::{self, File};
    use std::io;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use crate::error::Result;

    /// The system's error for what is not this user's to do (`EPERM`), on Linux and on macOS.
    const NOT_PERMITTED: i32 = 1;
    /// An owner this system has no number for: a container that maps only some users.
    const NO_SUCH_USER: i32 = 22;

    /// Which file this is: its device and its number.
    pub fn id(known: &fs::Metadata) -> (u64, u64) {
        (known.dev(), known.ino())
    }

    /// Which file it is, and whose.
    pub fn id_and_owner(known: &fs::Metadata) -> ((u64, u64), u32) {
        (id(known), known.uid())
    }

    /// The open file for its owner alone (mode 600).
    pub fn alone(made: &File) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        made.set_permissions(fs::Permissions::from_mode(0o600))
    }

    /// The permissions of the open file.
    #[cfg(test)]
    pub fn mode(file: &File) -> u32 {
        file.metadata().map_or(0, |known| known.mode() & 0o7777)
    }

    /// Whether what is under the name is a symbolic link that another user made (`mine`: the user who writes).
    pub fn anothers_link(path: &Path, mine: u32) -> bool {
        #[cfg(test)]
        if super::tests::LINK_IS_ANOTHERS.get() {
            return fs::symlink_metadata(path).is_ok_and(|name| name.file_type().is_symlink());
        }
        fs::symlink_metadata(path).is_ok_and(|name| name.file_type().is_symlink() && name.uid() != mine)
    }

    /// Gives the open new file what protects the file whose place it takes: its owner and group, then its
    /// permissions, as that open file has them now (a change made while its new version was written is kept). False
    /// where it cannot be given: the caller then writes the new version into the file, which keeps them. Only root
    /// gives a file away; another user gives a group they are in.
    pub fn given(made: &File, old: &File) -> Result<bool> {
        #[cfg(test)]
        if super::tests::CANNOT_GIVE.get() {
            return Ok(false);
        }
        // Linux: the new file again, to read only, for the tool that reads its extended list. Opened while it is its
        // writer's to read: the permissions it is given below may not let its writer read it.
        #[cfg(target_os = "linux")]
        let again = super::lists::to_read(made);
        let was = old.metadata()?;
        let now = made.metadata()?;
        if (now.uid(), now.gid()) != (was.uid(), was.gid()) {
            match give_owner(made, was.uid(), was.gid()) {
                Ok(()) => {}
                Err(error) if matches!(error.raw_os_error(), Some(NOT_PERMITTED | NO_SUCH_USER)) => return Ok(false),
                Err(error) => return Err(error.into()),
            }
        }
        // After the owner: giving a file away clears some of its permissions.
        made.set_permissions(was.permissions())?;
        // Linux: where the extended access lists of the two differ, the new file does not take the place. macOS:
        // extended access lists are not looked at yet (TASKS H-108).
        #[cfg(target_os = "linux")]
        return Ok(super::lists::extended_lists(old, again.as_ref()) != super::lists::Lists::Differ);
        #[cfg(not(target_os = "linux"))]
        Ok(true)
    }

    fn give_owner(made: &File, owner: u32, group: u32) -> io::Result<()> {
        #[cfg(test)]
        if let Some(error) = super::tests::OWNER_ERROR.get() {
            return Err(io::Error::from_raw_os_error(error));
        }
        std::os::unix::fs::fchown(made, Some(owner), Some(group))
    }

    /// The file that is held open, opened again to write. Linux: through the open file, and not by its name. Where
    /// the system has no `/proc` to open it through, it is not written into.
    #[cfg(target_os = "linux")]
    pub fn open_again(old: &File, path: &Path) -> Result<File> {
        use std::os::fd::AsRawFd;
        let through = format!("/proc/self/fd/{}", old.as_raw_fd());
        #[cfg(test)]
        let through = if super::tests::NO_PROC.get() {
            "/proc-is-not-there/fd".to_owned()
        } else {
            through
        };
        #[cfg(test)]
        super::tests::OPENED_AGAIN.with_borrow_mut(|opened| opened.push(through.clone()));
        match fs::OpenOptions::new().write(true).open(through) {
            Ok(file) => Ok(file),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(super::refused(format!(
                "Cannot replace {}: its new version cannot be given what protects the file, and this system has no /proc \
                 through which the file that was read is opened to be written. It was not changed.",
                path.display()
            ))),
            Err(error) => Err(error.into()),
        }
    }

    /// macOS: by its name. The caller looks which file was opened before a byte is written.
    #[cfg(not(target_os = "linux"))]
    pub fn open_again(_old: &File, path: &Path) -> Result<File> {
        Ok(fs::OpenOptions::new().write(true).open(path)?)
    }
}

/// Linux: the extended access list of a file (the entries of `setfacl`). The standard library has no call that reads
/// or gives one, so the system's own tools are asked, as the JavaScript library asks them.
#[cfg(target_os = "linux")]
mod lists {
    use std::fs::File;
    use std::os::fd::AsRawFd;
    use std::path::PathBuf;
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

    /// An open file again, open to read only: through the open file, and not by its name. None where the system has no
    /// `/proc` to open it through.
    pub fn to_read(file: &File) -> Option<File> {
        #[cfg(test)]
        if super::tests::NO_PROC.get() {
            return None;
        }
        File::open(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
    }

    /// What a tool of the system prints for two open files, or None where it is not there or fails. The files are
    /// handed to the tool as its own open files 0 and 2 (its input, which it does not read, and its error output),
    /// and are named to it as such: it reads these very files, whatever is under their names by now, and needs no
    /// leave to look into this process. The standard library hands a program no other open files than these. What
    /// the tool is handed as its error output is open to read only: what it writes there goes nowhere.
    fn tool_output(name: &str, arguments: &[&str], old: &File, made: &File) -> Option<String> {
        let tool = tool_folders().into_iter().map(|folder| folder.join(name)).find(|tool| tool.is_file())?;
        #[cfg(test)]
        super::tests::TOOLS_RUN.with_borrow_mut(|run| run.push(name.to_owned()));
        let output = Command::new(tool)
            .args(arguments)
            .args(["--", "/proc/self/fd/0", "/proc/self/fd/2"])
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::from(old.try_clone().ok()?))
            .stderr(Stdio::from(made.try_clone().ok()?))
            .output()
            .ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Whether the file whose place is taken and the new file, which has its owner, group and permissions by now, have
    /// the same extended access list. Both are open files (`made` to read only, see [`to_read`]), and the tool is
    /// handed the two, so the lists are theirs whatever is under their names. `getfacl` gives both lists. Without it
    /// `ls` tells only whether a file has one: where either has, they are taken to differ. Where neither tool tells
    /// (the `ls` of Alpine does not, and an image with no tools has none), or the system has no `/proc`, nothing is
    /// known, and the file is replaced as before.
    pub fn extended_lists(old: &File, made: Option<&File>) -> Lists {
        let Some(made) = made else {
            return Lists::Unknown;
        };
        if let Some(text) = tool_output("getfacl", &["-c", "-n", "-E"], old, made) {
            let lists: Vec<&str> = text.split("\n\n").map(|list| list.trim_matches('\n')).filter(|list| !list.is_empty()).collect();
            if lists.len() == 2 {
                return if lists[0] == lists[1] { Lists::Same } else { Lists::Differ };
            }
        }
        // One line for each file: ten characters of its kind and permissions, and then a `+` where it has an extended
        // list. -L: the file, and not the entry of /proc that leads to it.
        let Some(text) = tool_output("ls", &["-ldL"], old, made) else {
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
        /// The permissions the file beside had when its bytes were written into the file that was there.
        pub static MODE_WRITTEN_INTO: Cell<u32> = const { Cell::new(0) };
        /// A symbolic link at the path is taken to be one that another user made.
        pub static LINK_IS_ANOTHERS: Cell<bool> = const { Cell::new(false) };
        /// The folders the system's tools are looked for in, in place of the system's.
        pub static TOOL_FOLDERS: RefCell<Option<Vec<PathBuf>>> = const { RefCell::new(None) };
        /// The tools that were run.
        pub static TOOLS_RUN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        /// Run just before a new version takes the place, with the name of the file beside: what another who may
        /// write in the folder does meanwhile.
        pub static BEFORE_REPLACE: RefCell<Option<Swap>> = const { RefCell::new(None) };
        /// The part of the name of the file beside that is random, in place of random characters.
        pub static BESIDE_NAME: RefCell<Option<String>> = const { RefCell::new(None) };
        /// The system has no /proc through which an open file is opened again.
        pub static NO_PROC: Cell<bool> = const { Cell::new(false) };
        /// Linux: what was opened to write a new version into a file.
        pub static OPENED_AGAIN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// What is done meanwhile: it is given the name of the file beside.
    type Swap = Box<dyn Fn(&Path)>;

    pub fn before_replace(temp: &Path) {
        BEFORE_REPLACE.with_borrow(|swap| {
            if let Some(swap) = swap {
                swap(temp);
            }
        });
    }

    /// `call` run with `swap` run just before its new version takes the place: `swap` is given the name of the file
    /// beside, as one who may write in the folder could use it.
    fn meanwhile<T>(swap: impl Fn(&Path) + 'static, call: impl FnOnce() -> T) -> T {
        BEFORE_REPLACE.set(Some(Box::new(swap)));
        let result = call();
        BEFORE_REPLACE.set(None);
        result
    }

    /// Moves the file beside aside, and puts `other` under its name: as a link to it, or as the file itself.
    fn put_under(temp: &Path, other: &Path, link: bool) {
        fs::rename(temp, temp.with_extension("aside")).unwrap();
        if link {
            std::os::unix::fs::symlink(other, temp).unwrap();
        } else {
            fs::rename(other, temp).unwrap();
        }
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
        write_over_with(path, content, |_| ())
    }

    /// As `write_over`, with `between` run when the file beside is written, before it is put in place: it is given
    /// the name of the file beside.
    fn write_over_with(path: &Path, content: &[u8], between: impl FnOnce(&Path)) -> crate::Result<()> {
        let (beside, mut file) = super::Beside::create(path, None)?;
        std::io::Write::write_all(&mut file, content)?;
        file.sync_all()?;
        drop(file);
        between(&beside.temp);
        beside.put_in_place()
    }

    /// Each call that puts a new version in the file's place: what it is, the file before it, the call, and the rows
    /// after it.
    #[allow(clippy::type_complexity)]
    fn calls() -> Vec<(&'static str, Vec<u8>, Box<dyn Fn(&Path)>, Box<dyn Fn(&Path) -> usize>)> {
        let unwrapped = |(what, before, call, after): Try| -> (&'static str, Vec<u8>, Box<dyn Fn(&Path)>, Box<dyn Fn(&Path) -> usize>) {
            (what, before, Box::new(move |path| call(path).unwrap()), after)
        };
        tries().into_iter().map(unwrapped).collect()
    }

    /// A call that puts a new version in the file's place, with what it gives.
    type Try = (&'static str, Vec<u8>, Box<dyn Fn(&Path) -> crate::Result<()>>, Box<dyn Fn(&Path) -> usize>);

    /// The calls of `calls`, each with its result.
    fn tries() -> Vec<Try> {
        let key = crate::generate_key().unwrap();
        let new_key = crate::generate_key().unwrap();
        let (old, new, opens) = (key.clone(), new_key.clone(), new_key.clone());
        vec![
            (
                "a writer over the file",
                bytes(2, None, false),
                Box::new(|path| write_over(path, &bytes(3, None, false))),
                Box::new(|path| rows(path, None)),
            ),
            (
                "update",
                bytes(2, None, false),
                Box::new(|path| update(path, &one_more()).map(drop)),
                Box::new(|path| rows(path, None)),
            ),
            (
                "compact",
                bytes(3, None, false),
                Box::new(|path| compact(path, &Update::default()).map(drop)),
                Box::new(|path| rows(path, None)),
            ),
            (
                "rotate_key",
                bytes(3, Some(&key), false),
                Box::new(move |path| rotate_key(path, Some(&old), None, Some(&new), None, None).map(drop)),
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
    fn the_permissions_are_given_after_the_owner_so_a_file_keeps_the_bit_that_giving_it_away_clears() {
        let folder = Folder::new();
        let path = folder.file();
        fs::write(&path, bytes(2, None, false)).unwrap();
        if !given_away(&folder) {
            return;
        }
        // It runs with the rights of its group: the system takes this bit off a file that is given to another.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o2750)).unwrap();
        let (was, kept) = (number(&path), owner(&path));
        update(&path, &one_more()).unwrap();
        assert_eq!((mode(&path), owner(&path)), (0o2750, kept));
        assert_ne!(number(&path), was, "a new file took the place, in one step");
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
    fn an_owner_this_system_has_no_number_for_cannot_be_given_and_the_new_version_is_written_into_the_file() {
        let folder = Folder::new();
        let path = folder.file();
        fs::write(&path, bytes(2, None, false)).unwrap();
        if !given_away(&folder) {
            return;
        }
        let (was, owner) = (number(&path), fs::metadata(&path).unwrap().uid());
        OWNER_ERROR.set(Some(22)); // as in a container that maps only some users
        WRITTEN_INTO.set(0);
        update(&path, &one_more()).unwrap();
        OWNER_ERROR.set(None);
        assert_eq!(WRITTEN_INTO.get(), 1);
        assert_eq!((number(&path), fs::metadata(&path).unwrap().uid()), (was, owner));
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
            OPENED_AGAIN.take();
            call(&path);
            assert_eq!(WRITTEN_INTO.get(), 1, "{what}");
            // Linux: the file is opened through the open file that was read, and not by its name.
            let opened = OPENED_AGAIN.take();
            assert!(opened.iter().all(|through| through.starts_with("/proc/self/fd/")), "{what}: {opened:?}");
            assert_eq!(opened.len(), usize::from(cfg!(target_os = "linux")), "{what}: {opened:?}");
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
        write_over_with(&path, &bytes(3, None, false), |temp| assert_eq!(mode(temp), 0o600)).unwrap();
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
        write_over_with(&fresh, &bytes(2, None, false), |temp| assert_eq!(mode(temp), any)).unwrap();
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
            MODE_WRITTEN_INTO.set(0);
            update(&path, &one_more()).unwrap();
            assert_eq!(list(&path), kept);
            assert_eq!(mode(&path), 0o640);
            assert_eq!(number(&path), was, "written into: the new file had a list that the file has not");
            // With the file's permissions the list its folder gave it would let that user read the whole new version.
            assert_eq!(
                MODE_WRITTEN_INTO.get(),
                0o600,
                "the file beside is its writer's alone while its bytes are written into the file"
            );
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
            TOOLS_RUN.take();
            update(&path, &one_more()).unwrap();
            assert_eq!(
                TOOLS_RUN.take(),
                ["getfacl"],
                "it gave the lists of the two open files, and no other tool was asked"
            );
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

        #[test]
        fn the_lists_compared_are_those_of_the_two_open_files_whatever_is_under_their_names() {
            let folder = Folder::new();
            if !takes_lists(&folder) {
                return;
            }
            let path = folder.file();
            for (what, before, call, _) in tries() {
                folder.clear();
                fs::write(&path, before).unwrap();
                run("setfacl", &["-m", "u:1234:rw", &path.to_string_lossy()]).unwrap();
                let kept = list(&path);
                // Meanwhile another file, with no list, is put at the path. The file that was read has a list that a
                // new file has not: so its new version is to be written into it, and into no other file.
                let place = path.clone();
                let swap = move |_: &Path| {
                    fs::rename(&place, place.with_extension("aside")).unwrap();
                    fs::write(&place, "another file").unwrap();
                };
                let error = meanwhile(swap, || call(&path)).unwrap_err();
                assert!(error.to_string().contains("is not the file its new version was made from"), "{what}: {error}");
                assert_eq!(fs::read(&path).unwrap(), b"another file", "{what}");
                assert_eq!(list(&path.with_extension("aside")), kept, "{what}");
            }
        }

        #[test]
        fn a_file_that_its_owner_may_write_to_and_not_read_keeps_its_extended_list() {
            let folder = Folder::new();
            if !takes_lists(&folder) || me(&folder).0 == 0 {
                return; // root reads every file
            }
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).unwrap();
            run("setfacl", &["-m", "u:1234:rw", &path.to_string_lossy()]).unwrap();
            let (was, kept, whole) = (number(&path), list(&path), bytes(3, None, false));
            WRITTEN_INTO.set(0);
            write_over(&path, &whole).unwrap();
            assert_eq!(list(&path), kept);
            assert_eq!((WRITTEN_INTO.get(), number(&path)), (1, was), "written into");
            assert_eq!(fs::metadata(&path).unwrap().len(), whole.len() as u64);
            assert!(folder.besides().is_empty(), "{:?}", folder.besides());
        }

        #[test]
        fn what_a_tool_writes_to_its_error_output_goes_nowhere_and_the_new_version_is_as_it_was_written() {
            let folder = Folder::new();
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            // A getfacl that fails with a message, and no ls: nothing is told, and the file is replaced.
            only(&folder, &[]);
            let tool = folder.0.join("bin").join("getfacl");
            fs::write(&tool, "#!/bin/sh\necho 'getfacl: this is not a list' >&2\necho 'nor is this'\nexit 1\n").unwrap();
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
            let was = number(&path);
            update(&path, &one_more()).unwrap();
            TOOL_FOLDERS.set(None);
            assert_eq!(TOOLS_RUN.take(), ["getfacl"]);
            assert_ne!(number(&path), was);
            assert_eq!(rows(&path, None), 3);
            let written = fs::read(&path).unwrap();
            assert!(!written.windows(4).any(|part| part == b"list"), "none of what the tool wrote is in the file");
        }

        #[test]
        fn where_the_system_has_no_proc_the_lists_are_not_told_and_no_tool_is_run() {
            let folder = Folder::new();
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            let was = number(&path);
            NO_PROC.set(true);
            TOOLS_RUN.take();
            update(&path, &one_more()).unwrap();
            NO_PROC.set(false);
            assert!(TOOLS_RUN.take().is_empty());
            assert_ne!(number(&path), was);
            assert_eq!(rows(&path, None), 3);
        }
    }

    // ---- Given to the open file, never by a name ----

    mod open_file {
        use std::cell::RefCell;
        use std::os::unix::fs::{chown, symlink};
        use std::rc::Rc;

        use super::*;
        use crate::update::Updating;

        /// An update that adds a table: its rows are asked for while the new version is written.
        fn adding() -> Update {
            let add = WriteTable {
                name: "more".into(),
                columns: columns(),
                ..WriteTable::default()
            };
            Update {
                add_tables: vec![add],
                rename_tables: vec![(String::new(), "people".into())],
                ..Update::default()
            }
        }

        #[test]
        fn another_file_put_under_the_name_of_the_file_beside_is_given_nothing_and_the_call_is_refused() {
            let folder = Folder::new();
            let path = folder.file();
            let root = me(&folder).0 == 0;
            for link in [true, false] {
                for (what, before, call, _) in tries() {
                    folder.clear();
                    fs::write(&path, &before).unwrap();
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
                    if root {
                        chown(&path, Some(1234), Some(2345)).unwrap();
                    }
                    let other = folder.0.join("other");
                    fs::write(&other, "another file").unwrap();
                    fs::set_permissions(&other, fs::Permissions::from_mode(0o600)).unwrap();
                    let (kept, mine) = (owner(&path), owner(&other));
                    let under = Rc::new(RefCell::new(PathBuf::new()));
                    let (seen, moved) = (under.clone(), other.clone());
                    let swap = move |temp: &Path| {
                        seen.replace(temp.to_owned());
                        put_under(temp, &moved, link);
                    };
                    let error = meanwhile(swap, || call(&path)).unwrap_err();
                    let message = error.to_string();
                    assert!(message.contains("was replaced by another meanwhile"), "{what}: {message}");
                    assert!(message.ends_with("was not changed."), "{what}: {message}");
                    // The other file has what it had: nothing was given to it by the name.
                    let there = under.borrow().clone();
                    let other = if link { other } else { there.clone() };
                    assert_eq!((mode(&other), owner(&other)), (0o600, mine), "{what}");
                    assert_eq!(fs::read(&other).unwrap(), b"another file", "{what}");
                    // What was put under the name is left: it is not this call's file.
                    assert_eq!(fs::symlink_metadata(&there).unwrap().file_type().is_symlink(), link, "{what}");
                    // And the file is as it was.
                    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_file(), "{what}");
                    assert_eq!(fs::read(&path).unwrap(), before, "{what}");
                    assert_eq!((mode(&path), owner(&path)), (0o664, kept), "{what}");
                }
            }
        }

        #[test]
        fn a_link_under_the_name_of_the_file_beside_is_not_the_file_even_where_it_leads_to_it() {
            let folder = Folder::new();
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            let swap = |temp: &Path| {
                let aside = temp.with_extension("aside");
                fs::rename(temp, &aside).unwrap();
                symlink(&aside, temp).unwrap();
            };
            let error = meanwhile(swap, || update(&path, &one_more())).unwrap_err();
            assert!(error.to_string().contains("was replaced by another meanwhile"), "{error}");
            assert!(fs::symlink_metadata(&path).unwrap().file_type().is_file());
            assert_eq!(rows(&path, None), 2);
        }

        #[test]
        fn a_file_made_where_none_was_takes_the_place_only_while_its_name_is_still_its_own() {
            let folder = Folder::new();
            let path = folder.file();
            let other = folder.0.join("other");
            fs::write(&other, "another file").unwrap();
            let error = write_over_with(&path, &bytes(2, None, false), |temp| put_under(temp, &other, false)).unwrap_err();
            assert!(error.to_string().contains("was replaced by another meanwhile"), "{error}");
            assert!(!path.exists());
        }

        #[test]
        fn written_into_the_file_the_bytes_are_those_of_the_open_file_beside_whatever_is_under_its_name() {
            let folder = Folder::new();
            let path = folder.file();
            CANNOT_GIVE.set(true);
            for (what, before, call, after) in tries() {
                folder.clear();
                fs::write(&path, before).unwrap();
                let was = number(&path);
                let other = folder.0.join("other");
                fs::write(&other, "not the new version").unwrap();
                let under = Rc::new(RefCell::new(PathBuf::new()));
                let seen = under.clone();
                let swap = move |temp: &Path| {
                    seen.replace(temp.to_owned());
                    put_under(temp, &other, false);
                };
                WRITTEN_INTO.set(0);
                meanwhile(swap, || call(&path)).unwrap();
                assert_eq!(WRITTEN_INTO.get(), 1, "{what}");
                assert_eq!(number(&path), was, "{what}: it is the file that was there");
                assert_eq!(after(&path), 3, "{what}: the new version, whole");
                // What is under the name is not this call's file: it is left as it is.
                assert_eq!(fs::read(&*under.borrow()).unwrap(), b"not the new version", "{what}");
            }
            CANNOT_GIVE.set(false);
        }

        #[test]
        fn the_new_version_is_written_into_the_file_it_was_made_from_and_into_no_other_that_is_at_the_path_by_then() {
            let folder = Folder::new();
            let path = folder.file();
            CANNOT_GIVE.set(true);
            for link in [true, false] {
                for (what, before, call, _) in tries() {
                    folder.clear();
                    fs::write(&path, before).unwrap();
                    let other = folder.0.join("other");
                    fs::write(&other, "another file").unwrap();
                    let (place, moved) = (path.clone(), other.clone());
                    let swap = move |_: &Path| {
                        fs::rename(&place, place.with_extension("aside")).unwrap();
                        if link {
                            symlink(&moved, &place).unwrap();
                        } else {
                            fs::rename(&moved, &place).unwrap();
                        }
                    };
                    WRITTEN_INTO.set(0);
                    let error = meanwhile(swap, || call(&path)).unwrap_err();
                    let message = error.to_string();
                    assert!(
                        message.ends_with("is not the file its new version was made from. It was not changed."),
                        "{what}: {message}"
                    );
                    assert_eq!(WRITTEN_INTO.get(), 0, "{what}");
                    assert_eq!(fs::read(&path).unwrap(), b"another file", "{what}");
                    assert_eq!(fs::symlink_metadata(&path).unwrap().file_type().is_symlink(), link, "{what}");
                    // The file beside is removed: besides the file that was moved aside, nothing of the call is left.
                    let left: &[&str] = if link { &["other", "people.aside"] } else { &["people.aside"] };
                    assert_eq!(folder.besides(), left, "{what}");
                }
            }
            CANNOT_GIVE.set(false);
        }

        #[test]
        fn what_a_new_version_is_given_is_that_of_the_open_file_it_was_made_from_whatever_is_at_the_path_by_then() {
            let folder = Folder::new();
            let path = folder.file();
            let root = me(&folder).0 == 0;
            // The file that is read, and then another file at its path, which lets everyone in.
            let start = || {
                folder.clear();
                fs::write(&path, bytes(2, None, false)).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
                if root {
                    chown(&path, Some(1234), Some(2345)).unwrap();
                }
                owner(&path)
            };
            let swap = || {
                fs::rename(&path, path.with_extension("aside")).unwrap();
                fs::write(&path, "another file").unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
            };
            // An update: the file is read when it is opened.
            let kept = start();
            let opened = Updating::open(&path, None, None).unwrap();
            swap();
            opened.apply(&one_more()).unwrap();
            assert_eq!((mode(&path), owner(&path)), (0o640, kept));
            assert_eq!(rows(&path, None), 3);
            // A writer over a file: the file that was at the path when the file beside was made.
            let kept = start();
            write_over_with(&path, &bytes(3, None, false), |_| swap()).unwrap();
            assert_eq!((mode(&path), owner(&path)), (0o640, kept));
            assert_eq!(rows(&path, None), 3);
        }

        #[test]
        fn a_change_made_to_the_file_while_its_new_version_is_written_is_kept_and_the_file_is_replaced_in_one_step() {
            let folder = Folder::new();
            let path = folder.file();
            let root = me(&folder).0 == 0;
            fs::write(&path, bytes(2, None, false)).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
            let was = number(&path);
            WRITTEN_INTO.set(0);
            update_with(&path, &adding(), &mut |_, add| {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
                if root {
                    chown(&path, Some(1234), Some(2345)).unwrap();
                }
                add(vec![Value::Int(1), Value::String("one".into())])
            })
            .unwrap();
            assert_eq!(mode(&path), 0o640);
            if root {
                assert_eq!(owner(&path), (1234, 2345));
            }
            assert_ne!(number(&path), was, "a new file took the place, in one step");
            assert_eq!(WRITTEN_INTO.get(), 0);
        }

        #[test]
        fn a_name_that_is_taken_is_never_used_for_the_file_beside() {
            let folder = Folder::new();
            let path = folder.file();
            BESIDE_NAME.set(Some("0123456789ab".into()));
            let taken = folder.0.join("people.jzm.0123456789ab.tmp");
            for link in [true, false] {
                for (what, before, call, _) in tries() {
                    folder.clear();
                    fs::write(&path, &before).unwrap();
                    let other = folder.0.join("other");
                    fs::write(&other, "another file").unwrap();
                    if link {
                        symlink(&other, &taken).unwrap();
                    } else {
                        fs::rename(&other, &taken).unwrap();
                    }
                    let error = call(&path).unwrap_err();
                    assert!(
                        matches!(&error, Error::Io(error) if error.kind() == std::io::ErrorKind::AlreadyExists),
                        "{what}: {error}"
                    );
                    assert_eq!(fs::read(&taken).unwrap(), b"another file", "{what}");
                    assert_eq!(fs::symlink_metadata(&taken).unwrap().file_type().is_symlink(), link, "{what}");
                    assert_eq!(fs::read(&path).unwrap(), before, "{what}");
                }
            }
            BESIDE_NAME.set(None);
        }

        #[test]
        fn given_up_the_file_beside_is_removed_only_where_it_is_still_under_its_name() {
            let folder = Folder::new();
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            let was = fs::read(&path).unwrap();
            let stopped = |error: Error| assert!(matches!(&error, Error::Validation(text) if text == "stopped"), "{error}");
            // An update that fails: nothing is left beside the file.
            stopped(update_with(&path, &adding(), &mut |_, _| Err(Error::Validation("stopped".into()))).unwrap_err());
            assert!(folder.besides().is_empty(), "{:?}", folder.besides());
            // The same, with another file put under the name of the file beside meanwhile: that file is left.
            let swap_and_stop = &mut |_: usize, _: &mut crate::update::AddRow| {
                let name = folder.besides().into_iter().find(|name| name.ends_with(".tmp")).unwrap();
                let temp = folder.0.join(name);
                fs::rename(&temp, temp.with_extension("aside")).unwrap();
                fs::write(&temp, "another file").unwrap();
                Err(Error::Validation("stopped".into()))
            };
            stopped(update_with(&path, &adding(), swap_and_stop).unwrap_err());
            let besides = folder.besides();
            let left = besides.iter().find(|name| name.ends_with(".tmp")).unwrap_or_else(|| panic!("{besides:?}"));
            assert_eq!(fs::read(folder.0.join(left)).unwrap(), b"another file");
            assert_eq!(fs::read(&path).unwrap(), was);
        }

        #[test]
        fn a_write_into_the_file_that_fails_part_way_moves_no_other_file_that_is_under_the_name_of_the_file_beside() {
            let folder = Folder::new();
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            let other = folder.0.join("other");
            fs::write(&other, "another file").unwrap();
            CANNOT_GIVE.set(true);
            FAIL_AT_BLOCK.set(Some(1));
            let swap = move |temp: &Path| put_under(temp, &other, false);
            let error = meanwhile(swap, || write_over(&path, &bytes(40_000, None, true))).unwrap_err();
            CANNOT_GIVE.set(false);
            FAIL_AT_BLOCK.set(None);
            let message = error.to_string();
            assert!(
                message.contains("could not be written whole (the disk is gone), and the file its new version was written to"),
                "{message}"
            );
            assert!(message.ends_with("was replaced by another."), "{message}");
            let besides = folder.besides();
            assert!(!besides.iter().any(|name| name.ends_with(".new")), "{besides:?}");
            let left = besides.iter().find(|name| name.ends_with(".tmp")).unwrap_or_else(|| panic!("{besides:?}"));
            assert_eq!(fs::read(folder.0.join(left)).unwrap(), b"another file");
        }

        #[test]
        fn a_file_reached_through_a_link_of_the_callers_own_is_written_into_and_the_link_stays() {
            let folder = Folder::new();
            let (real, link) = (folder.0.join("real.jzm"), folder.file());
            fs::write(&real, bytes(2, None, false)).unwrap();
            symlink(&real, &link).unwrap();
            let was = number(&real);
            CANNOT_GIVE.set(true);
            WRITTEN_INTO.set(0);
            write_over(&link, &bytes(3, None, false)).unwrap();
            CANNOT_GIVE.set(false);
            assert_eq!(WRITTEN_INTO.get(), 1);
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
            assert_eq!(number(&real), was);
            assert_eq!(rows(&real, None), 3);
            assert_eq!(folder.besides(), ["real.jzm"]);
        }

        #[test]
        fn a_link_made_by_another_user_is_not_followed_to_write_into_the_file_it_leads_to() {
            let folder = Folder::new();
            let (real, link) = (folder.0.join("real.jzm"), folder.file());
            fs::write(&real, bytes(2, None, false)).unwrap();
            symlink(&real, &link).unwrap();
            let was = fs::read(&real).unwrap();
            CANNOT_GIVE.set(true);
            LINK_IS_ANOTHERS.set(true);
            WRITTEN_INTO.set(0);
            let refused = write_over(&link, &bytes(3, None, false));
            let updated = update(&link, &one_more());
            CANNOT_GIVE.set(false);
            LINK_IS_ANOTHERS.set(false);
            for refused in [refused.unwrap_err().to_string(), updated.unwrap_err().to_string()] {
                assert!(
                    refused.contains("it is a symbolic link made by another user, and the file it leads to is not written into"),
                    "{refused}"
                );
            }
            assert_eq!(WRITTEN_INTO.get(), 0);
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
            assert_eq!(fs::read(&real).unwrap(), was);
            assert_eq!(folder.besides(), ["real.jzm"]);
        }

        #[test]
        fn what_is_at_the_path_and_is_no_file_is_not_opened_and_the_new_file_stays_its_writers_alone() {
            let folder = Folder::new();
            // A folder: nothing takes its place, and nothing is left beside it.
            let path = folder.file();
            fs::create_dir(&path).unwrap();
            assert!(write_over(&path, &bytes(2, None, false)).is_err());
            assert!(path.is_dir());
            assert!(folder.besides().is_empty(), "{:?}", folder.besides());
            fs::remove_dir(&path).unwrap();
            // A pipe: to open it would be to wait for its other end. (Where this system has the tool that makes one.)
            if run("mkfifo", &[&path.to_string_lossy()]).is_none() {
                return;
            }
            write_over_with(&path, &bytes(2, None, false), |temp| assert_eq!(mode(temp), 0o600)).unwrap();
            assert!(fs::symlink_metadata(&path).unwrap().file_type().is_file());
            assert_eq!(mode(&path), 0o600);
            assert_eq!(rows(&path, None), 2);
        }

        #[test]
        fn a_file_that_this_user_may_neither_read_nor_write_to_is_not_replaced() {
            let folder = Folder::new();
            if me(&folder).0 == 0 {
                return; // root reads every file
            }
            let path = folder.file();
            fs::write(&path, bytes(2, None, false)).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
            let was = number(&path);
            let error = write_over(&path, &bytes(3, None, false)).unwrap_err();
            assert!(
                matches!(&error, Error::Io(error) if error.kind() == std::io::ErrorKind::PermissionDenied),
                "{error}"
            );
            assert_eq!((number(&path), mode(&path)), (was, 0));
            assert!(folder.besides().is_empty(), "{:?}", folder.besides());
            // One that may only be read is replaced in one step and keeps its permissions, as before.
            fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
            write_over(&path, &bytes(3, None, false)).unwrap();
            assert_ne!(number(&path), was);
            assert_eq!(mode(&path), 0o444);
            assert_eq!(rows(&path, None), 3);
            // And so is one that may only be written to.
            fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).unwrap();
            let (was, whole) = (number(&path), bytes(2, None, false));
            write_over(&path, &whole).unwrap();
            assert_ne!(number(&path), was);
            assert_eq!((mode(&path), fs::metadata(&path).unwrap().len()), (0o200, whole.len() as u64));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn where_the_system_has_no_proc_nothing_is_written_into_a_file_and_the_file_is_as_it_was() {
            let folder = Folder::new();
            let path = folder.file();
            CANNOT_GIVE.set(true);
            NO_PROC.set(true);
            for (what, before, call, _) in tries() {
                folder.clear();
                fs::write(&path, &before).unwrap();
                WRITTEN_INTO.set(0);
                let message = call(&path).unwrap_err().to_string();
                assert!(message.contains("this system has no /proc"), "{what}: {message}");
                assert!(message.ends_with("It was not changed."), "{what}: {message}");
                assert_eq!(WRITTEN_INTO.get(), 0, "{what}");
                assert_eq!(fs::read(&path).unwrap(), before, "{what}");
                assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
            }
            NO_PROC.set(false);
            CANNOT_GIVE.set(false);
        }
    }
}

/// Windows: a file that takes the place of another keeps its access list (TASKS H-108). The lists are read here with
/// the system's `icacls`, as the library reads them.
#[cfg(all(test, windows))]
mod windows_tests {
    use std::cell::{Cell, RefCell};
    use std::fs::{self, File};
    use std::io::{Read, Seek, SeekFrom};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::reader::Reader;
    use crate::update::{update, TableChanges, Update};
    use crate::value::{Column, Type, Value};
    use crate::writer::{WriteOptions, Writer};

    thread_local! {
        /// The number of new versions written into the file that was there, in this thread.
        pub static WRITTEN_INTO: Cell<usize> = const { Cell::new(0) };
    }

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// A folder of its own for each test, removed when it ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Folder {
            let name = format!("jazmin-replace-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let path = std::env::temp_dir().join(name);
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
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            read_only(&self.file(), false);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn icacls(arguments: &[&str]) -> bool {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let tool = PathBuf::from(root).join("System32").join("icacls.exe");
        let run = Command::new(tool)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        run.is_ok_and(|status| status.success())
    }

    /// A file's access list, as the system's tool writes it.
    fn list(path: &Path) -> String {
        let name = format!("jazmin-list-{}-{}.acl", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let saved = std::env::temp_dir().join(name);
        assert!(
            icacls(&[path.to_str().unwrap(), "/save", saved.to_str().unwrap()]),
            "the list of {}",
            path.display()
        );
        let bytes = fs::read(&saved).unwrap();
        let _ = fs::remove_file(&saved);
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        String::from_utf16_lossy(&units).split("\r\n").nth(1).unwrap().to_owned()
    }

    /// Gives a file a list of its own: nothing from its folder, all to its owner, and reading to the administrators.
    fn own_list(path: &Path) {
        let path = path.to_str().unwrap();
        assert!(icacls(&[path, "/inheritance:r", "/grant:r", "*S-1-3-4:F", "/grant", "*S-1-5-32-544:(R)"]));
    }

    fn read_only(path: &Path, so: bool) {
        if let Ok(known) = fs::metadata(path) {
            let mut permissions = known.permissions();
            permissions.set_readonly(so);
            let _ = fs::set_permissions(path, permissions);
        }
    }

    /// The bytes that an open file gives now, from its start: those of the file it was opened as.
    fn through(held: &mut File) -> Vec<u8> {
        held.seek(SeekFrom::Start(0)).unwrap();
        let mut bytes = Vec::new();
        held.read_to_end(&mut bytes).unwrap();
        bytes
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

    /// The bytes of a file of `rows` rows.
    fn bytes(rows: usize) -> Vec<u8> {
        let mut writer = Writer::new(Vec::new(), columns(), &WriteOptions::default()).unwrap();
        for id in 0..rows {
            writer.write_row(vec![Value::Int(id as i64), Value::String(format!("name {id}"))]).unwrap();
        }
        writer.finish().unwrap()
    }

    fn rows(path: &Path) -> usize {
        Reader::open_path(path).unwrap().table(None).unwrap().row_count() as usize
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
    /// `between` is run when the file beside is written, before it is put in place, with the name of the file beside.
    fn write_over(path: &Path, content: &[u8], between: impl FnOnce(&Path)) -> crate::Result<()> {
        let (beside, mut file) = super::Beside::create(path, None)?;
        std::io::Write::write_all(&mut file, content)?;
        file.sync_all()?;
        drop(file);
        between(&beside.temp);
        beside.put_in_place()
    }

    /// As the writer of the Python library does: the file is opened to be written and held, and is given as the
    /// file whose place the new version takes.
    fn write_over_opened(path: &Path, content: &[u8]) -> crate::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let old = fs::OpenOptions::new().write(true).share_mode(0x1 | 0x2).open(path)?;
        let (beside, mut file) = super::Beside::create(path, Some(&old))?;
        drop(old);
        std::io::Write::write_all(&mut file, content)?;
        file.sync_all()?;
        drop(file);
        beside.put_in_place()
    }

    type Call = (&'static str, Box<dyn Fn(&Path) -> crate::Result<()>>);

    /// The calls that put a new version of three rows in the place of a file of two.
    fn calls() -> Vec<Call> {
        vec![
            ("a writer over the file", Box::new(|path| write_over(path, &bytes(3), |_| ()))),
            ("update", Box::new(|path| update(path, &one_more()).map(drop))),
        ]
    }

    /// Those, and a writer that opened the file itself, to write.
    fn calls_and_a_writer_that_opened_the_file() -> Vec<Call> {
        let mut calls = calls();
        calls.push(("a writer that opened the file", Box::new(|path| write_over_opened(path, &bytes(3)))));
        calls
    }

    #[test]
    fn a_file_with_the_list_of_its_folder_is_replaced_in_one_step_and_keeps_that_list() {
        for (what, call) in calls_and_a_writer_that_opened_the_file() {
            let folder = Folder::new();
            let file = folder.file();
            let old = bytes(2);
            fs::write(&file, &old).unwrap();
            let was = list(&file);
            let mut held = File::open(&file).unwrap();
            WRITTEN_INTO.set(0);
            call(&file).unwrap();
            assert_eq!(list(&file), was, "{what}");
            assert_eq!(through(&mut held), old, "{what}: a new file took the place, in one step");
            assert_eq!(WRITTEN_INTO.get(), 0, "{what}");
            assert_eq!(rows(&file), 3, "{what}");
            assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
        }
    }

    #[test]
    fn a_path_written_with_forward_slashes_is_replaced_in_one_step_as_well() {
        for (what, call) in calls_and_a_writer_that_opened_the_file() {
            let folder = Folder::new();
            let file = folder.file();
            let old = bytes(2);
            fs::write(&file, &old).unwrap();
            let mut held = File::open(&file).unwrap();
            WRITTEN_INTO.set(0);
            call(Path::new(&file.to_str().unwrap().replace('\\', "/"))).unwrap();
            assert_eq!(through(&mut held), old, "{what}: a new file took the place, in one step");
            assert_eq!(WRITTEN_INTO.get(), 0, "{what}");
            assert_eq!(rows(&file), 3, "{what}");
            assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
        }
    }

    #[test]
    fn a_file_with_a_list_of_its_own_keeps_it() {
        for (what, call) in calls_and_a_writer_that_opened_the_file() {
            let folder = Folder::new();
            let file = folder.file();
            fs::write(&file, bytes(2)).unwrap();
            let folders = list(&file);
            own_list(&file);
            let was = list(&file);
            assert_ne!(was, folders);
            let mut held = File::open(&file).unwrap();
            WRITTEN_INTO.set(0);
            call(&file).unwrap();
            assert_eq!(list(&file), was, "{what}");
            assert_eq!(rows(&file), 3, "{what}");
            // The new version was written into the file, which stays the file it was.
            assert_eq!(WRITTEN_INTO.get(), 1, "{what}");
            assert_eq!(through(&mut held), fs::read(&file).unwrap(), "{what}");
            assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
        }
    }

    #[test]
    fn the_file_beside_of_a_file_with_a_list_of_its_own_is_its_writers_alone_while_it_is_written() {
        let folder = Folder::new();
        let file = folder.file();
        fs::write(&file, bytes(2)).unwrap();
        own_list(&file);
        let seen = RefCell::new(String::new());
        write_over(&file, &bytes(3), |temp| *seen.borrow_mut() = list(temp)).unwrap();
        // Nothing from its folder, and all rights for its owner, who is the one writing it. (Where a folder gives
        // its files no entries, a new file has those of the account that makes it, and keeps them.)
        let seen = seen.borrow();
        assert!(seen.starts_with("D:PAI(") && seen.contains("(A;;FA;;;OW)") && !seen.contains(";ID;"), "{seen}");
        assert_eq!(rows(&file), 3);
    }

    #[test]
    fn no_other_program_opens_moves_or_removes_the_file_beside_while_it_is_written() {
        let folder = Folder::new();
        let file = folder.file();
        fs::write(&file, bytes(2)).unwrap();
        let refused = RefCell::new(Vec::new());
        let tried = |temp: &Path| {
            let aside = temp.with_extension("aside");
            let mut refused = refused.borrow_mut();
            refused.push(("read", File::open(temp).err().and_then(|error| error.raw_os_error())));
            refused.push((
                "write",
                fs::OpenOptions::new().write(true).open(temp).err().and_then(|error| error.raw_os_error()),
            ));
            refused.push(("move", fs::rename(temp, &aside).err().and_then(|error| error.raw_os_error())));
            refused.push(("remove", fs::remove_file(temp).err().and_then(|error| error.raw_os_error())));
        };
        write_over(&file, &bytes(3), tried).unwrap();
        // 32: the file is used by another program, which shares it with no one.
        assert_eq!(
            *refused.borrow(),
            [("read", Some(32)), ("write", Some(32)), ("move", Some(32)), ("remove", Some(32))]
        );
        assert_eq!(rows(&file), 3);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }

    #[test]
    fn a_list_given_to_the_file_while_its_new_version_is_written_is_kept() {
        let folder = Folder::new();
        let file = folder.file();
        fs::write(&file, bytes(2)).unwrap();
        let folders = list(&file);
        let mut held = File::open(&file).unwrap();
        WRITTEN_INTO.set(0);
        write_over(&file, &bytes(3), |_| own_list(&file)).unwrap();
        let now = list(&file);
        assert_ne!(now, folders);
        assert!(now.starts_with("D:PAI(") && now.contains("(A;;FA;;;OW)"), "{now}");
        assert_eq!(WRITTEN_INTO.get(), 1);
        assert_eq!(through(&mut held), fs::read(&file).unwrap());
        assert_eq!(rows(&file), 3);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }

    /// Another program's open file: to read, letting others read and remove it, and none write it.
    fn read_by_one_who_lets_none_write(path: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).share_mode(0x1 | 0x4).open(path).unwrap()
    }

    #[test]
    fn a_file_that_a_reader_lets_none_write_is_still_replaced_in_one_step() {
        for (what, call) in calls() {
            let folder = Folder::new();
            let file = folder.file();
            let old = bytes(2);
            fs::write(&file, &old).unwrap();
            let mut held = read_by_one_who_lets_none_write(&file);
            WRITTEN_INTO.set(0);
            call(&file).unwrap();
            assert_eq!(through(&mut held), old, "{what}: a new file took the place, in one step");
            assert_eq!(WRITTEN_INTO.get(), 0, "{what}");
            assert_eq!(rows(&file), 3, "{what}");
            assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
        }
    }

    #[test]
    fn a_file_with_a_list_of_its_own_that_a_reader_lets_none_write_is_refused_and_stays_as_it_was() {
        for (what, call) in calls() {
            let folder = Folder::new();
            let file = folder.file();
            let old = bytes(2);
            fs::write(&file, &old).unwrap();
            own_list(&file);
            let was = list(&file);
            let mut held = read_by_one_who_lets_none_write(&file);
            WRITTEN_INTO.set(0);
            let error = call(&file).unwrap_err().to_string();
            assert!(error.contains(&format!("Cannot replace {}", file.display())), "{what}: {error}");
            assert!(error.contains("cannot be written"), "{what}: {error}");
            assert!(error.ends_with("It was not changed."), "{what}: {error}");
            assert_eq!(WRITTEN_INTO.get(), 0, "{what}");
            assert_eq!(through(&mut held), old, "{what}");
            assert_eq!(fs::read(&file).unwrap(), old, "{what}");
            assert_eq!(list(&file), was, "{what}");
            assert!(folder.besides().is_empty(), "{what}: {:?}", folder.besides());
        }
    }

    #[test]
    fn the_file_is_not_moved_or_removed_while_its_new_version_is_written() {
        let folder = Folder::new();
        let file = folder.file();
        fs::write(&file, bytes(2)).unwrap();
        let refused = RefCell::new(Vec::new());
        let tried = |_: &Path| {
            let aside = file.with_extension("aside");
            let mut refused = refused.borrow_mut();
            refused.push(("move", fs::rename(&file, &aside).err().and_then(|error| error.raw_os_error())));
            refused.push(("remove", fs::remove_file(&file).err().and_then(|error| error.raw_os_error())));
        };
        write_over(&file, &bytes(3), tried).unwrap();
        // 32: the file is used by another program, which does not let it be moved or removed.
        assert_eq!(*refused.borrow(), [("move", Some(32)), ("remove", Some(32))]);
        assert_eq!(rows(&file), 3);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }

    #[test]
    fn a_read_only_file_is_read_only_after_its_new_version_took_its_place() {
        let folder = Folder::new();
        let file = folder.file();
        fs::write(&file, bytes(2)).unwrap();
        read_only(&file, true);
        write_over(&file, &bytes(3), |_| ()).unwrap();
        assert!(fs::metadata(&file).unwrap().permissions().readonly());
        assert_eq!(rows(&file), 3);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }

    #[test]
    fn a_file_with_a_list_of_its_own_that_cannot_be_written_is_refused_with_its_path_and_stays_as_it_was() {
        let folder = Folder::new();
        let file = folder.file();
        let old = bytes(2);
        fs::write(&file, &old).unwrap();
        own_list(&file);
        let was = list(&file);
        read_only(&file, true);
        let error = write_over(&file, &bytes(3), |_| ()).unwrap_err().to_string();
        assert!(error.contains(&format!("Cannot replace {}", file.display())), "{error}");
        assert!(error.contains("cannot be written"), "{error}");
        assert!(error.ends_with("It was not changed."), "{error}");
        assert_eq!(fs::read(&file).unwrap(), old);
        assert_eq!(list(&file), was);
        assert!(folder.besides().is_empty(), "{:?}", folder.besides());
    }
}
