//! Settings tab: Linux Battle.net login, game and install paths, download, maintenance and about.

use std::path::PathBuf;

use egui::{ComboBox, RichText, ScrollArea, TextEdit, Ui};
use launcher_core::auth::AuthValueSource;
use launcher_core::types::{PlayMode, RunnerChoice, TransportVia, WinePrefix};

use super::model::linux_auth_status_label;
use super::{card, gated, Action, Model};
use crate::theme::{self, Tone};
use crate::worker::Op;

fn via_label(via: TransportVia) -> &'static str {
    match via {
        TransportVia::Auto => "Automatic",
        TransportVia::SevenZ => "7z archive",
        TransportVia::Objects => "Individual files",
    }
}

fn auth_source_tone(source: AuthValueSource) -> Tone {
    match source {
        AuthValueSource::Override | AuthValueSource::Saved => Tone::Info,
        AuthValueSource::Prefix => Tone::Ok,
        AuthValueSource::Missing => Tone::Muted,
    }
}

fn prefix_label(p: &WinePrefix) -> String {
    let game = if p.has_d2r { ", game found" } else { "" };
    format!("{} ({}{game})", p.path.display(), p.source)
}

fn linux_auth_card(ui: &mut Ui, m: &mut Model, busy: bool, out: &mut Vec<Action>) {
    let auth = m.detection.linux_auth.clone().unwrap_or_default();
    card(ui, "Linux Battle.net login", |ui| {
        egui::Grid::new("linux_auth_grid")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(ui, |ui| {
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
                ui.label("Battle.net prefix");
                ui.vertical(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        ComboBox::from_id_salt("settings_prefix")
                            .width(440.0)
                            .selected_text(prefix_text)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(chosen_prefix.is_none(), "Automatic")
                                    .clicked()
                                    && chosen_prefix.is_some()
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
                                        && chosen_prefix.as_ref() != Some(&p.path)
                                    {
                                        out.push(Action::SelectPrefix(Some(p.path.clone())));
                                    }
                                }
                            });
                    });
                    let prefix_note = if m.show_legacy_wine_controls() {
                        "Used to auto-detect Battle.net sign-in and run this legacy Windows install through Wine."
                    } else {
                        "Read-only — used to auto-detect cookie.bin and Machine GUID from your Battle.net install. The game runs natively on Linux."
                    };
                    ui.add(
                        egui::Label::new(RichText::new(prefix_note).small().color(theme::MUTED))
                            .wrap(),
                    );
                });
                ui.end_row();

                ui.label("Cookie file");
                ui.vertical(|ui| {
                    theme::badge(
                        ui,
                        linux_auth_status_label(auth.cookie_path),
                        auth_source_tone(auth.cookie_path),
                    );
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            let response = ui.add(
                                TextEdit::singleline(&mut m.cookie_path_edit)
                                    .hint_text("Auto-detected from prefix")
                                    .desired_width(340.0),
                            );
                            let typed = m.cookie_path_edit.trim().to_string();
                            let current = m
                                .settings
                                .cookie_path
                                .as_ref()
                                .map(|p| p.display().to_string());
                            let changed = if typed.is_empty() {
                                current.is_some()
                            } else {
                                current.as_deref() != Some(typed.as_str())
                            };
                            let browse_clicked = ui.button("Browse...").clicked();
                            let save_clicked =
                                ui.add_enabled(changed, egui::Button::new("Save")).clicked();
                            let clear_clicked = (!m.cookie_path_edit.is_empty()
                                || m.settings.cookie_path.is_some())
                                && ui.button("Clear").clicked();
                            if browse_clicked {
                                out.push(Action::BrowseCookiePath);
                            } else if clear_clicked {
                                out.push(Action::ClearCookiePath);
                            } else if (save_clicked || response.lost_focus()) && changed {
                                out.push(Action::SetCookiePath(typed));
                            }
                        });
                    });
                });
                ui.end_row();

                ui.label("Machine GUID");
                ui.vertical(|ui| {
                    theme::badge(
                        ui,
                        linux_auth_status_label(auth.machine_guid),
                        auth_source_tone(auth.machine_guid),
                    );
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            let response = ui.add(
                                TextEdit::singleline(&mut m.machine_guid_edit)
                                    .password(true)
                                    .hint_text("xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx")
                                    .desired_width(340.0),
                            );
                            let typed = m.machine_guid_edit.trim().to_string();
                            let current = m.settings.machine_guid.as_deref();
                            let changed = if typed.is_empty() {
                                current.is_some()
                            } else {
                                current != Some(typed.as_str())
                            };
                            let save_clicked =
                                ui.add_enabled(changed, egui::Button::new("Save")).clicked();
                            let clear_clicked = (!m.machine_guid_edit.is_empty()
                                || m.settings.machine_guid.is_some())
                                && ui.button("Clear").clicked();
                            if clear_clicked {
                                out.push(Action::ClearMachineGuid);
                            } else if (save_clicked || response.lost_focus()) && changed {
                                out.push(Action::SetMachineGuid(typed));
                            }
                        });
                    });
                });
                ui.end_row();

                ui.label("Volume serial");
                ui.vertical(|ui| {
                    theme::badge(
                        ui,
                        linux_auth_status_label(auth.volume_serial),
                        auth_source_tone(auth.volume_serial),
                    );
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            let response = ui.add(
                                TextEdit::singleline(&mut m.volume_serial_edit)
                                    .password(true)
                                    .hint_text("XXXXXXXX or XXXX-XXXX")
                                    .desired_width(220.0),
                            );
                            let typed = m.volume_serial_edit.trim().to_string();
                            let current = m.settings.volume_serial.as_deref();
                            let changed = if typed.is_empty() {
                                current.is_some()
                            } else {
                                current != Some(typed.as_str())
                            };
                            let save_clicked =
                                ui.add_enabled(changed, egui::Button::new("Save")).clicked();
                            let clear_clicked = (!m.volume_serial_edit.is_empty()
                                || m.settings.volume_serial.is_some())
                                && ui.button("Clear").clicked();
                            if clear_clicked {
                                out.push(Action::ClearVolumeSerial);
                            } else if (save_clicked || response.lost_focus()) && changed {
                                out.push(Action::SetVolumeSerial(typed));
                            }
                        });
                    });
                });
                ui.end_row();
            });
        if auth.volume_serial == AuthValueSource::Missing {
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "The serial could not be read from the prefix. Run ids.cmd or vol C: on Windows (or wine cmd /c ids.cmd) and enter the 8-digit hex serial.",
                )
                .color(theme::MUTED),
            );
        }
    });
}

