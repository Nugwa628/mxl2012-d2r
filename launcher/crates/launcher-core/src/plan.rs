//! Install plan: what to fetch, keep, remove and report as foreign (spec 7).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use walkdir::WalkDir;

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::events::{Cancel, Event, NullSink, Sink};
use crate::launch::is_player_data_path;
use crate::manifest::validate_relative_path;
use crate::types::{InstallMode, InstallPlan, InstalledFileRecord, InstalledRecord, ManifestFile, ReleaseManifest};
use crate::verify::{check_file, hash_file, matches_fast_path, FileState};

const DOWNLOAD_FOLDER: &str = ".download";

/// Removal only for files of the previous installed record that the release no longer lists; unknown files are foreign.
#[allow(clippy::too_many_arguments)]
pub fn make_plan(
    manifest: &ReleaseManifest,
    installed: Option<&InstalledRecord>,
    install_dir: &Path,
    brand: &Brand,
    mode: InstallMode,
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<InstallPlan> {
    sink.emit(Event::Stage("plan".to_string()));
    let mut plan = InstallPlan::default();
    let previous: HashMap<&str, &InstalledFileRecord> =
        installed.map(|r| r.files.iter().map(|f| (f.path.as_str(), f)).collect()).unwrap_or_default();
    let total: u64 = manifest.files.iter().map(|f| f.size).sum();
    let mut done = 0u64;
    for file in &manifest.files {
        cancel.check()?;
        validate_relative_path(&file.path)?;
        if is_player_data_path(&file.path, brand) {
            return Err(Error::ForbiddenContent(format!("{}: player data is never shipped", file.path)));
        }
        if file_is_current(file, install_dir, mode, previous.get(file.path.as_str()).copied(), cancel)? {
            plan.keep.push(file.clone());
        } else {
            plan.fetch.push(file.clone());
        }
        done += file.size;
        if mode == InstallMode::Repair {
            sink.emit(Event::Progress { done, total, label: file.path.clone() });
        }
    }
    plan.total_bytes = total;
    // Equal content is one object download.
    let mut objects = HashSet::new();
    plan.bytes_to_fetch = plan.fetch.iter().filter(|f| objects.insert(f.sha256.as_str())).map(|f| f.size).sum();

    let wanted: HashSet<String> = manifest.files.iter().map(|f| f.path.to_lowercase()).collect();
    if let Some(record) = installed {
        plan.remove = removable(record, &wanted, brand, sink);
    }
    plan.foreign = foreign_files(install_dir, &wanted, &plan.remove, brand)?;
    plan.empty_dirs = manifest.empty_dirs.iter().filter(|d| !install_dir.join(d).is_dir()).cloned().collect();
    Ok(plan)
}

/// The same plan without progress events or cancellation.
pub fn plan_install(
    next: &ReleaseManifest,
    previous_record: Option<&InstalledRecord>,
    install_dir: &Path,
    mode: InstallMode,
    brand: &Brand,
) -> Result<InstallPlan> {
    make_plan(next, previous_record, install_dir, brand, mode, &NullSink, &Cancel::new())
}

/// Repair hashes everything; install and update trust size and mtime when they match the record of that very content.
fn file_is_current(
    file: &ManifestFile,
    install_dir: &Path,
    mode: InstallMode,
    record: Option<&InstalledFileRecord>,
    cancel: &Cancel,
) -> Result<bool> {
    let path = install_dir.join(&file.path);
    if mode != InstallMode::Repair {
        if let Some(record) = record {
            if record.sha256 == file.sha256 && record.size == file.size && matches_fast_path(&path, record) {
                return Ok(true);
            }
        }
        return match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && meta.len() == file.size => Ok(hash_file(&path, cancel)? == file.sha256),
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::Io(e)),
        };
    }
    Ok(check_file(&path, file.size, &file.sha256, cancel)? == FileState::Match)
}

/// Previous-record files the new release drops; paths that are unsafe, player data or still wanted (any letter case) stay.
fn removable(record: &InstalledRecord, wanted: &HashSet<String>, brand: &Brand, sink: &dyn Sink) -> Vec<String> {
    let mut remove = Vec::new();
    for file in &record.files {
        if validate_relative_path(&file.path).is_err() {
            sink.emit(Event::Warning(format!("ignoring the unsafe path '{}' in the install record", file.path)));
        } else if !is_player_data_path(&file.path, brand) && !wanted.contains(&file.path.to_lowercase()) {
            remove.push(file.path.clone());
        }
    }
    remove.sort();
    remove.dedup();
    remove
}

/// Files under `client/` that neither the release nor the old record own; player data and `.download` are not reported.
fn foreign_files(
    install_dir: &Path,
    wanted: &HashSet<String>,
    remove: &[String],
    brand: &Brand,
) -> Result<Vec<String>> {
    let client = install_dir.join("client");
    let removed: HashSet<String> = remove.iter().map(|p| p.to_lowercase()).collect();
    let mut foreign = Vec::new();
    let relative = |entry: &walkdir::DirEntry| -> Option<String> {
        let rel = entry.path().strip_prefix(install_dir).ok()?;
        Some(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
    };
    let walker = WalkDir::new(&client).follow_links(false).into_iter().filter_entry(|entry| {
        entry.file_name() != DOWNLOAD_FOLDER && !relative(entry).is_some_and(|rel| is_player_data_path(&rel, brand))
    });
    for entry in walker {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) if e.io_error().is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) => continue,
            Err(e) => return Err(Error::Io(e.into())),
        };
        if entry.file_type().is_dir() {
            continue;
        }
        let Some(rel) = relative(&entry) else { continue };
        let lower = rel.to_lowercase();
        if !wanted.contains(&lower) && !removed.contains(&lower) {
            foreign.push(rel);
        }
    }
    foreign.sort();
    Ok(foreign)
}
