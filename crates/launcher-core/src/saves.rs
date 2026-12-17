//! Save copies under `<data>/save-copies/` (spec 12).

use std::cmp::Reverse;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use walkdir::WalkDir;

use crate::brand::{is_safe_segment, Brand};
use crate::datadir::{format_stamp, is_stamp, save_copies_dir};
use crate::error::{Error, Result};
use crate::types::{BackupKind, BackupReason, SaveCopy};

/// Update and play copies kept; restore copies are never pruned.
pub const KEEP_PER_KIND: usize = 10;
const SAVE_DIRS: [&str; 2] = ["d2r-saves", "1.14d-saves"];

/// Copy `client/d2r-saves` and `client/1.14d-saves`; `None` when there is no regular file to copy. Links are never followed or copied.
pub fn backup(
    install_dir: &Path,
    data_dir: &Path,
    _brand: &Brand,
    reason: &BackupReason,
    at: SystemTime,
) -> Result<Option<SaveCopy>> {
    let label = match reason {
        BackupReason::Update { from, to } => format!("{} to {}", sanitize(from), sanitize(to)),
        BackupReason::Play { version } => format!("play {}", sanitize(version)),
        BackupReason::Restore => "restore".to_string(),
    };
    let copy = backup_labeled(install_dir, data_dir, &label, at)?;
    if copy.is_some() && reason.kind() != BackupKind::Restore {
        prune(data_dir, reason.kind())?;
    }
    Ok(copy)
}

/// Newest first; folders whose names do not start with a stamp are ignored.
pub fn list(data_dir: &Path) -> Result<Vec<SaveCopy>> {
    let root = save_copies_dir(data_dir);
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut copies = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        let Some(parsed) = parse_name(&name) else { continue };
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        let (file_count, total_bytes) = count_files(&path)?;
        copies.push((
            parsed.order(),
            SaveCopy { name, path, timestamp: parsed.stamp, kind: parsed.kind, detail: parsed.detail, file_count, total_bytes },
        ));
    }
    copies.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(copies.into_iter().map(|(_, copy)| copy).collect())
}

