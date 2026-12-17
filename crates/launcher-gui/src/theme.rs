//! Fonts, colours and spacing of the launcher: one dark theme with clear contrast.

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Theme, ThemePreference, Visuals,
};

pub const BACKGROUND: Color32 = Color32::from_rgb(22, 24, 30);
pub const PANEL: Color32 = Color32::from_rgb(29, 32, 40);
pub const SURFACE: Color32 = Color32::from_rgb(38, 42, 52);
pub const SURFACE_HOVER: Color32 = Color32::from_rgb(52, 58, 72);
pub const SURFACE_ACTIVE: Color32 = Color32::from_rgb(64, 72, 90);
pub const BORDER: Color32 = Color32::from_rgb(58, 64, 78);
pub const TEXT: Color32 = Color32::from_rgb(226, 229, 236);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(150, 157, 172);
pub const ACCENT: Color32 = Color32::from_rgb(214, 160, 66);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(24, 20, 10);
pub const OK: Color32 = Color32::from_rgb(106, 196, 128);
pub const WARN: Color32 = Color32::from_rgb(236, 176, 64);
pub const ERROR: Color32 = Color32::from_rgb(240, 98, 98);
pub const INFO: Color32 = Color32::from_rgb(110, 170, 240);
pub const DANGER_FILL: Color32 = Color32::from_rgb(150, 48, 48);

/// Severity of a status line or badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Info,
    Warn,
    Error,
    Muted,
}

impl Tone {
    pub fn color(self) -> Color32 {
        match self {
            Tone::Ok => OK,
            Tone::Info => INFO,
            Tone::Warn => WARN,
            Tone::Error => ERROR,
            Tone::Muted => TEXT_MUTED,
        }
    }
}

/// Apply the launcher look to an egui context.
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(ThemePreference::Dark);
    ctx.set_visuals_of(Theme::Dark, visuals());
    ctx.style_mut_of(Theme::Dark, |style| {
        style.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(26.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(15.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Small,
                FontId::new(12.5, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(13.0, FontFamily::Monospace),
            ),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(14.0, 7.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.combo_width = 280.0;
    });
}

fn visuals() -> Visuals {
    let mut v = Visuals::dark();
    let round = CornerRadius::same(6);
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = BACKGROUND;
    v.faint_bg_color = SURFACE;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = INFO;
    v.warn_fg_color = WARN;
    v.error_fg_color = ERROR;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(10);

    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.noninteractive.corner_radius = round;

    v.widgets.inactive.bg_fill = SURFACE;
    v.widgets.inactive.weak_bg_fill = SURFACE;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.corner_radius = round;

    v.widgets.hovered.bg_fill = SURFACE_HOVER;
    v.widgets.hovered.weak_bg_fill = SURFACE_HOVER;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    v.widgets.hovered.corner_radius = round;

    v.widgets.active.bg_fill = SURFACE_ACTIVE;
    v.widgets.active.weak_bg_fill = SURFACE_ACTIVE;
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    v.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    v.widgets.active.corner_radius = round;

    v.widgets.open.bg_fill = SURFACE_ACTIVE;
    v.widgets.open.weak_bg_fill = SURFACE_ACTIVE;
    v.widgets.open.corner_radius = round;
    v
}

/// Main call to action: gold fill with dark text.
pub fn primary_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text).color(ACCENT_TEXT).strong()).fill(ACCENT)
}

/// Destructive action: red fill.
pub fn danger_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong()).fill(DANGER_FILL)
}

/// Small coloured pill, for example the "Test package" badge.
pub fn badge(ui: &mut egui::Ui, text: &str, tone: Tone) -> egui::Response {
    let color = tone.color();
    egui::Frame::new()
        .fill(color.gamma_multiply(0.18))
        .stroke(Stroke::new(1.0, color))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).color(color).small().strong())
        })
        .response
}

/// A line of text in the colour of its tone.
pub fn status_line(ui: &mut egui::Ui, text: &str, tone: Tone) -> egui::Response {
    ui.label(egui::RichText::new(text).color(tone.color()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color32) -> f32 {
        let lin = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn text_and_badges_are_readable_on_the_panel() {
        assert!(contrast(TEXT, PANEL) >= 7.0);
        assert!(contrast(TEXT_MUTED, PANEL) >= 4.5);
        for tone in [Tone::Ok, Tone::Info, Tone::Warn, Tone::Error] {
            assert!(contrast(tone.color(), PANEL) >= 4.5, "{tone:?}");
        }
    }

    #[test]
    fn button_fills_keep_their_label_readable() {
        assert!(contrast(ACCENT_TEXT, ACCENT) >= 7.0);
        assert!(contrast(Color32::WHITE, DANGER_FILL) >= 4.5);
    }

    #[test]
    fn apply_sets_the_dark_theme_and_body_size() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let style = ctx.style_of(Theme::Dark);
        assert!(style.visuals.dark_mode);
        assert_eq!(style.text_styles[&TextStyle::Body].size, 15.0);
        assert_eq!(style.visuals.panel_fill, PANEL);
    }
}
