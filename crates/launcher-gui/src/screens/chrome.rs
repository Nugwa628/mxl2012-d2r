//! Navigation chrome: Main top-right overlay, Saves/Settings obsidian header, self-update notices and footers.

use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Layout, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder,
};

use super::{Action, Model, Tab};
use crate::theme::{self, Tone};

fn launcher_version(m: &Model) -> &str {
    m.status
        .as_ref()
        .map_or(env!("CARGO_PKG_VERSION"), |s| s.launcher_version.as_str())
}

fn non_default_channel(m: &Model) -> Option<String> {
    let channel = m.channel();
    (!channel.is_empty() && channel != m.brand.default_channel).then_some(channel)
}

pub fn header(ui: &mut Ui, m: &Model, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(&m.brand.display_name)
                .font(theme::display_font_for(ui.ctx(), 20.0))
                .color(theme::GOLD),
        );
        ui.label(
            RichText::new(format!("v{}", launcher_version(m)))
                .color(theme::DIM_GOLD)
                .small(),
        );
        if let Some(channel) = non_default_channel(m) {
            theme::badge(ui, &format!("channel: {channel}"), Tone::Info);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for tab in Tab::ALL.into_iter().rev() {
                if theme::gothic_nav_pill(ui, tab.label(), m.tab == tab).clicked() {
                    actions.push(Action::SelectTab(tab));
                }
            }
        });
    });
    banner(ui, m, actions);
}

pub fn main_nav_overlay(ui: &mut Ui, canvas: Rect, m: &Model, actions: &mut Vec<Action>) {
    let nav_rect = Rect::from_min_max(
        egui::pos2(canvas.right() - 250.0, canvas.top() + 10.0),
        egui::pos2(canvas.right() - 12.0, canvas.top() + 38.0),
    );
    ui.scope_builder(UiBuilder::new().max_rect(nav_rect), |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for tab in Tab::ALL.into_iter().rev() {
                if theme::gothic_nav_pill(ui, tab.label(), m.tab == tab).clicked() {
                    actions.push(Action::SelectTab(tab));
                }
            }
        });
    });

    let channel = non_default_channel(m);
    let restart = m.restart_to_version.as_deref();
    let update = m.status.as_ref().and_then(|s| s.launcher_update.as_ref());
    if channel.is_none() && restart.is_none() && update.is_none() {
        return;
    }

    let left_rect = Rect::from_min_max(
        egui::pos2(canvas.left() + 12.0, canvas.top() + 10.0),
        egui::pos2(canvas.left() + 212.0, canvas.top() + 72.0),
    );
    ui.scope_builder(UiBuilder::new().max_rect(left_rect), |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);
        if let Some(ch) = channel {
            overlay_badge(ui, &format!("Channel: {ch}"), theme::GOLD, theme::BRONZE);
        }
        if let Some(version) = restart {
            let resp = overlay_pill_button(ui, &format!("Restart v{version}"), theme::OK, true)
                .on_hover_text(format!(
                    "The launcher was updated to {version}. Close it and start it again to use the new version."
                ));
            if resp.clicked() {
                actions.push(Action::CloseLauncher);
            }
        } else if let Some(entry) = update {
            let blocked = m.busy.map(|op| format!("{} is in progress", op.label()));
            let enabled = blocked.is_none();
            let resp = overlay_pill_button(
                ui,
                &format!("Update v{}", entry.version),
                theme::WARN,
                enabled,
            );
            if resp.clicked() && enabled {
                actions.push(Action::UpdateLauncher);
            } else if let Some(reason) = blocked {
                resp.on_hover_text(format!("Updating the launcher is unavailable: {reason}"));
            } else {
                resp.on_hover_text(format!(
                    "A newer launcher version is available: {}.",
                    entry.version
                ));
            }
        }
    });
}

fn overlay_badge(ui: &mut Ui, text: &str, text_color: Color32, border_color: Color32) {
    let font = theme::body_font(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), text_color);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(galley.size().x + 16.0, 22.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, Color32::from_rgba_unmultiplied(10, 8, 6, 185));
        painter.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.0, border_color),
            StrokeKind::Inside,
        );
        theme::paint_shadowed_text(
            painter,
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            font,
            text_color,
        );
    }
}

