//! Gothic obsidian/gold palette, embedded fonts and custom painted widgets.

use std::f32::consts::PI;
use std::sync::Arc;

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Pos2,
    Rect, Sense, Shape, Stroke, StrokeKind, TextStyle, TextureId, Theme, ThemePreference, Ui,
    Visuals,
};

use crate::assets::EmbeddedBrandAssets;

pub const BG: Color32 = Color32::from_rgb(0x10, 0x0E, 0x0C);
pub const CARD: Color32 = Color32::from_rgb(0x1A, 0x15, 0x11);
pub const BORDER: Color32 = Color32::from_rgb(0x5A, 0x48, 0x30);
pub const GOLD: Color32 = Color32::from_rgb(0xE8, 0xC4, 0x80);
pub const GOLD_BRIGHT: Color32 = Color32::from_rgb(0xFF, 0xE4, 0xA8);
pub const BRONZE: Color32 = Color32::from_rgb(0x78, 0x60, 0x3C);
pub const BRONZE_DIM: Color32 = Color32::from_rgb(0x46, 0x3C, 0x30);
pub const BAR_BORDER: Color32 = Color32::from_rgb(0x6E, 0x58, 0x38);
pub const BAR_TOP: Color32 = Color32::from_rgb(0xF0, 0xB4, 0x5A);
pub const BAR_BOTTOM: Color32 = Color32::from_rgb(0x96, 0x50, 0x14);
pub const PARCHMENT: Color32 = Color32::from_rgb(0xDE, 0xD4, 0xC0);
pub const DIM_GOLD: Color32 = Color32::from_rgb(0x96, 0x88, 0x70);
pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xDE, 0xCE);
pub const MUTED: Color32 = Color32::from_rgb(0xA8, 0x9C, 0x88);
pub const ACCENT: Color32 = Color32::from_rgb(0x9A, 0x6B, 0x28);
pub const OK: Color32 = Color32::from_rgb(0x7E, 0xC8, 0x74);
pub const WARN: Color32 = Color32::from_rgb(0xEC, 0xB0, 0x4C);
pub const ERR: Color32 = Color32::from_rgb(0xF0, 0x80, 0x68);
pub const SHADOW: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 175);

pub const BACKGROUND: Color32 = BG;
pub const PANEL: Color32 = CARD;
pub const SURFACE: Color32 = Color32::from_rgb(0x23, 0x1D, 0x17);
pub const SURFACE_HOVER: Color32 = Color32::from_rgb(0x32, 0x28, 0x1F);
pub const SURFACE_ACTIVE: Color32 = Color32::from_rgb(0x40, 0x33, 0x26);
pub const TEXT_MUTED: Color32 = MUTED;
pub const ACCENT_TEXT: Color32 = Color32::WHITE;
pub const ERROR: Color32 = ERR;
pub const INFO: Color32 = Color32::from_rgb(0x88, 0xB8, 0xE8);
pub const DANGER_FILL: Color32 = Color32::from_rgb(0x8C, 0x2A, 0x24);

pub const DISPLAY_FAMILY: &str = "display";

pub fn display_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(DISPLAY_FAMILY.into()))
}

pub fn display_font_for(ctx: &egui::Context, size: f32) -> FontId {
    let family = FontFamily::Name(DISPLAY_FAMILY.into());
    if ctx.fonts(|fonts| fonts.families().contains(&family)) {
        FontId::new(size, family)
    } else {
        FontId::proportional(size)
    }
}

pub fn body_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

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
            Tone::Error => ERR,
            Tone::Muted => MUTED,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FontCacheKey {
    title_ptr: usize,
    title_len: usize,
    body_ptr: usize,
    body_len: usize,
}

fn font_cache_key(assets: &EmbeddedBrandAssets) -> FontCacheKey {
    FontCacheKey {
        title_ptr: assets.title_font.map_or(0, |b| b.as_ptr() as usize),
        title_len: assets.title_font.map_or(0, <[u8]>::len),
        body_ptr: assets.body_font.map_or(0, |b| b.as_ptr() as usize),
        body_len: assets.body_font.map_or(0, <[u8]>::len),
    }
}

/// Apply the launcher look to an egui context using default fallback fonts.
pub fn apply(ctx: &egui::Context) {
    apply_with_assets(ctx, &EmbeddedBrandAssets::default());
}

