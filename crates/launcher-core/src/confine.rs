//! Folder-confined file operations: nothing here follows a symlink or junction below the given root.

use std::collections::hash_map::RandomState;
use std::fs::{self, File, Metadata, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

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

/// Defence in depth: an existing `root/rel` must resolve to a place below the resolved root.
fn check_resolves_inside(root: &Path, path: &Path, rel: &str) -> Result<()> {
    match path.canonicalize() {
        Ok(real) if real.starts_with(root) => Ok(()),
        Ok(_) => Err(link_error(rel)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Creates `root/rel` one component at a time, refusing any existing component that is a link or not a folder.
pub fn ensure_dir(root: &Path, rel: &str) -> Result<PathBuf> {
    let root = resolve_root(root)?;
    let mut path = root.clone();
    for segment in segments(rel)? {
        path.push(segment);
        match fs::symlink_metadata(&path) {
            Ok(meta) if is_link(&meta) => return Err(link_error(rel)),
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(Error::Refused(format!("{rel} is not a folder"))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if fs::symlink_metadata(&path).map_or(true, |m| is_link(&m) || !m.is_dir()) {
                        return Err(link_error(rel));
                    }
                }
                Err(e) => return Err(e.into()),
            },
            Err(e) => return Err(e.into()),
        }
    }
    check_resolves_inside(&root, &path, rel)?;
    Ok(path)
}

/// Removes `root/rel` (a file, link or folder tree); a missing path is fine. Links inside the tree are unlinked, never followed.
pub fn remove_tree(root: &Path, rel: &str) -> Result<()> {
    let segs = segments(rel)?;
    check_no_links(root, rel)?;
    let root = match root.canonicalize() {
        Ok(real) => real,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let path = segs.iter().fold(root.clone(), |p, s| p.join(s));
    check_resolves_inside(&root, &path, rel)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => remove_entry(&path),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn remove_entry(path: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if is_link(&meta) {
        return unlink(path);
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            remove_entry(&entry?.path())?;
        }
        return fs::remove_dir(path).map_err(Into::into);
    }
    remove_file_forced(path)
}

/// Removes a link itself; a Windows directory link needs `remove_dir`.
fn unlink(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(file_error) => fs::remove_dir(path).map_err(|_| file_error.into()),
    }
}

fn remove_file_forced(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let mut perms = fs::symlink_metadata(path)?.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(path, perms)?;
            fs::remove_file(path).map_err(Into::into)
        }
        Err(e) => Err(e.into()),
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
    let dir = ensure_dir(root, &parents.join("/"))?;
    let target = dir.join(name);
    match fs::symlink_metadata(&target) {
        Ok(meta) if is_link(&meta) => return Err(link_error(rel)),
        Ok(meta) if meta.is_dir() => return Err(Error::Refused(format!("{rel} is a folder"))),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let (temp, mut file) = create_temp(&dir, name)?;
    let result = (|| -> Result<()> {
        fill(&mut file)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        return result;
    }
    #[cfg(unix)]
    File::open(&dir)?.sync_all()?;
    Ok(())
}

fn create_temp(dir: &Path, name: &str) -> Result<(PathBuf, File)> {
    for _ in 0..NAME_ATTEMPTS {
        let temp = dir.join(format!(".{name}.{}.tmp", random_token()));
        match open_new(&temp) {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io(io::Error::new(io::ErrorKind::AlreadyExists, format!("no free temp name beside {name}"))))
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

fn open_new(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    no_follow(&mut options);
    options.open(path)
}

#[cfg(unix)]
fn no_follow(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.custom_flags(libc::O_NOFOLLOW);
}

#[cfg(not(unix))]
fn no_follow(_options: &mut OpenOptions) {}

/// Opens a resumable `.part` file for appending (or truncating); a link at the path is refused.
pub fn open_part(path: &Path, append: bool) -> Result<File> {
    refuse_link(path)?;
    let mut options = OpenOptions::new();
    if append {
        options.append(true).create(true);
    } else {
        options.write(true).create(true).truncate(true);
    }
    no_follow(&mut options);
    options.open(path).map_err(Into::into)
}

/// Errors when `path` itself is a link; a missing path is fine.
pub fn refuse_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if is_link(&meta) => Err(link_error(&path.display().to_string())),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
