//! Windowed frontend: hand-written egui host (`host`, `painter`, `input`, `snapshot`) and the launcher screens (`app`, `screens`).

pub mod app;
pub mod assets;
pub mod host;
pub mod input;
pub mod painter;
pub mod screens;
pub mod snapshot;
pub mod theme;
pub mod worker;

/// What the host drives: the screens implement it, the host knows nothing else about the launcher.
pub trait UiApp {
    fn title(&self) -> String;

    /// Build the UI for one frame.
    fn update(&mut self, ctx: &egui::Context);

    /// Non-rendering tick called from the host event loop even when minimized.
    fn poll(&mut self) {}

    /// Background work is running: the host repaints every 250 ms.
    fn is_busy(&self) -> bool;

    /// The app asked to close (for example after Play).
    fn wants_close(&self) -> bool;

    fn initial_size(&self) -> (u32, u32) {
        (960, 640)
    }

    fn window_icon(&self) -> Option<(Vec<u8>, u32, u32)> {
        None
    }

    /// Runs any native file/folder picker queued during `update`, outside `ctx.run_ui`, with the host window as parent.
    /// Returns `true` if a picker ran so the host can schedule an immediate redraw.
    fn run_pending_pick(&mut self, _parent: Option<&winit::window::Window>) -> bool {
        false
    }

    /// Called when the user clicks the OS window close button (`WindowEvent::CloseRequested`).
    /// Return `true` to allow the event loop to exit immediately, or `false` to keep the window
    /// open while the app finishes asynchronous shutdown (such as draining a hosted game node),
    /// after which `wants_close()` will return `true`.
    fn on_close_requested(&mut self) -> bool {
        true
    }
}