/// Apply the gothic obsidian/gold theme and register embedded brand fonts once per context.
pub fn apply_with_assets(ctx: &egui::Context, assets: &EmbeddedBrandAssets) {
    let key = font_cache_key(assets);
    let cache_id = egui::Id::new("launcher_theme_fonts_key");
    let already_loaded = ctx.data_mut(|d| {
        if d.get_temp::<FontCacheKey>(cache_id) == Some(key) {
            true
        } else {
            d.insert_temp(cache_id, key);
            false
        }
    });

    if !already_loaded {
        let mut fonts = FontDefinitions::default();
        let default_prop = fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();

        let mut body_key = None;
        if let Some(bytes) = assets.body_font {
            let name = "brand_body".to_owned();
            fonts
                .font_data
                .insert(name.clone(), Arc::new(FontData::from_static(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, name.clone());
            body_key = Some(name);
        }

        let mut display_chain = Vec::new();
        if let Some(bytes) = assets.title_font {
            let name = "brand_title".to_owned();
            fonts
                .font_data
                .insert(name.clone(), Arc::new(FontData::from_static(bytes)));
            display_chain.push(name);
        }
        if let Some(name) = body_key {
            display_chain.push(name);
        }
        display_chain.extend(default_prop);
        fonts
            .families
            .insert(FontFamily::Name(DISPLAY_FAMILY.into()), display_chain);
        ctx.set_fonts(fonts);
        ctx.request_repaint();
    }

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
    v.panel_fill = CARD;
    v.window_fill = CARD;
    v.extreme_bg_color = BG;
    v.faint_bg_color = SURFACE;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = GOLD;
    v.warn_fg_color = WARN;
    v.error_fg_color = ERR;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
    v.selection.stroke = Stroke::new(1.0, GOLD);
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(10);

    v.widgets.noninteractive.bg_fill = CARD;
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
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, GOLD);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, GOLD_BRIGHT);
    v.widgets.hovered.corner_radius = round;

    v.widgets.active.bg_fill = SURFACE_ACTIVE;
    v.widgets.active.weak_bg_fill = SURFACE_ACTIVE;
    v.widgets.active.bg_stroke = Stroke::new(1.0, GOLD_BRIGHT);
    v.widgets.active.fg_stroke = Stroke::new(1.5, GOLD_BRIGHT);
    v.widgets.active.corner_radius = round;

    v.widgets.open.bg_fill = SURFACE_ACTIVE;
    v.widgets.open.weak_bg_fill = SURFACE_ACTIVE;
    v.widgets.open.corner_radius = round;
    v
}

/// Primary button in antique gold-bronze with high-contrast label.
pub fn primary_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text).color(ACCENT_TEXT).strong()).fill(ACCENT)
}

/// Destructive action: crimson fill.
pub fn danger_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong()).fill(DANGER_FILL)
}

/// Small coloured pill, for example the "Test package" badge.
pub fn badge(ui: &mut Ui, text: &str, tone: Tone) -> egui::Response {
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
pub fn status_line(ui: &mut Ui, text: &str, tone: Tone) -> egui::Response {
    ui.label(egui::RichText::new(text).color(tone.color()))
}

/// Pill-shaped sliding toggle switch in the launcher's obsidian/gold palette.
pub fn toggle_switch(ui: &mut Ui, on: &mut bool, enabled: bool) -> egui::Response {
    let desired_size = egui::vec2(42.0, 22.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut response) = ui.allocate_exact_size(desired_size, sense);
    if enabled && response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            enabled,
            *on,
            if *on { "On" } else { "Off" },
        )
    });
    if enabled {
        response = response.on_hover_cursor(CursorIcon::PointingHand);
    }

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let painter = ui.painter();
        let radius = rect.height() * 0.5;
        let hovered = enabled && response.hovered();
        let (track_fill, border, knob_fill, knob_stroke) = if !enabled {
            (
                lerp_color(BG, BRONZE_DIM, how_on),
                BRONZE_DIM,
                DIM_GOLD,
                BRONZE_DIM,
            )
        } else {
            let off_fill = if hovered { SURFACE_HOVER } else { SURFACE };
            let on_fill = if hovered { lerp_color(ACCENT, GOLD, 0.22) } else { ACCENT };
            let border = if hovered {
                GOLD_BRIGHT
            } else if *on {
                GOLD
            } else {
                BORDER
            };
            let knob = if hovered {
                GOLD_BRIGHT
            } else {
                lerp_color(PARCHMENT, GOLD_BRIGHT, how_on)
            };
            (lerp_color(off_fill, on_fill, how_on), border, knob, BORDER)
        };

        painter.rect_filled(rect, radius, track_fill);
        painter.rect_stroke(rect, radius, Stroke::new(1.25, border), StrokeKind::Inside);

        let knob_r = radius - 3.0;
        let center_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = egui::pos2(center_x, rect.center().y);
        painter.circle_filled(
            center + egui::vec2(0.0, 1.0),
            knob_r,
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );
        painter.circle_filled(center, knob_r, knob_fill);
        painter.circle_stroke(center, knob_r, Stroke::new(0.75, knob_stroke));
    }

    response
}

