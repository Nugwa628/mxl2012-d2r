//! Saves tab: the automatic save copies, Backup now, Restore and Open folder.

use egui::{CornerRadius, Frame, Margin, RichText, ScrollArea, Stroke, Ui};

use super::{card, describe_copy, format_bytes, format_stamp, gated, Action, Model};
use crate::theme::{self, Tone};

pub fn show(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let busy = m.busy.map(|op| format!("{} is in progress", op.label()));
    card(ui, "Save copies", |ui| {
        ui.label(
            RichText::new("A copy of your characters and stashes is made before every update, every Play and every restore.")
                .color(theme::MUTED),
        );
        ui.add_space(4.0);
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
            if !m.save_copies.is_empty() {
                let count = m.save_copies.len();
                let noun = if count == 1 { "copy" } else { "copies" };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{count} {noun}"))
                            .color(theme::MUTED)
                            .small(),
                    );
                });
            }
        });
        if let Some(error) = &m.saves_error {
            ui.add_space(4.0);
            theme::status_line(
                ui,
                &format!("Could not list the save copies: {error}"),
                Tone::Error,
            );
        }
        if m.status.as_ref().is_some_and(|s| s.game_running) {
            ui.add_space(4.0);
            theme::status_line(
                ui,
                "Close the game before restoring a save copy.",
                Tone::Warn,
            );
        }
    });
    ui.add_space(10.0);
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
                Frame::new()
                    .fill(theme::CARD)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(16, 14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("No save copies yet.")
                                .color(theme::GOLD)
                                .strong(),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(
                                "Use Backup now above, or start or update the game to create one automatically.",
                            )
                            .color(theme::MUTED),
                        );
                    });
                return;
            }
            for (idx, copy) in m.save_copies.iter().enumerate() {
                if idx > 0 {
                    ui.add_space(6.0);
                }
                Frame::new()
                    .fill(theme::CARD)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format_stamp(&copy.timestamp))
                                        .color(theme::GOLD)
                                        .strong(),
                                );
                                ui.label(RichText::new(describe_copy(copy)).color(theme::TEXT));
                                ui.label(
                                    RichText::new(format!(
                                        "{} files, {}",
                                        copy.file_count,
                                        format_bytes(copy.total_bytes)
                                    ))
                                    .color(theme::MUTED)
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
