//! Launcher self-update with `.download` / `.old` swap (spec 8.3).

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;

use semver::Version;

use crate::confine::Dir;
use crate::download::{fetch_verified, sha256_file, Ctx, Sleeper, ThreadSleeper, Tracker};
use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::http::{join_url, Http, Part};
use crate::types::{LauncherEntry, SelfUpdateReport};

const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// True only when the entry is newer than `current_version` and its sha256 differs from `current_exe_sha256`.
pub fn needs_update(entry: &LauncherEntry, current_version: &str, current_exe_sha256: &str) -> Result<bool> {
    let newer = parse_version(&entry.version)? > parse_version(current_version)?;
    Ok(newer && !entry.sha256.eq_ignore_ascii_case(current_exe_sha256))
}

/// Download beside `exe`, verify, rename the running file to `<exe>.old`, move the new one in; rolls back on failure.
pub fn self_update(
    http: &Http,
    site_root: &str,
    entry: &LauncherEntry,
    exe: &Path,
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<SelfUpdateReport> {
    self_update_with(http, site_root, entry, exe, sink, cancel, &ThreadSleeper)
}

/// `self_update` with an injectable retry sleeper.
pub fn self_update_with(
    http: &Http,
    site_root: &str,
    entry: &LauncherEntry,
    exe: &Path,
    sink: &dyn Sink,
    cancel: &Cancel,
    sleeper: &dyn Sleeper,
) -> Result<SelfUpdateReport> {
    let interrupted = || cancel.is_cancelled();
    let current_sha = sha256_file(exe, &interrupted)?;
    let mut report = SelfUpdateReport {
        current: CURRENT_VERSION.to_string(),
        latest: Some(entry.version.clone()),
        updated: false,
        restart_required: false,
        message: "the launcher is up to date".to_string(),
    };
    if !needs_update(entry, CURRENT_VERSION, &current_sha)? {
        return Ok(report);
    }
    if entry.path.is_empty() || entry.path.contains('\\') || entry.path.split('/').any(|s| s == "..") {
        return Err(Error::UnsafePath(format!("launcher path '{}'", entry.path)));
    }
    let sha = entry.sha256.to_ascii_lowercase();
    let staged = sibling(exe, ".download");
    sink.emit(Event::Stage(format!("Downloading launcher {}", entry.version)));
    let done = AtomicU64::new(0);
    let mut tracker = Tracker::new(&done, entry.size, sink, "launcher");
    let ctx = Ctx { http, sink, sleeper, interrupted: &interrupted };
    let Some((folder, staged_name)) = staged.parent().zip(staged.file_name().and_then(|n| n.to_str())) else {
        return Err(Error::UnsafePath(staged.display().to_string()));
    };
    let folder = Dir::open_root(folder)?;
    fetch_verified(
        &ctx,
        &join_url(site_root, &entry.path),
        Part { dir: &folder, name: staged_name },
        entry.size,
        &sha,
        &mut tracker,
    )?;
    fs::set_permissions(&staged, fs::metadata(exe)?.permissions())?;
    swap_binary(exe, &staged)?;
    report.updated = true;
    report.restart_required = true;
    report.message = format!("updated {CURRENT_VERSION} to {}; restart to use it", entry.version);
    sink.emit(Event::Log(report.message.clone()));
    Ok(report)
}

/// Rename `exe` to `<exe>.old` and `new` to `exe`; puts `exe` back when the second step fails.
pub fn swap_binary(exe: &Path, new: &Path) -> Result<()> {
    swap_binary_with(exe, new, &|from, to| fs::rename(from, to))
}

/// `swap_binary` with an injectable rename, to exercise the rollback.
pub fn swap_binary_with(exe: &Path, new: &Path, rename: &dyn Fn(&Path, &Path) -> io::Result<()>) -> Result<()> {
    let old = sibling(exe, ".old");
    match fs::remove_file(&old) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    rename(exe, &old)?;
    if let Err(error) = rename(new, exe) {
        return match rename(&old, exe) {
            Ok(()) => Err(error.into()),
            Err(restore) => Err(Error::Io(io::Error::other(format!(
                "could not move the new launcher in ({error}) and could not restore {} ({restore})",
                old.display()
            )))),
        };
    }
    Ok(())
}

/// Remove `<exe>.old` left by a previous update; best effort.
pub fn cleanup_old(exe: &Path) {
    let _ = fs::remove_file(sibling(exe, ".old"));
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = exe.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    exe.with_file_name(name)
}

/// True when `text` is a valid launcher SemVer version (optional leading `v`/`V`, no surrounding whitespace).
pub fn is_valid_launcher_version(text: &str) -> bool {
    text == text.trim() && parse_version(text).is_ok()
}

fn parse_version(text: &str) -> Result<Version> {
    Version::parse(text.trim().trim_start_matches(['v', 'V']))
        .map_err(|e| Error::Manifest(format!("invalid launcher version '{text}': {e}")))
}
