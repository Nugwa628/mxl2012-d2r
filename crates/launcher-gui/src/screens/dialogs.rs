//! Modal confirmations: restore a save copy, and the two uninstall steps.

use egui::{Modal, RichText};

use super::{Action, Dialog, Model};
use crate::theme;

pub const RESTORE_TEXT: &str = "Your current saves will be copied first before restoring.";
pub const UNINSTALL_STEP1_TEXT: &str =
    "This removes the game files that were installed by the launcher. Your saves are kept.";
pub const UNINSTALL_STEP2_TEXT: &str = "Also remove the launcher's own files?";

pub fn show(ctx: &egui::Context, m: &Model, out: &mut Vec<Action>) {
    let Some(dialog) = &m.dialog else { return };
    let response = Modal::new(egui::Id::new("launcher_dialog")).show(ctx, |ui| {
        ui.set_width(380.0);
        match dialog {
            Dialog::RestoreConfirm(name) => {
                ui.heading("Restore saves?");
                ui.label(RESTORE_TEXT);
                ui.label(RichText::new(name).color(theme::TEXT_MUTED).small());
                ui.add_space(8.0);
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
                ui.heading(format!("Uninstall {}?", m.brand.display_name));
                ui.label(UNINSTALL_STEP1_TEXT);
                ui.add_space(8.0);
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
                ui.heading("Uninstalled");
                ui.label(UNINSTALL_STEP2_TEXT);
                ui.label(
                    RichText::new(
                        "The launcher closes afterwards. Your saves stay where they are.",
                    )
                    .color(theme::TEXT_MUTED),
                );
                ui.add_space(8.0);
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
