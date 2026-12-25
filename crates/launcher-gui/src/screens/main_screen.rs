//! Full-bleed gothic main screen: hero artwork, stone status panel, primary CTA and secondary row.

use std::sync::Arc;

use egui::text::LayoutJob;
use egui::{Align2, Color32, CursorIcon, FontId, Galley, Pos2, Rect, Sense, Stroke, StrokeKind, Ui};

use launcher_core::game_end::GameEnd;
use launcher_core::types::{PlayMode, SignInVerdict};

use super::{Action, Model, Progress, Tab};
use crate::assets::BrandTextures;
use crate::theme::{self, Tone};

const CANVAS_W: f32 = 960.0;
const CANVAS_H: f32 = 640.0;
const FOOTER_TEXT: Color32 = Color32::from_rgb(0xF7, 0xEB, 0xD3);
const FOOTER_LINK_HOVER: Color32 = Color32::from_rgb(0xFF, 0xF4, 0xDF);

pub fn show(ui: &mut Ui, m: &mut Model, textures: &BrandTextures, actions: &mut Vec<Action>) {
    let available = ui.max_rect();
    ui.painter().rect_filled(available, 0.0, theme::BG);

    let origin = egui::pos2(
        (available.center().x - CANVAS_W * 0.5).max(available.left()),
        (available.center().y - CANVAS_H * 0.5).max(available.top()),
    );
    let canvas = Rect::from_min_size(origin, egui::vec2(CANVAS_W, CANVAS_H));
    let full_uv = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));

    if let Some(bg) = &textures.background {
        ui.painter().image(bg.id(), canvas, full_uv, Color32::WHITE);
        if available.width() > CANVAS_W + 1.0 || available.height() > CANVAS_H + 1.0 {
            ui.painter().rect_stroke(
                canvas,
                0.0,
                Stroke::new(1.0, theme::BRONZE_DIM),
                StrokeKind::Outside,
            );
        }
    } else {
        theme::paint_fallback_backdrop(ui.painter(), canvas, &m.brand.display_name);
    }

    super::chrome::main_status_overlay(ui, canvas, m, actions);

    let panel_rect = rel_rect(canvas, 230.0, 262.0, 500.0, 170.0);
    if let Some(panel) = &textures.panel {
        ui.painter()
            .image(panel.id(), panel_rect, full_uv, Color32::WHITE);
    } else {
        theme::paint_fallback_panel(ui.painter(), panel_rect);
    }

    paint_status_lines(ui, canvas, m);
    paint_progress_section(ui, canvas, m);
    paint_primary_cta(ui, canvas, m, actions);
    paint_secondary_row(ui, canvas, m, actions);
    if m.crash_question {
        paint_crash_question(ui, canvas, m, actions);
    }

    paint_footer(ui, canvas, m, actions);
}

fn rel_rect(canvas: Rect, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(canvas.min + egui::vec2(x, y), egui::vec2(w, h))
}

fn has_update_available(m: &Model) -> bool {
    m.status.as_ref().is_some_and(|s| {
        matches!(
            (&s.installed_version, &s.available),
            (Some(inst), Some(avail)) if *inst != avail.version
        )
    })
}

fn active_error(m: &Model) -> Option<&str> {
    m.status_error
        .as_deref()
        .or(m.last_action_error.as_deref())
}

