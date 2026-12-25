//! Data folder and install folder resolution, the single-instance lock, logs and cleanup (spec 7).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::brand::Brand;
use crate::confine::{self, Dir};
use crate::error::{Error, Result};
use crate::report::Run;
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

pub const NODE_DIR: &str = "node";

const CLIENT_SETTINGS_DOT_DIR: &str = ".d2r-client";
const SMALL_CLIENT_LOG_BYTES: u64 = 5 * 1024;
const CRASH_LOGS_GATHERED: usize = 3;
/// File times are coarser than the clock on some systems.
const RUN_START_SLACK: Duration = Duration::from_secs(2);
/// A later run writes its own logs under the same names.
const RUN_END_SLACK: Duration = Duration::from_secs(10);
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

/// A log that may go into a report: a known name, opened without following links.
#[derive(Debug)]
pub struct LogSource {
    pub name: String,
    pub file: File,
    pub len: u64,
}

/// The logs of `run`, or the newest ones without a run; the most important first.
pub fn report_logs(data_dir: &Path, client_dirs: &[PathBuf], run: Option<&Run>) -> Result<Vec<LogSource>> {
    let data_root = Dir::open_root(data_dir)?;
    let logs = data_root.ensure("logs")?;
    let time = run.map(|r| (r.started - RUN_START_SLACK, r.exit.map(|e| r.started + e.after + RUN_END_SLACK)));
    let mut client_roots = Vec::new();
    for dir in client_dirs {
        client_roots.extend(open_client_dir(dir)?);
    }

    let mut found: Vec<LogSource> = Vec::new();
    let mut add = |dir: &Dir, name: &str, time: Option<(SystemTime, Option<SystemTime>)>| -> Result<()> {
        let Some(file) = open_confined_regular_read(dir, name)? else { return Ok(()) };
        let meta = file.metadata()?;
        let in_run = time.is_none_or(|(from, to)| meta.modified().is_ok_and(|at| at >= from && to.is_none_or(|to| at <= to)));
        if in_run && !found.iter().any(|f| f.name == name) {
            found.push(LogSource { name: name.to_string(), file, len: meta.len() });
        }
        Ok(())
    };

    for root in &client_roots {
        if let Some(dir) = descend_optional_dir(root, "logs")? {
            let crash_logs = list_matching_regular_files(&dir, "crash-", ".log")?;
            let take = if run.is_some() { crash_logs.len() } else { CRASH_LOGS_GATHERED };
            for entry in crash_logs.into_iter().take(take) {
                add(&dir, &entry.name, time)?;
            }
        }
    }
    match run.and_then(|r| r.log.file_name()).and_then(|n| n.to_str()) {
        Some(name) => add(&logs, name, None)?,
        None => {
            let client_logs = list_matching_regular_files(&logs, "client-", ".log")?;
            let take = if client_logs.first().is_some_and(|newest| newest.len < SMALL_CLIENT_LOG_BYTES) { 2 } else { 1 };
            for entry in client_logs.into_iter().take(take) {
                add(&logs, &entry.name, None)?;
            }
        }
    }
    add(&data_root, "launcher.log", None)?;
    for name in ["perf-log.txt", "net-log.txt", "perf-log.prev.txt", "net-log.prev.txt"] {
        for root in &client_roots {
            add(root, name, time)?;
        }
    }
    Ok(found)
}

