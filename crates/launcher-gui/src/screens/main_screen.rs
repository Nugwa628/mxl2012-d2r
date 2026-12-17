//! Main tab (spec 11.3): folders, versions, actions, progress and the log.

use std::path::PathBuf;

use egui::{ComboBox, ProgressBar, RichText, ScrollArea, TextEdit, Ui};
use launcher_core::types::{RunnerChoice, WinePrefix};

use super::{card, gated, Action, Model};
use crate::theme::{self, Tone};

pub fn show(ui: &mut Ui, m: &mut Model, out: &mut Vec<Action>) {
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(error) = &m.status_error {
                theme::status_line(
                    ui,
                    &format!("Could not read the launcher status: {error}"),
                    Tone::Error,
                );
            }
            game_card(ui, m, out);
            if m.show_linux_section() {
                linux_card(ui, m, out);
            }
            install_card(ui, m, out);
            actions(ui, m, out);
            progress(ui, m);
            log_panel(ui, m);
        });
}

fn game_card(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    card(ui, "Diablo II: Resurrected", |ui| {
        let current = m
            .status
            .as_ref()
            .and_then(|s| s.d2r.as_ref())
            .map(|d| d.path.clone());
        let mut choices: Vec<(PathBuf, String)> = m
            .detection
            .installs
            .iter()
            .map(|i| {
                (
                    i.path.clone(),
                    format!("{} ({})", i.path.display(), i.source),
                )
            })
            .collect();
        if let Some(path) = &current {
            if !choices.iter().any(|(p, _)| p == path) {
                choices.push((path.clone(), path.display().to_string()));
            }
        }
        let selected = current
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Not found".into());
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!m.is_busy(), |ui| {
                ComboBox::from_id_salt("game_dir")
                    .width(460.0)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (path, label) in &choices {
                            if ui
                                .selectable_label(current.as_ref() == Some(path), label)
                                .clicked()
                            {
                                out.push(Action::SelectGameDir(path.clone()));
                            }
                        }
                    });
                if ui.button("Browse...").clicked() {
                    out.push(Action::BrowseGameDir);
                }
            });
        });
        let info_tone = if current.is_some() {
            Tone::Muted
        } else {
            Tone::Warn
        };
        theme::status_line(ui, &m.d2r_info(), info_tone);
        let (line, tone) = m.sign_in_line();
        theme::status_line(ui, &line, tone);
    });
}

fn prefix_label(p: &WinePrefix) -> String {
    let game = if p.has_d2r { ", game found" } else { "" };
    format!("{} ({}{game})", p.path.display(), p.source)
}

fn linux_card(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    card(ui, "Wine prefix and runner", |ui| {
        let enabled = !m.is_busy();
        let chosen_prefix = m.settings.prefix.clone();
        let prefix_text = match &chosen_prefix {
            None => "Automatic".to_string(),
            Some(p) => m
                .detection
                .prefixes
                .iter()
                .find(|d| d.path == *p)
                .map(prefix_label)
                .unwrap_or_else(|| p.display().to_string()),
        };
        ui.horizontal(|ui| {
            ui.add_enabled_ui(enabled, |ui| {
                ui.label("Prefix");
                ComboBox::from_id_salt("prefix")
                    .width(420.0)
                    .selected_text(prefix_text)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(chosen_prefix.is_none(), "Automatic")
                            .clicked()
                        {
                            out.push(Action::SelectPrefix(None));
                        }
                        for p in &m.detection.prefixes {
                            if ui
                                .selectable_label(
                                    chosen_prefix.as_ref() == Some(&p.path),
                                    prefix_label(p),
                                )
                                .clicked()
                            {
                                out.push(Action::SelectPrefix(Some(p.path.clone())));
                            }
                        }
                    });
            });
        });

        let chosen_runner = m.selected_runner();
        let runner_text = match &chosen_runner {
            RunnerChoice::Auto => "Automatic".to_string(),
            RunnerChoice::Kind(kind) => kind.to_string(),
            RunnerChoice::Explicit { kind, path } => m
                .detection
                .runners
                .iter()
                .find(|r| r.kind == *kind && r.path == *path)
                .map(|r| format!("{} - {}", r.kind, r.name))
                .unwrap_or_else(|| chosen_runner.to_string()),
        };
        ui.horizontal(|ui| {
            ui.add_enabled_ui(enabled, |ui| {
                ui.label("Runner");
                ComboBox::from_id_salt("runner")
                    .width(420.0)
                    .selected_text(runner_text)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(chosen_runner == RunnerChoice::Auto, "Automatic")
                            .clicked()
                        {
                            out.push(Action::SelectRunner(RunnerChoice::Auto));
                        }
                        for r in &m.detection.runners {
                            let choice = RunnerChoice::Explicit {
                                kind: r.kind,
                                path: r.path.clone(),
                            };
                            if ui
                                .selectable_label(
                                    chosen_runner == choice,
                                    format!("{} - {}", r.kind, r.name),
                                )
                                .clicked()
                            {
                                out.push(Action::SelectRunner(choice));
                            }
                        }
                    });
                if ui
                    .button("Set up prefix")
                    .on_hover_text("Prepare the selected Wine prefix for the game")
                    .clicked()
                {
                    out.push(Action::SetupPrefix);
                }
            });
        });
        for warning in &m.detection.warnings {
            theme::status_line(ui, &format!("Note: {}", warning.message), Tone::Warn);
        }
    });
}