const NO_D2R_FOLDER_HINT: &str = "No D2R folder detected \u{2014} use Browse...";

fn d2r_choices_hint(ui: &mut Ui) {
    ui.add_enabled(false, egui::Label::new(NO_D2R_FOLDER_HINT));
}

fn game_and_install_card(ui: &mut Ui, m: &mut Model, busy: bool, out: &mut Vec<Action>) {
    let show_legacy_wine = m.show_legacy_wine_controls();
    card(ui, "Game & Installation", |ui| {
        egui::Grid::new("game_install_grid")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(ui, |ui| {
                ui.label("D2R folder");
                ui.vertical(|ui| {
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
                        ui.add_enabled_ui(!busy, |ui| {
                            ComboBox::from_id_salt("settings_game_dir")
                                .width(440.0)
                                .selected_text(selected)
                                .show_ui(ui, |ui| {
                                    if choices.is_empty() {
                                        d2r_choices_hint(ui);
                                    }
                                    for (path, label) in &choices {
                                        if ui
                                            .selectable_label(current.as_ref() == Some(path), label)
                                            .clicked()
                                            && current.as_ref() != Some(path)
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
                    if let Some(err) = m.d2r_error() {
                        theme::status_line(ui, err, Tone::Error);
                    } else {
                        let info_tone = if current.is_some() {
                            Tone::Muted
                        } else {
                            Tone::Warn
                        };
                        theme::status_line(ui, &m.d2r_info(), info_tone);
                    }
                });
                ui.end_row();

                if show_legacy_wine {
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
                    ui.label("Wine runner");
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            ComboBox::from_id_salt("settings_runner")
                                .width(400.0)
                                .selected_text(runner_text)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(
                                            chosen_runner == RunnerChoice::Auto,
                                            "Automatic",
                                        )
                                        .clicked()
                                        && chosen_runner != RunnerChoice::Auto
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
                                            && chosen_runner != choice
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
                    ui.end_row();
                }

                ui.label("Install folder");
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            let response = ui.add(
                                TextEdit::singleline(&mut m.install_dir_edit).desired_width(360.0),
                            );
                            if response.lost_focus() {
                                let typed = PathBuf::from(m.install_dir_edit.trim());
                                let changed =
                                    m.status.as_ref().is_some_and(|s| s.install_dir != typed);
                                if changed && !typed.as_os_str().is_empty() {
                                    out.push(Action::SetInstallDir(typed));
                                }
                            }
                            if ui.button("Browse...").clicked() {
                                out.push(Action::BrowseInstallDir);
                            }
                        });
                        let open_blocked = m.open_install_folder_blocked();
                        let open_resp = ui.add_enabled(
                            open_blocked.is_none(),
                            egui::Button::new("Open Folder"),
                        );
                        if let Some(reason) = open_blocked {
                            open_resp.on_disabled_hover_text(format!(
                                "Open Folder is unavailable: {reason}"
                            ));
                        } else {
                            let open_resp = match m.install_dir() {
                                Some(dir) => {
                                    open_resp.on_hover_text(format!("Open {}", dir.display()))
                                }
                                None => open_resp,
                            };
                            if open_resp.clicked() {
                                out.push(Action::OpenInstallFolder);
                            }
                        }
                    });
                    if m.status.as_ref().is_some_and(|s| s.foreign_install) {
                        theme::status_line(
                            ui,
                            "This folder belongs to another product; choose a different install folder.",
                            Tone::Error,
                        );
                    }
                });
                ui.end_row();
            });

        if show_legacy_wine && !m.detection.warnings.is_empty() {
            ui.add_space(4.0);
            for warning in &m.detection.warnings {
                theme::status_line(ui, &format!("Note: {}", warning.message), Tone::Warn);
            }
        }
    });
}

