//! Steam library parsing (`libraryfolders.vdf`, `appmanifest_*.acf`); filled by the detect lane.

use std::path::{Path, PathBuf};

/// Library folder paths listed in `libraryfolders.vdf`.
pub fn parse_library_folders(_vdf: &str) -> Vec<PathBuf> {
    Vec::new()
}

/// `(name, installdir)` of an `appmanifest_*.acf`.
pub fn parse_app_manifest(_acf: &str) -> Option<(String, String)> {
    None
}

/// The D2R folder inside a Steam library (`steamapps/common/<installdir>`), when its app manifest names the game.
pub fn find_d2r_in_library(_library: &Path) -> Option<PathBuf> {
    None
}
