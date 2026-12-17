//! egui paint pass on wgpu with `painter.wgsl` (spec 11.2); filled by the gui-host lane.

/// Owns the pipeline, buffers and per-texture bind groups.
pub struct Painter;
