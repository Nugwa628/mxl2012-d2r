//! `--snapshot FILE`: render the start-up state offscreen to PNG (spec 11.2); filled by the gui-host lane.

use std::path::Path;

use launcher_core::error::{Error, Result};

use crate::UiApp;

pub fn render_snapshot(_app: &mut dyn UiApp, _out: &Path) -> Result<()> {
    Err(Error::Unimplemented("launcher_gui::snapshot::render_snapshot"))
}
