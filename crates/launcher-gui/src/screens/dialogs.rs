//! Modal confirmations and the on-demand Activity Log drawer.

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Modal, RichText, ScrollArea, Stroke,
};

use launcher_core::game_end::GameEnd;

use super::{Action, Dialog, Model};
use crate::theme::{self, Tone};

pub const RESTORE_TEXT: &str = "Your current saves will be copied first before restoring.";
pub const UNINSTALL_STEP1_TEXT: &str =
    "This removes the game files that were installed by the launcher. Your saves are kept.";
pub const UNINSTALL_STEP2_TEXT: &str = "Also remove the launcher's own files?";

pub const SIGN_IN_TEXT: &str = "Diablo II: Resurrected could not confirm your Battle.net sign-in. \
    Start Diablo II: Resurrected once from Battle.net, sign in, then press Play again.";
pub const SIGN_IN_LINUX_TEXT: &str =
    "On Linux, also choose your Battle.net prefix in Settings.";
pub const GAME_FAILED_TITLE: &str = "The game closed unexpectedly";
pub const GAME_FAILED_TEXT: &str = "Press Play again. \
    If it happens again, look at the game's log: press Log, then Open Logs Folder.";

/// What happened and what to do, or `None` after a normal exit.
pub fn game_end_text(end: GameEnd, windows: bool) -> Option<String> {
    match end {
        GameEnd::Closed => None,
        GameEnd::SignIn if windows => Some(SIGN_IN_TEXT.to_owned()),
        GameEnd::SignIn => Some(format!("{SIGN_IN_TEXT} {SIGN_IN_LINUX_TEXT}")),
        GameEnd::Failed => Some(GAME_FAILED_TEXT.to_owned()),
    }
}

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
                Dialog::GameEnded(end) => {
                    let title = match end {
                        GameEnd::SignIn => "Battle.net sign-in needed",
                        _ => GAME_FAILED_TITLE,
                    };
                    ui.label(RichText::new(title).color(theme::GOLD).size(18.0).strong());
                    ui.add_space(4.0);
                    if let Some(text) = game_end_text(*end, m.platform_is_windows) {
                        ui.label(RichText::new(text).color(theme::PARCHMENT));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary_button("OK")).clicked() {
                            out.push(Action::CancelDialog);
                        }
                        if *end == GameEnd::Failed && ui.button("Open Logs Folder").clicked() {
                            out.push(Action::OpenLauncherLogs);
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
                    if ui
                        .button("Open Logs Folder")
                        .on_hover_text("Open the launcher logs folder")
                        .clicked()
                    {
                        out.push(Action::OpenLauncherLogs);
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use egui::{Pos2, Rect, Shape};
    use launcher_core::brand::Brand;

    use super::*;

    fn test_brand() -> Brand {
        Brand::from_str(
            r#"{
                "schemaVersion": 1, "productId": "example-mod", "displayName": "Example Mod",
                "launcherName": "Example Mod Launcher", "exeBaseName": "Example-Mod-Launcher",
                "userAgent": "Example-Mod-Launcher", "site": "https://example.invalid/example-mod/",
                "defaultChannel": "stable", "channels": ["stable"], "dataFolder": "example-mod-launcher",
                "installFolder": "Example Mod", "archiveBase": "example-mod", "requiredMods": ["example-mod"],
                "links": { "homepage": "https://example.invalid/", "issues": "", "source": "" }
            }"#,
        )
        .unwrap()
    }

    fn find_text_center(shape: &Shape, exact: &str) -> Option<Pos2> {
        match shape {
            Shape::Text(text) if text.galley.job.text == exact => {
                Some(text.pos + text.galley.rect.center().to_vec2())
            }
            Shape::Vec(shapes) => shapes.iter().find_map(|s| find_text_center(s, exact)),
            _ => None,
        }
    }

    fn click_dialog_button(model: &Model, label: &str) -> Vec<Action> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 640.0));
        let mut actions = Vec::new();
        let mut button_pos = None;
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |_ui| {
                    show(&ctx, model, &mut actions);
                },
            );
            output.textures_delta.clear();
            button_pos = output
                .shapes
                .iter()
                .find_map(|c| find_text_center(&c.shape, label));
        }
        let pos = button_pos.unwrap_or_else(|| panic!("dialog button {label:?} not found"));
        actions.clear();
        for pressed in [true, false] {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |_ui| {
                    show(&ctx, model, &mut actions);
                },
            );
            output.textures_delta.clear();
        }
        actions
    }

    #[test]
    fn game_end_dialog_explains_and_offers_the_logs_only_for_other_failures() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.dialog = Some(Dialog::GameEnded(GameEnd::Failed));
        assert_eq!(
            click_dialog_button(&model, "Open Logs Folder"),
            vec![Action::OpenLauncherLogs]
        );
        model.dialog = Some(Dialog::GameEnded(GameEnd::SignIn));
        assert_eq!(click_dialog_button(&model, "OK"), vec![Action::CancelDialog]);

        assert_eq!(game_end_text(GameEnd::Closed, true), None);
        assert_eq!(game_end_text(GameEnd::SignIn, true).unwrap(), SIGN_IN_TEXT);
        for windows in [true, false] {
            for end in [GameEnd::SignIn, GameEnd::Failed] {
                let text = game_end_text(end, windows).unwrap();
                assert!(!text.contains("--") && !text.contains("cookie"), "{text}");
                assert!(!text.contains("  "), "{text}");
            }
        }
    }

    #[test]
    fn activity_log_modal_open_logs_folder_and_close_emit_actions() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.log_open = true;
        model.push_log(Tone::Info, "Started launcher.");

        assert_eq!(
            click_dialog_button(&model, "Open Logs Folder"),
            vec![Action::OpenLauncherLogs]
        );
        assert_eq!(
            click_dialog_button(&model, "Close"),
            vec![Action::SetLogOpen(false)]
        );
    }
}