fn realm_card(ui: &mut Ui, m: &Model, busy: bool, out: &mut Vec<Action>) {
    let Some(realm) = m.brand.realm.as_ref() else { return };
    card(ui, "Online realm", |ui| {
        ui.label(format!("{} ({})", realm.display_name(), realm.server()));
        ui.add_space(4.0);
        let current = m.play_mode();
        ui.add_enabled_ui(!busy, |ui| {
            for (mode, label) in [(PlayMode::Offline, "Play offline"), (PlayMode::Online, "Play online")] {
                if ui.radio(current == mode, label).clicked() && current != mode {
                    out.push(Action::SetPlayMode(mode));
                }
            }
        });
    });
}

fn download_card(ui: &mut Ui, m: &mut Model, busy: bool, out: &mut Vec<Action>) {
    card(ui, "Download", |ui| {
        egui::Grid::new("settings_grid")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(ui, |ui| {
                ui.label("Site");
                ui.add_enabled_ui(!busy, |ui| {
                    let response =
                        ui.add(TextEdit::singleline(&mut m.site_edit).desired_width(460.0));
                    if response.lost_focus() {
                        let typed = m.site_edit.trim().to_string();
                        let current = m
                            .settings
                            .site
                            .clone()
                            .or_else(|| m.status.as_ref().map(|s| s.site.clone()));
                        if !typed.is_empty() && current.as_deref() != Some(typed.as_str()) {
                            out.push(Action::SetSite(typed));
                        }
                    }
                });
                ui.end_row();

                ui.label("Channel");
                let mut channels = m.brand.channels.clone();
                let current = m.channel();
                if !channels.contains(&current) {
                    channels.push(current.clone());
                }
                ui.add_enabled_ui(!busy, |ui| {
                    ComboBox::from_id_salt("channel")
                        .selected_text(&current)
                        .show_ui(ui, |ui| {
                            for name in &channels {
                                if ui.selectable_label(*name == current, name).clicked()
                                    && *name != current
                                {
                                    out.push(Action::SetChannel(name.clone()));
                                }
                            }
                        });
                });
                ui.end_row();

                ui.label("Download method");
                ui.add_enabled_ui(!busy, |ui| {
                    ComboBox::from_id_salt("via")
                        .selected_text(via_label(m.settings.via))
                        .show_ui(ui, |ui| {
                            for via in [
                                TransportVia::Auto,
                                TransportVia::SevenZ,
                                TransportVia::Objects,
                            ] {
                                if ui
                                    .selectable_label(m.settings.via == via, via_label(via))
                                    .clicked()
                                    && m.settings.via != via
                                {
                                    out.push(Action::SetVia(via));
                                }
                            }
                        });
                });
                ui.end_row();
            });
        ui.add_space(4.0);
        let mut close = m.settings.close_after_play;
        if ui
            .add_enabled(
                !busy,
                egui::Checkbox::new(&mut close, "Close the launcher after the game starts"),
            )
            .changed()
        {
            out.push(Action::SetCloseAfterPlay(close));
        }
        ui.add_space(6.0);
        let mut auto_update = m.settings.auto_update_launcher;
        ui.horizontal(|ui| {
            let toggle = theme::toggle_switch(ui, &mut auto_update, !busy);
            let label = ui.add_enabled(
                !busy,
                egui::Label::new("Automatically update the launcher").sense(if !busy {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                }),
            );
            let label = if !busy {
                label.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                label
            };
            if !busy && label.clicked() {
                out.push(Action::SetAutoUpdateLauncher(!auto_update));
            } else if toggle.changed() {
                out.push(Action::SetAutoUpdateLauncher(auto_update));
            }
        });
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Off by default. Downloads and applies newer launcher versions automatically (requires restart). Game update checks always stay automatic.",
                )
                .small()
                .color(theme::MUTED),
            )
            .wrap(),
        );
    });
}

