//! Data folder and install folder resolution, the single-instance lock, logs and cleanup (spec 7).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::types::CleanupReport;

pub const DATA_DIR_ENV: &str = "LAUNCHER_DATA_DIR";
/// Install marker file name, relative to the install folder.
pub const MARKER_FILE: &str = ".launcher-install.json";
pub const STATE_FILE: &str = "launcher.json";
/// `launcher.log` moves to `launcher.log.old` once it reaches this size.
pub const LOG_ROTATE_BYTES: u64 = 4 * 1024 * 1024;
/// Client run logs kept in `logs/`.
pub const CLIENT_LOGS_KEPT: usize = 10;

pub const NODE_DIR: &str = "node";

const SAVE_COPIES: &str = "save-copies";
const LOCK_NAME: &str = "launcher.lock";
const KNOWN_ENTRIES: &[&str] =
    &[STATE_FILE, LOCK_NAME, "launcher.log", "launcher.log.old", "download", "logs", SAVE_COPIES, NODE_DIR];

/// `--data-dir` > `LAUNCHER_DATA_DIR` > `%LOCALAPPDATA%\<dataFolder>` / `$XDG_DATA_HOME/<dataFolder>`.
pub fn resolve_data_dir(brand: &Brand, override_dir: Option<&Path>) -> Result<PathBuf> {
    let env_dir = std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty());
    resolve_data_dir_with(brand, override_dir, env_dir.as_deref().map(Path::new))
}

/// `resolve_data_dir` with the environment value passed in, so precedence is testable without touching the process environment.
pub fn resolve_data_dir_with(brand: &Brand, override_dir: Option<&Path>, env_dir: Option<&Path>) -> Result<PathBuf> {
    match override_dir.or(env_dir) {
        Some(dir) => absolutize(dir),
        None => default_data_dir(brand),
    }
}

/// `--install-dir` > `%LOCALAPPDATA%\Programs\<installFolder>` / `$XDG_DATA_HOME/<installFolder>`; the saved setting is applied by the caller.
pub fn resolve_install_dir(brand: &Brand, override_dir: Option<&Path>) -> Result<PathBuf> {
    match override_dir {
        Some(dir) => absolutize(dir),
        None => default_install_dir(brand),
    }
}

pub fn default_data_dir(brand: &Brand) -> Result<PathBuf> {
    Ok(local_base()?.join(&brand.data_folder))
}

pub fn default_install_dir(brand: &Brand) -> Result<PathBuf> {
    let base = local_base()?;
    let base = if cfg!(windows) { base.join("Programs") } else { base };
    Ok(base.join(&brand.install_folder))
}

fn local_base() -> Result<PathBuf> {
    dirs::data_local_dir().ok_or_else(|| Error::Unsupported("cannot determine the per-user data folder".to_string()))
}

fn absolutize(dir: &Path) -> Result<PathBuf> {
    if dir.as_os_str().is_empty() {
        return Err(Error::InvalidArgs("a folder path must not be empty".to_string()));
    }
    Ok(std::path::absolute(dir)?)
}

pub fn state_file(data_dir: &Path) -> PathBuf {
    data_dir.join(STATE_FILE)
}

pub fn lock_file(data_dir: &Path) -> PathBuf {
    data_dir.join(LOCK_NAME)
}

pub fn log_file(data_dir: &Path) -> PathBuf {
    data_dir.join("launcher.log")
}

/// Folder name of the archive cache inside the data folder.
pub const DOWNLOAD_DIR: &str = "download";

pub fn download_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(DOWNLOAD_DIR)
}

pub fn node_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(NODE_DIR)
}

pub fn logs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

pub fn save_copies_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(SAVE_COPIES)
}

pub fn marker_file(install_dir: &Path) -> PathBuf {
    install_dir.join(MARKER_FILE)
}

// ---------------------------------------------------------------- lock

/// Exclusive lock on `<data>/launcher.lock`; released when dropped (or when the process dies).
#[derive(Debug)]
pub struct DataLock {
    _file: File,
}

impl DataLock {
    /// Fails with `Error::LockBusy` when another holder has the lock.
    pub fn acquire(data_dir: &Path) -> Result<DataLock> {
        fs::create_dir_all(data_dir)?;
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(lock_file(data_dir))?;
        match file.try_lock() {
            Ok(()) => Ok(DataLock { _file: file }),
            Err(TryLockError::WouldBlock) => Err(Error::LockBusy),
            Err(TryLockError::Error(e)) => Err(Error::Io(e)),
        }
    }
}

// ---------------------------------------------------------------- time stamps

