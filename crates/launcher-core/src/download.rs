//! Object and archive downloads with resume, retry and verification (spec 8.3).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::http::{is_retryable, join_url, Http};
use crate::types::{ArchiveInfo, ManifestFile};

pub const MAX_ATTEMPTS: u32 = 5;
/// Pause before attempt 2, 3, 4 and 5.
pub const BACKOFF_SECS: [u64; 4] = [2, 4, 8, 16];
pub const MAX_WORKERS: usize = 8;

const PROGRESS_STEP: u64 = 256 * 1024;
const SLEEP_SLICE: Duration = Duration::from_millis(50);

/// Waits between retries; tests inject a recorder so no real time passes.
pub trait Sleeper: Send + Sync {
    /// Returns early when `interrupted` turns true.
    fn sleep(&self, duration: Duration, interrupted: &dyn Fn() -> bool);
}

pub struct ThreadSleeper;

impl Sleeper for ThreadSleeper {
    fn sleep(&self, duration: Duration, interrupted: &dyn Fn() -> bool) {
        let deadline = Instant::now() + duration;
        while !interrupted() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            thread::sleep(left.min(SLEEP_SLICE));
        }
    }
}

/// Fetch every file as `<site_root><objects_base><sha[0:2]>/<sha>` into `dest/<sha[0:2]>/<sha>`; returns bytes downloaded.
pub fn download_objects(
    http: &Http,
    site_root: &str,
    objects_base: &str,
    files: &[ManifestFile],
    dest: &Path,
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<u64> {
    download_objects_with(http, site_root, objects_base, files, dest, sink, cancel, &ThreadSleeper)
}

/// `download_objects` with an injectable retry sleeper; identical hashes are fetched once by up to `MAX_WORKERS` threads.
#[allow(clippy::too_many_arguments)]
pub fn download_objects_with(
    http: &Http,
    site_root: &str,
    objects_base: &str,
    files: &[ManifestFile],
    dest: &Path,
    sink: &dyn Sink,
    cancel: &Cancel,
    sleeper: &dyn Sleeper,
) -> Result<u64> {
    let mut unique: BTreeMap<String, u64> = BTreeMap::new();
    for file in files {
        let sha = checked_sha(&file.sha256, &file.path)?;
        if let Some(previous) = unique.insert(sha, file.size) {
            if previous != file.size {
                return Err(Error::Manifest(format!("'{}' lists two sizes for one hash", file.path)));
            }
        }
    }
    let jobs: Vec<(String, u64)> = unique.into_iter().collect();
    let total: u64 = jobs.iter().map(|(_, size)| size).sum();
    let base = if objects_base.is_empty() || objects_base.ends_with('/') {
        objects_base.to_string()
    } else {
        format!("{objects_base}/")
    };
    sink.emit(Event::Stage(format!("Downloading {} objects", jobs.len())));

    let next = AtomicUsize::new(0);
    let abort = AtomicBool::new(false);
    let done = AtomicU64::new(0);
    let downloaded = AtomicU64::new(0);
    let failure: Mutex<Option<Error>> = Mutex::new(None);
    let interrupted = || cancel.is_cancelled() || abort.load(Ordering::SeqCst);
    let workers = jobs.len().clamp(1, MAX_WORKERS);

    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::SeqCst);
                let Some((sha, size)) = jobs.get(index) else { break };
                if interrupted() {
                    break;
                }
                let url = join_url(site_root, &format!("{base}{}/{sha}", &sha[..2]));
                let final_path = dest.join(&sha[..2]).join(sha);
                let ctx = Ctx { http, sink, sleeper, interrupted: &interrupted };
                let mut tracker = Tracker::new(&done, total, sink, "objects");
                match fetch_object(&ctx, &url, &final_path, *size, sha, &mut tracker) {
                    Ok(transferred) => {
                        downloaded.fetch_add(transferred, Ordering::SeqCst);
                    }
                    Err(error) => {
                        let mut slot = failure.lock().unwrap_or_else(|p| p.into_inner());
                        if slot.is_none()
                            || (!matches!(error, Error::Cancelled) && matches!(*slot, Some(Error::Cancelled)))
                        {
                            *slot = Some(error);
                        }
                        abort.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            });
        }
    });

    if let Some(error) = failure.into_inner().unwrap_or_else(|p| p.into_inner()) {
        return Err(error);
    }
    cancel.check()?;
    Ok(downloaded.load(Ordering::SeqCst))
}