fn maintenance_card(ui: &mut Ui, busy: Option<&str>, out: &mut Vec<Action>) {
    card(ui, "Maintenance", |ui| {
        ui.horizontal(|ui| {
            if gated(ui, egui::Button::new("Clean cache"), busy, "Clean cache") {
                out.push(Action::CleanCache);
            }
            ui.label(
                RichText::new("Deletes downloaded files that are no longer needed.")
                    .color(theme::MUTED),
            );
        });
        ui.horizontal(|ui| {
            if gated(ui, theme::danger_button("Uninstall..."), busy, "Uninstall") {
                out.push(Action::AskUninstall);
            }
            ui.label(
                RichText::new("Removes the game files. Your saves are kept.").color(theme::MUTED),
            );
        });
    });
}

fn diagnostics_card(ui: &mut Ui, m: &Model, busy: Option<&str>, out: &mut Vec<Action>) {
    card(ui, "Diagnostics & Logs", |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Create Report packs the newest logs into one zip without your private data, for problems without a crash too. Launcher logs hold the output of each run and the reports. Client logs open the client settings folder with perf-log.txt, net-log.txt and logs/crash-*.log.",
                )
                .small()
                .color(theme::MUTED),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Open Launcher Logs")
                .on_hover_text("Open the launcher logs folder (client run logs and reports)")
                .clicked()
            {
                out.push(Action::OpenLauncherLogs);
            }
            if ui
                .button("Open Client Logs")
                .on_hover_text(
                    "Open the client settings folder (perf-log.txt, net-log.txt, and logs/crash-*.log)",
                )
                .clicked()
            {
                out.push(Action::OpenClientLogs);
            }
            if gated(
                ui,
                theme::primary_button("Create Report"),
                busy,
                "Create Report",
            ) {
                out.push(Action::AskReport);
            }
        });
        if m.busy == Some(Op::CreateReport) {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new("Creating the report...").color(Tone::Info.color()),
                )
                .wrap(),
            );
        } else if let Some((text, tone)) = &m.diagnostics_status {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(text).color(tone.color())).wrap());
        }
        if !m.brand.links.report_upload.is_empty() {
            sent_reports(ui, m, out);
        }
    });
}

fn sent_reports(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    if !m.sent_reports.is_empty() {
        ui.add_space(6.0);
        ui.label(RichText::new("Reports you sent, with the day they are deleted:").color(theme::TEXT));
    }
    let busy = m.report_task.is_some().then_some("another report is on its way");
    for sent in &m.sent_reports {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&sent.code).color(theme::PARCHMENT).monospace());
            ui.label(RichText::new(launcher_core::send::deleted_on(sent.at)).color(theme::MUTED));
            if gated(ui, egui::Button::new("Delete now"), busy, "Deleting") {
                out.push(Action::DeleteReport(sent.path.clone()));
            }
        });
    }
    if let Some((_, text, tone)) = &m.report_notice {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(text).color(tone.color())).wrap());
    }
}

fn about_card(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    card(ui, "About", |ui| {
        if let Some(status) = &m.status {
            ui.label(
                RichText::new(format!(
                    "{} launcher {}",
                    m.brand.display_name, status.launcher_version
                ))
                .color(theme::TEXT),
            );
        }
        ui.label(
            RichText::new(format!("Data folder: {}", m.data_dir.display())).color(theme::MUTED),
        );
        let links = [
            ("Website", m.brand.links.homepage.as_str()),
            ("Report an issue", m.brand.links.issues.as_str()),
            ("Source code", m.brand.links.source.as_str()),
        ];
        if links.iter().any(|(_, url)| !url.is_empty()) {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (label, url) in links {
                    if url.is_empty() {
                        continue;
                    }
                    if ui.link(label).on_hover_text(url).clicked() {
                        out.push(Action::OpenLink(url.to_string()));
                    }
                }
            });
        }
    });
}

