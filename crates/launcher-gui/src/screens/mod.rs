//! Main, saves, settings and uninstall screens (spec 11.3): pure drawing over `Model`, user intent comes back as `Action`s.

mod chrome;
mod dialogs;
pub mod host_node;
mod main_screen;
mod model;
mod saves;
mod settings;

pub use chrome::{footer, header};
pub use dialogs::{
    game_end_text, show as show_dialog, CRASH_QUESTION, CRASH_TEXT, GAME_FAILED_TEXT, GAME_FAILED_TITLE, RESTORE_TEXT,
    SIGN_IN_TEXT, UNINSTALL_STEP1_TEXT, UNINSTALL_STEP2_TEXT,
};
pub use model::{
    describe_copy, format_bytes, format_stamp, Action, Dialog, HostUiState, LogLine, Model,
    PendingAfterDrain, Progress, ReportTask, Tab, LOG_CAPACITY,
};

use egui::{Frame, RichText, Ui};

use crate::assets::BrandTextures;
use crate::theme;

/// Draw the screen of the selected tab.
pub fn show_tab(ui: &mut Ui, model: &mut Model, textures: &BrandTextures, out: &mut Vec<Action>) {
    match model.tab {
        Tab::Main => main_screen::show(ui, model, textures, out),
        Tab::Host => host_node::show(ui, model, out),
        Tab::Saves => saves::show(ui, model, out),
        Tab::Settings => settings::show(ui, model, out),
    }
}

/// A bordered section with a small title.
pub(crate) fn card<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).color(theme::GOLD).strong());
            ui.add_space(4.0);
            add(ui)
        })
        .inner
}

/// A button that explains itself when it is unavailable; true when it was clicked.
pub(crate) fn gated(
    ui: &mut Ui,
    button: egui::Button<'_>,
    blocked: Option<&str>,
    what: &str,
) -> bool {
    let response = ui.add_enabled(blocked.is_none(), button);
    match blocked {
        Some(reason) => {
            response.on_disabled_hover_text(format!("{what} is unavailable: {reason}"));
            false
        }
        None => response.clicked(),
    }
}
