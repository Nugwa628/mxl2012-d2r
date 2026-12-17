//! Saves tab: the automatic save copies, Backup now, Restore and Open folder.

use egui::{RichText, ScrollArea, Ui};

use super::{card, describe_copy, format_bytes, format_stamp, gated, Action, Model};
use crate::theme;

pub fn show(ui: &mut Ui, m: &mut Model, out: &mut Vec<Action>) {
    let busy = m.busy.map(|op| format!("{} is in progress", op.label()));
    card(ui, "Save copies", |ui| {
        ui.label(
            RichText::new("A copy of your characters and stashes is made before every update, every Play and every restore.")
                .color(theme::TEXT_MUTED),
        );
        ui.horizontal(|ui| {
            if gated(
                ui,
                theme::primary_button("Backup now"),
                busy.as_deref(),
                "Backup",
            ) {
                out.push(Action::BackupNow);
            }
            if ui.button("Open folder").clicked() {
                out.push(Action::OpenSavesFolder);
            }
        });
        if let Some(error) = &m.saves_error {
            theme::status_line(
                ui,
                &format!("Could not list the save copies: {error}"),
                theme::Tone::Error,
            );
        }
    });
    ui.add_space(6.0);
    let restore_blocked = busy.or_else(|| {
        m.status
            .as_ref()
            .is_some_and(|s| s.game_running)
            .then(|| "the game is running".to_string())
    });
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if m.save_copies.is_empty() {
                ui.label(RichText::new("No save copies yet.").color(theme::TEXT_MUTED));
            }
            for copy in &m.save_copies {
                egui::Frame::new()
                    .fill(theme::SURFACE)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(format_stamp(&copy.timestamp)).strong());
                                ui.label(describe_copy(copy));
                                ui.label(
                                    RichText::new(format!(
                                        "{} files, {}",
                                        copy.file_count,
                                        format_bytes(copy.total_bytes)
                                    ))
                                    .color(theme::TEXT_MUTED)
                                    .small(),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if gated(
                                        ui,
                                        egui::Button::new("Restore"),
                                        restore_blocked.as_deref(),
                                        "Restore",
                                    ) {
                                        out.push(Action::AskRestore(copy.name.clone()));
                                    }
                                },
                            );
                        });
                    });
            }
        });
}
