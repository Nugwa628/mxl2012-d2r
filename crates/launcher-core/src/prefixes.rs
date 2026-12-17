//! Wine prefix discovery (spec 8.2); filled by the play-linux lane.

use std::path::{Path, PathBuf};

use crate::brand::Brand;
use crate::types::WinePrefix;

/// Prefixes from `$WINEPREFIX`, Steam, Lutris, Heroic, Bottles and the launcher's own `<data>/pfx`.
pub fn discover_prefixes(_brand: &Brand) -> Vec<WinePrefix> {
    Vec::new()
}

/// The parent of the nearest `drive_c` ancestor.
pub fn infer_prefix(_path: &Path) -> Option<PathBuf> {
    None
}
