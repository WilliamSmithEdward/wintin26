//! Unified matte Charcoal theme, ANSI 16/256/TrueColor mapping, DPI-aware
//! typography scale, and DRY UI widget helpers for WinTin26.

use egui::{
    Color32, Context, CornerRadius, CursorIcon, FontFamily, FontId, Margin, Pos2, Rect, RichText,
    Sense, Stroke, TextStyle, Ui, Vec2, Visuals,
};
use serde::{Deserialize, Serialize};
use wintin_core::ansi::{AnsiColor, ColorState};

/// Complete resolved color palette for rendering the terminal and UI chrome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePalette {
    pub terminal_bg: [u8; 3],
    pub terminal_fg: [u8; 3],
    pub surface_bg: [u8; 3],
    pub panel_bg: [u8; 3],
    pub elevated_bg: [u8; 3],
    pub border: [u8; 3],
    pub muted_fg: [u8; 3],
    pub accent: [u8; 3],
    pub accent_fg: [u8; 3],
    pub success: [u8; 3],
    pub warning: [u8; 3],
    pub danger: [u8; 3],
    pub selection_bg: [u8; 4],
    pub search_match_bg: [u8; 4],
    pub search_active_bg: [u8; 4],
    pub ansi_normal: [[u8; 3]; 8],
    pub ansi_bright: [[u8; 3]; 8],
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::charcoal()
    }
}

impl ThemePalette {
    /// Predominantly charcoal palette with crisp white/grey chrome and vibrant ANSI MUD colors.
    pub fn charcoal() -> Self {
        Self {
            terminal_bg: [16, 16, 18],
            terminal_fg: [236, 236, 240],
            surface_bg: [24, 24, 27],
            panel_bg: [20, 20, 23],
            elevated_bg: [36, 36, 41],
            border: [52, 52, 58],
            muted_fg: [152, 152, 160],
            accent: [228, 228, 234],
            accent_fg: [18, 18, 20],
            success: [110, 200, 130],
            warning: [232, 194, 108],
            danger: [224, 102, 102],
            selection_bg: [220, 220, 230, 56],
            search_match_bg: [232, 194, 108, 96],
            search_active_bg: [242, 208, 107, 175],
            ansi_normal: [
                [38, 38, 43],    // 0 black
                [224, 96, 96],   // 1 red
                [98, 196, 118],  // 2 green
                [214, 170, 74],  // 3 brown/yellow
                [108, 164, 232], // 4 blue
                [188, 138, 228], // 5 magenta
                [86, 194, 204],  // 6 cyan
                [204, 204, 210], // 7 grey/white
            ],
            ansi_bright: [
                [118, 118, 128], // 8 charcoal
                [248, 132, 126], // 9 light red
                [128, 224, 146], // 10 light green
                [244, 212, 112], // 11 yellow
                [146, 194, 250], // 12 light blue
                [214, 172, 248], // 13 light magenta
                [132, 226, 234], // 14 light cyan
                [248, 248, 252], // 15 white
            ],
        }
    }

    #[inline]
    pub fn rgb(c: [u8; 3]) -> Color32 {
        Color32::from_rgb(c[0], c[1], c[2])
    }

    #[inline]
    pub fn rgba(c: [u8; 4]) -> Color32 {
        Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
    }

    pub fn terminal_bg(&self) -> Color32 {
        Self::rgb(self.terminal_bg)
    }

    pub fn terminal_fg(&self) -> Color32 {
        Self::rgb(self.terminal_fg)
    }

    pub fn surface_bg(&self) -> Color32 {
        Self::rgb(self.surface_bg)
    }

    pub fn panel_bg(&self) -> Color32 {
        Self::rgb(self.panel_bg)
    }

    pub fn elevated_bg(&self) -> Color32 {
        Self::rgb(self.elevated_bg)
    }

    pub fn border(&self) -> Color32 {
        Self::rgb(self.border)
    }

