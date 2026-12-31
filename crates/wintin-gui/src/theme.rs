//! Modern 2026 color themes, ANSI 16/256/TrueColor mapping, and egui `Visuals`
//! styling for WinTin26. Fixes classic WinTin 95's `RGB(1, 0, 0)` near-black
//! ANSI background color bug while honoring WinTin's `Bold` (SGR 1) and `Light` (SGR 2).

use egui::{Color32, CornerRadius, Stroke, Visuals};
use serde::{Deserialize, Serialize};
use wintin_core::ansi::{AnsiColor, ColorState};

/// Built-in theme presets plus custom user overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePreset {
    #[default]
    MidnightObsidian,
    CatppuccinMocha,
    NordFrost,
    SolarizedDark,
    DaylightPaper,
    ClassicWinTin95,
}

impl ThemePreset {
    pub const ALL: &'static [ThemePreset] = &[
        ThemePreset::MidnightObsidian,
        ThemePreset::CatppuccinMocha,
        ThemePreset::NordFrost,
        ThemePreset::SolarizedDark,
        ThemePreset::DaylightPaper,
        ThemePreset::ClassicWinTin95,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::MidnightObsidian => "Midnight Obsidian",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::NordFrost => "Nord Frost",
            Self::SolarizedDark => "Solarized Dark",
            Self::DaylightPaper => "Daylight Paper (Light)",
            Self::ClassicWinTin95 => "Classic WinTin 95",
        }
    }

    pub fn is_light(self) -> bool {
        matches!(self, Self::DaylightPaper)
    }

    pub fn palette(self) -> ThemePalette {
        match self {
            Self::MidnightObsidian => ThemePalette {
                is_light: false,
                terminal_bg: [13, 17, 23],
                terminal_fg: [230, 237, 243],
                surface_bg: [19, 25, 34],
                panel_bg: [22, 29, 40],
                elevated_bg: [30, 39, 54],
                border: [43, 54, 72],
                muted_fg: [139, 148, 158],
                accent: [88, 166, 255],
                success: [63, 185, 80],
                warning: [240, 136, 62],
                danger: [248, 81, 73],
                selection_bg: [56, 139, 253, 92],
                search_match_bg: [240, 180, 41, 110],
                search_active_bg: [255, 160, 40, 200],
                ansi_normal: [
                    [22, 27, 34],    // 0 black
                    [248, 81, 73],   // 1 red
                    [63, 185, 80],   // 2 green
                    [210, 153, 34],  // 3 brown/yellow
                    [88, 166, 255],  // 4 blue
                    [188, 140, 255], // 5 magenta
                    [57, 197, 207],  // 6 cyan
                    [201, 209, 217], // 7 grey/white
                ],
                ansi_bright: [
                    [110, 118, 129], // 8 charcoal
                    [255, 123, 114], // 9 light red
                    [86, 211, 100],  // 10 light green
                    [242, 204, 96],  // 11 yellow
                    [121, 192, 255], // 12 light blue
                    [210, 168, 255], // 13 light magenta
                    [118, 227, 234], // 14 light cyan
                    [240, 246, 252], // 15 white
                ],
            },
            Self::CatppuccinMocha => ThemePalette {
                is_light: false,
                terminal_bg: [24, 24, 37],
                terminal_fg: [205, 214, 244],
                surface_bg: [30, 30, 46],
                panel_bg: [28, 28, 43],
                elevated_bg: [49, 50, 68],
                border: [69, 71, 90],
                muted_fg: [166, 173, 200],
                accent: [137, 180, 250],
                success: [166, 227, 161],
                warning: [250, 179, 135],
                danger: [243, 139, 168],
                selection_bg: [137, 180, 250, 90],
                search_match_bg: [249, 226, 175, 110],
                search_active_bg: [250, 179, 135, 200],
                ansi_normal: [
                    [69, 71, 90],
                    [243, 139, 168],
                    [166, 227, 161],
                    [249, 226, 175],
                    [137, 180, 250],
                    [245, 194, 231],
                    [148, 226, 213],
                    [186, 194, 222],
                ],
                ansi_bright: [
                    [88, 91, 112],
                    [255, 160, 186],
                    [185, 240, 180],
                    [255, 236, 185],
                    [166, 202, 255],
                    [250, 212, 240],
                    [170, 240, 228],
                    [235, 240, 255],
                ],
            },
            Self::NordFrost => ThemePalette {
                is_light: false,
                terminal_bg: [36, 41, 51],
                terminal_fg: [229, 233, 240],
                surface_bg: [46, 52, 64],
                panel_bg: [42, 48, 60],
                elevated_bg: [59, 66, 82],
                border: [76, 86, 106],
                muted_fg: [158, 170, 192],
                accent: [136, 192, 208],
                success: [163, 190, 140],
                warning: [235, 203, 139],
                danger: [191, 97, 106],
                selection_bg: [136, 192, 208, 90],
                search_match_bg: [235, 203, 139, 110],
                search_active_bg: [208, 135, 112, 200],
                ansi_normal: [
                    [59, 66, 82],
                    [191, 97, 106],
                    [163, 190, 140],
                    [235, 203, 139],
                    [129, 161, 193],
                    [180, 142, 173],
                    [136, 192, 208],
                    [216, 222, 233],
                ],
                ansi_bright: [
                    [107, 119, 143],
                    [216, 120, 129],
                    [183, 212, 160],
                    [247, 220, 162],
                    [152, 186, 218],
                    [203, 166, 196],
                    [156, 214, 228],
                    [236, 239, 244],
                ],
            },
            Self::SolarizedDark => ThemePalette {
                is_light: false,
                terminal_bg: [0, 43, 54],
                terminal_fg: [147, 161, 161],
                surface_bg: [7, 54, 66],
                panel_bg: [4, 48, 60],
                elevated_bg: [14, 67, 82],
                border: [32, 84, 98],
                muted_fg: [101, 123, 131],
                accent: [38, 139, 210],
                success: [133, 153, 0],
                warning: [181, 137, 0],
                danger: [220, 50, 47],
                selection_bg: [38, 139, 210, 95],
                search_match_bg: [181, 137, 0, 120],
                search_active_bg: [203, 75, 22, 200],
                ansi_normal: [
                    [7, 54, 66],
                    [220, 50, 47],
                    [133, 153, 0],
                    [181, 137, 0],
                    [38, 139, 210],
                    [211, 54, 130],
                    [42, 161, 152],
                    [238, 232, 213],
                ],
                ansi_bright: [
                    [88, 110, 117],
                    [203, 75, 22],
                    [160, 185, 30],
                    [224, 178, 45],
                    [108, 180, 235],
                    [108, 113, 196],
                    [82, 205, 195],
                    [253, 246, 227],
                ],
            },
            Self::DaylightPaper => ThemePalette {
                is_light: true,
                terminal_bg: [250, 251, 252],
                terminal_fg: [31, 35, 40],
                surface_bg: [243, 245, 248],
                panel_bg: [246, 248, 250],
                elevated_bg: [255, 255, 255],
                border: [208, 215, 222],
                muted_fg: [99, 108, 118],
                accent: [9, 105, 218],
                success: [26, 127, 55],
                warning: [154, 103, 0],
                danger: [207, 34, 46],
                selection_bg: [9, 105, 218, 60],
                search_match_bg: [255, 211, 61, 130],
                search_active_bg: [240, 136, 62, 180],
                ansi_normal: [
                    [36, 41, 47],
                    [207, 34, 46],
                    [17, 99, 41],
                    [138, 92, 0],
                    [9, 105, 218],
                    [130, 80, 223],
                    [27, 124, 131],
                    [87, 96, 106],
                ],
                ansi_bright: [
                    [110, 119, 129],
                    [164, 14, 38],
                    [26, 127, 55],
                    [154, 103, 0],
                    [33, 139, 255],
                    [164, 117, 249],
                    [49, 146, 170],
                    [140, 149, 159],
                ],
            },
            Self::ClassicWinTin95 => ThemePalette {
                is_light: false,
                terminal_bg: [0, 0, 0],
                terminal_fg: [232, 232, 232],
                surface_bg: [18, 20, 26],
                panel_bg: [24, 26, 33],
                elevated_bg: [34, 37, 46],
                border: [58, 63, 78],
                muted_fg: [150, 155, 168],
                accent: [82, 148, 226],
                success: [0, 200, 0],
                warning: [220, 200, 0],
                danger: [220, 50, 50],
                selection_bg: [80, 140, 220, 110],
                search_match_bg: [220, 190, 0, 120],
                search_active_bg: [255, 140, 0, 200],
                // Classic WinTin `pri = 200` normal and `pri = 255` bright/light palette!
                ansi_normal: [
                    [0, 0, 0],
                    [200, 0, 0],
                    [0, 200, 0],
                    [200, 200, 0],
                    [0, 0, 200],
                    [200, 0, 200],
                    [0, 200, 200],
                    [200, 200, 200],
                ],
                ansi_bright: [
                    [100, 100, 100],
                    [255, 100, 100],
                    [100, 255, 100],
                    [255, 255, 100],
                    [100, 100, 255],
                    [255, 100, 255],
                    [100, 255, 255],
                    [255, 255, 255],
                ],
            },
        }
    }
}

