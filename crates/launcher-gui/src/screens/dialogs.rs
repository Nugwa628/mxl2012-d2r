//! Modal confirmations and the on-demand Activity Log drawer.

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Modal, RichText, ScrollArea, Stroke,
    TextEdit, Ui,
};

use launcher_core::game_end::GameEnd;
use launcher_core::report::{CrashReport, MAX_PLAYER_TEXT};
use launcher_core::send::KEPT_DAYS;

use super::{Action, Dialog, Model, ReportTask};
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

pub const CRASH_TEXT: &str = "The game crashed.";
pub const CRASH_QUESTION: &str = "The game crashed. Create a report?";
pub const REPORT_TEXT_QUESTION: &str = "What were you doing when it happened?";
pub const REPORT_PRIVACY_TEXT: &str = "The report is one zip file with the game's logs. Your user name, addresses, account \
    names and passwords are taken out. Nothing is sent: you decide who gets the file.";
pub const REPORT_PRIVACY_SEND_TEXT: &str = "The report is one zip file with the game's logs. Your user name, addresses, \
    account names and passwords are taken out. Nothing is sent until you press Send.";
pub const REPORT_CHANNEL_TEXT: &str = "Drag this file into our Discord";
pub const REPORT_CHANNEL_INSTEAD_TEXT: &str = "Or drag this file into our Discord yourself";

/// What the player agrees to by pressing Send.
pub fn send_consent_text() -> String {
    format!(
        "The file above is uploaded to our server and posted in a private Discord channel of the team. It holds the game's \
         logs, your system and graphics card, and what you wrote. Names of your user, computer and accounts, addresses and \
         passwords were taken out automatically, but something can slip through: press Open to check. Character names stay \
         in. It is deleted after {KEPT_DAYS} days, or earlier if you press Delete."
    )
}