fn status_rows(m: &Model) -> Vec<(String, Color32)> {
    let d2r = match &m.status {
        None => ("Checking installation\u{2026}".to_owned(), theme::DIM_GOLD),
        Some(s) => {
            let color = if s.d2r.is_some() {
                theme::PARCHMENT
            } else {
                theme::WARN
            };
            (m.d2r_summary(), color)
        }
    };

    let (sign_in_text, sign_in_tone) = m.main_sign_in_line();
    let sign_in_color = match sign_in_tone {
        Tone::Ok => theme::OK,
        Tone::Warn => theme::WARN,
        Tone::Error => theme::ERR,
        Tone::Muted | Tone::Info => theme::DIM_GOLD,
    };

    let native_linux = m.show_linux_section() && !m.show_legacy_wine_controls();
    let mod_row = match &m.status {
        None => ("Mod status: loading\u{2026}".to_owned(), theme::DIM_GOLD),
        Some(s) => match (&s.installed_version, &s.available) {
            (Some(inst), Some(avail)) if *inst == avail.version => {
                let mut text = if native_linux {
                    format!("Installed: {inst}  \u{00b7}  Native Linux")
                } else {
                    format!("Installed: {inst}  \u{00b7}  Up to date")
                };
                if !avail.complete {
                    text.push_str("  \u{00b7}  Test package");
                }
                (text, theme::PARCHMENT)
            }
            (Some(inst), Some(avail)) => {
                let mut text = format!("Installed: {inst}  \u{00b7}  Update: {}", avail.version);
                if !avail.complete {
                    text.push_str("  \u{00b7}  Test package");
                }
                (text, theme::GOLD)
            }
            (None, Some(avail)) => {
                let mut text = format!("Not installed  \u{00b7}  Available: {}", avail.version);
                if !avail.complete {
                    text.push_str("  \u{00b7}  Test package");
                }
                (text, theme::PARCHMENT)
            }
            (Some(inst), None) => {
                let text = if native_linux {
                    format!("Installed: {inst}  \u{00b7}  Native Linux")
                } else {
                    format!("Installed: {inst}")
                };
                (text, theme::PARCHMENT)
            }
            (None, None) => ("Not installed  \u{00b7}  Offline".to_owned(), theme::WARN),
        },
    };

    let sign_in_missing = m
        .status
        .as_ref()
        .and_then(|s| s.sign_in.as_ref())
        .is_some_and(|info| info.verdict == SignInVerdict::Missing);

    let mut rows = Vec::with_capacity(4);
    rows.push(d2r);
    rows.push((sign_in_text, sign_in_color));
    rows.push(mod_row);

    if let Some(err) = active_error(m) {
        rows.push((err.to_owned(), theme::ERR));
    } else if let Some(notice) = &m.host.notice {
        rows.push((notice.clone(), theme::GOLD));
    } else if m.starting.is_none()
        && m.play_problem.is_none()
        && m.status.as_ref().is_some_and(|s| s.game_running)
    {
        rows.push(("Game is currently running".to_owned(), theme::GOLD));
    } else if m.status.as_ref().is_some_and(|s| s.foreign_install) {
        rows.push((
            "Folder belongs to another product (open Settings)".to_owned(),
            theme::WARN,
        ));
    } else if let Some(warn) = m
        .detection
        .warnings
        .iter()
        .find(|w| !(sign_in_missing && SIGN_IN_WARNINGS.contains(&w.code.as_str())))
    {
        rows.push((warn.message.clone(), theme::WARN));
    }

    rows
}

const STATUS_FONT_SIZES: [f32; 4] = [14.0, 13.0, 12.0, 11.0];
/// Follow from a missing sign-in, which has its own row.
const SIGN_IN_WARNINGS: [&str; 3] = [
    "cookie-path-missing",
    "machine-guid-missing",
    "volume-serial-missing",
];

/// Wrapped rows in the largest font that fits; only an oversized row is shortened, and only at the smallest size.
fn layout_status_rows(
    painter: &egui::Painter,
    rows: &[(String, Color32)],
    size: egui::Vec2,
) -> (Vec<Arc<Galley>>, f32) {
    let layout = |text: &str, color: Color32, font_size: f32, max_rows: usize| {
        let mut job = LayoutJob::simple(text.to_owned(), theme::body_font(font_size), color, size.x);
        job.wrap.max_rows = max_rows;
        painter.layout_job(job)
    };
    let height = |galleys: &[Arc<Galley>]| galleys.iter().map(|g| g.size().y).sum::<f32>();
    let mut galleys = Vec::new();
    for font_size in STATUS_FONT_SIZES {
        galleys = rows
            .iter()
            .map(|(text, color)| layout(text, *color, font_size, usize::MAX))
            .collect();
        if height(&galleys) <= size.y {
            break;
        }
    }
    let smallest = STATUS_FONT_SIZES[STATUS_FONT_SIZES.len() - 1];
    while height(&galleys) > size.y {
        let Some(idx) = (0..galleys.len()).max_by_key(|i| galleys[*i].rows.len()) else {
            break;
        };
        let lines = galleys[idx].rows.len();
        if lines <= 1 {
            break;
        }
        galleys[idx] = layout(&rows[idx].0, rows[idx].1, smallest, lines - 1);
    }
    let total = height(&galleys);
    (galleys, total)
}

fn paint_status_lines(ui: &Ui, canvas: Rect, m: &Model) {
    let status_rect = rel_rect(canvas, 270.0, 282.0, 420.0, 78.0);
    let painter = ui.painter().with_clip_rect(status_rect);
    let rows = status_rows(m);
    let (galleys, total) = layout_status_rows(&painter, &rows, status_rect.size());
    let gap = ((status_rect.height() - total) / galleys.len().max(1) as f32).clamp(0.0, 6.0);
    let used = total + gap * galleys.len() as f32;
    let mut y = status_rect.top() + (status_rect.height() - used) * 0.5 + gap * 0.5;
    for (galley, (_, color)) in galleys.into_iter().zip(&rows) {
        let height = galley.size().y;
        theme::paint_shadowed_galley(&painter, egui::pos2(status_rect.left(), y), galley, *color);
        y += height + gap;
    }
}