fn lerp_color(top: Color32, bottom: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let a = top.to_srgba_unmultiplied();
    let b = bottom.to_srgba_unmultiplied();
    let mix = |i: usize| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8;
    Color32::from_rgba_unmultiplied(mix(0), mix(1), mix(2), mix(3))
}

pub fn paint_vertical_gradient(
    painter: &egui::Painter,
    rect: Rect,
    top: Color32,
    bottom: Color32,
    rounding: f32,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let mut mesh = Mesh::with_texture(TextureId::default());
    if rounding <= 0.0 {
        mesh.vertices = vec![
            Vertex {
                pos: rect.left_top(),
                uv: WHITE_UV,
                color: top,
            },
            Vertex {
                pos: rect.right_top(),
                uv: WHITE_UV,
                color: top,
            },
            Vertex {
                pos: rect.right_bottom(),
                uv: WHITE_UV,
                color: bottom,
            },
            Vertex {
                pos: rect.left_bottom(),
                uv: WHITE_UV,
                color: bottom,
            },
        ];
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        painter.add(Shape::mesh(mesh));
        return;
    }

    let r = rounding.min(rect.width() * 0.5).min(rect.height() * 0.5);
    const SEGMENTS: usize = 6;
    let corners = [
        (egui::pos2(rect.left() + r, rect.top() + r), PI, 1.5 * PI),
        (
            egui::pos2(rect.right() - r, rect.top() + r),
            1.5 * PI,
            2.0 * PI,
        ),
        (
            egui::pos2(rect.right() - r, rect.bottom() - r),
            0.0,
            0.5 * PI,
        ),
        (
            egui::pos2(rect.left() + r, rect.bottom() - r),
            0.5 * PI,
            PI,
        ),
    ];

    mesh.vertices.push(Vertex {
        pos: rect.center(),
        uv: WHITE_UV,
        color: lerp_color(top, bottom, 0.5),
    });

    for (center, start_angle, end_angle) in corners {
        for step in 0..=SEGMENTS {
            let frac = step as f32 / SEGMENTS as f32;
            let angle = start_angle + (end_angle - start_angle) * frac;
            let pos = egui::pos2(center.x + r * angle.cos(), center.y + r * angle.sin());
            let t = (pos.y - rect.top()) / rect.height();
            mesh.vertices.push(Vertex {
                pos,
                uv: WHITE_UV,
                color: lerp_color(top, bottom, t),
            });
        }
    }

    let perimeter = mesh.vertices.len() - 1;
    for i in 0..perimeter {
        let cur = (1 + i) as u32;
        let next = (1 + (i + 1) % perimeter) as u32;
        mesh.indices.extend_from_slice(&[0, cur, next]);
    }
    painter.add(Shape::mesh(mesh));
}

pub fn paint_shadowed_text(
    painter: &egui::Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) {
    painter.text(pos + egui::vec2(1.0, 1.0), align, text, font.clone(), SHADOW);
    painter.text(pos, align, text, font, color);
}

pub fn paint_shadowed_galley(
    painter: &egui::Painter,
    pos: Pos2,
    galley: std::sync::Arc<egui::Galley>,
    color: Color32,
) {
    let shadow = pos + egui::vec2(1.0, 1.0);
    painter.galley_with_override_text_color(shadow, galley.clone(), SHADOW);
    painter.galley(pos, galley, color);
}

