//! winit event loop, wgpu surface and egui frame driver (spec 11.2); filled by the gui-host lane.

use launcher_core::error::{Error, Result};

use crate::UiApp;

/// Open the window and run `app` until it wants to close.
pub fn run(_app: Box<dyn UiApp>) -> Result<()> {
    Err(Error::Unimplemented("launcher_gui::host::run"))
}