/// Fetch the release archive into `dest_dir`; returns its path.
pub fn download_archive(
    http: &Http,
    site_root: &str,
    archive: &ArchiveInfo,
    dest_dir: &Path,
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<PathBuf> {
    download_archive_with(http, site_root, archive, dest_dir, sink, cancel, &ThreadSleeper)
}

/// `download_archive` with an injectable retry sleeper; the archive resumes from `<name>.part`.
pub fn download_archive_with(
    http: &Http,
    site_root: &str,
    archive: &ArchiveInfo,
    dest_dir: &Path,
    sink: &dyn Sink,
    cancel: &Cancel,
    sleeper: &dyn Sleeper,
) -> Result<PathBuf> {
    if archive.name.is_empty() || archive.name == ".." || archive.name.contains(['/', '\\', '\0']) {
        return Err(Error::UnsafePath(format!("archive name '{}'", archive.name)));
    }
    let sha = checked_sha(&archive.sha256, &archive.name)?;
    fs::create_dir_all(dest_dir)?;
    let final_path = dest_dir.join(&archive.name);
    let interrupted = || cancel.is_cancelled();
    let ctx = Ctx { http, sink, sleeper, interrupted: &interrupted };
    let done = AtomicU64::new(0);
    let mut tracker = Tracker::new(&done, archive.size, sink, "archive");
    sink.emit(Event::Stage(format!("Downloading {}", archive.name)));
    if verified(&final_path, archive.size, &sha, &interrupted)? {
        tracker.set(archive.size);
        return Ok(final_path);
    }
    let url = join_url(site_root, &archive.path);
    let part = part_path(&final_path);
    fetch_verified(&ctx, &url, &part, archive.size, &sha, &mut tracker)?;
    fs::rename(&part, &final_path)?;
    Ok(final_path)
}

/// Streaming sha256 of a file; `interrupted` is probed between chunks.
pub(crate) fn sha256_file(path: &Path, interrupted: &dyn Fn() -> bool) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if interrupted() {
            return Err(Error::Cancelled);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hex::encode(hasher.finalize()));
        }
        hasher.update(&buf[..n]);
    }
}

