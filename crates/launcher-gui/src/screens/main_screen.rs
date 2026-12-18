//! Full-bleed gothic main screen: hero artwork, stone status panel, primary CTA and secondary row.

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, Ui};

use super::{Action, Model, Progress, Tab};
use crate::assets::BrandTextures;
use crate::theme::{self, Tone};

const CANVAS_W: f32 = 960.0;
const CANVAS_H: f32 = 640.0;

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

    super::chrome::paint_main_footer(ui, canvas, m, actions);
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

    let mut rows = Vec::with_capacity(4);
    rows.push(d2r);
    rows.push((sign_in_text, sign_in_color));
    rows.push(mod_row);

    if let Some(err) = active_error(m) {
        rows.push((err.to_owned(), theme::ERR));
    } else if m.status.as_ref().is_some_and(|s| s.game_running) {
        rows.push(("Game is currently running".to_owned(), theme::GOLD));
    } else if m.status.as_ref().is_some_and(|s| s.foreign_install) {
        rows.push((
            "Folder belongs to another product (open Settings)".to_owned(),
            theme::WARN,
        ));
    } else if let Some(warn) = m.detection.warnings.first() {
        rows.push((warn.message.clone(), theme::WARN));
    }

    rows
}

fn paint_status_lines(ui: &Ui, canvas: Rect, m: &Model) {
    let status_rect = rel_rect(canvas, 270.0, 282.0, 420.0, 78.0);
    let painter = ui.painter().with_clip_rect(status_rect);
    let font = theme::body_font(14.0);
    let max_w = status_rect.width();

    let rows = status_rows(m);
    let (row_h, start_y) = if rows.len() <= 3 {
        let row_h = 24.0;
        let start_y = status_rect.top() + (status_rect.height() - rows.len() as f32 * row_h) * 0.5;
        (row_h, start_y)
    } else {
        (19.5, status_rect.top())
    };

    for (idx, (raw_text, color)) in rows.into_iter().enumerate() {
        let text = ellipsize_end(&painter, &raw_text, &font, max_w);
        let y = start_y + (idx as f32 + 0.5) * row_h;
        theme::paint_shadowed_text(
            &painter,
            egui::pos2(status_rect.left(), y),
            Align2::LEFT_CENTER,
            &text,
            font.clone(),
            color,
        );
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
        ("PLAY", blocked.is_none(), blocked, Action::Play)
    };

    let cta_rect = rel_rect(canvas, 360.0, 444.0, 240.0, 60.0);
    let resp = theme::hero_cta_button(ui, cta_rect, label, enabled);
    if resp.clicked() && enabled {
        actions.push(action);
    } else if let Some(reason) = blocked_reason {
        show_tooltip(resp, &reason);
    }
}

fn paint_secondary_row(ui: &mut Ui, canvas: Rect, m: &Model, actions: &mut Vec<Action>) {
    let installed = m
        .status
        .as_ref()
        .is_some_and(|s| s.installed_version.is_some());
    let update_available = has_update_available(m);

    let btn_w = 110.0;
    let btn_h = 34.0;
    let gap = 10.0;
    let count = 6.0;
    let total_w = count * btn_w + (count - 1.0) * gap;
    let start_x = (CANVAS_W - total_w) * 0.5;
    let y = 516.0;

    let slot = |idx: usize| {
        rel_rect(
            canvas,
            start_x + idx as f32 * (btn_w + gap),
            y,
            btn_w,
            btn_h,
        )
    };

    let (upd_enabled, upd_highlight, upd_action, upd_tip) = if installed && update_available {
        let blocked = m.install_blocked();
        (blocked.is_none(), true, Action::Install, blocked)
    } else {
        let blocked = m.busy.map(|op| format!("{} is in progress", op.label()));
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

    let resp = theme::gothic_small_button(ui, slot(3), "Saves", true, false);
    if resp.clicked() {
        actions.push(Action::SelectTab(Tab::Saves));
    }

    let resp = theme::gothic_small_button(ui, slot(4), "Settings", true, false);
    if resp.clicked() {
        actions.push(Action::SelectTab(Tab::Settings));
    }

    let log_label = if m.log.is_empty() {
        "Log".to_owned()
    } else {
        format!("Log ({})", m.log.len())
    };
    let log_highlight = m.log_open || active_error(m).is_some();
    let resp = theme::gothic_small_button(ui, slot(5), &log_label, true, log_highlight);
    if resp.clicked() {
        actions.push(Action::ToggleLog);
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
                    ("Battle.net sign-in: Ready".into(), theme::OK),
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
                ("Battle.net sign-in: Ready".into(), theme::OK),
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
                ("Battle.net sign-in: Ready".into(), theme::OK),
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
                    "Battle.net sign-in: no cookie found (open Settings)".into(),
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
    fn main_screen_renders_cleanly_for_native_linux_and_windows() {
        for (platform_is_windows, with_error) in [(false, false), (true, false), (false, true)] {
            let mut m = healthy_model(platform_is_windows, true);
            if with_error {
                m.last_action_error = Some("Refresh failed: connection timed out".into());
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
}