fn install_card(ui: &mut Ui, m: &mut Model, out: &mut Vec<Action>) {
    card(ui, "Installation", |ui| {
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!m.is_busy(), |ui| {
                let response =
                    ui.add(TextEdit::singleline(&mut m.install_dir_edit).desired_width(460.0));
                if response.lost_focus() {
                    let typed = PathBuf::from(m.install_dir_edit.trim());
                    let changed = m.status.as_ref().is_some_and(|s| s.install_dir != typed);
                    if changed && !typed.as_os_str().is_empty() {
                        out.push(Action::SetInstallDir(typed));
                    }
                }
                if ui.button("Browse...").clicked() {
                    out.push(Action::BrowseInstallDir);
                }
            });
        });
        let Some(status) = &m.status else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading...");
            });
            return;
        };
        ui.horizontal_wrapped(|ui| {
            let installed = status
                .installed_version
                .as_deref()
                .unwrap_or("not installed");
            ui.label(format!("Installed: {installed}"));
            match &status.available {
                Some(a) => {
                    ui.label(format!("Available: {} ({})", a.version, a.name));
                    if !a.complete {
                        theme::badge(ui, "Test package", Tone::Warn);
                    }
                }
                None => {
                    ui.label("Available: unknown");
                }
            }
        });
        if let Some(reason) = &status.offline_reason {
            theme::status_line(
                ui,
                &format!("Could not check for updates: {reason}"),
                Tone::Warn,
            );
        }
        if status.foreign_install {
            theme::status_line(
                ui,
                "This folder belongs to another product; choose a different install folder.",
                Tone::Error,
            );
        }
        if status.game_running {
            theme::status_line(ui, "The game is running.", Tone::Info);
        }
    });
}

fn actions(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let install = m.install_blocked();
        if gated(
            ui,
            theme::primary_button(m.install_label()),
            install.as_deref(),
            m.install_label(),
        ) {
            out.push(Action::Install);
        }
        let play = m.play_blocked();
        if gated(ui, theme::primary_button("Play"), play.as_deref(), "Play") {
            out.push(Action::Play);
        }
        let repair = m.repair_blocked();
        if gated(ui, egui::Button::new("Repair"), repair.as_deref(), "Repair") {
            out.push(Action::Repair);
        }
        let verify = m.verify_blocked();
        if gated(
            ui,
            egui::Button::new("Verify data"),
            verify.as_deref(),
            "Verify data",
        ) {
            out.push(Action::VerifyData);
        }
        if m.stop_visible() {
            let blocked =
                (!m.stop_enabled()).then(|| "this step cannot be interrupted".to_string());
            if gated(ui, theme::danger_button("Stop"), blocked.as_deref(), "Stop") {
                out.push(Action::Stop);
            }
        }
    });
}

fn progress(ui: &mut Ui, m: &Model) {
    let Some(op) = m.busy else { return };
    ui.add_space(4.0);
    let stage = if m.stage.is_empty() {
        op.label().to_string()
    } else {
        m.stage.clone()
    };
    match &m.progress {
        Some(p) if p.fraction().is_some() => {
            let text = if p.label.is_empty() {
                stage
            } else {
                format!("{stage}: {} / {} {}", p.done, p.total, p.label)
            };
            ui.add(
                ProgressBar::new(p.fraction().unwrap_or(0.0))
                    .text(text)
                    .animate(true),
            );
        }
        _ => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(stage);
            });
        }
    }
}

fn log_panel(ui: &mut Ui, m: &Model) {
    ui.add_space(6.0);
    ui.label(RichText::new("Log").color(theme::TEXT_MUTED));
    egui::Frame::new()
        .fill(theme::BACKGROUND)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt("log")
                .max_height(190.0)
                .min_scrolled_height(120.0)
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if m.log.is_empty() {
                        ui.label(
                            RichText::new("Nothing yet.")
                                .color(theme::TEXT_MUTED)
                                .monospace(),
                        );
                    }
                    for line in &m.log {
                        ui.label(
                            RichText::new(&line.text)
                                .color(line.tone.color())
                                .monospace(),
                        );
                    }
                });
        });
}