fn paint_progress_section(ui: &Ui, canvas: Rect, m: &Model) {
    let line_rect = rel_rect(canvas, 270.0, 362.0, 420.0, 20.0);
    let painter = ui.painter().with_clip_rect(line_rect);
    let font = theme::body_font(14.0);
    let installed = m
        .status
        .as_ref()
        .is_some_and(|s| s.installed_version.is_some());

    let active_err = active_error(m);
    let (summary, color) = if let Some(op) = m.busy {
        let stage = if m.stage.is_empty() {
            op.label()
        } else {
            m.stage.as_str()
        };
        let text = match &m.progress {
            Some(p) if p.fraction().is_some() => {
                if p.label.is_empty() {
                    format!("{stage}: {} / {}", p.done, p.total)
                } else {
                    format!("{stage}: {} / {} {}", p.done, p.total, p.label)
                }
            }
            _ => format!("{stage}\u{2026}"),
        };
        (text, theme::GOLD)
    } else if active_err.is_some() {
        (
            "Action failed \u{2014} click Log for details".to_owned(),
            theme::ERR,
        )
    } else if m.starting.is_some() {
        ("Starting the game\u{2026}".to_owned(), theme::GOLD)
    } else if let Some(end) = m.play_problem {
        let text = match end {
            GameEnd::SignIn => "Battle.net sign-in needed",
            GameEnd::Crashed => super::CRASH_TEXT.trim_end_matches('.'),
            _ => super::GAME_FAILED_TITLE,
        };
        (text.to_owned(), theme::ERR)
    } else if m.status.is_none() {
        ("Loading\u{2026}".to_owned(), theme::DIM_GOLD)
    } else if installed && m.play_blocked().is_none() {
        ("Ready to play".to_owned(), theme::GOLD)
    } else if !installed && m.install_blocked().is_none() {
        ("Ready to install".to_owned(), theme::GOLD)
    } else if let Some(reason) = m.play_blocked().or_else(|| m.install_blocked()) {
        (reason, theme::WARN)
    } else {
        ("Ready".to_owned(), theme::GOLD)
    };

    let font = STATUS_FONT_SIZES
        .into_iter()
        .map(theme::body_font)
        .find(|f| text_width(&painter, &summary, f) <= line_rect.width())
        .unwrap_or(font);
    let fitted = ellipsize_end(&painter, &summary, &font, line_rect.width());
    theme::paint_shadowed_text(
        &painter,
        line_rect.center(),
        Align2::CENTER_CENTER,
        &fitted,
        font,
        color,
    );

    let bar_rect = rel_rect(canvas, 272.0, 389.0, 416.0, 9.0);
    let fraction = m.progress.as_ref().and_then(Progress::fraction);
    let installed_ready = m.busy.is_none() && installed && active_err.is_none();
    theme::paint_molten_progress_bar(
        ui.painter(),
        bar_rect,
        fraction,
        m.busy.is_some(),
        installed_ready,
        ui.input(|i| i.time),
    );
    if m.busy.is_some() && fraction.is_none() {
        ui.ctx().request_repaint();
    }
}

fn paint_primary_cta(ui: &mut Ui, canvas: Rect, m: &Model, actions: &mut Vec<Action>) {
    let installed = m
        .status
        .as_ref()
        .is_some_and(|s| s.installed_version.is_some());
    let update_available = has_update_available(m);

    let (label, enabled, blocked_reason, action) = if m.busy.is_some() {
        let enabled = m.stop_enabled();
        let reason = (!enabled).then(|| "This step cannot be interrupted".to_owned());
        ("STOP", enabled, reason, Action::Stop)
    } else if !installed {
        let blocked = m.install_blocked();
        ("INSTALL", blocked.is_none(), blocked, Action::Install)
    } else if m.play_blocked().is_some() && update_available && m.install_blocked().is_none() {
        ("UPDATE", true, None, Action::Install)
    } else {
        let blocked = m.play_blocked();
        let label = if m.play_mode() == PlayMode::Online { "PLAY ONLINE" } else { "PLAY" };
        (label, blocked.is_none(), blocked, Action::Play)
    };

    let cta_rect = rel_rect(canvas, 360.0, 444.0, 240.0, 60.0);
    let resp = theme::hero_cta_button(ui, cta_rect, label, enabled);
    if resp.clicked() && enabled {
        actions.push(action);
    } else if let Some(reason) = blocked_reason {
        show_tooltip(resp, &reason);
    }
}

/// Widths of Update, Repair, Verify, Install Folder, Host, Saves, Settings and Log.
const SECONDARY_WIDTHS: [f32; 8] = [100.0, 100.0, 100.0, 144.0, 108.0, 100.0, 100.0, 100.0];
const SECONDARY_GAP: f32 = 6.0;