/// Whether the client wrote a crash or hang report since `started`.
pub fn has_crash_report_since(client_dirs: &[PathBuf], started: SystemTime) -> bool {
    let newest = |dir: &PathBuf| -> Result<Option<SystemTime>> {
        let Some(root) = open_client_dir(dir)? else { return Ok(None) };
        let Some(logs) = descend_optional_dir(&root, "logs")? else { return Ok(None) };
        Ok(list_matching_regular_files(&logs, "crash-", ".log")?.first().map(|entry| entry.mtime))
    };
    client_dirs.iter().any(|dir| newest(dir).ok().flatten().is_some_and(|at| at >= started - RUN_START_SLACK))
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

/// Keeps the newest `keep` reports `<base>-<stamp>.zip`, `keep_name` among them; other files are never touched.
pub fn prune_reports(logs: &Dir, base: &str, keep_name: &str, keep: usize) {
    let prefix = format!("{base}-");
    let Ok(reports) = list_matching_regular_files(logs, &prefix, ".zip") else { return };
    let old = reports.into_iter().filter(|r| r.name != keep_name && !r.sort_key.0.is_empty());
    for report in old.skip(keep.saturating_sub(1)) {
        // Best effort: a report that is open somewhere must not fail the new one.
        let _ = logs.remove_file(&report.name);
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

    fn gathered(data: &Path, client: &Path) -> Vec<LogSource> {
        report_logs(data, &[client.to_path_buf()], None).unwrap()
    }

    fn names(logs: &[LogSource]) -> Vec<&str> {
        logs.iter().map(|l| l.name.as_str()).collect()
    }

    fn content(logs: &[LogSource], name: &str) -> Vec<u8> {
        use std::io::Read;
        let mut bytes = Vec::new();
        let log = logs.iter().find(|l| l.name == name).unwrap();
        (&log.file).read_to_end(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn report_logs_copies_only_newest_client_log_when_at_least_5kb() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        let logs = logs_dir(&data);

        let large = vec![b'a'; SMALL_CLIENT_LOG_BYTES as usize];
        write_with_mtime(&logs.join("client-20261220-100000.log"), b"older", 1_800_000_100);
        write_with_mtime(&logs.join("client-20261220-100001.log"), b"tie-a", 1_800_000_200);
        write_with_mtime(&logs.join("client-20261220-100002.log"), &large, 1_800_000_200);

        let logs_found = gathered(&data, &client);
        assert_eq!(names(&logs_found), ["client-20261220-100002.log"]);
        assert_eq!(content(&logs_found, "client-20261220-100002.log"), large);
    }

    #[test]
    fn report_logs_copies_two_client_logs_when_newest_under_5kb() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let client = tmp.path().join("client");
        let logs = logs_dir(&data);

        let small = vec![b'b'; SMALL_CLIENT_LOG_BYTES as usize - 1];
        write_with_mtime(&logs.join("client-20261220-100000.log"), b"oldest", 1_800_000_100);
        write_with_mtime(&logs.join("client-20261220-100001.log"), b"second", 1_800_000_200);
        write_with_mtime(&logs.join("client-20261220-100002.log"), &small, 1_800_000_300);

        let logs_found = gathered(&data, &client);
        assert_eq!(names(&logs_found), ["client-20261220-100002.log", "client-20261220-100001.log"]);
        assert_eq!(content(&logs_found, "client-20261220-100002.log"), small);
        assert_eq!(content(&logs_found, "client-20261220-100001.log"), b"second");
    }

    #[test]
    fn report_logs_rejects_ads_and_control_filenames() {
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

            let logs_found = gathered(&data, &client);
            assert_eq!(names(&logs_found), ["crash-20261222-120000.log"]);
        }
    }

    #[test]
    fn report_logs_take_known_names_only_and_the_newest_three_crashes() {
        let tmp = tempfile::tempdir().unwrap();
        let (data, client) = (tmp.path().join("data"), tmp.path().join("client"));
        write_with_mtime(&log_file(&data), b"launcher", 1_800_000_100);
        write_with_mtime(&data.join("launcher.json"), b"settings", 1_800_000_100);
        for name in ["perf-log.txt", "perf-log.prev.txt", "net-log.txt", "net-log.prev.txt", "options.json", "cookie.bin"] {
            write_with_mtime(&client.join(name), name.as_bytes(), 1_800_000_100);
        }
        write_with_mtime(&client.join("logs/other.log"), b"ignored", 1_800_000_999);
        for i in 1..=5 {
            write_with_mtime(&client.join(format!("logs/crash-0{i}.log")), b"crash", 1_800_000_100 + i);
        }
        let logs = gathered(&data, &client);
        assert_eq!(
            names(&logs),
            [
                "crash-05.log", "crash-04.log", "crash-03.log", "launcher.log", "perf-log.txt", "net-log.txt",
                "perf-log.prev.txt", "net-log.prev.txt",
            ]
        );
        assert_eq!(content(&logs, "perf-log.prev.txt"), b"perf-log.prev.txt");
        assert!(has_crash_report_since(&[client.clone()], at_secs(106)));
        assert!(!has_crash_report_since(&[client], at_secs(108)));
        assert!(gathered(&tmp.path().join("new"), &tmp.path().join("missing")).is_empty());
        assert!(!has_crash_report_since(&[tmp.path().join("missing")], at_secs(0)));
    }

    #[test]
    fn report_logs_of_one_second_are_ordered_by_their_number() {
        let tmp = tempfile::tempdir().unwrap();
        let (data, client) = (tmp.path().join("data"), tmp.path().join("client"));
        for suffix in ["", "-2", "-9", "-10"] {
            write_with_mtime(&logs_dir(&data).join(format!("client-20261222-120000{suffix}.log")), b"x", 1_800_000_500);
            write_with_mtime(&client.join(format!("logs/crash-20261222-120000{suffix}.log")), b"x", 1_800_000_500);
        }
        assert_eq!(
            names(&gathered(&data, &client)),
            [
                "crash-20261222-120000-10.log", "crash-20261222-120000-9.log", "crash-20261222-120000-2.log",
                "client-20261222-120000-10.log", "client-20261222-120000-9.log",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn report_logs_never_follow_links_or_wait_for_a_pipe() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let (data, client) = (tmp.path().join("data"), tmp.path().join("client"));
        let secret = tmp.path().join("secret.txt");
        fs::write(&secret, b"secret-data").unwrap();
        fs::create_dir_all(logs_dir(&data)).unwrap();
        fs::create_dir_all(client.join("logs")).unwrap();
        symlink(&secret, logs_dir(&data).join("client-20261299-999999.log")).unwrap();
        symlink(&secret, log_file(&data)).unwrap();
        symlink(&secret, client.join("perf-log.txt")).unwrap();
        symlink(&secret, client.join("logs/crash-20261299-999999.log")).unwrap();
        let fifo = std::ffi::CString::new(client.join("net-log.txt").to_str().unwrap()).unwrap();
        // SAFETY: `fifo` is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        assert!(gathered(&data, &client).is_empty());
        assert!(!has_crash_report_since(&[client], at_secs(0) - Duration::from_secs(900_000_000)));

        let real = tmp.path().join("real");
        write_with_mtime(&real.join("logs/crash-01.log"), b"nope", 1_800_000_100);
        write_with_mtime(&real.join("perf-log.txt"), b"nope", 1_800_000_100);
        let linked_logs = tmp.path().join("linked-logs");
        fs::create_dir_all(&linked_logs).unwrap();
        symlink(real.join("logs"), linked_logs.join("logs")).unwrap();
        assert!(gathered(&data, &linked_logs).is_empty());
        let linked_client = tmp.path().join("linked-client");
        symlink(&real, &linked_client).unwrap();
        assert!(gathered(&data, &linked_client).is_empty());

        let other = tmp.path().join("other");
        fs::create_dir_all(&other).unwrap();
        symlink(real.join("logs"), logs_dir(&other)).unwrap();
        assert!(matches!(report_logs(&other, &[client_dir(&tmp)], None), Err(Error::Refused(_))));
    }

    #[cfg(unix)]
    fn client_dir(tmp: &tempfile::TempDir) -> PathBuf {
        tmp.path().join("client")
    }
}
