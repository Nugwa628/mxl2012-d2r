//! Windows directory handle: every folder on the way is held open without delete sharing, so none can be
//! renamed or swapped for a junction while in use, and each handle is checked for reparse points and its final path.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows_sys::Win32::Storage::FileSystem::{
    GetFinalPathNameByHandleW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    FILE_SHARE_WRITE,
};

use super::{is_link, link_error, Kind, Open, Step};
use crate::error::{Error, Result};

/// A trusted directory plus the handles that pin every folder from the root down to it.
pub struct Dir {
    path: PathBuf,
    root_final: Arc<PathBuf>,
    pins: Vec<Arc<File>>,
}

fn final_path(file: &File) -> io::Result<PathBuf> {
    let handle = file.as_raw_handle();
    let mut buffer = vec![0u16; 512];
    loop {
        // SAFETY: `handle` is open for the duration of the call and `buffer` is writable for its length.
        let written = unsafe { GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, 0) } as usize;
        if written == 0 {
            return Err(io::Error::last_os_error());
        }
        if written < buffer.len() {
            buffer.truncate(written);
            return Ok(PathBuf::from(OsString::from_wide(&buffer)));
        }
        buffer.resize(written + 1, 0);
    }
}

impl Dir {
    pub(super) fn open_resolved(path: &Path) -> io::Result<Dir> {
        let handle = open_folder(path)?;
        let root_final = Arc::new(final_path(&handle)?);
        Ok(Dir { path: path.to_path_buf(), root_final, pins: vec![Arc::new(handle)] })
    }

    pub(super) fn location(&self) -> &Path {
        &self.path
    }

    pub(super) fn duplicate(&self) -> io::Result<Dir> {
        Ok(Dir { path: self.path.clone(), root_final: Arc::clone(&self.root_final), pins: self.pins.clone() })
    }

    fn inside(&self, file: &File) -> io::Result<bool> {
        Ok(final_path(file)?.starts_with(self.root_final.as_path()))
    }

    pub(super) fn open_child(&self, name: &OsStr, create: bool) -> std::result::Result<Option<Dir>, Step> {
        let path = self.path.join(name);
        let handle = match open_folder(&path) {
            Ok(handle) => handle,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                match fs::create_dir(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(Step::Io(e)),
                }
                open_folder(&path)?
            }
            Err(e) => return Err(Step::Io(e)),
        };
        let meta = handle.metadata()?;
        if is_link(&meta) || !self.inside(&handle)? {
            return Err(Step::Link);
        }
        if !meta.is_dir() {
            return Err(Step::NotDir);
        }
        let mut pins = self.pins.clone();
        pins.push(Arc::new(handle));
        Ok(Some(Dir { path, root_final: Arc::clone(&self.root_final), pins }))
    }

    pub(super) fn kind(&self, name: &OsStr) -> io::Result<Option<Kind>> {
        match fs::symlink_metadata(self.path.join(name)) {
            Ok(meta) if is_link(&meta) => Ok(Some(Kind::Link)),
            Ok(meta) if meta.is_dir() => Ok(Some(Kind::Dir)),
            Ok(_) => Ok(Some(Kind::File)),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
        fs::read_dir(&self.path)?.map(|entry| entry.map(|e| e.file_name())).collect()
    }

    /// Removes a file or a link itself (a directory link needs `remove_dir`), clearing a read-only flag when needed.
    pub(super) fn unlink(&self, name: &OsStr) -> io::Result<()> {
        let path = self.path.join(name);
        let first = match fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        if first.kind() == io::ErrorKind::PermissionDenied {
            if let Ok(meta) = fs::symlink_metadata(&path) {
                let mut perms = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                if fs::set_permissions(&path, perms).is_ok() && fs::remove_file(&path).is_ok() {
                    return Ok(());
                }
            }
        }
        fs::remove_dir(&path).map_err(|_| first)
    }

    pub(super) fn rmdir(&self, name: &OsStr) -> io::Result<()> {
        fs::remove_dir(self.path.join(name))
    }

    pub(super) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        fs::rename(self.path.join(from), self.path.join(to))
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        Ok(())
    }

    /// Opens a regular file below this folder; a reparse point or a file that resolves elsewhere is refused.
    pub(super) fn open_file(&self, name: &OsStr, how: Open) -> Result<File> {
        let mut options = OpenOptions::new();
        match how {
            Open::Read => options.read(true),
            Open::CreateNew | Open::CreatePrivate => options.write(true).create_new(true),
            Open::Part { append: true } => options.append(true).create(true),
            Open::Part { append: false } => options.write(true).create(true),
        };
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let file = options.open(self.path.join(name))?;
        let meta = file.metadata()?;
        if is_link(&meta) || !self.inside(&file)? {
            return Err(link_error(&name.to_string_lossy()));
        }
        if !meta.is_file() {
            return Err(Error::Refused(format!("{} is not a regular file", name.to_string_lossy())));
        }
        Ok(file)
    }
}

/// Opens a folder handle that does not follow a reparse point and blocks delete or rename while held.
fn open_folder(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}
