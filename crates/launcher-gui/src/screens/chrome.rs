//! Header with title, version and tabs, the self-update banner, and the footer links.

use egui::{RichText, Ui};

use super::{Action, Model, Tab};
use crate::theme::{self, Tone};

pub fn header(ui: &mut Ui, model: &Model, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.heading(&model.brand.launcher_name);
        let version = model
            .status
            .as_ref()
            .map(|s| s.launcher_version.as_str())
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        ui.label(RichText::new(format!("v{version}")).color(theme::TEXT_MUTED));
        theme::badge(ui, &format!("channel: {}", model.channel()), Tone::Info);
    });
    ui.horizontal(|ui| {
        for tab in Tab::ALL {
            if ui.selectable_label(model.tab == tab, tab.label()).clicked() {
                out.push(Action::SelectTab(tab));
            }
        }
    });
    banner(ui, model, out);
}

fn banner(ui: &mut Ui, model: &Model, out: &mut Vec<Action>) {
    if let Some(version) = &model.restart_to_version {
        banner_frame(ui, Tone::Ok, |ui| {
            ui.label(format!("The launcher was updated to {version}. Close it and start it again to use the new version."));
            if ui.button("Close launcher").clicked() {
                out.push(Action::CloseLauncher);
            }
        });
        return;
    }
    let Some(entry) = model
        .status
        .as_ref()
        .and_then(|s| s.launcher_update.as_ref())
    else {
        return;
    };
    banner_frame(ui, Tone::Warn, |ui| {
        ui.label(format!(
            "A newer launcher version is available: {}.",
            entry.version
        ));
        let blocked = model
            .busy
            .map(|op| format!("{} is in progress", op.label()));
        if super::gated(
            ui,
            theme::primary_button("Update launcher"),
            blocked.as_deref(),
            "Updating the launcher",
        ) {
            out.push(Action::UpdateLauncher);
        }
    });
}

fn banner_frame(ui: &mut Ui, tone: Tone, add: impl FnOnce(&mut Ui)) {
    let color = tone.color();
    egui::Frame::new()
        .fill(color.gamma_multiply(0.14))
        .stroke(egui::Stroke::new(1.0, color))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| add(ui));
        });
}

/// Links from `brand.links`; empty ones are skipped.
pub fn footer(ui: &mut Ui, model: &Model, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let links = &model.brand.links;
        for (label, url) in [
            ("Website", &links.homepage),
            ("Report an issue", &links.issues),
            ("Source code", &links.source),
        ] {
            if url.is_empty() {
                continue;
            }
            if ui.link(label).on_hover_text(url).clicked() {
                out.push(Action::OpenLink(url.clone()));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(&model.brand.display_name)
                    .color(theme::TEXT_MUTED)
                    .small(),
            );
        });
    });
}