fn secondary_slot(canvas: Rect, idx: usize) -> Rect {
    let total = SECONDARY_WIDTHS.iter().sum::<f32>()
        + (SECONDARY_WIDTHS.len() - 1) as f32 * SECONDARY_GAP;
    let before = SECONDARY_WIDTHS[..idx].iter().sum::<f32>() + idx as f32 * SECONDARY_GAP;
    let x = (CANVAS_W - total) * 0.5 + before;
    rel_rect(canvas, x, 516.0, SECONDARY_WIDTHS[idx], 34.0)
}

fn paint_secondary_row(ui: &mut Ui, canvas: Rect, m: &Model, actions: &mut Vec<Action>) {
    let installed = m
        .status
        .as_ref()
        .is_some_and(|s| s.installed_version.is_some());
    let update_available = has_update_available(m);

    let slot = |idx: usize| secondary_slot(canvas, idx);

    let (upd_enabled, upd_highlight, upd_action, upd_tip) = if installed && update_available {
        let blocked = m.install_blocked();
        (blocked.is_none(), true, Action::Install, blocked)
    } else {
        let blocked = m.busy_reason();
        let tip = blocked
            .clone()
            .or_else(|| Some("Check for updates".to_owned()));
        (blocked.is_none(), false, Action::Refresh, tip)
    };
    let resp = theme::gothic_small_button(ui, slot(0), "Update", upd_enabled, upd_highlight);
    if resp.clicked() && upd_enabled {
        actions.push(upd_action);
    } else if let Some(tip) = upd_tip {
        show_tooltip(resp, &tip);
    }

    let repair_blocked = m.repair_blocked();
    let repair_enabled = repair_blocked.is_none();
    let resp = theme::gothic_small_button(ui, slot(1), "Repair", repair_enabled, false);
    if resp.clicked() && repair_enabled {
        actions.push(Action::Repair);
    } else if let Some(reason) = repair_blocked {
        show_tooltip(resp, &reason);
    }

    let verify_blocked = m.verify_blocked();
    let verify_enabled = verify_blocked.is_none();
    let resp = theme::gothic_small_button(ui, slot(2), "Verify", verify_enabled, false);
    if resp.clicked() && verify_enabled {
        actions.push(Action::VerifyData);
    } else if let Some(reason) = verify_blocked {
        show_tooltip(resp, &reason);
    }

    let folder_blocked = m.open_install_folder_blocked();
    let folder_enabled = folder_blocked.is_none();
    let resp = theme::gothic_small_button(ui, slot(3), "Install Folder", folder_enabled, false);
    if resp.clicked() && folder_enabled {
        actions.push(Action::OpenInstallFolder);
    } else if let Some(reason) = folder_blocked {
        show_tooltip(resp, &reason);
    } else if let Some(dir) = m.install_dir() {
        show_tooltip(resp, &format!("Open {}", dir.display()));
    }

    let host_active = m.host.status.state.is_active();
    let host_label = if host_active { "Host (Live)" } else { "Host" };
    let resp = theme::gothic_small_button(ui, slot(4), host_label, true, host_active);
    if resp.clicked() {
        actions.push(Action::SelectTab(Tab::Host));
    } else if host_active {
        show_tooltip(
            resp,
            &format!("Game node is {}", m.host.status.state.label()),
        );
    }

    let resp = theme::gothic_small_button(ui, slot(5), "Saves", true, false);
    if resp.clicked() {
        actions.push(Action::SelectTab(Tab::Saves));
    }

    let resp = theme::gothic_small_button(ui, slot(6), "Settings", true, false);
    if resp.clicked() {
        actions.push(Action::SelectTab(Tab::Settings));
    }

    let log_label = if m.log.is_empty() {
        "Log".to_owned()
    } else {
        format!("Log ({})", m.log.len())
    };
    let log_highlight = m.log_open || active_error(m).is_some();
    let resp = theme::gothic_small_button(ui, slot(7), &log_label, true, log_highlight);
    if resp.clicked() {
        actions.push(Action::ToggleLog);
    }
}

/// A strip between the buttons and the footer, so that Play stays free.
fn paint_crash_question(ui: &mut Ui, canvas: Rect, m: &Model, actions: &mut Vec<Action>) {
    let strip = rel_rect(canvas, 190.0, 558.0, 580.0, 44.0);
    let painter = ui.painter();
    painter.rect_filled(strip, 6.0, Color32::from_rgba_unmultiplied(20, 10, 6, 235));
    painter.rect_stroke(strip, 6.0, Stroke::new(1.0, theme::BRONZE), StrokeKind::Inside);
    theme::paint_shadowed_text(
        painter,
        strip.left_center() + egui::vec2(14.0, 0.0),
        Align2::LEFT_CENTER,
        super::CRASH_QUESTION,
        theme::body_font(15.0),
        theme::PARCHMENT,
    );
    let busy = m.busy_reason();
    let create = Rect::from_min_size(strip.min + egui::vec2(326.0, 6.0), egui::vec2(136.0, 32.0));
    let resp = theme::gothic_small_button(ui, create, "Create report", busy.is_none(), true);
    if resp.clicked() && busy.is_none() {
        actions.push(Action::AskReport);
    } else if let Some(reason) = busy {
        show_tooltip(resp, &reason);
    }
    let later = Rect::from_min_size(strip.min + egui::vec2(470.0, 6.0), egui::vec2(100.0, 32.0));
    if theme::gothic_small_button(ui, later, "Not now", true, false).clicked() {
        actions.push(Action::DismissCrash);
    }
}

