use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use launcher_core::confine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

pub const STAGED_SERVER_FILENAME: &str = if cfg!(windows) {
    "d2-server.exe"
} else {
    "d2-server"
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedServer {
    pub exe_path: PathBuf,
    pub sha256: String,
    pub updated: bool,
}

pub fn file_sha256_hex(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn ensure_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn create_stage_temp(node_dir: &Path) -> Result<(PathBuf, File)> {
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = node_dir.join(format!(".{STAGED_SERVER_FILENAME}.stage.{pid}.{seq}.tmp"));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Staging(format!(
        "could not allocate a unique temporary file in {}",
        node_dir.display()
    )))
}

fn replace_staged_file(tmp_path: &Path, target: &Path) -> Result<()> {
    fs::rename(tmp_path, target).map_err(|err| {
        let _ = fs::remove_file(tmp_path);
        Error::Staging(format!(
            "failed to install staged server {} (stop any running node first): {err}",
            target.display()
        ))
    })
}

pub fn sync_staged_server(source_exe: &Path, node_dir: &Path) -> Result<StagedServer> {
    let source_meta = fs::symlink_metadata(source_exe).map_err(|e| {
        Error::Staging(format!("cannot inspect source server {}: {e}", source_exe.display()))
    })?;
    if confine::is_link(&source_meta) || !source_meta.file_type().is_file() {
        return Err(Error::Staging(format!(
            "source server {} must be a regular file, not a symlink or directory",
            source_exe.display()
        )));
    }

    let source_sha256 = file_sha256_hex(source_exe)?;
    fs::create_dir_all(node_dir)?;
    let target = node_dir.join(STAGED_SERVER_FILENAME);

    match fs::symlink_metadata(&target) {
        Ok(meta) => {
            if confine::is_link(&meta) || !meta.file_type().is_file() {
                return Err(Error::Staging(format!(
                    "staged server path {} is not a regular file",
                    target.display()
                )));
            }
            if file_sha256_hex(&target)? == source_sha256 {
                ensure_executable(&target)?;
                return Ok(StagedServer {
                    exe_path: target,
                    sha256: source_sha256,
                    updated: false,
                });
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }

    let (tmp_path, mut tmp_file) = create_stage_temp(node_dir)?;
    let copy_result = (|| -> Result<String> {
        let mut src = File::open(source_exe)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            tmp_file.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
        }
        tmp_file.sync_all()?;
        Ok(hex::encode(hasher.finalize()))
    })();
    drop(tmp_file);

    let staged_sha256 = match copy_result {
        Ok(digest) => digest,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };

    if staged_sha256 != source_sha256 {
        let _ = fs::remove_file(&tmp_path);
        return Err(Error::Staging(
            "source binary changed while staging; retry sync".to_owned(),
        ));
    }

    if let Err(err) = ensure_executable(&tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    replace_staged_file(&tmp_path, &target)?;

    Ok(StagedServer {
        exe_path: target,
        sha256: staged_sha256,
        updated: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_sync_idempotent_sync_and_resync_on_change() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source-server");
        let node_dir = tmp.path().join("node");
        fs::write(&source, b"version-1-binary").unwrap();

        let first = sync_staged_server(&source, &node_dir).unwrap();
        assert!(first.updated);
        assert_eq!(first.exe_path, node_dir.join(STAGED_SERVER_FILENAME));
        assert_eq!(first.sha256, file_sha256_hex(&source).unwrap());
        assert_eq!(fs::read(&first.exe_path).unwrap(), b"version-1-binary");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&first.exe_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }

        let second = sync_staged_server(&source, &node_dir).unwrap();
        assert!(!second.updated);
        assert_eq!(second.sha256, first.sha256);

        fs::write(&source, b"version-2-binary-updated").unwrap();
        let third = sync_staged_server(&source, &node_dir).unwrap();
        assert!(third.updated);
        assert_ne!(third.sha256, first.sha256);
        assert_eq!(fs::read(&third.exe_path).unwrap(), b"version-2-binary-updated");
    }

    #[test]
    fn refuses_directory_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let node_dir = tmp.path().join("node");
        let dir_as_exe = tmp.path().join("not-a-file");
        fs::create_dir_all(&dir_as_exe).unwrap();
        assert!(matches!(
            sync_staged_server(&dir_as_exe, &node_dir),
            Err(Error::Staging(_))
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let real = tmp.path().join("real-server");
            fs::write(&real, b"real").unwrap();
            let source_link = tmp.path().join("source-link");
            symlink(&real, &source_link).unwrap();
            assert!(matches!(
                sync_staged_server(&source_link, &node_dir),
                Err(Error::Staging(_))
            ));

            fs::create_dir_all(&node_dir).unwrap();
            let target_link = node_dir.join(STAGED_SERVER_FILENAME);
            symlink(&real, &target_link).unwrap();
            assert!(matches!(
                sync_staged_server(&real, &node_dir),
                Err(Error::Staging(_))
            ));
        }
    }
}