    /// Unified subtle hover fill for buttons, tabs, and icon controls.
    pub fn hover_bg(&self) -> Color32 {
        Color32::from_rgb(50, 50, 58)
    }

    /// Unified pressed/active fill for buttons and controls.
    pub fn active_bg(&self) -> Color32 {
        Color32::from_rgb(38, 38, 45)
    }

    /// Unified highlight border color for hover, active tabs, focused inputs, and dividers.
    pub fn highlight_border(&self) -> Color32 {
        Color32::from_rgb(74, 77, 86)
    }

    /// Dimmed modal backdrop color.
    pub fn backdrop_fill(&self) -> Color32 {
        Color32::from_black_alpha(150)
    }

    /// Translucent dock drop-zone preview tint.
    pub fn drop_preview_fill(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(210, 214, 224, 28)
    }

    /// Translucent floating overlay background (drag ghost, 5-way compass plate).
    pub fn floating_overlay_bg(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(28, 28, 34, 232)
    }

    pub fn muted_fg(&self) -> Color32 {
        Self::rgb(self.muted_fg)
    }

    /// Subtle darker grey for inline `...` overflow markers at the end of truncated terminal lines.
    pub fn overflow_ellipsis_fg(&self) -> Color32 {
        Self::rgb(self.ansi_bright[0])
    }

    pub fn accent(&self) -> Color32 {
        Self::rgb(self.accent)
    }

    pub fn accent_fg(&self) -> Color32 {
        Self::rgb(self.accent_fg)
    }

    pub fn success(&self) -> Color32 {
        Self::rgb(self.success)
    }

    pub fn warning(&self) -> Color32 {
        Self::rgb(self.warning)
    }

    pub fn danger(&self) -> Color32 {
        Self::rgb(self.danger)
    }

    /// Resolve a `ColorState` to `(foreground, optional_background)` `Color32`s.
    pub fn resolve_style(&self, style: ColorState) -> (Color32, Option<Color32>) {
        let brighten = style.bold || style.light;
        let mut fg = match style.fg {
            AnsiColor::Default => self.terminal_fg(),
            AnsiColor::Standard(n) => {
                let idx = (n & 7) as usize;
                if brighten {
                    Self::rgb(self.ansi_bright[idx])
                } else {
                    Self::rgb(self.ansi_normal[idx])
                }
            }
            AnsiColor::Bright(n) => Self::rgb(self.ansi_bright[(n & 7) as usize]),
            AnsiColor::Indexed(n) => self.xterm_256(n),
            AnsiColor::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        };

        let mut bg = match style.bg {
            AnsiColor::Default => None,
            AnsiColor::Standard(n) => Some(Self::rgb(self.ansi_normal[(n & 7) as usize])),
            AnsiColor::Bright(n) => Some(Self::rgb(self.ansi_bright[(n & 7) as usize])),
            AnsiColor::Indexed(n) => Some(self.xterm_256(n)),
            AnsiColor::Rgb(r, g, b) => Some(Color32::from_rgb(r, g, b)),
        };

        if style.reverse {
            let old_fg = fg;
            fg = bg.unwrap_or_else(|| self.terminal_bg());
            bg = Some(old_fg);
        }

        (fg, bg)
    }

    fn xterm_256(&self, idx: u8) -> Color32 {
        match idx {
            0..=7 => Self::rgb(self.ansi_normal[idx as usize]),
            8..=15 => Self::rgb(self.ansi_bright[(idx - 8) as usize]),
            16..=231 => {
                let n = idx - 16;
                let r = n / 36;
                let g = (n % 36) / 6;
                let b = n % 6;
                let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                Color32::from_rgb(level(r), level(g), level(b))
            }
            232..=255 => {
                let gray = 8 + (idx - 232) * 10;
                Color32::from_rgb(gray, gray, gray)
            }
        }
    }

