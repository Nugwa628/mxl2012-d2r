//! Atomic apply with a rollback journal and the install marker (spec 8.3).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::brand::Brand;
use crate::confine::{self, check_no_links, is_link, link_error};
use crate::download::sha256_file;
use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::launch::is_player_data_path;
use crate::types::{
    ApplyResult, InstallMarker, InstallPlan, InstalledFileRecord, InstalledRecord, ManifestFile, ReleaseManifest,
};

pub const MARKER_FILE: &str = ".launcher-install.json";
const WORK_DIR: &str = ".download";
#[cfg(unix)]
const NATIVE_UNIX_EXECUTABLES: [&str; 3] = [
    "client/d2r-client",
    "client/d2-server",
    "client/dxbc-shader-translator",
];

/// Ensure installed native Unix client/server binaries are executable (`0755`),
/// healing pre-existing installs extracted without execute bits. Refuses symlinks.
#[cfg(unix)]
pub fn ensure_native_executables(install_dir: &Path) -> Result<()> {
    for rel in NATIVE_UNIX_EXECUTABLES {
        set_unix_executable_if_present(install_dir, rel)?;
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn ensure_native_executables(_install_dir: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn needs_unix_executable(rel: &str, file: &ManifestFile) -> bool {
    file.executable || NATIVE_UNIX_EXECUTABLES.contains(&rel)
}

#[cfg(unix)]
fn set_unix_executable_if_present(install_dir: &Path, rel: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    check_no_links(install_dir, rel)?;
    let full = install_dir.join(rel);
    match fs::symlink_metadata(&full) {
        Ok(meta) if is_link(&meta) => return Err(link_error(rel)),
        Ok(meta) if meta.is_file() => {
            if meta.permissions().mode() & 0o111 != 0o111 {
                fs::set_permissions(&full, fs::Permissions::from_mode(0o755))?;
            }
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn read_marker(install_dir: &Path) -> Result<Option<InstallMarker>> {
    let path = install_dir.join(MARKER_FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) if is_link(&meta) => return Err(link_error(MARKER_FILE)),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    Ok(Some(serde_json::from_slice(&fs::read(&path)?)?))
}

/// Writes through a temporary file and a rename, so a reader never sees a half-written marker.
pub fn write_marker(install_dir: &Path, marker: &InstallMarker) -> Result<()> {
    let mut text = serde_json::to_string_pretty(marker)?;
    text.push('\n');
    confine::write_atomic(install_dir, MARKER_FILE, text.as_bytes())
}

/// Move staged files in (journaled), create empty dirs, apply removals and return the record to store; rolls back on failure.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    install_dir: &Path,
    stage_dir: &Path,
    plan: &InstallPlan,
    manifest: &ReleaseManifest,
    brand: &Brand,
    marker: &InstallMarker,
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<(ApplyResult, InstalledRecord)> {
    if marker.made_by != brand.product_id {
        return Err(Error::Refused(format!("the marker belongs to '{}', not '{}'", marker.made_by, brand.product_id)));
    }
    fs::create_dir_all(install_dir)?;
    let job = Job::new(install_dir, stage_dir, plan, manifest, brand, sink)?;
    job.preflight(cancel)?;

    let mut journal = Journal::new(install_dir)?;
    let outcome = job.commit(&mut journal, marker, cancel);
    match outcome {
        Ok((result, record)) => {
            if let Err(e) = confine::remove_tree(install_dir, WORK_DIR) {
                sink.emit(Event::Warning(format!("could not remove {WORK_DIR}: {e}")));
            }
            Ok((result, record))
        }
        Err(error) => {
            let problems = journal.roll_back();
            for problem in &problems {
                sink.emit(Event::Warning(format!("rollback: {problem}")));
            }
            if problems.is_empty() {
                let _ = confine::remove_tree(install_dir, &journal.rel);
            }
            Err(error)
        }
    }
}

/// Remove the files of the installed record (player data stays) and the marker.
pub fn remove_installed(install_dir: &Path, record: &InstalledRecord, brand: &Brand, sink: &dyn Sink) -> Result<()> {
    let mut targets = Vec::new();
    for file in &record.files {
        let rel = safe_rel(&file.path)?;
        if is_player_data_path(&rel, brand) {
            continue;
        }
        check_no_links(install_dir, &rel)?;
        targets.push(rel);
    }
    check_no_links(install_dir, MARKER_FILE)?;
    sink.emit(Event::Stage("Removing installed files".to_string()));
    for rel in &targets {
        match fs::remove_file(install_dir.join(rel)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    prune_empty_parents(install_dir, targets.iter().map(String::as_str), &BTreeSet::new());
    remove_file_if_present(&install_dir.join(MARKER_FILE))?;
    if let Err(e) = confine::remove_tree(install_dir, WORK_DIR) {
        sink.emit(Event::Warning(format!("could not remove {WORK_DIR}: {e}")));
    }
    let _ = fs::remove_dir(install_dir);
    Ok(())
}

struct Job<'a> {
    install: &'a Path,
    stage: &'a Path,
    plan: &'a InstallPlan,
    manifest: &'a ReleaseManifest,
    sink: &'a dyn Sink,
    fetch: Vec<(String, &'a ManifestFile)>,
    keep: Vec<(String, &'a ManifestFile)>,
    remove: Vec<String>,
    empty_dirs: Vec<String>,
}

impl<'a> Job<'a> {
    /// Validates every path of the plan and sorts out what must never be touched.
    fn new(
        install: &'a Path,
        stage: &'a Path,
        plan: &'a InstallPlan,
        manifest: &'a ReleaseManifest,
        brand: &Brand,
        sink: &'a dyn Sink,
    ) -> Result<Job<'a>> {
        let listed = |rel: &str| manifest.files.iter().any(|f| f.path == rel);
        let shipped = |files: &'a [ManifestFile]| -> Result<Vec<(String, &'a ManifestFile)>> {
            files
                .iter()
                .map(|file| {
                    let rel = safe_rel(&file.path)?;
                    if is_player_data_path(&rel, brand) {
                        return Err(Error::ForbiddenContent(format!("'{rel}' is player data and is never shipped")));
                    }
                    Ok((rel, file))
                })
                .collect()
        };
        let fetch = shipped(&plan.fetch)?;
        let keep = shipped(&plan.keep)?;
        let mut remove = Vec::new();
        for path in &plan.remove {
            let rel = safe_rel(path)?;
            if is_player_data_path(&rel, brand) || plan.foreign.contains(path) || listed(&rel) {
                sink.emit(Event::Warning(format!("not removing {rel}")));
            } else {
                remove.push(rel);
            }
        }
        let mut empty_dirs = Vec::new();
        for path in &plan.empty_dirs {
            let rel = safe_rel(path)?;
            if is_player_data_path(&rel, brand) {
                sink.emit(Event::Warning(format!("not creating {rel}")));
            } else {
                empty_dirs.push(rel);
            }
        }
        Ok(Job { install, stage, plan, manifest, sink, fetch, keep, remove, empty_dirs })
    }

    /// Everything that can be checked without touching the install: links, staged files and kept files.
    fn preflight(&self, cancel: &Cancel) -> Result<()> {
        check_no_links(self.install, WORK_DIR)?;
        check_no_links(self.install, MARKER_FILE)?;
        for rel in self
            .fetch
            .iter()
            .map(|(r, _)| r)
            .chain(self.keep.iter().map(|(r, _)| r))
            .chain(&self.remove)
            .chain(&self.empty_dirs)
        {
            check_no_links(self.install, rel)?;
        }
        self.sink.emit(Event::Stage("Verifying staged files".to_string()));
        let interrupted = || cancel.is_cancelled();
        for (rel, file) in &self.fetch {
            cancel.check()?;
            let staged = self.stage.join(rel);
            let meta = fs::symlink_metadata(&staged)
                .map_err(|e| Error::Io(io::Error::new(e.kind(), format!("staged file {rel}: {e}"))))?;
            if is_link(&meta) || !meta.is_file() {
                return Err(Error::Refused(format!("staged file {rel} is not a regular file")));
            }
            if meta.len() != file.size {
                return Err(Error::SizeMismatch { path: rel.clone(), expected: file.size, actual: meta.len() });
            }
            let actual = sha256_file(&staged, &interrupted)?;
            if !actual.eq_ignore_ascii_case(&file.sha256) {
                return Err(Error::HashMismatch { path: rel.clone(), expected: file.sha256.clone(), actual });
            }
        }
        for (rel, file) in &self.keep {
            let meta = fs::symlink_metadata(self.install.join(rel))
                .map_err(|e| Error::Refused(format!("kept file {rel} is not readable: {e}")))?;
            if !meta.is_file() {
                return Err(Error::Refused(format!("kept file {rel} is not a regular file")));
            }
            if meta.len() != file.size {
                return Err(Error::SizeMismatch { path: rel.clone(), expected: file.size, actual: meta.len() });
            }
        }
        Ok(())
    }

    fn commit(
        &self,
        journal: &mut Journal,
        marker: &InstallMarker,
        cancel: &Cancel,
    ) -> Result<(ApplyResult, InstalledRecord)> {
        self.sink.emit(Event::Stage("Applying files".to_string()));
        let steps = (self.fetch.len() + self.remove.len()) as u64;
        let mut step = 0;
        let progress = |step: u64, label: &str| {
            self.sink.emit(Event::Progress { done: step, total: steps, label: label.to_string() });
        };
        for (rel, _) in &self.fetch {
            cancel.check()?;
            journal.place(&self.stage.join(rel), &self.install.join(rel))?;
            step += 1;
            progress(step, rel);
        }
        for rel in &self.empty_dirs {
            journal.make_dir(&self.install.join(rel))?;
        }
        let mut removed = Vec::new();
        for rel in &self.remove {
            cancel.check()?;
            if journal.take_away(&self.install.join(rel))? {
                removed.push(rel.as_str());
            }
            step += 1;
            progress(step, rel);
        }
        let protected = protected_dirs(&self.empty_dirs);
        prune_empty_parents(self.install, removed.iter().copied(), &protected);

        let mut files = BTreeMap::new();
        for (rel, file) in self.fetch.iter().chain(&self.keep) {
            #[cfg(unix)]
            if needs_unix_executable(rel, file) {
                set_unix_executable_if_present(self.install, rel)?;
            }
            let meta = fs::metadata(self.install.join(rel))?;
            files.insert(
                rel.clone(),
                InstalledFileRecord {
                    path: rel.clone(),
                    size: meta.len(),
                    mtime: unix_seconds(&meta),
                    sha256: file.sha256.to_ascii_lowercase(),
                },
            );
        }
        let record = InstalledRecord {
            version: self.manifest.version.clone(),
            marker_id: marker.id.clone(),
            launch: self.manifest.launch.clone(),
            files: files.into_values().collect(),
        };
        journal.take_away(&self.install.join(MARKER_FILE))?;
        write_marker(self.install, marker)?;
        let result = ApplyResult {
            written: self.fetch.len() as u64,
            removed: removed.len() as u64,
            kept: self.keep.len() as u64,
            foreign: self.plan.foreign.clone(),
        };
        Ok((result, record))
    }
}

enum Undo {
    /// `target` received the staged file; `backup` holds what it replaced.
    Placed { target: PathBuf, staged: PathBuf, backup: Option<PathBuf> },
    /// `target` was moved to `backup`.
    TakenAway { target: PathBuf, backup: PathBuf },
    /// `dir` did not exist before.
    MadeDir { dir: PathBuf },
}

/// Moves replaced and removed files aside on the install's own volume so a failure can put everything back.
struct Journal {
    rel: String,
    dir: PathBuf,
    next: usize,
    undo: Vec<Undo>,
}

impl Journal {
    fn new(install: &Path) -> Result<Journal> {
        let unique = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let rel = format!("{WORK_DIR}/journal-{}-{unique}", std::process::id());
        let dir = confine::ensure_dir(install, &rel)?;
        Ok(Journal { rel, dir, next: 0, undo: Vec::new() })
    }

    fn backup_path(&mut self) -> PathBuf {
        self.next += 1;
        self.dir.join(self.next.to_string())
    }

    fn place(&mut self, staged: &Path, target: &Path) -> Result<()> {
        if let Some(parent) = target.parent() {
            self.make_dir(parent)?;
        }
        let backup = match fs::symlink_metadata(target) {
            Ok(meta) if meta.is_file() => {
                let backup = self.backup_path();
                fs::rename(target, &backup)?;
                Some(backup)
            }
            Ok(_) => return Err(Error::Refused(format!("{} is not a regular file", target.display()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        self.undo.push(Undo::Placed { target: target.to_path_buf(), staged: staged.to_path_buf(), backup });
        fs::rename(staged, target)?;
        Ok(())
    }

    /// Returns whether a file was there to move away; a folder is left alone.
    fn take_away(&mut self, target: &Path) -> Result<bool> {
        match fs::symlink_metadata(target) {
            Ok(meta) if meta.is_file() => {
                let backup = self.backup_path();
                fs::rename(target, &backup)?;
                self.undo.push(Undo::TakenAway { target: target.to_path_buf(), backup });
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    fn make_dir(&mut self, dir: &Path) -> Result<()> {
        let mut missing = Vec::new();
        for ancestor in dir.ancestors() {
            match fs::symlink_metadata(ancestor) {
                Ok(meta) if meta.is_dir() => break,
                Ok(_) => return Err(Error::Refused(format!("{} is not a folder", ancestor.display()))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => missing.push(ancestor),
                Err(e) => return Err(e.into()),
            }
        }
        for ancestor in missing.into_iter().rev() {
            fs::create_dir(ancestor)?;
            self.undo.push(Undo::MadeDir { dir: ancestor.to_path_buf() });
        }
        Ok(())
    }

    /// Undo in reverse order; returns what could not be undone.
    fn roll_back(&mut self) -> Vec<String> {
        let mut problems = Vec::new();
        while let Some(step) = self.undo.pop() {
            let result = match step {
                Undo::Placed { target, staged, backup } => {
                    if target.exists() && fs::rename(&target, &staged).is_err() {
                        let _ = fs::remove_file(&target);
                    }
                    backup.map_or(Ok(()), |backup| fs::rename(&backup, &target))
                }
                Undo::TakenAway { target, backup } => {
                    if let Some(parent) = target.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    fs::rename(&backup, &target)
                }
                Undo::MadeDir { dir } => fs::remove_dir(&dir),
            };
            if let Err(e) = result {
                problems.push(e.to_string());
            }
        }
        problems
    }
}

/// Install-relative `/` path without `.`, `..`, empty segments, drive letters or the launcher's own files.
fn safe_rel(path: &str) -> Result<String> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || path.contains(['\\', '\0', ':'])
        || path.split('/').any(|segment| segment.is_empty() || segment == "." || segment == "..");
    let reserved = path == MARKER_FILE || path == WORK_DIR || path.starts_with(".download/");
    if bad || reserved {
        return Err(Error::UnsafePath(path.to_string()));
    }
    Ok(path.to_string())
}

/// Every declared empty folder and its ancestors, as install-relative paths.
fn protected_dirs(empty_dirs: &[String]) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for dir in empty_dirs {
        let mut current = dir.as_str();
        loop {
            set.insert(current.to_string());
            match current.rsplit_once('/') {
                Some((parent, _)) => current = parent,
                None => break,
            }
        }
    }
    set
}

/// Remove emptied parent folders of removed files, never the install folder and never a non-empty folder.
fn prune_empty_parents<'a>(install: &Path, removed: impl Iterator<Item = &'a str>, protected: &BTreeSet<String>) {
    for rel in removed {
        let mut parent = rel.rsplit_once('/').map(|(p, _)| p);
        while let Some(dir) = parent {
            if protected.contains(dir) || fs::remove_dir(install.join(dir)).is_err() {
                break;
            }
            parent = dir.rsplit_once('/').map(|(p, _)| p);
        }
    }
}

fn remove_file_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn unix_seconds(meta: &fs::Metadata) -> i64 {
    match meta.modified().map(|t| t.duration_since(UNIX_EPOCH)) {
        Ok(Ok(after)) => after.as_secs() as i64,
        Ok(Err(before)) => -(before.duration().as_secs() as i64),
        Err(_) => 0,
    }
}
