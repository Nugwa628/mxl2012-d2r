//! Launcher application state and screens wiring; filled by the gui-screens lane.

use launcher_core::error::{Error, Result};
use launcher_core::types::Options;

use crate::UiApp;

pub fn make_app(_options: Options) -> Result<Box<dyn UiApp>> {
    Err(Error::Unimplemented("launcher_gui::app::make_app"))
}
