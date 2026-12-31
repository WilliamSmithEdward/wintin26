//! Persistent user configuration stored as clean JSON (modern replacement for
//! WinTin 95's Windows Registry `HKCU\Software\William\Wintin 95` keys).

use crate::theme::ThemePreset;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// A saved MUD server bookmark/profile in Quick Connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MudProfile {
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub startup_script: String,
}

/// Persisted GUI + engine user settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: ThemePreset,
    pub font_family: String,
    pub font_size: f32,
    pub line_height_mult: f32,
    pub wrap_length: usize,
    pub auto_wrap_viewport: bool,
    pub max_scrollback_lines: usize,
    pub show_inspector: bool,
    pub raw_ansi_mode: bool,

    // Optional user color overrides (classic WinTin Text/Background Color + ANSI Color Settings).
    pub custom_fg: Option<[u8; 3]>,
    pub custom_bg: Option<[u8; 3]>,
    pub custom_ansi_normal: Option<[[u8; 3]; 8]>,
    pub custom_ansi_bright: Option<[[u8; 3]; 8]>,

    // MSP Sound options (honoring MSPOptions.cpp).
    pub msp_active: bool,
    pub msp_require_newline: bool,
    pub msp_echo: bool,
    pub msp_dir: String,

    // Quick Connect last used + saved MUD profiles.
    pub last_host: String,
    pub last_port: u16,
    pub profiles: Vec<MudProfile>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreset::MidnightObsidian,
            font_family: "Auto (Cascadia / Consolas)".to_string(),
            font_size: 14.5,
            line_height_mult: 1.24,
            wrap_length: 80,
            auto_wrap_viewport: false,
            max_scrollback_lines: 200_000,
            show_inspector: false,
            raw_ansi_mode: false,
            custom_fg: None,
            custom_bg: None,
            custom_ansi_normal: None,
            custom_ansi_bright: None,
            msp_active: false,
            msp_require_newline: false,
            msp_echo: false,
            msp_dir: String::new(),
            last_host: "slothmud.org".to_string(),
            last_port: 6101,
            profiles: vec![MudProfile {
                name: "SlothMUD".to_string(),
                host: "slothmud.org".to_string(),
                port: 6101,
                startup_script: String::new(),
            }],
        }
    }
}

impl AppSettings {
    pub fn config_path() -> Option<PathBuf> {
        #[cfg(windows)]
        {
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .map(|p| p.join("WinTin26").join("config.json"))
        }
        #[cfg(not(windows))]
        {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .map(|p| p.join("wintin26").join("config.json"))
        }
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&content).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn effective_palette(&self) -> crate::theme::ThemePalette {
        let mut pal = self.theme.palette();
        if let Some(fg) = self.custom_fg {
            pal.terminal_fg = fg;
        }
        if let Some(bg) = self.custom_bg {
            pal.terminal_bg = bg;
        }
        if let Some(norm) = self.custom_ansi_normal {
            pal.ansi_normal = norm;
        }
        if let Some(bright) = self.custom_ansi_bright {
            pal.ansi_bright = bright;
        }
        pal
    }
}