/// Complete resolved color palette for rendering the terminal and UI chrome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePalette {
    pub is_light: bool,
    pub terminal_bg: [u8; 3],
    pub terminal_fg: [u8; 3],
    pub surface_bg: [u8; 3],
    pub panel_bg: [u8; 3],
    pub elevated_bg: [u8; 3],
    pub border: [u8; 3],
    pub muted_fg: [u8; 3],
    pub accent: [u8; 3],
    pub success: [u8; 3],
    pub warning: [u8; 3],
    pub danger: [u8; 3],
    pub selection_bg: [u8; 4],
    pub search_match_bg: [u8; 4],
    pub search_active_bg: [u8; 4],
    pub ansi_normal: [[u8; 3]; 8],
    pub ansi_bright: [[u8; 3]; 8],
}

impl ThemePalette {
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

    pub fn muted_fg(&self) -> Color32 {
        Self::rgb(self.muted_fg)
    }

    pub fn accent(&self) -> Color32 {
        Self::rgb(self.accent)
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

    /// Build crisp modern `egui::Visuals` aligned with this theme palette.
    pub fn to_egui_visuals(&self) -> Visuals {
        let mut v = if self.is_light {
            Visuals::light()
        } else {
            Visuals::dark()
        };

        let panel = self.panel_bg();
        let surface = self.surface_bg();
        let elevated = self.elevated_bg();
        let border = self.border();
        let fg = self.terminal_fg();
        let muted = self.muted_fg();
        let accent = self.accent();

        v.panel_fill = panel;
        v.window_fill = surface;
        v.extreme_bg_color = self.terminal_bg();
        v.faint_bg_color = elevated;
        v.override_text_color = None;
        v.weak_text_color = Some(if self.is_light {
            muted.gamma_multiply(0.85)
        } else {
            muted.gamma_multiply(0.68)
        });
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);
        v.window_stroke = Stroke::new(1.0, border);
        v.selection.bg_fill = Self::rgba(self.selection_bg);
        v.selection.stroke = Stroke::new(1.5, accent);
        v.text_cursor.stroke = Stroke::new(2.0, accent);
        v.hyperlink_color = accent;

        v.widgets.noninteractive.bg_fill = panel;
        v.widgets.noninteractive.weak_bg_fill = surface;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, fg);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(6);

