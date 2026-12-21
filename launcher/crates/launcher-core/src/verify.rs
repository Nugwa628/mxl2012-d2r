//! Hashing and installed-file verification (spec 7).

use std::fs::{File, Metadata};
use std::io::Read;
use std::path::Path;

use filetime::FileTime;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::manifest::validate_relative_path;
use crate::types::{InstalledFileRecord, InstalledRecord};

const CHUNK: usize = 1 << 20;

/// What a full check found for one installed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    Match,
    Missing,
    Resized { actual: u64 },
    Changed { actual: String },
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Same as `sha256_hex`, under the name the manifest lane documents.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

/// Streaming sha256 of a file, checking `cancel` between chunks.
pub fn hash_file(path: &Path, cancel: &Cancel) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        cancel.check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Streaming sha256 of a file that cannot be cancelled.
pub fn sha256_file(path: &Path) -> Result<String> {
    hash_file(path, &Cancel::new())
}

/// Modification time in Unix seconds, the unit of `InstalledFileRecord::mtime`.
pub fn mtime_secs(meta: &Metadata) -> i64 {
    FileTime::from_last_modification_time(meta).unix_seconds()
}

/// True when the file is a regular file whose size and whole-second mtime equal the record (no hashing).
pub fn matches_fast_path(path: &Path, record: &InstalledFileRecord) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.is_file() && meta.len() == record.size && mtime_secs(&meta) == record.mtime,
        Err(_) => false,
    }
}

/// Full check of one file against the expected size and sha256 (repair mode).
pub fn check_file(path: &Path, size: u64, sha256: &str, cancel: &Cancel) -> Result<FileState> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Ok(FileState::Missing),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(FileState::Missing),
        Err(e) => return Err(Error::Io(e)),
    };
    if meta.len() != size {
        return Ok(FileState::Resized { actual: meta.len() });
    }
    let actual = hash_file(path, cancel)?;
    Ok(if actual == sha256 { FileState::Match } else { FileState::Changed { actual } })
}

/// Compare the install folder with the record; returns one line per missing, resized or changed file.
pub fn verify_install(
    install_dir: &Path,
    record: &InstalledRecord,
    sink: &dyn Sink,
    cancel: &Cancel,
) -> Result<Vec<String>> {
    let total: u64 = record.files.iter().map(|f| f.size).sum();
    let mut done = 0u64;
    let mut problems = Vec::new();
    for file in &record.files {
        cancel.check()?;
        if validate_relative_path(&file.path).is_err() {
            problems.push(format!("unsafe path in the install record: {}", file.path));
            continue;
        }
        match check_file(&install_dir.join(&file.path), file.size, &file.sha256, cancel)? {
            FileState::Match => {}
            FileState::Missing => problems.push(format!("missing: {}", file.path)),
            FileState::Resized { actual } => {
                problems.push(format!("resized: {} (expected {} bytes, found {actual})", file.path, file.size));
            }
            FileState::Changed { .. } => problems.push(format!("changed: {}", file.path)),
        }
        done += file.size;
        sink.emit(Event::Progress { done, total, label: file.path.clone() });
    }
    Ok(problems)
}