fn main_footer_text(m: &Model) -> String {
    let version = super::chrome::launcher_version(m);
    let credit = m.brand.footer_credit.trim();
    if !credit.is_empty() {
        format!("Launcher v{version}  \u{00b7}  {credit}")
    } else {
        format!("{}  \u{00b7}  v{version}", m.brand.display_name)
    }
}

fn paint_feathered_scrim(painter: &egui::Painter, center: Pos2, size: egui::Vec2, clip: Rect) {
    const LAYERS: [(f32, f32, u8); 9] = [
        (64.0, 15.0, 12),
        (54.0, 13.0, 16),
        (45.0, 11.0, 20),
        (37.0, 9.0, 24),
        (29.0, 7.5, 28),
        (22.0, 6.0, 32),
        (16.0, 4.5, 34),
        (11.0, 3.5, 36),
        (6.0, 2.5, 38),
    ];
    let scrim_painter = painter.with_clip_rect(clip);
    for (pad_x, pad_y, alpha) in LAYERS {
        let rect = Rect::from_center_size(
            center,
            egui::vec2(size.x + pad_x * 2.0, size.y + pad_y * 2.0),
        );
        let rounding = rect.height() * 0.5;
        scrim_painter.rect_filled(
            rect,
            rounding,
            Color32::from_rgba_unmultiplied(7, 4, 3, alpha),
        );
    }
}

fn paint_outlined_footer_text(
    painter: &egui::Painter,
    pos: Pos2,
    text: &str,
    font: &FontId,
    color: Color32,
) {
    const SHADOW_LAYERS: [(f32, f32, u8); 2] = [(0.0, 2.6, 115), (0.0, 1.6, 185)];
    const OUTLINE_OFFSETS: [(f32, f32); 8] = [
        (-1.25, 0.0),
        (1.25, 0.0),
        (0.0, -1.25),
        (0.0, 1.25),
        (-0.95, -0.95),
        (0.95, -0.95),
        (-0.95, 0.95),
        (0.95, 0.95),
    ];
    for (dx, dy, alpha) in SHADOW_LAYERS {
        painter.text(
            pos + egui::vec2(dx, dy),
            Align2::CENTER_CENTER,
            text,
            font.clone(),
            Color32::from_rgba_unmultiplied(7, 4, 3, alpha),
        );
    }
    let outline = Color32::from_rgba_unmultiplied(10, 6, 4, 240);
    for (dx, dy) in OUTLINE_OFFSETS {
        painter.text(
            pos + egui::vec2(dx, dy),
            Align2::CENTER_CENTER,
            text,
            font.clone(),
            outline,
        );
    }
    painter.text(pos, Align2::CENTER_CENTER, text, font.clone(), color);
}