    /// Build unified matte Charcoal `egui::Visuals`.
    pub fn to_egui_visuals(&self) -> Visuals {
        let mut v = Visuals::dark();

        let panel = self.panel_bg();
        let surface = self.surface_bg();
        let elevated = self.elevated_bg();
        let border = self.border();
        let fg = self.terminal_fg();
        let muted = self.muted_fg();

        let highlight = self.highlight_border();
        let hover_bg = self.hover_bg();
        let active_bg = self.active_bg();

        v.panel_fill = panel;
        v.window_fill = surface;
        v.extreme_bg_color = self.terminal_bg();
        v.faint_bg_color = elevated;
        v.override_text_color = None;
        v.weak_text_color = Some(muted.gamma_multiply(0.65));
        v.window_corner_radius = CornerRadius::same(6);
        v.menu_corner_radius = CornerRadius::same(6);
        v.window_stroke = Stroke::new(1.0, border);
        v.selection.bg_fill = hover_bg;
        v.selection.stroke = Stroke::new(1.0, fg);
        v.text_cursor.stroke = Stroke::new(1.5, fg);
        v.hyperlink_color = fg;
        v.interact_cursor = Some(CursorIcon::PointingHand);

        v.widgets.noninteractive.bg_fill = panel;
        v.widgets.noninteractive.weak_bg_fill = surface;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, fg);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(5);

        // egui 0.38 TextEdit paints ALL real typed text using `widgets.inactive.fg_stroke`.
        v.widgets.inactive.bg_fill = elevated;
        v.widgets.inactive.weak_bg_fill = surface;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, border);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, fg);
        v.widgets.inactive.corner_radius = CornerRadius::same(5);
        v.widgets.inactive.expansion = 0.0;

        v.widgets.hovered.bg_fill = hover_bg;
        v.widgets.hovered.weak_bg_fill = elevated;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, highlight);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, fg);
        v.widgets.hovered.corner_radius = CornerRadius::same(5);
        v.widgets.hovered.expansion = 0.0;

        v.widgets.active.bg_fill = active_bg;
        v.widgets.active.weak_bg_fill = active_bg;
        v.widgets.active.bg_stroke = Stroke::new(1.0, highlight);
        v.widgets.active.fg_stroke = Stroke::new(1.1, Color32::WHITE);
        v.widgets.active.corner_radius = CornerRadius::same(5);
        v.widgets.active.expansion = 0.0;

        v.widgets.open.bg_fill = elevated;
        v.widgets.open.weak_bg_fill = elevated;
        v.widgets.open.bg_stroke = Stroke::new(1.0, muted);
        v.widgets.open.fg_stroke = Stroke::new(1.0, fg);
        v.widgets.open.corner_radius = CornerRadius::same(5);

        v
    }
}

/// Apply unified Charcoal visuals, DPI-aware typography scale, and comfortable control sizing.
pub fn apply_style(ctx: &Context, palette: &ThemePalette, ui_scale: f32, terminal_font_size: f32) {
    ctx.set_zoom_factor(ui_scale.clamp(0.85, 1.6));
    let mut style = (*ctx.global_style()).clone();
    style.visuals = palette.to_egui_visuals();
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(18.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.5, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Small, FontId::new(12.5, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(terminal_font_size, FontFamily::Monospace),
    );
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.interact_size.y = 28.0;
    style.animation_time = 0.14;
    ctx.set_global_style(style);
}

// ---------------------------------------------------------------------------
// DRY UI Kit Helpers (single consistent charcoal control language)
// ---------------------------------------------------------------------------

/// Standard button style (Style 1 of 2): dark matte charcoal with subtle hover glow,
/// subtle click press, pointing-hand cursor, and zero size expansion.
pub fn button<'a>(label: &str) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).color(Color32::WHITE))
        .corner_radius(CornerRadius::same(5))
}

/// Compact button style (Style 2 of 2): same charcoal hover/click treatment in compact form.
pub fn compact_button<'a>(label: &str) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).small().color(Color32::WHITE))
        .small()
        .corner_radius(CornerRadius::same(4))
}

