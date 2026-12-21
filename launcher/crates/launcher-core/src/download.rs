//! Object and archive downloads with resume, retry and verification (spec 8.3).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::confine::Dir;
use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::http::{is_retryable, join_url, Http, Part};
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
    dest: &Dir,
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
    dest: &Dir,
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
                let ctx = Ctx { http, sink, sleeper, interrupted: &interrupted };
                let mut tracker = Tracker::new(&done, total, sink, "objects");
                let fetched = dest
                    .ensure(&sha[..2])
                    .and_then(|dir| fetch_object(&ctx, &url, &dir, sha, *size, &mut tracker));
                match fetched {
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
    dest_dir: &Dir,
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
    dest_dir: &Dir,
    sink: &dyn Sink,
    cancel: &Cancel,
    sleeper: &dyn Sleeper,
) -> Result<PathBuf> {
    if archive.name.is_empty() || archive.name == ".." || archive.name.contains(['/', '\\', '\0']) {
        return Err(Error::UnsafePath(format!("archive name '{}'", archive.name)));
    }
    let sha = checked_sha(&archive.sha256, &archive.name)?;
    let interrupted = || cancel.is_cancelled();
    let ctx = Ctx { http, sink, sleeper, interrupted: &interrupted };
    let done = AtomicU64::new(0);
    let mut tracker = Tracker::new(&done, archive.size, sink, "archive");
    sink.emit(Event::Stage(format!("Downloading {}", archive.name)));
    let final_path = dest_dir.path().join(&archive.name);
    if verified(dest_dir, &archive.name, archive.size, &sha, &interrupted)? {
        tracker.set(archive.size);
        return Ok(final_path);
    }
    let url = join_url(site_root, &archive.path);
    let part = part_name(&archive.name);
    fetch_verified(&ctx, &url, Part { dir: dest_dir, name: &part }, archive.size, &sha, &mut tracker)?;
    dest_dir.rename_entry(&part, &archive.name)?;
    Ok(final_path)
}

/// Streaming sha256 of a file; `interrupted` is probed between chunks.
pub(crate) fn sha256_file(path: &Path, interrupted: &dyn Fn() -> bool) -> Result<String> {
    sha256_reader(File::open(path)?, interrupted)
}

fn sha256_reader(mut file: File, interrupted: &dyn Fn() -> bool) -> Result<String> {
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
    file: Part<'_>,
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
    file: Part<'_>,
    size: u64,
    sha256: &str,
    tracker: &mut Tracker<'_>,
    received: &mut u64,
) -> Result<()> {
    let mut length = file.dir.file_len(file.name)?;
    if length.is_some_and(|len| len > size) {
        file.dir.remove_file(file.name)?;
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
    let actual = file.dir.file_len(file.name)?.unwrap_or(0);
    if actual != size {
        if actual > size {
            file.dir.remove_file(file.name)?;
        }
        return Err(Error::SizeMismatch { path: url.to_string(), expected: size, actual });
    }
    tracker.set(actual);
    let hash = sha256_reader(file.dir.open_read(file.name)?, ctx.interrupted)?;
    if hash != sha256 {
        file.dir.remove_file(file.name)?;
        tracker.set(0);
        return Err(Error::HashMismatch { path: url.to_string(), expected: sha256.to_string(), actual: hash });
    }
    Ok(())
}

fn fetch_object(
    ctx: &Ctx<'_>,
    url: &str,
    dir: &Dir,
    name: &str,
    size: u64,
    tracker: &mut Tracker<'_>,
) -> Result<u64> {
    if verified(dir, name, size, name, ctx.interrupted)? {
        tracker.set(size);
        return Ok(0);
    }
    let part = part_name(name);
    let received = fetch_verified(ctx, url, Part { dir, name: &part }, size, name, tracker)?;
    dir.rename_entry(&part, name)?;
    Ok(received)
}

/// True when `name` is a file of exactly `size` bytes and `sha256`; a wrong file is removed.
fn verified(dir: &Dir, name: &str, size: u64, sha256: &str, interrupted: &dyn Fn() -> bool) -> Result<bool> {
    match dir.file_len(name)? {
        None => Ok(false),
        Some(len) if len == size && sha256_reader(dir.open_read(name)?, interrupted)? == sha256 => Ok(true),
        Some(_) => {
            dir.remove_file(name)?;
            Ok(false)
        }
    }
}

fn part_name(name: &str) -> String {
    format!("{name}.part")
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
