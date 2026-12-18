//! Settings tab: Linux Battle.net login, game and install paths, download, maintenance and about.

use std::path::PathBuf;

use egui::{ComboBox, RichText, ScrollArea, TextEdit, Ui};
use launcher_core::auth::AuthValueSource;
use launcher_core::types::{RunnerChoice, TransportVia, WinePrefix};

use super::model::linux_auth_status_label;
use super::{card, gated, Action, Model};
use crate::theme::{self, Tone};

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
                    "If your prefix has no .windows-serial, run ids.cmd or vol C: on Windows (or wine cmd /c ids.cmd) and enter the 8-digit hex serial.",
                )
                .color(theme::MUTED),
            );
        }
    });
}

fn game_and_install_card(ui: &mut Ui, m: &mut Model, busy: bool, out: &mut Vec<Action>) {
    let show_linux = m.show_linux_section();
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
                    let info_tone = if current.is_some() {
                        Tone::Muted
                    } else {
                        Tone::Warn
                    };
                    theme::status_line(ui, &m.d2r_info(), info_tone);
                });
                ui.end_row();

                if show_linux {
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
                    ui.label("Wine prefix");
                    ui.add_enabled_ui(!busy, |ui| {
                        ComboBox::from_id_salt("settings_prefix")
                            .width(400.0)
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
                    ui.end_row();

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
                                TextEdit::singleline(&mut m.install_dir_edit).desired_width(440.0),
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

        if show_linux && !m.detection.warnings.is_empty() {
            ui.add_space(4.0);
            for warning in &m.detection.warnings {
                theme::status_line(ui, &format!("Note: {}", warning.message), Tone::Warn);
            }
        }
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
    let busy = m.busy.map(|op| format!("{} is in progress", op.label()));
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
            download_card(ui, m, busy.is_some(), out);
            ui.add_space(10.0);
            maintenance_card(ui, busy.as_deref(), out);
            ui.add_space(10.0);
            about_card(ui, m, out);
        });
}
