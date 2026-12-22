//! Data folder and install folder resolution, the single-instance lock, logs and cleanup (spec 7).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::brand::Brand;
use crate::confine::{self, Dir};
use crate::error::{Error, Result};
use crate::types::CleanupReport;

pub const DATA_DIR_ENV: &str = "LAUNCHER_DATA_DIR";
pub const CLIENT_SETTINGS_DIR_ENV: &str = "D2R_SETTINGS_DIR";
/// Install marker file name, relative to the install folder.
pub const MARKER_FILE: &str = ".launcher-install.json";
pub const STATE_FILE: &str = "launcher.json";
/// `launcher.log` moves to `launcher.log.old` once it reaches this size.
pub const LOG_ROTATE_BYTES: u64 = 4 * 1024 * 1024;
/// Client run logs kept in `logs/`.
pub const CLIENT_LOGS_KEPT: usize = 10;
/// Support log bundles kept in `logs/`.
pub const SUPPORT_BUNDLES_KEPT: usize = 5;

pub const NODE_DIR: &str = "node";

const CLIENT_SETTINGS_DOT_DIR: &str = ".d2r-client";
const SMALL_CLIENT_LOG_BYTES: u64 = 5 * 1024;
const CRASH_LOGS_GATHERED: usize = 3;
const SUPPORT_BUNDLE_PREFIX: &str = "support-";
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

/// `D2R_SETTINGS_DIR` when non-empty, else `<home>/.d2r-client` (matching `d2r-client`).
pub fn client_settings_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os(CLIENT_SETTINGS_DIR_ENV).filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    client_settings_dir_with(None, dirs::home_dir())
}

/// `client_settings_dir` with environment and home passed in for deterministic testing.
pub fn client_settings_dir_with(env_override: Option<&str>, home_dir: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(dir) = env_override.filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let home = home_dir.ok_or_else(|| Error::Unsupported("cannot determine the user home folder".to_string()))?;
    Ok(home.join(CLIENT_SETTINGS_DOT_DIR))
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
    stamped_name_key(name, "client-", ".log")
}

fn stamped_name_key(name: &str, prefix: &str, suffix: &str) -> (String, u32) {
    let Some(core) = name.strip_prefix(prefix).and_then(|s| s.strip_suffix(suffix)) else {
        return (String::new(), 0);
    };
    match core.get(..15) {
        Some(stamp) if is_stamp(stamp) => {
            let rest = &core[15..];
            if rest.is_empty() {
                (stamp.to_string(), 1)
            } else if let Some(n) = rest.strip_prefix('-').and_then(|n| n.parse().ok()) {
                (stamp.to_string(), n)
            } else {
                (String::new(), 0)
            }
        }
        _ => (String::new(), 0),
    }
}

/// Result of gathering recent launcher and client diagnostics into a timestamped support folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportLogBundle {
    pub bundle_dir: PathBuf,
    pub copied_files: Vec<String>,
}

/// Gather recent launcher and client logs into `<data>/logs/support-<stamp>/` and keep the newest 5 bundles.
pub fn gather_support_logs(data_dir: &Path, client_dir: &Path, at: SystemTime) -> Result<SupportLogBundle> {
    let data_root = Dir::open_root(data_dir)?;
    let logs = data_root.ensure("logs")?;
    let (bundle_name, bundle) = alloc_support_bundle_dir(&logs, at)?;
    let mut copied_files = Vec::new();

    let client_logs = list_matching_regular_files(&logs, "client-", ".log")?;
    let take_client = match client_logs.first() {
        Some(newest) if newest.len < SMALL_CLIENT_LOG_BYTES => 2,
        Some(_) => 1,
        None => 0,
    };
    for entry in client_logs.into_iter().take(take_client) {
        if copy_confined_regular_file(&logs, &entry.name, &bundle)? {
            copied_files.push(entry.name);
        }
    }

    if copy_confined_regular_file(&data_root, "launcher.log", &bundle)? {
        copied_files.push("launcher.log".to_string());
    }

    if let Some(client_root) = open_client_dir(client_dir)? {
        for name in ["perf-log.txt", "perf-log.prev.txt", "net-log.txt", "net-log.prev.txt"] {
            if copy_confined_regular_file(&client_root, name, &bundle)? {
                copied_files.push(name.to_string());
            }
        }

        if let Some(client_logs_dir) = descend_optional_dir(&client_root, "logs")? {
            let crash_logs = list_matching_regular_files(&client_logs_dir, "crash-", ".log")?;
            for entry in crash_logs.into_iter().take(CRASH_LOGS_GATHERED) {
                if copy_confined_regular_file(&client_logs_dir, &entry.name, &bundle)? {
                    copied_files.push(entry.name);
                }
            }
        }
    }

    prune_support_bundles(&logs, &bundle_name);
    Ok(SupportLogBundle { bundle_dir: bundle.path().to_path_buf(), copied_files })
}

