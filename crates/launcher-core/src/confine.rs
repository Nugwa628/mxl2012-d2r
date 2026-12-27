//! Folder-confined file operations: nothing here follows a symlink or junction below the given root.
//!
//! Every operation walks from a [`Dir`], a directory handle opened once, so a folder swapped for a link
//! after it was checked cannot redirect a later create, write, rename or delete.

use std::collections::hash_map::RandomState;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::Dir;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Dir;

static COUNTER: AtomicU64 = AtomicU64::new(0);
const NAME_ATTEMPTS: u32 = 32;

/// A symlink or, on Windows, any reparse point (junction, mount point, ...).
pub fn is_link(meta: &Metadata) -> bool {
    meta.file_type().is_symlink() || is_reparse_point(meta)
}

#[cfg(windows)]
fn is_reparse_point(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &Metadata) -> bool {
    false
}

pub fn link_error(rel: &str) -> Error {
    Error::Refused(format!("{rel} is a link; links inside the install folder are never followed"))
}

/// What an entry is, without following links.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Dir,
    Link,
    File,
}

/// How a file is opened below a [`Dir`]; every mode refuses a link and a non-regular file.
#[derive(Clone, Copy)]
enum Open {
    Read,
    CreateNew,
    /// Like `CreateNew`, readable by the owner only (mode 0600 on Unix).
    CreatePrivate,
    Part { append: bool },
}

/// Why one directory step failed.
enum Step {
    Link,
    NotDir,
    Io(io::Error),
}

impl From<io::Error> for Step {
    fn from(error: io::Error) -> Self {
        Step::Io(error)
    }
}

/// Splits a `/` relative path into segments; empty, `.`, `..`, drive and backslash forms are refused.
fn segments(rel: &str) -> Result<Vec<&str>> {
    if rel.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = rel.split('/').collect();
    let bad = rel.starts_with('/')
        || rel.contains(['\\', '\0', ':'])
        || parts.iter().any(|s| s.is_empty() || *s == "." || *s == "..");
    if bad {
        return Err(Error::UnsafePath(rel.to_string()));
    }
    Ok(parts)
}

/// One path segment: no separator and nothing that walks elsewhere.
fn leaf(name: &str) -> Result<&OsStr> {
    let parts = segments(name)?;
    match parts.as_slice() {
        [one] => Ok(OsStr::new(*one)),
        _ => Err(Error::UnsafePath(name.to_string())),
    }
}

