//! Settings tab: site, channel, transport, close after play, cache and uninstall.

use egui::{ComboBox, RichText, ScrollArea, TextEdit, Ui};
use launcher_core::auth::AuthValueSource;
use launcher_core::types::TransportVia;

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

fn linux_auth_card(ui: &mut Ui, m: &mut Model, busy: bool, out: &mut Vec<Action>) {
    let auth = m.detection.linux_auth.clone().unwrap_or_default();
    card(ui, "Linux Battle.net login", |ui| {
        egui::Grid::new("linux_auth_grid")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(ui, |ui| {
                ui.label("Cookie file");
                ui.vertical(|ui| {
                    theme::status_line(
                        ui,
                        linux_auth_status_label(auth.cookie_path),
                        auth_source_tone(auth.cookie_path),
                    );
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            let response = ui.add(
                                TextEdit::singleline(&mut m.cookie_path_edit)
                                    .hint_text("Auto-detected from prefix")
                                    .desired_width(360.0),
                            );
                            let browse_clicked = ui.button("Browse...").clicked();
                            let clear_clicked = (!m.cookie_path_edit.is_empty()
                                || m.settings.cookie_path.is_some())
                                && ui.button("Clear").clicked();
                            if browse_clicked {
                                out.push(Action::BrowseCookiePath);
                            } else if clear_clicked {
                                out.push(Action::ClearCookiePath);
                            } else if response.lost_focus() {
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
                                if changed {
                                    out.push(Action::SetCookiePath(typed));
                                }
                            }
                        });
                    });
                });
                ui.end_row();

                ui.label("Machine GUID");
                ui.vertical(|ui| {
                    theme::status_line(
                        ui,
                        linux_auth_status_label(auth.machine_guid),
                        auth_source_tone(auth.machine_guid),
                    );
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            let response = ui.add(
                                TextEdit::singleline(&mut m.machine_guid_edit)
                                    .hint_text("xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx")
                                    .desired_width(360.0),
                            );
                            let clear_clicked = (!m.machine_guid_edit.is_empty()
                                || m.settings.machine_guid.is_some())
                                && ui.button("Clear").clicked();
                            if clear_clicked {
                                out.push(Action::ClearMachineGuid);
                            } else if response.lost_focus() {
                                let typed = m.machine_guid_edit.trim().to_string();
                                let current = m.settings.machine_guid.as_deref();
                                let changed = if typed.is_empty() {
                                    current.is_some()
                                } else {
                                    current != Some(typed.as_str())
                                };
                                if changed {
                                    out.push(Action::SetMachineGuid(typed));
                                }
                            }
                        });
                    });
                });
                ui.end_row();

                ui.label("Volume serial");
                ui.vertical(|ui| {
                    theme::status_line(
                        ui,
                        linux_auth_status_label(auth.volume_serial),
                        auth_source_tone(auth.volume_serial),
                    );
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            let response = ui.add(
                                TextEdit::singleline(&mut m.volume_serial_edit)
                                    .hint_text("XXXXXXXX or XXXX-XXXX")
                                    .desired_width(220.0),
                            );
                            let clear_clicked = (!m.volume_serial_edit.is_empty()
                                || m.settings.volume_serial.is_some())
                                && ui.button("Clear").clicked();
                            if clear_clicked {
                                out.push(Action::ClearVolumeSerial);
                            } else if response.lost_focus() {
                                let typed = m.volume_serial_edit.trim().to_string();
                                let current = m.settings.volume_serial.as_deref();
                                let changed = if typed.is_empty() {
                                    current.is_some()
                                } else {
                                    current != Some(typed.as_str())
                                };
                                if changed {
                                    out.push(Action::SetVolumeSerial(typed));
                                }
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
                .color(theme::TEXT_MUTED),
            );
        }
    });
}

pub fn show(ui: &mut Ui, m: &mut Model, out: &mut Vec<Action>) {
    let busy = m.busy.map(|op| format!("{} is in progress", op.label()));
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            card(ui, "Download", |ui| {
                egui::Grid::new("settings_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label("Site");
                        ui.add_enabled_ui(busy.is_none(), |ui| {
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
                        ui.add_enabled_ui(busy.is_none(), |ui| {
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
                        ui.add_enabled_ui(busy.is_none(), |ui| {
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
                let mut close = m.settings.close_after_play;
                let enabled = busy.is_none();
                if ui
                    .add_enabled(
                        enabled,
                        egui::Checkbox::new(&mut close, "Close the launcher after the game starts"),
                    )
                    .changed()
                {
                    out.push(Action::SetCloseAfterPlay(close));
                }
            });

            if m.show_linux_section() {
                ui.add_space(8.0);
                linux_auth_card(ui, m, busy.is_some(), out);
            }

            ui.add_space(8.0);
            card(ui, "Maintenance", |ui| {
                ui.horizontal(|ui| {
                    if gated(
                        ui,
                        egui::Button::new("Clean cache"),
                        busy.as_deref(),
                        "Clean cache",
                    ) {
                        out.push(Action::CleanCache);
                    }
                    ui.label(
                        RichText::new("Deletes downloaded files that are no longer needed.")
                            .color(theme::TEXT_MUTED),
                    );
                });
                ui.horizontal(|ui| {
                    if gated(
                        ui,
                        theme::danger_button("Uninstall..."),
                        busy.as_deref(),
                        "Uninstall",
                    ) {
                        out.push(Action::AskUninstall);
                    }
                    ui.label(
                        RichText::new("Removes the game files. Your saves are kept.")
                            .color(theme::TEXT_MUTED),
                    );
                });
            });

            ui.add_space(8.0);
            card(ui, "About", |ui| {
                if let Some(status) = &m.status {
                    ui.label(format!(
                        "{} launcher {}",
                        m.brand.display_name, status.launcher_version
                    ));
                }
                ui.label(
                    RichText::new(format!("Data folder: {}", m.data_dir.display()))
                        .color(theme::TEXT_MUTED),
                );
            });
        });
}