struct RegularFileEntry {
    name: String,
    sort_key: (String, u32),
    mtime: SystemTime,
    len: u64,
}

fn open_client_dir(client_dir: &Path) -> Result<Option<Dir>> {
    let meta = match fs::symlink_metadata(client_dir) {
        Ok(meta) => meta,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if confine::is_link(&meta) || !meta.is_dir() {
        return Ok(None);
    }
    match Dir::open_existing_root(client_dir) {
        Ok(dir) => Ok(dir),
        Err(Error::Refused(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn descend_optional_dir(parent: &Dir, name: &str) -> Result<Option<Dir>> {
    match parent.descend(name, false) {
        Ok(dir) => Ok(dir),
        Err(Error::Refused(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn alloc_support_bundle_dir(logs: &Dir, at: SystemTime) -> Result<(String, Dir)> {
    let stamp = format_stamp(at);
    for n in 1..=10_000u32 {
        let name = if n == 1 {
            format!("{SUPPORT_BUNDLE_PREFIX}{stamp}")
        } else {
            format!("{SUPPORT_BUNDLE_PREFIX}{stamp}-{n}")
        };
        let path = logs.path().join(&name);
        match fs::create_dir(&path) {
            Ok(()) => {
                let Some(dir) = logs.descend(&name, false)? else {
                    return Err(Error::Io(std::io::Error::new(
                        ErrorKind::NotFound,
                        "support bundle folder vanished after creation",
                    )));
                };
                return Ok((name, dir));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io(std::io::Error::new(ErrorKind::AlreadyExists, "no free support bundle name in this second")))
}

fn is_safe_file_name(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', ':', '\0'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

fn open_confined_regular_read(src_dir: &Dir, name: &str) -> Result<Option<File>> {
    if !is_safe_file_name(name) {
        return Ok(None);
    }
    let src_path = src_dir.path().join(name);
    let meta = match fs::symlink_metadata(&src_path) {
        Ok(meta) => meta,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if confine::is_link(&meta) || !meta.file_type().is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK prevents blocking if the leaf is swapped for a FIFO after symlink_metadata.
        let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&src_path)
        {
            Ok(file) => file,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(None),
            Err(e) if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENXIO)) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if !file.metadata()?.file_type().is_file() {
            return Ok(None);
        }
        Ok(Some(file))
    }
    #[cfg(not(unix))]
    {
        match src_dir.open_read(name) {
            Ok(file) => Ok(Some(file)),
            Err(Error::Refused(_) | Error::UnsafePath(_)) => Ok(None),
            Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

fn copy_confined_regular_file(src_dir: &Dir, name: &str, dst_dir: &Dir) -> Result<bool> {
    let Some(mut input) = open_confined_regular_read(src_dir, name)? else {
        return Ok(false);
    };
    let mut output = dst_dir.create_file_confined(name)?;
    std::io::copy(&mut input, &mut output)?;
    Ok(true)
}

fn list_matching_regular_files(dir: &Dir, prefix: &str, suffix: &str) -> Result<Vec<RegularFileEntry>> {
    let entries = match fs::read_dir(dir.path()) {
        Ok(entries) => entries,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        let raw_name = entry.file_name();
        let Some(name) = raw_name.to_str() else { continue };
        if !name.starts_with(prefix) || !name.ends_with(suffix) || !is_safe_file_name(name) {
            continue;
        }
        let meta = match fs::symlink_metadata(dir.path().join(name)) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if confine::is_link(&meta) || !meta.file_type().is_file() {
            continue;
        }
        out.push(RegularFileEntry {
            sort_key: stamped_name_key(name, prefix, suffix),
            name: name.to_string(),
            mtime: meta.modified().unwrap_or(UNIX_EPOCH),
            len: meta.len(),
        });
    }
    out.sort_by(|a, b| {
        b.mtime.cmp(&a.mtime).then_with(|| b.sort_key.cmp(&a.sort_key)).then_with(|| b.name.cmp(&a.name))
    });
    Ok(out)
}

fn prune_support_bundles(logs: &Dir, keep_name: &str) {
    let Ok(entries) = fs::read_dir(logs.path()) else {
        return;
    };
    let mut others = Vec::new();
    for entry in entries.flatten() {
        let raw_name = entry.file_name();
        let Some(name) = raw_name.to_str() else { continue };
        if name == keep_name || !name.starts_with(SUPPORT_BUNDLE_PREFIX) || !is_safe_file_name(name) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(logs.path().join(name)) else {
            continue;
        };
        if confine::is_link(&meta) || !meta.is_dir() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        let key = stamped_name_key(name, SUPPORT_BUNDLE_PREFIX, "");
        others.push((mtime, key, name.to_string()));
    }
    others.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| b.2.cmp(&a.2)));
    for (_, _, name) in others.into_iter().skip(SUPPORT_BUNDLES_KEPT.saturating_sub(1)) {
        // Best-effort pruning so a locked or concurrently removed old bundle never fails the gather.
        let _ = logs.remove_tree(&name);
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use filetime::{set_file_mtime, FileTime};

    use super::*;

    fn at_secs(offset: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000 + offset)
    }

    fn write_with_mtime(path: &Path, contents: &[u8], unix_secs: i64) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
        set_file_mtime(path, FileTime::from_unix_time(unix_secs, 0)).unwrap();
    }

    #[test]
    fn client_settings_dir_honors_override_and_falls_back_to_home() {
        let home = PathBuf::from("/var/tmp/d2r-test-home");
        assert_eq!(
            client_settings_dir_with(Some("/custom/settings"), Some(home.clone())).unwrap(),
            PathBuf::from("/custom/settings")
        );
        assert_eq!(
            client_settings_dir_with(Some(""), Some(home.clone())).unwrap(),
            home.join(".d2r-client")
        );
        assert_eq!(
            client_settings_dir_with(None, Some(home.clone())).unwrap(),
            home.join(".d2r-client")
        );
        assert!(matches!(client_settings_dir_with(None, None), Err(Error::Unsupported(_))));
    }

    #[test]
    fn gather_support_logs_copies_only_newest_client_log_when_at_least_5kb() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        let logs = logs_dir(&data);

        let large = vec![b'a'; SMALL_CLIENT_LOG_BYTES as usize];
        write_with_mtime(&logs.join("client-20261220-100000.log"), b"older", 1_800_000_100);
        write_with_mtime(&logs.join("client-20261220-100001.log"), b"tie-a", 1_800_000_200);
        write_with_mtime(&logs.join("client-20261220-100002.log"), &large, 1_800_000_200);

        let bundle = gather_support_logs(&data, &client, at_secs(10)).unwrap();
        assert_eq!(bundle.copied_files, vec!["client-20261220-100002.log"]);
        assert_eq!(fs::read(bundle.bundle_dir.join("client-20261220-100002.log")).unwrap(), large);
        assert!(!bundle.bundle_dir.join("client-20261220-100001.log").exists());
        assert!(!bundle.bundle_dir.join("client-20261220-100000.log").exists());
    }

    #[test]
    fn gather_support_logs_copies_two_client_logs_when_newest_under_5kb() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        let logs = logs_dir(&data);

        let small = vec![b'b'; SMALL_CLIENT_LOG_BYTES as usize - 1];
        write_with_mtime(&logs.join("client-20261220-100000.log"), b"oldest", 1_800_000_100);
        write_with_mtime(&logs.join("client-20261220-100001.log"), b"second", 1_800_000_200);
        write_with_mtime(&logs.join("client-20261220-100002.log"), &small, 1_800_000_300);

        let bundle = gather_support_logs(&data, &client, at_secs(20)).unwrap();
        assert_eq!(
            bundle.copied_files,
            vec!["client-20261220-100002.log", "client-20261220-100001.log"]
        );
        assert_eq!(fs::read(bundle.bundle_dir.join("client-20261220-100002.log")).unwrap(), small);
        assert_eq!(fs::read(bundle.bundle_dir.join("client-20261220-100001.log")).unwrap(), b"second");
        assert!(!bundle.bundle_dir.join("client-20261220-100000.log").exists());
    }

    #[test]
    fn gather_support_logs_copies_launcher_perf_net_and_newest_three_crashes() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");

        write_with_mtime(&log_file(&data), b"launcher", 1_800_000_100);
        write_with_mtime(&client.join("perf-log.txt"), b"perf", 1_800_000_100);
        write_with_mtime(&client.join("perf-log.prev.txt"), b"perf-prev", 1_800_000_100);
        write_with_mtime(&client.join("net-log.txt"), b"net", 1_800_000_100);
        write_with_mtime(&client.join("net-log.prev.txt"), b"net-prev", 1_800_000_100);
        write_with_mtime(&client.join("logs/other.log"), b"ignored", 1_800_000_999);
        for i in 1..=5 {
            write_with_mtime(
                &client.join(format!("logs/crash-0{i}.log")),
                format!("crash-{i}").as_bytes(),
                1_800_000_100 + i,
            );
        }

        let bundle = gather_support_logs(&data, &client, at_secs(30)).unwrap();
        assert_eq!(
            bundle.copied_files,
            vec![
                "launcher.log",
                "perf-log.txt",
                "perf-log.prev.txt",
                "net-log.txt",
                "net-log.prev.txt",
                "crash-05.log",
                "crash-04.log",
                "crash-03.log",
            ]
        );
        assert_eq!(fs::read(bundle.bundle_dir.join("launcher.log")).unwrap(), b"launcher");
        assert_eq!(fs::read(bundle.bundle_dir.join("perf-log.txt")).unwrap(), b"perf");
        assert_eq!(fs::read(bundle.bundle_dir.join("perf-log.prev.txt")).unwrap(), b"perf-prev");
        assert_eq!(fs::read(bundle.bundle_dir.join("net-log.txt")).unwrap(), b"net");
        assert_eq!(fs::read(bundle.bundle_dir.join("net-log.prev.txt")).unwrap(), b"net-prev");
        assert_eq!(fs::read(bundle.bundle_dir.join("crash-05.log")).unwrap(), b"crash-5");
        assert_eq!(fs::read(bundle.bundle_dir.join("crash-04.log")).unwrap(), b"crash-4");
        assert_eq!(fs::read(bundle.bundle_dir.join("crash-03.log")).unwrap(), b"crash-3");
        assert!(!bundle.bundle_dir.join("crash-02.log").exists());
        assert!(!bundle.bundle_dir.join("crash-01.log").exists());
        assert!(!bundle.bundle_dir.join("other.log").exists());
    }

    #[test]
    fn gather_support_logs_succeeds_when_client_dir_and_optional_files_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let missing_client = tmp.path().join("does-not-exist");

        let bundle = gather_support_logs(&data, &missing_client, at_secs(40)).unwrap();
        assert!(bundle.bundle_dir.is_dir());
        assert!(bundle.copied_files.is_empty());
        assert_eq!(
            bundle.bundle_dir.file_name().unwrap().to_str().unwrap(),
            format!("support-{}", format_stamp(at_secs(40)))
        );
    }

    #[test]
    fn gather_support_logs_handles_same_second_collision() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        write_with_mtime(&log_file(&data), b"first", 1_800_000_100);

        let stamp = format_stamp(at_secs(50));
        let first = gather_support_logs(&data, &client, at_secs(50)).unwrap();
        write_with_mtime(&log_file(&data), b"second", 1_800_000_101);
        let second = gather_support_logs(&data, &client, at_secs(50)).unwrap();
        let third = gather_support_logs(&data, &client, at_secs(50)).unwrap();

        assert_eq!(first.bundle_dir.file_name().unwrap().to_str().unwrap(), format!("support-{stamp}"));
        assert_eq!(second.bundle_dir.file_name().unwrap().to_str().unwrap(), format!("support-{stamp}-2"));
        assert_eq!(third.bundle_dir.file_name().unwrap().to_str().unwrap(), format!("support-{stamp}-3"));
        assert_eq!(fs::read(first.bundle_dir.join("launcher.log")).unwrap(), b"first");
        assert_eq!(fs::read(second.bundle_dir.join("launcher.log")).unwrap(), b"second");
    }

    #[test]
    fn gather_support_logs_prunes_old_support_dirs_and_preserves_non_support_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        let logs = logs_dir(&data);
        fs::create_dir_all(&logs).unwrap();

        for i in 1..=6 {
            let dir = logs.join(format!("support-2026120{i}-000000"));
            fs::create_dir(&dir).unwrap();
            set_file_mtime(&dir, FileTime::from_unix_time(1_700_000_000 + i, 0)).unwrap();
        }
        let non_support_dir = logs.join("other-dir");
        fs::create_dir(&non_support_dir).unwrap();
        let support_named_file = logs.join("support-note.txt");
        fs::write(&support_named_file, b"keep").unwrap();
        let other_file = logs.join("notes.log");
        fs::write(&other_file, b"keep").unwrap();

        let bundle = gather_support_logs(&data, &client, at_secs(60)).unwrap();
        let mut remaining_support_dirs: Vec<String> = fs::read_dir(&logs)
            .unwrap()
            .filter_map(|e| {
                let e = e.unwrap();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with(SUPPORT_BUNDLE_PREFIX) && e.file_type().unwrap().is_dir() {
                    Some(name)
                } else {
                    None
                }
            })
            .collect();
        remaining_support_dirs.sort();

        assert_eq!(remaining_support_dirs.len(), SUPPORT_BUNDLES_KEPT);
        assert!(!logs.join("support-20261201-000000").exists());
        assert!(!logs.join("support-20261202-000000").exists());
        assert!(logs.join("support-20261203-000000").is_dir());
        assert!(logs.join("support-20261206-000000").is_dir());
        assert!(bundle.bundle_dir.is_dir());
        assert!(non_support_dir.is_dir());
        assert!(support_named_file.is_file());
        assert!(other_file.is_file());

        // Even when existing bundles have newer mtimes, the newly created bundle is always kept.
        for name in &remaining_support_dirs {
            set_file_mtime(logs.join(name), FileTime::from_unix_time(2_500_000_000, 0)).unwrap();
        }
        let newest_call = gather_support_logs(&data, &client, at_secs(61)).unwrap();
        assert!(newest_call.bundle_dir.is_dir());
        let support_dir_count = fs::read_dir(&logs)
            .unwrap()
            .filter(|e| {
                let e = e.as_ref().unwrap();
                e.file_name().to_string_lossy().starts_with(SUPPORT_BUNDLE_PREFIX) && e.file_type().unwrap().is_dir()
            })
            .count();
        assert_eq!(support_dir_count, SUPPORT_BUNDLES_KEPT);
    }

    #[cfg(unix)]
    #[test]
    fn gather_support_logs_skips_symlinks() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        let logs = logs_dir(&data);
        let client_logs = client.join("logs");
        fs::create_dir_all(&logs).unwrap();
        fs::create_dir_all(&client_logs).unwrap();

        let secret_file = tmp.path().join("secret.txt");
        fs::write(&secret_file, b"secret-data").unwrap();
        let secret_dir = tmp.path().join("secret-dir");
        fs::create_dir_all(&secret_dir).unwrap();
        let secret_inside = secret_dir.join("untouched.txt");
        fs::write(&secret_inside, b"keep-me").unwrap();

        symlink(&secret_file, logs.join("client-20261299-999999.log")).unwrap();
        symlink(&secret_file, log_file(&data)).unwrap();
        symlink(&secret_file, client.join("perf-log.txt")).unwrap();
        symlink(&secret_file, client.join("net-log.txt")).unwrap();
        symlink(&secret_file, client_logs.join("crash-20261299-999999.log")).unwrap();
        let support_symlink = logs.join("support-19990101-000000");
        symlink(&secret_dir, &support_symlink).unwrap();

        for i in 1..=6 {
            let dir = logs.join(format!("support-2026120{i}-000000"));
            fs::create_dir(&dir).unwrap();
            set_file_mtime(&dir, FileTime::from_unix_time(1_700_000_000 + i, 0)).unwrap();
        }

        let bundle = gather_support_logs(&data, &client, at_secs(70)).unwrap();
        assert!(bundle.copied_files.is_empty());
        assert!(fs::symlink_metadata(&support_symlink).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(&secret_inside).unwrap(), b"keep-me");

        // A symlinked <client_dir>/logs directory is also skipped safely.
        let client_symlinked = tmp.path().join("client-symlinked-logs");
        fs::create_dir_all(&client_symlinked).unwrap();
        let target_logs = tmp.path().join("target-logs");
        write_with_mtime(&target_logs.join("crash-01.log"), b"nope", 1_800_000_100);
        symlink(&target_logs, client_symlinked.join("logs")).unwrap();
        let bundle2 = gather_support_logs(&data, &client_symlinked, at_secs(71)).unwrap();
        assert!(bundle2.copied_files.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn gather_support_logs_rejects_symlinked_data_logs_and_skips_symlinked_client_dir() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        let external_logs = tmp.path().join("external-logs");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&external_logs).unwrap();
        for i in 1..=6 {
            let dir = external_logs.join(format!("support-2026120{i}-000000"));
            fs::create_dir(&dir).unwrap();
            set_file_mtime(&dir, FileTime::from_unix_time(1_700_000_000 + i, 0)).unwrap();
        }
        symlink(&external_logs, logs_dir(&data)).unwrap();

        let err = gather_support_logs(&data, &client, at_secs(80)).unwrap_err();
        assert!(matches!(err, Error::Refused(_)));
        let external_count = fs::read_dir(&external_logs).unwrap().count();
        assert_eq!(external_count, 6);
        assert!(external_logs.join("support-20261201-000000").is_dir());

        // A symlinked <client_dir> is skipped safely without copying anything from its target.
        let data2 = tmp.path().join("data2");
        let real_client = tmp.path().join("real-client");
        write_with_mtime(&real_client.join("perf-log.txt"), b"secret-perf", 1_800_000_100);
        write_with_mtime(&real_client.join("logs/crash-01.log"), b"secret-crash", 1_800_000_100);
        let client_link = tmp.path().join("client-link");
        symlink(&real_client, &client_link).unwrap();

        let bundle = gather_support_logs(&data2, &client_link, at_secs(81)).unwrap();
        assert!(bundle.copied_files.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn gather_support_logs_skips_fifo_without_blocking() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        fs::create_dir_all(&client).unwrap();
        let fifo_path = client.join("perf-log.txt");
        let c_path = CString::new(fifo_path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_path` is a valid NUL-terminated path for creating a temporary test FIFO.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o644) }, 0);

        let bundle = gather_support_logs(&data, &client, at_secs(85)).unwrap();
        assert!(bundle.copied_files.is_empty());
        assert!(!bundle.bundle_dir.join("perf-log.txt").exists());
    }

    #[test]
    fn gather_support_logs_rejects_ads_and_control_filenames() {
        assert!(!is_safe_file_name("crash-a:stream.log"));
        assert!(!is_safe_file_name("client-a:stream.log"));
        assert!(!is_safe_file_name("crash-\0bad.log"));
        assert!(!is_safe_file_name("crash-\nbad.log"));
        assert!(!is_safe_file_name("../escape.log"));
        assert!(!is_safe_file_name("sub/file.log"));
        assert!(!is_safe_file_name("sub\\file.log"));
        assert!(is_safe_file_name("crash-20261222-120000.log"));

        #[cfg(unix)]
        {
            let tmp = tempfile::tempdir().unwrap();
            let data = tmp.path().join("data");
            let client = tmp.path().join("client");
            write_with_mtime(&client.join("logs/crash-a:stream.log"), b"ads", 1_800_000_999);
            write_with_mtime(&client.join("logs/crash-20261222-120000.log"), b"ok", 1_800_000_100);

            let bundle = gather_support_logs(&data, &client, at_secs(90)).unwrap();
            assert_eq!(bundle.copied_files, vec!["crash-20261222-120000.log"]);
            assert!(!bundle.bundle_dir.join("crash-a:stream.log").exists());
        }
    }

    #[test]
    fn gather_support_logs_same_mtime_tie_breaker_orders_numeric_suffixes() {
        let same_mtime = 1_800_000_500;

        // Client logs (< 5 KB): -10 and -9 beat -2 and unsuffixed at the same mtime.
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        let logs = logs_dir(&data);
        for name in [
            "client-20261222-120000.log",
            "client-20261222-120000-2.log",
            "client-20261222-120000-9.log",
            "client-20261222-120000-10.log",
        ] {
            write_with_mtime(&logs.join(name), name.as_bytes(), same_mtime);
        }
        for name in [
            "crash-20261222-120000.log",
            "crash-20261222-120000-2.log",
            "crash-20261222-120000-9.log",
            "crash-20261222-120000-10.log",
        ] {
            write_with_mtime(&client.join("logs").join(name), name.as_bytes(), same_mtime);
        }

        let bundle = gather_support_logs(&data, &client, at_secs(100)).unwrap();
        assert_eq!(
            bundle.copied_files,
            vec![
                "client-20261222-120000-10.log",
                "client-20261222-120000-9.log",
                "crash-20261222-120000-10.log",
                "crash-20261222-120000-9.log",
                "crash-20261222-120000-2.log",
            ]
        );

        // Client logs (>= 5 KB): -2 beats unsuffixed at the same mtime.
        let data2 = tmp.path().join("data2");
        let logs2 = logs_dir(&data2);
        let large = vec![b'z'; SMALL_CLIENT_LOG_BYTES as usize];
        write_with_mtime(&logs2.join("client-20261222-120000.log"), &large, same_mtime);
        write_with_mtime(&logs2.join("client-20261222-120000-2.log"), &large, same_mtime);
        let bundle2 = gather_support_logs(&data2, &tmp.path().join("missing"), at_secs(101)).unwrap();
        assert_eq!(bundle2.copied_files, vec!["client-20261222-120000-2.log"]);

        // Support bundles: -10, -9, -8, -3 beat -2 and unsuffixed at the same mtime.
        let data3 = tmp.path().join("data3");
        let logs3 = logs_dir(&data3);
        fs::create_dir_all(&logs3).unwrap();
        for name in [
            "support-20261222-120000",
            "support-20261222-120000-2",
            "support-20261222-120000-3",
            "support-20261222-120000-8",
            "support-20261222-120000-9",
            "support-20261222-120000-10",
        ] {
            let dir = logs3.join(name);
            fs::create_dir(&dir).unwrap();
            set_file_mtime(&dir, FileTime::from_unix_time(same_mtime, 0)).unwrap();
        }
        let bundle3 = gather_support_logs(&data3, &tmp.path().join("missing"), at_secs(102)).unwrap();
        assert!(bundle3.bundle_dir.is_dir());
        assert!(logs3.join("support-20261222-120000-10").is_dir());
        assert!(logs3.join("support-20261222-120000-9").is_dir());
        assert!(logs3.join("support-20261222-120000-8").is_dir());
        assert!(logs3.join("support-20261222-120000-3").is_dir());
        assert!(!logs3.join("support-20261222-120000-2").exists());
        assert!(!logs3.join("support-20261222-120000").exists());
    }
}