/// Download `url` into `file` (resuming a partial one), retrying transient failures, until it has `size` bytes of `sha256`.
///
/// Returns the bytes received over the transport; the verified file stays at `file`.
pub(crate) fn fetch_verified(
    ctx: &Ctx<'_>,
    url: &str,
    file: &Path,
    size: u64,
    sha256: &str,
    tracker: &mut Tracker<'_>,
) -> Result<u64> {
    let mut received = 0;
    for attempt in 1..=MAX_ATTEMPTS {
        if (ctx.interrupted)() {
            return Err(Error::Cancelled);
        }
        match attempt_once(ctx, url, file, size, sha256, tracker, &mut received) {
            Ok(()) => return Ok(received),
            Err(error) if attempt < MAX_ATTEMPTS && is_retryable(&error) => {
                let pause = BACKOFF_SECS[(attempt - 1) as usize];
                ctx.sink.emit(Event::Warning(format!("{error}; retrying in {pause}s ({attempt}/{MAX_ATTEMPTS})")));
                ctx.sleeper.sleep(Duration::from_secs(pause), ctx.interrupted);
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("the last attempt returns");
}

pub(crate) struct Ctx<'a> {
    pub http: &'a Http,
    pub sink: &'a dyn Sink,
    pub sleeper: &'a dyn Sleeper,
    pub interrupted: &'a (dyn Fn() -> bool + Sync),
}

/// Keeps a shared byte counter in step with one file's size and throttles progress events.
pub(crate) struct Tracker<'a> {
    done: &'a AtomicU64,
    total: u64,
    sink: &'a dyn Sink,
    label: &'static str,
    last: u64,
    last_emit: u64,
}

impl<'a> Tracker<'a> {
    pub fn new(done: &'a AtomicU64, total: u64, sink: &'a dyn Sink, label: &'static str) -> Self {
        Tracker { done, total, sink, label, last: 0, last_emit: 0 }
    }

    pub fn set(&mut self, position: u64) {
        let now = if position >= self.last {
            self.done.fetch_add(position - self.last, Ordering::SeqCst) + (position - self.last)
        } else {
            self.done.fetch_sub(self.last - position, Ordering::SeqCst) - (self.last - position)
        };
        self.last = position;
        if position.abs_diff(self.last_emit) >= PROGRESS_STEP || now >= self.total {
            self.last_emit = position;
            self.sink.emit(Event::Progress { done: now, total: self.total, label: self.label.to_string() });
        }
    }
}

fn attempt_once(
    ctx: &Ctx<'_>,
    url: &str,
    file: &Path,
    size: u64,
    sha256: &str,
    tracker: &mut Tracker<'_>,
    received: &mut u64,
) -> Result<()> {
    let mut length = file_len(file)?;
    if length.is_some_and(|len| len > size) {
        remove_if_present(file)?;
        length = None;
    }
    tracker.set(length.unwrap_or(0));
    if length.is_none_or(|len| len < size) {
        let mut last = length.unwrap_or(0);
        ctx.http.get_to_file_with(url, file, ctx.interrupted, &mut |position| {
            if position > last {
                *received += position - last;
            }
            last = position;
            tracker.set(position);
        })?;
    }
    let actual = file_len(file)?.unwrap_or(0);
    if actual != size {
        if actual > size {
            remove_if_present(file)?;
        }
        return Err(Error::SizeMismatch { path: url.to_string(), expected: size, actual });
    }
    tracker.set(actual);
    let hash = sha256_file(file, ctx.interrupted)?;
    if hash != sha256 {
        remove_if_present(file)?;
        tracker.set(0);
        return Err(Error::HashMismatch { path: url.to_string(), expected: sha256.to_string(), actual: hash });
    }
    Ok(())
}

fn fetch_object(
    ctx: &Ctx<'_>,
    url: &str,
    final_path: &Path,
    size: u64,
    sha: &str,
    tracker: &mut Tracker<'_>,
) -> Result<u64> {
    if let Some(dir) = final_path.parent() {
        fs::create_dir_all(dir)?;
    }
    if verified(final_path, size, sha, ctx.interrupted)? {
        tracker.set(size);
        return Ok(0);
    }
    let part = part_path(final_path);
    let received = fetch_verified(ctx, url, &part, size, sha, tracker)?;
    fs::rename(&part, final_path)?;
    Ok(received)
}

/// True when `path` is a file of exactly `size` bytes and `sha256`; a wrong file is removed.
fn verified(path: &Path, size: u64, sha256: &str, interrupted: &dyn Fn() -> bool) -> Result<bool> {
    match file_len(path)? {
        None => Ok(false),
        Some(len) if len == size && sha256_file(path, interrupted)? == sha256 => Ok(true),
        Some(_) => {
            remove_if_present(path)?;
            Ok(false)
        }
    }
}

fn part_path(final_path: &Path) -> PathBuf {
    let mut name = final_path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    final_path.with_file_name(name)
}

fn file_len(path: &Path) -> Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(meta.len())),
        Ok(_) => Err(Error::Io(io::Error::other(format!("{} is not a file", path.display())))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Lowercase 64-hex hash; object paths are built from it, so nothing else is accepted.
fn checked_sha(sha: &str, what: &str) -> Result<String> {
    let lower = sha.to_ascii_lowercase();
    if lower.len() == 64 && lower.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(lower)
    } else {
        Err(Error::Manifest(format!("'{what}' has an invalid sha256 '{sha}'")))
    }
}