pub fn paint_fallback_backdrop(painter: &egui::Painter, rect: Rect, brand_title: &str) {
    painter.rect_filled(rect, 0.0, BG);

    let glow_rect = Rect::from_min_max(
        rect.min,
        egui::pos2(rect.right(), rect.top() + rect.height() * 0.55),
    );
    paint_vertical_gradient(
        painter,
        glow_rect,
        Color32::from_rgba_unmultiplied(74, 28, 12, 72),
        Color32::from_rgba_unmultiplied(16, 14, 12, 0),
        0.0,
    );

    let title_pos = egui::pos2(rect.center().x, rect.top() + 115.0);
    for (radius, alpha) in [(220.0, 18u8), (150.0, 22u8), (90.0, 26u8)] {
        painter.circle_filled(
            title_pos,
            radius,
            Color32::from_rgba_unmultiplied(150, 56, 18, alpha),
        );
    }

    paint_shadowed_text(
        painter,
        title_pos,
        Align2::CENTER_CENTER,
        brand_title,
        display_font_for(painter.ctx(), 42.0),
        GOLD,
    );

    let half_w = (rect.width() * 0.22).clamp(60.0, 180.0);
    let y = rect.top() + 150.0;
    painter.line_segment(
        [
            egui::pos2(rect.center().x - half_w, y),
            egui::pos2(rect.center().x + half_w, y),
        ],
        Stroke::new(1.0, BRONZE),
    );
}

pub fn paint_fallback_panel(painter: &egui::Painter, rect: Rect) {
    paint_vertical_gradient(
        painter,
        rect,
        Color32::from_rgb(0x1E, 0x1A, 0x1E),
        Color32::from_rgb(0x14, 0x11, 0x14),
        4.0,
    );
    painter.rect_stroke(rect, 4.0, Stroke::new(2.0, BORDER), StrokeKind::Inside);
    let inner = rect.shrink(2.0);
    if inner.width() > 2.0 && inner.height() > 2.0 {
        painter.rect_stroke(
            inner,
            2.0,
            Stroke::new(1.0, Color32::from_rgb(0x8C, 0x72, 0x4A)),
            StrokeKind::Inside,
        );
    }
}

pub fn hero_cta_button(ui: &mut Ui, rect: Rect, label: &str, enabled: bool) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let id = ui
        .id()
        .with(("hero_cta", label, rect.min.x.to_bits(), rect.min.y.to_bits()));
    let mut response = ui.interact(rect, id, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled {
        response = response.on_hover_cursor(CursorIcon::PointingHand);
    }

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let mut draw_rect = rect.shrink(1.0);
        if enabled && response.is_pointer_button_down_on() {
            draw_rect = draw_rect.translate(egui::vec2(1.0, 1.0));
        }

        let (top, bottom, border, text_color, highlight) = if !enabled {
            (
                Color32::from_rgba_unmultiplied(52, 46, 42, 225),
                Color32::from_rgba_unmultiplied(30, 27, 25, 225),
                DIM_GOLD,
                DIM_GOLD,
                None,
            )
        } else if response.hovered() {
            painter.rect_stroke(
                draw_rect,
                8.0,
                Stroke::new(3.0, Color32::from_rgba_unmultiplied(232, 196, 128, 45)),
                StrokeKind::Outside,
            );
            (
                Color32::from_rgba_unmultiplied(128, 44, 18, 242),
                Color32::from_rgba_unmultiplied(60, 18, 8, 242),
                GOLD_BRIGHT,
                GOLD_BRIGHT,
                Some(Color32::from_rgba_unmultiplied(255, 228, 168, 56)),
            )
        } else {
            (
                Color32::from_rgba_unmultiplied(96, 30, 12, 235),
                Color32::from_rgba_unmultiplied(42, 12, 6, 235),
                GOLD,
                GOLD,
                Some(Color32::from_rgba_unmultiplied(255, 228, 168, 42)),
            )
        };

        paint_vertical_gradient(painter, draw_rect, top, bottom, 7.0);
        if let Some(hl) = highlight {
            let y = draw_rect.top() + 2.5;
            painter.line_segment(
                [
                    egui::pos2(draw_rect.left() + 8.0, y),
                    egui::pos2(draw_rect.right() - 8.0, y),
                ],
                Stroke::new(1.0, hl),
            );
        }
        painter.rect_stroke(draw_rect, 7.0, Stroke::new(2.0, border), StrokeKind::Inside);
        paint_shadowed_text(
            painter,
            draw_rect.center(),
            Align2::CENTER_CENTER,
            label,
            display_font_for(painter.ctx(), 28.0),
            text_color,
        );
    }

    response
}

