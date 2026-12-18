//! Modal confirmations and the on-demand Activity Log drawer.

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Modal, RichText, ScrollArea, Stroke,
};

use super::{Action, Dialog, Model};
use crate::theme::{self, Tone};

pub const RESTORE_TEXT: &str = "Your current saves will be copied first before restoring.";
pub const UNINSTALL_STEP1_TEXT: &str =
    "This removes the game files that were installed by the launcher. Your saves are kept.";
pub const UNINSTALL_STEP2_TEXT: &str = "Also remove the launcher's own files?";

fn modal_frame() -> Frame {
    Frame::new()
        .fill(theme::CARD)
        .stroke(Stroke::new(1.5, theme::BRONZE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(16))
}

fn log_tone_color(tone: Tone) -> Color32 {
    match tone {
        Tone::Ok => theme::OK,
        Tone::Warn => theme::WARN,
        Tone::Error => theme::ERR,
        Tone::Info => theme::PARCHMENT,
        Tone::Muted => theme::MUTED,
    }
}

pub fn show(ctx: &egui::Context, m: &Model, out: &mut Vec<Action>) {
    if let Some(dialog) = &m.dialog {
        show_confirmation(ctx, m, dialog, out);
    } else if m.log_open {
        show_activity_log(ctx, m, out);
    }
}

fn show_confirmation(ctx: &egui::Context, m: &Model, dialog: &Dialog, out: &mut Vec<Action>) {
    let response = Modal::new(egui::Id::new("launcher_dialog"))
        .frame(modal_frame())
        .backdrop_color(Color32::from_black_alpha(160))
        .show(ctx, |ui| {
            ui.set_width(380.0);
            match dialog {
                Dialog::RestoreConfirm(name) => {
                    ui.label(
                        RichText::new("Restore saves?")
                            .color(theme::GOLD)
                            .size(18.0)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(RESTORE_TEXT).color(theme::PARCHMENT));
                    ui.label(RichText::new(name).color(theme::MUTED).small());
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary_button("Restore")).clicked() {
                            out.push(Action::ConfirmRestore);
                        }
                        if ui.button("Cancel").clicked() {
                            out.push(Action::CancelDialog);
                        }
                    });
                }
                Dialog::UninstallStep1 => {
                    ui.label(
                        RichText::new(format!("Uninstall {}?", m.brand.display_name))
                            .color(theme::GOLD)
                            .size(18.0)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(UNINSTALL_STEP1_TEXT).color(theme::PARCHMENT));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::danger_button("Uninstall")).clicked() {
                            out.push(Action::ConfirmUninstall);
                        }
                        if ui.button("Cancel").clicked() {
                            out.push(Action::CancelDialog);
                        }
                    });
                }
                Dialog::UninstallStep2 => {
                    ui.label(
                        RichText::new("Uninstalled")
                            .color(theme::GOLD)
                            .size(18.0)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(UNINSTALL_STEP2_TEXT).color(theme::PARCHMENT));
                    ui.label(
                        RichText::new(
                            "The launcher closes afterwards. Your saves stay where they are.",
                        )
                        .color(theme::MUTED),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(theme::danger_button("Remove launcher files"))
                            .clicked()
                        {
                            out.push(Action::ConfirmCleanup);
                        }
                        if ui.button("Keep launcher").clicked() {
                            out.push(Action::KeepLauncherFiles);
                        }
                    });
                }
            }
        });
    if response.should_close() {
        out.push(if matches!(dialog, Dialog::UninstallStep2) {
            Action::KeepLauncherFiles
        } else {
            Action::CancelDialog
        });
    }
}

fn show_activity_log(ctx: &egui::Context, m: &Model, out: &mut Vec<Action>) {
    let response = Modal::new(egui::Id::new("activity_log_modal"))
        .frame(modal_frame())
        .backdrop_color(Color32::from_black_alpha(160))
        .show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Activity Log")
                        .color(theme::GOLD)
                        .size(17.0)
                        .strong(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        out.push(Action::SetLogOpen(false));
                    }
                });
            });
            ui.add_space(6.0);
            Frame::new()
                .fill(theme::BG)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt("activity_log_scroll")
                        .max_height(340.0)
                        .min_scrolled_height(180.0)
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if m.log.is_empty() {
                                ui.label(
                                    RichText::new("No activity yet.")
                                        .color(theme::MUTED)
                                        .monospace(),
                                );
                            }
                            for line in &m.log {
                                ui.label(
                                    RichText::new(&line.text)
                                        .color(log_tone_color(line.tone))
                                        .monospace(),
                                );
                            }
                        });
                });
        });
    if response.should_close() {
        out.push(Action::SetLogOpen(false));
    }
}