/// Back up the current saves (`restore` kind), then copy the chosen folder back; files not in the copy stay.
pub fn restore(install_dir: &Path, data_dir: &Path, _brand: &Brand, name: &str, at: SystemTime) -> Result<()> {
    if !is_safe_segment(name) {
        return Err(Error::UnsafePath(format!("'{name}' is not a save copy folder name")));
    }
    let source = save_copies_dir(data_dir).join(name);
    if parse_name(name).is_none() || !is_real_dir(&source) {
        return Err(Error::Refused(format!("there is no save copy named '{name}'")));
    }
    backup_labeled(install_dir, data_dir, &format!("restore {}", sanitize(name)), at)?;
    let client = install_dir.join("client");
    for dir in SAVE_DIRS {
        let from = source.join(dir);
        if !is_real_dir(&from) {
            continue;
        }
        let to = client.join(dir);
        if !is_real_dir(&client) || (fs::symlink_metadata(&to).is_ok() && !is_real_dir(&to)) {
            return Err(Error::Refused(format!("{} is not a plain folder", to.display())));
        }
        for (src, rel) in regular_files(&from)? {
            copy_file(&src, &to.join(rel), true)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- backup internals

fn backup_labeled(install_dir: &Path, data_dir: &Path, label: &str, at: SystemTime) -> Result<Option<SaveCopy>> {
    let client = install_dir.join("client");
    let mut sources: Vec<(PathBuf, PathBuf)> = Vec::new();
    if is_real_dir(&client) {
        for dir in SAVE_DIRS {
            let root = client.join(dir);
            if is_real_dir(&root) {
                sources.extend(regular_files(&root)?.into_iter().map(|(src, rel)| (src, Path::new(dir).join(rel))));
            }
        }
    }
    if sources.is_empty() {
        return Ok(None);
    }
    let root = save_copies_dir(data_dir);
    fs::create_dir_all(&root)?;
    let base = format!("{} {label}", format_stamp(at));
    let (name, path) = create_unique_dir(&root, &base)?;
    let copied = sources.iter().try_for_each(|(src, rel)| copy_file(src, &path.join(rel), false));
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&path);
        return Err(e);
    }
    let parsed = parse_name(&name).ok_or_else(|| Error::Refused(format!("internal: bad save copy name '{name}'")))?;
    let (file_count, total_bytes) = count_files(&path)?;
    Ok(Some(SaveCopy { name, path, timestamp: parsed.stamp, kind: parsed.kind, detail: parsed.detail, file_count, total_bytes }))
}

fn create_unique_dir(root: &Path, base: &str) -> Result<(String, PathBuf)> {
    for n in 1..=10_000u32 {
        let name = if n == 1 { base.to_string() } else { format!("{base} ({n})") };
        let path = root.join(&name);
        match fs::create_dir(&path) {
            Ok(()) => return Ok((name, path)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io(std::io::Error::new(ErrorKind::AlreadyExists, "no free save copy folder name")))
}

fn prune(data_dir: &Path, kind: BackupKind) -> Result<()> {
    for copy in list(data_dir)?.into_iter().filter(|c| c.kind == kind).skip(KEEP_PER_KIND) {
        fs::remove_dir_all(&copy.path)?;
    }
    Ok(())
}

/// `(absolute path, path relative to root)` of every regular file; links and special files are skipped.
fn regular_files(root: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    let mut files = Vec::new();
    for entry in WalkDir::new(root).follow_links(false).sort_by_file_name() {
        let entry = entry.map_err(std::io::Error::from)?;
        if entry.file_type().is_file() {
            let rel = entry.path().strip_prefix(root).map_err(|e| Error::UnsafePath(e.to_string()))?;
            files.push((entry.path().to_path_buf(), rel.to_path_buf()));
        }
    }
    Ok(files)
}

fn count_files(dir: &Path) -> Result<(u64, u64)> {
    let mut count = 0;
    let mut bytes = 0;
    for entry in WalkDir::new(dir).follow_links(false) {
        let entry = entry.map_err(std::io::Error::from)?;
        if entry.file_type().is_file() {
            count += 1;
            bytes += entry.metadata().map_err(std::io::Error::from)?.len();
        }
    }
    Ok((count, bytes))
}

/// Copy keeping the modification time; `replace` goes through a temp file so an existing file is never left half written.
fn copy_file(src: &Path, dest: &Path, replace: bool) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let target = if replace {
        let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        dest.with_file_name(format!(".{name}.restore-tmp"))
    } else {
        dest.to_path_buf()
    };
    let result = (|| -> Result<()> {
        fs::copy(src, &target)?;
        let mtime = filetime::FileTime::from_last_modification_time(&fs::metadata(src)?);
        filetime::set_file_mtime(&target, mtime)?;
        if replace {
            fs::rename(&target, dest)?;
        }
        Ok(())
    })();
    if result.is_err() && replace {
        let _ = fs::remove_file(&target);
    }
    result
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// Characters outside `[A-Za-z0-9._-]` become `_`; never empty.
fn sanitize(s: &str) -> String {
    let out: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect();
    if out.is_empty() {
        "_".to_string()
    } else {
        out
    }
}

// ---------------------------------------------------------------- folder names

struct ParsedName {
    stamp: String,
    kind: BackupKind,
    detail: String,
    /// 1 for the plain name, N for the ` (N)` suffix.
    clash: u32,
}

impl ParsedName {
    fn order(&self) -> (String, u32, Reverse<String>) {
        (self.stamp.clone(), self.clash, Reverse(self.detail.clone()))
    }
}

/// `None` unless the name is `<stamp> <from> to <to>`, `<stamp> play <version>` or `<stamp> restore [<name>]`, optionally ` (N)`.
fn parse_name(name: &str) -> Option<ParsedName> {
    let (stamp, rest) = name.split_once(' ')?;
    if !is_stamp(stamp) {
        return None;
    }
    let (rest, clash) = match rest.rsplit_once(" (") {
        Some((head, tail)) => match tail.strip_suffix(')').and_then(|n| n.parse::<u32>().ok()).filter(|n| *n >= 2) {
            Some(n) => (head, n),
            None => (rest, 1),
        },
        None => (rest, 1),
    };
    let words: Vec<&str> = rest.split(' ').collect();
    let (kind, detail) = match words.as_slice() {
        [from, "to", to] if !from.is_empty() && !to.is_empty() => (BackupKind::Update, rest.to_string()),
        ["play", version] if !version.is_empty() => (BackupKind::Play, (*version).to_string()),
        ["restore"] | ["restore", _] => (BackupKind::Restore, String::new()),
        _ => return None,
    };
    Some(ParsedName { stamp: stamp.to_string(), kind, detail, clash })
}