/// Refuses when any existing component of `root/rel` is a symlink or junction; a missing component ends the walk.
pub fn check_no_links(root: &Path, rel: &str) -> Result<()> {
    let mut path = root.to_path_buf();
    for segment in segments(rel)? {
        path.push(segment);
        match fs::symlink_metadata(&path) {
            Ok(meta) if is_link(&meta) => return Err(link_error(rel)),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// The root is the owner's chosen folder (it may itself sit behind a link); it is resolved once and must be a folder.
fn resolve_root(root: &Path) -> Result<PathBuf> {
    fs::create_dir_all(root)?;
    let real = root.canonicalize()?;
    if !fs::metadata(&real)?.is_dir() {
        return Err(Error::Refused(format!("{} is not a folder", root.display())));
    }
    Ok(real)
}

impl Dir {
    /// Opens the owner's chosen root folder (created when missing) as the anchor for everything below it.
    pub fn open_root(root: &Path) -> Result<Dir> {
        Dir::open_resolved(&resolve_root(root)?).map_err(Into::into)
    }

    /// Like [`Dir::open_root`] but a missing root is `None` and nothing is created.
    pub fn open_existing_root(root: &Path) -> Result<Option<Dir>> {
        let real = match root.canonicalize() {
            Ok(real) => real,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if !fs::metadata(&real)?.is_dir() {
            return Err(Error::Refused(format!("{} is not a folder", root.display())));
        }
        Ok(Some(Dir::open_resolved(&real)?))
    }

    /// The resolved path of this folder, for callers that still work with paths.
    pub fn path(&self) -> &Path {
        self.location()
    }

    /// Walks `rel` one folder at a time from this handle; a link or a file on the way is refused.
    ///
    /// With `create` missing folders are made, otherwise a missing one gives `None`.
    pub fn descend(&self, rel: &str, create: bool) -> Result<Option<Dir>> {
        let mut current = self.duplicate()?;
        for segment in segments(rel)? {
            let next = match current.open_child(OsStr::new(segment), create) {
                Ok(Some(next)) => next,
                Ok(None) => return Ok(None),
                Err(Step::Link) => return Err(link_error(rel)),
                Err(Step::NotDir) => return Err(Error::Refused(format!("{rel} is not a folder"))),
                Err(Step::Io(e)) => return Err(e.into()),
            };
            current = next;
        }
        Ok(Some(current))
    }

    /// Like [`Dir::descend`] with creation, for a folder that must exist afterwards.
    pub fn ensure(&self, rel: &str) -> Result<Dir> {
        self.descend(rel, true)?.ok_or_else(|| Error::Io(io::Error::from(io::ErrorKind::NotFound)))
    }

    /// Removes `name` here (a file, or a folder tree); links inside the tree are unlinked, never followed.
    ///
    /// A missing entry is fine and a link at `name` itself is refused.
    pub fn remove_tree(&self, name: &str) -> Result<()> {
        let name = leaf(name)?;
        match self.kind(name)? {
            None => Ok(()),
            Some(Kind::Link) => Err(link_error(&name.to_string_lossy())),
            Some(_) => self.purge(name),
        }
    }

    fn purge(&self, name: &OsStr) -> Result<()> {
        match self.kind(name)? {
            None => Ok(()),
            Some(Kind::Dir) => match self.open_child(name, false) {
                Ok(Some(child)) => {
                    for entry in child.names()? {
                        child.purge(&entry)?;
                    }
                    drop(child);
                    self.rmdir(name).map_err(Into::into)
                }
                Ok(None) => Ok(()),
                // Swapped for a link or file after the check: unlink what is there, never enter it.
                Err(Step::Link | Step::NotDir) => self.unlink(name).map_err(Into::into),
                Err(Step::Io(e)) => Err(e.into()),
            },
            Some(_) => self.unlink(name).map_err(Into::into),
        }
    }

    /// Removes the file or link `name` here without following it; a missing entry is fine.
    pub fn remove_file(&self, name: &str) -> Result<()> {
        match self.unlink(leaf(name)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Renames `from` to `to` inside this folder, replacing a file at `to`.
    pub fn rename_entry(&self, from: &str, to: &str) -> Result<()> {
        self.rename(leaf(from)?, leaf(to)?).map_err(Into::into)
    }

    /// The size of the regular file `name`, or `None` when it is missing; a link or folder is an error.
    pub fn file_len(&self, name: &str) -> Result<Option<u64>> {
        let name = leaf(name)?;
        match self.kind(name)? {
            None => Ok(None),
            Some(Kind::Link) => Err(link_error(&name.to_string_lossy())),
            Some(_) => Ok(Some(self.open_file(name, Open::Read)?.metadata()?.len())),
        }
    }

    /// Opens the regular file `name` for reading.
    pub fn open_read(&self, name: &str) -> Result<File> {
        self.open_file(leaf(name)?, Open::Read)
    }

    /// Exclusively creates a fresh regular file at `rel` below this folder, making its parent folders.
    ///
    /// Every step runs from this handle and the leaf uses exclusive creation (`O_CREAT | O_EXCL | O_NOFOLLOW`
    /// on Unix; `create_new` + `FILE_FLAG_OPEN_REPARSE_POINT` on Windows), so a symlink, reparse point,
    /// or pre-existing file (including a hard link to an external file) is refused, never truncated or followed.
    pub fn create_file_confined(&self, rel: &str) -> Result<File> {
        let segs = segments(rel)?;
        let Some((name, parents)) = segs.split_last() else {
            return Err(Error::UnsafePath(rel.to_string()));
        };
        let parent = self.ensure(&parents.join("/"))?;
        let leaf_name = leaf(name)?;
        match parent.open_file(leaf_name, Open::CreateNew) {
            Ok(file) => Ok(file),
            Err(Error::Io(e)) if e.kind() == io::ErrorKind::AlreadyExists => {
                if matches!(parent.kind(leaf_name), Ok(Some(Kind::Link))) {
                    Err(link_error(name))
                } else {
                    Err(Error::Refused(format!("staging destination already exists: {rel}")))
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Removes the file or link at `rel` below this folder without following it; a missing parent or file is fine.
    pub fn remove_file_confined(&self, rel: &str) -> Result<()> {
        let segs = segments(rel)?;
        let Some((name, parents)) = segs.split_last() else {
            return Err(Error::UnsafePath(rel.to_string()));
        };
        match self.descend(&parents.join("/"), false)? {
            Some(parent) => parent.remove_file(name),
            None => Ok(()),
        }
    }

    /// Opens a resumable `.part` file for appending (or truncating); a link at `name` is refused.
    pub fn open_part(&self, name: &str, append: bool) -> Result<File> {
        let file = self.open_file(leaf(name)?, Open::Part { append })?;
        if !append {
            file.set_len(0)?;
        }
        Ok(file)
    }

    /// Atomically replaces `name` with `bytes` through a random, exclusively created temp file beside it.
    pub fn write_atomic(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.write_atomic_with(name, |file| file.write_all(bytes).map_err(Into::into))
    }

    /// [`Dir::write_atomic`] with a writer callback for content that is streamed; the callback gets the open temp file.
    pub fn write_atomic_with(&self, name: &str, fill: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
        self.replace(name, Open::CreateNew, fill)
    }

    /// [`Dir::write_atomic`] for a secret: the file is never readable by other users, not even as a temp file.
    pub fn write_atomic_private(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.replace(name, Open::CreatePrivate, |file| file.write_all(bytes).map_err(Into::into))
    }

    fn replace(&self, name: &str, how: Open, fill: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
        let target = leaf(name)?;
        match self.kind(target)? {
            Some(Kind::Link) => return Err(link_error(name)),
            Some(Kind::Dir) => return Err(Error::Refused(format!("{name} is a folder"))),
            _ => {}
        }
        let (temp, mut file) = self.create_temp(name, how)?;
        let result = (|| -> Result<()> {
            fill(&mut file)?;
            file.flush()?;
            file.sync_all()?;
            drop(file);
            self.rename(&temp, target)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = self.unlink(&temp);
            return result;
        }
        self.sync()?;
        Ok(())
    }

    fn create_temp(&self, name: &str, how: Open) -> Result<(OsString, File)> {
        for _ in 0..NAME_ATTEMPTS {
            let temp = OsString::from(format!(".{name}.{}.tmp", random_token()));
            match self.open_file(&temp, how) {
                Ok(file) => return Ok((temp, file)),
                Err(Error::Io(e)) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(Error::Io(io::Error::new(io::ErrorKind::AlreadyExists, format!("no free temp name beside {name}"))))
    }
}

/// Creates `root/rel` one component at a time, refusing any existing component that is a link or not a folder.
pub fn ensure_dir(root: &Path, rel: &str) -> Result<PathBuf> {
    Ok(Dir::open_root(root)?.ensure(rel)?.path().to_path_buf())
}

/// Removes `root/rel` (a file or folder tree); a missing path is fine.
///
/// A link on the way, or at `rel` itself, is refused; links inside the tree are unlinked, never followed.
pub fn remove_tree(root: &Path, rel: &str) -> Result<()> {
    let segs = segments(rel)?;
    let Some((name, parents)) = segs.split_last() else {
        return Err(Error::UnsafePath(rel.to_string()));
    };
    let Some(root) = Dir::open_existing_root(root)? else { return Ok(()) };
    match root.descend(&parents.join("/"), false)? {
        Some(parent) => parent.remove_tree(name),
        None => Ok(()),
    }
}

/// Atomically replaces `root/rel` with `bytes` through a random, exclusively created temp file beside it.
pub fn write_atomic(root: &Path, rel: &str, bytes: &[u8]) -> Result<()> {
    write_atomic_with(root, rel, |file| file.write_all(bytes).map_err(Into::into))
}

/// [`write_atomic`] with a writer callback for content that is streamed; the callback gets the open temp file.
pub fn write_atomic_with(root: &Path, rel: &str, fill: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let segs = segments(rel)?;
    let Some((name, parents)) = segs.split_last() else {
        return Err(Error::UnsafePath(rel.to_string()));
    };
    Dir::open_root(root)?.ensure(&parents.join("/"))?.write_atomic_with(name, fill)
}

/// 24 hex characters that cannot be guessed ahead of time (per-process random keys, clock, pid, counter).
fn random_token() -> String {
    let mut hasher = Sha256::new();
    for _ in 0..2 {
        hasher.update(RandomState::new().build_hasher().finish().to_le_bytes());
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    hasher.update(nanos.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    hex::encode(hasher.finalize())[..24].to_string()
}
