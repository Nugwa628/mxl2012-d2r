//! Wine prefix discovery (spec 8.2); filled by the play-linux lane.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::brand::Brand;
use crate::detect;
use crate::steam;
use crate::types::WinePrefix;
use crate::wine::{canonical_or_normalized, lexical_normalize, HostEnv};

const GAME_FOLDER: &str = "Diablo II Resurrected";
const PROGRAM_FILES: &[&str] = &["Program Files (x86)", "Program Files"];
const BOTTLES_DIRS: &[&str] = &[".local/share/bottles/bottles", ".var/app/com.usebottles.bottles/data/bottles/bottles"];
const STEAM_DIRS: &[&str] = &[
    ".local/share/Steam",
    ".steam/steam",
    ".steam/root",
    ".steam/debian-installation",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
];

/// Prefixes from `$WINEPREFIX`, Steam, Lutris, Heroic, Bottles and the launcher's own `<data>/pfx`.
pub fn discover_prefixes(brand: &Brand) -> Vec<WinePrefix> {
    discover_prefixes_in(&HostEnv::from_process(), launcher_data_dir(brand).as_deref())
}

/// [`discover_prefixes`] with injected host roots; `launcher_data_dir` is the launcher's data folder.
pub fn discover_prefixes_in(env: &HostEnv, launcher_data_dir: Option<&Path>) -> Vec<WinePrefix> {
    let mut candidates: Vec<(PathBuf, &'static str, bool)> = Vec::new();
    if let Some(prefix) = env.var("WINEPREFIX") {
        candidates.push((PathBuf::from(prefix), "env", true));
    }
    if let Some(home) = env.home.as_deref() {
        for steam_root in steam_roots(home) {
            for library in steam_libraries(&steam_root) {
                for dir in child_dirs(&library.join("steamapps/compatdata")) {
                    candidates.push((dir.join("pfx"), "steam", false));
                }
            }
        }
        for dir in child_dirs(&home.join("Games")) {
            candidates.push((dir.clone(), "lutris", false));
            candidates.push((dir.join("compatdata/pfx"), "lutris", false));
            candidates.push((dir.join("pfx"), "lutris", false));
        }
        for dir in child_dirs(&home.join("Games/Heroic/Prefixes")) {
            candidates.push((dir.join("pfx"), "heroic", false));
            candidates.push((dir, "heroic", false));
        }
        for base in BOTTLES_DIRS {
            for dir in child_dirs(&home.join(base)) {
                candidates.push((dir, "bottles", false));
            }
        }
    }
    if let Some(data) = launcher_data_dir {
        candidates.push((data.join("pfx"), "launcher", true));
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (path, source, explicit) in candidates {
        let usable = if explicit { path.is_dir() } else { path.join("drive_c").is_dir() };
        if usable && seen.insert(canonical_or_normalized(&path)) {
            let has_d2r = d2r_dirs_in_prefix(&path).iter().any(|d| detect::validate_d2r_dir(d).is_ok());
            out.push(WinePrefix { path, source: source.to_string(), has_d2r });
        }
    }
    out
}

/// Unvalidated D2R folders to look at, with their source: Steam libraries first, then every discovered prefix.
pub fn d2r_candidates(env: &HostEnv, launcher_data_dir: Option<&Path>) -> Vec<(PathBuf, &'static str)> {
    let mut out: Vec<(PathBuf, &'static str)> = Vec::new();
    for steam_root in env.home.as_deref().map(steam_roots).unwrap_or_default() {
        out.extend(steam::find_d2r_in_steam_root(&steam_root).into_iter().map(|d| (d, "steam")));
        out.push((steam_root.join("steamapps/common").join(GAME_FOLDER), "steam"));
    }
    for prefix in discover_prefixes_in(env, launcher_data_dir) {
        out.extend(d2r_dirs_in_prefix(&prefix.path).into_iter().map(|d| (d, "prefix")));
    }
    out
}

/// `<prefix>/drive_c/Program Files (x86)/Diablo II Resurrected` and `Program Files`; not checked for existence.
pub fn d2r_dirs_in_prefix(prefix: &Path) -> Vec<PathBuf> {
    PROGRAM_FILES.iter().map(|pf| prefix.join("drive_c").join(pf).join(GAME_FOLDER)).collect()
}

/// The parent of the nearest `drive_c` ancestor; a symlinked folder is also tried through its real path.
pub fn infer_prefix(path: &Path) -> Option<PathBuf> {
    let nearest = |p: &Path| {
        p.ancestors().find(|a| a.file_name().is_some_and(|n| n == "drive_c")).and_then(Path::parent).map(Path::to_path_buf)
    };
    nearest(&lexical_normalize(path)).or_else(|| path.canonicalize().ok().and_then(|real| nearest(&real)))
}

/// Existing Steam client roots under `home`, one per real folder.
pub fn steam_roots(home: &Path) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    STEAM_DIRS
        .iter()
        .map(|rel| home.join(rel))
        .filter(|root| root.is_dir() && seen.insert(canonical_or_normalized(root)))
        .collect()
}

/// A Steam root plus the library folders its `libraryfolders.vdf` lists, without duplicates.
pub fn steam_libraries(steam_root: &Path) -> Vec<PathBuf> {
    let mut out = vec![steam_root.to_path_buf()];
    for list in [steam_root.join("steamapps/libraryfolders.vdf"), steam_root.join("config/libraryfolders.vdf")] {
        let Ok(bytes) = std::fs::read(list) else { continue };
        for library in steam::parse_library_folders(&String::from_utf8_lossy(&bytes)) {
            if !out.contains(&library) {
                out.push(library);
            }
        }
    }
    out
}

fn launcher_data_dir(brand: &Brand) -> Option<PathBuf> {
    crate::datadir::resolve_data_dir(brand, None).ok()
}

pub(crate) fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    dirs
}
