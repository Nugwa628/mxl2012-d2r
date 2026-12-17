//! winit events to `egui::RawInput` (spec 11.2); filled by the gui-host lane.

/// Accumulates winit events between frames.
#[derive(Debug, Default)]
pub struct InputState;
