//! Settings tab: site, channel, transport, close after play, cache and uninstall.

use egui::{ComboBox, RichText, TextEdit, Ui};
use launcher_core::types::TransportVia;

use super::{card, gated, Action, Model};
use crate::theme;

fn via_label(via: TransportVia) -> &'static str {
    match via {
        TransportVia::Auto => "Automatic",
        TransportVia::SevenZ => "7z archive",
        TransportVia::Objects => "Individual files",
    }
}

pub fn show(ui: &mut Ui, m: &mut Model, out: &mut Vec<Action>) {
    let busy = m.busy.map(|op| format!("{} is in progress", op.label()));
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
}