/// `YYYYMMDD-HHMMSS` in UTC.
pub fn format_stamp(at: SystemTime) -> String {
    let secs = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// True for a well-formed `YYYYMMDD-HHMMSS` with a plausible date and time.
pub fn is_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 15 || b[8] != b'-' || !b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit()) {
        return false;
    }
    let num = |from: usize, to: usize| s[from..to].parse::<u32>().unwrap_or(u32::MAX);
    (1..=12).contains(&num(4, 6)) && (1..=31).contains(&num(6, 8)) && num(9, 11) < 24 && num(11, 13) < 60 && num(13, 15) < 60
}

// ---------------------------------------------------------------- logs

/// Append one line to `launcher.log`, rotating it to `launcher.log.old` first when it has reached 4 MiB.
pub fn append_log(data_dir: &Path, line: &str) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    let log = log_file(data_dir);
    match fs::metadata(&log) {
        Ok(meta) if meta.len() >= LOG_ROTATE_BYTES => {
            let old = data_dir.join("launcher.log.old");
            match fs::remove_file(&old) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            fs::rename(&log, &old)?;
        }
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&log)?;
    file.write_all(line.trim_end_matches(['\r', '\n']).as_bytes())?;
    file.write_all(b"\n")?;
    Ok(())
}

/// Create an empty `<data>/logs/client-<stamp>.log` (`-2`, `-3` ... when taken in the same second) and prune old ones.
pub fn alloc_client_log(data_dir: &Path, at: SystemTime) -> Result<PathBuf> {
    let dir = logs_dir(data_dir);
    fs::create_dir_all(&dir)?;
    let stamp = format_stamp(at);
    for n in 1..=10_000u32 {
        let name = if n == 1 { format!("client-{stamp}.log") } else { format!("client-{stamp}-{n}.log") };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => {
                prune_client_logs(data_dir)?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io(std::io::Error::new(ErrorKind::AlreadyExists, "no free client log name in this second")))
}

/// Keep the newest 10 `client-*.log` files of `<data>/logs`; names without a stamp count as oldest.
pub fn prune_client_logs(data_dir: &Path) -> Result<()> {
    let entries = match fs::read_dir(logs_dir(data_dir)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let mut logs = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !(name.starts_with("client-") && name.ends_with(".log")) || !entry.file_type()?.is_file() {
            continue;
        }
        logs.push((client_log_key(name), entry.path()));
    }
    logs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in logs.into_iter().skip(CLIENT_LOGS_KEPT) {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn client_log_key(name: &str) -> (String, u32) {
    let core = &name["client-".len()..name.len() - ".log".len()];
    match core.get(..15) {
        Some(stamp) if is_stamp(stamp) => {
            let n = core[15..].strip_prefix('-').and_then(|n| n.parse().ok()).unwrap_or(1);
            (stamp.to_string(), n)
        }
        _ => (String::new(), 0),
    }
}

// ---------------------------------------------------------------- cleanup

/// Remove the data folder's contents except `save-copies/`; refused while a marked install still exists.
pub fn cleanup(data_dir: &Path, install_dir: &Path, brand: &Brand) -> Result<CleanupReport> {
    let data_abs = absolutize(data_dir)?;
    let install_abs = absolutize(install_dir)?;
    if data_abs.starts_with(&install_abs) || install_abs.starts_with(&data_abs) {
        return Err(Error::Refused("the data folder and the install folder must not contain each other".to_string()));
    }
    if fs::symlink_metadata(marker_file(&install_abs)).is_ok() {
        return Err(Error::Refused(format!(
            "{} is still installed in {}; uninstall it before removing its data",
            brand.display_name,
            install_abs.display()
        )));
    }
    let mut report = CleanupReport::default();
    let entries = match fs::read_dir(&data_abs) {
        Ok(entries) => entries.collect::<std::io::Result<Vec<_>>>()?,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(report),
        Err(e) => return Err(e.into()),
    };
    let known = |name: &std::ffi::OsStr| KNOWN_ENTRIES.iter().any(|k| name == *k);
    if !entries.is_empty() && !entries.iter().any(|e| known(&e.file_name())) {
        return Err(Error::Refused(format!("{} does not look like a launcher data folder", data_abs.display())));
    }
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        if name == SAVE_COPIES {
            report.kept.push(path);
        } else if name == LOCK_NAME {
            // A held lock file cannot be deleted on Windows; it stays and is reported.
            match fs::remove_file(&path) {
                Ok(()) => report.removed.push(path),
                Err(_) => report.kept.push(path),
            }
        } else {
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
            report.removed.push(path);
        }
    }
    if report.kept.is_empty() {
        // Best effort: the folder is only removed when empty.
        if fs::remove_dir(&data_abs).is_ok() {
            report.removed.push(data_abs);
        }
    }
    Ok(report)
}