fn paint_footer(ui: &mut Ui, canvas: Rect, m: &Model, out: &mut Vec<Action>) {
    let footer_y = canvas.top() + 618.0;
    let font = theme::body_font(13.5);
    let link_font = theme::body_font(12.5);

    let links = &m.brand.links;
    let items: [(&str, &str); 3] = [
        ("Website", links.homepage.as_str()),
        ("Issues", links.issues.as_str()),
        ("Source", links.source.as_str()),
    ];
    let mut link_slots = Vec::new();
    let mut cursor_x = canvas.right() - 14.0;
    for (idx, (label, url)) in items.into_iter().rev().enumerate() {
        if url.is_empty() {
            continue;
        }
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), link_font.clone(), Color32::WHITE);
        let pill_w = galley.size().x + 6.0;
        let rect = Rect::from_center_size(
            egui::pos2(cursor_x - pill_w * 0.5, footer_y),
            egui::vec2(pill_w, 18.0),
        );
        link_slots.push((idx, label, url, rect, galley.size()));
        cursor_x = rect.left() - 10.0;
    }

    let max_w = if link_slots.is_empty() {
        canvas.width() - 32.0
    } else {
        let half = (cursor_x - 4.0 - canvas.center().x).max(0.0);
        (half * 2.0).min(canvas.width() - 32.0)
    };
    let raw_text = main_footer_text(m);
    let center_text = ellipsize_end(ui.painter(), &raw_text, &font, max_w);
    let galley = ui
        .painter()
        .layout_no_wrap(center_text.clone(), font.clone(), FOOTER_TEXT);
    let center_pos = egui::pos2(canvas.center().x, footer_y);
    paint_feathered_scrim(ui.painter(), center_pos, galley.size(), canvas);
    paint_outlined_footer_text(ui.painter(), center_pos, &center_text, &font, FOOTER_TEXT);

    for (idx, label, url, rect, size) in link_slots {
        let resp = ui
            .interact(
                rect,
                ui.id().with(("main_footer_link", idx)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(url);
        let color = if resp.hovered() {
            FOOTER_LINK_HOVER
        } else {
            FOOTER_TEXT
        };
        paint_feathered_scrim(ui.painter(), rect.center(), size, canvas);
        paint_outlined_footer_text(ui.painter(), rect.center(), label, &link_font, color);
        if resp.clicked() {
            out.push(Action::OpenLink(url.to_owned()));
        }
    }
}

fn show_tooltip(resp: egui::Response, text: &str) {
    // Custom gothic buttons interact with `Sense::hover` while disabled, so `resp.enabled()` stays true.
    if resp.enabled() {
        resp.on_hover_text(text);
    } else {
        resp.on_disabled_hover_text(text);
    }
}

fn text_width(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    painter
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x
}

fn ellipsize_end(painter: &egui::Painter, text: &str, font: &FontId, max_w: f32) -> String {
    if text_width(painter, text, font) <= max_w {
        return text.to_owned();
    }
    const ELLIPSIS: &str = "\u{2026}";
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push_str(ELLIPSIS);
        if text_width(painter, &candidate, font) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        ELLIPSIS.to_owned()
    } else {
        let prefix: String = chars[..lo].iter().collect();
        format!("{}{ELLIPSIS}", prefix.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use launcher_core::brand::Brand;
    use launcher_core::types::{
        AvailableRelease, D2rBuildInfo, D2rInstall, LaunchConfig, PreflightWarning, SignInInfo,
        SignInVerdict, Status, WinePrefix,
    };

    use super::*;

    fn test_model() -> Model {
        let brand = Brand::from_str(
            r#"{
                "schemaVersion": 1, "productId": "example-mod", "displayName": "Example Mod",
                "launcherName": "Example Mod Launcher", "exeBaseName": "Example-Mod-Launcher",
                "userAgent": "Example-Mod-Launcher", "site": "https://example.invalid/example-mod/",
                "defaultChannel": "stable", "channels": ["stable"], "dataFolder": "example-mod-launcher",
                "installFolder": "Example Mod", "archiveBase": "example-mod", "requiredMods": ["example-mod"],
                "links": { "homepage": "https://example.invalid/", "issues": "", "source": "" }
            }"#,
        )
        .unwrap();
        let mut model = Model::new(brand, PathBuf::from("/data"), Instant::now());
        model.status = Some(Status {
            launcher_version: "0.1.0".into(),
            product_id: "example-mod".into(),
            display_name: "Example Mod".into(),
            site: "https://example.invalid/example-mod/".into(),
            channel: "stable".into(),
            install_dir: PathBuf::from("/install"),
            installed_version: None,
            foreign_install: false,
            available: None,
            offline_reason: None,
            launcher_update: None,
            d2r: None,
            sign_in: None,
            game_running: false,
            d2r_error: None,
        });
        model
    }

    fn healthy_model(platform_is_windows: bool, online: bool) -> Model {
        let mut m = test_model();
        m.platform_is_windows = platform_is_windows;
        let status = m.status.as_mut().unwrap();
        status.d2r = Some(D2rInstall {
            path: PathBuf::from("/d2r"),
            source: "settings".into(),
            build_info: Some(D2rBuildInfo {
                version: "3.4.95032".into(),
                build: "95032".into(),
                branch: "osi".into(),
                raw: String::new(),
            }),
        });
        status.sign_in = Some(SignInInfo {
            verdict: SignInVerdict::Valid,
            account_ts: Some(1_700_000_000),
            age_days: Some(2),
            message: "signed in (2 days old)".into(),
        });
        status.installed_version = Some("1.2.0".into());
        status.available = online.then(|| AvailableRelease {
            version: "1.2.0".into(),
            name: "Example Mod 1.2.0".into(),
            complete: true,
            d2r: None,
            launch: LaunchConfig::default(),
            total_size: 1024,
        });
        m
    }

    #[test]
    fn native_linux_healthy_status_rows_are_clean_online_and_offline() {
        for online in [true, false] {
            let mut m = healthy_model(false, online);
            m.detection.prefixes.push(WinePrefix {
                path: PathBuf::from("/opt/pfx"),
                source: "lutris".into(),
                has_d2r: true,
            });
            m.settings.prefix = Some(PathBuf::from("/opt/pfx"));

            let rows = status_rows(&m);
            assert_eq!(
                rows,
                vec![
                    ("Diablo II: Resurrected 3.4.95032".into(), theme::PARCHMENT),
                    ("D2R ownership: Verified".into(), theme::OK),
                    (
                        "Installed: 1.2.0  \u{00b7}  Native Linux".into(),
                        theme::PARCHMENT
                    ),
                ]
            );
            for (text, _) in &rows {
                assert!(!text.contains("Wine prefix"), "{text}");
                assert!(!text.contains("Prefix:"), "{text}");
                assert!(!text.contains("Folder:"), "{text}");
                assert!(!text.contains(", settings"), "{text}");
            }
        }
    }

    #[test]
    fn windows_healthy_status_rows_are_clean_online_and_offline() {
        let online_rows = status_rows(&healthy_model(true, true));
        assert_eq!(
            online_rows,
            vec![
                ("Diablo II: Resurrected 3.4.95032".into(), theme::PARCHMENT),
                ("D2R ownership: Verified".into(), theme::OK),
                (
                    "Installed: 1.2.0  \u{00b7}  Up to date".into(),
                    theme::PARCHMENT
                ),
            ]
        );

        let offline_rows = status_rows(&healthy_model(true, false));
        assert_eq!(
            offline_rows,
            vec![
                ("Diablo II: Resurrected 3.4.95032".into(), theme::PARCHMENT),
                ("D2R ownership: Verified".into(), theme::OK),
                ("Installed: 1.2.0".into(), theme::PARCHMENT),
            ]
        );

        for (text, _) in online_rows.iter().chain(offline_rows.iter()) {
            assert!(!text.contains("Native Linux"), "{text}");
            assert!(!text.contains("Prefix:"), "{text}");
            assert!(!text.contains("Wine"), "{text}");
            assert!(!text.contains("Folder:"), "{text}");
        }
    }

    #[test]
    fn update_available_missing_sign_in_and_alerts_render_expected_rows() {
        let mut m = healthy_model(false, true);
        let status = m.status.as_mut().unwrap();
        status.available.as_mut().unwrap().version = "1.3.0".into();
        status.available.as_mut().unwrap().complete = false;
        status.sign_in = Some(SignInInfo {
            verdict: SignInVerdict::Missing,
            account_ts: None,
            age_days: None,
            message: "no cookie found (open Settings)".into(),
        });
        m.last_action_error = Some("Install failed: network reset".into());

        let rows = status_rows(&m);
        assert_eq!(
            rows,
            vec![
                ("Diablo II: Resurrected 3.4.95032".into(), theme::PARCHMENT),
                (
                    "D2R ownership: no cookie found (open Settings)".into(),
                    theme::WARN
                ),
                (
                    "Installed: 1.2.0  \u{00b7}  Update: 1.3.0  \u{00b7}  Test package".into(),
                    theme::GOLD
                ),
                ("Install failed: network reset".into(), theme::ERR),
            ]
        );

        m.last_action_error = None;
        m.status.as_mut().unwrap().game_running = true;
        assert_eq!(
            status_rows(&m).last(),
            Some(&("Game is currently running".into(), theme::GOLD))
        );

        m.status.as_mut().unwrap().game_running = false;
        m.status.as_mut().unwrap().foreign_install = true;
        assert_eq!(
            status_rows(&m).last(),
            Some(&(
                "Folder belongs to another product (open Settings)".into(),
                theme::WARN
            ))
        );

        m.status.as_mut().unwrap().foreign_install = false;
        m.detection.warnings.push(PreflightWarning {
            code: "warn".into(),
            message: "Check graphics driver".into(),
        });
        assert_eq!(
            status_rows(&m).last(),
            Some(&("Check graphics driver".into(), theme::WARN))
        );
    }

    #[test]
    fn long_status_rows_wrap_and_are_never_cut() {
        let long = [
            "No Battle.net sign-in record found. Start Diablo II: Resurrected once through the Battle.net app and sign in.",
            "The last Battle.net sign-in was 45 days ago; the game needs one within 30 days. Start the Battle.net app and sign in.",
        ];
        for assets in [
            crate::assets::EmbeddedBrandAssets::default(),
            crate::assets::EMBEDDED_BRAND_ASSETS,
        ] {
            for (text, extra) in [(long[0], None), (long[1], None), (long[1], Some("No Windows MachineGuid found. Set Machine GUID in Settings."))] {
                let mut m = healthy_model(false, true);
                m.status.as_mut().unwrap().sign_in = Some(SignInInfo {
                    verdict: SignInVerdict::Expired,
                    account_ts: None,
                    age_days: None,
                    message: text.into(),
                });
                m.last_action_error = extra.map(str::to_owned);
                let rows = status_rows(&m);
                let ctx = egui::Context::default();
                theme::apply_with_assets(&ctx, &assets);
                let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let size = egui::vec2(420.0, 78.0);
                    let (galleys, total) = layout_status_rows(ui.painter(), &rows, size);
                    assert!(total <= size.y, "{total} px for {text}");
                    for galley in galleys {
                        assert!(!galley.elided, "{}", galley.text());
                        assert!(galley.size().x <= size.x);
                    }
                });
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn a_missing_sign_in_is_said_once() {
        let mut m = healthy_model(false, true);
        m.detection.warnings.push(PreflightWarning {
            code: "cookie-path-missing".into(),
            message: "No Battle.net sign-in found.".into(),
        });
        assert_eq!(status_rows(&m).len(), 4);
        let sign_in = m.status.as_mut().unwrap().sign_in.as_mut().unwrap();
        sign_in.verdict = SignInVerdict::Missing;
        assert_eq!(status_rows(&m).len(), 3);
    }

    #[test]
    fn main_footer_text_uses_footer_credit_when_present_and_falls_back_otherwise() {
        let mut m = test_model();
        assert_eq!(main_footer_text(&m), "Example Mod  \u{00b7}  v0.1.0");

        m.brand.footer_credit = "   ".into();
        assert_eq!(main_footer_text(&m), "Example Mod  \u{00b7}  v0.1.0");

        m.brand.footer_credit = "  Original mod by Test Author.  ".into();
        assert_eq!(
            main_footer_text(&m),
            "Launcher v0.1.0  \u{00b7}  Original mod by Test Author."
        );

        m.status = None;
        assert_eq!(
            main_footer_text(&m),
            format!(
                "Launcher v{}  \u{00b7}  Original mod by Test Author.",
                env!("CARGO_PKG_VERSION")
            )
        );
    }

    #[test]
    fn main_screen_renders_cleanly_for_native_linux_and_windows() {
        for (platform_is_windows, with_error, with_credit) in [
            (false, false, false),
            (true, false, true),
            (false, true, true),
        ] {
            let mut m = healthy_model(platform_is_windows, true);
            if with_error {
                m.last_action_error = Some("Refresh failed: connection timed out".into());
            }
            if with_credit {
                m.brand.footer_credit = "Original mod by Test Author.".into();
            }
            let textures = BrandTextures::new();
            let mut actions = Vec::new();
            let ctx = egui::Context::default();
            let raw_input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(CANVAS_W, CANVAS_H),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(raw_input, |ui| {
                show(ui, &mut m, &textures, &mut actions);
            });
            assert!(!output.shapes.is_empty());
            assert!(actions.is_empty());
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn secondary_row_buttons_fit_cleanly_within_slots_and_canvas() {
        let embedded = crate::assets::EMBEDDED_BRAND_ASSETS;
        for (name, assets) in [
            ("default", crate::assets::EmbeddedBrandAssets::default()),
            ("embedded", embedded),
        ] {
            let ctx = egui::Context::default();
            theme::apply_with_assets(&ctx, &assets);
            let raw_input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(CANVAS_W, CANVAS_H),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(raw_input, |ui| {
                let canvas = ui.max_rect();
                let font = theme::display_font_for(ui.ctx(), 14.5);
                assert!(secondary_slot(canvas, 7).right() <= canvas.right() - 16.0);
                for (idx, label) in [
                    "Update",
                    "Repair",
                    "Verify",
                    "Install Folder",
                    "Host (Live)",
                    "Saves",
                    "Settings",
                    "Log (200)",
                ]
                .into_iter()
                .enumerate()
                {
                    let w = text_width(ui.painter(), label, &font);
                    let inner = secondary_slot(canvas, idx).width() - 8.0;
                    assert!(
                        w <= inner,
                        "{name} font: label {label:?} width {w:.1}px exceeds inner slot width {inner}px"
                    );
                }
            });
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn install_folder_button_emits_action_only_when_folder_exists() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let existing = std::env::temp_dir().join(format!(
            "launcher-gui-main-folder-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&existing).unwrap();
        let missing = existing.join("missing");

        let click_slot_3 = |m: &mut Model| -> Vec<Action> {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let textures = BrandTextures::new();
            let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(CANVAS_W, CANVAS_H));
            let pos = secondary_slot(canvas, 3).center();
            let mut actions = Vec::new();
            let base = || egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(CANVAS_W, CANVAS_H),
                )),
                ..Default::default()
            };
            let mut down = base();
            down.events.push(egui::Event::PointerMoved(pos));
            down.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            let mut up = base();
            up.events.push(egui::Event::PointerMoved(pos));
            up.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            for raw in [base(), down, up] {
                let out = ctx.run_ui(raw, |ui| show(ui, m, &textures, &mut actions));
                out.drop_without_applying_deltas();
            }
            actions
        };

        let mut m = healthy_model(false, true);
        m.status.as_mut().unwrap().install_dir = missing;
        assert!(click_slot_3(&mut m).is_empty());

        m.status.as_mut().unwrap().install_dir = existing.clone();
        assert_eq!(click_slot_3(&mut m), vec![Action::OpenInstallFolder]);

        let _ = std::fs::remove_dir_all(&existing);
    }
}