pub fn show(ui: &mut Ui, m: &mut Model, out: &mut Vec<Action>) {
    let busy = m.busy_reason();
    if let Some(err) = &m.last_action_error {
        egui::Frame::new()
            .fill(theme::ERR.gamma_multiply(0.14))
            .stroke(egui::Stroke::new(1.0, theme::ERR))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    theme::status_line(ui, err, Tone::Error);
                    if ui.small_button("View log").clicked() {
                        out.push(Action::SetLogOpen(true));
                    }
                });
            });
        ui.add_space(10.0);
    }
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if m.show_linux_section() {
                linux_auth_card(ui, m, busy.is_some(), out);
                ui.add_space(10.0);
            }
            game_and_install_card(ui, m, busy.is_some(), out);
            ui.add_space(10.0);
            if m.brand.realm.is_some() {
                realm_card(ui, m, busy.is_some(), out);
                ui.add_space(10.0);
            }
            download_card(ui, m, busy.is_some(), out);
            ui.add_space(10.0);
            maintenance_card(ui, busy.as_deref(), out);
            ui.add_space(10.0);
            diagnostics_card(ui, m, busy.as_deref(), out);
            ui.add_space(10.0);
            about_card(ui, m, out);
        });
}

#[cfg(test)]
mod tests {
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    use egui::{Frame, Margin, Pos2, Rect, Shape};
    use launcher_core::brand::Brand;
    use launcher_core::types::{PreflightWarning, Status};

    use super::*;

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn unique_temp_dir(label: &str) -> TempDirGuard {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "launcher-gui-settings-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempDirGuard(dir)
    }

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

    fn test_status(install_dir: PathBuf) -> Status {
        Status {
            launcher_version: "0.1.0".into(),
            product_id: "example-mod".into(),
            display_name: "Example Mod".into(),
            site: "https://example.invalid/example-mod/".into(),
            channel: "stable".into(),
            install_dir,
            installed_version: None,
            foreign_install: false,
            available: None,
            offline_reason: None,
            launcher_update: None,
            d2r: None,
            sign_in: None,
            game_running: false,
            d2r_error: None,
        }
    }

    fn collect_shape_texts(shape: &Shape, texts: &mut Vec<String>, max_right: &mut f32) {
        match shape {
            Shape::Text(text) => {
                texts.push(text.galley.job.text.clone());
                *max_right = max_right.max(text.pos.x + text.galley.rect.right());
            }
            Shape::Vec(shapes) => {
                for child in shapes {
                    collect_shape_texts(child, texts, max_right);
                }
            }
            _ => {}
        }
    }