        // Note: egui 0.38 TextEdit paints ALL real typed text (focused or unfocused)
        // using `widgets.inactive.fg_stroke`, while `hint_text` uses `weak_text_color`.
        // Keep `inactive.fg_stroke` crisp `fg` so real input text never looks like a dim placeholder.
        v.widgets.inactive.bg_fill = elevated;
        v.widgets.inactive.weak_bg_fill = surface;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, border);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, fg);
        v.widgets.inactive.corner_radius = CornerRadius::same(6);

        v.widgets.hovered.bg_fill = elevated;
        v.widgets.hovered.weak_bg_fill = elevated;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, accent);
        v.widgets.hovered.fg_stroke = Stroke::new(1.5, fg);
        v.widgets.hovered.corner_radius = CornerRadius::same(6);

        v.widgets.active.bg_fill = accent;
        v.widgets.active.weak_bg_fill = accent;
        v.widgets.active.bg_stroke = Stroke::new(1.0, accent);
        v.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        v.widgets.active.corner_radius = CornerRadius::same(6);

        v.widgets.open.bg_fill = elevated;
        v.widgets.open.weak_bg_fill = elevated;
        v.widgets.open.bg_stroke = Stroke::new(1.0, accent);
        v.widgets.open.fg_stroke = Stroke::new(1.0, fg);
        v.widgets.open.corner_radius = CornerRadius::same(6);

        v
    }
}