/// What happened and what to do, or `None` after a normal exit.
pub fn game_end_text(end: GameEnd, windows: bool) -> Option<String> {
    match end {
        GameEnd::Closed => None,
        GameEnd::SignIn if windows => Some(SIGN_IN_TEXT.to_owned()),
        GameEnd::SignIn => Some(format!("{SIGN_IN_TEXT} {SIGN_IN_LINUX_TEXT}")),
        GameEnd::Crashed => Some(CRASH_TEXT.to_owned()),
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

pub fn show(ctx: &egui::Context, m: &mut Model, out: &mut Vec<Action>) {
    if m.dialog == Some(Dialog::ReportAsk) {
        show_report_question(ctx, m, out);
    } else if let Some(Dialog::ReportReady(report)) = &m.dialog {
        show_report(ctx, m, report, out);
    } else if let Some(dialog) = &m.dialog {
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
                Dialog::ReportAsk | Dialog::ReportReady(_) => {}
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

fn report_modal(ctx: &egui::Context, title: &str, out: &mut Vec<Action>, add: impl FnOnce(&mut Ui, &mut Vec<Action>)) {
    let response = Modal::new(egui::Id::new("report_dialog"))
        .frame(modal_frame())
        .backdrop_color(Color32::from_black_alpha(160))
        .show(ctx, |ui| {
            ui.set_width(500.0);
            ui.label(RichText::new(title).color(theme::GOLD).size(18.0).strong());
            ui.add_space(4.0);
            add(ui, out);
        });
    if response.should_close() {
        out.push(Action::CancelDialog);
    }
}

fn show_report_question(ctx: &egui::Context, m: &mut Model, out: &mut Vec<Action>) {
    report_modal(ctx, "Create a report", out, |ui, out| {
        let can_send = !m.brand.links.report_upload.is_empty();
        let text = if can_send { REPORT_PRIVACY_SEND_TEXT } else { REPORT_PRIVACY_TEXT };
        ui.label(RichText::new(text).color(theme::PARCHMENT));
        ui.add_space(10.0);
        ui.label(RichText::new(format!("{REPORT_TEXT_QUESTION} (optional)")).color(theme::GOLD));
        ui.add(
            TextEdit::multiline(&mut m.report_text)
                .desired_width(f32::INFINITY)
                .desired_rows(5)
                .char_limit(MAX_PLAYER_TEXT),
        );
        ui.add_space(10.0);
        let busy = m.busy_reason();
        ui.horizontal(|ui| {
            if super::gated(ui, theme::primary_button("Create report"), busy.as_deref(), "Create report") {
                out.push(Action::CreateReport);
            }
            if ui.button("Cancel").clicked() {
                out.push(Action::CancelDialog);
            }
        });
    });
}

/// The question, the progress or the result of sending this report.
fn show_send(ui: &mut Ui, m: &Model, report: &CrashReport, out: &mut Vec<Action>) {
    ui.separator();
    ui.add_space(4.0);
    let notice = m.report_notice.as_ref().filter(|(path, ..)| *path == report.path);
    let mine = match &m.report_task {
        Some(ReportTask::Sending { path, progress }) if *path == report.path => {
            ui.label(RichText::new("Sending the report...").color(theme::PARCHMENT));
            ui.horizontal(|ui| {
                let bar = egui::ProgressBar::new(progress.fraction().unwrap_or(0.0)).desired_width(380.0).fill(theme::BRONZE);
                ui.add(bar);
                if ui.button("Cancel").clicked() {
                    out.push(Action::StopReport);
                }
            });
            true
        }
        Some(ReportTask::Deleting(path)) if *path == report.path => {
            ui.label(RichText::new("Deleting the report...").color(theme::PARCHMENT));
            true
        }
        _ => false,
    };
    if mine {
        return;
    }
    if let Some((_, text, tone)) = notice {
        ui.add(egui::Label::new(RichText::new(text).color(tone.color())).wrap());
    }
    let busy = m.report_task.is_some().then_some("another report is on its way");
    if let Some(sent) = m.sent_report(&report.path) {
        ui.label(RichText::new(format!("Sent. Your code: {}", sent.code)).color(theme::OK).size(16.0).strong());
        let until = launcher_core::send::deleted_on(sent.at);
        let text = format!(
            "Tell us this code when you write to us about it. The report is deleted on {until}. The code stays in Settings \
             until then."
        );
        ui.label(RichText::new(text).color(theme::MUTED));
        if super::gated(ui, egui::Button::new("Delete this report"), busy, "Deleting") {
            out.push(Action::DeleteReport(report.path.clone()));
        }
    } else {
        if notice.is_none() {
            let question = format!("Send this report to the {} team?", m.brand.display_name);
            ui.label(RichText::new(question).color(theme::GOLD).strong());
            ui.label(RichText::new(send_consent_text()).color(theme::PARCHMENT));
        }
        let label = if notice.is_some() { "Try again" } else { "Send" };
        if notice.is_none_or(|(.., tone)| *tone != Tone::Ok) && super::gated(ui, theme::primary_button(label), busy, "Sending") {
            out.push(Action::SendReport(report.path.clone()));
        }
    }
}

fn show_report(ctx: &egui::Context, m: &Model, report: &CrashReport, out: &mut Vec<Action>) {
    report_modal(ctx, "The report is ready", out, |ui, out| {
        let name = report.path.file_name().unwrap_or_default().to_string_lossy();
        ui.label(RichText::new(name).color(theme::PARCHMENT).strong());
        let size = super::format_bytes(report.size);
        ui.label(RichText::new(format!("{size}. It is in this folder:")).color(theme::MUTED));
        let folder = launcher_core::platform_win::plain_path(report.path.parent().unwrap_or(&report.path));
        ui.add(egui::Label::new(RichText::new(folder).color(theme::MUTED).small()).wrap());
        ui.add_space(6.0);
        ui.label(RichText::new("What is in it:").color(theme::GOLD));
        ScrollArea::vertical()
            .id_salt("report_files")
            .max_height(if m.brand.links.report_upload.is_empty() { 170.0 } else { 70.0 })
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for file in &report.files {
                    let line = format!("{}  ({})", file.name, super::format_bytes(file.size));
                    ui.label(RichText::new(line).color(theme::PARCHMENT).monospace().small());
                }
                for (name, why) in &report.left_out {
                    let line = format!("{name} was left out: {why}");
                    ui.add(egui::Label::new(RichText::new(line).color(theme::WARN).small()).wrap());
                }
            });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Open").on_hover_text("Look at the files before you send them").clicked() {
                out.push(Action::OpenReport(report.path.clone()));
            }
            if ui.button("Show in folder").clicked() {
                out.push(Action::ShowReport(report.path.clone()));
            }
        });
        if !m.brand.links.report_upload.is_empty() {
            ui.add_space(6.0);
            show_send(ui, m, report, out);
        }
        let channel = &m.brand.links.report_channel;
        if !channel.is_empty() && m.sent_report(&report.path).is_none() {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let (text, button) = if m.brand.links.report_upload.is_empty() {
                    (RichText::new(REPORT_CHANNEL_TEXT).color(theme::GOLD).strong(), theme::primary_button("Open Discord"))
                } else {
                    (RichText::new(REPORT_CHANNEL_INSTEAD_TEXT).color(theme::MUTED), egui::Button::new("Open Discord"))
                };
                ui.label(text);
                if ui.add(button).on_hover_text(channel).clicked() {
                    out.push(Action::OpenLink(channel.clone()));
                }
            });
        }
        ui.add_space(8.0);
        if ui.button("Close").clicked() {
            out.push(Action::CancelDialog);
        }
    });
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

    fn draw(ctx: &egui::Context, model: &mut Model, events: Vec<egui::Event>, actions: &mut Vec<Action>) -> Vec<egui::epaint::ClippedShape> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 640.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |_ui| show(ctx, model, actions));
        output.textures_delta.clear();
        output.shapes
    }

    fn find_button(ctx: &egui::Context, model: &mut Model, label: &str) -> Option<Pos2> {
        draw(ctx, model, Vec::new(), &mut Vec::new());
        draw(ctx, model, Vec::new(), &mut Vec::new()).iter().find_map(|c| find_text_center(&c.shape, label))
    }

    fn find_dialog_button(model: &mut Model, label: &str) -> Option<Pos2> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        find_button(&ctx, model, label)
    }

    fn click_dialog_button(model: &mut Model, label: &str) -> Vec<Action> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let pos = find_button(&ctx, model, label).unwrap_or_else(|| panic!("dialog button {label:?} not found"));
        let mut actions = Vec::new();
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            let modifiers = egui::Modifiers::NONE;
            let events = vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button, pressed, modifiers }];
            draw(&ctx, model, events, &mut actions);
        }
        actions
    }

    #[test]
    fn game_end_dialog_explains_and_offers_the_logs_only_for_other_failures() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.dialog = Some(Dialog::GameEnded(GameEnd::Failed));
        assert_eq!(
            click_dialog_button(&mut model, "Open Logs Folder"),
            vec![Action::OpenLauncherLogs]
        );
        model.dialog = Some(Dialog::GameEnded(GameEnd::SignIn));
        assert_eq!(click_dialog_button(&mut model, "OK"), vec![Action::CancelDialog]);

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
    fn the_report_dialogs_offer_each_step() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.dialog = Some(Dialog::ReportAsk);
        assert_eq!(click_dialog_button(&mut model, "Create report"), vec![Action::CreateReport]);
        assert_eq!(click_dialog_button(&mut model, "Cancel"), vec![Action::CancelDialog]);

        let path = PathBuf::from("/data/logs/EX-report-20261225-101500.zip");
        let file = launcher_core::report::ReportFile { name: "report.txt".into(), size: 10 };
        model.dialog = Some(Dialog::ReportReady(CrashReport {
            path: path.clone(),
            size: 10,
            files: vec![file],
            left_out: vec![("perf-log.txt".into(), "not a text file".into())],
        }));
        assert_eq!(click_dialog_button(&mut model, "Open"), vec![Action::OpenReport(path.clone())]);
        assert_eq!(click_dialog_button(&mut model, "Show in folder"), vec![Action::ShowReport(path)]);
        assert_eq!(click_dialog_button(&mut model, "Close"), vec![Action::CancelDialog]);
        assert!(find_dialog_button(&mut model, "Open Discord").is_none(), "no link, no button");
        model.brand.links.report_channel = "https://chat.example.invalid/x".into();
        assert_eq!(
            click_dialog_button(&mut model, "Open Discord"),
            vec![Action::OpenLink("https://chat.example.invalid/x".into())]
        );
    }

    #[test]
    fn send_is_offered_only_with_an_upload_address_and_follows_the_report() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        let path = PathBuf::from("/data/logs/EX-report-20261225-101500.zip");
        let report = CrashReport { path: path.clone(), size: 10, files: Vec::new(), left_out: Vec::new() };
        model.dialog = Some(Dialog::ReportReady(report));
        for label in ["Send", "Try again", "Delete this report"] {
            assert!(find_dialog_button(&mut model, label).is_none(), "{label}");
        }
        model.dialog = Some(Dialog::ReportAsk);
        assert!(find_dialog_button(&mut model, REPORT_PRIVACY_TEXT).is_some());

        model.brand.links.report_upload = "https://example.invalid/reports/".into();
        assert!(find_dialog_button(&mut model, REPORT_PRIVACY_SEND_TEXT).is_some());
        let report = CrashReport { path: path.clone(), size: 10, files: Vec::new(), left_out: Vec::new() };
        model.dialog = Some(Dialog::ReportReady(report));
        assert!(find_dialog_button(&mut model, "Send this report to the Example Mod team?").is_some());
        let consent = send_consent_text();
        assert!(consent.contains("Character names stay in.") && consent.contains("after 30 days") && !consent.contains("  "));
        assert!(find_dialog_button(&mut model, &consent).is_some());
        assert_eq!(click_dialog_button(&mut model, "Send"), vec![Action::SendReport(path.clone())]);

        let progress = crate::screens::Progress { done: 1, total: 2, ..Default::default() };
        model.report_task = Some(ReportTask::Sending { path: path.clone(), progress });
        assert_eq!(click_dialog_button(&mut model, "Cancel"), vec![Action::StopReport]);
        assert!(find_dialog_button(&mut model, "Send").is_none());

        model.report_news(crate::worker::ReportNews::SendFailed(path.clone(), "Too slow.".into()));
        assert!(find_dialog_button(&mut model, "The report was not sent. Too slow.").is_some());
        assert_eq!(click_dialog_button(&mut model, "Try again"), vec![Action::SendReport(path.clone())]);

        model.report_notice = None;
        let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_798_000_000);
        model.sent_reports = vec![launcher_core::send::SentReport { path: path.clone(), code: "EX-AAAA".into(), at }];
        assert!(find_dialog_button(&mut model, "Sent. Your code: EX-AAAA").is_some());
        assert_eq!(click_dialog_button(&mut model, "Delete this report"), vec![Action::DeleteReport(path.clone())]);

        model.report_task = Some(ReportTask::Deleting("/data/logs/other.zip".into()));
        assert!(click_dialog_button(&mut model, "Delete this report").is_empty(), "one at a time");
        model.report_news(crate::worker::ReportNews::Deleted(path, launcher_core::send::Deleted::Done));
        assert!(find_dialog_button(&mut model, "The report was deleted.").is_some());
        assert!(find_dialog_button(&mut model, "Send").is_none() && model.sent_reports.is_empty());
    }

    #[test]
    fn activity_log_modal_open_logs_folder_and_close_emit_actions() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.log_open = true;
        model.push_log(Tone::Info, "Started launcher.");

        assert_eq!(
            click_dialog_button(&mut model, "Open Logs Folder"),
            vec![Action::OpenLauncherLogs]
        );
        assert_eq!(
            click_dialog_button(&mut model, "Close"),
            vec![Action::SetLogOpen(false)]
        );
    }
}
