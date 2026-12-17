//! `launcher.json` state, site moves and the install marker (spec 7).

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::brand::Brand;
use crate::datadir::{marker_file, state_file};
use crate::error::{Error, Result};
use crate::types::{InstallMarker, LauncherState};

/// Held for the lifetime of a `Launcher`; released on drop.
pub use crate::datadir::DataLock as Lock;

/// Fails with `Error::LockBusy` when another process holds `<data>/launcher.lock`.
pub fn acquire_lock(data_dir: &Path) -> Result<Lock> {
    Lock::acquire(data_dir)
}

/// A missing file gives the default state; unknown keys are kept for `save_state`.
pub fn load_state(data_dir: &Path) -> Result<LauncherState> {
    let path = state_file(data_dir);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(LauncherState::default()),
        Err(e) => Err(e.into()),
    }
}

/// Atomic write (temp file and rename).
pub fn save_state(data_dir: &Path, state: &LauncherState) -> Result<()> {
    write_json_atomic(&state_file(data_dir), state)
}

/// Rewrite a retired site host once per `brand.site_moves` entry; returns whether the state changed.
pub fn apply_site_moves(state: &mut LauncherState, brand: &Brand) -> Result<bool> {
    let mut changed = false;
    for _ in 0..=brand.site_moves.len() {
        let Some(site) = state.settings.site.as_deref() else { break };
        let Ok(mut url) = url::Url::parse(site) else { break };
        let Some(host) = url.host_str().filter(|h| !h.is_empty()) else { break };
        let host_hash = hex::encode(Sha256::digest(host.to_ascii_lowercase().as_bytes()));
        let Some(site_move) = brand
            .site_moves
            .iter()
            .find(|m| m.host_sha256 == host_hash && !state.site_moves_applied.contains(&m.host_sha256))
        else {
            break;
        };
        url.set_host(Some(&site_move.to))
            .map_err(|e| Error::Brand(format!("siteMoves target '{}' is not a host name: {e}", site_move.to)))?;
        state.settings.site = Some(url.to_string());
        state.site_moves_applied.push(site_move.host_sha256.clone());
        changed = true;
    }
    Ok(changed)
}

// ---------------------------------------------------------------- install marker

pub fn marker_path(install_dir: &Path) -> PathBuf {
    marker_file(install_dir)
}

/// `None` when the install folder has no marker.
pub fn read_marker(install_dir: &Path) -> Result<Option<InstallMarker>> {
    match fs::read_to_string(marker_path(install_dir)) {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn write_marker(install_dir: &Path, marker: &InstallMarker) -> Result<()> {
    fs::create_dir_all(install_dir)?;
    write_json_atomic(&marker_path(install_dir), marker)
}

/// The marker must be made by this product and carry an id and a version.
pub fn validate_marker(marker: &InstallMarker, brand: &Brand) -> Result<()> {
    if marker.made_by != brand.product_id {
        return Err(Error::ProductMismatch { found: marker.made_by.clone(), expected: brand.product_id.clone() });
    }
    if marker.id.trim().is_empty() || marker.version.trim().is_empty() {
        return Err(Error::Manifest("install marker has an empty id or version".to_string()));
    }
    Ok(())
}

// ---------------------------------------------------------------- atomic write

/// Write `bytes` to a temp file beside `path`, sync it and rename it into place.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| -> Result<()> {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        return result;
    }
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

fn write_json_atomic<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    write_atomic(path, &bytes)
}
