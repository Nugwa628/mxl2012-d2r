//! Unix directory handle: every step is `openat`/`fstatat`/`unlinkat` relative to an owned descriptor.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::{link_error, Kind, Open, Step};
use crate::error::{Error, Result};

/// A trusted directory: its descriptor stays valid however the path to it is changed afterwards.
pub struct Dir {
    fd: OwnedFd,
    path: PathBuf,
}

fn cstring(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

fn retry<T: Copy + PartialOrd + Default>(mut call: impl FnMut() -> T) -> io::Result<T> {
    loop {
        let value = call();
        if value >= T::default() {
            return Ok(value);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn openat(dir: RawFd, name: &CStr, flags: libc::c_int, mode: libc::mode_t) -> io::Result<OwnedFd> {
    let flags = flags | libc::O_CLOEXEC;
    // SAFETY: `name` is a valid C string and `dir` an open descriptor for the duration of the call.
    let fd = retry(|| unsafe { libc::openat(dir, name.as_ptr(), flags, libc::c_uint::from(mode)) })?;
    // SAFETY: `openat` returned a fresh descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn is_link_error(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
}

impl Dir {
    pub(super) fn open_resolved(path: &Path) -> io::Result<Dir> {
        let name = cstring(path.as_os_str())?;
        let fd = openat(libc::AT_FDCWD, &name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
        Ok(Dir { fd, path: path.to_path_buf() })
    }

    pub(super) fn location(&self) -> &Path {
        &self.path
    }

    pub(super) fn duplicate(&self) -> io::Result<Dir> {
        Ok(Dir { fd: self.fd.try_clone()?, path: self.path.clone() })
    }

    /// Opens (and with `create` makes) one sub-folder without following a link at its name.
    pub(super) fn open_child(&self, name: &OsStr, create: bool) -> std::result::Result<Option<Dir>, Step> {
        let c_name = cstring(name)?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut made = false;
        loop {
            match openat(self.fd.as_raw_fd(), &c_name, flags, 0) {
                Ok(fd) => return Ok(Some(Dir { fd, path: self.path.join(name) })),
                Err(e) if e.kind() == io::ErrorKind::NotFound && !made => {
                    if !create {
                        return Ok(None);
                    }
                    // SAFETY: `c_name` is a valid C string and `self.fd` an open directory descriptor.
                    let rc = unsafe { libc::mkdirat(self.fd.as_raw_fd(), c_name.as_ptr(), 0o755) };
                    if rc != 0 {
                        let error = io::Error::last_os_error();
                        if error.kind() != io::ErrorKind::AlreadyExists {
                            return Err(Step::Io(error));
                        }
                    }
                    made = true;
                }
                Err(e) if is_link_error(&e) => {
                    return Err(match self.kind(name) {
                        Ok(Some(Kind::File)) => Step::NotDir,
                        _ => Step::Link,
                    });
                }
                Err(e) => return Err(Step::Io(e)),
            }
        }
    }

    pub(super) fn kind(&self, name: &OsStr) -> io::Result<Option<Kind>> {
        let c_name = cstring(name)?;
        // SAFETY: an all-zero `stat` is a valid output buffer for `fstatat`.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: valid C string, open descriptor and a writable `stat`.
        let rc = unsafe { libc::fstatat(self.fd.as_raw_fd(), c_name.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) };
        if rc != 0 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Ok(None),
                _ => Err(error),
            };
        }
        Ok(Some(match stat.st_mode & libc::S_IFMT {
            libc::S_IFDIR => Kind::Dir,
            libc::S_IFLNK => Kind::Link,
            _ => Kind::File,
        }))
    }

    /// The entry names here, without `.` and `..`.
    pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
        // SAFETY: duplicates an open descriptor; the copy is handed to `fdopendir`, which owns it on success.
        let copy = retry(|| unsafe { libc::fcntl(self.fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) })?;
        // SAFETY: `copy` is a directory descriptor we own.
        let stream = unsafe { libc::fdopendir(copy) };
        if stream.is_null() {
            let error = io::Error::last_os_error();
            // SAFETY: `fdopendir` failed, so `copy` is still ours to close.
            unsafe { libc::close(copy) };
            return Err(error);
        }
        let mut names = Vec::new();
        // SAFETY: `stream` is a live directory stream; each `readdir` entry is valid until the next call.
        unsafe {
            libc::rewinddir(stream);
            loop {
                let entry = libc::readdir(stream);
                if entry.is_null() {
                    break;
                }
                let bytes = CStr::from_ptr((*entry).d_name.as_ptr()).to_bytes();
                if bytes != b"." && bytes != b".." {
                    names.push(OsString::from_vec(bytes.to_vec()));
                }
            }
            libc::closedir(stream);
        }
        Ok(names)
    }

    fn unlink_at(&self, name: &OsStr, flags: libc::c_int) -> io::Result<()> {
        let c_name = cstring(name)?;
        // SAFETY: valid C string and open directory descriptor.
        retry(|| unsafe { libc::unlinkat(self.fd.as_raw_fd(), c_name.as_ptr(), flags) }).map(|_| ())
    }

    /// Removes a file or a link itself.
    pub(super) fn unlink(&self, name: &OsStr) -> io::Result<()> {
        self.unlink_at(name, 0)
    }

    pub(super) fn rmdir(&self, name: &OsStr) -> io::Result<()> {
        self.unlink_at(name, libc::AT_REMOVEDIR)
    }

    pub(super) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let (from, to) = (cstring(from)?, cstring(to)?);
        let dir = self.fd.as_raw_fd();
        // SAFETY: valid C strings and an open directory descriptor used for both sides.
        retry(|| unsafe { libc::renameat(dir, from.as_ptr(), dir, to.as_ptr()) }).map(|_| ())
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        // SAFETY: open descriptor.
        retry(|| unsafe { libc::fsync(self.fd.as_raw_fd()) }).map(|_| ())
    }

    /// Opens a regular file below this folder; a link at `name` or a non-regular file is refused.
    pub(super) fn open_file(&self, name: &OsStr, how: Open) -> Result<File> {
        let flags = libc::O_NOFOLLOW
            | match how {
                Open::Read => libc::O_RDONLY,
                Open::CreateNew | Open::CreatePrivate => libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                Open::Part { append: true } => libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                Open::Part { append: false } => libc::O_WRONLY | libc::O_CREAT,
            };
        let mode = if matches!(how, Open::CreatePrivate) { 0o600 } else { 0o644 };
        let fd = match openat(self.fd.as_raw_fd(), &cstring(name)?, flags, mode) {
            Ok(fd) => fd,
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(link_error(&name.to_string_lossy())),
            Err(e) => return Err(e.into()),
        };
        let file = File::from(fd);
        if !file.metadata()?.is_file() {
            return Err(Error::Refused(format!("{} is not a regular file", name.to_string_lossy())));
        }
        Ok(file)
    }
}