pub fn gothic_small_button(
    ui: &mut Ui,
    rect: Rect,
    label: &str,
    enabled: bool,
    highlight: bool,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let id = ui.id().with((
        "gothic_small",
        label,
        rect.min.x.to_bits(),
        rect.min.y.to_bits(),
    ));
    let mut response = ui.interact(rect, id, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled {
        response = response.on_hover_cursor(CursorIcon::PointingHand);
    }

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let mut draw_rect = rect.shrink(1.0);
        if enabled && response.is_pointer_button_down_on() {
            draw_rect = draw_rect.translate(egui::vec2(1.0, 1.0));
        }

        let (fill, border, text_color) = if !enabled {
            (
                Color32::from_rgba_unmultiplied(0, 0, 0, 155),
                BRONZE_DIM,
                DIM_GOLD,
            )
        } else if response.hovered() {
            (
                Color32::from_rgba_unmultiplied(18, 12, 8, 205),
                GOLD,
                GOLD_BRIGHT,
            )
        } else if highlight {
            (Color32::from_rgba_unmultiplied(60, 24, 10, 190), GOLD, GOLD)
        } else {
            (Color32::from_rgba_unmultiplied(0, 0, 0, 168), BRONZE, GOLD)
        };

        painter.rect_filled(draw_rect, 4.0, fill);
        painter.rect_stroke(draw_rect, 4.0, Stroke::new(1.0, border), StrokeKind::Inside);
        paint_shadowed_text(
            painter,
            draw_rect.center(),
            Align2::CENTER_CENTER,
            label,
            display_font_for(painter.ctx(), 14.5),
            text_color,
        );
    }

    response
}

pub fn gothic_nav_pill(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let font = body_font(13.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE);
    let desired = egui::vec2((galley.size().x + 24.0).max(60.0), 26.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    response = response.on_hover_cursor(CursorIcon::PointingHand);

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let hovered = response.hovered();
        let (fill, border, text_color) = if selected {
            (
                Color32::from_rgba_unmultiplied(86, 28, 12, 215),
                Stroke::new(1.5, GOLD),
                GOLD_BRIGHT,
            )
        } else if hovered {
            (
                Color32::from_rgba_unmultiplied(28, 18, 12, 200),
                Stroke::new(1.0, GOLD),
                GOLD_BRIGHT,
            )
        } else {
            (
                Color32::from_rgba_unmultiplied(10, 8, 6, 180),
                Stroke::new(1.0, BRONZE),
                PARCHMENT,
            )
        };
        painter.rect_filled(rect, 4.0, fill);
        painter.rect_stroke(rect, 4.0, border, StrokeKind::Inside);
        paint_shadowed_text(
            painter,
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            text_color,
        );
    }

    response
}