fn overlay_pill_button(ui: &mut Ui, text: &str, accent: Color32, enabled: bool) -> egui::Response {
    let font = theme::body_font(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(galley.size().x + 18.0, 24.0), sense);
    if enabled {
        response = response.on_hover_cursor(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let (fill, border, fg) = if !enabled {
            (
                Color32::from_rgba_unmultiplied(18, 14, 12, 175),
                theme::BRONZE_DIM,
                theme::DIM_GOLD,
            )
        } else if response.hovered() {
            (
                Color32::from_rgba_unmultiplied(36, 22, 14, 215),
                accent,
                theme::GOLD_BRIGHT,
            )
        } else {
            (
                Color32::from_rgba_unmultiplied(18, 12, 8, 195),
                accent,
                accent,
            )
        };
        painter.rect_filled(rect, 4.0, fill);
        painter.rect_stroke(rect, 4.0, Stroke::new(1.0, border), StrokeKind::Inside);
        theme::paint_shadowed_text(
            painter,
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            font,
            fg,
        );
    }
    response
}

fn banner(ui: &mut Ui, model: &Model, out: &mut Vec<Action>) {
    if let Some(version) = &model.restart_to_version {
        banner_frame(ui, Tone::Ok, |ui| {
            ui.label(format!(
                "The launcher was updated to {version}. Close it and start it again to use the new version."
            ));
            if ui.button("Close launcher").clicked() {
                out.push(Action::CloseLauncher);
            }
        });
        return;
    }
    let Some(entry) = model
        .status
        .as_ref()
        .and_then(|s| s.launcher_update.as_ref())
    else {
        return;
    };
    banner_frame(ui, Tone::Warn, |ui| {
        ui.label(format!(
            "A newer launcher version is available: {}.",
            entry.version
        ));
        let blocked = model
            .busy
            .map(|op| format!("{} is in progress", op.label()));
        if super::gated(
            ui,
            theme::primary_button("Update launcher"),
            blocked.as_deref(),
            "Updating the launcher",
        ) {
            out.push(Action::UpdateLauncher);
        }
    });
}

fn banner_frame(ui: &mut Ui, tone: Tone, add: impl FnOnce(&mut Ui)) {
    let color = tone.color();
    egui::Frame::new()
        .fill(color.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0, color))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| add(ui));
        });
}

pub fn footer(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let links = &m.brand.links;
        for (label, url) in [
            ("Website", &links.homepage),
            ("Report an issue", &links.issues),
            ("Source code", &links.source),
        ] {
            if url.is_empty() {
                continue;
            }
            if ui.link(label).on_hover_text(url).clicked() {
                out.push(Action::OpenLink(url.clone()));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "{}  \u{00b7}  v{}",
                    m.brand.display_name,
                    launcher_version(m)
                ))
                .color(theme::DIM_GOLD)
                .small(),
            );
        });
    });
}

pub fn paint_main_footer(ui: &mut Ui, canvas: Rect, m: &Model, out: &mut Vec<Action>) {
    let footer_y = canvas.top() + 618.0;
    let font = theme::body_font(12.0);
    let center_text = format!(
        "{}  \u{00b7}  v{}",
        m.brand.display_name,
        launcher_version(m)
    );
    theme::paint_shadowed_text(
        ui.painter(),
        egui::pos2(canvas.center().x, footer_y),
        Align2::CENTER_CENTER,
        &center_text,
        font.clone(),
        theme::DIM_GOLD,
    );

    let links = &m.brand.links;
    let items: [(&str, &str); 3] = [
        ("Website", links.homepage.as_str()),
        ("Issues", links.issues.as_str()),
        ("Source", links.source.as_str()),
    ];
    let mut cursor_x = canvas.right() - 14.0;
    for (idx, (label, url)) in items.into_iter().rev().enumerate() {
        if url.is_empty() {
            continue;
        }
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE);
        let pill_w = galley.size().x + 6.0;
        let rect = Rect::from_center_size(
            egui::pos2(cursor_x - pill_w * 0.5, footer_y),
            egui::vec2(pill_w, 18.0),
        );
        let resp = ui
            .interact(
                rect,
                ui.id().with(("main_footer_link", idx)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(url);
        let color = if resp.hovered() {
            theme::GOLD
        } else {
            theme::DIM_GOLD
        };
        theme::paint_shadowed_text(
            ui.painter(),
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font.clone(),
            color,
        );
        if resp.clicked() {
            out.push(Action::OpenLink(url.to_owned()));
        }
        cursor_x = rect.left() - 10.0;
    }
}