    fn render_settings(model: &mut Model) -> (Vec<String>, f32) {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 960.0))),
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut last_shapes = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(raw.clone(), |ui| {
                egui::CentralPanel::default()
                    .frame(
                        Frame::NONE
                            .fill(theme::BG)
                            .inner_margin(Margin::symmetric(18, 12)),
                    )
                    .show(ui, |ui| {
                        show(ui, model, &mut actions);
                    });
            });
            output.textures_delta.clear();
            last_shapes = output.shapes;
        }
        let mut texts = Vec::new();
        let mut max_right = 0.0_f32;
        for clipped in &last_shapes {
            collect_shape_texts(&clipped.shape, &mut texts, &mut max_right);
        }
        (texts, max_right)
    }

    fn text_index(texts: &[String], needle: &str) -> Option<usize> {
        texts.iter().position(|t| t.contains(needle))
    }

    fn has_text(texts: &[String], needle: &str) -> bool {
        texts.iter().any(|t| t.contains(needle))
    }

    fn realm_brand() -> Brand {
        let mut value: serde_json::Value = serde_json::to_value(test_brand()).unwrap();
        value["realm"] = serde_json::json!({ "name": "Example Realm", "host": "realm.example.invalid", "port": 6112 });
        Brand::from_str(&value.to_string()).unwrap()
    }

    #[test]
    fn the_online_realm_card_exists_only_for_a_brand_with_a_realm() {
        let mut plain = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        plain.sync_edits();
        let (texts, _) = render_settings(&mut plain);
        assert!(!has_text(&texts, "Online realm") && !has_text(&texts, "Play online"), "{texts:?}");

        let mut model = Model::new(realm_brand(), PathBuf::from("/data"), Instant::now());
        model.sync_edits();
        let (texts, _) = render_settings(&mut model);
        for expected in ["Online realm", "Example Realm (realm.example.invalid:6112)", "Play offline"] {
            assert!(has_text(&texts, expected), "{expected} missing in {texts:?}");
        }
        assert_eq!(model.play_mode(), PlayMode::Offline);
        model.settings.play_mode = Some(PlayMode::Online);
        assert_eq!(model.play_mode(), PlayMode::Online);
    }

    #[test]
    fn game_dir_error_renders_under_the_d2r_folder_and_beats_the_generic_line() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.sync_edits();
        let (texts, _) = render_settings(&mut model);
        assert!(has_text(&texts, "No Diablo II: Resurrected folder found yet"), "{texts:?}");

        model.game_dir_error = Some("That folder does not own Diablo II: Resurrected.".into());
        let (texts, _) = render_settings(&mut model);
        assert!(has_text(&texts, "That folder does not own Diablo II: Resurrected."), "{texts:?}");
        assert!(!has_text(&texts, "No Diablo II: Resurrected folder found yet"), "{texts:?}");
    }

    #[test]
    fn status_d2r_error_renders_when_there_is_no_game_dir_error() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        let mut status = test_status(PathBuf::from("/install"));
        status.d2r_error = Some("Saved D2R folder refused: ownership not verified.".into());
        model.status = Some(status);
        model.sync_edits();

        let (texts, _) = render_settings(&mut model);
        assert!(has_text(&texts, "Saved D2R folder refused: ownership not verified."), "{texts:?}");
        assert!(!has_text(&texts, "No Diablo II: Resurrected folder found yet"), "{texts:?}");

        model.game_dir_error = Some("Picked folder refused.".into());
        let (texts, _) = render_settings(&mut model);
        assert!(has_text(&texts, "Picked folder refused."), "{texts:?}");
        assert!(!has_text(&texts, "Saved D2R folder refused"), "{texts:?}");
    }

    #[test]
    fn empty_d2r_choices_show_a_disabled_browse_hint() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 200.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            d2r_choices_hint(ui);
        });
        output.textures_delta.clear();
        let mut texts = Vec::new();
        let mut max_right = 0.0_f32;
        for clipped in &output.shapes {
            collect_shape_texts(&clipped.shape, &mut texts, &mut max_right);
        }
        assert!(has_text(&texts, "No D2R folder detected"), "{texts:?}");
        assert!(has_text(&texts, "use Browse..."), "{texts:?}");
    }

    #[test]
    fn native_linux_settings_shows_battle_net_prefix_and_hides_wine_controls() {
        let temp = unique_temp_dir("native-linux");
        let client_dir = temp.0.join("client");
        std::fs::create_dir_all(&client_dir).unwrap();
        std::fs::write(client_dir.join("d2r-client"), b"").unwrap();

        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.platform_is_windows = false;
        model.status = Some(test_status(temp.0.clone()));
        model.detection.warnings.push(PreflightWarning {
            code: "wine-preflight".into(),
            message: "Legacy Wine runner warning".into(),
        });
        model.sync_edits();

        let (texts, max_right) = render_settings(&mut model);

        for expected in [
            "Linux Battle.net login",
            "Battle.net prefix",
            "Read-only — used to auto-detect cookie.bin",
            "Cookie file",
            "Machine GUID",
            "Volume serial",
            "Game & Installation",
            "D2R folder",
            "Install folder",
            "Open Folder",
        ] {
            assert!(
                has_text(&texts, expected),
                "expected {expected:?} in rendered texts: {texts:?}"
            );
        }
        for forbidden in [
            "Wine prefix",
            "Wine runner",
            "Set up prefix",
            "Legacy Wine runner warning",
        ] {
            assert!(
                !has_text(&texts, forbidden),
                "did not expect {forbidden:?} in rendered texts: {texts:?}"
            );
        }
        assert!(
            text_index(&texts, "Battle.net prefix") < text_index(&texts, "Cookie file"),
            "Battle.net prefix should appear above Cookie file: {texts:?}"
        );
        assert!(
            max_right <= 926.0,
            "settings text overflowed card inner width (926px): max_right={max_right}"
        );
    }

    #[test]
    fn pre_install_linux_settings_hides_wine_controls() {
        let temp = unique_temp_dir("pre-install-linux");
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.platform_is_windows = false;
        model.status = Some(test_status(temp.0.clone()));
        model.sync_edits();

        let (texts, max_right) = render_settings(&mut model);

        for expected in [
            "Linux Battle.net login",
            "Battle.net prefix",
            "Read-only — used to auto-detect cookie.bin",
            "Cookie file",
            "Machine GUID",
            "Volume serial",
            "Game & Installation",
            "D2R folder",
            "Install folder",
            "Open Folder",
        ] {
            assert!(
                has_text(&texts, expected),
                "expected {expected:?} in rendered texts: {texts:?}"
            );
        }
        for forbidden in ["Wine prefix", "Wine runner", "Set up prefix"] {
            assert!(
                !has_text(&texts, forbidden),
                "did not expect {forbidden:?} in rendered texts: {texts:?}"
            );
        }
        assert!(
            text_index(&texts, "Battle.net prefix") < text_index(&texts, "Cookie file"),
            "Battle.net prefix should appear above Cookie file: {texts:?}"
        );
        assert!(
            max_right <= 926.0,
            "settings text overflowed card inner width (926px): max_right={max_right}"
        );
    }

    #[test]
    fn legacy_wine_only_linux_settings_shows_wine_runner_and_setup_prefix() {
        let temp = unique_temp_dir("legacy-wine");
        let client_dir = temp.0.join("client");
        std::fs::create_dir_all(&client_dir).unwrap();
        std::fs::write(client_dir.join("d2r-client.exe"), b"").unwrap();

        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.platform_is_windows = false;
        model.status = Some(test_status(temp.0.clone()));
        model.detection.warnings.push(PreflightWarning {
            code: "wine-preflight".into(),
            message: "Legacy Wine runner warning".into(),
        });
        model.sync_edits();

        let (texts, max_right) = render_settings(&mut model);

        for expected in [
            "Linux Battle.net login",
            "Battle.net prefix",
            "Wine runner",
            "Set up prefix",
            "Legacy Wine runner warning",
        ] {
            assert!(
                has_text(&texts, expected),
                "expected {expected:?} in rendered texts: {texts:?}"
            );
        }
        assert!(
            !has_text(&texts, "Wine prefix"),
            "did not expect \"Wine prefix\" in rendered texts: {texts:?}"
        );
        assert!(
            text_index(&texts, "Battle.net prefix") < text_index(&texts, "Cookie file"),
            "Battle.net prefix should appear above Cookie file: {texts:?}"
        );
        assert!(
            max_right <= 926.0,
            "settings text overflowed card inner width (926px): max_right={max_right}"
        );
    }

    #[test]
    fn windows_settings_shows_core_cards_and_hides_linux_and_wine_controls() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.platform_is_windows = true;
        model.status = Some(test_status(PathBuf::from("/install")));
        model.sync_edits();

        let (texts, max_right) = render_settings(&mut model);

        for expected in [
            "Game & Installation",
            "D2R folder",
            "Install folder",
            "Open Folder",
            "Download",
            "Automatically update the launcher",
            "Off by default.",
            "Maintenance",
            "About",
        ] {
            assert!(
                has_text(&texts, expected),
                "expected {expected:?} in rendered texts: {texts:?}"
            );
        }
        for forbidden in [
            "Linux Battle.net login",
            "Battle.net prefix",
            "Wine prefix",
            "Wine runner",
            "Set up prefix",
            "Cookie file",
            "Machine GUID",
            "Volume serial",
        ] {
            assert!(
                !has_text(&texts, forbidden),
                "did not expect {forbidden:?} in rendered texts: {texts:?}"
            );
        }
        assert!(
            max_right <= 926.0,
            "settings text overflowed card inner width (926px): max_right={max_right}"
        );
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

    fn click_settings_button(model: &mut Model, label: &str) -> Vec<Action> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 1400.0));
        let mut actions = Vec::new();
        let mut button_pos = None;
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(
                            Frame::NONE
                                .fill(theme::BG)
                                .inner_margin(Margin::symmetric(18, 12)),
                        )
                        .show(ui, |ui| {
                            show(ui, model, &mut actions);
                        });
                },
            );
            output.textures_delta.clear();
            button_pos = output
                .shapes
                .iter()
                .find_map(|c| find_text_center(&c.shape, label));
        }
        let pos = button_pos.unwrap_or_else(|| panic!("button {label:?} not found"));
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
                |ui| {
                    egui::CentralPanel::default()
                        .frame(
                            Frame::NONE
                                .fill(theme::BG)
                                .inner_margin(Margin::symmetric(18, 12)),
                        )
                        .show(ui, |ui| {
                            show(ui, model, &mut actions);
                        });
                },
            );
            output.textures_delta.clear();
        }
        actions
    }

    #[test]
    fn open_folder_button_in_settings_emits_action_only_when_folder_exists() {
        let temp = unique_temp_dir("open-folder-click");
        let missing = temp.0.join("missing");

        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.status = Some(test_status(missing));
        model.sync_edits();
        assert!(click_settings_button(&mut model, "Open Folder").is_empty());

        model.status = Some(test_status(temp.0.clone()));
        model.sync_edits();
        assert_eq!(
            click_settings_button(&mut model, "Open Folder"),
            vec![Action::OpenInstallFolder]
        );
    }

    #[test]
    fn sent_reports_are_listed_with_their_code_and_can_be_deleted() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.platform_is_windows = true;
        model.status = Some(test_status(PathBuf::from("/install")));
        model.sync_edits();
        let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_798_000_000);
        let path = PathBuf::from("/data/logs/EX-report-20261223-120000.zip");
        model.sent_reports = vec![launcher_core::send::SentReport { path: path.clone(), code: "EX-7KQ4-M2XD".into(), at }];
        assert!(!has_text(&render_settings(&mut model).0, "EX-7KQ4-M2XD"), "no upload address, no list");
        model.brand.links.report_upload = "https://example.invalid/reports/".into();
        let (texts, _) = render_settings(&mut model);
        assert!(has_text(&texts, "EX-7KQ4-M2XD") && has_text(&texts, "2027-01-22"), "{texts:?}");
        assert_eq!(click_settings_button(&mut model, "Delete now"), vec![Action::DeleteReport(path)]);
    }

    #[test]
    fn diagnostics_card_renders_buttons_emits_actions_and_shows_busy_and_status() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.platform_is_windows = true;
        model.status = Some(test_status(PathBuf::from("/install")));
        model.sync_edits();

        let (texts, max_right) = render_settings(&mut model);
        for expected in [
            "Diagnostics & Logs",
            "perf-log.txt",
            "net-log.txt",
            "crash-*.log",
            "Open Launcher Logs",
            "Open Client Logs",
            "Create Report",
        ] {
            assert!(
                has_text(&texts, expected),
                "expected {expected:?} in rendered texts: {texts:?}"
            );
        }
        assert!(
            max_right <= 926.0,
            "diagnostics card overflowed card inner width (926px): max_right={max_right}"
        );

        assert_eq!(
            click_settings_button(&mut model, "Open Launcher Logs"),
            vec![Action::OpenLauncherLogs]
        );
        assert_eq!(
            click_settings_button(&mut model, "Open Client Logs"),
            vec![Action::OpenClientLogs]
        );
        assert_eq!(
            click_settings_button(&mut model, "Create Report"),
            vec![Action::AskReport]
        );

        model.busy = Some(Op::CreateReport);
        let (busy_texts, busy_max_right) = render_settings(&mut model);
        assert!(has_text(&busy_texts, "Creating the report..."), "{busy_texts:?}");
        assert!(busy_max_right <= 926.0, "max_right={busy_max_right}");
        assert!(
            click_settings_button(&mut model, "Create Report").is_empty(),
            "Create Report must be disabled while busy"
        );
        assert_eq!(
            click_settings_button(&mut model, "Open Launcher Logs"),
            vec![Action::OpenLauncherLogs]
        );
        assert_eq!(
            click_settings_button(&mut model, "Open Client Logs"),
            vec![Action::OpenClientLogs]
        );

        model.busy = None;
        model.diagnostics_status = Some((
            "Created the report /data/logs/EX-report-20261222-120000.zip.".into(),
            Tone::Ok,
        ));
        let (done_texts, done_max_right) = render_settings(&mut model);
        assert!(
            has_text(&done_texts, "Created the report /data/logs/EX-report-20261222-120000.zip."),
            "{done_texts:?}"
        );
        assert!(done_max_right <= 926.0, "max_right={done_max_right}");
    }
}