pub fn paint_molten_progress_bar(
    painter: &egui::Painter,
    rect: Rect,
    fraction: Option<f32>,
    busy: bool,
    installed_ready: bool,
    time_secs: f64,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 175));

    if busy {
        match fraction {
            Some(f) => {
                let w = rect.width() * f.clamp(0.0, 1.0);
                if w > 0.0 {
                    let fill_rect = Rect::from_min_size(rect.min, egui::vec2(w, rect.height()));
                    paint_vertical_gradient(painter, fill_rect, BAR_TOP, BAR_BOTTOM, 0.0);
                }
            }
            None => {
                let seg_w = rect.width() * 0.25;
                let travel = rect.width() + seg_w;
                if travel > 0.0 {
                    let phase = (time_secs.max(0.0) * 300.0) % f64::from(travel);
                    let x0 = rect.left() - seg_w + phase as f32;
                    let x1 = x0 + seg_w;
                    let cx0 = x0.max(rect.left());
                    let cx1 = x1.min(rect.right());
                    if cx1 > cx0 {
                        let fill_rect = Rect::from_min_max(
                            egui::pos2(cx0, rect.top()),
                            egui::pos2(cx1, rect.bottom()),
                        );
                        paint_vertical_gradient(painter, fill_rect, BAR_TOP, BAR_BOTTOM, 0.0);
                    }
                }
            }
        }
    } else if installed_ready {
        paint_vertical_gradient(
            painter,
            rect,
            Color32::from_rgba_unmultiplied(150, 96, 36, 150),
            Color32::from_rgba_unmultiplied(88, 50, 16, 150),
            0.0,
        );
    }

    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0, BAR_BORDER),
        StrokeKind::Inside,
    );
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
    fn text_and_badges_are_readable_on_bg_and_card() {
        for surface in [BG, CARD, SURFACE] {
            assert!(contrast(TEXT, surface) >= 7.0);
            assert!(contrast(MUTED, surface) >= 4.5);
            assert!(contrast(GOLD, surface) >= 7.0);
            assert!(contrast(OK, surface) >= 4.5);
            assert!(contrast(WARN, surface) >= 4.5);
            assert!(contrast(ERR, surface) >= 4.5);
            for tone in [Tone::Ok, Tone::Info, Tone::Warn, Tone::Error, Tone::Muted] {
                assert!(contrast(tone.color(), surface) >= 4.5, "{tone:?}");
            }
        }
    }

    #[test]
    fn button_fills_keep_their_label_readable() {
        assert!(contrast(ACCENT_TEXT, ACCENT) >= 4.5);
        assert!(contrast(Color32::WHITE, DANGER_FILL) >= 4.5);
    }

    #[test]
    fn apply_sets_the_dark_theme_and_display_font_family() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let style = ctx.style_of(Theme::Dark);
        assert!(style.visuals.dark_mode);
        assert_eq!(style.text_styles[&TextStyle::Body].size, 15.0);
        assert_eq!(style.visuals.panel_fill, CARD);
        assert_eq!(display_font(28.0).size, 28.0);
        assert_eq!(body_font(14.0).size, 14.0);
    }

    #[test]
    fn gothic_widgets_and_painters_render_without_panicking() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 640.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            let rect = ui.max_rect();
            paint_fallback_backdrop(ui.painter(), rect, "Example Mod");
            let panel_rect = Rect::from_min_size(egui::pos2(80.0, 320.0), egui::vec2(800.0, 260.0));
            paint_fallback_panel(ui.painter(), panel_rect);
            let _ = hero_cta_button(
                ui,
                Rect::from_min_size(egui::pos2(360.0, 500.0), egui::vec2(240.0, 60.0)),
                "PLAY",
                true,
            );
            let _ = hero_cta_button(
                ui,
                Rect::from_min_size(egui::pos2(360.0, 420.0), egui::vec2(240.0, 60.0)),
                "DISABLED",
                false,
            );
            let _ = gothic_small_button(
                ui,
                Rect::from_min_size(egui::pos2(100.0, 513.0), egui::vec2(120.0, 34.0)),
                "UPDATE",
                true,
                true,
            );
            let _ = gothic_small_button(
                ui,
                Rect::from_min_size(egui::pos2(230.0, 513.0), egui::vec2(120.0, 34.0)),
                "REPAIR",
                false,
                false,
            );
            ui.horizontal(|ui| {
                let _ = gothic_nav_pill(ui, "Main", true);
                let _ = gothic_nav_pill(ui, "Saves", false);
                let mut off = false;
                let mut on = true;
                let _ = toggle_switch(ui, &mut off, true);
                let _ = toggle_switch(ui, &mut on, true);
                let _ = toggle_switch(ui, &mut off, false);
                let _ = toggle_switch(ui, &mut on, false);
            });
            let bar = Rect::from_min_size(egui::pos2(100.0, 470.0), egui::vec2(760.0, 14.0));
            paint_molten_progress_bar(ui.painter(), bar, Some(0.6), true, false, 1.0);
            paint_molten_progress_bar(ui.painter(), bar, None, true, false, 2.5);
            paint_molten_progress_bar(ui.painter(), bar, None, false, true, 0.0);
        });
        assert!(!output.shapes.is_empty());
        output.textures_delta.clear();
    }
}