/// Unified single-line text input with comfortable symmetric text padding.
pub fn text_input<'a>(text: &'a mut String) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text).margin(Margin::symmetric(10, 6))
}

/// Unified multi-line text area with comfortable symmetric text padding.
pub fn text_area<'a>(text: &'a mut String) -> egui::TextEdit<'a> {
    egui::TextEdit::multiline(text).margin(Margin::symmetric(10, 7))
}

pub fn surface_frame(palette: &ThemePalette, margin: Margin) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.surface_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .inner_margin(margin)
}

pub fn panel_frame(palette: &ThemePalette, margin: Margin) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.panel_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .inner_margin(margin)
}

pub fn terminal_frame(palette: &ThemePalette, margin: Margin, radius: u8) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.terminal_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(margin)
}

pub fn modal_frame(palette: &ThemePalette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.panel_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(16))
}

pub fn card_frame(palette: &ThemePalette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.panel_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(8, 6))
}

/// Vector-drawn `[| ]` sidebar toggle icon button matching modern charcoal toolbars.
pub fn sidebar_toggle_button(ui: &mut Ui, active: bool, palette: &ThemePalette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 26.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let bg = if resp.hovered() {
        palette.hover_bg()
    } else if active {
        palette.elevated_bg()
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
    if active || resp.hovered() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(5),
            Stroke::new(
                1.0,
                if resp.hovered() {
                    palette.highlight_border()
                } else {
                    palette.border()
                },
            ),
            egui::StrokeKind::Inside,
        );
    }

    let icon_rect = Rect::from_center_size(rect.center(), Vec2::new(15.0, 12.0));
    let fg = if active || resp.hovered() {
        palette.terminal_fg()
    } else {
        palette.muted_fg()
    };
    ui.painter().rect_stroke(
        icon_rect,
        CornerRadius::same(2),
        Stroke::new(1.4, fg),
        egui::StrokeKind::Inside,
    );
    let split_x = icon_rect.min.x + 5.0;
    if active {
        let filled = Rect::from_min_max(icon_rect.min, Pos2::new(split_x, icon_rect.max.y));
        ui.painter().rect_filled(filled, CornerRadius::same(1), fg);
    } else {
        ui.painter().line_segment(
            [
                Pos2::new(split_x, icon_rect.min.y),
                Pos2::new(split_x, icon_rect.max.y),
            ],
            Stroke::new(1.3, fg),
        );
    }
    resp
}

pub fn chip(ui: &mut Ui, text: &str, color: Color32, palette: &ThemePalette) {
    egui::Frame::new()
        .fill(palette.elevated_bg())
        .stroke(Stroke::new(1.0, palette.border()))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().color(color));
        });
}

/// Subtle centered 3-dot resize grip indicator for sidebar and dock split dividers.
pub fn paint_resize_grip(
    painter: &egui::Painter,
    center: Pos2,
    vertical_divider: bool,
    active: bool,
    palette: &ThemePalette,
) {
    let pill_size = if vertical_divider {
        Vec2::new(7.0, 29.0)
    } else {
        Vec2::new(29.0, 7.0)
    };
    let pill_rect = Rect::from_center_size(center, pill_size);
    let bg = if active {
        palette.hover_bg()
    } else {
        palette.surface_bg()
    };
    let stroke_col = if active {
        palette.highlight_border()
    } else {
        palette.border()
    };
    let dot_col = if active {
        palette.terminal_fg()
    } else {
        palette.muted_fg()
    };
    painter.rect_filled(pill_rect, CornerRadius::same(3), bg);
    painter.rect_stroke(
        pill_rect,
        CornerRadius::same(3),
        Stroke::new(1.0, stroke_col),
        egui::StrokeKind::Inside,
    );
    for offset in [-5.0f32, 0.0, 5.0] {
        let p = if vertical_divider {
            Pos2::new(center.x, center.y + offset)
        } else {
            Pos2::new(center.x + offset, center.y)
        };
        painter.circle_filled(p, 1.15, dot_col);
    }
}
